// 退避したセーブ（save-backups\<日時>\<組の名前>\<消したものの名前>\）を、ゲームのフォルダへ戻す。
//   ・戻す先のはじめの候補は、消した記録（rename-logs の dedupe-日時.json）の「残したほう」。そのあとの名前の変更・入れ替えもたどる
//   ・戻す先に今あるセーブは、先に同じ形で退避してから、まるごと入れ替える（混ぜると、片方のセーブが見えなくなることがあるため）
//   ・途中で失敗したら、今あったセーブを元に戻す

use super::saves::{SaveInfo, game_root, is_game_folder, is_save_dir_name, map_rels, root_prefix, save_info, scan_of};
use super::{copy_save_files, force_remove};
use crate::fsx;
use crate::jobs::JobError;
use crate::owned::leaf;
use crate::pathsep::SEP;
use crate::rename::{join, parent, safe_file_name};
use crate::settings::read_json;
use crate::title::{ci_eq, ci_key};
use crate::values::{get_ci, ps_string, truthy};
use chrono::{Local, NaiveDateTime};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// 退避したセーブの 1 つ
#[derive(Debug, Clone)]
pub struct SaveBackup {
    /// 退避先の置き場からの相対パス（日時\組の名前\消したものの名前）
    pub id: String,
    /// 退避したとき
    pub at: Option<NaiveDateTime>,
    /// 消したものの名前（戻す前の退避なら、戻した先の名前）
    pub name: String,
    pub saves: SaveInfo,
    /// 戻す前に退避したもの
    pub before_restore: bool,
    /// 自分で退避したもの（backup_saves）
    pub by_hand: bool,
    /// 戻す先の候補（今もあるフォルダだけ）
    pub target: Option<String>,
}

/// 記録に残っている、退避したときのこと
struct Logged {
    kept: String,
    /// 消したものの中の、ゲームの本体の場所（なければ前の版の記録）
    root: Option<String>,
    before_restore: bool,
    by_hand: bool,
}

#[derive(Default)]
struct Logs {
    /// 退避先の id → 記録
    backups: HashMap<String, Logged>,
    /// 前の場所 → 今の場所（名前を変えた・消して残したほう）
    moved: HashMap<String, String>,
}

/// 記録を読む。読めない記録は飛ばす（候補が出ないだけで、戻す先は選べる）
fn read_logs(log_dir: &Path) -> Logs {
    let mut out = Logs::default();
    let Ok(rd) = fs::read_dir(log_dir) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if !name.ends_with(".json") || name.ends_with(".links.json") {
            continue;
        }
        let Ok(v) = read_json(&e.path()) else { continue };
        let entries = v.as_object().and_then(|o| get_ci(o, "entries")).and_then(Value::as_array);
        for e in entries.into_iter().flatten().filter_map(Value::as_object) {
            let text = |k: &str| get_ci(e, k).map(ps_string).unwrap_or_default();
            let done = get_ci(e, "done").is_some_and(truthy);
            let (old, new, path, kept, backup) = (text("old"), text("new"), text("path"), text("kept"), text("saveBackup"));
            if done && !old.is_empty() && !new.is_empty() {
                out.moved.insert(ci_key(&old), new);
            }
            if done && !path.is_empty() && !kept.is_empty() {
                out.moved.insert(ci_key(&path), kept.clone());
            }
            // Ludifolio のフォルダを移しても合うよう、後ろの 3 つ（日時\組\名前）で覚える
            let parts: Vec<&str> = backup.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
            if let [.., a, b, c] = parts[..] {
                let root = get_ci(e, "saveRoot").filter(|x| x.is_string()).map(ps_string);
                let before_restore = get_ci(e, "restore").is_some_and(truthy);
                out.backups.insert(
                    ci_key(&format!("{a}{SEP}{b}{SEP}{c}")),
                    Logged {
                        kept,
                        root,
                        before_restore,
                        by_hand: get_ci(e, "byHand").is_some_and(truthy),
                    },
                );
            }
        }
    }
    out
}

impl Logs {
    /// path の今の場所。名前の変更や入れ替えを、今もあるフォルダに着くまでたどる
    fn now_at(&self, path: &str) -> Option<String> {
        let mut cur = path.to_string();
        for _ in 0..50 {
            if cur.is_empty() {
                return None;
            }
            if Path::new(&cur).is_dir() {
                return Some(cur);
            }
            cur = self.moved.get(&ci_key(&cur))?.clone();
        }
        None
    }
}

fn sub_dir_names(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// 退避したセーブの一覧（新しい順）。セーブのないものは出さない
pub fn save_backups(save_dir: &Path, log_dir: &Path) -> Vec<SaveBackup> {
    let logs = read_logs(log_dir);
    let mut out = Vec::new();
    for stamp in sub_dir_names(save_dir) {
        // 日時の形でないものは、退避したものではない
        let Some(at) = stamp.get(..15).and_then(|s| NaiveDateTime::parse_from_str(s, "%Y%m%d-%H%M%S").ok()) else {
            continue;
        };
        for group in sub_dir_names(&save_dir.join(&stamp)) {
            for name in sub_dir_names(&save_dir.join(&stamp).join(&group)) {
                let id = format!("{stamp}{SEP}{group}{SEP}{name}");
                let Some(saves) = save_info(&scan_of(&save_dir.join(&id).to_string_lossy())) else {
                    continue;
                };
                let logged = logs.backups.get(&ci_key(&id));
                out.push(SaveBackup {
                    at: Some(at),
                    name,
                    saves,
                    before_restore: logged.is_some_and(|l| l.before_restore),
                    by_hand: logged.is_some_and(|l| l.by_hand),
                    target: logged.and_then(|l| logs.now_at(&l.kept)),
                    id,
                });
            }
        }
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// 記録のない（前の版の）退避で、退避した中の「ゲームの本体の場所」を推す。戻り値は頭の部分（作品\ など。なければ空）。
/// 戻す先に今あるフォルダといちばん合うものを選び、決まらなければ www・*_Data・data・game・セーブのフォルダのすぐ上にする
fn guess_prefix(rels: &[String], target_root: &str) -> String {
    // どのセーブにも共通する、セーブのフォルダより上の並び
    let mut common: Option<Vec<&str>> = None;
    for rel in rels {
        let mut dirs: Vec<&str> = rel.split(SEP).collect();
        dirs.pop();
        let above: Vec<&str> = dirs.into_iter().take_while(|d| !is_save_dir_name(d)).collect();
        common = Some(match common {
            None => above,
            Some(c) => c.iter().zip(&above).take_while(|(a, b)| ci_eq(a, b)).map(|(a, _)| *a).collect(),
        });
    }
    let common = common.unwrap_or_default();
    let score = |k: usize| -> usize {
        rels.iter()
            .map(|rel| {
                let mut at = target_root.to_string();
                let parts: Vec<&str> = rel.split(SEP).skip(k).collect();
                parts[..parts.len().saturating_sub(1)]
                    .iter()
                    .take_while(|d| {
                        at = join(&at, d);
                        Path::new(&at).is_dir()
                    })
                    .count()
            })
            .sum()
    };
    let inside = |d: &str| ["www", "data", "game"].iter().any(|x| ci_eq(x, d)) || d.to_lowercase().ends_with("_data");
    let usual = common.iter().position(|d| inside(d)).unwrap_or(common.len());
    let best = (0..=common.len()).map(score).max().unwrap_or(0);
    let k = if score(usual) == best {
        usual
    } else {
        (0..=common.len()).find(|&k| score(k) == best).unwrap_or(usual)
    };
    common[..k].iter().map(|d| format!("{d}{SEP}")).collect()
}

/// 戻すときの計画（まだ何も変えていない）
#[derive(Debug, Clone)]
pub struct RestorePlan {
    pub source: String,
    pub target: String,
    /// 退避した中の相対パスと、戻す先の相対パス（同じ順）
    pub from: Vec<String>,
    pub to: Vec<String>,
    /// 戻す先に今あるセーブ（退避して入れ替える）
    pub now: Option<SaveInfo>,
}

/// id の退避を target へ戻す計画を立てる。だめなら理由
pub fn restore_plan(save_dir: &Path, log_dir: &Path, id: &str, target: &str) -> Result<RestorePlan, String> {
    let parts: Vec<&str> = id.split(['\\', '/']).collect();
    if parts.len() != 3 || parts.iter().any(|p| p.trim_matches(['.', ' ']).is_empty() || p.contains(':')) {
        return Err("退避したセーブを選び直してください。".into());
    }
    let source = save_dir.join(parts.join(SEP.to_string().as_str())).to_string_lossy().into_owned();
    let scan = scan_of(&source);
    if scan.unreadable.is_some() {
        return Err("退避したセーブの中に、開けない場所があります。".into());
    }
    let saves = save_info(&scan).ok_or("退避したセーブが見つかりません。")?;
    if saves.too_big {
        return Err("退避したセーブが 1 GB を超える（か多すぎる）ので、戻せません。退避先を開いて、手で写してください。".into());
    }
    let target = target.trim_end_matches(SEP).to_string();
    if !Path::new(&target).is_dir() {
        return Err(format!("戻す先のフォルダが見つかりません: {target}"));
    }
    let root = game_root(&target);
    if !is_game_folder(&root) {
        return Err("そのフォルダにはゲームが見つかりません（.exe・www などがありません）。ゲームのフォルダを選んでください。".into());
    }
    let now_scan = scan_of(&target);
    if let Some(place) = &now_scan.unreadable {
        return Err(format!(
            "戻す先に開けない場所（{place}）があり、今のセーブを確かめられないので、戻せません。"
        ));
    }
    let now = save_info(&now_scan);
    if now.as_ref().is_some_and(|s| s.too_big) {
        return Err(
            "戻す先のセーブらしいものが 1 GB を超える（か多すぎる）ので、入れ替えられません。退避先を開いて、手で写してください。".into(),
        );
    }
    let logs = read_logs(log_dir);
    let prefix = logs
        .backups
        .get(&ci_key(&parts.join(SEP.to_string().as_str())))
        .and_then(|l| l.root.clone())
        .unwrap_or_else(|| guess_prefix(&saves.files, &root));
    let to = map_rels(&saves.files, &prefix, &root_prefix(&target));
    Ok(RestorePlan {
        source,
        target,
        from: saves.files,
        to,
        now,
    })
}

/// 自分で退避した結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackedUp {
    /// 退避したファイルの数
    pub files: usize,
    pub backup_dir: String,
}

/// 作品（フォルダ target）の今のセーブを、そのまま退避する（作品の中は何も変えない）。戻すときは、ほかの退避と同じ
pub fn backup_saves(target: &str, save_dir: &Path, log_dir: &Path) -> Result<BackedUp, JobError> {
    let user = |m: String| JobError::User(m);
    let target = target.trim_end_matches(SEP);
    let scan = scan_of(target);
    if let Some(place) = &scan.unreadable {
        return Err(user(format!(
            "中に開けない場所（{place}）があり、セーブを全部は確かめられないので、退避しませんでした。"
        )));
    }
    let saves = save_info(&scan).ok_or_else(|| {
        user(
            "このフォルダの中には、セーブが見つかりませんでした（ゲームによっては、ユーザーのフォルダなど、別の場所に保存します）。".into(),
        )
    })?;
    if saves.too_big {
        return Err(user(
            "セーブらしいものが 1 GB を超える（か多すぎる）ので、退避しませんでした。フォルダを開いて、手で写してください。".into(),
        ));
    }
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let run = save_dir.join(&stamp);
    let name = leaf(target);
    let backup = join(&join(&run.to_string_lossy(), &safe_file_name(name)), name);
    let r = copy_save_files(target, &saves.files, &backup, None)
        .map_err(|e| format!("セーブを退避できませんでした（{e}）。"))
        .and_then(|_| {
            // 戻す先の候補を出すための記録。done は付けない（作品を消した・動かした記録ではないので）
            let entry = json!({ "path": target, "kept": target, "done": false, "saveBackup": backup, "saveRoot": root_prefix(target), "byHand": true });
            fs::create_dir_all(log_dir)
                .and_then(|()| {
                    fsx::write_text_safely(
                        &log_dir.join(format!("saves-{stamp}.json")),
                        &json!({ "entries": [entry] }).to_string(),
                    )
                })
                .map_err(|e| format!("記録を書けないので、退避しませんでした（{}）。", fsx::error_text(&e)))
        });
    if let Err(e) = r {
        let _ = force_remove(&run.to_string_lossy());
        return Err(user(e));
    }
    Ok(BackedUp {
        files: saves.files.len(),
        backup_dir: backup,
    })
}

#[derive(Debug, Default)]
pub struct Restored {
    /// 戻したファイルの数
    pub files: usize,
    /// 今あったセーブを退避した場所（なかったときは空）
    pub backup_dir: String,
}

/// 計画どおりに戻す。始める前の失敗・途中の失敗では、戻す先のセーブは元のまま
pub fn restore_saves(plan: &RestorePlan, save_dir: &Path, log_dir: &Path, cancelled: &dyn Fn() -> bool) -> Result<Restored, JobError> {
    restore_saves_with(plan, save_dir, log_dir, cancelled, &force_remove)
}

/// restore_saves の中身（remove：戻す先のセーブの消し方。テストで失敗させるために分けてある）
fn restore_saves_with(
    plan: &RestorePlan,
    save_dir: &Path,
    log_dir: &Path,
    cancelled: &dyn Fn() -> bool,
    remove: &dyn Fn(&str) -> Result<(), String>,
) -> Result<Restored, JobError> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let target = plan.target.as_str();
    let user = |m: String| JobError::User(m);
    let run = save_dir.join(&stamp);
    let name = leaf(target);
    let backup = join(&join(&run.to_string_lossy(), &safe_file_name(name)), name);
    let log = log_dir.join(format!("saves-{stamp}.json"));
    let now: &[String] = plan.now.as_ref().map_or(&[], |s| &s.files);
    // 戻すセーブを置いておく場所。入れ替えは名前の変更だけで済むよう、戻す先の中に作る
    let staging = join(target, &format!(".ludifolio-saves-{stamp}"));

    let undo_start = || {
        let _ = force_remove(&staging);
        let _ = force_remove(&run.to_string_lossy());
        let _ = fs::remove_file(&log);
    };
    // 1. 今のセーブを退避し、戻すセーブを写しておく。ここまでは、今のセーブに触らない
    let ready = (|| -> Result<(), JobError> {
        if !now.is_empty() {
            copy_save_files(target, now, &backup, None)
                .map_err(|e| user(format!("今のセーブを退避できなかったので、戻しませんでした（{e}）。")))?;
            let entry = json!({ "path": target, "kept": target, "done": false, "saveBackup": backup, "saveRoot": root_prefix(target), "restore": true });
            fs::create_dir_all(log_dir)
                .and_then(|()| fsx::write_text_safely(&log, &json!({ "entries": [entry] }).to_string()))
                .map_err(|e| user(format!("記録を書けないので、戻しませんでした（{}）。", fsx::error_text(&e))))?;
        }
        if cancelled() {
            return Err(JobError::Cancelled);
        }
        copy_save_files(&plan.source, &plan.from, &staging, Some(&plan.to))
            .map_err(|e| user(format!("セーブを写せなかったので、戻しませんでした（{e}）。")))?;
        if cancelled() {
            return Err(JobError::Cancelled);
        }
        Ok(())
    })();
    if let Err(e) = ready {
        undo_start();
        return Err(e);
    }

    // 2. 入れ替える
    let mut placed: Vec<String> = Vec::new();
    let swapped = (|| -> Result<(), String> {
        for rel in now {
            remove(&join(target, rel)).map_err(|e| format!("{rel}：{e}"))?;
        }
        for rel in &plan.to {
            let dst = join(target, rel);
            if Path::new(&dst).exists() {
                return Err(format!("{rel}：同じ名前のものがもうあります"));
            }
            fs::create_dir_all(parent(&dst))
                .and_then(|()| fs::rename(join(&staging, rel), &dst))
                .map_err(|e| format!("{rel}：{}", fsx::error_text(&e)))?;
            placed.push(dst);
        }
        Ok(())
    })();
    if let Err(e) = swapped {
        // 置いたセーブを消せないと、同じ名前の元のセーブは戻らない（下の写しは、もうあるものを飛ばす）
        let stuck: Vec<String> = placed
            .iter()
            .filter_map(|p| remove(p).err().map(|e| format!("{}：{e}", leaf(p))))
            .collect();
        // 消した分だけ戻る（消していないものは、もうあるので飛ばす）
        let back = if now.is_empty() {
            Ok((0, 0))
        } else {
            copy_save_files(&backup, now, target, None)
        };
        let _ = force_remove(&staging);
        if let Some(first) = stuck.first() {
            // 元のセーブは退避にしかないかもしれないので、退避と記録は消さない
            let place = if now.is_empty() {
                String::new()
            } else {
                format!("元のセーブはここにあります: {backup}")
            };
            return Err(user(format!(
                "セーブを入れ替えられませんでした（{e}）。途中まで置いたセーブ {} 個も消せず、元に戻しきれていません（{first}）。ゲームが動いていれば、閉じてから確かめてください。{place}",
                stuck.len()
            )));
        }
        return Err(user(match back {
            Ok(_) => {
                undo_start();
                format!("セーブを入れ替えられなかったので、元に戻しました（{e}）。ゲームが動いていれば、閉じてからもう一度押してください。")
            }
            Err(b) => format!(
                "セーブを入れ替えられませんでした（{e}）。元のセーブも全部は戻せませんでした（{b}）。元のセーブはここにあります: {backup}"
            ),
        }));
    }
    let _ = force_remove(&staging);
    Ok(Restored {
        files: placed.len(),
        backup_dir: if now.is_empty() { String::new() } else { backup },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{temp_dir, win};
    use std::path::PathBuf;

    fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(win(rel));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn get(dir: &Path, rel: &str) -> Option<String> {
        fs::read_to_string(dir.join(win(rel))).ok()
    }
    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }
    const NO: &dyn Fn() -> bool = &|| false;
    const ID: &str = "20261201-100000-000\\作品\\架空の旅 v1.0";

    struct Case {
        d: PathBuf,
        saves: PathBuf,
        logs: PathBuf,
        game: PathBuf,
    }
    /// 二重に展開した「架空の旅\作品\」の退避と、ゲームが直下にある新しい版
    fn case(name: &str) -> Case {
        let d = temp_dir(name);
        let c = Case {
            saves: d.join("save-backups"),
            logs: d.join("rename-logs"),
            game: d.join("架空の旅 v1.1"),
            d,
        };
        put(&c.saves, &format!("{ID}\\作品\\www\\save\\file1.rpgsave"), "old1");
        put(&c.saves, &format!("{ID}\\作品\\www\\save\\file2.rpgsave"), "old2");
        put(&c.game, "Game.exe", "x");
        put(&c.game, "www\\index.html", "x");
        c
    }
    fn log(c: &Case, file: &str, entry: Value) {
        fs::create_dir_all(&c.logs).unwrap();
        fs::write(c.logs.join(file), json!({ "entries": [entry] }).to_string()).unwrap();
    }

    #[test]
    fn list_follows_renames_to_the_kept_folder() {
        let c = case("restore-list");
        let first = s(&c.d.join("前の名前"));
        // Ludifolio を別の場所へ移す前の記録でも、後ろの 3 つで合う
        log(
            &c,
            "dedupe-1.json",
            json!({ "path": "x", "kept": first, "done": true, "saveBackup": format!("Q:{SEP}前の場所{SEP}{}", win(ID)) }),
        );
        assert_eq!(save_backups(&c.saves, &c.logs)[0].target, None);
        log(&c, "rename-1.json", json!({ "old": first, "new": s(&c.game), "done": true }));
        // 日時の形でないフォルダと、セーブのないものは出さない
        put(&c.saves, "メモ\\a\\b\\save\\1.sav", "x");
        put(&c.saves, "20261202-100000-000\\作品\\空\\readme.txt", "x");
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id.as_str(), list[0].name.as_str()), (win(ID).as_str(), "架空の旅 v1.0"));
        assert_eq!(list[0].saves.count, 2);
        assert_eq!(list[0].target.as_deref(), Some(s(&c.game).as_str()));
        assert!(!list[0].before_restore);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn swaps_saves_and_can_go_back() {
        let c = case("restore-swap");
        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        put(&c.game, "www\\save\\file9.rpgsave", "now9");
        let plan = restore_plan(&c.saves, &c.logs, ID, &s(&c.game)).unwrap();
        assert_eq!(plan.now.as_ref().unwrap().count, 2);
        let r = restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(r.files, 2);
        // まるごと入れ替わり、作業用のものは残らない
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("old1"));
        assert_eq!(get(&c.game, "www\\save\\file2.rpgsave").as_deref(), Some("old2"));
        assert_eq!(get(&c.game, "www\\save\\file9.rpgsave"), None);
        assert_eq!(sub_dir_names(&c.game), ["www"]);

        // 戻す前のセーブも一覧に出て、同じように戻せる
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 2);
        assert!(list[0].before_restore && list[0].target.as_deref() == Some(s(&c.game).as_str()));
        let plan = restore_plan(&c.saves, &c.logs, &list[0].id, &s(&c.game)).unwrap();
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        assert_eq!(get(&c.game, "www\\save\\file9.rpgsave").as_deref(), Some("now9"));
        assert_eq!(get(&c.game, "www\\save\\file2.rpgsave"), None);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn saves_are_backed_up_by_hand_and_restored() {
        let c = case("backup-by-hand");
        // セーブがなければ、理由を知らせて何も作らない
        let Err(JobError::User(m)) = backup_saves(&s(&c.game), &c.saves, &c.logs) else {
            panic!()
        };
        assert!(m.contains("セーブが見つかりませんでした"), "{m}");
        assert_eq!(save_backups(&c.saves, &c.logs).len(), 1);

        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        let r = backup_saves(&s(&c.game), &c.saves, &c.logs).unwrap();
        assert_eq!(r.files, 1);
        // 作品の中は変わらない
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        // あとで名前を変えても、戻す先としてたどれる
        let moved = c.d.join("架空の旅 v1.2");
        fs::rename(&c.game, &moved).unwrap();
        log(&c, "rename-9.json", json!({ "old": s(&c.game), "new": s(&moved), "done": true }));
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 2);
        assert!(list[0].by_hand && !list[0].before_restore && !list[1].by_hand);
        assert_eq!(list[0].target.as_deref(), Some(s(&moved).as_str()));

        // 進めたあとで、退避したところへ戻せる
        put(&moved, "www\\save\\file1.rpgsave", "後");
        put(&moved, "www\\save\\file2.rpgsave", "後");
        let plan = restore_plan(&c.saves, &c.logs, &list[0].id, &s(&moved)).unwrap();
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(get(&moved, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        assert_eq!(get(&moved, "www\\save\\file2.rpgsave"), None);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn failures_leave_the_saves_as_they_were() {
        let c = case("restore-fail");
        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        let plan = restore_plan(&c.saves, &c.logs, ID, &s(&c.game)).unwrap();
        // やめたら、退避も記録も残さない
        assert!(matches!(
            restore_saves(&plan, &c.saves, &c.logs, &|| true),
            Err(JobError::Cancelled)
        ));
        assert_eq!(save_backups(&c.saves, &c.logs).len(), 1);
        // 入れ替えの途中で置けないもの（同じ名前のフォルダ）があれば、元に戻す
        fs::create_dir_all(c.game.join(win("www\\save\\file2.rpgsave"))).unwrap();
        let Err(JobError::User(m)) = restore_saves(&plan, &c.saves, &c.logs, NO) else {
            panic!()
        };
        assert!(m.contains("元に戻しました"), "{m}");
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        assert_eq!(sub_dir_names(&c.game), ["www"]);
        assert_eq!(save_backups(&c.saves, &c.logs).len(), 1);

        // 戻せない相手・おかしな id は、始める前に断る
        let plan_err = |id: &str, t: &Path| restore_plan(&c.saves, &c.logs, id, &s(t)).unwrap_err();
        assert!(plan_err(ID, &c.d.join("ない")).contains("見つかりません"));
        fs::create_dir_all(c.d.join("空")).unwrap();
        assert!(plan_err(ID, &c.d.join("空")).contains("ゲームが見つかりません"));
        for id in ["", "..\\..\\x", "a\\b", "C:\\a\\b", "20261201-100000-000\\作品\\ない"] {
            restore_plan(&c.saves, &c.logs, id, &s(&c.game)).unwrap_err();
        }
        let _ = fs::remove_dir_all(&c.d);
    }

    /// 途中まで置いたセーブを消せないときは「元に戻した」と言わず、元のセーブの退避を残す
    #[test]
    fn keeps_the_backup_when_it_cannot_go_back() {
        let c = case("restore-stuck");
        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        let mut plan = restore_plan(&c.saves, &c.logs, ID, &s(&c.game)).unwrap();
        // file1 を置いたあと、file2 で止まるようにする（並びもそろえておく）
        plan.from.sort();
        plan.to.sort();
        fs::create_dir_all(c.game.join(win("www\\save\\file2.rpgsave"))).unwrap();
        // 置いたセーブ（中身が old）だけ消せない
        let remove = |p: &str| match fs::read_to_string(p) {
            Ok(t) if t.starts_with("old") => Err("使用中です".to_string()),
            _ => force_remove(p),
        };
        let Err(JobError::User(m)) = restore_saves_with(&plan, &c.saves, &c.logs, NO, &remove) else {
            panic!()
        };
        assert!(!m.contains("元に戻しました") && m.contains("元のセーブはここにあります"), "{m}");
        // 退避は一覧に残り、中身は入れ替える前のセーブ
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 2);
        let kept = c.saves.join(&list[0].id).join(win("www\\save\\file1.rpgsave"));
        assert_eq!(fs::read_to_string(kept).unwrap(), "now1");
        assert_eq!(sub_dir_names(&c.game), ["www"]);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn finds_the_place_in_the_game() {
        let d = temp_dir("restore-prefix");
        let root = s(&d);
        let g = |rels: &[&str]| guess_prefix(&rels.iter().map(|r| win(r)).collect::<Vec<_>>(), &root);
        // 戻す先に手がかりがなければ、よくある形で決める
        assert_eq!(g(&["save\\1.sav"]), "");
        assert_eq!(g(&["作品\\save\\1.sav"]), win("作品\\"));
        assert_eq!(g(&["作品\\www\\save\\1.rpgsave", "作品\\www\\save\\2.rpgsave"]), win("作品\\"));
        assert_eq!(g(&["Save01.rvdata2"]), "");
        assert_eq!(g(&["作品\\Save01.rvdata2"]), win("作品\\"));
        // 戻す先に同じ形のフォルダがあれば、それに合わせる
        fs::create_dir_all(d.join(win("content\\inner"))).unwrap();
        assert_eq!(g(&["作品\\content\\inner\\save\\1.sav"]), win("作品\\"));
        // 記録に本体の場所があれば、推さずにそれを使う
        let c = case("restore-logged");
        log(
            &c,
            "dedupe-1.json",
            json!({ "saveBackup": win(ID), "saveRoot": win("作品\\www\\") }),
        );
        let plan = restore_plan(&c.saves, &c.logs, ID, &s(&c.game)).unwrap();
        let mut to = plan.to.clone();
        to.sort();
        assert_eq!(to, [win("save\\file1.rpgsave"), win("save\\file2.rpgsave")]);
        let _ = fs::remove_dir_all(&c.d);
        let _ = fs::remove_dir_all(&d);
    }
}
