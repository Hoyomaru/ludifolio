// Edge のブックマークを、Edge が全部終わるのを待ってからバックアップで戻す（裏の処理の中で動く。bookmark_tools::restore が始める）。
// 前は自分の exe を「-Restore」付きで起動した別プロセス（その前は owned-restore.ps1）が待っていた。画面が Edge の中にあった
// ころは、Edge を閉じると画面もサーバーも終わったため。画面が GPUI の窓になったので、同じプロセスの中で待つ
// （docs/dev/history.md）。「やめる」は裏の処理の「やめる」（Ludifolio を閉じるときも、これで止まる）

use crate::args::Args;
use crate::bookmark_file;
use crate::bookmark_tools::Restored;
use crate::fsx;
use crate::jobs::{JobCtx, JobError};
use crate::shell::{self, BoxIcon};
use platform::sys;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Edge が終わるのをこれだけ待つ
pub const TIMEOUT: Duration = Duration::from_secs(600);
/// 窓のない Edge がこれだけ残っていたら、終わらせてよいか聞く
pub const END_BACKGROUND_AFTER: Duration = Duration::from_secs(20);

/// 前の版が別プロセスとのやりとりに使っていたファイル（起動したときに消す）
pub const OLD_STATUS_FILES: &[&str] = &["restore-status.json", "restore-status.json.cancel"];

/// Edge が終わるのを待つやり方（テストでは、待つプロセスの名前・時間・答えを変える）
#[derive(Clone)]
pub struct EdgeWait {
    /// このプロセスが全部終わるのを待つ（.exe なし。空なら待たない）
    pub process: String,
    pub timeout: Duration,
    pub end_background_after: Duration,
    /// 「裏の Edge を終わらせて戻しますか？」の答え（はいなら真）
    pub ask_end_background: Arc<dyn Fn() -> bool + Send + Sync>,
    /// 終わったら知らせの窓を出す（戻した・時間切れ・失敗。やめたときは出さない）
    pub notify: bool,
}

impl EdgeWait {
    /// 起動の引数から：-SkipBrowserCheck なら待たない、-NoBrowser（画面を開かないテスト）なら知らせの窓を出さず、聞かれたら「いいえ」
    pub fn for_args(a: &Args) -> EdgeWait {
        let ui = !a.no_browser;
        EdgeWait {
            process: if a.skip_browser_check { String::new() } else { "msedge".into() },
            timeout: TIMEOUT,
            end_background_after: END_BACKGROUND_AFTER,
            ask_end_background: Arc::new(move || ui && shell::ask_box(ASK_END_BACKGROUND)),
            notify: ui,
        }
    }
}

const ASK_END_BACKGROUND: &str = "Edge の窓は全部閉じましたが、Edge が裏で動き続けています（スタートアップ ブーストや、閉じても拡張機能を動かし続ける設定のため）。\n\n裏の Edge を終わらせて、ブックマークを戻しますか？\n（「いいえ」なら、Edge が終わるのをそのまま待ちます）";

/// 前の版が残した状態のファイルを消す（起動したときに呼ぶ。なければ何もしない）
pub fn remove_old_status(data_dir: &Path) {
    for name in OLD_STATUS_FILES {
        let _ = std::fs::remove_file(data_dir.join(name));
    }
}

fn leaf(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 待つ間に起きたこと
enum Waited {
    /// 待つものがいなくなった
    Gone,
    /// 時間切れ
    Timeout,
}

struct Waiter<'a> {
    ctx: &'a JobCtx<'a>,
    w: &'a EdgeWait,
}

impl Waiter<'_> {
    /// 待つプロセス（この Windows のサインインの分だけ。ほかのユーザーの Edge は見ない）
    fn waiting(&self) -> Vec<u32> {
        if self.w.process.is_empty() {
            return Vec::new();
        }
        sys::processes_in_my_session(|stem| crate::title::ci_eq(stem, &self.w.process))
    }

    fn any_window(pids: &[u32]) -> bool {
        let w = sys::pids_with_main_window();
        pids.iter().any(|p| w.contains(p))
    }

    /// 窓が全部閉じているのに裏で動き続けている Edge（スタートアップ ブーストなど）を、聞いてから終わらせる。
    /// 終わらせたら Ok(true)。聞いている間に「やめる」が押されたら Err(Cancelled)
    fn stop_background_if_allowed(&self) -> Result<bool, JobError> {
        let procs = self.waiting();
        if procs.is_empty() || Self::any_window(&procs) {
            return Ok(false);
        }
        if !(self.w.ask_end_background)() {
            return Ok(false);
        }
        // 聞いている間に「やめる」が押されていたら、Edge を終わらせない
        self.ctx.check_cancel()?;
        // 聞いている間に窓を開いていたら、終わらせない
        let procs = self.waiting();
        if Self::any_window(&procs) {
            return Ok(false);
        }
        for pid in procs {
            sys::wait_exit_or_kill(pid, 0);
        }
        std::thread::sleep(Duration::from_secs(1));
        Ok(true)
    }

    /// 待つプロセスが全部終わるまで待つ。「やめる」が押されたら Err(Cancelled)
    fn wait(&self) -> Result<Waited, JobError> {
        let start = Instant::now();
        let until = start + self.w.timeout;
        let mut asked = false;
        loop {
            self.ctx.check_cancel()?;
            if self.waiting().is_empty() {
                if self.w.process.is_empty() {
                    return Ok(Waited::Gone);
                }
                // 閉じた直後にまた起動することがあるので、少しおいてもう一度確かめる
                std::thread::sleep(Duration::from_secs(2));
                if self.waiting().is_empty() {
                    return Ok(Waited::Gone);
                }
            }
            let now = Instant::now();
            if now >= until {
                return Ok(Waited::Timeout);
            }
            let left = (until - now).as_secs().div_ceil(60).max(1);
            self.ctx.message(format!(
                "Edge が全部終わるのを待っています（あと {left} 分）。Edge の窓を全部閉じると、ブックマークを戻します。"
            ));
            if !asked && start.elapsed() >= self.w.end_background_after {
                let procs = self.waiting();
                // 窓のある Edge が残っているうちは聞かない（聞くのは、窓が全部閉じたあと 1 回だけ）
                if !procs.is_empty() && !Self::any_window(&procs) {
                    asked = true;
                    if self.stop_background_if_allowed()? {
                        continue;
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// timeout を分にする（[math]::Round と同じく、ちょうど半分は偶数へ。1 分より短くても 1 分）
fn minutes(timeout: Duration) -> u64 {
    (timeout.as_secs_f64() / 60.0).round_ties_even().max(1.0) as u64
}

fn restore_inner(ctx: &JobCtx, src: &Path, target: &Path, backup_dir: &Path, w: &EdgeWait) -> Result<Restored, JobError> {
    let file = target.to_string_lossy().into_owned();
    if !src.is_file() {
        return Err(JobError::User(format!("戻すバックアップが見つかりません（{}）。", leaf(src))));
    }
    ctx.message("Edge が全部終わるのを待っています。Edge の窓を全部閉じると、ブックマークを戻します。");
    if let Waited::Timeout = (Waiter { ctx, w }).wait()? {
        return Ok(Restored::TimedOut {
            file,
            minutes: minutes(w.timeout),
        });
    }
    // 戻す直前にもう一度（Edge が終わるのを待つ最後の 2 秒の間に押されたとき）。戻し始めたら止めない
    ctx.check_cancel()?;
    ctx.message("ブックマークを戻しています…");
    let before = bookmark_file::backup_file(target, backup_dir, "before-restore")
        .map_err(|e| JobError::User(format!("ブックマークのバックアップを取れません: {}", fsx::error_text(&e))))?;
    fsx::replace_with_copy(src, target).map_err(|e| {
        JobError::User(format!(
            "バックアップを戻せません（ブックマークは前のままです）: {}",
            fsx::error_text(&e)
        ))
    })?;
    Ok(Restored::Done {
        file,
        before: leaf(&before),
    })
}

/// 終わったときの知らせの窓の文と印（やめたときは出さない）
fn note_for(r: &Result<Restored, JobError>) -> Option<(String, BoxIcon)> {
    match r {
        Ok(Restored::Done { before, .. }) => Some((
            format!("Edge のブックマークを戻しました。Edge を起動して確かめてください。\n\n戻す前の分は {before} に残してあります。"),
            BoxIcon::Information,
        )),
        Ok(Restored::TimedOut { minutes, .. }) => Some((
            format!(
                "{minutes} 分たっても Edge が終わらなかったので、ブックマークは戻していません。\n\nEdge は、窓を全部閉じても裏で動き続けることがあります（タスクトレイのアイコンや、設定の「スタートアップ ブースト」「Microsoft Edge が終了してもバックグラウンドの拡張機能とアプリの実行を続行する」）。それも終わらせてから、もう一度戻してください。"
            ),
            BoxIcon::Warning,
        )),
        Ok(Restored::BrowserRunning { .. }) | Err(JobError::Cancelled) => None,
        Err(JobError::User(m) | JobError::Bug(m)) => Some((format!("Edge のブックマークを戻せませんでした。\n\n{m}"), BoxIcon::Error)),
    }
}

/// Edge が全部終わるのを待ってから、src（バックアップ）で target（Edge の Bookmarks）を上書きする。
/// 戻す前の分は backup_dir に残す。やめたら Err(Cancelled)（戻さない）。
/// w.notify なら、終わったときに知らせの窓を出す（Edge を閉じたあとは Ludifolio の窓を見ていないことが多いので）。
/// 窓は別のスレッドで出し、閉じるのを待たずに処理を終える
pub fn wait_and_restore(ctx: &JobCtx, src: &Path, target: &Path, backup_dir: &Path, w: &EdgeWait) -> Result<Restored, JobError> {
    let r = restore_inner(ctx, src, target, backup_dir, w);
    if w.notify
        && let Some((text, icon)) = note_for(&r)
    {
        std::thread::spawn(move || shell::note_box(&text, icon));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_round_like_powershell() {
        assert_eq!(minutes(TIMEOUT), 10);
        assert_eq!(minutes(Duration::from_secs(2)), 1);
        assert_eq!(minutes(Duration::from_secs(90)), 2);
        assert_eq!(minutes(Duration::from_secs(150)), 2);
    }

    #[test]
    fn notes_only_when_something_happened() {
        let done = Ok(Restored::Done {
            file: "x".into(),
            before: "Bookmarks-Edge-before-restore-1".into(),
        });
        assert!(note_for(&done).unwrap().0.contains("before-restore-1"));
        let late = Ok(Restored::TimedOut {
            file: "x".into(),
            minutes: 10,
        });
        assert!(note_for(&late).unwrap().0.starts_with("10 分"));
        assert!(note_for(&Err(JobError::Cancelled)).is_none());
        assert!(note_for(&Err(JobError::User("理由".into()))).unwrap().0.contains("理由"));
    }

    #[test]
    fn args_decide_wait_and_notice() {
        let a = Args {
            skip_browser_check: true,
            no_browser: true,
            ..Args::default()
        };
        let w = EdgeWait::for_args(&a);
        assert!(w.process.is_empty() && !w.notify && !(w.ask_end_background)());
        let w = EdgeWait::for_args(&Args::default());
        assert_eq!((w.process.as_str(), w.timeout, w.notify), ("msedge", TIMEOUT, true));
    }
}
