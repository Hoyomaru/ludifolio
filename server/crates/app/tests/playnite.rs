// Playnite に渡すライブラリの写し（data\playnite.json）を、変わるたびに書き直すか。
// 書くのは見張り（watch.rs）なので、Srv::start_watching で exe と同じ見張りを回す。作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::library;
use ludifolio_app::settings::{self, SettingsPatch};
use ludifolio_app::updates;
use ludifolio_core::testutil::write_dated;
use serde_json::{Value, json};

#[test]
fn playnite_json_follows_the_library() {
    let t = temp_dir("playnite");
    let data = t.join("playnite");
    let games = t.join("ゲーム-playnite");
    let house = games.join("[RJ01000060] 架空の館 v1.0");
    let garden = games.join("番号のない庭");
    write(&house.join("Game.exe"), "x");
    write(&garden.join("Game.exe"), "x");
    write(&garden.join("Config.exe"), "x");
    write(&garden.join("readme.txt"), "番号のない庭 Ver1.04");
    write(&games.join("[RJ01000061] 包みの話.zip"), "zip");
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({ "search": {}, "titles": {},
                 "info": { "RJ01000060": { "work_name": "架空の館（DLsite）", "work_image": "//img.dlsite.jp/x/RJ01000060_img_main.jpg" } },
                 "products": { "RJ01000060": { "maker_name": "架空サークル", "regist_date": "2026-12-01 00:00:00", "genres": [{ "name": "探索" }],
                               "intro_s": "架空の館を歩く話", "image_samples": [{ "url": "//img.dlsite.jp/x/RJ01000060_img_smp1.jpg" }] } } }),
    );
    let srv = Srv::start_watching(&data, |a| {
        a.fake_dlsite = true;
        a.fake_launch = true;
        a.playnite_look_ms = 200;
    });
    let file = data.join("playnite.json");
    let read = || -> Value {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    };
    let game = |title: &str| -> Value {
        let list = read()["games"].as_array().cloned().unwrap_or_default();
        list.into_iter().find(|g| g["title"] == title).unwrap_or_default()
    };

    // It: 集める前は書かない。集めると、フォルダの作品だけを、起動する exe つきで書く
    assert!(!wait_until(1, || file.exists()));
    srv.job(library::start_collect);
    assert!(wait_until(15, || file.exists()));
    let v = read();
    assert_eq!((&v["format"], v["games"].as_array().unwrap().len()), (&json!(1), 2));
    let g = game("[RJ01000060] 架空の館 v1.0");
    assert_eq!(g["id"], "RJ01000060");
    assert_eq!(g["path"], s(&house));
    assert_eq!((&g["installed"], &g["exes"]), (&json!(true), &json!(["Game.exe"])));
    assert_eq!(game("番号のない庭")["exes"], json!(["Config.exe", "Game.exe"]));
    // フォルダ名に版がなければ、作品の中から読んだ版
    assert_eq!((&g["version"], &game("番号のない庭")["version"]), (&json!("1.0"), &json!("1.04")));

    // It: exe を選ぶ・表紙を取る・AS の結果が届くと、書き直す
    srv.write(|app| library::launch(app, &s(&garden), "Game.exe"));
    srv.job(library::start_covers);
    srv.api(
        "POST",
        "/api/as-results",
        Some(&json!({ "head": head(), "rows": [row("RJ01000060", "1.1", "1.0", "新しい版あり")], "done": true })),
    );
    assert!(wait_until(15, || {
        let g = game("架空の館（DLsite）");
        g["update"] == true && g["cover"] == "covers/RJ01000060.jpg"
    }));
    assert!(data.join("covers/RJ01000060.jpg").exists());
    assert_eq!(game("番号のない庭")["exes"], json!(["Game.exe"]));
    assert_eq!(game("架空の館（DLsite）")["maker"], "");

    // It: 設定で選ぶと、「表紙を取る」で作品情報も取り、書き直す
    let on = SettingsPatch {
        playnite_info: Some(true),
        ..Default::default()
    };
    srv.write(|app| settings::update(app, &on));
    let c = srv.job(library::start_covers);
    assert_eq!((c.covers.got, c.info.map(|i| (i.got, i.failed))), (0, Some((1, 0))));
    assert!(wait_until(15, || game("架空の館（DLsite）")["maker"] == "架空サークル"));
    let g = game("架空の館（DLsite）");
    assert_eq!((&g["genres"], &g["released"]), (&json!(["探索"]), &json!("2026-12-01")));
    assert_eq!(
        (&g["intro"], &g["background"]),
        (&json!("架空の館を歩く話"), &json!("covers/RJ01000060_bg.jpg"))
    );
    assert!(data.join("covers/RJ01000060_bg.jpg").exists());
    assert_eq!(game("番号のない庭")["genres"], json!([]));

    // It: 「遊び終わったら退避」の設定も伝える（切ると、プラグインは退避を頼まない）
    assert_eq!(read()["autoSaves"], true);
    let off = SettingsPatch {
        auto_saves: Some(false),
        ..Default::default()
    };
    srv.write(|app| settings::update(app, &off));
    assert!(wait_until(15, || read()["autoSaves"] == false));

    // It: プラグインが書いた Playnite の記録を、同じ番号の作品に付ける
    write(
        &data.join("playnite-played.json"),
        r#"{"format":1,"games":[{"id":"rj01000060","last":"2026-12-01T21:05:00","seconds":5400,"status":"クリア済み"}]}"#,
    );
    let items = srv.read(library::view).items;
    let played = |path: &std::path::Path| items.iter().find(|i| i.path == s(path)).unwrap().playnite.clone();
    let p = played(&house).unwrap();
    assert_eq!(
        (p.status.as_str(), p.last.as_deref(), p.seconds),
        ("クリア済み", Some("2026-12-01T21:05:00"), 5400)
    );
    assert_eq!(played(&garden), None);

    // It: 変わらなければ書き直さない（プラグインが、変わったものと取りちがえないように）
    let modified = || std::fs::metadata(&file).unwrap().modified().unwrap();
    let before = modified();
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(modified(), before);

    // It: 変えてすぐ終わっても、終わるときに書く
    srv.api(
        "POST",
        "/api/as-results",
        Some(&json!({ "head": head(), "rows": [row("RJ01000060", "1.0", "1.0", "同じ")], "done": true })),
    );
    srv.app.life().running = false;
    assert!(srv.wait_exit(15));
    assert_eq!(game("架空の館（DLsite）")["update"], false);
}

#[test]
fn dlsite_news_reach_playnite() {
    let t = temp_dir("dlsite-news-app");
    let data = t.join("data");
    let games = t.join("ゲーム-news");
    let work = |name: &str| {
        let dir = games.join(name);
        write_dated(&dir.join("Game.exe"), "x", "2023-10-01");
        dir
    };
    let (house, garden) = (work("[RJ01000060] 架空の館 v1.0"), work("[RJ01000061] 架空の庭 v1.0"));
    new_updates_data(&data, &[&games]);
    let news = |date: &str| json!([{ "release_date": date, "content_update_type": ["不具合修正"], "info": "Ver1.2に更新" }]);
    write_fake_dlsite(
        &data,
        &json!({ "search": {}, "titles": {}, "info": {},
                 "revisions": { "RJ01000060": news("2024年02月03日"), "RJ01000061": news("2024年02月03日") } }),
    );
    let owned = |code: &str, dir: &std::path::Path, ver: &str| json!({ "Code": code, "Path": s(dir), "Name": dir.file_name().unwrap().to_str(), "Version": ver, "FileDate": "2023-10-01" });
    write(
        &data.join("as-results.json"),
        &json!({ "ReceivedAt": "2026-12-01T10:00:00", "Head": head(),
                 "Rows": [row("RJ01000060", "1.0", "1.0", "手元と同じ版"), row("RJ01000061", "1.2", "1.0", "新しい版あり")],
                 "Owned": [owned("RJ01000060", &house, "1.0"), owned("RJ01000061", &garden, "1.0")] })
        .to_string(),
    );
    let srv = Srv::start_watching(&data, |a| {
        a.fake_dlsite = true;
        a.playnite_look_ms = 200;
        a.dlsite_look_ms = 200;
    });
    let tags = |id: &str| -> (bool, bool) {
        let text = std::fs::read_to_string(data.join("playnite.json")).unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        let list = v["games"].as_array().cloned().unwrap_or_default();
        let g = list.into_iter().find(|g| g["id"] == id).unwrap_or_default();
        (g["update"] == true, g["maybeUpdate"] == true)
    };
    srv.job(library::start_collect);
    assert!(wait_until(15, || tags("RJ01000061") == (true, false)));

    // It: 設定で選ぶまでは、DLsite に尋ねない
    let file = data.join("dlsite-updates.json");
    assert!(!wait_until(1, || file.exists()));
    assert_eq!(srv.read(updates::view).rows.len(), 1);
    let set = |on: bool| {
        let p = SettingsPatch {
            dlsite_news: Some(on),
            ..Default::default()
        };
        srv.write(|app| settings::update(app, &p));
    };

    // It: 選ぶと自分で尋ねて、更新の画面と、Playnite に渡す写しに出す。版で比べて新しいとわかっているものは、そのまま
    set(true);
    assert!(wait_until(15, || tags("RJ01000060") == (false, true)));
    assert_eq!(tags("RJ01000061"), (true, false));
    let rows = srv.read(updates::view).rows;
    let r = rows.iter().find(|r| r.code == "RJ01000060").unwrap();
    assert_eq!((r.suggested.as_str(), r.maybe()), ("v1.2", true));

    // It: 同じ版だと確かめると外れる
    srv.write(|app| updates::mark_same(app, "RJ01000060", true));
    assert!(wait_until(15, || tags("RJ01000060") == (false, false)));
    srv.write(|app| updates::mark_same(app, "RJ01000060", false));
    assert!(wait_until(15, || tags("RJ01000060") == (false, true)));

    // It: 設定で切ると、取ってある分も使わない
    set(false);
    assert!(wait_until(15, || tags("RJ01000060") == (false, false)));
}
