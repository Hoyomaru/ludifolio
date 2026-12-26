// 「更新」の新しい版を取り込む振る舞い（前は tests/owned-web-server-import.Tests.ps1）。画面と同じ型のある操作（import::…）で呼ぶ。
// Pester の Describe 1 つを #[test] 1 つにし、It は順に「// It: …」の区切りで書く（前の It の結果を次が使う）。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::import::{self, ImportChoice, Imported, NewVersion, NewVersionPreview, Password};
use ludifolio_app::jobs::{JobId, JobState};
use ludifolio_app::library::{self, Launch};
use ludifolio_app::server::{ApiError, App};
use ludifolio_app::updates;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};

/// ファイルを置く（名前の区切りは /）
fn new_tree(dir: &Path, files: &[(&str, &str)]) {
    for (k, v) in files {
        write(&dir.join(k), v);
    }
}

/// zip を作る（New-ImportZip。名前は UTF-8）
fn new_zip(path: &Path, files: &[(&str, &str)]) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opt = zip::write::SimpleFileOptions::default();
    for (k, v) in files {
        z.start_file(*k, opt).unwrap();
        z.write_all(v.as_bytes()).unwrap();
    }
    z.finish().unwrap();
    path.to_path_buf()
}

struct Case {
    srv: Srv,
    base: PathBuf,
    games: PathBuf,
    old: PathBuf,
    new: PathBuf,
}

/// 持っている作品 1 つ（セーブあり）・AS の結果（新しい版あり）まで用意する（Start-ImportServer）。library でライブラリ（印とメモ）も
fn start_import(name: &str, library: bool, args: impl FnOnce(&mut ludifolio_app::args::Args)) -> Case {
    let base = temp_dir(name);
    let data = base.join("data");
    let games = base.join("Games");
    let old = games.join("RJ01000080 かくうのげーむ v1.00");
    new_tree(&old, &[("Game.exe", "old"), ("www/save/file1.rpgsave", "old-save")]);
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |a| {
        a.no_recycle = true;
        args(a);
    });
    if library {
        srv.job(library::start_collect);
        srv.write(|app| library::save_note(app, "RJ01000080", "playing", "二章まで"));
    }
    srv.job(updates::start_check);
    srv.api(
        "POST",
        "/api/as-results",
        Some(&json!({ "head": head(), "rows": [row("RJ01000080", "v1.10", "v1.00", "新しい版あり")], "done": true })),
    );
    let new = games.join("RJ01000080 かくうのげーむ v1.10");
    Case {
        srv,
        base,
        games,
        old,
        new,
    }
}

fn nv(code: &str, source: &str, version: &str) -> NewVersion {
    NewVersion {
        code: code.into(),
        source: source.into(),
        version: version.into(),
        ..Default::default()
    }
}

fn preview(srv: &Srv, source: &Path, version: &str) -> Result<NewVersionPreview, String> {
    ludifolio_app::server::run(&srv.app, "下見", true, |app| {
        import::preview_new_version(app, &nv("RJ01000080", &s(source), version))
    })
}

/// 取り込みを始める（recycle_old：古い版をごみ箱へ。アーカイブは残す）
fn start(source: &str, version: &str, recycle_old: bool) -> impl FnOnce(&App) -> Result<JobId<Imported>, ApiError> {
    let n = nv("RJ01000080", source, version);
    move |app| {
        import::start_new_version(
            app,
            &n,
            ImportChoice {
                recycle_old,
                ..Default::default()
            },
        )
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "ごみ箱へ送るのは Windows だけ（ほかの OS では消してよいかを聞き返す）")]
fn import_archive_and_recycle_old() {
    let c = start_import("import-a", false, |_| {});
    let srv = &c.srv;
    let zip = new_zip(
        &c.base.join("dl").join("RJ01000080 v1.10.zip"),
        &[("かくうのげーむ/Game.exe", "new"), ("かくうのげーむ/www/img.png", "p")],
    );

    // It: 下見で、新しい名前・古い版のセーブ・ごみ箱が使えるかがわかる
    let p = preview(srv, &zip, "v1.10").unwrap();
    assert_eq!(p.old_name, "RJ01000080 かくうのげーむ v1.00");
    assert_eq!(p.new_name, "RJ01000080 かくうのげーむ v1.10");
    assert!(p.source_is_archive);
    assert_eq!(p.source_name, "RJ01000080 v1.10.zip");
    assert_eq!(p.old_saves.unwrap().count, 1);
    assert!(p.old_can_recycle);

    // It: 下見：読めない版・知らない作品・ないファイルは理由を返す
    let e = preview(srv, &zip, "あ").unwrap_err();
    assert!(e.contains("読めない"), "{e}");
    srv.refused(|app| import::preview_new_version(app, &nv("RJ09999999", &s(&zip), "1.1")));
    let e = preview(srv, &c.base.join("nai.zip"), "1.1").unwrap_err();
    assert!(e.contains("見つかりません"), "{e}");

    // It: 取り込むと、新しい版を置いてセーブを写し、古い版を消す
    let res = srv.job(start(&s(&zip), "v1.10", true));
    assert_eq!(res.new_name, "RJ01000080 かくうのげーむ v1.10");
    assert!(res.old_removed);
    assert_eq!(res.saves_copied, 1);
    assert_eq!(res.saves_backed_up, 1);
    assert!(!res.save_backup_dir.is_empty());
    assert_eq!(std::fs::read_to_string(c.new.join("Game.exe")).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(c.new.join("www/save/file1.rpgsave")).unwrap(), "old-save");
    assert!(!c.old.exists());
    assert!(zip.exists());

    // It: 「更新」の行は新しい版の場所で「直した」になる
    let u = srv.read(updates::view);
    let r = u.rows.iter().find(|r| r.code == "RJ01000080").unwrap();
    assert_eq!(r.path, s(&c.new));
    assert!(r.fixed);

    // It: 取り込んだあとは新しい版が「今の版」になり、同じ版ではもう取り込めない
    let e = preview(srv, &zip, "v1.10").unwrap_err();
    assert!(e.contains("古い版と同じ名前"), "{e}");
    let p = preview(srv, &zip, "v1.20").unwrap();
    assert_eq!(p.old_name, "RJ01000080 かくうのげーむ v1.10");
}

#[test]
#[cfg_attr(not(windows), ignore = "ごみ箱へ送るのは Windows だけ（ほかの OS では消してよいかを聞き返す）")]
fn import_moves_library_row() {
    let c = start_import("import-d", true, |_| {});
    let srv = &c.srv;
    let zip = new_zip(
        &c.base.join("dl").join("RJ01000080 v1.10.zip"),
        &[("かくうのげーむ/Game.exe", "new")],
    );

    // It: ライブラリの行は新しい版へ移り、印とメモが付いてきて、セーブを数え直す
    srv.job(start(&s(&zip), "v1.10", true));
    let items = srv.read(library::view).items;
    let rows: Vec<_> = items.iter().filter(|x| x.code == "RJ01000080").collect();
    assert_eq!(rows.len(), 1);
    let it = rows[0];
    assert_eq!(it.path, s(&c.new));
    assert!(it.exists);
    assert_eq!(it.version, "1.10");
    assert_eq!(it.mark, "playing");
    assert_eq!(it.memo, "二章まで");
    assert_eq!(it.saves.as_ref().unwrap().count, 1);
}

#[test]
#[cfg_attr(not(windows), ignore = "ごみ箱へ送るのは Windows だけ（ほかの OS では消してよいかを聞き返す）")]
fn import_folder_and_keep_old() {
    let c = start_import("import-b", false, |_| {});
    let srv = &c.srv;
    let folder = c.base.join("dl").join("展開した");
    new_tree(&folder, &[("Game.exe", "new")]);

    // It: 古い版を残して取り込むと、セーブを写すだけで古い版はそのまま
    let res = srv.job(start(&s(&folder), "1.10", false));
    assert!(!res.old_removed);
    assert_eq!(res.old_mode, "keep");
    assert_eq!(res.saves_copied, 1);
    assert!(c.old.exists());
    assert!(!folder.exists());
    assert_eq!(std::fs::read_to_string(c.new.join("www/save/file1.rpgsave")).unwrap(), "old-save");

    // It: ゲームのないアーカイブは failed で理由、古い版はそのまま
    let zip = new_zip(&c.base.join("dl").join("patch.zip"), &[("patch/readme.txt", "x")]);
    // 古い版（残したもの）をもう一度、別の版で取り込もうとする
    srv.job(updates::start_check);
    let (_, j) = srv.job_view(start(&s(&zip), "1.20", true));
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    assert!(j.error.contains("ゲームが見つかりません"), "{j:?}");
    let left = std::fs::read_dir(&c.games)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(".gpt-import-"))
        .count();
    assert_eq!(left, 0);

    // It: 取り込むものを選ばなければ断る
    srv.refused(start("", "1.2", true));
}

#[test]
#[cfg_attr(not(windows), ignore = "遊んでいる作り物を cmd と ping で起動する（Windows だけ）")]
fn import_refused_while_playing_old() {
    let c = start_import("import-c", true, |a| {
        a.fake_launch = true;
        a.fake_play_seconds = 5;
        a.play_poll_seconds = 1;
    });
    let srv = &c.srv;
    let zip = new_zip(&c.base.join("dl").join("new.zip"), &[("a/Game.exe", "new")]);

    // It: 遊んでいる間は、下見も取り込みも理由を返して断る
    let l = srv.write(|app| library::launch(app, &s(&c.old), ""));
    assert!(matches!(l, Launch::Started { .. }));
    let e = preview(srv, &zip, "1.10").unwrap_err();
    assert!(e.contains("遊んでいる途中"), "{e}");
    srv.refused(start(&s(&zip), "1.10", true));
    assert!(!c.new.exists());
}

/// 古い版を消したあとで links.json を書けなくても、取り込みは済んだことになり、更新の一覧とライブラリは新しい版になる
#[cfg(windows)]
#[test]
fn import_finishes_when_links_are_unwritable() {
    let c = start_import("import-links", true, |_| {});
    let zip = new_zip(&c.base.join("dl").join("a.zip"), &[("g/Game.exe", "new")]);
    let links = c.base.join("data").join("links.json");
    write(&links, r#"{"same":{},"diff":{}}"#);
    let mut m = std::fs::metadata(&links).unwrap().permissions();
    m.set_readonly(true);
    std::fs::set_permissions(&links, m).unwrap();

    let r = c.srv.job(start(&s(&zip), "v1.10", true));
    assert!(r.old_removed && !c.old.exists() && c.new.exists());
    assert!(r.notes.iter().any(|n| n.contains("links.json")), "{:?}", r.notes);
    assert_eq!(c.srv.read(updates::view).rows[0].path, s(&c.new));
    let items = c.srv.read(library::view).items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "RJ01000080 かくうのげーむ v1.10");
    assert_eq!(items[0].memo, "二章まで");
}

/// 記録の置き場に書けないなら、新しい版を置く前に止まる（直してからやり直せる）
#[test]
#[cfg_attr(not(windows), ignore = "ごみ箱へ送るのは Windows だけ（ほかの OS では消してよいかを聞き返す）")]
fn import_stops_before_placing_when_log_is_unwritable() {
    let c = start_import("import-log", false, |_| {});
    let zip = new_zip(&c.base.join("dl").join("a.zip"), &[("g/Game.exe", "new")]);
    // フォルダのはずの所にファイルがある
    let logs = c.base.join("data").join("rename-logs");
    write(&logs, "x");
    let (_, v) = c.srv.job_view(start(&s(&zip), "v1.10", true));
    assert_eq!(v.state, JobState::Failed);
    assert!(v.error.contains("始めませんでした"), "{}", v.error);
    assert!(c.old.exists() && !c.new.exists());

    std::fs::remove_file(&logs).unwrap();
    assert!(c.srv.job(start(&s(&zip), "v1.10", true)).old_removed);
    assert!(c.new.exists());
}

/// 新しく手に入れた作品：番号・作品名・版の名前でゲームフォルダに置き、ライブラリと照らし合わせにも出る
#[test]
#[cfg_attr(not(windows), ignore = "ごみ箱へ送れる場所かを見るのは Windows だけ")]
fn new_work_is_placed_and_listed() {
    use ludifolio_app::import::{NewWork, NewWorkChoice};
    let t = temp_dir("new-work");
    let data = t.join("new-work");
    let games = t.join("ゲーム-new-work");
    let bm = t.join("export").join("Bookmarks");
    write(&games.join("架空の冒険2 v1.02 [RJ01000001]").join("Game.exe"), "x");
    new_test_bookmarks(&bm, false);
    new_check_data(&data, &bm, &[&games], false);
    write_fake_dlsite(
        &data,
        &json!({ "titles": { "RJ01000009": "どこにもない作品" },
                 "info": { "RJ01000009": { "work_name": "どこにもない作品", "work_image": "//img.dlsite.jp/x/RJ01000009_img_main.jpg" } },
                 "products": { "RJ01000009": { "maker_name": "架空サークル" } } }),
    );
    let srv = Srv::start(&data, |a| {
        a.fake_dlsite = true;
        a.no_recycle = true;
    });
    let on = ludifolio_app::settings::SettingsPatch {
        playnite_info: Some(true),
        ..Default::default()
    };
    srv.write(|app| ludifolio_app::settings::update(app, &on));
    srv.job(library::start_collect);
    srv.job(|app| ludifolio_app::check::start_run(app, false));
    let zip = new_zip(
        &t.join("dl").join("RJ01000009_v1.10.zip"),
        &[("作品/Game.exe", "new"), ("作品/www/index.html", "h")],
    );

    // It: 名前から番号と版を読み、作品名は気になるリストから入れる
    let g = srv.read(|app| ludifolio_app::import::guess_new_work(app, &s(&zip)));
    assert_eq!(
        (g.code.as_str(), g.title.as_str(), g.version.as_str()),
        ("RJ01000009", "どこにもない作品", "1.10")
    );
    assert_eq!(
        srv.job(|app| ludifolio_app::import::start_new_work_title(app, "RJ01000009")).title,
        "どこにもない作品"
    );

    // It: 下見は何も変えない。取り込むと、二重のフォルダにせずに置く
    let w = NewWork {
        source: s(&zip),
        code: g.code,
        title: g.title,
        version: g.version,
        game_dir: s(&games),
    };
    let p = srv.read(|app| ludifolio_app::import::preview_new_work(app, &w));
    assert_eq!((p.new_name.as_str(), p.same.len()), ("RJ01000009 どこにもない作品 v1.10", 0));
    let new = games.join(&p.new_name);
    assert!(!new.exists());
    let choice = NewWorkChoice {
        recycle_archive: true,
        get_cover: true,
        ..Default::default()
    };
    let r = srv.job(|app| ludifolio_app::import::start_new_work(app, &w, choice.clone()));
    assert!(r.notes.is_empty(), "{:?}", r.notes);
    assert!(r.got_cover && r.archive_removed && !zip.exists());
    // Playnite に出す作品情報も（設定で選んであれば）取る
    assert!(srv.read_data("covers/info.json").contains("架空サークル"));
    assert_eq!(std::fs::read_to_string(new.join("Game.exe")).unwrap(), "new");
    assert_eq!(std::fs::read_dir(&games).unwrap().count(), 2);

    // It: 集め直さなくても、ライブラリに出る。照らし合わせでも「持っている」になる
    let it = srv.read(library::view).items.into_iter().find(|i| i.path == s(&new)).unwrap();
    assert_eq!((it.code.as_str(), it.version.as_str()), ("RJ01000009", "1.10"));
    assert!(it.size > 0 && it.cover.is_some());
    let row = srv
        .read(ludifolio_app::check::view)
        .rows
        .into_iter()
        .find(|r| r.code == "RJ01000009")
        .unwrap();
    assert_eq!((row.status.as_str(), row.match_path), ("owned", s(&new)));

    // It: 同じ番号をもう 1 つ取り込もうとすると、下見で知らせる。ゲームのないアーカイブは断り、何も残さない
    let patch = new_zip(&t.join("dl").join("patch.zip"), &[("patch/readme.txt", "x")]);
    let w2 = NewWork {
        source: s(&patch),
        version: "1.20".into(),
        ..w
    };
    assert_eq!(srv.read(|app| ludifolio_app::import::preview_new_work(app, &w2)).same, [s(&new)]);
    let (_, j) = srv.job_view(|app| ludifolio_app::import::start_new_work(app, &w2, choice));
    assert!(j.error.contains("ゲームが見つかりませんでした"), "{j:?}");
    assert_eq!(std::fs::read_dir(&games).unwrap().count(), 2);
    assert!(patch.exists());
}

#[test]
fn import_archive_with_password() {
    let c = start_import("import-pass", false, |_| {});
    let srv = &c.srv;
    let zip = c.base.join("dl").join("RJ01000080 v1.10.zip");
    std::fs::create_dir_all(zip.parent().unwrap()).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    let opt = zip::write::SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "abc");
    z.start_file("Game.exe", opt).unwrap();
    std::io::Write::write_all(&mut z, b"new").unwrap();
    z.finish().unwrap();
    let begin = |pass: &str| {
        let n = nv("RJ01000080", &s(&zip), "v1.10");
        let choice = ImportChoice {
            password: Password::new(pass),
            ..Default::default()
        };
        move |app: &App| import::start_new_version(app, &n, choice)
    };

    // It: パスワードがない・違うときは、理由を知らせて古い版に触らない
    for (pass, want) in [("", "パスワード付き"), ("xyz", "パスワードが違う")] {
        let (_, j) = srv.job_view(begin(pass));
        assert!(j.error.starts_with(want), "{j:?}");
        assert!(c.old.exists() && !c.new.exists());
    }

    // It: 合っていれば取り込める（前後の空白は除く）
    srv.job(begin(" abc "));
    assert_eq!(std::fs::read_to_string(c.new.join("Game.exe")).unwrap(), "new");
    // パスワードは表示にも出さない
    assert!(!format!("{:?}", Password::new("abc")).contains("abc"));
}
