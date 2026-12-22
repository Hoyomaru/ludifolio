// 「重なった作品」の画面の、読み取り・選び方・表示の形を作る関数（画面に頼らない。テストする）。

use crate::library_model::{date, size_text};
use chrono::{Datelike, NaiveDateTime};
use ludifolio_app::tools::{DedupeDeleted, DedupeItemView, DedupeView};
use std::collections::BTreeSet;

/// 消すものの中の、セーブの数え
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saves {
    pub count: i64,
    pub latest: Option<NaiveDateTime>,
    /// 多すぎて消さないもの
    pub too_big: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// 「組-何番目」（POST /api/dedupe/delete の deletes に渡す）
    pub id: String,
    pub name: String,
    pub path: String,
    pub version: String,
    /// 大きさ（分からなければ -1）
    pub size: i64,
    pub can_recycle: bool,
    /// はじめから消すほうに選んであるか
    pub delete: bool,
    pub saves: Option<Saves>,
    /// 「番号が一致」「作品名が一致」
    pub how: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub key: String,
    pub items: Vec<Item>,
}

/// GET /api/dedupe の中身
#[derive(Debug, Default, PartialEq)]
pub struct Data {
    pub collected: bool,
    pub generation: String,
    pub groups: Vec<Group>,
}

impl Item {
    pub fn from_view(v: &DedupeItemView) -> Item {
        Item {
            id: v.id.clone(),
            name: v.name.clone(),
            path: v.path.clone(),
            version: v.version.clone(),
            size: v.size,
            can_recycle: v.can_recycle,
            delete: v.delete,
            saves: v.saves.as_ref().map(|s| Saves {
                count: s.count as i64,
                // 日時のわからないものは 0001 年で来る
                latest: date(&s.latest).filter(|d| d.year() > 1900),
                too_big: s.too_big,
            }),
            how: v.how.to_string(),
        }
    }
}

impl Group {
    /// 組の見出し：先頭のものの名前（なければ組の鍵）
    pub fn title(&self) -> String {
        self.items
            .first()
            .map(|it| it.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.key.clone())
    }
}

impl Data {
    pub fn from_view(v: &DedupeView) -> Data {
        Data {
            collected: v.collected,
            generation: v.generation.clone(),
            groups: v
                .groups
                .iter()
                .map(|g| Group {
                    key: g.key.clone(),
                    items: g.items.iter().map(Item::from_view).collect(),
                })
                .collect(),
        }
    }

    /// はじめから消すほうに選んであるもの
    pub fn initial_marked(&self) -> BTreeSet<String> {
        self.groups
            .iter()
            .flat_map(|g| g.items.iter())
            .filter(|it| it.delete)
            .map(|it| it.id.clone())
            .collect()
    }

    /// 消す対象：画面に出している組（最初の limit 組）のうち、チェックしたもの。
    /// 出していない組の、はじめから付いているチェックで消さないように
    pub fn selected(&self, limit: usize, marked: &BTreeSet<String>) -> Vec<&Item> {
        self.groups
            .iter()
            .take(limit)
            .flat_map(|g| g.items.iter())
            .filter(|it| marked.contains(&it.id))
            .collect()
    }
}

/// チェックを付けてよいか（組の中で 1 つは残す）
pub fn can_mark(g: &Group, marked: &BTreeSet<String>, id: &str) -> bool {
    marked.contains(id) || g.items.iter().any(|it| it.id != id && !marked.contains(&it.id))
}

/// 空く容量（大きさのわからないものは 0 と数える）
pub fn freed(items: &[&Item]) -> i64 {
    items.iter().map(|it| it.size.max(0)).sum()
}

/// 「セーブ」の欄：「3 件・11/30」（今年でなければ「2025/2/1」）。多すぎるものは消さないことを書く。なければ空
pub fn save_cell(s: Option<&Saves>, now: NaiveDateTime) -> String {
    let Some(s) = s else { return String::new() };
    if s.too_big {
        return "多すぎます（消しません）".into();
    }
    match s.latest {
        None => format!("{} 件", s.count),
        Some(d) if d.year() == now.year() => format!("{} 件・{}", s.count, d.format("%-m/%-d")),
        Some(d) => format!("{} 件・{}", s.count, d.format("%Y/%-m/%-d")),
    }
}

/// 消すときに確かめる文（見出し, 行, セーブのあるものがあるか）
pub fn delete_ask(sel: &[&Item]) -> (String, Vec<String>, bool) {
    let hard = sel.iter().filter(|it| !it.can_recycle).count();
    let with_saves = sel.iter().filter(|it| it.saves.as_ref().is_some_and(|s| !s.too_big)).count();
    let too_big = sel.iter().filter(|it| it.saves.as_ref().is_some_and(|s| s.too_big)).count();
    let mut lines = vec![format!(
        "ごみ箱へ送るもの {} 件。ゲームを起動中のものは消せません。閉じてから進めてください。",
        sel.len() - hard
    )];
    if with_saves > 0 {
        lines.push(format!(
            "セーブのあるもの {with_saves} 件：消す前に、セーブを save-backups へ退避します。「写してから消す」では、残すほうにセーブがなければ、一番新しいセーブを残すほうへ写します。"
        ));
    }
    if too_big > 0 {
        lines.push(format!(
            "セーブが多すぎるもの {too_big} 件は消しません（中を確かめてから、手で消してください）。"
        ));
    }
    lines.push("消した記録を残します（ごみ箱へ送ったものは、ごみ箱から戻せます）。".into());
    let title = format!("{} 件を消します（空く容量 {}）", sel.len(), size_text(freed(sel)));
    (title, lines, with_saves > 0)
}

/// ごみ箱が使えないものの並び（10 件まで。残りは「…ほか N 件」）
pub fn hard_lines(sel: &[&Item]) -> Vec<String> {
    let hard: Vec<&&Item> = sel.iter().filter(|it| !it.can_recycle).collect();
    let mut lines: Vec<String> = hard.iter().take(10).map(|it| format!("・{}", it.path)).collect();
    if hard.len() > 10 {
        lines.push(format!("…ほか {} 件", hard.len() - 10));
    }
    lines
}

/// 消したあとの知らせ（文, 気をつけることがあるか）
pub fn result_text(r: &DedupeDeleted) -> (String, bool) {
    let log = &r.log;
    let mut first = format!("{} 件を消しました（空いた容量 {}）。", r.done, size_text(r.freed));
    if !log.is_empty() {
        first.push_str(&format!("記録：{}", log.rsplit(['\\', '/']).next().unwrap_or(log)));
    }
    let mut lines = vec![first];
    for f in r.failed.iter().take(10) {
        lines.push(format!("・{} → {}", f.name, f.reason));
    }
    let backed = r.saves_backed_up;
    if backed > 0 {
        let parts: Vec<&str> = r.save_backup_dir.split(['\\', '/']).collect();
        let tail = parts[parts.len().saturating_sub(2)..].join("\\");
        let mut line = format!("セーブ：{backed} 件のフォルダから退避しました（{tail}）。");
        let copied = r.saves_copied;
        if copied > 0 {
            line.push_str(&format!("{copied} 個のファイルを残すほうへ写しました。"));
        }
        lines.push(line);
    }
    for n in &r.notes {
        lines.push(format!("・{n}"));
    }
    (lines.join("\n"), !r.failed.is_empty() || !r.notes.is_empty())
}

/// パスを（上のフォルダ, 名前）に分ける
pub fn split_path(path: &str) -> (String, String) {
    let p = path.trim_end_matches(['\\', '/']);
    match p.rfind(['\\', '/']) {
        Some(i) => (p[..i].to_string(), p[i + 1..].to_string()),
        None => (String::new(), p.to_string()),
    }
}

/// 画面の道順の ?code=… を読む（%xx をもどす。壊れていれば空）
pub fn route_code(route: &str) -> String {
    let Some(q) = route.split_once('?').map(|x| x.1) else {
        return String::new();
    };
    for part in q.split('&') {
        if let Some(v) = part.strip_prefix("code=") {
            return percent_decode(v).unwrap_or_default();
        }
    }
    String::new()
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::{Data, can_mark, delete_ask, freed, hard_lines, result_text, route_code, save_cell, split_path};
    use chrono::NaiveDateTime;
    use ludifolio_app::tools::{DedupeDeleted, DedupeGroupView, DedupeItemView, DedupeSavesView, DedupeView, DeleteFailure};
    use std::collections::BTreeSet;

    fn now() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("2026-12-01T10:00:00", "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    /// 1 つ（足りないものは空）
    fn item(id: &str, path: &str, size: i64, can_recycle: bool, delete: bool) -> DedupeItemView {
        DedupeItemView {
            id: id.into(),
            name: String::new(),
            path: path.into(),
            version: String::new(),
            size,
            can_recycle,
            delete,
            is_archive: false,
            saves: None,
            how: "",
        }
    }

    fn sample() -> Data {
        Data::from_view(&DedupeView {
            collected: true,
            generation: "g1".into(),
            groups: vec![
                DedupeGroupView {
                    id: 0,
                    key: "RJ01000001".into(),
                    how: "code".into(),
                    items: vec![
                        DedupeItemView {
                            name: "架空の作品 v1.1".into(),
                            version: "1.1".into(),
                            how: "番号が一致",
                            ..item("0-0", "D:\\g\\架空の作品 v1.1", 2048, true, false)
                        },
                        DedupeItemView {
                            name: "架空の作品 v1.0".into(),
                            version: "1.0".into(),
                            saves: Some(DedupeSavesView {
                                count: 3,
                                bytes: 10,
                                latest: "2026-11-30T08:00:00".into(),
                                too_big: false,
                            }),
                            how: "番号が一致",
                            ..item("0-1", "D:\\g\\架空の作品 v1.0", 1024, false, true)
                        },
                    ],
                },
                DedupeGroupView {
                    id: 1,
                    key: "別の作品".into(),
                    how: "title".into(),
                    items: vec![
                        DedupeItemView {
                            // 日時のわからないものは 0001 年で来る
                            saves: Some(DedupeSavesView {
                                count: 1,
                                bytes: 1,
                                latest: "0001-01-01T00:00:00".into(),
                                too_big: true,
                            }),
                            ..item("1-0", "D:\\g\\a", -1, true, true)
                        },
                        item("1-1", "D:\\g\\b", 10, true, false),
                    ],
                },
            ],
        })
    }

    #[test]
    fn reads_saves() {
        let d = sample();
        let saves = |g: usize, i: usize| d.groups[g].items[i].saves.clone().unwrap();
        assert_eq!(saves(0, 1).count, 3);
        assert!(saves(0, 1).latest.is_some());
        assert!(saves(1, 0).latest.is_none() && saves(1, 0).too_big);
        assert!(d.groups[0].items[0].saves.is_none());
        assert_eq!(d.groups[0].items[0].how, "番号が一致");
    }

    #[test]
    fn reads_and_marks() {
        let d = sample();
        assert!(d.collected);
        assert_eq!(d.generation, "g1");
        assert_eq!(d.groups.len(), 2);
        assert_eq!(d.groups[0].title(), "架空の作品 v1.1");
        assert_eq!(d.groups[1].title(), "別の作品");
        let m = d.initial_marked();
        assert_eq!(m.iter().cloned().collect::<Vec<_>>(), vec!["0-1", "1-0"]);
        // 画面に出している組だけ
        assert_eq!(d.selected(1, &m).len(), 1);
        assert_eq!(d.selected(100, &m).len(), 2);
        assert!(d.groups[1].items[0].saves.as_ref().unwrap().latest.is_none());
    }

    #[test]
    fn keeps_one_in_group() {
        let d = sample();
        let m: BTreeSet<String> = ["0-1".to_string()].into();
        assert!(!can_mark(&d.groups[0], &m, "0-0"));
        assert!(can_mark(&d.groups[0], &m, "0-1"));
        assert!(can_mark(&d.groups[1], &m, "1-0"));
    }

    #[test]
    fn save_cells() {
        let d = sample();
        assert_eq!(save_cell(d.groups[0].items[0].saves.as_ref(), now()), "");
        assert_eq!(save_cell(d.groups[0].items[1].saves.as_ref(), now()), "3 件・11/30");
        assert_eq!(save_cell(d.groups[1].items[0].saves.as_ref(), now()), "多すぎます（消しません）");
        let later = NaiveDateTime::parse_from_str("2027-01-02T00:00:00", "%Y-%m-%dT%H:%M:%S").unwrap();
        assert_eq!(save_cell(d.groups[0].items[1].saves.as_ref(), later), "3 件・2026/11/30");
    }

    #[test]
    fn asks_before_delete() {
        let d = sample();
        let m = d.initial_marked();
        let sel = d.selected(100, &m);
        assert_eq!(freed(&sel), 1024);
        let (title, lines, saves) = delete_ask(&sel);
        assert_eq!(title, "2 件を消します（空く容量 1 KB）");
        assert!(saves);
        assert!(lines[0].starts_with("ごみ箱へ送るもの 1 件"));
        assert!(lines.iter().any(|l| l.starts_with("セーブが多すぎるもの 1 件")));
        assert_eq!(hard_lines(&sel), vec!["・D:\\g\\架空の作品 v1.0"]);
    }

    #[test]
    fn result_lines() {
        let (t, warn) = result_text(&DedupeDeleted {
            done: 1,
            freed: 1048576,
            log: "D:\\data\\rename-logs\\dedupe_1.json".into(),
            saves_backed_up: 1,
            saves_copied: 2,
            save_backup_dir: "D:\\data\\save-backups\\作品_1".into(),
            ..Default::default()
        });
        assert!(!warn);
        assert_eq!(
            t,
            "1 件を消しました（空いた容量 1 MB）。記録：dedupe_1.json\nセーブ：1 件のフォルダから退避しました（save-backups\\作品_1）。2 個のファイルを残すほうへ写しました。"
        );
        let (t, warn) = result_text(&DedupeDeleted {
            failed: vec![DeleteFailure {
                name: "a".into(),
                reason: "使用中".into(),
            }],
            ..Default::default()
        });
        assert!(warn);
        assert_eq!(t, "0 件を消しました（空いた容量 0 KB）。\n・a → 使用中");
    }

    #[test]
    fn splits_path() {
        assert_eq!(split_path("D:\\g\\作品 v1.0"), ("D:\\g".to_string(), "作品 v1.0".to_string()));
        assert_eq!(split_path("D:\\g\\a.zip\\"), ("D:\\g".to_string(), "a.zip".to_string()));
        assert_eq!(split_path("a"), (String::new(), "a".to_string()));
    }

    #[test]
    fn reads_route_code() {
        assert_eq!(route_code("dedupe?code=RJ01000001"), "RJ01000001");
        assert_eq!(route_code("dedupe?x=1&code=%E4%BD%9C"), "作");
        assert_eq!(route_code("dedupe"), "");
        assert_eq!(route_code("dedupe?code=%E4"), "");
    }
}
