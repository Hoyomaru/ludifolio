// ライブラリの振る舞い（前は tests/owned-web-server-library.Tests.ps1）。画面と同じ型のある操作（library::…）で呼ぶ。
// Pester の Describe 1 つを #[test] 1 つにし、It は順に「// It: …」の区切りで書く（前の It の結果を次が使う）。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::library::{self, ItemView, Launch};
use ludifolio_app::tools::{self, DedupeDelete};
use serde_json::json;

/// Unity の作品は、ゲームのフォルダの外（AppData）にセーブを置く。一覧に出し、一緒に退避して、一緒に戻す
#[test]
fn saves_outside_the_game_folder() {
    let t = temp_dir("lib-outside");
    let data = t.join("data");
    let games = t.join("ゲーム-外");
    let work = |n: &str| games.join(n);
    for (n, product) in [
        ("[RJ01000070] 架空の庭 v1.0", "庭"),
        ("[RJ01000070] 架空の庭 v1.1", "庭"),
        ("[RJ01000071] 架空の川", "庭"),
        ("[RJ01000072] 架空の空", "空"),
    ] {
        write(&work(n).join("Game.exe"), "x");
        write(&work(n).join("Game_Data").join("app.info"), &format!("架空の会社\n{product}"));
    }
    let place = data.join("user").join("LocalLow").join("架空の会社").join("庭");
    write(&place.join("slot1.json"), "1234");
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |a| a.no_recycle = true);
    srv.job(library::start_collect);
    let row = |n: &str| -> ItemView { srv.read(library::view).items.into_iter().find(|i| i.name == n).unwrap() };

    // It: 一覧に出る（フォルダの中のセーブとは分ける。まだ遊んでいない作品には出ない）
    let garden = row("[RJ01000070] 架空の庭 v1.1");
    assert_eq!(
        (garden.saves, garden.outside_saves.map(|s| (s.count, s.bytes))),
        (None, Some((1, 4)))
    );
    assert_eq!(row("[RJ01000072] 架空の空").outside_saves, None);

    // It: 場所と、今あるセーブを見せる
    let garden = s(&work("[RJ01000070] 架空の庭 v1.1"));
    let v = srv.read(|app| Ok(tools::outside_view(app, &garden))).unwrap();
    assert_eq!((v.engine, v.count, v.dir), ("Unity", 1, s(&place)));

    // It: 退避して、進めたあとで戻す
    let r = srv.job(|app| tools::start_backup_saves(app, &garden));
    assert_eq!((r.files, r.outside), (1, 1));
    write(&place.join("slot1.json"), "あと");
    let id = srv.read(|app| Ok(tools::save_backups_view(app)))[0].id.clone();
    let p = srv.write(|app| tools::preview_restore_saves(app, &id, &garden));
    assert_eq!(
        (p.count, p.now_count, p.outside.clone(), p.outside_left),
        (1, 1, vec![s(&place)], false)
    );
    // 同じ場所を使う、番号のちがう作品だけを知らせる（同じ作品の前の版は知らせない）
    assert_eq!(p.shared, ["[RJ01000071] 架空の川"]);
    srv.job(|app| tools::start_restore_saves(app, &id, &garden));
    assert_eq!(std::fs::read_to_string(place.join("slot1.json")).unwrap(), "1234");

    // It: 作品を片付けても、フォルダの外のセーブは消さない
    let r = srv.job(|app| tools::start_remove_works(app, std::slice::from_ref(&garden), true));
    assert_eq!((r.done, r.saves_backed_up), (1, 0));
    assert!(!std::path::Path::new(&garden).exists() && place.join("slot1.json").is_file());
}

#[test]
fn library_api() {
    let t = temp_dir("lib");
    let data = t.join("lib");
    let games = t.join("ゲーム-lib");
    let house = games.join("[RJ01000060] 架空の館 v1.0");
    let garden = games.join("番号のない庭");
    let zip = games.join("[RJ01000061] 包みの話.zip");
    let sky = games.join("Steam 1234560 架空の空");
    mkdirs(&[&house.join("www").join("save"), &garden, &sky]);
    write(&sky.join("Game.exe"), "x");
    write(&house.join("Game.exe"), "x");
    write(&house.join("unins000.exe"), "x");
    write(&house.join("www").join("save").join("file1.rpgsave"), "save-1");
    write(&garden.join("Game.exe"), "x");
    write(&garden.join("Config.exe"), "x");
    write(&zip, "zip");
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({ "search": {}, "titles": {},
                 "info": { "RJ01000060": { "work_name": "架空の館（DLsite）", "work_image": "//img.dlsite.jp/x/RJ01000060_img_main.jpg" } } }),
    );
    let srv = Srv::start(&data, |a| {
        a.fake_dlsite = true;
        a.fake_launch = true;
    });
    let lib_row = |name: &str| -> ItemView { srv.read(library::view).items.into_iter().find(|i| i.name == name).unwrap() };
    let launch = |path: &std::path::Path, exe: &str| srv.write(|app| library::launch(app, &s(path), exe));
    let note = |key: &str, mark: &str, memo: &str| srv.write(|app| library::save_note(app, key, mark, memo));

    // It: 集める前は空
    let r = srv.read(library::view);
    assert!(r.scanned_at.unwrap_or_default().is_empty());
    assert_eq!(r.items.len(), 0);
    assert_eq!(r.marks.len(), 4);

    // 前の版の目録と記録（お店の番号を読まず、Steam の作品をパスの鍵で覚えていた）
    write(
        &data.join("library.json"),
        &json!({ "Items": [{ "Path": s(&sky), "Name": "Steam 1234560 架空の空", "Code": "", "Version": "", "IsArchive": false }] })
            .to_string(),
    );
    write(
        &data.join("library-notes.json"),
        &json!({ "items": { format!("path:{}", s(&sky).to_lowercase()): { "mark": "later", "memo": "前のメモ", "exe": "", "at": "2026-01-01T00:00:00" } } })
            .to_string(),
    );

    // It: 集め直すと、番号のない作品・アーカイブも入り、目録が保存される
    assert_eq!(srv.job(library::start_collect).count, 4);
    let r = srv.read(library::view);
    assert!(regex::Regex::new(r"^\d{4}-").unwrap().is_match(&r.scanned_at.unwrap()));
    assert_eq!(r.items.len(), 4);
    assert!(data.join("library.json").exists());

    // It: 版・大きさ・セーブ・あるかないか
    let h = lib_row("[RJ01000060] 架空の館 v1.0");
    assert_eq!(h.code, "RJ01000060");
    assert_eq!(h.version, "1.0");
    assert!(h.size > 0);
    assert_eq!(h.saves.unwrap().count, 1);
    assert!(h.exists);
    assert!(lib_row("[RJ01000061] 包みの話").is_archive);

    // It: 名前の頭にお店の番号がある作品は、その番号で覚える（番号なしにしない）。前の版のパスの鍵の印・メモは番号へ移る
    let sr = lib_row("Steam 1234560 架空の空");
    assert_eq!((sr.code.as_str(), sr.key.as_str()), ("Steam 1234560", "Steam 1234560"));
    assert_eq!((sr.mark.as_str(), sr.memo.as_str()), ("later", "前のメモ"));
    assert!(!srv.read_data("library-notes.json").contains("path:"));
    assert_eq!(
        library::page_link(&sr.code),
        Some(("Steam", "https://store.steampowered.com/app/1234560/".to_string()))
    );

    // It: AS の結果（拡張機能が HTTP で送る）を付ける
    srv.api(
        "POST",
        "/api/as-results",
        Some(&json!({ "head": head(), "rows": [row("RJ01000060", "1.1", "1.0", "新しい版あり")], "done": true })),
    );
    let a = lib_row("[RJ01000060] 架空の館 v1.0").as_info.unwrap();
    assert_eq!(a.cmp, "新しい版あり");
    assert_eq!(a.latest, "1.1");

    // It: 印とメモを付けられ、知らない印は断る
    note("RJ01000060", "playing", "2 章");
    let h = lib_row("[RJ01000060] 架空の館 v1.0");
    assert_eq!(h.mark, "playing");
    assert_eq!(h.memo, "2 章");
    srv.refused(|app| library::save_note(app, "RJ01000060", "nope", ""));
    assert!(data.join("library-notes.json").exists());

    // It: exe が 1 つなら起動する（アンインストーラーは数えない）
    assert!(matches!(launch(&house, ""), Launch::Started { .. }));
    assert!(srv.read_data("fake-launch.txt").contains(&s(&house.join("Game.exe"))));

    // It: 2 つ以上なら選ばせ、選んだら起動して覚える
    assert_eq!(launch(&garden, ""), Launch::Choose(vec!["Config.exe".into(), "Game.exe".into()]));
    assert!(matches!(launch(&garden, "Game.exe"), Launch::Started { .. }));
    assert_eq!(lib_row("番号のない庭").exe, "Game.exe");
    assert!(matches!(launch(&garden, ""), Launch::Started { .. }));

    // It: ゲームフォルダの外・アーカイブ・一覧にない exe は断る
    let outside = t.join("ゲームフォルダの外");
    mkdirs(&[&outside]);
    write(&outside.join("Game.exe"), "x");
    srv.refused(|app| library::launch(app, &s(&outside), ""));
    srv.refused(|app| library::launch(app, &s(&zip), ""));
    srv.refused(|app| library::launch(app, &s(&house), "unins000.exe"));

    // It: 表紙を取ると、作品名と画像が付き、見つからない作品は覚える
    // （Playnite に出す作品情報は、設定で選んでいないので取らない）
    let c = srv.job(library::start_covers);
    assert_eq!((c.covers.got, c.covers.missing, c.info), (2, 1, None));
    let h = lib_row("[RJ01000060] 架空の館 v1.0");
    assert_eq!(h.title, "架空の館（DLsite）");
    let cover = regex::Regex::new(r"^/covers/RJ01000060\.jpg\?v=\S+$").unwrap();
    assert!(cover.is_match(h.cover.as_deref().unwrap()), "{:?}", h.cover);
    assert!(lib_row("[RJ01000061] 包みの話").cover.unwrap_or_default().is_empty());

    // It: Steam の番号がフォルダ名にある作品も、お店から表紙を取る
    let sr = lib_row("Steam 1234560 架空の空");
    let cover = regex::Regex::new(r"^/covers/Steam_1234560\.jpg\?v=\S+$").unwrap();
    assert!(cover.is_match(sr.cover.as_deref().unwrap()), "{:?}", sr.cover);
    assert_eq!(sr.title, "Steam 1234560 架空の空");
    assert!(lib_row("番号のない庭").cover.unwrap_or_default().is_empty());

    // It: 表紙の欄から、取った画像のファイルにたどれる（画面が描く）。ほかの名前はたどらない
    let covers = srv.data.join("covers");
    let file = |p: &str| ludifolio_app::web::resolve_cover_file(&covers, p);
    assert!(file("/covers/RJ01000060.jpg").is_some());
    assert!(file("/covers/Steam_1234560.jpg").is_some());
    assert!(file("/covers/RJ01000061.jpg").is_none());
    assert!(file("/covers/index.json").is_none());
    // HTTP では表紙を出さない
    assert_eq!(srv.send("GET", "/covers/RJ01000060.jpg", None).status, 404);
}

#[test]
#[cfg_attr(not(windows), ignore = "ごみ箱へ送るのは Windows だけ（ほかの OS では消してよいかを聞き返す）")]
fn library_catalog_follows_rename_and_delete() {
    let t = temp_dir("lib-sync");
    let data = t.join("lib-sync");
    let games = t.join("ゲーム-lib-sync");
    let a = games.join("番号のない作品A");
    let old = games.join("架空の冒険4 v1.00 [RJ01000080]");
    let new = games.join("架空の冒険4 v1.10 [RJ01000080]");
    for d in [&a, &old, &new] {
        mkdirs(&[&d.join("www")]);
        write(&d.join("Game.exe"), "x");
    }
    write(&a.join("readme.txt"), "作品番号 RJ01000020 です");
    write(&old.join("www").join("save").join("file1.rpgsave"), "old-save");
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({ "search": {}, "titles": { "RJ01000020": "架空の作品A", "RJ01000080": "架空の冒険4" } }),
    );
    let srv = Srv::start(&data, |x| {
        x.fake_dlsite = true;
        x.no_recycle = true;
    });
    let lib = || srv.read(library::view).items;
    srv.job(library::start_collect);
    let a_key = format!("path:{}", s(&a).to_lowercase());
    srv.write(|app| library::save_note(app, &a_key, "playing", "序盤"));
    srv.write(|app| library::save_note(app, "RJ01000080", "later", ""));
    let rename_a = || {
        srv.job(tools::start_rename_collect);
        srv.job(|app| tools::start_rename_titles(app, ""));
        let r = srv.read(|app| Ok(tools::rename_view(app)));
        let ids: Vec<i32> = r
            .rows
            .iter()
            .filter(|x| x.old_name == "番号のない作品A" && x.state == "ok")
            .map(|x| x.id as i32)
            .collect();
        assert_eq!(ids.len(), 1);
        srv.write(|app| tools::apply_rename(app, &r.generation, &ids))
    };

    // It: 名前を変えると、調べ直さなくてもライブラリが新しい名前・番号になり、印とメモが付いてくる
    let res = rename_a();
    assert_eq!(res.done, 1);
    let l = lib();
    assert_eq!(l.len(), 3);
    assert!(!l.iter().any(|i| i.name == "番号のない作品A"));
    let r = l.iter().find(|i| i.code == "RJ01000020").unwrap();
    assert!(r.name.starts_with("RJ01000020 架空の作品A"), "{}", r.name);
    assert!(r.exists);
    assert_eq!(r.mark, "playing");
    assert_eq!(r.memo, "序盤");

    // It: 戻すと、ライブラリも元の名前に戻り、印とメモも戻る
    let u = srv.write(|app| tools::undo_rename(app, &res.log));
    assert_eq!(u.done, 1);
    let l = lib();
    let r = l.iter().find(|i| i.name == "番号のない作品A").unwrap();
    assert_eq!(r.path, s(&a));
    assert!(r.code.is_empty());
    assert_eq!(r.mark, "playing");
    assert_eq!(r.memo, "序盤");

    // It: 重なった作品を消すと、ライブラリから外れ、セーブを写した残すほうは数え直される
    srv.job(tools::start_dedupe_collect);
    let d = srv.read(|app| Ok(tools::dedupe_view(app, "")));
    let oid = d.groups[0].items.iter().find(|i| i.path == s(&old)).unwrap().id.clone();
    let x = DedupeDelete {
        generation: d.generation.clone(),
        deletes: vec![oid],
        hard: true,
        saves_backup_only: false,
    };
    let j = srv.job(|app| tools::start_dedupe_delete(app, &x));
    assert_eq!((j.done, j.saves_copied), (1, 1));
    let l = lib();
    assert_eq!(l.len(), 2);
    assert!(!l.iter().any(|i| i.path == s(&old)));
    let kept = l.iter().find(|i| i.path == s(&new)).unwrap();
    assert_eq!(kept.saves.as_ref().unwrap().count, 1);
    assert_eq!(kept.mark, "later");

    // It: 目録を書き換えられなくても、名前の変更は失敗にせず、ログに書く
    let cat = data.join("library.json");
    set_readonly(&cat, true);
    let res = rename_a();
    set_readonly(&cat, false);
    assert_eq!(res.done, 1);
    assert!(srv.read_data("error.log").contains("ライブラリの目録を直せませんでした"));
}

/// 名前を変えた・重なった作品を消したことが、更新の一覧と重なった作品の一覧にも伝わる
#[test]
fn every_list_follows_rename_and_delete() {
    use ludifolio_app::updates;
    let t = temp_dir("follow-all");
    let data = t.join("follow-all");
    let games = t.join("ゲーム-follow");
    let old = games.join("架空の冒険2 v1.02 [RJ01000030]");
    let new = games.join("架空の冒険2 v1.10 [RJ01000030]");
    for d in [&old, &new] {
        write(&d.join("Game.exe"), "x");
    }
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(&data, &json!({ "search": {}, "titles": { "RJ01000030": "架空の冒険2" } }));
    let srv = Srv::start(&data, |a| {
        a.fake_dlsite = true;
        a.no_recycle = true;
    });
    let owned_path = || srv.read(|app| Ok(updates::read_now(app).unwrap().owned[0].path.clone()));
    srv.job(updates::start_check);
    srv.job(tools::start_dedupe_collect);
    // 同じ番号の 2 つのどちらになるかは、フォルダの並び（OS による）で決まる
    let kept = if owned_path() == s(&old) { &new } else { &old };

    // It: フォルダ名の版を直すと、重なった作品の組も新しい場所になる（組から外れない）
    let r = srv.write(|app| updates::rename_version(app, "RJ01000030", "v1.03"));
    let moved = games.join(&r.new_name);
    let d = srv.read(|app| Ok(tools::dedupe_view(app, "")));
    assert_eq!(d.groups.len(), 1);
    let item = d.groups[0].items.iter().find(|i| i.path == s(&moved)).expect("新しい場所の品");
    assert_eq!(owned_path(), s(&moved));

    // It: 重なった作品で消すと、更新の一覧は残したほうの場所になり、消した名前の「元に戻す」は出ない
    let x = DedupeDelete {
        generation: d.generation.clone(),
        deletes: vec![item.id.clone()],
        hard: true,
        saves_backup_only: false,
    };
    assert_eq!(srv.job(|app| tools::start_dedupe_delete(app, &x)).done, 1);
    assert!(!moved.exists());
    assert_eq!(owned_path(), s(kept));
    assert!(srv.read(|app| Ok(updates::read_now(app).unwrap().logs.is_empty())));
}

#[test]
fn library_notes_launch_and_finished_job() {
    let t = temp_dir("typed-library");
    let data = t.join("data");
    let games = t.join("ゲーム-typed");
    let house = games.join("[RJ01000070] 架空の塔 v1.0");
    let garden = games.join("番号のない畑");
    mkdirs(&[&house, &garden]);
    write(&house.join("Game.exe"), "x");
    write(&garden.join("Game.exe"), "x");
    write(&garden.join("Config.exe"), "x");
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |a| a.fake_launch = true);

    // It: 集め直す処理の結果を型で読める
    let (id, j) = srv.job_view(library::start_collect);
    assert_eq!(id.result(&j).unwrap().count, 2);
    assert_eq!(j.result["count"], 2);

    // It: 印とメモを書き、知らない作品は断る
    srv.write(|app| library::save_note(app, "RJ01000070", "later", "途中"));
    let h = srv.read(library::view).items.into_iter().find(|i| i.code == "RJ01000070").unwrap();
    assert_eq!((h.mark.as_str(), h.memo.as_str()), ("later", "途中"));
    assert_eq!(
        srv.refused(|app| library::save_note(app, "RJ09999999", "", "")),
        "その作品はライブラリにありません。集め直してください。"
    );

    // It: 選んで起動すると、起動した exe を返す
    let l = srv.write(|app| library::launch(app, &s(&garden), "Game.exe"));
    assert_eq!(l, Launch::Started { exe: "Game.exe".into() });
    assert!(srv.read_data("fake-launch.txt").contains(&s(&garden.join("Game.exe"))));

    // It: 終わった処理に「やめる」を頼んでも、何もしない（処理はあるので true）
    assert!(srv.read(|app| ludifolio_app::server::job_cancel(app, &id)));
}

fn set_readonly(p: &std::path::Path, on: bool) {
    let mut perm = std::fs::metadata(p).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(on);
    std::fs::set_permissions(p, perm).unwrap();
}
