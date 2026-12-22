// ブックマークのバックアップ：一覧（/api/backups）・戻す（裏の処理「restore」）・置き場を開く。
// Edge のブックマークは、Edge が全部終わるのを待ってから戻す（edge_restore.rs）

use super::resolve_target;
use crate::bookmark_file;
use crate::check;
use crate::fsx;
use crate::jobs::{JobCtx, JobError, JobId, JobResult};
use crate::server::{ApiError, App};
use crate::settings::{self, is_bookmarks_file};
use crate::title::{ci_eq, ci_regex};
use crate::values::ps_sort;
use chrono::{Local, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static BACKUP_AT_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(\d{8})-(\d{6})(?:-(\d+))?").unwrap());
static BACKUP_BROWSER_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^Bookmarks-([^-]+)-").unwrap());
static BACKUP_FROM_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| ci_regex(r"^bookmarks-(edge|chrome)-"));

/// ブックマークの画面に渡すもの（GET /api/backups の中身）
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupsView {
    /// バックアップ（新しい順）
    pub items: Vec<BackupView>,
    /// 書き込み先・戻し先にできるブックマークのファイル
    pub targets: Vec<String>,
    pub dir: String,
}

/// バックアップ 1 つ
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupView {
    pub name: String,
    pub at: String,
    /// 名前の頭のブラウザ（Edge・Chrome。わからなければ空）
    pub browser: String,
    pub size: u64,
}

/// バックアップの一覧と、書き込み先
pub fn backups(app: &App) -> Result<BackupsView, ApiError> {
    let dir = &app.paths.backups;
    let dir_s = dir.to_string_lossy().into_owned();
    // （日時, 同じ秒の何本目か, 中身）。同じ秒に取った分は、名前の後ろの -2・-3 … で後先を決める（読んだ順まかせにしない）
    let mut list: Vec<(String, u32, BackupView)> = Vec::new();
    if dir.exists() {
        for name in platform::sys::find_names(&dir_s, "Bookmarks-*", false) {
            if name.to_lowercase().ends_with(".tmp") {
                continue;
            }
            let meta = std::fs::metadata(dir.join(&name)).ok();
            // 日時は名前から（コピーしたファイルの更新日時は元のファイルのままなので）
            let cap = BACKUP_AT_RE.captures(&name);
            let seq = cap
                .as_ref()
                .and_then(|m| m.get(3))
                .and_then(|n| n.as_str().parse().ok())
                .unwrap_or(1);
            let at = match cap {
                Some(m) => NaiveDateTime::parse_from_str(&format!("{}{}", &m[1], &m[2]), "%Y%m%d%H%M%S")
                    .map_err(|e| ApiError::Bug(format!("バックアップの名前の日時を読めません（{name}）: {e}")))?
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string(),
                None => meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .map(|t| chrono::DateTime::<Local>::from(t).format("%Y-%m-%dT%H:%M:%S").to_string())
                    .unwrap_or_default(),
            };
            let browser = BACKUP_BROWSER_RE.captures(&name).map(|m| m[1].to_string()).unwrap_or_default();
            let size = meta.map_or(0, |m| m.len());
            list.push((at.clone(), seq, BackupView { name, at, browser, size }));
        }
        ps_sort(&mut list, &|a, b| {
            platform::sys::compare_culture_ignore_case(&b.0, &a.0).then(b.1.cmp(&a.1))
        });
    }
    let items = list.into_iter().map(|(_, _, v)| v).collect();
    let targets = check::bookmark_sources(&settings::current(app)?);
    Ok(BackupsView {
        items,
        targets,
        dir: dir_s,
    })
}

/// バックアップ（の名前）を、その戻し先に戻してよいか（Test-BackupFitsTarget）。名前の頭のブラウザと戻し先のブラウザが、
/// どちらもわかっていて違えば偽（Chrome のバックアップで Edge のブックマークを上書きしないように）
fn backup_fits_target(name: &str, target: &str) -> Option<String> {
    let from = crate::title::ci_capture1(&BACKUP_FROM_RE, name)?;
    let to = bookmark_file::browser_tag(Path::new(target));
    if to == "Other" || ci_eq(to, &from) {
        None
    } else {
        Some(name["Bookmarks-".len().."Bookmarks-".len() + from.len()].to_string())
    }
}

/// バックアップから戻した答え（裏の処理「restore」の結果）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Restored {
    /// 戻した（before：戻す前の分のバックアップの名前）
    Done { file: String, before: String },
    /// ブラウザが起動中なので戻さなかった（Edge でないとき）
    BrowserRunning { file: String, browsers: Vec<String> },
    /// minutes 分たっても Edge が終わらなかったので戻さなかった
    TimedOut { file: String, minutes: u64 },
}

impl JobResult for Restored {}

/// 戻す処理（裏の処理「restore」）が動いているか（Edge が終わるのを待っている間など。窓を閉じる前に確かめる）
pub fn restore_running(app: &App) -> bool {
    app.jobs.current().is_some_and(|j| j.kind == RESTORE_KIND)
}

const RESTORE_KIND: &str = "restore";

/// バックアップ（name）で、ブックマークのファイル（target。1 つなら空でよい）を上書きする裏の処理を始める。答えは処理の id。
/// Edge のブックマークは、Edge が全部終わるのを待ってから戻す（edge_restore。待つ間はほかの処理を始められない）。
/// ほかのブラウザは、起動中なら戻さない（BrowserRunning）
pub fn restore(app: &App, name: &str, target: &str) -> Result<JobId<Restored>, ApiError> {
    let src = app.paths.backups.join(name);
    let src_s = src.to_string_lossy().into_owned();
    let backups_s = app.paths.backups.to_string_lossy().into_owned();
    if name.is_empty() || name.contains(['\\', '/']) || !fsx::path_under_dirs(&src_s, std::slice::from_ref(&backups_s)) || !src.is_file() {
        return Err(ApiError::User("そのバックアップは見つかりません。".into()));
    }
    if !is_bookmarks_file(&src) {
        return Err(ApiError::User("このファイルはブックマークのバックアップではないようです。".into()));
    }
    let target = resolve_target(app, target)?;
    if let Some(from) = backup_fits_target(name, &target) {
        let to = bookmark_file::browser_tag(Path::new(&target));
        return Err(ApiError::User(format!(
            "このバックアップは {from} のブックマークなので、{to} には戻しません。戻し先を選び直してください。"
        )));
    }
    let tp = PathBuf::from(&target);
    if bookmark_file::is_synced(&tp) {
        return Err(ApiError::User("同期がオンなので戻せません（ファイルを戻しても、同期で今の状態に戻されます）。Edge の「お気に入り」→「削除したお気に入りの復元」を使うか、同期をオフにしてから使ってください。".into()));
    }
    let edge = !bookmark_file::edge_profile_dir(&target).is_empty();
    let wait = app.edge_wait.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let skip_check = app.args.skip_browser_check;
    let backup_dir = app.paths.backups.clone();
    let body = move |ctx: &JobCtx| -> Result<Restored, JobError> {
        if edge {
            return crate::edge_restore::wait_and_restore(ctx, &src, &tp, &backup_dir, &wait);
        }
        let running = if skip_check {
            Vec::new()
        } else {
            bookmark_file::running_browsers(&tp)
        };
        if !running.is_empty() {
            return Ok(Restored::BrowserRunning {
                file: target,
                browsers: running,
            });
        }
        let before = bookmark_file::backup_file(&tp, &backup_dir, "before-restore")
            .map_err(|e| JobError::User(format!("ブックマークのバックアップを取れません: {e}")))?;
        fsx::replace_with_copy(&src, &tp).map_err(|e| {
            JobError::User(format!(
                "バックアップを戻せません（ブックマークは前のままです）: {}",
                fsx::error_text(&e)
            ))
        })?;
        let before = before.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Restored::Done { file: target, before })
    };
    app.jobs
        .start_for(RESTORE_KIND, Box::new(move |ctx| body(ctx).map(JobResult::into_value)))
        .map_err(ApiError::User)
}

/// ブックマークのバックアップの置き場をエクスプローラーで開く
pub fn open_backups(app: &App) -> Result<(), ApiError> {
    std::fs::create_dir_all(&app.paths.backups).map_err(|e| ApiError::Bug(fsx::error_text(&e)))?;
    platform::sys::shell_open("explorer.exe", Some(&format!("\"{}\"", app.paths.backups.display())));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_names_and_targets() {
        let edge = r"C:\u\AppData\Local\Microsoft\Edge\User Data\Default\Bookmarks";
        let chrome = r"C:\u\AppData\Local\Google\Chrome\User Data\Default\Bookmarks";
        assert_eq!(
            backup_fits_target("Bookmarks-Chrome-20260101-000000", edge).as_deref(),
            Some("Chrome")
        );
        assert_eq!(
            backup_fits_target("bookmarks-edge-20260101-000000", chrome).as_deref(),
            Some("edge")
        );
        assert!(backup_fits_target("Bookmarks-Edge-20260101-000000", edge).is_none());
        assert!(backup_fits_target("Bookmarks-Other-20260101-000000", edge).is_none());
        assert!(backup_fits_target("Bookmarks-Chrome-1", r"C:\x\Bookmarks").is_none());
    }
}
