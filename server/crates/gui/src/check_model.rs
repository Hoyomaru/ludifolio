// 「照らし合わせ」の画面の中身（描かない計算）。テストはこのファイルの下

use crate::library_model::{date_of, fold};
use chrono::NaiveDateTime;
use ludifolio_app::check::{CheckRowView, CheckView};
use std::collections::{HashMap, HashSet};

/// 行の AS の欄（AS の結果があるとき）
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AsCell {
    pub found: bool,
    /// 見つからなかったときの種類（「見つからない」など）
    pub kind: String,
    pub version: String,
    pub url: String,
    /// 最新のスレッドが翻訳・パッチのもの
    pub patch: bool,
    /// 番号でなく作品名で見つけたもの
    pub by_title: bool,
    /// AS Patch Finder で付けた印（「確認済み」「見送り」。なければ空）
    pub mark: String,
}

/// 「見送り」の印（bookmark_tools の、まとめるときに除くものと同じ）
const SKIP_MARK: &str = "見送り";

/// GET /api/check の 1 行：気になるリストの 1 作品
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub code: String,
    pub title: String,
    pub url: String,
    /// owned・maybe・notowned
    pub status: String,
    pub score: f64,
    pub how: String,
    /// 手元の候補と合っていると確かめた
    pub confirmed: bool,
    pub match_name: String,
    pub match_path: String,
    pub near: String,
    pub near_path: String,
    pub as_cell: Option<AsCell>,
    /// 最初から「消す」にチェックを付ける（持っている）
    pub default_delete: bool,
}

impl Row {
    pub fn from_view(v: &CheckRowView) -> Row {
        Row {
            code: v.code.clone(),
            title: v.title.clone(),
            url: v.url.clone(),
            status: v.status.clone(),
            score: v.score,
            how: v.how.clone(),
            confirmed: v.confirmed,
            match_name: v.match_name.clone(),
            match_path: v.match_path.clone(),
            near: v.near.clone(),
            near_path: v.near_path.clone(),
            as_cell: v.as_cell.as_ref().map(|a| AsCell {
                found: a.found,
                kind: a.kind.clone(),
                version: a.version.clone(),
                url: a.url.clone(),
                patch: a.patch,
                by_title: a.by_title,
                mark: a.mark.clone(),
            }),
            default_delete: v.default_delete,
        }
    }

    /// 手元の候補の場所（合っている候補か、いちばん近い候補）。なければ空
    pub fn path(&self) -> &str {
        if self.match_path.is_empty() {
            &self.near_path
        } else {
            &self.match_path
        }
    }

    /// 次に手に入れる候補か：まだ持っていなくて、AS で見つかっていて、「見送り」にしていない
    pub fn is_next(&self) -> bool {
        self.status != "owned" && self.as_cell.as_ref().is_some_and(|a| a.found && a.mark != SKIP_MARK)
    }

    fn has_patch(&self) -> bool {
        self.as_cell.as_ref().is_some_and(|a| a.patch)
    }

    /// 手元の候補があるか（「似かた」を出すか）
    pub fn has_cand(&self) -> bool {
        !self.match_name.is_empty() || !self.near.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    /// 照らし合わせたか（起動してからまだなら false）
    pub ran: bool,
    pub ran_at: Option<NaiveDateTime>,
    pub wish_count: i64,
    pub cand_count: i64,
    pub rows: Vec<Row>,
    pub bookmark_folder: String,
    pub game_dir_count: i64,
    pub threshold: f64,
    pub can_delete: bool,
    pub delete_note: String,
}

impl Data {
    pub fn from_view(v: &CheckView) -> Data {
        Data {
            ran: v.ran,
            ran_at: date_of(&v.ran_at),
            wish_count: v.wish_count as i64,
            cand_count: v.cand_count as i64,
            rows: v.rows.iter().map(Row::from_view).collect(),
            bookmark_folder: v.bookmark_folder.clone(),
            game_dir_count: v.game_dir_count as i64,
            threshold: v.threshold,
            can_delete: v.can_delete,
            delete_note: v.delete_note.clone(),
        }
    }

    /// AS の欄を出すか（どれかの行に AS の結果がある）
    pub fn has_as(&self) -> bool {
        self.rows.iter().any(|r| r.as_cell.is_some())
    }
}

/// 判定の並び（チップ・並べ替え）
pub const STATUSES: [&str; 3] = ["owned", "maybe", "notowned"];

pub fn status_label(status: &str) -> &str {
    match status {
        "owned" => "持っている",
        "maybe" => "たぶん持っている",
        "notowned" => "持っていない",
        other => other,
    }
}

/// 一覧の絞り込み
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Only {
    /// 判定（STATUSES のどれか）
    Status(&'static str),
    /// 次に手に入れる候補（Row::is_next）
    Next,
    /// そのうち、翻訳・パッチのあるもの
    NextPatch,
}

impl Only {
    pub fn label(self) -> &'static str {
        match self {
            Only::Status(s) => status_label(s),
            Only::Next => "次の候補（AS にある）",
            Only::NextPatch => "次の候補・翻訳あり",
        }
    }
    pub fn matches(self, r: &Row) -> bool {
        match self {
            Only::Status(s) => r.status == s,
            Only::Next => r.is_next(),
            Only::NextPatch => r.is_next() && r.has_patch(),
        }
    }
    /// 次の候補を見ているか（手元の候補の代わりに、AS のことを大きく出す）
    pub fn is_next(self) -> bool {
        matches!(self, Only::Next | Only::NextPatch)
    }
}

/// 似かたの一言
pub fn score_word(score: f64, threshold: f64) -> &'static str {
    if score <= 0. {
        ""
    } else if score >= 0.999 {
        "一致"
    } else if score >= 0.85 {
        "高い"
    } else if score >= threshold {
        "中"
    } else {
        "低い"
    }
}

/// 判定ごとの数（STATUSES の順）
pub fn summary(rows: &[Row]) -> [usize; 3] {
    let mut n = [0; 3];
    for r in rows {
        if let Some(i) = STATUSES.iter().position(|s| *s == r.status) {
            n[i] += 1;
        }
    }
    n
}

/// 出す行（rows の番号）：only と言葉で絞り込み、判定の順・似かたの高い順に並べる。
/// 次の候補は、すぐ選べるものから：まだ見ていない → 確認済み、その中で翻訳あり → なし、番号で見つかった → 作品名で見つかった（要確認）
pub fn shown_rows(rows: &[Row], filter: &str, only: Option<Only>) -> Vec<usize> {
    let q = fold(filter.trim());
    let order = |s: &str| STATUSES.iter().position(|x| *x == s).unwrap_or(STATUSES.len());
    let mut out: Vec<usize> = (0..rows.len())
        .filter(|&i| only.is_none_or(|o| o.matches(&rows[i])))
        .filter(|&i| q.is_empty() || [&rows[i].title, &rows[i].code].iter().any(|v| fold(v).contains(&q)))
        .collect();
    if only.is_some_and(Only::is_next) {
        out.sort_by_key(|&i| {
            let a = rows[i].as_cell.as_ref();
            (
                a.is_some_and(|a| !a.mark.is_empty()),
                !rows[i].has_patch(),
                a.is_some_and(|a| a.by_title),
            )
        });
        return out;
    }
    // 安定な並べ替え（同じなら元の順）
    out.sort_by(|&a, &b| {
        order(&rows[a].status)
            .cmp(&order(&rows[b].status))
            .then(rows[b].score.partial_cmp(&rows[a].score).unwrap_or(std::cmp::Ordering::Equal))
    });
    out
}

/// 照らし合わせ直したあとの「消す」のチェック。前の結果（prev）と判定が変わらない作品は前のチェックを残し、
/// ほかは最初の値（持っているなら付ける）。持っていない作品には付けない
pub fn keep_checks(rows: &[Row], prev: Option<&[Row]>, prev_del: &HashSet<String>) -> HashSet<String> {
    let before: Option<HashMap<&str, &str>> = prev.map(|p| p.iter().map(|r| (r.code.as_str(), r.status.as_str())).collect());
    rows.iter()
        .filter(|r| r.status != "notowned")
        .filter(|r| match &before {
            Some(b) if b.get(r.code.as_str()) == Some(&r.status.as_str()) => prev_del.contains(&r.code),
            _ => r.default_delete,
        })
        .map(|r| r.code.clone())
        .collect()
}

/// AS の欄の一言
pub fn as_text(a: &AsCell) -> String {
    if a.found {
        if a.version.is_empty() {
            "見つかった".into()
        } else {
            format!("見つかった {}", a.version)
        }
    } else {
        a.kind.clone()
    }
}

/// 「持っていない作品を AS で検索」でクリップボードに入れる文（1 行に「RJ番号<TAB>作品名」。作品名がなければ番号だけ）
pub fn not_owned_clip(rows: &[&Row]) -> String {
    rows.iter()
        .map(|r| {
            if r.title.is_empty() || r.title == "(タイトル不明)" {
                r.code.clone()
            } else {
                let t: String = r
                    .title
                    .split(['\t', '\r', '\n'])
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{}\t{t}", r.code)
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// 持っていない作品の AS の結果が届いたときの知らせ
pub fn arrived_text(found: usize, done: bool) -> String {
    if done {
        format!(
            "AS で調べ終わりました。見つかった作品は {found} です。「AS で見つかった作品をまとめる…」で、ブックマークをフォルダにまとめられます。"
        )
    } else {
        format!("AS から結果が届きました（見つかった作品は今のところ {found}）。検索が続いている間は、届くたびに新しくなります。")
    }
}

/// 消す前の確かめの文
pub fn delete_lines(folder: &str, maybe: usize, hidden: usize) -> Vec<String> {
    let mut out = vec![if folder.is_empty() {
        "対象：ブックマーク全体".to_string()
    } else {
        format!("対象：フォルダ「{folder}」の中だけ")
    }];
    if maybe > 0 {
        out.push(format!(
            "うち「たぶん持っている」が {maybe} 作品。この手元の候補で合っていると覚えます。"
        ));
    }
    if hidden > 0 {
        out.push(format!("うち、表示の絞り込みで今は表に出ていないものが {hidden} 作品"));
    }
    out.push("消す前にバックアップを取ります（「バックアップから戻す」で戻せます）。".into());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(code: &str, status: &str, score: f64) -> Row {
        Row {
            code: code.into(),
            title: format!("架空の作品 {code}"),
            status: status.into(),
            score,
            default_delete: status == "owned",
            ..Row::default()
        }
    }

    /// GET /api/check の中身（型）から、画面で使う形にする
    #[test]
    fn reads_view() {
        let row = CheckRowView {
            code: "RJ01000001".into(),
            title: "架空の作品".into(),
            url: "https://example.invalid/w".into(),
            status: "maybe".into(),
            score: 0.75,
            how: "名前".into(),
            confirmed: false,
            match_name: String::new(),
            match_path: String::new(),
            near: "架空".into(),
            near_path: "X:\\g\\架空".into(),
            as_cell: None,
            default_delete: false,
        };
        let v = CheckView {
            ran: true,
            ran_at: Some("2026-12-01T10:20:30".into()),
            wish_count: 3,
            cand_count: 9,
            missing_dirs: vec![],
            unreadable_dirs: vec![],
            rows: vec![
                row.clone(),
                CheckRowView {
                    code: "RJ01000002".into(),
                    status: "notowned".into(),
                    score: 0.,
                    near: String::new(),
                    near_path: String::new(),
                    as_cell: Some(ludifolio_app::updates::AsCellView {
                        found: true,
                        kind: String::new(),
                        version: "v1.1".into(),
                        url: "https://example.invalid/t".into(),
                        patch: true,
                        by_title: false,
                        mark: "確認済み".into(),
                    }),
                    ..row
                },
            ],
            bookmark_folder: "気になる".into(),
            game_dir_count: 2,
            threshold: 0.6,
            can_delete: true,
            delete_note: String::new(),
        };
        let d = Data::from_view(&v);
        assert!(d.ran && d.ran_at.is_some());
        assert_eq!((d.wish_count, d.cand_count, d.game_dir_count), (3, 9, 2));
        assert_eq!(d.rows[0].path(), "X:\\g\\架空");
        assert!(d.rows[0].has_cand() && d.rows[0].as_cell.is_none());
        assert!(!d.rows[1].has_cand());
        assert!(d.has_as());
        assert_eq!(as_text(d.rows[1].as_cell.as_ref().unwrap()), "見つかった v1.1");
    }

    #[test]
    fn words() {
        assert_eq!(score_word(0., 0.6), "");
        assert_eq!(score_word(1., 0.6), "一致");
        assert_eq!(score_word(0.9, 0.6), "高い");
        assert_eq!(score_word(0.7, 0.6), "中");
        assert_eq!(score_word(0.5, 0.6), "低い");
        assert_eq!(status_label("maybe"), "たぶん持っている");
    }

    #[test]
    fn sorts_and_filters() {
        let rows = vec![
            row("RJ01000001", "notowned", 0.),
            row("RJ01000002", "owned", 0.9),
            row("RJ01000003", "maybe", 0.7),
            row("RJ01000004", "owned", 1.),
        ];
        assert_eq!(shown_rows(&rows, "", None), vec![3, 1, 2, 0]);
        assert_eq!(shown_rows(&rows, "", Some(Only::Status("owned"))), vec![3, 1]);
        assert_eq!(shown_rows(&rows, "ｒｊ01000003", None), vec![2]);
        assert_eq!(summary(&rows), [2, 1, 1]);
    }

    #[test]
    fn next_to_get_is_found_and_not_owned() {
        let with = |code: &str, status: &str, a: AsCell| Row {
            as_cell: Some(a),
            ..row(code, status, 0.)
        };
        let found = AsCell {
            found: true,
            ..AsCell::default()
        };
        let mark = |m: &str| AsCell {
            mark: m.into(),
            patch: true,
            ..found.clone()
        };
        let rows = vec![
            with("RJ01000001", "notowned", mark("確認済み")),
            with("RJ01000002", "notowned", found.clone()),
            with("RJ01000003", "owned", found.clone()),
            with("RJ01000004", "notowned", mark("見送り")),
            with("RJ01000005", "maybe", mark("")),
            with("RJ01000006", "notowned", AsCell::default()),
            row("RJ01000007", "notowned", 0.),
            with(
                "RJ01000008",
                "notowned",
                AsCell {
                    by_title: true,
                    ..found.clone()
                },
            ),
        ];
        // 持っている・見送り・見つからない・まだ調べていない、は入れない
        assert_eq!(shown_rows(&rows, "", Some(Only::Next)), vec![4, 1, 7, 0]);
        assert_eq!(shown_rows(&rows, "", Some(Only::NextPatch)), vec![4, 0]);
        assert_eq!(shown_rows(&rows, "01000002", Some(Only::Next)), vec![1]);
    }

    #[test]
    fn keeps_checks_when_status_stays() {
        let prev = vec![row("RJ01000001", "owned", 1.), row("RJ01000002", "maybe", 0.7)];
        let del: HashSet<String> = HashSet::new();
        // 前は持っている作品のチェックを外していた → 残す。たぶん → 持っている に変わった作品は最初の値（付ける）
        let now = vec![
            row("RJ01000001", "owned", 1.),
            row("RJ01000002", "owned", 1.),
            row("RJ01000003", "notowned", 0.),
        ];
        let got = keep_checks(&now, Some(&prev), &del);
        assert_eq!(got, HashSet::from(["RJ01000002".to_string()]));
        // 前の結果がなければ、持っている作品に付ける
        let got = keep_checks(&now, None, &del);
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn as_search() {
        let mut a = row("RJ01000001", "notowned", 0.);
        a.title = "架空\tの作品".into();
        let mut b = row("RJ01000002", "notowned", 0.);
        b.title = "(タイトル不明)".into();
        assert_eq!(not_owned_clip(&[&a, &b]), "RJ01000001\t架空 の作品\r\nRJ01000002");
        assert!(arrived_text(3, true).starts_with("AS で調べ終わりました。見つかった作品は 3 です。"));
        assert!(arrived_text(1, false).contains("今のところ 1"));
    }

    #[test]
    fn delete_text() {
        let l = delete_lines("気になる", 2, 1);
        assert_eq!(l[0], "対象：フォルダ「気になる」の中だけ");
        assert_eq!(l.len(), 4);
        assert_eq!(delete_lines("", 0, 0), vec!["対象：ブックマーク全体".to_string(), l[3].clone()]);
    }
}
