// App の振る舞いのテストで共通に使う部品（前は tests/owned-web-server.helpers.ps1）。
// exe を起動せず、App を作って、画面と同じ型のある操作（read・write・refused・job）を呼ぶ。
// HTTP で来る要求は dispatch を直接呼ぶ（send。合言葉・Host・Origin も本物と同じに付ける）。
// 作品名・パスはすべて架空のもの。tests/*.rs は、このファイルを mod common; で読み込む
#![allow(dead_code)]

use ludifolio_app::args::Args;
use ludifolio_app::jobs::{JobId, JobResult, JobState, JobView};
use ludifolio_app::server::{self, ApiError, App, Incoming, Paths, dispatch};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// テストごとの一時フォルダ。CI の一時フォルダは短い名前（RUNNER~1）なので、長い名前に直したものを使う
/// （サーバーは集めた作品を長い名前で覚えるので、短い名前のパスで送ると別の作品になる）
pub use ludifolio_core::testutil::long_temp_dir as temp_dir;

/// テストの App は待ち受けないので、port は Host を作るためだけのもの
const PORT: u16 = 18700;
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// リポジトリの根（拡張機能 extension/ のある所）
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap()
}

/// 答え（JSON なら読んだもの、そうでなければ文字）
pub struct Res {
    pub status: u16,
    pub body: Value,
}

/// 要求の細かい形（Send-Http の -NoToken・-Origin・-HostHeader・-Token）
pub struct Opt<'a> {
    pub token: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub host: Option<&'a str>,
}

impl Default for Opt<'_> {
    fn default() -> Self {
        Opt {
            token: Some(TOKEN),
            origin: None,
            host: None,
        }
    }
}

pub struct Srv {
    pub app: Arc<App>,
    pub data: PathBuf,
    /// start_watching で見張りを回したとき、見張りが終わった（exe なら終わった）か
    exited: Option<Arc<AtomicBool>>,
}

impl Srv {
    /// テスト用の App を作る（Start-TestServer）。args で -FakeDLsite などを付ける
    pub fn start(data: &Path, args: impl FnOnce(&mut Args)) -> Srv {
        std::fs::create_dir_all(data).unwrap();
        let mut a = Args {
            data_dir: Some(data.to_path_buf()),
            port: PORT,
            no_browser: true,
            idle_seconds: 30,
            ..Args::default()
        };
        args(&mut a);
        let paths = Paths::new(repo_root(), data.to_path_buf());
        let app = App::new(a, paths, PORT, TOKEN.to_string(), chrono::Local::now().naive_local());
        Srv {
            app: Arc::new(app),
            data: data.to_path_buf(),
            exited: None,
        }
    }

    /// start と同じだが、exe と同じ見張り（crates/http の serve の loop：200 ミリ秒ごとの tick と quit_step、最後に finish）も
    /// 別のスレッドで回す。遊んでいるかの見張り・合図が途絶えたら終わる・「終了」を確かめるとき
    pub fn start_watching(data: &Path, args: impl FnOnce(&mut Args)) -> Srv {
        let mut srv = Srv::start(data, args);
        let exited = Arc::new(AtomicBool::new(false));
        let (app, flag) = (srv.app.clone(), exited.clone());
        std::thread::spawn(move || {
            let mut w = ludifolio_app::watch::Watch::default();
            loop {
                std::thread::sleep(ludifolio_app::watch::TICK);
                w.tick(&app);
                if w.quit_step(&app) {
                    break;
                }
            }
            ludifolio_app::watch::finish(&app);
            flag.store(true, Ordering::SeqCst);
        });
        srv.exited = Some(exited);
        srv
    }

    /// 見張りが終わるまで待つ（Process.WaitForExit）。終われば true
    pub fn wait_exit(&self, seconds: u64) -> bool {
        let flag = self.exited.as_ref().expect("start_watching で始めたときだけ");
        wait_until(seconds, || flag.load(Ordering::SeqCst))
    }

    pub fn send_with(&self, method: &str, path: &str, body: Option<&Value>, o: Opt) -> Res {
        let me = format!("127.0.0.1:{PORT}");
        let r = Incoming {
            method: method.to_string(),
            path: path.to_string(),
            host: o.host.unwrap_or(&me).to_string(),
            origin: o.origin.map_or_else(|| format!("http://{me}"), str::to_string),
            token: o.token.unwrap_or("").to_string(),
            body: body.map(|b| serde_json::to_vec(b).unwrap()).unwrap_or_default(),
        };
        let out = dispatch(&self.app, r);
        let body = if out.content_type.starts_with("application/json") && !out.body.is_empty() {
            serde_json::from_slice(&out.body).unwrap()
        } else {
            Value::String(String::from_utf8_lossy(&out.body).into_owned())
        };
        Res { status: out.status, body }
    }

    /// 合言葉と自分の Origin を付けた要求（Send-Http）
    pub fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Res {
        self.send_with(method, path, body, Opt::default())
    }

    /// 200 でなければ止める（Invoke-Api）
    pub fn api(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
        let r = self.send(method, path, body);
        assert_eq!(r.status, 200, "{method} {path} → {} {}", r.status, r.body);
        r.body
    }

    pub fn get(&self, path: &str) -> Value {
        self.api("GET", path, None)
    }

    /// 読むだけの型のある操作を呼ぶ（画面の api.rs と同じく server::run を通す）。断られたら止める
    pub fn read<T>(&self, f: impl FnOnce(&App) -> Result<T, ApiError>) -> T {
        server::run(&self.app, "テスト（読む）", false, f).unwrap_or_else(|e| panic!("断られました: {e}"))
    }

    /// 変える型のある操作を呼ぶ（終わる途中なら断られる）。断られたら止める
    pub fn write<T>(&self, f: impl FnOnce(&App) -> Result<T, ApiError>) -> T {
        server::run(&self.app, "テスト（変える）", true, f).unwrap_or_else(|e| panic!("断られました: {e}"))
    }

    /// 断られるはずの変える操作を呼び、その文言を返す。通ってしまったら止める
    pub fn refused<T: std::fmt::Debug>(&self, f: impl FnOnce(&App) -> Result<T, ApiError>) -> String {
        match server::run(&self.app, "テスト（断られる）", true, f) {
            Ok(v) => panic!("断られるはずが通りました: {v:?}"),
            Err(e) => e,
        }
    }

    /// 裏の処理（id）が終わるまで待ち、終わった様子を返す（画面と同じく server::job_status で聞く）
    pub fn wait_job(&self, id: &str) -> JobView {
        let until = Instant::now() + Duration::from_secs(60);
        while Instant::now() < until {
            let v = self.read(|app| server::job_status(app, id)).expect("処理がある");
            if v.state != JobState::Running {
                return v;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("裏の処理が 60 秒で終わりませんでした");
    }

    /// 裏の処理を始めて、終わった様子を返す（done でなくても返す）
    pub fn job_view<R>(&self, f: impl FnOnce(&App) -> Result<JobId<R>, ApiError>) -> (JobId<R>, JobView) {
        let id = self.write(f);
        let v = self.wait_job(&id);
        (id, v)
    }

    /// 裏の処理を始めて、終わるまで待ち、結果を型のまま返す。done でなければ止める
    pub fn job<R: JobResult>(&self, f: impl FnOnce(&App) -> Result<JobId<R>, ApiError>) -> R {
        let (id, v) = self.job_view(f);
        assert_eq!(v.state, JobState::Done, "裏の処理が終わりませんでした: {}", v.error);
        id.result(&v).unwrap()
    }

    pub fn read_data(&self, name: &str) -> String {
        std::fs::read_to_string(self.data.join(name)).unwrap()
    }
}

/// 待つ（Wait-Until）。cond が真になれば true
pub fn wait_until(seconds: u64, mut cond: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < until {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// BOM なしの UTF-8 で書く（親のフォルダも作る）
pub fn write(path: &Path, text: &str) {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(path, text).unwrap();
}

pub fn mkdirs(paths: &[&Path]) {
    for p in paths {
        std::fs::create_dir_all(p).unwrap();
    }
}

pub fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn write_settings(dir: &Path, o: &Value) {
    write(&dir.join("settings.json"), &serde_json::to_string_pretty(o).unwrap());
}

/// 更新・ライブラリ用の設定（New-UpdatesData）
pub fn new_updates_data(dir: &Path, game_dirs: &[&Path]) {
    let dirs: Vec<String> = game_dirs.iter().map(|p| s(p)).collect();
    write_settings(
        dir,
        &json!({ "Sources": [], "GameDirs": dirs, "Depth": 2, "Threshold": 0.6, "BookmarkFolder": "", "ExtensionReady": false }),
    );
}

/// 照らし合わせ用の設定（New-CheckData）
pub fn new_check_data(dir: &Path, bookmarks: &Path, game_dirs: &[&Path], extension_ready: bool) {
    let dirs: Vec<String> = game_dirs.iter().map(|p| s(p)).collect();
    write_settings(
        dir,
        &json!({ "Sources": [s(bookmarks)], "GameDirs": dirs, "Depth": 2, "Threshold": 0.6,
                 "BookmarkFolder": "ブックマーク バー / 架空の棚", "ExtensionReady": extension_ready }),
    );
}

/// 作り物の DLsite の答え（-FakeDLsite で <DataDir>\fake-dlsite.json を読む）
pub fn write_fake_dlsite(dir: &Path, fake: &Value) {
    write(&dir.join("fake-dlsite.json"), &serde_json::to_string_pretty(fake).unwrap());
}

/// 架空の Bookmarks（フォルダ「ブックマーク バー / 架空の棚」に DLsite の作品 4 つ。New-TestBookmarks）
pub fn new_test_bookmarks(path: &Path, synced: bool) {
    let u = |code: &str, name: &str| json!({ "type": "url", "name": format!("{name} | DLsite"), "url": format!("https://www.dlsite.com/maniax/work/=/product_id/{code}.html") });
    let mut o = json!({
        "roots": {
            "bookmark_bar": { "name": "ブックマーク バー", "type": "folder", "children": [
                { "name": "架空の棚", "type": "folder", "children": [
                    u("RJ01000001", "架空の冒険2"), u("RJ01000006", "架空の旅路"),
                    u("RJ01000007", "夜明けの物語 外伝の章"), u("RJ01000009", "どこにもない作品")
                ] }
            ] },
            "other": { "name": "その他のブックマーク", "type": "folder", "children": [] }
        },
        "version": 1
    });
    if synced {
        o["sync_metadata"] = json!("abc");
    }
    write(path, &serde_json::to_string_pretty(&o).unwrap());
}

/// AS の結果の見出し（$script:Head）
pub fn head() -> Value {
    json!(
        "作品コード\t種類\t見つけ方\t最新\tバージョン\tパッチ/翻訳\t新着/更新\tURL\tタイトル\t印\tリスト\t手元の版\t手元と比べて"
            .split('\t')
            .collect::<Vec<_>>()
    )
}

/// AS の結果の 1 行（Row）
pub fn row(code: &str, ver: &str, local: &str, cmp: &str) -> Value {
    let line =
        format!("{code}\tスレッド\tコード\t★\t{ver}\t\t\thttps://example.invalid/{code}\tタイトル {code}\t\t持っている\t{local}\t{cmp}");
    json!(line.split('\t').collect::<Vec<_>>())
}

/// 一覧（items・rows など）から、ある項目がその値のものを探す
pub fn find<'a>(list: &'a Value, key: &str, value: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|x| x[key] == value)
}

pub fn count_where(list: &Value, f: impl Fn(&Value) -> bool) -> usize {
    list.as_array().map_or(0, |a| a.iter().filter(|x| f(x)).count())
}

pub fn len(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

/// クエリ用に %XX にする
pub fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Edge の代わりに「名前で待つ・終わらせる」プロセス（New-FakeWaitExe）。PING.EXE を毎回ちがう名前で写して使う。
/// ping そのものを名前で待つ・終わらせると、同時に動くほかのテストの ping まで待ったり終わらせたりしてしまう
#[cfg(windows)]
pub struct FakeWait {
    /// 待つプロセスの名前（.exe なし。EdgeWait の process に入れる）
    pub name: String,
    pub path: PathBuf,
}

#[cfg(windows)]
impl FakeWait {
    pub fn new(dir: &Path) -> FakeWait {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(Instant::now().elapsed().as_nanos());
        let name = format!("fakeedge{:08x}", h.finish() as u32);
        let path = dir.join(format!("{name}.exe"));
        let ping = PathBuf::from(std::env::var("SystemRoot").unwrap())
            .join("System32")
            .join("PING.EXE");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::copy(ping, &path).unwrap();
        FakeWait { name, path }
    }

    /// 写した ping を起動する（seconds 秒ほど動く。窓は出さない。Start-FakeWait）
    pub fn start(&self, seconds: u32) -> std::process::Child {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        Command::new(&self.path)
            .args(["-n", &seconds.to_string(), "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
            .unwrap()
    }
}

/// 終わらせる（もう終わっていてもよい）
pub fn kill(p: &mut std::process::Child) {
    let _ = p.kill();
    let _ = p.wait();
}
