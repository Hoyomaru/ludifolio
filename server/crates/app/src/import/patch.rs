// 翻訳パッチなどを作品に当てる・元に戻す操作。中身（重ねる場所を決める・置く・戻す）は crates/core の patching.rs。
//   1. 下見（start_patch_look）：アーカイブを作品の横の作業用のフォルダに展開し、何が上書きされるかを調べる。作品には触らない
//   2. 当てる（start_patch_apply）か、やめる（cancel_patch）。どちらでも、展開したものは消す

use super::expand::{Prog, expand_archive, remove_temp};
use super::{Password, SevenZip, TEMP_PREFIX, archive_problem};
use crate::fsx;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::owned::leaf;
use crate::rename::{join, parent, same_or_under};
use crate::server::{ApiError, App};
use crate::settings;
use crate::title::ci_eq;
use crate::updates::BUSY;
use chrono::Local;
use ludifolio_core::patching::{self, PatchPlan};
use ludifolio_core::pathsep::SEP;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::MutexGuard;

/// 下見が済み、当てるのを待っているパッチ
pub struct ReadyPatch {
    id: String,
    name: String,
    /// 選んだアーカイブか、展開したフォルダ
    source: String,
    plan: PatchPlan,
    /// 展開した作業用のフォルダ（フォルダを選んだときはなし）
    temp: Option<String>,
}

impl Drop for ReadyPatch {
    /// 当てた・やめた・別のものを選んだ・Ludifolio を終えた：展開したものはもう要らない
    fn drop(&mut self) {
        if let Some(t) = &self.temp {
            remove_temp(t);
        }
    }
}

fn ready(app: &App) -> MutexGuard<'_, Option<ReadyPatch>> {
    app.patch.lock().unwrap_or_else(|e| e.into_inner())
}

/// パッチを当てる・戻す作品（ゲームフォルダの中のフォルダ）か確かめる
fn check_work(app: &App, path: &str) -> Result<(), ApiError> {
    if app.jobs.is_busy() {
        return Err(ApiError::User(BUSY.into()));
    }
    let s = settings::current(app)?;
    if !fsx::path_under_dirs(path, &s.game_dirs) || !Path::new(path).is_dir() {
        return Err(ApiError::User(
            "ゲームフォルダの中のフォルダの作品だけ、パッチを当てられます。".into(),
        ));
    }
    app.assert_not_playing(&[path.to_string()], "パッチを当てたり戻したりしてください")
}

/// 下見の結果（裏の処理 patch-look の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchLook {
    /// 当てる・やめるときに渡す印
    pub id: String,
    pub name: String,
    /// 上書きするファイルの数と、足すファイルの数
    pub overwrites: usize,
    pub adds: usize,
    /// 重ねる場所（作品のフォルダからの相対パス。作品のフォルダそのものなら空）
    pub place: String,
    /// 上書きするもの（なければ足すもの）の例
    pub examples: Vec<String>,
    /// 使わないファイル（説明書など）の数
    pub left_out: usize,
    /// 上書きしない今のセーブの数
    pub kept_saves: usize,
}

impl JobResult for PatchLook {}

/// パッチ（アーカイブか、展開したフォルダ source）を作品 path に当てたらどうなるかを調べる裏の処理を始める。答えは処理の id
pub fn start_patch_look(app: &App, path: &str, source: &str, password: Password) -> Result<JobId<PatchLook>, ApiError> {
    let path = path.trim_end_matches(SEP).to_string();
    check_work(app, &path)?;
    // 前に下見したものは、もう使わない
    ready(app).take();
    let user = |m: String| ApiError::User(m);
    let source = fsx::full_path(source.trim())
        .filter(|s| Path::new(s).exists())
        .ok_or_else(|| user(format!("見つかりません: {source}")))?
        .trim_end_matches(SEP)
        .to_string();
    let is_archive = Path::new(&source).is_file();
    if is_archive {
        if let Some(why) = archive_problem(&source) {
            return Err(user(why.into()));
        }
    } else if same_or_under(&source, &path) || same_or_under(&path, &source) {
        return Err(user(
            "作品のフォルダの中（やそれを含むフォルダ）は、パッチとして選べません。".into(),
        ));
    }
    app.jobs
        .start_for(
            "patch-look",
            Box::new(move |ctx| {
                let mut p = ReadyPatch {
                    id: crate::web::hex(&crate::web::random_bytes::<6>()),
                    name: leaf(&source).to_string(),
                    source: source.clone(),
                    plan: PatchPlan::default(),
                    temp: None,
                };
                let dir = if is_archive {
                    // 作品と同じドライブに展開する（空きが足りないことを、作品に触る前に知る）
                    let tmp = join(
                        &parent(&path),
                        &format!("{TEMP_PREFIX}{}", Local::now().format("%Y%m%d-%H%M%S-%3f")),
                    );
                    ctx.message("パッチを展開しています…");
                    let mut prog = Prog {
                        ctx: Some(ctx),
                        done: 0,
                        total: 0,
                    };
                    p.temp = Some(tmp.clone());
                    expand_archive(&source, &tmp, &mut prog, &SevenZip::Auto, password.as_str())?;
                    tmp
                } else {
                    source
                };
                ctx.check_cancel()?;
                ctx.message("当てる場所を調べています…");
                p.plan = patching::plan_patch(&dir, &path).map_err(JobError::User)?;
                ctx.check_cancel()?;
                ctx.keep(p);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish_look(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let p = *payload
        .and_then(|p| p.0.downcast::<ReadyPatch>().ok())
        .ok_or_else(|| ApiError::Bug("パッチの下見の結果がありません".into()))?;
    let overwrites = p.plan.overwrites();
    let look = PatchLook {
        id: p.id.clone(),
        name: p.name.clone(),
        overwrites,
        adds: p.plan.files.len() - overwrites,
        place: p.plan.place.clone(),
        examples: p
            .plan
            .files
            .iter()
            .filter(|f| f.had == (overwrites > 0))
            .take(3)
            .map(|f| f.to.clone())
            .collect(),
        left_out: p.plan.left_out,
        kept_saves: p.plan.kept_saves,
    };
    *ready(app) = Some(p);
    Ok(look.into_value())
}

/// 下見したパッチ（id）を当てずにやめる
pub fn cancel_patch(app: &App, id: &str) -> Result<(), ApiError> {
    let mut r = ready(app);
    if r.as_ref().is_some_and(|p| p.id == id) {
        r.take();
    }
    Ok(())
}

/// 当てるのを待っているパッチがあれば捨てる（Ludifolio を終えるとき）
pub fn discard_patch(app: &App) {
    ready(app).take();
}

/// 当てた結果（裏の処理 patch-apply の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchDone {
    pub name: String,
    pub overwritten: usize,
    pub added: usize,
}

impl JobResult for PatchDone {}

/// 下見したパッチ（id）を当てる裏の処理を始める。答えは処理の id
pub fn start_patch_apply(app: &App, id: &str) -> Result<JobId<PatchDone>, ApiError> {
    let target = ready(app)
        .as_ref()
        .filter(|p| p.id == id)
        .map(|p| p.plan.target.clone())
        .ok_or_else(|| ApiError::User("下見が古くなっています。もう一度パッチを選んでください。".into()))?;
    check_work(app, &target)?;
    let p = ready(app).take().expect("上で見た");
    let dir = app.paths.patch_backups.clone();
    app.jobs
        .start_for(
            "patch-apply",
            Box::new(move |ctx| {
                ctx.message("パッチを当てています…");
                let total = p.plan.files.len() as i64;
                let r = patching::apply_patch(&p.plan, &p.name, &dir, &mut |i| {
                    ctx.progress(i as i64, total);
                    !ctx.cancelled()
                })?;
                ctx.keep((
                    p.plan.target.clone(),
                    p.source.clone(),
                    PatchDone {
                        name: p.name.clone(),
                        overwritten: r.overwritten,
                        added: r.added,
                    },
                ));
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish_apply(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let (target, source, r) = *payload
        .and_then(|p| p.0.downcast::<(String, String, PatchDone)>().ok())
        .ok_or_else(|| ApiError::Bug("パッチを当てた結果がありません".into()))?;
    rescan(app, &target);
    crate::arrivals::mark_done(app, &source);
    Ok(r.into_value())
}

/// 大きさが変わったので、ライブラリの行を数え直す
fn rescan(app: &App, target: &str) {
    crate::library::update_after_changes(app, &[], &[], &[target.to_string()]);
}

/// 作品に当ててあるパッチ
#[derive(Debug, Clone, PartialEq)]
pub struct PatchView {
    pub id: String,
    pub name: String,
    /// 当てた日時
    pub at: String,
    pub overwritten: usize,
    pub added: usize,
    /// 途中で止まったもの（元に戻すと直る）
    pub unfinished: bool,
}

/// 作品 path に当ててあるパッチ（新しい順）
pub fn patches_view(app: &App, path: &str) -> Vec<PatchView> {
    let path = path.trim_end_matches(SEP);
    patching::applied_patches(&app.paths.patch_backups, &app.paths.rename_logs)
        .into_iter()
        .filter(|p| ci_eq(p.target.trim_end_matches(SEP), path))
        .map(|p| PatchView {
            id: p.id,
            name: p.name,
            at: p.at.map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string()).unwrap_or_default(),
            overwritten: p.overwritten,
            added: p.added,
            unfinished: p.unfinished,
        })
        .collect()
}

/// 元に戻した結果（裏の処理 patch-undo の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchReverted {
    pub files: usize,
    /// 戻さなかったもの（「相対パス：理由」。10 個まで）と、その数
    pub left: Vec<String>,
    pub left_count: usize,
    /// 元のファイルの退避を残した場所（全部戻せたときは空）
    pub backup_dir: String,
}

impl JobResult for PatchReverted {}

/// 作品 path に当てたパッチ（id）を元に戻す裏の処理を始める。答えは処理の id
pub fn start_patch_undo(app: &App, path: &str, id: &str) -> Result<JobId<PatchReverted>, ApiError> {
    check_work(app, path)?;
    if !patches_view(app, path).iter().any(|p| p.id == id) {
        return Err(ApiError::User("この作品に当てたパッチの記録が見つかりません。".into()));
    }
    let (dir, logs, id) = (app.paths.patch_backups.clone(), app.paths.rename_logs.clone(), id.to_string());
    app.jobs
        .start_for(
            "patch-undo",
            Box::new(move |ctx| {
                ctx.message("パッチを当てる前に戻しています…");
                let r = patching::undo_patch(&dir, &logs, &id).map_err(JobError::User)?;
                ctx.keep(r);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish_undo(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let r = *payload
        .and_then(|p| p.0.downcast::<patching::PatchUndone>().ok())
        .ok_or_else(|| ApiError::Bug("パッチを戻した結果がありません".into()))?;
    rescan(app, &r.target);
    Ok(PatchReverted {
        files: r.files,
        left_count: r.left.len(),
        left: r.left.iter().take(10).map(|(f, why)| format!("{f}：{why}")).collect(),
        backup_dir: r.backup_dir,
    }
    .into_value())
}

pub(super) fn register_finishers(app: &mut App) {
    app.finisher("patch-look", finish_look);
    app.finisher("patch-apply", finish_apply);
    app.finisher("patch-undo", finish_undo);
}
