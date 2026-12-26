// ライブラリの作品ごとの「パッチ」の欄：翻訳パッチなどのアーカイブを選び、何が上書きされるかを見てから当てる。
// 当ててあるパッチの一覧から、当てる前に戻せる

use crate::api::Api;
use crate::job::{self, CANCELLED, Job, JobPage};
use crate::library_model::{date, when_text};
use crate::saves::Work;
use crate::ui;
use chrono::Local;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::import::{Password, PatchDone, PatchLook, PatchReverted, PatchView};
use ludifolio_app::shell::FileKind;

pub struct PatchPanel {
    api: Api,
    work: Work,
    /// 当ててあるパッチ（読み終えるまで None）
    rows: Option<Vec<PatchView>>,
    source: String,
    password: Entity<InputState>,
    /// 下見の結果（当てるか、やめるかを待っている）
    look: Option<PatchLook>,
    job: Option<Job>,
    /// 知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
}

impl JobPage for PatchPanel {
    fn api(&self) -> &Api {
        &self.api
    }
    fn job(&mut self) -> &mut Option<Job> {
        &mut self.job
    }
}

/// 当てる前に確かめる文
fn look_lines(l: &PatchLook) -> Vec<String> {
    let place = if l.place.is_empty() {
        "作品のフォルダ".to_string()
    } else {
        format!("作品のフォルダの中の「{}」", l.place)
    };
    let mut out = vec![format!(
        "当てる場所：{place}　・　上書き {} 個　・　足す {} 個",
        l.overwrites, l.adds
    )];
    if !l.examples.is_empty() {
        out.push(format!("例：{}", l.examples.join("、")));
    }
    if l.overwrites == 0 {
        out.push(
            "上書きするファイルが 1 つもありません。別の作品のパッチか、当てる場所が違うかもしれません。パッチの説明書を確かめてください。"
                .into(),
        );
    }
    if l.kept_saves > 0 {
        out.push(format!("今あるセーブ {} 個は、上書きしません。", l.kept_saves));
    }
    if l.left_out > 0 {
        out.push(format!("説明書など {} 個は、作品に入れません。", l.left_out));
    }
    out.push("上書きするファイルは、先に退避します。この欄の「元に戻す」で、当てる前に戻せます。".into());
    out
}

fn done_text(r: &PatchDone) -> String {
    format!(
        "「{}」を当てました（上書き {} 個・足した {} 個）。うまく動かないときは、下の「元に戻す」で戻せます。",
        r.name, r.overwritten, r.added
    )
}

fn undone_text(r: &PatchReverted) -> (String, bool) {
    if r.left_count == 0 {
        return (format!("パッチを当てる前に戻しました（{} 個）。", r.files), true);
    }
    let mut lines = vec![format!(
        "{} 個を元に戻しました。{} 個は戻していません。元のファイルはここにあります: {}",
        r.files, r.left_count, r.backup_dir
    )];
    lines.extend(r.left.iter().map(|l| format!("・{l}")));
    if r.left_count > r.left.len() {
        lines.push(format!("…ほか {} 個", r.left_count - r.left.len()));
    }
    (lines.join("\n"), false)
}

impl PatchPanel {
    pub fn new(api: Api, work: Work, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("なければ空のまま").masked(true));
        // 欄を閉じたら、展開したものを片付ける
        cx.on_release(|this, cx| {
            if let Some(l) = this.look.take() {
                let api = this.api.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = api.cancel_patch(&l.id);
                    })
                    .detach();
            }
        })
        .detach();
        let mut p = PatchPanel {
            api,
            work,
            rows: None,
            source: String::new(),
            password,
            look: None,
            job: None,
            status: None,
        };
        p.load(window, cx);
        p
    }

    /// 裏のスレッドで操作を呼び、答えで then を呼ぶ。失敗したら知らせる
    fn post<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&Api) -> Result<R, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, R, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { f(&api) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(v) => then(this, v, window, cx),
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.work.path.clone();
        self.post(move |api| api.patches(&path), window, cx, |this, v, _, _| this.rows = Some(v));
    }

    fn pick(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.post(
            move |api| {
                if folder {
                    api.pick_folder("パッチを展開したフォルダを選ぶ")
                } else {
                    api.pick_file("パッチのアーカイブを選ぶ", FileKind::Archive)
                }
            },
            window,
            cx,
            |this, picked, window, cx| {
                if let Some(p) = picked.filter(|p| !p.is_empty()) {
                    this.set_source(p, window, cx);
                }
            },
        );
    }

    /// パッチ（アーカイブか、展開したフォルダ）を選んだとき：何が上書きされるかを調べる
    pub fn set_source(&mut self, source: String, window: &mut Window, cx: &mut Context<Self>) {
        self.source = source;
        self.look(window, cx);
    }

    /// 調べている・当てている・戻している途中か
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// 選んだパッチを調べる（作品にはまだ触らない）
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.look = None;
        self.status = None;
        let (path, source) = (self.work.path.clone(), self.source.clone());
        let password = Password::new(&self.password.read(cx).value());
        job::start_with(
            self,
            move |api: &Api| api.start_patch_look(&path, &source, password),
            "パッチを調べています…",
            window,
            cx,
            |this, r: Result<PatchLook, String>, _, _| match r {
                Ok(l) => this.look = Some(l),
                Err(e) if e == CANCELLED => this.status = Some(("やめました。作品はそのままです。".into(), true)),
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.source.clear();
        if let Some(l) = self.look.take() {
            self.post(move |api| api.cancel_patch(&l.id), window, cx, |_, (), _, _| {});
        }
        cx.notify();
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.look.take() else { return };
        job::start_with(
            self,
            move |api: &Api| api.start_patch_apply(&l.id),
            "パッチを当てています…",
            window,
            cx,
            |this, r: Result<PatchDone, String>, window, cx| {
                this.status = Some(match r {
                    Ok(r) => (done_text(&r), true),
                    Err(e) if e == CANCELLED => ("やめました。当てる前に戻しました。".into(), true),
                    Err(e) => (e, false),
                });
                this.source.clear();
                this.password.update(cx, |st, cx| st.set_value("", window, cx));
                this.load(window, cx);
            },
        );
    }

    fn undo(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        let path = self.work.path.clone();
        job::start_with(
            self,
            move |api: &Api| api.start_patch_undo(&path, &id),
            "元に戻しています…",
            window,
            cx,
            |this, r: Result<PatchReverted, String>, window, cx| {
                this.status = Some(match r {
                    Ok(r) => undone_text(&r),
                    Err(e) => (e, false),
                });
                this.load(window, cx);
            },
        );
    }

    // ---------- 描く ----------

    fn row(&self, ix: usize, r: &PatchView, cx: &mut Context<Self>) -> Div {
        let id = r.id.clone();
        let what = if r.unfinished {
            "途中で止まりました。「元に戻す」を押すと、当てる前に戻ります。".to_string()
        } else {
            format!(
                "当てた日 {}　・　上書き {} 個　・　足した {} 個",
                when_text(date(&r.at), Local::now().naive_local()),
                r.overwritten,
                r.added
            )
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .py_2()
            .border_b_1()
            .border_color(ui::line())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(r.name.clone()))
                    .child(ui::faint(what)),
            )
            .child(
                Button::new(("p-undo", ix))
                    .label("元に戻す")
                    .small()
                    .disabled(self.job.is_some())
                    .on_click(cx.listener(move |this, _, window, cx| this.undo(id.clone(), window, cx))),
            )
    }

    fn ask_box(&self, l: &PatchLook, cx: &mut Context<Self>) -> Div {
        ui::confirm_box(format!("「{}」を当てます", l.name), &look_lines(l)).child(
            ui::buttons()
                .child(
                    Button::new("p-ok")
                        .label("当てる")
                        .small()
                        .when(l.overwrites > 0, |b| b.primary())
                        .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
                )
                .child(
                    Button::new("p-no")
                        .label("やめる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                ),
        )
    }
}

impl Render for PatchPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.job.is_some();
        let mut root = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(ui::line_strong())
            .child(ui::label(format!("「{}」のパッチ", self.work.title)))
            .child(ui::faint(
                "翻訳パッチなど、作品に上書きするファイルのアーカイブを当てます。選ぶと先に中を調べ、確かめてから当てます。",
            ))
            .child(
                ui::buttons()
                    .child(
                        Button::new("p-pick")
                            .label("パッチのアーカイブを選ぶ…")
                            .small()
                            .primary()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.pick(false, window, cx))),
                    )
                    .child(
                        Button::new("p-pick-folder")
                            .label("展開したフォルダを選ぶ…")
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.pick(true, window, cx))),
                    )
                    .child(ui::label("パスワード"))
                    .child(div().w(px(200.)).child(Input::new(&self.password)))
                    // パスワードを入れてから、選び直さずにやり直せるように
                    .when(!self.source.is_empty() && self.look.is_none(), |d| {
                        d.child(
                            Button::new("p-again")
                                .label("もう一度調べる")
                                .small()
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| this.look(window, cx))),
                        )
                    }),
            )
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .children(self.look.as_ref().map(|l| self.ask_box(l, cx)));
        match &self.rows {
            None => root = root.child(ui::faint("読み込んでいます…")),
            Some(r) if r.is_empty() => root = root.child(ui::help("この作品に当てたパッチは、まだありません。")),
            Some(rows) => {
                for (ix, r) in rows.iter().enumerate() {
                    root = root.child(self.row(ix, r, cx));
                }
            }
        }
        root
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{PatchPanel, look_lines};
    use crate::saves::Work;
    use crate::testkit::{act, api, open, read, temp_dir, wait_until};
    use gpui_kit::TestAppContext;
    use ludifolio_app::settings::SettingsPatch;
    use std::path::Path;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[gpui_kit::test]
    fn patch_is_applied_after_asking_and_undone(cx: &mut TestAppContext) {
        let t = temp_dir("gui-patch");
        let (games, data) = (t.join("ゲーム"), t.join("data"));
        let game = games.join("架空の旅 v1.0");
        write(&game.join("Game.exe"), "x");
        let map = game.join("www").join("data").join("Map1.json");
        write(&map, "jp");
        let patch = t.join("dl").join("英語パッチ");
        write(&patch.join("www").join("data").join("Map1.json"), "en");
        write(&patch.join("www").join("fonts").join("en.ttf"), "f");
        std::fs::create_dir_all(&data).unwrap();
        let api = api(&data);
        api.update_settings(&SettingsPatch {
            game_dirs: Some(vec![games.to_string_lossy().into_owned()]),
            ..Default::default()
        })
        .unwrap();
        let work = Work {
            path: game.to_string_lossy().into_owned(),
            title: "架空の旅".into(),
        };
        let (w, page) = open(cx, |window, cx| PatchPanel::new(api.clone(), work, window, cx));

        // 調べただけでは、作品は変わらない
        let source = patch.to_string_lossy().into_owned();
        act(cx, w, &page, |p, window, cx| {
            p.source = source;
            p.look(window, cx);
        });
        wait_until(cx, &page, |p| p.look.is_some());
        let lines = read(cx, &page, |p| look_lines(p.look.as_ref().unwrap()));
        assert!(lines[0].contains("上書き 1 個") && lines[0].contains("足す 1 個"), "{lines:?}");
        assert_eq!(std::fs::read_to_string(&map).unwrap(), "jp");

        act(cx, w, &page, |p, window, cx| p.apply(window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.rows.as_ref().is_some_and(|r| r.len() == 1));
        assert_eq!(std::fs::read_to_string(&map).unwrap(), "en");

        let id = read(cx, &page, |p| p.rows.as_ref().unwrap()[0].id.clone());
        act(cx, w, &page, |p, window, cx| p.undo(id, window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.rows.as_ref().is_some_and(Vec::is_empty));
        assert_eq!(std::fs::read_to_string(&map).unwrap(), "jp");
        assert!(!game.join("www").join("fonts").exists());
    }
}
