// 設定（settings.json。v3 までは owned-gui-settings.json）と、ブラウザのブックマーク（owned-web-routes.ps1 の設定の道順から、
// owned-core.ps1 の Find-BrowserBookmarks・Get-BookmarkFolderPaths・Test-BookmarksFile）
// 中身（App を使わない所）は crates/core の settings.rs にある。ここは App を使う所だけ

pub use ludifolio_core::settings::*;

use crate::fsx;
use crate::server::{ApiError, App};
use crate::title::ci_eq;
use crate::values::set_ci;
use ludifolio_core::pathsep::SEP;
use serde_json::{Map, Value, json};
use std::path::Path;

/// ファイルの中身（知らない項目も残すため、読んだままの形）。ないときは初回の形（見つかったブラウザのブックマークを 1 つ）。
/// 壊れているときも、横に写しを残して初回の形で続ける（画面から設定し直せるように。写しは帯で知らせる）。読めなければ Err
fn read_raw(app: &App) -> Result<Value, ApiError> {
    if let Some(v) = read_saved(&app.paths.settings)? {
        return Ok(v);
    }
    let first: Vec<String> = find_browser_bookmarks().into_iter().take(1).map(|b| b.path).collect();
    Ok(json!({ "Sources": first, "GameDirs": [], "Depth": 2, "Threshold": 0.6, "BookmarkFolder": "", "ExtensionReady": false }))
}

/// 今の設定（画面の操作と裏の処理の両方から使う）
pub fn current(app: &App) -> Result<Settings, ApiError> {
    to_dto(&read_raw(app)?)
}

/// 設定の変える所（None は変えない）
#[derive(Debug, Clone, Default)]
pub struct SettingsPatch {
    pub sources: Option<Vec<String>>,
    pub game_dirs: Option<Vec<String>>,
    pub arrival_dirs: Option<Vec<String>>,
    pub depth: Option<i32>,
    pub threshold: Option<f64>,
    pub bookmark_folder: Option<String>,
    pub extension_ready: Option<bool>,
    pub playnite_info: Option<bool>,
    pub dlsite_news: Option<bool>,
    pub auto_saves: Option<bool>,
}

fn depth_error() -> ApiError {
    let (lo, hi) = DEPTH_RANGE;
    ApiError::User(format!("見る深さは {lo}〜{hi} で入れてください"))
}

fn threshold_error() -> ApiError {
    let (lo, hi) = THRESHOLD_RANGE;
    ApiError::User(format!("判定の厳しさは {lo}〜{hi} で入れてください"))
}

/// 設定を変えて保存する。答えは保存したあとの設定
pub fn update(app: &App, p: &SettingsPatch) -> Result<Settings, ApiError> {
    let mut raw = read_raw(app)?;
    if !raw.is_object() {
        raw = Value::Object(Map::new());
    }
    let o = raw.as_object_mut().expect("上で object にした");
    if let Some(d) = p.depth {
        let (lo, hi) = DEPTH_RANGE;
        if !(lo..=hi).contains(&d) {
            return Err(depth_error());
        }
        set_ci(o, "Depth", json!(d));
    }
    if let Some(t) = p.threshold {
        let (lo, hi) = THRESHOLD_RANGE;
        if !(lo..=hi).contains(&t) {
            return Err(threshold_error());
        }
        // [Math]::Round($t, 2)（.NET は 100 倍して偶数への丸め）
        set_ci(o, "Threshold", json!((t * 100.0).round_ties_even() / 100.0));
    }
    if let Some(v) = &p.sources {
        set_ci(o, "Sources", json!(rooted(clean_list(&json!(v)), "気になるリストのファイル")?));
    }
    if let Some(v) = &p.game_dirs {
        set_ci(o, "GameDirs", json!(rooted(clean_list(&json!(v)), "ゲームフォルダ")?));
    }
    if let Some(v) = &p.arrival_dirs {
        let list = rooted(clean_list(&json!(v)), "落とし先")?;
        // ゲームフォルダの中のアーカイブは、持っている作品（届いたものではない）
        let games = to_dto(&Value::Object(o.clone()))?.game_dirs;
        let same = |a: &str, b: &str| ci_eq(a.trim_end_matches(SEP), b.trim_end_matches(SEP));
        if let Some(d) = list.iter().find(|d| games.iter().any(|g| same(g, d))) {
            return Err(ApiError::User(format!(
                "ゲームフォルダそのものは、落とし先に選べません（{d}）。落としたアーカイブを置く、別のフォルダを選んでください。"
            )));
        }
        set_ci(o, "ArrivalDirs", json!(list));
    }
    if let Some(v) = &p.bookmark_folder {
        set_ci(o, "BookmarkFolder", json!(v));
    }
    if let Some(v) = p.extension_ready {
        set_ci(o, "ExtensionReady", json!(v));
    }
    if let Some(v) = p.playnite_info {
        set_ci(o, "PlayniteInfo", json!(v));
    }
    if let Some(v) = p.dlsite_news {
        set_ci(o, "DlsiteNews", json!(v));
    }
    if let Some(v) = p.auto_saves {
        set_ci(o, "AutoSaves", json!(v));
    }
    let text = serde_json::to_string_pretty(&raw).map_err(|e| ApiError::Bug(e.to_string()))?;
    fsx::write_text_safely(&app.paths.settings, &text).map_err(|e| ApiError::Bug(format!("設定を保存できません: {e}")))?;
    to_dto(&raw)
}

/// ブラウザのブックマークのファイルの中のフォルダ（「バー/フォルダ」の形）。ブラウザのブックマークでなければ空
pub fn bookmark_folders(source: &str) -> Result<Vec<String>, ApiError> {
    let p = Path::new(source);
    if source.is_empty() || !p.is_file() {
        return Err(ApiError::User("そのブックマークのファイルが見つかりません".into()));
    }
    if !is_bookmarks_file(p) {
        return Ok(Vec::new());
    }
    bookmark_folder_paths(p).map_err(ApiError::Bug)
}
