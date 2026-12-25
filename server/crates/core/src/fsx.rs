// ファイルの読み書き：安全な書き込み（owned-core.ps1 の Write-TextFileSafely）、読めなかったファイルの写し
// （Save-BrokenCopy・Get-BrokenCopies）、失敗の記録（owned-web-core.ps1 の Write-OwnedLog）

use crate::pathsep::SEP;
use chrono::{Local, NaiveDateTime};
use regex::Regex;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::thread::sleep;
use std::time::Duration;

/// 文字列を UTF-8（BOM なし）でファイルに書く。書き方は write_bytes_safely
pub fn write_text_safely(path: &Path, text: &str) -> io::Result<()> {
    write_bytes_safely(path, text.as_bytes())
}

/// src の中身で dst を置き換える。src を全部読めてから書き始め、差し替えで書くので、途中で失敗しても dst は前のまま
pub fn replace_with_copy(src: &Path, dst: &Path) -> io::Result<()> {
    write_bytes_safely(dst, &fs::read(src)?)
}

/// 中身をファイルに書く。いったん横の .tmp に書き、ディスクに届いたのを待ってから差し替えるので、
/// 書いている途中で止まっても（電源が落ちても）元のファイルは壊れない。
/// ウイルス対策ソフトなどが一瞬ファイルを開いていると差し替えに失敗するので、少しずつ長く待って
/// 何回かやり直す（最大 5 回・合計約 2.5 秒）。フォルダが無いなど、待っても直らないものはすぐ返す
pub fn write_bytes_safely(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        // 待たずに差し替えると、直後に電源が落ちたとき、名前だけ新しくて中身が空のファイルが残ることがある
        f.sync_all()?;
        drop(f);
        // rename は、先にあれば置き換える（MoveFileExW の MOVEFILE_REPLACE_EXISTING）
        retry_io(|| fs::rename(&tmp, path))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 読み書きを、少しずつ長く待って何回かやり直す（最大 5 回・合計約 2.5 秒）。待っても直らないものはすぐ返す
pub fn retry_io<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for ms in [100u64, 200, 400, 800, 1000] {
        match f() {
            Err(e) if retryable(&e) => sleep(Duration::from_millis(ms)),
            r => return r,
        }
    }
    f()
}

fn retryable(e: &io::Error) -> bool {
    !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidFilename)
}

/// dir にファイルを書けるか（なければ作る）。元に戻せないことを始める前に、記録や退避の置き場を確かめる
pub fn check_can_write(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let probe = dir.join(format!("check-{}.tmp", crate::ids::hex(&crate::ids::random_bytes::<4>())));
    fs::write(&probe, b"")?;
    fs::remove_file(&probe)
}

/// 失敗の文言（末尾の「 (os error 5)」は外す。PowerShell 版の例外の文言に近づける）
pub fn error_text(e: &io::Error) -> String {
    let s = e.to_string();
    match s.rfind(" (os error ") {
        Some(i) if s.ends_with(')') => s[..i].trim_end().to_string(),
        _ => s,
    }
}

/// .NET Framework の [IO.Path]::GetFullPath（.. を解き、~ のある短い名前を長い名前に直す）。パスに使えない文字があれば None
pub fn full_path(p: &str) -> Option<String> {
    if p.is_empty() || p.chars().any(|c| c < ' ' || "\"<>|".contains(c)) {
        return None;
    }
    let abs = std::path::absolute(p).ok()?;
    Some(platform::sys::long_path(&abs).to_string_lossy().into_owned())
}

/// path が dirs のどれかの中にあるか（フォルダそのものは含めない。.. を解いてから比べ、大文字小文字は区別しない）。
/// owned-web-core.ps1 の Test-PathUnderDirs
pub fn path_under_dirs(path: &str, dirs: &[String]) -> bool {
    let Some(full) = full_path(path) else { return false };
    let full = crate::values::fold_ordinal(full.trim_end_matches(SEP));
    dirs.iter()
        .filter(|d| !d.is_empty())
        .any(|d| full_path(d).is_some_and(|b| full.starts_with(&crate::values::fold_ordinal(&format!("{}{SEP}", b.trim_end_matches(SEP))))))
}

/// 日時の印（Save-BrokenCopy と同じ形 yyyyMMdd-HHmmss-fff）
const STAMP: &str = "%Y%m%d-%H%M%S-%3f";

/// 起動してから写したファイル（同じ中身を、読むたびに何度も写さないように覚える）
static COPIED: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

/// 読めなかったファイルを、次の保存で上書きされる前に「<名前>.broken-<日時>.<拡張子>」として横に写す。
/// 同じ中身の写しがもうあれば増やさない（前に動かしたときの写しなら、日時だけを今にして、画面に知らせられるようにする）。
/// 戻り値: 写した先。元のファイルが無ければ None
pub fn save_broken_copy(path: &Path) -> io::Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let name = format!("{stem}.broken-{}{ext}", Local::now().format(STAMP));
    let dest = path.with_file_name(name);
    let mut copied = COPIED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(same) = same_broken_copy(path)? {
        if copied.iter().any(|(p, c)| p == path && *c == same) || fs::rename(&same, &dest).is_err() {
            return Ok(Some(same));
        }
    } else {
        fs::copy(path, &dest)?;
    }
    copied.retain(|(p, _)| p != path);
    copied.push((path.to_path_buf(), dest.clone()));
    Ok(Some(dest))
}

/// 中身の同じ写し
fn same_broken_copy(path: &Path) -> io::Result<Option<PathBuf>> {
    let (Some(dir), Some(file)) = (path.parent(), path.file_name()) else {
        return Ok(None);
    };
    let file = file.to_string_lossy();
    let mut text: Option<Vec<u8>> = None;
    for b in broken_copies(dir, NaiveDateTime::MIN).into_iter().rev().filter(|b| b.file == file) {
        let copy = dir.join(&b.copy);
        let now = match &text {
            Some(t) => t,
            None => text.insert(fs::read(path)?),
        };
        if fs::read(&copy).is_ok_and(|c| c == *now) {
            return Ok(Some(copy));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BrokenCopy {
    /// 元の名前
    pub file: String,
    /// 写しの名前
    pub copy: String,
}

static BROKEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?<n>.+)\.broken-(?<t>\d{8}-\d{6}-\d{3})(?<e>\.[^.]+)?$").unwrap());

/// dir にある、since より後に作った写し（名前の日時で見る）。写しの名前の順
pub fn broken_copies(dir: &Path, since: NaiveDateTime) -> Vec<BrokenCopy> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<BrokenCopy> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let c = BROKEN_RE.captures(&name)?;
            let at = NaiveDateTime::parse_from_str(&c["t"], STAMP).ok()?;
            if at <= since {
                return None;
            }
            let ext = c.name("e").map(|m| m.as_str()).unwrap_or("");
            Some(BrokenCopy {
                file: format!("{}{ext}", &c["n"]),
                copy: name,
            })
        })
        .collect();
    out.sort_by(|a, b| a.copy.cmp(&b.copy));
    out
}

/// 起動できなかったときや操作の不具合を書く記録の名前
pub const LOG_NAME: &str = "error.log";
/// 大きくなった記録を回す先（1 つ前の分）
pub const OLD_LOG_NAME: &str = "error.1.log";

/// error.log に日時を付けて足す。max_bytes を超えたら error.1.log に回す（1 つ前の分だけ残す）。
/// 書けなくても何もしない（記録のせいで画面の操作を失敗させない）
pub fn write_log(dir: &Path, text: &str) {
    write_log_max(dir, text, 524_288)
}

pub fn write_log_max(dir: &Path, text: &str, max_bytes: u64) {
    let _ = (|| -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let log = dir.join(LOG_NAME);
        if fs::metadata(&log).map(|m| m.len() > max_bytes).unwrap_or(false) {
            let old = dir.join(OLD_LOG_NAME);
            let _ = fs::remove_file(&old);
            fs::rename(&log, &old)?;
        }
        let is_new = !log.exists();
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&log)?;
        // PowerShell 5.1 の Add-Content -Encoding UTF8 と同じく、新しく作るときだけ BOM を付ける
        if is_new {
            f.write_all(b"\xEF\xBB\xBF")?;
        }
        let line = format!("{}  {}\r\n", Local::now().format("%Y-%m-%dT%H:%M:%S"), text);
        f.write_all(line.as_bytes())
    })();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("owned-web-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn safe_write_creates_and_replaces_without_bom() {
        let d = temp_dir("write");
        let p = d.join("設定.json");
        write_text_safely(&p, "{\"a\":1}").unwrap();
        write_text_safely(&p, "{\"a\":2}").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"{\"a\":2}");
        assert!(!d.join("設定.json.tmp").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn safe_write_fails_fast_without_folder() {
        let d = temp_dir("nofolder");
        let p = d.join("ない").join("x.json");
        assert!(write_text_safely(&p, "x").is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn replace_keeps_target_when_source_is_unreadable() {
        let d = temp_dir("replace");
        let (src, dst) = (d.join("写し"), d.join("Bookmarks"));
        fs::write(&dst, "前の中身").unwrap();
        assert!(replace_with_copy(&src, &dst).is_err());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "前の中身");
        fs::write(&src, [0xFF, 0x00, 0x41]).unwrap();
        replace_with_copy(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), [0xFF, 0x00, 0x41]);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn broken_copy_is_listed_after_since() {
        let d = temp_dir("broken");
        let p = d.join("settings.json");
        fs::write(&p, "{ 壊れた").unwrap();
        let before = Local::now().naive_local() - chrono::Duration::seconds(1);
        let copy = save_broken_copy(&p).unwrap().unwrap();
        let list = broken_copies(&d, before);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].file, "settings.json");
        assert_eq!(list[0].copy, copy.file_name().unwrap().to_string_lossy());
        assert!(broken_copies(&d, Local::now().naive_local() + chrono::Duration::seconds(1)).is_empty());
        // 同じ中身なら、何度読んでも写しは 1 つ。前に動かしたときの写しなら、日時を今にする
        assert_eq!(save_broken_copy(&p).unwrap().unwrap(), copy);
        COPIED.lock().unwrap().retain(|(x, _)| *x != p);
        std::thread::sleep(Duration::from_millis(5));
        let again = save_broken_copy(&p).unwrap().unwrap();
        assert_ne!(again, copy);
        assert_eq!(broken_copies(&d, before).len(), 1);
        // 中身が変われば、別に写す
        fs::write(&p, "{ また壊れた").unwrap();
        std::thread::sleep(Duration::from_millis(5));
        save_broken_copy(&p).unwrap().unwrap();
        assert_eq!(broken_copies(&d, before).len(), 2);
        assert!(save_broken_copy(&d.join("ない.json")).unwrap().is_none());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn log_rotates_and_starts_with_bom() {
        let d = temp_dir("log");
        write_log_max(&d, "一つ目", 10);
        let first = fs::read(d.join("error.log")).unwrap();
        assert!(first.starts_with(b"\xEF\xBB\xBF"));
        write_log_max(&d, "二つ目", 10);
        assert!(d.join("error.1.log").exists());
        let now = fs::read_to_string(d.join("error.log")).unwrap();
        assert!(now.contains("二つ目") && !now.contains("一つ目"));
        let _ = fs::remove_dir_all(&d);
    }
}
