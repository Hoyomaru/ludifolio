// 遊び終わった作品のセーブを、自動で退避する。中身は「今のセーブを退避する」（restore.rs の backup_saves）と同じで、ちがうのは：
//   ・前の退避（だれが退避したものでも）と同じ中身なら、退避しない
//   ・自動で退避したものは、1 作品につき新しい AUTO_KEEP 個だけを残し、古いものから消す（自分で退避したもの・消す前・戻す前のものは消さない）
//   ・AUTO_MAX_BYTES を超えるセーブは退避しない（遊ぶたびに写すので）

use super::prefs::{Prefs, load_prefs, prefs_rel};
use super::restore::{BackedUp, Logged, Why, read_logs, saves_now, write_backup};
use super::saves::{SaveFile, scan_of};
use super::{UserDirs, force_remove};
use crate::jobs::JobError;
use crate::pathsep::SEP;
use crate::title::{ci_eq, ci_key};
use chrono::NaiveDateTime;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// 1 作品につき残す、自動の退避の数
pub const AUTO_KEEP: usize = 10;
/// これより大きいセーブは、自動では退避しない
pub const AUTO_MAX_BYTES: u64 = 200 << 20;

/// 自動の退避の結果
#[derive(Debug, Clone, PartialEq)]
pub enum AutoBackup {
    Saved(BackedUp),
    /// 前の退避から変わっていない
    Same,
    /// セーブがない
    Nothing,
    /// 大きすぎる（バイト数）
    TooBig(u64),
}

/// 作品（フォルダ target）の今のセーブを、前の退避から変わっていれば退避する
pub fn auto_backup_saves(target: &str, dirs: &UserDirs, save_dir: &Path, log_dir: &Path) -> Result<AutoBackup, JobError> {
    let target = target.trim_end_matches(SEP);
    let now = saves_now(target, dirs).map_err(JobError::User)?;
    if now.is_empty() {
        return Ok(AutoBackup::Nothing);
    }
    if now.too_big(target).is_some() || now.bytes() > AUTO_MAX_BYTES {
        return Ok(AutoBackup::TooBig(now.bytes()));
    }
    let logs = read_logs(log_dir);
    let mine: Vec<&Logged> = logs
        .backups
        .values()
        .filter(|l| save_dir.join(&l.id).is_dir() && logs.now_at(&l.kept).is_some_and(|p| ci_eq(p.trim_end_matches(SEP), target)))
        .collect();
    let files = now.files();
    if mine
        .iter()
        .any(|l| is_same(&save_dir.join(&l.id).to_string_lossy(), &files, now.prefs()))
    {
        return Ok(AutoBackup::Same);
    }
    let saved = write_backup(target, &now, Why::Auto, save_dir, log_dir)?;
    // 今の 1 つを足しても AUTO_KEEP 個になるように、古いものを消す
    let mut old: Vec<&str> = mine.iter().filter(|l| l.auto).map(|l| l.id.as_str()).collect();
    old.sort_unstable_by(|a, b| b.cmp(a));
    for id in old.into_iter().skip(AUTO_KEEP - 1) {
        remove_backup(save_dir, log_dir, id);
    }
    Ok(AutoBackup::Saved(saved))
}

/// 退避（フォルダ backup）の中身が、今のセーブと同じか。ファイルは名前・大きさ・書いた日時で比べる（写すときに日時も合わせている）
fn is_same(backup: &str, files: &[SaveFile], prefs: Option<&Prefs>) -> bool {
    let (mut saved, mut now) = (scan_of(backup).saves, files.to_vec());
    let had_prefs = saved.len();
    saved.retain(|f| !ci_eq(&f.rel, &prefs_rel()));
    let had_prefs = saved.len() != had_prefs;
    for list in [&mut saved, &mut now] {
        list.sort_by_cached_key(|f| ci_key(&f.rel));
    }
    // ドライブの形（exFAT など）によって、日時が 2 秒までずれる
    let near = |a: &SaveFile, b: &SaveFile| match (a.modified, b.modified) {
        (Some(a), Some(b)) => a.duration_since(b).unwrap_or_else(|e| e.duration()) <= Duration::from_secs(2),
        (a, b) => a == b,
    };
    let same_files = saved.len() == now.len()
        && saved
            .iter()
            .zip(&now)
            .all(|(a, b)| ci_eq(&a.rel, &b.rel) && a.len == b.len && near(a, b));
    let same_prefs = || match (had_prefs, prefs) {
        (false, None) => true,
        (true, Some(p)) => load_prefs(backup).is_ok_and(|old| old.sorted() == p.sorted()),
        _ => false,
    };
    same_files && same_prefs()
}

/// 自動の退避 id を、記録ごと消す（1 回の退避ごとに日時のフォルダを 1 つ作っているので、それを消す）
fn remove_backup(save_dir: &Path, log_dir: &Path, id: &str) {
    let stamp = id.split(SEP).next().unwrap_or_default();
    // 日時の形でないものは、退避したものではない
    if stamp
        .get(..15)
        .is_none_or(|s| NaiveDateTime::parse_from_str(s, "%Y%m%d-%H%M%S").is_err())
    {
        return;
    }
    if force_remove(&save_dir.join(stamp).to_string_lossy()).is_ok() {
        let _ = fs::remove_file(log_dir.join(format!("saves-{stamp}.json")));
    }
}

#[cfg(test)]
mod tests {
    use super::super::restore::{backup_saves, save_backups};
    use super::*;
    use crate::testutil::{temp_dir, win};
    use std::path::PathBuf;

    struct Case {
        d: PathBuf,
        dirs: UserDirs,
        game: String,
    }
    impl Case {
        fn new(name: &str) -> Case {
            let d = temp_dir(name);
            let c = Case {
                dirs: UserDirs::under(&d.join("user")),
                game: d.join("架空の旅").to_string_lossy().into_owned(),
                d,
            };
            c.put("架空の旅\\Game.exe", "x");
            c
        }
        fn put(&self, rel: &str, text: &str) {
            let p = self.d.join(win(rel));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        fn auto(&self) -> AutoBackup {
            // 退避の名前はミリ秒まで。続けて退避しても重ならないように
            std::thread::sleep(Duration::from_millis(5));
            auto_backup_saves(&self.game, &self.dirs, &self.d.join("saves"), &self.d.join("logs")).unwrap()
        }
        fn list(&self) -> Vec<super::super::SaveBackup> {
            save_backups(&self.d.join("saves"), &self.d.join("logs"))
        }
    }

    #[test]
    fn backs_up_only_when_changed() {
        let c = Case::new("auto-changed");
        assert_eq!(c.auto(), AutoBackup::Nothing);
        c.put("架空の旅\\save\\1.sav", "a");
        assert!(matches!(c.auto(), AutoBackup::Saved(r) if r.files == 1));
        assert_eq!(c.auto(), AutoBackup::Same);
        assert!(c.list()[0].auto && !c.list()[0].by_hand);
        // 大きさが変わった・外のセーブが増えた・なくなった
        c.put("架空の旅\\save\\1.sav", "ab");
        assert!(matches!(c.auto(), AutoBackup::Saved(_)));
        c.put("架空の旅\\Game_Data\\app.info", "架空の会社\n架空の旅");
        c.put("user\\LocalLow\\架空の会社\\架空の旅\\slot.json", "x");
        assert!(matches!(c.auto(), AutoBackup::Saved(r) if (r.files, r.outside) == (2, 1)));
        assert_eq!(c.auto(), AutoBackup::Same);
        fs::remove_file(c.d.join(win("架空の旅\\save\\1.sav"))).unwrap();
        assert!(matches!(c.auto(), AutoBackup::Saved(_)));
        // 大きさが同じでも、書いた日時がちがえば別のもの
        let slot = c.d.join(win("user\\LocalLow\\架空の会社\\架空の旅\\slot.json"));
        let f = fs::File::options().write(true).open(&slot).unwrap();
        f.set_modified(std::time::SystemTime::now() + Duration::from_secs(60)).unwrap();
        drop(f);
        assert!(matches!(c.auto(), AutoBackup::Saved(_)));
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn keeps_the_newest_and_what_was_saved_by_hand() {
        let c = Case::new("auto-keep");
        c.put("架空の旅\\save\\1.sav", "手");
        backup_saves(&c.game, &c.dirs, &c.d.join("saves"), &c.d.join("logs")).unwrap();
        // 自分で退避したものと同じ中身なら、退避しない
        assert_eq!(c.auto(), AutoBackup::Same);
        // ほかの作品の自動の退避は、数えない・消さない
        c.put("ほか\\Game.exe", "x");
        c.put("ほか\\save\\1.sav", "x");
        let other = c.d.join("ほか").to_string_lossy().into_owned();
        auto_backup_saves(&other, &c.dirs, &c.d.join("saves"), &c.d.join("logs")).unwrap();
        for i in 0..AUTO_KEEP + 2 {
            c.put("架空の旅\\save\\1.sav", &"x".repeat(i + 10));
            assert!(matches!(c.auto(), AutoBackup::Saved(_)));
        }
        let list = c.list();
        let mine: Vec<_> = list.iter().filter(|b| b.name == "架空の旅").collect();
        assert_eq!(mine.iter().filter(|b| b.auto).count(), AUTO_KEEP);
        assert_eq!(mine.iter().filter(|b| b.by_hand).count(), 1);
        assert_eq!(list.len(), AUTO_KEEP + 2);
        // 消えたのは古いほう
        let sizes: Vec<u64> = mine.iter().filter(|b| b.auto).map(|b| b.saves.bytes).collect();
        assert_eq!((sizes[0], sizes[AUTO_KEEP - 1]), (AUTO_KEEP as u64 + 11, 12));
        assert_eq!(fs::read_dir(c.d.join("logs")).unwrap().count(), AUTO_KEEP + 2);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    #[cfg(windows)]
    fn player_prefs_count_as_a_change() {
        use platform::reg::{self, RegValue};
        let c = Case::new("auto-prefs");
        c.put("架空の旅\\Game_Data\\app.info", "架空の会社\n架空の旅");
        let key = format!(r"{}\架空の会社\架空の旅", c.dirs.registry());
        let v = |name: &str, data: &[u8]| RegValue {
            name: name.into(),
            kind: 3,
            data: data.to_vec(),
        };
        reg::change(&key, &[], &[v("章_h1", b"1")]).unwrap();
        assert!(matches!(c.auto(), AutoBackup::Saved(_)));
        reg::change(&key, &[], &[v("Screenmanager Width_h2", b"1")]).unwrap();
        assert_eq!(c.auto(), AutoBackup::Same);
        reg::change(&key, &[], &[v("章_h1", b"2")]).unwrap();
        assert!(matches!(c.auto(), AutoBackup::Saved(_)));
        reg::delete_tree(c.dirs.registry()).unwrap();
        assert_eq!(c.auto(), AutoBackup::Nothing);
        let _ = fs::remove_dir_all(&c.d);
    }
}
