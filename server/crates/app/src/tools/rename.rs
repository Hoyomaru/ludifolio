// フォルダ名をそろえる（/api/rename/*）。フォルダを集め、番号のないものを DLsite で検索し、作品名を取って名前を変える

use super::{assert_gen, assert_not_busy, new_gen, read_fake_dlsite, search_cache_path};
use crate::changes::{FolderChanges, after_folder_changes};
use crate::fsx;
use crate::identify::{self, SearchCache, SearchEntry, SearchFetch};
use crate::jobs::{JobId, JobResult, Payload};
use crate::owned;
use crate::rename::{self, RenameRow, TitleMap, title_of};
use crate::server::{ApiError, App};
use crate::settings;
use crate::stores;
use crate::title::{ci_eq, ci_key};
use crate::values::{get_ci, items, ps_string, truthy};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

/// フォルダ名をそろえる一覧
#[derive(Default)]
pub struct RenameState {
    pub targets: Vec<RenameRow>,
    pub titles: TitleMap,
    pub collected: bool,
    pub generation: String,
}

/// テスト用の検索：言葉の答えから、DLsite の返事と同じ形を作る
struct FakeSearch(Option<Value>);

impl SearchFetch for FakeSearch {
    fn fetch(&self, urls: &[String]) -> Vec<Option<String>> {
        urls.iter()
            .map(|_| match &self.0 {
                None | Some(Value::Null) => Some(r#"{"search_result":""}"#.to_string()),
                Some(Value::String(s)) if ci_eq(s, "fail") => None,
                Some(ans) => {
                    let html: String = items(ans)
                        .iter()
                        .map(|h| {
                            let f = |n: &str| h.as_object().and_then(|o| get_ci(o, n)).map(ps_string).unwrap_or_default();
                            format!(
                                r#"<dd class="work_name"><a href="https://www.dlsite.com/maniax/work/=/product_id/{}.html" title="{}">x</a></dd>"#,
                                f("code"),
                                f("title")
                            )
                        })
                        .collect();
                    Some(json!({ "search_result": html }).to_string())
                }
            })
            .collect()
    }
}

fn state_text(s: &str) -> Option<&'static str> {
    let t = match s.to_ascii_lowercase().as_str() {
        "ok" => "変えられる",
        "multi" => "複数の作品に当たる",
        "notitle" => "作品名が取れなかった",
        "exists" => "同じ名前がもうある",
        "nocode" => "番号が決まっていない",
        "dupcode" => "複数のフォルダに同じ番号",
        "pending" => "作品名を取っていない",
        "skip" => "変えない",
        _ => return None,
    };
    Some(t)
}

fn clue_text(s: &str) -> Option<&'static str> {
    let t = match s.to_ascii_lowercase().as_str() {
        "bookmark" => "ブックマークと一致",
        "inside" => "中に書いてある",
        "search-exact" => "DLsite で検索（一致）",
        "search" => "DLsite で検索（候補）",
        "manual" => "自分で入れた",
        "store" => "お店の URL",
        "" => "見つからなかった",
        _ => return None,
    };
    Some(t)
}

fn is_manual(code: &str) -> bool {
    rename::strip_prefix_ci(code, "Manual:").is_some()
}

/// 一覧に出す番号の文字（Get-RenameCodeLabel）
fn code_label(code: &str, title: &str) -> String {
    if is_manual(code) {
        return format!(
            "（自分で入れた）{}",
            format!("{} {}", stores::code_prefix(code), stores::manual_title(code)).trim()
        );
    }
    if title.is_empty() {
        code.to_string()
    } else {
        format!("{code} {title}")
    }
}

fn time_text(t: std::time::SystemTime) -> String {
    DateTime::<Local>::from(t).format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// フォルダ名をそろえる画面に渡すもの（GET /api/rename の中身）
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RenameView {
    pub collected: bool,
    /// 一覧の世代（操作のときに送り返す）
    #[serde(rename = "gen")]
    pub generation: String,
    pub rows: Vec<RenameRowView>,
    /// 名前を変えた記録（新しい順）
    pub logs: Vec<RenameLog>,
}

/// フォルダ 1 つ（id は一覧の中の番号）
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameRowView {
    pub id: usize,
    pub old_name: String,
    pub path: String,
    pub is_archive: bool,
    pub code: String,
    pub code_label: String,
    /// 番号の候補
    pub choices: Vec<CodeChoice>,
    pub new_name: String,
    pub clue: String,
    pub clue_text: Option<&'static str>,
    pub how: String,
    pub state: String,
    pub state_text: Option<&'static str>,
    pub auto: bool,
    pub can_edit_code: bool,
    /// 自分で調べるときの手がかり（番号を変えられる行だけ）
    pub words: Vec<ClueWord>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CodeChoice {
    pub code: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClueWord {
    pub kind: String,
    pub text: String,
    pub term: String,
}

/// 名前を変えた記録 1 つ
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RenameLog {
    pub name: String,
    pub path: String,
    pub at: String,
    /// 変えたフォルダの数
    pub count: usize,
}

/// 名前を変えた記録の一覧（新しい順）
fn rename_logs(dir: &Path) -> Vec<RenameLog> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut logs: Vec<(std::time::SystemTime, RenameLog)> = platform::sys::find_names(&dir.to_string_lossy(), "rename-*.json", false)
        .into_iter()
        .filter(|n| !n.to_ascii_lowercase().ends_with(".links.json"))
        .filter_map(|n| {
            let p = dir.join(&n);
            let m = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
            let at = m.modified().unwrap_or(std::time::UNIX_EPOCH);
            let count = rename::read_log_entries(&p)
                .map(|es| {
                    es.iter()
                        .filter(|e| e.as_object().and_then(|o| get_ci(o, "done")).is_some_and(truthy))
                        .count()
                })
                .unwrap_or(0);
            Some((
                at,
                RenameLog {
                    path: p.to_string_lossy().into_owned(),
                    name: n,
                    at: time_text(at),
                    count,
                },
            ))
        })
        .collect();
    // Sort-Object LastWriteTime -Descending
    crate::values::ps_sort(&mut logs, &|a, b| b.0.cmp(&a.0));
    logs.into_iter().map(|x| x.1).collect()
}

/// 画面に出す一覧（Get-RenameDto）
fn rename_dto(app: &App, st: &RenameState) -> RenameView {
    let rows = st
        .targets
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let title = |c: &str| title_of(&st.titles, c).cloned().unwrap_or_default();
            let choice = |c: &str, ti: &str| CodeChoice {
                code: c.to_string(),
                label: code_label(c, ti),
            };
            let mut choices: Vec<CodeChoice> = t.choices.iter().map(|(c, ti)| choice(c, ti)).collect();
            if !t.code.is_empty() && !t.choices.iter().any(|(c, _)| ci_eq(c, &t.code)) {
                choices.insert(0, choice(&t.code, &title(&t.code)));
            }
            let can_edit = t.state != "multi" && t.clue != "bookmark";
            // 自分で調べるときの手がかり。番号を変えられる行だけ
            let words = if can_edit {
                t.words
                    .iter()
                    .map(|w| ClueWord {
                        kind: w.kind.clone(),
                        text: w.text.clone(),
                        term: w.term.clone(),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            RenameRowView {
                id: i,
                old_name: t.old_name.clone(),
                path: t.path.clone(),
                is_archive: t.is_archive,
                code: t.code.clone(),
                code_label: if t.code.is_empty() {
                    String::new()
                } else {
                    code_label(&t.code, &title(&t.code))
                },
                choices,
                new_name: t.new_name.clone(),
                clue: t.clue.clone(),
                clue_text: clue_text(&t.clue),
                how: t.how.clone(),
                state: t.state.clone(),
                state_text: state_text(&t.state),
                auto: t.auto,
                can_edit_code: can_edit,
                words,
            }
        })
        .collect();
    RenameView {
        collected: st.collected,
        generation: st.generation.clone(),
        rows,
        logs: rename_logs(&app.paths.rename_logs),
    }
}

/// フォルダ名をそろえる一覧
pub fn rename_view(app: &App) -> RenameView {
    let st = app.rename();
    rename_dto(app, &st)
}

/// まだ検索していない言葉（Get-RenameSearchTerms）
fn rename_search_terms(st: &RenameState, cache: &SearchCache) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in st.targets.iter().filter(|t| t.state == "nocode" && !t.term.is_empty()) {
        if !out.contains(&t.term) {
            out.push(t.term.clone());
        }
    }
    out.retain(|t| identify::search_needed(cache, t));
    out
}

/// まだ作品名を取っていない番号（Get-RenameNeedTitles）
fn rename_need_titles(st: &RenameState) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in st.targets.iter().filter(|t| t.state == "pending" || t.state == "notitle") {
        if !t.code.is_empty() && title_of(&st.titles, &t.code).is_none() && !out.contains(&t.code) {
            out.push(t.code.clone());
        }
    }
    out
}

/// 名前を変えるフォルダを集めた結果（裏の処理 rename-collect の結果。一覧は RenameView で読む）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameCollected {
    pub count: usize,
    /// DLsite で検索する言葉の数
    pub search_terms: usize,
    /// 作品名を取る番号の数
    pub need_titles: usize,
}

impl JobResult for RenameCollected {}

/// DLsite で検索した結果（裏の処理 rename-search の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameSearched {
    pub searched: usize,
    /// つながらないことが続いて止めた
    pub gave_up: bool,
    pub need_titles: usize,
}

impl JobResult for RenameSearched {}

/// 作品名を取った結果（裏の処理 rename-titles の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TitlesFetched {
    pub fetched: usize,
    /// 頼んだ番号のうち、取れなかった数
    pub failed: usize,
}

impl JobResult for TitlesFetched {}

/// 名前を変えるフォルダを集める裏の処理を始める。答えは処理の id（結果は RenameCollected）
pub fn start_rename_collect(app: &App) -> Result<JobId<RenameCollected>, ApiError> {
    let s = settings::current(app)?;
    if s.game_dirs.is_empty() {
        return Err(ApiError::User("設定で「ゲームフォルダ」を足してください。".into()));
    }
    let exclude = crate::check::matched_paths(app);
    // 前に集めたときに取った作品名（あるものは、集め終わるとすぐ名前を作る）
    let titles = app.rename().titles.clone();
    let (links_path, backup_dir, log_dir) = (app.paths.links.clone(), app.paths.backups.clone(), app.paths.rename_logs.clone());
    let id = app
        .jobs
        .start_for(
            "rename-collect",
            Box::new(move |ctx| {
                ctx.message("ゲームフォルダを調べています…");
                let cands = owned::game_candidates(&s.game_dirs, s.depth)?.0;
                ctx.check_cancel()?;
                ctx.message("名前を変えるフォルダを集めています…");
                let links = owned::read_links(&links_path)?;
                let wish = crate::updates::owned_wishlist(&s.sources, &s.bookmark_folder, &backup_dir)?;
                let known = rename::rename_targets(&wish, &cands, s.threshold, Some(&links), &s.game_dirs);
                let mut excl = exclude;
                excl.extend(known.iter().map(|t| t.path.clone()));
                excl.extend(rename::renamed_paths(&log_dir));
                ctx.message("ブックマークにない作品を調べています…");
                let unknown = rename::unknown_targets(&cands.list, &excl, &s.game_dirs, &|i, n| ctx.progress(i as i64, n as i64));
                let mut targets = known;
                targets.extend(unknown);
                let lens = rename::measure_paths(&rename::unmeasured_paths(&targets, |c| title_of(&titles, c).is_some()));
                rename::set_inner_lengths(&mut targets, &lens);
                ctx.keep(targets);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)?;
    Ok(id)
}

fn finish_rename_collect(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let targets = payload
        .and_then(|p| p.0.downcast::<Vec<RenameRow>>().ok())
        .ok_or_else(|| ApiError::Bug("集めた一覧がありません".into()))?;
    // 前の検索の結果は、読めなくても集めた一覧は出す（書かないので、中身は消えない）
    let cache = identify::read_search_cache(&search_cache_path(app)).unwrap_or_default();
    let mut st = app.rename();
    st.targets = *targets;
    st.collected = true;
    st.generation = new_gen();
    rename::set_search_results(&mut st.targets, &cache);
    let titles = st.titles.clone();
    rename::update_target_states(&mut st.targets, &titles);
    Ok(RenameCollected {
        count: st.targets.len(),
        search_terms: rename_search_terms(&st, &cache).len(),
        need_titles: rename_need_titles(&st).len(),
    }
    .into_value())
}

/// 検索の結果（裏の処理から後始末へ）
struct SearchOutput {
    results: Vec<(String, SearchEntry)>,
    searched: usize,
    gave_up: bool,
}

fn not_collected() -> ApiError {
    ApiError::User("先に「名前を変えるものを集める」を押してください。".into())
}

/// 番号のないフォルダの言葉を DLsite で検索する裏の処理を始める。答えは処理の id（結果は RenameSearched）と、検索する言葉の数。
/// 言葉を 1 件ずつ検索する。1 件ごとに 800 ミリ秒あけ、つながらないことが 3 回続いたら止める
pub fn start_rename_search(app: &App) -> Result<(JobId<RenameSearched>, usize), ApiError> {
    if !app.rename().collected {
        return Err(not_collected());
    }
    let terms = rename_search_terms(&app.rename(), &identify::read_search_cache(&search_cache_path(app))?);
    let fake = read_fake_dlsite(app)?;
    let n = terms.len();
    let id = app
        .jobs
        .start_for(
            "rename-search",
            Box::new(move |ctx| {
                let mut out = SearchOutput {
                    results: Vec::new(),
                    searched: 0,
                    gave_up: false,
                };
                let mut fail_run = 0;
                ctx.progress(0, terms.len() as i64);
                for term in &terms {
                    if ctx.cancelled() {
                        break;
                    }
                    ctx.message("DLsite で検索しています…（止めても、そこまでの結果は使えます）");
                    ctx.progress(out.searched as i64, terms.len() as i64);
                    let cancelled = || ctx.cancelled();
                    let r = match &fake {
                        Some(f) => {
                            let ans = crate::values::get_ci(&f.search, term).cloned();
                            identify::search_dlsite_with_fallback(term, &FakeSearch(ans), 0, &cancelled)
                        }
                        None => identify::search_dlsite_with_fallback(term, &identify::NetSearch, 800, &cancelled),
                    };
                    let ok = r.ok;
                    out.results.push((
                        term.clone(),
                        SearchEntry {
                            ok,
                            at: Local::now().format("%Y-%m-%d").to_string(),
                            hits: r.hits,
                            v: 2,
                        },
                    ));
                    out.searched += 1;
                    ctx.progress(out.searched as i64, terms.len() as i64);
                    if ok {
                        fail_run = 0;
                    } else {
                        fail_run += 1;
                        if fail_run >= 3 {
                            out.gave_up = true;
                            break;
                        }
                    }
                    if fake.is_none() {
                        for _ in 0..8 {
                            if ctx.cancelled() {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                    }
                }
                ctx.keep(out);
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)?;
    Ok((id, n))
}

fn finish_rename_search(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let out = payload
        .and_then(|p| p.0.downcast::<SearchOutput>().ok())
        .ok_or_else(|| ApiError::Bug("検索の結果がありません".into()))?;
    let path = search_cache_path(app);
    let saved = identify::read_search_cache(&path);
    // 前の結果を読めなければ書かない（今回の分だけで上書きすると、前の分が消える）
    let can_save = saved.is_ok();
    let mut cache = saved.unwrap_or_default();
    for (k, e) in out.results {
        cache.set(&k, e);
    }
    // 書けなくても、今回の一覧には使う
    if can_save {
        let _ = identify::save_search_cache(&path, &cache);
    }
    let mut st = app.rename();
    rename::set_search_results(&mut st.targets, &cache);
    let titles = st.titles.clone();
    rename::update_target_states(&mut st.targets, &titles);
    Ok(RenameSearched {
        searched: out.searched,
        gave_up: out.gave_up,
        need_titles: rename_need_titles(&st).len(),
    }
    .into_value())
}

/// 作品名を取った結果
struct TitlesOutput {
    titles: TitleMap,
    /// フォルダごとの、中のパスの長さ
    lens: HashMap<String, usize>,
    codes: Vec<String>,
}

/// 正式な作品名を取る裏の処理を始める（送るのは番号だけ）。code が空なら、作品名を取っていない番号を全部。
/// code を渡すと、その番号だけ取る（一覧で番号を入れたとき）。答えは処理の id（結果は TitlesFetched）
pub fn start_rename_titles(app: &App, code: &str) -> Result<JobId<TitlesFetched>, ApiError> {
    let (codes, paths) = {
        let st = app.rename();
        if !st.collected {
            return Err(not_collected());
        }
        let one = code.trim().to_string();
        let codes = if one.is_empty() {
            rename_need_titles(&st)
        } else if title_of(&st.titles, &one).is_none() && st.targets.iter().any(|t| ci_eq(&t.code, &one)) {
            vec![one]
        } else {
            Vec::new()
        };
        let paths = rename::unmeasured_paths(&st.targets, |c| codes.iter().any(|x| ci_eq(x, c)));
        (codes, paths)
    };
    let fake = read_fake_dlsite(app)?;
    let id = app
        .jobs
        .start_for(
            "rename-titles",
            Box::new(move |ctx| {
                ctx.message("作品名を取っています…（送るのは番号だけ）");
                let titles = match fake {
                    Some(f) => {
                        let mut t = TitleMap::new();
                        for c in &codes {
                            if let Some(v) = get_ci(&f.titles, c).filter(|v| truthy(v)) {
                                t.insert(ci_key(c), ps_string(v));
                            }
                        }
                        t
                    }
                    None => stores::store_titles(&codes).titles,
                };
                ctx.check_cancel()?;
                ctx.message("新しい名前を作っています…");
                let lens = rename::measure_paths(&paths);
                ctx.keep(TitlesOutput { titles, lens, codes });
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)?;
    Ok(id)
}

fn finish_rename_titles(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let out = payload
        .and_then(|p| p.0.downcast::<TitlesOutput>().ok())
        .ok_or_else(|| ApiError::Bug("作品名の結果がありません".into()))?;
    let mut st = app.rename();
    let fetched = out.titles.len();
    st.titles.extend(out.titles);
    rename::set_inner_lengths(&mut st.targets, &out.lens);
    let titles = st.titles.clone();
    rename::update_target_states(&mut st.targets, &titles);
    // 取れなかった数は、頼んだ番号のうちで数える（一覧のほかの「作品名を取っていない」行は数えない）
    let failed = out
        .codes
        .iter()
        .filter(|c| !c.is_empty() && title_of(&st.titles, c).is_none())
        .count();
    Ok(TitlesFetched { fetched, failed }.into_value())
}

/// 番号を変えられる行（Get-RenameTarget）
fn rename_target_index(st: &RenameState, i: usize) -> Result<usize, ApiError> {
    if i >= st.targets.len() {
        return Err(ApiError::User(
            "その行はもうありません。「集め直す」からやり直してください。".into(),
        ));
    }
    let t = &st.targets[i];
    if t.state == "multi" || t.clue == "bookmark" {
        return Err(ApiError::User("この行の番号は変えられません。".into()));
    }
    Ok(i)
}

/// 行に番号を入れた答え
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeSet {
    /// お店の作品で、作品名を入れてもらう
    pub need_title: bool,
    /// 作品名をまだ取っていない（画面が続けて start_rename_titles を code で呼ぶ）
    pub fetch_title: bool,
    pub code: String,
    /// お店の番号（お店の作品のときだけ。ほかは空）
    pub store: String,
    pub list: RenameView,
}

/// 行（id）に番号（RJ 番号・お店の URL など）を入れる。gen は一覧の世代
pub fn set_rename_code(app: &App, id: usize, generation: &str, text: &str) -> Result<CodeSet, ApiError> {
    let mut st = app.rename();
    assert_gen(generation, &st.generation)?;
    let i = rename_target_index(&st, id)?;
    let t = &mut st.targets[i];
    let clue = t.clue.clone();
    if !rename::set_target_code(t, text) {
        return Err(ApiError::User(
            "RJ番号（RJ01234567 など）か、DLsite・Steam・FANZA・BOOTH・Getchu・DiGiket・メロンブックス・とらのあな・Gyutto・Fantia の作品ページの URL を入れてください。ほかのお店の作品は、作品名を入れてください。".into(),
        ));
    }
    t.clue = if clue == "inside" {
        "inside"
    } else if stores::is_store_code(&t.code) {
        "store"
    } else {
        "search"
    }
    .into();
    let titles = st.titles.clone();
    rename::update_target_states(&mut st.targets, &titles);
    // 作品名はここで取らない（お店が遅いと最長 30 秒、画面全体が止まるため）。
    // fetchTitle のときは、画面が続けて /api/rename/titles に code を送り、裏の処理で取る（進み具合と「やめる」が出る）
    let code = st.targets[i].code.clone();
    let have = title_of(&st.titles, &code);
    let fetch = have.is_none();
    let is_store = stores::is_store_code(&code);
    let need_title = is_store && !fetch && have.is_none_or(|t| t.is_empty());
    Ok(CodeSet {
        need_title,
        fetch_title: fetch,
        store: if is_store { code.clone() } else { String::new() },
        code,
        list: rename_dto(app, &st),
    })
}

/// 行（id）に、自分で調べた作品名（と、お店）を入れる。答えは入れたあとの一覧
pub fn set_rename_manual(app: &App, id: usize, generation: &str, store: &str, title: &str) -> Result<RenameView, ApiError> {
    let mut st = app.rename();
    assert_gen(generation, &st.generation)?;
    let i = rename_target_index(&st, id)?;
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err(ApiError::User("作品名を入れてください。".into()));
    }
    let code = rename::set_target_manual(&mut st.targets[i], store, &title);
    st.titles.insert(ci_key(&code), title);
    let titles = st.titles.clone();
    rename::update_target_states(&mut st.targets, &titles);
    Ok(rename_dto(app, &st))
}

/// フォルダ名を変えた答え
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Applied {
    pub done: usize,
    /// 名前を変えた記録（戻すときに使う）
    pub log: String,
    pub failed: Vec<FailedRename>,
    /// 名前は変えたが、うまくいかなかったこと（記録を書けないなど）
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedRename {
    pub old_name: String,
    pub reason: String,
}

/// チェックした行（ids）のフォルダ名を変える
pub fn apply_rename(app: &App, generation: &str, ids: &[i32]) -> Result<Applied, ApiError> {
    let mut st = app.rename();
    assert_gen(generation, &st.generation)?;
    assert_not_busy(app)?;
    if ids.is_empty() {
        return Err(ApiError::User("名前を変えるフォルダにチェックを入れてください。".into()));
    }
    let n = st.targets.len();
    let picked: Vec<String> = ids
        .iter()
        .filter(|&&i| i >= 0 && (i as usize) < n)
        .map(|&i| st.targets[i as usize].path.clone())
        .collect();
    app.assert_not_playing(&picked, "名前を変えてください")?;
    for (i, t) in st.targets.iter_mut().enumerate() {
        if t.state == "ok" && !ids.contains(&(i as i32)) {
            t.state = "skip".into();
        }
    }
    let todo: Vec<rename::RenameTarget> = st
        .targets
        .iter()
        .filter(|t| t.state == "ok")
        .map(|t| rename::RenameTarget {
            path: t.path.clone(),
            old_name: t.old_name.clone(),
            new_name: t.new_name.clone(),
            new_path: t.new_path.clone(),
        })
        .collect();
    let r = rename::invoke_folder_rename(&todo, &app.paths.rename_logs, Some(&app.paths.links));
    // 名前が変わったもの（新しい名前があり、元の名前がない）
    let is_moved = |t: &RenameRow| !t.new_path.is_empty() && Path::new(&t.new_path).exists() && !Path::new(&t.path).exists();
    // 途中で失敗しても、選ばなかった行（skip）を残さない（残すとチェックを入れられなくなる）。
    // 変わったものはライブラリの目録に伝え、一覧から外す（もう一度集め直せば、残りが出る）
    let mut notes = Vec::new();
    if let Ok(r) = &r {
        notes = after_folder_changes(
            app,
            &FolderChanges {
                moves: &r.moves,
                ..Default::default()
            },
        );
    } else {
        // 途中まで変わったかもしれない
        crate::check::clear_candidates(app);
    }
    st.targets.retain(|t| t.state != "done" && !is_moved(t));
    for t in st.targets.iter_mut().filter(|t| t.state == "skip") {
        t.state = "pending".into();
    }
    let titles = st.titles.clone();
    rename::update_target_states(&mut st.targets, &titles);
    st.generation = new_gen();
    let r = r.map_err(|e| ApiError::Bug(format!("名前を変えた記録を書けません: {}", fsx::error_text(&e))))?;
    notes.splice(0..0, r.notes);
    let failed = r
        .failed
        .iter()
        .map(|(n, why)| FailedRename {
            old_name: n.clone(),
            reason: why.clone(),
        })
        .collect();
    Ok(Applied {
        done: r.done,
        log: r.log,
        failed,
        notes,
    })
}

/// フォルダ名を変えた記録（log）で元に戻す（フォルダ名をそろえる画面から）
pub fn undo_rename(app: &App, log: &str) -> Result<crate::updates::Undone, ApiError> {
    assert_not_busy(app)?;
    crate::updates::undo_rename(app, log)
}

pub(super) fn register_finishers(app: &mut App) {
    app.finisher("rename-collect", finish_rename_collect);
    app.finisher("rename-search", finish_rename_search);
    app.finisher("rename-titles", finish_rename_titles);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    fn row(code: &str, path: &str, state: &str) -> RenameRow {
        RenameRow::new(
            code,
            path,
            path.rsplit(ludifolio_core::pathsep::SEP).next().unwrap(),
            false,
            "",
            state,
            "inside",
            true,
        )
    }

    #[test]
    fn states_and_search_results() {
        let d = temp_dir("tools-states");
        std::fs::create_dir_all(d.join("RJ01000003 もうある")).unwrap();
        let p = |n: &str| d.join(n).to_string_lossy().into_owned();
        let mut rows = vec![
            row("RJ01000001", &p("a"), "pending"),
            row("rj01000001", &p("b"), "pending"),
            row("RJ01000002", &p("c"), "skip"),
            row("RJ01000003", &p("d"), "pending"),
            row("RJ01000004", &p("e"), "pending"),
            row("", &p("f"), "nocode"),
        ];
        let mut titles = TitleMap::new();
        titles.insert(ci_key("RJ01000001"), "x".into());
        titles.insert(ci_key("RJ01000003"), "もうある".into());
        rename::update_target_states(&mut rows, &titles);
        let states: Vec<&str> = rows.iter().map(|r| r.state.as_str()).collect();
        assert_eq!(states, ["dupcode", "dupcode", "skip", "exists", "notitle", "nocode"]);

        // 検索の結果：ゲームの中の作品名で、整えた作品名が同じものが 1 つだけなら自動で決める
        rows[5].term = "架空の館".into();
        rows[5].from_inner_title = true;
        rows[5].choices = vec![("RJ01000009".into(), String::new())];
        let mut cache = SearchCache::default();
        let hit = |c: &str, t: &str| identify::Hit {
            code: c.into(),
            title: t.into(),
            floor: "maniax".into(),
        };
        cache.set(
            "架空の館",
            SearchEntry {
                ok: true,
                at: "2026-12-12".into(),
                hits: vec![
                    hit("rj01000009", "別"),
                    hit("RJ01000010", "架空の館"),
                    hit("RJ01000010", "架空の館"),
                ],
                v: 2,
            },
        );
        rename::set_search_results(&mut rows, &cache);
        assert_eq!(
            (rows[5].code.as_str(), rows[5].clue.as_str(), rows[5].state.as_str()),
            ("RJ01000010", "search-exact", "pending")
        );
        // 前からある候補（大文字小文字を区別しない）は足さず、検索結果の中の重なりも 1 つにする
        let codes: Vec<&str> = rows[5].choices.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(codes, ["RJ01000009", "RJ01000010"]);
    }

    #[test]
    fn search_cache_and_fallback() {
        let d = temp_dir("tools-cache");
        let path = d.join("dlsite-search-cache.json");
        let mut c = SearchCache::default();
        c.set(
            "Abc",
            SearchEntry {
                ok: true,
                at: "2026-12-12".into(),
                hits: vec![],
                v: 1,
            },
        );
        c.set(
            "ok",
            SearchEntry {
                ok: true,
                at: "x".into(),
                hits: vec![],
                v: 2,
            },
        );
        c.set(
            "ABC",
            SearchEntry {
                ok: false,
                at: "y".into(),
                hits: vec![],
                v: 2,
            },
        );
        identify::save_search_cache(&path, &c).unwrap();
        let back = identify::read_search_cache(&path).unwrap();
        assert_eq!(back.len(), 2);
        assert!(identify::search_needed(&back, "abc"));
        assert!(!identify::search_needed(&back, "OK"));
        assert!(identify::search_needed(&back, "ない"));
        std::fs::write(&path, "{ 壊れた").unwrap();
        assert!(identify::read_search_cache(&path).unwrap().is_empty());
        assert!(
            std::fs::read_dir(&d)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().contains(".broken-"))
        );

        // 0 件なら短くした言葉で検索し直す（日本語を含む言葉だけ）
        struct Count(std::sync::Mutex<Vec<String>>);
        impl SearchFetch for Count {
            fn fetch(&self, urls: &[String]) -> Vec<Option<String>> {
                self.0.lock().unwrap().push(urls[0].clone());
                let hit = urls[0].ends_with(&format!("/keyword/{}/", identify::escape_data_string("かくう")));
                urls.iter()
                    .map(|_| {
                        Some(if hit {
                            json!({ "search_result": r#"<dd class="work_name"><a href="/product_id/RJ01000001.html" title="館">x</a></dd>"# }).to_string()
                        } else {
                            r#"{"search_result":""}"#.to_string()
                        })
                    })
                    .collect()
            }
        }
        let f = Count(std::sync::Mutex::new(Vec::new()));
        let r = identify::search_dlsite_with_fallback("かくう ん", &f, 0, &|| false);
        assert!(r.ok);
        assert_eq!((r.used_term.as_str(), r.hits.len()), ("かくう", 2));
        assert_eq!(f.0.lock().unwrap().len(), 2);
        let r = identify::search_dlsite_with_fallback("abc def", &f, 0, &|| false);
        assert!(r.ok && r.hits.is_empty());
        assert_eq!(f.0.lock().unwrap().len(), 3);
    }

    #[test]
    fn store_codes() {
        assert_eq!(
            stores::to_store_code("https://www.dlsite.com/maniax/work/=/product_id/rj01000001.html"),
            "RJ01000001"
        );
        assert_eq!(
            stores::to_store_code("https://store.steampowered.com/agecheck/app/1234560/"),
            "Steam 1234560"
        );
        assert_eq!(stores::to_store_code(" STEAM 5 "), "Steam 5");
        assert_eq!(
            stores::to_store_code("https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=D_123/"),
            "FANZA d_123"
        );
        assert_eq!(stores::to_store_code("https://circle.booth.pm/items/42"), "BOOTH 42");
        assert_eq!(stores::to_store_code("https://www.getchu.com/item/55/"), "Getchu 55");
        assert_eq!(
            stores::to_store_code("https://www.digiket.com/work/show/_data/ID=itm0099/"),
            "DiGiket ITM0099"
        );
        assert_eq!(stores::to_store_code("なにか"), "");
        let m = stores::manual_code(" 店 ", " 題 ");
        assert_eq!(
            (stores::code_prefix(&m), stores::manual_title(&m)),
            ("店".to_string(), "題".to_string())
        );
        assert_eq!(code_label(&m, ""), "（自分で入れた）店 題");
        assert_eq!(code_label("RJ01000001", "館"), "RJ01000001 館");
    }
}
