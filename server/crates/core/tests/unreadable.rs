// 保存したファイルを読めないときに、空の中身で上書きしないか（settings::read_saved と、それを使う読み書き）。
// ほかのソフト（ウイルス対策など）がファイルを開いている様子は、共有を断って開いて作る（Windows だけ）。
// 作品名・番号はすべて架空のもの

use ludifolio_core::settings::read_saved;
use ludifolio_core::testutil::long_temp_dir as temp_dir;
use std::fs;
use std::path::Path;

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn missing_is_none_and_broken_leaves_a_copy() {
    let d = temp_dir("saved");
    let p = d.join("x.json");
    assert_eq!(read_saved(&p), Ok(None));
    fs::write(&p, "").unwrap();
    assert_eq!(read_saved(&p), Ok(Some(serde_json::Value::Null)));
    assert_eq!(names(&d), ["x.json"]);
    fs::write(&p, "{ 壊れた").unwrap();
    assert_eq!(read_saved(&p), Ok(None));
    let n = names(&d);
    assert_eq!(n.len(), 2, "{n:?}");
    let copy = n.iter().find(|n| n.contains(".broken-")).unwrap();
    assert_eq!(fs::read_to_string(d.join(copy)).unwrap(), "{ 壊れた");
}

#[cfg(windows)]
mod held {
    use super::*;
    use ludifolio_core::{library, owned, updates};
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::Duration;

    /// 読むのは断り、名前を変える（差し替える）のは許す。前は、ここで空を保存していた
    const SHARE_DELETE: u32 = 4;

    fn hold(p: &Path, share: u32) -> fs::File {
        fs::OpenOptions::new().read(true).share_mode(share).open(p).unwrap()
    }

    fn links(p: &Path) {
        let mut l = owned::Links::default();
        for i in 0..50 {
            owned::set_link(&mut l, &format!("RJ0100{i:04}"), "架空", true);
        }
        owned::save_links(p, &l).unwrap();
    }

    #[test]
    fn briefly_held_links_are_read_again() {
        let d = temp_dir("held-short");
        let p = d.join("links.json");
        links(&p);
        let f = hold(&p, 0);
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(f);
        });
        let l = owned::update_links(&p, |l| owned::set_link(l, "RJ01999999", "架空の 2", true)).unwrap();
        h.join().unwrap();
        assert_eq!(l.same.len(), 51);
        assert_eq!(owned::read_links(&p).unwrap().same.len(), 51);
        assert_eq!(names(&d), ["links.json"]);
    }

    #[test]
    fn held_links_are_not_overwritten() {
        let d = temp_dir("held-links");
        let p = d.join("links.json");
        links(&p);
        let before = fs::read(&p).unwrap();
        let f = hold(&p, SHARE_DELETE);
        let e = owned::update_links(&p, |l| owned::set_link(l, "RJ01999999", "架空の 2", true)).unwrap_err();
        drop(f);
        assert!(e.to_string().starts_with("links.json を読めません"), "{e}");
        assert_eq!(fs::read(&p).unwrap(), before);
        assert_eq!(names(&d), ["links.json"]);
    }

    #[test]
    fn held_files_are_errors_not_empty() {
        let d = temp_dir("held-others");
        let paths = ["library.json", "library-notes.json", "as-results.json", "index.json", "search.json"].map(|n| d.join(n));
        for p in &paths {
            fs::write(p, "{}").unwrap();
        }
        let _files: Vec<fs::File> = paths.iter().map(|p| hold(p, SHARE_DELETE)).collect();
        // 1 つに約 2.5 秒待つので、同時に読む
        std::thread::scope(|s| {
            s.spawn(|| assert!(library::read_catalog(&paths[0]).is_err()));
            s.spawn(|| assert!(library::read_notes(&paths[1]).is_err()));
            s.spawn(|| assert!(updates::read_web_state(&paths[2]).is_err()));
            s.spawn(|| assert!(ludifolio_core::covers::read_cover_index(&d).is_err()));
            s.spawn(|| assert!(ludifolio_core::identify::read_search_cache(&paths[4]).is_err()));
        });
    }

    #[test]
    fn broken_but_uncopyable_is_an_error() {
        let d = temp_dir("held-nocopy");
        let p = d.join("links.json");
        fs::write(&p, "{ 壊れた").unwrap();
        // フォルダに新しいファイルを作れないようにする（写しを残せない）
        let me = std::env::var("USERNAME").unwrap();
        let icacls = |args: &[&str]| {
            let o = std::process::Command::new("icacls").arg(&d).args(args).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        icacls(&["/deny", &format!("{me}:(WD)")]);
        let r = std::panic::catch_unwind(|| owned::read_links(&p));
        icacls(&["/remove:d", &me]);
        let e = r.unwrap().unwrap_err();
        assert!(e.to_string().contains("写しも残せません"), "{e}");
        assert_eq!(names(&d), ["links.json"]);
    }
}
