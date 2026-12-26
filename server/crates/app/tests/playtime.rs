// ライブラリの「遊んでいる」の見張り（前は tests/owned-web-server-playtime.Tests.ps1）。遊んだ時間は記録しない。
// Pester の Describe 1 つを #[test] 1 つにし、It は順に「// It: …」の区切りで書く（前の It の結果を次が使う）。
// 遊んでいる作り物は -FakeLaunch -FakePlaySeconds N：すぐ終わるランチャー（cmd）が N 秒動くもの（ping）を起動する
// （ランチャー型のゲームと同じ形）。終わったかを確かめるのは見張り（watch.rs）なので、Srv::start_watching で exe と同じ見張りを回す。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::args::Args;
use ludifolio_app::library::{self, ItemView, Launch};
use ludifolio_app::server;
use ludifolio_app::tools::{self, DedupeDelete};
use serde_json::json;
use std::path::PathBuf;

struct Play {
    data: PathBuf,
    work: PathBuf,
}

/// 遊ぶ作品 1 つ（New-PlayData）
fn new_play_data(name: &str) -> Play {
    let t = temp_dir(&format!("play-{name}"));
    let data = t.join(format!("play-{name}"));
    let games = t.join(format!("ゲーム-play-{name}"));
    let work = games.join("[RJ01000070] 架空の遊び場");
    write(&work.join("Game.exe"), "x");
    new_updates_data(&data, &[&games]);
    Play { data, work }
}

fn start_play(p: &Play, seconds: u64, more: impl FnOnce(&mut Args)) -> Srv {
    let srv = Srv::start_watching(&p.data, |a| {
        a.fake_launch = true;
        a.fake_play_seconds = seconds;
        a.play_poll_seconds = 1;
        more(a);
    });
    srv.job(library::start_collect);
    srv
}

/// ライブラリの RJ01000070 の行（Get-PlayRow）
fn play_row(srv: &Srv) -> ItemView {
    srv.read(library::view).items.into_iter().find(|i| i.code == "RJ01000070").unwrap()
}

/// 記録（library-notes.json）の中身。なければ空
fn notes_text(data: &std::path::Path) -> String {
    std::fs::read_to_string(data.join("library-notes.json")).unwrap_or_default()
}

/// 起動する。起動できたら真
fn launch(srv: &Srv, path: &std::path::Path) -> bool {
    matches!(srv.write(|app| library::launch(app, &s(path), "")), Launch::Started { .. })
}

#[test]
#[cfg_attr(not(windows), ignore = "遊んでいる作り物を cmd と ping で起動し、Windows のプロセスの一覧で見張る")]
fn playing_is_watched() {
    let d = new_play_data("a");
    let srv = start_play(&d, 4, |_| {});

    // It: 起動する前は「遊んでいる」でない。遊んだ時間は返さない
    let r = play_row(&srv);
    assert!(!r.playing);
    assert_eq!(json!(r).get("playSeconds"), None);

    // It: 起動すると「遊んでいる」になり、ランチャーが終わっても子が動いている間は続く
    assert!(launch(&srv, &d.work));
    assert!(play_row(&srv).playing);
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(play_row(&srv).playing);

    // It: 終わったら「遊んでいる」でなくなる。遊んだ時間は記録に書かない
    assert!(wait_until(30, || !play_row(&srv).playing));
    assert!(!notes_text(&d.data).contains("playSeconds"));
}

#[test]
#[cfg(windows)]
fn games_started_elsewhere_are_watched() {
    use ludifolio_core::testutil::RunningGame;
    let d = new_play_data("outside");
    let srv = start_play(&d, 0, |_| {});
    let work = s(&d.work);
    let backup = |app: &server::App| tools::start_backup_saves(app, &work);
    assert!(!play_row(&srv).playing);

    // It: Ludifolio の「起動」を通さずに起動したゲームも、動いている間は断る（一覧を読み直していなくても）
    let game = RunningGame::start(&d.work.join("Game.exe"));
    let e = srv.refused(backup);
    assert!(e.contains("遊んでいる途中"), "{e}");

    // It: 一覧でも「遊んでいる」になる。印だけを尋ねても同じ
    assert_eq!(srv.read(library::playing), std::slice::from_ref(&work));
    assert!(play_row(&srv).playing);

    // It: 終わったら「遊んでいる」でなくなる
    drop(game);
    assert!(wait_until(30, || !play_row(&srv).playing));
}

#[test]
#[cfg(windows)]
fn saves_are_backed_up_after_playing() {
    use ludifolio_app::settings::{self, SettingsPatch};
    use ludifolio_core::testutil::RunningGame;
    let d = new_play_data("autosave");
    let save = d.work.join("save").join("1.sav");
    let srv = start_play(&d, 2, |_| {});
    let list = || srv.read(|app| Ok(tools::save_backups_view(app)));
    write(&save, "1 章");

    // It: 遊んでいる間は退避しない。終わったら退避し、一覧のセーブの数も合わせる
    assert!(launch(&srv, &d.work));
    assert!(play_row(&srv).playing && list().is_empty() && play_row(&srv).saves.is_none());
    assert!(wait_until(30, || list().len() == 1));
    assert!(list()[0].auto && list()[0].target == s(&d.work));
    assert!(wait_until(10, || play_row(&srv).saves.is_some_and(|x| x.count == 1)));

    // It: Playnite のプラグインから頼まれたときも同じ。変わっていなければ退避しない
    let ask = |work: &str| tools::backup_after_play(&srv.app.paths, work);
    ask(&s(&d.work));
    assert_eq!(list().len(), 1);
    write(&save, "2 章まで");
    ask(&s(&d.work));
    assert_eq!(list().len(), 2);

    // It: まだ動いているとき・ライブラリにない場所は退避しない
    write(&save, "3 章のはじめ");
    let game = RunningGame::start(&d.work.join("Game.exe"));
    ask(&s(&d.work));
    drop(game);
    ask(&s(&d.data));
    assert_eq!(list().len(), 2);
    assert!(srv.read_data("error.log").contains("ライブラリにない作品"));

    // It: 設定で切ると、退避しない
    let off = SettingsPatch {
        auto_saves: Some(false),
        ..Default::default()
    };
    assert!(!srv.write(|app| settings::update(app, &off)).auto_saves);
    ask(&s(&d.work));
    assert_eq!(list().len(), 2);
}

#[test]
#[cfg_attr(not(windows), ignore = "遊んでいる作り物を cmd と ping で起動し、Windows のプロセスの一覧で見張る")]
fn quit_while_playing_ends_soon() {
    let d = new_play_data("b");
    let srv = start_play(&d, 20, |_| {});

    // It: 「終了」を押したら、ゲームが動いていても待たずに終わる
    assert!(launch(&srv, &d.work));
    assert!(play_row(&srv).playing);
    // 窓を閉じたのと同じ（動いている裏の処理はない）
    assert!(!srv.app.jobs.is_busy());
    srv.app.life().running = false;
    assert!(srv.wait_exit(15));
    assert!(!notes_text(&d.data).contains("playSeconds"));
}

#[test]
#[cfg_attr(not(windows), ignore = "遊んでいる作り物を cmd と ping で起動し、Windows のプロセスの一覧で見張る")]
fn idle_does_not_stop_while_playing() {
    let d = new_play_data("c");
    let srv = start_play(&d, 8, |a| a.idle_seconds = 2);

    // It: 合図が途絶えても遊んでいる間は動き、遊び終わったら終わる
    assert!(srv.read(|app| Ok(server::ping(app))).is_some());
    assert!(launch(&srv, &d.work));
    // ここから合図を送らない（画面を閉じたのと同じ）。合図の期限 2 秒を過ぎても終わらない
    assert!(!srv.wait_exit(5));
    assert!(srv.wait_exit(30));
}

#[test]
#[cfg_attr(not(windows), ignore = "窓を開くのは Windows だけ")]
fn window_is_not_stopped_by_missing_pings() {
    // It: 窓を開いているときは、合図がなくても終わらない（終わるのは窓を閉じたとき）
    let srv = Srv::start_watching(&temp_dir("window-idle").join("data"), |a| {
        a.no_browser = false;
        a.idle_seconds = 1;
    });
    assert!(srv.read(|app| Ok(server::ping(app))).is_some());
    assert!(!srv.wait_exit(3));
    // 窓を閉じたのと同じ
    srv.app.life().running = false;
    assert!(srv.wait_exit(5));
}

#[test]
#[cfg_attr(not(windows), ignore = "遊んでいる作り物を cmd と ping で起動し、Windows のプロセスの一覧で見張る")]
fn playing_work_refuses_delete_and_rename() {
    let t = temp_dir("play-guard");
    let data = t.join("play-guard");
    let games = t.join("ゲーム-play-guard");
    let old = games.join("架空の冒険2 v1.02 [RJ01000030]");
    let new = games.join("架空の冒険2 v1.10 [RJ01000030]");
    let a = games.join("番号のない作品A");
    for d in [&old, &new, &a] {
        write(&d.join("Game.exe"), "x");
    }
    write(&a.join("readme.txt"), "作品番号 RJ01000020 です");
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({ "search": {}, "titles": { "RJ01000020": "架空の作品A", "RJ01000030": "架空の冒険2" } }),
    );
    // 見張りは回さない（遊び終わったことにならないよう）。断るかどうかは、遊んでいる一覧だけで決まる
    let srv = Srv::start(&data, |x| {
        x.fake_launch = true;
        x.fake_play_seconds = 10;
        x.play_poll_seconds = 1;
        x.fake_dlsite = true;
        x.no_recycle = true;
    });
    srv.job(library::start_collect);
    let delete = |id: &str, generation: &str, saves_backup_only: bool| DedupeDelete {
        generation: generation.to_string(),
        deletes: vec![id.to_string()],
        hard: true,
        saves_backup_only,
    };
    let id_of = |d: &tools::DedupeView, p: &std::path::Path| d.groups[0].items.iter().find(|i| i.path == s(p)).unwrap().id.clone();

    // It: 遊んでいる古い版は、重なった作品として消せない（理由を返す）
    assert!(launch(&srv, &old));
    srv.job(tools::start_dedupe_collect);
    let d = srv.read(|app| Ok(tools::dedupe_view(app, "")));
    let x = delete(&id_of(&d, &old), &d.generation, true);
    let e = srv.refused(|app| tools::start_dedupe_delete(app, &x));
    assert!(e.contains("遊んでいる途中"), "{e}");
    assert!(old.exists());

    // It: セーブを写すときは、写し先（残すほう）を遊んでいても断る
    let d = srv.read(|app| Ok(tools::dedupe_view(app, "")));
    // 遊んでいるのは古い版。新しい版を消して古い版を残し、セーブを古い版へ写す、は断る
    let x = delete(&id_of(&d, &new), &d.generation, false);
    srv.refused(|app| tools::start_dedupe_delete(app, &x));
    assert!(new.exists());

    // It: 遊んでいる作品のフォルダ名は変えない（理由を返す）
    assert!(launch(&srv, &a));
    srv.job(tools::start_rename_collect);
    srv.job(|app| tools::start_rename_titles(app, ""));
    let r = srv.read(|app| Ok(tools::rename_view(app)));
    let row = r.rows.iter().find(|x| x.old_name == "番号のない作品A").unwrap();
    assert_eq!(row.state, "ok");
    let e = srv.refused(|app| tools::apply_rename(app, &r.generation, &[row.id as i32]));
    assert!(e.contains("遊んでいる途中"), "{e}");
    assert!(a.exists());
}
