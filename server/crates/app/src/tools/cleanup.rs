// 道具の操作のうち、ライブラリで選んだ作品を片付ける（セーブを退避してから、ごみ箱へ）。中身は crates/core の dedupe/cleanup.rs

use super::{DeleteFailure, assert_not_busy};
use crate::changes::{FolderChanges, after_folder_changes};
use crate::dedupe::{self, DedupeItem, RemoveResult};
use crate::fsx;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::library;
use crate::server::{ApiError, App};
use crate::settings;
use crate::title::ci_eq;
use ludifolio_core::pathsep::SEP;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// 片付ける作品の下見（何も変えない）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemovePreview {
    pub paths: Vec<String>,
    /// 空く容量（わかる分だけ。バイト）
    pub bytes: i64,
    /// セーブのある作品の数
    pub with_saves: usize,
    /// ごみ箱が使えない場所にあり、消すと元に戻せないもの（パス）
    pub hard: Vec<String>,
}

/// 選んだもの（paths）を、ライブラリの目録と照らして品にする。目録にない・ゲームフォルダの外のものがあれば断る
fn items(app: &App, paths: &[String]) -> Result<Vec<DedupeItem>, ApiError> {
    if paths.is_empty() {
        return Err(ApiError::User("片付ける作品にチェックを入れてください。".into()));
    }
    let s = settings::current(app)?;
    let cat = library::read_catalog(&app.paths.library)?;
    paths
        .iter()
        .map(|p| {
            let it = cat
                .items
                .iter()
                .find(|i| ci_eq(i.path.trim_end_matches(SEP), p.trim_end_matches(SEP)))
                .filter(|i| fsx::path_under_dirs(&i.path, &s.game_dirs))
                .ok_or_else(|| ApiError::User("ライブラリにない作品が選ばれています。集め直してから、もう一度選んでください。".into()))?;
            Ok(DedupeItem {
                size: it.size,
                ..DedupeItem::new(&it.path, it.is_archive)
            })
        })
        .collect()
}

pub fn preview_remove_works(app: &App, paths: &[String]) -> Result<RemovePreview, ApiError> {
    let list = items(app, paths)?;
    let cat = library::read_catalog(&app.paths.library)?;
    let has_saves = |p: &str| cat.items.iter().any(|i| ci_eq(&i.path, p) && i.saves.is_some());
    Ok(RemovePreview {
        bytes: list.iter().map(|i| i.size.max(0)).sum(),
        with_saves: list.iter().filter(|i| has_saves(&i.path)).count(),
        hard: list.iter().filter(|i| !i.can_recycle).map(|i| i.path.clone()).collect(),
        paths: list.into_iter().map(|i| i.path).collect(),
    })
}

/// 片付けた結果（裏の処理 remove-works の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorksRemoved {
    pub done: usize,
    pub freed: i64,
    pub failed: Vec<DeleteFailure>,
    pub saves_backed_up: usize,
    pub save_backup_dir: String,
    pub notes: Vec<String>,
}

impl JobResult for WorksRemoved {}

/// 選んだ作品を片付ける裏の処理を始める。hard：ごみ箱が使えないものも消す（偽なら残す）。答えは処理の id
pub fn start_remove_works(app: &App, paths: &[String], hard: bool) -> Result<JobId<WorksRemoved>, ApiError> {
    assert_not_busy(app)?;
    let mut list = items(app, paths)?;
    list.retain(|i| hard || i.can_recycle);
    if list.is_empty() {
        return Err(ApiError::User(
            "消すものがありません（どれも、ごみ箱が使えない場所にあります）。".into(),
        ));
    }
    let picked: Vec<String> = list.iter().map(|i| i.path.clone()).collect();
    app.assert_not_playing(&picked, "片付けてください")?;
    let no_recycle = app.args.no_recycle;
    let (log_dir, links, save_dir) = (
        app.paths.rename_logs.clone(),
        app.paths.links.clone(),
        app.paths.save_backups.clone(),
    );
    app.jobs
        .start_for(
            "remove-works",
            Box::new(move |ctx| {
                ctx.message("片付けています…");
                let remover: &dedupe::Remover = if no_recycle {
                    &dedupe::no_recycle_remove
                } else {
                    &dedupe::default_remove
                };
                let total = list.len() as i64;
                let r = dedupe::remove_works(&list, &log_dir, Some(&links), remover, &save_dir, &mut |n| {
                    ctx.progress(n as i64, total);
                    !ctx.cancelled()
                })
                .map_err(|e| JobError::User(format!("消した記録を書けないので、始めませんでした（{}）。", fsx::error_text(&e))))?;
                ctx.keep(r);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let r = *payload
        .and_then(|p| p.0.downcast::<RemoveResult>().ok())
        .ok_or_else(|| ApiError::Bug("片付けた結果がありません".into()))?;
    let mut notes = r.notes;
    if !r.removed.is_empty() {
        let removed: Vec<(String, String)> = r.removed.iter().map(|p| (p.clone(), String::new())).collect();
        notes.extend(after_folder_changes(
            app,
            &FolderChanges {
                removed: &removed,
                ..Default::default()
            },
        ));
    }
    Ok(WorksRemoved {
        done: r.removed.iter().filter(|p| !Path::new(p).exists()).count(),
        freed: r.freed,
        failed: r.failed.into_iter().map(|(name, reason)| DeleteFailure { name, reason }).collect(),
        saves_backed_up: r.saves_backed_up,
        save_backup_dir: r.save_backup_dir,
        notes,
    }
    .into_value())
}

pub(super) fn register_finishers(app: &mut App) {
    app.finisher("remove-works", finish);
}
