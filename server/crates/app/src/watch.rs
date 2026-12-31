// 終わり方の見張り（待ち受けている間、200 ミリ秒ごとに呼ぶ）。
// 窓を開いているときは、窓を閉じるまで終わらない（main.rs が終わる合図を出す）。
// 窓を開かないとき（-NoBrowser。テスト用）だけ、合図（/api/ping）が途絶えたら自分で終わる。
// 終わる合図のあとも、動いている処理があれば区切りまで待つ。
// 待つ間も要求には答える（処理の様子を聞ける・2 つ目の起動が「動いている」と分かる）。
// 待たずに打ち切ると、消している途中で止まり、記録や links.json が書かれないことがある

use crate::server::App;
use crate::{dlsite_news, heronite, updates};
use std::time::{Duration, Instant};

/// 見張る間の 200 ミリ秒ごとの間隔
pub const TICK: Duration = Duration::from_millis(200);

pub struct Watch {
    stop_until: Option<Instant>,
    last_loop: Instant,
}

impl Default for Watch {
    fn default() -> Self {
        Watch {
            stop_until: None,
            last_loop: Instant::now(),
        }
    }
}

impl Watch {
    /// 毎回の見張り：裏の処理の後始末・AS の途中の結果・DLsite の更新情報・Heronite に渡す写し・遊んでいるゲーム（終わったらセーブを退避）・（窓を開かないとき）合図が途絶えたか
    pub fn tick(&mut self, app: &App) {
        // 操作が動いている間は待たずに次の回にする（後始末は操作の入口でも行う）
        if let Ok(_g) = app.serial.try_lock() {
            app.complete_finished_jobs();
            // AS の途中の結果は、送られてこなくなっても 30 秒たてば書く
            updates::save_pending_logged(app, false);
            // 設定で選んであれば、DLsite の更新情報を尋ねる
            dlsite_news::tick(app);
            // ライブラリが変わっていれば、Heronite に渡す写しも書き直す
            heronite::tick(app);
            // 遊んでいるゲームを PlayPollSeconds ごとに確かめる
            let due = {
                let ps = app.play();
                !ps.sessions.is_empty() && ps.checked_at.elapsed() >= Duration::from_secs(app.args.play_poll_seconds)
            };
            if due {
                app.play_tick();
            }
            app.save_ended();
        }
        if !app.has_window() {
            self.stop_when_idle(app);
        }
    }

    /// 合図が途絶えていたら、終わる合図を出す
    fn stop_when_idle(&mut self, app: &App) {
        let now = Instant::now();
        let playing = !app.play().sessions.is_empty();
        let idle = app.args.idle_seconds;
        let mut life = app.life();
        // スリープ・休止から戻った直後に「合図が途絶えた」とみなして終わらない
        if now.duration_since(self.last_loop) > Duration::from_secs(30) {
            life.last_ping = now;
        }
        self.last_loop = now;
        if life.running {
            // 最初の合図までは長めに待つ。遊んでいるゲームがあれば、遊び終わってから終わる
            let limit = if life.ping_seen { idle } else { idle.max(120) };
            if now.duration_since(life.last_ping) > Duration::from_secs(limit) && !playing {
                life.running = false;
            }
        }
    }

    /// 終わる合図のあとか。初めて気づいたときは、AS の途中の結果を書き、
    /// 裏の処理に止まるよう頼む。終わってよいなら true
    pub fn quit_step(&mut self, app: &App) -> bool {
        if app.running() {
            return false;
        }
        let now = Instant::now();
        if self.stop_until.is_none() {
            {
                let _g = app.serial.lock().unwrap_or_else(|e| e.into_inner());
                updates::save_pending_logged(app, true);
            }
            self.stop_until = Some(now + Duration::from_secs(app.args.quit_wait_seconds));
            app.jobs.request_stop();
            dlsite_news::stop(app);
        }
        !app.jobs.is_busy() || self.stop_until.is_some_and(|u| now > u)
    }
}

/// 待ち受けを止めたあと：終わった処理の後始末と、AS の途中の結果を書けるだけ書く（途中で止まったときも）
pub fn finish(app: &App) {
    if let Ok(_g) = app.serial.try_lock() {
        app.complete_finished_jobs();
    }
    let _g = app.serial.lock().unwrap_or_else(|e| e.into_inner());
    updates::save_pending_logged(app, true);
    heronite::finish(app);
    // 当てずに終えたパッチの、展開したものを片付ける
    crate::import::discard_patch(app);
}
