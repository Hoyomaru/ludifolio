// 「ブックマーク」の画面：URL をまとめて追加・バックアップから戻す。
// web 版との違い：
// - 書き込み先・戻し先（ブックマークが複数あるとき）は、選ぶ欄ではなくボタンで選ぶ
// - 「ファイルから読み込む…」は Windows の選ぶ窓で選ぶ
// - 確かめる欄と書き換えの途中の欄（拡張機能の入れ方・Edge の手順）は、画面の下に出す

use crate::api::Api;
use crate::bookmark_ops::{self, Write, WritePage, file_label};
use crate::bookmark_page_model::{self as m, Backup, Backups};
use crate::job::{self, Job, JobPage};
use crate::library_model::when_text;
use crate::ui;
use chrono::Local;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Disableable, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::bookmark_tools::BulkAdd;
use ludifolio_app::shell::FileKind;

/// 一覧に最初に出すバックアップの数と、「前のバックアップも表示」で足す数
const BACKUP_LIMIT: usize = 5;
const BACKUP_MORE: usize = 25;

enum Ask {
    /// まとめて追加する（下見の planId）
    Add(String),
    /// バックアップで戻す（名前, 戻し先）
    Restore(String, String),
}

struct Asking {
    ask: Ask,
    title: String,
    lines: Vec<String>,
    ok: &'static str,
}

pub struct BookmarksPage {
    api: Api,
    backups: Option<Backups>,
    load_error: Option<String>,
    text_input: Entity<TextareaState>,
    fetch_titles: bool,
    skip_owned: bool,
    /// 書き込み先・戻し先（targets の位置）
    add_target: usize,
    restore_target: usize,
    backup_limit: usize,
    job: Option<Job>,
    write: Option<Write>,
    asking: Option<Asking>,
    /// トーストに当たる知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
    /// web の帯（文, 気をつけることか）
    notice: Option<(String, bool)>,
}

impl JobPage for BookmarksPage {
    fn api(&self) -> &Api {
        &self.api
    }
    fn job(&mut self) -> &mut Option<Job> {
        &mut self.job
    }
}

impl WritePage for BookmarksPage {
    fn api(&self) -> &Api {
        &self.api
    }
    fn write(&mut self) -> &mut Option<Write> {
        &mut self.write
    }
    fn write_done(&mut self, report: Vec<String>, any_change: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !report.is_empty() {
            self.notice = Some((report.join("\n"), !any_change));
        }
        if any_change {
            self.text_input.update(cx, |st, cx| st.set_value("", window, cx));
        }
        self.load(window, cx);
    }
}

impl BookmarksPage {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("DLsite の作品 URL を貼り付ける（ほかの文字が混ざっていてもかまいません）")
                .rows(8)
        });
        let mut page = BookmarksPage {
            api,
            backups: None,
            load_error: None,
            text_input,
            fetch_titles: true,
            skip_owned: true,
            add_target: 0,
            restore_target: 0,
            backup_limit: BACKUP_LIMIT,
            job: None,
            write: None,
            asking: None,
            status: None,
            notice: None,
        };
        page.load(window, cx);
        page
    }

    // ---------- 読む ----------

    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.backups() }).await;
            let _ = this.update_in(cx, |this, _, cx| {
                match r {
                    Ok(v) => {
                        this.load_error = None;
                        this.set_backups(Backups::from_view(&v));
                    }
                    Err(e) => this.load_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_backups(&mut self, b: Backups) {
        if self.add_target >= b.targets.len() {
            self.add_target = 0;
        }
        if self.restore_target >= b.targets.len() {
            self.restore_target = 0;
        }
        self.backups = Some(b);
    }

    fn target(&self, ix: usize) -> String {
        self.backups.as_ref().and_then(|b| b.targets.get(ix).cloned()).unwrap_or_default()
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

    // ---------- まとめて追加 ----------

    /// ファイルを選んで、中身を入れた文の後ろに足す
    fn read_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let picked = api.pick_file("読み込むファイルを選ぶ（Session Buddy のエクスポートなど）", FileKind::Any)?;
                    let Some(path) = picked.as_deref().filter(|p| !p.is_empty()) else {
                        return Ok(None);
                    };
                    let bytes = std::fs::read(path).map_err(|e| format!("読めません: {e}"))?;
                    Ok::<_, String>(Some(String::from_utf8_lossy(&bytes).into_owned()))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(Some(add)) => this.text_input.update(cx, |st, cx| {
                        let v = m::append_text(&st.value(), &add);
                        st.set_value(v, window, cx);
                    }),
                    Ok(None) => {}
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.write.is_some() || self.asking.is_some() {
            return;
        }
        self.status = None;
        self.notice = None;
        let b = BulkAdd {
            text: self.text_input.read(cx).value().to_string(),
            fetch_titles: self.fetch_titles,
            skip_owned: self.skip_owned,
            target: self.target(self.add_target),
        };
        job::start_with(
            self,
            move |api: &Api| api.start_bulk_preview(&b),
            "下見しています…",
            window,
            cx,
            |this, r, _, _| match r {
                Ok(p) => {
                    let lines = m::preview_lines(&p);
                    let added = p.added;
                    if added == 0 {
                        this.notice = Some((m::nothing_text(&lines), false));
                    } else {
                        this.asking = Some(Asking {
                            title: format!("「{}」に {added} 作品を追加します", p.folder),
                            ask: Ask::Add(p.plan_id),
                            lines,
                            ok: "ブックマークに追加する",
                        });
                    }
                }
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    // ---------- バックアップから戻す ----------

    fn confirm_restore(&mut self, b: &Backup, cx: &mut Context<Self>) {
        if self.write.is_some() {
            return;
        }
        let file = self.target(self.restore_target);
        self.status = None;
        self.asking = Some(Asking {
            ask: Ask::Restore(b.name.clone(), file.clone()),
            title: "ブックマークを、この時点のものに置き換えます".into(),
            lines: m::restore_lines(b, &file, Local::now().naive_local()),
            ok: "この時点に戻す",
        });
        cx.notify();
    }

    fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.asking.take() else { return };
        if yes {
            match a.ask {
                Ask::Add(plan_id) => bookmark_ops::start(self, move |api| api.bulk_apply(&plan_id), "追加しました", window, cx),
                Ask::Restore(name, target) => {
                    self.notice = None;
                    job::start_with(
                        self,
                        move |api: &Api| api.restore(&name, &target),
                        "戻しています…",
                        window,
                        cx,
                        |this, r, window, cx| {
                            match r {
                                Ok(r) => this.notice = Some(m::restore_result(&r)),
                                Err(e) => this.status = Some((e, false)),
                            }
                            this.load(window, cx);
                        },
                    );
                }
            }
        }
        cx.notify();
    }

    // ---------- 描く ----------

    /// 書き込み先・戻し先を選ぶボタン（ブックマークが複数あるときだけ）
    fn target_buttons(&self, id: &'static str, label: &'static str, restore: bool, cx: &mut Context<Self>) -> Option<Div> {
        let b = self.backups.as_ref()?;
        if b.targets.len() < 2 {
            return None;
        }
        let now = if restore { self.restore_target } else { self.add_target };
        let mut row = ui::buttons().child(ui::label(label));
        for (i, t) in b.targets.iter().enumerate() {
            row = row.child(
                Button::new((id, i))
                    .label(file_label(t))
                    .small()
                    .selected(i == now)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if restore {
                            this.restore_target = i;
                        } else {
                            this.add_target = i;
                        }
                        cx.notify();
                    })),
            );
        }
        Some(row)
    }

    fn check_line(
        id: &'static str,
        on: bool,
        label: &'static str,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Self, bool) + 'static,
    ) -> impl IntoElement {
        Checkbox::new(id)
            .checked(on)
            .label(label)
            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                set(this, *on);
                cx.notify();
            }))
    }

    fn add_section(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.job.is_some() || self.write.is_some() || self.asking.is_some();
        ui::section("URL をまとめて追加")
            .child(ui::help("設定で選んだブックマークのフォルダに追加します。"))
            .child(Textarea::new(&self.text_input))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Self::check_line(
                        "fetch-titles",
                        self.fetch_titles,
                        "作品名がわからないものは DLsite から取る（送るのは RJ番号だけ）",
                        cx,
                        |this, on| this.fetch_titles = on,
                    ))
                    .child(Self::check_line(
                        "skip-owned",
                        self.skip_owned,
                        "持っている作品は追加しない（ゲームフォルダで判定）",
                        cx,
                        |this, on| this.skip_owned = on,
                    )),
            )
            .children(self.target_buttons("add-target", "書き込み先", false, cx))
            .child(
                ui::buttons()
                    .child(
                        Button::new("preview")
                            .label("下見して追加する…")
                            .primary()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.preview(window, cx))),
                    )
                    .child(
                        Button::new("read-file")
                            .label("ファイルの中の URL を読み込む…")
                            .on_click(cx.listener(|this, _, window, cx| this.read_file(window, cx))),
                    ),
            )
    }

    fn backup_section(&self, b: &Backups, cx: &mut Context<Self>) -> Div {
        let section = ui::section("バックアップから戻す");
        if b.items.is_empty() {
            return section.child(ui::help(
                "バックアップはまだありません。ブックマークを追加する・消す・まとめる前に、自動で取ります。",
            ));
        }
        let now = Local::now().naive_local();
        let busy = self.job.is_some() || self.write.is_some() || self.asking.is_some();
        let section = section
            .child(ui::help(
                "先にブラウザを終了してください。同期がオンの Edge では戻せません（同期で今の状態に戻されるため。Edge の「お気に入り」→「削除したお気に入りの復元」を使ってください）。",
            ))
            .children(self.target_buttons("restore-target", "戻し先", true, cx))
            .child(div().children(b.items.iter().take(self.backup_limit).enumerate().map(|(i, x)| {
                let item = x.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(ui::line())
                    .child(div().w(px(150.)).flex_none().child(match x.at {
                        Some(_) => when_text(x.at, now),
                        // 日時がわからないものは、ファイルの名前で見分ける
                        None => x.name.clone(),
                    }))
                    .child(div().flex_1().child(ui::faint(x.browser.clone())))
                    .child(
                        Button::new(("restore", i))
                            .label("この時点に戻す…")
                            .small()
                            .ghost()
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| this.confirm_restore(&item, cx))),
                    )
            })));
        let rest = b.items.len().saturating_sub(self.backup_limit);
        section.child(
            ui::buttons()
                .when(rest > 0, |d| {
                    d.child(
                        Button::new("more-backups")
                            .label(format!("前のバックアップも表示（残り {rest} 件）"))
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.backup_limit += BACKUP_MORE;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("open-backups")
                        .label("バックアップのフォルダを開く")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.post(|api| api.open_backups(), window, cx, |_, _, _, _| {}))),
                ),
        )
    }

    fn notice_box(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (t, warn) = self.notice.clone()?;
        Some(
            ui::notice(t, warn).child(
                div().mt_1().child(
                    Button::new("notice-close")
                        .label("知らせを閉じる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        })),
                ),
            ),
        )
    }

    /// 画面の下：書き換えの途中の欄か、確かめる欄
    fn dock(&self, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(w) = &self.write {
            return Some(bookmark_ops::panel(w, cx));
        }
        let a = self.asking.as_ref()?;
        Some(
            ui::confirm_box(a.title.clone(), &a.lines).child(
                ui::buttons()
                    .child(
                        Button::new("ask-ok")
                            .label(a.ok)
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx))),
                    )
                    .child(
                        Button::new("ask-no")
                            .label("やめる")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx))),
                    ),
            ),
        )
    }
}

impl Render for BookmarksPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().flex().flex_col().gap_3();
        let Some(b) = self.backups.as_ref() else {
            return root
                .child(ui::page_head("ブックマーク", ""))
                .map(|r| match &self.load_error {
                    Some(e) => r.child(ui::error_text(format!("バックアップの一覧を読めませんでした。{e}"))).child(
                        ui::buttons().child(
                            Button::new("reload")
                                .label("読み直す")
                                .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                        ),
                    ),
                    None => r.child(ui::faint("読み込んでいます…")),
                })
                .into_any_element();
        };
        let body = div()
            .id("bookmarks-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .child(ui::page_head("ブックマーク", ""))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .when_some(self.load_error.clone(), |r, e| r.child(ui::error_text(e)))
            .children(self.notice_box(cx))
            .child(self.add_section(cx).max_w(px(760.)))
            .child(self.backup_section(b, cx).max_w(px(760.)));
        root.child(body).children(self.dock(cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // super::* だと gpui の test（属性）も入り、ふつうの #[test] と取り違えるので、使うものだけを入れる
    use super::{Ask, BookmarksPage};
    use crate::api::Api;
    use crate::bookmark_page_model::Backup;
    use crate::testkit::{act, api_with, open, read, temp_dir, wait_until, write_bookmarks};
    use gpui_kit::base::Root;
    use gpui_kit::{Entity, TestAppContext, WindowHandle};
    use ludifolio_app::settings::SettingsPatch;
    use std::path::{Path, PathBuf};

    /// ブックマークのフォルダ（設定の形）と、その名前（ファイルの中の形）
    const SHELF: &str = "ブックマーク バー / 架空の棚";
    const SHELF_NAME: &str = "架空の棚";
    /// フォルダにある・持っている・まだない作品
    const IN_FOLDER: &str = "RJ01000001";
    const OWNED: &str = "RJ01000006";
    const NEW: &str = "RJ01000040";
    const BACKUP: &str = "Bookmarks-Other-20260101-000000";

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    fn url(code: &str) -> String {
        format!("https://www.dlsite.com/maniax/work/=/product_id/{code}.html")
    }

    fn text_of(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    /// 架空のゲームフォルダとブックマーク（sources の数だけ）を設定に入れて、ブックマークの画面を開く。
    /// 開く前に before(データのフォルダ) を呼ぶ。答えは（Api, ブックマーク, 窓, 画面）
    fn page_with(
        cx: &mut TestAppContext,
        name: &str,
        sources: usize,
        before: impl FnOnce(&Path),
    ) -> (Api, Vec<PathBuf>, WindowHandle<Root>, Entity<BookmarksPage>) {
        let t = temp_dir(name);
        let games = t.join("ゲーム");
        std::fs::create_dir_all(games.join(format!("架空の旅路 [{OWNED}]"))).unwrap();
        let bms: Vec<PathBuf> = (0..sources).map(|i| t.join(format!("export{i}")).join("Bookmarks")).collect();
        for bm in &bms {
            write_bookmarks(bm, SHELF_NAME, &[(IN_FOLDER, "架空の冒険2")], false);
        }
        let data = t.join("data");
        std::fs::create_dir_all(&data).unwrap();
        before(&data);
        // ブックマークは Edge の物ではないので、ブラウザが動いているかは見ない
        let api = api_with(&data, |a| a.skip_browser_check = true);
        api.update_settings(&SettingsPatch {
            sources: Some(bms.iter().map(|b| s(b)).collect()),
            game_dirs: Some(vec![s(&games)]),
            bookmark_folder: Some(SHELF.into()),
            ..Default::default()
        })
        .unwrap();
        let (w, page) = open(cx, |window, cx| BookmarksPage::new(api.clone(), window, cx));
        (api, bms, w, page)
    }

    /// 入れる欄に text を入れる（作品名は DLsite から取らない）
    fn type_text(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<BookmarksPage>, text: &str) {
        let text = text.to_string();
        act(cx, w, page, |p, window, cx| {
            p.fetch_titles = false;
            p.text_input.update(cx, |st, cx| st.set_value(text, window, cx));
        });
    }

    fn typed(cx: &mut TestAppContext, page: &Entity<BookmarksPage>) -> String {
        let input = read(cx, page, |p| p.text_input.clone());
        cx.read(|cx| input.read(cx).value().to_string())
    }

    /// 「下見して追加する…」を押し、下見が終わるまで待つ
    fn preview(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<BookmarksPage>) {
        act(cx, w, page, |p, window, cx| p.preview(window, cx));
        wait_until(cx, page, |p| p.job.is_none());
    }

    /// 確かめる欄（題, 行, 決めるボタン）
    fn asking(cx: &mut TestAppContext, page: &Entity<BookmarksPage>) -> Option<(String, Vec<String>, &'static str)> {
        read(cx, page, |p| p.asking.as_ref().map(|a| (a.title.clone(), a.lines.clone(), a.ok)))
    }

    fn answer(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<BookmarksPage>, yes: bool) {
        act(cx, w, page, |p, window, cx| p.answer(yes, window, cx));
    }

    fn backup_names(cx: &mut TestAppContext, page: &Entity<BookmarksPage>) -> Vec<String> {
        read(cx, page, |p| {
            p.backups.as_ref().unwrap().items.iter().map(|b| b.name.clone()).collect()
        })
    }

    #[gpui_kit::test]
    fn bulk_add_asks_then_adds(cx: &mut TestAppContext) {
        let (_api, bms, w, page) = page_with(cx, "gui-bookmarks-add", 1, |_| {});
        let bm = &bms[0];

        // 開くと、バックアップの一覧（まだない）と書き込み先を読む
        read(cx, &page, |p| {
            let b = p.backups.as_ref().expect("一覧");
            assert!(b.items.is_empty());
            assert_eq!(b.targets, vec![s(bm)]);
        });

        // 下見すると、フォルダにある・持っている作品を除いた数で確かめる（まだ足さない）
        let all = [url(IN_FOLDER), url(OWNED), url(NEW)].join("\n");
        type_text(cx, w, &page, &all);
        preview(cx, w, &page);
        let (title, lines, ok) = asking(cx, &page).expect("確かめる欄");
        assert_eq!(title, format!("「{SHELF}」に 1 作品を追加します"));
        assert_eq!(
            lines,
            [
                "フォルダにすでにある 1 作品は追加しません。",
                "すでに持っている 1 作品は追加しません。",
                "作品名がわからない 1 作品は、RJ番号を名前にして追加します。",
                "追加の前にバックアップを取ります。",
            ]
        );
        assert_eq!(ok, "ブックマークに追加する");
        assert!(read(cx, &page, |p| matches!(p.asking.as_ref().unwrap().ask, Ask::Add(_))));

        // 「やめる」なら足さない
        answer(cx, w, &page, false);
        assert!(asking(cx, &page).is_none());
        assert!(!text_of(bm).contains(NEW));

        // 決めると足し、結果を知らせ、入れた文を空にし、取ったバックアップを一覧に出す
        preview(cx, w, &page);
        answer(cx, w, &page, true);
        wait_until(cx, &page, |p| {
            p.write.is_none() && p.backups.as_ref().is_some_and(|b| b.items.len() == 1)
        });
        let (notice, warn) = read(cx, &page, |p| p.notice.clone()).expect("結果の知らせ");
        assert!(
            notice.starts_with(&format!("{}：1 件追加しました（バックアップ：", s(bm))),
            "{notice}"
        );
        assert!(!warn);
        assert!(text_of(bm).contains(NEW));
        assert_eq!(typed(cx, &page), "");

        // 足すものがなければ、確かめずにそう知らせる
        type_text(cx, w, &page, &url(NEW));
        preview(cx, w, &page);
        assert!(asking(cx, &page).is_none());
        assert_eq!(
            read(cx, &page, |p| p.notice.clone()),
            Some((
                "追加するものはありません。\nフォルダにすでにある 1 作品は追加しません。".to_string(),
                false
            ))
        );

        // 作品の URL がなければ、断られたことを知らせる
        type_text(cx, w, &page, "架空のメモ");
        preview(cx, w, &page);
        let (status, ok) = read(cx, &page, |p| p.status.clone()).expect("知らせ");
        assert!(status.contains("DLsite の作品URL（RJ番号入り）が見つかりませんでした"), "{status}");
        assert!(!ok);
        assert!(read(cx, &page, |p| p.notice.is_none()));
    }

    #[gpui_kit::test]
    fn restore_from_backup_asks_then_restores(cx: &mut TestAppContext) {
        // 前に取ったバックアップ（作り物）を置いてから開く
        let (_api, bms, w, page) = page_with(cx, "gui-bookmarks-restore", 1, |data| {
            write_bookmarks(
                &data.join("bookmark-backups").join(BACKUP),
                SHELF_NAME,
                &[(NEW, "架空の古い作品")],
                false,
            );
        });
        let bm = &bms[0];
        assert_eq!(backup_names(cx, &page), [BACKUP]);
        let item = read(cx, &page, |p| p.backups.as_ref().unwrap().items[0].clone());

        // 「この時点に戻す…」で、戻すバックアップと戻し先を確かめる（まだ戻さない）
        act(cx, w, &page, |p, _, cx| p.confirm_restore(&item, cx));
        let (title, lines, ok) = asking(cx, &page).expect("確かめる欄");
        assert_eq!(title, "ブックマークを、この時点のものに置き換えます");
        assert!(lines[0].ends_with(&format!("（{BACKUP}）")), "{lines:?}");
        assert_eq!(lines[1], format!("戻し先：{}", s(bm)));
        assert!(
            lines[2].starts_with("今のブックマークも念のためバックアップしてから戻します"),
            "{lines:?}"
        );
        assert_eq!(ok, "この時点に戻す");
        answer(cx, w, &page, false);
        assert!(asking(cx, &page).is_none());
        assert!(!text_of(bm).contains(NEW));

        // 決めると、今の分もバックアップしてから戻し、一覧を読み直す
        act(cx, w, &page, |p, _, cx| p.confirm_restore(&item, cx));
        answer(cx, w, &page, true);
        wait_until(cx, &page, |p| {
            p.job.is_none() && p.backups.as_ref().is_some_and(|b| b.items.len() == 2)
        });
        let (notice, warn) = read(cx, &page, |p| p.notice.clone()).expect("戻した知らせ");
        assert!(notice.starts_with("戻しました（戻す前の分は Bookmarks-"), "{notice}");
        assert!(!warn);
        let text = text_of(bm);
        assert!(text.contains(NEW) && !text.contains(IN_FOLDER), "{text}");

        // ないバックアップは断られる
        let gone = Backup {
            name: "Bookmarks-Other-20250101-000000".into(),
            browser: String::new(),
            at: None,
        };
        act(cx, w, &page, |p, _, cx| p.confirm_restore(&gone, cx));
        answer(cx, w, &page, true);
        wait_until(cx, &page, |p| p.job.is_none() && p.status.is_some());
        assert_eq!(
            read(cx, &page, |p| p.status.clone()),
            Some(("そのバックアップは見つかりません。".to_string(), false))
        );
    }

    #[gpui_kit::test]
    fn chosen_target_gets_the_bookmarks(cx: &mut TestAppContext) {
        let (api, bms, w, page) = page_with(cx, "gui-bookmarks-target", 2, |_| {});
        assert_eq!(read(cx, &page, |p| p.backups.as_ref().unwrap().targets.len()), 2);

        // 書き込み先に 2 つ目を選ぶと、そちらに足す
        act(cx, w, &page, |p, _, _| p.add_target = 1);
        type_text(cx, w, &page, &url(NEW));
        preview(cx, w, &page);
        answer(cx, w, &page, true);
        wait_until(cx, &page, |p| p.write.is_none() && p.notice.is_some());
        assert!(text_of(&bms[1]).contains(NEW));
        assert!(!text_of(&bms[0]).contains(NEW));

        // ブックマークが 1 つに減ったら、選んでいた位置を 1 つ目に戻す
        api.update_settings(&SettingsPatch {
            sources: Some(vec![s(&bms[0])]),
            ..Default::default()
        })
        .unwrap();
        act(cx, w, &page, |p, window, cx| p.load(window, cx));
        read(cx, &page, |p| {
            assert_eq!(p.backups.as_ref().unwrap().targets, vec![s(&bms[0])]);
            assert_eq!(p.add_target, 0);
        });
    }
}
