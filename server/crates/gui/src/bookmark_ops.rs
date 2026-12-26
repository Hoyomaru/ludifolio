// ブックマークを書き換える流れ（消す・足す・移す）の共通部分。
// サーバーの結果（needExtension / edge / done / skipped / browserRunning）を受けて、
// 拡張機能の入れ方・Edge で「実行する」までの手順・結果の一言を、画面の中の欄で進める。
// web 版は await で答えを待つが、ここでは今の段（Stage）を覚えておき、ボタンが押されたら次へ進める

use crate::api::Api;
use crate::ui;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::*;
use gpui_kit::*;
use ludifolio_app::check::WriteResult;
use std::collections::VecDeque;
use std::sync::Arc;

/// 書き換えの途中で、今出している欄
enum Stage {
    /// サーバーの答えを待っている（出す文）
    Working(String),
    /// 拡張機能がまだ入っていない（入れるフォルダ）
    NeedExtension(String),
    /// Edge で DLsite のページを開いた。「Edge での実行を終えた」を待っている
    Edge,
}

/// 拡張機能で書き換える 1 つのファイルの手順
struct EdgeRun {
    id: String,
    file: String,
    /// 今の回（0 から）と回の数
    step: usize,
    steps: usize,
    changed: bool,
}

/// 書き換えを頼む操作（拡張機能を入れたと答えたら、もう一度呼ぶ）。裏のスレッドで呼ぶ
pub type Request = Arc<dyn Fn(&Api) -> Result<Vec<WriteResult>, String> + Send + Sync>;

/// 動いている書き換え
pub struct Write {
    request: Request,
    /// 「消しました」「足しました」「移しました」
    verb: &'static str,
    /// まだ見ていないサーバーの結果
    queue: VecDeque<WriteResult>,
    edge: Option<EdgeRun>,
    report: Vec<String>,
    any_change: bool,
    stage: Stage,
}

/// ブックマークを書き換える画面
pub trait WritePage: Sized + 'static {
    fn api(&self) -> &Api;
    fn write(&mut self) -> &mut Option<Write>;
    /// 書き換えが終わった（report：結果の一言。any_change：どれかが変わった）
    fn write_done(&mut self, report: Vec<String>, any_change: bool, window: &mut Window, cx: &mut Context<Self>);
}

/// 書き換えを始める（request を呼ぶ。拡張機能を入れたと答えたら、もう一度呼ぶ）
pub fn start<T: WritePage>(
    page: &mut T,
    request: impl Fn(&Api) -> Result<Vec<WriteResult>, String> + Send + Sync + 'static,
    verb: &'static str,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if page.write().is_some() {
        return;
    }
    *page.write() = Some(Write {
        request: Arc::new(request),
        verb,
        queue: VecDeque::new(),
        edge: None,
        report: Vec::new(),
        any_change: false,
        stage: Stage::Working("書き換えています…".into()),
    });
    call(page, window, cx);
}

/// 裏のスレッドで f を呼び、答えで then を呼ぶ。失敗したら、その文を結果に足して終える
fn request<T: WritePage, R: Send + 'static>(
    page: &T,
    f: impl FnOnce(&Api) -> Result<R, String> + Send + 'static,
    window: &mut Window,
    cx: &mut Context<T>,
    then: impl FnOnce(&mut T, R, &mut Window, &mut Context<T>) + 'static,
) {
    let api = page.api().clone();
    cx.spawn_in(window, async move |this, cx| {
        let r = cx.background_executor().spawn(async move { f(&api) }).await;
        let _ = this.update_in(cx, |this, window, cx| {
            match r {
                Ok(v) => then(this, v, window, cx),
                Err(e) => {
                    if let Some(w) = this.write() {
                        w.report.push(e);
                    }
                    finish(this, window, cx);
                }
            }
            cx.notify();
        });
    })
    .detach();
}

fn set_stage<T: WritePage>(page: &mut T, stage: Stage, cx: &mut Context<T>) {
    if let Some(w) = page.write() {
        w.stage = stage;
    }
    cx.notify();
}

fn call<T: WritePage>(page: &mut T, window: &mut Window, cx: &mut Context<T>) {
    let Some(w) = page.write() else { return };
    let req = w.request.clone();
    request(
        page,
        move |api| req(api),
        window,
        cx,
        |this, results, window, cx| {
            let Some(w) = this.write() else { return };
            let need = results.iter().find_map(|x| match x {
                WriteResult::NeedExtension { extension_dir, .. } => Some(extension_dir.clone()),
                _ => None,
            });
            if let Some(dir) = need {
                w.stage = Stage::NeedExtension(dir);
                return;
            }
            w.queue = results.into();
            advance(this, window, cx);
        },
    );
}

/// 拡張機能を入れたと答えた：覚えてから、もう一度頼む
fn extension_ready<T: WritePage>(page: &mut T, window: &mut Window, cx: &mut Context<T>) {
    set_stage(page, Stage::Working("書き換えています…".into()), cx);
    let api = page.api().clone();
    cx.spawn_in(window, async move |this, cx| {
        let r = cx
            .background_executor()
            .spawn(async move {
                api.update_settings(&ludifolio_app::settings::SettingsPatch {
                    extension_ready: Some(true),
                    ..Default::default()
                })
            })
            .await;
        let _ = this.update_in(cx, |this, window, cx| match r {
            Ok(_) => call(this, window, cx),
            Err(e) => {
                if let Some(w) = this.write() {
                    w.report.push(e);
                }
                finish(this, window, cx);
            }
        });
    })
    .detach();
}

/// 次の結果へ。一言で済むものは結果に足し、拡張機能の手順があれば 1 回目を開く。なくなれば終える
fn advance<T: WritePage>(page: &mut T, window: &mut Window, cx: &mut Context<T>) {
    loop {
        let Some(w) = page.write() else { return };
        let Some(x) = w.queue.pop_front() else { break };
        if let Some(line) = result_line(&x, w.verb) {
            if done_count(&x) > 0 {
                w.any_change = true;
            }
            w.report.push(line);
            continue;
        }
        let WriteResult::Edge { id, file, steps, .. } = x else {
            continue;
        };
        w.edge = Some(EdgeRun {
            id,
            file,
            step: 0,
            steps,
            changed: false,
        });
        open_step(page, window, cx);
        return;
    }
    finish(page, window, cx);
}

/// 拡張機能の手順の今の回を、Edge で開く
fn open_step<T: WritePage>(page: &mut T, window: &mut Window, cx: &mut Context<T>) {
    let Some(e) = page.write().as_ref().and_then(|w| w.edge.as_ref()) else {
        return;
    };
    if e.step >= e.steps {
        edge_end(page, false, window, cx);
        return;
    }
    let (id, step) = (e.id.clone(), e.step);
    set_stage(page, Stage::Working("Edge で開いています…".into()), cx);
    request(
        page,
        move |api| api.bookmark_op_open(&id, step),
        window,
        cx,
        |this, _, _, cx| set_stage(this, Stage::Edge, cx),
    );
}

/// 「Edge での実行を終えた」：Edge がブックマークを書き出すのを待ち、次の回へ
fn step_done<T: WritePage>(page: &mut T, window: &mut Window, cx: &mut Context<T>) {
    let Some(e) = page.write().as_ref().and_then(|w| w.edge.as_ref()) else {
        return;
    };
    let (id, step) = (e.id.clone(), e.step);
    set_stage(page, Stage::Working("Edge がブックマークを書き出すのを待っています…".into()), cx);
    request(
        page,
        move |api| api.bookmark_op_done(&id, step),
        window,
        cx,
        |this, changed, window, cx| {
            if let Some(e) = this.write().as_mut().and_then(|w| w.edge.as_mut()) {
                e.changed |= changed;
                e.step += 1;
            }
            open_step(this, window, cx);
        },
    );
}

/// 拡張機能の手順を終える（stopped：「やめる」を押した）
fn edge_end<T: WritePage>(page: &mut T, stopped: bool, window: &mut Window, cx: &mut Context<T>) {
    if let Some(w) = page.write()
        && let Some(e) = w.edge.take()
    {
        let name = file_label(&e.file);
        if e.changed {
            w.any_change = true;
            w.report.push(format!(
                "{name}：Edge の拡張機能で{}{}（数は Edge のページに出ています）",
                w.verb,
                if stopped {
                    "（途中でやめたので、一部だけ）"
                } else {
                    ""
                }
            ));
        } else if stopped {
            w.report.push(format!("{name}：やめたので、変えていません"));
        } else {
            w.report.push(format!(
                "{name}：ブックマークのファイルが書き換わっていません。「実行する」を押していなければ、何も変わっていません。"
            ));
        }
    }
    advance(page, window, cx);
}

fn finish<T: WritePage>(page: &mut T, window: &mut Window, cx: &mut Context<T>) {
    if let Some(w) = page.write().take() {
        page.write_done(w.report, w.any_change, window, cx);
    }
    cx.notify();
}

/// 拡張機能を入れる前に「やめる」を押した
fn cancel<T: WritePage>(page: &mut T, window: &mut Window, cx: &mut Context<T>) {
    page.write().take();
    page.write_done(vec!["やめたので、何も変えていません。".into()], false, window, cx);
    cx.notify();
}

/// 書き換えの途中の欄（拡張機能の入れ方・Edge の手順・待っている文）
pub fn panel<T: WritePage>(w: &Write, cx: &mut Context<T>) -> Div {
    match &w.stage {
        Stage::Working(msg) => ui::confirm_box("", &[]).child(msg.clone()),
        Stage::NeedExtension(dir) => ui::confirm_box(
            "Edge の拡張機能を入れてください（最初の 1 回だけ）",
            &[
                "Edge のブックマークは、Edge の拡張機能「Ludifolio」に書き換えてもらいます（Ludifolio が直接書き換えると、同期で元に戻されてしまうため）。".into(),
                "1. Edge のアドレス欄に edge://extensions と入れて開く".into(),
                "2. 左の「開発者モード」をオンにする".into(),
                format!("3. 「展開して読み込み」を押し、このフォルダを選ぶ：{dir}"),
            ],
        )
        .child(
            ui::buttons()
                .child(
                    Button::new("bm-ext-ok")
                        .label("拡張機能を入れたので続ける")
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| extension_ready(this, window, cx))),
                )
                .child(
                    Button::new("bm-ext-cancel")
                        .label("やめる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| cancel(this, window, cx))),
                ),
        ),
        Stage::Edge => {
            let part = w
                .edge
                .as_ref()
                .filter(|e| e.steps > 1)
                .map(|e| format!("（{} / {} 回目）", e.step + 1, e.steps))
                .unwrap_or_default();
            ui::confirm_box(
                format!("Edge で DLsite のページを開きました{part}"),
                &[
                    "ページの右下に出る内容を確かめて「実行する」を押し、結果が出たら、ここの「Edge での実行が済んだ」を押してください。".into(),
                    "ページに何も出ないときは、拡張機能が入っているか確かめてください。".into(),
                ],
            )
            .child(
                ui::buttons()
                    .child(
                        Button::new("bm-step-done")
                            .label("Edge での実行が済んだ")
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| step_done(this, window, cx))),
                    )
                    .child(
                        Button::new("bm-step-stop")
                            .label("やめる")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| edge_end(this, true, window, cx))),
                    ),
            )
        }
    }
}

// ---------- 描かない計算 ----------

/// done の数（消したものは removed、足した・移したものは count）。done でなければ 0
fn done_count(x: &WriteResult) -> usize {
    match x {
        WriteResult::Done { removed, count, .. } => removed.or(*count).unwrap_or(0),
        _ => 0,
    }
}

/// ブックマークのファイルの呼び名（Edge・Chrome はプロフィールの名前、ほかはパスのまま）
pub fn file_label(path: &str) -> String {
    let parts: Vec<&str> = path.split('\\').collect();
    let n = parts.len();
    if n >= 5
        && parts[n - 1].eq_ignore_ascii_case("Bookmarks")
        && parts[n - 3].eq_ignore_ascii_case("User Data")
        && !parts[n - 2].is_empty()
    {
        let (a, b) = (parts[n - 5], parts[n - 4]);
        let browser = if a.eq_ignore_ascii_case("Microsoft") && b.eq_ignore_ascii_case("Edge") {
            Some("Edge")
        } else if a.eq_ignore_ascii_case("Google") && b.eq_ignore_ascii_case("Chrome") {
            Some("Chrome")
        } else {
            None
        };
        if let Some(browser) = browser {
            return format!("{browser}（{}）", parts[n - 2]);
        }
    }
    path.to_string()
}

/// 書き換えの結果の一言（Edge の拡張機能の手順のもの（edge）は、手順を進める側で作るので None）
pub fn result_line(x: &WriteResult, verb: &str) -> Option<String> {
    match x {
        WriteResult::Done { file, backup, .. } => {
            let name = file_label(file);
            let leaf = backup.rsplit(['\\', '/']).next().unwrap_or("");
            let tail = if backup.is_empty() {
                String::new()
            } else {
                format!("（バックアップ：{leaf}）")
            };
            Some(format!("{name}：{} 件{verb}{tail}", done_count(x)))
        }
        WriteResult::Skipped { file, reason } => Some(format!("{}：{reason}", file_label(file))),
        WriteResult::BrowserRunning { file, browsers } => Some(format!(
            "{}：ブラウザ（{}）が起動中なので変えていません。終了してから、もう一度押してください。",
            file_label(file),
            browsers.join(" / ")
        )),
        WriteResult::NeedExtension { file, .. } => Some(format!("{}：拡張機能が入っていないので、変えていません。", file_label(file))),
        WriteResult::Edge { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    // super::* だと gpui の test（属性）も入り、ふつうの #[test] と取り違えるので、使うものだけを入れる
    use super::{Stage, Write, WritePage, cancel, edge_end, extension_ready, file_label, result_line, start, step_done};
    use crate::api::Api;
    use crate::testkit::{act, api_with, edge_bookmarks, open, read, temp_dir, wait_until, write_bookmarks};
    use gpui_kit::base::Root;
    use gpui_kit::{Context, Entity, IntoElement, Render, TestAppContext, Window, WindowHandle, div};
    use ludifolio_app::bookmark_tools::BulkAdd;
    use ludifolio_app::check::WriteResult;
    use ludifolio_app::jobs::JobState;
    use ludifolio_app::settings::SettingsPatch;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    #[test]
    fn labels() {
        assert_eq!(
            file_label("C:\\Users\\u\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Bookmarks"),
            "Edge（Default）"
        );
        assert_eq!(
            file_label("C:\\x\\Google\\Chrome\\User Data\\Profile 1\\Bookmarks"),
            "Chrome（Profile 1）"
        );
        assert_eq!(file_label("D:\\export\\bookmarks.html"), "D:\\export\\bookmarks.html");
    }

    #[test]
    fn lines() {
        let f = "C:\\x\\Microsoft\\Edge\\User Data\\Default\\Bookmarks";
        let done = WriteResult::Done {
            file: f.into(),
            removed: Some(3),
            count: None,
            backup: "C:\\b\\Bookmarks-20261201.json".into(),
        };
        assert_eq!(
            result_line(&done, "消しました").unwrap(),
            "Edge（Default）：3 件消しました（バックアップ：Bookmarks-20261201.json）"
        );
        let moved = WriteResult::Done {
            file: "D:\\b.json".into(),
            removed: None,
            count: Some(2),
            backup: String::new(),
        };
        assert_eq!(result_line(&moved, "移しました").unwrap(), "D:\\b.json：2 件移しました");
        let running = WriteResult::BrowserRunning {
            file: "D:\\b.json".into(),
            browsers: vec!["chrome".into(), "vivaldi".into()],
        };
        assert!(result_line(&running, "").unwrap().contains("（chrome / vivaldi）が起動中"));
        let edge = WriteResult::Edge {
            id: "x".into(),
            file: f.into(),
            folder: String::new(),
            steps: 1,
        };
        assert_eq!(result_line(&edge, ""), None);
    }

    // ---------- 書き換えの流れ（画面の代わりに Probe で受ける） ----------

    /// ブックマークのフォルダ（設定の形）と、その名前（ファイルの中の形）
    const SHELF: &str = "ブックマーク バー / 架空の棚";
    const SHELF_NAME: &str = "架空の棚";

    /// 書き換えを試すだけの画面。終わったときの結果（一言, どれかが変わったか）を覚える
    struct Probe {
        api: Api,
        write: Option<Write>,
        done: Option<(Vec<String>, bool)>,
    }

    impl WritePage for Probe {
        fn api(&self) -> &Api {
            &self.api
        }
        fn write(&mut self) -> &mut Option<Write> {
            &mut self.write
        }
        fn write_done(&mut self, report: Vec<String>, any_change: bool, _: &mut Window, _: &mut Context<Self>) {
            self.done = Some((report, any_change));
        }
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    /// 架空のブックマーク（edge なら Edge の置き場）を設定に入れて、Probe を開く。答えは（Api, ブックマーク, 窓, Probe）
    fn probe(cx: &mut TestAppContext, name: &str, edge: bool) -> (Api, PathBuf, WindowHandle<Root>, Entity<Probe>) {
        let t = temp_dir(name);
        let bm = if edge {
            edge_bookmarks(&t)
        } else {
            t.join("export").join("Bookmarks")
        };
        write_bookmarks(&bm, SHELF_NAME, &[("RJ01000001", "架空の冒険2")], false);
        let data = t.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let api = api_with(&data, |a| a.skip_browser_check = true);
        api.update_settings(&SettingsPatch {
            sources: Some(vec![s(&bm)]),
            bookmark_folder: Some(SHELF.into()),
            ..Default::default()
        })
        .unwrap();
        let (w, page) = open(cx, |_, _| Probe {
            api: api.clone(),
            write: None,
            done: None,
        });
        (api, bm, w, page)
    }

    /// code を足す下見をして（画面を通さずに終わるまで待つ）、下見の planId を返す
    fn plan(api: &Api, code: &str) -> String {
        let id = api
            .start_bulk_preview(&BulkAdd {
                text: format!("https://www.dlsite.com/maniax/work/=/product_id/{code}.html"),
                fetch_titles: false,
                skip_owned: false,
                target: String::new(),
            })
            .unwrap();
        for _ in 0..400 {
            let j = api.job_status(&id).unwrap();
            match j.state {
                JobState::Done => return id.result(&j).unwrap().plan_id,
                JobState::Running => std::thread::sleep(Duration::from_millis(25)),
                _ => panic!("下見に失敗した: {}", j.error),
            }
        }
        panic!("下見が終わらない");
    }

    /// 下見のとおりに足す書き換えを始める
    fn add(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<Probe>, plan_id: String) {
        act(cx, w, page, |p, window, cx| {
            start(p, move |api| api.bulk_apply(&plan_id), "追加しました", window, cx)
        });
    }

    /// 今の段（none・working・need・edge）
    fn stage(cx: &mut TestAppContext, page: &Entity<Probe>) -> &'static str {
        read(cx, page, |p| match p.write.as_ref().map(|w| &w.stage) {
            None => "none",
            Some(Stage::Working(_)) => "working",
            Some(Stage::NeedExtension(_)) => "need",
            Some(Stage::Edge) => "edge",
        })
    }

    fn done(cx: &mut TestAppContext, page: &Entity<Probe>) -> (Vec<String>, bool) {
        wait_until(cx, page, |p| p.done.is_some());
        read(cx, page, |p| p.done.clone().unwrap())
    }

    #[gpui_kit::test]
    fn plain_file_is_written_at_once(cx: &mut TestAppContext) {
        let (api, bm, w, page) = probe(cx, "gui-bmops-plain", false);

        // Edge でないファイルは、すぐに書き換えて、結果の一言を返す
        add(cx, w, &page, plan(&api, "RJ01000040"));
        let (report, any_change) = done(cx, &page);
        assert!(any_change);
        assert_eq!(report.len(), 1, "{report:?}");
        assert!(
            report[0].starts_with(&format!("{}：1 件追加しました（バックアップ：", s(&bm))),
            "{report:?}"
        );
        assert!(std::fs::read_to_string(&bm).unwrap().contains("RJ01000040"));
        assert_eq!(stage(cx, &page), "none");

        // 同期がオンのファイルは書き換えず、理由を返す
        act(cx, w, &page, |p, _, _| p.done = None);
        let id = plan(&api, "RJ01000041");
        write_bookmarks(&bm, SHELF_NAME, &[("RJ01000001", "架空の冒険2")], true);
        add(cx, w, &page, id);
        let (report, any_change) = done(cx, &page);
        assert!(!any_change);
        assert_eq!(report.len(), 1, "{report:?}");
        assert!(report[0].starts_with(&format!("{}：同期がオン", s(&bm))), "{report:?}");
        assert!(!std::fs::read_to_string(&bm).unwrap().contains("RJ01000041"));

        // 頼んだ操作が断られたら、その文を結果にして終える
        act(cx, w, &page, |p, _, _| p.done = None);
        act(cx, w, &page, |p, window, cx| {
            start(p, |_| Err("架空のしくじり".to_string()), "追加しました", window, cx)
        });
        assert_eq!(done(cx, &page), (vec!["架空のしくじり".to_string()], false));
    }

    #[gpui_kit::test]
    fn edge_asks_for_extension_and_can_cancel(cx: &mut TestAppContext) {
        let (api, bm, w, page) = probe(cx, "gui-bmops-ext", true);

        // 拡張機能を入れたと答えていなければ、入れ方の欄を出し、まだ何も変えない
        add(cx, w, &page, plan(&api, "RJ01000040"));
        wait_until(cx, &page, |p| {
            p.write.as_ref().is_some_and(|w| matches!(w.stage, Stage::NeedExtension(_)))
        });
        let dir = read(cx, &page, |p| match &p.write.as_ref().unwrap().stage {
            Stage::NeedExtension(d) => d.clone(),
            _ => unreachable!(),
        });
        assert!(dir.replace('\\', "/").ends_with("extension/.output/chrome-mv3"), "{dir}");
        assert!(read(cx, &page, |p| p.done.is_none()));

        // 「やめる」で、何も変えずに終える
        act(cx, w, &page, cancel);
        assert_eq!(stage(cx, &page), "none");
        assert_eq!(
            read(cx, &page, |p| p.done.clone()),
            Some((vec!["やめたので、何も変えていません。".to_string()], false))
        );
        assert!(!api.settings().unwrap().extension_ready);
        assert!(!std::fs::read_to_string(&bm).unwrap().contains("RJ01000040"));
    }

    #[gpui_kit::test]
    fn edge_runs_steps_after_extension_ready(cx: &mut TestAppContext) {
        let (api, bm, w, page) = probe(cx, "gui-bmops-edge", true);
        add(cx, w, &page, plan(&api, "RJ01000040"));
        wait_until(cx, &page, |p| {
            p.write.as_ref().is_some_and(|w| matches!(w.stage, Stage::NeedExtension(_)))
        });

        // 「拡張機能を入れたので続ける」で覚えてから頼み直し、Edge で 1 回目を開いた欄を出す（テストではブラウザを開かない）
        act(cx, w, &page, extension_ready);
        wait_until(cx, &page, |p| p.write.as_ref().is_some_and(|w| matches!(w.stage, Stage::Edge)));
        assert!(api.settings().unwrap().extension_ready);
        read(cx, &page, |p| {
            let e = p.write.as_ref().unwrap().edge.as_ref().expect("Edge の手順");
            assert_eq!((e.step, e.steps), (0, 1));
        });

        // Edge がブックマークを書き出した（作り物）あとで「Edge での実行を終えた」を押すと、変わったと知らせて終える
        std::thread::sleep(Duration::from_millis(50));
        write_bookmarks(
            &bm,
            SHELF_NAME,
            &[("RJ01000001", "架空の冒険2"), ("RJ01000040", "RJ01000040")],
            false,
        );
        act(cx, w, &page, step_done);
        assert_eq!(
            done(cx, &page),
            (
                vec!["Edge（Default）：Edge の拡張機能で追加しました（数は Edge のページに出ています）".to_string()],
                true
            )
        );

        // 拡張機能を入れたあとは、すぐに Edge で開く。「やめる」を押すと、変えていないと知らせる
        act(cx, w, &page, |p, _, _| p.done = None);
        add(cx, w, &page, plan(&api, "RJ01000041"));
        wait_until(cx, &page, |p| p.write.as_ref().is_some_and(|w| matches!(w.stage, Stage::Edge)));
        act(cx, w, &page, |p, window, cx| edge_end(p, true, window, cx));
        assert_eq!(
            done(cx, &page),
            (vec!["Edge（Default）：やめたので、変えていません".to_string()], false)
        );
    }
}
