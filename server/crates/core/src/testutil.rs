// テストで使う部品：テストごとの一時フォルダ（短い名前は platform::sys::short_path）と、動いているゲームの作り物

use platform::clock;
use std::path::PathBuf;
use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// テストごとの一時フォルダ（呼ぶたびに別の名前。テストは同じプロセスの中で同時に動く）
pub fn temp_dir(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    static SWEEP: Once = Once::new();
    SWEEP.call_once(remove_old);
    let d = std::env::temp_dir().join(format!(
        "owned-web-test-{}-{}-{name}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 前に回したテストが残した一時フォルダを消す（1 日より古い物だけ。同時に動いているほかのテストの物には触らない）
fn remove_old() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(24 * 60 * 60)));
        if old && e.file_name().to_string_lossy().starts_with("owned-web-test-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// temp_dir と同じだが、短い名前（CI の一時フォルダは RUNNER~1 のようになっている）を長い名前に直したもの
pub fn long_temp_dir(name: &str) -> PathBuf {
    let d = temp_dir(name);
    let c = std::fs::canonicalize(&d).unwrap().to_string_lossy().into_owned();
    PathBuf::from(c.strip_prefix(r"\\?\").unwrap_or(&c))
}

/// 書いた日付（YYYY-MM-DD の正午）を付けたファイルを作る（展開した作品のファイルの作り物）
pub fn write_dated(path: &std::path::Path, text: &str, date: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    let noon = clock::parse_date(date).unwrap().at(12, 0, 0, 0);
    let at = std::time::SystemTime::try_from(clock::instant(noon).unwrap()).unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(at))
        .unwrap();
}

/// ほか（Playnite など）から起動されて動いているゲームの作り物：PING.EXE を exe の名前で写して動かす。手放すと終わらせる
#[cfg(windows)]
pub struct RunningGame(std::process::Child);

#[cfg(windows)]
impl RunningGame {
    pub fn start(exe: &std::path::Path) -> RunningGame {
        let system = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"));
        std::fs::copy(system.join("System32").join("PING.EXE"), exe).unwrap();
        let child = std::process::Command::new(exe)
            .args(["-n", "120", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        RunningGame(child)
    }
}

#[cfg(windows)]
impl Drop for RunningGame {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Windows の形（\ 区切り）で書いたパスを、この OS の区切りに直す（Windows ではそのまま）
pub fn win(p: &str) -> String {
    p.replace('\\', crate::pathsep::SEP_STR)
}
