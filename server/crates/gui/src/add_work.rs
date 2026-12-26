// ライブラリの「作品を取り込む」の欄：落としたアーカイブ（か、展開したフォルダ）を選び、番号・作品名・版・置く先を確かめて、
// ゲームフォルダに置く。名前から読めたことは先に入れておき、打つたびに、できるフォルダの名前を下見する

use crate::api::Api;
use crate::job::{self, CANCELLED, Job, JobPage};
use crate::ui;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::import::{NewWork, NewWorkChoice, NewWorkPreview, Password, StoreTitle, WorkAdded};
use ludifolio_app::shell::FileKind;
use std::time::Duration;

/// 打ち込んでいる途中に、下見を待つ間
const PREVIEW_WAIT: Duration = Duration::from_millis(300);

/// 取り込んだ（ライブラリが読み直す）
pub struct Added;

pub struct AddPanel {
    api: Api,
    source: String,
    code: Entity<InputState>,
    title: Entity<InputState>,
    version: Entity<InputState>,
    password: Entity<InputState>,
    /// 置く先に選べるゲームフォルダと、選んだもの
    dirs: Vec<String>,
    dir: usize,
    recycle_archive: bool,
    get_cover: bool,
    /// 下見の答え。欄を変えたら消す（消えている間は取り込めない）
    preview: Option<Result<NewWorkPreview, String>>,
    seq: u64,
    job: Option<Job>,
    /// 知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Added> for AddPanel {}

impl JobPage for AddPanel {
    fn api(&self) -> &Api {
        &self.api
    }
    fn job(&mut self) -> &mut Option<Job> {
        &mut self.job
    }
}

/// 下見の文
fn preview_lines(p: &NewWorkPreview) -> Vec<String> {
    let mut out = vec![format!("できるフォルダ：{}", p.new_name)];
    if p.code.is_empty() {
        out.push("番号がないので、表紙や更新は調べられません（あとから「フォルダ名」の画面で付けられます）。".into());
    }
    if !p.same.is_empty() {
        out.push(format!(
            "同じ番号の作品をもう持っています：{}。新しい版なら、「更新」の画面の「新しい版を取り込む」を使うと、セーブを引き継げます。",
            p.same.join("、")
        ));
    }
    out
}

/// アーカイブをごみ箱へ送る印の名前（分割した rar なら、全部送ることを書く）
fn recycle_label(files: usize) -> String {
    if files > 1 {
        format!("うまくいったら、アーカイブをごみ箱へ送る（分割した {files} 個とも）")
    } else {
        "うまくいったら、アーカイブをごみ箱へ送る".into()
    }
}

fn added_text(r: &WorkAdded) -> (String, bool) {
    let mut lines = vec![format!("「{}」を取り込みました。", r.name)];
    if r.got_cover {
        lines.push("表紙も取りました。".into());
    }
    if r.archive_removed {
        lines.push("落としたアーカイブは、ごみ箱へ送りました。".into());
    }
    lines.extend(r.notes.iter().map(|n| format!("・{n}")));
    (lines.join("\n"), r.notes.is_empty())
}

impl AddPanel {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input =
            |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let code = input("RJ01234567 か、作品ページの URL", window, cx);
        let title = input("作品名", window, cx);
        let version = input("1.10・v1.10・2023-11-13 など", window, cx);
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("なければ空のまま").masked(true));
        let subs = [&code, &title, &version]
            .map(|i| {
                cx.subscribe_in(i, window, |this, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.look(true, window, cx);
                    }
                })
            })
            .into();
        let mut p = AddPanel {
            api,
            source: String::new(),
            code,
            title,
            version,
            password,
            dirs: Vec::new(),
            dir: 0,
            recycle_archive: false,
            get_cover: true,
            preview: None,
            seq: 0,
            job: None,
            status: None,
            _subs: subs,
        };
        p.post(
            |api| api.settings(),
            window,
            cx,
            |this, r, window, cx| match r {
                Ok(s) => {
                    this.dirs = s.game_dirs;
                    // 「届いたもの」から開いたときは、もう選んである（置く先がわかったので、下見し直す）
                    this.look(false, window, cx);
                }
                Err(e) => this.status = Some((e, false)),
            },
        );
        p
    }

    /// 取り込んでいる（作品名を取っている）途中か
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// 下見が済んでいれば、できるフォルダの名前
    #[cfg(test)]
    pub fn new_name(&self) -> Option<String> {
        self.preview.as_ref()?.as_ref().ok().map(|p| p.new_name.clone())
    }

    /// 裏のスレッドで操作を呼び、答えで then を呼ぶ
    fn post<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&Api) -> R + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, R, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { f(&api) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                then(this, r, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn pick(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.post(
            move |api| {
                if folder {
                    api.pick_folder("展開したゲームのフォルダを選ぶ")
                } else {
                    api.pick_file("取り込むアーカイブを選ぶ", FileKind::Archive)
                }
            },
            window,
            cx,
            |this, r, window, cx| match r {
                Ok(Some(p)) if !p.is_empty() => this.set_source(p, window, cx),
                Ok(_) => {}
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    /// 選んだものの名前から、番号・作品名・版の欄を埋める
    pub fn set_source(&mut self, source: String, window: &mut Window, cx: &mut Context<Self>) {
        self.source = source.clone();
        self.status = None;
        self.preview = None;
        self.post(
            move |api| api.guess_new_work(&source),
            window,
            cx,
            |this, r, window, cx| match r {
                Ok(g) => {
                    for (input, text) in [(&this.code, g.code), (&this.title, g.title), (&this.version, g.version)] {
                        input.update(cx, |st, cx| st.set_value(text, window, cx));
                    }
                    this.look(false, window, cx);
                }
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    fn work(&self, cx: &App) -> NewWork {
        let text = |i: &Entity<InputState>| i.read(cx).value().to_string();
        NewWork {
            source: self.source.clone(),
            code: text(&self.code),
            title: text(&self.title),
            version: text(&self.version),
            game_dir: self.dirs.get(self.dir).cloned().unwrap_or_default(),
        }
    }

    /// 下見し直す（wait：打ち込んでいる途中なら、少し待ってから）
    fn look(&mut self, wait: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.seq += 1;
        let seq = self.seq;
        self.preview = None;
        cx.notify();
        if self.source.is_empty() {
            return;
        }
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            if wait {
                cx.background_executor().timer(PREVIEW_WAIT).await;
            }
            let Ok(Some(w)) = this.update(cx, |this, cx| (this.seq == seq).then(|| this.work(cx))) else {
                return;
            };
            let r = cx.background_executor().spawn(async move { api.preview_new_work(&w) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.seq == seq {
                    this.preview = Some(r);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn get_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        let code = self.code.read(cx).value().to_string();
        job::start_with(
            self,
            move |api: &Api| api.start_new_work_title(&code),
            "作品名を取っています…",
            window,
            cx,
            |this, r: Result<StoreTitle, String>, window, cx| match r {
                Ok(t) => {
                    this.code.update(cx, |st, cx| st.set_value(t.code, window, cx));
                    this.title.update(cx, |st, cx| st.set_value(t.title, window, cx));
                    this.look(false, window, cx);
                }
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.preview, Some(Ok(_))) {
            self.look(false, window, cx);
            return;
        }
        let w = self.work(cx);
        let choice = NewWorkChoice {
            recycle_archive: self.recycle_archive,
            get_cover: self.get_cover,
            password: Password::new(&self.password.read(cx).value()),
        };
        self.status = None;
        job::start_with(
            self,
            move |api: &Api| api.start_new_work(&w, choice),
            "取り込んでいます…",
            window,
            cx,
            |this, r: Result<WorkAdded, String>, window, cx| match r {
                Ok(r) => {
                    this.status = Some(added_text(&r));
                    // 続けて次のものを選べるようにする
                    this.source.clear();
                    this.preview = None;
                    for i in [&this.code, &this.title, &this.version, &this.password] {
                        i.update(cx, |st, cx| st.set_value("", window, cx));
                    }
                    cx.emit(Added);
                }
                Err(e) if e == CANCELLED => this.status = Some(("やめました。何も置いていません。".into(), true)),
                Err(e) => {
                    this.status = Some((e, false));
                    this.look(false, window, cx);
                }
            },
        );
    }

    // ---------- 描く ----------

    fn field(label: &'static str, input: impl IntoElement) -> Div {
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(div().w(px(110.)).flex_none().child(ui::label(label)))
            .child(div().flex_1().min_w_0().child(input))
    }

    fn form(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.job.is_some();
        let is_archive = matches!(&self.preview, Some(Ok(p)) if p.source_is_archive);
        let can_recycle = matches!(&self.preview, Some(Ok(p)) if p.source_can_recycle);
        let files = self.preview.as_ref().and_then(|p| p.as_ref().ok()).map_or(0, |p| p.source_files);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Self::field(
                "番号",
                div().flex().gap_2().child(div().flex_1().child(Input::new(&self.code))).child(
                    Button::new("a-title")
                        .label("お店から作品名を取る")
                        .small()
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.get_title(window, cx))),
                ),
            ))
            .child(Self::field("作品名", Input::new(&self.title)))
            .child(Self::field("版", div().w(px(260.)).child(Input::new(&self.version))))
            .when(self.dirs.len() > 1, |d| {
                d.child(Self::field(
                    "置く先",
                    ui::buttons().children(self.dirs.iter().enumerate().map(|(i, dir)| {
                        Button::new(("a-dir", i))
                            .label(dir.clone())
                            .xsmall()
                            .when(self.dir == i, |b| b.primary())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.dir = i;
                                this.look(false, window, cx);
                            }))
                    })),
                ))
            })
            .when(is_archive, |d| {
                d.child(Self::field("パスワード", div().w(px(260.)).child(Input::new(&self.password))))
            })
            .child(
                ui::buttons()
                    .child(
                        Checkbox::new("a-cover")
                            .label("お店から表紙も取る（送るのは番号だけ）")
                            .checked(self.get_cover)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.get_cover = *on;
                                cx.notify();
                            })),
                    )
                    .when(can_recycle, |d| {
                        d.child(
                            Checkbox::new("a-recycle")
                                .label(recycle_label(files))
                                .checked(self.recycle_archive)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.recycle_archive = *on;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .map(|d| match &self.preview {
                None => d.child(ui::faint("確かめています…")),
                Some(Err(e)) => d.child(ui::error_text(e.clone())),
                Some(Ok(p)) => d.children(preview_lines(p).into_iter().map(|l| div().child(l))),
            })
            .child(
                ui::buttons().child(
                    Button::new("a-add")
                        .label("取り込む")
                        .small()
                        .primary()
                        .disabled(busy || !matches!(self.preview, Some(Ok(_))))
                        .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                ),
            )
    }
}

impl Render for AddPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.job.is_some();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(ui::line_strong())
            .child(ui::label("作品を取り込む"))
            .child(ui::faint(
                "新しく手に入れた作品のアーカイブ（zip・7z・rar）を、ゲームフォルダに「番号 作品名 v版」の名前で展開します。持っている作品の新しい版は、「更新」の画面から取り込むとセーブを引き継げます。",
            ))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .child(
                ui::buttons()
                    .child(
                        Button::new("a-pick")
                            .label("アーカイブを選ぶ…")
                            .small()
                            .when(self.source.is_empty(), |b| b.primary())
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.pick(false, window, cx))),
                    )
                    .child(
                        Button::new("a-pick-folder")
                            .label("展開したフォルダを選ぶ…")
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.pick(true, window, cx))),
                    )
                    .when(!self.source.is_empty(), |d| d.child(ui::faint(self.source.clone()))),
            )
            .when(!self.source.is_empty(), |d| d.child(self.form(cx)))
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{AddPanel, preview_lines};
    use crate::testkit::{act, api_with, open, read, temp_dir, wait_until};
    use gpui_kit::TestAppContext;
    use ludifolio_app::settings::SettingsPatch;

    #[gpui_kit::test]
    fn adds_an_extracted_folder(cx: &mut TestAppContext) {
        let t = temp_dir("gui-add-work");
        let (games, dl, data) = (t.join("ゲーム"), t.join("dl").join("RJ01000080 ver1.02"), t.join("data"));
        for d in [&games, &dl, &data] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(dl.join("Game.exe"), "x").unwrap();
        std::fs::write(
            data.join("fake-dlsite.json"),
            r#"{ "titles": { "RJ01000080": "かくうのげーむ" }, "info": {} }"#,
        )
        .unwrap();
        let api = api_with(&data, |a| a.fake_dlsite = true);
        api.update_settings(&SettingsPatch {
            game_dirs: Some(vec![games.to_string_lossy().into_owned()]),
            ..Default::default()
        })
        .unwrap();
        let (w, page) = open(cx, |window, cx| AddPanel::new(api.clone(), window, cx));
        wait_until(cx, &page, |p| !p.dirs.is_empty());

        // 名前から番号と版が入る。作品名はわからないので、入れるように知らせる
        let source = dl.to_string_lossy().into_owned();
        act(cx, w, &page, |p, window, cx| p.set_source(source, window, cx));
        wait_until(cx, &page, |p| p.preview.is_some());
        let got = page.read_with(cx, |p, cx| p.work(cx));
        assert_eq!((got.code.as_str(), got.version.as_str()), ("RJ01000080", "1.02"));

        // お店から作品名を取ると、できる名前が決まる
        act(cx, w, &page, |p, window, cx| p.get_title(window, cx));
        wait_until(
            cx,
            &page,
            |p| matches!(&p.preview, Some(Ok(v)) if v.new_name == "RJ01000080 かくうのげーむ v1.02"),
        );
        let lines = read(cx, &page, |p| preview_lines(p.preview.as_ref().unwrap().as_ref().unwrap()));
        assert_eq!(lines, ["できるフォルダ：RJ01000080 かくうのげーむ v1.02"]);

        act(cx, w, &page, |p, window, cx| p.add(window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.source.is_empty());
        let (text, _) = read(cx, &page, |p| p.status.clone()).unwrap();
        assert!(text.starts_with("「RJ01000080 かくうのげーむ v1.02」を取り込みました。"), "{text}");
        assert!(games.join("RJ01000080 かくうのげーむ v1.02").join("Game.exe").exists());
        assert!(!dl.exists());
    }
}
