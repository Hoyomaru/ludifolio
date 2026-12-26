// 手元の作品の中の手がかり（中のファイルの番号・ゲームの中の作品名・readme の作品名）。owned-identify.ps1 から。
// 作品の見分けは mod.rs、DLsite の検索は search.rs にある。

use crate::pathsep::SEP;
use crate::patterns;
use crate::title::{ci_capture1, ci_is_match, ci_regex, ci_replace, find_code};
use serde_json::Value;
use std::path::Path;
use std::sync::LazyLock;

// ---------- 中の手がかり ----------

/// 中を見るテキストファイルの拡張子
const INSIDE_TEXT_EXT: [&str; 8] = [".txt", ".url", ".html", ".htm", ".md", ".ini", ".json", ".nfo"];
/// 1 つの作品で見るファイルの数の上限（浅いところから見る）
const INSIDE_MAX_FILES: usize = 5000;
const INSIDE_MAX_TEXT_BYTES: u64 = 200 * 1024;
const INSIDE_MAX_TEXTS: usize = 50;
/// 同時に調べる作品の数
pub const INSIDE_PARALLEL: usize = 8;

/// .NET の FileInfo.Extension・Path.GetExtension（最後の点から。点で終われば空。\・/・: より前は見ない）
fn extension(name: &str) -> &str {
    let name = name.rsplit(['\\', '/', ':']).next().unwrap_or(name);
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() => &name[i..],
        _ => "",
    }
}

/// File.ReadAllText（BOM を見て、なければ UTF-8。読めないバイトは置き換える）
pub fn read_all_text(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(b"\xEF\xBB\xBF") {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if b.starts_with(b"\xFF\xFE\x00\x00") {
        let cps = b[4..].as_chunks::<4>().0.iter().map(|&c| u32::from_le_bytes(c));
        return cps.map(|c| char::from_u32(c).unwrap_or('\u{FFFD}')).collect();
    }
    if let Some(rest) = b.strip_prefix(b"\xFF\xFE") {
        return utf16(rest, false);
    }
    if let Some(rest) = b.strip_prefix(b"\xFE\xFF") {
        return utf16(rest, true);
    }
    String::from_utf8_lossy(b).into_owned()
}

fn utf16(b: &[u8], big: bool) -> String {
    let u: Vec<u16> = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| if big { u16::from_be_bytes(c) } else { u16::from_le_bytes(c) })
        .collect();
    String::from_utf16_lossy(&u)
}

/// フォルダの中のファイル名（5000 個まで）と、小さなテキストファイル（200KB 未満、50 個まで）の中身から RJ番号を探す
/// （Find-InsideCodes・OwnedInside.Find）。テキストの中のお店の作品ページの URL（Steam・FANZA など）からも番号を読む。
/// 戻り値: 見つけた順の番号（RJ番号は大文字・重複なし）。アーカイブ・ないパスは空
pub fn find_inside_codes(path: &str) -> Vec<String> {
    use platform::sys::MetadataAttrs;
    let mut found = Vec::new();
    if !Path::new(path).is_dir() {
        return found;
    }
    // 浅い階層から順に見る（readme などは浅いところにあることが多い）。(名前, フルパス, 大きさ)
    let mut files: Vec<(String, std::path::PathBuf, Option<u64>)> = Vec::new();
    let mut queue = std::collections::VecDeque::from([std::path::PathBuf::from(path)]);
    while let Some(d) = queue.pop_front() {
        if files.len() >= INSIDE_MAX_FILES {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        // .NET は先にファイル、次にフォルダを列挙する（つなぎの先のフォルダも入る）
        let mut dirs = Vec::new();
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_attributes() & 0x10 != 0 {
                dirs.push(e.path());
            } else if files.len() < INSIDE_MAX_FILES {
                files.push((e.file_name().to_string_lossy().into_owned(), e.path(), Some(m.len())));
            }
        }
        queue.extend(dirs);
    }
    for (name, _, _) in &files {
        crate::title::find_codes(name, &mut found);
    }
    let mut n = 0;
    for (name, p, len) in &files {
        if n >= INSIDE_MAX_TEXTS {
            break;
        }
        let Some(len) = len else { continue };
        let ext = extension(name);
        if *len >= INSIDE_MAX_TEXT_BYTES || !INSIDE_TEXT_EXT.iter().any(|x| x.eq_ignore_ascii_case(ext)) {
            continue;
        }
        n += 1;
        if let Ok(b) = std::fs::read(p) {
            let text = read_all_text(&b);
            crate::title::find_codes(&text, &mut found);
            crate::stores::find_store_codes(&text, &mut found);
        }
    }
    found
}

/// find_inside_codes を何作品か同時に行う（Find-InsideCodesMany）。戻り値: paths と同じ順
pub fn find_inside_codes_many(paths: &[String]) -> Vec<Vec<String>> {
    parallel_map(paths, INSIDE_PARALLEL, |p| find_inside_codes(p))
}

/// items を threads 本で同時に f に通す（戻り値は同じ順）
pub fn parallel_map<T: Sync, R: Send + Default + Clone>(items: &[T], threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<R>> = (0..items.len()).map(|_| std::sync::Mutex::new(R::default())).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1).min(items.len().max(1)) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= items.len() {
                        break;
                    }
                    let r = f(&items[i]);
                    *out[i].lock().unwrap_or_else(|e| e.into_inner()) = r;
                }
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
}

/// Read-JsonFile（読めなければ None）
fn read_json_file(p: &Path) -> Option<Value> {
    crate::settings::read_json(p).ok()
}

/// PowerShell の $j.a.b（名前の大文字小文字は区別しない）
pub(super) fn prop<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    v.as_object().and_then(|o| crate::values::get_ci(o, name))
}

/// truthy なら [string] にして Trim したもの
fn truthy_text(v: Option<&Value>) -> Option<String> {
    v.filter(|v| crate::values::truthy(v))
        .map(|v| crate::values::ps_string(v).trim().to_string())
}

/// ReadAllLines（BOM があればそれ、なければ codepage で読む）
fn read_all_lines(p: &Path, codepage: u32) -> Option<Vec<String>> {
    let b = std::fs::read(p).ok()?;
    let has_bom = b.starts_with(b"\xEF\xBB\xBF") || b.starts_with(b"\xFF\xFE") || b.starts_with(b"\xFE\xFF");
    let text = if has_bom || codepage == 65001 {
        read_all_text(&b)
    } else {
        platform::sys::decode_codepage(&b, codepage)
    };
    Some(split_lines(&text))
}

/// StreamReader.ReadLine の区切り（\r\n・\n・\r）で分ける。最後の区切りの後ろが空なら入れない
fn split_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push(std::mem::take(&mut cur));
            }
            '\n' => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

static INI_TITLE_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"^\s*Title\s*=\s*(.+?)\s*$"));

/// ゲームの中に書いてある作品名（Get-InnerGameTitle）。なければ空。
///   ツクールMV/MZ の System.json の gameTitle → ツクールVX/XP の Game.ini の Title（Shift_JIS）→ package.json の window.title か name →
///   Unity の *_Data\app.info の 2 行目
pub fn inner_game_title(path: &str) -> String {
    let base = Path::new(path);
    if !base.is_dir() {
        return String::new();
    }
    for rel in [format!("data{SEP}System.json"), format!("www{SEP}data{SEP}System.json")] {
        let p = base.join(rel);
        if p.is_file()
            && let Some(t) = read_json_file(&p).and_then(|j| truthy_text(prop(&j, "gameTitle")))
        {
            return t;
        }
    }
    let p = base.join("Game.ini");
    if p.is_file()
        && let Some(lines) = read_all_lines(&p, 932)
    {
        for l in lines {
            if let Some(t) = ci_capture1(&INI_TITLE_RE, &l) {
                return t;
            }
        }
    }
    let p = base.join("package.json");
    if p.is_file()
        && let Some(j) = read_json_file(&p)
    {
        if let Some(t) = truthy_text(
            prop(&j, "window")
                .filter(|w| crate::values::truthy(w))
                .and_then(|w| prop(w, "title")),
        ) {
            return t;
        }
        if let Some(t) = truthy_text(prop(&j, "name")) {
            return t;
        }
    }
    unity_app_info(path).map(|(_, product)| product).unwrap_or_default()
}

/// Unity の作品の、*_Data\app.info に書いてある会社名（1 行目。空のこともある）と作品名（2 行目）。なければ None
pub fn unity_app_info(path: &str) -> Option<(String, String)> {
    platform::sys::find_names(path, "*_Data", true).iter().find_map(|d| {
        let p = Path::new(path).join(d).join("app.info");
        let l = p.is_file().then(|| read_all_lines(&p, 65001)).flatten()?;
        let product = l.get(1)?.trim();
        (!product.is_empty()).then(|| (l[0].trim().to_string(), product.to_string()))
    })
}

/// テキストファイルを、文字コードを見分けて読む（Read-TextAnyEncoding）：BOM があればそれ、UTF-8 として正しければ UTF-8、ほかは Shift_JIS
pub fn read_text_any_encoding(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(b"\xEF\xBB\xBF") {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = b.strip_prefix(b"\xFF\xFE") {
        return utf16(rest, false);
    }
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => platform::sys::decode_codepage(b, 932),
    }
}

static README_NAME_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(patterns::README_NAME));
static README_LABEL_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(patterns::README_LABEL));
static README_DECO_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(patterns::README_DECO));
static QUOTE_ENDS_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"^[「『]|[」』]$"));
static HASH_HEAD_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"^#+\s*"));
static WRAPPED_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"^[【「『\[［](.+)[】」』\]］]$"));
static URL_OR_DATE_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"https?://|^\d{2,4}[/.\-年]\d{1,2}"));
static LETTER_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"[\p{L}]"));

/// .NET の文字数（UTF-16 の単位）
pub fn net_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// readme の文字から作品名らしいもの（Get-ReadmeTitleFromText）。見出しの付いた行（作品名：〇〇）を先に探し、なければ最初の意味のある行。
/// どちらもなければ空
pub fn readme_title_from_text(text: &str) -> String {
    // -split "\r?\n" の先頭 80 行
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).take(80).collect();
    for l in &lines {
        if let Some(m) = ci_capture1(&README_LABEL_RE, l) {
            let v = ci_replace(&QUOTE_ENDS_RE, &ci_replace(&README_DECO_RE, &m, ""), "");
            let v = v.trim();
            if (2..=80).contains(&net_len(v)) {
                return v.to_string();
            }
        }
    }
    let mut seen = 0;
    for l in &lines {
        let v = ci_replace(&README_DECO_RE, &ci_replace(&HASH_HEAD_RE, l, ""), "");
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        seen += 1;
        if seen > 5 {
            break;
        }
        let v = ci_capture1(&WRAPPED_RE, v).unwrap_or_else(|| v.to_string());
        let v = v.trim();
        if !(2..=60).contains(&net_len(v)) {
            continue;
        }
        // RJ番号の入った行（「作品番号 RJ01234567」など）も作品名ではない
        if ci_is_match(&README_NAME_RE, v) || ci_is_match(&URL_OR_DATE_RE, v) || find_code(v).is_some() || !ci_is_match(&LETTER_RE, v) {
            continue;
        }
        return v.to_string();
    }
    String::new()
}

/// .NET の Path.GetFileNameWithoutExtension
pub fn name_without_ext(name: &str) -> &str {
    // .NET Framework は : でも区切る
    let leaf = name.rsplit(['\\', '/', ':']).next().unwrap_or(name);
    match leaf.rfind('.') {
        Some(i) => &leaf[..i],
        None => leaf,
    }
}

/// フォルダ（と、すぐ下のフォルダ）の readme らしいテキストファイル（200KB 未満）から、作品名らしいものを max 個まで（重なりなし）
/// （Get-ReadmeTitles）。アーカイブ・ないパスは空
pub fn readme_titles(path: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if path.is_empty() || !Path::new(path).is_dir() {
        return out;
    }
    let mut dirs = vec![path.to_string()];
    if let Ok(rd) = std::fs::read_dir(path) {
        use platform::sys::MetadataAttrs;
        dirs.extend(
            rd.flatten()
                .filter(|e| e.metadata().is_ok_and(|m| m.file_attributes() & 0x10 != 0))
                .map(|e| e.path().to_string_lossy().into_owned()),
        );
    }
    for d in dirs {
        let mut files: Vec<String> = match std::fs::read_dir(&d) {
            Ok(rd) => rd
                .flatten()
                .filter(|e| {
                    use platform::sys::MetadataAttrs;
                    e.metadata().is_ok_and(|m| m.file_attributes() & 0x10 == 0)
                })
                .map(|e| e.path().to_string_lossy().into_owned())
                .filter(|f| {
                    let leaf = f.rsplit(SEP).next().unwrap_or(f);
                    let ext = extension_of_path(leaf);
                    ["", ".txt", ".md"].iter().any(|x| crate::title::ci_eq(x, ext)) && ci_is_match(&README_NAME_RE, name_without_ext(leaf))
                })
                .collect(),
            Err(_) => continue,
        };
        // Sort-Object（国の設定の並び。大文字小文字を区別しない）
        files.sort_by(|a, b| platform::sys::compare_culture_ignore_case(a, b));
        for f in files {
            let Ok(m) = std::fs::metadata(&f) else { continue };
            if m.len() >= INSIDE_MAX_TEXT_BYTES {
                continue;
            }
            let Ok(b) = std::fs::read(&f) else { continue };
            let t = readme_title_from_text(&read_text_any_encoding(&b));
            if !t.is_empty() && !out.contains(&t) {
                out.push(t);
            }
            if out.len() >= max {
                return out;
            }
        }
    }
    out
}

/// .NET の Path.GetExtension（点が最後なら空）
fn extension_of_path(leaf: &str) -> &str {
    extension(leaf)
}
