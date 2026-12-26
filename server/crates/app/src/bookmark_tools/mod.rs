// ブックマークを書き換える操作（owned-web-tools.ps1 の後半から）：まとめて追加（/api/bulk-add/*）・AS で見つかった作品をまとめる（/api/as-move/*）・
// バックアップから戻す（/api/backups/*）。下見はサーバーのメモリに持つ（起動し直したら下見からやり直す）。
// Bookmarks ファイルを書き換える部品は edit.rs、バックアップ（一覧・戻す・置き場を開く）は backup.rs、
// ここは書き込み先・下見・まとめて追加・AS でまとめる。

mod backup;
mod edit;

pub use backup::*;
pub use edit::*;
use edit::{BARE_CODE_RE, bookmark_name};

use crate::bookmark_file;
use crate::check::{self, WriteResult};
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::owned;
use crate::server::{ApiError, App};
use crate::settings;
use crate::title::{ci_eq, ci_is_match, ci_key};
use crate::values::{get_ci, ps_string, truthy};
use crate::wishlist::Wish;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

// ---------- 書き込み先と書き換え ----------

/// 書き込み先：気になるリストの Bookmarks ファイルが 1 つならそれ、複数なら target（その中にあるもの）
fn resolve_target(app: &App, target: &str) -> Result<String, ApiError> {
    let files = check::bookmark_sources(&settings::current(app)?);
    if files.is_empty() {
        return Err(ApiError::User(
            "気になるリストに、ブラウザ（Chrome / Edge）のブックマークを足してください。".into(),
        ));
    }
    if !target.is_empty() {
        return files
            .into_iter()
            .find(|f| ci_eq(f, target))
            .ok_or_else(|| ApiError::User("その書き込み先は、気になるリストのブックマークではありません。".into()));
    }
    if files.len() == 1 {
        return Ok(files[0].clone());
    }
    Err(ApiError::User("ブックマークが複数あるので、書き込み先を選んでください。".into()))
}

/// 1 つのファイルへの書き換え（Invoke-BookmarkWrite。消すと同じ決まり）。direct は直接書き換える処理（数とバックアップを返す）
fn bookmark_write(
    app: &App,
    file: &str,
    folder: &str,
    edge_urls: Vec<String>,
    direct: impl FnOnce() -> Result<(usize, Option<PathBuf>), String>,
) -> Result<WriteResult, ApiError> {
    let s = settings::current(app)?;
    let p = Path::new(file);
    let profile = bookmark_file::edge_profile_dir(file);
    if !profile.is_empty() {
        if !s.extension_ready {
            let dir = app.paths.extension.to_string_lossy().into_owned();
            return Ok(WriteResult::NeedExtension {
                file: file.to_string(),
                extension_dir: dir,
            });
        }
        return check::new_op(app, p, profile, edge_urls, folder);
    }
    if bookmark_file::is_synced(p) {
        return Ok(WriteResult::Skipped {
            file: file.to_string(),
            reason: check::SYNCED_OTHER_BROWSER.into(),
        });
    }
    let running = if app.args.skip_browser_check {
        Vec::new()
    } else {
        bookmark_file::running_browsers(p)
    };
    if !running.is_empty() {
        return Ok(WriteResult::BrowserRunning {
            file: file.to_string(),
            browsers: running,
        });
    }
    let (count, backup) = direct().map_err(ApiError::User)?;
    let backup = backup.map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(WriteResult::Done {
        file: file.to_string(),
        removed: None,
        count: Some(count),
        backup,
    })
}

/// 下見（id → 何をするか）。鍵は大文字小文字を区別しない
#[derive(Default)]
pub struct Plans(HashMap<String, Plan>);

pub struct Plan {
    file: String,
    folder: String,
    what: PlanWhat,
}

enum PlanWhat {
    Add(Vec<Wish>),
    Move { codes: Vec<String>, sub: String },
}

fn new_plan_id() -> String {
    crate::web::hex(&crate::web::random_bytes::<6>())
}

fn no_plan() -> ApiError {
    ApiError::User("その下見はもうありません。もう一度、下見からやり直してください。".into())
}

/// 書き換えが済んだ（か拡張機能に渡した）ら、下見を捨てる
fn drop_plan_if_done(app: &App, id: &str, r: &WriteResult) {
    if r.handed_over() {
        app.plans().0.remove(&ci_key(id));
    }
}

// ---------- まとめて追加 ----------

struct BulkOutput {
    file: String,
    /// 下見をしたときの追加先（動いている間に設定を変えても、下見のとおりに足す）
    folder: String,
    items: Vec<Wish>,
    added: usize,
    skipped: usize,
    owned: usize,
    no_title: usize,
    title_failed: usize,
    title_error: String,
    missing: Vec<String>,
}

/// まとめて追加の下見に渡すもの
#[derive(Debug, Clone, Default)]
pub struct BulkAdd {
    /// 貼り付けた文（DLsite の作品 URL を含む）
    pub text: String,
    /// 作品名がわからないものを DLsite に尋ねる（送るのは RJ 番号だけ）
    pub fetch_titles: bool,
    /// 持っている作品は足さない
    pub skip_owned: bool,
    /// 書き込み先（ブックマークが 1 つなら空でよい）
    pub target: String,
}

fn no_folder_to_add() -> ApiError {
    ApiError::User("先に設定で「ブックマークのフォルダ」（追加先）を選んでください。".into())
}

/// まとめて追加の下見（裏の処理 bulk-preview の結果）。plan_id を bulk_apply に渡すと足す
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkPreview {
    pub plan_id: String,
    /// 追加先のフォルダ
    pub folder: String,
    pub added: usize,
    /// フォルダにすでにあるので足さない数
    pub skipped_in_folder: usize,
    /// 持っているので足さない数
    pub owned: usize,
    /// 作品名がわからず、番号を名前にする数
    pub no_title: usize,
    pub title_failed: usize,
    pub title_error: String,
    pub missing_dirs: Vec<String>,
}

impl JobResult for BulkPreview {}

/// まとめて追加の下見をする裏の処理を始める。答えは処理の id（結果は BulkPreview）
pub fn start_bulk_preview(app: &App, b: &BulkAdd) -> Result<JobId<BulkPreview>, ApiError> {
    let s = settings::current(app)?;
    if s.bookmark_folder.is_empty() {
        return Err(no_folder_to_add());
    }
    let file = resolve_target(app, &b.target)?;
    let (text, fetch_titles, skip_owned) = (b.text.clone(), b.fetch_titles, b.skip_owned);
    let fake = crate::tools::read_fake_dlsite(app)?;
    // 照らし合わせで集めた候補が今の設定のものなら使い回す（空なら集め直す）
    let cands = check::cached_candidates(app, &s).filter(|c| !c.is_empty());
    let links_path = app.paths.links.clone();
    let backup_dir = app.paths.backups.clone();
    let folder = s.bookmark_folder.clone();
    let id = app
        .jobs
        .start_for(
            "bulk-preview",
            Box::new(move |ctx| {
                let mut items = read_wishlist_from_text(&text)?;
                if items.is_empty() {
                    return Err(JobError::User("DLsite の作品URL（RJ番号入り）が見つかりませんでした。".into()));
                }
                let (mut title_failed, mut title_error) = (0, String::new());
                if fetch_titles {
                    let need: Vec<String> = items.iter().filter(|w| w.title.is_empty()).map(|w| w.code.clone()).collect();
                    if !need.is_empty() {
                        ctx.message(format!("作品名を取っています…（送るのは RJ 番号だけ・{} 件）", need.len()));
                        let titles: HashMap<String, String> = match &fake {
                            Some(f) => need
                                .iter()
                                .filter_map(|c| get_ci(&f.titles, c).filter(|v| truthy(v)).map(|v| (ci_key(c), ps_string(v))))
                                .collect(),
                            None => {
                                let t = crate::stores::dlsite_titles(&need);
                                title_failed = t.failed;
                                title_error = t.last_error;
                                t.titles
                            }
                        };
                        for w in items.iter_mut().filter(|w| w.title.is_empty()) {
                            if let Some(t) = titles.get(&ci_key(&w.code)).filter(|t| !t.is_empty()) {
                                w.title = t.clone();
                            }
                        }
                    }
                }
                let (mut owned_n, mut missing) = (0, Vec::new());
                if skip_owned && !s.game_dirs.is_empty() {
                    ctx.message("ゲームフォルダと照らし合わせています…");
                    missing = s.game_dirs.iter().filter(|d| !Path::new(d).exists()).cloned().collect();
                    let cands = match cands {
                        Some(c) => c,
                        None => std::sync::Arc::new(owned::game_candidates(&s.game_dirs, s.depth)?.0),
                    };
                    let links = owned::read_links(&links_path)?;
                    let owned: HashSet<String> = owned::compare_owned(&items, &cands, s.threshold, Some(&links))
                        .into_iter()
                        .filter(|r| r.status == "owned")
                        .map(|r| ci_key(&r.code))
                        .collect();
                    owned_n = owned.len();
                    items.retain(|w| !owned.contains(&ci_key(&w.code)));
                }
                let plan = add_to_folder(Path::new(&file), &folder, &items, &backup_dir, true)?;
                let no_title = plan.added.iter().filter(|n| ci_is_match(&BARE_CODE_RE, n)).count();
                ctx.keep(BulkOutput {
                    file,
                    folder,
                    items,
                    added: plan.added.len(),
                    skipped: plan.skipped,
                    owned: owned_n,
                    no_title,
                    title_failed,
                    title_error,
                    missing,
                });
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)?;
    Ok(id)
}

fn finish_bulk_preview(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let out = payload
        .and_then(|p| p.0.downcast::<BulkOutput>().ok())
        .ok_or_else(|| ApiError::Bug("まとめて追加の下見の結果がありません".into()))?;
    let plan_id = new_plan_id();
    app.plans().0.insert(
        ci_key(&plan_id),
        Plan {
            file: out.file,
            folder: out.folder.clone(),
            what: PlanWhat::Add(out.items),
        },
    );
    Ok(BulkPreview {
        plan_id,
        folder: out.folder,
        added: out.added,
        skipped_in_folder: out.skipped,
        owned: out.owned,
        no_title: out.no_title,
        title_failed: out.title_failed,
        title_error: out.title_error,
        missing_dirs: out.missing,
    }
    .into_value())
}

/// まとめて追加の下見（plan_id）のとおりに足す
pub fn bulk_apply(app: &App, id: &str) -> Result<Vec<WriteResult>, ApiError> {
    let (file, folder, wishes) = match app.plans().0.get(&ci_key(id)) {
        Some(Plan {
            file,
            folder,
            what: PlanWhat::Add(w),
        }) => (file.clone(), folder.clone(), w.clone()),
        _ => return Err(no_plan()),
    };
    let send: Vec<OpItem> = wishes
        .iter()
        .map(|w| OpItem {
            code: w.code.clone(),
            title: bookmark_name(w),
            url: w.url.clone(),
        })
        .collect();
    let p = Path::new(&file);
    let urls = op_urls("add", &folder, bookmark_file::root_index(p, &folder), &[], &send, "", 30000);
    let backups = app.paths.backups.clone();
    let r = bookmark_write(app, &file, &folder, urls, || {
        let x = add_to_folder(p, &folder, &wishes, &backups, false)?;
        Ok((x.added.len(), x.backup))
    })?;
    drop_plan_if_done(app, id, &r);
    Ok(vec![r])
}

// ---------- AS で見つかった作品をまとめる ----------

/// AS で見つかった作品をまとめる下見の答え
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MovePreview {
    pub plan_id: String,
    /// ブックマークのフォルダ（この中にサブフォルダを作る）
    pub folder: String,
    /// まとめる先のサブフォルダ
    pub name: String,
    /// 移す数
    pub moved: usize,
    /// サブフォルダを新しく作る
    pub created: bool,
    /// 「見送り」の印を付けたので移さない数
    pub skipped_mark: usize,
}

/// 「持っていない作品を AS で検索」で見つかった作品を、ブックマークのフォルダの中のサブフォルダ（name）へ移す下見（変えない）
pub fn as_move_preview(app: &App, name: &str, target: &str) -> Result<MovePreview, ApiError> {
    let s = settings::current(app)?;
    let results = check::results(app).filter(|r| !r.is_empty());
    let Some(results) = results else {
        return Err(ApiError::User("先に「照らし合わせる」を押してください。".into()));
    };
    if s.bookmark_folder.is_empty() {
        return Err(ApiError::User(
            "先に設定で「ブックマークのフォルダ」を選んでください（その中にサブフォルダを作ります）。".into(),
        ));
    }
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::User("まとめる先のフォルダ名を入れてください。".into()));
    }
    let file = resolve_target(app, target)?;
    let info = crate::updates::as_info_for_check(app)?;
    // 持っている作品は消す対象なので除く。「見送り」の印を付けた作品も除く
    let rows: Vec<_> = results
        .iter()
        .filter(|r| !ci_eq(r.status, "owned") && info.get(&r.code).is_some_and(|i| i.found))
        .collect();
    let skip_n = rows
        .iter()
        .filter(|r| info.get(&r.code).is_some_and(|i| i.mark == "見送り"))
        .count();
    let codes: Vec<String> = rows
        .iter()
        .filter(|r| info.get(&r.code).is_some_and(|i| i.mark != "見送り"))
        .map(|r| r.code.clone())
        .collect();
    if codes.is_empty() {
        return Err(ApiError::User("まとめる作品がありません（AS で見つかった「持っていない」「たぶん持っている」の作品がありません。AS の結果を読み込んだか確かめてください）。".into()));
    }
    let plan = move_to_subfolder(Path::new(&file), &s.bookmark_folder, &name, &codes, &app.paths.backups, true).map_err(ApiError::User)?;
    if plan.moved.is_empty() {
        return Err(ApiError::User(format!(
            "まとめるものはありません（どれもすでに「{name}」の中にあります）。"
        )));
    }
    let plan_id = new_plan_id();
    app.plans().0.insert(
        ci_key(&plan_id),
        Plan {
            file,
            folder: s.bookmark_folder.clone(),
            what: PlanWhat::Move { codes, sub: name.clone() },
        },
    );
    Ok(MovePreview {
        plan_id,
        folder: s.bookmark_folder.clone(),
        name,
        moved: plan.moved.len(),
        created: plan.created,
        skipped_mark: skip_n,
    })
}

/// まとめる下見（plan_id）のとおりに移す
pub fn as_move_apply(app: &App, id: &str) -> Result<Vec<WriteResult>, ApiError> {
    let (file, folder, codes, sub) = match app.plans().0.get(&ci_key(id)) {
        Some(Plan {
            file,
            folder,
            what: PlanWhat::Move { codes, sub },
        }) => (file.clone(), folder.clone(), codes.clone(), sub.clone()),
        _ => return Err(no_plan()),
    };
    let p = Path::new(&file);
    let urls = op_urls("move", &folder, bookmark_file::root_index(p, &folder), &codes, &[], &sub, 30000);
    let backups = app.paths.backups.clone();
    let r = bookmark_write(app, &file, &folder, urls, || {
        let x = move_to_subfolder(p, &folder, &sub, &codes, &backups, false)?;
        Ok((x.moved.len(), x.backup))
    })?;
    drop_plan_if_done(app, id, &r);
    Ok(vec![r])
}

pub fn register_finishers(app: &mut App) {
    app.finisher("bulk-preview", finish_bulk_preview);
}
