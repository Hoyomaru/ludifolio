// ライブラリの表紙（owned-library.ps1 の「4. 表紙」）。covers\index.json と画像のファイル。
// RJ番号は DLsite の作品情報をまとめて、Steam などお店の番号は 1 件ずつ取る（送るのは番号だけ）

use crate::jobs::JobCtx;
use crate::settings::read_saved;
use crate::stores::{self, StoreCover, split_url};
use crate::title::{ci_key, upper_invariant};
use crate::values::{ps_string, truthy};
use platform::clock;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

const COVER_MAX_MB: usize = 2;
pub const DLSITE_INFO_URL: &str = "https://www.dlsite.com/maniax/product/info/ajax?cdn_cache_min=1&product_id=";

/// DLsite の作品情報の 1 件
#[derive(Debug, Clone, PartialEq)]
pub struct DlsiteInfo {
    pub title: String,
    /// img.dlsite.jp の https の URL だけ（ほかは空）
    pub image: String,
}

/// DLsite の作品情報（product/info/ajax の答え）→ RJ番号（大文字）→ 作品名と画像。答えが読めなければ Err
pub fn parse_dlsite_info(json: &str) -> Result<HashMap<String, DlsiteInfo>, String> {
    let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| format!("作品情報を読めません: {e}"))?;
    let mut out = HashMap::new();
    let Some(o) = v.as_object() else { return Ok(out) };
    for (k, v) in o {
        if !truthy(v) {
            continue;
        }
        let f = |name: &str| {
            v.as_object()
                .and_then(|o| crate::values::get_ci(o, name))
                .map(ps_string)
                .unwrap_or_default()
        };
        out.insert(
            upper_invariant(k),
            DlsiteInfo {
                title: f("work_name"),
                image: dlsite_image(&f("work_image")),
            },
        );
    }
    Ok(out)
}

/// 答えの中の画像の URL（//img.dlsite.jp/… の形）を https の URL にする。img.dlsite.jp でなければ空
pub(crate) fn dlsite_image(url: &str) -> String {
    let img = if url.starts_with("//") {
        format!("https:{url}")
    } else {
        url.to_string()
    };
    let ok = split_url(&img).is_some_and(|(scheme, host, _)| scheme == "https" && host == "img.dlsite.jp");
    if ok { img } else { String::new() }
}

/// index.json の 1 件
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoverEntry {
    pub title: String,
    pub file: String,
    pub missing: bool,
    pub at: String,
}

/// 鍵（RJ番号・お店の番号）→ 表紙。鍵は PowerShell の @{} と同じく大文字小文字を区別しない（元の鍵も覚える）
#[derive(Debug, Clone, Default)]
pub struct CoverIndex {
    items: HashMap<String, (String, CoverEntry)>,
}

impl CoverIndex {
    pub fn get(&self, key: &str) -> Option<&CoverEntry> {
        self.items.get(&ci_key(key)).map(|x| &x.1)
    }
    pub fn contains(&self, key: &str) -> bool {
        self.items.contains_key(&ci_key(key))
    }
    pub fn set(&mut self, key: &str, e: CoverEntry) {
        match self.items.get_mut(&ci_key(key)) {
            Some(x) => x.1 = e,
            None => {
                self.items.insert(ci_key(key), (key.to_string(), e));
            }
        }
    }
}

/// covers\index.json（形: { 鍵: { title; file; missing; at } }）。ないときは空。壊れていたら横に写して空。読めなければ Err
pub fn read_cover_index(dir: &Path) -> Result<CoverIndex, crate::error::ReadError> {
    let p = dir.join("index.json");
    let mut idx = CoverIndex::default();
    let Some(v) = read_saved(&p)? else { return Ok(idx) };
    if let Some(o) = v.as_object() {
        for (k, e) in o {
            let f = |name: &str| {
                e.as_object()
                    .and_then(|o| crate::values::get_ci(o, name))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            idx.set(
                k,
                CoverEntry {
                    title: ps_string(&f("title")),
                    file: ps_string(&f("file")),
                    missing: truthy(&f("missing")),
                    at: ps_string(&f("at")),
                },
            );
        }
    }
    Ok(idx)
}

pub fn save_cover_index(dir: &Path, idx: &CoverIndex) -> std::io::Result<()> {
    let mut keys: Vec<&(String, CoverEntry)> = idx.items.values().collect();
    keys.sort_by_key(|x| ci_key(&x.0));
    let mut o = Map::new();
    for (k, e) in keys {
        o.insert(
            k.clone(),
            json!({ "title": e.title, "file": e.file, "missing": e.missing, "at": e.at }),
        );
    }
    let text = serde_json::to_string_pretty(&Value::Object(o)).map_err(std::io::Error::other)?;
    crate::fsx::write_text_safely(&dir.join("index.json"), &text)
}

/// 表紙を探す鍵。目録の番号があればそれ（RJ番号は大文字、お店の番号はそのまま）、なければ名前の頭の「Steam 番号」などお店の番号。
/// どれもなければ空
pub fn cover_key(code: &str, name: &str) -> String {
    if stores::is_store_code(code) {
        return code.to_string();
    }
    if !code.is_empty() {
        return upper_invariant(code);
    }
    let c = crate::identify::work_code(name);
    if stores::is_store_code(&c) { c } else { String::new() }
}

/// 表紙のファイル名（拡張子なし）。「Steam 1234560」→「Steam_1234560」
pub fn cover_file_stem(key: &str) -> String {
    key.replace(' ', "_")
}

/// ネットから取る部品（テストで差し替える）
pub trait CoverFetch {
    /// URL → 文字（DLsite の作品情報）
    fn text(&self, url: &str) -> Result<String, String>;
    /// URL・Referer → 中身と Content-Type
    fn bytes(&self, url: &str, referer: &str) -> Result<stores::Fetched, String>;
    /// お店の番号 → 作品名・画像・Referer
    fn store(&self, code: &str) -> Result<StoreCover, String>;
}

/// 本物（ネット）
pub struct NetFetch;

impl CoverFetch for NetFetch {
    fn text(&self, url: &str) -> Result<String, String> {
        stores::http_text_utf8(url, Duration::from_secs(30))
    }
    fn bytes(&self, url: &str, referer: &str) -> Result<stores::Fetched, String> {
        stores::http_get(url, Duration::from_secs(30), None, (!referer.is_empty()).then_some(referer))
    }
    fn store(&self, code: &str) -> Result<StoreCover, String> {
        stores::store_cover(code)
    }
}

/// テスト用（-FakeDLsite）：作品名と表紙は fake-dlsite.json の info、作品情報（work_info.rs）は products（番号 → 中身）、
/// 更新情報（dlsite_news.rs）は revisions（番号 → 更新の並び）、/// お店の作品は Steam だけ表紙あり、画像は小さな JPEG の頭だけ
pub struct FakeFetch {
    pub info: String,
    pub products: Map<String, Value>,
    pub revisions: Map<String, Value>,
}

impl CoverFetch for FakeFetch {
    fn text(&self, url: &str) -> Result<String, String> {
        if let Some(q) = url.strip_prefix(crate::dlsite_news::DLSITE_REVISION_URL) {
            let list = self.revisions.get(q.split('&').next().unwrap_or_default());
            return Ok(
                serde_json::json!({ "success": true, "list": list.cloned().unwrap_or_else(|| Value::Array(Vec::new())), "more": null })
                    .to_string(),
            );
        }
        Ok(match url.strip_prefix(crate::work_info::DLSITE_PRODUCT_URL) {
            Some(code) => Value::Array(self.products.get(code).cloned().into_iter().collect()).to_string(),
            None => self.info.clone(),
        })
    }
    fn bytes(&self, _: &str, _: &str) -> Result<stores::Fetched, String> {
        Ok(stores::Fetched {
            bytes: vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 0],
            content_type: "image/jpeg".into(),
        })
    }
    fn store(&self, code: &str) -> Result<StoreCover, String> {
        // PowerShell の -like 'Steam *'（大文字小文字を区別しない）
        let steam = code.get(..6).is_some_and(|h| h.eq_ignore_ascii_case("steam "));
        Ok(StoreCover {
            image: if steam {
                "https://shared.akamai.steamstatic.com/x/header.jpg".into()
            } else {
                String::new()
            },
            ..StoreCover::default()
        })
    }
}

/// 表紙を取った数（裏の処理 library-covers の結果）
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CoverResult {
    pub got: usize,
    pub missing: usize,
    pub failed: usize,
    /// 最後の理由
    pub error: String,
}

impl crate::jobs::JobResult for CoverResult {}

static IMAGE_TYPE_RES: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
    [
        (Regex::new(r"(?i)^image/jpe?g").unwrap(), ".jpg"),
        (Regex::new(r"(?i)^image/png").unwrap(), ".png"),
        (Regex::new(r"(?i)^image/webp").unwrap(), ".webp"),
    ]
});

pub(crate) fn now_text() -> String {
    clock::now_text()
}

pub(crate) fn sleep_ms(ms: u64) {
    if ms > 0 {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// 画像を取り、dir に「stem＋拡張子」で保存する。答えはファイル名。画像でない・max_mb を超えるものは Err
pub(crate) fn save_image(f: &dyn CoverFetch, url: &str, referer: &str, dir: &Path, stem: &str, max_mb: usize) -> Result<String, String> {
    let img = f.bytes(url, referer)?;
    let ext = IMAGE_TYPE_RES
        .iter()
        .find(|(re, _)| re.is_match(&img.content_type))
        .map(|x| x.1)
        .ok_or_else(|| format!("画像ではありません（{}）", img.content_type))?;
    if img.bytes.len() > max_mb * 1024 * 1024 {
        return Err(format!("画像が大きすぎます（{max_mb} MB まで）"));
    }
    let file = format!("{stem}{ext}");
    std::fs::write(dir.join(&file), &img.bytes).map_err(|e| crate::fsx::error_text(&e))?;
    Ok(file)
}

/// 1 件の表紙を保存し、idx と r を直す。w が None か画像がなければ「見つからない」として覚える
fn save_one(key: &str, w: Option<&StoreCover>, dir: &Path, idx: &mut CoverIndex, r: &mut CoverResult, f: &dyn CoverFetch, gap_ms: u64) {
    let now = now_text();
    let Some(w) = w.filter(|w| !w.image.is_empty()) else {
        idx.set(
            key,
            CoverEntry {
                title: w.map(|w| w.title.clone()).unwrap_or_default(),
                file: String::new(),
                missing: true,
                at: now,
            },
        );
        r.missing += 1;
        return;
    };
    sleep_ms(gap_ms.min(300));
    match save_image(f, &w.image, &w.referer, dir, &cover_file_stem(key), COVER_MAX_MB) {
        Ok(file) => {
            idx.set(
                key,
                CoverEntry {
                    title: w.title.clone(),
                    file,
                    missing: false,
                    at: now,
                },
            );
            r.got += 1;
        }
        Err(e) => {
            r.failed += 1;
            r.error = e;
        }
    }
}

pub(crate) static DLSITE_CODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:RJ|VJ|BJ|RE)\d+$").unwrap());

/// 表紙のない作品（codes のうち index.json にないもの）の表紙を取り、画像を dir に保存する。
///   RJ番号は DLsite の作品情報を 30 件ずつ、お店の番号は 1 件ずつ。ほかの形は飛ばす。
///   見つからないものは missing として覚え、次は飛ばす。つながらない・画像でない・2 MB を超えるものは覚えない（次に取り直す）。
///   区切りごとに index.json を保存する（やめても取れた分は残る）。ctx があれば進み具合を書き、やめるを見る
pub fn update_covers(codes: &[String], dir: &Path, f: &dyn CoverFetch, gap_ms: u64, ctx: Option<&JobCtx>) -> std::io::Result<CoverResult> {
    std::fs::create_dir_all(dir)?;
    let mut idx = read_cover_index(dir)?;
    // Select-Object -Unique は大文字小文字を区別する
    let mut keys: Vec<String> = Vec::new();
    for c in codes.iter().filter(|c| !c.is_empty()) {
        let k = if DLSITE_CODE_RE.is_match(c) {
            upper_invariant(c)
        } else if stores::is_store_code(c) {
            c.clone()
        } else {
            continue;
        };
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    keys.retain(|k| !idx.contains(k));
    let todo: Vec<&String> = keys.iter().filter(|k| DLSITE_CODE_RE.is_match(k)).collect();
    let shops: Vec<&String> = keys.iter().filter(|k| stores::is_store_code(k)).collect();
    let mut r = CoverResult::default();
    let total = keys.len() as i64;
    let mut done: i64 = 0;
    let cancelled = || ctx.is_some_and(JobCtx::cancelled);
    let step = |done: i64| {
        if let Some(c) = ctx {
            c.progress(done, total);
        }
    };
    step(0);
    for (n, chunk) in todo.chunks(30).enumerate() {
        if cancelled() {
            break;
        }
        if n > 0 {
            sleep_ms(gap_ms);
        }
        let url = format!(
            "{DLSITE_INFO_URL}{}",
            chunk.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(",")
        );
        let info = match f.text(&url).and_then(|t| parse_dlsite_info(&t)) {
            Ok(i) => i,
            Err(e) => {
                r.failed += chunk.len();
                r.error = e;
                done += chunk.len() as i64;
                step(done);
                continue;
            }
        };
        for c in chunk {
            if cancelled() {
                break;
            }
            let w = info.get(&upper_invariant(c)).map(|i| StoreCover {
                title: i.title.clone(),
                image: i.image.clone(),
                referer: String::new(),
            });
            save_one(c, w.as_ref(), dir, &mut idx, &mut r, f, gap_ms);
            done += 1;
            step(done);
        }
        save_cover_index(dir, &idx)?;
    }
    // お店は 1 件ずつ。間を空け、1 件ごとに index.json を保存する
    let mut first = todo.is_empty();
    for c in shops {
        if cancelled() {
            break;
        }
        if !first {
            sleep_ms(gap_ms);
        }
        first = false;
        match f.store(c) {
            Ok(w) => save_one(c, Some(&w), dir, &mut idx, &mut r, f, gap_ms),
            Err(e) => {
                r.failed += 1;
                r.error = e;
                done += 1;
                step(done);
                continue;
            }
        }
        done += 1;
        step(done);
        save_cover_index(dir, &idx)?;
    }
    if !keys.is_empty() {
        save_cover_index(dir, &idx)?;
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;
    use std::cell::RefCell;

    #[test]
    fn dlsite_info() {
        let i = parse_dlsite_info(
            r#"{"rj01000001":{"work_name":"架空の館","work_image":"//img.dlsite.jp/x.jpg"},"RJ01000002":{"work_name":"x","work_image":"https://evil.example/x.jpg"},"RJ01000003":null}"#,
        )
        .unwrap();
        assert_eq!(i["RJ01000001"].image, "https://img.dlsite.jp/x.jpg");
        assert_eq!(i["RJ01000001"].title, "架空の館");
        assert_eq!(i["RJ01000002"].image, "");
        assert!(!i.contains_key("RJ01000003"));
        assert!(parse_dlsite_info("[]").unwrap().is_empty());
        assert!(parse_dlsite_info("{ 壊れた").is_err());
    }

    #[test]
    fn keys() {
        assert_eq!(cover_key("rj01000001", "x"), "RJ01000001");
        assert_eq!(cover_key("", "Steam 1234560 架空の空"), "Steam 1234560");
        assert_eq!(cover_key("", "番号のない庭"), "");
        assert_eq!(cover_file_stem("Steam 1234560"), "Steam_1234560");
    }

    struct Test {
        texts: RefCell<Vec<String>>,
        image_type: &'static str,
    }

    impl CoverFetch for Test {
        fn text(&self, url: &str) -> Result<String, String> {
            self.texts.borrow_mut().push(url.to_string());
            Ok(r#"{"RJ01000001":{"work_name":"架空の館","work_image":"//img.dlsite.jp/a.jpg"},"RJ01000002":{"work_name":"画像なし","work_image":""}}"#.into())
        }
        fn bytes(&self, _: &str, _: &str) -> Result<stores::Fetched, String> {
            Ok(stores::Fetched {
                bytes: vec![1, 2, 3],
                content_type: self.image_type.into(),
            })
        }
        fn store(&self, code: &str) -> Result<StoreCover, String> {
            if code.starts_with("BOOTH") {
                return Err("つながりません".into());
            }
            Ok(StoreCover {
                title: "お店の名前".into(),
                image: "https://x/a.png".into(),
                referer: String::new(),
            })
        }
    }

    #[test]
    fn update() {
        let d = temp_dir("covers-update");
        let f = Test {
            texts: RefCell::new(Vec::new()),
            image_type: "image/jpeg",
        };
        let codes: Vec<String> = ["rj01000001", "RJ01000002", "Steam 1", "BOOTH 2", "番号なし", "RJ01000001"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let r = update_covers(&codes, &d, &f, 0, None).unwrap();
        assert_eq!((r.got, r.missing, r.failed, r.error.as_str()), (2, 1, 1, "つながりません"));
        assert_eq!(f.texts.borrow().len(), 1);
        assert!(f.texts.borrow()[0].ends_with("product_id=RJ01000001,RJ01000002"));
        let idx = read_cover_index(&d).unwrap();
        assert_eq!(idx.get("RJ01000001").unwrap().file, "RJ01000001.jpg");
        assert_eq!(idx.get("rj01000001").unwrap().title, "架空の館");
        assert!(idx.get("RJ01000002").unwrap().missing);
        assert_eq!(idx.get("Steam 1").unwrap().file, "Steam_1.jpg");
        assert!(idx.get("BOOTH 2").is_none());
        assert!(d.join("RJ01000001.jpg").is_file());
        // 2 回目は、覚えたものを飛ばし、取れなかったものだけ取り直す
        let r = update_covers(&codes, &d, &f, 0, None).unwrap();
        assert_eq!((r.got, r.missing, r.failed), (0, 0, 1));
        assert_eq!(f.texts.borrow().len(), 1);
        // 画像でないものは覚えない
        let d2 = temp_dir("covers-update-html");
        let f2 = Test {
            texts: RefCell::new(Vec::new()),
            image_type: "text/html",
        };
        let r = update_covers(&codes[..1], &d2, &f2, 0, None).unwrap();
        assert_eq!((r.got, r.failed, r.error.as_str()), (0, 1, "画像ではありません（text/html）"));
        assert!(!read_cover_index(&d2).unwrap().contains("RJ01000001"));
    }
}
