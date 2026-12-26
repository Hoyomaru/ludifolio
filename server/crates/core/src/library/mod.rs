// ライブラリ（持っている作品の一覧・起動・表紙・印とメモ）。owned-library.ps1 の目録・印とメモ・起動・画面に渡す形・
// 名前を変えた・消したあとの書き換えと、owned-web-library.ps1 の道順。
// 目録は library.json、印とメモと起動する exe は library-notes.json、表紙は covers\ に置く
// 印とメモは notes.rs、起動は launch.rs、画面に渡す形は view.rs にある。
// ここには、日付の読み書き・目録と、名前を変えた・消したあとの書き換えを置く。

mod launch;
mod notes;
mod view;
pub use launch::*;
pub use notes::*;
pub use view::*;

use crate::dedupe::{self, SaveInfo, UserDirs};
use crate::fsx;
use crate::identify::{InsideVersion, inside_version, version_from_label, work_code, work_units};
use crate::owned::{Candidates, leaf};
use crate::pathsep::SEP;
use crate::rename::strip_prefix_ci;
use crate::settings::read_saved;
use crate::title::{ci_eq, ci_key, upper_invariant};
use crate::updates::{self, folder_version};
use crate::values::{get_ci, items, ps_string, truthy};
use chrono::{DateTime, Local, NaiveDateTime};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

const DATE_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

fn date_text(d: Option<NaiveDateTime>) -> Value {
    d.map_or(Value::Null, |d| json!(date_str(d)))
}

fn date_str(d: NaiveDateTime) -> String {
    d.format(DATE_FORMAT).to_string()
}

pub fn now_text() -> String {
    Local::now().format(DATE_FORMAT).to_string()
}

/// [datetime]::Parse（InvariantCulture）のうち、目録に書く形（'s'）と小数つき・空白区切り。読めなければ None（DateTime.MinValue）
fn parse_date(v: &Value) -> Option<NaiveDateTime> {
    if !truthy(v) {
        return None;
    }
    let s = ps_string(v);
    let s = s.trim();
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y/%m/%d %H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .filter(|d| d.and_utc().timestamp() > -62_135_596_800)
}

fn to_local(t: std::time::SystemTime) -> NaiveDateTime {
    DateTime::<Local>::from(t).naive_local()
}

/// フォルダかファイルがあるか
fn exists(p: &str) -> bool {
    !p.is_empty() && Path::new(p).exists()
}

// ---------- 1. 目録 ----------

#[derive(Debug, Clone, PartialEq)]
pub struct ItemSaves {
    pub count: i64,
    pub bytes: i64,
    pub latest: Option<NaiveDateTime>,
}

/// 目録の 1 行
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub code: String,
    /// フォルダ名から読んだ版（なければ空。画面に出す・比べるのは best_version）
    pub version: String,
    /// フォルダ名に版がない作品の、中から読んだ版
    pub inside: Option<InsideVersion>,
    pub is_archive: bool,
    /// まだ数えていなければ -1
    pub size: i64,
    pub modified: Option<NaiveDateTime>,
    /// 作品のフォルダの中のセーブ
    pub saves: Option<ItemSaves>,
    /// ゲームのフォルダの外（AppData）の保存先。エンジンの決まりから割り出せた作品だけ
    pub outside: Option<ItemOutside>,
}

/// ゲームのフォルダの外の保存先と、そこにあるセーブ
#[derive(Debug, Clone, PartialEq)]
pub struct ItemOutside {
    pub engine: String,
    /// 「%LOCALLOW%\会社名\作品名」の形
    pub at: String,
    pub saves: Option<ItemSaves>,
}

impl From<SaveInfo> for ItemSaves {
    fn from(s: SaveInfo) -> ItemSaves {
        ItemSaves {
            count: s.count as i64,
            bytes: i64::try_from(s.bytes).unwrap_or(i64::MAX),
            latest: s.latest.map(to_local),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    pub scanned_at: Option<String>,
    pub missing_dirs: Vec<String>,
    /// 開けなかったフォルダ
    pub unreadable_dirs: Vec<String>,
    pub items: Vec<Item>,
}

/// 作品の単位（番号のない作品・アーカイブも）を目録の行にする。大きさ・セーブ・中から読む版はまだ（set_scans で埋める）。
/// 番号は名前から（RJ番号と、頭の「Steam 番号」などのお店の番号。work_code）。なければ owned（ブックマークで「持っている」になったもの）のうち、その作品か、その中を指すものの番号
pub fn library_items(cands: &Candidates, game_dirs: &[String], owned: &[updates::OwnedWork]) -> Vec<Item> {
    // パス（小文字）→ 番号。後のものが勝つ（@{} に入れる順）
    let mut by_path: Vec<(String, String)> = Vec::new();
    for o in owned.iter().filter(|o| !o.code.is_empty() && !o.path.is_empty()) {
        let k = ci_key(o.path.trim_end_matches(SEP));
        // お店の番号（「Steam 1234560」など）は、頭の書き方が決まっているのでそのまま
        let code = if crate::stores::is_store_code(&o.code) {
            o.code.clone()
        } else {
            upper_invariant(&o.code)
        };
        match by_path.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 = code,
            None => by_path.push((k, code)),
        }
    }
    work_units(&cands.list, game_dirs)
        .into_iter()
        .map(|u| {
            let name = if u.is_archive { name_without_ext(&u.path) } else { u.name.clone() };
            let mut code = work_code(&name);
            if code.is_empty() {
                let p = ci_key(u.path.trim_end_matches(SEP));
                let under = format!("{p}{SEP}");
                code = by_path
                    .iter()
                    .find(|x| x.0 == p)
                    .or_else(|| by_path.iter().find(|x| x.0.starts_with(&under)))
                    .map(|x| x.1.clone())
                    .unwrap_or_default();
            }
            let modified = std::fs::metadata(&u.path).and_then(|m| m.modified()).ok().map(to_local);
            Item {
                version: folder_version(&name),
                inside: None,
                path: u.path,
                name,
                code,
                is_archive: u.is_archive,
                size: -1,
                modified,
                saves: None,
                outside: None,
            }
        })
        .collect()
}

impl Item {
    /// 今置いたフォルダを目録の行にする（番号と版は名前から。大きさ・セーブ・中から読む版はまだ）
    pub fn of_folder(path: &str) -> Item {
        let path = path.trim_end_matches(SEP).to_string();
        let name = leaf(&path).to_string();
        Item {
            code: work_code(&name),
            version: folder_version(&name),
            inside: None,
            modified: std::fs::metadata(&path).and_then(|m| m.modified()).ok().map(to_local),
            is_archive: false,
            size: -1,
            saves: None,
            outside: None,
            name,
            path,
        }
    }

    /// 版と、読んだ所の言葉（フォルダ名からなら空）。フォルダ名になければ、作品の中から読んだもの。どちらもなければ空
    pub fn best_version(&self) -> (&str, &'static str) {
        match &self.inside {
            Some(i) if self.version.is_empty() => (&i.version, version_from_label(&i.from)),
            _ => (&self.version, ""),
        }
    }
}

/// GetFileNameWithoutExtension
fn name_without_ext(path: &str) -> String {
    let l = leaf(path);
    l.rfind('.').map_or(l, |i| &l[..i]).to_string()
}

/// 大きさとセーブ（ゲームのフォルダの外のものも）を数え、フォルダ名に版がなければ中から読んで埋める（4 つ同時に。OwnedScan.Many）
pub fn set_scans(items: &mut [&mut Item], dirs: &UserDirs) {
    // (場所, フォルダ名に版があるか)
    let paths: Vec<(String, bool)> = items.iter().map(|i| (i.path.clone(), !i.version.is_empty())).collect();
    let next = AtomicUsize::new(0);
    type Found = (dedupe::Scan, Option<dedupe::OutsideSaves>, Option<InsideVersion>);
    let results: Vec<std::sync::Mutex<Option<Found>>> = paths.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|sc| {
        for _ in 0..4.min(paths.len()) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= paths.len() {
                        break;
                    }
                    let (path, named) = &paths[i];
                    let inside = if *named { None } else { inside_version(path) };
                    let s = (dedupe::scan_of(path), dedupe::outside_saves(path, dirs), inside);
                    *results[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
                }
            });
        }
    });
    for (it, r) in items.iter_mut().zip(results) {
        let Some((scan, outside, inside)) = r.into_inner().unwrap_or_else(|e| e.into_inner()) else {
            continue;
        };
        it.size = i64::try_from(scan.size).unwrap_or(i64::MAX);
        it.saves = dedupe::save_info(&scan).map(ItemSaves::from);
        it.inside = inside;
        it.outside = outside.map(|o| ItemOutside {
            saves: o.totals().map(|(count, bytes, latest)| ItemSaves {
                count: count as i64,
                bytes: i64::try_from(bytes).unwrap_or(i64::MAX),
                latest: latest.map(to_local),
            }),
            engine: o.engine.into(),
            at: o.at,
        });
    }
}

fn num_i64(v: &Value, default: i64) -> i64 {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.round_ties_even() as i64))
            .unwrap_or(default),
        Value::String(s) => s.trim().parse().unwrap_or(default),
        Value::Bool(b) => i64::from(*b),
        _ => default,
    }
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.map(|v| items(v).into_iter().filter(|x| truthy(x)).map(ps_string).collect())
        .unwrap_or_default()
}

fn read_saves(v: &Value) -> Option<ItemSaves> {
    let o = v.as_object().filter(|_| truthy(v))?;
    let f = |name: &str| get_ci(o, name).cloned().unwrap_or(Value::Null);
    Some(ItemSaves {
        count: num_i64(&f("Count"), 0),
        bytes: num_i64(&f("Bytes"), 0),
        latest: parse_date(&f("Latest")),
    })
}

fn saves_json(s: Option<&ItemSaves>) -> Value {
    s.map_or(
        Value::Null,
        |s| json!({ "Count": s.count, "Bytes": s.bytes, "Latest": date_text(s.latest) }),
    )
}

/// 目録（library.json）。ないときは空。壊れているときは、横に写しを残して空として読む。読めなければ Err
pub fn read_catalog(path: &Path) -> Result<Catalog, crate::error::ReadError> {
    let Some(v) = read_saved(path)? else {
        return Ok(Catalog::default());
    };
    let o = v.as_object().cloned().unwrap_or_default();
    let g = |name: &str| get_ci(&o, name);
    let mut cat = Catalog {
        scanned_at: g("ScannedAt").filter(|x| truthy(x)).map(ps_string),
        missing_dirs: str_list(g("MissingDirs")),
        unreadable_dirs: str_list(g("UnreadableDirs")),
        items: Vec::new(),
    };
    for i in g("Items").map(items).unwrap_or_default() {
        let Some(io) = i.as_object() else { continue };
        let f = |name: &str| get_ci(io, name).cloned().unwrap_or(Value::Null);
        if !truthy(&f("Path")) {
            continue;
        }
        let (outside, inside) = (f("Outside"), f("Inside"));
        cat.items.push(Item {
            path: ps_string(&f("Path")),
            name: ps_string(&f("Name")),
            code: ps_string(&f("Code")),
            version: ps_string(&f("Version")),
            // 4.9.0 までの目録にはない（集め直すと入る）
            inside: inside.as_object().map(|io| {
                let of = |name: &str| get_ci(io, name).map(ps_string).unwrap_or_default();
                InsideVersion {
                    version: of("Version"),
                    from: of("From"),
                }
            }),
            is_archive: truthy(&f("IsArchive")),
            size: if f("Size").is_null() { -1 } else { num_i64(&f("Size"), -1) },
            modified: parse_date(&f("Modified")),
            saves: read_saves(&f("Saves")),
            // 4.8.0 までの目録にはない（集め直すと入る）
            outside: outside.as_object().map(|oo| {
                let of = |name: &str| get_ci(oo, name).cloned().unwrap_or(Value::Null);
                ItemOutside {
                    engine: ps_string(&of("Engine")),
                    at: ps_string(&of("At")),
                    saves: read_saves(&of("Saves")),
                }
            }),
        });
    }
    Ok(cat)
}

pub fn save_catalog(path: &Path, c: &Catalog) -> std::io::Result<()> {
    let items: Vec<Value> = c
        .items
        .iter()
        .map(|i| {
            json!({
                "Path": i.path, "Name": i.name, "Code": i.code, "Version": i.version, "IsArchive": i.is_archive,
                "Inside": i.inside.as_ref().map(|v| json!({ "Version": v.version, "From": v.from })),
                "Size": i.size, "Modified": date_text(i.modified),
                "Saves": saves_json(i.saves.as_ref()),
                "Outside": i.outside.as_ref().map(|o| json!({ "Engine": o.engine, "At": o.at, "Saves": saves_json(o.saves.as_ref()) })),
            })
        })
        .collect();
    let o = json!({
        "ScannedAt": c.scanned_at,
        "MissingDirs": c.missing_dirs.iter().filter(|d| !d.is_empty()).collect::<Vec<_>>(),
        "UnreadableDirs": c.unreadable_dirs.iter().filter(|d| !d.is_empty()).collect::<Vec<_>>(),
        "Items": items,
    });
    let text = serde_json::to_string_pretty(&o).map_err(std::io::Error::other)?;
    fsx::write_text_safely(path, &text)
}

// ---------- 5. 名前を変えた・消したあと ----------
// 名前の変更（とその取り消し）・重なった作品の削除・新しい版の取り込みのあと、目録と記録を直す。
// 次に「調べ直す」まで、ライブラリに古いパスが残ったり、印・メモが別の行に離れたりしないように。ディスクには触らない

/// 鍵 from の記録を to へまとめ、from を消す。to にもあれば:
///   印・exe は to を先に（なければ from）。メモは違えば「to / from」（500 字を超えるなら to だけ）
///   変えた日時は新しいほう
pub fn merge_note(notes: &mut Notes, from: &str, to: &str) {
    if from.is_empty() || to.is_empty() || ci_eq(from, to) || !notes.contains(from) {
        return;
    }
    let Some(f) = notes.remove(from) else { return };
    let Some(t) = notes.get(to).cloned() else {
        notes.set(to, f);
        return;
    };
    let later = |a: &str, b: &str| if a >= b { a.to_string() } else { b.to_string() };
    let memo = if t.memo.is_empty() {
        f.memo.clone()
    } else if f.memo.is_empty() || ci_eq(&f.memo, &t.memo) {
        t.memo.clone()
    } else {
        let j = format!("{} / {}", t.memo, f.memo);
        if j.encode_utf16().count() > MEMO_MAX { t.memo.clone() } else { j }
    };
    notes.set(
        to,
        Note {
            mark: if t.mark.is_empty() { f.mark.clone() } else { t.mark.clone() },
            memo,
            exe: if t.exe.is_empty() { f.exe.clone() } else { t.exe.clone() },
            at: later(&t.at, &f.at),
        },
    );
}

/// path が base そのものか、その中か（大文字小文字は見ない）。当たれば新しい根 new_base に付け替えたパス
pub fn convert_under_path(path: &str, base: &str, new_base: &str) -> Option<String> {
    if ci_eq(path, base) {
        return Some(new_base.to_string());
    }
    strip_prefix_ci(path, &format!("{base}{SEP}")).map(|rest| format!("{new_base}{SEP}{rest}"))
}

/// 集め直した目録 new で鍵が変わった作品（同じパスで、前は番号がなかった・違う番号だった。前の版はお店の番号を読まなかった）の
/// 記録を、新しい鍵へまとめる。前の鍵を new のほかの作品がまだ使っていれば動かさない。戻り値: 記録が変わったか
pub fn carry_notes(old: &Catalog, new: &Catalog, notes: &mut Notes) -> bool {
    let before: std::collections::HashMap<String, String> = old
        .items
        .iter()
        .map(|i| (ci_key(i.path.trim_end_matches(SEP)), library_key(&i.code, &i.path)))
        .collect();
    let used = key_set(new);
    let mut changed = false;
    for it in &new.items {
        let Some(from) = before.get(&ci_key(it.path.trim_end_matches(SEP))) else {
            continue;
        };
        let to = library_key(&it.code, &it.path);
        if !ci_eq(from, &to) && !used.contains(&ci_key(from)) && notes.contains(from) {
            merge_note(notes, from, &to);
            changed = true;
        }
    }
    changed
}

pub fn key_set(c: &Catalog) -> HashSet<String> {
    c.items.iter().map(|i| ci_key(&library_key(&i.code, &i.path))).collect()
}

/// 名前を変えた: moves は (古いパス, 新しいパス) の並び（変えた順。取り消しなら戻した順）。
///   そのもの → パス・名前・版・番号を新しい名前から。番号は名前から読む。名前になければ、前の番号は名前から読んだものでないときだけ保つ
///   その中の作品 → パスだけ付け替える
///   鍵が変わった作品の記録は新しい鍵へ移す（同じ鍵の作品がまだ目録にあれば動かさない）
/// 戻り値: 目録が変わったか
pub fn move_paths(c: &mut Catalog, notes: Option<&mut Notes>, moves: &[(String, String)]) -> bool {
    let mut changed = false;
    let mut pairs: Vec<(String, String)> = Vec::new();
    for (old, new) in moves {
        let (old, new) = (old.trim_end_matches(SEP), new.trim_end_matches(SEP));
        if old.is_empty() || new.is_empty() {
            continue;
        }
        for it in &mut c.items {
            let Some(np) = convert_under_path(&it.path, old, new) else {
                continue;
            };
            let old_key = library_key(&it.code, &it.path);
            if ci_eq(&np, new) {
                // 新しい版を取り込んだとき（アーカイブ → 展開したフォルダ）は、フォルダとして扱う
                if it.is_archive && Path::new(&np).is_dir() {
                    it.is_archive = false;
                }
                let l = leaf(&np).to_string();
                let name = if it.is_archive { name_without_ext(&l) } else { l };
                let name_code = work_code(&it.name);
                let code = match work_code(&name) {
                    c if !c.is_empty() => c,
                    _ if !it.code.is_empty() && !ci_eq(&it.code, &name_code) => it.code.clone(),
                    _ => String::new(),
                };
                it.version = folder_version(&name);
                it.name = name;
                it.code = code;
            }
            it.path = np;
            changed = true;
            let new_key = library_key(&it.code, &it.path);
            if !ci_eq(&old_key, &new_key) {
                pairs.push((old_key, new_key));
            }
        }
    }
    if let Some(notes) = notes
        && !pairs.is_empty()
    {
        let used = key_set(c);
        for (from, to) in &pairs {
            if !used.contains(&ci_key(from)) {
                merge_note(notes, from, to);
            }
        }
    }
    changed
}

/// 重なった作品を消した: removed は (消したパス, 残したパス) の並び。
///   消したもの（とその中の作品）を目録から外す。その鍵を使う作品がもうなければ、記録を残したほうの鍵へまとめる
///   残したほうの鍵は目録の行から。目録になければ、残したパス（名前に番号があれば番号）から
/// 戻り値: 目録が変わったか
pub fn remove_paths(c: &mut Catalog, mut notes: Option<&mut Notes>, removed: &[(String, String)]) -> bool {
    let mut changed = false;
    for (del, kept) in removed {
        let (del, kept) = (del.trim_end_matches(SEP), kept.trim_end_matches(SEP));
        if del.is_empty() {
            continue;
        }
        let mut gone: Vec<String> = Vec::new();
        c.items.retain(|it| {
            if convert_under_path(&it.path, del, del).is_some() {
                gone.push(library_key(&it.code, &it.path));
                false
            } else {
                true
            }
        });
        if gone.is_empty() {
            continue;
        }
        changed = true;
        let Some(notes) = notes.as_deref_mut().filter(|_| !kept.is_empty()) else {
            continue;
        };
        let kept_key = match c.items.iter().find(|i| ci_eq(&i.path, kept)) {
            Some(ki) => library_key(&ki.code, &ki.path),
            None => library_key(&work_code(leaf(kept)), kept),
        };
        let used = key_set(c);
        // Select-Object -Unique（大文字小文字を区別する）
        let mut seen: Vec<&String> = Vec::new();
        for k in &gone {
            if seen.contains(&k) {
                continue;
            }
            seen.push(k);
            if !used.contains(&ci_key(k)) {
                merge_note(notes, k, &kept_key);
            }
        }
    }
    changed
}

/// Ludifolio の外（エクスプローラーなど）で消した・動かした作品を目録から外す。
/// 作品のあるゲームフォルダは開けるのに、その作品だけ見つからないものを外す。
/// ゲームフォルダごと見つからないときや、ゲームフォルダの外のものは外さない。記録はそのまま。戻り値: 外した数
pub fn remove_gone(c: &mut Catalog, game_dirs: &[String]) -> usize {
    let bases: Vec<String> = game_dirs
        .iter()
        .filter(|d| !d.is_empty())
        .filter_map(|d| fsx::full_path(d))
        .map(|b| b.trim_end_matches(SEP).to_string())
        .filter(|b| Path::new(b).is_dir())
        .map(|b| format!("{b}{SEP}"))
        .collect();
    if bases.is_empty() {
        return 0;
    }
    let before = c.items.len();
    c.items
        .retain(|it| !(bases.iter().any(|b| strip_prefix_ci(&it.path, b).is_some()) && !exists(&it.path)));
    before - c.items.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::covers::{self, CoverIndex};
    use crate::playtime::{self, Sessions};
    use crate::testutil::{temp_dir, win};
    use crate::title::lower_invariant;

    fn item(path: &str, name: &str, code: &str) -> Item {
        Item {
            path: path.into(),
            name: name.into(),
            code: code.into(),
            version: folder_version(name),
            inside: None,
            is_archive: false,
            size: -1,
            modified: None,
            saves: None,
            outside: None,
        }
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn keys_and_notes() {
        assert_eq!(library_key("rj01000001", r"C:\x"), "RJ01000001");
        assert_eq!(library_key("", &win(r"C:\ゲーム\作品A\")), win(r"path:c:\ゲーム\作品a"));
        let mut n = Notes::default();
        set_note(&mut n, "RJ01000001", " playing ", "1 行目\r\n2 行目 ").unwrap();
        let one = n.get("rj01000001").unwrap().clone();
        assert_eq!((one.mark.as_str(), one.memo.as_str()), ("playing", "1 行目 2 行目"));
        assert_eq!(set_note(&mut n, "RJ01000001", "nope", "").unwrap_err(), "知らない印です（nope）。");
        assert_eq!(
            set_note(&mut n, "RJ01000001", "", &"あ".repeat(501)).unwrap_err(),
            "メモは 500 字までです（今 501 字）。"
        );
        set_note(&mut n, "RJ01000001", "", "").unwrap();
        assert!(n.is_empty());
        // 起動する exe があれば消さない
        set_exe(&mut n, "RJ01000002", "Game.exe");
        set_note(&mut n, "RJ01000002", "", "").unwrap();
        assert_eq!(n.get("RJ01000002").unwrap().exe, "Game.exe");
    }

    #[test]
    fn files_round_trip_and_broken() {
        let d = temp_dir("library-files");
        let cp = d.join("library.json");
        let mut it = item(r"C:\g\作品 v1.0", "作品 v1.0", "RJ01000001");
        it.size = 1234;
        it.modified = NaiveDateTime::parse_from_str("2026-12-01T10:00:00", DATE_FORMAT).ok();
        it.saves = Some(ItemSaves {
            count: 2,
            bytes: 10,
            latest: None,
        });
        it.outside = Some(ItemOutside {
            engine: "Unity".into(),
            at: r"%LOCALLOW%\架空の会社\作品".into(),
            saves: it.saves.clone(),
        });
        it.inside = Some(InsideVersion {
            version: "1.2".into(),
            from: "readme".into(),
        });
        let cat = Catalog {
            scanned_at: Some("2026-12-02T00:00:00".into()),
            missing_dirs: vec![r"D:\ない".into()],
            unreadable_dirs: vec![],
            items: vec![it],
        };
        save_catalog(&cp, &cat).unwrap();
        assert_eq!(read_catalog(&cp).unwrap(), cat);
        std::fs::write(&cp, "{ 壊れた").unwrap();
        assert_eq!(read_catalog(&cp).unwrap(), Catalog::default());
        let np = d.join("sub").join("library-notes.json");
        let mut n = Notes::default();
        n.set(
            "RJ01000001",
            Note {
                mark: "later".into(),
                ..Note::default()
            },
        );
        save_notes(&np, &n).unwrap();
        assert_eq!(read_notes(&np).unwrap().get("RJ01000001"), n.get("RJ01000001"));
        // 前の版の遊んだ時間は読まず、次に書くときに消す（遊んだ時間だけだったものは記録ごと消す）
        std::fs::write(
            &np,
            r#"{"items":{"a":{"playSeconds":12,"playCount":1,"lastPlayed":"2026-01-01T00:00:00","mark":"later"},"b":{"playSeconds":30,"playCount":2}}}"#,
        )
        .unwrap();
        let n = read_notes(&np).unwrap();
        assert_eq!(n.get("A").map(|a| a.mark.as_str()), Some("later"));
        save_notes(&np, &n).unwrap();
        let text = std::fs::read_to_string(&np).unwrap();
        assert!(
            !text.contains("playSeconds") && !text.contains("lastPlayed") && !text.contains("playCount"),
            "{text}"
        );
        assert!(read_notes(&np).unwrap().get("b").is_none());
    }

    #[test]
    fn version_from_the_folder_name_comes_first() {
        let mut it = item(r"C:\g\作品", "作品", "");
        assert_eq!(it.best_version(), ("", ""));
        it.inside = Some(InsideVersion {
            version: "1.2".into(),
            from: "readme".into(),
        });
        assert_eq!(it.best_version(), ("1.2", "説明書"));
        it.version = "1.3".into();
        assert_eq!(it.best_version(), ("1.3", ""));
    }

    #[test]
    fn merge() {
        let mut n = Notes::default();
        let note = |mark: &str, memo: &str, at: &str| Note {
            mark: mark.into(),
            memo: memo.into(),
            at: at.into(),
            ..Note::default()
        };
        n.set("path:a", note("playing", "序盤", "2026-01-01T00:00:00"));
        n.set("RJ01000001", note("", "メモ", "2026-02-01T00:00:00"));
        merge_note(&mut n, "path:a", "RJ01000001");
        let m = n.get("RJ01000001").unwrap();
        assert_eq!(m.mark, "playing");
        assert_eq!(m.memo, "メモ / 序盤");
        assert_eq!(m.at, "2026-02-01T00:00:00");
        assert!(!n.contains("path:a"));
        // to になければ移すだけ
        merge_note(&mut n, "RJ01000001", "RJ01000002");
        assert!(n.contains("RJ01000002") && !n.contains("RJ01000001"));
    }

    #[test]
    fn store_codes() {
        let g = &win(r"C:\ゲーム");
        let path = format!("{g}{SEP}架空の空");
        let mut c = Catalog {
            items: vec![item(&path, "架空の空", "")],
            ..Catalog::default()
        };
        let mut n = Notes::default();
        set_note(&mut n, &library_key("", &path), "later", "あとで").unwrap();
        // 名前の頭にお店の番号が入ると、その番号（書き方はそのまま）の鍵へ記録が移る
        let new_path = format!("{g}{SEP}Fantia 123456 架空の空");
        move_paths(&mut c, Some(&mut n), &pairs(&[(&path, &new_path)]));
        assert_eq!(c.items[0].code, "Fantia 123456");
        assert_eq!(library_key(&c.items[0].code, &new_path), "Fantia 123456");
        assert_eq!(n.get("Fantia 123456").unwrap().memo, "あとで");

        // 前の版の目録（お店の番号を読まず、パスの鍵）から集め直すと、記録を番号の鍵へ移す
        let old = Catalog {
            items: vec![item(&new_path, "Fantia 123456 架空の空", "")],
            ..Catalog::default()
        };
        let mut n = Notes::default();
        set_note(&mut n, &library_key("", &new_path), "playing", "前のメモ").unwrap();
        assert!(carry_notes(&old, &c, &mut n));
        assert_eq!(n.get("Fantia 123456").unwrap().memo, "前のメモ");
        assert!(!n.contains(&library_key("", &new_path)));
        // もう移したあとは何もしない
        assert!(!carry_notes(&c, &c, &mut n));
    }

    #[test]
    fn moves() {
        let g = &win(r"C:\ゲーム");
        let mut c = Catalog {
            items: vec![
                item(&format!("{g}{SEP}番号のない作品A"), "番号のない作品A", ""),
                item(&format!("{g}{SEP}ブックマークで分かる村"), "ブックマークで分かる村", "RJ01000050"),
                item(&format!("{g}{SEP}サークル{SEP}作品B"), "作品B", ""),
            ],
            ..Catalog::default()
        };
        let mut n = Notes::default();
        set_note(
            &mut n,
            &format!("path:{}{SEP}番号のない作品a", lower_invariant(g)),
            "playing",
            "序盤",
        )
        .unwrap();
        // 名前に番号が入ると、番号の鍵へ記録が移る
        assert!(move_paths(
            &mut c,
            Some(&mut n),
            &pairs(&[(&format!("{g}{SEP}番号のない作品A"), &format!("{g}{SEP}RJ01000020 架空の作品A v1.0"))])
        ));
        assert_eq!(c.items[0].code, "RJ01000020");
        assert_eq!(c.items[0].version, "1.0");
        assert_eq!(n.get("RJ01000020").unwrap().memo, "序盤");
        // 戻すと番号がなくなり、記録もパスの鍵へ戻る
        move_paths(
            &mut c,
            Some(&mut n),
            &pairs(&[(&format!("{g}{SEP}RJ01000020 架空の作品A v1.0"), &format!("{g}{SEP}番号のない作品A"))]),
        );
        assert_eq!(c.items[0].code, "");
        assert!(n.contains(&format!("path:{}{SEP}番号のない作品a", lower_invariant(g))));
        // ブックマーク由来の番号は保つ
        move_paths(
            &mut c,
            None,
            &pairs(&[(&format!("{g}{SEP}ブックマークで分かる村"), &format!("{g}{SEP}村 v2.0"))]),
        );
        assert_eq!(c.items[1].code, "RJ01000050");
        // フォルダの中の作品は、パスだけ付け替える
        move_paths(
            &mut c,
            None,
            &pairs(&[(&format!("{g}{SEP}サークル"), &format!("{g}{SEP}サークル2"))]),
        );
        assert_eq!(c.items[2].path, format!("{g}{SEP}サークル2{SEP}作品B"));
        assert_eq!(c.items[2].name, "作品B");
        assert!(!move_paths(
            &mut c,
            None,
            &pairs(&[(&format!("{g}{SEP}ない"), &format!("{g}{SEP}ないX"))])
        ));
    }

    #[test]
    fn removes_and_gone() {
        // ゲームフォルダは長い名前に直して比べる（.NET の GetFullPath と同じ）ので、短い名前の一時フォルダ（CI）でも長い名前で作る
        let d = crate::testutil::long_temp_dir("library-gone");
        let g = d.to_string_lossy().into_owned();
        std::fs::create_dir_all(d.join("残る作品")).unwrap();
        let mut c = Catalog {
            items: vec![
                item(&format!("{g}{SEP}古い名前"), "古い名前", ""),
                item(&format!("{g}{SEP}残る作品"), "残る作品", ""),
                item(r"Z:\外\作品", "作品", ""),
            ],
            ..Catalog::default()
        };
        let mut n = Notes::default();
        set_note(&mut n, &library_key("", &format!("{g}{SEP}古い名前")), "later", "").unwrap();
        assert!(remove_paths(
            &mut c,
            Some(&mut n),
            &pairs(&[(&format!("{g}{SEP}古い名前"), &format!("{g}{SEP}RJ01000040 新しい名前"))])
        ));
        assert_eq!(c.items.len(), 2);
        assert_eq!(n.get("RJ01000040").unwrap().mark, "later");
        assert!(!remove_paths(&mut c, None, &pairs(&[(&format!("{g}{SEP}ない"), "")])));
        // ゲームフォルダの中で見つからないものだけ外す（外のもの・ゲームフォルダごとないものは残す）
        c.items.push(item(&format!("{g}{SEP}消えた作品"), "消えた作品", ""));
        assert_eq!(remove_gone(&mut c, std::slice::from_ref(&g)), 1);
        assert_eq!(c.items.len(), 2);
        assert_eq!(remove_gone(&mut c, &[r"Z:\ないゲームフォルダ".into()]), 0);
    }

    #[test]
    fn exes_and_launch_target() {
        let d = temp_dir("library-exes");
        let w = d.join("作品");
        let sub = w.join("中");
        std::fs::create_dir_all(&sub).unwrap();
        for f in ["Game.exe", "unins000.exe", "Config.exe", "UnityCrashHandler64.exe"] {
            std::fs::write(sub.join(f), "x").unwrap();
        }
        let p = w.to_string_lossy().into_owned();
        assert_eq!(game_exes(&p), vec![win(r"中\Config.exe"), win(r"中\Game.exe")]);
        let t = resolve_launch_target(&p, "", "").unwrap();
        assert_eq!((t.file, t.choose.len()), (None, 2));
        let t = resolve_launch_target(&p, "", &win(r"中\game.exe")).unwrap();
        assert_eq!(t.rel, win(r"中\Game.exe"));
        assert_eq!(t.dir, sub.to_string_lossy());
        assert!(resolve_launch_target(&p, &win(r"中\unins000.exe"), "").is_err());
        assert!(resolve_launch_target(&d.join("ない").to_string_lossy(), "", "").is_err());
    }

    #[test]
    fn dtos_with_sessions_and_covers() {
        let it = item(r"C:\g\[RJ01000060] 館", "[RJ01000060] 館", "RJ01000060");
        let n = Notes::default();
        let mut covers = CoverIndex::default();
        covers.set(
            "RJ01000060",
            covers::CoverEntry {
                title: "館（DLsite）".into(),
                file: "RJ01000060.jpg".into(),
                missing: false,
                at: "2026-12-01T10:00:00".into(),
            },
        );
        let mut s = Sessions::new();
        playtime::add_session(&mut s, r"C:\g\[RJ01000060] 館", 0, None, Local::now());
        // 同じ番号の別のフォルダは、遊んでいることにしない
        let other = item(r"C:\g\[RJ01000060] 館 v2", "[RJ01000060] 館 v2", "RJ01000060");
        let list = library_dtos(&[it, other], None, &n, &covers, &s, &Default::default());
        assert!(!list[1].playing);
        let v = &list[0];
        assert_eq!(v.title, "館（DLsite）");
        assert_eq!(v.cover.as_deref(), Some("/covers/RJ01000060.jpg?v=2026-12-01T10%3A00%3A00"));
        assert!(v.playing);
        assert!(!v.exists);
        // 画面に渡す JSON の形（as は null。遊んだ秒数は付けない）
        let d = serde_json::to_value(v).unwrap();
        assert_eq!(d.get("playSeconds"), None);
        assert_eq!(d["as"], Value::Null);
        assert_eq!(d["isArchive"], false);
    }
}
