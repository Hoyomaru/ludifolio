// DLsite の作品ページの「更新情報」のうち、いちばん新しいもの（data\dlsite-updates.json）。
// 設定で選んだときだけ、Ludifolio を開いている間に、持っている作品を 1 つずつ DLsite に尋ねる（いつ尋ねるかは crates/app の dlsite_news.rs）。
// 更新の画面（updates.rs）が、手元のファイルの日付と比べるのに使う。
// 読み方は、拡張機能（extension/lib/apf の revisions.ts・parse.ts の parseRevisions）と同じ。直すときは両方を直す

use crate::covers::{CoverFetch, DLSITE_CODE_RE, sleep_ms};
use crate::dedupe::compare_work_version;
use crate::error::ReadError;
use crate::settings::read_saved;
use crate::title::{lower_invariant, nfkc_dotnet, upper_invariant};
use fancy_regex::Regex;
use platform::clock::{self, Date};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

pub const DLSITE_REVISION_URL: &str = "https://www.dlsite.com/api/product/maniax/fetchRevision?product_id=";
/// 同じ作品を、次に尋ねるまでの秒数（7 日）
const ASK_AGAIN: i64 = 7 * 86400;
/// 中身の変わる更新が見つかるまで見るページの数
const MAX_PAGES: usize = 5;
/// 続けてこの数だけ取れなければ、つながらないとみなしてやめる
const GIVE_UP_AFTER: usize = 3;
/// ファイルに書く間（件）
const SAVE_EVERY: usize = 10;

/// 作品 1 つの、いちばん新しい更新
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct News {
    /// 尋ねた時（UNIX 時間の秒）
    pub at: i64,
    /// 更新の日（「2024-02-03」の形。更新がない・作品がなければ空）
    pub date: String,
    /// その更新の説明に書いてあった版（なければ空）
    pub ver: String,
}

/// 番号（大文字）→ いちばん新しい更新
pub type NewsMap = BTreeMap<String, News>;

/// 読む。ないとき・壊れているとき（横に写しを残す）は空。読めなければ Err
pub fn read_news(path: &Path) -> Result<NewsMap, ReadError> {
    let Some(Value::Object(o)) = read_saved(path)? else {
        return Ok(NewsMap::new());
    };
    Ok(o.into_iter()
        .filter_map(|(k, v)| Some((upper_invariant(&k), serde_json::from_value(v).ok()?)))
        .collect())
}

fn save_news(path: &Path, news: &NewsMap) -> Result<(), String> {
    serde_json::to_string(news)
        .map_err(std::io::Error::other)
        .and_then(|text| crate::fsx::write_text_safely(path, &text))
        .map_err(|e| format!("{} を書けません: {}", path.display(), crate::fsx::error_text(&e)))
}

/// codes のうち、尋ねるもの：DLsite の作品で、まだ尋ねていないか、前に尋ねてから 7 日たったもの（now は UNIX 時間の秒）
pub fn due<'a>(codes: impl Iterator<Item = &'a str>, news: &NewsMap, now: i64) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in codes.filter(|c| DLSITE_CODE_RE.is_match(c)).map(upper_invariant) {
        // 時計を戻したときも、先の日時のまま止まらない
        let fresh = news.get(&k).is_some_and(|n| (0..ASK_AGAIN).contains(&(now - n.at)));
        if !fresh && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// 更新の説明の中の版：「Ver1.0.3に更新」「バージョンを1.0.0から1.0.1へ」（NFKC にして小文字にしたものに当てる）
static VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:(?<![a-z0-9_])ver(?:sion)?\.?\s*|バージョン\s*(?:を|が|は)?\s*)([0-9]+(?:\.[0-9]+)+)",
        r"|([0-9]+(?:\.[0-9]+)+)\s*(?:へ|に)\s*(?:更新|アップデート|変更)"
    ))
    .unwrap()
});
static DATE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9]{4})[^0-9]+([0-9]{1,2})[^0-9]+([0-9]{1,2})").unwrap());

/// 説明の中の版。2 つ以上あれば、いちばん新しいもの
fn version_in(info: &str) -> String {
    let text = lower_invariant(&nfkc_dotnet(info));
    let mut best = String::new();
    for c in VERSION_RE.captures_iter(&text).flatten() {
        let v = c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str());
        if best.is_empty() || compare_work_version(v, &best) == Some(1) {
            best = v.to_string();
        }
    }
    best
}

fn date_in(text: &str) -> Option<Date> {
    let c = DATE_RE.captures(text).ok()??;
    let n = |i: usize| c.get(i).map_or("", |m| m.as_str());
    clock::parse_date(&format!("{}-{:0>2}-{:0>2}", n(1), n(2), n(3)))
}

/// 値段だけの更新か（中身は変わらない）
fn price_only(r: &Value) -> bool {
    r["content_update_type"]
        .as_array()
        .is_some_and(|t| !t.is_empty() && t.iter().all(|t| t == "価格改定"))
}

/// 答えの 1 ページ → 中身の変わる更新のうち、いちばん新しいもの（日付と版）と、続きがあるか。形がちがえば Err
fn parse_page(json: &str) -> Result<(Option<(Date, String)>, bool), String> {
    let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| format!("DLsite の更新情報を読めません: {e}"))?;
    if v["success"] != true {
        return Err("DLsite の更新情報の形がちがいます".into());
    }
    let newest = v["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| !price_only(r))
        .filter_map(|r| {
            Some((
                date_in(r["release_date"].as_str()?)?,
                version_in(r["info"].as_str().unwrap_or_default()),
            ))
        })
        .reduce(|a, b| if b.0 > a.0 { b } else { a });
    Ok((newest, v["more"] == true))
}

/// 作品 1 つの、いちばん新しい更新を尋ねる。答えは新しい順に来るので、見つかったページでやめる
fn ask(code: &str, f: &dyn CoverFetch, gap_ms: u64) -> Result<News, String> {
    for page in 1..=MAX_PAGES {
        if page > 1 {
            sleep_ms(gap_ms);
        }
        let (newest, more) = parse_page(&f.text(&format!("{DLSITE_REVISION_URL}{code}&page={page}&locale=ja_JP"))?)?;
        if let Some((date, ver)) = newest {
            return Ok(News {
                at: 0,
                date: date.to_string(),
                ver,
            });
        }
        if !more {
            break;
        }
    }
    Ok(News::default())
}

/// codes を順に尋ねて、path に書く。stop が真になったらやめる（取れた分は残る）。
/// 続けて取れずにやめたとき・書けないときは Err（わけ）
pub fn update_news(
    codes: &[String],
    path: &Path,
    f: &dyn CoverFetch,
    gap_ms: u64,
    now: impl Fn() -> i64,
    stop: impl Fn() -> bool,
) -> Result<(), String> {
    let mut news = read_news(path).map_err(|e| e.0)?;
    let (mut errors, mut unsaved) = (0, 0);
    let mut result = Ok(());
    for (n, code) in codes.iter().enumerate() {
        if n > 0 {
            sleep_ms(gap_ms);
        }
        if stop() {
            break;
        }
        match ask(code, f, gap_ms) {
            Ok(got) => {
                news.insert(code.clone(), News { at: now(), ..got });
                errors = 0;
                unsaved += 1;
            }
            Err(e) => {
                errors += 1;
                if errors == GIVE_UP_AFTER {
                    result = Err(e);
                    break;
                }
            }
        }
        if unsaved == SAVE_EVERY {
            save_news(path, &news)?;
            unsaved = 0;
        }
    }
    if unsaved > 0 {
        save_news(path, &news)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{Fetched, StoreCover};
    use crate::testutil::temp_dir;
    use serde_json::json;
    use std::cell::RefCell;

    fn page(list: Value, more: Value) -> String {
        json!({ "success": true, "list": list, "more": more }).to_string()
    }

    #[test]
    fn reads_the_newest_that_changes_the_contents() {
        let r = |date: &str, types: Value, info: &str| json!({ "release_date": date, "content_update_type": types, "info": info });
        let newest = |list: Value| parse_page(&page(list, Value::Null)).unwrap().0.map(|(d, v)| (d.to_string(), v));
        let some = |d: &str, v: &str| Some((d.to_string(), v.to_string()));
        // 値段だけの更新は数えない。値段と中身の両方なら数える
        let price = r("2024年03月01日", json!(["価格改定"]), "");
        let fix = r("2024年02月03日", json!(["価格改定", "不具合修正"]), "Ver1.0.3に更新");
        let old = r("2024年1月2日", Value::Null, "");
        assert_eq!(newest(json!([price, fix, old])), some("2024-02-03", "1.0.3"));
        assert_eq!(newest(json!([old, fix])), some("2024-02-03", "1.0.3"));
        assert_eq!(newest(json!([old])), some("2024-01-02", ""));
        assert_eq!(newest(json!([price])), None);
        // 日付が読めないものは飛ばす。作品がなければ空の並びが来る
        assert_eq!(newest(json!([r("近日", json!([]), ""), {}])), None);
        assert_eq!(newest(json!([])), None);
        for bad in ["", "<html>", "[]", "{}", r#"{"success":false,"list":[]}"#] {
            assert!(parse_page(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_versions_like_the_extension() {
        for (info, ver) in [
            ("Ver1.0.3に更新", "1.0.3"),
            ("バージョンを1.0.0から1.0.1へ変更", "1.0.1"),
            ("Ｖｅｒ．１．１０\nVer1.9 の不具合", "1.10"),
            ("version 2.0", "2.0"),
            ("新ver1.2", "1.2"),
            // 番号とわからないもの
            ("ver2", ""),
            ("server1.2", ""),
            ("1.5 倍になりました", ""),
        ] {
            assert_eq!(version_in(info), ver, "{info}");
        }
    }

    #[test]
    fn asks_again_after_seven_days() {
        let now = 1_000_000_000;
        let at = |at: i64| News { at, ..News::default() };
        let news = NewsMap::from([
            ("RJ01000001".to_string(), at(now - ASK_AGAIN + 1)),
            ("RJ01000002".to_string(), at(now - ASK_AGAIN)),
            ("RJ01000003".to_string(), at(now + 5)),
        ]);
        let codes = ["RJ01000001", "rj01000002", "RJ01000003", "RJ01000004", "RJ01000004", "Steam 1", ""];
        assert_eq!(due(codes.into_iter(), &news, now), ["RJ01000002", "RJ01000003", "RJ01000004"]);
    }

    /// RJ01000001 は 2 ページ目に更新がある、RJ01000002 は更新がない、ほかはつながらない
    #[derive(Default)]
    struct Test {
        asked: RefCell<Vec<String>>,
    }

    impl CoverFetch for Test {
        fn text(&self, url: &str) -> Result<String, String> {
            let q = url.strip_prefix(DLSITE_REVISION_URL).unwrap().replace("&locale=ja_JP", "");
            self.asked.borrow_mut().push(q.clone());
            let price = json!([{ "release_date": "2024年03月01日", "content_update_type": ["価格改定"] }]);
            match q.as_str() {
                "RJ01000001&page=1" => Ok(page(price, json!(true))),
                "RJ01000001&page=2" => Ok(page(json!([{ "release_date": "2024年02月03日", "info": "ver1.05" }]), json!(true))),
                "RJ01000002&page=1" => Ok(page(json!([]), Value::Null)),
                _ => Err("つながりません".into()),
            }
        }
        fn bytes(&self, _: &str, _: &str) -> Result<Fetched, String> {
            unreachable!("画像は取らない")
        }
        fn store(&self, _: &str) -> Result<StoreCover, String> {
            unreachable!("ほかのお店には尋ねない")
        }
    }

    #[test]
    fn remembers_answers_and_gives_up_offline() {
        let p = temp_dir("dlsite-news").join("dlsite-updates.json");
        let codes = |list: &[u32]| -> Vec<String> { list.iter().map(|n| format!("RJ0100000{n}")).collect() };
        let f = Test::default();
        // つながらないものは覚えない。続けて 3 件つながらなければ、残りは尋ねない
        let r = update_news(&codes(&[1, 3, 2, 4, 5, 6, 7]), &p, &f, 0, || 100, || false);
        assert_eq!(r.unwrap_err(), "つながりません");
        let news = read_news(&p).unwrap();
        let want = News {
            at: 100,
            date: "2024-02-03".into(),
            ver: "1.05".into(),
        };
        assert_eq!(news.get("RJ01000001"), Some(&want));
        assert_eq!(
            news.get("RJ01000002"),
            Some(&News {
                at: 100,
                ..News::default()
            })
        );
        assert_eq!(news.len(), 2);
        assert!(!f.asked.borrow().iter().any(|q| q.starts_with("RJ01000007")));
        // やめると言われたら、何も尋ねない
        f.asked.borrow_mut().clear();
        update_news(&codes(&[1]), &p, &f, 0, || 200, || true).unwrap();
        assert!(f.asked.borrow().is_empty());
        assert_eq!(read_news(&p).unwrap(), news);
    }

    /// 本物の DLsite から、番号 1 つの答えを読めるか。ふだんは回さない（LUDIFOLIO_TEST_CODE=番号 cargo test real_revisions -- --ignored）
    #[test]
    #[ignore]
    fn real_revisions() {
        let code = std::env::var("LUDIFOLIO_TEST_CODE").expect("LUDIFOLIO_TEST_CODE に番号を入れてください");
        let p = temp_dir("dlsite-news-real").join("dlsite-updates.json");
        update_news(std::slice::from_ref(&code), &p, &crate::covers::NetFetch, 0, || 1, || false).unwrap();
        assert!(!read_news(&p).unwrap()[&code].date.is_empty());
    }
}
