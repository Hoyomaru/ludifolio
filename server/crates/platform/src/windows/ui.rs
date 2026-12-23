// Windows の窓とショートカット：フォルダ・ファイルを選ぶ窓（エクスプローラーと同じ形の IFileOpenDialog）、
// ショートカット（IShellLinkW）、既知のフォルダ（デスクトップ・ユーザーのフォルダ）、知らせの窓（MessageBox）。
// COM は、そのたびに作る STA のスレッドで使う（呼んだ側のスレッドの COM の状態に左右されないように）。
// ほかの OS の代わりは portable/ui.rs（関数の名前と形をそろえる）

pub use crate::types::{BoxIcon, Pick};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IPersistFile,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Profile, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
    FileOpenDialog, IFileOpenDialog, IShellItem, IShellLinkW, KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderPath,
    SIGDN_FILESYSPATH, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetSystemMetrics, IDYES, LWA_ALPHA, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING,
    MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    SetForegroundWindow, SetLayeredWindowAttributes, ShowWindow, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HRESULT, HSTRING, Interface, PCWSTR, PWSTR};

/// 「キャンセル」で閉じたときの答え（HRESULT_FROM_WIN32(ERROR_CANCELLED)）
const CANCELLED: HRESULT = HRESULT(0x8007_04C7_u32 as i32);

fn com_err(what: &str, e: &windows::core::Error) -> String {
    format!("{what}: {} (0x{:08X})", e.message(), e.code().0)
}

/// 今のスレッドで COM を STA として使う間だけ持つ
struct Apartment;

impl Apartment {
    fn enter() -> Result<Apartment, String> {
        // SAFETY: 引数は決まった値。うまくいったら（S_FALSE も含む）Drop で 1 回だけ CoUninitialize する
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr.is_err() {
            return Err(format!("COM を使えません (0x{:08X})", hr.0));
        }
        Ok(Apartment)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: enter でうまくいった分を、同じスレッドで 1 回だけ戻す
        unsafe { CoUninitialize() };
    }
}

/// 新しい STA のスレッドで f を動かし、終わるのを待つ
fn on_sta<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    std::thread::spawn(move || Apartment::enter().and_then(|_a| f()))
        .join()
        .unwrap_or_else(|_| Err("窓のスレッドが止まりました".into()))
}

/// CoTaskMemAlloc で返された文字を受け取って手放す
fn take_co_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: p は API が返した、NUL で終わる文字。読んだあと 1 回だけ手放す
    let s = OsString::from_wide(unsafe { p.as_wide() }).to_string_lossy().into_owned();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

/// 既知のフォルダ（デスクトップ・ユーザーのフォルダ）。.NET の [Environment]::GetFolderPath と同じ場所
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: id は windows が定める GUID
    let p = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    let s = take_co_string(p);
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// デスクトップのフォルダ
pub fn desktop_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop)
}

/// ユーザーのフォルダ（C:\Users\名前）
pub fn profile_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Profile)
}

// ---------- 選ぶ窓 ----------

/// 選ぶ窓の持ち主にする、見えない 1 点の窓。いちばん前に出す（後ろに隠れると気づかれない）
struct Owner(HWND);

impl Owner {
    fn new(caption: &str) -> Option<Owner> {
        // SAFETY: 決まった値で窓を作る。作れたら Drop で 1 回だけ壊す
        unsafe {
            let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                &HSTRING::from("STATIC"),
                &HSTRING::from(caption),
                WS_POPUP,
                cx / 2,
                cy / 2,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .ok()?;
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            Some(Owner(hwnd))
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: new で作った窓を、作ったスレッドで 1 回だけ壊す
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// 選ぶ窓を出して、選んだパスを返す（キャンセルなら None）。STA のスレッドで呼ぶこと
fn show_open(kind: &Pick, title: &str, folder: Option<&Path>, caption: &str) -> Result<Option<String>, String> {
    // SAFETY: COM の呼び出し。渡す文字（HSTRING）は呼び出しの間ずっと生きている
    unsafe {
        let d: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| com_err("選ぶ窓を作れません", &e))?;
        // カレントディレクトリを変えない（サーバーの動きに響かないように）
        let mut opts = d.GetOptions().map_err(|e| com_err("選ぶ窓の設定を読めません", &e))?
            | FOS_FORCEFILESYSTEM
            | FOS_NOCHANGEDIR
            | FOS_PATHMUSTEXIST;
        match kind {
            Pick::Folder => opts |= FOS_PICKFOLDERS,
            Pick::File { filters } => {
                opts |= FOS_FILEMUSTEXIST;
                // 見せる名前と形の文字は SetFileTypes の間だけ要る
                let names: Vec<HSTRING> = filters.iter().map(|(n, _)| HSTRING::from(n.as_str())).collect();
                let specs: Vec<HSTRING> = filters.iter().map(|(_, s)| HSTRING::from(s.as_str())).collect();
                let fs: Vec<COMDLG_FILTERSPEC> = names
                    .iter()
                    .zip(&specs)
                    .map(|(n, s)| COMDLG_FILTERSPEC {
                        pszName: PCWSTR(n.as_ptr()),
                        pszSpec: PCWSTR(s.as_ptr()),
                    })
                    .collect();
                if !fs.is_empty() {
                    d.SetFileTypes(&fs).map_err(|e| com_err("ファイルの種類を設定できません", &e))?;
                    d.SetFileTypeIndex(1).map_err(|e| com_err("ファイルの種類を設定できません", &e))?;
                }
            }
        }
        d.SetOptions(opts).map_err(|e| com_err("選ぶ窓を設定できません", &e))?;
        d.SetTitle(&HSTRING::from(title))
            .map_err(|e| com_err("選ぶ窓の題を設定できません", &e))?;
        // 最初に開く場所（なければ Windows が覚えている場所）
        if let Some(dir) = folder.filter(|p| p.is_dir())
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir), None)
        {
            let _ = d.SetFolder(&item);
        }
        let owner = Owner::new(caption);
        let shown = d.Show(owner.as_ref().map(|o| o.0));
        drop(owner);
        match shown {
            Err(e) if e.code() == CANCELLED => return Ok(None),
            Err(e) => return Err(com_err("選ぶ窓を出せません", &e)),
            Ok(()) => {}
        }
        let item = d.GetResult().map_err(|e| com_err("選んだものを読めません", &e))?;
        let path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| com_err("選んだもののパスを読めません", &e))?;
        Ok(Some(take_co_string(path)))
    }
}

/// 選ぶ窓を出して待ち、選んだパスを返す（キャンセルなら None）。caption は見えない持ち主の窓の題
pub fn pick(kind: Pick, title: String, folder: Option<PathBuf>, caption: &str) -> Result<Option<String>, String> {
    let caption = caption.to_string();
    on_sta(move || show_open(&kind, &title, folder.as_deref(), &caption))
}

// ---------- ショートカット ----------
// IShellLinkW（Unicode）で作る。WScript.Shell はパスを地域設定の文字コードに変換するので、
// 日本語でない Windows では日本語の名前（前の名前の「所持チェック」など）が化けて作れない（日本語の Windows でも é などは e に化ける）

/// ショートカットを作る（あれば上書き）
pub fn create_shortcut(lnk: &Path, target: &Path, work_dir: &Path, description: &str) -> Result<(), String> {
    let (lnk, target, work_dir, description) = (
        lnk.to_path_buf(),
        target.to_path_buf(),
        work_dir.to_path_buf(),
        description.to_string(),
    );
    on_sta(move || {
        // SAFETY: COM の呼び出し。渡す文字は呼び出しの間ずっと生きている
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| com_err("ショートカットを作れません", &e))?;
            link.SetPath(&HSTRING::from(target.as_path()))
                .map_err(|e| com_err("行き先を設定できません", &e))?;
            link.SetWorkingDirectory(&HSTRING::from(work_dir.as_path()))
                .map_err(|e| com_err("作業フォルダを設定できません", &e))?;
            link.SetDescription(&HSTRING::from(description.as_str()))
                .map_err(|e| com_err("説明を設定できません", &e))?;
            let file: IPersistFile = link.cast().map_err(|e| com_err("ショートカットを保存できません", &e))?;
            file.Save(&HSTRING::from(lnk.as_path()), true)
                .map_err(|e| com_err("ショートカットを保存できません", &e))
        }
    })
}

/// ショートカットの行き先（そのままの形。環境変数を広げない。テストで確かめる用）
pub fn shortcut_target(lnk: &Path) -> Result<String, String> {
    use windows::Win32::System::Com::STGM_READ;
    use windows::Win32::UI::Shell::SLGP_RAWPATH;
    let lnk = lnk.to_path_buf();
    on_sta(move || {
        // SAFETY: COM の呼び出し。buf は GetPath の間ずっと生きている
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| com_err("ショートカットを読めません", &e))?;
            let file: IPersistFile = link.cast().map_err(|e| com_err("ショートカットを読めません", &e))?;
            file.Load(&HSTRING::from(lnk.as_path()), STGM_READ)
                .map_err(|e| com_err("ショートカットを読めません", &e))?;
            let mut buf = vec![0u16; 32768];
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .map_err(|e| com_err("行き先を読めません", &e))?;
            let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            Ok(OsString::from_wide(&buf[..n]).to_string_lossy().into_owned())
        }
    })
}

// ---------- 知らせの窓 ----------

/// 窓を出して、押されたボタンを返す（いちばん前に出す。ほかの窓の後ろに隠れると気づかれない）
fn message_box(text: &str, caption: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (t, c) = (HSTRING::from(text), HSTRING::from(caption));
    // SAFETY: 文字は呼び出しの間ずっと生きている
    unsafe { MessageBoxW(None, &t, &c, style | MB_TOPMOST | MB_SETFOREGROUND) }
}

/// 知らせの窓（OK だけ）
pub fn note_box(text: &str, caption: &str, icon: BoxIcon) {
    let icon = match icon {
        BoxIcon::Information => MB_ICONINFORMATION,
        BoxIcon::Warning => MB_ICONWARNING,
        BoxIcon::Error => MB_ICONERROR,
    };
    message_box(text, caption, MB_OK | icon);
}

/// 「はい」「いいえ」で聞く窓。「はい」なら真
pub fn ask_box(text: &str, caption: &str) -> bool {
    message_box(text, caption, MB_YESNO | MB_ICONQUESTION) == IDYES
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IDCANCEL, IDOK, PostMessageW, WM_COMMAND};

    #[test]
    fn shortcut_keeps_names_outside_the_code_page() {
        // 地域設定の文字コード（日本語なら CP932）で表せない名前でも、そのままの名前と行き先で作る
        let d = crate::testutil::long_temp_dir("ui-lnk");
        let target_dir = d.join("Café ✓ 所持");
        std::fs::create_dir_all(&target_dir).unwrap();
        let exe = target_dir.join("Ludifolio.exe");
        std::fs::write(&exe, b"").unwrap();
        let lnk = d.join("Ünïcode ✓ Ludifolio.lnk");
        create_shortcut(&lnk, &exe, &target_dir, "説明").unwrap();
        assert!(lnk.is_file());
        assert_eq!(shortcut_target(&lnk).unwrap(), exe.to_string_lossy());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn known_folders() {
        assert!(desktop_dir().is_some());
        assert!(profile_dir().is_some_and(|p| p.is_dir()));
    }

    /// 窓を出して、題で探して、ボタンを押したことにする（画面のある PC だけで動く。cargo test -- --ignored）
    fn press(kind: Pick, folder: &Path, button: i32) -> Result<Option<String>, String> {
        let title = format!("owned-web-test-{}-{button}", std::process::id());
        let (t2, f2) = (title.clone(), folder.to_path_buf());
        let h = std::thread::spawn(move || pick(kind, t2, Some(f2), "Ludifolio"));
        let until = Instant::now() + Duration::from_secs(20);
        let hwnd = loop {
            // SAFETY: 題の文字は呼び出しの間ずっと生きている
            if let Ok(h) = unsafe { FindWindowW(PCWSTR::null(), &HSTRING::from(title.as_str())) } {
                break h;
            }
            assert!(Instant::now() < until, "選ぶ窓が出ません");
            std::thread::sleep(Duration::from_millis(100));
        };
        std::thread::sleep(Duration::from_millis(500));
        // SAFETY: 見つけた窓に WM_COMMAND を送るだけ
        unsafe { PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(button as usize), LPARAM(0)) }.unwrap();
        h.join().unwrap()
    }

    #[test]
    #[ignore]
    fn dialog_cancel_and_ok() {
        let d = crate::testutil::long_temp_dir("ui-pick");
        assert_eq!(press(Pick::Folder, &d, IDCANCEL.0), Ok(None));
        // 何も選ばずに「フォルダーの選択」なら、開いているフォルダ
        let got = press(Pick::Folder, &d, IDOK.0).unwrap().unwrap();
        assert_eq!(Path::new(&got), d.as_path());
        let filters = vec![("アーカイブ（zip・7z・rar）".to_string(), "*.zip;*.7z;*.rar".to_string())];
        assert_eq!(press(Pick::File { filters }, &d, IDCANCEL.0), Ok(None));
        let _ = std::fs::remove_dir_all(&d);
    }
}
