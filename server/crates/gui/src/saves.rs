// 退避したセーブの欄：消す前・取り込む前・自分で退避したセーブの一覧を出し、選んだものをゲームのフォルダへ戻す。
// 「重なった作品」の画面では全部を、ライブラリでは 1 作品の分だけを出し、今のセーブを退避するボタンも付ける。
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
use ludifolio_app::tools::{OutsideView, RestorePreview, SaveBackupView, SavesBackedUp, SavesRestored};

/// 一度に描く数（続きは「続きを表示」で、この数ずつ出す）
const ROW_LIMIT: usize = 50;

/// 戻す前に確かめる欄
struct Asking {
    id: String,
    preview: RestorePreview,
}

/// 1 作品の分だけを出すときの、その作品
#[derive(Clone)]
pub struct Work {
    pub path: String,
    pub title: String,
}

pub struct SavesPanel {
    api: Api,
    work: Option<Work>,
    /// 作品の、ゲームのフォルダの外の保存先
    outside: Option<OutsideView>,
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
        if p.place.is_empty() {
            format!("戻すもの：{} 個", p.count)
        } else {
            format!("戻すもの：{} 個（{} など）", p.count, p.place)
        },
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
    if !p.outside.is_empty() {
        out.push(format!("ゲームのフォルダの外のセーブも入れ替えます：{}", p.outside.join("、")));
    }
    if !p.shared.is_empty() {
        out.push(format!(
            "この場所は「{}」も使っています。戻すと、そちらのセーブも入れ替わります。",
            p.shared.join("」「")
        ));
    }
    if p.outside_left {
        out.push(
            "ゲームのフォルダの外（AppData やレジストリ）に、この退避に入っていないセーブがあります。それは、そのまま残ります。".into(),
        );
    }
    out.push("ゲームを閉じてから押してください。".into());
    out
}

fn backed_up_text(r: &SavesBackedUp) -> String {
    let outside = if r.outside > 0 {
        format!("。うち {} 個はゲームのフォルダの外", r.outside)
    } else {
        String::new()
    };
    format!(
        "「{}」の今のセーブを退避しました（{} 個{outside}）。この一覧の「戻す…」で、いつでもここまで戻せます。",
        r.name, r.files
    )
}

/// ゲームのフォルダの外の保存先の説明
fn outside_text(o: &OutsideView) -> String {
    let now = if o.count > 0 {
        format!("今 {} 個・最後に書いたのは {}", o.count, when(&o.latest))
    } else {
        "まだありません".into()
    };
    format!(
        "この作品（{}）は、ゲームのフォルダの外にもセーブを置きます（{now}）。一緒に退避して、一緒に戻します。",
        o.engine
    )
}

/// ゲームのフォルダの外の保存先
fn outside_places(o: &OutsideView) -> String {
    let registry = o.registry.as_ref().map(|r| format!("、{r}")).unwrap_or_default();
    format!("場所：{}{registry}", o.dir)
}

/// 行の見出し（どうして退避したか）
fn row_title(r: &SaveBackupView, work: bool) -> String {
    let why = if r.before_restore {
        "戻す前のセーブ"
    } else if r.by_hand {
        "自分で退避したセーブ"
    } else if r.auto {
        "遊び終わったときに自動で退避したセーブ"
    } else {
        "消す前のセーブ"
    };
    match (work, r.before_restore || r.by_hand || r.auto) {
        // 1 作品の分だけなら、名前はどれも同じ作品
        (true, _) => why.to_string(),
        (false, true) => format!("{why}：{}", r.name),
        (false, false) => r.name.clone(),
    }
}

fn done_text(r: &SavesRestored) -> String {
    let mut t = format!("「{}」にセーブを戻しました（{} 個）。", r.name, r.files);
    if !r.backup_dir.is_empty() {
        t.push_str("戻す前のセーブは退避しました。この一覧の「戻す前のセーブ」から元に戻せます。");
    }
    t
}

impl SavesPanel {
    pub fn new(api: Api, work: Option<Work>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut p = SavesPanel {
            api,
            work,
            outside: None,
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
        self.post(
            |api| api.save_backups(),
            window,
            cx,
            |this, mut v, _, _| {
                if let Some(w) = &this.work {
                    let key = |p: &str| p.trim_end_matches(['\\', '/']).to_lowercase();
                    v.retain(|r| key(&r.target) == key(&w.path));
                }
                this.rows = Some(v);
            },
        );
        if let Some(w) = self.work.clone() {
            self.post(
                move |api| api.outside_saves(&w.path),
                window,
                cx,
                |this, outside, _, _| this.outside = outside,
            );
        }
    }

    /// 今のセーブを退避する（1 作品の欄だけ）
    pub fn backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.work.clone() else { return };
        self.status = None;
        self.asking = None;
        job::start_with(
            self,
            move |api: &Api| api.start_backup_saves(&w.path),
            "セーブを退避しています…",
            window,
            cx,
            |this, r: Result<SavesBackedUp, String>, window, cx| {
                this.status = Some(match r {
                    Ok(r) => (backed_up_text(&r), true),
                    Err(e) => (e, false),
                });
                this.load(window, cx);
            },
        );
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

    /// 出している退避の数（読み終えていなければ None）
    #[cfg(test)]
    pub fn count(&self) -> Option<usize> {
        self.rows.as_ref().map(Vec::len)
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
                    .child(div().child(row_title(r, self.work.is_some())))
                    .child(ui::faint(format!(
                        "退避 {}　・　{} 個 {}　・　最後に書いたのは {}",
                        when(&r.at),
                        r.count,
                        size_text(r.bytes as i64),
                        when(&r.latest)
                    )))
                    .when(self.work.is_none(), |d| {
                        d.child(ui::faint(if target.is_empty() {
                            "戻す先：わかりません（フォルダを選んでください）".to_string()
                        } else {
                            format!("戻す先：{target}")
                        }))
                    }),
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
            .map(|d| match &self.work {
                Some(w) => d
                    .child(ui::label(format!("「{}」のセーブ", w.title)))
                    // 確かめている間は、確かめる欄が切れないように、説明とボタンをしまう
                    .when(self.asking.is_none(), |d| {
                        d.child(ui::faint(
                            "翻訳パッチを当てる前や、分かれ道の前に退避しておくと、いつでもそこまで戻せます。遊び終わったときにも自動で退避します（「設定」で切れます）。戻すときは、今あるセーブを先に退避してから入れ替えます。",
                        ))
                        .children(self.outside.as_ref().map(|o| ui::faint(outside_text(o))))
                        .children(self.outside.as_ref().map(|o| ui::faint(outside_places(o))))
                        .child(
                            ui::buttons().child(
                                Button::new("s-backup")
                                    .label("今のセーブを退避する")
                                    .small()
                                    .primary()
                                    .disabled(self.job.is_some())
                                    .on_click(cx.listener(|this, _, window, cx| this.backup(window, cx))),
                            ),
                        )
                    }),
                None => d.child(ui::label("退避したセーブを戻す")).child(ui::faint(
                    "重なった作品を消す前・新しい版を取り込む前と、ライブラリの「セーブ」で退避したセーブです。戻す先に今あるセーブは、先に退避してから入れ替えます。",
                )),
            })
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .children(self.asking.as_ref().map(|a| self.ask_box(a, cx)));
        let Some(rows) = &self.rows else {
            return root.child(ui::faint("読み込んでいます…"));
        };
        if rows.is_empty() {
            return root.child(ui::help(if self.work.is_some() {
                "この作品の退避したセーブは、まだありません。"
            } else {
                "退避したセーブはありません。"
            }));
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
    use super::{OutsideView, SavesPanel, Work, ask_lines, outside_text};
    use crate::testkit::{act, api, open, read, temp_dir, wait_until};
    use gpui_kit::TestAppContext;
    use std::path::Path;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[gpui_kit::test]
    fn saves_outside_the_game_are_explained(cx: &mut TestAppContext) {
        let t = temp_dir("gui-saves-outside");
        let data = t.join("data");
        let game = t.join("ゲーム").join("架空の庭");
        write(&game.join("Game.exe"), "x");
        write(&game.join("Game_Data").join("app.info"), "架空の会社\n架空の庭");
        let place = data.join("user").join("LocalLow").join("架空の会社").join("架空の庭");
        write(&place.join("slot1.json"), "x");
        let work = Work {
            path: game.to_string_lossy().into_owned(),
            title: "架空の庭".into(),
        };
        let (_, page) = open(cx, |window, cx| SavesPanel::new(api(&data), Some(work), window, cx));
        let o = read(cx, &page, |p| p.outside.clone()).unwrap();
        let text = outside_text(&o);
        assert!(text.contains("（Unity）") && text.contains("今 1 個"), "{text}");
        assert_eq!(o.dir, place.to_string_lossy());
        let none = OutsideView {
            count: 0,
            latest: String::new(),
            ..o
        };
        assert!(outside_text(&none).contains("まだありません"));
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
        let (w, page) = open(cx, |window, cx| SavesPanel::new(api(&data), None, window, cx));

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
