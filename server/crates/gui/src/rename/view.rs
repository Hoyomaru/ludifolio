// 「フォルダ名」の画面を描く部分：上の帯・知らせ・表・行・番号を選ぶ欄・変えた記録・下の帯。
// 状態と操作（集める・検索する・作品名を取る・名前を変える・戻す）は mod.rs にある。

use crate::job;
use crate::library_model::when_text;
use crate::rename_model::{self as m, Data, Row};
use crate::ui;
use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Edit, LOG_LIMIT, Mode, ROW_LIMIT, RenamePage};

/// 列の幅（変える・番号・手がかり・状態・フォルダ）
const CHECK_W: f32 = 36.;
const CODE_W: f32 = 150.;
const CLUE_W: f32 = 120.;
const STATE_W: f32 = 130.;
const FOLDER_W: f32 = 32.;

impl RenamePage {
    fn collect_button(&self, id: &'static str, collected: bool, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .label(if collected {
                "集め直す"
            } else {
                "名前を変えるものを集める"
            })
            .when(!collected, |b| b.primary())
            .disabled(self.job.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.collect(window, cx)))
    }

    fn head(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let meta = if d.collected {
            format!("{} 件のうち {} 件を変えられます", d.rows.len(), d.ok_count())
        } else {
            String::new()
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::page_head("フォルダ名をそろえる", meta))
            .child(div().flex_1())
            // 始める前は、下の案内のほうに同じボタンがある
            .when(d.collected, |h| h.child(self.collect_button("collect", true, cx)))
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
                            .label("知らせを閉じる")
                            .small()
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

    // ---------- 一覧 ----------

    fn table_head() -> Div {
        ui::table_head()
            .child(div().w(px(CHECK_W)).flex_none().child("変える"))
            .child(div().flex_1().child("今の名前"))
            .child(div().w(px(CODE_W)).flex_none().child("番号"))
            .child(div().flex_1().child("新しい名前"))
            .child(div().w(px(CLUE_W)).flex_none().child("手がかり・決め手"))
            .child(div().w(px(STATE_W)).flex_none().child("状態"))
            .child(div().w(px(FOLDER_W)).flex_none())
    }

    /// 状態。札にするのは、番号を入れてほしいものだけ
    fn state_text(r: &Row) -> Div {
        match r.state.as_str() {
            "ok" => div().child(r.state_text.clone()),
            "nocode" => div().flex().child(ui::warn_tag(r.state_text.clone())),
            _ => div().text_color(ui::faint_color()).child(r.state_text.clone()),
        }
    }

    fn row_line(&self, ix: usize, r: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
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
        let code_text = if !r.code.is_empty() || !r.can_edit_code {
            div().truncate().child(r.code_text())
        } else {
            div().text_color(ui::faint_color()).child(if r.can_pick() {
                format!("候補 {} 件から選ぶ", r.choices.len())
            } else {
                "番号を入れる".into()
            })
        };
        let editing = self.edit.as_ref().is_some_and(|e| e.id == id);
        // 番号を変えられない行は、押しても開くものがない
        let row = if r.can_edit_code {
            ui::click_row(("row", ix), editing)
                .aria_label(r.old_name.clone())
                .aria_expanded(editing)
                .on_click(cx.listener(move |this, _, window, cx| this.press(id, window, cx)))
        } else {
            div().id(("row", ix))
        };
        row.flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(ui::line())
            .when(!ok, |d| d.text_color(ui::faint_color()))
            .child(ui::row_buttons(("chk-box", ix)).w(px(CHECK_W)).child(check))
            .child(div().flex_1().min_w_0().truncate().child(r.old_name.clone()))
            .child(
                div()
                    .w(px(CODE_W))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(r.can_edit_code, |d| d.child(ui::chevron(editing)))
                    .child(code_text.min_w_0()),
            )
            .child(div().flex_1().min_w_0().truncate().child(r.new_name.clone()))
            .child(
                div()
                    .w(px(CLUE_W))
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(ui::faint_color())
                    .child(r.clue_text.clone())
                    .when(!r.how.is_empty(), |d| d.child(div().child(r.how.clone()))),
            )
            .child(Self::state_text(r).w(px(STATE_W)).flex_none())
            .child(
                ui::row_buttons(("folder-box", ix)).w(px(FOLDER_W)).child(
                    Button::new(("folder", ix))
                        .icon(IconName::FolderOpen)
                        .tooltip("場所を開く")
                        .accessibility_label("場所を開く")
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |this, _, window, cx| this.open_folder(path.clone(), window, cx))),
                ),
            )
    }

    /// 自分で調べるための手がかり。コピーと、ブラウザで検索
    fn words_box(r: &Row, cx: &mut Context<Self>) -> Option<Div> {
        if r.words.is_empty() {
            return None;
        }
        let mut list = div().flex().flex_col().gap_1().child(ui::label(
            "調べるための手がかり（作品ページを見つけたら、その URL を下に貼ってください）",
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
                            .label("言葉をコピー")
                            .small()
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
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&dl))),
                        )
                        .child(
                            Button::new(("w-g", i))
                                .label("Google で検索")
                                .small()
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
            .ghost()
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
            .bg(ui::subtle());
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
                                .label("この作品名にする")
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
                        .selected(c.code.eq_ignore_ascii_case(&r.code))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.set_code(id, code.clone(), window, cx))),
                );
            }
            div().flex().flex_col().gap_1().child(ui::label("候補から選ぶ")).child(b)
        });
        panel
            .children(choices)
            .children(Self::words_box(r, cx))
            .child(ui::label("番号か、作品ページの URL を入れる"))
            .child(
                ui::buttons()
                    .child(div().flex_1().min_w(px(260.)).child(Input::new(&self.code_input)))
                    .child(
                        Button::new("e-code")
                            .label("この番号にする")
                            .small()
                            .primary()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.code_ok(window, cx))),
                    )
                    .child(Button::new("e-other").label("番号を使わず、作品名を入れる…").small().on_click(
                        cx.listener(move |this, _, window, cx| this.open_editor(id, Mode::Manual, "", String::new(), window, cx)),
                    ))
                    .child(Self::close_button(cx)),
            )
    }

    fn table(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        if d.rows.is_empty() {
            return div().py_4().child(ui::help("名前を変えられるフォルダはありません。"));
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
                            this.limit += ROW_LIMIT;
                            cx.notify();
                        })),
                ),
            )
        })
    }

    /// 名前を変えた記録（まだなければ出さない）
    fn logs(&self, d: &Data, cx: &mut Context<Self>) -> Option<Div> {
        if d.logs.is_empty() {
            return None;
        }
        let now = Local::now().naive_local();
        let section = ui::section("名前を変えた記録");
        let busy = self.job.is_some();
        let rest = d.logs.len().saturating_sub(self.log_limit);
        Some(
            section
                .child(div().children(d.logs.iter().take(self.log_limit).enumerate().map(|(i, l)| {
                    let log = l.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_1()
                        .border_b_1()
                        .border_color(ui::line())
                        .child(div().w(px(150.)).flex_none().child(match l.at {
                            Some(_) => when_text(l.at, now),
                            // 日時がわからない記録は、ファイルの名前で見分ける
                            None => l.name.clone(),
                        }))
                        .child(div().flex_1().min_w_0().child(ui::faint(if l.count > 0 {
                            format!("{} 件", l.count)
                        } else {
                            "戻せるものはありません".into()
                        })))
                        .when(l.count > 0, |d| {
                            d.child(
                                Button::new(("undo", i))
                                    .label("元の名前に戻す…")
                                    .small()
                                    .ghost()
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| this.confirm_undo(&log, cx))),
                            )
                        })
                })))
                .when(rest > 0, |s| {
                    s.child(
                        ui::buttons().child(
                            Button::new("more-logs")
                                .label(format!("前の記録も表示（残り {rest} 件）"))
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.log_limit += LOG_LIMIT * 4;
                                    cx.notify();
                                })),
                        ),
                    )
                }),
        )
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
                                .ghost()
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
            ui::dock().child(div().flex_1()).child(
                Button::new("apply")
                    .label(format!("チェックした {n} 件の名前を変える…"))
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
                        ui::buttons().child(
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
            .child(ui::help(
                "持っている作品の名前を「RJ番号 正式な作品名 v版」に変えます。最初からチェックが付くのは、番号が確かなものだけです。",
            ))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .children(self.notices(cx))
            .map(|r| {
                if d.collected {
                    r.child(self.table(d, cx))
                } else {
                    r.child(ui::buttons().child(self.collect_button("collect-empty", false, cx)))
                }
            })
            .children(self.logs(d, cx));
        root.child(body).children(self.dock(d, cx)).into_any_element()
    }
}
