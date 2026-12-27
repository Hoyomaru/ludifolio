// ブラウザ（Chrome / Edge）の Bookmarks ファイルを扱う部品（owned-core.ps1 の Get-BookmarkFolderNodes・Remove-BookmarksByCode・
// Backup-BookmarksFile・Save-BookmarksJson・Test-BookmarksSynced・Get-EdgeProfileDir・Get-BookmarkRootIndex・Get-RunningBrowser・
// Wait-FileChanged・New-BookmarkOpUrls）。項目の名前は PowerShell と同じく大文字小文字を区別しない

use crate::fsx;
use crate::settings::read_json;
use crate::title::{ci_capture1, ci_eq, ci_is_match, ci_key, find_code};
use crate::values::{get_ci, get_ci_mut, items, ps_string, remove_ci, truthy};
use fancy_regex::Regex;
use platform::clock;
use platform::sys;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

static DLSITE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"dlsite\.com").unwrap());
static EDGE_PROFILE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\microsoft\\edge\\user data\\([^\\]+)\\bookmarks(?=\n?\z)").unwrap());

fn is_type(node: &Value, want: &str) -> bool {
    node.as_object()
        .and_then(|o| get_ci(o, "type"))
        .is_some_and(|t| ci_eq(&ps_string(t), want))
}

fn name_of(node: &Value) -> String {
    node.as_object().and_then(|o| get_ci(o, "name")).map(ps_string).unwrap_or_default()
}

fn field<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    node.as_object().and_then(|o| get_ci(o, name))
}

/// 道順（「ブックマーク バー / DLsite気になる」の形）に一致するフォルダ。一致したフォルダの中は探さない
pub fn folder_nodes<'a>(json: &'a Value, folder: &str) -> Vec<&'a Value> {
    fn visit<'a>(node: &'a Value, prefix: &str, folder: &str, out: &mut Vec<&'a Value>) {
        let Some(children) = field(node, "children") else { return };
        for c in items(children) {
            if is_type(c, "folder") {
                let p = format!("{prefix} / {}", name_of(c));
                if ci_eq(&p, folder) {
                    out.push(c);
                } else {
                    visit(c, &p, folder, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    if let Some(Value::Object(roots)) = field(json, "roots") {
        for r in roots.values() {
            if r.is_object() && field(r, "children").is_some_and(truthy) {
                visit(r, &name_of(r), folder, &mut out);
            }
        }
    }
    out
}

/// folder_nodes の書き換える版（見つけたフォルダごとに f を呼ぶ）
fn for_each_folder_mut(json: &mut Value, folder: &str, f: &mut dyn FnMut(&mut Value)) {
    fn visit(node: &mut Value, prefix: &str, folder: &str, f: &mut dyn FnMut(&mut Value)) {
        let Some(children) = node.as_object_mut().and_then(|o| get_ci_mut(o, "children")) else {
            return;
        };
        let list: Vec<&mut Value> = match children {
            Value::Array(a) => a.iter_mut().collect(),
            other => vec![other],
        };
        for c in list {
            if is_type(c, "folder") {
                let p = format!("{prefix} / {}", name_of(c));
                if ci_eq(&p, folder) {
                    f(c);
                } else {
                    visit(c, &p, folder, f);
                }
            }
        }
    }
    if let Some(Value::Object(roots)) = json.as_object_mut().and_then(|o| get_ci_mut(o, "roots")) {
        for r in roots.values_mut() {
            if r.is_object() && field(r, "children").is_some_and(truthy) {
                let name = name_of(r);
                visit(r, &name, folder, f);
            }
        }
    }
}

/// フォルダの中から、RJ 番号が codes にある DLsite のブックマークを外す（サブフォルダも見る）。外したものの名前を removed に足す
fn prune(node: &mut Value, codes: &HashSet<String>, removed: &mut Vec<String>) {
    let Some(children) = node.as_object_mut().and_then(|o| get_ci_mut(o, "children")) else {
        return;
    };
    if children.is_null() {
        return;
    }
    let list = match std::mem::take(children) {
        Value::Array(a) => a,
        other => vec![other],
    };
    let mut keep = Vec::with_capacity(list.len());
    for mut c in list {
        if is_type(&c, "url") {
            let url = field(&c, "url").map(ps_string).unwrap_or_default();
            if ci_is_match(&DLSITE_RE, &url) && find_code(&url).is_some_and(|code| codes.contains(&code)) {
                removed.push(name_of(&c));
                continue;
            }
        }
        if is_type(&c, "folder") {
            prune(&mut c, codes, removed);
        }
        keep.push(c);
    }
    *children = Value::Array(keep);
}

pub struct Removed {
    /// 消したブックマークの名前
    pub removed: Vec<String>,
    /// バックアップのパス（何も消さなければ None）
    pub backup: Option<PathBuf>,
}

/// 指定した RJ 番号（大文字）のブックマークを消す。フォルダや DLsite 以外のブックマークには触れない。
/// folder を指定すると、そのフォルダの中（サブフォルダ含む）だけから消す。消すものがあれば、先にバックアップを取る
pub fn remove_by_code(path: &Path, codes: &HashSet<String>, backup_dir: &Path, folder: &str) -> Result<Removed, String> {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut json = read_json(&full).map_err(|e| format!("ブックマークのファイルを読めません（{}）: {e}", full.display()))?;
    let mut removed = Vec::new();
    if folder.is_empty() {
        if let Some(Value::Object(roots)) = json.as_object_mut().and_then(|o| get_ci_mut(o, "roots")) {
            for r in roots.values_mut() {
                if r.is_object() {
                    prune(r, codes, &mut removed);
                }
            }
        }
    } else {
        for_each_folder_mut(&mut json, folder, &mut |node| prune(node, codes, &mut removed));
    }
    if removed.is_empty() {
        return Ok(Removed { removed, backup: None });
    }
    let backup = backup_file(&full, backup_dir, "").map_err(|e| format!("ブックマークのバックアップを取れません: {e}"))?;
    save_json(&full, &mut json).map_err(|e| format!("ブックマークを書き換えられません（{}）: {e}", full.display()))?;
    Ok(Removed {
        removed,
        backup: Some(backup),
    })
}

/// Bookmarks ファイルのブラウザ（Edge / Chrome / Other）。パスから見る
pub fn browser_tag(path: &Path) -> &'static str {
    let k = ci_key(&win_form(&path.to_string_lossy()));
    if k.contains(r"\microsoft\edge\") {
        "Edge"
    } else if k.contains(r"\google\chrome\") {
        "Chrome"
    } else {
        "Other"
    }
}

/// Bookmarks ファイルをバックアップのフォルダに写し、そのパスを返す。
/// 名前は「Bookmarks-<Chrome/Edge/Other>[-<tag>]-<日時>」（「バックアップから戻す」は頭のブラウザで戻し先を確かめる）
pub fn backup_file(path: &Path, backup_dir: &Path, tag: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(backup_dir)?;
    let mut prefix = browser_tag(path).to_string();
    if !tag.is_empty() {
        prefix = format!("{prefix}-{tag}");
    }
    // 同じ秒に何本か取る（プロフィールが 2 つ）ことがあるので、すでにあれば -2・-3 … を付けて上書きしない
    let base = format!("Bookmarks-{prefix}-{}", clock::now().strftime("%Y%m%d-%H%M%S"));
    let mut bk = backup_dir.join(&base);
    let mut n = 2;
    while bk.exists() {
        bk = backup_dir.join(format!("{base}-{n}"));
        n += 1;
    }
    std::fs::copy(path, &bk)?;
    Ok(bk)
}

/// 書き換えた Bookmarks を保存する。checksum は中身が変わると合わなくなるので外す（ブラウザが次回起動時に作り直す）。
/// 書いている途中で止まってもブックマークが壊れないよう、横の .tmp に書いてから差し替える（ブラウザと同じく 3 文字の字下げ）
pub fn save_json(path: &Path, json: &mut Value) -> std::io::Result<()> {
    if let Some(o) = json.as_object_mut() {
        remove_ci(o, "checksum");
    }
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, serde_json::ser::PrettyFormatter::with_indent(b"   "));
    json.serialize(&mut ser).map_err(std::io::Error::other)?;
    fsx::write_text_safely(path, &String::from_utf8_lossy(&buf))
}

/// Bookmarks に sync_metadata があって空でなければ、同期がオンとみなす。
/// 同期がオンのファイルを外から書き換えると、次に起動したとき同期で戻される
pub fn is_synced(path: &Path) -> bool {
    read_json(path).is_ok_and(|j| !field(&j, "sync_metadata").map(ps_string).unwrap_or_default().trim().is_empty())
}

/// Edge の Bookmarks なら、そのプロフィールのフォルダ名（Default・Profile 2 など）。ほかは空
pub fn edge_profile_dir(path: &str) -> String {
    ci_capture1(&EDGE_PROFILE_RE, &win_form(path)).unwrap_or_default()
}

/// 見分けの式は \ で書いてあるので、ほかの OS のパス（/ 区切り）は \ にそろえてから見る。Windows ではそのまま
fn win_form(path: &str) -> std::borrow::Cow<'_, str> {
    if crate::pathsep::SEP == '\\' {
        path.into()
    } else {
        path.replace(crate::pathsep::SEP, "\\").into()
    }
}

/// フォルダの道順の最初（ルートの名前）が、ルートの何番目か（0=お気に入りバー、1=その他、2=モバイル）。
/// 拡張機能は、ルートの名前が合わないとき（言語の違いなど）この位置で探す。見つからなければ -1
pub fn root_index(path: &Path, folder: &str) -> i64 {
    if folder.is_empty() {
        return -1;
    }
    let first = folder.split(" / ").next().unwrap_or_default();
    let Ok(json) = read_json(path) else { return -1 };
    let roots = field(&json, "roots");
    for (i, key) in ["bookmark_bar", "other", "synced"].iter().enumerate() {
        if let Some(r) = roots.and_then(|r| field(r, key))
            && truthy(r)
            && ci_eq(&name_of(r), first)
        {
            return i as i64;
        }
    }
    -1
}

/// Bookmarks ファイルを使っているブラウザが起動中なら、そのプロセス名（起動していなければ空）
pub fn running_browsers(path: &Path) -> Vec<String> {
    let want: &[&str] = match browser_tag(path) {
        "Edge" => &["msedge"],
        "Chrome" => &["chrome"],
        _ => &["chrome", "msedge"],
    };
    let names = sys::process_names();
    want.iter()
        .filter(|w| names.iter().any(|n| n.eq_ignore_ascii_case(w)))
        .map(|w| w.to_string())
        .collect()
}

/// ファイルの更新日時（読めなければ None）
pub fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// ファイルの更新日時が since から変わるのを、最大 timeout だけ待つ。変わったら true
pub fn wait_file_changed(path: &Path, since: SystemTime, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if modified(path).is_some_and(|m| m != since) {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// [uri]::EscapeDataString（RFC 3986 の予約されていない文字のほかは %XX にする）
pub fn escape_data_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// PowerShell 5.1 の ConvertTo-Json -Compress と同じ形の JSON（< > & ' を \u003c などにする。長さで分けるので合わせる）
pub fn ps_compact_json(v: &Value) -> String {
    v.to_string()
        .replace('<', r"\u003c")
        .replace('>', r"\u003e")
        .replace('&', r"\u0026")
        .replace('\'', r"\u0027")
}

/// 拡張機能に渡す URL（https://www.dlsite.com/maniax/#gpt-bookmarks=<JSON>）を作る（消す操作）。
/// 1 本が max_len を超えるなら、codes を分けて何本かにする
pub fn delete_op_urls(folder: &str, codes: &[String], root: i64, max_len: usize) -> Vec<String> {
    let make = |part: &[String]| {
        let o = json!({ "v": 1, "op": "delete", "folder": folder, "root": root, "codes": part, "items": [], "sub": "" });
        format!(
            "https://www.dlsite.com/maniax/#gpt-bookmarks={}",
            escape_data_string(&ps_compact_json(&o))
        )
    };
    let list: Vec<String> = codes.iter().filter(|c| !c.is_empty()).cloned().collect();
    let mut urls = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for x in list {
        cur.push(x.clone());
        if cur.len() > 1 && make(&cur).len() > max_len {
            cur.pop();
            urls.push(make(&cur));
            cur = vec![x];
        }
    }
    if !cur.is_empty() || urls.is_empty() {
        urls.push(make(&cur));
    }
    urls
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    fn sample() -> Value {
        let u = |code: &str, name: &str| json!({ "type": "url", "name": format!("{name} | DLsite"), "url": format!("https://www.dlsite.com/maniax/work/=/product_id/{code}.html") });
        json!({
            "checksum": "x",
            "roots": {
                "bookmark_bar": { "name": "ブックマーク バー", "type": "folder", "children": [
                    { "name": "架空の棚", "type": "Folder", "children": [u("RJ01000001", "架空の冒険2"), u("RJ01000006", "架空の旅路"),
                        { "name": "奥", "type": "folder", "children": [u("RJ01000007", "夜明け")] }] },
                    u("RJ01000009", "棚の外"),
                    { "type": "url", "name": "ほかのお店", "url": "https://example.invalid/RJ01000001" }
                ] },
                "other": { "name": "その他のブックマーク", "type": "folder", "children": [] }
            },
            "version": 1
        })
    }

    #[test]
    fn folders_and_remove() {
        let j = sample();
        assert_eq!(folder_nodes(&j, "ブックマーク バー / 架空の棚").len(), 1);
        assert_eq!(folder_nodes(&j, "ブックマーク バー / 架空の棚 / 奥").len(), 1);
        assert_eq!(folder_nodes(&j, "その他のブックマーク").len(), 0);
        let d = temp_dir("bm");
        let p = d.join("Bookmarks");
        std::fs::write(&p, j.to_string()).unwrap();
        let codes: HashSet<String> = ["RJ01000001".into(), "RJ01000007".into(), "RJ01000009".into()].into();
        let r = remove_by_code(&p, &codes, &d.join("bk"), "ブックマーク バー / 架空の棚").unwrap();
        assert_eq!(r.removed, ["架空の冒険2 | DLsite", "夜明け | DLsite"]);
        let bk = r.backup.unwrap();
        assert!(bk.file_name().unwrap().to_string_lossy().starts_with("Bookmarks-Other-"));
        let after = read_json(&p).unwrap();
        assert!(after.get("checksum").is_none());
        let text = after.to_string();
        assert!(!text.contains("RJ01000001.html") && text.contains("RJ01000009") && text.contains("example.invalid/RJ01000001"));
        // フォルダの指定なしなら全部から。消すものがなければ書かない
        let r = remove_by_code(&p, &codes, &d.join("bk"), "").unwrap();
        assert_eq!(r.removed, ["棚の外 | DLsite"]);
        let r = remove_by_code(&p, &codes, &d.join("bk"), "").unwrap();
        assert!(r.removed.is_empty() && r.backup.is_none());
        assert_eq!(std::fs::read_dir(d.join("bk")).unwrap().count(), 2);
        assert_eq!(root_index(&p, "ブックマーク バー / 架空の棚"), 0);
        assert_eq!(root_index(&p, "その他のブックマーク"), 1);
        assert_eq!(root_index(&p, ""), -1);
        assert!(!is_synced(&p));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn paths_and_urls() {
        assert_eq!(
            edge_profile_dir(r"C:\Users\x\AppData\Local\Microsoft\Edge\User Data\Profile 2\Bookmarks"),
            "Profile 2"
        );
        assert_eq!(edge_profile_dir(r"C:\x\Google\Chrome\User Data\Default\Bookmarks"), "");
        assert_eq!(browser_tag(Path::new(r"C:\a\MICROSOFT\EDGE\User Data\Default\Bookmarks")), "Edge");
        assert_eq!(escape_data_string("a b/あ~"), "a%20b%2F%E3%81%82~");
        assert_eq!(ps_compact_json(&json!({ "a": "<&'>" })), r#"{"a":"\u003c\u0026\u0027\u003e"}"#);
        let codes: Vec<String> = (0..50).map(|i| format!("RJ0100{i:04}")).collect();
        let one = delete_op_urls("棚", &codes, 0, 30000);
        assert_eq!(one.len(), 1);
        assert!(one[0].starts_with("https://www.dlsite.com/maniax/#gpt-bookmarks=%7B%22v%22%3A1%2C%22op%22%3A%22delete%22"));
        let many = delete_op_urls("棚", &codes, 0, 400);
        assert!(many.len() > 1 && many.iter().all(|u| u.len() <= 400));
        assert_eq!(delete_op_urls("", &[], -1, 30000).len(), 1);
    }
}
