// 「更新」の画面を描く部分：上の帯・知らせ・表・行を開いたときの版を直す欄と取り込む欄。
// 状態と操作（調べる・TSV を読む・版を直す・取り込む）は mod.rs にある。

use crate::api::open_in_edge;
use crate::job;
use crate::library::Navigate;
use crate::library_model::{safe_url, when_text};
use crate::ui;
use crate::updates_model::{self as m, Data, Old, Row, View};
use chrono::Local;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::radio::Radio;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Answer, Mode, Preview, Shown, UpdatesPage, need_hard};

impl UpdatesPage {
    fn head(&self, d: &Data, view: View, cx: &mut Context<Self>) -> Div {
        let title = if matches!(view, View::List | View::Nothing) {
            format!("新しい版がある作品 {}", d.todo())
        } else {
            "更新".into()
        };
        let now = Local::now().naive_local();
        let mut meta = Vec::new();
        if d.received_at.is_some() {
            meta.push(format!("AS で調べた {}", when_text(d.received_at, now)));
        }
        if d.owned_count > 0 {
            meta.push(format!("持っている作品 {}", d.owned_count));
        }
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::page_head(title, meta.join("　・　")))
            .child(div().flex_1())
            .when(view == View::List, |h| h.child(div().w(px(260.)).child(Input::new(&self.search))))
            .child(self.check_button("check", cx))
    }

    fn check_button(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .label("AS で更新を調べる")
            .primary()
            .disabled(self.job.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.check(window, cx)))
    }

    fn tsv_button(&self, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .label(label)
            .xsmall()
            .ghost()
            .on_click(cx.listener(|this, _, window, cx| this.read_tsv(window, cx)))
    }

    /// AS の結果を待っている帯・飛ばしたフォルダ・取り込んだあとの知らせ
    fn notices(&self, d: &Data, cx: &mut Context<Self>) -> Vec<Div> {
        let mut out = Vec::new();
        if let Some(w) = &self.waiting {
            out.push(
                ui::notice(w.clone(), false).when_some(self.as_url.clone().filter(|_| d.checking), |n, url| {
                    n.child(
                        div().mt_1().child(
                            Button::new("open-as")
                                .label("AS のページをもう一度開く")
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, _| open_in_edge(url.clone()))),
                        ),
                    )
                }),
            );
        }
        let skipped = m::skipped_dirs_text(&d.missing_dirs, &d.unreadable_dirs, "");
        if !skipped.is_empty() {
            out.push(ui::notice(skipped, true));
        }
        if let Some(im) = &self.imported {
            let new_path = im.new_path.clone();
            let dir = im.backup_dir.clone();
            out.push(
                ui::notice(im.lines.join("\n"), im.warn).child(
                    ui::buttons()
                        .mt_1()
                        .when(!new_path.is_empty(), |b| {
                            b.child(
                                Button::new("open-new")
                                    .label("新しい版を開く")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, window, cx| this.open_folder(new_path.clone(), window, cx))),
                            )
                        })
                        .when(!dir.is_empty(), |b| {
                            b.child(Button::new("open-backup").label("退避先を開く").xsmall().on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let dir = dir.clone();
                                    this.open_quiet(move |api| api.open_save_backups(&dir), window, cx)
                                },
                            )))
                        })
                        .child(
                            Button::new("imported-close")
                                .label("閉じる")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.imported = None;
                                    cx.notify();
                                })),
                        ),
                ),
            );
        }
        out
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

    fn start_state(&self, cx: &mut Context<Self>) -> Div {
        Self::empty_box()
            .child(ui::help(
                "「AS で更新を調べる」を押すと、ゲームフォルダから持っている作品を集めて AS Patch Finder に渡し、AS で新しい版を探します。結果は自動でここに届きます。",
            ))
            .child(div().child(self.check_button("check-empty", cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(ui::faint("AS Patch Finder で保存した結果のファイルがあれば"))
                    .child(self.tsv_button("tsv-empty", "TSV を読み込む", cx))
                    .child(ui::faint("こともできます。")),
            )
    }

    fn need_owned_state(&self, cx: &mut Context<Self>) -> Div {
        Self::empty_box()
            .child(ui::help(
                "AS の結果はありますが、手元の持っている作品をまだ集めていません。「AS で更新を調べる」を押すと、ゲームフォルダを調べて新しい版がある作品を出します。",
            ))
            .child(div().child(self.check_button("check-owned", cx)))
    }

    fn tsv_footer(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(ui::faint("AS から結果が届かないときは、AS Patch Finder で保存した結果を"))
            .child(self.tsv_button("tsv-footer", "TSV で読み込めます", cx))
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
            .child(div().flex_1().child("作品"))
            .child(div().w(px(200.)).flex_none().child("手元 → AS の最新"))
            .child(div().w(px(300.)).flex_none())
    }

    fn row_line(&self, i: usize, r: &Row, cx: &mut Context<Self>) -> Div {
        let is_open = self.open.as_deref() == Some(r.code.as_str());
        let code = r.code.clone();
        let mut actions = div()
            .w(px(300.))
            .flex_none()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap_1();
        if r.fixed {
            actions = actions.child(ui::tag("直した", Some(ui::ok_soft()), ui::ok_color(), None, true));
            if !r.undo_log.is_empty() {
                let log = r.undo_log.clone();
                actions = actions.child(
                    Button::new(("undo", i))
                        .label("戻す")
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| this.undo(log.clone(), window, cx))),
                );
            }
        } else if r.done() {
            let code = code.clone();
            actions = actions
                .child(ui::tag("同じ版", Some(ui::ok_soft()), ui::ok_color(), None, true))
                .child(
                    Button::new(("unsame", i))
                        .label("戻す")
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| this.mark_same(code.clone(), false, window, cx))),
                );
        } else {
            if let Some(url) = safe_url(&r.url) {
                actions = actions.child(
                    Button::new(("thread", i))
                        .label("スレッド")
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                );
            }
            let (c1, c2) = (code.clone(), code.clone());
            actions = actions
                .child(
                    Button::new(("import", i))
                        .label("取り込む…")
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| this.open_mode(c1.clone(), Mode::Import, window, cx))),
                )
                .child(if r.by_date.is_some() {
                    Button::new(("same", i))
                        .label("同じ版だった")
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| this.mark_same(c2.clone(), true, window, cx)))
                } else {
                    Button::new(("fix", i))
                        .label(m::fix_label(&r.suggested))
                        .small()
                        .primary()
                        .on_click(cx.listener(move |this, _, window, cx| this.open_mode(c2.clone(), Mode::Edit, window, cx)))
                });
        }
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(ui::line())
            .when(is_open, |d| d.bg(ui::surface2()))
            .child(
                div()
                    .id(("toggle", i))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(code.clone(), cx)))
                    .child(div().text_color(ui::faint_color()).child(if is_open { "▾" } else { "▸" }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(r.done(), |d| d.text_color(ui::faint_color()))
                            .child(r.label().to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(ui::faint_color())
                            .child(r.code.clone()),
                    )
                    .when(r.by_title && !r.done(), |d| {
                        d.child(ui::tag("要確認", Some(ui::warn_soft()), ui::warn(), None, true).flex_none())
                    }),
            )
            .child(div().w(px(200.)).flex_none().child(match &r.by_date {
                Some(d) => m::version_arrow(&d.local, &d.latest),
                None => m::version_arrow(if r.folder_ver.is_empty() { &r.local_ver } else { &r.folder_ver }, &r.latest),
            }))
            .child(actions)
    }

    fn panel() -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(ui::line())
            .bg(ui::surface2())
    }

    fn detail(&self, r: &Row, cx: &mut Context<Self>) -> Div {
        let path = r.path.clone();
        let (code, code2) = (r.code.clone(), r.code.clone());
        let page = ludifolio_app::library::page_link(&r.code);
        let route = format!("dedupe?code={}", crate::api::encode(&r.code));
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::label("場所"))
            .child(div().text_size(px(12.)).child(r.path.clone()))
            .child(
                ui::buttons()
                    .mt_1()
                    .child(
                        Button::new("d-folder")
                            .label(if r.is_archive {
                                "ファイルの場所を開く"
                            } else {
                                "フォルダを開く"
                            })
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| this.open_folder(path.clone(), window, cx))),
                    )
                    .when_some(page, |b, (label, url)| {
                        b.child(
                            Button::new("d-page")
                                .label(label)
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                        )
                    })
                    .when_some(safe_url(&r.url), |b, url| {
                        b.child(
                            Button::new("d-thread")
                                .label("スレッド")
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                        )
                    }),
            );
        let right =
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(ui::label("版"))
                .child(m::version_line(r))
                .when_some(r.by_date.as_ref(), |d, by| {
                    d.child(m::date_line(by)).child(ui::faint(if by.same {
                        "同じ版だと確かめました。AS にもっと新しい日付のものが出たら、また並びます。"
                    } else {
                        "版の番号では比べられないので、日付で比べました。手元の日付は、作品の中のいちばん新しいファイルのものです。「スレッド」を開いて確かめ、同じ版なら「同じ版だった」を押してください（もっと新しい版が出るまで、一覧の終わりへ移します）。"
                    }))
                })
                .when(!r.inside_ver.is_empty() && !r.fixed && r.by_date.is_none(), |d| {
                    d.child(ui::faint(
                    "手元の版は、作品の中から読んだものです。作者が書き直し忘れて古いままのこともあるので、合っているか確かめてください。",
                ))
                })
                .when(r.by_title && !r.done(), |d| {
                    d.child(div().text_color(ui::warn()).child(
                        "作品名で見つけたスレッドです。続編や別の作品のこともあるので、「スレッド」を開いて、同じ作品か確かめてください。",
                    ))
                })
                .map(|d| {
                    if r.fixed {
                        d.child(ui::faint("フォルダ名の版は AS の最新と同じです。"))
                    } else {
                        // 直した作品（フォルダ名がもう AS の最新）は取り込むものがない
                        d.child(div().mt_2().child(ui::label("新しい版を落としたら")))
                            .child(div().child(
                                Button::new("d-import").label("新しい版を取り込む…").small().primary().on_click(
                                    cx.listener(move |this, _, window, cx| this.open_mode(code.clone(), Mode::Import, window, cx)),
                                ),
                            ))
                            .child(ui::faint(
                                "展開・セーブの引き継ぎ・古い版の片付け・フォルダ名の版をまとめて行います。",
                            ))
                    }
                })
                .child(div().mt_2().child(ui::label("自分で展開して片付けるとき")))
                .child(
                    ui::buttons()
                        .child(
                            Button::new("d-dedupe")
                                .label("古いほうを片付ける…")
                                .small()
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone())))),
                        )
                        .child(
                            Button::new("d-rename")
                                .label("新しいほうの名前をそろえる…")
                                .small()
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate("rename".into())))),
                        )
                        .when(r.by_date.is_some(), |b| {
                            b.child(
                                Button::new("d-fix")
                                    .label(m::fix_label(&r.suggested))
                                    .small()
                                    .on_click(cx.listener(move |this, _, window, cx| this.open_mode(code2.clone(), Mode::Edit, window, cx))),
                            )
                        }),
                );
        Self::panel().child(div().flex().gap_6().child(left).child(right))
    }

    /// 下見の答え（または理由）を出す
    fn preview_lines(&self, ok: impl Fn(&Answer) -> Vec<Div>) -> Vec<Div> {
        match self.preview.as_ref().map(|p| &p.shown) {
            None => Vec::new(),
            Some(Shown::Hint(t)) => vec![ui::faint(t.clone())],
            Some(Shown::Error(e)) => vec![ui::error_text(e.clone())],
            Some(Shown::Ok(v)) => ok(v),
        }
    }

    fn close_button(id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id).label("やめる").small().on_click(cx.listener(|this, _, _, cx| {
            this.mode = Mode::Detail;
            this.target = None;
            this.preview = None;
            this.row_error = None;
            this.seq += 1;
            cx.notify();
        }))
    }

    /// ライブラリの「届いたもの」から来たときの、取り込む欄（一覧の上に出す）
    fn target_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.target.as_ref()?;
        Some(
            div()
                .flex()
                .flex_col()
                .rounded_lg()
                .border_1()
                .border_color(ui::line_strong())
                .overflow_hidden()
                .child(
                    div()
                        .px_3()
                        .pt_3()
                        .bg(ui::surface2())
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("「{}」を新しい版に入れ替えます", t.name)),
                )
                .child(self.importer(cx)),
        )
    }

    fn editor(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.ready(cx).is_some() && !self.renaming;
        Self::panel()
            .child(ui::label("フォルダ名の版を書き換える"))
            .child(div().w(px(220.)).child(Input::new(&self.version)))
            .children(self.preview_lines(|p| match p {
                Answer::Rename(p) => vec![
                    ui::faint(p.old_name.clone()),
                    div().child(format!("↓ {}", p.new_name)).font_weight(FontWeight::SEMIBOLD),
                ],
                Answer::Import(_) => Vec::new(),
            }))
            .child(
                ui::buttons()
                    .child(
                        Button::new("e-ok")
                            .label("名前を変える")
                            .small()
                            .primary()
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))),
                    )
                    .child(Self::close_button("e-cancel", cx)),
            )
            .when_some(self.row_error.clone(), |d, e| d.child(ui::error_text(e)))
            .child(ui::faint(
                "名前を変えたあとも、この画面の「戻す」で元に戻せます。ゲームを起動中だと変えられません。",
            ))
    }

    fn importer(&self, cx: &mut Context<Self>) -> Div {
        let imp = &self.imp;
        let ready = self.ready(cx).is_some() && self.job.is_none();
        let shown = match &self.preview {
            Some(Preview { shown: Shown::Ok(p), key }) if *key == self.preview_key(cx) => Some(p),
            _ => None,
        };
        let is_archive = shown.is_some_and(|p| matches!(p, Answer::Import(p) if p.source_is_archive));
        let hard_needed = shown.is_some_and(|p| need_hard(p, imp.old));
        let (old, archive) = (imp.old, imp.archive_recycle);
        Self::panel()
            .child(ui::label("新しい版を取り込む"))
            .child(
                ui::buttons()
                    .child(
                        Button::new("i-archive")
                            .label("アーカイブを選ぶ…")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| this.pick_source(false, window, cx))),
                    )
                    .child(
                        Button::new("i-folder")
                            .label("展開したフォルダを選ぶ…")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| this.pick_source(true, window, cx))),
                    ),
            )
            .child(if imp.source.is_empty() {
                ui::faint("まだ選んでいません（zip・7z・rar のアーカイブか、展開したフォルダ）")
            } else {
                div().text_size(px(12.)).child(imp.source.clone())
            })
            .child(ui::label("新しい版（フォルダ名に入れる版）"))
            .child(div().w(px(220.)).child(Input::new(&self.version)))
            .child(ui::label("古い版"))
            .child(
                Radio::new("i-old-recycle")
                    .label("ごみ箱へ送る（セーブは退避してから、新しい版へ写す）")
                    .checked(imp.old == Old::Recycle)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.set_old(Old::Recycle, cx))),
            )
            .child(
                Radio::new("i-old-keep")
                    .label("残す（新しい版へセーブを写すだけ）")
                    .checked(imp.old == Old::Keep)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.set_old(Old::Keep, cx))),
            )
            .when(is_archive, |d| {
                d.child(ui::label("アーカイブのパスワード"))
                    .child(div().w(px(220.)).child(Input::new(&self.password)))
                    .child(
                    Checkbox::new("i-archive-recycle")
                        .label("うまくいったら、落としたアーカイブをごみ箱へ送る")
                        .checked(imp.archive_recycle)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.imp.archive_recycle = *on;
                            cx.notify();
                        })),
                )
            })
            .when(hard_needed, |d| {
                d.child(
                    div().text_color(ui::warn()).child(
                        Checkbox::new("i-hard")
                            .label("古い版を消すと元に戻せないことを確かめました")
                            .checked(imp.hard)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.imp.hard = *on;
                                cx.notify();
                            })),
                    ),
                )
            })
            .when(!imp.source.is_empty(), |d| {
                d.children(self.preview_lines(|p| match p {
                    Answer::Import(p) => m::import_plan_lines(p, old, archive).into_iter().map(|t| div().child(t)).collect(),
                    Answer::Rename(_) => Vec::new(),
                }))
            })
            .child(
                ui::buttons()
                    .child(
                        Button::new("i-ok")
                            .label("取り込む")
                            .small()
                            .primary()
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
                    )
                    .child(Self::close_button("i-cancel", cx)),
            )
            .when_some(self.row_error.clone(), |d, e| d.child(ui::error_text(e)))
            .child(ui::faint(
                "zip は追加のインストールなしで展開できます。7z・rar は 7-Zip か NanaZip が入っていればそれを使い、なければ Windows に入っている機能で試します（♥ などを含む名前は 7-Zip か NanaZip が要ります）。パスワード付きの 7z・rar にも 7-Zip か NanaZip が要ります。分割した rar にも 7-Zip か NanaZip が要ります。残りも同じフォルダに置いて、1 つ目（.part1.rar）を選んでください。ほかの分割したアーカイブ（.7z.001 など）は、ほかのツールで展開してから「展開したフォルダを選ぶ」で選んでください。展開している間は「やめる」で止められます（古い版には触りません）。",
            ))
    }

    fn table(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        if self.rows.is_empty() {
            let q = self.search.read(cx).value().to_string();
            return Self::empty_box().child(ui::help(if q.trim().is_empty() {
                "手元より新しい版がある作品はありません。".into()
            } else {
                format!("「{}」に当てはまる作品はありません。", q.trim())
            }));
        }
        let mut list = div().flex().flex_col().child(Self::table_head());
        let mut before = None;
        for &ix in &self.rows {
            let r = &d.rows[ix];
            let group = r.group();
            let count = self.rows.iter().filter(|&&i| d.rows[i].group() == group).count();
            if let Some(h) = m::heading(before.replace(group), group, count) {
                list = list.child(div().px_2().pt_4().pb_1().child(ui::label(h)));
            }
            list = list.child(self.row_line(ix, r, cx));
            if self.open.as_deref() == Some(r.code.as_str()) {
                list = list.child(match self.mode {
                    Mode::Detail => self.detail(r, cx),
                    Mode::Edit => self.editor(cx),
                    Mode::Import => self.importer(cx),
                });
            }
        }
        list
    }

    /// 日付の差が小さい（同じ版らしい）作品の知らせと、並べる・隠すボタン
    fn near_footer(&self, d: &Data, cx: &mut Context<Self>) -> Option<Div> {
        let text = m::near_text(d, self.show_near);
        (!text.is_empty()).then(|| {
            div().flex().items_center().gap_1().child(ui::faint(text)).child(
                Button::new("near")
                    .label(if self.show_near { "隠す" } else { "並べる" })
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_near = !this.show_near;
                        this.refresh_rows(cx);
                    })),
            )
        })
    }
}

impl Render for UpdatesPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().flex().flex_col().gap_3();
        let Some(d) = self.data.as_ref() else {
            return root
                .child(ui::page_head("更新", ""))
                .map(|r| match &self.load_error {
                    Some(e) => r.child(ui::error_text(e.clone())).child(
                        div().child(
                            Button::new("reload")
                                .label("読み直す")
                                .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                        ),
                    ),
                    None => r.child(ui::faint("読み込んでいます…")),
                })
                .into_any_element();
        };
        let view = m::view(d);
        root.child(self.head(d, view, cx))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .children(self.notices(d, cx))
            .children(self.target_panel(cx))
            .map(|r| match view {
                View::Start => r.child(self.start_state(cx)),
                View::NeedOwned => r.child(self.need_owned_state(cx)),
                View::Nothing | View::List => r
                    .child(self.table(d, cx))
                    .children(self.near_footer(d, cx))
                    .child(self.tsv_footer(cx)),
            })
            .into_any_element()
    }
}
