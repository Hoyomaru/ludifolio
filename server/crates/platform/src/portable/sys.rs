// ほかの OS（Linux など）での代わり。windows/sys.rs と関数の名前と形をそろえる。
// テストを回すためのもので、配る物には使わない。答えが Windows と変わりうる所：
// - 起動の Mutex（InstanceMutex）は一時フォルダのファイルの鍵（flock など）で代える。with_named_mutex は同じプロセスの中だけで効く
// - 短い名前（8.3）はない。名前の型（*.exe）は短い名前に当たらない
// - 並びは小文字にして比べるだけ（国の設定の並びではない）
// - 文字コードは encoding_rs で読む。OEM は 932 とみなす
// - ごみ箱・プロセスの一覧・ファイルを開く・Edge・窓は使えない（失敗か空を返す）

pub use crate::types::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    HideWindow, Launched, MetadataAttrs, ProcInfo,
};
use chrono::{DateTime, Local};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

impl MetadataAttrs for std::fs::Metadata {
    fn file_attributes(&self) -> u32 {
        let mut a = 0;
        if self.is_dir() {
            a |= FILE_ATTRIBUTE_DIRECTORY;
        }
        if self.file_type().is_symlink() {
            a |= FILE_ATTRIBUTE_REPARSE_POINT;
        }
        if self.permissions().readonly() {
            a |= FILE_ATTRIBUTE_READONLY;
        }
        a
    }
}

impl HideWindow for std::process::Command {
    fn hide_window(&mut self) -> &mut Self {
        self
    }
}

/// 短い名前はないので、そのまま
pub fn short_path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// 名前付き Mutex の代わり。一時フォルダの「<名前>.lock」に鍵をかける（ほかのプロセスとも効く。プロセスが終われば鍵は外れる）。
/// ファイルは消さない（消すと、同時に開いたもう片方が別のファイルに鍵をかけてしまう）
pub struct InstanceMutex {
    file: Option<std::fs::File>,
}

impl InstanceMutex {
    pub fn try_acquire(name: &str) -> std::io::Result<InstanceMutex> {
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
            .collect();
        let path = std::env::temp_dir().join(format!("{safe}.lock"));
        let file = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(path)?;
        let file = match file.try_lock() {
            Ok(()) => Some(file),
            Err(std::fs::TryLockError::WouldBlock) => None,
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        };
        Ok(InstanceMutex { file })
    }

    pub fn held(&self) -> bool {
        self.file.is_some()
    }

    pub fn release(&mut self) {
        if let Some(f) = self.file.take() {
            let _ = f.unlock();
        }
    }
}

impl Drop for InstanceMutex {
    fn drop(&mut self) {
        self.release();
    }
}

/// 名前付き Mutex を取るまで待ち、closure を動かしてから手放す（同じプロセスの中だけで効く）
pub fn with_named_mutex<T>(name: &str, f: impl FnOnce() -> T) -> T {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let lock = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(name.to_string())
        .or_default()
        .clone();
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// そのプロセスが動いているか（/proc があればそれで見る）
pub fn process_alive(pid: u32) -> bool {
    pid != 0 && (pid == std::process::id() || Path::new(&format!("/proc/{pid}")).exists())
}

/// 知らせの窓の代わり（標準エラーに書く）
pub fn error_box(text: &str, caption: &str) {
    eprintln!("{caption}: {text}");
}

/// 短い名前はないので、そのまま
pub fn long_path(p: &Path) -> PathBuf {
    p.to_path_buf()
}

/// 名前を変える（先に同じ名前のものがあれば変えずに失敗する）
pub fn move_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "同じ名前のものがあります"));
    }
    std::fs::rename(from, to)
}

/// 文字コード（932 など）のバイト列を文字にする（表せないバイトは置き換える）
pub fn decode_codepage(bytes: &[u8], codepage: u32) -> String {
    let enc = match codepage {
        932 => encoding_rs::SHIFT_JIS,
        20932 | 51932 => encoding_rs::EUC_JP,
        50220..=50222 => encoding_rs::ISO_2022_JP,
        1252 => encoding_rs::WINDOWS_1252,
        65001 => encoding_rs::UTF_8,
        _ => return String::from_utf8_lossy(bytes).into_owned(),
    };
    enc.decode_without_bom_handling(bytes).0.into_owned()
}

/// OEM の文字コード（日本語の Windows と同じく 932 とみなす）
pub fn decode_oem(bytes: &[u8]) -> String {
    decode_codepage(bytes, 932)
}

/// ドライブの種類はないので、いつも固定ドライブとみなす
pub fn drive_is_fixed(_root: &str) -> bool {
    true
}

/// ごみ箱は使えない（消してしまわないよう、失敗にする）
pub fn recycle(_path: &str) -> Result<(), String> {
    Err("この OS ではごみ箱へ送れません".into())
}

/// ファイル・フォルダの実体の印（デバイスの番号＋ i ノードの番号）。取れなければ ""
pub fn file_identity(path: &str) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(m) = std::fs::metadata(path) {
            return format!("{:08X}:{:016X}", m.dev(), m.ino());
        }
    }
    let _ = path;
    String::new()
}

/// 名前の型（* と ?。大文字小文字は区別しない）に当たるか
fn wildcard(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|i| wildcard(rest, &name[i..])),
        Some(('?', rest)) => !name.is_empty() && wildcard(rest, &name[1..]),
        Some((c, rest)) => name
            .split_first()
            .is_some_and(|(n, nr)| c.to_lowercase().eq(n.to_lowercase()) && wildcard(rest, nr)),
    }
}

/// dir の直下で pattern に当たるファイル（dirs なら フォルダ）の名前（読んだ順）
pub fn find_names(dir: &str, pattern: &str, dirs: bool) -> Vec<String> {
    let pat: Vec<char> = pattern.chars().collect();
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() == dirs))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| wildcard(&pat, &n.chars().collect::<Vec<_>>()))
        .collect()
}

/// dir の直下に、pattern に当たるファイル（dirs なら フォルダ）があるか
pub fn has_match(dir: &str, pattern: &str, dirs: bool) -> bool {
    !find_names(dir, pattern, dirs).is_empty()
}

/// 小文字にして比べ、同じならそのままの並び（国の設定の並びではない）
pub fn compare_culture_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

/// プロセスの一覧は取れない
pub fn process_snapshot() -> Result<Vec<ProcInfo>, String> {
    Err("この OS ではプロセスの一覧を取れません".into())
}

pub fn process_created(_pid: u32) -> Option<DateTime<Local>> {
    None
}

/// ファイルをそのまま起動する（関連付けはない）
pub fn shell_launch(file: &str, dir: &str) -> Result<Option<Launched>, String> {
    let child = std::process::Command::new(file)
        .current_dir(dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(Some((child.id(), None)))
}

pub fn process_names() -> Vec<String> {
    Vec::new()
}

/// ファイルや URL を開けない
pub fn shell_open(_file: &str, _params: Option<&str>) -> bool {
    false
}

/// 窓を前に出す決まりはない
pub fn allow_foreground(_pid: u32) {}

pub fn process_name(_pid: u32) -> Option<String> {
    None
}

pub fn processes_in_my_session(_is_name: impl Fn(&str) -> bool) -> Vec<u32> {
    Vec::new()
}

pub fn pids_with_main_window() -> HashSet<u32> {
    HashSet::new()
}

/// 待てない（プロセスは見えない）ので、終わったとみなす
pub fn wait_exit_or_kill(_pid: u32, _ms: u32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_in_process() {
        let mut a = InstanceMutex::try_acquire("owned-platform-test").unwrap();
        assert!(a.held());
        assert!(!InstanceMutex::try_acquire("owned-platform-test").unwrap().held());
        a.release();
        assert!(InstanceMutex::try_acquire("owned-platform-test").unwrap().held());
        assert_eq!(with_named_mutex("x", || 5), 5);
    }

    #[test]
    fn names_and_codes() {
        let d = crate::testutil::temp_dir("portable-find");
        std::fs::write(d.join("a.EXE"), "x").unwrap();
        std::fs::write(d.join("b.txt"), "x").unwrap();
        std::fs::create_dir_all(d.join("c.exe")).unwrap();
        assert_eq!(find_names(&d.to_string_lossy(), "*.exe", false), vec!["a.EXE"]);
        assert!(has_match(&d.to_string_lossy(), "c.*", true));
        assert!(move_no_replace(&d.join("b.txt"), &d.join("a.EXE")).is_err());
        assert_eq!(decode_codepage(&[0x89, 0xCB, 0x8B, 0xF3], 932), "架空");
        assert_eq!(decode_codepage(&[0xB2, 0xCD, 0xB6, 0xF5], 51932), "架空");
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0));
        let _ = std::fs::remove_dir_all(&d);
    }
}
