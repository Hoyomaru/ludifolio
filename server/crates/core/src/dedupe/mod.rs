// 重なった作品を片付ける処理（owned-dedupe.ps1 と、owned-identify.ps1 の Test-GameFolder）：ゲームの印・ゲームの本体の場所・
// 名前から番号と比べる名前を読む・組を作る・残すものを決める・セーブ探し（OwnedScan）・セーブを写す・ごみ箱が使えるか・
// 消し方・消した記録（Invoke-DedupeDelete）。画面の道順は tools.rs
// ゲームの印・セーブ探し・セーブを写すは saves.rs、名前を読む・組を作る・残すものを決めるは group.rs、
// ゲームのフォルダの外（AppData）のセーブの場所は outside.rs、Unity の PlayerPrefs（レジストリ）は prefs.rs、退避したセーブを戻すは restore.rs、
// 遊び終わったときの自動の退避は auto.rs にある。
// ここには、ごみ箱・消し方と、消す（組の型・消した記録）を置く。

mod auto;
mod cleanup;
mod group;
mod outside;
mod prefs;
mod restore;
mod saves;
pub use auto::*;
pub use cleanup::*;
pub use group::*;
pub use outside::*;
pub use restore::*;
pub use saves::*;

use crate::fsx;
use crate::owned::{self, Links, leaf};
use crate::pathsep::SEP;
use crate::rename::{join, safe_file_name, strip_prefix_ci};
use crate::title::ci_eq;
use chrono::Local;
use platform::sys;
use platform::sys::MetadataAttrs;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

// ---------- ごみ箱・消す ----------

/// ごみ箱に送れる場所か。UNC と、固定ドライブでないもの（USB メモリ・ネットワークのドライブなど）は false
pub fn recycle_available(path: &str) -> bool {
    let b = path.as_bytes();
    if path.is_empty() || path.starts_with('\\') || b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return false;
    }
    sys::drive_is_fixed(&format!("{}:\\", b[0] as char))
}

/// 消し方（パス, アーカイブか, ごみ箱へ送るか）
pub type Remover = dyn Fn(&str, bool, bool) -> Result<(), String> + Send + Sync;

/// Remove-Item -Recurse -Force（読み取り専用のファイルも消す。つなぎの先には入らない）
pub fn force_remove(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    let m = fs::symlink_metadata(p).map_err(|e| fsx::error_text(&e))?;
    let dir = m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0;
    let remove = || {
        if dir && !m.is_symlink() {
            fs::remove_dir_all(p)
        } else if dir {
            fs::remove_dir(p)
        } else {
            fs::remove_file(p)
        }
    };
    match remove() {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            clear_readonly(p);
            remove().map_err(|e| fsx::error_text(&e))
        }
        Err(e) => Err(fsx::error_text(&e)),
    }
}

fn clear_readonly(p: &Path) {
    let Ok(m) = fs::symlink_metadata(p) else { return };
    let mut perm = m.permissions();
    if perm.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        let _ = fs::set_permissions(p, perm);
    }
    if m.is_dir()
        && !m.is_symlink()
        && let Ok(rd) = fs::read_dir(p)
    {
        for e in rd.flatten() {
            clear_readonly(&e.path());
        }
    }
}

/// 既定の消し方：ごみ箱に送れるならごみ箱、そうでなければそのまま消す
pub fn default_remove(path: &str, _is_archive: bool, recycle: bool) -> Result<(), String> {
    if recycle {
        sys::recycle(path)?;
        if Path::new(path).exists() {
            return Err("ごみ箱へ送れませんでした".into());
        }
        Ok(())
    } else {
        force_remove(path)
    }
}

/// ごみ箱を使わない消し方（テスト用の -NoRecycle）
pub fn no_recycle_remove(path: &str, _is_archive: bool, _recycle: bool) -> Result<(), String> {
    force_remove(path)
}

// ---------- 消す（Invoke-DedupeDelete） ----------

/// 片付けの一覧の 1 行（New-DedupeItem）
#[derive(Debug, Clone)]
pub struct DedupeItem {
    pub path: String,
    /// フォルダの名前（アーカイブは拡張子を除く）
    pub name: String,
    pub is_archive: bool,
    /// 名前の番号（Get-WorkCode）
    pub code: String,
    /// 名前で比べる形（Get-WorkNameKey）
    pub name_key: String,
    /// 名前の版（Get-FolderVersion）
    pub version: String,
    /// 更新日時（読めなければ None＝.NET の DateTime.MinValue）
    pub modified: Option<SystemTime>,
    /// 大きさ（わからなければ -1）
    pub size: i64,
    pub can_recycle: bool,
    pub keep: bool,
    pub delete: bool,
    pub saves: Option<SaveInfo>,
}

impl DedupeItem {
    pub fn new(path: &str, is_archive: bool) -> DedupeItem {
        let leaf = leaf(path);
        let name = if is_archive {
            crate::identify::name_without_ext(leaf)
        } else {
            leaf
        }
        .to_string();
        DedupeItem {
            path: path.to_string(),
            code: crate::identify::work_code(&name),
            name_key: work_name_key(&name),
            version: crate::updates::folder_version(&name),
            modified: fs::symlink_metadata(path).and_then(|m| m.modified()).ok(),
            name,
            is_archive,
            size: -1,
            can_recycle: recycle_available(path),
            keep: false,
            delete: false,
            saves: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DedupeGroup {
    pub key: String,
    /// 'code'（番号の組）か 'name'（名前の組）
    pub how: String,
    pub items: Vec<DedupeItem>,
}

#[derive(Debug, Default)]
pub struct DeleteResult {
    /// 記録ファイル（消すものがなければ空）
    pub log: String,
    pub done: usize,
    pub freed: i64,
    /// 消せなかったもの（名前, 理由）
    pub failed: Vec<(String, String)>,
    pub saves_backed_up: usize,
    pub saves_copied: usize,
    pub save_backup_dir: String,
    /// 気をつけること（写さなかったセーブ・直せなかった記録など）
    pub notes: Vec<String>,
    /// 消したもの（パス, 残したほう）
    pub removed: Vec<(String, String)>,
    /// セーブを写した残すほう（大きさとセーブを数え直すもの）
    pub saves_added: Vec<String>,
}

/// links.json：消したところ（とその下）を指す same は残したほうへ付け替え、diff からは取り除く（大文字小文字は区別しない）
pub fn update_links_after_delete(links: &mut Links, deleted: &str, kept: &str) {
    let del = deleted.trim_end_matches(SEP);
    let under_dir = format!("{del}{SEP}");
    let under = |p: &str| ci_eq(p, del) || strip_prefix_ci(p, &under_dir).is_some();
    for (_, v) in links.same.iter_mut() {
        if under(v) {
            *v = kept.to_string();
        }
    }
    for (_, list) in links.diff.iter_mut() {
        list.retain(|p| !under(p));
    }
}

/// 退避先の名前の後ろの「 (2)」など
static NUMBERED_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r" \(\d+\)$").unwrap());

fn write_dedupe_log(path: &Path, entries: &[Value]) -> std::io::Result<()> {
    // 1 件消すたびに書き直すので、途中で止まっても記録が壊れないように差し替えで書く
    let text = serde_json::to_string_pretty(&json!({ "entries": entries })).map_err(std::io::Error::other)?;
    fsx::write_text_safely(path, &text)
}

/// 消す前に、もう一度セーブを数える。Err は消してはいけない理由（中に開けない場所がある・セーブが多すぎる）
fn saves_before_delete(path: &str, is_archive: bool) -> Result<Option<SaveInfo>, String> {
    let scan = if is_archive { Scan::default() } else { scan_of(path) };
    if let Some(place) = &scan.unreadable {
        return Err(format!(
            "中に開けない場所（{place}）があり、セーブがあるか確かめられないので、消しませんでした"
        ));
    }
    let saves = save_info(&scan);
    if saves.as_ref().is_some_and(|s| s.too_big) {
        return Err("セーブらしいものが 1 GB を超える（か多すぎる）ので、消しませんでした。中を確かめてから手で消してください".into());
    }
    Ok(saves)
}

/// セーブの退避先：run\組の名前\消すものの名前（もうあれば「 (2)」などを付ける）
fn backup_place(run: &str, group: &str, path: &str) -> String {
    let mut dest = join(&join(run, &safe_file_name(group)), leaf(path));
    let mut n = 2;
    while Path::new(&dest).exists() {
        dest = format!("{} ({n})", NUMBERED_RE.replace(&dest, ""));
        n += 1;
    }
    dest
}

#[derive(Clone)]
struct Todo<'a> {
    item: &'a DedupeItem,
    kept: String,
    group_key: String,
    saves: Option<SaveInfo>,
    copy_from: bool,
}

/// 組の中で、セーブの写し先・記録の付け替え先にする「残すもの」（全部を消すときは None）。
/// 一覧で残すと決めたもの（keep）がそのまま残るならそれ。利用者がそれを消すほうにしたときは、残るものの中から同じ決まりで選び直す
fn kept_item(group: &DedupeGroup) -> Option<DedupeItem> {
    let rest: Vec<DedupeItem> = group.items.iter().filter(|i| !i.delete).cloned().collect();
    if let Some(k) = rest.iter().find(|i| i.keep) {
        return Some(k.clone());
    }
    let mut left = DedupeGroup {
        items: rest,
        ..group.clone()
    };
    set_default_keep(&mut left);
    left.items.into_iter().find(|i| i.keep)
}

/// delete のものを消す。組ごとに、残すもの（kept_item）が今もあるか確かめ、なければその組は消さない。
/// 1 つ消す直前にも、残すものがあるかをもう一度確かめる。
/// 消す前に記録ファイル（log_dir\dedupe-日時.json）に全件を書き、1 件ごとに done を書き足す。
/// Err になるのは、まだ何も消していないときだけ。消したあとで記録や links.json を書けなければ notes で知らせる。
/// links.json があれば、先に同じ名前の .links.json に写し、消せたものだけ直す。
/// セーブ（消すときにもう一度数える）：
///   ・セーブのあるものは、消す前に save_backup_dir\<日時>\<組の名前>\<消すものの名前>\ へ写す（退避）。退避できなければ消さない。
///     save_backup_dir がないときや、セーブが 1 GB を超えるときも消さない。
///     中に開けない場所があるときも、セーブを見落とすかもしれないので消さない
///   ・save_mode が "copy" なら、組の中でセーブを最後に書いたのが一番新しいものから、残すほうへ写す（ゲームの本体の位置をそろえる）。
///     残すほうがアーカイブのとき・残すほうにもうセーブがあるときは写さない
pub fn dedupe_delete(
    groups: &[DedupeGroup],
    log_dir: &Path,
    links_path: Option<&Path>,
    remover: &Remover,
    save_mode: &str,
    save_backup_dir: Option<&Path>,
) -> std::io::Result<DeleteResult> {
    let mut out = DeleteResult::default();
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let save_run = save_backup_dir.map(|d| d.join(&stamp).to_string_lossy().into_owned());
    let mut todo: Vec<Todo> = Vec::new();
    for g in groups {
        let dels: Vec<&DedupeItem> = g.items.iter().filter(|i| i.delete).collect();
        if dels.is_empty() {
            continue;
        }
        let Some(keep) = kept_item(g).filter(|k| Path::new(&k.path).exists()) else {
            out.failed
                .push((g.key.clone(), "残すものが見つからないので、この組は消しませんでした".into()));
            continue;
        };
        let keep_id = sys::file_identity(&keep.path);
        let mut mine: Vec<Todo> = Vec::new();
        for d in dels {
            let name = leaf(&d.path).to_string();
            let del_id = sys::file_identity(&d.path);
            if !keep_id.is_empty() && del_id == keep_id {
                out.failed
                    .push((name, "残すものと同じ場所を別の道すじで見ているので、消しませんでした".into()));
                continue;
            }
            if (keep_id.is_empty() || del_id.is_empty()) && !d.can_recycle {
                out.failed.push((
                    name,
                    "残すものと同じ場所かどうか確かめられず、ごみ箱も使えない場所なので、消しませんでした".into(),
                ));
                continue;
            }
            let saves = match saves_before_delete(&d.path, d.is_archive) {
                Ok(s) => s,
                Err(why) => {
                    out.failed.push((name, why));
                    continue;
                }
            };
            if saves.is_some() && save_run.is_none() {
                out.failed.push((name, "セーブを退避する場所がないので、消しませんでした".into()));
                continue;
            }
            mine.push(Todo {
                item: d,
                kept: keep.path.clone(),
                group_key: g.key.clone(),
                saves,
                copy_from: false,
            });
        }
        // 残すほうへ写すのは、セーブを最後に書いたのが一番新しいもの 1 つだけ
        if save_mode.eq_ignore_ascii_case("copy") && mine.iter().any(|t| t.saves.is_some()) {
            let kept_scan = scan_of(&keep.path);
            if keep.is_archive {
                out.notes.push(format!(
                    "「{}」は残すほうがアーカイブなので、セーブは写さずに退避だけしました。",
                    g.key
                ));
            } else if kept_scan.unreadable.is_some() {
                out.notes.push(format!(
                    "「{}」は残すほうに開けない場所があり、セーブがあるか確かめられないので、写さずに退避だけしました。",
                    g.key
                ));
            } else if save_info(&kept_scan).is_some() {
                out.notes.push(format!(
                    "「{}」は残すほうにもセーブがあるので、写さずに退避だけしました（混ぜると、片方のセーブが見えなくなることがあるため）。",
                    g.key
                ));
            } else {
                let mut src: Option<usize> = None;
                for (i, t) in mine.iter().enumerate() {
                    let Some(s) = &t.saves else { continue };
                    if src.is_none_or(|j| s.latest > mine[j].saves.as_ref().and_then(|x| x.latest)) {
                        src = Some(i);
                    }
                }
                if let Some(i) = src {
                    mine[i].copy_from = true;
                }
            }
        }
        todo.extend(mine);
    }
    if todo.is_empty() {
        return Ok(out);
    }
    // 入れ子になったものがあっても困らないよう、深い方から消す
    crate::values::ps_sort(&mut todo, &|a, b| {
        b.item.path.split(SEP).count().cmp(&a.item.path.split(SEP).count())
    });
    fs::create_dir_all(log_dir)?;
    let log = log_dir.join(format!("dedupe-{stamp}.json"));
    if let Some(lp) = links_path.filter(|p| p.exists()) {
        fs::copy(lp, log.with_extension("links.json"))?;
    }
    let mut entries: Vec<Value> = todo
        .iter()
        .map(|t| {
            json!({ "path": t.item.path, "size": t.item.size, "recycle": t.item.can_recycle, "kept": t.kept,
                    "done": false, "saveBackup": "", "saveRoot": "", "savesCopied": 0 })
        })
        .collect();
    write_dedupe_log(&log, &entries)?;
    let mut log_error = None;
    for (i, t) in todo.iter().enumerate() {
        let it = t.item;
        // 始めるときに見てから時間がたっている（前の分を消していた）ので、残すほうがまだあるかを、消すたびに確かめる
        let kept_exists = || -> Result<(), String> {
            if Path::new(&t.kept).exists() {
                Ok(())
            } else {
                Err("残すものが見つからなくなったので、消しませんでした".into())
            }
        };
        let r = (|| -> Result<(), String> {
            // セーブを写す前にも見る（写すと、残すほうのフォルダができてしまう）
            kept_exists()?;
            if let (Some(saves), Some(run)) = (&t.saves, &save_run) {
                let dest = backup_place(run, &t.group_key, &it.path);
                copy_save_files(&it.path, &saves.files, &dest, None)
                    .map_err(|e| format!("セーブを退避できなかったので、消しませんでした（{e}）"))?;
                entries[i]["saveBackup"] = json!(dest);
                entries[i]["saveRoot"] = json!(root_prefix(&it.path));
                out.saves_backed_up += 1;
                if t.copy_from {
                    let rels = save_target_rels(&it.path, &saves.files, &t.kept);
                    match copy_save_files(&it.path, &saves.files, &t.kept, Some(&rels)) {
                        Ok((c, skipped)) => {
                            entries[i]["savesCopied"] = json!(c);
                            out.saves_copied += c;
                            if c > 0 && !out.saves_added.contains(&t.kept) {
                                out.saves_added.push(t.kept.clone());
                            }
                            if skipped > 0 {
                                out.notes.push(format!(
                                    "「{}」のセーブのうち {skipped} 個は、残すほうに同じ名前のものがあったので写していません（退避先にあります）。",
                                    t.group_key
                                ));
                            }
                        }
                        Err(e) => out.notes.push(format!(
                            "「{}」のセーブを残すほうへ写せませんでした（{e}）。退避先にあります。",
                            t.group_key
                        )),
                    }
                }
                write_dedupe_log(&log, &entries).map_err(|e| fsx::error_text(&e))?;
            }
            kept_exists()?;
            remover(&it.path, it.is_archive, it.can_recycle)?;
            entries[i]["done"] = json!(true);
            out.done += 1;
            if it.size > 0 {
                out.freed += it.size;
            }
            out.removed.push((it.path.clone(), t.kept.clone()));
            // もう消したので、記録を書けなくても失敗にはしない（次に書けたときに、まとめて書かれる）
            log_error = write_dedupe_log(&log, &entries).err();
            Ok(())
        })();
        if let Err(e) = r {
            out.failed.push((leaf(&it.path).to_string(), e));
        }
    }
    if let Some(e) = log_error {
        out.notes.push(format!(
            "消した記録を最後まで書けませんでした（{}）。記録に「消した」と付いていないものがあります。",
            fsx::error_text(&e)
        ));
    }
    // 消している間に画面で覚えた対応を消さないよう、保存の直前に読み直して、消した分だけ直す
    if out.done > 0
        && let Some(lp) = links_path
    {
        let r = owned::update_links(lp, |l| {
            for (d, k) in &out.removed {
                update_links_after_delete(l, d, k);
            }
        });
        if let Err(e) = r {
            out.notes.push(owned::links_not_updated(&e));
        }
    }
    out.log = log.to_string_lossy().into_owned();
    if out.saves_backed_up > 0 {
        out.save_backup_dir = save_run.unwrap_or_default();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{temp_dir, win};

    fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(win(rel));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn game_folder_and_root() {
        let d = temp_dir("dedupe-game");
        put(&d, "a\\Game.exe", "x");
        put(&d, "b\\inner\\www\\index.html", "x");
        put(&d, "c\\readme.txt", "x");
        put(&d, "e\\Foo_Data\\x.bin", "x");
        put(&d, "f\\save\\www\\x", "x");
        let s = |p: &str| d.join(win(p)).to_string_lossy().into_owned();
        assert!(is_game_folder(&s("a")));
        assert!(!is_game_folder(&s("b")));
        assert!(is_game_folder(&s("b\\inner")));
        assert!(!is_game_folder(&s("c")));
        assert!(is_game_folder(&s("e")));
        assert!(!is_game_folder(&s("nai")));
        assert_eq!(game_root(&s("b")), s("b\\inner"));
        assert_eq!(game_root(&s("c")), s("c"));
        // セーブのフォルダの中は本体として見ない
        assert_eq!(game_root(&s("f")), s("f"));
    }

    #[test]
    fn scan_and_saves() {
        let d = temp_dir("dedupe-scan");
        put(&d, "w\\Game.exe", "12345");
        put(&d, "w\\www\\save\\file1.rpgsave", "ab");
        put(&d, "w\\www\\save\\config.json", "abc");
        put(&d, "w\\Save01.rvdata2", "a");
        put(&d, "w\\x.SAV", "a");
        put(&d, "w\\notes.txt", "a");
        let w = d.join("w").to_string_lossy().into_owned();
        let sc = scan_of(&w);
        assert_eq!(sc.size, 5 + 2 + 3 + 1 + 1 + 1);
        let mut rels: Vec<&str> = sc.saves.iter().map(|f| f.rel.as_str()).collect();
        rels.sort();
        assert_eq!(
            rels,
            ["Save01.rvdata2", "www\\save\\config.json", "www\\save\\file1.rpgsave", "x.SAV"].map(win)
        );
        let info = save_info(&sc).unwrap();
        assert_eq!(info.count, 4);
        assert_eq!(info.bytes, 7);
        assert!(!info.too_big);
        assert!(info.latest.is_some());
        assert!(saves_of(&d.join(win("w\\Game.exe")).to_string_lossy()).is_none());
        assert!(save_info(&Scan::default()).is_none());
    }

    #[test]
    fn copy_and_target_rels() {
        let d = temp_dir("dedupe-copy");
        put(&d, "old\\Game\\Game.exe", "o");
        put(&d, "old\\Game\\www\\save\\file1.rpgsave", "save!");
        put(&d, "old\\outside.sav", "s");
        put(&d, "new\\Game.exe", "n");
        let s = |p: &str| d.join(win(p)).to_string_lossy().into_owned();
        let rels = vec![win("Game\\www\\save\\file1.rpgsave"), "outside.sav".to_string()];
        let target = save_target_rels(&s("old"), &rels, &s("new"));
        assert_eq!(target, [win("www\\save\\file1.rpgsave"), "outside.sav".to_string()]);
        assert_eq!(copy_save_files(&s("old"), &rels, &s("new"), Some(&target)), Ok((2, 0)));
        assert_eq!(fs::read_to_string(d.join(win("new\\www\\save\\file1.rpgsave"))).unwrap(), "save!");
        // もうあるものは飛ばす
        assert_eq!(copy_save_files(&s("old"), &rels, &s("new"), Some(&target)), Ok((0, 2)));
        assert!(copy_save_files(&s("old"), &["nai.sav".to_string()], &s("new"), None).is_err());
    }

    #[test]
    fn versions_with_a_leading_zero() {
        let c = compare_work_version;
        assert_eq!(
            (c("1.10", "1.9"), c("1.2", "1.2.0"), c("1.02", "1.02")),
            (Some(1), Some(0), Some(0))
        );
        // 数で見ても小数で見ても同じなら比べる
        assert_eq!(
            (c("1.02", "1.10"), c("1.03", "1.02"), c("1.0", "1.01")),
            (Some(-1), Some(1), Some(-1))
        );
        // 見方で変わるものは比べられない
        assert_eq!((c("1.02", "1.1"), c("1.1", "1.02"), c("1.02", "1.2")), (None, None, None));
        // 比べられない組には、最初から「消す」を付けない
        let mut g = DedupeGroup {
            key: "RJ01000001".into(),
            how: "code".into(),
            items: ["RJ01000001 架空の旅 v1.02", "RJ01000001 架空の旅 v1.1"]
                .iter()
                .map(|n| DedupeItem::new(&win(&format!("D:\\G\\{n}")), false))
                .collect(),
        };
        set_default_keep(&mut g);
        assert!(g.items.iter().all(|i| !i.delete));
    }

    #[test]
    fn recycle_places() {
        assert!(!recycle_available(""));
        assert!(!recycle_available("\\\\server\\share\\x"));
        assert!(!recycle_available("relative\\x"));
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        assert!(recycle_available(&format!("{sys}\\Windows")));
    }

    #[test]
    fn links_after_delete() {
        let mut l = Links {
            same: vec![("RJ1".into(), win("D:\\G\\Old\\sub")), ("RJ2".into(), win("D:\\G\\Other"))],
            diff: vec![("RJ3".into(), vec![win("d:\\g\\old"), win("D:\\G\\Oldish")])],
        };
        update_links_after_delete(&mut l, &win("D:\\G\\Old\\"), &win("D:\\G\\New"));
        assert_eq!(l.same[0].1, win("D:\\G\\New"));
        assert_eq!(l.same[1].1, win("D:\\G\\Other"));
        assert_eq!(l.diff[0].1, [win("D:\\G\\Oldish")]);
    }

    #[test]
    fn delete_with_save_backup() {
        let d = temp_dir("dedupe-delete");
        put(&d, "G\\new\\Game.exe", "n");
        put(&d, "G\\old\\Game.exe", "o");
        put(&d, "G\\old\\www\\save\\file1.rpgsave", "old-save");
        put(&d, "G\\old\\readonly.txt", "r");
        let ro = d.join(win("G\\old\\readonly.txt"));
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();
        let s = |p: &str| d.join(win(p)).to_string_lossy().into_owned();
        let links = d.join("links.json");
        owned::save_links(
            &links,
            &Links {
                same: vec![("RJ01000001".into(), s("G\\old"))],
                diff: vec![],
            },
        )
        .unwrap();
        let mut del = DedupeItem::new(&s("G\\old"), false);
        del.delete = true;
        del.size = 10;
        let g = DedupeGroup {
            key: "作品".into(),
            items: vec![DedupeItem::new(&s("G\\new"), false), del],
            ..Default::default()
        };
        let r = dedupe_delete(
            &[g],
            &d.join("logs"),
            Some(&links),
            &no_recycle_remove,
            "copy",
            Some(&d.join("save-backups")),
        )
        .unwrap();
        assert_eq!(r.done, 1, "{:?}", r.failed);
        assert_eq!(r.freed, 10);
        assert_eq!(r.saves_backed_up, 1);
        assert_eq!(r.saves_copied, 1);
        assert!(!Path::new(&s("G\\old")).exists());
        assert_eq!(
            fs::read_to_string(d.join(win("G\\new\\www\\save\\file1.rpgsave"))).unwrap(),
            "old-save"
        );
        let backup = Path::new(&r.save_backup_dir).join(win("作品\\old\\www\\save\\file1.rpgsave"));
        assert_eq!(fs::read_to_string(backup).unwrap(), "old-save");
        assert_eq!(owned::read_links(&links).unwrap().same[0].1, s("G\\new"));
        let log: Value = serde_json::from_str(&fs::read_to_string(&r.log).unwrap()).unwrap();
        assert_eq!(log["entries"][0]["done"], true);
        assert_eq!(log["entries"][0]["savesCopied"], 1);
        assert!(Path::new(&r.log).with_extension("links.json").exists());
    }

    fn pair(key: &str, keep: &str, del: &str) -> DedupeGroup {
        let mut del = DedupeItem::new(del, false);
        del.delete = true;
        DedupeGroup {
            key: key.into(),
            items: vec![DedupeItem::new(keep, false), del],
            ..Default::default()
        }
    }

    /// 3 つ以上の組で一部だけを消すとき、セーブと記録は、並びの先頭でなく「残すと決めたもの」へまとめる
    #[test]
    fn delete_uses_the_chosen_keep_in_a_group_of_three() {
        let d = temp_dir("dedupe-three");
        for p in ["v1.0", "v1.1", "v1.2"] {
            put(&d, &format!("RJ01000001 架空の旅 {p}\\Game.exe"), "x");
        }
        put(&d, "RJ01000001 架空の旅 v1.1\\save\\1.sav", "s");
        let s = |v: &str| d.join(format!("RJ01000001 架空の旅 {v}")).to_string_lossy().into_owned();
        let mut g = DedupeGroup {
            key: "RJ01000001".into(),
            how: "code".into(),
            items: ["v1.0", "v1.1", "v1.2"].iter().map(|v| DedupeItem::new(&s(v), false)).collect(),
        };
        set_default_keep(&mut g);
        assert!(g.items[2].keep);
        let choose = |del: &[usize]| {
            let mut g = g.clone();
            for (i, it) in g.items.iter_mut().enumerate() {
                it.delete = del.contains(&i);
            }
            g
        };
        // 残すと決めたものを消すほうにしたら、残るものの中から選び直す（並びの先頭ではなく、新しい版）
        assert_eq!(kept_item(&choose(&[2])).unwrap().path, s("v1.1"));
        assert!(kept_item(&choose(&[0, 1, 2])).is_none());

        // v1.0 も残し、v1.1 だけを消す
        let r = dedupe_delete(
            &[choose(&[1])],
            &d.join("logs"),
            None,
            &no_recycle_remove,
            "copy",
            Some(&d.join("backup")),
        )
        .unwrap();
        assert_eq!(r.removed, [(s("v1.1"), s("v1.2"))], "{:?}", r.failed);
        assert!(Path::new(&s("v1.2")).join(win("save\\1.sav")).exists());
        assert!(!Path::new(&s("v1.0")).join("save").exists());
    }

    /// 前の組を消している間に残すほうがなくなったら、もう一方は消さない（両方なくさない）
    #[test]
    fn delete_checks_kept_each_time() {
        let d = temp_dir("dedupe-kept-gone");
        // 深い方から消すので、a1 が先になる
        for p in ["in\\a1", "a2", "b1", "b2"] {
            put(&d, &format!("{p}\\Game.exe"), "x");
        }
        put(&d, "b1\\save\\1.sav", "s");
        let s = |p: &str| d.join(win(p)).to_string_lossy().into_owned();
        let gone = d.join("b2");
        let remover = move |p: &str, a: bool, r: bool| {
            if p.ends_with("a1") {
                fs::remove_dir_all(&gone).unwrap();
            }
            no_recycle_remove(p, a, r)
        };
        let groups = [pair("a", &s("a2"), &s("in\\a1")), pair("b", &s("b2"), &s("b1"))];
        let r = dedupe_delete(&groups, &d.join("logs"), None, &remover, "copy", Some(&d.join("backup"))).unwrap();
        assert_eq!(r.done, 1);
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].1.contains("残すものが見つからなくなった"), "{:?}", r.failed);
        assert!(d.join(win("b1\\save\\1.sav")).exists());
        // セーブを写して、残すほうのフォルダを作ってしまわない
        assert!(!d.join("b2").exists());
    }

    /// 読み取り専用のセーブも退避して写せる（日時も合う）
    #[test]
    fn delete_with_readonly_save() {
        let d = temp_dir("dedupe-readonly");
        put(&d, "new\\Game.exe", "n");
        put(&d, "old\\Game.exe", "o");
        put(&d, "old\\save\\1.sav", "s");
        let s = |p: &str| d.join(win(p)).to_string_lossy().into_owned();
        let sav = d.join(win("old\\save\\1.sav"));
        let mut p = fs::metadata(&sav).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&sav, p).unwrap();
        #[cfg(windows)]
        let at = fs::metadata(&sav).unwrap().modified().unwrap();
        let r = dedupe_delete(
            &[pair("k", &s("new"), &s("old"))],
            &d.join("logs"),
            None,
            &no_recycle_remove,
            "copy",
            Some(&d.join("backup")),
        )
        .unwrap();
        assert_eq!((r.done, r.saves_backed_up, r.saves_copied), (1, 1, 1), "{:?}", r.failed);
        let copied = d.join(win("new\\save\\1.sav"));
        assert_eq!(fs::read_to_string(&copied).unwrap(), "s");
        #[cfg(windows)]
        assert_eq!(fs::metadata(&copied).unwrap().modified().unwrap(), at);
    }

    /// 開けない場所があれば、セーブを見落とすかもしれないので消さない
    #[cfg(windows)]
    #[test]
    fn delete_refuses_unreadable_place() {
        let d = temp_dir("dedupe-unreadable");
        put(&d, "new\\Game.exe", "n");
        put(&d, "old\\Game.exe", "o");
        put(&d, "old\\save\\1.sav", "s");
        let s = |p: &str| d.join(p).to_string_lossy().into_owned();
        let me = std::env::var("USERNAME").unwrap();
        let icacls = |args: &[&str]| {
            let o = std::process::Command::new("icacls")
                .arg(d.join("old\\save"))
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        icacls(&["/deny", &format!("{me}:(RD)")]);
        let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c = called.clone();
        let remover = move |_: &str, _: bool, _: bool| {
            c.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            dedupe_delete(
                &[pair("k", &s("new"), &s("old"))],
                &d.join("logs"),
                None,
                &remover,
                "copy",
                Some(&d.join("backup")),
            )
        }));
        icacls(&["/remove:d", &me]);
        let r = r.unwrap().unwrap();
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(r.done, 0);
        assert!(r.failed[0].1.contains("開けない場所（save）"), "{:?}", r.failed);
    }

    #[test]
    fn delete_refuses() {
        let d = temp_dir("dedupe-refuse");
        put(&d, "a\\Game.exe", "a");
        put(&d, "b\\save\\x", "s");
        let s = |p: &str| d.join(win(p)).to_string_lossy().into_owned();
        let item = |p: &str, delete: bool| DedupeItem {
            delete,
            ..DedupeItem::new(&s(p), false)
        };
        // 残すものがない・同じ実体・セーブの退避先がない
        let groups = [
            DedupeGroup {
                key: "g1".into(),
                items: vec![item("nai", false), item("a", true)],
                ..Default::default()
            },
            DedupeGroup {
                key: "g2".into(),
                items: vec![item("a", false), item("a", true)],
                ..Default::default()
            },
            DedupeGroup {
                key: "g3".into(),
                items: vec![item("a", false), item("b", true)],
                ..Default::default()
            },
        ];
        let r = dedupe_delete(&groups, &d.join("logs"), None, &no_recycle_remove, "copy", None).unwrap();
        assert_eq!(r.done, 0);
        assert_eq!(r.log, "");
        let why: Vec<&str> = r.failed.iter().map(|f| f.1.as_str()).collect();
        assert!(why[0].contains("残すものが見つからない"));
        assert!(why[1].contains("同じ場所を別の道すじ"));
        assert!(why[2].contains("退避する場所がない"));
        assert!(Path::new(&s("a")).exists() && Path::new(&s("b")).exists());
    }
}
