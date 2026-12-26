// 道具の操作のうち、今のセーブを退避する・退避したセーブを戻す。中身（一覧・計画・入れ替え）は crates/core の dedupe/restore.rs

use super::assert_not_busy;
use crate::dedupe::{self, AutoBackup, RestorePlan, Restored};
use crate::fsx;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::library::{library_key, read_catalog};
use crate::owned::leaf;
use crate::playtime;
use crate::server::{ApiError, App, Paths};
use crate::settings;
use crate::title::ci_eq;
use chrono::{DateTime, Local};
use ludifolio_core::pathsep::SEP;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::time::SystemTime;

/// 退避したセーブの 1 つ
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveBackupView {
    pub id: String,
    /// 退避した日時
    pub at: String,
    pub name: String,
    pub count: usize,
    pub bytes: u64,
    /// 最後に書いた日時
    pub latest: String,
    /// 戻す前に退避したもの
    pub before_restore: bool,
    /// 自分で退避したもの
    pub by_hand: bool,
    /// 遊び終わったときに、自動で退避したもの
    pub auto: bool,
    /// 戻す先の候補（わからなければ空）
    pub target: String,
}

/// 退避したセーブの一覧（新しい順）
pub fn save_backups_view(app: &App) -> Vec<SaveBackupView> {
    dedupe::save_backups(&app.paths.save_backups, &app.paths.rename_logs)
        .into_iter()
        .map(|b| SaveBackupView {
            at: b.at.map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string()).unwrap_or_default(),
            name: b.name,
            count: b.saves.count,
            bytes: b.saves.bytes,
            latest: b.saves.latest_text(),
            before_restore: b.before_restore,
            by_hand: b.by_hand,
            auto: b.auto,
            target: b.target.unwrap_or_default(),
            id: b.id,
        })
        .collect()
}

/// 作品の、ゲームのフォルダの外の保存先と、今そこにあるセーブ
#[derive(Debug, Clone, PartialEq)]
pub struct OutsideView {
    pub engine: &'static str,
    pub dir: String,
    /// Unity の PlayerPrefs があれば、レジストリの場所
    pub registry: Option<String>,
    /// セーブの数と、最後に書いた日時（まだなければ 0 と空）
    pub count: usize,
    pub latest: String,
}

/// 作品（フォルダ path）の、ゲームのフォルダの外の保存先。エンジンの決まりから割り出せなければ None
pub fn outside_view(app: &App, path: &str) -> Option<OutsideView> {
    let o = dedupe::outside_saves(path, &app.paths.user_dirs)?;
    let (count, _, latest) = o.totals().unwrap_or_default();
    Some(OutsideView {
        engine: o.engine,
        count,
        latest: latest.map(time_text).unwrap_or_default(),
        registry: o.prefs_in_use().map(|p| registry_text(&p.key)),
        dir: o.dir,
    })
}

fn time_text(t: SystemTime) -> String {
    DateTime::<Local>::from(t).format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// レジストリの鍵を、画面に出す形にする
fn registry_text(key: &str) -> String {
    format!(r"レジストリの HKEY_CURRENT_USER\{key}")
}

/// 今のセーブを退避した結果（裏の処理 backup-saves の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavesBackedUp {
    /// 作品のフォルダの名前
    pub name: String,
    pub files: usize,
    /// そのうち、ゲームのフォルダの外（AppData）のもの
    pub outside: usize,
    pub backup_dir: String,
}

impl JobResult for SavesBackedUp {}

/// 作品（ゲームフォルダの中のフォルダ path）の今のセーブを退避する裏の処理を始める。答えは処理の id
pub fn start_backup_saves(app: &App, path: &str) -> Result<JobId<SavesBackedUp>, ApiError> {
    assert_not_busy(app)?;
    let s = settings::current(app)?;
    if !fsx::path_under_dirs(path, &s.game_dirs) || !Path::new(path).is_dir() {
        return Err(ApiError::User(
            "ゲームフォルダの中のフォルダの作品だけ、セーブを退避できます。".into(),
        ));
    }
    let path = path.to_string();
    // 書いている途中のセーブを写さないように
    app.assert_not_playing(std::slice::from_ref(&path), "セーブを退避してください")?;
    let (save_dir, log_dir) = (app.paths.save_backups.clone(), app.paths.rename_logs.clone());
    let user_dirs = app.paths.user_dirs.clone();
    app.jobs
        .start_for(
            "backup-saves",
            Box::new(move |ctx| {
                ctx.message("セーブを退避しています…");
                let r = dedupe::backup_saves(&path, &user_dirs, &save_dir, &log_dir)?;
                Ok(SavesBackedUp {
                    name: leaf(path.trim_end_matches(SEP)).to_string(),
                    files: r.files,
                    outside: r.outside,
                    backup_dir: r.backup_dir,
                }
                .into_value())
            }),
        )
        .map_err(ApiError::User)
}

/// 遊び終わった作品（フォルダ path）のセーブを、前の退避から変わっていれば退避する。設定で切ってあれば何もしない。
/// 画面には何も出さず、できなかったわけは記録に書く。答えは、退避したか
pub fn auto_backup(paths: &Paths, path: &str) -> bool {
    let on = settings::read_saved(&paths.settings)
        .ok()
        .and_then(|raw| settings::to_dto(&raw.unwrap_or_default()).ok())
        .is_some_and(|s| s.auto_saves);
    if !on {
        return false;
    }
    let log = |why: &str| fsx::write_log(&paths.data_dir, &format!("遊び終わったセーブを退避していません：{path}\n{why}"));
    match dedupe::auto_backup_saves(path, &paths.user_dirs, &paths.save_backups, &paths.rename_logs) {
        Ok(AutoBackup::Saved(_)) => return true,
        Ok(AutoBackup::Same | AutoBackup::Nothing) => {}
        Ok(AutoBackup::TooBig(bytes)) => log(&format!(
            "セーブらしいものが {} MB あります（自動で退避するのは {} MB まで。ライブラリで作品を押すと出る「セーブを退避・戻す…」では退避できます）",
            bytes >> 20,
            dedupe::AUTO_MAX_BYTES >> 20
        )),
        Err(JobError::User(m) | JobError::Bug(m)) => log(&m),
        Err(JobError::Cancelled) => {}
    }
    false
}

/// 起動の引数 -BackupSaves（Playnite のプラグインが、ゲームが終わったときに呼ぶ）。窓も待ち受けもなしで退避する。
/// 触るのは退避先と記録に新しいファイルを足すところだけなので、Ludifolio が動いていても困らない
pub fn backup_after_play(paths: &Paths, path: &str) {
    let path = path.trim_end_matches(SEP);
    let known =
        read_catalog(&paths.library).is_ok_and(|c| c.items.iter().any(|i| !i.is_archive && ci_eq(i.path.trim_end_matches(SEP), path)));
    if !known {
        return fsx::write_log(&paths.data_dir, &format!("ライブラリにない作品のセーブは退避しません：{path}"));
    }
    // まだ動いている（ランチャーだけが終わった）なら、書いている途中のセーブを写さない
    let procs = platform::sys::process_snapshot().unwrap_or_default();
    if playtime::works_running(&[path.to_string()], &procs).is_empty() {
        auto_backup(paths, path);
    }
}

/// 戻す前の下見（変えない）
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePreview {
    pub target: String,
    /// 戻すファイルの数
    pub count: usize,
    /// 戻す場所の例（戻す先のフォルダからの相対パス）
    pub place: String,
    /// 戻す先に今あるセーブの数と、最後に書いた日時（なければ 0 と空）
    pub now_count: usize,
    pub now_latest: String,
    /// 一緒に入れ替える、ゲームのフォルダの外の場所（AppData とレジストリ）
    pub outside: Vec<String>,
    /// outside を使う、ほかの作品の名前（戻すと、そちらのセーブも入れ替わる）
    pub shared: Vec<String>,
    /// 退避には入っていない、ゲームのフォルダの外のセーブが今ある（そのまま残る）
    pub outside_left: bool,
}

fn plan(app: &App, id: &str, target: &str) -> Result<RestorePlan, ApiError> {
    dedupe::restore_plan(&app.paths.save_backups, &app.paths.rename_logs, &app.paths.user_dirs, id, target).map_err(ApiError::User)
}

pub fn preview_restore_saves(app: &App, id: &str, target: &str) -> Result<RestorePreview, ApiError> {
    let p = plan(app, id, target)?;
    let now = || p.parts.iter().filter_map(|x| x.now.as_ref());
    let prefs_now = p.prefs.as_ref().map(|x| &x.now).filter(|x| !x.values.is_empty());
    let latest = now().map(|s| s.latest).chain(prefs_now.map(|x| x.modified)).max().flatten();
    let files = p.parts.iter().find(|x| !x.at.is_empty());
    let outside: Vec<String> = files
        .map(|x| x.root.clone())
        .into_iter()
        .chain(p.prefs.as_ref().map(|x| registry_text(&x.now.key)))
        .collect();
    Ok(RestorePreview {
        count: p.parts.iter().map(|x| x.to.len()).sum::<usize>() + usize::from(p.prefs.is_some()),
        place: p.parts.first().and_then(|x| x.to.first()).cloned().unwrap_or_default(),
        now_count: now().map(|s| s.count).sum::<usize>() + usize::from(prefs_now.is_some()),
        now_latest: latest.map(time_text).unwrap_or_default(),
        shared: if outside.is_empty() {
            Vec::new()
        } else {
            let at = files.map(|x| x.at.clone());
            let at = at.or_else(|| dedupe::place_of(&p.target, &app.paths.user_dirs).map(|x| x.at));
            at.map_or(Ok(Vec::new()), |at| works_sharing(app, &at, &p.target))?
        },
        outside,
        outside_left: p.outside_left,
        target: p.target,
    })
}

/// ゲームのフォルダの外の場所 at を使う、target のほかの作品の名前（目録から。同じ番号のものは同じ作品とみなす）
fn works_sharing(app: &App, at: &str, target: &str) -> Result<Vec<String>, ApiError> {
    let items = read_catalog(&app.paths.library)?.items;
    let mine = items.iter().find(|i| ci_eq(&i.path, target));
    let my_key = mine.map_or_else(|| library_key("", target), |i| library_key(&i.code, &i.path));
    Ok(items
        .iter()
        .filter(|i| i.outside.as_ref().is_some_and(|o| ci_eq(&o.at, at)))
        .filter(|i| !ci_eq(&library_key(&i.code, &i.path), &my_key))
        .map(|i| i.name.clone())
        .collect())
}

/// 退避したセーブを戻した結果（裏の処理 restore-saves の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavesRestored {
    /// 戻した先のフォルダの名前
    pub name: String,
    pub files: usize,
    /// 戻す前のセーブの退避先（なかったときは空）
    pub backup_dir: String,
}

impl JobResult for SavesRestored {}

/// 退避したセーブを戻す裏の処理を始める。今のセーブは退避してから入れ替える。答えは処理の id
pub fn start_restore_saves(app: &App, id: &str, target: &str) -> Result<JobId<SavesRestored>, ApiError> {
    assert_not_busy(app)?;
    let p = plan(app, id, target)?;
    app.assert_not_playing(std::slice::from_ref(&p.target), "セーブを戻してください")?;
    let (save_dir, log_dir) = (app.paths.save_backups.clone(), app.paths.rename_logs.clone());
    app.jobs
        .start_for(
            "restore-saves",
            Box::new(move |ctx| {
                ctx.message("セーブを戻しています…");
                let r = dedupe::restore_saves(&p, &save_dir, &log_dir, &|| ctx.cancelled())?;
                ctx.keep((p.target.clone(), r));
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let (target, r) = *payload
        .and_then(|p| p.0.downcast::<(String, Restored)>().ok())
        .ok_or_else(|| ApiError::Bug("セーブを戻した結果がありません".into()))?;
    // ライブラリの目録のセーブの数を数え直す
    crate::library::update_after_changes(app, &[], &[], std::slice::from_ref(&target));
    Ok(SavesRestored {
        name: leaf(&target).to_string(),
        files: r.files,
        backup_dir: r.backup_dir,
    }
    .into_value())
}

pub(super) fn register_finishers(app: &mut App) {
    app.finisher("restore-saves", finish);
}
