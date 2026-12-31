// ライブラリ（持っている作品の一覧・起動・表紙・印とメモ）。owned-library.ps1 の目録・印とメモ・起動・画面に渡す形・
// 名前を変えた・消したあとの書き換えと、owned-web-library.ps1 の道順の中身。
// 目録は library.json、印とメモと起動する exe は library-notes.json、表紙は covers\ に置く
// 中身（App を使わない所）は crates/core の library.rs にある。ここは App を使う所だけ

pub use ludifolio_core::library::*;

pub use crate::covers::CoverResult;
use crate::covers::{self, CoverFetch};
use crate::fsx;
use crate::jobs::{JobError, JobId, JobResult, Payload};
use crate::playtime;
use crate::server::{ApiError, App};
use crate::settings::{self, read_json};
use crate::title::{ci_eq, ci_key};
use crate::updates;
use crate::values::{get_ci, truthy};
use crate::work_info;
use ludifolio_core::heronite::read_played;
use ludifolio_core::pathsep::SEP;
use platform::clock::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// 名前を変えた（戻した）・重なった作品を消した・新しい版を取り込んだあと、目録と記録を直す（owned-web-library.ps1 の
/// Update-LibraryAfterChanges）。rescan は大きさとセーブを数え直すパス。目録がまだなければ何もしない。
/// 失敗しても元の処理は止めず、記録（error.log）にだけ書く
pub fn update_after_changes(app: &App, moves: &[(String, String)], removed: &[(String, String)], rescan: &[String]) {
    if let Err(e) = try_update_after_changes(app, moves, removed, rescan) {
        app.log(&format!("ライブラリの目録を直せませんでした（「集め直す」で直ります）\n{e}"));
    }
}

fn try_update_after_changes(app: &App, moves: &[(String, String)], removed: &[(String, String)], rescan: &[String]) -> Result<(), String> {
    let (cat_path, notes_path) = (&app.paths.library, &app.paths.library_notes);
    if !cat_path.exists() {
        return Ok(());
    }
    let mut cat = read_catalog(cat_path)?;
    let mut notes = read_notes(notes_path)?;
    let moved = move_paths(&mut cat, Some(&mut notes), moves);
    let removed = remove_paths(&mut cat, Some(&mut notes), removed);
    let mut scan: Vec<&mut Item> = cat
        .items
        .iter_mut()
        .filter(|i| rescan.iter().any(|r| !r.is_empty() && ci_eq(r.trim_end_matches(SEP), &i.path)))
        .collect();
    let scanned = !scan.is_empty();
    if scanned {
        set_scans(&mut scan, &app.paths.user_dirs);
    }
    // 記録が先（ディスクはもう新しい名前なので、目録を書けなくても、集め直せば記録の鍵と合う）
    if moved || removed {
        save_notes(notes_path, &notes).map_err(|e| format!("library-notes.json を書けません: {}", fsx::error_text(&e)))?;
    }
    if moved || removed || scanned {
        save_catalog(cat_path, &cat).map_err(|e| format!("library.json を書けません: {}", fsx::error_text(&e)))?;
    }
    Ok(())
}

/// 今置いた作品を目録に足す（同じ場所の行があれば入れ替える）。目録がまだなければ何もしない（はじめて集めるときに入る）
pub fn add_item(app: &App, item: Item) -> Result<(), String> {
    let path = &app.paths.library;
    if !path.exists() {
        return Ok(());
    }
    let mut cat = read_catalog(path)?;
    cat.items.retain(|i| !ci_eq(i.path.trim_end_matches(SEP), &item.path));
    cat.items.push(item);
    save_catalog(path, &cat).map_err(|e| format!("library.json を書けません: {}", fsx::error_text(&e)))
}

/// 作品を集め直した結果（裏の処理 library-collect の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collected {
    pub count: usize,
    pub missing_dirs: Vec<String>,
    pub unreadable_dirs: Vec<String>,
    /// 途中で止まった取り込みが残した作業用のフォルダ
    pub import_leftovers: Vec<String>,
}

impl JobResult for Collected {}

/// ゲームフォルダから作品を集め直す裏の処理を始める。答えは処理の id（結果は Collected）
pub fn start_collect(app: &App) -> Result<JobId<Collected>, ApiError> {
    let s = settings::current(app)?;
    if s.game_dirs.is_empty() {
        return Err(ApiError::User("設定で「ゲームフォルダ」を足してください。".into()));
    }
    let links_path = app.paths.links.clone();
    let backup_dir = app.paths.backups.clone();
    let user_dirs = app.paths.user_dirs.clone();
    app.jobs
        .start_for(
            "library-collect",
            Box::new(move |ctx| {
                ctx.message("ゲームフォルダを調べています…");
                let missing: Vec<String> = s.game_dirs.iter().filter(|d| !Path::new(d).exists()).cloned().collect();
                // 照らし合わせで集めた候補は使い回さない（そのあとに足したフォルダが出ないため）
                let (cands, bad) = crate::owned::game_candidates(&s.game_dirs, s.depth)?;
                ctx.check_cancel()?;
                ctx.message("作品を見分けています…");
                // ブックマークで「持っている」になった作品の番号（名前に番号のない作品に付ける）。読めなくても、名前の番号で作る
                let links = crate::owned::read_links(&links_path)?;
                let owned =
                    updates::owned_works(&s.sources, &s.bookmark_folder, &backup_dir, &cands, s.threshold, &links).unwrap_or_default();
                let mut items = library_items(&cands, &s.game_dirs, &owned);
                ctx.message("大きさとセーブを数えています…");
                let total = items.len() as i64;
                ctx.progress(0, total);
                let mut done = 0;
                for chunk in items.chunks_mut(16) {
                    ctx.check_cancel()?;
                    let n = chunk.len();
                    let mut refs: Vec<&mut Item> = chunk.iter_mut().collect();
                    set_scans(&mut refs, &user_dirs);
                    done += n as i64;
                    ctx.progress(done, total);
                }
                ctx.keep(CollectOutput {
                    items,
                    import_leftovers: cands.leftovers.clone(),
                    missing,
                    unreadable: bad,
                });
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish_collect(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let out = payload
        .and_then(|p| p.0.downcast::<CollectOutput>().ok())
        .ok_or_else(|| ApiError::Bug("集めた目録がありません".into()))?;
    let cat = Catalog {
        scanned_at: Some(now_text()),
        missing_dirs: out.missing.clone(),
        unreadable_dirs: out.unreadable.clone(),
        items: out.items,
    };
    // 鍵が変わった作品（お店の番号を読むようになった作品など）の印とメモを、新しい鍵へ移す
    let old = read_catalog(&app.paths.library)?;
    let mut notes = read_notes(&app.paths.library_notes)?;
    if carry_notes(&old, &cat, &mut notes)
        && let Err(e) = save_notes(&app.paths.library_notes, &notes)
    {
        app.log(&format!("印とメモを新しい鍵へ移せませんでした\n{}", fsx::error_text(&e)));
    }
    save_catalog(&app.paths.library, &cat).map_err(|e| ApiError::Bug(format!("library.json を書けません: {}", fsx::error_text(&e))))?;
    Ok(Collected {
        count: cat.items.len(),
        missing_dirs: out.missing,
        unreadable_dirs: out.unreadable,
        import_leftovers: out.import_leftovers,
    }
    .into_value())
}

/// 作品のページを開くリンク（ボタンの名前, URL）。RJ番号は DLsite、お店の番号はそのお店。わからなければ None
pub fn page_link(code: &str) -> Option<(&'static str, String)> {
    ludifolio_core::stores::page_link(code)
}

/// ライブラリの一覧（目録に AS の結果・印とメモ・表紙・遊んでいるかを付けたもの）。
/// Ludifolio の外で消した作品は、ここで目録から外す
pub fn view(app: &App) -> Result<LibraryView, ApiError> {
    let mut cat = read_catalog(&app.paths.library)?;
    // Ludifolio の外で消した作品は、集め直さなくても一覧から外す（ゲームフォルダごと見つからないときは残す）
    let gone = settings::current(app)
        .map_err(|e| match e {
            ApiError::User(m) | ApiError::Bug(m) => m,
        })
        .and_then(|s| {
            if remove_gone(&mut cat, &s.game_dirs) > 0 {
                save_catalog(&app.paths.library, &cat).map_err(|e| fsx::error_text(&e))?;
            }
            Ok(())
        });
    if let Err(e) = gone {
        app.log(&format!("見つからない作品を目録から外せませんでした\n{e}"));
    }
    app.watch_running(&work_folders(&cat));
    let (as_received_at, items) = rows_of(app, &cat)?;
    Ok(LibraryView {
        scanned_at: cat.scanned_at,
        missing_dirs: cat.missing_dirs,
        unreadable_dirs: cat.unreadable_dirs,
        as_received_at,
        marks: mark_views(),
        items,
    })
}

/// 一覧の行だけ（目録も見張りも変えない。Heronite に渡す写しを作るとき）
pub(crate) fn rows(app: &App) -> Result<Vec<ItemView>, ApiError> {
    Ok(rows_of(app, &read_catalog(&app.paths.library)?)?.1)
}

/// AS の結果を受け取った日時と、目録の行に AS の結果・印とメモ・表紙・遊んでいるかを付けたもの
fn rows_of(app: &App, cat: &Catalog) -> Result<(Option<String>, Vec<ItemView>), ApiError> {
    let st = updates::read_now(app)?;
    let info = (st.received_at.is_some() && !st.head.is_empty())
        .then(|| updates::from_as_rows(&st.head, &st.rows).ok())
        .flatten();
    let notes = read_notes(&app.paths.library_notes)?;
    // 表紙は見た目だけなので、読めなくても一覧は出す（書くのは「表紙を取る」だけで、そちらは読めなければ止まる）
    let covers = covers::read_cover_index(&app.paths.covers).unwrap_or_default();
    let played = read_played(&app.paths.played, &app.paths.playnite_played);
    let items = library_dtos(&cat.items, info.as_ref(), &notes, &covers, &app.play().sessions, &played);
    Ok((st.received_at, items))
}

/// 作品（key）の印とメモを書く。mark は MARKS の値か空
pub fn save_note(app: &App, key: &str, mark: &str, memo: &str) -> Result<(), ApiError> {
    let known = key_set(&read_catalog(&app.paths.library)?);
    if key.is_empty() || !known.contains(&ci_key(key)) {
        return Err(ApiError::User("その作品はライブラリにありません。集め直してください。".into()));
    }
    let mut notes = read_notes(&app.paths.library_notes)?;
    set_note(&mut notes, key, mark, memo).map_err(ApiError::User)?;
    save_notes(&app.paths.library_notes, &notes)
        .map_err(|e| ApiError::Bug(format!("library-notes.json を書けません: {}", fsx::error_text(&e))))
}

/// テスト用（-FakeLaunch）：起動せずに fake-launch.txt に書く（Add-Content -Encoding UTF8 と同じく、新しいファイルは BOM 付き）
fn write_fake_launch(app: &App, file: &str) -> std::io::Result<()> {
    use std::io::Write;
    let p = app.paths.data_dir.join("fake-launch.txt");
    let new = !p.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p)?;
    if new {
        f.write_all(b"\xEF\xBB\xBF")?;
    }
    f.write_all(format!("{file}\r\n").as_bytes())
}

/// 目録の、フォルダの作品の場所
fn work_folders(cat: &Catalog) -> Vec<String> {
    cat.items.iter().filter(|i| !i.is_archive).map(|i| i.path.clone()).collect()
}

/// いま遊んでいる作品のフォルダ（一覧を読み直さずに「遊んでいます」の印だけを合わせるため）。ほかから起動したものも入れる
pub fn playing(app: &App) -> Result<Vec<String>, ApiError> {
    app.watch_running(&work_folders(&read_catalog(&app.paths.library)?));
    Ok(app.play().sessions.values().map(|s| s.path.clone()).collect())
}

/// 起動した結果
#[derive(Debug, Clone, PartialEq)]
pub enum Launch {
    /// 起動した（exe は作品のフォルダからの相対パス）
    Started { exe: String },
    /// exe が 2 つ以上あって決まらない。この中から選んで、もう一度 exe を付けて呼ぶ
    Choose(Vec<String>),
}

/// 作品（ゲームフォルダの中のフォルダ path）を起動する。chosen は画面で選んだ exe（空なら覚えたもの・1 つだけのもの）。
/// 起動するのは、作品の中で見つけた exe だけ（画面から任意のパスは起動させない）。
/// 起動したら遊んでいる間を見張り始め、選んだ exe を覚える
pub fn launch(app: &App, path: &str, chosen: &str) -> Result<Launch, ApiError> {
    let path = path.to_string();
    let s = settings::current(app)?;
    if !fsx::path_under_dirs(&path, &s.game_dirs) {
        return Err(ApiError::User("ゲームフォルダの中の作品だけ起動できます。".into()));
    }
    if !Path::new(&path).is_dir() {
        return Err(ApiError::User(
            "フォルダの作品だけ起動できます（アーカイブは展開してから）。".into(),
        ));
    }
    let p = path.trim_end_matches(SEP);
    let cat = read_catalog(&app.paths.library)?;
    let code = cat
        .items
        .iter()
        .find(|i| ci_eq(i.path.trim_end_matches(SEP), p))
        .map(|i| i.code.clone())
        .unwrap_or_default();
    let key = library_key(&code, &path);
    let mut notes = read_notes(&app.paths.library_notes)?;
    let saved = notes.get(&key).map(|n| n.exe.clone()).unwrap_or_default();
    let t = resolve_launch_target(&path, chosen, &saved).map_err(ApiError::User)?;
    let Some(file) = t.file.clone() else {
        return Ok(Launch::Choose(t.choose));
    };
    // 起動したプロセス（分からなければ None）と、遊んでいる間を見張るか
    let (proc_info, track) = if app.args.fake_launch {
        write_fake_launch(app, &file).map_err(|e| ApiError::Bug(format!("fake-launch.txt を書けません: {e}")))?;
        if app.args.fake_play_seconds > 0 {
            let p = start_fake_launcher(app.args.fake_play_seconds).map_err(|e| ApiError::Bug(e.to_string()))?;
            (Some(p), true)
        } else {
            (None, false)
        }
    } else {
        (platform::sys::shell_launch(&file, &t.dir).map_err(ApiError::Bug)?, true)
    };
    // 遊んでいる間を見張り始める（その間は消す・名前を変えるなどを断る）。起動したプロセスが分からなくても、作品のフォルダの中の exe で見る
    if track {
        let (pid, created) = proc_info.unwrap_or((0, None));
        playtime::add_session(&mut app.play().sessions, &path, pid, created, Timestamp::now());
    }
    if !chosen.is_empty() && !ci_eq(&t.rel, &saved) {
        set_exe(&mut notes, &key, &t.rel);
        save_notes(&app.paths.library_notes, &notes)
            .map_err(|e| ApiError::Bug(format!("library-notes.json を書けません: {}", fsx::error_text(&e))))?;
    }
    Ok(Launch::Started { exe: t.rel })
}

/// テスト用（-FakeDLsite）の作品情報。ふだんは None（お店から取る）
pub(crate) fn fake_covers(app: &App) -> Result<Option<covers::FakeFetch>, ApiError> {
    if !app.args.fake_dlsite {
        return Ok(None);
    }
    let v = read_json(&app.paths.data_dir.join("fake-dlsite.json")).map_err(ApiError::Bug)?;
    let get = |name: &str| v.as_object().and_then(|o| get_ci(o, name)).filter(|i| truthy(i));
    Ok(Some(covers::FakeFetch {
        info: get("info").map_or_else(|| "{}".to_string(), Value::to_string),
        products: get("products").and_then(Value::as_object).cloned().unwrap_or_default(),
        revisions: get("revisions").and_then(Value::as_object).cloned().unwrap_or_default(),
    }))
}

/// 表紙の取り方と、続けて取るときに空ける間（ミリ秒）
pub(crate) fn cover_fetch(fake: Option<covers::FakeFetch>) -> (Box<dyn CoverFetch>, u64) {
    match fake {
        Some(f) => (Box::new(f), 0),
        None => (Box::new(covers::NetFetch), 800),
    }
}

/// 表紙を取った結果（裏の処理 library-covers の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CoversTaken {
    pub covers: CoverResult,
    /// Heronite に出す作品情報（設定で選んだときだけ取る）
    pub info: Option<CoverResult>,
}

impl JobResult for CoversTaken {}

/// お店から表紙を（設定で選んであれば、DLsite の作品情報も）取る裏の処理を始める。答えは処理の id
pub fn start_covers(app: &App) -> Result<JobId<CoversTaken>, ApiError> {
    let cat = read_catalog(&app.paths.library)?;
    // Select-Object -Unique（大文字小文字を区別する）
    let mut codes: Vec<String> = Vec::new();
    for it in &cat.items {
        let k = covers::cover_key(&it.code, &it.name);
        if !k.is_empty() && !codes.contains(&k) {
            codes.push(k);
        }
    }
    if codes.is_empty() {
        return Err(ApiError::User(
            "表紙を取れる作品（RJ番号か、Steam などお店の番号のわかる作品）がありません。先に「集め直す」を押してください。".into(),
        ));
    }
    let with_info = settings::current(app)?.work_info;
    let fake = fake_covers(app)?;
    let dir = app.paths.covers.clone();
    app.jobs
        .start_for(
            "library-covers",
            Box::new(move |ctx| {
                ctx.message("お店から表紙を取っています…");
                let (fetch, gap) = cover_fetch(fake);
                let mut r = CoversTaken {
                    covers: covers::update_covers(&codes, &dir, fetch.as_ref(), gap, Some(ctx))
                        .map_err(|e| JobError::Bug(format!("covers\\index.json を書けません: {}", fsx::error_text(&e))))?,
                    info: None,
                };
                ctx.check_cancel()?;
                if with_info {
                    ctx.message("DLsite から作品情報を取っています…");
                    let info = work_info::update_work_infos(&codes, &dir, fetch.as_ref(), gap, Some(ctx))
                        .map_err(|e| JobError::Bug(format!("covers\\info.json を書けません: {}", fsx::error_text(&e))))?;
                    ctx.check_cancel()?;
                    r.info = Some(info);
                }
                Ok(r.into_value())
            }),
        )
        .map_err(ApiError::User)
}

pub fn register_finishers(app: &mut App) {
    app.finisher("library-collect", finish_collect);
}

/// 集めた目録（裏の処理から後始末へ）
pub struct CollectOutput {
    import_leftovers: Vec<String>,
    items: Vec<Item>,
    missing: Vec<String>,
    unreadable: Vec<String>,
}

/// テスト用：ランチャー型のゲームの代わり。cmd（ランチャー）が ping（秒数ほど動く）を start で起動してすぐ終わる
fn start_fake_launcher(seconds: u64) -> std::io::Result<(u32, Option<Timestamp>)> {
    use platform::sys::HideWindow;
    let n = (seconds + 1).to_string();
    let child = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "start", "/b", "ping.exe", "-n", &n, "127.0.0.1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .hide_window()
        .spawn()?;
    let pid = child.id();
    Ok((pid, platform::sys::process_created(pid)))
}
