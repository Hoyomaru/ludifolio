// Ludifolio の exe。前の PowerShell 版（owned-web.ps1 など）を Rust に書き直したもの。
// 前の版のファイルは消した（git の履歴にある）。コメントの「owned-core.ps1 の 〜」などは、元にした前の版の名前。
// 画面は GPUI の窓（crates/gui。Windows だけ）。窓を閉じたら終わる。2 つ目の起動は、開いている窓を前に出して終わる。
// 拡張機能のために、この PC の中（http://127.0.0.1）だけで待ち受け、起動のたびに作る合言葉がない操作は断る。
// -NoBrowser（テスト用）のときは窓を開かず、合図（/api/ping）が途絶えたら自分で終わる。
// 起動の引数は前の版（owned-web.ps1）と同じ（args.rs）。
// 窓を持たない exe（ターミナルの窓を出さない）。この exe を「Ludifolio.exe」の名前で置いて使う。
// 初めてのときは、デスクトップに「Ludifolio」のショートカットを置いて知らせる（shell::first_run_notice）。
// 個人のデータは exe の横の data\ に置く（-DataDir で変えられる）。前は exe の横に直接置いていたので、
// -DataDir がないときは、起動のたびに前の置き場に残っている物を data\ へ移す（ludifolio_app::relocate）。
// v4.0.0 でデータのファイル名を変えた（owned-gui-settings.json → settings.json など）ので、前の名前の物があれば新しい名前に変える

#![cfg_attr(not(test), windows_subsystem = "windows")]

// 分け方（docs/dev/history.md）：App の状態と操作・後始末・終わり方は crates/app、HTTP の受け口は crates/http、
// 中身は crates/core。ここは起動（引数・置き場・二重起動の防止・待ち受ける port）だけ
use ludifolio_app::{args, relocate, shell, web};
use ludifolio_core::pathsep::SEP;
use ludifolio_core::{fsx, jobs};
use platform::sys;

use chrono::Local;
use ludifolio_app::server::{App, Paths};
use md5::{Digest, Md5};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use sys::InstanceMutex;

/// 待ち受けを始めたか（止まったときの知らせの文言を分ける）
static STARTED: AtomicBool = AtomicBool::new(false);

fn main() {
    let started_at = Local::now().naive_local();
    let app_root = find_app_root();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let parsed = args::parse(raw);
    // 引数を読めないときも、記録はいつもの置き場に書く
    let (data_dir, no_browser) = match &parsed {
        Ok(a) => (data_dir_of(a, &app_root), a.no_browser),
        Err(_) => (app_root.join(relocate::DATA_DIR_NAME), false),
    };
    let outcome = parsed.and_then(|a| {
        std::panic::catch_unwind(|| run(a, app_root, data_dir.clone(), started_at))
            .unwrap_or_else(|p| Err(format!("panic: {}", jobs::panic_text(&p))))
    });
    match outcome {
        Ok(code) => std::process::exit(code),
        Err(msg) => fail(&data_dir, no_browser, &msg),
    }
}

/// 窓なしで起動するので、起動できなかったとき・途中で止まったときは、記録に書いて知らせの窓を出す
fn fail(data_dir: &Path, no_browser: bool, msg: &str) -> ! {
    fsx::write_log(data_dir, msg);
    if !no_browser {
        let what = if STARTED.load(Ordering::SeqCst) {
            "Ludifolio が途中で止まりました。"
        } else {
            "Ludifolio を起動できませんでした。"
        };
        sys::error_box(
            &format!("{what}\n\n{msg}\n\n（{} にも書きました）", data_dir.join(fsx::LOG_NAME).display()),
            "Ludifolio",
        );
    }
    std::process::exit(1)
}

/// 拡張機能のフォルダ（extension\）のある場所。exe の置き場から上へ探す（開発中は server\target\release の上）。
/// 目印は、ZIP では extension\manifest.json（組み立てた物）、リポジトリでは extension\wxt.config.ts（組み立てる前でも見つかるように）。
/// 見つからなければ exe の置き場。設定などは、この中の data\ に置く
fn find_app_root() -> PathBuf {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    exe.ancestors()
        .find(|d| {
            let ext = d.join("extension");
            ext.join("manifest.json").is_file() || ext.join("wxt.config.ts").is_file()
        })
        .map(Path::to_path_buf)
        .unwrap_or(exe)
}

fn data_dir_of(a: &args::Args, app_root: &Path) -> PathBuf {
    let d = a.data_dir.clone().unwrap_or_else(|| app_root.join(relocate::DATA_DIR_NAME));
    std::path::absolute(&d).unwrap_or(d)
}

/// 置き場（DataDir）ごとの Mutex の名前。PowerShell 版と同じ名前にして、どちらが動いていても 2 つ目が待ち受けないようにする
fn instance_mutex_name(dir: &Path) -> String {
    let full = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let text = full.to_string_lossy().trim_end_matches(SEP).to_lowercase();
    format!("Local\\owned-web-{}", web::hex(&Md5::digest(text.as_bytes())))
}

/// 動いている（pid が生きている）サーバーの lock の port と合言葉と pid
fn read_live_lock(path: &Path) -> Option<(u16, String, u32)> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let port = u16::try_from(v["port"].as_u64()?).ok().filter(|p| *p != 0)?;
    let token = v["token"].as_str().filter(|t| !t.is_empty())?.to_string();
    let pid = u32::try_from(v["pid"].as_u64()?).ok()?;
    sys::process_alive(pid).then_some((port, token, pid))
}

/// 「窓を前に出して」と頼んだ答え
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    /// 窓を前に出した
    Yes,
    /// 終わる途中（動いている処理を区切りまで終えている）
    Ending,
    /// 答えがない（起動の途中・終わる直前など）
    NoAnswer,
}

/// 動いている Ludifolio に「窓を前に出して」と頼む（POST /api/show）
fn ask_show(port: u16, token: &str) -> Shown {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(3))
    else {
        return Shown::NoAnswer;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let req = format!(
        "POST /api/show HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Owned-Token: {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let mut head = [0u8; 12];
    if s.write_all(req.as_bytes()).is_err() || s.read_exact(&mut head).is_err() {
        return Shown::NoAnswer;
    }
    match &head[9..] {
        b"200" => Shown::Yes,
        b"409" => Shown::Ending,
        _ => Shown::NoAnswer,
    }
}

/// ほかの Ludifolio が印を持っていたとき、答えがないまま待つ時間
const NO_ANSWER_WAIT: Duration = Duration::from_secs(30);
/// 終わる途中と分かってから、知らせの窓を出すまで（ふつうは 1 秒もかからずに終わるので、すぐには出さない）
const ENDING_NOTICE_AFTER: Duration = Duration::from_secs(2);

/// 二重起動を防ぐ印を取る。ほかが持っていれば ask（窓を前に出してもらう）で様子を聞き、
/// 出してもらえたら None（こちらは終わる）。終わる途中なら、終わるのを待って印を取る
/// （前の処理がまだファイルを動かしたり記録を書いたりしている間に、2 つ目が同じ data を使わないように）。
/// 待ちが長いときは on_ending を 1 回だけ呼ぶ
fn take_turn(
    acquire: impl Fn() -> Result<InstanceMutex, String>,
    ask: impl Fn() -> Shown,
    on_ending: impl FnOnce(),
    no_answer_wait: Duration,
    notice_after: Duration,
) -> Result<Option<InstanceMutex>, String> {
    let mut until = Instant::now() + no_answer_wait;
    let mut ending_since: Option<Instant> = None;
    let mut on_ending = Some(on_ending);
    loop {
        let m = acquire()?;
        if m.held() {
            return Ok(Some(m));
        }
        drop(m);
        match ask() {
            Shown::Yes => return Ok(None),
            Shown::Ending => {
                let since = *ending_since.get_or_insert_with(Instant::now);
                until = Instant::now() + no_answer_wait;
                if since.elapsed() >= notice_after
                    && let Some(f) = on_ending.take()
                {
                    f();
                }
            }
            Shown::NoAnswer if Instant::now() >= until => return Ok(None),
            Shown::NoAnswer => {}
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn run(a: args::Args, app_root: PathBuf, data_dir: PathBuf, started_at: chrono::NaiveDateTime) -> Result<i32, String> {
    // ---------- 二重起動の防止 ----------
    // 置き場ごとの名前付き Mutex を、終わるまでずっと持つ（窓を閉じたあと、動いている処理を区切りまで待つ間も）。
    // 取れなければ、ほかが動いている（か起動している途中）なので、その lock ができるのを待って、そちらの窓を前に出してもらい、終わる。
    // そちらが終わる途中なら、終わるのを待ってから起動する（take_turn）
    // -DataDir がないときは、前の置き場（exe の横）から data\ へ引っ越す。前の版が前の置き場で動いていれば、
    // そちらの窓を前に出して終わる（データを使っている最中なので、移すのは閉じたあとの起動で）
    let old_place = a.data_dir.is_none().then(|| app_root.clone());
    if let Some(old) = &old_place
        && let Some((port, token, pid)) = read_live_lock(&old.join(relocate::OLD_LOCK))
    {
        if !a.no_browser {
            sys::allow_foreground(pid);
            ask_show(port, &token);
        }
        return Ok(0);
    }
    let paths = Paths::new(app_root, data_dir);
    let mutex_name = instance_mutex_name(&paths.data_dir);
    // 前の版（v3 まで）は同じ名前の Mutex を持ち、起動中の印を前の名前で書く
    let old_lock = paths.data_dir.join(relocate::OLD_LOCK);
    let turn = take_turn(
        || InstanceMutex::try_acquire(&mutex_name).map_err(|e| format!("二重起動を防ぐ印を作れません: {e}")),
        || match read_live_lock(&paths.lock).or_else(|| read_live_lock(&old_lock)) {
            None => Shown::NoAnswer,
            // 窓を使わない起動（テスト用）は、動いていると分かれば終わる
            Some(_) if a.no_browser => Shown::Yes,
            Some((port, token, pid)) => {
                sys::allow_foreground(pid);
                ask_show(port, &token)
            }
        },
        || {
            std::thread::spawn(|| {
                shell::notice_box("前の Ludifolio が、動いていた処理を区切りまで終えています。\n\n終わったら、窓を自動で開きます。");
            });
        },
        NO_ANSWER_WAIT,
        ENDING_NOTICE_AFTER,
    )?;
    let Some(mut mutex) = turn else { return Ok(0) };
    // 印を持ってから名前を変える・移す（2 つ同時に起動しても、するのは 1 つだけ）
    // 前の版（v3 まで）が置き場に残した起動中の印（動いていないのは、Mutex を取れたことで確かめた）
    let _ = std::fs::remove_file(paths.data_dir.join(relocate::OLD_LOCK));
    let renamed = relocate::rename_old_names(&paths.data_dir)?;
    if !renamed.kept.is_empty() {
        fsx::write_log(
            &paths.data_dir,
            &format!(
                "新しい名前のファイルがもうあったので、前の名前のまま残しました（上書きしない）: {}",
                renamed.kept.join("、")
            ),
        );
    }
    if let Some(old) = &old_place {
        // 前の版が残した起動中の印（動いていないのは上で確かめた）
        let _ = std::fs::remove_file(old.join(relocate::OLD_LOCK));
        let r = relocate::move_old_data(old, &paths.data_dir)?;
        if !r.kept.is_empty() {
            fsx::write_log(
                &paths.data_dir,
                &format!(
                    "前の置き場と data の両方にあったので、前の置き場に残しました（上書きしない）: {}",
                    r.kept.join("、")
                ),
            );
        }
    }

    // ---------- 待ち受け ----------
    let candidates: Vec<u16> = if a.port != 0 { vec![a.port] } else { (8731..=8740).collect() };
    let (listener, port) = candidates
        .iter()
        .find_map(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).ok().map(|l| (l, *p)))
        .ok_or_else(|| {
            format!(
                "待ち受けられる port がありません（{}）",
                candidates.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
            )
        })?;
    let token = web::new_token();
    STARTED.store(true, Ordering::SeqCst);
    std::fs::create_dir_all(&paths.data_dir).map_err(|e| format!("置き場を作れません: {e}"))?;
    let lock_text = json!({ "port": port, "token": token, "pid": std::process::id() }).to_string();
    fsx::write_text_safely(&paths.lock, &lock_text).map_err(|e| format!("{} を書けません: {e}", paths.lock.display()))?;

    // 初めてのときだけ、デスクトップにショートカットを置いて知らせる（閉じるのを待たずに画面を開く）
    if !a.no_browser
        && let Ok(exe) = std::env::current_exe()
    {
        let log_dir = paths.data_dir.clone();
        let desktop = shell::desktop_dir();
        if let Some(text) = shell::first_run_notice(&exe, &paths.data_dir, desktop.as_deref(), |e| fsx::write_log(&log_dir, e)) {
            std::thread::spawn(move || shell::notice_box(&text));
        }
    }
    let lock_path = paths.lock.clone();
    // 窓は Windows だけ（GPUI の画面は Windows でだけ組み立てる。ほかの OS は待ち受けだけ）
    let window = !a.no_browser && cfg!(windows);
    let app = Arc::new(App::new(a, paths, port, token, started_at));
    let result = if window {
        serve_with_gui(app, listener)
    } else {
        ludifolio_http::run(app, listener)
    };
    // 自分の lock なら消す。印は最後に手放す（次の起動が書いた lock を消さないように）
    if read_lock_pid(&lock_path) == Some(std::process::id()) {
        let _ = std::fs::remove_file(&lock_path);
    }
    mutex.release();
    result.map(|_| 0)
}

/// GPUI の画面。待ち受けは別のスレッドで動かし、このスレッドで窓を動かす（GPUI は最初のスレッドで動かす）。
/// 窓を閉じたら、すぐ終わる合図を出す（「終了」と同じ。動いている処理があれば区切りまで待つ）
#[cfg(windows)]
fn serve_with_gui(app: Arc<App>, listener: std::net::TcpListener) -> Result<(), String> {
    let server_app = app.clone();
    let server = std::thread::spawn(move || ludifolio_http::run(server_app, listener));
    ludifolio_gui::run(app.clone());
    app.life().running = false;
    server.join().unwrap_or_else(|_| Err("待ち受けが止まりました".into()))
}

#[cfg(not(windows))]
fn serve_with_gui(_app: Arc<App>, _listener: std::net::TcpListener) -> Result<(), String> {
    unreachable!("窓は Windows だけ")
}

fn read_lock_pid(path: &Path) -> Option<u32> {
    let v: serde_json::Value = serde_json::from_str(std::fs::read_to_string(path).ok()?.trim_start_matches('\u{feff}')).ok()?;
    u32::try_from(v["pid"].as_u64()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_name_matches_powershell() {
        // PowerShell 版: [IO.Path]::GetFullPath($Dir).TrimEnd('\').ToLowerInvariant() の UTF-8 の MD5
        let n = instance_mutex_name(Path::new(r"C:\Data\"));
        assert_eq!(n, format!("Local\\owned-web-{}", web::hex(&Md5::digest(b"c:\\data"))));
    }

    #[test]
    fn live_lock_needs_live_pid() {
        let d = std::env::temp_dir().join(format!("owned-web-test-lock-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("ludifolio.lock");
        std::fs::write(&p, json!({ "port": 8731, "token": "t", "pid": std::process::id() }).to_string()).unwrap();
        assert_eq!(read_live_lock(&p), Some((8731, "t".to_string(), std::process::id())));
        std::fs::write(&p, json!({ "port": 8731, "token": "t", "pid": 0 }).to_string()).unwrap();
        assert_eq!(read_live_lock(&p), None);
        std::fs::write(&p, "{ 壊れた").unwrap();
        assert_eq!(read_live_lock(&p), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ask_show_sends_token() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = vec![0u8; 1024];
            let n = s.read(&mut buf).unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        assert_eq!(ask_show(port, "abc123"), Shown::Yes);
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /api/show HTTP/1.1\r\n"), "{req}");
        assert!(req.contains("X-Owned-Token: abc123\r\n"), "{req}");
        // 待ち受けていなければ答えなし（閉じた port）
        let closed = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        assert_eq!(ask_show(closed, "t"), Shown::NoAnswer);
    }

    #[test]
    fn ask_show_tells_ending() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = vec![0u8; 1024];
            let _ = s.read(&mut buf).unwrap();
            s.write_all(b"HTTP/1.1 409 Conflict\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        assert_eq!(ask_show(port, "t"), Shown::Ending);
        server.join().unwrap();
    }

    /// 別のスレッドで印を持ち、ms たったら手放す
    fn hold(name: &str, ms: u64) -> std::thread::JoinHandle<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        let name = name.to_string();
        let h = std::thread::spawn(move || {
            let mut m = InstanceMutex::try_acquire(&name).unwrap();
            assert!(m.held());
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(ms));
            m.release();
        });
        rx.recv().unwrap();
        h
    }

    #[test]
    fn turn_waits_while_the_other_is_ending() {
        let name = format!("Local\\ludifolio-test-turn-{}", std::process::id());
        let acquire = || InstanceMutex::try_acquire(&name).map_err(|e| e.to_string());
        let ms = Duration::from_millis;
        // 終わる途中なら、手放すまで待って自分が取る（答えがない間の期限 100 ミリ秒を過ぎても待つ）。知らせは 1 回
        let h = hold(&name, 900);
        let notices = std::cell::Cell::new(0);
        let start = Instant::now();
        let m = take_turn(acquire, || Shown::Ending, || notices.set(notices.get() + 1), ms(100), ms(300)).unwrap();
        assert!(m.as_ref().is_some_and(InstanceMutex::held));
        assert!(start.elapsed() >= ms(500));
        assert_eq!(notices.get(), 1);
        h.join().unwrap();
        drop(m);
        // 窓を前に出してもらえたら、待たずに終わる
        let h = hold(&name, 300);
        assert!(
            take_turn(acquire, || Shown::Yes, || panic!("知らせない"), ms(100), ms(0))
                .unwrap()
                .is_none()
        );
        // 答えがなければ、期限で終わる
        assert!(
            take_turn(acquire, || Shown::NoAnswer, || panic!("知らせない"), ms(0), ms(0))
                .unwrap()
                .is_none()
        );
        h.join().unwrap();
    }
}
