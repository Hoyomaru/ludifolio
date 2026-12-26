// ライブラリを画面に渡す形（GET /api/library の中身）。owned-library.ps1 と owned-web-library.ps1 から。

use super::{Item, ItemSaves, MARKS, Note, Notes, date_str, exists, library_key};
use crate::covers::{self, CoverIndex};
use crate::playnite::PlayedWorks;
use crate::playtime::{Sessions, folder_key};
use crate::updates::AsInfo;
use serde::Serialize;

// ---------- 4. 画面に渡す形 ----------

/// ライブラリの画面に渡すもの（GET /api/library の中身）
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    pub scanned_at: Option<String>,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
    /// AS の結果を受け取った日時（まだなら None）
    pub as_received_at: Option<String>,
    pub marks: Vec<MarkView>,
    pub items: Vec<ItemView>,
}

/// 印の値と名前
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MarkView {
    pub value: String,
    pub label: String,
}

/// 印の一覧（MARKS）を画面に渡す形にする
pub fn mark_views() -> Vec<MarkView> {
    MARKS
        .iter()
        .map(|(v, l)| MarkView {
            value: v.to_string(),
            label: l.to_string(),
        })
        .collect()
}

/// ライブラリの 1 行（画面に渡す形）
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemView {
    /// 印とメモの鍵（番号。なければパス）
    pub key: String,
    pub path: String,
    pub name: String,
    /// 表紙を取ったときのお店の作品名（なければ name）
    pub title: String,
    pub code: String,
    /// フォルダ名の版。なければ、作品の中から読んだもの
    pub version: String,
    /// 版を中から読んだときの、読んだ所（「説明書」など。フォルダ名からなら空）
    pub version_from: String,
    pub is_archive: bool,
    pub exists: bool,
    /// まだ数えていなければ -1
    pub size: i64,
    pub modified: Option<String>,
    /// 作品のフォルダの中のセーブ
    pub saves: Option<SavesView>,
    /// ゲームのフォルダの外（AppData）のセーブ
    pub outside_saves: Option<SavesView>,
    #[serde(rename = "as")]
    pub as_info: Option<AsView>,
    /// 表紙の URL（/covers/…）
    pub cover: Option<String>,
    pub mark: String,
    pub memo: String,
    pub exe: String,
    pub playing: bool,
    /// Playnite の記録（プラグインを入れていなければ None）
    pub playnite: Option<PlayedView>,
}

/// Playnite の記録
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PlayedView {
    /// 自分で付けたプレイ状況の名前（なければ空）
    pub status: String,
    /// 最後に遊んだ日時（まだなら None）
    pub last: Option<String>,
    /// 遊んだ時間（秒）
    pub seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SavesView {
    pub count: i64,
    pub bytes: i64,
    pub latest: Option<String>,
}

impl From<&ItemSaves> for SavesView {
    fn from(s: &ItemSaves) -> SavesView {
        SavesView {
            count: s.count,
            bytes: s.bytes,
            latest: s.latest.map(date_str),
        }
    }
}

/// AS の結果（その作品のぶん）
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AsView {
    pub found: bool,
    pub kind: String,
    pub cmp: String,
    /// AS で見つかった版
    pub latest: String,
    pub patch: bool,
    pub url: String,
    /// 番号でなく作品名で見つけたもの（要確認）
    pub by_title: bool,
}

/// 目録の行に、AS の結果・印とメモ・表紙を付ける。あるかないかもここで確かめる。
/// sessions（遊んでいるもの）にあれば playing を真にする。played は Playnite の記録
pub fn library_dtos(
    items: &[Item],
    info: Option<&AsInfo>,
    notes: &Notes,
    covers: &CoverIndex,
    sessions: &Sessions,
    played: &PlayedWorks,
) -> Vec<ItemView> {
    items
        .iter()
        .map(|it| {
            let key = library_key(&it.code, &it.path);
            let n = notes.get(&key);
            let ck = covers::cover_key(&it.code, &it.name);
            let c = (!ck.is_empty()).then(|| covers.get(&ck)).flatten();
            let a = (!it.code.is_empty()).then(|| info.and_then(|i| i.get(&it.code))).flatten();
            let cover = c.filter(|c| !c.file.is_empty()).map(|c| {
                let v = if c.at.is_empty() {
                    String::new()
                } else {
                    format!("?v={}", crate::bookmark_file::escape_data_string(&c.at))
                };
                format!("/covers/{}{v}", c.file)
            });
            let (version, version_from) = it.best_version();
            let note = |f: fn(&Note) -> &String| n.map(f).cloned().unwrap_or_default();
            ItemView {
                playing: sessions.contains_key(&folder_key(&it.path)),
                playnite: played.get(&key).map(|p| PlayedView {
                    status: p.status.clone(),
                    last: (!p.last.is_empty()).then(|| p.last.clone()),
                    seconds: p.seconds,
                }),
                key,
                path: it.path.clone(),
                name: it.name.clone(),
                title: c.filter(|c| !c.title.is_empty()).map_or(it.name.clone(), |c| c.title.clone()),
                code: it.code.clone(),
                version: version.into(),
                version_from: version_from.into(),
                is_archive: it.is_archive,
                exists: exists(&it.path),
                size: it.size,
                modified: it.modified.map(date_str),
                saves: it.saves.as_ref().map(SavesView::from),
                outside_saves: it.outside.as_ref().and_then(|o| o.saves.as_ref()).map(SavesView::from),
                as_info: a.map(|a| AsView {
                    found: a.found,
                    kind: a.kind.clone(),
                    cmp: a.cmp.clone(),
                    latest: a.version.clone(),
                    patch: a.patch,
                    url: a.url.clone(),
                    by_title: a.by_title,
                }),
                cover,
                mark: note(|n| &n.mark),
                memo: note(|n| &n.memo),
                exe: note(|n| &n.exe),
            }
        })
        .collect()
}
