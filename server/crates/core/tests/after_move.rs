// フォルダを動かした（消した）あとで links.json を書けなくても、済んだことが結果に残るか。
// 書けない様子は読み取り専用で作る（差し替えまで断られるのは Windows だけ）。作品名・番号はすべて架空のもの
#![cfg(windows)]

use ludifolio_core::dedupe::{DedupeGroup, DedupeItem, dedupe_delete, no_recycle_remove};
use ludifolio_core::rename::{RenameTarget, invoke_folder_rename, undo_folder_rename};
use ludifolio_core::testutil::long_temp_dir as temp_dir;
use std::fs;
use std::path::{Path, PathBuf};

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn readonly_links(d: &Path) -> PathBuf {
    let p = d.join("links.json");
    fs::write(&p, r#"{"same":{},"diff":{}}"#).unwrap();
    let mut m = fs::metadata(&p).unwrap().permissions();
    m.set_readonly(true);
    fs::set_permissions(&p, m).unwrap();
    p
}

#[test]
fn rename_and_undo_report_moves() {
    let d = temp_dir("after-rename");
    let links = readonly_links(&d);
    let (old, new) = (d.join("G").join("古い名前"), d.join("G").join("新しい名前"));
    fs::create_dir_all(&old).unwrap();
    let t = RenameTarget {
        path: s(&old),
        old_name: "古い名前".into(),
        new_name: "新しい名前".into(),
        new_path: s(&new),
    };
    let r = invoke_folder_rename(&[t], &d.join("logs"), Some(&links)).unwrap();
    assert!(new.exists());
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(r.moves, [(s(&old), s(&new))]);
    assert!(Path::new(&r.log).is_file());
    assert_eq!(r.notes.len(), 1);
    assert!(r.notes[0].contains("links.json"), "{:?}", r.notes);

    let u = undo_folder_rename(Path::new(&r.log), Some(&links)).unwrap();
    assert!(old.exists() && !new.exists());
    assert_eq!((u.done, u.skipped.len(), u.notes.len()), (1, 0, 1));
    assert_eq!(u.moves, [(s(&new), s(&old))]);
}

#[test]
fn delete_reports_removed() {
    let d = temp_dir("after-delete");
    let links = readonly_links(&d);
    let (keep, del) = (d.join("G").join("new"), d.join("G").join("old"));
    for p in [&keep, &del] {
        fs::create_dir_all(p).unwrap();
        fs::write(p.join("Game.exe"), "x").unwrap();
    }
    fs::create_dir_all(del.join("save")).unwrap();
    fs::write(del.join("save").join("1.sav"), "s").unwrap();
    let mut item = DedupeItem::new(&s(&del), false);
    item.delete = true;
    let g = DedupeGroup {
        key: "作品".into(),
        items: vec![DedupeItem::new(&s(&keep), false), item],
        ..Default::default()
    };
    let r = dedupe_delete(
        &[g],
        &d.join("logs"),
        Some(&links),
        &no_recycle_remove,
        "copy",
        Some(&d.join("backup")),
    )
    .unwrap();
    assert!(!del.exists());
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(r.removed, [(s(&del), s(&keep))]);
    assert_eq!(r.saves_added, [s(&keep)]);
    assert!(Path::new(&r.log).is_file());
    assert!(r.notes.iter().any(|n| n.contains("links.json")), "{:?}", r.notes);
}
