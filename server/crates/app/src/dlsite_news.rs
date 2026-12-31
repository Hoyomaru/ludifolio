// DLsite の更新情報（crates/core の dlsite_news.rs）を、いつ尋ねるか。
// 設定で選んだときだけ、見張り（watch.rs）から見て、尋ねる作品（7 日に 1 回）があれば別のスレッドで 1 つずつ尋ねる。
// 裏の処理（jobs）にしないのは、数分かかり、その間ほかの処理（取り込みなど）を断ることになるため

use crate::fsx;
use crate::library;
use crate::server::App;
use crate::settings;
use crate::updates;
use ludifolio_core::dlsite_news::{due, read_news, update_news};
use platform::clock::Timestamp;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// つながらなかったあと、また尋ねるまで
const RETRY_AFTER: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub struct NewsState {
    looked_at: Option<Instant>,
    /// 尋ねているスレッド。続けて取れずにやめたら false を返す
    asking: Option<JoinHandle<bool>>,
    failed_at: Option<Instant>,
    /// 尋ねるのをやめてほしい（終わるとき・設定で切ったとき）
    stop: Arc<AtomicBool>,
}

fn now() -> i64 {
    Timestamp::now().as_second()
}

/// 見張りから呼ぶ（操作の順番 serial を持ってから）。尋ねる作品があれば、別のスレッドで始める
pub(crate) fn tick(app: &App) {
    let mut st = app.dlsite_news();
    let every = Duration::from_millis(app.args.dlsite_look_ms);
    if st.looked_at.is_some_and(|t| t.elapsed() < every) {
        return;
    }
    st.looked_at = Some(Instant::now());
    let on = settings::current(app).is_ok_and(|s| s.dlsite_news);
    if let Some(h) = st.asking.take() {
        if !h.is_finished() {
            st.stop.store(!on, Ordering::Relaxed);
            st.asking = Some(h);
            return;
        }
        st.failed_at = (!h.join().unwrap_or(false)).then(Instant::now);
    }
    if !on || st.failed_at.is_some_and(|t| t.elapsed() < RETRY_AFTER) {
        return;
    }
    // 読めない（ほかのソフトが開いているなど）ときは、次に見たときにまた試す
    let path = app.paths.dlsite_news.clone();
    let (Ok(web), Ok(news)) = (updates::read_now(app), read_news(&path)) else {
        return;
    };
    let codes = due(web.owned.iter().map(|o| o.code.as_str()), &news, now());
    if codes.is_empty() {
        return;
    }
    let Ok(fake) = library::fake_covers(app) else { return };
    let data_dir = app.paths.data_dir.clone();
    let stop = Arc::new(AtomicBool::new(false));
    st.stop = stop.clone();
    st.asking = Some(std::thread::spawn(move || {
        let (fetch, gap) = library::cover_fetch(fake);
        let r = update_news(&codes, &path, fetch.as_ref(), gap, now, || stop.load(Ordering::Relaxed));
        if let Err(e) = &r {
            fsx::write_log(&data_dir, &format!("DLsite の更新情報を取れませんでした\n{e}"));
        }
        r.is_ok()
    }));
}

/// 終わるとき。通信の途中かもしれないので、終わるのは待たない（横に書いてから差し替えるので、途中で切れても壊れない）
pub(crate) fn stop(app: &App) {
    app.dlsite_news().stop.store(true, Ordering::Relaxed);
}
