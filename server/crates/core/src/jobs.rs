// 裏の処理（owned-jobs.ps1 と同じ決まり）。時間のかかる処理を別のスレッドで 1 つずつ回す。
// 画面は進み具合（message・done・total）を何度も聞き、「やめる」は cancel の印を立てるだけ。
// 処理は JobCtx に進み具合を書き、check_cancel() で区切りのよいところで止まる。戻り値が result になる。
// result は処理の種類を問わず同じ形で持ち、後始末（App::finisher）に渡すので JSON で持つ。処理を始める操作は JobId<R> を返し、
// 画面は R（処理の種類ごとの結果の型）で読む（JobId::result）。名前がちがえば黙って 0 にならず、読めないと知らせる

use platform::clock::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::any::Any;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

/// 処理が失敗したわけ
#[derive(Debug)]
pub enum JobError {
    /// 「やめる」で止まった
    Cancelled,
    /// 利用者向けの文言（画面にそのまま出す）
    User(String),
    /// バグ（中身をサーバーが記録に書く）
    Bug(String),
}

impl From<String> for JobError {
    fn from(s: String) -> Self {
        JobError::User(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Running => "running",
            JobState::Done => "done",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug)]
pub struct JobData {
    pub state: JobState,
    pub message: String,
    pub done: i64,
    pub total: i64,
    pub result: Value,
    pub error: String,
    /// バグのときの中身（記録に書く）
    pub error_detail: String,
    pub ended_at: Option<Timestamp>,
    /// 後始末（finisher）を済ませたか
    pub finished: bool,
    /// 失敗を記録に書いたか
    pub logged: bool,
    /// JSON にしない中身（候補の一覧など大きなもの）。後始末（finisher）が受け取る
    pub payload: Option<Payload>,
}

/// 裏の処理から後始末に渡す、型のある中身
pub struct Payload(pub Box<dyn Any + Send>);

impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Payload")
    }
}

#[derive(Debug)]
pub struct Job {
    pub id: String,
    pub kind: String,
    cancel: AtomicBool,
    data: Mutex<JobData>,
}

impl Job {
    pub fn data(&self) -> MutexGuard<'_, JobData> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn cancel_requested(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst)
    }

    /// 画面に渡す形
    pub fn view(&self) -> JobView {
        let d = self.data();
        JobView {
            id: self.id.clone(),
            kind: self.kind.clone(),
            state: d.state,
            message: d.message.clone(),
            done: d.done,
            total: d.total,
            result: d.result.clone(),
            error: d.error.clone(),
        }
    }
}

/// 裏の処理の様子（画面に渡す形）
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JobView {
    pub id: String,
    pub kind: String,
    pub state: JobState,
    pub message: String,
    pub done: i64,
    pub total: i64,
    /// 終わったときの結果（それまでは null）
    pub result: Value,
    /// 失敗したときの文言
    pub error: String,
}

impl Serialize for JobState {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// 裏の処理が終わったときの結果の型（処理の種類ごとに 1 つ）。JSON にして持ち、同じ型で読み戻す
pub trait JobResult: Serialize + DeserializeOwned + Send + 'static {
    /// 結果を持つ形（JSON）にする
    fn into_value(self) -> Value {
        serde_json::to_value(&self).unwrap_or(Value::Null)
    }
}

/// 始めた裏の処理の id。R は終わったときの結果の型（JobId::result で読む）
pub struct JobId<R> {
    id: String,
    _result: PhantomData<fn() -> R>,
}

impl<R> JobId<R> {
    pub fn new(id: String) -> Self {
        JobId { id, _result: PhantomData }
    }
    pub fn as_str(&self) -> &str {
        &self.id
    }
}

impl<R: JobResult> JobId<R> {
    /// 終わった処理（done）の結果を R として読む
    pub fn result(&self, v: &JobView) -> Result<R, String> {
        serde_json::from_value(v.result.clone()).map_err(|e| format!("裏の処理（{}）の結果を読めませんでした: {e}", v.kind))
    }
}

impl<R> Clone for JobId<R> {
    fn clone(&self) -> Self {
        JobId::new(self.id.clone())
    }
}

impl<R> std::fmt::Debug for JobId<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.id)
    }
}

impl<R> std::fmt::Display for JobId<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.id)
    }
}

impl<R> std::ops::Deref for JobId<R> {
    type Target = str;
    fn deref(&self) -> &str {
        &self.id
    }
}

/// HTTP の答え（{"id": …}）には、ただの文字として書く
impl<R> Serialize for JobId<R> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.id)
    }
}

/// 処理の中から使うもの
pub struct JobCtx<'a> {
    job: &'a Job,
}

impl JobCtx<'_> {
    pub fn message(&self, text: impl Into<String>) {
        self.job.data().message = text.into();
    }
    pub fn progress(&self, done: i64, total: i64) {
        let mut d = self.job.data();
        d.done = done;
        d.total = total;
    }
    pub fn cancelled(&self) -> bool {
        self.job.cancel_requested()
    }
    /// 「やめる」が頼まれていれば Err(Cancelled)
    pub fn check_cancel(&self) -> Result<(), JobError> {
        if self.cancelled() { Err(JobError::Cancelled) } else { Ok(()) }
    }
    /// JSON にしない中身を後始末に渡す（処理が done で終わったときだけ使われる）
    pub fn keep<T: Any + Send>(&self, v: T) {
        self.job.data().payload = Some(Payload(Box::new(v)));
    }
}

pub type JobBody = Box<dyn FnOnce(&JobCtx) -> Result<Value, JobError> + Send + 'static>;

struct Current {
    id: String,
    handle: JoinHandle<()>,
}

#[derive(Default)]
struct HostInner {
    jobs: HashMap<String, Arc<Job>>,
    current: Option<Current>,
}

#[derive(Default)]
pub struct JobHost {
    inner: Mutex<HostInner>,
}

/// 終わってからこの分だけたった処理は消す（結果に大きな一覧を持つものがあるので、ずっと持ち続けない）
const KEEP_MINUTES: i64 = 10;

impl JobHost {
    fn lock(&self) -> MutexGuard<'_, HostInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reap(inner: &mut HostInner) -> bool {
        match &inner.current {
            None => false,
            Some(c) if !c.handle.is_finished() => true,
            Some(_) => {
                if let Some(c) = inner.current.take() {
                    let _ = c.handle.join();
                }
                false
            }
        }
    }

    /// 動いている処理があれば true（前の処理が終わっていれば片付ける）
    pub fn is_busy(&self) -> bool {
        Self::reap(&mut self.lock())
    }

    /// 処理を始めて id を返す。動いているものがあれば断る
    pub fn start(&self, kind: &str, body: JobBody) -> Result<String, String> {
        self.start_at(kind, body, Timestamp::now())
    }

    /// 処理を始めて、結果の型 R の付いた id を返す。R は、処理（後始末があれば後始末）が into_value で返す型にする
    pub fn start_for<R: JobResult>(&self, kind: &str, body: JobBody) -> Result<JobId<R>, String> {
        self.start(kind, body).map(JobId::new)
    }

    fn start_at(&self, kind: &str, body: JobBody, now: Timestamp) -> Result<String, String> {
        let mut inner = self.lock();
        if Self::reap(&mut inner) {
            return Err("ほかの処理が動いています。終わるのを待ってください。".into());
        }
        Self::remove_ended(&mut inner, now);
        let id = crate::ids::hex(&crate::ids::random_bytes::<6>());
        let job = Arc::new(Job {
            id: id.clone(),
            kind: kind.to_string(),
            cancel: AtomicBool::new(false),
            data: Mutex::new(JobData {
                state: JobState::Running,
                message: String::new(),
                done: 0,
                total: 0,
                result: Value::Null,
                error: String::new(),
                error_detail: String::new(),
                ended_at: None,
                finished: false,
                logged: false,
                payload: None,
            }),
        });
        inner.jobs.insert(id.clone(), job.clone());
        let handle = std::thread::Builder::new()
            .name(format!("job-{kind}"))
            .spawn(move || run_job(&job, body))
            .map_err(|e| format!("処理を始められません: {e}"))?;
        inner.current = Some(Current { id: id.clone(), handle });
        Ok(id)
    }

    fn remove_ended(inner: &mut HostInner, now: Timestamp) -> usize {
        let current = inner.current.as_ref().map(|c| c.id.clone());
        let old: Vec<String> = inner
            .jobs
            .values()
            .filter(|j| {
                let d = j.data();
                d.state != JobState::Running
                    && d.ended_at.is_some_and(|e| now.duration_since(e).as_mins() >= KEEP_MINUTES)
                    && current.as_deref() != Some(j.id.as_str())
            })
            .map(|j| j.id.clone())
            .collect();
        for id in &old {
            inner.jobs.remove(id);
        }
        old.len()
    }

    /// 処理の様子（知らない id は None）
    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        let mut inner = self.lock();
        Self::reap(&mut inner);
        inner.jobs.get(id).cloned()
    }

    /// 今動いている処理（なければ None）
    pub fn current(&self) -> Option<Arc<Job>> {
        let mut inner = self.lock();
        if !Self::reap(&mut inner) {
            return None;
        }
        let id = inner.current.as_ref()?.id.clone();
        inner.jobs.get(&id).filter(|j| j.data().state == JobState::Running).cloned()
    }

    pub fn cancel(&self, id: &str) {
        if let Some(j) = self.lock().jobs.get(id) {
            j.request_cancel();
        }
    }

    /// 終わる前に、動いている処理に「やめる」を頼む。動いている処理があれば true
    pub fn request_stop(&self) -> bool {
        let mut inner = self.lock();
        if !Self::reap(&mut inner) {
            return false;
        }
        if let Some(c) = &inner.current
            && let Some(j) = inner.jobs.get(&c.id)
        {
            j.request_cancel();
        }
        true
    }

    /// 終わった（done）のに、まだ後始末をしていない処理（後始末のある種類だけ）。古い順
    pub fn unfinished(&self, has_finisher: impl Fn(&str) -> bool) -> Vec<Arc<Job>> {
        let mut inner = self.lock();
        Self::reap(&mut inner);
        let mut out: Vec<Arc<Job>> = inner
            .jobs
            .values()
            .filter(|j| {
                let d = j.data();
                d.state == JobState::Done && !d.finished && has_finisher(&j.kind)
            })
            .cloned()
            .collect();
        out.sort_by_key(|j| j.data().ended_at);
        out
    }

    /// バグで失敗して、まだ記録に書いていない処理
    pub fn failed_unlogged(&self) -> Vec<Arc<Job>> {
        let inner = self.lock();
        inner
            .jobs
            .values()
            .filter(|j| {
                let d = j.data();
                d.state == JobState::Failed && !d.error_detail.is_empty() && !d.logged
            })
            .cloned()
            .collect()
    }
}

fn run_job(job: &Job, body: JobBody) {
    let ctx = JobCtx { job };
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&ctx)));
    let mut d = job.data();
    match out {
        Ok(Ok(v)) => {
            d.result = v;
            d.state = JobState::Done;
        }
        Ok(Err(JobError::Cancelled)) if job.cancel_requested() => d.state = JobState::Cancelled,
        Ok(Err(JobError::Cancelled)) => {
            d.error = "cancelled".into();
            d.state = JobState::Failed;
        }
        Ok(Err(JobError::User(m))) => {
            d.error = m;
            d.state = JobState::Failed;
        }
        Ok(Err(JobError::Bug(m))) => {
            d.error_detail = m.clone();
            d.error = m;
            d.state = JobState::Failed;
        }
        Err(p) => {
            let m = panic_text(&p);
            d.error_detail = format!("panic: {m}");
            d.error = m;
            d.state = JobState::Failed;
        }
    }
    if d.state != JobState::Done {
        d.payload = None;
    }
    d.ended_at = Some(Timestamp::now());
}

pub fn panic_text(p: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "不明な失敗".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform::clock::SignedDuration;
    use serde_json::json;
    use std::time::{Duration, Instant};

    fn wait_idle(h: &JobHost) {
        let until = Instant::now() + Duration::from_secs(10);
        while h.is_busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn runs_one_at_a_time_and_reports_result() {
        let h = JobHost::default();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let id = h
            .start(
                "demo",
                Box::new(move |ctx| {
                    ctx.message("数えています");
                    ctx.progress(1, 2);
                    rx.recv().ok();
                    Ok(json!({ "n": 2 }))
                }),
            )
            .unwrap();
        assert_eq!(id.len(), 12);
        assert!(h.is_busy());
        assert_eq!(h.current().unwrap().id, id);
        assert!(h.start("other", Box::new(|_| Ok(Value::Null))).unwrap_err().contains("ほかの処理"));
        tx.send(()).unwrap();
        wait_idle(&h);
        assert!(h.current().is_none());
        let view = h.get(&id).unwrap().view();
        assert_eq!(view.state, JobState::Done);
        assert_eq!(view.message, "数えています");
        assert_eq!(view.result["n"], 2);
        assert_eq!(h.unfinished(|k| k == "demo").len(), 1);
        assert!(h.unfinished(|_| false).is_empty());
    }

    #[test]
    fn cancel_and_failures() {
        let h = JobHost::default();
        let id = h
            .start(
                "loop",
                Box::new(|ctx| {
                    loop {
                        ctx.check_cancel()?;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }),
            )
            .unwrap();
        assert!(h.request_stop());
        wait_idle(&h);
        assert_eq!(h.get(&id).unwrap().view().state, JobState::Cancelled);

        let id = h.start("user", Box::new(|_| Err(JobError::User("見つかりません".into())))).unwrap();
        wait_idle(&h);
        let j = h.get(&id).unwrap();
        assert_eq!(j.view().error, "見つかりません");
        assert!(j.data().error_detail.is_empty());

        let id = h.start("bug", Box::new(|_| panic!("こわれた"))).unwrap();
        wait_idle(&h);
        let j = h.get(&id).unwrap();
        assert_eq!(j.view().state, JobState::Failed);
        assert!(j.data().error_detail.contains("こわれた"));
        assert_eq!(h.failed_unlogged().len(), 1);
        assert!(!h.request_stop());
    }

    #[derive(Debug, PartialEq, Serialize, serde::Deserialize)]
    struct Counted {
        n: i64,
    }
    impl JobResult for Counted {}

    #[test]
    fn typed_id_reads_result() {
        let h = JobHost::default();
        let id: JobId<Counted> = h.start_for("demo", Box::new(|_| Ok(Counted { n: 3 }.into_value()))).unwrap();
        wait_idle(&h);
        let v = h.get(&id).unwrap().view();
        assert_eq!(id.result(&v), Ok(Counted { n: 3 }));
        assert_eq!(json!({ "id": id.clone() }), json!({ "id": id.as_str() }));
        // 名前のちがう結果は、黙って 0 にせず読めないと知らせる
        let id: JobId<Counted> = h.start_for("other", Box::new(|_| Ok(json!({ "count": 3 })))).unwrap();
        wait_idle(&h);
        let e = id.result(&h.get(&id).unwrap().view()).unwrap_err();
        assert!(e.contains("other") && e.contains("n"), "{e}");
    }

    #[test]
    fn old_ended_jobs_are_removed() {
        let h = JobHost::default();
        let id = h.start("a", Box::new(|_| Ok(Value::Null))).unwrap();
        wait_idle(&h);
        let later = Timestamp::now() + SignedDuration::from_mins(KEEP_MINUTES);
        h.start_at("b", Box::new(|_| Ok(Value::Null)), later).unwrap();
        assert!(h.get(&id).is_none());
    }
}
