// 更新（持っている作品の新しい版）の中身（owned-web-routes.ps1 の /api/updates*・/api/as-results・/api/check/as-import・
// /api/open-folder から）と、その部品：
//   状態ファイル as-results.json（owned-web-core.ps1 の Read-WebState・Save-WebState）と、AS の途中結果のまとめ書き（Save-ASPending）
//   AS Patch Finder の結果を読む（owned-core.ps1 の ConvertFrom-ASRows）・持っている作品を集める（Get-OwnedWorks）
//   版の読み書き（owned-core.ps1 の Get-FolderVersion と owned-updates.ps1）
// 新しい版を取り込むのは import.rs。
// 名前を変えた・戻したあとはライブラリの目録も直し、遊んでいる途中の作品の名前は変えない（library.rs・playtime.rs）

use crate::bookmark_file::ps_compact_json;
use crate::dedupe::{compare_work_version, version_date};
use crate::dlsite_news::{News, NewsMap};
use crate::error::ApiError;
use crate::fsx;
use crate::identify::{INSIDE_PARALLEL, inside_version, parallel_map, version_from_label, work_code};
use crate::owned::{self, Candidates, Links, leaf};
use crate::pathsep::SEP;
use crate::patterns;
use crate::rename::{self, safe_file_name};
use crate::settings::read_saved;
use crate::stores::is_store_code;
use crate::title::{NET_W, ci_eq, ci_group, ci_key, ci_replace, lower_invariant, upper_invariant};
use crate::values::{fold_ordinal, get_ci, items, ps_string, truthy};
use crate::wishlist::{Wish, read_wishlist};
use crate::work_date::work_date;
use fancy_regex::Regex;
use platform::clock::{self, Date, SignedDuration};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

const NOW_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

pub fn now_text() -> String {
    clock::now().strftime(NOW_FORMAT).to_string()
}

// ---------- 版 ----------

/// 版の文字（$script:VersionPartRe・Get-FolderVersion の式）。1 つ目が前の書き方（v / ver. / Version など）、2 つ目が数字の部分。
/// 大文字小文字を区別しない比べ方の形（ci_group が小文字にした名前）に当てる。語の文字（\w）は NET_W
static VERSION_PART_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"((?:(?<![a-z0-9])ver(?:sion)?\.?\s*|(?<![a-z0-9])v))(\d+(?:[._\-]\d+)*[a-z]?)(?![{w}.])",
        w = NET_W
    ))
    .unwrap()
});
/// 版の頭の書き方（$script:VersionPrefixRe）
static VERSION_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:ver(?:sion)?\.?\s*|v\s*)").unwrap());

/// フォルダ名・ファイル名から版を読む（「v1.02」「Ver.1.0.3」「ver23.11.13」など）。なければ空
pub fn folder_version(name: &str) -> String {
    ci_group(&VERSION_PART_RE, name, 2)
        .map(|(a, b)| name[a..b].replace('_', "."))
        .unwrap_or_default()
}

/// 比べるための版の形（頭の書き方を除いて小文字に）
pub fn version_key(v: &str) -> String {
    lower_invariant(&ci_replace(&VERSION_PREFIX_RE, v.trim(), ""))
}

/// フォルダ名に入れる版の文字。頭の書き方を除いて「v<数字>」にそろえる。「2023/11/13」の / は - にする
pub fn folder_version_text(v: &str) -> String {
    let d = safe_file_name(&ci_replace(&VERSION_PREFIX_RE, v.trim(), "").replace('/', "-"));
    if d.is_empty() { String::new() } else { format!("v{d}") }
}

/// s が suffix で終わる（OrdinalIgnoreCase）なら、その前を返す
fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let n = suffix.chars().count();
    let total = s.chars().count();
    if total < n {
        return None;
    }
    let start = s.char_indices().nth(total - n).map_or(s.len(), |(i, _)| i);
    (fold_ordinal(&s[start..]) == fold_ordinal(suffix)).then(|| &s[..start])
}

/// 新しい名前から、次に folder_version で new_ver と同じ版が読めるか（読めない版の文字で名前を変えないため）
pub fn version_reads_back(new_name: &str, new_ver: &str, ext: &str) -> bool {
    let base = if ext.is_empty() {
        new_name
    } else {
        strip_suffix_ci(new_name, ext).unwrap_or(new_name)
    };
    let got = folder_version(base);
    !got.is_empty() && ci_eq(&version_key(&got), &version_key(new_ver))
}

/// 名前の版の部分（folder_version が読むのと同じ、最初に当たったもの）の数字だけを new_ver に変える。
/// 版がなければ最後に「 new_ver」を足す。ext（アーカイブの拡張子）は最後に付ける
pub fn versioned_name(name: &str, new_ver: &str, ext: &str) -> String {
    let digits = ci_replace(&VERSION_PREFIX_RE, new_ver.trim(), "");
    let out = match ci_group(&VERSION_PART_RE, name, 2) {
        Some((a, b)) => format!("{}{digits}{}", &name[..a], &name[b..]),
        None => format!("{name} {new_ver}"),
    };
    out + ext
}

// ---------- AS Patch Finder の結果 ----------

/// 1 作品の AS の結果。kind は 見つかった / なし / エラー / 未検索
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsItem {
    pub found: bool,
    pub kind: String,
    pub version: String,
    pub url: String,
    pub title: String,
    pub mark: String,
    /// 手元と比べて（新しい版あり など）
    pub cmp: String,
    /// 比べたときの手元の版
    pub local_ver: String,
    /// 最新のスレッドの投稿日と、DLsite のいちばん新しい更新の日・版（「2024-02-03」「1.05」。わからなければ空）
    pub posted: String,
    pub dlsite_date: String,
    pub dlsite_ver: String,
    /// dlsite_date は、Ludifolio が DLsite に尋ねたもの（dlsite_news.rs）
    pub asked: bool,
    pub patch: bool,
    pub count: i64,
    /// 番号でなく作品名で見つけたもの（同じ作品か、確かめてもらう）
    pub by_title: bool,
}

/// RJ 番号 → AS の結果（鍵は PowerShell の @{} と同じく大文字小文字を区別しない。入れた順を覚える）
#[derive(Debug, Clone, Default)]
pub struct AsInfo {
    items: Vec<(String, AsItem)>,
    index: HashMap<String, usize>,
}

impl AsInfo {
    pub fn get(&self, code: &str) -> Option<&AsItem> {
        self.index.get(&ci_key(code)).map(|&i| &self.items[i].1)
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    /// AS で見つかった作品の数
    pub fn found(&self) -> usize {
        self.items.iter().filter(|(_, i)| i.found).count()
    }
    fn get_or_insert(&mut self, code: &str, make: impl FnOnce() -> AsItem) -> &mut AsItem {
        let i = match self.index.get(&ci_key(code)) {
            Some(&i) => i,
            None => {
                self.items.push((code.to_string(), make()));
                self.index.insert(ci_key(code), self.items.len() - 1);
                self.items.len() - 1
            }
        };
        &mut self.items[i].1
    }
    /// other の結果で上書きする（$info[$k] = $w[$k]）。other でまだ検索していない作品は、今ある結果を残す
    pub fn merge(&mut self, other: AsInfo) {
        for (k, v) in other.items {
            if ci_eq(&v.kind, "未検索") && self.get(&k).is_some() {
                continue;
            }
            *self.get_or_insert(&k, AsItem::default) = v;
        }
    }
}

/// 見出し（列の名前の並び）と行（セルの並びの並び）から、作品ごとの結果を作る。列は見出しの名前で探す
/// （AS Patch Finder の版によって列の数が違うため）。見出しに要る列がなければ Err（画面に出す文言）
pub fn from_as_rows(head: &[String], rows: &[Vec<String>]) -> Result<AsInfo, String> {
    let mut col: HashMap<String, usize> = HashMap::new();
    for (i, h) in head.iter().enumerate() {
        let h = if i == 0 { h.trim_start_matches('\u{feff}') } else { h.as_str() };
        col.insert(ci_key(h), i);
    }
    for need in ["作品コード", "種類", "最新", "URL"] {
        if !col.contains_key(&ci_key(need)) {
            return Err(format!("AS Patch Finder の TSV ではないようです（「{need}」の列がありません）。"));
        }
    }
    let get = |cells: &[String], name: &str| {
        col.get(&ci_key(name))
            .filter(|&&i| i < cells.len())
            .map(|&i| cells[i].clone())
            .unwrap_or_default()
    };
    let (i_code, i_kind, i_latest) = (col[&ci_key("作品コード")], col[&ci_key("種類")], col[&ci_key("最新")]);
    let mut res = AsInfo::default();
    for cells in rows {
        if cells.concat().trim().is_empty() {
            continue;
        }
        let n = cells.len();
        let code = if i_code < n {
            upper_invariant(cells[i_code].trim())
        } else {
            String::new()
        };
        if code.is_empty() {
            continue;
        }
        let kind = if i_kind < n { cells[i_kind].clone() } else { String::new() };
        let cur = res.get_or_insert(&code, || AsItem {
            mark: get(cells, "印"),
            ..AsItem::default()
        });
        if ["なし", "エラー", "未検索"].iter().any(|k| ci_eq(&kind, k)) {
            if !cur.found {
                cur.kind = kind;
            }
            continue;
        }
        cur.found = true;
        cur.kind = "見つかった".into();
        cur.count += 1;
        if i_latest < n && ci_eq(&cells[i_latest], "★") {
            cur.version = get(cells, "バージョン");
            cur.url = get(cells, "URL");
            cur.title = get(cells, patterns::AS_TITLE_COLUMN);
            cur.patch = ci_eq(&get(cells, "パッチ/翻訳"), "○");
            cur.by_title = ci_eq(&get(cells, "見つけ方"), "作品名");
            cur.cmp = get(cells, "手元と比べて");
            cur.local_ver = get(cells, "手元の版");
            cur.posted = get(cells, "投稿日");
            cur.dlsite_date = get(cells, "DLsite の更新日");
            cur.dlsite_ver = get(cells, "DLsite の版");
        } else if cur.url.is_empty() {
            cur.url = get(cells, "URL");
        }
    }
    Ok(res)
}

// ---------- 状態ファイル（as-results.json） ----------
// ReceivedAt: AS の結果を受け取った日時 / Head・Rows: AS Patch Finder の見出しと行（TSV と同じ項目）
// Owned: 持っている作品 / OwnedAt: それを集めた日時 / MissingDirs: そのとき見つからなかったゲームフォルダ / UnreadableDirs: 開けなかったフォルダ
// CheckStartedAt: 「AS で更新を調べる」で AS に渡した日時 / Done・DoneAt: AS Patch Finder が全部調べ終えたか・その日時
// Logs: 版を直した作品の RJ番号 → 戻すための記録（rename-logs の中のファイル）
// Same: 日付から見て「新しい版かも」と出たが、同じ版だと確かめた作品の RJ番号 → そのときの新しいほうの日付
// WishHead・WishRows・WishReceivedAt: 「持っていない作品を AS で検索」の結果（直接届いたものか、照らし合わせの画面で読み込んだもの）

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnedWork {
    pub code: String,
    pub path: String,
    pub name: String,
    /// フォルダ名から読んだ版。なければ、作品の中から読んだもの（fill_inside_versions）
    pub version: String,
    /// 版を中から読んだときの、読んだ所（identify::VERSION_FROM の値。フォルダ名からなら空）
    pub version_from: String,
    /// 中のファイルの日付から推した、手元の版の日（work_date。「2023-11-12」の形。わからなければ空）
    pub file_date: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WebState {
    pub received_at: Option<String>,
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub owned: Vec<OwnedWork>,
    pub owned_at: Option<String>,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
    pub check_started_at: Option<String>,
    pub done: bool,
    pub done_at: Option<String>,
    /// RJ 番号 → 記録ファイル（鍵は大文字小文字を区別しない）
    pub logs: Vec<(String, String)>,
    /// RJ 番号 → 同じ版だと確かめたときの、新しいほうの日付（鍵は大文字小文字を区別しない）
    pub same: Vec<(String, String)>,
    pub wish_head: Vec<String>,
    pub wish_rows: Vec<Vec<String>>,
    pub wish_received_at: Option<String>,
    /// DLsite の更新情報（別のファイル。ここには書かない。設定で選んだときだけ、読むときに重ねる）
    pub news: NewsMap,
}

impl WebState {
    pub fn log_of(&self, code: &str) -> &str {
        self.logs.iter().find(|(k, _)| ci_eq(k, code)).map_or("", |(_, v)| v.as_str())
    }
    pub fn set_log(&mut self, code: &str, log: String) {
        set_pair(&mut self.logs, code, log);
    }
    fn same_of(&self, code: &str) -> &str {
        self.same.iter().find(|(k, _)| ci_eq(k, code)).map_or("", |(_, v)| v.as_str())
    }
    /// 同じ版だと確かめた（date は新しいほうの日付）。None なら取り消す
    pub fn set_same(&mut self, code: &str, date: Option<&str>) {
        match date {
            Some(d) => set_pair(&mut self.same, code, d.to_string()),
            None => self.same.retain(|(k, _)| !ci_eq(k, code)),
        }
    }
}

fn set_pair(list: &mut Vec<(String, String)>, code: &str, value: String) {
    match list.iter_mut().find(|(k, _)| ci_eq(k, code)) {
        Some(x) => x.1 = value,
        None => list.push((code.to_string(), value)),
    }
}

/// @($x | ForEach-Object { [string]$_ })
pub fn str_list(v: &Value) -> Vec<String> {
    items(v).into_iter().map(ps_string).collect()
}

/// @(foreach ($r in @($x)) { , [string[]]@($r) })
pub fn row_list(v: &Value) -> Vec<Vec<String>> {
    items(v).into_iter().map(str_list).collect()
}

fn parse_state(v: &Value) -> WebState {
    let mut s = WebState::default();
    let Some(o) = v.as_object() else { return s };
    let get = |k: &str| get_ci(o, k).filter(|x| !x.is_null());
    let text = |k: &str| get(k).filter(|x| truthy(x)).map(ps_string);
    s.received_at = text("ReceivedAt");
    s.owned_at = text("OwnedAt");
    s.check_started_at = text("CheckStartedAt");
    s.done_at = text("DoneAt");
    s.wish_received_at = text("WishReceivedAt");
    if let Some(x) = get("WishHead") {
        s.wish_head = str_list(x);
    }
    if let Some(x) = get("WishRows") {
        s.wish_rows = row_list(x);
    }
    s.done = get("Done").is_some_and(truthy);
    if let Some(Value::Object(logs)) = get("Logs") {
        for (k, v) in logs {
            s.set_log(k, ps_string(v));
        }
    }
    if let Some(Value::Object(same)) = get("Same") {
        for (k, v) in same {
            s.set_same(k, Some(&ps_string(v)));
        }
    }
    if let Some(x) = get("Head") {
        s.head = str_list(x);
    }
    if let Some(x) = get("MissingDirs") {
        s.missing_dirs = str_list(x);
    }
    if let Some(x) = get("UnreadableDirs") {
        s.unreadable_dirs = str_list(x);
    }
    if let Some(x) = get("Rows") {
        s.rows = row_list(x);
    }
    if let Some(x) = get("Owned") {
        s.owned = items(x)
            .into_iter()
            .map(|w| {
                let f = |k: &str| w.as_object().and_then(|m| get_ci(m, k)).map(ps_string).unwrap_or_default();
                OwnedWork {
                    code: f("Code"),
                    path: f("Path"),
                    name: f("Name"),
                    version: f("Version"),
                    version_from: f("VersionFrom"),
                    file_date: f("FileDate"),
                }
            })
            .collect();
    }
    s
}

/// ないときは空の形。壊れていたら横に写して（次の保存で消えないように）空の形。読めなければ Err
pub fn read_web_state(path: &Path) -> Result<WebState, crate::error::ReadError> {
    Ok(read_saved(path)?.map_or_else(WebState::default, |v| parse_state(&v)))
}

/// 書く（字下げしない。AS の結果が数千行あると、字下げでファイルが何倍にもなる）
pub fn save_web_state(path: &Path, s: &WebState) -> std::io::Result<()> {
    let map = |list: &[(String, String)]| -> Map<String, Value> { list.iter().map(|(k, v)| (k.clone(), json!(v))).collect() };
    let owned: Vec<Value> = s
        .owned
        .iter()
        .map(|o| {
            json!({
                "Code": o.code, "Path": o.path, "Name": o.name, "Version": o.version, "VersionFrom": o.version_from,
                "FileDate": o.file_date,
            })
        })
        .collect();
    let o = json!({
        "ReceivedAt": s.received_at, "OwnedAt": s.owned_at,
        "CheckStartedAt": s.check_started_at, "Done": s.done, "DoneAt": s.done_at, "Logs": map(&s.logs),
        "Same": map(&s.same),
        "WishReceivedAt": s.wish_received_at, "WishHead": s.wish_head, "WishRows": s.wish_rows,
        "Head": s.head, "Rows": s.rows, "Owned": owned, "MissingDirs": s.missing_dirs, "UnreadableDirs": s.unreadable_dirs,
    });
    fsx::write_text_safely(path, &ps_compact_json(&o))
}

/// TSV の中身を見出しと行に分ける（空の行は飛ばす）。空なら Err
pub fn split_tsv(text: &str) -> Result<(Vec<String>, Vec<Vec<String>>), ApiError> {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.trim().is_empty())
        .collect();
    let Some(first) = lines.first() else {
        return Err(ApiError::User("ファイルが空です。".into()));
    };
    let cells = |l: &str| l.split('\t').map(String::from).collect::<Vec<_>>();
    Ok((cells(first), lines[1..].iter().map(|l| cells(l)).collect()))
}

// ---------- 持っている作品 ----------

/// 持っている作品を探すための作品の一覧：今の気になるリストと、ブックマークのバックアップ（消したブックマーク＝持っている作品が残っている）。
/// 同じ RJ番号は 1 つにまとめる（作品名がわからないものは、ほかで見つかった作品名で埋める）
pub fn owned_wishlist(sources: &[String], folder: &str, backup_dir: &Path) -> Result<Vec<Wish>, String> {
    let mut out: Vec<Wish> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for w in read_wishlist(sources, folder)? {
        if let std::collections::hash_map::Entry::Vacant(e) = index.entry(ci_key(&w.code)) {
            e.insert(out.len());
            out.push(w);
        }
    }
    let files: Vec<String> = std::fs::read_dir(backup_dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter(|e| rename::strip_prefix_ci(&e.file_name().to_string_lossy(), "Bookmarks-").is_some())
                .map(|e| e.path().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    if !files.is_empty() {
        for w in read_wishlist(&files, "")? {
            match index.get(&ci_key(&w.code)) {
                None => {
                    index.insert(ci_key(&w.code), out.len());
                    out.push(w);
                }
                Some(&i) if out[i].title.is_empty() && !w.title.is_empty() => out[i].title = w.title,
                Some(_) => {}
            }
        }
    }
    Ok(out)
}

/// 持っている作品（番号がわかるもの）を集める。
///   ・今の気になるリストと、ブックマークのバックアップを照らし合わせて「持っている」になったもの
///   ・フォルダ名に RJ番号が入っているもの
///   ・フォルダ名の頭にお店の番号（「Steam 1234560」など）があるもの（上の 2 つで、もう入っている場所は除く）
pub fn owned_works(
    sources: &[String],
    folder: &str,
    backup_dir: &Path,
    cands: &Candidates,
    threshold: f64,
    links: &Links,
) -> Result<Vec<OwnedWork>, String> {
    let wishes = owned_wishlist(sources, folder, backup_dir)?;
    let mut out: Vec<OwnedWork> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut put = |out: &mut Vec<OwnedWork>, w: OwnedWork, replace: bool| match index.get(&ci_key(&w.code)) {
        Some(&i) if replace => out[i] = w,
        Some(_) => {}
        None => {
            index.insert(ci_key(&w.code), out.len());
            out.push(w);
        }
    };
    for r in owned::compare_owned(&wishes, cands, threshold, Some(links)) {
        if r.status == "owned" {
            let w = OwnedWork {
                code: r.code,
                path: r.match_path,
                name: r.match_name,
                ..OwnedWork::default()
            };
            put(&mut out, w, true);
        }
    }
    for c in &cands.list {
        if let Some(code) = &c.code {
            let w = OwnedWork {
                code: code.clone(),
                path: c.path.clone(),
                name: c.name.clone(),
                ..OwnedWork::default()
            };
            put(&mut out, w, false);
        }
    }
    let known: HashSet<String> = out.iter().map(|o| ci_key(o.path.trim_end_matches(SEP))).collect();
    for c in cands.list.iter().filter(|c| c.code.is_none()) {
        let code = work_code(&c.name);
        if is_store_code(&code) && !known.contains(&ci_key(c.path.trim_end_matches(SEP))) {
            let w = OwnedWork {
                code,
                path: c.path.clone(),
                name: c.name.clone(),
                ..OwnedWork::default()
            };
            put(&mut out, w, false);
        }
    }
    for o in &mut out {
        o.version = folder_version(&o.name);
    }
    Ok(out)
}

/// フォルダ名に版がない作品の版を、作品の中から読んで入れる（アーカイブのままのものは読めない）
pub fn fill_inside_versions(owned: &mut [OwnedWork]) {
    let mut left: Vec<&mut OwnedWork> = owned.iter_mut().filter(|o| o.version.is_empty()).collect();
    let paths: Vec<String> = left.iter().map(|o| o.path.clone()).collect();
    for (o, v) in left.iter_mut().zip(parallel_map(&paths, INSIDE_PARALLEL, |p| inside_version(p))) {
        if let Some(v) = v {
            (o.version, o.version_from) = (v.version, v.from);
        }
    }
}

/// 作品のファイルの日付から、手元の版の日を推して入れる（版の番号では比べられない作品を、AS の日付版と比べるため）。
/// stop が真になったら、残りは調べない
pub fn fill_file_dates(owned: &mut [OwnedWork], stop: impl Fn() -> bool + Sync) {
    let paths: Vec<String> = owned.iter().map(|o| o.path.clone()).collect();
    let dates = parallel_map(&paths, INSIDE_PARALLEL, |p| if stop() { String::new() } else { file_date_of(p) });
    for (o, d) in owned.iter_mut().zip(dates) {
        o.file_date = d;
    }
}

fn file_date_of(path: &str) -> String {
    work_date(path).map(|d| d.to_string()).unwrap_or_default()
}

/// 中身が変わった作品（paths。新しい版を取り込んだ・パッチを当てた など）の日付を読み直す。戻り値: 変わったか
pub fn refresh_file_dates(st: &mut WebState, paths: &[String]) -> bool {
    let trim = |p: &str| p.trim_end_matches(SEP).to_string();
    let mut changed = false;
    for o in &mut st.owned {
        if paths.iter().any(|p| ci_eq(&trim(p), &trim(&o.path))) {
            let d = file_date_of(&o.path);
            changed |= d != o.file_date;
            o.file_date = d;
        }
    }
    changed
}

/// フォルダ名から、AS で検索する作品名を作る：頭のお店の番号と、版の部分を除く
pub fn title_of_name(name: &str) -> String {
    let s = crate::dedupe::without_store_code(name);
    let s = match (ci_group(&VERSION_PART_RE, &s, 1), ci_group(&VERSION_PART_RE, &s, 2)) {
        (Some((a, _)), Some((_, b))) => format!("{} {}", &s[..a], &s[b..]),
        _ => s,
    };
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 画面に出す作品名：フォルダ名から、番号（どこにあっても）・空になったかっこ・版の部分を除く
pub fn shown_title(name: &str) -> String {
    let s = crate::title::ci_replace(&crate::dedupe::CODE_CI_RE, name, " ");
    title_of_name(&crate::title::ci_replace(&crate::rename::EMPTY_BRACKETS_RE, &s, " "))
}

// ---------- 更新の行 ----------

/// 日付の差がこれまでなら、同じ版とみる。作者が作った日と、お店に出た（AS の日付版の）日は、同じ版でも数日ずれるため。
/// 手元の作品で数えた差は、0〜6 日に固まり、その次は 8 日が 1 件、あとは 13 日から先に離れていた
pub const SAME_WITHIN_DAYS: i64 = 7;

/// 版の番号では比べられない作品を、日付で比べた答え（手元より新しいものがありそうなときだけ作る）
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ByDate {
    /// 手元のファイルの日付（わからなければ空。DLsite の版の番号で比べたとき）
    pub local: String,
    /// 新しいほうの日付：AS の日付版の日付か、DLsite のいちばん新しい更新の日
    pub latest: String,
    /// 何日あとか（手元の日付がわからなければ 0）
    pub days: i64,
    /// 差が小さく、同じ版らしい（SAME_WITHIN_DAYS まで）
    pub near: bool,
    /// 同じ版だと確かめた（「同じ版だった」を押した。もっと新しい日付のものが出たら外れる）
    pub same: bool,
    /// DLsite の更新と比べた（AS のスレッドに日付も、比べられる版も書いていないか、AS にあるのは手元の版まで）。AS に新しい版があるかはわからない
    pub dlsite: bool,
    /// DLsite のその更新の版（書いてなければ空）
    pub dlsite_ver: String,
    /// AS の最新のスレッドが投稿された日（わからないか、入っている版がわかっていれば空）
    pub posted: String,
}

impl ByDate {
    /// AS のスレッドが、DLsite の更新のあとに投稿された（新しい版が入っていそう）
    pub fn posted_after(&self) -> bool {
        self.dlsite && !self.posted.is_empty() && self.posted >= self.latest
    }
}

/// AS の最新が手元の版までだと、版の番号で比べてわかっているか
fn as_settled(i: &AsItem) -> bool {
    ["手元と同じ版", "手元の方が新しい"].iter().any(|c| ci_eq(&i.cmp, c))
}

/// 日付で比べる：まず AS の日付版と、手元より新しくなければ DLsite の更新と。手元のほうが後の日付か、同じ日なら None。
/// AS に入っている版がわかっているときに DLsite と比べるのは、Ludifolio が尋ねたもの（設定で選んだときだけ）に限る
fn by_date(o: &OwnedWork, i: &AsItem, same: &str) -> Option<ByDate> {
    let settled = as_settled(i);
    let as_date = version_date(&version_key(&i.version));
    let by_as = as_date.filter(|_| !settled).and_then(|d| newer_by_date(o, i, same, d, false));
    let clear = |d: &ByDate| !d.near && !d.same;
    if by_as.as_ref().is_some_and(clear) {
        return by_as;
    }
    let known = settled || as_date.is_some();
    let by_dlsite = clock::parse_date(&i.dlsite_date)
        .filter(|_| !known || i.asked)
        .and_then(|d| newer_by_date(o, i, same, d, true))
        .map(|mut d| {
            if known {
                d.posted.clear();
            }
            d
        });
    if by_as.is_some() && !by_dlsite.as_ref().is_some_and(clear) {
        return by_as;
    }
    by_dlsite
}

/// 新しいほうの日付 latest（dlsite なら DLsite の更新、ほかは AS の日付版）を、手元と比べる
fn newer_by_date(o: &OwnedWork, i: &AsItem, same: &str, latest: Date, dlsite: bool) -> Option<ByDate> {
    let my_ver = version_key(&o.version);
    // DLsite の版の番号が手元と比べられるなら、日付より先に見る。中から読んだ版は、書き直し忘れて古いことがあるので、日付も見る
    let order = if dlsite {
        compare_work_version(&version_key(&i.dlsite_ver), &my_ver)
    } else {
        None
    };
    if order.is_some_and(|c| c <= 0) {
        return None;
    }
    let sure = order == Some(1) && o.version_from.is_empty();
    // 手元の版が日付版なら、その日。ほかはファイルの日付
    let local: Option<Date> = version_date(&my_ver).or_else(|| clock::parse_date(&o.file_date));
    let days = match local {
        Some(d) => latest.duration_since(d).as_hours() / 24,
        None if order == Some(1) => 0,
        None => return None,
    };
    if local.is_some() && days <= 0 {
        return None;
    }
    Some(ByDate {
        local: local.map(|d| d.to_string()).unwrap_or_default(),
        latest: latest.to_string(),
        days,
        near: local.is_some() && days <= SAME_WITHIN_DAYS && !sure,
        same: clock::parse_date(same).is_some_and(|d| latest <= d),
        dlsite,
        dlsite_ver: if dlsite { i.dlsite_ver.clone() } else { String::new() },
        posted: i.posted.clone(),
    })
}

#[derive(Debug, Clone)]
struct UpdateRow {
    code: String,
    path: String,
    name: String,
    is_archive: bool,
    folder_ver: String,
    inside_ver: String,
    version_from: String,
    local_ver: String,
    latest: String,
    suggested: String,
    url: String,
    title: String,
    by_title: bool,
    fixed: bool,
    by_date: Option<ByDate>,
}

/// 持っている作品のうち、AS の結果で「新しい版あり」のものと、日付から見て新しい版かもしれないもの（by_date）を並べる。
/// フォルダ名の版が AS の最新と同じものは fixed（直した）にして後ろへ
/// （比べたときの手元の版とは比べない。AS Patch Finder で手で入れた版は、フォルダ名と違うことがあるため）
fn update_rows(st: &WebState, info: &AsInfo) -> Vec<UpdateRow> {
    let mut rows: Vec<UpdateRow> = st
        .owned
        .iter()
        .filter(|o| !o.code.is_empty())
        .filter_map(|o| {
            let news = st.news.get(&upper_invariant(&o.code)).filter(|n| !n.date.is_empty());
            let i = match (info.get(&o.code), news) {
                (None, None) => return None,
                (i, n) => with_news(i.cloned().unwrap_or_default(), n),
            };
            let i = &i;
            let folder_ver = folder_version(&o.name);
            let fk = version_key(&folder_ver);
            let mut suggested = suggested_version(i);
            let is = |ver: &str| !fk.is_empty() && ci_eq(&fk, &version_key(ver));
            let mut fixed = is(suggested);
            // 名前を直した記録があるか。AS で比べていない作品（見つからないなど）は、これがなければ、もともと新しい版かもしれない
            let renamed = !st.log_of(&o.code).is_empty();
            let by_date = if ci_eq(&i.cmp, "新しい版あり") || (fixed && fixed_by_date(i, &fk) && (i.found || renamed)) {
                None
            } else {
                let by = by_date(o, i, st.same_of(&o.code));
                // AS にあるのは手元の版まで：入れる版は DLsite のもの
                if i.asked && (as_settled(i) || version_date(&version_key(&i.version)).is_some()) && by.as_ref().is_none_or(|d| d.dlsite) {
                    suggested = dlsite_version(i);
                    fixed = is(suggested);
                }
                if by.is_none() && !(fixed && renamed && i.asked) {
                    return None;
                }
                by
            };
            let inside = !o.version_from.is_empty();
            Some(UpdateRow {
                inside_ver: if inside { o.version.clone() } else { String::new() },
                version_from: version_from_label(&o.version_from).into(),
                code: o.code.clone(),
                path: o.path.clone(),
                name: o.name.clone(),
                is_archive: Path::new(&o.path).is_file(),
                fixed,
                folder_ver,
                local_ver: i.local_ver.clone(),
                latest: i.version.clone(),
                suggested: folder_version_text(suggested),
                url: i.url.clone(),
                title: i.title.clone(),
                by_title: i.by_title,
                by_date,
            })
        })
        .collect();
    let group = |r: &UpdateRow| match &r.by_date {
        _ if r.fixed => 3,
        Some(d) if d.same => 3,
        Some(d) if d.near => 2,
        Some(_) => 1,
        None => 0,
    };
    rows.sort_by_key(|r| (group(r), ci_key(&r.code)));
    rows
}

/// AS の結果に、Ludifolio が DLsite に尋ねた更新を重ねる（拡張機能が送ったもののほうが新しければ、そのまま）
fn with_news(mut i: AsItem, news: Option<&News>) -> AsItem {
    if let Some(n) = news.filter(|n| n.date >= i.dlsite_date) {
        if n.date > i.dlsite_date || !n.ver.is_empty() {
            i.dlsite_ver = n.ver.clone();
        }
        i.dlsite_date = n.date.clone();
        i.asked = true;
    }
    i
}

/// DLsite のいちばん新しい更新の版。書いてなければ日付
fn dlsite_version(i: &AsItem) -> &str {
    if i.dlsite_ver.is_empty() { &i.dlsite_date } else { &i.dlsite_ver }
}

/// フォルダ名に入れる版の案：AS の最新の版。AS に版がなければ、DLsite のいちばん新しい更新の版か日付
fn suggested_version(i: &AsItem) -> &str {
    if i.version.is_empty() { dlsite_version(i) } else { &i.version }
}

/// 日付で比べた作品で、調べたあとにフォルダ名の版（fk）を新しいものにしたか（「直した」で残すため。調べたときからその版なら、もともと新しい）
fn fixed_by_date(i: &AsItem, fk: &str) -> bool {
    let unknown = i.cmp.is_empty() || ci_eq(&i.cmp, "手元と比べられない");
    let dated = !i.dlsite_date.is_empty() || version_date(&version_key(&i.version)).is_some();
    unknown && dated && !ci_eq(fk, &version_key(&i.local_ver))
}

fn is_https(url: &str) -> bool {
    url.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("https://"))
}

/// 画面に渡す形。suggested は「版を ○○ に」に入れる版。undo_log はこの作品の版を直したときの記録（「戻す」に使う）。
/// スレッドの URL は https のものだけ渡す（javascript: などを画面のリンクにしない）
/// 更新の画面の 1 行（持っている作品のうち、AS に手元より新しい版があるもの）
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRowView {
    pub code: String,
    pub title: String,
    pub name: String,
    pub path: String,
    pub is_archive: bool,
    pub local_ver: String,
    pub folder_ver: String,
    /// フォルダ名に版がない作品の、中から読んだ版と、読んだ所（「説明書」など。なければ空）
    pub inside_ver: String,
    pub version_from: String,
    pub latest: String,
    /// AS のページ（https でなければ空）
    pub url: String,
    /// 番号でなく作品名で見つけたもの（要確認）
    pub by_title: bool,
    /// フォルダ名の版を AS の最新にした（直した）
    pub fixed: bool,
    /// 名前を戻すための記録（なければ空）
    pub undo_log: String,
    /// フォルダ名に入れる版の案（AS の最新か、AS に版がなければ DLsite の更新から）
    pub suggested: String,
    /// 版の番号では比べられず、日付で比べたもの（版で比べたものは None）
    pub by_date: Option<ByDate>,
}

impl UpdateRowView {
    /// 日付から見て、新しい版かもしれないもの（済んだもの・同じ版らしいものは除く）
    pub fn maybe(&self) -> bool {
        !self.fixed && self.by_date.as_ref().is_some_and(|d| !d.same && !d.near)
    }
}

fn update_dto(r: &UpdateRow, undo_log: &str) -> UpdateRowView {
    UpdateRowView {
        code: r.code.clone(),
        title: r.title.clone(),
        name: r.name.clone(),
        path: r.path.clone(),
        is_archive: r.is_archive,
        local_ver: r.local_ver.clone(),
        folder_ver: r.folder_ver.clone(),
        inside_ver: r.inside_ver.clone(),
        version_from: r.version_from.clone(),
        latest: r.latest.clone(),
        url: if is_https(&r.url) { r.url.clone() } else { String::new() },
        by_title: r.by_title,
        fixed: r.fixed,
        undo_log: undo_log.to_string(),
        suggested: r.suggested.clone(),
        by_date: r.by_date.clone(),
    }
}

/// 更新の行（AS の結果がまだない・持っている作品がないときは空）。AS の結果の形が違えば Err
pub fn update_dtos(st: &WebState) -> Result<Vec<UpdateRowView>, String> {
    if st.received_at.is_none() || st.owned.is_empty() {
        return Ok(Vec::new());
    }
    let info = from_as_rows(&st.head, &st.rows)?;
    Ok(update_rows(st, &info).iter().map(|r| update_dto(r, st.log_of(&r.code))).collect())
}

/// AS に渡してから 24 時間たつまでで、まだ調べ終わっていなければ「調べている途中」
pub fn checking(st: &WebState) -> bool {
    let Some(at) = st.check_started_at.as_deref().filter(|_| !st.done) else {
        return false;
    };
    let parsed = clock::parse(at, NOW_FORMAT).or_else(|| clock::parse(at, "%Y-%m-%dT%H:%M:%S%.f"));
    let Some(t) = parsed else {
        return false;
    };
    clock::now().duration_since(t) < SignedDuration::from_hours(24)
}

/// 照らし合わせの行の「as」
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AsCellView {
    pub found: bool,
    /// 見つからなかったときの種類（「見つからない」など）
    pub kind: String,
    pub version: String,
    /// https のものだけ（ほかは空）
    pub url: String,
    /// 最新のスレッドが翻訳・パッチのもの
    pub patch: bool,
    /// 番号でなく作品名で見つけたもの（同じ作品か、確かめてもらう）
    pub by_title: bool,
    /// AS Patch Finder で付けた印（「確認済み」「見送り」。なければ空）
    pub mark: String,
}

pub fn as_cell(a: &AsItem) -> AsCellView {
    AsCellView {
        found: a.found,
        kind: a.kind.clone(),
        version: a.version.clone(),
        url: if is_https(&a.url) { a.url.clone() } else { String::new() },
        patch: a.patch,
        by_title: a.by_title,
        mark: a.mark.clone(),
    }
}

/// 持っている作品の 1 件の場所を変える（名前を変えた・戻したあと）。新しい名前に版がなければ、中から読んだ版はそのまま
pub fn set_owned_path(o: &mut OwnedWork, new_path: &str) {
    let l = leaf(new_path).to_string();
    o.path = new_path.to_string();
    o.name = if Path::new(new_path).is_file() {
        // GetFileNameWithoutExtension（最後の . より前）
        l.rfind('.').map_or(l.clone(), |i| l[..i].to_string())
    } else {
        l
    };
    let named = folder_version(&o.name);
    if !named.is_empty() || o.version_from.is_empty() {
        o.version = named;
        o.version_from.clear();
    }
}

/// フォルダを動かした・消したあと、持っている作品の場所を直す。moves は（元, 今）、removed は（消したもの, 残したほう。なければ空）。
/// 場所が変わった作品の「名前を元に戻す」の記録は、もう戻せないので外す。戻り値: 変わったか
pub fn follow_folder_changes(st: &mut WebState, moves: &[(String, String)], removed: &[(String, String)]) -> bool {
    let mut touched: Vec<String> = Vec::new();
    let trim = |p: &str| p.trim_end_matches(SEP).to_string();
    for (old, new) in moves {
        let (old, new) = (trim(old), trim(new));
        if old.is_empty() || new.is_empty() {
            continue;
        }
        for o in st.owned.iter_mut() {
            if let Some(p) = crate::library::convert_under_path(&trim(&o.path), &old, &new) {
                set_owned_path(o, &p);
                touched.push(o.code.clone());
            }
        }
    }
    for (del, kept) in removed.iter().filter(|(d, _)| !d.is_empty()) {
        st.owned.retain_mut(|o| {
            if !rename::same_or_under(&o.path, del) {
                return true;
            }
            touched.push(o.code.clone());
            if !kept.is_empty() {
                // 中から読んだ版と日付は、消したほうのもの
                o.version_from.clear();
                o.file_date.clear();
                set_owned_path(o, &trim(kept));
            }
            !kept.is_empty()
        });
    }
    st.logs.retain(|(k, _)| !touched.iter().any(|c| ci_eq(c, k)));
    !touched.is_empty()
}

pub const BUSY: &str = "ほかの処理が動いています。終わるのを待ってください。";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn versions() {
        assert_eq!(folder_version("架空の冒険2 v1.02 [RJ01000001]"), "1.02");
        assert_eq!(folder_version("game_v1_2"), "1.2");
        assert_eq!(folder_version("Ver.1.0.3"), "1.0.3");
        assert_eq!(folder_version("dev1.0"), "");
        assert_eq!(folder_version("v1.0.zip"), "");
        assert_eq!(version_key(" Ver. 1.10A "), "1.10a");
        assert_eq!(folder_version_text("2023/11/13"), "v2023-11-13");
        assert_eq!(folder_version_text("v"), "");
        assert_eq!(
            versioned_name("架空の冒険2 v1.02 [RJ01000001]", "v1.10", ""),
            "架空の冒険2 v1.10 [RJ01000001]"
        );
        assert_eq!(versioned_name("架空の冒険", "v2", ".ZIP"), "架空の冒険 v2.ZIP");
        assert!(version_reads_back("架空の冒険 v2.ZIP", "v2", ".zip"));
        assert!(!version_reads_back("架空の冒険 v最新", "v最新", ""));
    }

    #[test]
    fn store_works_are_owned_by_folder_name() {
        let d = temp_dir("owned-stores");
        for n in [
            "Steam 1234560 架空の空 v1.02",
            "FANZA d_123456 架空の海",
            "架空の冒険 [RJ01000001]",
            "番号のない作品",
        ] {
            std::fs::create_dir_all(d.join(n)).unwrap();
        }
        let (cands, _) = owned::game_candidates(&[d.to_string_lossy().into_owned()], 1).unwrap();
        let mut w = owned_works(&[], "", &d.join("ない"), &cands, 0.6, &Links::default()).unwrap();
        w.sort_by(|a, b| a.code.cmp(&b.code));
        let got: Vec<(&str, &str)> = w.iter().map(|o| (o.code.as_str(), o.version.as_str())).collect();
        assert_eq!(got, [("FANZA d_123456", ""), ("RJ01000001", ""), ("Steam 1234560", "1.02")]);
        let _ = std::fs::remove_dir_all(&d);

        assert_eq!(title_of_name("Steam 1234560 架空の空 v1.02"), "架空の空");
        assert_eq!(title_of_name("FANZA d_123456 架空の海 Ver.1.0 体験版"), "架空の海 体験版");
        assert_eq!(title_of_name("BOOTH 42"), "");
        assert_eq!(title_of_name("架空の旅"), "架空の旅");

        assert_eq!(shown_title("[RJ01000001] 架空の冒険 v1.02"), "架空の冒険");
        assert_eq!(shown_title("架空の冒険 v1.02 [RJ01000001]"), "架空の冒険");
        assert_eq!(shown_title("Steam 1234560 架空の空 v1.02"), "架空の空");
        assert_eq!(shown_title("RJ01000001"), "");
    }

    #[test]
    fn as_rows_found_by_title() {
        let head = s(&["作品コード", "種類", "見つけ方", "最新", "バージョン", "URL", "手元と比べて"]);
        let row = |code: &str, how: &str| s(&[code, "スレッド", how, "★", "v1.10", "https://x/", "新しい版あり"]);
        let info = from_as_rows(&head, &[row("Steam 1234560", "作品名"), row("RJ01000001", "コード")]).unwrap();
        let owned = |code: &str| OwnedWork {
            code: code.into(),
            name: "架空 v1.02".into(),
            ..OwnedWork::default()
        };
        // 番号の大文字小文字がちがっても合う
        let st = WebState {
            owned: vec![owned("Steam 1234560"), owned("RJ01000001")],
            ..WebState::default()
        };
        let rows = update_rows(&st, &info);
        let got: Vec<(&str, bool)> = rows.iter().map(|r| (r.code.as_str(), r.by_title)).collect();
        assert_eq!(got, [("RJ01000001", false), ("Steam 1234560", true)]);
    }

    /// 版の番号で比べられない作品は、手元のファイルの日付と AS の日付版で比べる
    #[test]
    fn rows_by_date() {
        let head = s(&["作品コード", "種類", "最新", "バージョン", "URL", "手元と比べて"]);
        let row = |n: u32, ver: &str, cmp: &str| s(&[&format!("RJ0100000{n}"), "スレッド", "★", ver, "https://x/", cmp]);
        let owned = |n: u32, name: &str, date: &str| OwnedWork {
            code: format!("RJ0100000{n}"),
            name: name.into(),
            version: folder_version(name),
            file_date: date.into(),
            ..OwnedWork::default()
        };
        let mut st = WebState {
            received_at: Some("2026-12-01T10:00:00".into()),
            head,
            rows: vec![
                row(1, "2023-11-13", ""),
                row(2, "2023-11-13", "手元と比べられない"),
                row(3, "2023-11-13", ""),
                row(4, "2023-11-13", ""),
                row(5, "2023-11-13", "手元と同じ版"),
                row(6, "v1.10", ""),
                row(7, "", ""),
                row(8, "v1.10", "新しい版あり"),
                row(9, "2023-11-13", ""),
            ],
            owned: vec![
                owned(1, "同じ版らしい", "2023-11-06"),
                owned(2, "番号で書いた v1.02", "2023-11-05"),
                owned(3, "手元が同じ日", "2023-11-13"),
                owned(4, "日付がわからない", ""),
                owned(5, "版で比べた v23.11.13", "2023-01-01"),
                owned(6, "AS は番号", "2023-01-01"),
                owned(7, "AS に版がない", "2023-01-01"),
                owned(8, "版で比べた v1.02", "2023-01-01"),
                owned(9, "取り込んだ v2023-11-13", "2023-11-12"),
            ],
            ..WebState::default()
        };
        // 番号の終わり・直した・日付（何日あと・同じ版らしい・同じ版だと確かめた）
        type Line = (String, bool, Option<(i64, bool, bool)>);
        let got = |st: &WebState| -> Vec<Line> {
            let v = update_dtos(st).unwrap();
            v.into_iter()
                .map(|r| (r.code[9..].to_string(), r.fixed, r.by_date.map(|d| (d.days, d.near, d.same))))
                .collect()
        };
        let line = |n: u32, fixed, d| -> Line { (n.to_string(), fixed, d) };
        // 版で比べたもの → 新しい版かも（8 日から）→ 同じ版らしい（7 日まで）→ 直した
        let near = line(1, false, Some((7, true, false)));
        assert_eq!(
            got(&st),
            [
                line(8, false, None),
                line(2, false, Some((8, false, false))),
                near.clone(),
                line(9, true, None)
            ]
        );
        let r = update_dtos(&st).unwrap().remove(1);
        assert_eq!((r.suggested.as_str(), r.folder_ver.as_str()), ("v2023-11-13", "1.02"));

        // 同じ版だと確かめたら後ろへ。もっと新しいものが出たら、また並ぶ
        st.set_same("rj01000002", Some("2023-11-13"));
        assert_eq!(got(&st)[1..3], [near.clone(), line(2, false, Some((8, false, true)))]);
        st.rows[1][3] = "2023-12-01".into();
        assert_eq!(got(&st)[1..3], [line(2, false, Some((26, false, false))), near]);
        st.set_same("RJ01000002", None);
        assert!(st.same.is_empty());
    }

    /// AS の最新に版が書いていないか、手元の版がわからない作品は、DLsite のいちばん新しい更新と比べる
    #[test]
    fn rows_by_dlsite_updates() {
        // 手元の版・読んだ所・ファイルの日付・AS の版・DLsite の更新日と版 → （何日あと・同じ版らしい）
        let days = |ver: &str, from: &str, date: &str, as_ver: &str, dl: (&str, &str)| {
            let o = OwnedWork {
                version: ver.into(),
                version_from: from.into(),
                file_date: date.into(),
                ..OwnedWork::default()
            };
            let i = AsItem {
                version: as_ver.into(),
                dlsite_date: dl.0.into(),
                dlsite_ver: dl.1.into(),
                posted: "2024-02-10".into(),
                ..AsItem::default()
            };
            by_date(&o, &i, "").map(|d| {
                assert!(d.dlsite && d.posted_after());
                (d.days, d.near)
            })
        };
        let feb = ("2024-02-03", "");
        assert_eq!(days("", "", "2024-01-01", "", feb), Some((33, false)));
        assert_eq!(days("1.00", "", "2024-01-01", "", feb), Some((33, false)));
        assert_eq!(days("", "", "2024-01-31", "", feb), Some((3, true)));
        // AS に番号があっても、手元の版がわからないとき
        assert_eq!(days("", "", "2024-01-01", "v1.10", feb), Some((33, false)));
        // 手元のほうが新しい・手元の日付がわからない・DLsite に更新がない
        assert_eq!(days("", "", "2024-02-03", "", feb), None);
        assert_eq!(days("", "", "", "", feb), None);
        assert_eq!(days("", "", "2024-01-01", "", ("", "")), None);
        // 手元の版が日付版なら、その日と比べる
        assert_eq!(days("2024-02-03", "", "2024-01-01", "", feb), None);
        // DLsite の版の番号で比べられるとき：同じか古ければ出さない。フォルダ名の版なら、日付が近くても、わからなくても出す
        let ver = ("2024-02-03", "1.05");
        assert_eq!(days("1.05", "", "2024-01-01", "", ver), None);
        assert_eq!(days("1.05", "readme", "2024-01-01", "", ver), None);
        assert_eq!(days("1.04", "", "2024-01-31", "", ver), Some((3, false)));
        assert_eq!(days("1.04", "readme", "2024-01-31", "", ver), Some((3, true)));
        assert_eq!(days("1.04", "readme", "", "", ver), Some((0, false)));
        // スレッドが更新より前なら、新しい版が入っているとは言えない
        let d = ByDate {
            dlsite: true,
            latest: "2024-02-03".into(),
            posted: "2024-02-02".into(),
            ..ByDate::default()
        };
        assert!(!d.posted_after());
    }

    /// DLsite の更新と比べた作品のフォルダ名を直すと「直した」になる。もともとその版の作品は並べない
    #[test]
    fn fixed_after_dlsite_updates() {
        let head = [
            "作品コード",
            "種類",
            "最新",
            "バージョン",
            "URL",
            "手元の版",
            "手元と比べて",
            "投稿日",
            "DLsite の更新日",
            "DLsite の版",
        ];
        let row =
            |code: &str, local: &str, dl: [&str; 2]| s(&[code, "スレッド", "★", "", "https://x/", local, "", "2024-02-10", dl[0], dl[1]]);
        let owned = |code: &str, name: &str| OwnedWork {
            code: code.into(),
            name: name.into(),
            version: folder_version(name),
            file_date: "2023-10-01".into(),
            ..OwnedWork::default()
        };
        let mut st = WebState {
            received_at: Some("2026-12-01T10:00:00".into()),
            head: s(&head),
            rows: vec![
                row("RJ01000001", "", ["2024-02-03", "1.05"]),
                row("RJ01000002", "", ["2024-02-03", ""]),
                row("RJ01000003", "1.05", ["2024-02-03", "1.05"]),
            ],
            owned: vec![
                owned("RJ01000001", "架空の庭"),
                owned("RJ01000002", "架空の空"),
                owned("RJ01000003", "架空の海 v1.05"),
            ],
            ..WebState::default()
        };
        let got = |st: &WebState| -> Vec<(String, String, bool)> {
            let v = update_dtos(st).unwrap();
            v.into_iter().map(|r| (r.code, r.suggested, r.fixed)).collect()
        };
        let line = |code: &str, ver: &str, fixed: bool| (code.to_string(), ver.to_string(), fixed);
        assert_eq!(
            got(&st),
            [line("RJ01000001", "v1.05", false), line("RJ01000002", "v2024-02-03", false)]
        );
        st.owned[0].name = "架空の庭 v1.05".into();
        st.owned[1].name = "架空の空 v2024-02-03".into();
        assert_eq!(
            got(&st),
            [line("RJ01000001", "v1.05", true), line("RJ01000002", "v2024-02-03", true)]
        );
    }

    /// Ludifolio が DLsite に尋ねた更新は、AS で見つからない作品と、AS にあるのが手元の版までの作品でも比べる
    #[test]
    fn rows_by_asked_updates() {
        let head = s(&[
            "作品コード",
            "種類",
            "最新",
            "バージョン",
            "URL",
            "手元の版",
            "手元と比べて",
            "投稿日",
        ]);
        let row = |n: u32, ver: &str, cmp: &str| s(&[&format!("RJ0100000{n}"), "スレッド", "★", ver, "https://x/", "", cmp, "2024-02-10"]);
        let owned = |n: u32, name: &str| OwnedWork {
            code: format!("RJ0100000{n}"),
            name: name.into(),
            version: folder_version(name),
            file_date: "2023-10-01".into(),
            ..OwnedWork::default()
        };
        let news = |date: &str, ver: &str| News {
            at: 1,
            date: date.into(),
            ver: ver.into(),
        };
        let mut st = WebState {
            received_at: Some("2026-12-01T10:00:00".into()),
            head,
            rows: vec![
                s(&["RJ01000001", "なし"]),
                row(3, "v1.10", "手元と同じ版"),
                row(4, "2023-10-01", ""),
                row(5, "2023-11-13", ""),
                row(6, "v1.20", "新しい版あり"),
                row(7, "v1.10", "手元と同じ版"),
            ],
            owned: vec![
                owned(1, "AS にない"),
                owned(2, "まだ AS で調べていない v1.05"),
                owned(3, "AS と同じ版 v1.10"),
                owned(4, "AS の日付と同じ"),
                owned(5, "AS のほうにもある"),
                owned(6, "版で比べた v1.10"),
                owned(7, "DLsite に更新がない v1.10"),
            ],
            ..WebState::default()
        };
        // 尋ねていなければ、これまでどおり
        let got = |st: &WebState| -> Vec<(String, String, bool, bool)> {
            let v = update_dtos(st).unwrap();
            v.into_iter()
                .map(|r| (r.code[9..].to_string(), r.suggested.clone(), r.fixed, r.maybe()))
                .collect()
        };
        let line = |n: u32, ver: &str, fixed: bool, maybe: bool| (n.to_string(), ver.to_string(), fixed, maybe);
        assert_eq!(got(&st), [line(6, "v1.20", false, false), line(5, "v2023-11-13", false, true)]);
        for n in 1..=6 {
            st.news
                .insert(format!("RJ0100000{n}"), news("2024-02-03", if n == 1 { "" } else { "1.15" }));
        }
        st.news.insert("RJ01000007".into(), news("", ""));
        // もともとその版のものは出ない（3 は、DLsite のほうが新しい）。AS の日付で新しいとわかるものは、AS のまま
        st.news.get_mut("RJ01000002").unwrap().ver = "1.05".into();
        let want = [
            line(6, "v1.20", false, false),
            line(1, "v2024-02-03", false, true),
            line(3, "v1.15", false, true),
            line(4, "v1.15", false, true),
            line(5, "v2023-11-13", false, true),
        ];
        assert_eq!(got(&st), want);
        // 入っている版がわかっているスレッドを「新しい版が入っていそう」と言わない
        let v = update_dtos(&st).unwrap();
        let by = |n: usize| v[n].by_date.as_ref().unwrap();
        assert!(by(2).dlsite && !by(2).posted_after() && !by(3).posted_after());
        assert!(!by(4).dlsite);

        // 同じ版だと確かめたら、かもしれないものから外れる
        st.set_same("RJ01000003", Some("2024-02-03"));
        assert!(!update_dtos(&st).unwrap().iter().any(|r| r.code == "RJ01000003" && r.maybe()));
        // 名前を直したら「直した」で残る（戻せるように）
        st.owned[0].name = "AS にない v2024-02-03".into();
        st.owned[2].name = "AS と同じ版 v1.15".into();
        for n in [0, 2] {
            st.owned[n].version = folder_version(&st.owned[n].name);
            let code = st.owned[n].code.clone();
            st.set_log(&code, "記録.json".into());
        }
        let v = got(&st);
        assert!(
            v.contains(&line(1, "v2024-02-03", true, false)) && v.contains(&line(3, "v1.15", true, false)),
            "{v:?}"
        );
    }

    #[test]
    fn as_rows() {
        let head = s(&["\u{feff}作品コード", "種類", "最新", "バージョン", "URL", "手元と比べて", "印"]);
        let rows = vec![
            s(&[" rj01000001 ", "スレッド", "", "v0.9", "https://x/old", "", "★印"]),
            s(&["RJ01000001", "スレッド", "★", "v1.10", "https://x/new", "新しい版あり"]),
            s(&["RJ01000002", "なし"]),
            s(&["", ""]),
            s(&["RJ01000003"]),
        ];
        let info = from_as_rows(&head, &rows).unwrap();
        assert_eq!(info.len(), 3);
        let a = info.get("rj01000001").unwrap();
        assert_eq!(
            (a.found, a.count, a.version.as_str(), a.url.as_str()),
            (true, 2, "v1.10", "https://x/new")
        );
        assert_eq!(a.mark, "★印");
        assert_eq!(info.get("RJ01000002").unwrap().kind, "なし");
        assert!(from_as_rows(&s(&["作品コード"]), &[]).unwrap_err().contains("「種類」"));
    }

    #[test]
    fn state_round_trip_and_broken() {
        let d = temp_dir("state");
        let p = d.join("as-results.json");
        assert_eq!(read_web_state(&p).unwrap(), WebState::default());
        let mut st = WebState {
            received_at: Some("2026-12-01T10:00:00".into()),
            head: s(&["作品コード", "<&'>"]),
            rows: vec![s(&["RJ01000001", "x"]), vec![]],
            owned: vec![OwnedWork {
                code: "RJ01000001".into(),
                path: r"C:\g\a".into(),
                name: "a".into(),
                version: "1.2".into(),
                version_from: "readme".into(),
                file_date: "2023-11-12".into(),
            }],
            done: true,
            ..WebState::default()
        };
        st.set_log("rj01000001", "l1".into());
        st.set_log("RJ01000001", "l2".into());
        st.set_same("RJ01000001", Some("2023-11-13"));
        save_web_state(&p, &st).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.starts_with(r#"{"ReceivedAt":"2026-12-01T10:00:00","OwnedAt":null,"#), "{text}");
        assert!(text.contains(r"\u003c\u0026\u0027\u003e"));
        assert_eq!(read_web_state(&p).unwrap(), st);
        std::fs::write(&p, "{ 壊れた").unwrap();
        assert_eq!(read_web_state(&p).unwrap(), WebState::default());
        assert!(
            std::fs::read_dir(&d)
                .unwrap()
                .any(|e| e.unwrap().file_name().to_string_lossy().contains(".broken-"))
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn owned_works_follow_moves_and_deletes() {
        use crate::testutil::win;
        let w = |code: &str, path: &str| {
            let mut o = OwnedWork {
                code: code.into(),
                ..OwnedWork::default()
            };
            set_owned_path(&mut o, &win(path));
            o
        };
        let mut st = WebState {
            owned: vec![
                w("RJ01", r"C:\g\a v1.0"),
                w("RJ02", r"C:\g\b\中"),
                w("RJ03", r"C:\g\c v1"),
                w("RJ04", r"C:\g\d"),
            ],
            ..WebState::default()
        };
        for c in ["RJ01", "RJ03", "RJ04"] {
            st.set_log(c, "log".into());
        }
        let pair = |a: &str, b: &str| (win(a), if b.is_empty() { String::new() } else { win(b) });
        let moves = [pair(r"C:\g\a v1.0\", r"C:\g\a v1.1"), pair(r"c:\G\B", r"C:\g\b2")];
        let removed = [pair(r"C:\g\c v1", r"C:\g\c v2.0"), pair(r"C:\g\d", "")];
        assert!(follow_folder_changes(&mut st, &moves, &removed));
        let got: Vec<(&str, String, &str)> = st
            .owned
            .iter()
            .map(|o| (o.code.as_str(), o.path.clone(), o.version.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("RJ01", win(r"C:\g\a v1.1"), "1.1"),
                ("RJ02", win(r"C:\g\b2\中"), ""),
                ("RJ03", win(r"C:\g\c v2.0"), "2.0")
            ]
        );
        // 中から読んだ版は、名前に版が入るまで残る。消したほうのものは残さない
        let mut st = WebState {
            owned: vec![w("RJ05", r"C:\g\e"), w("RJ06", r"C:\g\f"), w("RJ07", r"C:\g\h")],
            ..WebState::default()
        };
        for o in &mut st.owned {
            (o.version, o.version_from) = ("1.4".into(), "readme".into());
        }
        let moves = [pair(r"C:\g\e", r"C:\g\e2"), pair(r"C:\g\f", r"C:\g\f v1.5")];
        assert!(follow_folder_changes(&mut st, &moves, &[pair(r"C:\g\h", r"C:\g\h2")]));
        let got: Vec<(&str, &str)> = st.owned.iter().map(|o| (o.version.as_str(), o.version_from.as_str())).collect();
        assert_eq!(got, [("1.4", "readme"), ("1.5", ""), ("", "")]);
        // 場所が変わったものの「元に戻す」は外す
        assert!(st.logs.is_empty());
        // 関係のない場所なら、何も変えない
        assert!(!follow_folder_changes(
            &mut st,
            &[pair(r"C:\g\x", r"C:\g\y")],
            &[pair(r"C:\g\a", "")]
        ));
    }

    #[test]
    fn tsv_split() {
        let (h, r) = split_tsv("a\tb\r\n\r\n  \nc\td\n").unwrap();
        assert_eq!(h, s(&["a", "b"]));
        assert_eq!(r, vec![s(&["c", "d"])]);
        assert!(split_tsv(" \r\n").is_err());
    }
}
