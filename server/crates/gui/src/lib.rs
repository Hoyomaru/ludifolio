// Ludifolio の GPUI の画面（docs/dev/history.md の 1）。exe を起動すると開く（-NoBrowser のときは開かない）。
// 画面は 1 つずつ移した：設定 → ライブラリ → 更新 → 照らし合わせ → フォルダ名 → 重なった作品 → ブックマーク。
// 窓を閉じるまで動き、閉じたらサーバーもすぐ終わる（exe の main.rs が終わる合図を出す）。
// 2 つ目の起動が「窓を前に出して」と頼んだら（POST /api/show）、窓を前に出す。作品も頼まれていれば（-Work）、ライブラリでその作品だけを出す

mod add_work;
mod api;
mod arrivals;
mod bookmark_ops;
mod bookmark_page;
mod bookmark_page_model;
mod check;
mod check_model;
mod covers;
mod dedupe;
mod dedupe_model;
mod job;
mod library;
mod library_model;
mod patch;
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
use arrivals::Replace;
use bookmark_page::BookmarksPage;
use check::CheckPage;
use dedupe::DedupePage;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::{Icon, Selectable, Sizable};
use gpui_kit::*;
use library::{LibraryPage, Navigate};
use ludifolio_app::server::{App, BrokenCopy};
use ludifolio_app::version_check::{Action, View};
use rename::RenamePage;
use settings::SettingsPage;
use std::sync::Arc;
use std::time::Duration;
use updates::UpdatesPage;

/// 画面の一覧（名前, 道順, アイコン）
const PAGES: &[(&str, &str, IconName)] = &[
    ("ライブラリ", "library", IconName::Library),
    ("更新", "updates", IconName::RefreshCw),
    ("照らし合わせ", "check", IconName::ArrowLeftRight),
    ("フォルダ名", "rename", IconName::FolderPen),
    ("重なった作品", "dedupe", IconName::Files),
    ("ブックマーク", "bookmarks", IconName::Bookmark),
    ("設定", "settings", IconName::Settings),
];

/// 左のメニューの幅
const NAV_W: f32 = 168.;
/// 画面のまわりの余白
const PAD: f32 = 20.;

/// 「窓を前に出して」の頼みを見に行く間
const SHOW_EVERY: Duration = Duration::from_millis(250);
/// 壊れた保存ファイルがないか見に行く間
const BROKEN_EVERY: Duration = Duration::from_secs(5);

/// 窓を開き、閉じられるまで戻らない
pub fn run(app: Arc<App>) {
    let api = Api::new(app);
    gpui_kit::application().with_assets(ui::Icons).run(move |cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // 横 1920 の画面の半分に置いても、表の列が重ならない幅まで
            window_min_size: Some(size(px(940.), px(560.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Ludifolio".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Shell::new(api, window, cx))).detach_and_log_err(cx);
    });
}

/// 壊れていて読めなかった保存ファイルの知らせ
fn broken_text(list: &[&BrokenCopy]) -> String {
    let what = |file: &str| match file {
        "settings.json" => "設定",
        "library.json" => "ライブラリの目録",
        "library-notes.json" => "印・メモ",
        "links.json" => "確かめた対応",
        "as-results.json" => "AS の結果",
        "arrivals.json" => "「届いたもの」に出さないもの",
        _ => "",
    };
    let mut lines =
        vec!["保存したファイルの中身が壊れていて読めなかったので、空から始めました。元の中身は、下の名前で残してあります。".to_string()];
    lines.extend(list.iter().map(|b| match what(&b.file) {
        "" => format!("・{} → {}", b.file, b.copy),
        w => format!("・{}（{w}） → {}", b.file, b.copy),
    }));
    lines.join("\n")
}

struct Shell {
    api: Api,
    /// 開いている画面（PAGES の道順）
    page: &'static str,
    /// Ludifolio 自身の新しい版の知らせ
    version: Option<View>,
    /// 「vX.Y.Z に更新しました」の帯に出す版（起動したときに 1 回だけ。閉じるまで出す）
    updated_shown: Option<String>,
    /// 起動してから、中身が壊れていて読めなかった保存ファイルと、帯を閉じた写しの名前
    broken: Vec<BrokenCopy>,
    broken_closed: Vec<String>,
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
            // 「届いたもの」の「新しい版に入れ替える…」：「更新」の画面の取り込む欄で
            cx.subscribe_in(&library, window, |this, _, ev: &Replace, window, cx| {
                this.show("updates", window, cx);
                this.updates.update(cx, |p, cx| p.open_import(ev, window, cx));
            }),
            cx.subscribe_in(&updates, window, |this, _, ev: &Navigate, window, cx| this.go(&ev.0, window, cx)),
            cx.subscribe_in(&check, window, |this, _, ev: &Navigate, window, cx| this.go(&ev.0, window, cx)),
        ];
        // 窓を閉じたら画面を終える（run から戻り、exe がサーバーに終わる合図を出す）。
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });
        // 2 つ目の起動に頼まれたら、窓を前に出す（しまってあれば元に戻す）
        let shown = api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut seen = shown.app().life().show_requests;
            loop {
                cx.background_executor().timer(SHOW_EVERY).await;
                let now = shown.app().life().show_requests;
                if now != seen {
                    seen = now;
                    let ok = this.update_in(cx, |this, window, cx| {
                        window.activate_window();
                        this.open_asked_work(window, cx);
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
        // 読めなかった保存ファイルがあれば、帯で知らせる（黙って空から始めると、消えたように見える）
        let look = api.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let a = look.clone();
                let list = cx.background_executor().spawn(async move { a.broken_files() }).await;
                let ok = this.update(cx, |this, cx| {
                    if let Ok(list) = list
                        && list != this.broken
                    {
                        this.broken = list;
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
                cx.background_executor().timer(BROKEN_EVERY).await;
            }
        })
        .detach();
        let mut shell = Shell {
            api,
            page: "library",
            version: None,
            updated_shown: None,
            broken: Vec::new(),
            broken_closed: Vec::new(),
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
        shell.open_asked_work(window, cx);
        shell
    }

    /// 出してほしいと頼まれた作品（起動の引数 -Work か、2 つ目の起動の頼み）があれば、ライブラリでその作品だけを出す
    fn open_asked_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.api.app().life().show_work.take() else {
            return;
        };
        self.page = "library";
        self.library.update(cx, |p, cx| p.open_work(key, window, cx));
        cx.notify();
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
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.version_action(Action::Allow, window, cx))),
                    )
                    .child(
                        Button::new("version-deny")
                            .label("確かめない")
                            .small()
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
                            .small()
                            .on_click(move |_, _, _| open_url(ludifolio_app::version_check::release_page(&up))),
                    )
                    .child(
                        Button::new("version-updated-close")
                            .label("閉じる")
                            .small()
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
                        .small()
                        .primary()
                        .on_click(move |_, _, _| open_url(url.clone())),
                )
                .child(
                    Button::new("version-dismiss")
                        .label("閉じる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.version_action(Action::Dismiss, window, cx))),
                ),
        )
    }

    /// 壊れていて読めなかった保存ファイルの帯
    fn broken_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let list: Vec<&BrokenCopy> = self.broken.iter().filter(|b| !self.broken_closed.contains(&b.copy)).collect();
        if list.is_empty() {
            return None;
        }
        Some(
            ui::notice(broken_text(&list), true).child(
                ui::buttons()
                    .mt_1()
                    .child(
                        Button::new("broken-open")
                            .label("保存の置き場を開く")
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let api = this.api.clone();
                                cx.background_executor()
                                    .spawn(async move {
                                        let _ = api.open_data_dir();
                                    })
                                    .detach();
                            })),
                    )
                    .child(
                        Button::new("broken-close")
                            .label("閉じる")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.broken_closed = this.broken.iter().map(|b| b.copy.clone()).collect();
                                cx.notify();
                            })),
                    ),
            ),
        )
    }

    /// ほかの画面へ（route は画面の道順。例：dedupe?code=RJ01000001）。知らない画面は何もしない
    fn go(&mut self, route: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = route.split('?').next().unwrap_or(route);
        match PAGES.iter().find(|p| p.1 == name) {
            // 重なった作品は ?code=… の番号の組だけを出す
            Some(&(_, "dedupe", _)) => {
                let code = dedupe_model::route_code(route);
                self.dedupe.update(cx, |p, cx| p.open(code, window, cx));
                self.page = "dedupe";
                cx.notify();
            }
            Some(&(_, r, _)) => self.show(r, window, cx),
            None => {}
        }
    }

    /// 画面を出す。どの画面も開くたびに読み直す（ほかの画面で集め直した・名前を変えた・消したあとなど）。
    /// 重なった作品はメニューから開くと全部の組を出す（いま開いていても）
    fn show(&mut self, route: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != route || route == "dedupe" {
            match route {
                "library" => self.library.update(cx, |p, cx| p.reopen(window, cx)),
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

    /// 左のメニュー。アプリの名前は窓の題にあるので、ここには出さない
    fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .w(px(NAV_W))
            .flex_none()
            .p_2()
            .border_r_1()
            .border_color(ui::line())
            .bg(ui::subtle())
            .children(PAGES.iter().map(|&(label, route, icon)| {
                // Button のラベルは真ん中に寄るので、左にそろえた中身を自分で入れる
                Button::new(route)
                    .ghost()
                    .w_full()
                    .selected(self.page == route)
                    .accessibility_label(label)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(icon).small().text_color(ui::faint_color()))
                            .child(label),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.show(route, window, cx)))
            }))
            .child(div().flex_1())
            .child(ui::faint(format!("v{}", ludifolio_app::version_check::CURRENT)).px_2())
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // どの画面も、下の帯や確かめる欄を置いたまま、中だけが自分でスクロールする
        let page: AnyElement = match self.page {
            "library" => self.library.clone().into_any_element(),
            "updates" => self.updates.clone().into_any_element(),
            "check" => self.check.clone().into_any_element(),
            "rename" => self.rename.clone().into_any_element(),
            "dedupe" => self.dedupe.clone().into_any_element(),
            "bookmarks" => self.bookmarks.clone().into_any_element(),
            _ => self.settings.clone().into_any_element(),
        };
        // 右側：上に新しい版の知らせの帯、その下に画面
        let banners = [self.broken_banner(cx), self.version_banner(cx)];
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(banners.into_iter().flatten().map(|b| div().px(px(PAD)).pt_3().child(b)))
            .child(div().flex_1().min_w_0().min_h_0().p(px(PAD)).flex().flex_col().child(page));
        div()
            .size_full()
            .flex()
            .font_family("Yu Gothic UI")
            .text_size(px(14.))
            .bg(rgb(0xffffff))
            .text_color(ui::text())
            .child(self.nav(cx))
            .child(right)
    }
}
