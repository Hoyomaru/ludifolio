// Ludifolio の GPUI の画面（docs/dev/history.md の 1）。exe を起動すると開く（-NoBrowser のときは開かない）。
// 画面は 1 つずつ移した：設定 → ライブラリ → 更新 → 照らし合わせ → フォルダ名 → 重なった作品 → ブックマーク。
// 開いている間は 5 秒ごとに合図（/api/ping）を送る（合図が途絶えたら終わる見張りを、窓が開いている間は止めておく）。
// サーバーが終わったら窓も閉じる。窓を閉じたらサーバーもすぐ終わる（exe の main.rs が終わる合図を出す）。
// 2 つ目の起動が「窓を前に出して」と頼んだら（POST /api/show）、窓を前に出す

mod api;
mod bookmark_ops;
mod bookmark_page;
mod bookmark_page_model;
mod check;
mod check_model;
mod dedupe;
mod dedupe_model;
mod job;
mod library;
mod library_model;
mod rename;
mod rename_model;
mod saves;
mod settings;
mod settings_model;
#[cfg(test)]
mod testkit;
mod ui;
mod updates;
mod updates_model;

pub use api::Api;
use api::{check_version_now, open_url};
use bookmark_page::BookmarksPage;
use check::CheckPage;
use dedupe::DedupePage;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use library::{LibraryPage, Navigate};
use ludifolio_app::server::App;
use ludifolio_app::version_check::{Action, View};
use rename::RenamePage;
use settings::SettingsPage;
use std::sync::Arc;
use std::time::Duration;
use updates::UpdatesPage;

/// 画面の一覧（名前, 道順）
const PAGES: &[(&str, &str)] = &[
    ("ライブラリ", "library"),
    ("更新", "updates"),
    ("照らし合わせ", "check"),
    ("フォルダ名", "rename"),
    ("重なった作品", "dedupe"),
    ("ブックマーク", "bookmarks"),
    ("設定", "settings"),
];

/// 合図を送る間
const PING_EVERY: Duration = Duration::from_secs(5);
/// 「窓を前に出して」の頼みを見に行く間
const SHOW_EVERY: Duration = Duration::from_millis(250);

/// 窓を開き、閉じられるか、サーバーが終わるまで戻らない
pub fn run(app: Arc<App>) {
    let api = Api::new(app);
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Ludifolio".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Shell::new(api, window, cx))).detach_and_log_err(cx);
    });
}

struct Shell {
    api: Api,
    /// 開いている画面（PAGES の道順）
    page: &'static str,
    /// Ludifolio 自身の新しい版の知らせ
    version: Option<View>,
    /// 「vX.Y.Z に更新しました」の帯に出す版（起動したときに 1 回だけ。閉じるまで出す）
    updated_shown: Option<String>,
    library: Entity<LibraryPage>,
    updates: Entity<UpdatesPage>,
    check: Entity<CheckPage>,
    rename: Entity<RenamePage>,
    dedupe: Entity<DedupePage>,
    bookmarks: Entity<BookmarksPage>,
    settings: Entity<SettingsPage>,
    _subs: Vec<Subscription>,
}

impl Shell {
    fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = cx.new(|cx| LibraryPage::new(api.clone(), window, cx));
        let updates = cx.new(|cx| UpdatesPage::new(api.clone(), window, cx));
        let check = cx.new(|cx| CheckPage::new(api.clone(), window, cx));
        let rename = cx.new(|cx| RenamePage::new(api.clone(), window, cx));
        let dedupe = cx.new(|cx| DedupePage::new(api.clone(), window, cx));
        let bookmarks = cx.new(|cx| BookmarksPage::new(api.clone(), window, cx));
        let settings = cx.new(|cx| SettingsPage::new(api.clone(), window, cx));
        let subs = vec![
            cx.subscribe_in(&library, window, |this, _, ev: &Navigate, window, cx| this.go(&ev.0, window, cx)),
            cx.subscribe_in(&updates, window, |this, _, ev: &Navigate, window, cx| this.go(&ev.0, window, cx)),
            cx.subscribe_in(&check, window, |this, _, ev: &Navigate, window, cx| this.go(&ev.0, window, cx)),
        ];
        // 窓を閉じたら画面を終える（run から戻り、exe がサーバーに終わる合図を出す）。
        // Edge のブックマークを戻すのを待っている間は、確かめてから（閉じると、終わり方の「やめる」で戻さずに終わる）
        let closing = api.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if !ludifolio_app::bookmark_tools::restore_running(closing.app()) {
                cx.quit();
                return true;
            }
            let answer = window.prompt(
                PromptLevel::Warning,
                "Edge のブックマークを戻すのを待っています。閉じると戻しません。",
                None,
                &["閉じる", "閉じない"],
                cx,
            );
            cx.spawn(async move |cx| {
                if answer.await == Ok(0) {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            false
        });
        // 2 つ目の起動に頼まれたら、窓を前に出す（しまってあれば元に戻す）
        let shown = api.clone();
        cx.spawn_in(window, async move |_, cx| {
            let mut seen = shown.app().life().show_requests;
            loop {
                cx.background_executor().timer(SHOW_EVERY).await;
                let now = shown.app().life().show_requests;
                if now != seen {
                    seen = now;
                    if cx.update(|window, _| window.activate_window()).is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
        // 合図を送り、サーバーが終わったら窓も閉じる
        let ping = api.clone();
        cx.spawn(async move |_, cx| {
            loop {
                let a = ping.clone();
                let alive = cx.background_executor().spawn(async move { a.ping() || a.app().running() }).await;
                if !alive {
                    cx.update(|cx| cx.quit());
                    break;
                }
                cx.background_executor().timer(PING_EVERY).await;
            }
        })
        .detach();
        let mut shell = Shell {
            api,
            page: "library",
            version: None,
            updated_shown: None,
            library,
            updates,
            check,
            rename,
            dedupe,
            bookmarks,
            settings,
            _subs: subs,
        };
        shell.load_version(true, window, cx);
        shell
    }

    /// 新しい版の知らせの状態を読み直す。first（起動したとき）は、「更新しました」を覚えて「見た」と書き、
    /// 確かめてよくて 7 日たっていれば GitHub に尋ねる
    fn load_version(&mut self, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let a = api.clone();
            let Ok(v) = cx.background_executor().spawn(async move { a.version_status() }).await else {
                return;
            };
            let updated = if first { v.updated.clone() } else { None };
            if updated.is_some() {
                let a = api.clone();
                let _ = cx.background_executor().spawn(async move { a.version_act(&Action::Seen) }).await;
            }
            let due = first && v.due;
            let _ = this.update_in(cx, |this, _, cx| {
                if updated.is_some() {
                    this.updated_shown = updated;
                }
                this.version = Some(v);
                cx.notify();
            });
            if due {
                let a = api.clone();
                if let Ok(v) = cx.background_executor().spawn(async move { check_version_now(&a) }).await {
                    let _ = this.update_in(cx, |this, _, cx| {
                        this.version = Some(v);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// 新しい版の知らせへの操作（allow・deny・dismiss）。allow のあとは、すぐに GitHub に尋ねる
    fn version_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let v = api.version_act(&action)?;
                    if action == Action::Allow { check_version_now(&api) } else { Ok(v) }
                })
                .await;
            if let Ok(v) = r {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.version = Some(v);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 画面の上の帯：確かめてよいかを尋ねる・更新しました・新しい版があります（どれか 1 つ）
    fn version_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let v = self.version.as_ref()?;
        let current = v.current.clone();
        // 文は折り返し、ボタンはその下に並べる
        let row = |text: String, buttons: Div| Some(ui::notice(text, false).child(buttons.mt_1()));
        if v.ask {
            return row(
                "新しい版が出たかを、GitHub に 7 日に 1 回確かめますか？（GitHub に送るのは確かめる要求だけで、作品やフォルダのことは送りません。あとから「設定」で変えられます）".into(),
                ui::buttons()
                    .child(
                        Button::new("version-allow")
                            .label("確かめる")
                            .xsmall()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.version_action(Action::Allow, window, cx))),
                    )
                    .child(
                        Button::new("version-deny")
                            .label("確かめない")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| this.version_action(Action::Deny, window, cx))),
                    ),
            );
        }
        if let Some(up) = self.updated_shown.clone() {
            return row(
                format!("v{up} に更新しました。"),
                ui::buttons()
                    .child(
                        Button::new("version-changes")
                            .label("変わったこと")
                            .xsmall()
                            .on_click(move |_, _, _| open_url(ludifolio_app::version_check::release_page(&up))),
                    )
                    .child(
                        Button::new("version-updated-close")
                            .label("閉じる")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.updated_shown = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        let newer = v.newer.clone()?;
        let url = v.newer_url.clone().unwrap_or_default();
        row(
            format!(
                "新しい版 v{newer} があります（今は v{current}）。Ludifolio を終了して、新しい ZIP を同じフォルダに上書きで展開します。"
            ),
            ui::buttons()
                .child(
                    Button::new("version-open")
                        .label("Release を開く")
                        .xsmall()
                        .primary()
                        .on_click(move |_, _, _| open_url(url.clone())),
                )
                .child(
                    Button::new("version-dismiss")
                        .label("閉じる")
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.version_action(Action::Dismiss, window, cx))),
                ),
        )
    }

    /// ほかの画面へ（route は画面の道順。例：dedupe?code=RJ01000001）。知らない画面は何もしない
    fn go(&mut self, route: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = route.split('?').next().unwrap_or(route);
        match PAGES.iter().find(|p| p.1 == name) {
            // 重なった作品は ?code=… の番号の組だけを出す
            Some(&(_, "dedupe")) => {
                let code = dedupe_model::route_code(route);
                self.dedupe.update(cx, |p, cx| p.open(code, window, cx));
                self.page = "dedupe";
                cx.notify();
            }
            Some(&(_, r)) => self.show(r, window, cx),
            None => {}
        }
    }

    /// 画面を出す。更新・照らし合わせ・フォルダ名・重なった作品・ブックマークは開くたびに読み直す（ライブラリで集め直したあとなど）。
    /// 重なった作品はメニューから開くと全部の組を出す（いま開いていても）
    fn show(&mut self, route: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != route || route == "dedupe" {
            match route {
                "updates" => self.updates.update(cx, |p, cx| p.load(window, cx)),
                "check" => self.check.update(cx, |p, cx| p.load(true, window, cx)),
                "rename" => self.rename.update(cx, |p, cx| p.load(true, window, cx)),
                "dedupe" => self.dedupe.update(cx, |p, cx| p.open(String::new(), window, cx)),
                "bookmarks" => self.bookmarks.update(cx, |p, cx| p.load(window, cx)),
                "settings" => self.settings.update(cx, |p, cx| p.load_version(window, cx)),
                _ => {}
            }
        }
        self.page = route;
        // 新しい版の知らせも読み直す（「設定」で確かめた・変えたあとなど）
        self.load_version(false, window, cx);
        cx.notify();
    }

    fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .w(px(180.))
            .p_3()
            .border_r_1()
            .border_color(ui::border())
            .bg(ui::subtle())
            .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).mb_3().child("Ludifolio"))
            .children(PAGES.iter().map(|&(label, route)| {
                Button::new(route)
                    .label(label)
                    .w_full()
                    .when(self.page == route, |b| b.primary())
                    .when(self.page != route, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, window, cx| this.show(route, window, cx)))
            }))
            .child(div().flex_1())
            .child(ui::faint(format!("v{}", ludifolio_app::version_check::CURRENT)))
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = div().flex_1().min_w_0().min_h_0().p_5();
        // 右側：上に新しい版の知らせの帯、その下に画面
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(self.version_banner(cx).map(|b| div().px_5().pt_3().child(b)));
        div()
            .size_full()
            .flex()
            .font_family("Yu Gothic UI")
            .text_size(px(14.))
            .bg(rgb(0xffffff))
            .text_color(ui::text())
            .child(self.nav(cx))
            .child(right.map(|d| match self.page {
                // ライブラリは一覧が自分でスクロールする（見えている所だけを描く）
                "library" => d.child(content.flex().flex_col().child(self.library.clone())),
                // 照らし合わせ・フォルダ名・重なった作品・ブックマークは、下の帯や確かめる欄を置いたまま、中だけがスクロールする
                "check" => d.child(content.flex().flex_col().child(self.check.clone())),
                "rename" => d.child(content.flex().flex_col().child(self.rename.clone())),
                "dedupe" => d.child(content.flex().flex_col().child(self.dedupe.clone())),
                "bookmarks" => d.child(content.flex().flex_col().child(self.bookmarks.clone())),
                "updates" => d.child(content.id("content").overflow_y_scroll().child(self.updates.clone())),
                _ => d.child(content.id("content").overflow_y_scroll().child(self.settings.clone())),
            }))
    }
}
