// 「届いたもの」の振る舞い：落とし先のアーカイブが一覧に出て、取り込み方を勧め、取り込む・当てる・「出さない」で消えるか。
// 画面と同じ型のある操作（arrivals::…・import::…）で呼ぶ。作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::arrivals::{self, Arrival, ArrivalsView, Suggest};
use ludifolio_app::import::{self, ImportChoice, NewVersion, NewWork, NewWorkChoice, Password};
use ludifolio_app::library;
use ludifolio_app::settings::{self, SettingsPatch};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn zip(path: &Path, files: &[(&str, &str)]) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (k, v) in files {
        z.start_file(*k, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(v.as_bytes()).unwrap();
    }
    z.finish().unwrap();
    path.to_path_buf()
}

struct Case {
    srv: Srv,
    base: PathBuf,
    games: PathBuf,
    dl: PathBuf,
}

/// 作品 2 つ（番号のあるものと、ないもの）を集めたライブラリと、空の落とし先
fn start(name: &str) -> Case {
    let base = temp_dir(name);
    let (data, games, dl) = (base.join("data"), base.join("Games"), base.join("dl"));
    write(&games.join("RJ01000080 かくうのげーむ v1.00").join("Game.exe"), "old");
    write(&games.join("RJ01000080 かくうのげーむ v1.00").join("save").join("1.sav"), "s");
    write(&games.join("番号のない庭").join("Game.exe"), "x");
    write(&games.join("番号のない庭").join("www").join("data").join("Map1.json"), "jp");
    std::fs::create_dir_all(&dl).unwrap();
    new_updates_data(&data, &[&games]);
    let srv = Srv::start(&data, |a| a.no_recycle = true);
    srv.job(library::start_collect);
    srv.write(|app| {
        settings::update(
            app,
            &SettingsPatch {
                arrival_dirs: Some(vec![s(&dl)]),
                ..Default::default()
            },
        )
    });
    Case { srv, base, games, dl }
}

impl Case {
    /// 落とし先を見る（今から seconds 秒あとに見たことにする）
    fn look(&self, seconds: u64) -> ArrivalsView {
        let look = self.srv.read(arrivals::begin);
        let looked = look.scan_at(SystemTime::now() + Duration::from_secs(seconds));
        self.srv.write(|app| arrivals::finish(app, looked))
    }
}

fn names(v: &ArrivalsView) -> Vec<&str> {
    v.items.iter().map(|a| a.name.as_str()).collect()
}

fn one<'a>(v: &'a ArrivalsView, name: &str) -> &'a Arrival {
    v.items
        .iter()
        .find(|a| a.name == name)
        .unwrap_or_else(|| panic!("{name} がない: {v:?}"))
}

#[test]
fn arrivals_are_listed_with_a_suggestion() {
    let c = start("arrivals-list");
    zip(&c.dl.join("RJ01000080_ver1.10.zip"), &[("Game.exe", "new")]);
    zip(&c.dl.join("RJ01000099.zip"), &[("Game.exe", "new")]);
    zip(&c.dl.join("番号のない庭 翻訳パッチ.zip"), &[("www/data/Map1.json", "en")]);
    write(&c.dl.join("途中.zip"), "12");
    write(&c.dl.join("途中.zip.part"), "12");
    write(&c.dl.join("分割.7z.001"), "1234");
    write(&c.dl.join("分割.7z.002"), "12");

    // It: 来たばかりのものは、変わらないのを確かめるまで出さない
    let v = c.look(0);
    assert_eq!((names(&v).len(), v.waiting.len()), (0, 5));

    // It: 落とし終えたものだけを、勧める取り込み方と一緒に出す
    let v = c.look(10);
    assert!(v.collected);
    assert_eq!(v.items.len(), 4);
    assert_eq!(v.waiting, ["途中.zip"]);
    let a = one(&v, "RJ01000080_ver1.10.zip");
    assert_eq!((a.suggest, a.version.as_str(), a.works.len()), (Some(Suggest::Replace), "1.10", 1));
    assert_eq!(a.works[0].name, "RJ01000080 かくうのげーむ v1.00");
    assert_eq!(one(&v, "RJ01000099.zip").suggest, Some(Suggest::New));
    let a = one(&v, "番号のない庭 翻訳パッチ.zip");
    assert_eq!((a.suggest, a.works[0].name.as_str()), (Some(Suggest::Patch), "番号のない庭"));
    // It: 展開できない分割は、勧めずに、することを知らせる
    let a = one(&v, "分割.7z.001");
    assert!(a.suggest.is_none() && a.other_tool && a.files == 2, "{a:?}");
    assert!(a.lines.iter().any(|l| l.contains("展開したフォルダを選ぶ…")), "{a:?}");

    // It: 見ただけでは、何も変わらない
    assert!(!c.srv.data.join("arrivals.json").exists());
    assert_eq!(std::fs::read_dir(&c.games).unwrap().count(), 2);
}

#[test]
fn later_and_hide() {
    let c = start("arrivals-hide");
    let (a, b) = (c.dl.join("作品あ.zip"), c.dl.join("作品い.zip"));
    zip(&a, &[("Game.exe", "1")]);
    zip(&b, &[("Game.exe", "1")]);
    let v = c.look(100);
    assert_eq!(v.items.len(), 2);

    // It: 「あとで」は、次に開くまで出さない（書かない）
    let pick = one(&v, "作品あ.zip").pick();
    c.srv.write(|app| {
        arrivals::later(app, &pick);
        Ok(())
    });
    assert_eq!(names(&c.look(100)), ["作品い.zip"]);
    let again = Srv::start(&c.srv.data, |_| {});
    let looked = again.read(arrivals::begin).scan_at(SystemTime::now() + Duration::from_secs(100));
    assert_eq!(again.write(|app| arrivals::finish(app, looked)).items.len(), 2);

    // It: 「出さない」は、開き直しても出さない。「また出す」で戻る
    let pick = one(&v, "作品い.zip").pick();
    c.srv.write(|app| arrivals::hide(app, std::slice::from_ref(&pick)));
    let v = c.look(100);
    assert_eq!((v.items.len(), v.hidden.clone()), (0, vec![pick.clone()]));
    let looked = again.read(arrivals::begin).scan_at(SystemTime::now() + Duration::from_secs(100));
    assert_eq!(names(&again.write(|app| arrivals::finish(app, looked))), ["作品あ.zip"]);
    c.srv.write(|app| arrivals::unhide(app, std::slice::from_ref(&pick.path)));
    assert_eq!(names(&c.look(100)), ["作品い.zip"]);

    // It: 同じ名前で別のものを落としたら、また出す。もうないものの記録は残さない
    c.srv.write(|app| arrivals::hide(app, std::slice::from_ref(&pick)));
    zip(&b, &[("Game.exe", "2"), ("data.bin", "もっと大きい")]);
    assert_eq!(names(&c.look(100)), ["作品い.zip"]);
    std::fs::remove_file(&b).unwrap();
    c.srv.write(|app| arrivals::hide(app, &[]));
    assert!(!c.srv.read_data("arrivals.json").contains("作品い"));
}

#[test]
fn imported_archives_leave_the_list() {
    let c = start("arrivals-done");
    let new = zip(&c.dl.join("RJ01000099.zip"), &[("Game.exe", "new")]);
    let patch = zip(&c.dl.join("番号のない庭 翻訳パッチ.zip"), &[("www/data/Map1.json", "en")]);
    let next = zip(&c.dl.join("庭の包み").join("番号のない庭 v2.0.zip"), &[("Game.exe", "2")]);
    assert_eq!(c.look(100).items.len(), 3);

    // It: 新しく取り込んだら、アーカイブを残しても、もう出さない
    c.srv.job(|app| {
        import::start_new_work(
            app,
            &NewWork {
                source: s(&new),
                code: "RJ01000099".into(),
                title: "あたらしいげーむ".into(),
                version: String::new(),
                game_dir: s(&c.games),
            },
            NewWorkChoice::default(),
        )
    });
    let v = c.look(100);
    assert!(
        new.exists() && v.items.len() == 2 && v.hidden.len() == 1 && v.hidden[0].done,
        "{v:?}"
    );

    // It: パッチを当てたときも同じ
    let work = s(&c.games.join("番号のない庭"));
    let l = c
        .srv
        .job(|app| import::start_patch_look(app, &work, &s(&patch), Password::default()));
    assert_eq!(c.look(100).items.len(), 2);
    c.srv.job(|app| import::start_patch_apply(app, &l.id));
    let v = c.look(100);
    assert_eq!(names(&v), ["番号のない庭 v2.0.zip"]);

    // It: 番号のない作品も、AS で調べていなくても、場所で選んで新しい版に入れ替えられる
    let nv = NewVersion {
        path: v.items[0].works[0].path.clone(),
        source: s(&next),
        version: v.items[0].version.clone(),
        ..Default::default()
    };
    let p = c.srv.write(|app| import::preview_new_version(app, &nv));
    assert_eq!((p.old_name.as_str(), p.new_name.as_str()), ("番号のない庭", "番号のない庭 v2.0"));
    let r = c.srv.job(|app| {
        import::start_new_version(
            app,
            &nv,
            ImportChoice {
                recycle_old: false,
                ..Default::default()
            },
        )
    });
    assert!(Path::new(&r.new_path).join("Game.exe").exists());
    assert!(c.look(100).items.is_empty());
    // It: ライブラリにない場所は断る
    let bad = NewVersion {
        path: s(&c.base.join("ない")),
        ..nv
    };
    assert!(
        c.srv
            .refused(|app| import::preview_new_version(app, &bad))
            .contains("ライブラリにありません")
    );
}

#[test]
fn guesses_from_the_folder_in_the_drop_folder() {
    let c = start("arrivals-guess");
    let inner = zip(&c.dl.join("RJ01000099 あたらしいげーむ v1.2").join("abc.zip"), &[("Game.exe", "1")]);
    let g = c.srv.read(|app| import::guess_new_work(app, &s(&inner)));
    assert_eq!(
        (g.code.as_str(), g.title.as_str(), g.version.as_str()),
        ("RJ01000099", "あたらしいげーむ", "1.2")
    );
    // It: 落とし先の外では、フォルダの名前は見ない
    let outside = zip(&c.base.join("RJ01000098").join("abc.zip"), &[("Game.exe", "1")]);
    assert_eq!(c.srv.read(|app| import::guess_new_work(app, &s(&outside))).code, "");
}

#[test]
fn drop_folders_setting() {
    let c = start("arrivals-settings");
    let set = |dirs: Vec<String>| SettingsPatch {
        arrival_dirs: Some(dirs),
        ..Default::default()
    };
    // It: いくつも選べる。同じものは 1 つにする
    let two = set(vec![s(&c.dl), s(&c.base.join("dl2")), s(&c.dl)]);
    assert_eq!(c.srv.write(|app| settings::update(app, &two)).arrival_dirs.len(), 2);
    let v = c.look(0);
    assert_eq!(v.missing_dirs, [s(&c.base.join("dl2"))]);
    // It: ゲームフォルダそのものと、相対パスは断る
    let e = c.srv.refused(|app| settings::update(app, &set(vec![s(&c.games)])));
    assert!(e.contains("ゲームフォルダそのもの"), "{e}");
    c.srv.refused(|app| settings::update(app, &set(vec!["dl".into()])));
    // It: 全部外すと、見ない
    c.srv.write(|app| settings::update(app, &set(vec![])));
    assert!(c.srv.read(arrivals::begin).is_empty());

    // It: 落とし先がゲームフォルダの中にあっても、落としたものを「持っている」とはみなさない
    let inside = c.games.join("落とし先");
    zip(&inside.join("RJ01000077 v1.0.zip"), &[("Game.exe", "1")]);
    c.srv.write(|app| settings::update(app, &set(vec![s(&inside)])));
    c.srv.job(library::start_collect);
    let v = c.look(100);
    assert_eq!(one(&v, "RJ01000077 v1.0.zip").suggest, Some(Suggest::New));
}
