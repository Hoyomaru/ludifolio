// 窓とショートカットを使う所：フォルダ・ファイルを選ぶ窓（owned-web-routes.ps1 の /api/pick-folder・/api/pick-file から）と、
// 初めて使うときに置くデスクトップのショートカットと、その知らせの窓（前の C# の起動役がしていたこと）。
// 窓・ショートカットそのもの（Windows の COM）は platform クレートの ui にある。
// 選ぶ窓はエクスプローラーと同じ形（IFileOpenDialog）。PowerShell 版の FolderBrowserDialog（古い木の形）には合わせない

use crate::server::{ApiError, App};
pub use platform::ui::{BoxIcon, Pick, desktop_dir};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// 起動役の名前（exe・ショートカット・知らせの窓の題）
pub const LAUNCHER_NAME: &str = "Ludifolio";

// ---------- 選ぶ窓 ----------

/// 選ぶ窓を出して待つ。窓を開いている間は、画面が開いているとみなす
/// （ほかの要求は窓を閉じるまで待たされ、合図も届かないので、そのままだと合図が途絶えたとして終わってしまう）
pub fn pick(app: &App, kind: Pick, title: String, folder: Option<PathBuf>) -> Result<Option<String>, String> {
    platform::ui::pick(kind, title, folder, LAUNCHER_NAME, || app.life().last_ping = Instant::now())
}

/// フォルダを選ぶ窓を出す。答えは選んだフォルダ（やめたら None）
pub fn pick_folder(app: &App, title: &str) -> Result<Option<String>, ApiError> {
    pick(app, Pick::Folder, title.to_string(), None).map_err(ApiError::Bug)
}

/// 選ぶファイルの種類
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileKind {
    /// すべてのファイル
    Any,
    /// アーカイブ（zip・7z・rar）。ダウンロードのフォルダから開く
    Archive,
}

/// ファイルを選ぶ窓の種類と、最初に開く場所（アーカイブはダウンロードのフォルダ）
fn file_pick_of(kind: FileKind) -> (Pick, Option<PathBuf>) {
    let all = ("すべてのファイル".to_string(), "*.*".to_string());
    match kind {
        FileKind::Archive => {
            let dl = platform::ui::profile_dir().map(|p| p.join("Downloads")).filter(|p| p.is_dir());
            let filters = vec![("アーカイブ（zip・7z・rar）".to_string(), "*.zip;*.7z;*.rar".to_string()), all];
            (Pick::File { filters }, dl)
        }
        FileKind::Any => (Pick::File { filters: vec![all] }, None),
    }
}

/// ファイルを選ぶ窓を出す。答えは選んだファイル（やめたら None）
pub fn pick_file(app: &App, title: &str, kind: FileKind) -> Result<Option<String>, ApiError> {
    let (pick_kind, folder) = file_pick_of(kind);
    pick(app, pick_kind, title.to_string(), folder).map_err(ApiError::Bug)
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
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Err(e) = crate::fsx::write_text_safely(&mark, &stamp) {
        log(&format!("{FIRST_RUN_MARK} を書けませんでした（{}）", crate::fsx::error_text(&e)));
    }
    notice
}

// ---------- 知らせの窓（題は「Ludifolio」） ----------

/// 知らせの窓（OK だけ）
pub fn note_box(text: &str, icon: BoxIcon) {
    platform::ui::note_box(text, LAUNCHER_NAME, icon);
}

/// 知らせの窓（情報の印）
pub fn notice_box(text: &str) {
    note_box(text, BoxIcon::Information);
}

/// 「はい」「いいえ」で聞く窓。「はい」なら真
pub fn ask_box(text: &str) -> bool {
    platform::ui::ask_box(text, LAUNCHER_NAME)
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
        let (k, dir) = file_pick_of(FileKind::Archive);
        let Pick::File { filters } = k else { panic!() };
        assert_eq!(
            filters[0],
            ("アーカイブ（zip・7z・rar）".to_string(), "*.zip;*.7z;*.rar".to_string())
        );
        assert_eq!(filters[1].1, "*.*");
        assert!(dir.is_none_or(|d| d.ends_with("Downloads")));
        let (k, dir) = file_pick_of(FileKind::Any);
        let Pick::File { filters } = k else { panic!() };
        assert_eq!(filters, vec![("すべてのファイル".to_string(), "*.*".to_string())]);
        assert!(dir.is_none());
    }
}
