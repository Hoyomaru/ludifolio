// Windows の部品：名前付き Mutex（二重起動の防止・保存の順番待ち）、プロセスが生きているか・動いているプロセスの名前、
// 知らせの窓、画面（Edge のアプリ窓）やファイルを開く、ごみ箱・ドライブの種類・ファイルの実体の印・名前の型での検索・文字コード。
// ほかの OS の代わりは portable/sys.rs（関数の名前と形をそろえる）

pub use crate::types::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    HideWindow, Launched, MetadataAttrs, ProcInfo,
};
use chrono::{DateTime, Local};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, GetLastError, HANDLE, INVALID_HANDLE_VALUE, STILL_ACTIVE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Globalization::{CP_OEMCP, CompareStringEx, MultiByteToWideChar, NORM_IGNORECASE};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FindClose, FindExInfoBasic, FindExSearchNameMatch,
    FindFirstFileExW, FindNextFileW, GetDriveTypeW, GetFileInformationByHandle, GetLongPathNameW, MoveFileExW, OPEN_EXISTING,
    WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetExitCodeProcess, GetProcessId, GetProcessTimes, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, ReleaseMutex, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, SEE_MASK_FLAG_DDEWAIT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW, SHFILEOPSTRUCTW, SHFileOperationW, ShellExecuteExW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// 名前付き Mutex。取れたら動いている間ずっと持つ。
/// Windows の Mutex は取ったスレッドでしか手放せないので、作ったスレッドで release を呼ぶこと
pub struct InstanceMutex {
    handle: HANDLE,
    held: bool,
}

impl InstanceMutex {
    /// 作って、待たずに取ろうとする。前の持ち主が手放さずに終わっていた（abandoned）ときも取れたとみなす
    pub fn try_acquire(name: &str) -> std::io::Result<InstanceMutex> {
        let w = wide(name);
        // SAFETY: w は 0 で終わる UTF-16。返った HANDLE は Drop で閉じる
        let handle = unsafe { CreateMutexW(null_mut(), 0, w.as_ptr()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: handle は上で作った有効な Mutex
        let r = unsafe { WaitForSingleObject(handle, 0) };
        Ok(InstanceMutex {
            handle,
            held: r == WAIT_OBJECT_0 || r == WAIT_ABANDONED,
        })
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// 手放す（動いている処理が区切りまで終わり、もう data を使わなくなってから）
    pub fn release(&mut self) {
        if self.held {
            // SAFETY: このスレッドが持っている Mutex
            unsafe { ReleaseMutex(self.handle) };
            self.held = false;
        }
    }
}

impl Drop for InstanceMutex {
    fn drop(&mut self) {
        self.release();
        // SAFETY: CreateMutexW で作った HANDLE を 1 回だけ閉じる
        unsafe { CloseHandle(self.handle) };
    }
}

/// そのプロセスが動いているか
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: 開けたら必ず閉じる
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// 知らせの窓（エラーの印つき）
pub fn error_box(text: &str, caption: &str) {
    let t = wide(text);
    let c = wide(caption);
    // SAFETY: どちらも 0 で終わる UTF-16
    unsafe { MessageBoxW(null_mut(), t.as_ptr(), c.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// 名前付き Mutex を取るまで待ち、closure を動かしてから手放す（ほかのプロセスの PowerShell 版とも順番を守る）。
/// 前の持ち主が手放さずに終わっていた（abandoned）ときも取れたとみなす。作れなければ待たずに動かす
pub fn with_named_mutex<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let w = wide(name);
    // SAFETY: w は 0 で終わる UTF-16。作れた HANDLE は最後に閉じる
    let handle = unsafe { CreateMutexW(null_mut(), 0, w.as_ptr()) };
    if handle.is_null() {
        return f();
    }
    // SAFETY: handle は上で作った有効な Mutex
    let r = unsafe { WaitForSingleObject(handle, INFINITE) };
    let held = r == WAIT_OBJECT_0 || r == WAIT_ABANDONED;
    struct Release(HANDLE, bool);
    impl Drop for Release {
        fn drop(&mut self) {
            // SAFETY: 取ったスレッドで手放し、HANDLE を 1 回だけ閉じる（closure が panic しても）
            unsafe {
                if self.1 {
                    ReleaseMutex(self.0);
                }
                CloseHandle(self.0);
            }
        }
    }
    let _release = Release(handle, held);
    f()
}

/// パスに ~ があれば、短い名前（8.3 形式）を長い名前に直す（.NET Framework の GetFullPath と同じ）。
/// 最後のほうがまだないときは、ある所までを直して残りをつなぐ。直せなければそのまま
pub fn long_path(p: &Path) -> PathBuf {
    if !p.as_os_str().encode_wide().any(|c| c == u16::from(b'~')) {
        return p.to_path_buf();
    }
    // .NET（PathHelper.TryExpandShortFileName）と同じく、上へたどるのは「ない」（ERROR_FILE_NOT_FOUND・ERROR_PATH_NOT_FOUND）のときだけ
    let missing = |e: u32| e == 2 || e == 3;
    match get_long_path(p) {
        Ok(l) => return l,
        Err(e) if !missing(e) => return p.to_path_buf(),
        Err(_) => {}
    }
    for a in p.ancestors().skip(1) {
        match get_long_path(a) {
            Ok(l) => return p.strip_prefix(a).map_or_else(|_| p.to_path_buf(), |rest| l.join(rest)),
            Err(e) if !missing(e) => break,
            Err(_) => {}
        }
    }
    p.to_path_buf()
}

/// GetLongPathNameW。失敗したら GetLastError の番号
fn get_long_path(p: &Path) -> Result<PathBuf, u32> {
    if p.as_os_str().is_empty() {
        return Err(0);
    }
    let w = wide(p);
    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: w は 0 で終わる UTF-16。buf の長さを渡す
        let n = unsafe { GetLongPathNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 {
            // SAFETY: 直前の呼び出しの失敗の番号を読むだけ
            return Err(unsafe { GetLastError() });
        }
        if n < buf.len() {
            return Ok(PathBuf::from(OsString::from_wide(&buf[..n])));
        }
        buf.resize(n + 1, 0);
    }
}

/// 名前を変える（Rename-Item と同じく、先に同じ名前のものがあれば変えずに失敗する。
/// std::fs::rename は先にあるファイルを置き換えるので使わない）
pub fn move_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let (f, t) = (wide(from), wide(to));
    // SAFETY: どちらも 0 で終わる UTF-16
    if unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// 文字コード（932 など）のバイト列を文字にする（.NET の Encoding.GetEncoding(n).GetString と同じく、表せないバイトは置き換える）
pub fn decode_codepage(bytes: &[u8], codepage: u32) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let Ok(len) = i32::try_from(bytes.len()) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    // SAFETY: 1 回目は長さだけ聞き、2 回目はその長さの buf に書かせる
    unsafe {
        let n = MultiByteToWideChar(codepage, 0, bytes.as_ptr(), len, null_mut(), 0);
        if n <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut buf = vec![0u16; n as usize];
        let n = MultiByteToWideChar(codepage, 0, bytes.as_ptr(), len, buf.as_mut_ptr(), n);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

/// PC の OEM の文字コード（日本語の Windows なら 932）。展開のコマンドの出力を読むのに使う
pub fn decode_oem(bytes: &[u8]) -> String {
    decode_codepage(bytes, CP_OEMCP)
}

/// そのドライブ（"C:\" の形）が固定ドライブか（USB メモリ・ネットワークのドライブなどは false）
pub fn drive_is_fixed(root: &str) -> bool {
    const DRIVE_FIXED: u32 = 3;
    let w = wide(root);
    // SAFETY: w は 0 で終わる UTF-16
    unsafe { GetDriveTypeW(w.as_ptr()) == DRIVE_FIXED }
}

/// ごみ箱へ送る（SHFileOperation。FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING。owned-dedupe.ps1 の OwnedRecycle.Send）。
/// ごみ箱に入らない（大きすぎる・ごみ箱を切ってある）ときは Windows が知らせる。取り消した・失敗したときは理由を返す
pub fn recycle(path: &str) -> Result<(), String> {
    // pFrom は 0 が 2 つで終わる並び
    let mut from: Vec<u16> = OsStr::new(path).encode_wide().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: op の文字はどれも生きている間に渡す
    let r = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted != 0 {
        return Err("取り消しました".into());
    }
    if r != 0 {
        return Err(format!("ごみ箱へ送れませんでした（コード 0x{r:X}）"));
    }
    Ok(())
}

/// ファイル・フォルダの実体の印（ボリュームの番号＋ファイルの番号。owned-dedupe.ps1 の OwnedFileId）。
/// つなぎ（ジャンクションなど）は先の実体になる。取れなければ ""
pub fn file_identity(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let w = wide(path);
    // SAFETY: 読み書きはしない（access 0）。FILE_FLAG_BACKUP_SEMANTICS でフォルダも開ける。開けたら閉じる
    unsafe {
        let h = CreateFileW(
            w.as_ptr(),
            0,
            7,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return String::new();
        }
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let ok = GetFileInformationByHandle(h, &mut info) != 0;
        CloseHandle(h);
        if !ok || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0) {
            return String::new();
        }
        format!(
            "{:08X}:{:08X}{:08X}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        )
    }
}

/// dir の直下に、pattern（"*.exe" など。Windows の名前の型で、短い名前にも当たる）に当たるファイル（dirs なら フォルダ）があるか。
/// .NET Framework の Directory.EnumerateFiles / EnumerateDirectories(dir, pattern) が 1 つでも返すか、と同じ
pub fn has_match(dir: &str, pattern: &str, dirs: bool) -> bool {
    let mut found = false;
    find_each(dir, pattern, dirs, |_| {
        found = true;
        false
    });
    found
}

/// dir の直下で pattern に当たるファイル（dirs なら フォルダ）の名前（見つけた順）。
/// .NET Framework の Directory.EnumerateFiles(dir, pattern) と同じく、短い名前にも当たる（*.exe は x.exe_old にも当たる）
pub fn find_names(dir: &str, pattern: &str, dirs: bool) -> Vec<String> {
    let mut out = Vec::new();
    find_each(dir, pattern, dirs, |name| {
        out.push(String::from_utf16_lossy(name));
        true
    });
    out
}

/// 当たったものごとに f（名前）を呼ぶ。f が false を返したらやめる。. と .. は飛ばす
fn find_each(dir: &str, pattern: &str, dirs: bool, mut f: impl FnMut(&[u16]) -> bool) {
    let w = wide(format!("{}\\{pattern}", dir.trim_end_matches('\\')));
    // SAFETY: data は FindFirstFileExW が埋める。開けたら FindClose で閉じる
    unsafe {
        let mut data: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileExW(
            w.as_ptr(),
            FindExInfoBasic,
            (&raw mut data).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return;
        }
        loop {
            let is_dir = data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
            let len = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
            let name = &data.cFileName[..len];
            let dot = name == [u16::from(b'.')] || name == [u16::from(b'.'), u16::from(b'.')];
            if is_dir == dirs && !dot && !f(name) {
                break;
            }
            if FindNextFileW(h, &mut data) == 0 {
                break;
            }
        }
        FindClose(h);
    }
}

/// 文字を、利用者の国の設定の並び（大文字小文字を区別しない）で比べる。
/// PowerShell 5.1 の Sort-Object（.NET Framework の CompareInfo.Compare(IgnoreCase) は Windows の CompareStringEx を呼ぶ）と同じ並び
pub fn compare_culture_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    let (wa, wb): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    // SAFETY: 長さを渡すので 0 で終わらなくてよい。国の名前は null（利用者の既定）
    let r = unsafe {
        CompareStringEx(
            std::ptr::null(),
            NORM_IGNORECASE,
            wa.as_ptr(),
            wa.len() as i32,
            wb.as_ptr(),
            wb.len() as i32,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    match r {
        1 => std::cmp::Ordering::Less,
        3 => std::cmp::Ordering::Greater,
        2 => std::cmp::Ordering::Equal,
        // 比べられないとき（ふつうはない）は、そのままの並び
        _ => a.cmp(b),
    }
}

impl MetadataAttrs for std::fs::Metadata {
    fn file_attributes(&self) -> u32 {
        std::os::windows::fs::MetadataExt::file_attributes(self)
    }
}

impl HideWindow for std::process::Command {
    fn hide_window(&mut self) -> &mut Self {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(self, CREATE_NO_WINDOW)
    }
}

/// 短い名前（8.3 形式。CI の一時フォルダは RUNNER~1 のようになっている）。作れなければそのまま。テストで使う
pub fn short_path(p: &Path) -> String {
    let w = wide(p);
    let mut buf = vec![0u16; 1024];
    // SAFETY: w は 0 で終わる UTF-16。buf の長さを渡す
    let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return p.to_string_lossy().into_owned();
    }
    OsString::from_wide(&buf[..n]).to_string_lossy().into_owned()
}

/// FILETIME（1601 年からの 100 ナノ秒）をローカル時刻に。0 以下は None
fn filetime_local(ft: FILETIME) -> Option<DateTime<Local>> {
    let t = (i64::from(ft.dwHighDateTime) << 32) | i64::from(ft.dwLowDateTime);
    if t <= 0 {
        return None;
    }
    let secs = t / 10_000_000 - 11_644_473_600;
    let nanos = u32::try_from((t % 10_000_000) * 100).ok()?;
    Some(DateTime::from_timestamp(secs, nanos)?.with_timezone(&Local))
}

/// 開いたプロセスの作られた時刻
fn handle_created(h: HANDLE) -> Option<DateTime<Local>> {
    let z = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut c, mut x, mut k, mut u) = (z, z, z, z);
    // SAFETY: h は開いたプロセスの HANDLE。4 つの FILETIME に書く
    (unsafe { GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) } != 0)
        .then(|| filetime_local(c))
        .flatten()
}

/// 今のプロセスの一覧（owned-library.ps1 の Get-ProcessSnapshot。WMI より速い）。写しを取れなければ Err
pub fn process_snapshot() -> Result<Vec<ProcInfo>, String> {
    let mut out = Vec::new();
    // SAFETY: 写しの HANDLE は最後に閉じる。PROCESSENTRY32W は dwSize を入れてから渡す。開いたプロセスは閉じる
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(format!("プロセスの一覧を取れません（{}）", GetLastError()));
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let mut info = ProcInfo {
                id: e.th32ProcessID,
                parent_id: e.th32ParentProcessID,
                path: String::new(),
                created: None,
            };
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
            if !h.is_null() {
                let mut buf = vec![0u16; 1024];
                let mut n = buf.len() as u32;
                if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0 {
                    info.path = String::from_utf16_lossy(&buf[..n as usize]);
                }
                info.created = handle_created(h);
                CloseHandle(h);
            }
            out.push(info);
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    Ok(out)
}

/// プロセスの作られた時刻（.NET の Process.StartTime）。取れなければ None
pub fn process_created(pid: u32) -> Option<DateTime<Local>> {
    // SAFETY: 開けたら閉じる
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let c = handle_created(h);
        CloseHandle(h);
        c
    }
}

/// ファイルを関連付けで起動する（.NET の Process.Start（UseShellExecute）と同じく ShellExecuteEx）。
/// 作業フォルダは dir。戻り値: 起動したプロセス（分からなければ None）。起動できなければ Err（Windows の理由）
pub fn shell_launch(file: &str, dir: &str) -> Result<Option<Launched>, String> {
    let verb = wide("open");
    let f = wide(file);
    let d = wide(dir);
    // SAFETY: 文字はどれも 0 で終わる UTF-16。hProcess が返れば閉じる
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_FLAG_DDEWAIT;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = f.as_ptr();
        sei.lpDirectory = d.as_ptr();
        sei.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut sei) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if sei.hProcess.is_null() {
            return Ok(None);
        }
        let pid = GetProcessId(sei.hProcess);
        let created = handle_created(sei.hProcess);
        CloseHandle(sei.hProcess);
        Ok((pid != 0).then_some((pid, created)))
    }
}

/// 動いているプロセスの名前（拡張子 .exe を外したもの。重複あり）
pub fn process_names() -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: 写しの HANDLE は最後に閉じる。PROCESSENTRY32W は dwSize を入れてから渡す
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
            let stem = match name.len().checked_sub(4) {
                Some(i) if name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(".exe") => name[..i].to_string(),
                _ => name,
            };
            out.push(stem);
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

pub fn shell_open(file: &str, params: Option<&str>) -> bool {
    let verb = wide("open");
    let f = wide(file);
    let p = params.map(wide);
    // SAFETY: 文字はどれも 0 で終わる UTF-16。戻り値が 32 より大きければ成功
    let r = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            f.as_ptr(),
            p.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    r as usize > 32
}

/// 画面を Edge のアプリ窓で開く。Edge で開けなければ、ふだんのブラウザで開く
pub fn open_app_window(url: &str) {
    if !shell_open("msedge.exe", Some(&format!("--app={url}"))) {
        shell_open(url, None);
    }
}

/// 動いている Ludifolio（pid）が、自分の窓を前に出せるようにする。2 つ目の起動が「窓を前に出して」と頼む前に呼ぶ
/// （Windows は、前にいないプロセスが勝手に窓を前に出すのを止める。いま起動された自分は前に出してよいので、それを渡す）
pub fn allow_foreground(pid: u32) {
    // SAFETY: 引数は数だけ。失敗しても窓が前に出ないだけ
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
    }
}

/// プロセスの名前（Get-Process の ProcessName。終わりの .exe は外す）。いなければ None
pub fn process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: 写しの HANDLE は最後に閉じる。PROCESSENTRY32W は dwSize を入れてから渡す
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        let mut found = None;
        while ok {
            if e.th32ProcessID == pid {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                let stem = match name.len().checked_sub(4) {
                    Some(i) if name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(".exe") => name[..i].to_string(),
                    _ => name,
                };
                found = Some(stem);
                break;
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
        found
    }
}

/// 名前（拡張子 .exe を除く）が is_name に当たる動いているプロセスのうち、
/// このプロセスと同じサインイン（セッション）のもの（Get-Process -Name … | Where-Object SessionId -eq …）。
/// 名前の比べ方（大文字小文字の扱い）は呼ぶ側が決める
pub fn processes_in_my_session(is_name: impl Fn(&str) -> bool) -> Vec<u32> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let session_of = |pid: u32| {
        let mut s: u32 = 0;
        // SAFETY: s に書くだけ
        (unsafe { ProcessIdToSessionId(pid, &mut s) } != 0).then_some(s)
    };
    let Some(mine) = session_of(std::process::id()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // SAFETY: 写しの HANDLE は最後に閉じる。PROCESSENTRY32W は dwSize を入れてから渡す
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let exe = String::from_utf16_lossy(&e.szExeFile[..len]);
            let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(&exe);
            if is_name(stem) && session_of(e.th32ProcessID) == Some(mine) {
                out.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

/// 見えていて、ほかの窓に持たれていない窓（.NET の Process.MainWindowHandle になる窓）を持つプロセスの番号
pub fn pids_with_main_window() -> std::collections::HashSet<u32> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> i32 {
        // SAFETY: l は下で渡した HashSet を指す。h は EnumWindows が渡す窓
        unsafe {
            if IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() {
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(h, &mut pid);
                (*(l as *mut std::collections::HashSet<u32>)).insert(pid);
            }
        }
        1
    }
    let mut set = std::collections::HashSet::new();
    // SAFETY: set は EnumWindows が終わるまで生きている
    unsafe { EnumWindows(Some(each), &mut set as *mut _ as LPARAM) };
    set
}

/// プロセスが終わるのを最大 ms ミリ秒待ち、終わらなければ止める（WaitForExit のあと Stop-Process -Force）。待つうちに終わったら true
pub fn wait_exit_or_kill(pid: u32, ms: u32) -> bool {
    use windows_sys::Win32::System::Threading::{PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess};
    // SAFETY: 開けたら必ず閉じる
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return true;
        }
        let exited = WaitForSingleObject(h, ms) == WAIT_OBJECT_0;
        if !exited {
            TerminateProcess(h, 1);
        }
        CloseHandle(h);
        exited
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_is_exclusive_across_handles() {
        let name = format!("Local\\owned-web-test-{}", std::process::id());
        let mut a = InstanceMutex::try_acquire(&name).unwrap();
        assert!(a.held());
        // 別のスレッドからは取れない（同じスレッドだと Mutex は取り直せてしまう）
        let n2 = name.clone();
        assert!(
            !std::thread::spawn(move || InstanceMutex::try_acquire(&n2).unwrap().held())
                .join()
                .unwrap()
        );
        a.release();
        let n3 = name.clone();
        assert!(
            std::thread::spawn(move || InstanceMutex::try_acquire(&n3).unwrap().held())
                .join()
                .unwrap()
        );
    }

    #[test]
    fn snapshot_has_me() {
        let me = process_snapshot()
            .unwrap()
            .into_iter()
            .find(|p| p.id == std::process::id())
            .unwrap();
        assert!(me.path.to_lowercase().ends_with(".exe"));
        let created = me.created.unwrap();
        assert!(created <= Local::now());
        assert_eq!(process_created(std::process::id()), Some(created));
        let d = crate::testutil::temp_dir("sys-find");
        std::fs::write(d.join("a.exe"), "x").unwrap();
        std::fs::write(d.join("b.txt"), "x").unwrap();
        std::fs::create_dir_all(d.join("c.exe")).unwrap();
        assert_eq!(find_names(&d.to_string_lossy(), "*.exe", false), vec!["a.exe"]);
    }

    #[test]
    fn long_path_like_dotnet() {
        let d = crate::testutil::long_temp_dir("long path name for short");
        let short = short_path(&d);
        // 短い名前が作られないドライブでは確かめられない
        if short.contains('~') {
            assert_eq!(long_path(Path::new(&short)), d);
            // まだないものは、ある所までを直す
            assert_eq!(long_path(&Path::new(&short).join("nai\\x.zip")), d.join("nai\\x.zip"));
        }
        assert_eq!(long_path(Path::new("C:\\nai~1\\x")), Path::new("C:\\nai~1\\x"));
    }

    #[test]
    fn alive() {
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0));
    }
}
