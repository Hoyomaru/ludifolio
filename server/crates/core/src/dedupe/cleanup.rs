// 遊び終わった作品を片付ける：残すものなしで消す（重なった作品の dedupe_delete は、組の中で 1 つを必ず残す）。
// セーブのあるものは、消す前に退避する。退避できない・中に開けない場所があるものは消さない。
// 消す前に記録（log_dir\remove-日時.json）に全件を書き、1 件ごとに done を書き足す

use super::{DedupeItem, Remover, backup_place, copy_save_files, root_prefix, saves_before_delete, write_dedupe_log};
use crate::fsx;
use crate::owned::{self, Links, leaf};
use crate::pathsep::SEP;
use crate::title::ci_eq;
use chrono::Local;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

#[derive(Debug, Default)]
pub struct RemoveResult {
    /// 記録ファイル（消すものがなければ空）
    pub log: String,
    /// 消したもの（パス）
    pub removed: Vec<String>,
    pub freed: i64,
    /// 消せなかったもの（名前, 理由）
    pub failed: Vec<(String, String)>,
    pub saves_backed_up: usize,
    pub save_backup_dir: String,
    pub notes: Vec<String>,
}

/// links.json から、消したところ（とその中）を指すものを取り除く
fn forget_links(links: &mut Links, deleted: &str) {
    let under = |p: &str| crate::rename::same_or_under(p, deleted);
    links.same.retain(|(_, p)| !under(p));
    for (_, list) in links.diff.iter_mut() {
        list.retain(|p| !under(p));
    }
}

/// items を消す。cancelled は 1 つ消すごとに見る（やめても、消した分はそのまま）。
/// Err になるのは、まだ何も消していないとき（記録を書けない）だけ
pub fn remove_works(
    items: &[DedupeItem],
    log_dir: &Path,
    links_path: Option<&Path>,
    remover: &Remover,
    save_backup_dir: &Path,
    step: &mut dyn FnMut(usize) -> bool,
) -> std::io::Result<RemoveResult> {
    let mut out = RemoveResult::default();
    // 入れ子になったものがあっても困らないよう、深い方から消す
    let mut todo: Vec<&DedupeItem> = items.iter().collect();
    todo.sort_by_key(|i| std::cmp::Reverse(i.path.split(SEP).count()));
    if todo.is_empty() {
        return Ok(out);
    }
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let run = save_backup_dir.join(&stamp).to_string_lossy().into_owned();
    fs::create_dir_all(log_dir)?;
    let log = log_dir.join(format!("remove-{stamp}.json"));
    if let Some(lp) = links_path.filter(|p| p.exists()) {
        fs::copy(lp, log.with_extension("links.json"))?;
    }
    let mut entries: Vec<Value> = todo
        .iter()
        .map(|i| json!({ "path": i.path, "size": i.size, "recycle": i.can_recycle, "kept": "", "done": false, "saveBackup": "", "saveRoot": "" }))
        .collect();
    write_dedupe_log(&log, &entries)?;
    let mut log_error = None;
    for (n, it) in todo.iter().enumerate() {
        if !step(n) {
            out.notes
                .push(format!("やめたので、残りの {} 作品は消していません。", todo.len() - n));
            break;
        }
        let r = (|| -> Result<(), String> {
            if !Path::new(&it.path).exists() {
                return Err("見つかりません（もう消したか、動かした）".into());
            }
            if let Some(saves) = saves_before_delete(&it.path, it.is_archive)? {
                let dest = backup_place(&run, leaf(&it.path), &it.path);
                copy_save_files(&it.path, &saves.files, &dest, None)
                    .map_err(|e| format!("セーブを退避できなかったので、消しませんでした（{e}）"))?;
                entries[n]["saveBackup"] = json!(dest);
                entries[n]["saveRoot"] = json!(root_prefix(&it.path));
                out.saves_backed_up += 1;
                write_dedupe_log(&log, &entries).map_err(|e| fsx::error_text(&e))?;
            }
            remover(&it.path, it.is_archive, it.can_recycle)
        })();
        match r {
            Ok(()) => {
                entries[n]["done"] = json!(true);
                out.freed += it.size.max(0);
                out.removed.push(it.path.clone());
                // もう消したので、記録を書けなくても失敗にはしない（次に書けたときに、まとめて書かれる）
                log_error = write_dedupe_log(&log, &entries).err();
            }
            Err(e) => out.failed.push((leaf(&it.path).to_string(), e)),
        }
    }
    if let Some(e) = log_error {
        out.notes.push(format!(
            "消した記録を最後まで書けませんでした（{}）。記録に「消した」と付いていないものがあります。",
            fsx::error_text(&e)
        ));
    }
    if !out.removed.is_empty()
        && let Some(lp) = links_path
        && let Ok(l) = owned::read_links(lp)
        && points_into(&l, &out.removed)
        && let Err(e) = owned::update_links(lp, |l| out.removed.iter().for_each(|p| forget_links(l, p)))
    {
        out.notes.push(owned::links_not_updated(&e));
    }
    out.log = log.to_string_lossy().into_owned();
    if out.saves_backed_up > 0 {
        out.save_backup_dir = run;
    }
    Ok(out)
}

/// 消したところを指す対応があるか（なければ links.json を書き直さない）
fn points_into(l: &Links, removed: &[String]) -> bool {
    let hit = |p: &str| removed.iter().any(|r| ci_eq(p, r) || crate::rename::same_or_under(p, r));
    l.same.iter().any(|(_, p)| hit(p)) || l.diff.iter().any(|(_, v)| v.iter().any(|p| hit(p)))
}

#[cfg(test)]
mod tests {
    use super::super::{no_recycle_remove, save_backups};
    use super::*;
    use crate::testutil::{temp_dir, win};

    #[test]
    fn removes_after_backing_up_saves() {
        let d = temp_dir("cleanup");
        let put = |rel: &str, text: &str| {
            let p = d.join(win(rel));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        put("G\\a\\Game.exe", "x");
        put("G\\a\\save\\1.sav", "a-save");
        put("G\\b\\Game.exe", "x");
        put("G\\c\\Game.exe", "x");
        let s = |p: &str| d.join(win(p)).to_string_lossy().into_owned();
        let links = d.join("links.json");
        owned::save_links(
            &links,
            &Links {
                same: vec![("RJ01000001".into(), s("G\\a")), ("RJ01000002".into(), s("G\\c"))],
                diff: vec![],
            },
        )
        .unwrap();
        let items: Vec<DedupeItem> = ["G\\a", "G\\b", "G\\c", "G\\ない"]
            .iter()
            .map(|p| DedupeItem {
                size: 10,
                ..DedupeItem::new(&s(p), false)
            })
            .collect();
        // 3 つ目でやめる
        let r = remove_works(
            &[items[0].clone(), items[3].clone(), items[2].clone()],
            &d.join("logs"),
            Some(&links),
            &no_recycle_remove,
            &d.join("save-backups"),
            &mut |n| n < 2,
        )
        .unwrap();
        assert_eq!((r.removed.clone(), r.freed, r.saves_backed_up), (vec![s("G\\a")], 10, 1));
        assert_eq!(r.failed.len(), 1);
        assert!(r.notes[0].contains("残りの 1 作品"), "{:?}", r.notes);
        assert!(!Path::new(&s("G\\a")).exists() && Path::new(&s("G\\c")).exists());
        // 消したものを指す対応だけを忘れる
        let l = owned::read_links(&links).unwrap();
        assert_eq!(l.same, [("RJ01000002".to_string(), s("G\\c"))]);
        // 退避したセーブは一覧に出る（戻す先はわからないので、選んでもらう）
        let b = save_backups(&d.join("save-backups"), &d.join("logs"));
        assert_eq!((b.len(), b[0].name.as_str(), b[0].target.as_deref()), (1, "a", None));
        let _ = fs::remove_dir_all(&d);
    }
}
