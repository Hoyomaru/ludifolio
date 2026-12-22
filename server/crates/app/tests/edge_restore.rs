// Edge のブックマークを、Edge が全部終わるのを待ってから戻す（裏の処理「restore」。src/edge_restore.rs）。
// 前は exe を「-Restore」付きで起動した別プロセスが待っていたので、crates/bin/tests/restore.rs で exe を動かして確かめていた。
// 今は同じプロセスの中で待つので、App を作って画面と同じ型のある操作から確かめる。
// Edge の代わりに、写した ping（FakeWait）を待たせる。プロセスの名前で待つ・終わらせるのは Windows だけなので、それを使うものは Windows だけで回す。
// 作品名・パスはすべて架空のもの

mod common;
use common::*;
use ludifolio_app::bookmark_tools::{self, Restored};
use ludifolio_app::edge_restore::{self, EdgeWait};
use ludifolio_app::jobs::{JobHost, JobId, JobResult, JobState, JobView};
use ludifolio_app::server;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const NAME: &str = "Bookmarks-Edge-20260101-000000";

struct Edge {
    srv: Srv,
    /// 戻し先（Edge のブックマークの置き場の形）
    edge: PathBuf,
    backups: PathBuf,
}

/// Edge のブックマーク（今は RJ01999999 に変わっている）と、戻すバックアップ（RJ01000001 のある元の分）
fn setup(name: &str, watching: bool) -> Edge {
    let t = temp_dir(name);
    let data = t.join("data");
    let edge = t.join("Microsoft").join("Edge").join("User Data").join("Default").join("Bookmarks");
    new_test_bookmarks(&edge, false);
    new_check_data(&data, &edge, &[&t.join("ゲーム9")], false);
    let backups = data.join("bookmark-backups");
    mkdirs(&[&backups]);
    std::fs::copy(&edge, backups.join(NAME)).unwrap();
    let changed = std::fs::read_to_string(&edge).unwrap().replace("RJ01000001", "RJ01999999");
    write(&edge, &changed);
    let srv = if watching {
        Srv::start_watching(&data, |_| {})
    } else {
        Srv::start(&data, |_| {})
    };
    Edge { srv, edge, backups }
}

/// 待ち方（知らせの窓は出さない。裏の Edge を終わらせてよいかの答えは yes）
fn wait_for(process: &str, timeout_secs: u64, end_background_secs: u64, yes: bool) -> EdgeWait {
    EdgeWait {
        process: process.into(),
        timeout: Duration::from_secs(timeout_secs),
        end_background_after: Duration::from_secs(end_background_secs),
        ask_end_background: Arc::new(move || yes),
        notify: false,
    }
}

impl Edge {
    fn set_wait(&self, w: EdgeWait) {
        *self.srv.app.edge_wait.lock().unwrap() = w;
    }

    /// 戻す処理を始める（画面と同じ型のある操作）
    fn start(&self) -> Result<JobId<Restored>, String> {
        server::run(&self.srv.app, "戻す", true, |app| bookmark_tools::restore(app, NAME, ""))
    }

    fn edge_text(&self) -> String {
        std::fs::read_to_string(&self.edge).unwrap()
    }

    fn restored(&self) -> bool {
        self.edge_text().contains("RJ01000001")
    }

    /// 裏の処理の様子
    fn view(&self, id: &str) -> JobView {
        self.srv.app.jobs.get(id).unwrap().view()
    }

    /// 裏の処理が終わるまで待つ
    fn finish(&self, id: &JobId<Restored>) -> JobView {
        assert!(
            wait_until(90, || self.view(id).state != JobState::Running),
            "戻す処理が終わりません"
        );
        self.view(id)
    }

    /// 終わった処理の結果（done でなければ止める）
    fn result(&self, id: &JobId<Restored>) -> Restored {
        let j = self.finish(id);
        assert_eq!(j.state, JobState::Done, "{j:?}");
        id.result(&j).unwrap()
    }

    /// 処理が Edge を待ち始めるまで待つ
    #[cfg(windows)]
    fn wait_waiting(&self, id: &str) {
        assert!(
            wait_until(20, || self.view(id).message.contains("待っています")),
            "待ち始めません: {:?}",
            self.view(id)
        );
    }
}

/// バックアップの置き場の、戻す前の分（Bookmarks-*before-restore-*）
fn before_files(bk: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(bk)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains("before-restore-"))
        .map(|e| e.path())
        .collect()
}

#[test]
fn restores_at_once_when_nothing_to_wait() {
    // It: 待つものがなければすぐ戻し、戻す前の分も残す
    let e = setup("er-now", false);
    e.set_wait(wait_for("", 20, 20, false));
    let before_text = e.edge_text();
    let id = e.start().unwrap();
    let Restored::Done { file, before } = e.result(&id) else { panic!() };
    assert_eq!(file, s(&e.edge));
    assert!(e.restored());
    let kept = before_files(&e.backups);
    assert_eq!(kept.len(), 1);
    assert_eq!(before, kept[0].file_name().unwrap().to_string_lossy());
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), before_text);
    assert!(!bookmark_tools::restore_running(&e.srv.app));
}

/// 戻す途中で書けなくても、ブックマークは前のまま残る
#[cfg(windows)]
#[test]
fn keeps_bookmarks_when_restore_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    let e = setup("er-held", false);
    e.set_wait(wait_for("", 20, 20, false));
    let before = e.edge_text();
    // 読むのと書くのは許し、差し替えだけ断る（FILE_SHARE_READ | FILE_SHARE_WRITE）。前は、ここで直接上書きしていた
    let f = std::fs::OpenOptions::new().read(true).share_mode(3).open(&e.edge).unwrap();
    let id = e.start().unwrap();
    let j = e.finish(&id);
    drop(f);
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    assert!(j.error.contains("前のままです"), "{j:?}");
    assert_eq!(e.edge_text(), before);
    assert_eq!(before_files(&e.backups).len(), 1);
}

#[test]
fn fails_without_backup() {
    // It: バックアップがなければ失敗で、理由を返す（戻す操作は始める前にも確かめるので、待つ所を直接呼ぶ）
    let t = temp_dir("er-missing");
    let target = t.join("Bookmarks");
    write(&target, "今の中身");
    let host = JobHost::default();
    let (src, tgt, bk) = (t.join("ない"), target.clone(), t.clone());
    let w = wait_for("", 20, 20, false);
    let id = host
        .start_for::<Restored>(
            "restore",
            Box::new(move |ctx| edge_restore::wait_and_restore(ctx, &src, &tgt, &bk, &w).map(JobResult::into_value)),
        )
        .unwrap();
    assert!(wait_until(20, || host.get(&id).unwrap().view().state != JobState::Running));
    let j = host.get(&id).unwrap().view();
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    assert!(j.error.contains("バックアップ"), "{j:?}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "今の中身");
}

#[test]
fn removes_old_status_files_on_start() {
    // It: 起動したとき、前の版が残した状態のファイルを消す
    let t = temp_dir("er-old");
    let data = t.join("data");
    write(&data.join("restore-status.json"), r#"{"state":"waiting","pid":0}"#);
    write(&data.join("restore-status.json.cancel"), "cancel");
    let _srv = Srv::start(&data, |_| {});
    assert!(!data.join("restore-status.json").exists());
    assert!(!data.join("restore-status.json.cancel").exists());
}

#[cfg(windows)]
#[test]
fn times_out_when_edge_stays() {
    // It: 待つプロセスが終わらなければ時間切れで、ファイルは変えない
    let e = setup("er-timeout", false);
    let fake = FakeWait::new(&e.backups.join("fake"));
    let mut ping = fake.start(30);
    e.set_wait(wait_for(&fake.name, 2, 60, false));
    let id = e.start().unwrap();
    let r = e.result(&id);
    kill(&mut ping);
    assert!(matches!(r, Restored::TimedOut { minutes: 1, .. }), "{r:?}");
    assert!(!e.restored());
}

#[cfg(windows)]
#[test]
fn restores_after_edge_ends() {
    // It: 待つプロセスが終わったら戻す
    let e = setup("er-ends", false);
    let fake = FakeWait::new(&e.backups.join("fake"));
    let mut ping = fake.start(3);
    e.set_wait(wait_for(&fake.name, 30, 60, false));
    let id = e.start().unwrap();
    e.wait_waiting(&id);
    let r = e.result(&id);
    assert!(ping.try_wait().unwrap().is_some());
    assert!(matches!(r, Restored::Done { .. }), "{r:?}");
    assert!(e.restored());
}

#[cfg(windows)]
#[test]
fn ends_background_edge_when_answered_yes() {
    // It: 窓のないプロセスが裏で動き続けるなら、聞いて（はい）終わらせてから戻す
    let e = setup("er-yes", false);
    let fake = FakeWait::new(&e.backups.join("fake"));
    let mut ping = fake.start(60);
    e.set_wait(wait_for(&fake.name, 30, 1, true));
    let id = e.start().unwrap();
    let r = e.result(&id);
    let ended = ping.try_wait().unwrap().is_some();
    kill(&mut ping);
    assert!(matches!(r, Restored::Done { .. }), "{r:?}");
    assert!(ended);
    assert!(e.restored());
}

#[cfg(windows)]
#[test]
fn cancel_while_waiting_does_not_restore() {
    // It: 待っている間は、ほかの処理を断る
    // It: 待っている間にやめたら、戻さずに cancelled
    let e = setup("er-cancel", false);
    let fake = FakeWait::new(&e.backups.join("fake"));
    let mut ping = fake.start(60);
    e.set_wait(wait_for(&fake.name, 60, 60, false));
    let id = e.start().unwrap();
    e.wait_waiting(&id);
    assert!(bookmark_tools::restore_running(&e.srv.app));
    let second = e.start().unwrap_err();
    assert!(second.contains("ほかの処理が動いています"), "{second}");
    e.srv.app.jobs.cancel(&id);
    let j = e.finish(&id);
    kill(&mut ping);
    assert_eq!(j.state, JobState::Cancelled, "{j:?}");
    assert!(!e.restored());
    assert!(before_files(&e.backups).is_empty());
    assert!(!bookmark_tools::restore_running(&e.srv.app));
}

#[cfg(windows)]
#[test]
fn cancel_right_after_start_does_not_restore() {
    // It: 始めた直後にやめても戻さない
    let e = setup("er-early", false);
    let fake = FakeWait::new(&e.backups.join("fake"));
    let mut ping = fake.start(60);
    e.set_wait(wait_for(&fake.name, 60, 60, false));
    let id = e.start().unwrap();
    e.srv.app.jobs.cancel(&id);
    let j = e.finish(&id);
    kill(&mut ping);
    assert_eq!(j.state, JobState::Cancelled, "{j:?}");
    assert!(!e.restored());
}

#[cfg(windows)]
#[test]
fn quitting_stops_waiting_without_restoring() {
    // It: 待っている間に終了（窓を閉じる）と、戻さずに終わる
    let e = setup("er-quit", true);
    let fake = FakeWait::new(&e.backups.join("fake"));
    let mut ping = fake.start(60);
    e.set_wait(wait_for(&fake.name, 60, 60, false));
    let id = e.start().unwrap();
    e.wait_waiting(&id);
    e.srv.app.life().running = false;
    let exited = e.srv.wait_exit(15);
    kill(&mut ping);
    assert!(exited, "終わりません");
    assert_eq!(e.view(&id).state, JobState::Cancelled);
    assert!(!e.restored());
}
