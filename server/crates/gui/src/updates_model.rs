// 「更新」の画面の中身（描かない計算）。テストはこのファイルの下

use crate::library_model::{date_of, fold, ver_text, without_ext};
use chrono::NaiveDateTime;
use ludifolio_app::import::{Imported, NewVersionPreview};
use ludifolio_app::updates::shown_title;
use ludifolio_app::updates::{AsHandoff, ByDate, SAME_WITHIN_DAYS, UpdateRowView, UpdatesView};

/// 1 行：持っている作品のうち、AS に手元より新しい版があるものと、日付から見てあるかもしれないもの
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub code: String,
    /// 一覧に出す名前（label_of）
    pub label: String,
    /// AS のスレッド名
    pub title: String,
    pub name: String,
    pub path: String,
    pub is_archive: bool,
    pub folder_ver: String,
    /// フォルダ名に版がない作品の、中から読んだ版と、読んだ所（なければ空）
    pub inside_ver: String,
    pub version_from: String,
    pub local_ver: String,
    pub latest: String,
    pub url: String,
    /// 番号でなく作品名で見つけたもの（要確認）
    pub by_title: bool,
    /// フォルダ名の版を AS の最新にした（直した）
    pub fixed: bool,
    /// 名前を戻すための記録（なければ空）
    pub undo_log: String,
    /// フォルダ名に入れる版の案（AS の最新から）
    pub suggested: String,
    /// 版の番号では比べられず、日付で比べたもの
    pub by_date: Option<ByDate>,
}

impl Row {
    pub fn from_view(v: &UpdateRowView) -> Row {
        Row {
            code: v.code.clone(),
            label: label_of(v),
            title: v.title.clone(),
            name: v.name.clone(),
            path: v.path.clone(),
            is_archive: v.is_archive,
            folder_ver: v.folder_ver.clone(),
            inside_ver: v.inside_ver.clone(),
            version_from: v.version_from.clone(),
            local_ver: v.local_ver.clone(),
            latest: v.latest.clone(),
            url: v.url.clone(),
            by_title: v.by_title,
            fixed: v.fixed,
            undo_log: v.undo_log.clone(),
            suggested: v.suggested.clone(),
            by_date: v.by_date.clone(),
        }
    }

    /// 済んだもの（直した・同じ版だと確かめた）
    pub fn done(&self) -> bool {
        self.fixed || self.by_date.as_ref().is_some_and(|d| d.same)
    }

    /// 日付から見て、新しい版かもしれないもの
    pub fn maybe(&self) -> bool {
        !self.done() && self.by_date.as_ref().is_some_and(|d| !d.near)
    }

    /// 日付の差が小さく、同じ版らしいもの（ふだんは並べない）
    pub fn near(&self) -> bool {
        !self.done() && self.by_date.as_ref().is_some_and(|d| d.near)
    }

    /// 並べるときの組
    pub fn group(&self) -> Group {
        match () {
            _ if self.done() => Group::Done,
            _ if self.near() => Group::Near,
            _ if self.by_date.as_ref().is_some_and(|d| d.dlsite) => Group::Dlsite,
            _ if self.maybe() => Group::Maybe,
            _ => Group::New,
        }
    }
}

/// 一覧に出す名前：手元のフォルダ名から、番号と版を外したもの。AS のスレッド名は、投稿者や日付などが付いていて長いので、
/// 番号だけのフォルダのときに使う
fn label_of(v: &UpdateRowView) -> String {
    let name = without_ext(&v.name, v.is_archive);
    [shown_title(&name), v.title.clone()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or(name)
}

/// 一覧の組。この順に並べる
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// 新しい版がある（版で比べたもの）
    New,
    /// AS の日付から見て、新しい版かもしれない
    Maybe,
    /// DLsite に新しい版が出ている（AS にあるかはわからない）
    Dlsite,
    /// 日付から見て、同じ版らしい
    Near,
    /// 済んだもの
    Done,
}

/// 組の見出しと補足。before は前の行の組（一覧の頭なら None）、count は並べているその組の数。
/// 日付で比べたものがないうちは、見出しを出さない
pub fn heading(before: Option<Group>, group: Group, count: usize) -> Option<(String, &'static str)> {
    let (title, note) = match group {
        _ if before == Some(group) => return None,
        Group::New => return None,
        Group::Maybe => ("新しい版かもしれないもの", "手元のファイルの日付と、AS の日付で比べました"),
        Group::Dlsite => (
            "DLsite に、もっと新しい版が出ているもの",
            "AS にもあるかは、スレッドで確かめてください",
        ),
        Group::Near => ("同じ版らしいもの", "日付の差が小さい"),
        Group::Done if matches!(before, None | Some(Group::New | Group::Done)) => return None,
        Group::Done => ("済んだもの", ""),
    };
    Some((format!("{title} {count}"), note))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    pub received_at: Option<NaiveDateTime>,
    pub owned_count: i64,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
    pub has_results: bool,
    pub rows: Vec<Row>,
    /// AS で調べている途中（結果が届くのを待つ）
    pub checking: bool,
    pub done: bool,
    pub done_at: Option<NaiveDateTime>,
}

impl Data {
    pub fn from_view(v: &UpdatesView) -> Data {
        Data {
            received_at: date_of(&v.received_at),
            owned_count: v.owned_count as i64,
            missing_dirs: v.missing_dirs.clone(),
            unreadable_dirs: v.unreadable_dirs.clone(),
            has_results: v.has_results,
            rows: v.rows.iter().map(Row::from_view).collect(),
            checking: v.checking,
            done: v.done,
            done_at: date_of(&v.done_at),
        }
    }

    /// まだ直していない（新しい版がある）作品の数。日付から見たものは数えない
    pub fn todo(&self) -> usize {
        self.rows.iter().filter(|r| !r.fixed && r.by_date.is_none()).count()
    }

    /// 日付から見て、新しい版かもしれない作品の数
    pub fn maybe(&self) -> usize {
        self.rows.iter().filter(|r| r.maybe()).count()
    }

    /// 日付の差が小さく、同じ版らしいので並べていない作品の数
    pub fn near(&self) -> usize {
        self.rows.iter().filter(|r| r.near()).count()
    }
}

/// 画面に何を出すか（web の updatesView）
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    /// AS の結果がまだない
    Start,
    /// 結果はあるが、持っている作品をまだ集めていない（TSV を先に読み込んだなど）
    NeedOwned,
    /// 新しい版がある作品はない
    Nothing,
    List,
}

pub fn view(d: &Data) -> View {
    if !d.has_results {
        View::Start
    } else if d.owned_count == 0 {
        View::NeedOwned
    } else if d.rows.is_empty() {
        View::Nothing
    } else {
        View::List
    }
}

/// 調べ終わったときの、見つかった数の文
pub fn found_text(d: &Data) -> String {
    let mut s = format!("新しい版がある作品は {} です。", d.todo());
    if d.maybe() > 0 {
        s.push_str(&format!("ほかに、日付から見て新しい版かもしれない作品が {} あります。", d.maybe()));
    }
    s
}

/// 同じ版らしい作品の知らせ（なければ空）。shown はその作品も並べているか
pub fn near_text(d: &Data, shown: bool) -> String {
    match d.near() {
        0 => String::new(),
        n if shown => format!("同じ版らしい {n} 作品（日付の差が {SAME_WITHIN_DAYS} 日まで）も並べています。"),
        n => format!("日付の差が {SAME_WITHIN_DAYS} 日までの {n} 作品は、同じ版らしいので並べていません。"),
    }
}

/// 日付で比べた行を開いたときの文：「手元のファイルの日付 2023-10-01　・　AS の最新 2023-11-13（43 日あと）」
/// 「手元のファイルの日付 2023-10-01　・　DLsite の更新 2024-02-03（v1.05、125 日あと）　・　AS のスレッド 2024-02-10」
pub fn date_line(d: &ByDate) -> String {
    let mut parts = Vec::new();
    if !d.local.is_empty() {
        parts.push(format!("手元のファイルの日付 {}", d.local));
    }
    let after = if d.local.is_empty() {
        String::new()
    } else {
        format!("{} 日あと", d.days)
    };
    let more: Vec<String> = [ver_text(&d.dlsite_ver), after].into_iter().filter(|s| !s.is_empty()).collect();
    let more = if more.is_empty() {
        String::new()
    } else {
        format!("（{}）", more.join("、"))
    };
    parts.push(format!(
        "{} {}{more}",
        if d.dlsite { "DLsite の更新" } else { "AS の最新" },
        d.latest
    ));
    if d.dlsite && !d.posted.is_empty() {
        parts.push(format!("AS のスレッド {}", d.posted));
    }
    parts.join("　・　")
}

/// 日付で比べた行を開いたときの、見分け方と、次にすること（日付で比べたことは、組の見出しに書いてある）
pub fn date_help(d: &ByDate) -> String {
    if d.same {
        let place = if d.dlsite { "DLsite" } else { "AS" };
        return format!("同じ版だと確かめました。{place} にもっと新しい日付のものが出たら、また並びます。");
    }
    let thread = match () {
        _ if !d.dlsite || d.posted.is_empty() => "",
        _ if d.posted_after() => "スレッドは DLsite の更新のあとに投稿されているので、新しい版が入っていそうです。",
        _ => "スレッドは DLsite の更新より前に投稿されているので、差し替えられていなければ、入っているのは前の版です。",
    };
    format!(
        "{thread}手元の日付は、作品の中のいちばん新しいファイルのものです。同じ版なら「同じ版だった」を押してください（もっと新しい版が出るまで、一覧の終わりへ移します）。"
    )
}

/// 日付で比べた行の「手元 → 最新」。DLsite の版とフォルダ名の版がどちらもわかれば、版で出す
pub fn date_arrow(r: &Row, d: &ByDate) -> String {
    if !d.dlsite_ver.is_empty() && !r.folder_ver.is_empty() {
        return version_arrow(&r.folder_ver, &d.dlsite_ver);
    }
    version_arrow(&d.local, &d.latest)
}

/// 持っている作品を AS Patch Finder に渡したときの知らせ
pub fn handed_text(v: &AsHandoff) -> String {
    let inside = if v.version_inside > 0 {
        format!("。うち {} 作品は、作品の中から読んだ版", v.version_inside)
    } else {
        String::new()
    };
    format!(
        "持っている {} 作品（版がわかるもの {} 作品{inside}）を AS Patch Finder に渡しました。",
        v.owned_count, v.with_version
    )
}

/// 開いた行の版の文：「フォルダ名 v1.02　・　AS の最新 v1.10」「フォルダ名 なし（説明書では v1.02）　・　…」
pub fn version_line(r: &Row) -> String {
    let folder = match (ver_text(&r.folder_ver), ver_text(&r.inside_ver)) {
        (f, _) if !f.is_empty() => f,
        (_, i) if !i.is_empty() => format!("なし（{}では {i}）", r.version_from),
        _ => "なし".into(),
    };
    let latest = if r.latest.is_empty() { "不明" } else { r.latest.as_str() };
    format!("フォルダ名 {folder}　・　AS の最新 {latest}")
}

/// 「手元 → AS の最新」。分からないほうは「不明」
pub fn version_arrow(local: &str, latest: &str) -> String {
    let t = |v: &str| {
        let s = ver_text(v);
        if s.is_empty() { "不明".to_string() } else { s }
    };
    format!("{} → {}", t(local), t(latest))
}

/// 作品名・RJ 番号・フォルダ名に、絞り込みの言葉を含む行（rows の番号）。
/// 新しい版があるもの → 日付から見てあるかもしれないもの → 同じ版らしいもの（near のときだけ）→ 済んだもの の順（それぞれの中の順は保つ）
pub fn shown_rows(rows: &[Row], filter: &str, near: bool) -> Vec<usize> {
    let q = fold(filter.trim());
    let hit = |r: &Row| q.is_empty() || [&r.title, &r.code, &r.name].iter().any(|v| fold(v).contains(&q));
    let mut out: Vec<usize> = (0..rows.len()).filter(|&i| hit(&rows[i]) && (near || !rows[i].near())).collect();
    out.sort_by_key(|&i| rows[i].group());
    out
}

/// 飛ばしたゲームフォルダの知らせ（見つからない・開けない）。どちらもなければ空。
/// missing_tail は「見つからない」の文のあとに足す言葉（照らし合わせでは「持っていない」になったことを書く）
pub fn skipped_dirs_text(missing: &[String], unreadable: &[String], missing_tail: &str) -> String {
    const MAX: usize = 10;
    let mut lines = Vec::new();
    if !missing.is_empty() {
        lines.push(format!(
            "見つからないゲームフォルダ {} か所を飛ばしました。ドライブがつながっているか確かめてください{missing_tail}。",
            missing.len()
        ));
        lines.extend(missing.iter().cloned());
    }
    if !unreadable.is_empty() {
        lines.push(format!(
            "開けないフォルダ {} か所を飛ばしました（権限がない・パスが長すぎる など）。この中の作品は判定できていません。",
            unreadable.len()
        ));
        lines.extend(unreadable.iter().take(MAX).cloned());
        if unreadable.len() > MAX {
            lines.push(format!("ほか {} か所", unreadable.len() - MAX));
        }
    }
    lines.join("\n")
}

/// 古い版の扱い
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Old {
    /// ごみ箱へ送る（セーブは退避してから、新しい版へ写す）
    Recycle,
    /// 残す（新しい版へセーブを写すだけ）
    Keep,
}

/// 新しい版の取り込み：下見（ludifolio_app::import::preview_new_version の答え）と選んだ扱いから、何が起きるかの行
pub fn import_plan_lines(p: &NewVersionPreview, old: Old, archive_recycle: bool) -> Vec<String> {
    let (source, new_name, old_name) = (&p.source_name, &p.new_name, &p.old_name);
    let is_archive = p.source_is_archive;
    let mut lines = vec![if is_archive {
        format!("{source} を古い版の横に展開して、名前を「{new_name}」にします。")
    } else {
        format!("{source} を古い版の横へ移して、名前を「{new_name}」にします。")
    }];
    match &p.old_saves {
        None => lines.push("古い版にセーブはありません。".into()),
        Some(sv) if sv.too_big => lines.push(format!(
            "古い版のセーブらしいものが多すぎるので、写しません{}",
            if old == Old::Recycle {
                "（古い版も消しません）。"
            } else {
                "。"
            }
        )),
        Some(sv) => {
            let n = sv.count;
            lines.push(match old {
                Old::Recycle => format!("古い版のセーブ {n} 件を save-backups へ退避し、新しい版にセーブがなければ写します。"),
                Old::Keep => format!("古い版のセーブ {n} 件を、新しい版にセーブがなければ写します。"),
            });
        }
    }
    lines.push(match old {
        Old::Keep => format!("古い版「{old_name}」は残します。"),
        Old::Recycle if p.old_can_recycle => format!("古い版「{old_name}」はごみ箱へ送ります（ごみ箱から戻せます）。"),
        Old::Recycle => format!("古い版「{old_name}」はごみ箱が使えない場所にあるので、消すと元に戻せません。"),
    });
    if archive_recycle && is_archive {
        lines.push(if p.source_can_recycle && p.source_files > 1 {
            format!(
                "うまくいったら、{source} から続く {} 個のファイルを、全部ごみ箱へ送ります。",
                p.source_files
            )
        } else if p.source_can_recycle {
            format!("うまくいったら、{source} をごみ箱へ送ります。")
        } else {
            format!("{source} はごみ箱が使えない場所なので、残します。")
        });
    }
    lines
}

/// 退避先の、終わりの 2 段（save-backups\作品）
fn tail2(dir: &str) -> String {
    let parts: Vec<&str> = dir.split(['\\', '/']).collect();
    parts[parts.len().saturating_sub(2)..].join("\\")
}

/// 新しい版の取り込み：終わったあとの知らせの行
pub fn import_result_lines(r: &Imported) -> Vec<String> {
    let old_text = if r.old_removed {
        if r.old_recycled {
            "古い版はごみ箱へ送りました。"
        } else {
            "古い版は消しました。"
        }
    } else if r.old_mode == "keep" {
        "古い版は残してあります（いらなくなったら「重なった作品」で片付けられます）。"
    } else {
        ""
    };
    let mut lines = vec![format!("「{}」を取り込みました。{old_text}", r.new_name)];
    let copied = r.saves_copied;
    if r.saves_backed_up > 0 {
        let mut line = format!("セーブ：古い版から退避しました（{}）。", tail2(&r.save_backup_dir));
        if copied > 0 {
            line.push_str(&format!("{copied} 個のファイルを新しい版へ写しました。"));
        }
        lines.push(line);
    } else if copied > 0 {
        lines.push(format!("セーブ：{copied} 個のファイルを新しい版へ写しました。"));
    }
    if r.archive_removed {
        lines.push("落としたアーカイブはごみ箱へ送りました。".into());
    }
    lines.extend(r.notes.iter().map(|n| format!("・{n}")));
    lines
}

/// 済んだことの文に、気をつけることを足す。（文, 気をつけることがないか）
pub fn with_notes(mut text: String, notes: &[String]) -> (String, bool) {
    for n in notes {
        text.push_str(&format!("\n・{n}"));
    }
    (text, notes.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(code: &str, title: &str, fixed: bool) -> Row {
        Row {
            code: code.into(),
            title: title.into(),
            name: format!("{title} [{code}]"),
            fixed,
            ..Default::default()
        }
    }

    /// GET /api/updates の中身（型）から、画面で使う形にする
    #[test]
    fn data_and_view() {
        let row = UpdateRowView {
            code: "RJ01000001".into(),
            title: "架空の作品".into(),
            name: "架空の作品 v1.02".into(),
            path: "D:\\G\\架空の作品 v1.02".into(),
            is_archive: false,
            local_ver: "1.02".into(),
            folder_ver: "1.02".into(),
            inside_ver: String::new(),
            version_from: String::new(),
            latest: "1.10".into(),
            url: "https://example.com/".into(),
            by_title: true,
            fixed: false,
            undo_log: String::new(),
            suggested: "v1.10".into(),
            by_date: None,
        };
        let v = UpdatesView {
            received_at: Some("2026-11-20T08:00:00".into()),
            owned_at: None,
            owned_count: 2,
            missing_dirs: vec!["X:\\Games".into()],
            unreadable_dirs: vec![],
            has_results: true,
            rows: vec![
                row.clone(),
                UpdateRowView {
                    code: "RJ01000002".into(),
                    title: String::new(),
                    name: "フォルダ名".into(),
                    fixed: true,
                    ..row
                },
            ],
            checking: true,
            done: false,
            done_at: None,
            check_started_at: Some("2026-11-20T07:59:00".into()),
        };
        let d = Data::from_view(&v);
        assert!(d.received_at.is_some() && d.checking && !d.done && d.done_at.is_none());
        assert_eq!(d.missing_dirs, vec!["X:\\Games".to_string()]);
        assert_eq!((d.rows.len(), d.todo()), (2, 1));
        assert_eq!(d.rows[0].label, "架空の作品");
        assert_eq!(d.rows[0].suggested, "v1.10");
        assert!(d.rows[0].by_title);
        assert_eq!(d.rows[1].label, "フォルダ名");
        assert_eq!(view(&d), View::List);
        assert_eq!(view(&Data::default()), View::Start);
        let mut d2 = Data {
            has_results: true,
            ..Default::default()
        };
        assert_eq!(view(&d2), View::NeedOwned);
        d2.owned_count = 3;
        assert_eq!(view(&d2), View::Nothing);
    }

    /// 一覧の名前は手元のもの。番号だけのフォルダなら、AS のスレッド名
    #[test]
    fn row_labels() {
        let label = |name: &str, is_archive, title: &str| {
            label_of(&UpdateRowView {
                name: name.into(),
                is_archive,
                title: title.into(),
                ..Default::default()
            })
        };
        assert_eq!(label("架空の冒険 v1.02 [RJ01000001]", false, "[スレッド] 冒険"), "架空の冒険");
        assert_eq!(label("架空の冒険 v1.02 [RJ01000001].zip", true, ""), "架空の冒険");
        assert_eq!(label("RJ01000001", false, "[スレッド] 冒険"), "[スレッド] 冒険");
        assert_eq!(label("RJ01000001", false, ""), "RJ01000001");
    }

    #[test]
    fn version_texts() {
        assert_eq!(version_arrow("1.02", "1.10"), "v1.02 → v1.10");
        assert_eq!(version_arrow("", "2026-11-20"), "不明 → 2026-11-20");
        let mut r = Row {
            inside_ver: "1.02".into(),
            version_from: "説明書".into(),
            latest: "v1.10".into(),
            ..Row::default()
        };
        assert_eq!(version_line(&r), "フォルダ名 なし（説明書では v1.02）　・　AS の最新 v1.10");
        r.folder_ver = "1.03".into();
        assert_eq!(version_line(&r), "フォルダ名 v1.03　・　AS の最新 v1.10");
        assert_eq!(version_line(&Row::default()), "フォルダ名 なし　・　AS の最新 不明");
        let mut h = AsHandoff {
            owned_count: 5,
            with_version: 3,
            ..AsHandoff::default()
        };
        assert_eq!(
            handed_text(&h),
            "持っている 5 作品（版がわかるもの 3 作品）を AS Patch Finder に渡しました。"
        );
        h.version_inside = 2;
        assert!(handed_text(&h).contains("3 作品。うち 2 作品は、作品の中から読んだ版）"));
    }

    #[test]
    fn filter_and_fixed_last() {
        let rows = vec![
            row("RJ01000001", "Ａｌｐｈａの作品", true),
            row("RJ01000002", "べつの作品", false),
            row("RJ01000003", "alpha 2", false),
        ];
        assert_eq!(shown_rows(&rows, "", false), vec![1, 2, 0]);
        assert_eq!(shown_rows(&rows, " ALPHA ", false), vec![2, 0]);
        assert_eq!(shown_rows(&rows, "rj01000002", false), vec![1]);
        assert!(shown_rows(&rows, "ない言葉", false).is_empty());
    }

    /// 日付から見たものは、版で比べたものと分けて数え、後ろに並べる
    #[test]
    fn rows_by_date() {
        let dated = |code: &str, days, same| Row {
            by_date: Some(ByDate {
                local: "2023-10-01".into(),
                latest: "2023-11-13".into(),
                days,
                near: days <= SAME_WITHIN_DAYS,
                same,
                ..ByDate::default()
            }),
            ..row(code, "架空", false)
        };
        let mut d = Data {
            rows: vec![
                dated("RJ01000001", 43, true),
                dated("RJ01000002", 3, false),
                dated("RJ01000003", 43, false),
                row("RJ01000004", "架空", false),
            ],
            ..Data::default()
        };
        assert_eq!((d.todo(), d.maybe(), d.near()), (1, 1, 1));
        assert_eq!(shown_rows(&d.rows, "", false), vec![3, 2, 0]);
        assert_eq!(shown_rows(&d.rows, "", true), vec![3, 2, 1, 0]);
        assert_eq!(
            found_text(&d),
            "新しい版がある作品は 1 です。ほかに、日付から見て新しい版かもしれない作品が 1 あります。"
        );
        assert_eq!(
            near_text(&d, false),
            "日付の差が 7 日までの 1 作品は、同じ版らしいので並べていません。"
        );
        assert!(near_text(&d, true).contains("1 作品（日付の差が 7 日まで）も並べています"));
        // 組が変わるところに見出しを出す
        let heads = |near: bool| -> Vec<Option<String>> {
            let mut before = None;
            let shown = shown_rows(&d.rows, "", near);
            shown
                .iter()
                .map(|&i| {
                    let g = d.rows[i].group();
                    heading(before.replace(g), g, 1).map(|h| h.0)
                })
                .collect()
        };
        assert_eq!(
            heads(true),
            [
                None,
                Some("新しい版かもしれないもの 1".into()),
                Some("同じ版らしいもの 1".into()),
                Some("済んだもの 1".into())
            ]
        );
        assert_eq!(heading(Some(Group::New), Group::Done, 1), None);
        assert_eq!(heading(Some(Group::Maybe), Group::Maybe, 2), None);
        assert_eq!(
            date_line(d.rows[2].by_date.as_ref().unwrap()),
            "手元のファイルの日付 2023-10-01　・　AS の最新 2023-11-13（43 日あと）"
        );
        d.rows.drain(..3);
        // DLsite の更新と比べたもの
        let mut r = dated("RJ01000005", 125, false);
        let by = r.by_date.as_mut().unwrap();
        (by.dlsite, by.latest, by.dlsite_ver) = (true, "2024-02-03".into(), "1.05".into());
        by.posted = "2024-02-10".into();
        let by = by.clone();
        assert_eq!(r.group(), Group::Dlsite);
        assert!(
            heading(Some(Group::New), Group::Dlsite, 1)
                .unwrap()
                .0
                .starts_with("DLsite に、もっと新しい版が出ているもの 1")
        );
        assert_eq!(
            date_line(&by),
            "手元のファイルの日付 2023-10-01　・　DLsite の更新 2024-02-03（v1.05、125 日あと）　・　AS のスレッド 2024-02-10"
        );
        assert!(date_help(&by).contains("新しい版が入っていそう"));
        assert_eq!(date_arrow(&r, &by), "2023-10-01 → 2024-02-03");
        r.folder_ver = "1.02".into();
        assert_eq!(date_arrow(&r, &by), "v1.02 → v1.05");
        let old = ByDate {
            local: String::new(),
            posted: "2024-01-01".into(),
            days: 0,
            ..by
        };
        assert_eq!(date_line(&old), "DLsite の更新 2024-02-03（v1.05）　・　AS のスレッド 2024-01-01");
        assert!(date_help(&old).contains("更新より前に投稿"));
        assert_eq!(found_text(&d), "新しい版がある作品は 1 です。");
        assert_eq!(near_text(&d, false), "");
    }

    #[test]
    fn notes_are_added() {
        assert_eq!(with_notes("済み".into(), &[]), ("済み".into(), true));
        assert_eq!(with_notes("済み".into(), &["a".into()]), ("済み\n・a".into(), false));
    }

    #[test]
    fn skipped_dirs() {
        assert_eq!(skipped_dirs_text(&[], &[], ""), "");
        let bad: Vec<String> = (0..12).map(|i| format!("X:\\d{i}")).collect();
        let t = skipped_dirs_text(&["Y:\\games".into()], &bad, "（足す言葉）");
        assert!(t.starts_with("見つからないゲームフォルダ 1 か所"));
        assert!(t.contains("確かめてください（足す言葉）。"));
        assert!(t.contains("開けないフォルダ 12 か所") && t.ends_with("ほか 2 か所"));
        assert!(!t.contains("X:\\d10"));
    }

    #[test]
    fn import_plan() {
        use ludifolio_app::import::OldSaves;
        let saves = |count, too_big| {
            Some(OldSaves {
                count,
                latest: String::new(),
                too_big,
            })
        };
        let base = NewVersionPreview {
            old_name: "古".into(),
            old_is_archive: false,
            new_name: String::new(),
            source_name: "dir".into(),
            source_is_archive: false,
            old_can_recycle: false,
            source_can_recycle: false,
            source_files: 0,
            old_saves: None,
        };
        let p = NewVersionPreview {
            source_name: "new.zip".into(),
            source_is_archive: true,
            new_name: "作品 v1.10".into(),
            old_name: "作品 v1.02".into(),
            old_saves: saves(3, false),
            old_can_recycle: true,
            ..base.clone()
        };
        let l = import_plan_lines(&p, Old::Recycle, true);
        assert_eq!(l[0], "new.zip を古い版の横に展開して、名前を「作品 v1.10」にします。");
        assert!(l[1].contains("3 件を save-backups へ退避"));
        assert!(l[2].contains("ごみ箱へ送ります（ごみ箱から戻せます）"));
        assert_eq!(l[3], "new.zip はごみ箱が使えない場所なので、残します。");
        // 分割した rar は、全部送ることを知らせる
        let last = |files| {
            let p = NewVersionPreview {
                source_can_recycle: true,
                source_files: files,
                ..p.clone()
            };
            import_plan_lines(&p, Old::Recycle, true).pop().unwrap()
        };
        assert_eq!(last(1), "うまくいったら、new.zip をごみ箱へ送ります。");
        assert_eq!(last(3), "うまくいったら、new.zip から続く 3 個のファイルを、全部ごみ箱へ送ります。");
        let l = import_plan_lines(
            &NewVersionPreview {
                old_saves: saves(0, true),
                ..base.clone()
            },
            Old::Keep,
            true,
        );
        assert_eq!(l.len(), 3);
        assert!(l[0].contains("横へ移して"));
        assert_eq!(l[1], "古い版のセーブらしいものが多すぎるので、写しません。");
        assert_eq!(l[2], "古い版「古」は残します。");
        let l = import_plan_lines(&base, Old::Recycle, false);
        assert_eq!(l[1], "古い版にセーブはありません。");
        assert!(l[2].contains("消すと元に戻せません"));
    }

    #[test]
    fn import_result() {
        let r = Imported {
            new_name: "作品 v1.10".into(),
            old_removed: true,
            old_recycled: true,
            saves_backed_up: 1,
            save_backup_dir: "D:\\data\\save-backups\\作品_20261120".into(),
            saves_copied: 2,
            archive_removed: true,
            notes: vec!["メモ".into()],
            ..Default::default()
        };
        assert_eq!(
            import_result_lines(&r),
            vec![
                "「作品 v1.10」を取り込みました。古い版はごみ箱へ送りました。",
                "セーブ：古い版から退避しました（save-backups\\作品_20261120）。2 個のファイルを新しい版へ写しました。",
                "落としたアーカイブはごみ箱へ送りました。",
                "・メモ",
            ]
        );
        let r = Imported {
            new_name: "n".into(),
            old_mode: "keep".into(),
            saves_copied: 1,
            ..Default::default()
        };
        assert_eq!(
            import_result_lines(&r),
            vec![
                "「n」を取り込みました。古い版は残してあります（いらなくなったら「重なった作品」で片付けられます）。",
                "セーブ：1 個のファイルを新しい版へ写しました。",
            ]
        );
    }
}
