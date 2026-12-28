// ブックマークを消す・書き換える・バックアップから戻す振る舞い（前は tests/owned-web-server-bookmarks.Tests.ps1）。
// 画面と同じ型のある操作（check::…・bookmark_tools::…）で呼ぶ。
// Pester の Describe（Context）1 つを #[test] 1 つにし、It は順に「// It: …」の区切りで書く（前の It の結果を次が使う）。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::bookmark_tools::{self, BulkAdd, Restored};
use ludifolio_app::check::{self, WriteResult};
use ludifolio_app::settings::{self, SettingsPatch};
use ludifolio_app::updates;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Edge のブックマークの置き場の形（…\Microsoft\Edge\User Data\Default\Bookmarks）
fn edge_bookmarks(base: &Path) -> PathBuf {
    base.join("Microsoft")
        .join("Edge")
        .join("User Data")
        .join("Default")
        .join("Bookmarks")
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

fn delete(srv: &Srv, codes: &[&str]) -> Vec<WriteResult> {
    let codes: Vec<String> = codes.iter().map(|c| c.to_string()).collect();
    srv.write(|app| check::delete(app, &codes))
}

fn run_check(srv: &Srv) {
    srv.job(|app| check::start_run(app, false));
}

/// 作品のフォルダ（ブックマークを消す 4 つで使う。Describe の頭）
fn delete_games(t: &Path) -> PathBuf {
    let games = t.join("ゲーム4");
    mkdirs(&[
        &games.join("架空の冒険2 v1.02 [RJ01000001]"),
        &games.join("架空の旅路"),
        &games.join("夜明けの物語"),
    ]);
    games
}

/// フォルダの中の、名前がその頭で、その文字を含むものの数
fn count_names(dir: &Path, prefix: &str, contains: &str) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(prefix) && n.contains(contains)
        })
        .count()
}

#[test]
fn delete_plain_not_synced() {
    // Describe: ブックマークを消す / Context: Edge 以外で同期がオフ（ファイルを直接書き換える）
    let t = temp_dir("del1");
    let games = delete_games(&t);
    let data = t.join("del1");
    let bm = t.join("plain").join("Bookmarks");
    new_test_bookmarks(&bm, false);
    new_check_data(&data, &bm, &[&games], false);
    let srv = Srv::start(&data, |a| a.skip_browser_check = true);
    run_check(&srv);

    // It: 選んだ作品だけ消え、バックアップができ、「たぶん」は合っていると覚える
    let x = delete(&srv, &["RJ01000001", "RJ01000007"]);
    let WriteResult::Done { removed, backup, .. } = &x[0] else {
        panic!("{x:?}")
    };
    assert_eq!(*removed, Some(2));
    assert!(Path::new(backup).exists());
    let text = read(&bm);
    assert!(!text.contains("RJ01000001"));
    assert!(!text.contains("RJ01000007"));
    assert!(text.contains("RJ01000006"));
    let links: Value = serde_json::from_str(read(&data.join("links.json")).trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(links["same"]["RJ01000007"], s(&games.join("夜明けの物語")));
}

#[test]
fn delete_plain_synced() {
    // Describe: ブックマークを消す / Context: Edge 以外で同期がオン
    let t = temp_dir("del2");
    let games = delete_games(&t);
    let data = t.join("del2");
    let bm = t.join("synced").join("Bookmarks");
    new_test_bookmarks(&bm, true);
    new_check_data(&data, &bm, &[&games], false);
    let srv = Srv::start(&data, |a| a.skip_browser_check = true);
    run_check(&srv);

    // It: 書き換えずに理由を返す
    let x = delete(&srv, &["RJ01000001"]);
    let WriteResult::Skipped { reason, .. } = &x[0] else {
        panic!("{x:?}")
    };
    assert!(reason.contains("同期"));
    assert!(read(&bm).contains("RJ01000001"));
}

#[test]
fn delete_edge_with_extension() {
    // Describe: ブックマークを消す / Context: Edge（拡張機能で書き換える）
    let t = temp_dir("del3");
    let games = delete_games(&t);
    let data = t.join("del3");
    let bm = edge_bookmarks(&t);
    new_test_bookmarks(&bm, true);
    new_check_data(&data, &bm, &[&games], false);
    let srv = Srv::start(&data, |a| a.skip_browser_check = true);
    run_check(&srv);

    // It: 拡張機能を入れたと答えていなければ、入れ方を返して何もしない
    let x = delete(&srv, &["RJ01000001"]);
    let WriteResult::NeedExtension { extension_dir, .. } = &x[0] else {
        panic!("{x:?}")
    };
    // リポジトリでは、WXT が組み立てる所（Edge で読み込むフォルダ）を案内する
    assert!(extension_dir.replace('\\', "/").ends_with("extension/.output/chrome-mv3"), "{x:?}");

    // It: 入れたと答えると、Edge で開く URL ができ、書き換わらなければ「変わった」が偽
    let p = SettingsPatch {
        extension_ready: Some(true),
        ..Default::default()
    };
    srv.write(|app| settings::update(app, &p));
    let x = delete(&srv, &["RJ01000001"]);
    let WriteResult::Edge { id, steps, .. } = &x[0] else {
        panic!("{x:?}")
    };
    assert_eq!(*steps, 1);
    let url = srv.write(|app| check::op_open(app, id, 0));
    assert!(url.starts_with("https://www.dlsite.com/maniax/#gpt-bookmarks="), "{url}");
    // （ふだんは 10 秒待つ。書き換わらないことを見るだけなので、短くする）
    let w = srv.write(|app| check::op_wait(app, id, 0));
    assert!(!w.wait_up_to(std::time::Duration::from_millis(500)));
    assert_eq!(std::fs::read_dir(data.join("bookmark-backups")).unwrap().count(), 1);
}

#[test]
fn delete_exported_file_only() {
    // Describe: ブックマークを消す / Context: エクスポートしたファイルだけ
    let t = temp_dir("del4");
    let games = delete_games(&t);
    let data = t.join("del4");
    let txt = t.join("export.txt");
    write(&txt, "https://www.dlsite.com/maniax/work/=/product_id/RJ01000001.html 架空の冒険2");
    new_check_data(&data, &txt, &[&games], false);
    let srv = Srv::start(&data, |a| a.skip_browser_check = true);

    // It: 消せないことを理由つきで知らせる
    let c = srv.read(check::view);
    assert!(!c.can_delete);
    assert!(c.delete_note.contains("エクスポート"), "{c:?}");
    srv.refused(|app| check::delete(app, &["RJ01000001".to_string()]));
}

#[test]
fn review_stage2_needs_extension_first() {
    // Describe: レビュー（段階 2）で見つかったこと
    let t = temp_dir("rev2");
    let games = t.join("ゲーム5");
    mkdirs(&[&games.join("架空の冒険2 v1.02 [RJ01000001]")]);
    let data = t.join("rev2");
    let plain = t.join("rev2plain").join("Bookmarks");
    let edge = edge_bookmarks(&t.join("rev2edge"));
    new_test_bookmarks(&plain, false);
    new_test_bookmarks(&edge, true);
    new_check_data(&data, &plain, &[&games], false);
    let sp = data.join("settings.json");
    let mut o: Value = serde_json::from_str(&read(&sp)).unwrap();
    o["Sources"] = json!([s(&plain), s(&edge)]);
    write(&sp, &o.to_string());
    let srv = Srv::start(&data, |a| a.skip_browser_check = true);
    run_check(&srv);

    // It: 拡張機能がまだなら、ほかのファイルも含めて何も変えずに入れ方だけを返す
    let r = delete(&srv, &["RJ01000001", "RJ01000007"]);
    assert_eq!(r.len(), 1, "{r:?}");
    assert!(matches!(r[0], WriteResult::NeedExtension { .. }));
    assert!(read(&plain).contains("RJ01000001"));
    assert!(!data.join("links.json").exists());
}

#[test]
fn bookmark_write_apis() {
    // Describe: ブックマークを書き換える 3 つの操作
    let t = temp_dir("bmw");
    let data = t.join("bmw");
    let games = t.join("ゲーム9");
    mkdirs(&[&games.join("架空の冒険2 v1.02 [RJ01000001]")]);
    let bm = t.join("bmwplain").join("Bookmarks");
    new_test_bookmarks(&bm, false);
    new_check_data(&data, &bm, &[&games], false);
    write_fake_dlsite(&data, &json!({ "search": {}, "titles": {} }));
    let srv = Srv::start(&data, |a| {
        a.skip_browser_check = true;
        a.fake_dlsite = true;
    });

    // It: まとめて追加の下見：フォルダにある・持っている・作品名なしを数え、残りだけ足す
    let b = BulkAdd {
        text: [
            "https://www.dlsite.com/maniax/work/=/product_id/RJ01000001.html",
            "https://www.dlsite.com/maniax/work/=/product_id/RJ01000006.html",
            "https://www.dlsite.com/maniax/work/=/product_id/RJ01000040.html",
        ]
        .join("\n"),
        fetch_titles: false,
        skip_owned: true,
        target: String::new(),
    };
    let res = srv.job(|app| bookmark_tools::start_bulk_preview(app, &b));
    assert_eq!(res.added, 1, "{res:?}");
    assert_eq!((res.skipped_in_folder, res.owned, res.no_title), (1, 1, 1));
    let x = srv.write(|app| bookmark_tools::bulk_apply(app, &res.plan_id));
    assert!(matches!(x[0], WriteResult::Done { count: Some(1), .. }), "{x:?}");
    assert!(read(&bm).contains("RJ01000040"));

    // It: AS で見つかった作品をまとめる：読み込んだ AS の結果で見つかった作品を、サブフォルダへ移す
    run_check(&srv);
    let line = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\t")
    };
    let tsv = format!("{}\r\n{}", line(&head()), line(&row("RJ01000009", "v1.0", "", "")));
    assert_eq!(srv.write(|app| updates::import_check_tsv(app, &tsv)), 1);
    let p = srv.write(|app| bookmark_tools::as_move_preview(app, "ASで見つかった", ""));
    assert_eq!(p.moved, 1, "{p:?}");
    assert!(p.created);
    let x = srv.write(|app| bookmark_tools::as_move_apply(app, &p.plan_id));
    assert!(matches!(x[0], WriteResult::Done { .. }), "{x:?}");
    let o: Value = serde_json::from_str(&read(&bm)).unwrap();
    let shelf = find(&o["roots"]["bookmark_bar"]["children"], "name", "架空の棚").unwrap();
    let sub = find(&shelf["children"], "name", "ASで見つかった").unwrap();
    let n = count_where(&sub["children"], |c| c["url"].as_str().unwrap_or("").contains("RJ01000009"));
    assert_eq!(n, 1);

    // It: バックアップの一覧から戻すと、戻す前の分も取ってから上書きする
    let list = srv.read(bookmark_tools::backups).items;
    assert!(list.len() >= 2, "{list:?}");
    let oldest = list.last().unwrap().name.clone();
    let r = srv.job(|app| bookmark_tools::restore(app, &oldest, ""));
    assert!(matches!(r, Restored::Done { .. }), "{r:?}");
    assert_eq!(count_names(&data.join("bookmark-backups"), "Bookmarks-", "before-restore-"), 1);
    assert!(!read(&bm).contains("RJ01000040"));

    // It: バックアップの外の名前は断る
    srv.refused(|app| bookmark_tools::restore(app, "..\\..\\Bookmarks", ""));
}

#[test]
fn check_link_delete_and_plans() {
    let t = temp_dir("typed-check");
    let data = t.join("data");
    let games = t.join("ゲーム-typed-check");
    mkdirs(&[
        &games.join("架空の冒険2 v1.02 [RJ01000001]"),
        &games.join("架空の旅路"),
        &games.join("夜明けの物語"),
    ]);
    let bm = t.join("plain").join("Bookmarks");
    new_test_bookmarks(&bm, false);
    new_check_data(&data, &bm, &[&games], false);
    write_fake_dlsite(&data, &json!({ "search": {}, "titles": {} }));
    let srv = Srv::start(&data, |a| {
        a.skip_browser_check = true;
        a.fake_dlsite = true;
    });

    // It: 照らし合わせた結果の数が、一覧と同じ
    let before = srv.read(check::view);
    assert!(!before.ran && before.rows.is_empty());
    let c = srv.job(|app| check::start_run(app, false));
    let v = srv.read(check::view);
    assert_eq!((c.wish_count, c.cand_count), (v.wish_count, v.cand_count));
    assert!(v.ran && v.can_delete && !v.rows.is_empty());

    // It: 知らない作品は覚えない
    srv.refused(|app| check::link(app, "RJ09999999", true));

    // It: 同じ作品を大文字小文字で 2 つ選んでも 1 つとして消す。何も選ばなければ断る
    let r = srv.write(|app| check::delete(app, &["rj01000001".into(), "RJ01000001".into()]));
    match &r[..] {
        [
            WriteResult::Done {
                removed: Some(1),
                count: None,
                backup,
                ..
            },
        ] => assert!(!backup.is_empty()),
        other => panic!("{other:?}"),
    }
    assert_eq!(json!(r[0])["kind"], "done");
    assert_eq!(
        srv.refused(|app| check::delete(app, &[" ".into()])),
        "消す作品にチェックを入れてください。"
    );

    // It: まとめる下見は、済んだら捨てる（同じ下見でもう一度は断る）
    let line = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\t")
    };
    let tsv = format!("{}\r\n{}", line(&head()), line(&row("RJ01000009", "v1.0", "", "")));
    srv.write(|app| updates::import_check_tsv(app, &tsv));
    let p = srv.write(|app| bookmark_tools::as_move_preview(app, "ASで見つかった", ""));
    assert_eq!(p.skipped_mark, 0);
    let r = srv.write(|app| bookmark_tools::as_move_apply(app, &p.plan_id));
    assert!(
        matches!(
            &r[..],
            [WriteResult::Done {
                count: Some(1),
                removed: None,
                ..
            }]
        ),
        "{r:?}"
    );
    assert_eq!(
        srv.refused(|app| bookmark_tools::as_move_apply(app, &p.plan_id)),
        "その下見はもうありません。もう一度、下見からやり直してください。"
    );

    // It: ないバックアップは断る
    assert_eq!(
        srv.refused(|app| bookmark_tools::restore(app, "ない.json", "")),
        "そのバックアップは見つかりません。"
    );
}

#[test]
fn restore_refused_when_synced() {
    // Describe: バックアップから戻す：同期がオン
    let t = temp_dir("bmw2");
    let data = t.join("bmw2");
    let bm = t.join("bmw2synced").join("Bookmarks");
    new_test_bookmarks(&bm, true);
    new_check_data(&data, &bm, &[&t.join("ゲーム9")], false);
    let backups = data.join("bookmark-backups");
    mkdirs(&[&backups]);
    std::fs::copy(&bm, backups.join("Bookmarks-Other-20260101-000000")).unwrap();
    let srv = Srv::start(&data, |a| a.skip_browser_check = true);

    // It: 戻さずに理由を返す
    let e = srv.refused(|app| bookmark_tools::restore(app, "Bookmarks-Other-20260101-000000", ""));
    assert!(e.contains("同期"), "{e}");
}

#[test]
fn backups_same_second_newest_first() {
    // Describe: バックアップの一覧：同じ秒に取った分
    let t = temp_dir("bmw3");
    let data = t.join("bmw3");
    let bm = t.join("bmw3plain").join("Bookmarks");
    new_test_bookmarks(&bm, false);
    new_check_data(&data, &bm, &[&t.join("ゲーム9")], false);
    let backups = data.join("bookmark-backups");
    mkdirs(&[&backups]);
    // 読む順に左右されないよう、後に取った分から作る
    for n in [
        "Bookmarks-Other-20260101-000000-10",
        "Bookmarks-Other-20260101-000000-2",
        "Bookmarks-Other-20260101-000000",
    ] {
        std::fs::copy(&bm, backups.join(n)).unwrap();
    }
    let srv = Srv::start(&data, |a| a.skip_browser_check = true);

    // It: 名前の後ろの番号が大きい（後に取った）分から並べる
    let names: Vec<String> = srv.read(bookmark_tools::backups).items.into_iter().map(|x| x.name).collect();
    assert_eq!(
        names,
        [
            "Bookmarks-Other-20260101-000000-10",
            "Bookmarks-Other-20260101-000000-2",
            "Bookmarks-Other-20260101-000000"
        ]
    );
}

/// 2 つ目のファイルを書けなくても、先に消した分の結果は返す
#[cfg(windows)]
#[test]
fn delete_keeps_results_when_one_file_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = temp_dir("del-part");
    let games = delete_games(&t);
    let data = t.join("data");
    let (a, b) = (t.join("a").join("Bookmarks"), t.join("b").join("Bookmarks"));
    new_test_bookmarks(&a, false);
    new_test_bookmarks(&b, false);
    new_check_data(&data, &a, &[&games], false);
    let srv = Srv::start(&data, |x| x.skip_browser_check = true);
    srv.write(|app| {
        settings::update(
            app,
            &settings::SettingsPatch {
                sources: Some(vec![s(&a), s(&b)]),
                ..Default::default()
            },
        )
    });
    run_check(&srv);
    // 読むのは許し、差し替えは断る（FILE_SHARE_READ）
    let f = std::fs::OpenOptions::new().read(true).share_mode(1).open(&b).unwrap();
    let x = delete(&srv, &["RJ01000001"]);
    drop(f);
    assert_eq!(x.len(), 2);
    assert!(matches!(&x[0], WriteResult::Done { removed: Some(1), .. }), "{x:?}");
    let WriteResult::Skipped { file, reason } = &x[1] else {
        panic!("{x:?}")
    };
    assert_eq!(file, &s(&b));
    assert!(reason.starts_with("変えていません。"), "{reason}");
    assert!(!read(&a).contains("RJ01000001") && read(&b).contains("RJ01000001"));
}

/// Edge のブックマーク（今は RJ01999999 に変わっている）と、戻すバックアップ（RJ01000001 のある元の分）
fn edge_restore_data(name: &str) -> (Srv, PathBuf, PathBuf) {
    let t = temp_dir(name);
    let data = t.join("data");
    let edge = edge_bookmarks(&t);
    new_test_bookmarks(&edge, false);
    new_check_data(&data, &edge, &[&t.join("ゲーム9")], false);
    let backups = data.join("bookmark-backups");
    mkdirs(&[&backups]);
    std::fs::copy(&edge, backups.join(EDGE_BACKUP)).unwrap();
    write(&edge, &read(&edge).replace("RJ01000001", "RJ01999999"));
    (Srv::start(&data, |a| a.skip_browser_check = true), edge, backups)
}

const EDGE_BACKUP: &str = "Bookmarks-Edge-20260101-000000";

#[test]
fn edge_bookmarks_restored_when_edge_is_closed() {
    // It: Edge が動いていなければすぐ戻し、戻す前の分も残す
    let (srv, edge, backups) = edge_restore_data("er-now");
    let before_text = read(&edge);
    let r = srv.job(|app| bookmark_tools::restore(app, EDGE_BACKUP, ""));
    let Restored::Done { file, before } = r else { panic!("{r:?}") };
    assert_eq!(file, s(&edge));
    assert!(read(&edge).contains("RJ01000001"));
    assert_eq!(count_names(&backups, "Bookmarks-", "before-restore-"), 1);
    assert_eq!(read(&backups.join(before)), before_text);
}

/// 戻す途中で書けなくても、ブックマークは前のまま残る
#[cfg(windows)]
#[test]
fn keeps_bookmarks_when_restore_fails() {
    use ludifolio_app::jobs::JobState;
    use std::os::windows::fs::OpenOptionsExt;
    let (srv, edge, backups) = edge_restore_data("er-held");
    let before = read(&edge);
    // 読むのと書くのは許し、差し替えだけ断る（FILE_SHARE_READ | FILE_SHARE_WRITE）
    let f = std::fs::OpenOptions::new().read(true).share_mode(3).open(&edge).unwrap();
    let id = srv.write(|app| bookmark_tools::restore(app, EDGE_BACKUP, ""));
    let view = || srv.app.jobs.get(&id).unwrap().view();
    assert!(wait_until(60, || view().state != JobState::Running), "戻す処理が終わりません");
    drop(f);
    let j = view();
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    assert!(j.error.contains("前のままです"), "{j:?}");
    assert_eq!(read(&edge), before);
    assert_eq!(count_names(&backups, "Bookmarks-", "before-restore-"), 1);
}
