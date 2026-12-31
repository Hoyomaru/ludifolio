// Heronite（ゲームのランチャー）の拡張機能（heronite\）に、ライブラリの写し（data\playnite.json）を書き直したと知らせる。
// 拡張機能はファイルを見張れないので、動いている Heronite の exe に heronite:// の住所を渡す（二重起動になり、動いているほうへ引き渡されて終わる）。
// OS に住所を開いてもらう形にしないのは、動いていないときに Heronite を開いてしまうため

use platform::sys::{self, HideWindow, ProcInfo};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// 拡張機能（heronite\extension.toml の id）を呼ぶ住所。path は何でもよい
const SYNC: &str = "heronite://ext/ludifolio/sync";
/// 引き渡しは 0.1 秒ほどで終わる。まれに固まるので、これを過ぎたら止める（拡張機能は 15 分ごとにも見る）
const HANDOVER: Duration = Duration::from_secs(10);

/// 動いていれば知らせる。待たない。動いていない・失敗したときは何もしない（次に Heronite を開いたとき、拡張機能が自分で合わせる）
pub fn tell() {
    let Some(exe) = sys::process_snapshot().ok().and_then(|p| running(&p)) else {
        return;
    };
    let child = Command::new(exe)
        .arg(SYNC)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .hide_window()
        .spawn();
    if let Ok(mut child) = child {
        std::thread::spawn(move || {
            let since = Instant::now();
            while matches!(child.try_wait(), Ok(None)) {
                if since.elapsed() > HANDOVER {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }
}

/// 動いている Heronite の exe（入れた版は heronite-rs.exe、持ち運び版は heronite.exe）
fn running(procs: &[ProcInfo]) -> Option<PathBuf> {
    procs
        .iter()
        .map(|p| Path::new(&p.path))
        .find(|p| is_heronite(p))
        .map(Path::to_path_buf)
}

fn is_heronite(exe: &Path) -> bool {
    exe.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| ["heronite-rs.exe", "heronite.exe"].iter().any(|x| n.eq_ignore_ascii_case(x)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(id: u32, path: &str) -> ProcInfo {
        ProcInfo {
            id,
            parent_id: 0,
            path: path.into(),
            created: None,
        }
    }

    #[test]
    fn finds_only_heronite_itself() {
        // パスを取れないもの・横で動く手伝いの exe・フォルダ名だけが同じものは選ばない
        let others = [
            proc(4, ""),
            proc(10, "/heronite/helpers/heronite-ext-host.exe"),
            proc(11, "/heronite.exe/Game.exe"),
        ];
        assert_eq!(running(&others), None);
        for name in ["/Programs/Heronite/heronite-rs.exe", "/portable/Heronite.exe"] {
            let mut all = others.to_vec();
            all.push(proc(12, name));
            assert_eq!(running(&all), Some(PathBuf::from(name)));
        }
    }
}
