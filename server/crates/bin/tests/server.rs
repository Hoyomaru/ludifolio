// exe としてのサーバーの動き（前は tests/owned-web-server.Tests.ps1 の、プロセスを見る Describe）。
// 起動・二重起動・合図が途絶えたら終わる・port がふさがっている・本物の HTTP の頭（CSP・Host）・HTTP で受けるのは 3 本だけ、を見る。
// exe はふだんと同じ形で起動する（-NoBrowser だけ付ける）。終わらせるのは、合図を止めて -IdleSeconds を待つ（Server::stop）。
// exe を動かさなくても確かめられるもの（設定・更新・照らし合わせ・起動し直し）は crates/app/tests/server_api.rs にある。
// Pester の Describe 1 つを #[test] 1 つにし、It は順に「// It: …」の区切りで書く（前の It の結果を次が使う）。
// テストは同じプロセスの中で同時に動くので、port はテストごとに別にする（18820〜18829）。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use serde_json::json;

#[test]
fn server_basics() {
    // Describe: サーバー
    // 合図が途絶えたら終わるのを最後に見るので、IdleSeconds は短くし、途中で合図を送りながら進める
    let data = temp_dir("srv").join("data");
    let mut srv = Server::start(&data, 18820, 5, &[]);
    let me = "127.0.0.1:18820";

    // It: 合言葉つきの ping は 200
    assert_eq!(srv.api("GET", "/api/ping", None)["ok"], true);

    // It: 合言葉なしの API は 403
    let no_token = |srv: &Server, method: &str, path: &str| {
        let origin = format!("http://{me}");
        let o = Opt {
            token: None,
            origin: Some(&origin),
            host: None,
        };
        srv.send_with(method, path, None, o)
    };
    assert_eq!(no_token(&srv, "GET", "/api/ping").status, 403);

    // It: 古い合言葉の API は 403
    let old = "0".repeat(64);
    let o = Opt {
        token: Some(&old),
        origin: Some("https://www.anime-sharing.com"),
        host: None,
    };
    let r = srv.send_with("POST", "/api/as-results", Some(&json!({ "head": [], "rows": [] })), o);
    assert_eq!(r.status, 403);

    // It: Host が localhost の要求は、合言葉があっても 403（理由は JSON）
    let o = Opt {
        token: None,
        origin: None,
        host: Some("localhost:18820"),
    };
    let r = srv.send_with("GET", "/api/ping", None, o);
    assert_eq!((r.status, r.body["error"].as_str()), (403, Some("Host が違います")));

    // It: API の 403 は理由を JSON で返す
    assert_eq!(no_token(&srv, "GET", "/api/ping").body["error"], "合言葉が違います");

    // It: 画面のファイルはもう返さない（画面は GPUI の窓）
    assert_eq!(srv.send("GET", "/", None).status, 404);

    // It: 知らない API は 404
    assert_eq!(srv.send("GET", "/api/nope", None).status, 404);

    // It: 2 つ目を起動しても待ち受けず、すぐ終わる（2 つ目は動いているほうに ping を送るので、それも合図になる）
    srv.api("GET", "/api/ping", None);
    let mut p2 = spawn(&args(&["-DataDir", &s(&data), "-Port", "18821", "-NoBrowser"]));
    assert!(wait_exit(&mut p2, 20));
    assert_eq!(read_json(&data.join("ludifolio.lock"))["pid"], srv.process.id());
    assert_eq!(srv.api("GET", "/api/ping", None)["shown"], 0);

    // It: 窓を開く 2 つ目（-NoBrowser なし）は、動いているほうに窓を前に出すよう頼んで（POST /api/show）、すぐ終わる
    srv.api("GET", "/api/ping", None);
    // （作品を付けて頼んでも同じ）
    let mut p3 = spawn(&args(&["-DataDir", &s(&data), "-Port", "18821", "-Work", "RJ01000060"]));
    assert!(wait_exit(&mut p3, 20));
    assert_eq!(p3.wait().unwrap().code(), Some(0));
    assert_eq!(srv.api("GET", "/api/ping", None)["shown"], 1);

    // It: IdleSeconds のあいだ合図がなければ終わり（最初の合図のあと）、lock が消える
    assert!(wait_exit(&mut srv.process, 20));
    assert!(!data.join("ludifolio.lock").exists());
}

#[test]
fn http_only_three_paths() {
    // Describe: サーバー：HTTP で受けるのは、拡張機能と 2 つ目の起動が使う 3 本だけ
    let data = temp_dir("plain");
    let mut srv = Server::start(&data, 18829, 30, &[]);

    // It: ping・show は受ける
    assert_eq!(srv.api("GET", "/api/ping", None)["ok"], true);
    assert_eq!(srv.api("POST", "/api/show", None)["ok"], true);
    assert_eq!(srv.api("GET", "/api/ping", None)["shown"], 1);

    // It: AS Patch Finder の結果（anime-sharing.com のページから、合言葉つき）は受ける
    let o = Opt {
        token: Some(&srv.token),
        origin: Some("https://www.anime-sharing.com"),
        host: None,
    };
    let r = srv.send_with("POST", "/api/as-results", Some(&json!({ "head": [], "rows": [] })), o);
    assert!(r.status != 404 && r.status != 403, "{} {}", r.status, r.body);

    // It: ほかの道順と画面のファイルは 404（合言葉があっても）
    for (m, p) in [
        ("GET", "/api/settings"),
        ("POST", "/api/quit"),
        ("GET", "/api/jobs/current"),
        ("GET", "/api/as-results"),
        ("GET", "/"),
        ("GET", "/index.html"),
    ] {
        let r = srv.send(m, p, None);
        assert_eq!(r.status, 404, "{m} {p}");
        assert_eq!(r.body["error"], "その操作はありません", "{m} {p}");
    }

    // It: 受ける道順も、合言葉は今までどおり要る
    let no_token = Opt {
        token: None,
        origin: None,
        host: None,
    };
    assert_eq!(srv.send_with("GET", "/api/ping", None, no_token).status, 403);

    // It: 合言葉が違えば、大きな中身でも受け取らずに断り、断った答え（403）は相手に届く
    // （AS Patch Finder は、403 なら送るのをやめる。Ludifolio を起動し直すと合言葉が変わる）
    let big = json!("x".repeat(8 * 1024 * 1024));
    let wrong = Opt {
        token: Some("ちがう合言葉"),
        origin: None,
        host: None,
    };
    assert_eq!(srv.send_with("POST", "/api/as-results", Some(&big), wrong).status, 403);

    // It: 大きすぎる中身は、届くのを待たずに断る（頭の Content-Length で見る）
    use std::io::{Read, Write};
    let mut st = std::net::TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
    st.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
    let head = format!(
        "POST /api/as-results HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Owned-Token: {}\r\nContent-Length: 200000000\r\nConnection: close\r\n\r\n",
        srv.port, srv.token
    );
    st.write_all(head.as_bytes()).unwrap();
    let mut got = [0u8; 12];
    st.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"HTTP/1.1 413");
    kill(&mut srv.process);
}

#[test]
fn twin_start_only_one_runs() {
    // Describe: サーバー：同時に 2 つ起動しても 1 つだけ動く
    // It: 同じ置き場で同時に起動すると、1 つは待ち受けずに終わり、lock は残ったほうを指す
    let data = temp_dir("twin");
    let start = |port: &str| spawn(&args(&["-DataDir", &s(&data), "-Port", port, "-NoBrowser", "-IdleSeconds", "30"]));
    // lock を書く前に両方が「動いているものはない」と判断すると、2 つとも待ち受けていた
    let mut a = start("18822");
    let mut b = start("18823");
    wait_until(40, || has_exited(&mut a) || has_exited(&mut b));
    std::thread::sleep(std::time::Duration::from_secs(2));
    let (a_alive, b_alive) = (!has_exited(&mut a), !has_exited(&mut b));
    let alive_pid = if a_alive { a.id() } else { b.id() };
    let lock = read_json(&data.join("ludifolio.lock"));
    kill(&mut a);
    kill(&mut b);
    assert_eq!(usize::from(a_alive) + usize::from(b_alive), 1);
    assert_eq!(lock["pid"], alive_pid);
}

#[test]
fn review_findings_over_http() {
    // Describe: レビューで見つかったこと（本物の HTTP の頭と、合図の期限を見るので、exe を動かす）
    // check の様子・戻すための記録は crates/app/tests/server_api.rs（check_progress_and_undo_log）にある
    let t = temp_dir("review");
    let data = t.join("review");
    let mut srv = Server::start(&data, 18827, 3, &[]);

    // It: 答えに CSP（ほかのサイトに埋め込ませない）が付く
    let r = srv.send("GET", "/api/ping", None);
    let csp = r.header("Content-Security-Policy");
    assert!(csp.contains("default-src 'self'"), "{csp}");
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");

    // It: 合図でなくても、要求があるあいだはサーバーが止まらない（AS Patch Finder が結果を送っている間など）
    srv.api("GET", "/api/ping", None);
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        srv.api(
            "POST",
            "/api/as-results",
            Some(&json!({ "head": head(), "rows": [], "done": false })),
        );
    }
    assert!(!has_exited(&mut srv.process));
    // 合図が途絶えたら終わるのは server_basics で見たので、ここでは待たずに終わらせる
    kill(&mut srv.process);
}

#[test]
fn stops_when_old_data_is_left() {
    // Describe: サーバー：v3 までの名前のデータ
    // It: 残っていれば、空の状態で始めずに、理由を記録に書いて 1 で終わる。データには触らない
    let data = temp_dir("oldnames");
    std::fs::write(data.join("owned-gui-settings.json"), "{\"a\":1}").unwrap();
    let mut p = spawn(&args(&["-DataDir", &s(&data), "-Port", "18824", "-NoBrowser"]));
    assert!(wait_exit(&mut p, 30));
    assert_eq!(p.wait().unwrap().code(), Some(1));
    let log = std::fs::read_to_string(data.join("error.log")).unwrap();
    assert!(log.contains("owned-gui-settings.json") && log.contains("4.1.1"), "{log}");
    assert_eq!(std::fs::read_to_string(data.join("owned-gui-settings.json")).unwrap(), "{\"a\":1}");
    assert!(!data.join("settings.json").exists());

    // It: 今の名前の物がもうあれば、ふつうに始める
    std::fs::write(data.join("settings.json"), "{}").unwrap();
    let mut srv = Server::start(&data, 18824, 30, &[]);
    kill(&mut srv.process);
}

#[test]
fn backup_saves_and_exit() {
    // Describe: 起動の引数 -BackupSaves（Playnite のプラグインが、ゲームが終わったときに呼ぶ）
    // It: 待ち受けも窓もなしで、その作品のセーブを退避して終わる。動いている Ludifolio があっても待たない
    let t = temp_dir("backupsaves");
    let (data, work) = (t.join("data"), t.join("ゲーム").join("架空の遊び場 v1.0"));
    std::fs::create_dir_all(work.join("save")).unwrap();
    std::fs::write(work.join("Game.exe"), "x").unwrap();
    std::fs::write(work.join("save").join("1.sav"), "x").unwrap();
    let mut srv = Server::start(&data, 18825, 30, &[]);
    let items = json!({ "Items": [{ "Path": s(&work), "Name": "架空の遊び場 v1.0" }] });
    std::fs::write(data.join("library.json"), items.to_string()).unwrap();
    let mut p = spawn(&args(&["-DataDir", &s(&data), "-BackupSaves", &s(&work)]));
    assert!(wait_exit(&mut p, 30));
    assert_eq!(p.wait().unwrap().code(), Some(0));
    assert_eq!(std::fs::read_dir(data.join("save-backups")).unwrap().count(), 1);
    assert_eq!(srv.api("GET", "/api/ping", None)["ok"], true);
    kill(&mut srv.process);
}

#[test]
fn busy_port_writes_log_and_exits_1() {
    // Describe: サーバー：起動できないとき
    // It: port がふさがっていれば、ログに理由を書いて 1 で終わる
    let data = temp_dir("busyport");
    let l = std::net::TcpListener::bind(("127.0.0.1", 18828)).unwrap();
    let mut p = spawn(&args(&["-DataDir", &s(&data), "-Port", "18828", "-NoBrowser"]));
    let ended = wait_exit(&mut p, 30);
    drop(l);
    assert!(ended);
    assert_eq!(p.wait().unwrap().code(), Some(1));
    let log = std::fs::read_to_string(data.join("error.log")).unwrap();
    assert!(log.contains("port"), "{log}");
}
