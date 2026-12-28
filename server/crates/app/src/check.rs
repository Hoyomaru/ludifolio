// 照らし合わせ（気になるリストとゲームフォルダ）の操作（owned-web-routes.ps1 の /api/check/*・/api/bookmark-ops/* から）。
// 結果と手元の候補はサーバーのメモリに持つ（起動し直したら照らし合わせ直す）。
// 候補は「ゲームフォルダ|深さ」が同じあいだだけ使い回す。更新の画面で名前を変えたら捨てる（clear_candidates）

use crate::bookmark_file;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::owned::{self, Candidates, CheckRow, NO_TITLE};
use crate::server::{ApiError, App};
use crate::settings::{self, Settings, is_bookmarks_file};
use crate::title::ci_eq;
use crate::wishlist::{Wish, read_wishlist};
use platform::clock;
use platform::sys;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const DELETE_NOTE: &str = "自動で消せるのは、気になるリストにブラウザ（Chrome / Edge）のブックマークを足しているときだけです（Session Buddy などのエクスポートしたファイルは消せません）。";
pub(crate) const SYNCED_OTHER_BROWSER: &str = "同期がオンの Edge 以外のブラウザ（Chrome など）のブックマークは書き換えられません（同期で元に戻されるため）。ブラウザで直接操作してください。";

/// 拡張機能で書き換える操作（Edge で開く URL と、開く前の更新日時）
pub struct BookmarkOp {
    file: PathBuf,
    profile: String,
    urls: Vec<String>,
    before: HashMap<usize, SystemTime>,
}

#[derive(Default)]
pub struct CheckState {
    /// None ならまだ照らし合わせていない
    results: Option<Vec<CheckRow>>,
    cands: Option<Arc<Candidates>>,
    cand_key: String,
    missing: Vec<String>,
    unreadable: Vec<String>,
    ran_at: Option<String>,
    wish_count: usize,
    ops: HashMap<String, BookmarkOp>,
}

/// 前回の候補を捨てる（更新の画面でフォルダの名前を変えたとき）
pub fn clear_candidates(app: &App) {
    let mut st = app.check();
    st.cands = None;
    st.cand_key.clear();
}

pub(crate) fn cand_key(s: &Settings) -> String {
    format!("{}|{}", s.game_dirs.join("|"), s.depth)
}

/// 照らし合わせで集めた候補（今の設定のゲームフォルダ・深さで集めたものだけ）。
/// 使い回すのは「まとめて追加」の下見だけ（利用者が押した「集め直す」「探す」では、新しいフォルダが出ないので使わない）
pub fn cached_candidates(app: &App, s: &Settings) -> Option<Arc<Candidates>> {
    let st = app.check();
    st.cands.clone().filter(|_| st.cand_key == cand_key(s))
}

/// 照らし合わせで「持っている」「たぶん」になった候補のパス（フォルダ名をそろえる対象を集めるとき、番号のない作品から外す）
pub fn matched_paths(app: &App) -> Vec<String> {
    app.check()
        .results
        .as_ref()
        .map(|rows| {
            rows.iter()
                .filter(|r| (r.status == "owned" || r.status == "maybe") && !r.match_path.is_empty())
                .map(|r| r.match_path.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// 作品（code）を取り込んだあと：照らし合わせの行を「持っている」にする（次に照らし合わせ直すと、同じ結果になる）
pub fn mark_owned(app: &App, code: &str, path: &str) {
    if code.is_empty() {
        return;
    }
    let mut st = app.check();
    for r in st.results.iter_mut().flatten().filter(|r| ci_eq(&r.code, code)) {
        r.status = "owned";
        r.score = 1.0;
        r.how = "RJ番号が一致";
        r.confirmed = false;
        r.match_name = owned::leaf(path).to_string();
        r.match_path = path.to_string();
        r.near_name.clear();
        r.near_path.clear();
    }
}

/// 照らし合わせの結果（まだなら None）
pub fn results(app: &App) -> Option<Vec<CheckRow>> {
    app.check().results.clone()
}

fn no_wish_message(folder: &str) -> String {
    let hint = if folder.is_empty() {
        "別のファイルや別の形式でエクスポートしたものを試してください。".to_string()
    } else {
        format!("選んでいるブックマークのフォルダ「{folder}」が正しいか確かめてください。")
    };
    format!("気になるリストの中に DLsite の作品URL（RJ番号入り）が見つかりませんでした。{hint}")
}

/// 裏の処理から後始末に渡すもの
struct CheckOutput {
    results: Vec<CheckRow>,
    cands: Arc<Candidates>,
    /// 候補を集めたときの設定の鍵（動いている間に設定を変えても、集めたときのもので覚える）
    cand_key: String,
    missing: Vec<String>,
    unreadable: Vec<String>,
    wish_count: usize,
}

/// 照らし合わせる（裏の処理の中身）
fn run_check(
    ctx: &crate::jobs::JobCtx,
    s: &Settings,
    links_path: &Path,
    reuse: Option<(Arc<Candidates>, Vec<String>, Vec<String>)>,
) -> Result<CheckOutput, JobError> {
    ctx.message("気になるリストを読んでいます…");
    let wish = read_wishlist(&s.sources, &s.bookmark_folder)?;
    if wish.is_empty() {
        return Err(JobError::User(no_wish_message(&s.bookmark_folder)));
    }
    ctx.check_cancel()?;
    let (cands, missing, unreadable) = match reuse {
        Some(r) => r,
        None => {
            ctx.message("ゲームフォルダを調べています…");
            let missing = s.game_dirs.iter().filter(|d| !Path::new(d).exists()).cloned().collect();
            let (c, bad) = owned::game_candidates(&s.game_dirs, s.depth)?;
            (Arc::new(c), missing, bad)
        }
    };
    ctx.check_cancel()?;
    ctx.message("照らし合わせています…");
    let links = owned::read_links(links_path)?;
    let results = owned::compare_owned_until(&wish, &cands, s.threshold, Some(&links), &|| ctx.cancelled());
    ctx.check_cancel()?;
    Ok(CheckOutput {
        results,
        cands,
        cand_key: cand_key(s),
        missing,
        unreadable,
        wish_count: wish.len(),
    })
}

/// 照らし合わせた数（裏の処理 check の結果。一覧は CheckView で読む）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
    pub wish_count: usize,
    pub cand_count: usize,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
}

impl JobResult for Checked {}

/// 照らし合わせる裏の処理を始める（reuse：前回の手元の候補を使う）。答えは処理の id（結果は Checked）
pub fn start_run(app: &App, reuse: bool) -> Result<JobId<Checked>, ApiError> {
    let s = settings::current(app)?;
    if s.sources.is_empty() {
        return Err(ApiError::User("設定で「気になるリスト」を足してください。".into()));
    }
    if s.game_dirs.is_empty() {
        return Err(ApiError::User("設定で「ゲームフォルダ」を足してください。".into()));
    }
    let key = cand_key(&s);
    let reuse = {
        let st = app.check();
        match &st.cands {
            Some(c) if reuse && !c.is_empty() && st.cand_key == key => Some((c.clone(), st.missing.clone(), st.unreadable.clone())),
            _ => None,
        }
    };
    let links_path = app.paths.links.clone();
    app.jobs
        .start_for(
            "check",
            Box::new(move |ctx| {
                let out = run_check(ctx, &s, &links_path, reuse)?;
                ctx.keep(out);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

/// 照らし合わせの後始末：結果と候補を覚える
fn finish_check(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let out = payload
        .and_then(|p| p.0.downcast::<CheckOutput>().ok())
        .ok_or_else(|| ApiError::Bug("照らし合わせの結果がありません".into()))?;
    let mut st = app.check();
    st.results = Some(out.results);
    st.cand_key = out.cand_key;
    st.missing = out.missing;
    st.unreadable = out.unreadable;
    st.wish_count = out.wish_count;
    st.ran_at = Some(clock::now_text());
    let cand_count = out.cands.len();
    st.cands = Some(out.cands);
    Ok(Checked {
        wish_count: st.wish_count,
        cand_count,
        missing_dirs: st.missing.clone(),
        unreadable_dirs: st.unreadable.clone(),
    }
    .into_value())
}

/// 気になるリストのうち、ブラウザの Bookmarks ファイル（消せるもの）
pub(crate) fn bookmark_sources(s: &Settings) -> Vec<String> {
    s.sources
        .iter()
        .filter(|p| !p.is_empty() && Path::new(p).exists() && is_bookmarks_file(Path::new(p)))
        .cloned()
        .collect()
}

/// JSON の数。整数なら整数で書く（PowerShell の ConvertTo-Json と同じく 1.0 を 1 と書く）
fn num<S: Serializer>(x: &f64, s: S) -> Result<S::Ok, S::Error> {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        s.serialize_i64(*x as i64)
    } else {
        s.serialize_f64(*x)
    }
}

/// 照らし合わせの画面に渡すもの（GET /api/check の中身）
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckView {
    /// 照らし合わせたか（起動してからまだなら false）
    pub ran: bool,
    pub ran_at: Option<String>,
    pub wish_count: usize,
    pub cand_count: usize,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
    pub rows: Vec<CheckRowView>,
    pub bookmark_folder: String,
    pub game_dir_count: usize,
    #[serde(serialize_with = "num")]
    pub threshold: f64,
    pub can_delete: bool,
    pub delete_note: String,
}

/// 気になるリストの 1 作品
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckRowView {
    pub code: String,
    pub title: String,
    /// https のものだけ（ほかは空）
    pub url: String,
    /// owned・maybe・notowned
    pub status: String,
    #[serde(serialize_with = "num")]
    pub score: f64,
    pub how: String,
    /// 手元の候補と合っていると確かめた
    pub confirmed: bool,
    #[serde(rename = "match")]
    pub match_name: String,
    pub match_path: String,
    pub near: String,
    pub near_path: String,
    #[serde(rename = "as")]
    pub as_cell: Option<crate::updates::AsCellView>,
    /// 最初から「消す」にチェックを付ける（持っている）
    pub default_delete: bool,
}

fn is_https(url: &str) -> bool {
    url.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("https://"))
}

/// 照らし合わせの画面に渡すもの
pub fn view(app: &App) -> Result<CheckView, ApiError> {
    let s = settings::current(app)?;
    let can_delete = !bookmark_sources(&s).is_empty();
    // AS の結果（更新で受け取ったものと、読み込んだ「気になる」の結果）
    let info = crate::updates::as_info_for_check(app)?;
    let st = app.check();
    let rows = st
        .results
        .iter()
        .flatten()
        .map(|r| CheckRowView {
            code: r.code.clone(),
            title: r.title.clone(),
            url: if is_https(&r.url) { r.url.clone() } else { String::new() },
            status: r.status.to_string(),
            score: r.score,
            how: r.how.to_string(),
            confirmed: r.confirmed,
            match_name: r.match_name.clone(),
            match_path: r.match_path.clone(),
            near: r.near_name.clone(),
            near_path: r.near_path.clone(),
            as_cell: info.get(&r.code).map(crate::updates::as_cell),
            default_delete: r.status == "owned",
        })
        .collect();
    Ok(CheckView {
        ran: st.ran_at.is_some(),
        ran_at: st.ran_at.clone(),
        wish_count: st.wish_count,
        cand_count: st.cands.as_ref().map_or(0, |c| c.len()),
        missing_dirs: st.missing.clone(),
        unreadable_dirs: st.unreadable.clone(),
        rows,
        bookmark_folder: s.bookmark_folder.clone(),
        game_dir_count: s.game_dirs.len(),
        threshold: s.threshold,
        can_delete,
        delete_note: if can_delete { String::new() } else { DELETE_NOTE.into() },
    })
}

/// 対応を覚えたあと、その作品の行だけ比べ直す。作品ごとの比べ方はほかの作品に左右されないので、
/// 全部を比べ直す（気になるリストを読み直し、全作品を比べる）のと同じ結果になる
fn update_row(app: &App, row: &CheckRow) -> Result<(), ApiError> {
    let cands = app.check().cands.clone().filter(|c| !c.is_empty());
    let Some(cands) = cands else {
        return Err(ApiError::User("先に「照らし合わせる」を押してください。".into()));
    };
    let s = settings::current(app)?;
    // compare_owned は作品名がないとき「(タイトル不明)」を入れるので、元に戻して渡す
    let title = if row.title == NO_TITLE { String::new() } else { row.title.clone() };
    let wish = Wish {
        code: row.code.clone(),
        url: row.url.clone(),
        title,
    };
    let links = owned::read_links(&app.paths.links)?;
    let new = owned::compare_owned(&[wish], &cands, s.threshold, Some(&links)).remove(0);
    let mut st = app.check();
    if let Some(rows) = st.results.as_mut() {
        for x in rows.iter_mut().filter(|x| ci_eq(&x.code, &row.code)) {
            *x = new.clone();
        }
    }
    Ok(())
}

fn find_row(app: &App, code: &str) -> Result<CheckRow, ApiError> {
    app.check()
        .results
        .iter()
        .flatten()
        .find(|r| ci_eq(&r.code, code))
        .cloned()
        .ok_or_else(|| ApiError::User("その作品が見つかりません。照らし合わせ直してください。".into()))
}

/// この候補で合っている（same）・別の作品だと覚える。答えは覚えたあとの一覧
pub fn link(app: &App, code: &str, same: bool) -> Result<CheckView, ApiError> {
    let row = find_row(app, code)?;
    let path = if row.match_path.is_empty() {
        row.near_path.clone()
    } else {
        row.match_path.clone()
    };
    if path.is_empty() {
        return Err(ApiError::User("この作品には手元の候補がありません。".into()));
    }
    owned::update_links(&app.paths.links, |l| owned::set_link(l, code, &path, same))
        .map_err(|e| ApiError::User(format!("確かめた対応を保存できません: {e}")))?;
    update_row(app, &row)?;
    view(app)
}

// ---------- ブックマークを消す ----------
// Edge のブックマークは、同期のオン・オフにかかわらず拡張機能「Ludifolio」（ブックマーク係）で書き換える（画面が Edge で開いているので「Edge を終了してから」ができないため）。
// Edge 以外で同期がオンのものは書き換えない。Edge 以外で同期がオフのものは、そのブラウザが起動していなければ直接書き換える

/// ブックマークを書き換えた結果（1 つのファイルごと）。画面はこれを見て、拡張機能の入れ方・Edge の手順・結果の一言を出す
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum WriteResult {
    /// 拡張機能がまだ入っていない（どのファイルも変えていない）
    NeedExtension { file: String, extension_dir: String },
    /// 拡張機能で書き換える（Edge で steps 回開く）
    Edge {
        id: String,
        file: String,
        folder: String,
        steps: usize,
    },
    /// 直接書き換えた。消したものは removed、足した・移したものは count
    Done {
        file: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        removed: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        count: Option<usize>,
        backup: String,
    },
    /// 書き換えなかった（同期がオンなど）
    Skipped { file: String, reason: String },
    /// ブラウザが起動中なので書き換えなかった
    BrowserRunning { file: String, browsers: Vec<String> },
}

impl WriteResult {
    /// 書き換えが済んだか、拡張機能に渡した
    pub fn handed_over(&self) -> bool {
        matches!(self, WriteResult::Done { .. } | WriteResult::Edge { .. })
    }
}

/// 選んだ作品（RJ 番号）のブックマークを消す
pub fn delete(app: &App, codes: &[String]) -> Result<Vec<WriteResult>, ApiError> {
    let s = settings::current(app)?;
    let files = bookmark_sources(&s);
    if files.is_empty() {
        return Err(ApiError::User(DELETE_NOTE.into()));
    }
    let mut picked: Vec<String> = Vec::new();
    for c in codes {
        let c = c.trim().to_uppercase();
        if !c.is_empty() && !picked.contains(&c) {
            picked.push(c);
        }
    }
    let codes = picked;
    if codes.is_empty() {
        return Err(ApiError::User("消す作品にチェックを入れてください。".into()));
    }
    // 拡張機能がまだなら、どのファイルにも触れる前に入れ方だけを返す（途中で「やめる」を押されても、何も変わっていないように）
    if let Some(edge) = files.iter().find(|f| !bookmark_file::edge_profile_dir(f).is_empty())
        && !s.extension_ready
    {
        let dir = app.paths.extension.to_string_lossy().into_owned();
        return Ok(vec![WriteResult::NeedExtension {
            file: edge.clone(),
            extension_dir: dir,
        }]);
    }
    // 「たぶん持っている」を消すのは、その候補で合っていると確かめたということなので覚える
    let maybe: Vec<(String, String)> = app
        .check()
        .results
        .iter()
        .flatten()
        .filter(|r| r.status == "maybe" && !r.match_path.is_empty() && codes.iter().any(|c| ci_eq(c, &r.code)))
        .map(|r| (r.code.clone(), r.match_path.clone()))
        .collect();
    if !maybe.is_empty() {
        owned::update_links(&app.paths.links, |l| {
            for (code, path) in &maybe {
                owned::set_link(l, code, path, true);
            }
        })
        .map_err(|e| ApiError::User(format!("確かめた対応を保存できません: {e}")))?;
    }
    let folder = &s.bookmark_folder;
    let code_set: HashSet<String> = codes.iter().cloned().collect();
    let mut results = Vec::new();
    // 途中のファイルで失敗しても、先に消した分の結果をなくさない（失敗したファイルは、変えていないと知らせて次へ進む）
    let failed = |file: &str, e: ApiError| {
        let (ApiError::User(m) | ApiError::Bug(m)) = e;
        WriteResult::Skipped {
            file: file.to_string(),
            reason: format!("変えていません。{m}"),
        }
    };
    for bf in &files {
        let p = Path::new(bf);
        let profile = bookmark_file::edge_profile_dir(bf);
        if !profile.is_empty() {
            let urls = bookmark_file::delete_op_urls(folder, &codes, bookmark_file::root_index(p, folder), 30000);
            results.push(new_op(app, p, profile, urls, folder).unwrap_or_else(|e| failed(bf, e)));
            continue;
        }
        if bookmark_file::is_synced(p) {
            results.push(WriteResult::Skipped {
                file: bf.clone(),
                reason: SYNCED_OTHER_BROWSER.into(),
            });
            continue;
        }
        let running = if app.args.skip_browser_check {
            Vec::new()
        } else {
            bookmark_file::running_browsers(p)
        };
        if !running.is_empty() {
            results.push(WriteResult::BrowserRunning {
                file: bf.clone(),
                browsers: running,
            });
            continue;
        }
        let r = match bookmark_file::remove_by_code(p, &code_set, &app.paths.backups, folder) {
            Ok(r) => r,
            Err(e) => {
                results.push(failed(bf, ApiError::User(e)));
                continue;
            }
        };
        let backup = r.backup.map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
        results.push(WriteResult::Done {
            file: bf.clone(),
            removed: Some(r.removed.len()),
            count: None,
            backup,
        });
    }
    Ok(results)
}

/// 拡張機能で書き換える操作を作る（バックアップを取ってから）。戻り値は画面に返す形
pub(crate) fn new_op(app: &App, file: &Path, profile: String, urls: Vec<String>, folder: &str) -> Result<WriteResult, ApiError> {
    bookmark_file::backup_file(file, &app.paths.backups, "")
        .map_err(|e| ApiError::User(format!("ブックマークのバックアップを取れません: {e}")))?;
    let id = crate::web::hex(&crate::web::random_bytes::<6>());
    let steps = urls.len();
    app.check().ops.insert(
        id.clone(),
        BookmarkOp {
            file: file.to_path_buf(),
            profile,
            urls,
            before: HashMap::new(),
        },
    );
    Ok(WriteResult::Edge {
        id,
        file: file.to_string_lossy().into_owned(),
        folder: folder.to_string(),
        steps,
    })
}

fn no_op(app: &App, id: &str) -> Result<(), ApiError> {
    if app.check().ops.contains_key(id) {
        Ok(())
    } else {
        Err(ApiError::User("その操作はもうありません。もう一度やり直してください。".into()))
    }
}

/// 操作と回の番号を確かめる
fn op_step(app: &App, id: &str, step: i64) -> Result<usize, ApiError> {
    no_op(app, id)?;
    let st = app.check();
    if step < 0 || step as usize >= st.ops[id].urls.len() {
        return Err(ApiError::User("回数が違います。".into()));
    }
    Ok(step as usize)
}

/// 拡張機能で書き換える操作（id）の step 回目を Edge で開く。答えは開いた URL
pub fn op_open(app: &App, id: &str, step: i64) -> Result<String, ApiError> {
    let i = op_step(app, id, step)?;
    let mut st = app.check();
    let op = st.ops.get_mut(id).expect("確かめた");
    // 開く前の更新日時を覚える（前の回の書き出しを、この回の分と取り違えないように）
    let before = bookmark_file::modified(&op.file).ok_or_else(|| ApiError::User(format!("見つかりません: {}", op.file.display())))?;
    op.before.insert(i, before);
    let url = app.paths.with_extension_version(&op.urls[i]);
    if !app.args.no_browser {
        sys::shell_open("msedge.exe", Some(&format!("--profile-directory=\"{}\" {url}", op.profile)));
    }
    Ok(url)
}

/// Edge の書き出しを待つもの（op_wait で作る）
pub struct OpWait {
    file: PathBuf,
    before: SystemTime,
}

impl OpWait {
    /// Edge がブックマークを書き出すのを待つ（最大 10 秒）。答えはファイルが書き換わったか。App の順番の外で呼ぶ
    pub fn wait(&self) -> bool {
        self.wait_up_to(Duration::from_secs(10))
    }

    /// 待つ長さを変えて待つ（テスト用。ふだんは wait）
    pub fn wait_up_to(&self, limit: Duration) -> bool {
        bookmark_file::wait_file_changed(&self.file, self.before, limit)
    }
}

/// 「済んだ」：step 回目の書き出しを待つものを返す（待つのは OpWait::wait）
pub fn op_wait(app: &App, id: &str, step: i64) -> Result<OpWait, ApiError> {
    let i = op_step(app, id, step)?;
    let (file, before) = {
        let st = app.check();
        let op = &st.ops[id];
        (op.file.clone(), op.before.get(&i).copied())
    };
    let Some(before) = before else {
        return Err(ApiError::User("先に Edge で開いてください。".into()));
    };
    Ok(OpWait { file, before })
}

pub fn register_finishers(app: &mut App) {
    app.finisher("check", finish_check);
}
