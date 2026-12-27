// 窓とショートカットを使う所：フォルダ・ファイルを選ぶ窓（owned-web-routes.ps1 の /api/pick-folder・/api/pick-file から）と、
// 初めて使うときに置くデスクトップのショートカットと、その知らせの窓（前の C# の起動役がしていたこと）。
// 窓・ショートカットそのもの（Windows の COM）は platform クレートの ui にある。
// 選ぶ窓はエクスプローラーと同じ形（IFileOpenDialog）。PowerShell 版の FolderBrowserDialog（古い木の形）には合わせない

use crate::server::ApiError;
use platform::clock;
pub use platform::ui::{Pick, desktop_dir};
use std::path::{Path, PathBuf};

/// 起動役の名前（exe・ショートカット・知らせの窓の題）
pub const LAUNCHER_NAME: &str = "Ludifolio";

// ---------- 選ぶ窓 ----------

/// フォルダを選ぶ窓を出す。答えは選んだフォルダ（やめたら None）
pub fn pick_folder(title: &str) -> Result<Option<String>, ApiError> {
    platform::ui::pick(Pick::Folder, title.to_string(), None, LAUNCHER_NAME).map_err(ApiError::Bug)
}

/// 選ぶファイルの種類
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileKind {
    /// すべてのファイル
    Any,
    /// アーカイブ（zip・7z・rar）。設定の落とし先（なければダウンロードのフォルダ）から開く
    Archive,
}

/// Windows のダウンロードのフォルダ（ユーザーのフォルダの Downloads。なければ None）
pub fn downloads_dir() -> Option<PathBuf> {
    platform::ui::profile_dir().map(|p| p.join("Downloads")).filter(|p| p.is_dir())
}

/// ファイルを選ぶ窓の種類と、最初に開く場所（アーカイブは、落とし先 arrival_dirs の 1 つ目か、ダウンロードのフォルダ）
fn file_pick_of(kind: FileKind, arrival_dirs: &[String]) -> (Pick, Option<PathBuf>) {
    let all = ("すべてのファイル".to_string(), "*.*".to_string());
    match kind {
        FileKind::Archive => {
            let first = arrival_dirs.iter().map(PathBuf::from).find(|d| d.is_dir()).or_else(downloads_dir);
            let filters = vec![("アーカイブ（zip・7z・rar）".to_string(), "*.zip;*.7z;*.rar".to_string()), all];
            (Pick::File { filters }, first)
        }
        FileKind::Any => (Pick::File { filters: vec![all] }, None),
    }
}

/// ファイルを選ぶ窓を出す。答えは選んだファイル（やめたら None）。arrival_dirs は設定の落とし先
pub fn pick_file(title: &str, kind: FileKind, arrival_dirs: &[String]) -> Result<Option<String>, ApiError> {
    let (pick_kind, folder) = file_pick_of(kind, arrival_dirs);
    platform::ui::pick(pick_kind, title.to_string(), folder, LAUNCHER_NAME).map_err(ApiError::Bug)
}

// ---------- ショートカット ----------

/// デスクトップに「Ludifolio」のショートカットを置く（もうあれば置かない）。
/// 返すのは知らせの文言（置かなかったときは None。置けなかったときは、理由を log に渡し、exe から開くように知らせる）
pub fn place_desktop_shortcut(exe: &Path, desktop: &Path, log: impl FnOnce(&str)) -> Option<String> {
    let lnk = desktop.join(format!("{LAUNCHER_NAME}.lnk"));
    if lnk.exists() {
        return None;
    }
    let dir = exe.parent().unwrap_or(Path::new("."));
    match platform::ui::create_shortcut(&lnk, exe, dir, "Ludifolio を開く") {
        Ok(()) => Some(format!(
            "デスクトップに「{LAUNCHER_NAME}」を置きました。\n\n次からはそこ（またはこのフォルダの {LAUNCHER_NAME}.exe）から開くと、ターミナルの窓が出ません。"
        )),
        Err(e) => {
            log(&format!("デスクトップにショートカットを作れませんでした（{e}）"));
            Some(format!(
                "次からはこのフォルダの {LAUNCHER_NAME}.exe から開くと、ターミナルの窓が出ません。"
            ))
        }
    }
}

/// 初めて使ったことの印（置き場に置く。あれば、ショートカットを置かない・知らせない）
pub const FIRST_RUN_MARK: &str = "first-run.done";

/// 初めて使うときだけ、デスクトップに「Ludifolio」のショートカットを置き、知らせの文言を返す。
/// exe の名前が「Ludifolio.exe」のときだけ（テストや組み立てたままの ludifolio-bin.exe では置かない）。
/// 一度通ったら印を書くので、あとでショートカットを消しても置き直さない。
/// 前から使っている人は、PowerShell 版のときのショートカット（同じパスを指す）があるので、印を書くだけ。
pub fn first_run_notice(exe: &Path, data_dir: &Path, desktop: Option<&Path>, log: impl Fn(&str)) -> Option<String> {
    if exe.file_stem().and_then(|s| s.to_str()) != Some(LAUNCHER_NAME) {
        return None;
    }
    let mark = data_dir.join(FIRST_RUN_MARK);
    if mark.exists() {
        return None;
    }
    let notice = desktop.and_then(|d| place_desktop_shortcut(exe, d, &log));
    let stamp = clock::now().strftime("%Y-%m-%d %H:%M:%S").to_string();
    if let Err(e) = crate::fsx::write_text_safely(&mark, &stamp) {
        log(&format!("{FIRST_RUN_MARK} を書けませんでした（{}）", crate::fsx::error_text(&e)));
    }
    notice
}

// ---------- 知らせの窓（題は「Ludifolio」） ----------

/// 知らせの窓（OK だけ。情報の印）
pub fn notice_box(text: &str) {
    platform::ui::note_box(text, LAUNCHER_NAME);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一時フォルダ（長い名前。CI の一時フォルダは RUNNER~1 のような短い名前で、ショートカットの行き先は長い名前で読めるので、そろえる）
    #[cfg(windows)]
    fn temp(name: &str) -> PathBuf {
        crate::testutil::long_temp_dir(&format!("shell-{name}"))
    }

    #[cfg(windows)]
    #[test]
    fn desktop_shortcut_only_when_missing() {
        use platform::ui::shortcut_target;
        let d = temp("desk");
        let desktop = d.join("Desktop");
        std::fs::create_dir_all(&desktop).unwrap();
        let exe = d.join(format!("{LAUNCHER_NAME}.exe"));
        std::fs::write(&exe, b"").unwrap();
        let no_log = |e: &str| panic!("{e}");
        let first = place_desktop_shortcut(&exe, &desktop, no_log).unwrap();
        assert!(first.starts_with("デスクトップに「Ludifolio」を置きました。"), "{first}");
        let lnk = desktop.join(format!("{LAUNCHER_NAME}.lnk"));
        assert_eq!(shortcut_target(&lnk).unwrap(), exe.to_string_lossy());
        // もうあれば置かない（知らせもしない）
        assert_eq!(place_desktop_shortcut(&exe, &desktop, no_log), None);
        // 置けないとき（置き場がない）は、理由を記録に回し、exe から開くように知らせる
        let logged = std::cell::RefCell::new(String::new());
        let none = place_desktop_shortcut(&exe, &d.join("ない"), |e| logged.borrow_mut().push_str(e));
        assert!(none.unwrap().starts_with("次からはこのフォルダの Ludifolio.exe"));
        assert!(
            logged.borrow().starts_with("デスクトップにショートカットを作れませんでした"),
            "{}",
            logged.borrow()
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn first_run_only_once_and_only_as_launcher() {
        use platform::ui::{create_shortcut, shortcut_target};
        let d = temp("first");
        let (desktop, data) = (d.join("Desktop"), d.join("data"));
        std::fs::create_dir_all(&desktop).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let no_log = |e: &str| panic!("{e}");
        let lnk = desktop.join(format!("{LAUNCHER_NAME}.lnk"));
        // 組み立てたままの名前（ludifolio-bin.exe）では何もしない（印も書かない）
        let dev = d.join("ludifolio-bin.exe");
        assert_eq!(first_run_notice(&dev, &data, Some(&desktop), no_log), None);
        assert!(!data.join(FIRST_RUN_MARK).exists() && !lnk.exists());
        // Ludifolio.exe の初回：置いて知らせ、印を書く
        let exe = d.join(format!("{LAUNCHER_NAME}.exe"));
        let first = first_run_notice(&exe, &data, Some(&desktop), no_log).unwrap();
        assert!(first.starts_with("デスクトップに「Ludifolio」を置きました。"), "{first}");
        assert_eq!(shortcut_target(&lnk).unwrap(), exe.to_string_lossy());
        assert!(data.join(FIRST_RUN_MARK).is_file());
        // 2 回目：ショートカットを消していても置き直さない
        std::fs::remove_file(&lnk).unwrap();
        assert_eq!(first_run_notice(&exe, &data, Some(&desktop), no_log), None);
        assert!(!lnk.exists());
        // 前から使っている人（印はないが、ショートカットはある）：知らせず、印だけ書く
        let data2 = d.join("data2");
        std::fs::create_dir_all(&data2).unwrap();
        create_shortcut(&lnk, &exe, &d, "前の").unwrap();
        assert_eq!(first_run_notice(&exe, &data2, Some(&desktop), no_log), None);
        assert!(data2.join(FIRST_RUN_MARK).is_file());
        // デスクトップの場所が分からないときも、印は書く（知らせない）
        let data3 = d.join("data3");
        std::fs::create_dir_all(&data3).unwrap();
        assert_eq!(first_run_notice(&exe, &data3, None, no_log), None);
        assert!(data3.join(FIRST_RUN_MARK).is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn file_kinds() {
        let (k, dir) = file_pick_of(FileKind::Archive, &[]);
        let Pick::File { filters } = k else { panic!() };
        assert_eq!(
            filters[0],
            ("アーカイブ（zip・7z・rar）".to_string(), "*.zip;*.7z;*.rar".to_string())
        );
        assert_eq!(filters[1].1, "*.*");
        assert!(dir.is_none_or(|d| d.ends_with("Downloads")));
        // 落とし先があれば、そこから（つながっていないものは飛ばす）
        let here = crate::testutil::temp_dir("shell-drop").to_string_lossy().into_owned();
        let (_, dir) = file_pick_of(FileKind::Archive, &[format!("{here}-ない"), here.clone()]);
        assert_eq!(dir, Some(PathBuf::from(&here)));
        let _ = std::fs::remove_dir_all(&here);
        let (k, dir) = file_pick_of(FileKind::Any, &["C:\\架空".into()]);
        let Pick::File { filters } = k else { panic!() };
        assert_eq!(filters, vec![("すべてのファイル".to_string(), "*.*".to_string())]);
        assert!(dir.is_none());
    }
}
