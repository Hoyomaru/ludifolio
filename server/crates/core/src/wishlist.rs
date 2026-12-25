// 気になるリストを読む（owned-core.ps1 の Read-Wishlist）。
// 対応: Session Buddy のエクスポート（JSON/CSV/テキスト）、Chrome/Edge の Bookmarks、ブックマークの HTML エクスポート、URL を書いただけのテキスト。
// folder を指定すると、Chrome / Edge の Bookmarks ファイルはそのフォルダの中（サブフォルダ含む）だけを読む

use crate::bookmark_file::folder_nodes;
use crate::html_entities::HTML_ENTITIES;
use crate::settings::read_text;
use crate::title::{ci_is_match, ci_literal, ci_replace, find_code, strip_dlsite_tail};
use crate::values::{get_ci, ps_string, truthy};
use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Wish {
    pub code: String,
    pub url: String,
    /// 作品名（わからなければ空）
    pub title: String,
}

/// 行の中の DLsite の URL（[regex]::Matches なので大文字小文字を区別する）
static URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s"'<>,]*dlsite\.com[^\s"'<>,]*"#).unwrap());
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
// ここから下は -match・-replace（大文字小文字を区別しない）。小文字の式を ci_* で当てる
static DLSITE_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"dlsite\.com").unwrap());
static HTTP_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"https?://").unwrap());
static URL_KEY_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^(?:url|href|link)\n?\z").unwrap());
static TITLE_KEY_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^(?:title|name)\n?\z").unwrap());

/// 見つけた順に、RJ 番号ごとに 1 つ（作品名は最初に見つかった空でないもの）
#[derive(Default, Clone)]
struct Collector {
    list: Vec<Wish>,
    index: HashMap<String, usize>,
}

impl Collector {
    fn add(&mut self, url: &str, title: &str) {
        if !ci_is_match(&DLSITE_RE, url) {
            return;
        }
        let Some(code) = find_code(url) else { return };
        let i = match self.index.get(&code) {
            Some(&i) => i,
            None => {
                self.list.push(Wish {
                    code: code.clone(),
                    url: url.to_string(),
                    title: String::new(),
                });
                self.index.insert(code, self.list.len() - 1);
                self.list.len() - 1
            }
        };
        if !title.is_empty() && self.list[i].title.is_empty() {
            self.list[i].title = strip_dlsite_tail(title).trim().to_string();
        }
    }

    /// ほかのファイルで見つけたものを、後ろにまとめる
    fn merge(&mut self, other: Collector) {
        for w in other.list {
            match self.index.get(&w.code) {
                None => {
                    self.index.insert(w.code.clone(), self.list.len());
                    self.list.push(w);
                }
                Some(&i) if self.list[i].title.is_empty() => self.list[i].title = w.title,
                Some(_) => {}
            }
        }
    }

    /// JSON の中を全部たどり、url・href・link（と title・name）の項目を拾う
    fn walk(&mut self, node: &Value) {
        match node {
            Value::Array(a) => a.iter().for_each(|n| self.walk(n)),
            Value::Object(o) => {
                let url = o.iter().find(|(k, _)| ci_is_match(&URL_KEY_RE, k)).map(|(_, v)| v);
                let title = o.iter().find(|(k, _)| ci_is_match(&TITLE_KEY_RE, k)).map(|(_, v)| v);
                if let Some(Value::String(u)) = url {
                    self.add(u, &title.map(ps_string).unwrap_or_default());
                }
                for v in o.values() {
                    if !v.is_string() {
                        self.walk(v);
                    }
                }
            }
            _ => {}
        }
    }

    /// 行ごとに URL を探す。作品名は同じ行の残り（なければ前の行）
    fn scan_lines(&mut self, text: &str) {
        let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
        for (i, line) in lines.iter().enumerate() {
            for m in URL_RE.find_iter(line) {
                let url = m.as_str();
                let own = FancyRegex::new(&ci_literal(url)).expect("URL の式");
                let rest = ci_replace(&own, line, "");
                let rest = rest.trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '-' | '–' | '|'));
                let mut rest = html_decode(&TAG_RE.replace_all(rest, "")).trim().to_string();
                if rest.is_empty() && i > 0 {
                    rest = lines[i - 1].trim().to_string();
                }
                if ci_is_match(&HTTP_RE, &rest) {
                    rest.clear();
                }
                self.add(url, &rest);
            }
        }
    }
}

/// 気になるリストのファイルを読み、DLsite の作品（RJ 番号のあるもの）を見つけた順に返す
pub fn read_wishlist(files: &[String], folder: &str) -> Result<Vec<Wish>, String> {
    // ブックマークのバックアップはたくさんあるので、いくつかを同時に読み、順番どおりにまとめる
    let read = crate::identify::parallel_map(files, 8, |f| Some(read_file(f, folder)));
    let mut c = Collector::default();
    for r in read {
        c.merge(r.expect("全部読む")?);
    }
    Ok(c.list)
}

fn read_file(file: &str, folder: &str) -> Result<Collector, String> {
    let mut c = Collector::default();
    let p = Path::new(file);
    if !p.exists() {
        return Err(format!("ファイルが見つかりません: {file}"));
    }
    let text = read_text(p).map_err(|e| format!("ファイルを読めません: {file}（{e}）"))?;
    let t = text.trim_start();
    if (t.starts_with('{') || t.starts_with('['))
        && let Ok(json) = serde_json::from_str::<Value>(&text)
    {
        // ブラウザの Bookmarks ファイルは、URL がどれも url の項目にあるので、行は見ない（フォルダ指定があるときは、そのフォルダだけをたどる）
        if json.as_object().and_then(|o| get_ci(o, "roots")).is_some_and(truthy) {
            if folder.is_empty() {
                c.walk(&json);
            } else {
                for node in folder_nodes(&json, folder) {
                    if let Some(children) = node.as_object().and_then(|o| get_ci(o, "children")) {
                        c.walk(children);
                    }
                }
            }
            return Ok(c);
        }
        c.walk(&json);
    }
    c.scan_lines(&text);
    Ok(c)
}

/// .NET Framework の HttpUtility.HtmlDecode と同じ戻し方。
/// &名前; は表（html_entities.rs）にあるものだけ。&#10進; と &#x16進; は 1〜0xFFFF だけ（0 と BMP の外は戻さない）。
/// 番号の前後の空白と + は受ける（10 進のとき）。戻せないものは、そのまま残す
pub fn html_decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '&'
            && let Some(rel) = chars[i + 1..].iter().position(|&c| c == ';' || c == '&')
            && chars[i + 1 + rel] == ';'
        {
            let end = i + 1 + rel;
            let entity: String = chars[i + 1..end].iter().collect();
            if entity.len() > 1 && entity.starts_with('#') {
                if let Some(v) = parse_char_number(&entity[1..])
                    && (1..=0xFFFF).contains(&v)
                {
                    // 対にならないサロゲート（D800〜DFFF）は Rust の文字にできないので、置き換えの文字にする
                    out.push(char::from_u32(v).unwrap_or('\u{FFFD}'));
                    i = end + 1;
                    continue;
                }
            } else {
                match HTML_ENTITIES.binary_search_by(|(name, _)| (*name).cmp(entity.as_str())) {
                    Ok(k) => out.push(char::from_u32(HTML_ENTITIES[k].1 as u32).unwrap_or('\u{FFFD}')),
                    Err(_) => {
                        out.push('&');
                        out.push_str(&entity);
                        out.push(';');
                    }
                }
                i = end + 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// &#…; の番号（UInt32.TryParse と同じ。x・X のあとは 16 進だけ、10 進は前後の空白と + を受ける）
fn parse_char_number(s: &str) -> Option<u32> {
    if let Some(hex) = s.strip_prefix(['x', 'X']) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let digits = hex.trim_start_matches('0');
        return if digits.len() > 8 {
            None
        } else {
            u32::from_str_radix(if digits.is_empty() { "0" } else { digits }, 16).ok()
        };
    }
    let ws = |c: char| matches!(c, '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ');
    let t = s.trim_matches(ws);
    let t = t.strip_prefix('+').unwrap_or(t);
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    #[test]
    fn html_decode_like_dotnet() {
        // PowerShell 5.1 の HttpUtility.HtmlDecode で確かめた答え
        let cases = [
            ("&#0;", "&#0;"),
            ("&#65;", "A"),
            ("&# 65;", "A"),
            ("&#+65;", "A"),
            ("&#-0;", "&#-0;"),
            ("&#x41;", "A"),
            ("&#X41;", "A"),
            ("&#x 41;", "&#x 41;"),
            ("&#128512;", "&#128512;"),
            ("&#1114112;", "&#1114112;"),
            ("&#4294967296;", "&#4294967296;"),
            ("&amp;", "&"),
            ("&AMP;", "&AMP;"),
            ("&apos;", "'"),
            ("&nbsp;x", "\u{A0}x"),
            ("&a&amp;", "&a&"),
            ("&;", "&;"),
            ("&#;", "&#;"),
            ("&#x;", "&#x;"),
            ("a&b", "a&b"),
            ("&amp", "&amp"),
            ("&#65 ;", "A"),
            ("&#065;", "A"),
            ("&#x0041;", "A"),
            ("&#65.0;", "&#65.0;"),
        ];
        for (inp, want) in cases {
            assert_eq!(html_decode(inp), want, "{inp}");
        }
    }

    #[test]
    fn files_are_merged_in_order() {
        let d = temp_dir("wish-merge");
        let w = |name: &str, titles: &[(&str, &str)]| {
            let nodes: Vec<Value> = titles
                .iter()
                .map(|(c, t)| serde_json::json!({ "type": "url", "name": t, "url": format!("https://www.dlsite.com/maniax/work/=/product_id/{c}.html") }))
                .collect();
            let p = d.join(name);
            std::fs::write(
                &p,
                serde_json::json!({ "roots": { "bookmark_bar": { "children": nodes } } }).to_string(),
            )
            .unwrap();
            p.to_string_lossy().into_owned()
        };
        // 番号ごとに 1 つ。作品名は、最初に見つかった空でないもの
        let files = [
            w("1", &[("RJ01000001", ""), ("RJ01000002", "二")]),
            w("2", &[("RJ01000003", "三"), ("RJ01000001", "一"), ("RJ01000002", "別の名前")]),
        ];
        let got = read_wishlist(&files, "").unwrap();
        let got: Vec<(&str, &str)> = got.iter().map(|w| (w.code.as_str(), w.title.as_str())).collect();
        assert_eq!(got, [("RJ01000001", "一"), ("RJ01000002", "二"), ("RJ01000003", "三")]);
    }

    #[test]
    fn formats() {
        let d = temp_dir("wish");
        let w = |name: &str, text: &str| {
            let p = d.join(name);
            std::fs::write(&p, text).unwrap();
            p.to_string_lossy().into_owned()
        };
        let txt = w(
            "a.txt",
            "架空の冒険 | DLsite\nhttps://www.dlsite.com/maniax/work/=/product_id/RJ01000001.html\n\
             https://www.dlsite.com/maniax/work/=/product_id/RJ01000002.html - 架空の旅路 &amp; 外伝\n\
             <a href=\"https://www.dlsite.com/maniax/work/=/product_id/rj01000003.html\">夜明け</a>\n\
             https://example.invalid/RJ01000004.html 違うお店\n",
        );
        let json = w(
            "b.json",
            r#"[{"URL":"https://www.dlsite.com/maniax/work/=/product_id/RJ01000005.html","Title":"架空の棚 | DLsite 同人"},{"tabs":[{"link":"https://www.dlsite.com/x/RJ01000001.html","name":"後から"}]}]"#,
        );
        let got = read_wishlist(&[txt, json], "").unwrap();
        let pairs: Vec<(&str, &str)> = got.iter().map(|x| (x.code.as_str(), x.title.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("RJ01000001", "架空の冒険"),
                ("RJ01000002", "架空の旅路 & 外伝"),
                ("RJ01000003", "夜明け"),
                ("RJ01000005", "架空の棚"),
            ]
        );
        assert!(read_wishlist(&[d.join("none.txt").to_string_lossy().into_owned()], "").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
