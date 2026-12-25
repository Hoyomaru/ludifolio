// 「重なった作品」の画面の中の「退避したセーブを戻す」の欄：消す前・取り込む前に退避したセーブの一覧を出し、選んだものをゲームのフォルダへ戻す。
// 戻す先に今あるセーブは、先に退避してから入れ替える（その退避も一覧に出るので、同じように戻せる）

use crate::api::Api;
use crate::job::{self, CANCELLED, Job, JobPage};
use crate::library_model::{date, size_text, when_text};
use crate::ui;
use chrono::Local;
use gpui_kit::component::button::*;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::tools::{RestorePreview, SaveBackupView, SavesRestored};

/// 一度に描く数（続きは「続きを表示」で、この数ずつ出す）
const ROW_LIMIT: usize = 50;

/// 戻す前に確かめる欄
struct Asking {
    id: String,
    preview: RestorePreview,
}

pub struct SavesPanel {
    api: Api,
    rows: Option<Vec<SaveBackupView>>,
    limit: usize,
    asking: Option<Asking>,
    job: Option<Job>,
    /// 知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
}

impl JobPage for SavesPanel {
    fn api(&self) -> &Api {
        &self.api
    }
    fn job(&mut self) -> &mut Option<Job> {
        &mut self.job
    }
}

fn when(text: &str) -> String {
    when_text(date(text), Local::now().naive_local())
}

/// 確かめる欄の文
fn ask_lines(p: &RestorePreview) -> Vec<String> {
    let mut out = vec![
        format!("戻す先：{}", p.target),
        format!("戻すファイル：{} 個（{} など）", p.count, p.place),
    ];
    out.push(if p.now_count > 0 {
        format!(
            "今あるセーブ {} 個（最後に書いたのは {}）は、退避してから入れ替えます。混ぜません。",
            p.now_count,
            when(&p.now_latest)
        )
    } else {
        "戻す先に、今セーブはありません。".into()
    });
    out.push("ゲームを閉じてから押してください。".into());
    out
}

fn done_text(r: &SavesRestored) -> String {
    let mut t = format!("「{}」にセーブを戻しました（{} 個）。", r.name, r.files);
    if !r.backup_dir.is_empty() {
        t.push_str("戻す前のセーブは退避しました。この一覧の「戻す前のセーブ」から元に戻せます。");
    }
    t
}

impl SavesPanel {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut p = SavesPanel {
            api,
            rows: None,
            limit: ROW_LIMIT,
            asking: None,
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
        self.post(|api| api.save_backups(), window, cx, |this, v, _, _| this.rows = Some(v));
    }

    /// 下見して、確かめる欄を出す
    fn ask(&mut self, id: String, target: String, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        self.asking = None;
        let i = id.clone();
        self.post(
            move |api| api.preview_restore_saves(&i, &target),
            window,
            cx,
            |this, preview, _, _| this.asking = Some(Asking { id, preview }),
        );
    }

    fn pick(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.post(
            |api| api.pick_folder("セーブを戻すゲームのフォルダを選ぶ"),
            window,
            cx,
            |this, picked, window, cx| {
                if let Some(target) = picked.filter(|p| !p.is_empty()) {
                    this.ask(id, target, window, cx);
                }
            },
        );
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.asking.take() else { return };
        job::start_with(
            self,
            move |api: &Api| api.start_restore_saves(&a.id, &a.preview.target),
            "セーブを戻しています…",
            window,
            cx,
            |this, r: Result<SavesRestored, String>, window, cx| {
                this.status = Some(match r {
                    Ok(r) => (done_text(&r), true),
                    Err(e) if e == CANCELLED => ("やめました。今のセーブはそのままです。".into(), true),
                    Err(e) => (e, false),
                });
                this.load(window, cx);
            },
        );
    }

    // ---------- 描く ----------

    fn row(&self, ix: usize, r: &SaveBackupView, cx: &mut Context<Self>) -> Div {
        let busy = self.job.is_some();
        let (id, target) = (r.id.clone(), r.target.clone());
        let (id2, dir) = (r.id.clone(), r.id.clone());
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
                    .child(div().child(if r.before_restore {
                        format!("戻す前のセーブ：{}", r.name)
                    } else {
                        r.name.clone()
                    }))
                    .child(ui::faint(format!(
                        "退避 {}　・　{} 個 {}　・　最後に書いたのは {}",
                        when(&r.at),
                        r.count,
                        size_text(r.bytes as i64),
                        when(&r.latest)
                    )))
                    .child(ui::faint(if target.is_empty() {
                        "戻す先：わかりません（フォルダを選んでください）".to_string()
                    } else {
                        format!("戻す先：{target}")
                    })),
            )
            .child(
                ui::buttons()
                    .flex_none()
                    .when(!target.is_empty(), |d| {
                        d.child(
                            Button::new(("s-restore", ix))
                                .label("戻す…")
                                .small()
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| this.ask(id.clone(), target.clone(), window, cx))),
                        )
                    })
                    .child(
                        Button::new(("s-pick", ix))
                            .label("フォルダを選んで戻す…")
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| this.pick(id2.clone(), window, cx))),
                    )
                    .child(
                        Button::new(("s-open", ix))
                            .label("開く")
                            .small()
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let dir = dir.clone();
                                this.post(move |api| api.open_save_backup(&dir), window, cx, |_, _, _, _| {});
                            })),
                    ),
            )
    }

    fn ask_box(&self, a: &Asking, cx: &mut Context<Self>) -> Div {
        ui::confirm_box("退避したセーブを戻します", &ask_lines(&a.preview)).child(
            ui::buttons()
                .child(
                    Button::new("s-ok")
                        .label(if a.preview.now_count > 0 {
                            "今のセーブを退避して戻す"
                        } else {
                            "戻す"
                        })
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| this.restore(window, cx))),
                )
                .child(
                    Button::new("s-cancel")
                        .label("やめる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.asking = None;
                            cx.notify();
                        })),
                ),
        )
    }
}

impl Render for SavesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(ui::line_strong())
            .child(ui::label("退避したセーブを戻す"))
            .child(ui::faint(
                "重なった作品を消す前・新しい版を取り込む前に退避したセーブです。戻す先に今あるセーブは、先に退避してから入れ替えます。",
            ))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .children(self.asking.as_ref().map(|a| self.ask_box(a, cx)));
        let Some(rows) = &self.rows else {
            return root.child(ui::faint("読み込んでいます…"));
        };
        if rows.is_empty() {
            return root.child(ui::help("退避したセーブはありません。"));
        }
        for (ix, r) in rows.iter().take(self.limit).enumerate() {
            root = root.child(self.row(ix, r, cx));
        }
        let left = rows.len().saturating_sub(self.limit);
        root.when(left > 0, |d| {
            d.child(
                div().child(
                    Button::new("s-more")
                        .label(format!("続きを表示（残り {left} 件）"))
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.limit += ROW_LIMIT;
                            cx.notify();
                        })),
                ),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{SavesPanel, ask_lines};
    use crate::testkit::{act, api, open, read, temp_dir, wait_until};
    use gpui_kit::TestAppContext;
    use std::path::Path;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[gpui_kit::test]
    fn restore_after_asking(cx: &mut TestAppContext) {
        let t = temp_dir("gui-saves");
        let data = t.join("data");
        let game = t.join("ゲーム").join("架空の冒険 v1.1");
        write(&game.join("Game.exe"), "x");
        let now = game.join("save").join("1.sav");
        write(&now, "now");
        let backup = data
            .join("save-backups")
            .join("20261201-100000-000")
            .join("架空の冒険")
            .join("架空の冒険 v1.0");
        write(&backup.join("save").join("1.sav"), "old");
        let (w, page) = open(cx, |window, cx| SavesPanel::new(api(&data), window, cx));

        // It: 記録がなければ、戻す先は選んでもらう
        let id = read(cx, &page, |p| {
            let r = p.rows.as_ref().unwrap();
            assert_eq!((r.len(), r[0].name.as_str(), r[0].target.as_str()), (1, "架空の冒険 v1.0", ""));
            r[0].id.clone()
        });

        // It: 確かめる欄を出し、決めるまでは変えない
        let target = game.to_string_lossy().into_owned();
        act(cx, w, &page, |p, window, cx| p.ask(id, target, window, cx));
        wait_until(cx, &page, |p| p.asking.is_some());
        let lines = read(cx, &page, |p| ask_lines(&p.asking.as_ref().unwrap().preview)).join("\n");
        assert!(lines.contains("今あるセーブ 1 個"), "{lines}");
        assert_eq!(std::fs::read_to_string(&now).unwrap(), "now");

        // It: 決めると入れ替わり、戻す前のセーブが一覧に出る
        act(cx, w, &page, |p, window, cx| p.restore(window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.rows.as_ref().is_some_and(|r| r.len() == 2));
        assert_eq!(std::fs::read_to_string(&now).unwrap(), "old");
        read(cx, &page, |p| {
            let (text, ok) = p.status.clone().unwrap();
            assert!(ok && text.contains("セーブを戻しました"), "{text}");
            let r = p.rows.as_ref().unwrap();
            assert!(r[0].before_restore && !r[0].target.is_empty());
        });
    }
}
