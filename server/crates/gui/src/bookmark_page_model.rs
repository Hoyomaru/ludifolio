// 「ブックマーク」の画面の、読み取りと表示の形を作る関数（画面に頼らない。テストする）。

use crate::bookmark_ops::file_label;
use crate::library_model::{date, when_text};
use chrono::NaiveDateTime;
use ludifolio_app::bookmark_tools::{BackupsView, BulkPreview, Restored};

/// バックアップ 1 つ
#[derive(Clone, Debug, PartialEq)]
pub struct Backup {
    pub name: String,
    /// どのブラウザのものか（わからなければ空）
    pub browser: String,
    pub at: Option<NaiveDateTime>,
}

/// GET /api/backups の中身
#[derive(Debug, PartialEq)]
pub struct Backups {
    pub items: Vec<Backup>,
    /// 書き込み先・戻し先にできるブックマークのファイル
    pub targets: Vec<String>,
}

impl Backups {
    pub fn from_view(v: &BackupsView) -> Backups {
        Backups {
            items: v
                .items
                .iter()
                .map(|b| Backup {
                    name: b.name.clone(),
                    browser: b.browser.clone(),
                    at: date(&b.at),
                })
                .collect(),
            targets: v.targets.clone(),
        }
    }
}

/// まとめて追加の下見（裏の処理の結果）から、確かめる欄の行。最後の行は「バックアップを取ります」
pub fn preview_lines(p: &BulkPreview) -> Vec<String> {
    let mut lines = Vec::new();
    if p.skipped_in_folder > 0 {
        lines.push(format!("フォルダにすでにある {} 作品は追加しません。", p.skipped_in_folder));
    }
    if p.owned > 0 {
        lines.push(format!("すでに持っている {} 作品は追加しません。", p.owned));
    }
    if p.no_title > 0 {
        lines.push(format!("作品名がわからない {} 作品は、RJ番号を名前にして追加します。", p.no_title));
    }
    if p.title_failed > 0 {
        lines.push(format!(
            "DLsite に接続できず、{} 作品の作品名を取れませんでした（{}）。",
            p.title_failed, p.title_error
        ));
    }
    let missing = p.missing_dirs.len();
    if missing > 0 {
        lines.push(format!(
            "見つからないゲームフォルダ {missing} か所は飛ばしました（その中の作品は「持っている」と判定されません）。"
        ));
    }
    lines.push("追加の前にバックアップを取ります。".into());
    lines
}

/// 追加するものがないときの知らせ
pub fn nothing_text(lines: &[String]) -> String {
    let mut all = vec!["追加するものはありません。".to_string()];
    all.extend(lines.iter().take(lines.len().saturating_sub(1)).cloned());
    all.join("\n")
}

/// バックアップで戻す前に確かめる行
pub fn restore_lines(b: &Backup, file: &str, now: NaiveDateTime) -> Vec<String> {
    vec![
        format!("戻す時点：{}（{}）", when_text(b.at, now), b.name),
        format!("戻し先：{}", file_label(file)),
        "今のブックマークも念のためバックアップしてから戻します。ブラウザは終了しておいてください（Edge は、窓を全部閉じても裏で動き続けることがあります）。".into(),
    ]
}

/// 戻したあとの知らせ（文, 気をつけることか）
pub fn restore_result(r: &Restored) -> (String, bool) {
    match r {
        Restored::BrowserRunning { browsers, .. } => (
            format!(
                "ブラウザ（{}）が起動中なので戻していません。裏で動いている分も終了してから、もう一度押してください。",
                browsers.join(" / ")
            ),
            true,
        ),
        Restored::Done { before, .. } => (
            format!("戻しました（戻す前の分は {before} に残してあります）。ブラウザを起動して確かめてください。"),
            false,
        ),
    }
}

/// 読み込んだファイルの中身を、入れた文の後ろに足す（間に改行を入れ、最後も改行で終える）
pub fn append_text(cur: &str, add: &str) -> String {
    let add = add.strip_prefix('\u{feff}').unwrap_or(add);
    let sep = if !cur.is_empty() && !cur.ends_with('\n') { "\n" } else { "" };
    format!("{cur}{sep}{add}\n")
}

#[cfg(test)]
mod tests {
    use super::{Backup, Backups, append_text, nothing_text, preview_lines, restore_lines, restore_result};
    use chrono::NaiveDateTime;
    use ludifolio_app::bookmark_tools::{BackupView, BackupsView, BulkPreview, Restored};

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    fn now() -> NaiveDateTime {
        at("2026-12-01T10:00:00")
    }

    const EDGE: &str = "C:\\Users\\u\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Bookmarks";

    /// GET /api/backups の中身（型）から、画面で使う形にする
    #[test]
    fn reads_backups() {
        let v = BackupsView {
            items: vec![BackupView {
                name: "Bookmarks-Edge-20261201-090000.json".into(),
                at: "2026-12-01T09:00:00".into(),
                browser: "Edge".into(),
                size: 120,
            }],
            targets: vec![EDGE.into(), "D:\\b.json".into()],
            dir: "X:\\data\\bookmark-backups".into(),
        };
        let b = Backups::from_view(&v);
        assert_eq!(
            b.items,
            vec![Backup {
                name: "Bookmarks-Edge-20261201-090000.json".into(),
                browser: "Edge".into(),
                at: Some(at("2026-12-01T09:00:00")),
            }]
        );
        assert_eq!(b.targets, vec![EDGE.to_string(), "D:\\b.json".into()]);
    }

    #[test]
    fn preview() {
        let lines = preview_lines(&BulkPreview {
            added: 3,
            owned: 2,
            no_title: 1,
            missing_dirs: vec!["E:\\x".into()],
            ..Default::default()
        });
        assert_eq!(
            lines,
            vec![
                "すでに持っている 2 作品は追加しません。",
                "作品名がわからない 1 作品は、RJ番号を名前にして追加します。",
                "見つからないゲームフォルダ 1 か所は飛ばしました（その中の作品は「持っている」と判定されません）。",
                "追加の前にバックアップを取ります。",
            ]
        );
        let lines = preview_lines(&BulkPreview {
            skipped_in_folder: 4,
            ..Default::default()
        });
        assert_eq!(
            nothing_text(&lines),
            "追加するものはありません。\nフォルダにすでにある 4 作品は追加しません。"
        );
    }

    #[test]
    fn restore_texts() {
        let b = Backup {
            name: "Bookmarks-1.json".into(),
            browser: String::new(),
            at: Some(at("2026-11-30T08:00:00")),
        };
        let lines = restore_lines(&b, EDGE, now());
        assert_eq!(lines[0], "戻す時点：昨日 8:00（Bookmarks-1.json）");
        assert_eq!(lines[1], "戻し先：Edge（Default）");
        assert!(lines[2].contains("ブラウザは終了しておいてください"));
        let file = String::from("D:\\b.json");
        let (t, warn) = restore_result(&Restored::BrowserRunning {
            file: file.clone(),
            browsers: vec!["chrome".into()],
        });
        assert!(warn && t.contains("（chrome）"));
        let (t, _) = restore_result(&Restored::Done {
            file,
            before: "Bookmarks-2.json".into(),
        });
        assert!(t.starts_with("戻しました（戻す前の分は Bookmarks-2.json"));
    }

    #[test]
    fn appends() {
        assert_eq!(append_text("", "\u{feff}a"), "a\n");
        assert_eq!(append_text("x", "a\n"), "x\na\n\n");
        assert_eq!(append_text("x\n", "a"), "x\na\n");
    }
}
