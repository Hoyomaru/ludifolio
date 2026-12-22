// 検索する言葉と、DLsite の検索・検索の結果の保存（dlsite-search-cache.json）。owned-identify.ps1 から。
// ネットに送るのは、検索する言葉（ゲームの中の作品名か、フォルダ名を整えたもの）だけ

use super::inside::prop;
use super::{name_without_ext, net_len, parallel_map};
use crate::patterns;
use crate::title::{NET_W, ci_key, ci_regex, ci_replace, nfkc_dotnet};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

// ---------- 検索する言葉 ----------

static BRACKETS_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"\[[^\]]*\]|【[^】]*】|\([^)]*\)|〔[^〕]*〕"));
/// 名前の中の版の文字（owned-rename.ps1 の $script:VersionRe と同じ形。大文字小文字は区別しない）
pub static TERM_VERSION_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    ci_regex(&format!(
        r"(?:(?<![a-z0-9])ver(?:sion)?\.?\s*|(?<![a-z0-9])v)\d+(?:[._\-]\d+)*[a-z]?(?![{w}.])",
        w = NET_W
    ))
});
static TERM_EDITION_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(patterns::SEARCH_EDITION));
static DOTTED_VERSION_RE: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| ci_regex(r"(?<![\p{L}\p{N}.])\d+(?:\.\d+)+[a-z]{0,3}(?![\p{L}\p{N}])"));
static PLATFORM_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    ci_regex(r"(?<![a-z])(win(?:dows)?(?:32|64)?|mac|linux|android|x64|x86|64bit|32bit|fixed|fix|ea|early access)(?![a-z])")
});

/// フォルダ名（アーカイブなら拡張子を除く）から検索する言葉を作る（New-SearchTerm）：版・括弧の中・「体験版」などを除き、
/// 記号は空白 1 つにまとめる
pub fn new_search_term(name: &str, is_archive: bool) -> String {
    let s = if is_archive { name_without_ext(name) } else { name };
    let s = nfkc_dotnet(s);
    let s = ci_replace(&BRACKETS_RE, &s, " ");
    let s = ci_replace(&TERM_VERSION_RE, &s, " ");
    let s = ci_replace(&TERM_EDITION_RE, &s, " ");
    let s = ci_replace(&DOTTED_VERSION_RE, &s, " ");
    let s = ci_replace(&PLATFORM_RE, &s, " ");
    crate::title::letters_and_numbers_spaced(&s).trim().to_string()
}

/// 検索して 0 件だったときに使う、短くした言葉（最大 2 つ。Get-SearchFallbacks）。日本語などを含む言葉だけ
///   1. 空白で区切れていれば、一番長い部分  2. その前半（3 文字以上のときだけ）
pub fn search_fallbacks(term: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if term.is_ascii() {
        return out;
    }
    let parts: Vec<&str> = term.split(char::is_whitespace).filter(|p| !p.is_empty()).collect();
    // Sort-Object Length -Descending の先頭（同じ長さのものの並びも 5.1 と同じにする）
    let mut by_len = parts.clone();
    crate::values::ps_sort(&mut by_len, &|a: &&str, b: &&str| net_len(b).cmp(&net_len(a)));
    let Some(&longest) = by_len.first() else {
        return out;
    };
    if parts.len() > 1 {
        out.push(longest.to_string());
    }
    let u: Vec<u16> = longest.encode_utf16().collect();
    let half = String::from_utf16_lossy(&u[..u.len().div_ceil(2)]);
    if net_len(&half) >= 3 && half != longest && !out.contains(&half) {
        out.push(half);
    }
    out
}

// ---------- DLsite の検索 ----------

/// R18 と全年齢の売り場
pub const SEARCH_FLOORS: [&str; 2] = ["maniax", "home"];

/// 検索で見つかった作品
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub code: String,
    pub title: String,
    pub floor: String,
}

static SEARCH_ITEM_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"(?s)<dd class="work_name">.*?<a [^>]*href="[^"]*/product_id/((?:RJ|VJ|BJ|RE)\d{6,8})\.html"[^>]*title="([^"]*)""#)
        .unwrap()
});

/// DLsite の検索（/fsr/ajax/）の返事（JSON の中に HTML）から、作品を上から 5 件（同じ番号は 1 つ）読む（ConvertFrom-DLsiteSearch）。形が違えば空
pub fn parse_dlsite_search(json: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let Ok(v) = serde_json::from_str::<Value>(json.trim_start_matches('\u{feff}')) else {
        return out;
    };
    let html = prop(&v, "search_result").map(crate::values::ps_string).unwrap_or_default();
    for c in SEARCH_ITEM_RE.captures_iter(&html) {
        let code = crate::title::upper_invariant(&c[1]);
        if out.iter().any(|(k, _)| *k == code) {
            continue;
        }
        out.push((code, crate::wishlist::html_decode(&c[2])));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// .NET 4.5 以降の Uri.EscapeDataString（A-Z a-z 0-9 - . _ ~ 以外を %XX にする）
pub fn escape_data_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// DLsite の検索の URL。空白を %20 にすると DLsite が 403 で断るので + にする（+ そのものは %2B になる）
pub fn dlsite_search_url(floor: &str, term: &str) -> String {
    format!(
        "https://www.dlsite.com/{floor}/fsr/ajax/=/language/jp/keyword/{}/",
        escape_data_string(term).replace("%20", "+")
    )
}

/// 検索の問い合わせ（テストで差し替える）。URL と同じ順の本文（取れなかったものは None）
pub trait SearchFetch {
    fn fetch(&self, urls: &[String]) -> Vec<Option<String>>;
}

/// 本物：いくつかの URL を同時に取る（10 秒まで）
pub struct NetSearch;

impl SearchFetch for NetSearch {
    fn fetch(&self, urls: &[String]) -> Vec<Option<String>> {
        parallel_map(urls, urls.len(), |u| crate::stores::http_text_utf8(u, Duration::from_secs(10)).ok())
    }
}

/// 検索の結果（Ok：どちらの売り場も返事が取れたか。Hits：R18 → 全年齢の順。used_term：最後に検索した言葉）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchResult {
    pub ok: bool,
    pub hits: Vec<Hit>,
    pub used_term: String,
}

/// 検索する言葉で DLsite の R18 と全年齢の売り場を同時に検索する（Search-DLsite。送るのは言葉だけ）
pub fn search_dlsite(term: &str, f: &dyn SearchFetch) -> SearchResult {
    let urls: Vec<String> = SEARCH_FLOORS.iter().map(|fl| dlsite_search_url(fl, term)).collect();
    let texts = f.fetch(&urls);
    let mut r = SearchResult {
        ok: true,
        hits: Vec::new(),
        used_term: term.to_string(),
    };
    for (i, floor) in SEARCH_FLOORS.iter().enumerate() {
        let Some(Some(body)) = texts.get(i) else {
            r.ok = false;
            continue;
        };
        for (code, title) in parse_dlsite_search(body) {
            r.hits.push(Hit {
                code,
                title,
                floor: floor.to_string(),
            });
        }
    }
    r
}

/// search_dlsite して、返事は取れたのに 0 件なら、短くした言葉で検索し直す（Search-DLsiteWithFallback）。
/// 問い合わせの間は gap_ms あける。cancelled が真になったら、あける途中でやめる
pub fn search_dlsite_with_fallback(term: &str, f: &dyn SearchFetch, gap_ms: u64, cancelled: &dyn Fn() -> bool) -> SearchResult {
    let mut r = search_dlsite(term, f);
    if r.ok && r.hits.is_empty() {
        for fb in search_fallbacks(term) {
            let mut w = 0;
            while w < gap_ms && !cancelled() {
                std::thread::sleep(Duration::from_millis(50));
                w += 50;
            }
            r = search_dlsite(&fb, f);
            if !r.ok || !r.hits.is_empty() {
                break;
            }
        }
    }
    r
}

/// 自動でチェックを付けてよい番号（Select-AutoCode）：ゲームの中の作品名で検索したときだけ、整えた作品名が検索した言葉と同じものが
/// 全体で 1 つならその番号。ほかは空
pub fn select_auto_code(hits: &[Hit], term: &str, from_inner_title: bool) -> String {
    if !from_inner_title {
        return String::new();
    }
    let t = crate::title::normalize_title(term);
    if t.is_empty() {
        return String::new();
    }
    let mut same: Vec<&str> = Vec::new();
    for h in hits {
        // Select-Object -Unique（大文字小文字を区別する）
        if crate::title::normalize_title(&h.title) == t && !same.contains(&h.code.as_str()) {
            same.push(&h.code);
        }
    }
    if same.len() == 1 { same[0].to_string() } else { String::new() }
}

// ---------- 検索の結果の保存（dlsite-search-cache.json） ----------

/// 1 つの言葉の検索結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchEntry {
    pub ok: bool,
    pub at: String,
    pub hits: Vec<Hit>,
    pub v: i64,
}

/// 言葉 → 検索結果。PowerShell の @{} と同じく、言葉の大文字小文字は区別しない（元の言葉も覚える）
#[derive(Debug, Clone, Default)]
pub struct SearchCache {
    items: HashMap<String, (String, SearchEntry)>,
}

impl SearchCache {
    pub fn get(&self, term: &str) -> Option<&SearchEntry> {
        self.items.get(&ci_key(term)).map(|(_, e)| e)
    }
    /// $cache[$k] = 値（元の言葉は前のまま）
    pub fn set(&mut self, term: &str, e: SearchEntry) {
        match self.items.get_mut(&ci_key(term)) {
            Some(x) => x.1 = e,
            None => {
                self.items.insert(ci_key(term), (term.to_string(), e));
            }
        }
    }
    /// 覚えている数（テストで使う）
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

fn hit_of(v: &Value) -> Option<Hit> {
    if !crate::values::truthy(v) {
        return None;
    }
    let f = |n: &str| prop(v, n).map(crate::values::ps_string).unwrap_or_default();
    Some(Hit {
        code: f("Code"),
        title: f("Title"),
        floor: f("Floor"),
    })
}

/// 読む（Read-SearchCache）。ないときは空。壊れていたら横に写しを残して空。読めなければ Err
pub fn read_search_cache(path: &Path) -> Result<SearchCache, crate::error::ReadError> {
    let mut c = SearchCache::default();
    let Some(v) = crate::settings::read_saved(path)? else {
        return Ok(c);
    };
    if let Some(o) = v.as_object() {
        for (k, e) in o {
            let num = |n: &str| {
                prop(e, n)
                    .and_then(|x| x.as_f64().or_else(|| crate::values::ps_string(x).parse().ok()))
                    .unwrap_or(0.0)
            };
            c.set(
                k,
                SearchEntry {
                    ok: prop(e, "Ok").is_some_and(crate::values::truthy),
                    at: prop(e, "At").map(crate::values::ps_string).unwrap_or_default(),
                    hits: prop(e, "Hits")
                        .map(crate::values::items)
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(hit_of)
                        .collect(),
                    v: num("V") as i64,
                },
            );
        }
    }
    Ok(c)
}

/// 保存した検索結果では足りず、検索が要るか（Test-SearchNeeded）。失敗したもの・前のやり方（V が 2 未満）で 0 件だったものは検索する
pub fn search_needed(cache: &SearchCache, term: &str) -> bool {
    match cache.get(term) {
        None => true,
        Some(e) => !e.ok || (e.hits.is_empty() && e.v < 2),
    }
}

/// 書く（Save-SearchCache。言葉の並びは Sort-Object と同じ。途中で止まっても壊れないように差し替えで書く）
pub fn save_search_cache(path: &Path, cache: &SearchCache) -> std::io::Result<()> {
    let mut keys: Vec<&(String, SearchEntry)> = cache.items.values().collect();
    keys.sort_by(|a, b| platform::sys::compare_culture_ignore_case(&a.0, &b.0));
    let mut o = Map::new();
    for (k, e) in keys {
        let hits: Vec<Value> = e
            .hits
            .iter()
            .map(|h| json!({ "Code": h.code, "Title": h.title, "Floor": h.floor }))
            .collect();
        o.insert(k.clone(), json!({ "Ok": e.ok, "At": e.at, "Hits": hits, "V": e.v }));
    }
    let text = serde_json::to_string_pretty(&Value::Object(o)).map_err(std::io::Error::other)?;
    crate::fsx::write_text_safely(path, &text)
}
