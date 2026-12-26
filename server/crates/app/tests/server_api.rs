// 土台（server::run の守り・合図）と、設定・更新・照らし合わせの振る舞い（前は tests/owned-web-server.Tests.ps1 の、exe を動かさなくてよい Describe）。
// 画面と同じ型のある操作（settings::…・updates::…・check::…）で呼ぶ。AS の結果は拡張機能と同じく HTTP で送る。
// 起動・終了・起動し直し・本物の HTTP の頭を見るものは、exe を動かす crates/bin/tests/server.rs にある。
// Pester の Describe 1 つを #[test] 1 つにし、It は順に「// It: …」の区切りで書く（前の It の結果を次が使う）。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::check::{self, CheckRowView, CheckView};
use ludifolio_app::import::{self, ImportChoice, NewVersion};
use ludifolio_app::jobs::JobState;
use ludifolio_app::library;
use ludifolio_app::server::{self, ApiError};
use ludifolio_app::settings::{self, SettingsPatch};
use ludifolio_app::tools;
use ludifolio_app::updates;
use serde_json::{Value, json};

#[test]
fn guards_like_dispatch() {
    let t = temp_dir("typed-guards");
    let srv = Srv::start(&t.join("data"), |_| {});
    let app = &srv.app;

    // It: 答えをそのまま返す
    assert_eq!(server::run(app, "読む", false, |_| Ok(42)), Ok(42));

    // It: 利用者向けの文言は、そのまま返す
    let r: Result<(), String> = server::run(app, "読む", false, |_| Err(ApiError::User("だめです".into())));
    assert_eq!(r, Err("だめです".into()));

    // It: バグは記録に書き、記録の場所を添えて返す
    let r: Result<(), String> = server::run(app, "壊れた操作", false, |_| Err(ApiError::Bug("中身".into())));
    assert_eq!(r, Err("中身（くわしくは error.log に書きました）".into()));
    assert!(srv.read_data("error.log").contains("壊れた操作\n中身"));

    // It: panic もバグとして返す（画面のスレッドまで落ちない）
    let r: Result<(), String> = server::run(app, "落ちる操作", false, |_| panic!("おかしい"));
    assert!(r.unwrap_err().starts_with("panic: おかしい"));

    // It: 終わる途中は、変える操作を断り、読むだけの操作は受ける
    app.life().running = false;
    assert_eq!(
        server::run(app, "書く", true, |_| Ok(())),
        Err("Ludifolio を終了しています。起動し直してください。".into())
    );
    assert_eq!(server::run(app, "読む", false, |_| Ok(1)), Ok(1));
}

#[test]
fn ping_and_jobs() {
    let t = temp_dir("typed-ping");
    let srv = Srv::start(&t.join("data"), |_| {});
    let app = &srv.app;

    // It: ない処理は None・false
    assert_eq!(srv.read(|app| server::job_status(app, "zzz")), None);
    assert!(!srv.read(|app| server::job_cancel(app, "zzz")));

    // It: 生きている間は答え、終わる途中は None
    assert!(server::ping(app).is_some());
    app.life().running = false;
    assert_eq!(server::ping(app), None);
}

#[test]
fn settings_cleaned_and_refused() {
    let t = temp_dir("typed-settings");
    let games = t.join("games");
    mkdirs(&[&games]);
    let srv = Srv::start(&t.join("data"), |_| {});

    // It: 空と、大文字小文字だけ違うものは外し、判定の厳しさは 2 けたにして保存する
    let p = SettingsPatch {
        game_dirs: Some(vec![s(&games), s(&games).to_uppercase(), " ".into()]),
        depth: Some(3),
        threshold: Some(0.555),
        ..Default::default()
    };
    let got = srv.write(|app| settings::update(app, &p));
    assert_eq!(got.game_dirs, [s(&games)]);
    assert_eq!((got.depth, got.threshold), (3, 0.56));

    // It: 範囲の外・数でないもの・相対パスは、理由を返して断る（保存しない）
    let bad = |p: SettingsPatch| srv.refused(|app| settings::update(app, &p));
    assert!(
        bad(SettingsPatch {
            depth: Some(7),
            ..Default::default()
        })
        .starts_with("見る深さは")
    );
    assert_eq!(
        bad(SettingsPatch {
            threshold: Some(f64::NAN),
            ..Default::default()
        }),
        "判定の厳しさは 0.3〜0.95 で入れてください"
    );
    assert!(
        bad(SettingsPatch {
            sources: Some(vec!["相対\\Bookmarks".into()]),
            ..Default::default()
        })
        .contains("絶対パス")
    );
    assert_eq!(srv.read(settings::current), got);
}

#[test]
fn broken_settings_do_not_stop() {
    // Describe: 設定ファイルが壊れていても止まらない（前は exe を動かして確かめた）
    // It: 写しを残して初回の形で答え、合図が写しを知らせる。画面から保存し直せる
    let data = temp_dir("broken-settings");
    write(&data.join("settings.json"), "{ 壊れた");
    let srv = Srv::start(&data, |_| {});
    // 写しの名前の時刻はミリ秒まで。起動と同じミリ秒の写しは「起動してから」に数えないので、少しあける
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(srv.read(settings::current).depth, 2);
    let p = json!(server::ping(&srv.app).unwrap());
    assert_eq!(p["broken"].as_array().unwrap().len(), 1, "{p}");
    assert_eq!(p["broken"][0]["file"], "settings.json");
    let copy = regex::Regex::new(r"^settings\.broken-\d{8}-\d{6}-\d{3}\.json$").unwrap();
    assert!(copy.is_match(p["broken"][0]["copy"].as_str().unwrap()), "{p}");
    let patch = SettingsPatch {
        depth: Some(3),
        ..Default::default()
    };
    assert_eq!(srv.write(|app| settings::update(app, &patch)).depth, 3);
    let o: Value = serde_json::from_str(srv.read_data("settings.json").trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(o["Depth"], 3);
}

/// AS の結果の本文（AS Patch Finder が送る形）
fn as_body(ver: &str, done: bool) -> Value {
    json!({ "head": head(), "rows": [row("RJ01000001", ver, "v1.02", "新しい版あり")], "done": done })
}

#[test]
fn updates_across_restart() {
    // Describe: 更新（終了するときに書く・起動し直したあとも見る。前は exe を動かして確かめた）
    let t = temp_dir("updates");
    let data = t.join("updates");
    let games = t.join("ゲーム");
    std::fs::create_dir_all(games.join("架空の冒険2 v1.02 [RJ01000001]")).unwrap();
    let missing = t.join("つながっていないドライブ");
    new_updates_data(&data, &[&games, &missing]);
    let srv = Srv::start_watching(&data, |_| {});
    let updates = |srv: &Srv| srv.read(updates::view);

    // It: 結果がまだないときは hasResults が false で行なし
    let u = updates(&srv);
    assert!(!u.has_results);
    assert!(u.rows.is_empty());

    // It: check で持っている作品を集め、apf-return つきの URL を返す
    let h = srv.job(updates::start_check);
    let url = regex::Regex::new(&format!(
        r"^https://www\.anime-sharing\.com/search/#apf-owned=RJ01000001~v?1\.02&apf-return={}\.{}(&gpt-ext=\d+(\.\d+)*)?$",
        srv.app.port, srv.app.token
    ))
    .unwrap();
    assert!(url.is_match(&h.url), "{h:?}");
    assert_eq!(h.owned_count, 1);

    // It: 見つからないゲームフォルダがあっても続け、missingDirs に出す
    let u = updates(&srv);
    assert!(u.missing_dirs.contains(&s(&missing)), "{u:?}");
    assert_eq!(u.owned_count, 1);

    // It: AS の結果を受けると更新の行ができる（Origin が AS でも合言葉があれば受ける）
    let o = Opt {
        origin: Some("https://www.anime-sharing.com"),
        ..Opt::default()
    };
    assert_eq!(
        srv.send_with("POST", "/api/as-results", Some(&as_body("v1.10", true)), o).status,
        200
    );
    let u = updates(&srv);
    assert!(u.has_results);
    assert_eq!(u.rows.len(), 1);
    assert_eq!((u.rows[0].suggested.as_str(), u.rows[0].code.as_str()), ("v1.10", "RJ01000001"));

    // It: AS の結果の形が違えば 400
    let r = srv.send("POST", "/api/as-results", Some(&json!({ "head": ["作品コード"], "rows": [] })));
    assert_eq!(r.status, 400);

    // It: 版を直す前に、新しい名前が見られる。読めない版の形は理由を返して断る
    let p = srv.write(|app| updates::preview_rename(app, "RJ01000001", "1.10"));
    assert_eq!(p.old_name, "架空の冒険2 v1.02 [RJ01000001]");
    assert_eq!(p.new_name, "架空の冒険2 v1.10 [RJ01000001]");
    let e = srv.refused(|app| updates::preview_rename(app, "RJ01000001", "最新"));
    assert!(e.contains("数字と"), "{e}");

    // It: 版を直すと名前が変わり、行は直したになり、戻すと元に戻る
    let r = srv.write(|app| updates::rename_version(app, "RJ01000001", "v1.10"));
    assert!(games.join("架空の冒険2 v1.10 [RJ01000001]").exists());
    assert!(r.row.as_ref().unwrap().fixed);
    assert_eq!(srv.write(|app| updates::undo_rename(app, &r.log)).done, 1);
    assert!(games.join("架空の冒険2 v1.02 [RJ01000001]").exists());
    assert!(!updates(&srv).rows[0].fixed);

    // It: 同じ名前がもうあれば変えずに理由を返す
    let dup = games.join("架空の冒険2 v1.10 [RJ01000001]");
    std::fs::create_dir(&dup).unwrap();
    assert_eq!(
        srv.refused(|app| updates::rename_version(app, "RJ01000001", "v1.10")),
        "同じ名前のものがもうあります"
    );
    assert!(games.join("架空の冒険2 v1.02 [RJ01000001]").exists());
    std::fs::remove_dir(&dup).unwrap();

    // It: 記録の置き場の外の記録では戻さない
    let outside = t.join("記録の置き場の外.txt");
    write(&outside, "x");
    srv.refused(|app| updates::undo_rename(app, &s(&outside)));

    // It: TSV の中身を読み込める
    let text = format!(
        "{}\r\n{}",
        tsv_line(&head()),
        tsv_line(&row("RJ01000001", "v2.0", "v1.02", "新しい版あり"))
    );
    assert_eq!(srv.write(|app| updates::import_tsv(app, &text)), 1);
    assert_eq!(updates(&srv).rows[0].latest, "v2.0");

    // It: ゲームフォルダの外は開かない
    let out_dir = t.join("ゲームフォルダの外");
    std::fs::create_dir_all(&out_dir).unwrap();
    srv.refused(|app| updates::open_folder(app, &s(&out_dir)));

    // It: AS の途中の結果はまとめて書く。画面には新しい結果が見え、終了するときに書く
    let state = data.join("as-results.json");
    let state_text = || std::fs::read_to_string(&state).unwrap();
    // TSV の読み込み（調べ終えたもの）はすぐ書かれている
    assert!(state_text().contains("v2.0"));
    for v in ["v3.0", "v3.1"] {
        srv.api("POST", "/api/as-results", Some(&as_body(v, false)));
    }
    assert_eq!(updates(&srv).rows[0].latest, "v3.1");
    assert!(!state_text().contains("v3.1"));
    // 窓を閉じたのと同じ
    srv.app.life().running = false;
    assert!(srv.wait_exit(15));
    assert!(state_text().contains("v3.1"));

    // It: 起動し直したあとに届いた結果でも、残した持っている作品で行を作る
    let srv2 = Srv::start(&data, |_| {});
    srv2.api("POST", "/api/as-results", Some(&as_body("v1.20", true)));
    let u = updates(&srv2);
    assert_eq!(u.rows.len(), 1);
    assert_eq!(u.rows[0].suggested, "v1.20");
    // ちがう合言葉では受けない
    let other = "f".repeat(64);
    let o = Opt {
        token: Some(&other),
        ..Opt::default()
    };
    let r = srv2.send_with("POST", "/api/as-results", Some(&json!({ "head": head(), "rows": [] })), o);
    assert_eq!(r.status, 403);
}

#[test]
fn check_progress_and_undo_log() {
    // Describe: レビューで見つかったこと（前は exe を動かして確かめた）
    let t = temp_dir("review");
    let data = t.join("review");
    let games = t.join("ゲーム2");
    std::fs::create_dir_all(games.join("架空の冒険2 v1.02 [RJ01000001]")).unwrap();
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |_| {});
    let updates = || srv.read(updates::view);

    // It: check を始めると調べている途中になり、AS から done が届くと調べ終わりになる
    srv.job(updates::start_check);
    let u = updates();
    assert!(u.checking && !u.done);
    srv.api("POST", "/api/as-results", Some(&as_body("v1.10", false)));
    assert!(updates().checking);
    srv.api("POST", "/api/as-results", Some(&as_body("v1.10", true)));
    let u = updates();
    assert!(!u.checking && u.done);
    assert!(!u.done_at.unwrap_or_default().is_empty());

    // It: 版を直したあと、画面を開き直しても「戻す」のための記録が行に残り、戻すと消える
    let r = srv.write(|app| updates::rename_version(app, "RJ01000001", "v1.10"));
    assert_eq!(updates().rows[0].undo_log, r.log);
    srv.write(|app| updates::undo_rename(app, &r.log));
    assert_eq!(updates().rows[0].undo_log, "");
}

/// 値の並び（JSON の配列）を TSV の 1 行にする
fn tsv_line(v: &Value) -> String {
    let cells: Vec<&str> = v.as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
    cells.join("\t")
}

/// フォルダ名に版がない作品は、作品の中から読んだ版で比べる
#[test]
fn updates_compare_with_the_version_inside() {
    let t = temp_dir("updates-inside");
    let data = t.join("data");
    let games = t.join("ゲーム-updates-inside");
    let named = games.join("架空の冒険 v1.02 [RJ01000090]");
    let read = games.join("架空の庭 [RJ01000091]");
    let unknown = games.join("架空の空 [RJ01000092]");
    for d in [&named, &read, &unknown] {
        write(&d.join("Game.exe"), "x");
    }
    write(&named.join("readme.txt"), "ver1.00");
    write(&read.join("readme.txt"), "架空の庭 Ver1.04");
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |_| {});

    // It: 中から読んだ版も AS Patch Finder に渡す（フォルダ名の版があれば、そちら）
    let h = srv.job(updates::start_check);
    assert_eq!((h.owned_count, h.with_version, h.version_inside), (3, 2, 1));
    for w in ["RJ01000090~1.02", "RJ01000091~1.04"] {
        assert!(h.url.contains(w), "{w} {}", h.url);
    }
    assert!(!h.url.contains("RJ01000092~"), "{}", h.url);

    // It: 新しい版があれば、どこから読んだ版かも出す
    srv.api(
        "POST",
        "/api/as-results",
        Some(&json!({ "head": head(), "rows": [row("RJ01000091", "v1.10", "1.04", "新しい版あり")], "done": true })),
    );
    let r = srv.read(updates::view).rows.remove(0);
    assert_eq!(
        (r.folder_ver.as_str(), r.inside_ver.as_str(), r.version_from.as_str(), r.fixed),
        ("", "1.04", "説明書", false)
    );
}

/// 版の番号で比べられない作品は、手元のファイルの日付と AS の日付版で比べる
#[test]
fn updates_compare_by_file_dates() {
    use ludifolio_core::testutil::write_dated;
    let t = temp_dir("updates-dates");
    let data = t.join("data");
    let games = t.join("ゲーム-updates-dates");
    let old = games.join("架空の庭 [RJ01000091]");
    write_dated(&old.join("Game.exe"), "x", "2023-10-01");
    write_dated(&games.join("架空の空 [RJ01000092]").join("Game.exe"), "x", "2023-11-11");
    // 日付が残っていないもの
    write(&games.join("架空の海 [RJ01000093]").join("Game.exe"), "x");
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |_| {});
    srv.job(updates::start_check);
    let as_rows: Vec<Value> = ["RJ01000091", "RJ01000092", "RJ01000093"]
        .iter()
        .map(|c| row(c, "2023-11-13", "", ""))
        .collect();
    let send = |rows: &[Value]| {
        srv.api(
            "POST",
            "/api/as-results",
            Some(&json!({ "head": head(), "rows": rows, "done": true })),
        )
    };
    send(&as_rows);
    // 番号・直した・日付（何日あと・同じ版らしい・同じ版だと確かめた）
    type Line = (String, bool, Option<(i64, bool, bool)>);
    let rows = || -> Vec<Line> {
        let v = srv.read(updates::view).rows;
        v.into_iter()
            .map(|r| (r.code, r.fixed, r.by_date.map(|d| (d.days, d.near, d.same))))
            .collect()
    };
    let near = ("RJ01000092".to_string(), false, Some((2, true, false)));

    // It: 差が大きいものは新しい版かも、小さいものは同じ版らしい。日付がわからないものは出さない
    let maybe = |same| ("RJ01000091".to_string(), false, Some((43, false, same)));
    assert_eq!(rows(), [maybe(false), near.clone()]);

    // It: AS に版が書いていないものは、拡張機能が送る DLsite の更新日と比べる
    let mut head2 = head();
    for h in ["投稿日", "DLsite の更新日", "DLsite の版"] {
        head2.as_array_mut().unwrap().push(json!(h));
    }
    let mut dl = row("RJ01000091", "", "", "");
    for c in ["2024-02-10", "2024-02-03", "1.05"] {
        dl.as_array_mut().unwrap().push(json!(c));
    }
    srv.api(
        "POST",
        "/api/as-results",
        Some(&json!({ "head": head2, "rows": [dl], "done": true })),
    );
    let r = srv.read(updates::view).rows.remove(0);
    let d = r.by_date.unwrap();
    assert_eq!(
        (r.suggested.as_str(), d.days, d.dlsite, d.posted_after()),
        ("v1.05", 125, true, true)
    );
    assert_eq!((d.dlsite_ver.as_str(), d.posted.as_str()), ("1.05", "2024-02-10"));
    send(&as_rows);

    // It: 同じ版だと確かめると後ろへ移り、起動し直しても残る。取り消せる
    srv.write(|app| updates::mark_same(app, "RJ01000091", true));
    assert_eq!(rows(), [near.clone(), maybe(true)]);
    assert!(srv.read_data("as-results.json").contains(r#""Same":{"RJ01000091":"2023-11-13"}"#));
    srv.write(|app| updates::mark_same(app, "RJ01000091", false));
    assert_eq!(rows(), [maybe(false), near.clone()]);
    // 一覧にない作品（日付で比べていない作品）には付けられない
    srv.refused(|app| updates::mark_same(app, "RJ01000093", true));

    // It: 新しい版を取り込むと、名前が AS の日付版になり「直した」になる
    let source = t.join("dl").join("架空の庭");
    write_dated(&source.join("Game.exe"), "new", "2023-11-12");
    let nv = NewVersion {
        code: "RJ01000091".into(),
        source: s(&source),
        version: "v2023-11-13".into(),
        ..Default::default()
    };
    let r = srv.job(|app| import::start_new_version(app, &nv, ImportChoice::default()));
    assert_eq!(rows(), [near.clone(), ("RJ01000091".to_string(), true, None)]);
    // 別の版の名前にしたときは、新しいほうのファイルの日付で比べ直す（同じ版らしい）
    let e = srv.write(|app| updates::rename_version(app, "RJ01000091", "v1.10"));
    assert!(std::path::Path::new(&r.new_path).with_file_name(&e.new_name).exists());
    assert_eq!(rows()[0], ("RJ01000091".to_string(), false, Some((1, true, false))));
}

#[test]
fn updates_typed() {
    let t = temp_dir("typed-updates");
    let data = t.join("data");
    let games = t.join("ゲーム-typed-updates");
    let old = games.join("架空の冒険4 v1.02 [RJ01000090]");
    write(&old.join("Game.exe"), "x");
    let source = t.join("dl").join("架空の冒険4 新しい版");
    write(&source.join("Game.exe"), "new");
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |_| {});

    // It: 持っている作品を集める処理を始め、終わると AS に渡す URL ができる
    let h = srv.job(updates::start_check);
    assert_eq!((h.owned_count, h.with_version), (1, 1));
    assert!(h.url.contains("apf-owned=RJ01000090"), "{}", h.url);

    // It: TSV を読み込むと、作品の数を返し、一覧に出る
    let tsv = format!(
        "{}\n{}\n",
        tsv_line(&head()),
        tsv_line(&row("RJ01000090", "v1.10", "v1.02", "新しい版あり"))
    );
    assert_eq!(srv.write(|app| updates::import_tsv(app, &tsv)), 1);
    let v = srv.read(updates::view);
    assert_eq!((v.owned_count, v.rows.len(), v.has_results), (1, 1, true));
    assert_eq!(v.rows[0].suggested, "v1.10");

    // It: 版の下見。読めない版は断る
    let p = srv.write(|app| updates::preview_rename(app, "RJ01000090", "v1.10"));
    assert_eq!(p.new_name, "架空の冒険4 v1.10 [RJ01000090]");
    srv.refused(|app| updates::preview_rename(app, "RJ01000090", ""));

    // It: 新しい版の取り込みの下見
    let nv = NewVersion {
        code: "RJ01000090".into(),
        source: s(&source),
        version: "v1.10".into(),
        ..Default::default()
    };
    let p = srv.write(|app| import::preview_new_version(app, &nv));
    assert!(!p.source_is_archive && p.old_saves.is_none());

    // It: 版を直すと、直した行と戻す記録を返し、戻すと 1 つ戻る
    let r = srv.write(|app| updates::rename_version(app, "RJ01000090", "v1.10"));
    assert_eq!(r.new_name, "架空の冒険4 v1.10 [RJ01000090]");
    assert!(r.row.as_ref().is_some_and(|row| row.fixed && row.undo_log == r.log));
    let u = srv.write(|app| updates::undo_rename(app, &r.log));
    assert_eq!((u.done, u.skipped.len()), (1, 0));
    assert!(old.exists());
    assert_eq!(srv.refused(|app| updates::undo_rename(app, "ない記録")), "その記録は戻せません。");

    // It: 新しい版を取り込む処理を始め、結果を型で読める（古い版は残す）
    let r = srv.job(|app| import::start_new_version(app, &nv, ImportChoice::default()));
    assert_eq!((r.old_mode.as_str(), r.old_removed), ("keep", false));
    assert!(std::path::Path::new(&r.new_path).exists() && old.exists(), "{r:?}");

    // It: ゲームフォルダの外は開かない。退避先の外も開かない
    let outside = s(&t.join("外"));
    srv.refused(|app| updates::open_folder(app, &outside));
    assert_eq!(
        srv.refused(|app| tools::open_save_backups(app, &s(&t))),
        "セーブの退避先の中だけ開けます。"
    );
}

/// 照らし合わせの結果の、ある作品の行（Get-Row）
fn check_row<'a>(c: &'a CheckView, code: &str) -> &'a CheckRowView {
    c.rows.iter().find(|r| r.code == code).unwrap()
}

/// AS の結果を送る（拡張機能と同じく HTTP の /api/as-results で）
fn send_as_results(srv: &Srv, code: &str) {
    srv.api(
        "POST",
        "/api/as-results",
        Some(&json!({ "head": head(), "rows": [row(code, "v1.10", "v1.02", "新しい版あり")], "done": true })),
    );
}

fn dirs(list: &[&str]) -> Option<Vec<String>> {
    Some(list.iter().map(|x| x.to_string()).collect())
}

#[test]
fn settings_api() {
    // Describe: 設定
    let data = temp_dir("settings");
    // 前の画面が書いた設定（知らない項目も入っている）
    write(
        &data.join("settings.json"),
        r#"{"Sources":["C:\\架空\\Bookmarks"],"GameDirs":[],"Depth":3,"Threshold":0.6,"BookmarkFolder":"お気に入りバー / DL","ExtensionReady":true,"Extra":1}"#,
    );
    let srv = Srv::start(&data, |_| {});
    let current = || srv.read(settings::current);
    let put = |p: SettingsPatch| srv.write(|app| settings::update(app, &p));
    let refused = |p: SettingsPatch| srv.refused(|app| settings::update(app, &p));

    // It: 今の設定を読める
    let st = current();
    assert_eq!(st.sources, ["C:\\架空\\Bookmarks"]);
    assert_eq!(st.depth, 3);
    assert_eq!(st.bookmark_folder, "お気に入りバー / DL");
    assert!(st.extension_ready);

    // It: 設定を保存して読み戻せる（日本語のパス）
    let r = put(SettingsPatch {
        game_dirs: dirs(&["C:\\架空\\ゲーム", "D:\\架空\\未プレイ"]),
        ..Default::default()
    });
    assert_eq!(r.game_dirs.len(), 2);
    assert_eq!(current().game_dirs[0], "C:\\架空\\ゲーム");

    // It: 知らない項目と ExtensionReady はファイルに残る
    let o: Value = serde_json::from_str(srv.read_data("settings.json").trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(o["Extra"], 1);
    assert_eq!(o["ExtensionReady"], true);
    assert_eq!(o["Depth"], 3);

    // It: 範囲外の判定の厳しさ・見る深さは断る
    refused(SettingsPatch {
        threshold: Some(2.0),
        ..Default::default()
    });
    refused(SettingsPatch {
        depth: Some(0),
        ..Default::default()
    });
    assert_eq!(current().threshold, 0.6);

    // It: Playnite に出す作品情報は、選んだときだけ取る
    assert!(!current().playnite_info);
    let on = SettingsPatch {
        playnite_info: Some(true),
        ..Default::default()
    };
    assert!(put(on).playnite_info && current().playnite_info);

    // It: 空の行と重複は外す
    let r = put(SettingsPatch {
        game_dirs: dirs(&["C:\\架空\\ゲーム", "", "C:\\架空\\ゲーム"]),
        ..Default::default()
    });
    assert_eq!(r.game_dirs.len(), 1);

    // It: フォルダ・ファイルは絶対パスだけ（相対パスは、読む場所が起動したフォルダでずれるので断る）
    refused(SettingsPatch {
        game_dirs: dirs(&["架空\\ゲーム"]),
        ..Default::default()
    });
    refused(SettingsPatch {
        sources: dirs(&[".\\Bookmarks"]),
        ..Default::default()
    });
    assert_eq!(current().game_dirs[0], "C:\\架空\\ゲーム");

    // It: ブックマークのフォルダの一覧
    let bm = data.join("Bookmarks");
    write(
        &bm,
        r#"{"roots":{"bookmark_bar":{"name":"ブックマーク バー","type":"folder","children":[{"name":"架空の棚","type":"folder","children":[]}]}}}"#,
    );
    let r = srv.read(|_| settings::bookmark_folders(&s(&bm)));
    assert!(r.iter().any(|x| x == "ブックマーク バー / 架空の棚"), "{r:?}");

    // It: ないブックマークのファイルは断る
    srv.refused(|_| settings::bookmark_folders("C:\\架空\\ない"));
}

#[test]
fn updates_rename_fixes_library_catalog() {
    // Describe: 更新：ライブラリの目録も直す
    let t = temp_dir("updates-lib");
    let data = t.join("updates-lib");
    let games = t.join("ゲーム-updates-lib");
    // ライブラリは exe のあるものを作品にする
    write(&games.join("架空の冒険2 v1.02 [RJ01000001]").join("Game.exe"), "x");
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |_| {});

    // It: 版を直すと、ライブラリの目録の名前と版も変わり、戻すと戻る
    srv.job(updates::start_check);
    send_as_results(&srv, "RJ01000001");
    srv.job(library::start_collect);
    let r = srv.write(|app| updates::rename_version(app, "RJ01000001", "v1.10"));
    let lib = srv.read(library::view).items;
    let u = srv.write(|app| updates::undo_rename(app, &r.log));
    assert_eq!(lib.len(), 1);
    assert_eq!(lib[0].name, "架空の冒険2 v1.10 [RJ01000001]");
    assert_eq!(lib[0].version, "1.10");
    assert_eq!(u.done, 1);
    assert_eq!(srv.read(library::view).items[0].name, "架空の冒険2 v1.02 [RJ01000001]");
}

#[test]
fn updates_check_fails_when_no_game_dir() {
    // Describe: 更新：ゲームフォルダが全部見つからない
    let t = temp_dir("nodrive");
    let data = t.join("nodrive");
    new_updates_data(&data, &[&t.join("ない1"), &t.join("ない2")]);
    let srv = Srv::start(&data, |_| {});

    // It: check は failed で理由
    let (_, j) = srv.job_view(updates::start_check);
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    assert!(!j.error.is_empty());
}

#[test]
fn check_api() {
    // Describe: 照らし合わせ
    let t = temp_dir("check");
    let data = t.join("check");
    let games = t.join("ゲーム3");
    mkdirs(&[
        &games.join("架空の冒険2 v1.02 [RJ01000001]"),
        &games.join("架空の旅路"),
        &games.join("夜明けの物語"),
    ]);
    let bm = t.join("export").join("Bookmarks");
    new_test_bookmarks(&bm, false);
    new_check_data(&data, &bm, &[&games], false);
    let srv = Srv::start(&data, |_| {});
    let view = || srv.read(check::view);
    let run = |reuse: bool| srv.job(|app| check::start_run(app, reuse));
    let links = || srv.read_data("links.json");

    // It: まだ照らし合わせていなければ ran が false
    assert!(!view().ran);

    // It: 照らし合わせると、持っている・たぶん・持っていないに分かれる
    assert_eq!(run(false).wish_count, 4);
    let c = view();
    assert!(c.ran);
    assert_eq!(check_row(&c, "RJ01000001").status, "owned");
    assert_eq!(check_row(&c, "RJ01000006").status, "owned");
    assert_eq!(check_row(&c, "RJ01000007").status, "maybe");
    assert_eq!(check_row(&c, "RJ01000009").status, "notowned");
    assert!(check_row(&c, "RJ01000001").default_delete);
    assert!(!check_row(&c, "RJ01000007").default_delete);
    assert_eq!(check_row(&c, "RJ01000007").match_path, s(&games.join("夜明けの物語")));
    assert!(c.can_delete);

    // It: 処理が終わった直後に聞いても、後始末の済んだ結果だけが done で返る（間を空けずに何度も聞く）
    // 処理は別のスレッドで動くので、「終わったか」を見たあとに終わると、後始末の前の結果が done で返ることがあった
    for _ in 0..8 {
        let id = srv.write(|app| check::start_run(app, true));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let status = || srv.read(|app| ludifolio_app::server::job_status(app, &id)).unwrap();
        let mut j = status();
        while j.state == JobState::Running && std::time::Instant::now() < until {
            j = status();
        }
        assert_eq!(j.state, JobState::Done, "{j:?}");
        // 後始末の結果には candCount がある（後始末の前の結果は Cands・Results）
        assert!(j.result.get("candCount").is_some(), "{j:?}");
        assert!(id.result(&j).is_ok(), "{j:?}");
        assert!(view().ran);
    }

    // It: 前回の候補でも同じ結果
    run(true);
    assert_eq!(check_row(&view(), "RJ01000007").status, "maybe");

    // It: 「この候補で合っている」と覚えると、持っている（確かめた）になる
    let c = srv.write(|app| check::link(app, "RJ01000007", true));
    assert_eq!(check_row(&c, "RJ01000007").status, "owned");
    assert!(check_row(&c, "RJ01000007").confirmed);
    let l: Value = serde_json::from_str(links().trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(l["same"]["RJ01000007"], s(&games.join("夜明けの物語")));
    // その作品の行だけ比べ直した結果は、全部を比べ直したのと同じ（行の順も同じ）
    run(true);
    assert_eq!(c.rows, view().rows);

    // It: 「別の作品」と覚えると、その候補を使わない
    let c = srv.write(|app| check::link(app, "RJ01000007", false));
    assert_eq!(check_row(&c, "RJ01000007").status, "notowned");

    // It: 覚えたときはその作品の行だけ比べ直すが、全部を比べ直したのと同じ結果になる（行の順も同じ）
    let part = view();
    run(true);
    assert_eq!(part.rows, view().rows);

    // It: 照らし合わせたあとに足した作品も、ライブラリの「集め直す」で入る（照らし合わせの候補を使い回さない）
    let before = srv.job(ludifolio_app::library::start_collect).count;
    write(&games.join("[RJ01000090] あとから足した話").join("Game.exe"), "x");
    assert_eq!(srv.job(ludifolio_app::library::start_collect).count, before + 1);

    // It: 気になるリストに作品がなければ、理由つきで失敗
    let folder = |f: &str| {
        let p = SettingsPatch {
            bookmark_folder: Some(f.to_string()),
            ..Default::default()
        };
        srv.write(|app| settings::update(app, &p));
    };
    folder("その他のブックマーク");
    let (_, j) = srv.job_view(|app| check::start_run(app, false));
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    assert!(j.error.contains("その他のブックマーク"), "{j:?}");
    folder("ブックマーク バー / 架空の棚");
}

#[test]
fn wish_results_are_kept_apart() {
    // Describe: 気になる作品の AS の結果は、直接届き、更新の結果と混ざらない
    let t = temp_dir("wish-direct");
    let data = t.join("wish-direct");
    let games = t.join("ゲーム-wish");
    std::fs::create_dir_all(games.join("架空の冒険2 v1.02 [RJ01000001]")).unwrap();
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |_| {});
    let send = |list: Value, rows: Vec<Value>, done: bool| {
        srv.send(
            "POST",
            "/api/as-results",
            Some(&json!({ "list": list, "head": head(), "rows": rows, "done": done })),
        )
    };
    let hit = |code: &str, ver: &str| json!(row(code, ver, "v1.02", "新しい版あり"));
    let none = |code: &str| json!([code, "未検索"]);
    let version = |code: &str| {
        srv.read(|app| Ok(updates::as_info_for_check(app)?))
            .get(code)
            .map(|i| i.version.clone())
    };
    let arrival = || updates::wish_arrival(&srv.app);

    // It: 開く URL に、この Ludifolio の送り先が付く
    let url = updates::wish_search_url(&srv.app, &["RJ01000008", "RJ01000009"]);
    let want = format!(
        "https://www.anime-sharing.com/search/#apf-auto=RJ01000008,RJ01000009&apf-return={}.{}",
        srv.app.port, srv.app.token
    );
    assert!(url.starts_with(&want), "{url}");

    // It: 持っている作品を調べている途中に気になる作品の結果が届いても、更新の画面は変わらない
    srv.job(updates::start_check);
    assert_eq!(send(json!("owned"), vec![hit("RJ01000001", "v1.10")], false).status, 200);
    let before = srv.read(updates::view);
    assert!(before.checking);
    assert_eq!(arrival().seq, 0);
    assert_eq!(
        send(json!("wish"), vec![hit("RJ01000009", "v2.0"), none("RJ01000001")], false).status,
        200
    );
    assert_eq!(srv.read(updates::view), before);
    assert_eq!((arrival().seq, arrival().done, arrival().found), (1, false, 1));
    // 両方とも読める。気になるほうでまだ検索していない作品は、更新の結果を残す
    assert_eq!(version("RJ01000009").as_deref(), Some("v2.0"));
    assert_eq!(version("RJ01000001").as_deref(), Some("v1.10"));

    // It: 気になる作品を調べ終えても、更新は調べている途中のまま。すぐ書かれる
    assert_eq!(send(json!("wish"), vec![hit("RJ01000009", "v2.1")], true).status, 200);
    let u = srv.read(updates::view);
    assert!(u.checking && !u.done);
    assert_eq!(u.rows[0].latest, "v1.10");
    assert!(arrival().done);
    assert!(std::fs::read_to_string(data.join("as-results.json")).unwrap().contains("v2.1"));

    // It: 更新の結果が届いても、気になる作品の結果は残る。list がないもの（前の拡張機能）は更新の結果にする
    srv.api("POST", "/api/as-results", Some(&as_body("v1.20", true)));
    assert!(srv.read(updates::view).done);
    assert_eq!(version("RJ01000009").as_deref(), Some("v2.1"));
    assert_eq!(arrival().seq, 2);

    // It: 知らないリストの結果は受けない
    assert_eq!(send(json!("ほか"), vec![hit("RJ01000009", "v9")], true).status, 400);
    assert_eq!(version("RJ01000009").as_deref(), Some("v2.1"));
}

#[test]
fn check_follows_updates_screen() {
    // Describe: 照らし合わせ：更新の画面と合わせる
    let t = temp_dir("check-upd");
    let data = t.join("check-upd");
    let games = t.join("ゲーム3u");
    mkdirs(&[
        &games.join("架空の冒険2 v1.02 [RJ01000001]"),
        &games.join("架空の旅路"),
        &games.join("夜明けの物語"),
    ]);
    let bm = t.join("export-upd").join("Bookmarks");
    new_test_bookmarks(&bm, false);
    new_check_data(&data, &bm, &[&games], false);
    let srv = Srv::start(&data, |_| {});
    srv.job(|app| check::start_run(app, false));

    // It: 更新の画面で版を直したら、前回の候補を捨てて新しい名前で照らし合わせる
    srv.job(updates::start_check);
    send_as_results(&srv, "RJ01000001");
    srv.write(|app| updates::rename_version(app, "RJ01000001", "v1.10"));
    srv.job(|app| check::start_run(app, true));
    let c = srv.read(check::view);
    assert_eq!(
        check_row(&c, "RJ01000001").match_path,
        s(&games.join("架空の冒険2 v1.10 [RJ01000001]"))
    );

    // It: AS の結果があれば、その作品の欄に出る
    assert_eq!(check_row(&c, "RJ01000001").as_cell.as_ref().unwrap().version, "v1.10");
}

/// ほかのソフトが設定のファイルを開いていて読めないときは、変えずに断る（前は、空の設定で上書きしていた）
#[cfg(windows)]
#[test]
fn held_settings_are_not_overwritten() {
    use ludifolio_app::settings::{self, SettingsPatch};
    use std::os::windows::fs::OpenOptionsExt;
    let t = temp_dir("held-settings");
    let data = t.join("data");
    let games = t.join("ゲーム");
    mkdirs(&[&data, &games]);
    let srv = Srv::start(&data, |_| {});
    let depth = |d: i32| SettingsPatch {
        depth: Some(d),
        ..SettingsPatch::default()
    };
    srv.write(|app| {
        settings::update(
            app,
            &SettingsPatch {
                game_dirs: Some(vec![s(&games)]),
                ..depth(2)
            },
        )
    });
    let p = data.join("settings.json");
    let before = std::fs::read(&p).unwrap();
    // 読むのは断り、差し替えるのは許す（FILE_SHARE_DELETE）
    let f = std::fs::OpenOptions::new().read(true).share_mode(4).open(&p).unwrap();
    let why = srv.refused(|app| settings::update(app, &depth(3)));
    drop(f);
    assert!(why.contains("settings.json を読めません"), "{why}");
    assert_eq!(std::fs::read(&p).unwrap(), before);
    let after = srv.write(|app| settings::update(app, &depth(3)));
    assert_eq!(after.depth, 3);
    assert_eq!(after.game_dirs, vec![s(&games)]);
}
