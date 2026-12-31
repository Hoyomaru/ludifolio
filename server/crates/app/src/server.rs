// App（サーバーの中の状態）と、操作の入口。
//   画面（GPUI）は同じプロセスの中で run から型のある操作を呼ぶ。
//   HTTP で受けるのは 3 本だけ（dispatch。拡張機能の as-results・2 つ目の起動の show・ping）。
// HTTP の受け口（axum）は crates/http。ここは HTTP の部品を使わずに、入ってきたもの（Incoming）から答え（Outgoing）を作る

use crate::args::Args;
use crate::fsx;
use crate::jobs::{JobHost, JobState, JobView, Payload};
use crate::web;
use platform::clock::{DateTime, Timestamp};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

/// データの置き場と拡張機能の場所（owned-web.ps1 の $LockPath など）
pub struct Paths {
    pub data_dir: PathBuf,
    /// 起動中の印（port・合言葉・pid）
    pub lock: PathBuf,
    /// 表紙の画像（DLsite などのお店から取ったもの）と index.json
    pub covers: PathBuf,
    /// 設定
    pub settings: PathBuf,
    /// 「たぶん持っている」を自分で確かめた結果
    pub links: PathBuf,
    /// ブックマークのバックアップ（消したブックマーク＝持っている作品の判定にも使う）
    pub backups: PathBuf,
    /// Edge の拡張機能「Ludifolio」（ブックマーク係と AS Patch Finder）
    pub extension: PathBuf,
    /// 更新の状態（AS の結果・持っている作品・版を直した記録）
    pub state: PathBuf,
    /// DLsite の作品ページの、いちばん新しい更新（設定で選んだときだけ）
    pub dlsite_news: PathBuf,
    /// フォルダ名を変えた記録（戻すのに使う）
    pub rename_logs: PathBuf,
    /// 古い版・重なった作品を消す前に写したセーブ
    pub save_backups: PathBuf,
    /// パッチで上書きした元のファイル
    pub patch_backups: PathBuf,
    /// ライブラリの目録
    pub library: PathBuf,
    /// ライブラリの印・メモ・起動する exe
    pub library_notes: PathBuf,
    /// Ludifolio 自身の新しい版を知らせる状態（確かめてよいか・最後に確かめた時と版・前に動いた版）
    pub version_check: PathBuf,
    /// 「届いたもの」に出さないもの
    pub arrivals: PathBuf,
    /// Playnite のプラグインに渡す、ライブラリの写し
    pub playnite: PathBuf,
    /// Playnite のプラグインが書く、Playnite の記録（プレイ状況・遊んだ日と時間）。読むだけ
    pub playnite_played: PathBuf,
    /// 利用者のフォルダ（AppData）。ゲームのフォルダの外のセーブを見る。exe が入れ、テストでは空（この PC のものを見ない）
    pub user_dirs: ludifolio_core::dedupe::UserDirs,
}

/// Edge で「展開して読み込み」する拡張機能のフォルダ。
/// Release の ZIP では extension\（組み立てた物がそのまま入っていて、manifest.json がある）、
/// リポジトリでは extension\.output\chrome-mv3（npm run build で WXT が組み立てる所。extension\ は元のファイル）
pub fn extension_dir(app_root: &Path) -> PathBuf {
    let dir = app_root.join("extension");
    if dir.join("manifest.json").is_file() {
        dir
    } else {
        dir.join(".output").join("chrome-mv3")
    }
}

impl Paths {
    pub fn new(app_root: PathBuf, data_dir: PathBuf) -> Paths {
        Paths {
            extension: extension_dir(&app_root),
            lock: data_dir.join("ludifolio.lock"),
            covers: data_dir.join("covers"),
            settings: data_dir.join("settings.json"),
            links: data_dir.join("links.json"),
            backups: data_dir.join("bookmark-backups"),
            state: data_dir.join("as-results.json"),
            dlsite_news: data_dir.join("dlsite-updates.json"),
            rename_logs: data_dir.join("rename-logs"),
            save_backups: data_dir.join("save-backups"),
            patch_backups: data_dir.join("patch-backups"),
            library: data_dir.join("library.json"),
            library_notes: data_dir.join("library-notes.json"),
            version_check: data_dir.join("update-check.json"),
            arrivals: data_dir.join("arrivals.json"),
            playnite: data_dir.join("playnite.json"),
            playnite_played: data_dir.join("playnite-played.json"),
            user_dirs: Default::default(),
            data_dir,
        }
    }

    /// Ludifolio の中にある拡張機能の版（拡張機能のフォルダの manifest.json の version）。読めない・形が違えば None。
    /// リポジトリで npm run build する前は、manifest.json がないので None（URL に版を付けない）
    pub fn extension_version(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.extension.join("manifest.json")).ok()?;
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let ver = v.get("version")?.as_str()?;
        let ok = !ver.is_empty()
            && ver.len() <= 23
            && ver.split('.').count() <= 4
            && ver.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        ok.then(|| ver.to_string())
    }

    /// Ludifolio が AS・DLsite を開く URL の後ろに、拡張機能の版を付ける（&gpt-ext=<版>）。
    /// 拡張機能は自分の版と比べ、古ければ「再読み込みを押してください」と出す（付けた分は、ページが読む前に拡張機能が外す）
    pub fn with_extension_version(&self, url: &str) -> String {
        match self.extension_version() {
            Some(v) => format!("{url}&gpt-ext={v}"),
            None => url.to_string(),
        }
    }
}

/// 遊んでいるもの
pub struct PlayState {
    pub sessions: crate::playtime::Sessions,
    /// 前に確かめたとき
    pub checked_at: Instant,
    /// 遊び終わった作品（セーブを自動で退避するのを待っている）
    pub ended: Vec<String>,
}

/// 終わるかどうかの様子
pub struct Life {
    /// false になったら終わる途中（動いている処理を待っている間も要求には答える）
    pub running: bool,
    /// 最後に合図（か要求）を受けたとき・合図を受けたことがあるか（窓を開かないときの見張り watch.rs が使う）
    pub last_ping: Instant,
    pub ping_seen: bool,
    /// 2 つ目の起動から「窓を前に出して」と頼まれた回数（POST /api/show。GPUI の窓が見張って、増えたら前に出す）
    pub show_requests: u64,
    /// ライブラリで出してほしい作品の鍵（起動の引数 -Work か、2 つ目の起動の頼み）。窓が受け取ったら空にする
    pub show_work: Option<String>,
}

pub use ludifolio_core::error::ApiError;
pub use ludifolio_core::fsx::BrokenCopy;

/// 裏の処理の後始末（処理の種類ごと。終わったあとにサーバーの中で 1 回だけ呼ぶ。結果を受けて新しい結果を返す）。
/// 2 つ目は処理が JobCtx::keep で渡した中身（なければ None）
pub type Finisher = fn(&App, Value, Option<Payload>) -> Result<Value, ApiError>;

pub struct App {
    /// 今の Ludifolio の版（server/Cargo.toml の workspace の版。exe の crates/bin が渡す）。
    /// ここで env!("CARGO_PKG_VERSION") を読むと、版を上げるたびに、このクレートを使う物を全部組み立て直すことになる
    pub version: &'static str,
    pub args: Args,
    pub paths: Paths,
    pub port: u16,
    pub token: String,
    /// これより後に横に写した、読めなかった保存ファイルを画面に知らせる
    pub started_at: DateTime,
    pub jobs: JobHost,
    pub life: Mutex<Life>,
    /// 操作を 1 つずつ動かす（PowerShell 版と同じく、設定や記録を同時に書かない）
    pub serial: Mutex<()>,
    /// 後始末を 2 回しない
    finish_lock: Mutex<()>,
    /// 照らし合わせの結果と手元の候補（起動し直したら照らし合わせ直す）
    pub check: Mutex<crate::check::CheckState>,
    /// AS の途中結果（まとめて書く）
    pub updates: Mutex<crate::updates::UpdatesState>,
    /// 遊んでいるもの
    pub play: Mutex<PlayState>,
    /// フォルダ名をそろえる一覧
    pub rename: Mutex<crate::tools::RenameState>,
    /// 重なった作品の一覧
    pub dedupe: Mutex<crate::tools::DedupeState>,
    /// ブックマークを書き換える下見（まとめて追加・まとめる）
    pub plans: Mutex<crate::bookmark_tools::Plans>,
    /// 取り込みの下見で数えた、古い版のセーブ
    pub preview_saves: Mutex<crate::import::PreviewSaves>,
    /// 下見が済み、当てるのを待っているパッチ
    pub patch: Mutex<Option<crate::import::ReadyPatch>>,
    /// 届いたもの（落とし先を前に見たときの様子・「あとで」）
    arrivals: Mutex<crate::arrivals::ArrivalState>,
    /// Playnite に渡す写しを、いつ書いたか
    playnite: Mutex<crate::playnite::ExportState>,
    /// DLsite の更新情報を尋ねている様子
    dlsite_news: Mutex<crate::dlsite_news::NewsState>,
    finishers: HashMap<&'static str, Finisher>,
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl App {
    pub fn new(version: &'static str, args: Args, paths: Paths, port: u16, token: String, started_at: DateTime) -> App {
        let show_work = args.work.clone();
        let mut app = App {
            version,
            args,
            paths,
            port,
            token,
            started_at,
            jobs: JobHost::default(),
            life: Mutex::new(Life {
                running: true,
                last_ping: Instant::now(),
                ping_seen: false,
                show_requests: 0,
                show_work,
            }),
            serial: Mutex::new(()),
            finish_lock: Mutex::new(()),
            check: Mutex::default(),
            updates: Mutex::default(),
            play: Mutex::new(PlayState {
                sessions: crate::playtime::Sessions::new(),
                checked_at: Instant::now(),
                ended: Vec::new(),
            }),
            rename: Mutex::default(),
            dedupe: Mutex::default(),
            plans: Mutex::default(),
            preview_saves: Mutex::default(),
            patch: Mutex::default(),
            arrivals: Mutex::default(),
            playnite: Mutex::default(),
            dlsite_news: Mutex::default(),
            finishers: HashMap::new(),
        };
        crate::check::register_finishers(&mut app);
        crate::updates::register_finishers(&mut app);
        crate::import::register_finishers(&mut app);
        crate::library::register_finishers(&mut app);
        crate::tools::register_finishers(&mut app);
        crate::bookmark_tools::register_finishers(&mut app);
        app
    }

    /// 窓を開いて動いているか（窓は Windows だけ。-NoBrowser なら開かない）
    pub fn has_window(&self) -> bool {
        !self.args.no_browser && cfg!(windows)
    }

    pub fn play(&self) -> MutexGuard<'_, PlayState> {
        guard(&self.play)
    }

    /// 遊んでいる作品のフォルダに触る操作を断る（Assert-NotPlaying）。what は「〜してください」の部分。
    /// 「起動」で起動したものは見張りの一覧で、ほか（Playnite など）から起動したものは、今動いている exe の場所で見つける
    pub fn assert_not_playing(&self, paths: &[String], what: &str) -> Result<(), ApiError> {
        crate::playtime::assert_not_playing(&self.play().sessions, paths, what).map_err(ApiError::User)?;
        match crate::playtime::works_running(paths, &self.processes()).first() {
            Some(p) => Err(ApiError::User(crate::playtime::playing_text(p, what))),
            None => Ok(()),
        }
    }

    /// works（作品のフォルダ）のうち、ほか（Playnite など）から起動して動いているものも、遊んでいるものとして見張り始める
    pub fn watch_running(&self, works: &[String]) {
        let running = crate::playtime::works_running(works, &self.processes());
        let mut ps = self.play();
        for p in running {
            crate::playtime::add_session(&mut ps.sessions, &p, 0, None, Timestamp::now());
        }
    }

    /// 今動いているプロセス。取れなければ記録に書いて空（Windows のほかでは取れないので、書かない）
    fn processes(&self) -> Vec<platform::sys::ProcInfo> {
        platform::sys::process_snapshot().unwrap_or_else(|e| {
            if cfg!(windows) {
                self.log(&format!("動いているゲームを確かめられませんでした\n{e}"));
            }
            Vec::new()
        })
    }

    /// 遊んでいるゲームを確かめ、終わったものを外す（owned-web.ps1 の Invoke-PlayTick から、時間の記録を外したもの）。
    /// 操作と同じく serial を持ってから呼ぶ
    pub fn play_tick(&self) {
        let mut ps = self.play();
        ps.checked_at = Instant::now();
        if ps.sessions.is_empty() {
            return;
        }
        let procs = match platform::sys::process_snapshot() {
            Ok(p) => p,
            Err(e) => {
                self.log(&format!("遊んでいるゲームを確かめられませんでした\n{e}"));
                // その回は見ない（次に確かめ直す）
                return;
            }
        };
        let ended = crate::playtime::update_sessions(&mut ps.sessions, &procs);
        ps.ended.extend(ended.into_iter().map(|s| s.path));
    }

    /// 遊び終わった作品のセーブを、自動で退避する。裏の処理（取り込み・片付けなど）が動いていれば、終わってからにする。
    /// 操作と同じく serial を持ってから呼ぶ（退避している間に、同じ作品を動かす操作が始まらない）
    pub fn save_ended(&self) {
        if self.play().ended.is_empty() || self.jobs.is_busy() {
            return;
        }
        let ended = std::mem::take(&mut self.play().ended);
        for path in ended {
            if crate::tools::auto_backup(&self.paths, &path) {
                // 一覧のセーブの数と日付も合わせる
                crate::library::update_after_changes(self, &[], &[], std::slice::from_ref(&path));
            }
        }
    }

    pub fn rename(&self) -> MutexGuard<'_, crate::tools::RenameState> {
        guard(&self.rename)
    }

    pub fn dedupe(&self) -> MutexGuard<'_, crate::tools::DedupeState> {
        guard(&self.dedupe)
    }

    pub fn plans(&self) -> MutexGuard<'_, crate::bookmark_tools::Plans> {
        guard(&self.plans)
    }

    pub fn check(&self) -> MutexGuard<'_, crate::check::CheckState> {
        guard(&self.check)
    }

    pub fn updates(&self) -> MutexGuard<'_, crate::updates::UpdatesState> {
        guard(&self.updates)
    }

    pub(crate) fn playnite(&self) -> MutexGuard<'_, crate::playnite::ExportState> {
        guard(&self.playnite)
    }

    pub(crate) fn dlsite_news(&self) -> MutexGuard<'_, crate::dlsite_news::NewsState> {
        guard(&self.dlsite_news)
    }

    pub fn arrivals(&self) -> MutexGuard<'_, crate::arrivals::ArrivalState> {
        guard(&self.arrivals)
    }

    /// 裏の処理の種類（kind）に後始末を足す（各ファイルの register_finishers から）
    pub fn finisher(&mut self, kind: &'static str, f: Finisher) {
        self.finishers.insert(kind, f);
    }

    pub fn life(&self) -> MutexGuard<'_, Life> {
        guard(&self.life)
    }

    pub fn running(&self) -> bool {
        self.life().running
    }

    pub fn log(&self, text: &str) {
        fsx::write_log(&self.paths.data_dir, text);
    }

    /// 終わった処理の後始末（状態ファイルへの保存・一覧の更新など）。サーバーの中で 1 回だけ行う
    pub fn complete_finished_jobs(&self) {
        let _g = guard(&self.finish_lock);
        for j in self.jobs.unfinished(|k| self.finishers.contains_key(k)) {
            let (result, payload) = {
                let mut d = j.data();
                d.finished = true;
                (std::mem::take(&mut d.result), d.payload.take())
            };
            let f = self.finishers[j.kind.as_str()];
            let out = f(self, result, payload);
            let mut d = j.data();
            match out {
                Ok(v) => d.result = v,
                Err(e) => {
                    d.state = JobState::Failed;
                    d.result = Value::Null;
                    match e {
                        ApiError::User(m) => d.error = m,
                        ApiError::Bug(m) => {
                            d.error_detail = m.clone();
                            d.error = m;
                        }
                    }
                }
            }
        }
        // バグで失敗した処理は、1 回だけ記録に書く
        for j in self.jobs.failed_unlogged() {
            let detail = {
                let mut d = j.data();
                d.logged = true;
                d.error_detail.clone()
            };
            self.log(&format!("裏の処理 {} が失敗しました\n{}", j.kind, detail));
        }
    }
}

// ---------- 1 つの要求 ----------

/// 入ってきた要求（HTTP の部品から取り出したもの）
pub struct Incoming {
    pub method: String,
    /// URL のパス（%XX はそのまま。クエリは使わない）
    pub path: String,
    pub host: String,
    pub origin: String,
    pub token: String,
    pub body: Vec<u8>,
}

/// 返すもの（いつも JSON）
pub struct Outgoing {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Outgoing {
    fn json(status: u16, body: &Value) -> Outgoing {
        Outgoing {
            status,
            content_type: "application/json; charset=utf-8",
            body: serde_json::to_vec(body).unwrap_or_else(|_| b"null".to_vec()),
        }
    }
    pub fn error(status: u16, message: &str) -> Outgoing {
        Outgoing::json(status, &json!({ "error": message }))
    }
}

/// 終わる途中に、変える操作を断る文言（409）
const STOPPING: &str = "Ludifolio を終了しています。起動し直してください。";

/// HTTP の 3 本と画面の操作に共通の入口：1 つずつ順に動かし、先に終わった処理の後始末を済ませる（後始末の前の古い一覧で答えないように）。
/// 終わる途中（動いている処理を待っている間）は、変える操作（refuse_when_stopping）を断る
fn enter(app: &App, refuse_when_stopping: bool) -> Result<MutexGuard<'_, ()>, &'static str> {
    let serial = guard(&app.serial);
    app.complete_finished_jobs();
    if refuse_when_stopping && !app.running() {
        return Err(STOPPING);
    }
    Ok(serial)
}

/// 操作を動かす。panic はバグとして扱い、バグは中身を記録に書いて、画面に出す文言にする
fn call_logged<T>(app: &App, label: &str, f: impl FnOnce() -> Result<T, ApiError>) -> Result<T, (u16, String)> {
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|p| Err(ApiError::Bug(format!("panic: {}", crate::jobs::panic_text(&p)))));
    out.map_err(|e| match e {
        // 利用者向けの文言は 400。それ以外はバグなので、中身を記録に書いて 500
        ApiError::User(m) => (400, m),
        ApiError::Bug(m) => {
            app.log(&format!("{label}\n{m}"));
            (500, format!("{m}（くわしくは error.log に書きました）"))
        }
    })
}

/// 画面（同じプロセスの中）から型のある操作を呼ぶ。dispatch と同じく 1 つずつ順に動かし、
/// changes（変える操作。HTTP なら GET 以外）は終わる途中なら断る。失敗は画面に出す文言で返す。label は記録に書く名前
pub fn run<T>(app: &App, label: &str, changes: bool, f: impl FnOnce(&App) -> Result<T, ApiError>) -> Result<T, String> {
    let _serial = enter(app, changes)?;
    call_logged(app, label, || f(app)).map_err(|(_, m)| m)
}

/// 人（選ぶ窓）や、ほかのアプリ（Edge の書き出し）を待つ操作。始めてよいかだけを run と同じに確かめ、
/// 待つ間は順番を空ける（待っている間も、AS の結果の受け取りや裏の処理の進み具合が止まらない）。
/// f の中では、App の中身を変えない（変えるなら、待ち終わってから run で行う）
pub fn run_waiting<T>(app: &App, label: &str, f: impl FnOnce() -> Result<T, ApiError>) -> Result<T, String> {
    drop(enter(app, true)?);
    call_logged(app, label, f).map_err(|(_, m)| m)
}

/// HTTP で受ける 3 本（ほかは 404）
#[derive(Clone, Copy, PartialEq)]
enum OverHttp {
    /// GET /api/ping：動いているか確かめ、合図にする（-NoBrowser のときと exe のテスト）
    Ping,
    /// POST /api/show：2 つ目の起動が「窓を前に出して」（中身に work があれば「この作品を出して」も）と頼む
    Show,
    /// POST /api/as-results：拡張機能（AS Patch Finder）が結果を送る
    AsResults,
}

impl OverHttp {
    fn of(method: &str, path: &str) -> Option<OverHttp> {
        match (method, path) {
            ("GET", "/api/ping") => Some(OverHttp::Ping),
            ("POST", "/api/show") => Some(OverHttp::Show),
            ("POST", "/api/as-results") => Some(OverHttp::AsResults),
            _ => None,
        }
    }
}

/// 頭（合言葉・Host・Origin・道順）だけを見て、受けない要求なら断る答えを返す。中身（body）は見ない。
/// HTTP の受け口は、中身を受け取る前にこれを呼ぶ（合言葉のない要求の大きな中身をためない）
pub fn refuse_by_head(app: &App, r: &Incoming) -> Option<Outgoing> {
    accept(app, r).err()
}

fn accept(app: &App, r: &Incoming) -> Result<OverHttp, Outgoing> {
    web::check_request(&r.host, &r.origin, &r.token, &r.path, app.port, &app.token).map_err(|no| Outgoing::error(no.status, no.reason))?;
    OverHttp::of(&r.method, &r.path).ok_or_else(|| Outgoing::error(404, "その操作はありません"))
}

/// HTTP で来た要求に答える。受けるのは 3 本だけ（OverHttp。ほかは 404）
pub fn dispatch(app: &App, r: Incoming) -> Outgoing {
    let op = match accept(app, &r) {
        Ok(op) => op,
        Err(o) => return o,
    };
    // 終わる途中は、合図のほかは受けない（show・as-results は変える操作）
    let _serial = match enter(app, op != OverHttp::Ping) {
        Ok(s) => s,
        Err(m) => return Outgoing::error(409, m),
    };
    match op {
        OverHttp::Ping => match ping(app) {
            Some(p) => Outgoing::json(200, &json!({ "ok": true, "broken": p.broken, "shown": p.shown })),
            // 終わる途中なら 503。2 つ目の起動は、終わりかけのこちらを開かずに、終わるのを待って起動する
            None => Outgoing::error(503, "Ludifolio を終了しています。"),
        },
        // 窓は GPUI が見張って、増えたら前に出す（-NoBrowser で窓がなければ数えるだけ）
        OverHttp::Show => {
            // 中身のないものがふつう。読めなくても、窓は前に出す
            let work = serde_json::from_slice::<Value>(&r.body)
                .ok()
                .and_then(|v| Some(v.get("work")?.as_str()?.to_string()))
                .filter(|w| !w.is_empty());
            let mut life = app.life();
            if work.is_some() {
                life.show_work = work;
            }
            life.show_requests += 1;
            Outgoing::json(200, &json!({ "ok": true }))
        }
        OverHttp::AsResults => {
            let text = String::from_utf8_lossy(&r.body);
            let body = if text.trim().is_empty() {
                None
            } else {
                match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
                    Ok(v) => Some(v),
                    Err(_) => return Outgoing::error(400, "送られた中身を読めません"),
                }
            };
            match call_logged(app, "POST /api/as-results", || crate::updates::answer_extension(app, body.as_ref())) {
                Ok(v) => Outgoing::json(200, &v),
                Err((status, m)) => Outgoing::error(status, &m),
            }
        }
    }
}

// ---------- 合図と裏の処理 ----------

/// 合図の答え
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Pong {
    /// 起動してから、読めなかった保存ファイルを横に写したもの（画面が帯で知らせる）
    pub broken: Vec<fsx::BrokenCopy>,
    /// 窓を前に出すよう頼まれた回数（exe のテストが 2 つ目の起動を確かめる）
    pub shown: u64,
}

/// 合図（生きているか）。終わる途中なら None
pub fn ping(app: &App) -> Option<Pong> {
    let mut life = app.life();
    if !life.running {
        return None;
    }
    life.last_ping = Instant::now();
    life.ping_seen = true;
    let shown = life.show_requests;
    drop(life);
    Some(Pong {
        broken: broken_files(app),
        shown,
    })
}

/// 起動してから、読めなかった保存ファイルを横に写したもの（画面が帯で知らせる）
pub fn broken_files(app: &App) -> Vec<fsx::BrokenCopy> {
    fsx::broken_copies(&app.paths.data_dir, app.started_at)
}

/// 保存の置き場（data）をエクスプローラーで開く
pub fn open_data_dir(app: &App) -> Result<(), ApiError> {
    platform::sys::shell_open("explorer.exe", Some(&format!("\"{}\"", app.paths.data_dir.display())));
    Ok(())
}

/// 裏の処理の様子（その処理がなければ None）。終わっていれば、後始末を済ませてから結果ごと返す
pub fn job_status(app: &App, id: &str) -> Result<Option<JobView>, ApiError> {
    let Some(j) = app.jobs.get(id) else {
        return Ok(None);
    };
    // 処理は別のスレッドで動くので、state はいつでも running から done に変わりうる。
    // 先に state を 1 回だけ読み、そのとき終わっていたものだけ、後始末を済ませてから結果ごと返す。
    // そのあとに終わったものは running のまま返す（後始末の前の結果を、終わったものとして画面に渡さない）
    let was_running = j.data().state == JobState::Running;
    app.complete_finished_jobs();
    let mut v = j.view();
    if was_running {
        v.state = JobState::Running;
        v.result = Value::Null;
    }
    Ok(Some(v))
}

/// 裏の処理に「やめる」を頼む（終わる途中でも断らない）。その処理がなければ false
pub fn job_cancel(app: &App, id: &str) -> Result<bool, ApiError> {
    if app.jobs.get(id).is_none() {
        return Ok(false);
    }
    app.jobs.cancel(id);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform::clock;

    fn app() -> App {
        let root = std::env::temp_dir().join(format!("owned-web-test-server-{}", std::process::id()));
        App::new(
            "1.0.0",
            Args::default(),
            Paths::new(root.clone(), root.join("data")),
            18731,
            "tok".into(),
            clock::now(),
        )
    }

    fn req(app: &App, method: &str, path: &str, body: &str) -> Outgoing {
        dispatch(
            app,
            Incoming {
                method: method.into(),
                path: path.into(),
                host: "127.0.0.1:18731".into(),
                origin: String::new(),
                token: app.token.clone(),
                body: body.as_bytes().to_vec(),
            },
        )
    }

    fn body(o: &Outgoing) -> Value {
        serde_json::from_slice(&o.body).unwrap()
    }

    #[test]
    fn extension_version_from_manifest() {
        let root = std::env::temp_dir().join(format!("owned-web-test-extver-{}", std::process::id()));
        let p = Paths::new(root.clone(), root.join("data"));
        let _ = std::fs::remove_dir_all(&root);
        // 拡張機能のフォルダがなければ付けない
        assert_eq!(p.extension_version(), None);
        assert_eq!(p.with_extension_version("https://x/#a=1"), "https://x/#a=1");
        std::fs::create_dir_all(&p.extension).unwrap();
        let write = |s: &str| std::fs::write(p.extension.join("manifest.json"), s).unwrap();
        write("\u{feff}{\"version\": \"2.1.0\"}");
        assert_eq!(p.with_extension_version("https://x/#a=1"), "https://x/#a=1&gpt-ext=2.1.0");
        for bad in [
            "{\"version\": \"2.1.0&x=1\"}",
            "{\"version\": \"1.2.3.4.5\"}",
            "{\"version\": 2}",
            "{}",
            "こわれた",
        ] {
            write(bad);
            assert_eq!(p.extension_version(), None, "{bad}");
        }
        // リポジトリ（extension\ に manifest.json がない）なら、WXT が組み立てる所を見る
        assert_eq!(p.extension, root.join("extension").join(".output").join("chrome-mv3"));
        // ZIP（extension\ に組み立てた物がそのまま入っている）なら、extension\ を見る
        std::fs::create_dir_all(root.join("extension")).unwrap();
        std::fs::write(root.join("extension").join("manifest.json"), "{\"version\": \"3.3.0\"}").unwrap();
        let zip = Paths::new(root.clone(), root.join("data"));
        assert_eq!(zip.extension, root.join("extension"));
        assert_eq!(zip.extension_version().as_deref(), Some("3.3.0"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_three_paths() {
        let a = app();
        let o = req(&a, "GET", "/api/ping", "");
        assert_eq!(o.status, 200);
        assert_eq!(body(&o)["ok"], true);
        assert_eq!(req(&a, "GET", "/api/nope", "").status, 404);
        // 前にあった道順も、ほかの形も 404
        for (m, p) in [
            ("GET", "/api/settings"),
            ("GET", "/api/jobs/current"),
            ("GET", "/api/jobs/zzz"),
            ("POST", "/api/quit"),
            ("GET", "/api/as-results"),
            ("POST", "/api/ping"),
            ("GET", "/api/ping/"),
        ] {
            assert_eq!(body(&req(&a, m, p, ""))["error"], "その操作はありません", "{m} {p}");
        }
        assert_eq!(
            body(&req(&a, "POST", "/api/as-results", "{ 壊れた"))["error"],
            "送られた中身を読めません"
        );
        // 窓を前に出す頼みは数える（GPUI の窓が見張る）
        assert_eq!(body(&req(&a, "POST", "/api/show", "")), json!({ "ok": true }));
        req(&a, "POST", "/api/show", "");
        assert_eq!(a.life().show_requests, 2);
        assert_eq!(a.life().show_work, None);
        // 出してほしい作品も渡せる。そのあとの、作品のない頼みや読めない中身では消えない
        for b in [r#"{"work":"path:c:\\架空\\番号のない庭"}"#, "", "{ 壊れた", r#"{"work":1}"#] {
            assert_eq!(req(&a, "POST", "/api/show", b).status, 200);
            assert_eq!(a.life().show_work.as_deref(), Some(r"path:c:\架空\番号のない庭"), "{b}");
        }
        assert_eq!(a.life().show_requests, 6);
        // 画面のファイルはもう返さない（画面は GPUI）
        assert_eq!(req(&a, "GET", "/", "").status, 404);
        assert_eq!(req(&a, "GET", "/index.html", "").status, 404);
    }

    #[test]
    fn stopping_refuses_changes() {
        let a = app();
        a.life().running = false;
        assert_eq!(req(&a, "GET", "/api/ping", "").status, 503);
        assert_eq!(req(&a, "POST", "/api/show", "").status, 409);
        assert_eq!(req(&a, "POST", "/api/as-results", "{}").status, 409);
        // 知らない道順は、終わる途中でも 404
        assert_eq!(req(&a, "POST", "/api/other", "").status, 404);
    }

    #[test]
    fn job_status_waits_for_finisher() {
        let mut a = app();
        a.finisher("demo", |_, v, _| Ok(json!({ "finished": v })));
        let id = a.jobs.start("demo", Box::new(|_| Ok(json!(1)))).unwrap();
        while a.jobs.is_busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let v = job_status(&a, &id).unwrap().unwrap();
        assert_eq!(v.state, JobState::Done);
        assert_eq!(v.result, json!({ "finished": 1 }));
        assert!(job_status(&a, "zzz").unwrap().is_none());
        assert!(!job_cancel(&a, "zzz").unwrap());
    }
}
