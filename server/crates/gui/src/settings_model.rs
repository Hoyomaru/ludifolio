// 「設定」の画面の中身（描かない計算）。テストはこのファイルの下

use ::platform::clock::{self, Timestamp};
use ludifolio_app::settings::BrowserBookmarks;
use ludifolio_app::version_check::View;

/// 新しい版の知らせの、今の様子の 1 行（今の版・最後に確かめた時・最新）
pub fn version_summary(v: &View) -> String {
    let current = v.current.as_str();
    let when = v
        .last_check
        .and_then(|t| Timestamp::from_second(t).ok())
        .map(|t| clock::civil(t).strftime("%Y-%m-%d %H:%M").to_string());
    let latest = match (when, v.latest.as_deref()) {
        (None, _) => "まだ確かめていません".to_string(),
        (Some(w), Some(l)) if ludifolio_app::version_check::is_newer(l, current) => {
            format!("最後に確かめた時：{w}（新しい版 v{l} があります）")
        }
        (Some(w), Some(_)) => format!("最後に確かめた時：{w}（今の版が最新です）"),
        (Some(w), None) => format!("最後に確かめた時：{w}"),
    };
    format!("今の版：v{current}。{latest}")
}

/// ブラウザのブックマーク（…\Bookmarks）か。web 版の /[\\/]Bookmarks$/i と同じ
pub fn is_bookmarks(p: &str) -> bool {
    let lower = p.to_lowercase();
    lower.ends_with("\\bookmarks") || lower.ends_with("/bookmarks")
}

/// 一覧に足す（送る直前の最新の一覧に足す。同じものを足したときの扱いはサーバーに任せる）
pub fn with_added(list: &[String], p: &str) -> Vec<String> {
    let mut v = list.to_vec();
    v.push(p.to_string());
    v
}

pub fn without(list: &[String], p: &str) -> Vec<String> {
    list.iter().filter(|x| *x != p).cloned().collect()
}

/// まだ足していないブラウザのブックマーク（名前, パス）。パスは大文字小文字を区別せずに比べる
pub fn left_browsers(found: &[BrowserBookmarks], sources: &[String]) -> Vec<(String, String)> {
    found
        .iter()
        .filter(|b| !sources.iter().any(|s| s.to_lowercase() == b.path.to_lowercase()))
        .map(|b| (b.label.clone(), b.path.clone()))
        .collect()
}

/// 打ち込んだパス（前後の空白と、エクスプローラーの「パスのコピー」で付く " を外す）
pub fn typed_path(text: &str) -> String {
    let t = text.trim();
    let t = t.strip_prefix('"').unwrap_or(t);
    t.strip_suffix('"').unwrap_or(t).to_string()
}

/// 数の欄。min〜max でなければ、出す文言
pub fn parse_number(text: &str, min: f64, max: f64) -> Result<f64, String> {
    match text.trim().parse::<f64>() {
        Ok(v) if v.is_finite() && v >= min && v <= max => Ok(v),
        _ => Err(format!("{min}〜{max} で入れてください")),
    }
}

/// 欄に出す数（threshold は 0.60 のように小数 2 けた）
pub fn number_text(v: f64, decimals: usize) -> String {
    format!("{v:.decimals$}")
}

/// 選ぶ欄の項目：全体・選んでいるもの（一覧にないときも）・残りの一覧
pub fn folder_items(whole: &str, list: &[String], chosen: &str) -> Vec<String> {
    let mut items = vec![whole.to_string()];
    if !chosen.is_empty() {
        items.push(chosen.to_string());
    }
    items.extend(list.iter().filter(|f| *f != chosen).cloned());
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use ludifolio_app::settings::BrowserBookmarks;
    use ludifolio_app::version_check::View;

    fn view(allow: Option<bool>, last_check: Option<i64>, latest: Option<&str>) -> View {
        View {
            current: "3.1.0".into(),
            ask: allow.is_none(),
            allow,
            newer: None,
            newer_url: None,
            latest: latest.map(str::to_string),
            updated: None,
            last_check,
            last_error: None,
            due: false,
        }
    }

    #[test]
    fn version_summary_text() {
        assert_eq!(version_summary(&view(None, None, None)), "今の版：v3.1.0。まだ確かめていません");
        let checked = |latest: &str| version_summary(&view(Some(true), Some(0), Some(latest)));
        assert!(checked("3.2.0").ends_with("（新しい版 v3.2.0 があります）"), "{}", checked("3.2.0"));
        assert!(checked("3.1.0").ends_with("（今の版が最新です）"));
        assert!(checked("3.0.0").ends_with("（今の版が最新です）"), "Release より手元が新しいとき");
    }

    #[test]
    fn bookmarks_path() {
        assert!(is_bookmarks(r"C:\Users\a\AppData\Local\Microsoft\Edge\User Data\Default\Bookmarks"));
        assert!(is_bookmarks("/home/a/.config/microsoft-edge/Default/bookmarks"));
        assert!(!is_bookmarks(r"C:\a\Bookmarks.bak"));
        assert!(!is_bookmarks("Bookmarks"));
    }

    #[test]
    fn lists() {
        let cur = vec!["a".to_string(), "b".to_string()];
        assert_eq!(with_added(&cur, "c"), ["a", "b", "c"]);
        assert_eq!(without(&cur, "a"), ["b"]);
        assert_eq!(with_added(&[], "c"), ["c"]);
    }

    #[test]
    fn browsers_left() {
        let b = |label: &str, path: &str| BrowserBookmarks {
            label: label.into(),
            path: path.into(),
        };
        let found = [b("Edge", "C:\\E\\Bookmarks"), b("Chrome", "C:\\C\\Bookmarks")];
        assert_eq!(
            left_browsers(&found, &["c:\\e\\bookmarks".into()]),
            vec![("Chrome".to_string(), "C:\\C\\Bookmarks".to_string())]
        );
    }

    #[test]
    fn typed_and_numbers() {
        assert_eq!(typed_path("  \"D:\\Games\"  "), "D:\\Games");
        assert_eq!(parse_number("3", 1.0, 6.0), Ok(3.0));
        assert_eq!(parse_number("7", 1.0, 6.0), Err("1〜6 で入れてください".into()));
        assert_eq!(parse_number("x", 0.3, 0.95), Err("0.3〜0.95 で入れてください".into()));
        assert_eq!(number_text(0.6, 2), "0.60");
        assert_eq!(number_text(3.0, 0), "3");
    }

    #[test]
    fn folder_items_keep_missing_choice() {
        let list = vec!["A".to_string(), "B".to_string()];
        assert_eq!(folder_items("全体", &list, ""), vec!["全体", "A", "B"]);
        assert_eq!(folder_items("全体", &list, "B"), vec!["全体", "B", "A"]);
        assert_eq!(folder_items("全体", &list, "Z"), vec!["全体", "Z", "A", "B"]);
    }
}
