// 更新（持っている作品の新しい版）の操作（owned-web-routes.ps1 の /api/updates*・/api/as-results・/api/check/as-import・
// /api/open-folder から）と、その部品：
//   状態ファイル as-results.json（owned-web-core.ps1 の Read-WebState・Save-WebState）と、AS の途中結果のまとめ書き（Save-ASPending）
//   AS Patch Finder の結果を読む（owned-core.ps1 の ConvertFrom-ASRows）・持っている作品を集める（Get-OwnedWorks）
//   版の読み書き（owned-core.ps1 の Get-FolderVersion と owned-updates.ps1）
// 拡張機能が HTTP で送る AS の結果（POST /api/as-results）は receive_as_results で受ける（server::dispatch から）。
// 新しい版を取り込むのは import.rs。
// 名前を変えた・戻したあとはライブラリの目録も直し、遊んでいる途中の作品の名前は変えない（library.rs・playtime.rs）
// 中身（App を使わない所）は crates/core の updates.rs にある。ここは App を使う所だけ

pub use ludifolio_core::updates::*;

use crate::bookmark_file::escape_data_string;
use crate::changes::{FolderChanges, after_folder_changes};
use crate::fsx;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::owned::{self, leaf, split_ext};
use crate::rename::{self, RenameTarget, join, parent};
use crate::server::{ApiError, App};
use crate::settings::{self};
use crate::title::ci_eq;
use crate::values::{get_ci, ps_string, strict_bool, truthy};
use ludifolio_core::dlsite_news::read_news;
use ludifolio_core::error::ReadError;
use ludifolio_core::stores::is_store_code;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

/// 状態ファイルを読み、メモリの途中結果と、（設定で選んであれば）DLsite の更新情報を重ねる
pub fn read_now(app: &App) -> Result<WebState, ReadError> {
    let mut s = read_web_state(&app.paths.state)?;
    if settings::current(app).is_ok_and(|s| s.dlsite_news) {
        s.news = read_news(&app.paths.dlsite_news)?;
    }
    if let Some(p) = &app.updates().pending {
        s.head = p.head.clone();
        s.rows = p.rows.clone();
        s.received_at = Some(p.received_at.clone());
    }
    if let Some(p) = &app.updates().wish_pending {
        s.wish_head = p.head.clone();
        s.wish_rows = p.rows.clone();
        s.wish_received_at = Some(p.received_at.clone());
    }
    Ok(s)
}

/// read_now で読んだ状態を書く。書けたら途中結果は要らない
pub fn save_now(app: &App, s: &WebState) -> std::io::Result<()> {
    save_web_state(&app.paths.state, s)?;
    let mut u = app.updates();
    u.pending = None;
    u.wish_pending = None;
    u.saved_at = Some(Instant::now());
    Ok(())
}

/// フォルダを動かした・消した・中身を変えた（rescan）あとで、状態を読み直して直す（changes.rs から呼ぶ）。変わらなければ書かない。
/// 直せなければ、その知らせを返す（動かした操作は失敗にしない）
pub(crate) fn follow_changes(
    app: &App,
    moves: &[(String, String)],
    removed: &[(String, String)],
    rescan: &[String],
    also: Option<&dyn Fn(&mut WebState)>,
) -> Option<String> {
    let r = read_now(app).map_err(std::io::Error::from).and_then(|mut st| {
        let mut changed = follow_folder_changes(&mut st, moves, removed);
        changed |= refresh_file_dates(&mut st, rescan);
        if let Some(f) = also {
            let before = st.clone();
            f(&mut st);
            changed |= st != before;
        }
        if changed { save_now(app, &st) } else { Ok(()) }
    });
    r.err().map(|e| state_not_updated(&e))
}

fn state_not_updated(e: &std::io::Error) -> String {
    format!(
        "更新の一覧（as-results.json）を直せませんでした（{}）。「AS で更新を調べる」をやり直すと直ります。",
        fsx::error_text(e)
    )
}

/// 途中結果があり、前に書いてから SAVE_EVERY たった（または force）なら書く。戻り値: 書いたか。
/// 書けなければ途中結果を残したまま Err（次に呼ばれたときに書き直す）
pub fn save_pending(app: &App, force: bool) -> std::io::Result<bool> {
    {
        let mut u = app.updates();
        if u.pending.is_none() && u.wish_pending.is_none() {
            return Ok(false);
        }
        if !force && u.saved_at.is_some_and(|t| t.elapsed() < SAVE_EVERY) {
            return Ok(false);
        }
        // 書けなかったときも、次に試すのは SAVE_EVERY 後（サーバーのループで何度も待たない）
        u.saved_at = Some(Instant::now());
    }
    let s = read_now(app)?;
    save_now(app, &s)?;
    Ok(true)
}

/// save_pending。書けなければ記録に残して続ける
pub fn save_pending_logged(app: &App, force: bool) {
    if let Err(e) = save_pending(app, force) {
        app.log(&format!("AS の途中の結果を書けませんでした\n{e}"));
    }
}

/// どちらのリストの AS の結果か。別々に残し、混ぜない
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AsList {
    /// 持っている作品（「AS で更新を調べる」）
    Owned,
    /// 気になる作品（「持っていない作品を AS で検索」）
    Wish,
}

/// AS の結果（見出しと行）を確かめてから保存する。戻り値は作品の数。
/// done: AS Patch Finder が全部調べ終えたとき（TSV の読み込みも、調べ終えたものとして扱う）。このときはすぐ書く。
/// 途中の結果はメモリに置き、まとめて書く。書けなくても結果はメモリに残り、次の機会に書くので、失敗にはしない
fn save_as_rows(app: &App, list: AsList, head: Vec<String>, rows: Vec<Vec<String>>, done: bool) -> Result<usize, ApiError> {
    let info = from_as_rows(&head, &rows).map_err(ApiError::User)?;
    let at = now_text();
    let p = Some(Pending {
        head,
        rows,
        received_at: at.clone(),
    });
    {
        let mut u = app.updates();
        match list {
            AsList::Owned => u.pending = p,
            AsList::Wish => {
                u.wish_pending = p;
                u.wish.seq += 1;
                u.wish.done = done;
                u.wish.found = info.found();
            }
        }
    }
    if done {
        let mut st = read_now(app)?;
        // 「調べている途中」は更新の画面のもの。気になる作品を調べ終えても変えない
        if list == AsList::Owned {
            st.done = true;
            st.done_at = Some(at);
        }
        save_now(app, &st).map_err(|e| ApiError::Bug(format!("as-results.json を書けません: {e}")))?;
    } else {
        save_pending_logged(app, false);
    }
    Ok(info.len())
}

// ---------- 照らし合わせの画面で使うもの ----------

/// 気になる作品の結果が届いた様子（起動してから）。照らし合わせの画面が、届いたら読み直すために見る（ファイルは読まない）
pub fn wish_arrival(app: &App) -> WishArrival {
    app.updates().wish
}

/// 「持っていない作品を AS で検索」で開くページ。結果はこの Ludifolio へ直接届く
pub fn wish_search_url(app: &App, codes: &[&str]) -> String {
    handoff_url(app, AsList::Wish, codes.iter().map(|c| c.to_string()).collect())
}

/// 照らし合わせで使う AS の結果：更新で受け取ったものに、「気になる」の結果を重ねる
pub fn as_info_for_check(app: &App) -> Result<AsInfo, ReadError> {
    let st = read_now(app)?;
    let mut info = AsInfo::default();
    if st.received_at.is_some()
        && let Ok(i) = from_as_rows(&st.head, &st.rows)
    {
        info = i;
    }
    if st.wish_received_at.is_some()
        && let Ok(w) = from_as_rows(&st.wish_head, &st.wish_rows)
    {
        info.merge(w);
    }
    Ok(info)
}

// ---------- 更新の画面 ----------

/// 更新の画面に渡すもの
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatesView {
    pub received_at: Option<String>,
    pub owned_at: Option<String>,
    pub owned_count: usize,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
    /// AS の結果を受け取ったか
    pub has_results: bool,
    pub rows: Vec<UpdateRowView>,
    /// AS で調べている途中（結果が届くのを待つ）
    pub checking: bool,
    pub done: bool,
    pub done_at: Option<String>,
    pub check_started_at: Option<String>,
}

/// 更新の一覧（持っている作品のうち、AS に新しい版があるもの）と、調べている様子
pub fn view(app: &App) -> Result<UpdatesView, ApiError> {
    let st = read_now(app)?;
    let rows = update_dtos(&st).map_err(ApiError::User)?;
    Ok(UpdatesView {
        owned_count: st.owned.len(),
        has_results: st.received_at.is_some(),
        checking: checking(&st),
        rows,
        received_at: st.received_at,
        owned_at: st.owned_at,
        missing_dirs: st.missing_dirs,
        unreadable_dirs: st.unreadable_dirs,
        done: st.done,
        done_at: st.done_at,
        check_started_at: st.check_started_at,
    })
}

/// 持っている作品を集めて、AS Patch Finder に渡す URL にした結果（裏の処理 owned の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsHandoff {
    pub url: String,
    pub owned_count: usize,
    /// 版がわかる作品の数と、そのうち、フォルダ名になくて作品の中から読んだものの数
    pub with_version: usize,
    pub version_inside: usize,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
}

impl JobResult for AsHandoff {}

/// 持っている作品を集める裏の処理を始める。答えは処理の id。結果は終わったあとサーバー側で保存し、
/// AS Patch Finder に渡す URL にする（結果は AsHandoff）
pub fn start_check(app: &App) -> Result<JobId<AsHandoff>, ApiError> {
    let s = settings::current(app)?;
    if s.game_dirs.is_empty() {
        return Err(ApiError::User("設定で「ゲームフォルダ」を足してください。".into()));
    }
    let links_path = app.paths.links.clone();
    let backups = app.paths.backups.clone();
    app.jobs
        .start_for(
            "owned",
            Box::new(move |ctx| {
                ctx.message("ゲームフォルダを調べています…");
                let missing = s.game_dirs.iter().filter(|d| !Path::new(d).exists()).cloned().collect();
                let (cands, unreadable) = owned::game_candidates(&s.game_dirs, s.depth)?;
                ctx.check_cancel()?;
                ctx.message("持っている作品を集めています…");
                let links = owned::read_links(&links_path)?;
                let mut owned =
                    owned_works(&s.sources, &s.bookmark_folder, &backups, &cands, s.threshold, &links).map_err(JobError::User)?;
                ctx.check_cancel()?;
                ctx.message("フォルダ名に版がない作品の版を、中から読んでいます…");
                fill_inside_versions(&mut owned);
                ctx.check_cancel()?;
                ctx.message("作品のファイルの日付を調べています…");
                fill_file_dates(&mut owned, || ctx.cancelled());
                ctx.check_cancel()?;
                ctx.keep(OwnedOutput {
                    owned,
                    missing,
                    unreadable,
                });
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

/// ブラウザに渡す URL の長さの上限（Windows のコマンドラインの上限が約 32000 字）
const MAX_URL: usize = 30000;

/// AS Patch Finder にリストを渡し、結果をこの Ludifolio へ送ってもらう URL。
/// 後ろの &gpt-ext=<版> は、拡張機能が自分の版と比べて古ければ知らせるためのもの。
/// 長すぎて入らない作品は残しておき、URL には残りの数（,rest-<数>）を付ける。拡張機能があとで受け取りに来る（answer_extension）
fn handoff_url(app: &App, list: AsList, mut works: Vec<String>) -> String {
    let name = match list {
        AsList::Owned => "owned",
        AsList::Wish => "auto",
    };
    let make = |works: &str| {
        app.paths.with_extension_version(&format!(
            "https://www.anime-sharing.com/search/#apf-{name}={works}&apf-return={}.{}",
            app.port, app.token
        ))
    };
    let mut url = make(&works.join(","));
    let mut rest = Vec::new();
    if url.len() > MAX_URL {
        let room = MAX_URL - make(&format!(",rest-{}", works.len())).len();
        let mut used = 0;
        let fit = works
            .iter()
            .take_while(|w| {
                used += w.len() + 1;
                used <= room
            })
            .count();
        rest = works.split_off(fit);
        works.push(format!("rest-{}", rest.len()));
        url = make(&works.join(","));
    }
    let mut u = app.updates();
    match list {
        AsList::Owned => u.owned_rest = rest,
        AsList::Wish => u.wish_rest = rest,
    }
    url
}

/// 持っている作品を AS Patch Finder に渡す形（作品コード~手元の版）。お店の番号の作品は、作品名だけで検索するので
/// 「番号~手元の版~作品名」にする（フォルダ名から作品名がわからないものは渡さない）
fn handoff_works(owned: &[OwnedWork]) -> Vec<String> {
    owned
        .iter()
        .filter_map(|o| {
            if is_store_code(&o.code) {
                let title = title_of_name(&o.name);
                return (!title.is_empty()).then(|| [&o.code, &o.version, &title].map(|x| escape_data_string(x)).join("~"));
            }
            Some(if o.version.is_empty() {
                o.code.clone()
            } else {
                format!("{}~{}", o.code, escape_data_string(&o.version))
            })
        })
        .collect()
}

fn finish_owned(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let out = payload
        .and_then(|p| p.0.downcast::<OwnedOutput>().ok())
        .ok_or_else(|| ApiError::Bug("持っている作品の結果がありません".into()))?;
    let mut st = read_now(app)?;
    let now = now_text();
    st.owned = out.owned.clone();
    st.owned_at = Some(now.clone());
    st.missing_dirs = out.missing.clone();
    st.unreadable_dirs = out.unreadable.clone();
    if !out.owned.is_empty() {
        st.check_started_at = Some(now);
        st.done = false;
        st.done_at = None;
    }
    save_now(app, &st).map_err(|e| ApiError::Bug(format!("as-results.json を書けません: {e}")))?;
    if out.owned.is_empty() {
        return Err(ApiError::User(
            "番号（RJ番号・お店の番号）がわかる持っている作品が見つかりませんでした。設定の気になるリストとゲームフォルダを確かめてください。".into(),
        ));
    }
    Ok(AsHandoff {
        url: handoff_url(app, AsList::Owned, handoff_works(&out.owned)),
        owned_count: out.owned.len(),
        with_version: out.owned.iter().filter(|o| !o.version.is_empty()).count(),
        version_inside: out.owned.iter().filter(|o| !o.version_from.is_empty()).count(),
        missing_dirs: out.missing,
        unreadable_dirs: out.unreadable,
    }
    .into_value())
}

/// 拡張機能（AS Patch Finder）からの POST /api/as-results に答える。
/// ふつうは結果を受ける（receive_as_results）。rest が真なら、URL に入りきらなかったリストの残りを渡す（何も変えない）
pub fn answer_extension(app: &App, body: Option<&Value>) -> Result<Value, ApiError> {
    let get = |name: &str| body.and_then(Value::as_object).and_then(|b| get_ci(b, name));
    if strict_bool(get("rest"), "rest", Some(false))? {
        let u = app.updates();
        let rest = match as_list(get("list"))? {
            AsList::Owned => &u.owned_rest,
            AsList::Wish => &u.wish_rest,
        };
        return Ok(json!({ "ok": true, "count": rest.len(), "rest": rest }));
    }
    let count = receive_as_results(app, body)?;
    Ok(json!({ "ok": true, "count": count }))
}

/// 送られた list を読む
fn as_list(v: Option<&Value>) -> Result<AsList, ApiError> {
    match v.filter(|l| !l.is_null()) {
        None => Ok(AsList::Owned),
        Some(l) if l == "owned" => Ok(AsList::Owned),
        Some(l) if l == "wish" => Ok(AsList::Wish),
        Some(_) => Err(ApiError::User("どちらのリストの結果かわかりません。".into())),
    }
}

/// 拡張機能（AS Patch Finder）が HTTP で送った結果（POST /api/as-results の中身。list・head・rows・done）を受ける。答えは作品の数。
/// list は wish（気になる作品）か owned（持っている作品）。ないとき（4.1.1 までの拡張機能）は owned。
/// 項目の名前は大文字小文字を区別しない。done は真偽か "true"・"false"（ないときは偽）
fn receive_as_results(app: &App, body: Option<&Value>) -> Result<usize, ApiError> {
    let get = |name: &str| body.and_then(Value::as_object).and_then(|b| get_ci(b, name));
    let head = get("head").filter(|h| truthy(h));
    let Some(head) = head.filter(|_| body.is_some_and(truthy)) else {
        return Err(ApiError::User("AS Patch Finder の結果ではないようです。".into()));
    };
    let head = str_list(head);
    let rows = row_list(get("rows").unwrap_or(&Value::Null));
    let done = strict_bool(get("done"), "done", Some(false))?;
    save_as_rows(app, as_list(get("list"))?, head, rows, done)
}

/// AS Patch Finder で保存した結果（TSV の中身）を、調べ終わった結果として読み込む。答えは作品の数
pub fn import_tsv(app: &App, text: &str) -> Result<usize, ApiError> {
    let (head, rows) = split_tsv(text)?;
    save_as_rows(app, AsList::Owned, head, rows, true)
}

/// 「持っていない作品を AS で検索」の結果（AS Patch Finder で保存した TSV の中身）を読み込む。更新の結果とは別に残す。答えは作品の数
pub fn import_check_tsv(app: &App, text: &str) -> Result<usize, ApiError> {
    let (head, rows) = split_tsv(text)?;
    save_as_rows(app, AsList::Wish, head, rows, true)
}

fn version_plan(app: &App, code: &str, version: &str) -> Result<VersionPlan, ApiError> {
    let st = read_now(app)?;
    let Some(index) = st.owned.iter().position(|o| ci_eq(&o.code, code)) else {
        return Err(ApiError::User(
            "その作品が見つかりません。「AS で更新を調べる」をやり直してください。".into(),
        ));
    };
    let o = &st.owned[index];
    let ver = folder_version_text(version);
    let readable = "数字と . - _ で入れてください（1.10 / v1.10 / 2023-11-13 など）。";
    if ver.is_empty() {
        return Err(ApiError::User(format!("版を入れてください。{readable}")));
    }
    let ext = if Path::new(&o.path).is_file() {
        split_ext(leaf(&o.path)).1.to_string()
    } else {
        String::new()
    };
    let old_name = leaf(&o.path).to_string();
    let new_name = versioned_name(&o.name, &ver, &ext);
    if new_name == old_name {
        return Err(ApiError::User("フォルダ名は変わりません（もうその版になっています）。".into()));
    }
    if !version_reads_back(&new_name, &ver, &ext) {
        return Err(ApiError::User(format!("「{ver}」はフォルダ名の版として読めない形です。{readable}")));
    }
    Ok(VersionPlan {
        st,
        index,
        old_name,
        new_name,
    })
}

/// フォルダ名の版を直すときの、今の名前と新しい名前
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamePreview {
    pub old_name: String,
    pub new_name: String,
}

/// 作品（code）のフォルダ名の版を version にしたら、どんな名前になるか（変えない）
pub fn preview_rename(app: &App, code: &str, version: &str) -> Result<NamePreview, ApiError> {
    let p = version_plan(app, code, version)?;
    Ok(NamePreview {
        old_name: p.old_name,
        new_name: p.new_name,
    })
}

/// フォルダ名の版を直した結果
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Renamed {
    /// 直したあとの行（一覧から外れたら None）
    pub row: Option<UpdateRowView>,
    /// 名前を戻すための記録
    pub log: String,
    pub new_name: String,
    /// 名前は直したが、うまくいかなかったこと（記録を書けないなど）
    pub notes: Vec<String>,
}

/// 作品（code）のフォルダ名の版を version に直す（「名前を元に戻す」で戻せる）
pub fn rename_version(app: &App, code: &str, version: &str) -> Result<Renamed, ApiError> {
    if app.jobs.is_busy() {
        return Err(ApiError::User(BUSY.into()));
    }
    let mut p = version_plan(app, code, version)?;
    let path = p.st.owned[p.index].path.clone();
    app.assert_not_playing(std::slice::from_ref(&path), "フォルダ名を直してください")?;
    // 1 つの作品の名前を変える。記録・links.json の書き換えは invoke_folder_rename に任せる（「フォルダ名を戻す…」で戻せる）
    if path.is_empty() || !Path::new(&path).exists() {
        return Err(ApiError::User("元のフォルダが見つかりません".into()));
    }
    let new_path = join(&parent(&path), &p.new_name);
    if !ci_eq(&p.new_name, &p.old_name) && Path::new(&new_path).exists() {
        return Err(ApiError::User("同じ名前のものがもうあります".into()));
    }
    let target = RenameTarget {
        path: path.clone(),
        old_name: p.old_name.clone(),
        new_name: p.new_name.clone(),
        new_path: new_path.clone(),
    };
    let r = rename::invoke_folder_rename(&[target], &app.paths.rename_logs, Some(&app.paths.links))
        .map_err(|e| ApiError::Bug(format!("名前を変えられません: {e}")))?;
    if r.done != 1 {
        let why = r.failed.first().map_or("名前を変えられませんでした".to_string(), |f| f.1.clone());
        return Err(ApiError::User(why));
    }
    let code = p.st.owned[p.index].code.clone();
    let mut notes = r.notes;
    notes.extend(after_folder_changes(
        app,
        &FolderChanges {
            moves: &[(path.clone(), new_path.clone())],
            also: Some(&|st| st.set_log(&code, r.log.clone())),
            ..Default::default()
        },
    ));
    // 画面に返す行（書けなくても、今の名前で出す）
    set_owned_path(&mut p.st.owned[p.index], &new_path);
    p.st.set_log(&code, r.log.clone());
    let row = update_dtos(&p.st)
        .map_err(ApiError::User)?
        .into_iter()
        .find(|r| ci_eq(&r.code, &code));
    Ok(Renamed {
        row,
        log: r.log,
        new_name: p.new_name,
        notes,
    })
}

/// 日付から見て「新しい版かも」と出た作品（code）を、同じ版だと確かめたことにする（on が偽なら取り消す）。
/// もっと新しい日付のものが AS に出たら、また並ぶ
pub fn mark_same(app: &App, code: &str, on: bool) -> Result<(), ApiError> {
    let mut st = read_now(app)?;
    let rows = update_dtos(&st).map_err(ApiError::User)?;
    let Some(d) = rows.iter().find(|r| ci_eq(&r.code, code)).and_then(|r| r.by_date.as_ref()) else {
        return Err(ApiError::User(
            "その作品が見つかりません。「AS で更新を調べる」をやり直してください。".into(),
        ));
    };
    st.set_same(code, on.then_some(d.latest.as_str()));
    save_now(app, &st).map_err(|e| ApiError::Bug(format!("as-results.json を書けません: {e}")))
}

/// 名前を元に戻した結果
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Undone {
    /// 戻せた数
    pub done: usize,
    /// 戻せなかったもの
    pub skipped: Vec<Skipped>,
    /// 名前は戻したが、うまくいかなかったこと（記録を書けないなど）
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

/// フォルダ名を変えた記録で元に戻す（更新の画面・フォルダ名の画面の両方から）。更新の状態ファイルの場所も直す
pub fn undo_rename(app: &App, log: &str) -> Result<Undone, ApiError> {
    if app.jobs.is_busy() {
        return Err(ApiError::User(BUSY.into()));
    }
    let dirs = [app.paths.rename_logs.to_string_lossy().into_owned()];
    if !fsx::path_under_dirs(log, &dirs) || !Path::new(log).is_file() {
        return Err(ApiError::User("その記録は戻せません。".into()));
    }
    let entries = rename::read_log_entries(Path::new(log)).map_err(ApiError::Bug)?;
    // フォルダを動かす前に読む（読めないなら、何も変えないうちに止まる）
    read_now(app)?;
    let r = rename::undo_folder_rename(Path::new(log), Some(&app.paths.links)).map_err(ApiError::Bug)?;
    // 今戻したものと、前に手で戻してあったもの
    let mut moves = r.moves;
    for e in &entries {
        let f = |k: &str| e.as_object().and_then(|o| get_ci(o, k)).map(ps_string).unwrap_or_default();
        let (old, new) = (f("old"), f("new"));
        if old.is_empty() || !Path::new(&old).exists() || (!new.is_empty() && Path::new(&new).exists()) {
            continue;
        }
        if !new.is_empty() && !moves.iter().any(|(a, _)| ci_eq(a, &new)) {
            moves.push((new, old));
        }
    }
    let done = r.done > 0;
    let mut notes = r.notes;
    notes.extend(after_folder_changes(
        app,
        &FolderChanges {
            moves: &moves,
            also: Some(&|st| {
                if done {
                    st.logs.retain(|(_, v)| !ci_eq(v, log));
                }
            }),
            ..Default::default()
        },
    ));
    let skipped = r.skipped.into_iter().map(|(name, reason)| Skipped { name, reason }).collect();
    Ok(Undone {
        done: r.done,
        skipped,
        notes,
    })
}

/// ゲームフォルダの中のもの（path）をエクスプローラーで開く。ファイルなら、それを選んだ形で開く
pub fn open_folder(app: &App, path: &str) -> Result<(), ApiError> {
    let s = settings::current(app)?;
    if !fsx::path_under_dirs(path, &s.game_dirs) {
        return Err(ApiError::User("ゲームフォルダの中のものだけ開けます。".into()));
    }
    let p = Path::new(path);
    if !p.exists() {
        return Err(ApiError::User(format!("見つかりません: {path}")));
    }
    if p.is_file() {
        platform::sys::shell_open("explorer.exe", Some(&format!("/select,\"{path}\"")));
    } else {
        platform::sys::shell_open("explorer.exe", Some(&format!("\"{path}\"")));
    }
    Ok(())
}

pub fn register_finishers(app: &mut App) {
    app.finisher("owned", finish_owned);
}

// ---------- AS の途中結果のまとめ書き ----------
// AS Patch Finder は 1 作品調べるたびに「全部の結果」を送ってくる。そのたびに大きな as-results.json を
// 書き直すと、ウイルス対策ソフトなどとぶつかりやすいので、途中の結果はメモリに置き、SAVE_EVERY ごとにまとめて書く。
// 状態を読む所は read_now（メモリの途中結果を重ねる）、書く所は save_now を使う

pub const SAVE_EVERY: Duration = Duration::from_secs(30);

pub struct Pending {
    head: Vec<String>,
    rows: Vec<Vec<String>>,
    received_at: String,
}

/// 気になる作品の結果が届いた様子
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WishArrival {
    /// 届くたびに 1 つ増える
    pub seq: u64,
    /// 最後に届いたものは、全部調べ終えた結果か
    pub done: bool,
    /// AS で見つかった作品の数
    pub found: usize,
}

#[derive(Default)]
pub struct UpdatesState {
    /// 持っている作品の途中結果
    pending: Option<Pending>,
    /// 気になる作品の途中結果
    wish_pending: Option<Pending>,
    wish: WishArrival,
    /// 最後に渡したリストのうち、URL に入りきらなかった作品（拡張機能が受け取りに来る）
    owned_rest: Vec<String>,
    wish_rest: Vec<String>,
    /// 前に書いた（書こうとした）とき。None はずっと前
    saved_at: Option<Instant>,
}

/// 裏の処理から後始末に渡すもの
pub struct OwnedOutput {
    owned: Vec<OwnedWork>,
    missing: Vec<String>,
    unreadable: Vec<String>,
}

/// 版を直す計画
pub struct VersionPlan {
    st: WebState,
    /// st.owned の中の場所
    index: usize,
    old_name: String,
    new_name: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::Args;
    use crate::server::Paths;
    use crate::testutil::temp_dir;
    use platform::clock;

    #[test]
    fn store_works_are_handed_over_with_titles() {
        let w = |code: &str, name: &str, version: &str| OwnedWork {
            code: code.into(),
            name: name.into(),
            version: version.into(),
            ..OwnedWork::default()
        };
        let got = handoff_works(&[
            w("RJ01000001", "架空の冒険 v1.02 [RJ01000001]", "1.02"),
            w("Steam 1234560", "Steam 1234560 空, 海 v1.0", "1.0"),
            w("BOOTH 42", "BOOTH 42 空", ""),
            w("BOOTH 43", "BOOTH 43", ""),
        ]);
        assert_eq!(
            got,
            [
                "RJ01000001~1.02",
                "Steam%201234560~1.0~%E7%A9%BA%2C%20%E6%B5%B7",
                "BOOTH%2042~~%E7%A9%BA"
            ]
        );
    }

    /// 作品が多くて URL に入りきらないときは、入る分だけ URL に入れ、残りは拡張機能が受け取りに来る
    #[test]
    fn long_lists_are_handed_over_in_parts() {
        let root = temp_dir("too-many");
        let paths = Paths::new(root.clone(), root.join("data"));
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        let app = App::new("1.0.0", Args::default(), paths, 18731, "tok".into(), clock::now());
        let run = |n: usize| {
            let owned = (0..n)
                .map(|i| OwnedWork {
                    code: format!("RJ{i:08}"),
                    version: if i % 2 == 0 { "1.02".into() } else { String::new() },
                    ..OwnedWork::default()
                })
                .collect();
            let out = OwnedOutput {
                owned,
                missing: vec![],
                unreadable: vec![],
            };
            finish_owned(&app, Value::Null, Some(Payload(Box::new(out))))
        };
        let rest = |list: &str| -> Vec<String> {
            let v = answer_extension(&app, Some(&json!({ "list": list, "rest": true }))).unwrap();
            assert_eq!(v["count"], v["rest"].as_array().unwrap().len());
            str_list(&v["rest"])
        };
        // URL の中のリストと、残りの数
        let listed = |url: &str| -> (Vec<String>, usize) {
            assert!(url.len() <= MAX_URL, "{}", url.len());
            let list = url.split_once('=').unwrap().1.split('&').next().unwrap();
            let mut works: Vec<String> = list.split(',').map(String::from).collect();
            let n = works.last().and_then(|w| w.strip_prefix("rest-")).map(|n| n.parse().unwrap());
            if n.is_some() {
                works.pop();
            }
            (works, n.unwrap_or(0))
        };

        let url = |v: Value| v["url"].as_str().unwrap().to_string();
        let (mut works, n) = listed(&url(run(9000).unwrap()));
        assert!(works.len() > 1500 && n > 0);
        let more = rest("owned");
        assert_eq!(more.len(), n);
        works.extend(more);
        // 順番どおり、もれも重なりもない
        assert_eq!(works, handoff_works(&read_now(&app).unwrap().owned));
        assert_eq!(works.len(), 9000);
        assert!(checking(&read_now(&app).unwrap()));

        // 気になる作品も同じ。持っている作品の残りは変わらない
        let codes: Vec<String> = (0..5000).map(|i| format!("RJ{i:08}")).collect();
        let refs: Vec<&str> = codes.iter().map(String::as_str).collect();
        let (mut wish, n) = listed(&wish_search_url(&app, &refs));
        wish.extend(rest("wish"));
        assert!(n > 0);
        assert_eq!(wish, codes);
        assert_eq!(rest("owned").len(), 9000 - listed(&url(run(9000).unwrap())).0.len());

        // 入りきるリストには何も付けず、前の残りも消す
        assert_eq!(listed(&url(run(3).unwrap())).1, 0);
        assert!(rest("owned").is_empty());
        assert!(checking(&read_now(&app).unwrap()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
