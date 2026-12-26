// ライブラリの画面の、絞り込み・並べ替え・表示の形を作る関数（画面に頼らない。テストする）。

use chrono::{Duration, NaiveDateTime};
use ludifolio_app::library::{CoversTaken, ItemView, LibraryView};
use ludifolio_app::tools::{RemovePreview, WorksRemoved};
use ludifolio_app::updates::shown_title;
use std::cmp::Ordering;
use std::path::PathBuf;
use unicode_normalization::UnicodeNormalization;

/// サーバーの日時の形（crates/core の library.rs の DATE_FORMAT）
const DATE_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

/// ライブラリの一覧（ludifolio_app::library::LibraryView を画面で使う形にしたもの）
#[derive(Debug, PartialEq)]
pub struct Data {
    pub scanned_at: Option<NaiveDateTime>,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
    pub as_received: bool,
    /// 印（値, 名前）
    pub marks: Vec<(String, String)>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Saves {
    pub count: i64,
    pub latest: Option<NaiveDateTime>,
}

/// Playnite の記録
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Played {
    /// 自分で付けたプレイ状況の名前（なければ空）
    pub status: String,
    pub last: Option<NaiveDateTime>,
    /// 遊んだ時間（秒）
    pub seconds: i64,
}

impl Played {
    /// まだ遊んでいない
    pub fn never(&self) -> bool {
        self.last.is_none() && self.seconds <= 0
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsInfo {
    pub found: bool,
    pub kind: String,
    pub cmp: String,
    pub latest: String,
    pub patch: bool,
    pub url: String,
    /// 番号でなく作品名で見つけたもの（要確認）
    pub by_title: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    pub key: String,
    pub path: String,
    pub name: String,
    pub title: String,
    pub code: String,
    pub version: String,
    /// 版を作品の中から読んだときの、読んだ所（フォルダ名からなら空）
    pub version_from: String,
    pub is_archive: bool,
    pub exists: bool,
    /// 大きさ（分からなければ -1）
    pub size: i64,
    pub modified: Option<NaiveDateTime>,
    /// ゲームのフォルダの中と外（AppData）を合わせたもの
    pub saves: Option<Saves>,
    /// ゲームのフォルダの外にセーブがある
    pub outside: bool,
    pub as_info: Option<AsInfo>,
    /// 表紙の URL（/covers/…）
    pub cover: Option<String>,
    /// 表紙の画像のファイル（読み込んだときに、表紙の置き場の中で確かめたもの）
    pub cover_file: Option<PathBuf>,
    pub mark: String,
    pub memo: String,
    pub playing: bool,
    /// Playnite の記録（プラグインを入れていなければ None）
    pub playnite: Option<Played>,
    /// Playnite で最後に遊んでから、LONG_AGO_DAYS 日以上たっている
    pub long_ago: bool,
}

/// 「半年以上遊んでいない」とみなす日数
const LONG_AGO_DAYS: i64 = 180;

/// サーバーの日時の文字を日時にする（形がちがえば None）
pub fn date(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, DATE_FORMAT).ok()
}

/// サーバーの日時の文字（なければ None）を日時にする
pub fn date_of(s: &Option<String>) -> Option<NaiveDateTime> {
    s.as_deref().and_then(date)
}

impl Item {
    pub fn from_view(v: &ItemView, now: NaiveDateTime) -> Item {
        let playnite = v.playnite.as_ref().map(|p| Played {
            status: p.status.clone(),
            last: date_of(&p.last),
            seconds: p.seconds,
        });
        Item {
            long_ago: playnite
                .as_ref()
                .and_then(|p| p.last)
                .is_some_and(|d| now - d >= Duration::days(LONG_AGO_DAYS)),
            playnite,
            key: v.key.clone(),
            path: v.path.clone(),
            name: v.name.clone(),
            title: title_of(v),
            code: v.code.clone(),
            version: v.version.clone(),
            version_from: v.version_from.clone(),
            is_archive: v.is_archive,
            exists: v.exists,
            size: v.size,
            modified: date_of(&v.modified),
            saves: [&v.saves, &v.outside_saves]
                .into_iter()
                .flatten()
                .map(|s| Saves {
                    count: s.count,
                    latest: date_of(&s.latest),
                })
                .reduce(|a, b| Saves {
                    count: a.count + b.count,
                    latest: a.latest.max(b.latest),
                }),
            outside: v.outside_saves.is_some(),
            as_info: v.as_info.as_ref().map(|a| AsInfo {
                found: a.found,
                kind: a.kind.clone(),
                cmp: a.cmp.clone(),
                latest: a.latest.clone(),
                patch: a.patch,
                url: a.url.clone(),
                by_title: a.by_title,
            }),
            cover: v.cover.clone().filter(|s| s.starts_with("/covers/")),
            cover_file: None,
            mark: v.mark.clone(),
            memo: v.memo.clone(),
            playing: v.playing,
        }
    }

    /// 表紙の URL の、? より前（ファイルを探す道順）
    pub fn cover_path(&self) -> Option<&str> {
        self.cover.as_deref().map(|c| c.split('?').next().unwrap_or(c))
    }
}

impl Data {
    pub fn from_view(v: &LibraryView, now: NaiveDateTime) -> Data {
        Data {
            scanned_at: date_of(&v.scanned_at),
            missing_dirs: v.missing_dirs.clone(),
            unreadable_dirs: v.unreadable_dirs.clone(),
            as_received: v.as_received_at.is_some(),
            marks: v.marks.iter().map(|m| (m.value.clone(), m.label.clone())).collect(),
            items: v.items.iter().map(|i| Item::from_view(i, now)).collect(),
        }
    }
}

// ---------- 文字の形 ----------

/// 全角半角・大文字小文字をそろえる（web の fold と同じ）
pub fn fold(s: &str) -> String {
    s.nfkc().collect::<String>().to_lowercase()
}

/// アーカイブなら拡張子を外した名前（フォルダ名の「v1.2」などは外さない）
pub fn without_ext(name: &str, is_archive: bool) -> String {
    match std::path::Path::new(name).file_stem() {
        Some(s) if is_archive => s.to_string_lossy().into_owned(),
        _ => name.to_string(),
    }
}

/// 版の書き方：数字だけの版（1.02）に v を付ける。日付（2026-11-20）と v・Ver 付きはそのまま
pub fn ver_text(v: &str) -> String {
    let s = v.trim();
    if s.is_empty() {
        return String::new();
    }
    let b = s.as_bytes();
    let is_date = b.len() == 10
        && b.iter()
            .enumerate()
            .all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() });
    if is_date || !b[0].is_ascii_digit() {
        s.to_string()
    } else {
        format!("v{s}")
    }
}

/// 「今日 9:05」「昨日 21:10」「11/20 8:00」「2025/11/20 8:00」
pub fn when_text(d: Option<NaiveDateTime>, now: NaiveDateTime) -> String {
    let Some(d) = d else { return String::new() };
    let time = d.format("%-H:%M").to_string();
    if d.date() == now.date() {
        return format!("今日 {time}");
    }
    if d.date() == (now - Duration::days(1)).date() {
        return format!("昨日 {time}");
    }
    let md = d.format("%-m/%-d").to_string();
    if d.format("%Y").to_string() == now.format("%Y").to_string() {
        format!("{md} {time}")
    } else {
        format!("{}/{md} {time}", d.format("%Y"))
    }
}

/// 大きさを「1.2 GB」「850 MB」「12 KB」の形に（分からなければ ?）
pub fn size_text(n: i64) -> String {
    if n < 0 {
        return "?".into();
    }
    let v = n as f64;
    let (kb, mb, gb) = (1024.0, 1024.0 * 1024.0, 1024.0 * 1024.0 * 1024.0);
    if v >= gb {
        format!("{:.1} GB", v / gb)
    } else if v >= mb {
        format!("{} MB", (v / mb).round())
    } else {
        format!("{} KB", (v / kb).ceil())
    }
}

/// セーブ：「3 件・11/30」（今年でなければ「2025/2/1」）
pub fn save_text(s: &Saves, now: NaiveDateTime) -> String {
    match s.latest {
        None => format!("{} 件", s.count),
        Some(d) if d.format("%Y").to_string() == now.format("%Y").to_string() => {
            format!("{} 件・{}", s.count, d.format("%-m/%-d"))
        }
        Some(d) => format!("{} 件・{}", s.count, d.format("%Y/%-m/%-d")),
    }
}

/// Playnite の記録：「遊んだ日 11/30・12 時間」（今年でなければ「2025/2/1」）「まだ遊んでいない」
pub fn played_text(p: &Played, now: NaiveDateTime) -> String {
    if p.never() {
        return "まだ遊んでいない".into();
    }
    let day = p.last.map(|d| {
        let same_year = d.format("%Y").to_string() == now.format("%Y").to_string();
        format!("遊んだ日 {}", d.format(if same_year { "%-m/%-d" } else { "%Y/%-m/%-d" }))
    });
    let time = match p.seconds {
        s if s >= 3600 => Some(format!("{} 時間", s / 3600)),
        s if s >= 60 => Some(format!("{} 分", s / 60)),
        _ => None,
    };
    day.into_iter().chain(time).collect::<Vec<_>>().join("・")
}

/// 「5 作品」「5 作品中 2 作品」
pub fn count_text(shown: usize, all: usize) -> String {
    if shown == all {
        format!("{all} 作品")
    } else {
        format!("{all} 作品中 {shown} 作品")
    }
}

/// 番号・版（作品の中から読んだものは、どこからかも）・アーカイブのままか・フォルダ名。
/// フォルダ名は、作品名が入っていないときだけ（同じ名前を 2 回出さない）
pub fn sub_line(it: &Item) -> String {
    let ver = ver_text(&it.version);
    let parts = [
        it.code.clone(),
        if it.version_from.is_empty() {
            ver
        } else {
            format!("{ver}（{}から）", it.version_from)
        },
        if it.is_archive { "アーカイブ".into() } else { String::new() },
        if fold(&it.name).contains(&fold(&it.title)) {
            String::new()
        } else {
            it.name.clone()
        },
    ];
    parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ・ ")
}

/// 画面に出す作品名。お店の作品名がまだないものはフォルダ名で来るので、番号と版を外す（下の行に別に出すため）
fn title_of(v: &ItemView) -> String {
    if v.title != v.name {
        return v.title.clone();
    }
    let title = shown_title(&without_ext(&v.name, v.is_archive));
    if title.is_empty() { v.name.clone() } else { title }
}

/// 表紙のない作品の頭文字。[RJ…]・【体験版】・(同人) のような前置きを飛ばし、全角半角をそろえて大文字に
pub fn cover_initial(title: &str) -> String {
    let s: String = title.nfkc().collect();
    let mut rest = s.as_str();
    loop {
        let t = rest.trim_start();
        let close = match t.chars().next() {
            Some('[') => ']',
            Some('【') => '】',
            Some('(') => ')',
            _ => break,
        };
        let Some(end) = t.find(close) else { break };
        rest = &t[end + close.len_utf8()..];
    }
    match rest.trim().chars().next() {
        Some(c) => c.to_uppercase().collect(),
        None => "?".into(),
    }
}

/// 印の絞り込みの値のうち、Playnite のプレイ状況のもの（後ろに名前が付く）
const PLAYNITE_MARK: &str = "playnite:";

/// 印の絞り込みの選択肢（値, 名前）：Ludifolio の印と、Playnite で付けたプレイ状況（今あるものだけ。名前の順）
pub fn mark_choices(d: &Data) -> Vec<(String, String)> {
    let mut out = vec![(String::new(), "すべての印".into()), ("none".into(), "印なし".into())];
    out.extend(d.marks.iter().cloned());
    let status: std::collections::BTreeSet<&str> = d
        .items
        .iter()
        .filter_map(|i| i.playnite.as_ref())
        .map(|p| p.status.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    out.extend(
        status
            .into_iter()
            .map(|s| (format!("{PLAYNITE_MARK}{s}"), format!("Playnite：{s}"))),
    );
    out
}

fn mark_test(mark: &str, it: &Item) -> bool {
    match (mark, mark.strip_prefix(PLAYNITE_MARK)) {
        ("", _) => true,
        ("none", _) => it.mark.is_empty(),
        (_, Some(status)) => it.playnite.as_ref().is_some_and(|p| p.status == status),
        _ => it.mark == mark,
    }
}

/// 印の名前（知らないもの・なしは空）
pub fn mark_label<'a>(marks: &'a [(String, String)], value: &str) -> &'a str {
    marks.iter().find(|(v, _)| v == value).map_or("", |(_, l)| l.as_str())
}

// ---------- AS ----------

#[derive(Debug, PartialEq)]
pub struct AsState {
    /// new（新しい版あり）/ latest（AS にあり）/ none（AS になし）/ error / unchecked（未検索）/ ""（番号なし）
    pub key: &'static str,
    pub label: String,
    /// 翻訳・パッチあり
    pub patch: bool,
}

pub fn as_state(it: &Item) -> AsState {
    let st = |key, label: &str, patch| AsState {
        key,
        label: label.to_string(),
        patch,
    };
    if it.code.is_empty() {
        return st("", "", false);
    }
    let Some(a) = &it.as_info else {
        return st("unchecked", "未検索", false);
    };
    if !a.found {
        return match a.kind.as_str() {
            "なし" => st("none", "AS になし", a.patch),
            "エラー" => st("error", "検索エラー", a.patch),
            _ => st("unchecked", "未検索", a.patch),
        };
    }
    if a.cmp == "新しい版あり" {
        let check = if a.by_title { "（要確認）" } else { "" };
        return st(
            "new",
            &format!("{}{check}", format!("新しい版 {}", ver_text(&a.latest)).trim()),
            a.patch,
        );
    }
    if a.latest.is_empty() {
        st("latest", "AS にあり", a.patch)
    } else {
        st("latest", &format!("最新 {}", ver_text(&a.latest)), a.patch)
    }
}

// ---------- 絞り込み ----------

/// 絞り込みの種類（選択肢の順）
pub const SHOWS: &[(&str, &str)] = &[
    ("all", "すべて"),
    ("new", "新しい版あり"),
    ("patch", "翻訳あり"),
    ("asnone", "AS になし"),
    ("asunchecked", "AS 未検索"),
    ("saves", "セーブあり"),
    ("outside", "セーブが AppData に"),
    ("nocode", "番号なし"),
    ("inside", "版を中から読んだ"),
    ("nover", "版がわからない"),
    ("unplayed", "まだ遊んでいない"),
    ("longago", "半年以上遊んでいない"),
    ("archive", "アーカイブ"),
    ("missing", "見つからない"),
];

fn show_test(show: &str, it: &Item) -> bool {
    match show {
        "new" => as_state(it).key == "new",
        "patch" => as_state(it).patch,
        // 番号のない作品は AS で調べないので、どちらにも入らない
        "asnone" => as_state(it).key == "none",
        "asunchecked" => as_state(it).key == "unchecked",
        "nocode" => it.code.is_empty(),
        "inside" => !it.version_from.is_empty(),
        "nover" => it.version.is_empty(),
        "saves" => it.saves.is_some(),
        "outside" => it.outside,
        // どちらも、Playnite の記録のあるものだけ
        "unplayed" => it.playnite.as_ref().is_some_and(Played::never),
        "longago" => it.long_ago,
        "archive" => it.is_archive,
        "missing" => !it.exists,
        _ => true,
    }
}

/// 言葉（作品名・フォルダ名・RJ 番号・メモ）・種類・印で絞り込んだ行の番号。mark は mark_choices の値
pub fn filter(items: &[Item], text: &str, show: &str, mark: &str) -> Vec<usize> {
    let q = fold(text).trim().to_string();
    items
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            show_test(show, it)
                && mark_test(mark, it)
                && (q.is_empty() || [&it.title, &it.name, &it.code, &it.memo].iter().any(|v| fold(v).contains(&q)))
        })
        .map(|(i, _)| i)
        .collect()
}

/// 鍵が key の行の番号（同じ番号のフォルダが 2 つあれば、両方）
pub fn with_key(items: &[Item], key: &str) -> Vec<usize> {
    let same = |it: &Item| it.key.to_lowercase() == key.to_lowercase();
    items.iter().enumerate().filter(|(_, it)| same(it)).map(|(i, _)| i).collect()
}

/// 種類ごとの数（SHOWS の順）
pub fn counts(items: &[Item]) -> Vec<usize> {
    SHOWS
        .iter()
        .map(|(k, _)| items.iter().filter(|it| show_test(k, it)).count())
        .collect()
}

// ---------- 並べ替え ----------

/// 並べ替えの種類（選択肢の順）
pub const SORTS: &[(&str, &str)] = &[
    ("title", "作品名"),
    ("code", "RJ 番号"),
    ("modified", "更新日（新しい順）"),
    ("save", "セーブ（新しい順）"),
    ("size", "大きさ（大きい順）"),
    ("mark", "印"),
    ("played", "遊んだ日（古い順）"),
];

const MARK_ORDER: &[&str] = &["playing", "later", "cleared", "dropped"];

/// 作品名の順。web 版は Intl.Collator('ja')。ここではそろえた文字の並び（ひらがなとカタカナは別に並ぶ）
fn by_title(a: &Item, b: &Item) -> Ordering {
    fold(&a.title).cmp(&fold(&b.title))
}

/// 大きいものから。同じなら作品名
fn desc<K: PartialOrd>(f: impl Fn(&Item) -> K) -> impl Fn(&Item, &Item) -> Ordering {
    move |a, b| f(b).partial_cmp(&f(a)).unwrap_or(Ordering::Equal).then_with(|| by_title(a, b))
}

/// 行の番号を並べ替える（items の並びは変えない）
pub fn sort(items: &[Item], rows: &mut [usize], key: &str) {
    type Cmp = Box<dyn Fn(&Item, &Item) -> Ordering>;
    let cmp: Cmp = match key {
        // 番号のあるものを番号順に、番号のないものは後ろに作品名の順
        "code" => Box::new(|a: &Item, b: &Item| {
            a.code
                .is_empty()
                .cmp(&b.code.is_empty())
                .then_with(|| a.code.cmp(&b.code))
                .then_with(|| by_title(a, b))
        }),
        "size" => Box::new(desc(|it| it.size.max(-1))),
        "modified" => Box::new(desc(|it| it.modified)),
        "save" => Box::new(desc(|it| it.saves.as_ref().and_then(|s| s.latest))),
        // 片付けるものを探すため、長く遊んでいないものから。日のないものは後ろ
        "played" => Box::new(|a: &Item, b: &Item| {
            let last = |x: &Item| x.playnite.as_ref().and_then(|p| p.last);
            last(a)
                .is_none()
                .cmp(&last(b).is_none())
                .then_with(|| last(a).cmp(&last(b)))
                .then_with(|| by_title(a, b))
        }),
        "mark" => Box::new(|a: &Item, b: &Item| {
            let r = |x: &Item| MARK_ORDER.iter().position(|m| *m == x.mark).unwrap_or(MARK_ORDER.len());
            r(a).cmp(&r(b)).then_with(|| by_title(a, b))
        }),
        _ => Box::new(by_title),
    };
    // 作品名で比べるたびにそろえ直さないよう、先に作っておく
    if key == "title" {
        let keys: Vec<String> = items.iter().map(|it| fold(&it.title)).collect();
        rows.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
        return;
    }
    rows.sort_by(|&a, &b| cmp(&items[a], &items[b]));
}

// ---------- 遊んでいる作品 ----------

pub fn any_playing(items: &[Item]) -> bool {
    items.iter().any(|it| it.playing)
}

/// 遊んでいる作品のフォルダ（playing）を、今の一覧の「遊んでいる」に写す（ほかの値と並びはそのまま）
pub fn set_playing(items: &mut [Item], playing: &[String]) {
    let key = |p: &str| p.trim_end_matches(['\\', '/']).to_lowercase();
    let playing: Vec<String> = playing.iter().map(|p| key(p)).collect();
    for it in items.iter_mut() {
        it.playing = !playing.is_empty() && playing.contains(&key(&it.path));
    }
}

// ---------- 片付け ----------

/// 片付ける前に確かめる欄（見出し, 文）
pub fn remove_ask(p: &RemovePreview) -> (String, Vec<String>) {
    let n = p.paths.len();
    let title = format!("{n} 作品を片付けます（空く容量 {}）", size_text(p.bytes));
    let mut lines = vec![format!(
        "ごみ箱へ送るもの {} 作品。まちがえても、ごみ箱から戻せます。",
        n - p.hard.len()
    )];
    if p.with_saves > 0 {
        lines.push(format!(
            "セーブのあるもの {} 作品：消す前に、セーブを save-backups へ退避します。",
            p.with_saves
        ));
    }
    if !p.hard.is_empty() {
        lines.push(format!(
            "ごみ箱が使えない場所にあり、消すと元に戻せないもの {} 作品：",
            p.hard.len()
        ));
        lines.extend(p.hard.iter().take(10).map(|h| format!("・{h}")));
        if p.hard.len() > 10 {
            lines.push(format!("…ほか {} 作品", p.hard.len() - 10));
        }
    }
    lines.push("印とメモは残ります（同じ作品を入れ直すと、また付きます）。".into());
    (title, lines)
}

/// 片付けたあとの知らせ（文, 気をつけることがないか）
pub fn removed_text(r: &WorksRemoved) -> (String, bool) {
    let mut lines = vec![format!("{} 作品を片付けました（空いた容量 {}）。", r.done, size_text(r.freed))];
    if r.saves_backed_up > 0 {
        lines.push(format!(
            "{} 作品のセーブを退避しました（「重なった作品」の「退避したセーブを戻す…」に出ます）。",
            r.saves_backed_up
        ));
    }
    lines.extend(r.failed.iter().map(|f| format!("・{} → {}", f.name, f.reason)));
    lines.extend(r.notes.iter().map(|n| format!("・{n}")));
    (lines.join("\n"), r.failed.is_empty() && r.notes.is_empty())
}

/// メモを保存したときの形（改行は空白にして、前後の空白を外す。サーバーと同じ）
pub fn memo_text(memo: &str) -> String {
    let mut out = String::new();
    let mut in_break = false;
    for c in memo.chars() {
        if c == '\r' || c == '\n' {
            if !in_break {
                out.push(' ');
            }
            in_break = true;
        } else {
            out.push(c);
            in_break = false;
        }
    }
    out.trim().to_string()
}

/// DLsite の作品のページ
pub fn dlsite_url(code: &str) -> String {
    format!("https://www.dlsite.com/maniax/work/=/product_id/{}.html", crate::api::encode(code))
}

/// リンクにしてよい URL（http・https だけ）
pub fn safe_url(url: &str) -> Option<String> {
    let s = url.trim();
    let lower = s.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then(|| s.to_string())
}

/// 集め直したあとの知らせ。（文, 気をつけることがないか）
pub fn collected_text(count: usize, leftovers: &[String]) -> (String, bool) {
    let mut text = format!("{count} 作品を集めました。");
    if !leftovers.is_empty() {
        text.push_str(&format!(
            "\n前に途中で止まった「新しい版を取り込む」の作業用のフォルダが {} 個残っています（一覧には出していません）。中を見て、いらなければ手で消してください。",
            leftovers.len()
        ));
        for p in leftovers.iter().take(10) {
            text.push_str(&format!("\n・{p}"));
        }
        if leftovers.len() > 10 {
            text.push_str(&format!("\n…ほか {} 個", leftovers.len() - 10));
        }
    }
    (text, leftovers.is_empty())
}

/// 表紙を取ったあとの知らせ。（文, 取れなかったものがないか）
pub fn covers_text(r: &CoversTaken) -> (String, bool) {
    let (c, info) = (&r.covers, r.info.as_ref());
    let mut parts = vec![format!("表紙を {} 件取りました。", c.got)];
    if c.missing > 0 {
        parts.push(format!("お店に表紙のない作品 {} 件は、次から飛ばします。", c.missing));
    }
    if let Some(i) = info {
        parts.push(format!("Playnite に出す作品情報を {} 件取りました。", i.got));
        if i.missing > 0 {
            parts.push(format!("DLsite に見つからない作品 {} 件は、次から飛ばします。", i.missing));
        }
    }
    for (what, r) in [("表紙", Some(c)), ("作品情報", info)] {
        if let Some(r) = r.filter(|r| r.failed > 0) {
            parts.push(format!(
                "{what} {} 件は取れませんでした（{}）。もう一度押すと取り直します。",
                r.failed, r.error
            ));
        }
    }
    (parts.join("\n"), c.failed == 0 && info.is_none_or(|i| i.failed == 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ludifolio_app::library::CoverResult;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, DATE_FORMAT).unwrap()
    }

    /// 足りないものは空（大きさは「分からない」）
    fn item() -> Item {
        Item {
            size: -1,
            ..Item::default()
        }
    }

    fn with_as(code: &str, a: AsInfo) -> Item {
        Item {
            code: code.into(),
            as_info: Some(a),
            ..item()
        }
    }

    #[test]
    fn covers_text_tells_what_was_not_taken() {
        let took = |got, missing, failed, error: &str| CoverResult {
            got,
            missing,
            failed,
            error: error.into(),
        };
        let mut r = CoversTaken {
            covers: took(2, 0, 0, ""),
            info: None,
        };
        assert_eq!(covers_text(&r), ("表紙を 2 件取りました。".into(), true));
        r.info = Some(took(5, 1, 3, "つながりません"));
        let (t, ok) = covers_text(&r);
        assert!(!ok);
        assert_eq!(
            t,
            "表紙を 2 件取りました。\nPlaynite に出す作品情報を 5 件取りました。\nDLsite に見つからない作品 1 件は、次から飛ばします。\n作品情報 3 件は取れませんでした（つながりません）。もう一度押すと取り直します。"
        );
    }

    #[test]
    fn collected_tells_leftovers() {
        assert_eq!(collected_text(3, &[]), ("3 作品を集めました。".into(), true));
        let (t, ok) = collected_text(3, &["D:\\g\\.gpt-import-1".into()]);
        assert!(
            !ok && t.contains("1 個残っています") && t.ends_with("・D:\\g\\.gpt-import-1"),
            "{t}"
        );
    }

    /// GET /api/library の中身（型）から、画面で使う形にする
    #[test]
    fn reads_library_view() {
        use ludifolio_app::library::{AsView, MarkView, PlayedView, SavesView};
        let full = ItemView {
            key: "RJ01000001".into(),
            path: "D:\\G\\a".into(),
            name: "a".into(),
            title: "架空の作品".into(),
            code: "RJ01000001".into(),
            version: "1.02".into(),
            version_from: String::new(),
            is_archive: false,
            exists: true,
            size: 2048,
            modified: Some("2026-11-30T08:00:00".into()),
            saves: Some(SavesView {
                count: 3,
                bytes: 10,
                latest: Some("2026-11-30T09:00:00".into()),
            }),
            outside_saves: Some(SavesView {
                count: 2,
                bytes: 5,
                latest: Some("2026-12-01T09:00:00".into()),
            }),
            as_info: Some(AsView {
                found: true,
                kind: String::new(),
                cmp: "新しい版あり".into(),
                latest: "1.10".into(),
                patch: true,
                url: "https://example.com/".into(),
                by_title: false,
            }),
            cover: Some("/covers/RJ01000001.jpg?v=x".into()),
            mark: "later".into(),
            memo: "途中".into(),
            exe: String::new(),
            playing: true,
            playnite: Some(PlayedView {
                status: "Beaten".into(),
                last: Some("2026-05-01T10:00:00".into()),
                seconds: 7300,
            }),
        };
        let empty = ItemView {
            key: "D:\\G\\b".into(),
            modified: None,
            saves: None,
            outside_saves: None,
            as_info: None,
            cover: Some("C:\\x.jpg".into()),
            size: -1,
            playing: false,
            playnite: None,
            ..full.clone()
        };
        let mut v = LibraryView {
            scanned_at: Some("2026-12-01T10:00:00".into()),
            missing_dirs: vec!["X:\\Games".into()],
            unreadable_dirs: vec![],
            as_received_at: Some("2026-12-01T11:00:00".into()),
            marks: vec![MarkView {
                value: "later".into(),
                label: "あとで".into(),
            }],
            items: vec![full, empty],
        };
        let now = at("2026-12-01T12:00:00");
        let d = Data::from_view(&v, now);
        assert_eq!(d.scanned_at, Some(at("2026-12-01T10:00:00")));
        assert!(d.as_received);
        assert_eq!(d.missing_dirs, vec!["X:\\Games".to_string()]);
        assert_eq!(d.marks, vec![("later".to_string(), "あとで".to_string())]);
        let it = &d.items[0];
        assert_eq!(it.modified, Some(at("2026-11-30T08:00:00")));
        assert_eq!(it.cover_path(), Some("/covers/RJ01000001.jpg"));
        assert_eq!(
            it.saves,
            Some(Saves {
                count: 5,
                latest: Some(at("2026-12-01T09:00:00"))
            })
        );
        assert!(it.outside && !d.items[1].outside);
        assert!(it.playing);
        // Playnite の記録
        let p = it.playnite.as_ref().unwrap();
        assert_eq!(played_text(p, now), "遊んだ日 5/1・2 時間");
        assert_eq!(played_text(p, at("2027-01-01T00:00:00")), "遊んだ日 2026/5/1・2 時間");
        assert_eq!(played_text(&Played::default(), now), "まだ遊んでいない");
        assert!(it.long_ago && !d.items[1].long_ago);
        assert!(!Item::from_view(&v.items[0], at("2026-06-01T00:00:00")).long_ago);
        assert_eq!(
            mark_choices(&d)[2..],
            [
                ("later".to_string(), "あとで".to_string()),
                ("playnite:Beaten".into(), "Playnite：Beaten".into())
            ]
        );
        assert_eq!(filter(&d.items, "", "all", "playnite:Beaten"), vec![0]);
        assert_eq!(filter(&d.items, "", "longago", ""), vec![0]);
        assert_eq!(
            as_state(it),
            AsState {
                key: "new",
                label: "新しい版 v1.10".into(),
                patch: true
            }
        );
        assert_eq!(sub_line(it), "RJ01000001 ・ v1.02 ・ a");
        let inside = Item {
            version_from: "説明書".into(),
            ..it.clone()
        };
        assert_eq!(sub_line(&inside), "RJ01000001 ・ v1.02（説明書から） ・ a");
        // 表紙の置き場の外は表紙にしない
        let b = &d.items[1];
        assert_eq!((b.cover.as_ref(), b.modified, b.saves.as_ref(), b.size), (None, None, None, -1));
        v.as_received_at = None;
        assert!(!Data::from_view(&v, now).as_received);
    }

    #[test]
    fn titles_from_folder_names() {
        let item = |name: &str, title: &str, is_archive| {
            let v = ItemView {
                name: name.into(),
                title: title.into(),
                is_archive,
                ..ItemView::default()
            };
            Item::from_view(&v, NaiveDateTime::default())
        };
        // お店の作品名があれば、それを出す。フォルダ名に入っていないときだけ、下の行にフォルダ名も出す
        let it = item("MistyHarbor_Win", "霧の港", false);
        assert_eq!((it.title.as_str(), sub_line(&it).as_str()), ("霧の港", "MistyHarbor_Win"));
        // なければ、フォルダ名から番号・版・拡張子を外す
        let name = "[RJ01000001] 架空の冒険 v1.02";
        let it = item(name, name, false);
        assert_eq!((it.title.as_str(), sub_line(&it).as_str()), ("架空の冒険", ""));
        let it = item("RJ01000001 架空の冒険.zip", "RJ01000001 架空の冒険.zip", true);
        assert_eq!((it.title.as_str(), sub_line(&it).as_str()), ("架空の冒険", "アーカイブ"));
        // 番号しかなければ、そのまま
        assert_eq!(item("RJ01000001", "RJ01000001", false).title, "RJ01000001");
    }

    #[test]
    fn as_states() {
        assert_eq!(as_state(&item()).key, "");
        let no_as = Item {
            code: "RJ1".into(),
            ..item()
        };
        assert_eq!(as_state(&no_as).label, "未検索");
        let none = with_as(
            "RJ1",
            AsInfo {
                kind: "なし".into(),
                patch: true,
                ..AsInfo::default()
            },
        );
        assert_eq!(
            as_state(&none),
            AsState {
                key: "none",
                label: "AS になし".into(),
                patch: true
            }
        );
        let error = AsInfo {
            kind: "エラー".into(),
            ..AsInfo::default()
        };
        assert_eq!(as_state(&with_as("RJ1", error)).key, "error");
        let found = |latest: &str| {
            with_as(
                "RJ1",
                AsInfo {
                    found: true,
                    latest: latest.into(),
                    ..AsInfo::default()
                },
            )
        };
        let by_title = AsInfo {
            found: true,
            cmp: "新しい版あり".into(),
            latest: "1.10".into(),
            by_title: true,
            ..AsInfo::default()
        };
        assert_eq!(as_state(&with_as("Steam 1", by_title)).label, "新しい版 v1.10（要確認）");
        assert_eq!(as_state(&found("")).label, "AS にあり");
        assert_eq!(as_state(&found("2026-11-20")).label, "最新 2026-11-20");
    }

    #[test]
    fn text_forms() {
        assert_eq!(ver_text("1.02"), "v1.02");
        assert_eq!(ver_text("2026-11-20"), "2026-11-20");
        assert_eq!(ver_text("Ver2"), "Ver2");
        assert_eq!(ver_text(" "), "");
        let now = at("2026-12-13T12:00:00");
        assert_eq!(when_text(Some(at("2026-12-13T09:05:00")), now), "今日 9:05");
        assert_eq!(when_text(Some(at("2026-12-12T21:10:00")), now), "昨日 21:10");
        assert_eq!(when_text(Some(at("2026-11-20T08:00:00")), now), "11/20 8:00");
        assert_eq!(when_text(Some(at("2025-11-20T08:00:00")), now), "2025/11/20 8:00");
        assert_eq!(when_text(None, now), "");
        assert_eq!(size_text(-1), "?");
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(850 * 1024 * 1024), "850 MB");
        assert_eq!(size_text(1288490189), "1.2 GB");
        let s = Saves {
            count: 3,
            latest: Some(at("2026-11-30T00:00:00")),
        };
        assert_eq!(save_text(&s, now), "3 件・11/30");
        let old = Saves {
            count: 1,
            latest: Some(at("2025-02-01T00:00:00")),
        };
        assert_eq!(save_text(&old, now), "1 件・2025/2/1");
        assert_eq!(count_text(5, 5), "5 作品");
        assert_eq!(count_text(2, 5), "5 作品中 2 作品");
        assert_eq!(cover_initial("[RJ01000001]【体験版】(同人) ｇａｍｅ"), "G");
        assert_eq!(cover_initial("架空"), "架");
        assert_eq!(cover_initial("【】"), "?");
        assert_eq!(memo_text(" a\r\nb\n\nc "), "a b c");
        assert_eq!(safe_url("javascript:x"), None);
        assert_eq!(
            dlsite_url("RJ01000001"),
            "https://www.dlsite.com/maniax/work/=/product_id/RJ01000001.html"
        );
    }

    #[test]
    fn filter_count_sort() {
        let items = vec![
            Item {
                key: "a".into(),
                title: "ＢＥＴＡ".into(),
                code: "RJ02".into(),
                version: "1.0".into(),
                version_from: "説明書".into(),
                mark: "later".into(),
                size: 10,
                exists: true,
                ..item()
            },
            Item {
                key: "b".into(),
                title: "alpha".into(),
                memo: "翻訳待ち".into(),
                size: 30,
                is_archive: true,
                exists: true,
                ..item()
            },
            Item {
                key: "c".into(),
                title: "gamma".into(),
                code: "RJ01".into(),
                ..item()
            },
        ];
        assert_eq!(filter(&items, "beta", "all", ""), vec![0]);
        assert_eq!(filter(&items, "翻訳", "all", ""), vec![1]);
        assert_eq!(filter(&items, "", "all", "none"), vec![1, 2]);
        assert_eq!(filter(&items, "", "all", "later"), vec![0]);
        assert_eq!(filter(&items, "", "nocode", ""), vec![1]);
        assert_eq!(filter(&items, "", "missing", ""), vec![2]);
        let n = counts(&items);
        let get = |k: &str| n[SHOWS.iter().position(|(x, _)| *x == k).unwrap()];
        assert_eq!((get("all"), get("asunchecked"), get("archive")), (3, 2, 1));
        assert_eq!((get("inside"), get("nover")), (1, 2));
        let mut rows = vec![0, 1, 2];
        sort(&items, &mut rows, "title");
        assert_eq!(rows, vec![1, 0, 2]);
        sort(&items, &mut rows, "code");
        assert_eq!(rows, vec![2, 0, 1]);
        sort(&items, &mut rows, "size");
        assert_eq!(rows, vec![1, 0, 2]);
        sort(&items, &mut rows, "mark");
        assert_eq!(rows, vec![0, 1, 2]);
        // 遊んだ日：古い順。日のないものは後ろ
        let mut items = items;
        for (i, last) in [(0, Some("2026-11-01T00:00:00")), (1, None), (2, Some("2026-02-01T00:00:00"))] {
            items[i].playnite = Some(Played {
                last: last.map(at),
                ..Played::default()
            });
        }
        sort(&items, &mut rows, "played");
        assert_eq!(rows, vec![2, 0, 1]);
        assert_eq!(filter(&items, "", "unplayed", ""), vec![1]);
    }

    #[test]
    fn remove_words() {
        let p = RemovePreview {
            paths: vec!["a".into(), "b".into(), "c".into()],
            bytes: 2048,
            with_saves: 1,
            hard: vec!["Z:/c".into()],
        };
        let (title, lines) = remove_ask(&p);
        assert_eq!(title, "3 作品を片付けます（空く容量 2 KB）");
        assert!(
            lines[0].starts_with("ごみ箱へ送るもの 2 作品") && lines.contains(&"・Z:/c".to_string()),
            "{lines:?}"
        );
        let (text, ok) = removed_text(&WorksRemoved {
            done: 2,
            ..Default::default()
        });
        assert!(ok && text.starts_with("2 作品を片付けました"), "{text}");
    }

    #[test]
    fn sets_playing_by_folder() {
        let at = |path: &str, playing: bool| Item {
            key: "RJ01000001".into(),
            path: path.into(),
            playing,
            ..item()
        };
        // 同じ番号でも、遊んでいるフォルダだけに付く。終わったものは外れる
        let mut items = vec![at("C:/g/v1", true), at("C:/g/v2", false)];
        set_playing(&mut items, &["c:/G/V2".to_string()]);
        assert_eq!(items.iter().map(|i| i.playing).collect::<Vec<_>>(), [false, true]);
        set_playing(&mut items, &[]);
        assert!(!any_playing(&items));
    }
}
