// データの置き場と、前の版（v3 まで）のデータが残っていないかの確かめ。起動のときに、二重起動を防ぐ印を持ってから見る（bin の main.rs）。
// v4.0.0 でデータのファイル名から頭の「owned-」を外した。もっと前は data\ ではなく exe の横に直接置いていた。
// 4.1.1 までは起動のときに新しい名前・場所へ移していたが、4.2.0 でその処理をなくした。
// 残っているのに気づかずに始めると、設定や印が空の状態になる（消えたように見える）ので、始めずに知らせて止まる

use std::path::Path;

/// 置き場の名前（exe の横のフォルダ）
pub const DATA_DIR_NAME: &str = "data";

/// v4.0.0 で名前を変えたファイルのうち、使う人のデータ（前の名前・今の名前）
const RENAMED: &[(&str, &str)] = &[
    ("owned-gui-settings.json", "settings.json"),
    ("owned-links.json", "links.json"),
    ("owned-library.json", "library.json"),
    ("owned-library-notes.json", "library-notes.json"),
];

/// 名前は変えていないが、もっと前は exe の横に置いていた物
const MOVED: &[&str] = &["as-results.json", "bookmark-backups", "rename-logs", "save-backups"];

/// まだ引き継いでいない前の版のデータ（前の名前）。
/// 今の名前の物がもうあれば数えない（4.1.1 までが、両方あるときに前の名前のまま残した物）。
/// beside は exe の横（-DataDir を付けたときは見ないので None）
pub fn left_behind(data: &Path, beside: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    for dir in [Some(data), beside].into_iter().flatten() {
        out.extend(
            RENAMED
                .iter()
                .filter(|(old, new)| dir.join(old).exists() && !data.join(new).exists())
                .map(|(old, _)| old.to_string()),
        );
    }
    if let Some(dir) = beside {
        out.extend(
            MOVED
                .iter()
                .filter(|name| dir.join(name).exists() && !data.join(name).exists())
                .map(|name| name.to_string()),
        );
    }
    out
}

/// 前の版のデータが残っていれば、始めない理由
pub fn check(data: &Path, beside: Option<&Path>) -> Result<(), String> {
    let left = left_behind(data, beside);
    if left.is_empty() {
        return Ok(());
    }
    Err(format!(
        "前の版（3.x まで）のデータが残っています: {}\n\n\
         この版は、前の版のデータを引き継げません。空の状態で始めないように、何も変えずに止めました（データは消えていません）。\n\n\
         先に 4.1.1 を同じフォルダに上書きで展開し、一度起動してください。データが今の形に変わります。そのあと、この版をもう一度上書きしてください。\n\
         https://github.com/Hoyomaru/ludifolio/releases/tag/v4.1.1",
        left.join("、")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    #[test]
    fn new_names_match_paths() {
        // 今の名前は、ふだん読み書きする名前と同じ
        let d = temp_dir("old-data-paths");
        let p = crate::server::Paths::new(d.clone(), d.clone());
        let name = |x: &Path| x.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            [&p.settings, &p.links, &p.library, &p.library_notes].map(|x| name(x)).to_vec(),
            RENAMED.iter().map(|(_, n)| n.to_string()).collect::<Vec<_>>()
        );
        assert_eq!(
            [&p.state, &p.backups, &p.rename_logs, &p.save_backups].map(|x| name(x)).to_vec(),
            MOVED.to_vec()
        );
    }

    #[test]
    fn stops_only_when_data_would_look_empty() {
        let root = temp_dir("old-data");
        let data = root.join(DATA_DIR_NAME);
        // 初めて使うとき・今の版だけを使っているとき
        assert_eq!(check(&data, Some(&root)), Ok(()));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("settings.json"), "{}").unwrap();
        assert_eq!(check(&data, Some(&root)), Ok(()));

        // 前の名前の物が残っていれば止まる。もう今の名前の物があるなら止めない
        std::fs::write(data.join("owned-gui-settings.json"), "{}").unwrap();
        assert_eq!(check(&data, Some(&root)), Ok(()));
        std::fs::write(data.join("owned-library-notes.json"), "{}").unwrap();
        let e = check(&data, Some(&root)).unwrap_err();
        assert!(e.contains("owned-library-notes.json") && e.contains("4.1.1"), "{e}");
        assert!(!e.contains("owned-gui-settings.json"), "{e}");
        std::fs::remove_file(data.join("owned-library-notes.json")).unwrap();

        // もっと前の置き場（exe の横）は、-DataDir がないときだけ見る
        std::fs::create_dir_all(root.join("bookmark-backups")).unwrap();
        std::fs::write(root.join("owned-links.json"), "{}").unwrap();
        assert_eq!(left_behind(&data, Some(&root)), ["owned-links.json", "bookmark-backups"]);
        assert_eq!(check(&data, None), Ok(()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
