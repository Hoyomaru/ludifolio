// 新しく手に入れた作品を取り込む：落としたアーカイブ（か、展開したフォルダ）を、ゲームフォルダに「番号 作品名 v版」の名前で置き、
// ライブラリに足して、表紙も取る。持っている作品の新しい版は、mod.rs の「新しい版を取り込む」を使う（セーブを引き継ぐため）。
// ネットに送るのは作品の番号だけ（作品名を取る・表紙を取るとき）

use super::expand::Prog;
use super::{Password, Place, SevenZip, archive_files, archive_problem, has_game, path_root, place, recycle_archive};
use crate::covers;
use crate::dedupe;
use crate::fsx;
use crate::identify;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::library;
use crate::owned::leaf;
use crate::rename::{self, join};
use crate::server::{ApiError, App};
use crate::settings;
use crate::stores;
use crate::title::{ci_eq, ci_key};
use crate::updates::{BUSY, folder_version, folder_version_text};
use crate::values::{get_ci, ps_string, truthy};
use crate::work_info;
use ludifolio_core::pathsep::SEP;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// 選んだものの名前から読んだこと（画面の欄の最初の値）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewWorkGuess {
    pub code: String,
    pub title: String,
    pub version: String,
    pub source_is_archive: bool,
}

/// アーカイブ（か展開したフォルダ）の名前から、番号・作品名・版を読む。気になるリストにある番号なら、作品名はそこから。
/// 落とし先の中のフォルダに入っているアーカイブで、番号や版がフォルダの名前にだけあれば、そちらから読む
pub fn guess_new_work(app: &App, source: &str) -> Result<NewWorkGuess, ApiError> {
    let source = source.trim().trim_end_matches(SEP);
    let is_archive = Path::new(source).is_file();
    let name = if is_archive {
        super::name_without_ext(source)
    } else {
        leaf(source).to_string()
    };
    let mut version = folder_version(&name);
    let mut code = identify::work_code(&name);
    let mut name = name;
    if is_archive && (code.is_empty() || version.is_empty()) {
        let folder = crate::arrivals::folder_name(app, source);
        if version.is_empty() {
            version = folder_version(&folder);
        }
        let in_folder = identify::work_code(&folder);
        if code.is_empty() && !in_folder.is_empty() {
            (code, name) = (in_folder, folder);
        }
    }
    let wished = crate::check::results(app)
        .into_iter()
        .flatten()
        .find(|r| !code.is_empty() && ci_eq(&r.code, &code) && r.title != crate::owned::NO_TITLE)
        .map(|r| r.title);
    // 番号そのものは作品名ではない
    let from_name = || {
        let bare = if code.is_empty() { name.clone() } else { name.replace(&code, " ") };
        identify::new_search_term(&bare, false)
    };
    Ok(NewWorkGuess {
        title: wished.unwrap_or_else(from_name),
        version,
        source_is_archive: is_archive,
        code,
    })
}

/// 取り込むもの
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewWork {
    pub source: String,
    /// 番号か、作品ページの URL（わからなければ空）
    pub code: String,
    pub title: String,
    /// 版（わからなければ空）
    pub version: String,
    /// 置く先（設定のゲームフォルダのどれか）
    pub game_dir: String,
}

#[derive(Debug, Clone)]
struct Plan {
    source: String,
    is_archive: bool,
    code: String,
    title: String,
    version: String,
    dir: String,
    new_name: String,
}

/// 「番号 作品名 v版」。inner は中のいちばん長いパスの長さ（長すぎるとき、作品名を短くする）
fn new_name(code: &str, title: &str, version: &str, dir: &str, inner: usize) -> String {
    let old = if version.is_empty() {
        "x".to_string()
    } else {
        format!("x {version}")
    };
    rename::new_rename_name(&stores::code_prefix(code), title, &old, false, dir, inner)
}

/// 入れた番号（か URL）。空ならよし、読めなければ Err
fn read_code(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    let code = stores::to_store_code(text);
    if code.is_empty() {
        return Err("番号（RJ01234567 など）か、作品ページの URL を入れてください。わからなければ空のままで取り込めます。".into());
    }
    Ok(code)
}

fn plan(w: &NewWork, game_dirs: &[String]) -> Result<Plan, String> {
    let source = w.source.trim();
    if source.is_empty() {
        return Err("取り込むアーカイブか、展開したフォルダを選んでください。".into());
    }
    let source = fsx::full_path(source)
        .ok_or_else(|| format!("その場所は使えません: {source}"))?
        .trim_end_matches(SEP)
        .to_string();
    let is_archive = Path::new(&source).is_file();
    if !is_archive && !Path::new(&source).is_dir() {
        return Err(format!("見つかりません: {source}"));
    }
    let dir = game_dirs
        .iter()
        .map(|d| d.trim_end_matches(SEP))
        .find(|d| !d.is_empty() && ci_eq(d, w.game_dir.trim_end_matches(SEP)))
        .ok_or("置く先のゲームフォルダを選んでください（設定の「ゲームフォルダ」にあるもの）。")?
        .to_string();
    if !Path::new(&dir).is_dir() {
        return Err(format!("置く先のゲームフォルダが見つかりません: {dir}"));
    }
    if is_archive {
        if let Some(why) = archive_problem(&source) {
            return Err(why.into());
        }
    } else {
        if game_dirs.iter().any(|g| !g.is_empty() && rename::same_or_under(g, &source)) {
            return Err("ゲームフォルダそのもの（とそれを含むフォルダ）は選べません。".into());
        }
        if !ci_eq(&path_root(&source), &path_root(&dir)) {
            return Err(
                "置く先と別のドライブのフォルダは取り込めません。アーカイブを選ぶか、フォルダを置く先と同じドライブへ移してから選んでください。"
                    .into(),
            );
        }
        if !has_game(&source) {
            return Err("そのフォルダにはゲームが見つかりません（.exe・www などがありません）。".into());
        }
    }
    let code = read_code(&w.code)?;
    let title = w.title.trim().to_string();
    if title.is_empty() {
        return Err("作品名を入れてください。番号があれば、「お店から作品名を取る」で入れられます。".into());
    }
    let version = folder_version_text(&w.version);
    let name = new_name(&code, &title, &version, &dir, 0);
    if name.is_empty() {
        return Err("その作品名はフォルダ名にできません。".into());
    }
    if !version.is_empty() && folder_version(&name).is_empty() {
        return Err(format!(
            "「{version}」はフォルダ名の版として読めない形です。数字と . - _ で入れてください（1.10 / v1.10 / 2023-11-13 など）。わからなければ空のままで取り込めます。"
        ));
    }
    if !ci_eq(&join(&dir, &name), &source) && Path::new(&join(&dir, &name)).exists() {
        return Err(format!("同じ名前のものがもうあります: {name}"));
    }
    Ok(Plan {
        source,
        is_archive,
        code,
        title,
        version,
        dir,
        new_name: name,
    })
}

/// 同じ番号の、もう持っているもの（ライブラリの目録と、ゲームフォルダの直下）
fn same_works(app: &App, p: &Plan, game_dirs: &[String]) -> Vec<String> {
    if p.code.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = library::read_catalog(&app.paths.library)
        .map(|c| c.items)
        .unwrap_or_default()
        .into_iter()
        .filter(|i| ci_eq(&i.code, &p.code) && Path::new(&i.path).exists())
        .map(|i| i.path)
        .collect();
    for d in game_dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if ci_eq(&identify::work_code(&name), &p.code) {
                out.push(e.path().to_string_lossy().into_owned());
            }
        }
    }
    let mut seen: Vec<String> = vec![ci_key(&p.source)];
    out.retain(|x| {
        let k = ci_key(x.trim_end_matches(SEP));
        let new = !seen.contains(&k);
        seen.push(k);
        new
    });
    out
}

/// 取り込みの下見（何も変えない）
#[derive(Debug, Clone, PartialEq)]
pub struct NewWorkPreview {
    pub new_name: String,
    pub source_name: String,
    pub source_is_archive: bool,
    pub source_can_recycle: bool,
    /// アーカイブのファイルの数（分割した rar なら全部。フォルダなら 0）
    pub source_files: usize,
    /// 入れた番号（URL を入れたときも番号）
    pub code: String,
    /// 同じ番号の、もう持っているもの
    pub same: Vec<String>,
}

pub fn preview_new_work(app: &App, w: &NewWork) -> Result<NewWorkPreview, ApiError> {
    let s = settings::current(app)?;
    let p = plan(w, &s.game_dirs).map_err(ApiError::User)?;
    Ok(NewWorkPreview {
        same: same_works(app, &p, &s.game_dirs),
        source_name: leaf(&p.source).to_string(),
        source_is_archive: p.is_archive,
        source_can_recycle: p.is_archive && dedupe::recycle_available(&p.source),
        source_files: if p.is_archive { archive_files(&p.source).len() } else { 0 },
        new_name: p.new_name,
        code: p.code,
    })
}

/// お店から取った作品名（裏の処理 new-work-title の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StoreTitle {
    pub code: String,
    pub title: String,
}

impl JobResult for StoreTitle {}

/// 番号（か作品ページの URL）から、お店の作品名を取る裏の処理を始める（送るのは番号だけ）
pub fn start_new_work_title(app: &App, code: &str) -> Result<JobId<StoreTitle>, ApiError> {
    let code = read_code(code).map_err(ApiError::User)?;
    if code.is_empty() {
        return Err(ApiError::User(
            "先に番号（RJ01234567 など）か、作品ページの URL を入れてください。".into(),
        ));
    }
    let fake = crate::tools::read_fake_dlsite(app)?;
    app.jobs
        .start_for(
            "new-work-title",
            Box::new(move |ctx| {
                ctx.message("作品名を取っています…（送るのは番号だけ）");
                let title = match fake {
                    Some(f) => get_ci(&f.titles, &code).filter(|v| truthy(v)).map(ps_string),
                    None => stores::store_titles(std::slice::from_ref(&code)).titles.remove(&ci_key(&code)),
                }
                .filter(|t| !t.is_empty())
                .ok_or_else(|| {
                    JobError::User("作品名を取れませんでした。番号が合っているか確かめるか、作品名を自分で入れてください。".into())
                })?;
                Ok(StoreTitle { code, title }.into_value())
            }),
        )
        .map_err(ApiError::User)
}

/// 取り込むときの扱い
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewWorkChoice {
    /// うまくいったら、落としたアーカイブをごみ箱へ送る
    pub recycle_archive: bool,
    /// お店から表紙も取る
    pub get_cover: bool,
    pub password: Password,
}

/// 取り込んだ結果（裏の処理 new-work の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkAdded {
    pub name: String,
    pub path: String,
    pub archive_removed: bool,
    pub got_cover: bool,
    pub notes: Vec<String>,
}

impl JobResult for WorkAdded {}

/// 裏の処理から後始末に渡すもの
struct Output {
    added: WorkAdded,
    code: String,
    source: String,
    item: library::Item,
}

/// 新しい作品を取り込む裏の処理を始める。答えは処理の id
pub fn start_new_work(app: &App, w: &NewWork, choice: NewWorkChoice) -> Result<JobId<WorkAdded>, ApiError> {
    if app.jobs.is_busy() {
        return Err(ApiError::User(BUSY.into()));
    }
    let s = settings::current(app)?;
    let p = plan(w, &s.game_dirs).map_err(ApiError::User)?;
    let no_recycle = app.args.no_recycle;
    let covers_dir = app.paths.covers.clone();
    let user_dirs = app.paths.user_dirs.clone();
    let with_info = s.playnite_info;
    let fake_covers = library::fake_covers(app)?;
    app.jobs
        .start_for(
            "new-work",
            Box::new(move |ctx| {
                let mut prog = Prog {
                    ctx: Some(ctx),
                    done: 0,
                    total: 0,
                };
                let new_path = place(
                    &Place {
                        source: &p.source,
                        is_archive: p.is_archive,
                        dir: &p.dir,
                        seven_zip: &SevenZip::Auto,
                        password: choice.password.as_str(),
                        no_game: "アーカイブの中にゲームが見つかりませんでした（.exe・www などがありません）。パッチだけのアーカイブかもしれません。",
                    },
                    // 中のパスが長いときは、作品名を短くして、Windows の長さの上限に収める
                    &|content| new_name(&p.code, &p.title, &p.version, &p.dir, rename::inner_path_length(content)),
                    &mut prog,
                )?;
                // ここから先は「やめる」を見ない（もう置いたので、終わりまで進める）
                let mut added = WorkAdded {
                    name: leaf(&new_path).to_string(),
                    path: new_path.clone(),
                    ..Default::default()
                };
                if choice.recycle_archive && p.is_archive {
                    if !dedupe::recycle_available(&p.source) {
                        added
                            .notes
                            .push("落としたアーカイブはごみ箱が使えない場所にあるので、残しました。".into());
                    } else {
                        let remover: &dedupe::Remover = if no_recycle {
                            &dedupe::no_recycle_remove
                        } else {
                            &dedupe::default_remove
                        };
                        let (_, note) = recycle_archive(&p.source, remover);
                        added.archive_removed = note.is_none();
                        added.notes.extend(note);
                    }
                }
                ctx.message("大きさとセーブを数えています…");
                let mut item = library::Item::of_folder(&new_path);
                library::set_scans(&mut [&mut item], &user_dirs);
                let key = covers::cover_key(&item.code, &item.name);
                if choice.get_cover && !key.is_empty() {
                    ctx.message("お店から表紙を取っています…");
                    let (fetch, _) = library::cover_fetch(fake_covers);
                    // 表紙は見た目だけなので、取れなくても取り込みは成功にする（あとで「表紙を取る」で取れる）
                    let key = [key];
                    match covers::update_covers(&key, &covers_dir, fetch.as_ref(), 0, None) {
                        Ok(r) if r.failed > 0 => added
                            .notes
                            .push(format!("表紙は取れませんでした（{}）。あとでライブラリの「…」の「表紙を取る」で取れます。", r.error)),
                        Ok(r) => added.got_cover = r.got > 0,
                        Err(e) => added
                            .notes
                            .push(format!("表紙を保存できませんでした（{}）。", fsx::error_text(&e))),
                    }
                    if with_info {
                        ctx.message("DLsite から作品情報を取っています…");
                        let failed = match work_info::update_work_infos(&key, &covers_dir, fetch.as_ref(), 0, None) {
                            Ok(r) => (r.failed > 0).then_some(r.error),
                            Err(e) => Some(fsx::error_text(&e)),
                        };
                        if let Some(e) = failed {
                            added
                                .notes
                                .push(format!("作品情報は取れませんでした（{e}）。あとでライブラリの「…」の「表紙を取る」で取れます。"));
                        }
                    }
                }
                ctx.keep(Output {
                    added,
                    code: p.code,
                    source: p.source,
                    item,
                });
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let mut out = *payload
        .and_then(|p| p.0.downcast::<Output>().ok())
        .ok_or_else(|| ApiError::Bug("取り込みの結果がありません".into()))?;
    if let Err(e) = library::add_item(app, out.item) {
        app.log(&format!("取り込んだ作品を目録に足せませんでした\n{e}"));
        out.added
            .notes
            .push("ライブラリに足せませんでした。ライブラリの「集め直す」で出ます。".into());
    }
    crate::arrivals::mark_done(app, &out.source);
    crate::check::mark_owned(app, &out.code, &out.added.path);
    crate::check::clear_candidates(app);
    Ok(out.added.into_value())
}

pub(super) fn register_finishers(app: &mut App) {
    app.finisher("new-work", finish);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{make_zip, put, s};
    use super::*;
    use crate::testutil::long_temp_dir;

    #[test]
    fn plans_the_name_and_refuses() {
        let d = long_temp_dir("new-work-plan");
        let games = d.join("Games");
        std::fs::create_dir_all(&games).unwrap();
        let zip = d.join("dl").join("RJ01000080_ver1.02.zip");
        make_zip(&zip, &[("x/Game.exe", "n")]);
        let dirs = vec![s(&games)];
        let w = NewWork {
            source: s(&zip),
            code: "https://www.dlsite.com/maniax/work/=/product_id/RJ01000080.html".into(),
            title: "かくうのげーむ：序章".into(),
            version: "1.02".into(),
            game_dir: format!("{}{SEP}", s(&games)),
        };
        let p = plan(&w, &dirs).unwrap();
        assert_eq!(p.new_name, "RJ01000080 かくうのげーむ：序章 v1.02");
        // 番号と版は、わからなければなくてよい
        let bare = NewWork {
            code: String::new(),
            version: String::new(),
            ..w.clone()
        };
        assert_eq!(plan(&bare, &dirs).unwrap().new_name, "かくうのげーむ：序章");
        let err = |f: &dyn Fn(&mut NewWork)| {
            let mut x = w.clone();
            f(&mut x);
            plan(&x, &dirs).unwrap_err()
        };
        assert!(err(&|x| x.title = " ".into()).starts_with("作品名を入れてください"));
        assert!(err(&|x| x.code = "わからない".into()).starts_with("番号（"));
        assert!(err(&|x| x.version = "abc".into()).contains("読めない形"));
        assert!(err(&|x| x.game_dir = s(&d)).starts_with("置く先のゲームフォルダを選んで"));
        assert!(err(&|x| x.source = s(&d.join("ない.zip"))).starts_with("見つかりません"));
        assert!(err(&|x| x.source = s(&games)).starts_with("ゲームフォルダそのもの"));
        put(&d, "nogame/readme.txt", "x");
        assert!(err(&|x| x.source = s(&d.join("nogame"))).contains("ゲームが見つかりません"));
        std::fs::create_dir_all(games.join(&p.new_name)).unwrap();
        assert!(err(&|_| ()).starts_with("同じ名前のものがもうあります"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
