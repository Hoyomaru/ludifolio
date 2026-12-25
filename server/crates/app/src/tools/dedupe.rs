// 重なった作品（/api/dedupe/*）。同じ作品のフォルダや圧縮ファイルを組にして、選んだものを消す（セーブは退避・写す）

use super::{assert_gen, assert_not_busy, new_gen};
use crate::changes::{FolderChanges, after_folder_changes, is_moved};
use crate::dedupe::{self, DedupeGroup, DedupeItem};
use crate::fsx;
use crate::identify;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::owned;
use crate::server::{ApiError, App};
use crate::settings;
use crate::title::{ci_eq, upper_invariant};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// 重なった作品の一覧（品の id は「組の番号-品の番号」）
#[derive(Default)]
pub struct DedupeState {
    pub groups: Vec<DedupeGroup>,
    pub collected: bool,
    pub generation: String,
}

/// 重なった作品を探した結果（裏の処理 dedupe-collect の結果。一覧は DedupeView で読む）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DedupeCollected {
    /// 見つかった組の数
    pub groups: usize,
}

impl JobResult for DedupeCollected {}

/// 重なった作品を探す裏の処理を始める。答えは処理の id（結果は DedupeCollected）
pub fn start_dedupe_collect(app: &App) -> Result<JobId<DedupeCollected>, ApiError> {
    let s = settings::current(app)?;
    if s.game_dirs.is_empty() {
        return Err(ApiError::User("設定で「ゲームフォルダ」を足してください。".into()));
    }
    let id = app
        .jobs
        .start_for(
            "dedupe-collect",
            Box::new(move |ctx| {
                ctx.message("ゲームフォルダを調べています…");
                let cands = owned::game_candidates(&s.game_dirs, s.depth)?.0;
                ctx.check_cancel()?;
                ctx.message("重なった作品を探しています…");
                let units = dedupe::remove_linked_units(identify::work_units(&cands.list, &s.game_dirs), &s.game_dirs);
                let items: Vec<DedupeItem> = units.iter().map(|u| DedupeItem::new(&u.path, u.is_archive)).collect();
                let mut groups = dedupe::duplicate_groups(items);
                for g in groups.iter_mut() {
                    dedupe::set_default_keep(g);
                }
                let n: usize = groups.iter().map(|g| g.items.len()).sum();
                if n > 0 {
                    ctx.message(format!("大きさとセーブを数えています…（{n} 件）"));
                    dedupe::set_dedupe_scans(&mut groups);
                }
                ctx.keep(groups);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)?;
    Ok(id)
}

fn finish_dedupe_collect(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let groups = payload
        .and_then(|p| p.0.downcast::<Vec<DedupeGroup>>().ok())
        .ok_or_else(|| ApiError::Bug("集めた組がありません".into()))?;
    let mut st = app.dedupe();
    st.groups = *groups;
    st.collected = true;
    st.generation = new_gen();
    Ok(DedupeCollected { groups: st.groups.len() }.into_value())
}

/// 重なった作品の画面に渡すもの（GET /api/dedupe の中身）
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DedupeView {
    pub collected: bool,
    /// 一覧の世代（操作のときに送り返す）
    #[serde(rename = "gen")]
    pub generation: String,
    pub groups: Vec<DedupeGroupView>,
}

/// 重なった作品の組（id は組の番号）
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DedupeGroupView {
    pub id: usize,
    pub key: String,
    pub how: String,
    pub items: Vec<DedupeItemView>,
}

/// 組の中の 1 つ（id は「組の番号-品の番号」）
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupeItemView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub version: String,
    pub size: i64,
    pub can_recycle: bool,
    pub delete: bool,
    pub is_archive: bool,
    pub saves: Option<DedupeSavesView>,
    /// 番号が一致・作品名が一致
    pub how: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupeSavesView {
    pub count: usize,
    pub bytes: u64,
    pub latest: String,
    pub too_big: bool,
}

/// 重なった作品の一覧。code（RJ 番号）を渡すと、その作品を含む組だけ
pub fn dedupe_view(app: &App, code: &str) -> DedupeView {
    let code = upper_invariant(code.trim());
    let st = app.dedupe();
    let groups = st
        .groups
        .iter()
        .enumerate()
        .filter(|(_, g)| code.is_empty() || g.items.iter().any(|it| ci_eq(&it.code, &code)))
        .map(|(gi, g)| {
            let items = g
                .items
                .iter()
                .enumerate()
                .map(|(ii, it)| DedupeItemView {
                    id: format!("{gi}-{ii}"),
                    name: it.name.clone(),
                    path: it.path.clone(),
                    version: it.version.clone(),
                    size: it.size,
                    can_recycle: it.can_recycle,
                    delete: it.delete,
                    is_archive: it.is_archive,
                    saves: it.saves.as_ref().map(|s| DedupeSavesView {
                        count: s.count,
                        bytes: s.bytes,
                        latest: s.latest_text(),
                        too_big: s.too_big,
                    }),
                    how: if g.how == "code" && !it.code.is_empty() {
                        "番号が一致"
                    } else {
                        "作品名が一致"
                    },
                })
                .collect();
            DedupeGroupView {
                id: gi,
                key: g.key.clone(),
                how: g.how.clone(),
                items,
            }
        })
        .collect();
    DedupeView {
        collected: st.collected,
        generation: st.generation.clone(),
        groups,
    }
}

/// 重なった作品を消すときに渡すもの
#[derive(Debug, Clone, Default)]
pub struct DedupeDelete {
    /// 一覧の世代
    pub generation: String,
    /// 消すもの（品の id）
    pub deletes: Vec<String>,
    /// ごみ箱が使えないものも消す
    pub hard: bool,
    /// セーブは退避だけにする（偽なら、退避して残すほうへ写す）
    pub saves_backup_only: bool,
}

/// 重なった作品を消した結果（裏の処理 dedupe-delete の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupeDeleted {
    pub done: usize,
    /// 空いた容量（バイト）
    pub freed: i64,
    /// 消した記録のファイル（消すものがなければ空）
    pub log: String,
    pub failed: Vec<DeleteFailure>,
    pub saves_backed_up: usize,
    pub saves_copied: usize,
    pub save_backup_dir: String,
    pub notes: Vec<String>,
}

impl JobResult for DedupeDeleted {}

/// 消せなかったもの
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeleteFailure {
    pub name: String,
    pub reason: String,
}

/// 選んだものを消す裏の処理を始める。答えは処理の id（結果は DedupeDeleted）
pub fn start_dedupe_delete(app: &App, d: &DedupeDelete) -> Result<JobId<DedupeDeleted>, ApiError> {
    let mut st = app.dedupe();
    assert_gen(&d.generation, &st.generation)?;
    assert_not_busy(app)?;
    let ids = &d.deletes;
    if ids.is_empty() {
        return Err(ApiError::User("消すものにチェックを入れてください。".into()));
    }
    let hard_ok = d.hard;
    let save_mode = if d.saves_backup_only { "backup" } else { "copy" };
    let mut touched: Vec<DedupeGroup> = Vec::new();
    for (gi, g) in st.groups.iter_mut().enumerate() {
        let sel: Vec<usize> = (0..g.items.len())
            .filter(|&ii| ids.iter().any(|x| ci_eq(x, &format!("{gi}-{ii}"))) && (hard_ok || g.items[ii].can_recycle))
            .collect();
        if sel.len() >= g.items.len() {
            return Err(ApiError::User(format!(
                "「{}」の組の全部が選ばれています。組の中で 1 つは残します。",
                g.key
            )));
        }
        for (ii, it) in g.items.iter_mut().enumerate() {
            it.delete = sel.contains(&ii);
        }
        if !sel.is_empty() {
            touched.push(g.clone());
        }
    }
    if touched.is_empty() {
        return Err(ApiError::User(
            "消すものがありません（ごみ箱が使えないものを消さないことにしたときは、ほかのものにチェックを入れてください）。".into(),
        ));
    }
    drop(st);
    // 消すもの（セーブを写すときは、写し先の残すほうも）を遊んでいる途中なら断る
    let guard: Vec<String> = touched
        .iter()
        .flat_map(|g| g.items.iter())
        .filter(|it| it.delete || save_mode == "copy")
        .map(|it| it.path.clone())
        .collect();
    app.assert_not_playing(&guard, "消してください")?;
    let no_recycle = app.args.no_recycle;
    let (log_dir, links_path, save_dir) = (
        app.paths.rename_logs.clone(),
        app.paths.links.clone(),
        app.paths.save_backups.clone(),
    );
    let id = app
        .jobs
        .start_for(
            "dedupe-delete",
            Box::new(move |ctx| {
                ctx.message("消しています…");
                let remover: &dedupe::Remover = if no_recycle {
                    &dedupe::no_recycle_remove
                } else {
                    &dedupe::default_remove
                };
                let r = dedupe::dedupe_delete(&touched, &log_dir, Some(&links_path), remover, save_mode, Some(&save_dir))
                    .map_err(|e| JobError::Bug(format!("消した記録を書けません: {}", fsx::error_text(&e))))?;
                ctx.keep(r);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)?;
    Ok(id)
}

/// 消えたものを組から外し、2 つ未満になった組は外す（一覧の世代も変える）
fn drop_gone(st: &mut DedupeState) {
    for g in st.groups.iter_mut() {
        g.items.retain(|it| Path::new(&it.path).exists());
    }
    st.groups.retain(|g| g.items.len() >= 2);
    st.generation = new_gen();
}

/// フォルダを動かした・消したあと（changes.rs から呼ぶ）：動いたものは新しい場所にし、もうないものは一覧から外す
pub fn follow_in_dedupe(app: &App, moves: &[(String, String)]) {
    let mut st = app.dedupe();
    if !st.collected {
        return;
    }
    let mut changed = false;
    for it in st.groups.iter_mut().flat_map(|g| g.items.iter_mut()) {
        let Some((_, new)) = moves.iter().find(|(old, new)| {
            crate::rename::same_or_under(&it.path, old) && crate::rename::same_or_under(old, &it.path) && is_moved(old, new)
        }) else {
            continue;
        };
        *it = DedupeItem {
            size: it.size,
            keep: it.keep,
            saves: it.saves.take(),
            ..DedupeItem::new(new, it.is_archive && Path::new(new).is_file())
        };
        changed = true;
    }
    if changed || st.groups.iter().any(|g| g.items.iter().any(|it| !Path::new(&it.path).exists())) {
        drop_gone(&mut st);
    }
}

fn finish_dedupe_delete(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let r = payload
        .and_then(|p| p.0.downcast::<dedupe::DeleteResult>().ok())
        .ok_or_else(|| ApiError::Bug("消した結果がありません".into()))?;
    {
        let mut st = app.dedupe();
        drop_gone(&mut st);
        for it in st.groups.iter_mut().flat_map(|g| g.items.iter_mut()) {
            it.delete = false;
        }
    }
    let mut r = *r;
    // ライブラリの目録と更新の一覧からも外し、記録を残したほうへまとめる。セーブを写した残すほうは数え直す
    if !r.removed.is_empty() {
        r.notes.extend(after_folder_changes(
            app,
            &FolderChanges {
                removed: &r.removed,
                rescan: &r.saves_added,
                ..Default::default()
            },
        ));
    }
    Ok(DedupeDeleted {
        done: r.done,
        freed: r.freed,
        log: r.log,
        failed: r.failed.into_iter().map(|(name, reason)| DeleteFailure { name, reason }).collect(),
        saves_backed_up: r.saves_backed_up,
        saves_copied: r.saves_copied,
        save_backup_dir: r.save_backup_dir,
        notes: r.notes,
    }
    .into_value())
}

pub(super) fn register_finishers(app: &mut App) {
    app.finisher("dedupe-collect", finish_dedupe_collect);
    app.finisher("dedupe-delete", finish_dedupe_delete);
}
