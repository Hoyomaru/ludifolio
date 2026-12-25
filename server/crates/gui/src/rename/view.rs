// 「フォルダ名」の画面を描く部分：上の帯・知らせ・表・行・番号を選ぶ欄・変えた記録・下の帯。
// 状態と操作（集める・検索する・作品名を取る・名前を変える・戻す）は mod.rs にある。

use crate::job;
use crate::library_model::when_text;
use crate::rename_model::{self as m, Data, Row};
use crate::ui;
use chrono::Local;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Edit, Mode, RenamePage};

impl RenamePage {
    fn collect_button(&self, id: &'static str, collected: bool, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .label(if collected { "集め直す" } else { "対象を集める" })
            .primary()
            .disabled(self.job.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.collect(window, cx)))
    }

    fn head(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let meta = if d.collected {
            format!("対象 {} 件　・　変えられる {} 件", d.rows.len(), d.ok_count())
        } else {
            String::new()
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::page_head("フォルダ名をそろえる", meta))
            .child(div().flex_1())
            .child(self.collect_button("collect", d.collected, cx))
    }

    fn notices(&self, cx: &mut Context<Self>) -> Vec<Div> {
        self.notices
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let key = n.key;
                ui::notice(n.text.clone(), n.warn).child(
                    div().mt_1().child(
                        Button::new(("notice-close", i))
                            .label("閉じる")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_notice(key, String::new(), false);
                                cx.notify();
                            })),
                    ),
                )
            })
            .collect()
    }

    fn empty_box() -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(ui::line())
    }

    // ---------- 一覧 ----------

    fn table_head() -> Div {
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(ui::line_strong())
            .text_size(px(12.))
            .text_color(ui::muted())
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().w(px(36.)).flex_none().child("変える"))
            .child(div().flex_1().child("今の名前"))
            .child(div().w(px(200.)).flex_none().child("番号"))
            .child(div().flex_1().child("新しい名前"))
            .child(div().w(px(130.)).flex_none().child("手がかり・決め手"))
            .child(div().w(px(130.)).flex_none().child("状態"))
    }

    fn state_tag(r: &Row) -> Div {
        let (bg, fg) = match r.state.as_str() {
            "ok" => (ui::ok_soft(), ui::ok_color()),
            "nocode" => (ui::warn_soft(), ui::warn()),
            _ => (ui::subtle(), ui::muted()),
        };
        ui::tag(r.state_text.clone(), Some(bg), fg, None, false)
    }

    fn row_line(&self, ix: usize, r: &Row, cx: &mut Context<Self>) -> Div {
        let ok = r.is_ok();
        let id = r.id;
        let busy = self.job.is_some();
        let check = Checkbox::new(("chk", ix))
            .checked(ok && self.chosen.contains(&id))
            .disabled(!ok || busy)
            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.chosen.insert(id);
                } else {
                    this.chosen.remove(&id);
                }
                cx.notify();
            }));
        let path = r.path.clone();
        let code_text = if r.can_pick() && r.code.is_empty() {
            div()
                .w_full()
                .text_color(ui::faint_color())
                .child(format!("候補 {} 件から選ぶ", r.choices.len()))
        } else {
            div().w_full().truncate().child(r.code_text())
        };
        let editing = self.edit.as_ref().is_some_and(|e| e.id == id);
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(ui::line())
            .when(!ok, |d| d.text_color(ui::muted()))
            .when(editing, |d| d.bg(ui::surface2()))
            .child(div().w(px(36.)).flex_none().child(check))
            .child(
                div()
                    .id(("path", ix))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .text_color(ui::accent_strong())
                    .child(r.old_name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.open_folder(path.clone(), window, cx))),
            )
            .child(
                div()
                    .w(px(200.))
                    .flex_none()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    // ボタンを欄の幅に伸ばさない（伸ばすと文字が真ん中に寄る）
                    .items_start()
                    .gap_1()
                    .child(code_text)
                    .when(r.can_edit_code, |c| {
                        c.child(
                            div().child(
                                Button::new(("edit", ix))
                                    .label(if r.can_pick() { "選ぶ・入れる…" } else { "入れる…" })
                                    .xsmall()
                                    .ghost()
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.edit.as_ref().is_some_and(|e| e.id == id) {
                                            this.edit = None;
                                            cx.notify();
                                        } else {
                                            this.open_editor(id, Mode::Code, "", String::new(), window, cx);
                                        }
                                    })),
                            ),
                        )
                    }),
            )
            .child(div().flex_1().min_w_0().truncate().child(r.new_name.clone()))
            .child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(ui::faint_color())
                    .child(r.clue_text.clone())
                    .when(!r.how.is_empty(), |d| d.child(div().child(r.how.clone()))),
            )
            .child(div().w(px(130.)).flex_none().child(Self::state_tag(r)))
    }

    /// 自分で調べるための手がかり。コピーと、ブラウザで検索
    fn words_box(r: &Row, cx: &mut Context<Self>) -> Option<Div> {
        if r.words.is_empty() {
            return None;
        }
        let mut list = div().flex().flex_col().gap_1().child(ui::label(
            "調べるための手がかり（検索で作品ページを見つけたら、その URL を下に貼ってください）",
        ));
        for (i, w) in r.words.iter().enumerate() {
            let copy = w.text.clone();
            let urls = m::search_urls(&w.term);
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(format!("{}　{}", w.kind, w.text)))
                    .child(
                        Button::new(("w-copy", i))
                            .label("コピー")
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                this.status = Some((format!("「{copy}」をコピーしました。"), true));
                                cx.notify();
                            })),
                    )
                    .when_some(urls, |line, (dl, g)| {
                        line.child(
                            Button::new(("w-dl", i))
                                .label("DLsite で検索")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&dl))),
                        )
                        .child(
                            Button::new(("w-g", i))
                                .label("Google で検索")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&g))),
                        )
                    }),
            );
        }
        Some(list)
    }

    fn close_button(cx: &mut Context<Self>) -> Button {
        Button::new("e-close")
            .label("やめる")
            .small()
            .on_click(cx.listener(|this, _, _, cx| {
                this.edit = None;
                cx.notify();
            }))
    }

    fn editor(&self, e: &Edit, r: &Row, cx: &mut Context<Self>) -> Div {
        let panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(ui::line())
            .bg(ui::surface2());
        let busy = self.job.is_some();
        if e.mode == Mode::Manual {
            return panel
                .when(!e.note.is_empty(), |p| p.child(e.note.clone()))
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .w(px(220.))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(ui::label("お店の名前（フォルダ名の頭に付けます）"))
                                .child(Input::new(&self.store_input)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(ui::label("正式な作品名"))
                                .child(Input::new(&self.title_input)),
                        ),
                )
                .child(
                    ui::buttons()
                        .child(
                            Button::new("e-manual")
                                .label("決める")
                                .small()
                                .primary()
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| this.manual_ok(window, cx))),
                        )
                        .child(Self::close_button(cx)),
                );
        }
        let id = r.id;
        let choices = (r.can_pick()).then(|| {
            let mut b = ui::buttons();
            for (i, c) in r.choices.iter().enumerate() {
                let code = c.code.clone();
                b = b.child(
                    Button::new(("choice", i))
                        .label(c.label.clone())
                        .small()
                        .when(c.code.eq_ignore_ascii_case(&r.code), |b| b.primary())
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.set_code(id, code.clone(), window, cx))),
                );
            }
            div().flex().flex_col().gap_1().child(ui::label("候補から選ぶ")).child(b)
        });
        panel
            .children(choices)
            .children(Self::words_box(r, cx))
            .child(ui::label(format!(
                "「{}」の RJ番号か、作品ページの URL（DLsite・Steam・FANZA・メロンブックス・Fantia など）",
                r.old_name
            )))
            .child(
                ui::buttons()
                    .child(div().flex_1().min_w(px(260.)).child(Input::new(&self.code_input)))
                    .child(
                        Button::new("e-code")
                            .label("決める")
                            .small()
                            .primary()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.code_ok(window, cx))),
                    )
                    .child(Button::new("e-other").label("ほかのお店（作品名を入れる）").small().on_click(
                        cx.listener(move |this, _, window, cx| this.open_editor(id, Mode::Manual, "", String::new(), window, cx)),
                    ))
                    .child(Self::close_button(cx)),
            )
    }

    fn table(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        if d.rows.is_empty() {
            return Self::empty_box().child(ui::help("名前を変えられるフォルダはありません。"));
        }
        let editing = self.edit.as_ref().map(|e| e.id);
        let (shown, rest) = m::shown(&self.order, &d.rows, self.limit, editing);
        let mut list = div().flex().flex_col().child(Self::table_head());
        for ix in shown {
            let r = &d.rows[ix];
            list = list.child(self.row_line(ix, r, cx));
            if let Some(e) = self.edit.as_ref().filter(|e| e.id == r.id) {
                list = list.child(self.editor(e, r, cx));
            }
        }
        list.when(rest > 0, |l| {
            l.child(
                div().mt_2().child(
                    Button::new("more")
                        .label(format!("続きを表示（残り {rest} 件）"))
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.limit += super::ROW_LIMIT;
                            cx.notify();
                        })),
                ),
            )
        })
    }

    fn logs(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let now = Local::now().naive_local();
        let card = ui::card("フォルダ名を戻す").child(ui::help(
            "名前を変えた記録から、元の名前に戻します（更新の画面で版を直したものも入っています）。",
        ));
        if d.logs.is_empty() {
            return card.child(ui::faint("名前を変えた記録はまだありません。"));
        }
        let busy = self.job.is_some();
        card.children(d.logs.iter().enumerate().map(|(i, l)| {
            let log = l.clone();
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("{}　{}", when_text(l.at, now), l.name)),
                )
                .child(ui::faint(format!("（戻せるもの {} 件）", l.count)))
                .child(
                    Button::new(("undo", i))
                        .label("戻す…")
                        .small()
                        .disabled(l.count == 0 || busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.confirm_undo(&log, cx))),
                )
        }))
    }

    /// 画面の下：確かめる欄か、「名前を変える」の帯
    fn dock(&self, d: &Data, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(a) = &self.asking {
            return Some(
                ui::confirm_box(a.title.clone(), &a.lines).child(
                    ui::buttons()
                        .child(
                            Button::new("ask-ok")
                                .label(a.ok)
                                .small()
                                .primary()
                                .disabled(self.job.is_some())
                                .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx))),
                        )
                        .child(
                            Button::new("ask-no")
                                .label(a.no)
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx))),
                        ),
                ),
            );
        }
        let n = self.chosen.len();
        if n == 0 || !d.collected {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(ui::line_strong())
                .bg(ui::surface2())
                .child(format!("チェックした {n} 件"))
                .child(div().flex_1())
                .child(
                    Button::new("apply")
                        .label("名前を変える…")
                        .primary()
                        .disabled(self.job.is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_apply(cx))),
                ),
        )
    }
}

impl Render for RenamePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().flex().flex_col().gap_3();
        let Some(d) = self.data.as_ref() else {
            return root
                .child(ui::page_head("フォルダ名をそろえる", ""))
                .map(|r| match &self.load_error {
                    Some(e) => r.child(ui::error_text(e.clone())).child(
                        div().child(
                            Button::new("reload")
                                .label("読み直す")
                                .on_click(cx.listener(|this, _, window, cx| this.load(true, window, cx))),
                        ),
                    ),
                    None => r.child(ui::faint("読み込んでいます…")),
                })
                .into_any_element();
        };
        let body = div()
            .id("rename-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.head(d, cx))
            .child(ui::faint(
                "持っている作品のフォルダ・ファイルの名前を「RJ番号 正式な作品名 v版」に変えます（版は今の名前から読めたときだけ）。最初からチェックが付くのは、手がかりが確かなものだけです。",
            ))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .children(self.notices(cx))
            .map(|r| {
                if d.collected {
                    r.child(self.table(d, cx))
                } else {
                    r.child(
                        Self::empty_box()
                            .child(ui::help("「対象を集める」を押すと、名前を変えられるフォルダ・ファイルを集めます。"))
                            .child(div().child(self.collect_button("collect-empty", false, cx))),
                    )
                }
            })
            .child(self.logs(d, cx));
        root.child(body).children(self.dock(d, cx)).into_any_element()
    }
}
