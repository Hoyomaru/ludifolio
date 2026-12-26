// フォルダ名をそろえる・重なった作品の振る舞い（前は tests/owned-web-server-folders.Tests.ps1）。画面と同じ型のある操作（tools::…）で呼ぶ。
// Pester の Describe 1 つを #[test] 1 つにし、It は順に「// It: …」の区切りで書く（前の It の結果を次が使う）。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::bookmark_tools::{self, BulkAdd};
use ludifolio_app::check::WriteResult;
use ludifolio_app::tools::{self, DedupeDelete, DedupeGroupView, DedupeView, RenameRowView, RenameView};
use serde_json::{Value, json};
use std::path::Path;

/// 一覧の中の、元の名前がその名前の行（Get-RenRow）
fn ren_row<'a>(r: &'a RenameView, name: &str) -> &'a RenameRowView {
    r.rows.iter().find(|x| x.old_name == name).unwrap()
}

/// games の中の、名前がその頭のフォルダの数（Get-ChildItem -Directory | Where-Object Name -like '頭*'）
fn dirs_like(games: &Path, prefix: &str) -> usize {
    std::fs::read_dir(games)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir() && e.file_name().to_string_lossy().starts_with(prefix))
        .count()
}

fn ok_ids(r: &RenameView) -> Vec<i32> {
    r.rows.iter().filter(|x| x.state == "ok").map(|x| x.id as i32).collect()
}

fn count_state(r: &RenameView, state: &str) -> usize {
    r.rows.iter().filter(|x| x.state == state).count()
}

fn games_with_exe(games: &Path, names: &[&str]) {
    for n in names {
        write(&games.join(n).join("Game.exe"), "x");
    }
}

fn rename_list(srv: &Srv) -> RenameView {
    srv.read(|app| Ok(tools::rename_view(app)))
}

fn dedupe_list(srv: &Srv, code: &str) -> DedupeView {
    srv.read(|app| Ok(tools::dedupe_view(app, code)))
}

fn id_of(g: &DedupeGroupView, p: &Path) -> String {
    g.items.iter().find(|i| i.path == s(p)).unwrap().id.clone()
}

/// 消す（ごみ箱が使えないものも消す）
fn delete(generation: &str, deletes: Vec<String>, saves_backup_only: bool) -> DedupeDelete {
    DedupeDelete {
        generation: generation.to_string(),
        deletes,
        hard: true,
        saves_backup_only,
    }
}

#[test]
fn rename_api() {
    let t = temp_dir("ren");
    let data = t.join("ren");
    let games = t.join("ゲーム6");
    let (a, c) = (games.join("番号のない作品A"), games.join("消える作品C"));
    games_with_exe(
        &games,
        &[
            "番号のない作品A",
            "名前だけの作品B",
            "消える作品C",
            "Steam 1234560 架空の空",
            "FANZA d_123456 架空の島",
            "Fantia 123456 架空の絵",
        ],
    );
    write(&a.join("readme.txt"), "作品番号 RJ01000020 です");
    write(&c.join("readme.txt"), "作品番号 RJ01000022 です");
    write(&games.join("名前だけの作品B").join("SakuhinB.exe"), "x");
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({
            "search": { "名前だけの作品B": [{ "code": "RJ01000021", "title": "名前だけの作品B" }] },
            "titles": { "RJ01000020": "架空の作品A", "RJ01000021": "架空の作品B", "RJ01000022": "架空の作品C" }
        }),
    );
    let srv = Srv::start(&data, |x| x.fake_dlsite = true);
    let list = || rename_list(&srv);
    let titles = |code: &str| srv.job(|app| tools::start_rename_titles(app, code));

    // It: 対象を集めると、中に番号がある作品と、番号のない作品に分かれる
    assert_eq!(srv.job(tools::start_rename_collect).search_terms, 1);
    let r = list();
    assert_eq!(ren_row(&r, "番号のない作品A").code, "RJ01000020");
    assert_eq!(ren_row(&r, "名前だけの作品B").state, "nocode");

    // It: 名前の頭にお店の番号（Steam・FANZA など）があるフォルダは、番号があるので対象にしない（検索もしない）
    assert!(
        !r.rows
            .iter()
            .any(|x| ["Steam ", "FANZA ", "Fantia "].iter().any(|p| x.old_name.starts_with(p)))
    );

    // It: 番号を入れられる行には、調べるための手がかり（フォルダ名・exe の名前。Game は除く）が付く
    let r = list();
    let w = &ren_row(&r, "名前だけの作品B").words;
    let kinds: Vec<String> = w.iter().map(|x| format!("{}={}", x.kind, x.text)).collect();
    assert_eq!(kinds.join("|"), "フォルダ名=名前だけの作品B|exe=SakuhinB");
    assert_eq!(w[0].term, "名前だけの作品B");

    // It: DLsite で検索すると候補が付き、作品名を取ると変えられるになる
    assert_eq!(srv.job(|app| tools::start_rename_search(app).map(|(id, _)| id)).searched, 1);
    let r = list();
    assert!(ren_row(&r, "名前だけの作品B").choices.iter().any(|c| c.code == "RJ01000021"));
    titles("");
    let r = list();
    let a2 = ren_row(&r, "番号のない作品A");
    assert_eq!(a2.state, "ok");
    assert!(a2.new_name.starts_with("RJ01000020 架空の作品A"));

    // It: 番号を入れると、作品名は裏の処理でその番号だけ取り、その作品も変えられるになる。番号でなければ断る
    let r = list();
    let bid = ren_row(&r, "名前だけの作品B").id;
    srv.refused(|app| tools::set_rename_code(app, bid, &r.generation, "なにか"));
    let set_code = |text: &str| {
        let generation = list().generation;
        srv.write(|app| tools::set_rename_code(app, bid, &generation, text))
    };
    let r = set_code("RJ01000021");
    // 番号を入れた要求の中では作品名を取らない（取るまで画面全体が止まるため）
    assert!(r.fetch_title);
    assert_eq!(r.code, "RJ01000021");
    assert_eq!(ren_row(&r.list, "名前だけの作品B").state, "notitle");
    let j = titles("RJ01000021");
    assert_eq!((j.fetched, j.failed), (1, 0));
    assert_eq!(ren_row(&list(), "名前だけの作品B").state, "ok");
    // もう作品名があれば、取りに行かない
    let r2 = set_code("RJ01000021");
    assert!(!r2.fetch_title);
    assert_eq!(ren_row(&r2.list, "名前だけの作品B").state, "ok");

    // It: 作品名を取る処理に、一覧にない番号を送っても、取りに行かない
    let j = titles("RJ09999999");
    assert_eq!((j.fetched, j.failed), (0, 0));

    // It: 選んだ行がなければ断り、どれも変えない
    let r = list();
    srv.refused(|app| tools::apply_rename(app, &r.generation, &[]));
    assert_eq!(ok_ids(&list()).len(), ok_ids(&r).len());
    assert_eq!(dirs_like(&games, "RJ01000020"), 0);

    // It: 名前を変えると変わり、元のフォルダが消えていた行だけ飛ばし、記録で戻せる
    let r = list();
    std::fs::remove_dir_all(&c).unwrap();
    let res = srv.write(|app| tools::apply_rename(app, &r.generation, &ok_ids(&r)));
    assert_eq!(res.done, 2);
    assert_eq!(res.failed.len(), 1);
    assert!(!a.exists());
    assert_eq!(dirs_like(&games, "RJ01000020"), 1);
    let u = srv.write(|app| tools::undo_rename(app, &res.log));
    assert_eq!(u.done, 2);
    assert!(a.exists());
    assert_eq!(list().logs.len(), 1);
}

#[test]
fn rename_search_gives_up_after_three_failures() {
    let t = temp_dir("ren2");
    let data = t.join("ren2");
    let games = t.join("ゲーム7");
    games_with_exe(&games, &["作品一", "作品二", "作品三", "作品四"]);
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({ "search": { "作品一": "fail", "作品二": "fail", "作品三": "fail", "作品四": "fail" }, "titles": {} }),
    );
    let srv = Srv::start(&data, |x| x.fake_dlsite = true);

    // It: 3 回続けて失敗したら止める
    srv.job(tools::start_rename_collect);
    let j = srv.job(|app| tools::start_rename_search(app).map(|(id, _)| id));
    assert!(j.gave_up, "{j:?}");
    assert_eq!(j.searched, 3);
}

#[test]
fn dedupe_api() {
    let t = temp_dir("dd");
    let data = t.join("dd");
    let games = t.join("ゲーム8");
    let (old, new) = (
        games.join("架空の冒険2 v1.02 [RJ01000030]"),
        games.join("架空の冒険2 v1.10 [RJ01000030]"),
    );
    games_with_exe(
        &games,
        &[
            "架空の冒険2 v1.02 [RJ01000030]",
            "架空の冒険2 v1.10 [RJ01000030]",
            "別の作品 [RJ01000031]",
        ],
    );
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |x| x.no_recycle = true);
    let item = |g: &DedupeGroupView, p: &Path| g.items.iter().find(|i| i.path == s(p)).unwrap().clone();

    // It: 同じ番号の 2 つが 1 組になり、新しい版を残す提案になる
    srv.job(tools::start_dedupe_collect);
    let d = dedupe_list(&srv, "");
    assert_eq!(d.groups.len(), 1);
    assert!(item(&d.groups[0], &old).delete);
    assert!(!item(&d.groups[0], &new).delete);

    // It: code で 1 作品の組だけに絞れる
    assert_eq!(dedupe_list(&srv, "RJ01000031").groups.len(), 0);
    assert_eq!(dedupe_list(&srv, "RJ01000030").groups.len(), 1);

    // It: 組の全部を選ぶと断る
    let d = dedupe_list(&srv, "");
    let all: Vec<String> = d.groups[0].items.iter().map(|x| x.id.clone()).collect();
    let x = delete(&d.generation, all, true);
    srv.refused(|app| tools::start_dedupe_delete(app, &x));
    assert!(old.exists());

    // It: 古い方を消すと消え、新しい方は残る
    let d = dedupe_list(&srv, "");
    let x = delete(&d.generation, vec![id_of(&d.groups[0], &old)], true);
    assert_eq!(srv.job(|app| tools::start_dedupe_delete(app, &x)).done, 1);
    assert!(!old.exists());
    assert!(new.exists());
    assert_eq!(dedupe_list(&srv, "").groups.len(), 0);
}

#[test]
#[cfg_attr(not(windows), ignore = "ごみ箱へ送るのは Windows だけ（ほかの OS では消してよいかを聞き返す）")]
fn dedupe_keeps_saves() {
    let t = temp_dir("dd-save");
    let data = t.join("dd-save");
    let games = t.join("ゲーム-save");
    let (old, new) = (
        games.join("架空の冒険3 v1.00 [RJ01000050]"),
        games.join("架空の冒険3 v1.10 [RJ01000050]"),
    );
    for d in [&old, &new] {
        mkdirs(&[&d.join("www")]);
        write(&d.join("Game.exe"), "x");
    }
    write(&old.join("www").join("save").join("file1.rpgsave"), "old-save");
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |x| x.no_recycle = true);

    // It: 探すと、セーブのあるものに数が付く（ないものは None）
    srv.job(tools::start_dedupe_collect);
    let d = dedupe_list(&srv, "");
    let g = &d.groups[0];
    let o = g.items.iter().find(|i| i.path == s(&old)).unwrap();
    let sv = o.saves.as_ref().unwrap();
    assert_eq!((sv.count, sv.bytes, sv.too_big), (1, 8, false));
    assert!(regex::Regex::new(r"^\d{4}-\d{2}-\d{2}T").unwrap().is_match(&sv.latest));
    assert!(g.items.iter().find(|i| i.path == s(&new)).unwrap().saves.is_none());

    // It: 退避先の外のフォルダは開かない
    let outside = t.join("退避先の外");
    mkdirs(&[&outside]);
    srv.refused(|app| tools::open_save_backups(app, &s(&outside)));

    // It: 消すと、退避してから残すほうへ写し、結果に数と退避先が出る
    let x = delete(&d.generation, vec![o.id.clone()], false);
    let res = srv.job(|app| tools::start_dedupe_delete(app, &x));
    assert_eq!((res.done, res.saves_backed_up, res.saves_copied), (1, 1, 1));
    assert!(res.save_backup_dir.contains(&s(&data.join("save-backups"))), "{res:?}");
    assert_eq!(
        std::fs::read_to_string(new.join("www").join("save").join("file1.rpgsave")).unwrap(),
        "old-save"
    );
    assert_eq!(count_files(&data.join("save-backups"), "file1.rpgsave"), 1);
}

/// フォルダの中（下も全部）の、その名前のファイルの数
fn count_files(dir: &Path, name: &str) -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap().filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            n += count_files(&p, name);
        } else if e.file_name().to_string_lossy() == name {
            n += 1;
        }
    }
    n
}

#[test]
fn jobs_finish_without_polling() {
    let t = temp_dir("fin");
    let data = t.join("fin");
    let games = t.join("ゲーム-fin");
    games_with_exe(&games, &["架空の冒険2 v1.02 [RJ01000040]", "架空の冒険2 v1.10 [RJ01000040]"]);
    new_updates_data(&data, &[&games]);
    let srv = Srv::start_watching(&data, |x| x.no_recycle = true);

    // It: 処理を始めたあと様子を聞かなくても、終われば一覧ができている（途中で画面を読み直したとき）
    srv.write(tools::start_dedupe_collect);
    assert!(wait_until(30, || dedupe_list(&srv, "").groups.len() == 1));

    // It: 処理が動いていなければ、窓を閉じるとすぐ終わる
    assert!(!srv.app.jobs.is_busy());
    srv.app.life().running = false;
    assert!(srv.wait_exit(15));
}

#[test]
fn review_stage3_findings() {
    let t = temp_dir("rv3");
    let data = t.join("rv3");
    let games = t.join("ゲーム10");
    let old = games.join("架空の冒険2 v1.02 [RJ01000030]");
    let a = games.join("番号のない作品A");
    games_with_exe(
        &games,
        &[
            "架空の冒険2 v1.02 [RJ01000030]",
            "架空の冒険2 v1.10 [RJ01000030]",
            "番号のない作品A",
        ],
    );
    write(&a.join("readme.txt"), "作品番号 RJ01000020 です");
    let bm1 = t.join("rv3a").join("Bookmarks");
    let bm2 = t.join("rv3b").join("Bookmarks");
    new_test_bookmarks(&bm1, false);
    new_test_bookmarks(&bm2, false);
    new_check_data(&data, &bm1, &[&games], false);
    let sp = data.join("settings.json");
    let mut o: Value = serde_json::from_str(&std::fs::read_to_string(&sp).unwrap()).unwrap();
    o["Sources"] = json!([s(&bm1), s(&bm2)]);
    write(&sp, &o.to_string());
    write_fake_dlsite(&data, &json!({ "search": {}, "titles": { "RJ01000020": "架空の作品A" } }));
    let srv = Srv::start(&data, |x| {
        x.skip_browser_check = true;
        x.fake_dlsite = true;
        x.no_recycle = true;
    });

    // It: 重なった作品：古い一覧（世代が違う）のまま消そうとすると断る
    srv.job(tools::start_dedupe_collect);
    let d = dedupe_list(&srv, "");
    let oid = id_of(&d.groups[0], &old);
    let x = delete("old", vec![oid.clone()], true);
    srv.refused(|app| tools::start_dedupe_delete(app, &x));
    srv.job(tools::start_dedupe_collect);
    let x = delete(&d.generation, vec![oid], true);
    srv.refused(|app| tools::start_dedupe_delete(app, &x));
    assert!(old.exists());

    // It: フォルダ名：古い一覧のまま名前を変えようとすると断る
    srv.job(tools::start_rename_collect);
    let r = rename_list(&srv);
    srv.job(tools::start_rename_collect);
    srv.refused(|app| tools::apply_rename(app, &r.generation, &[0]));
    srv.refused(|app| tools::set_rename_code(app, 0, &r.generation, "RJ01000020"));
    assert!(a.exists());

    // It: まとめて追加：ブックマークが 2 つあっても、選んだ書き込み先で下見できる
    let b = BulkAdd {
        text: "https://www.dlsite.com/maniax/work/=/product_id/RJ01000041.html".into(),
        fetch_titles: false,
        skip_owned: false,
        target: s(&bm2),
    };
    let p = srv.job(|app| bookmark_tools::start_bulk_preview(app, &b));
    let x = srv.write(|app| bookmark_tools::bulk_apply(app, &p.plan_id));
    assert!(matches!(&x[0], WriteResult::Done { file, .. } if *file == s(&bm2)), "{x:?}");
    assert!(std::fs::read_to_string(&bm2).unwrap().contains("RJ01000041"));
    assert!(!std::fs::read_to_string(&bm1).unwrap().contains("RJ01000041"));
}

#[test]
fn rename_refusals_and_code_set() {
    let t = temp_dir("typed-rename");
    let data = t.join("data");
    let games = t.join("ゲーム-typed-rename");
    let a = games.join("番号のない作品A");
    write(&a.join("Game.exe"), "x");
    write(&a.join("readme.txt"), "作品番号 RJ01000020 です");
    write(&games.join("名前だけの作品B").join("Game.exe"), "x");
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({
            "search": { "名前だけの作品B": [{ "code": "RJ01000021", "title": "名前だけの作品B" }] },
            "titles": { "RJ01000020": "架空の作品A", "RJ01000021": "架空の作品B" }
        }),
    );
    let srv = Srv::start(&data, |x| x.fake_dlsite = true);

    // It: 検索する処理は、検索する言葉の数も返す。作品名を取ると「変えられる」になる
    srv.job(tools::start_rename_collect);
    let (id, terms) = srv.write(tools::start_rename_search);
    assert_eq!(terms, 1);
    let r = id.result(&srv.wait_job(&id)).unwrap();
    assert_eq!((r.searched, r.gave_up), (1, false));
    assert_eq!(srv.job(|app| tools::start_rename_titles(app, "")).failed, 0);
    let v = rename_list(&srv);
    assert_eq!(ren_row(&v, "番号のない作品A").state_text, Some("変えられる"));

    // It: 番号を入れると、お店の作品でないこと・作品名をまだ取っていないことを返す
    let b = ren_row(&v, "名前だけの作品B").id;
    let r = srv.write(|app| tools::set_rename_code(app, b, &v.generation, "RJ01000021"));
    assert_eq!(
        (r.code.as_str(), r.fetch_title, r.need_title, r.store.as_str()),
        ("RJ01000021", true, false, "")
    );

    // It: 古い世代・ない行は断る
    assert!(
        srv.refused(|app| tools::set_rename_code(app, b, "古い", "RJ01000021"))
            .starts_with("一覧が古くなっています")
    );
    assert_eq!(
        srv.refused(|app| tools::set_rename_code(app, 99, &v.generation, "RJ01000021")),
        "その行はもうありません。「集め直す」からやり直してください。"
    );

    // It: 名前を変えると、失敗がなければ failed は空
    srv.job(|app| tools::start_rename_titles(app, "RJ01000021"));
    let v = rename_list(&srv);
    let r = srv.write(|app| tools::apply_rename(app, &v.generation, &ok_ids(&v)));
    assert_eq!((r.done, r.failed.len()), (2, 0));
}

#[test]
fn dedupe_code_filter_and_generation() {
    let t = temp_dir("typed-dedupe");
    let data = t.join("data");
    let games = t.join("ゲーム-typed-dedupe");
    let old = games.join("架空の冒険2 v1.02 [RJ01000030]");
    games_with_exe(
        &games,
        &[
            "架空の冒険2 v1.02 [RJ01000030]",
            "架空の冒険2 v1.10 [RJ01000030]",
            "別の作品 [RJ01000031]",
        ],
    );
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |x| x.no_recycle = true);

    // It: 探す処理は組の数を返す。code は前後の空白と大文字小文字を気にしない
    assert_eq!(srv.job(tools::start_dedupe_collect).groups, 1);
    assert_eq!(dedupe_list(&srv, " rj01000030 ").groups.len(), 1);

    // It: 組の全部は理由を返して断る
    let v = dedupe_list(&srv, "");
    let all = delete(&v.generation, v.groups[0].items.iter().map(|i| i.id.clone()).collect(), false);
    assert!(srv.refused(|app| tools::start_dedupe_delete(app, &all)).contains("1 つは残します"));

    // It: 消したあとは世代が変わり、同じ一覧のままでは断る
    let one = delete(&v.generation, vec![id_of(&v.groups[0], &old)], false);
    let d = srv.job(|app| tools::start_dedupe_delete(app, &one));
    assert_eq!((d.done, d.failed.len()), (1, 0));
    assert!(
        srv.refused(|app| tools::start_dedupe_delete(app, &one))
            .starts_with("一覧が古くなっています")
    );
}

#[test]
fn rename_failed_midway_keeps_rows() {
    let t = temp_dir("ren-fail");
    let data = t.join("ren-fail");
    let games = t.join("ゲーム-ren-fail");
    let a = games.join("番号のない作品A");
    games_with_exe(&games, &["番号のない作品A", "番号のない作品B"]);
    write(&a.join("readme.txt"), "作品番号 RJ01000020 です");
    write(&games.join("番号のない作品B").join("readme.txt"), "作品番号 RJ01000021 です");
    new_updates_data(&data, &[&games]);
    write_fake_dlsite(
        &data,
        &json!({ "search": {}, "titles": { "RJ01000020": "架空の作品A", "RJ01000021": "架空の作品B" } }),
    );
    let srv = Srv::start(&data, |x| x.fake_dlsite = true);
    srv.job(tools::start_rename_collect);
    srv.job(|app| tools::start_rename_titles(app, ""));

    // It: 記録を書けずに失敗しても、選ばなかった行は「変えられる」のまま残る
    // 記録のフォルダの場所にファイルを置いて、書けなくする
    write(&data.join("rename-logs"), "x");
    let r = rename_list(&srv);
    let id = ren_row(&r, "番号のない作品A").id as i32;
    assert!(
        ludifolio_app::server::run(&srv.app, "名前を変える", true, |app| tools::apply_rename(
            app,
            &r.generation,
            &[id]
        ))
        .is_err()
    );
    assert!(a.exists());
    let after = rename_list(&srv);
    assert_eq!(count_state(&after, "ok"), 2);
    assert_eq!(count_state(&after, "skip"), 0);

    // It: 直せば、もう一度変えられる
    std::fs::remove_file(data.join("rename-logs")).unwrap();
    let r = rename_list(&srv);
    assert_eq!(srv.write(|app| tools::apply_rename(app, &r.generation, &ok_ids(&r))).done, 2);
}
