// ライブラリの「届いたもの」の欄：設定の落とし先に落とし終えたアーカイブを並べ、取り込み方を勧める。
// ここでは取り込まない。ボタンを押すと、ライブラリの画面（library.rs）に Choice で頼み、今ある欄
// （「作品を取り込む」・「更新」の「新しい版を取り込む」・作品の「パッチ」）に、選んだアーカイブを入れて開く。
// 落とし先は、窓が前にある間だけ、少しおきに見る（しまってある間にディスクやネットワークのドライブを起こさない）

use crate::api::Api;
use crate::library_model::{date, size_text, when_text};
use crate::ui;
use chrono::Local;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::arrivals::{Arrival, ArrivalWork, ArrivalsView, Pick, Suggest};
use std::collections::HashMap;
use std::time::Duration;

/// 落とし先を見る間
const LOOK_EVERY: Duration = Duration::from_secs(10);
/// 一度に出す数（「続きを表示」で、これだけ増やす）
const PAGE: usize = 20;

/// 選んだ取り込み方
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// 新しく取り込む（アーカイブ）
    New(String),
    /// 新しい版に入れ替える
    Replace(Replace),
    /// パッチを当てる。path は当てる作品（None なら、一覧で選んでもらう）
    Patch { source: String, path: Option<String> },
    /// 設定で落とし先を選ぶ
    Settings,
}

/// 新しい版に入れ替えるもの（「更新」の画面に渡す）
#[derive(Debug, Clone, PartialEq)]
pub struct Replace {
    pub source: String,
    /// 入れ替える作品（古い版）の場所と名前
    pub path: String,
    pub name: String,
    /// アーカイブの名前から読んだ版（なければ空）
    pub version: String,
}

impl EventEmitter<Choice> for ArrivalsPanel {}

pub struct ArrivalsPanel {
    api: Api,
    data: Option<ArrivalsView>,
    /// 見ている途中（重ねて見ない）
    busy: bool,
    error: Option<String>,
    /// 相手の作品が 2 つ以上あるとき、選んだもの（アーカイブの場所 → 何番目か）
    chosen: HashMap<String, usize>,
    /// 出さないものも並べているか
    show_hidden: bool,
    shown: usize,
    _subs: Vec<Subscription>,
}

/// 名前の下に出す 1 行（分割の数・大きさ・届いた日時・場所）
fn sub_line(a: &Arrival, now: chrono::NaiveDateTime) -> String {
    let mut parts = Vec::new();
    if a.files > 1 {
        parts.push(format!("{} 個に分割", a.files));
    }
    parts.push(size_text(i64::try_from(a.size).unwrap_or(i64::MAX)));
    parts.push(when_text(date(&a.at), now));
    parts.push(a.path.clone());
    parts.join(" ・ ")
}

/// 途中のものの知らせ（なければ空）
fn waiting_text(waiting: &[String]) -> String {
    if waiting.is_empty() {
        return String::new();
    }
    let mut names = waiting.iter().take(3).cloned().collect::<Vec<_>>().join("、");
    if waiting.len() > 3 {
        names.push_str(" など");
    }
    format!("落としている途中 {} 件（終わると、ここに出ます）：{names}", waiting.len())
}

impl ArrivalsPanel {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // 窓を前に出したら、すぐ見る
        let subs = vec![cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh(window, cx);
            }
        })];
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let open = this.update_in(cx, |this, window, cx| {
                    if this.data.is_none() || window.is_window_active() {
                        this.refresh(window, cx);
                    }
                });
                if open.is_err() {
                    break;
                }
                cx.background_executor().timer(LOOK_EVERY).await;
            }
        })
        .detach();
        ArrivalsPanel {
            api,
            data: None,
            busy: false,
            error: None,
            chosen: HashMap::new(),
            show_hidden: false,
            shown: PAGE,
            _subs: subs,
        }
    }

    /// 届いたものの数（ライブラリのボタンに出す）
    pub fn count(&self) -> usize {
        self.data.as_ref().map_or(0, |d| d.items.len())
    }

    /// 落とし先を見直す
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.arrivals() }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                // 読めなかったときも、前に見たものは残す（一時的なことがある）。変わったときだけ描き直す
                let error = r.as_ref().err().cloned();
                let new = r.ok().filter(|d| this.data.as_ref() != Some(d));
                if new.is_some() || error != this.error {
                    cx.notify();
                }
                if new.is_some() {
                    this.data = new;
                }
                this.error = error;
            });
        })
        .detach();
    }

    /// 変える操作（あとで・出さない・また出す）をして、見直す。gone は、先に一覧から外すもの
    fn change(
        &mut self,
        gone: &[Pick],
        f: impl FnOnce(&Api) -> Result<(), String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(d) = self.data.as_mut() {
            d.items.retain(|a| !gone.iter().any(|p| p.path == a.path));
        }
        cx.notify();
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { f(&api) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.error = r.err();
                this.refresh(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn later(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let p = pick.clone();
        self.change(&[pick], move |api| api.arrival_later(&p), window, cx);
    }

    fn hide(&mut self, picks: Vec<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        let p = picks.clone();
        self.change(&picks, move |api| api.hide_arrivals(&p), window, cx);
    }

    fn unhide(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.change(&[], move |api| api.unhide_arrivals(&paths), window, cx);
    }

    /// 相手の作品（2 つ以上あれば、選んだもの）
    fn work_of<'a>(&self, a: &'a Arrival) -> Option<&'a ArrivalWork> {
        a.works.get(self.chosen.get(&a.path).copied().unwrap_or(0)).or(a.works.first())
    }

    /// 取り込み方のボタンを押したとき
    fn choose(&mut self, path: &str, how: Suggest, cx: &mut Context<Self>) {
        let Some(a) = self.data.as_ref().and_then(|d| d.items.iter().find(|a| a.path == path)) else {
            return;
        };
        let source = a.path.clone();
        let choice = match (how, self.work_of(a)) {
            (Suggest::New, _) => Choice::New(source),
            (Suggest::Replace, Some(w)) => Choice::Replace(Replace {
                source,
                path: w.path.clone(),
                name: w.name.clone(),
                version: a.version.clone(),
            }),
            // 入れ替える相手がなければ、ボタンを出していない
            (Suggest::Replace, None) => return,
            (Suggest::Patch, w) => Choice::Patch {
                source,
                path: w.filter(|w| !w.is_archive).map(|w| w.path.clone()),
            },
        };
        cx.emit(choice);
    }

    // ---------- 描く ----------

    /// 取り込み方のボタン（勧めるものを目立たせる）
    fn how_buttons(&self, ix: usize, a: &Arrival, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, label: &'static str, how: Suggest, cx: &mut Context<Self>| {
            let path = a.path.clone();
            Button::new((id, ix))
                .label(label)
                .small()
                .when(a.suggest == Some(how), |b| b.primary())
                .on_click(cx.listener(move |this, _, _, cx| this.choose(&path, how, cx)))
        };
        let (pick, hide) = (a.pick(), a.pick());
        ui::buttons()
            .when(!a.other_tool, |d| {
                d.child(button("ar-new", "新しく取り込む…", Suggest::New, cx))
                    .when(!a.works.is_empty(), |d| {
                        d.child(button("ar-replace", "新しい版に入れ替える…", Suggest::Replace, cx))
                    })
                    .child(button("ar-patch", "パッチを当てる…", Suggest::Patch, cx))
            })
            .child(
                Button::new(("ar-later", ix))
                    .label("あとで")
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| this.later(pick.clone(), window, cx))),
            )
            .child(
                Button::new(("ar-hide", ix))
                    .label("出さない")
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| this.hide(vec![hide.clone()], window, cx))),
            )
    }

    /// 相手の作品が 2 つ以上あるとき、選ぶボタン
    fn work_buttons(&self, ix: usize, a: &Arrival, cx: &mut Context<Self>) -> Option<Div> {
        if a.works.len() < 2 || a.other_tool {
            return None;
        }
        let now = self.chosen.get(&a.path).copied().unwrap_or(0);
        Some(
            ui::buttons()
                .child(ui::label("相手の作品"))
                .children(a.works.iter().enumerate().map(|(i, w)| {
                    let path = a.path.clone();
                    Button::new(SharedString::from(format!("ar-work-{ix}-{i}")))
                        .label(w.name.clone())
                        .xsmall()
                        .when(now == i, |b| b.primary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.chosen.insert(path.clone(), i);
                            cx.notify();
                        }))
                })),
        )
    }

    fn row(&self, ix: usize, a: &Arrival, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .border_b_1()
            .border_color(ui::line())
            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(a.name.clone()))
            .child(ui::faint(sub_line(a, Local::now().naive_local())))
            .children(a.lines.iter().map(|l| div().child(l.clone())))
            .children(self.work_buttons(ix, a, cx))
            .child(self.how_buttons(ix, a, cx))
    }

    /// 出さないものの数と、並べるボタン
    fn hidden_list(&self, d: &ArrivalsView, cx: &mut Context<Self>) -> Option<Div> {
        if d.hidden.is_empty() {
            return None;
        }
        let head = ui::buttons().child(ui::faint(format!("出さないもの {} 件", d.hidden.len()))).child(
            Button::new("ar-show-hidden")
                .label(if self.show_hidden { "隠す" } else { "見る" })
                .xsmall()
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_hidden = !this.show_hidden;
                    cx.notify();
                })),
        );
        // まとめて戻すのは、「出さない」を押したものだけ（取り込み済みのものは 1 つずつ）
        let mine: Vec<String> = d.hidden.iter().filter(|p| !p.done).map(|p| p.path.clone()).collect();
        let head = head.when(self.show_hidden && mine.len() > 1, |h| {
            h.child(
                Button::new("ar-unhide-all")
                    .label(format!("「出さない」にした {} 件を全部また出す", mine.len()))
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| this.unhide(mine.clone(), window, cx))),
            )
        });
        Some(div().flex().flex_col().gap_1().child(head).when(self.show_hidden, |list| {
            list.children(d.hidden.iter().enumerate().map(|(ix, p)| {
                let path = p.path.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(ui::faint(if p.done { "済み" } else { "出さない" }).w(px(64.)).flex_none())
                    .child(div().flex_1().min_w_0().truncate().child(p.path.clone()))
                    .child(
                        Button::new(("ar-unhide", ix))
                            .label("また出す")
                            .xsmall()
                            .on_click(cx.listener(move |this, _, window, cx| this.unhide(vec![path.clone()], window, cx))),
                    )
            }))
        }))
    }

    fn list(&self, d: &ArrivalsView, cx: &mut Context<Self>) -> Div {
        let rest = d.items.len().saturating_sub(self.shown);
        let mut out = div().flex().flex_col().gap_2();
        if !d.missing_dirs.is_empty() {
            out = out.child(ui::notice(
                format!(
                    "見つからない落とし先があります：{}。ドライブがつながっているか確かめてください。",
                    d.missing_dirs.join("、")
                ),
                true,
            ));
        }
        if !d.collected {
            out = out.child(ui::notice(
                "まだ作品を集めていないので、持っている作品と比べられません。先に「作品を集める」を押してください。",
                true,
            ));
        }
        if d.items.is_empty() {
            out = out.child(ui::help("今は、届いたものはありません。"));
        }
        let waiting = waiting_text(&d.waiting);
        out.children(d.items.iter().take(self.shown).enumerate().map(|(ix, a)| self.row(ix, a, cx)))
            .when(rest > 0, |o| {
                o.child(
                    ui::buttons().child(
                        Button::new("ar-more")
                            .label(format!("続きを表示（残り {rest} 件）"))
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shown += PAGE;
                                cx.notify();
                            })),
                    ),
                )
            })
            .when(d.items.len() > 1, |o| {
                let all: Vec<Pick> = d.items.iter().map(Arrival::pick).collect();
                o.child(
                    ui::buttons().child(
                        Button::new("ar-hide-all")
                            .label(format!("今ある {} 件を全部「出さない」にする", all.len()))
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| this.hide(all.clone(), window, cx))),
                    ),
                )
            })
            .when(!waiting.is_empty(), |o| o.child(ui::faint(waiting)))
            .children(self.hidden_list(d, cx))
    }
}

impl Render for ArrivalsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(ui::line_strong())
            .child(ui::label("届いたもの"))
            .children(self.error.clone().map(ui::error_text));
        let Some(d) = &self.data else {
            return root.when(self.error.is_none(), |r| r.child(ui::faint("読み込んでいます…")));
        };
        if d.dirs.is_empty() {
            return root
                .child(ui::help(
                    "落とし先のフォルダを選ぶと、落とし終えたアーカイブ（zip・7z・rar）をここに並べ、取り込み方を勧めます。",
                ))
                .child(
                    ui::buttons().child(
                        Button::new("ar-settings")
                            .label("設定で落とし先を選ぶ")
                            .small()
                            .primary()
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Choice::Settings))),
                    ),
                );
        }
        root.child(ui::faint(
            "落とし先に落とし終えたアーカイブです。名前から、取り込み方を勧めます。ボタンを押しても、すぐには取り込みません（次の欄で確かめてから進めます）。",
        ))
        .child(self.list(d, cx))
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{ArrivalsPanel, Choice, sub_line, waiting_text};
    use crate::testkit::{act, api, open, read, temp_dir, wait_until};
    use gpui_kit::TestAppContext;
    use ludifolio_app::arrivals::{Arrival, Suggest};
    use ludifolio_app::settings::SettingsPatch;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[gpui_kit::test]
    fn lists_what_arrived_and_hands_over_the_choice(cx: &mut TestAppContext) {
        let t = temp_dir("gui-arrivals");
        let (dl, data) = (t.join("dl"), t.join("data"));
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let api = api(&data);
        let (w, page) = open(cx, |window, cx| ArrivalsPanel::new(api.clone(), window, cx));

        // 落とし先を選ぶまでは、何も見ない
        assert!(read(cx, &page, |p| p.data.as_ref().is_some_and(|d| d.dirs.is_empty())));
        api.update_settings(&SettingsPatch {
            arrival_dirs: Some(vec![dl.to_string_lossy().into_owned()]),
            ..Default::default()
        })
        .unwrap();
        // 前からあったファイルにする（日時を変えたばかりのものは、変わらないのを確かめるまで出ない）
        for name in ["架空の旅.zip", "架空の海.zip"] {
            let f = std::fs::File::create(dl.join(name)).unwrap();
            std::io::Write::write_all(&mut &f, b"zz").unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(600))
                .unwrap();
        }
        act(cx, w, &page, |p, window, cx| p.refresh(window, cx));
        wait_until(cx, &page, |p| p.count() == 2);

        // 選んだ取り込み方を、ライブラリの画面に頼む（ここでは何も変えない）
        let got: Rc<RefCell<Vec<Choice>>> = Rc::default();
        let log = got.clone();
        let _sub = cx.update(|cx| cx.subscribe(&page, move |_, ev: &Choice, _| log.borrow_mut().push(ev.clone())));
        let path = dl.join("架空の旅.zip").to_string_lossy().into_owned();
        act(cx, w, &page, |p, _, cx| {
            p.choose(&path, Suggest::New, cx);
            p.choose(&path, Suggest::Replace, cx);
            p.choose(&path, Suggest::Patch, cx);
        });
        assert_eq!(
            *got.borrow(),
            [
                Choice::New(path.clone()),
                Choice::Patch {
                    source: path.clone(),
                    path: None
                }
            ]
        );

        // 出さない → また出す
        let pick = read(cx, &page, |p| {
            p.data.as_ref().unwrap().items.iter().find(|a| a.path == path).unwrap().pick()
        });
        act(cx, w, &page, |p, window, cx| p.hide(vec![pick], window, cx));
        wait_until(cx, &page, |p| p.count() == 1 && p.data.as_ref().unwrap().hidden.len() == 1);
        act(cx, w, &page, |p, window, cx| p.unhide(vec![path.clone()], window, cx));
        wait_until(cx, &page, |p| p.count() == 2);
    }

    #[test]
    fn texts() {
        let a = Arrival {
            path: "D:\\落とし先\\架空.part1.rar".into(),
            name: "架空.part1.rar".into(),
            files: 3,
            size: 3 * 1024 * 1024,
            at: "2026-12-26T09:05:00".into(),
            version: String::new(),
            suggest: None,
            lines: vec![],
            works: vec![],
            other_tool: false,
        };
        let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 26)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        assert_eq!(sub_line(&a, now), "3 個に分割 ・ 3 MB ・ 今日 9:05 ・ D:\\落とし先\\架空.part1.rar");
        assert_eq!(waiting_text(&[]), "");
        let names: Vec<String> = ["a.zip", "b.zip", "c.zip", "d.zip"].map(String::from).into();
        assert!(waiting_text(&names).ends_with("a.zip、b.zip、c.zip など"));
    }
}
