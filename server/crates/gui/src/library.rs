// 「ライブラリ」の画面：持っている作品の一覧（探す・絞り込む・並べ替える・表とカード）と、
// 起動・表紙・印とメモ。
// web 版との違い：
// - 一覧は見えている所だけを描く（uniform_list）。300 件ずつの「もっと見る」はない
// - 行の高さをそろえるため、印・メモの欄と起動する exe の選ぶ欄は、一覧の中ではなく一覧の上に出す
// - 表とカードのどちらで並べるかは、開いている間だけ覚える
// - ほかの画面へのリンク（更新・重なり）は、GPUI のその画面を開く

use crate::add_work::{AddPanel, Added};
use crate::api::Api;
use crate::arrivals::{ArrivalsPanel, Choice as ArrivalChoice, Replace};
use crate::covers::CoverCache;
use crate::job::{self, Job, JobPage};
use crate::library_model::{self as m, Data, Item};
use crate::patch::PatchPanel;
use crate::saves::{self, SavesPanel};
use crate::ui;
use chrono::{Local, NaiveDateTime};
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::*;
use gpui_kit::component::{Disableable, IndexPath, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::library::Launch;
use ludifolio_app::tools::RemovePreview;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

/// 遊んでいる作品があるとき、遊び終わったかを読み直す間
const PLAY_REFRESH: Duration = Duration::from_secs(30);
/// 表の 1 行の高さ
const ROW_H: f32 = 96.;
/// カードの幅（これより狭くはしない）と、1 段の高さ
const CARD_W: f32 = 240.;
const CARD_H: f32 = 440.;
/// 一覧の横の余り（メニューの幅・余白・スクロールバー）
const SIDE: f32 = 180. + 40. + 16.;

/// ほかの画面へ（#/ の後ろ。例：updates、dedupe?code=RJ01000001）
pub struct Navigate(pub String);

#[derive(Clone, Copy, PartialEq)]
enum View {
    Table,
    Cards,
}

type Choice = Entity<SelectState<Vec<String>>>;

pub struct LibraryPage {
    api: Api,
    data: Option<Data>,
    load_error: Option<String>,
    /// 絞り込んで並べ替えた行（data.items の番号）
    rows: Rc<Vec<usize>>,
    show: usize,
    sort: usize,
    /// 印の絞り込み（""：すべて、"none"：印なし、ほかは印の値）
    mark: String,
    mark_values: Vec<String>,
    /// この作品（key）だけを出しているとき（Playnite の「Ludifolio で開く」）。探す・絞り込むを使うと外れる
    only: Option<String>,
    view: View,
    /// カードの 1 段の数（描くときに窓の幅から決める）
    cols: usize,
    /// 印・メモを直している作品の key
    edit: Option<String>,
    /// 起動する exe を選んでいる作品（フォルダ, exe の一覧）
    choose: Option<(String, Vec<String>)>,
    /// セーブの欄を開いている作品（フォルダ）と、その欄
    saves: Option<(String, Entity<SavesPanel>)>,
    /// パッチの欄を開いている作品（フォルダ）と、その欄
    patch: Option<(String, Entity<PatchPanel>)>,
    /// 「作品を取り込む」の欄（開いているとき）
    add: Option<(Entity<AddPanel>, Subscription)>,
    /// 「届いたもの」の欄（数をボタンに出すので、閉じていても持つ）と、開いているか
    arrivals: Entity<ArrivalsPanel>,
    show_arrivals: bool,
    /// 「届いたもの」のパッチを当てる作品を、選んでもらっているとき：そのアーカイブ
    patch_source: Option<String>,
    /// 片付ける作品を選んでいるとき：選んだもの（フォルダ）
    picked: Option<BTreeSet<String>>,
    /// 片付ける前に確かめる欄
    asking: Option<RemovePreview>,
    search: Entity<InputState>,
    memo: Entity<InputState>,
    show_select: Choice,
    sort_select: Choice,
    mark_select: Option<Choice>,
    edit_mark: Option<Choice>,
    /// 動いている裏の処理（集める・表紙を取る）
    job: Option<Job>,
    /// 一覧の上に出す知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
    watching: bool,
    scroll: UniformListScrollHandle,
    covers: Entity<CoverCache>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Navigate> for LibraryPage {}
/// 新しい版に入れ替える（「更新」の画面の取り込む欄で）
impl EventEmitter<Replace> for LibraryPage {}

impl JobPage for LibraryPage {
    fn api(&self) -> &Api {
        &self.api
    }
    fn job(&mut self) -> &mut Option<Job> {
        &mut self.job
    }
}

fn labels(list: &[(&str, &str)]) -> Vec<String> {
    list.iter().map(|(_, l)| l.to_string()).collect()
}

fn chosen_row(state: &Choice, cx: &App) -> Option<usize> {
    state.read(cx).selected_index(cx).map(|ix| ix.row)
}

impl LibraryPage {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("作品名・RJ 番号・メモで探す"));
        let memo = cx.new(|cx| InputState::new(window, cx).placeholder("メモ（例：2 章の途中・翻訳パッチ待ち）"));
        let show_select = cx.new(|cx| SelectState::new(labels(m::SHOWS), Some(IndexPath::new(0)), window, cx));
        let sort_select = cx.new(|cx| SelectState::new(labels(m::SORTS), Some(IndexPath::new(0)), window, cx));
        let arrivals = cx.new(|cx| ArrivalsPanel::new(api.clone(), window, cx));
        let subs = vec![
            // ほか（Playnite など）で遊んで戻ってきたとき
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.check_playing(window, cx);
                }
            }),
            cx.observe(&arrivals, |_, _, cx| cx.notify()),
            cx.subscribe_in(&arrivals, window, |this, _, ev: &ArrivalChoice, window, cx| {
                this.take_arrival(ev.clone(), window, cx)
            }),
            cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.refresh_rows(cx);
                }
            }),
            cx.subscribe_in(&memo, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.save_note(window, cx);
                }
            }),
            cx.subscribe_in(&show_select, window, |this, st, ev: &SelectEvent<Vec<String>>, _, cx| {
                if let SelectEvent::Confirm(Some(_)) = ev {
                    this.show = chosen_row(st, cx).unwrap_or(0);
                    this.refresh_rows(cx);
                }
            }),
            cx.subscribe_in(&sort_select, window, |this, st, ev: &SelectEvent<Vec<String>>, _, cx| {
                if let SelectEvent::Confirm(Some(_)) = ev {
                    this.sort = chosen_row(st, cx).unwrap_or(0);
                    this.refresh_rows(cx);
                }
            }),
        ];
        let mut page = LibraryPage {
            api,
            data: None,
            load_error: None,
            rows: Rc::new(Vec::new()),
            show: 0,
            sort: 0,
            mark: String::new(),
            mark_values: Vec::new(),
            only: None,
            view: View::Table,
            cols: 3,
            edit: None,
            choose: None,
            saves: None,
            patch: None,
            add: None,
            arrivals,
            show_arrivals: false,
            patch_source: None,
            picked: None,
            asking: None,
            search,
            memo,
            show_select,
            sort_select,
            mark_select: None,
            edit_mark: None,
            job: None,
            status: None,
            watching: false,
            scroll: UniformListScrollHandle::new(),
            covers: CoverCache::new(cx),
            _subs: subs,
        };
        page.load(window, cx);
        page
    }

    // ---------- 読む ----------

    fn read_library(api: &Api) -> Result<Data, String> {
        let mut d = Data::from_view(&api.library()?, Local::now().naive_local());
        // 表紙のファイルは、表紙の置き場の中の、名前の形が合うものだけ（web 版の /covers/ と同じ確かめ）
        let dir = &api.app().paths.covers;
        for it in &mut d.items {
            it.cover_file = it.cover_path().and_then(|p| ludifolio_app::web::resolve_cover_file(dir, p));
        }
        Ok(d)
    }

    /// ほかの画面から戻ったとき：読み直す（見ている場所は動かさない）。印・メモを書いている途中なら、そのままにする
    pub fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.arrivals.update(cx, |p, cx| p.refresh(window, cx));
        if self.data.is_some() && self.edit.is_none() {
            self.load(window, cx);
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_error = None;
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { Self::read_library(&api) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(d) => {
                        this.data = Some(d);
                        this.edit = None;
                        this.choose = None;
                        this.check_only();
                        this.build_mark_select(window, cx);
                        this.refresh_counts(window, cx);
                        this.update_rows(cx);
                        this.watch_play(window, cx);
                    }
                    Err(e) => this.load_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// この作品だけを出す（Playnite の「Ludifolio で開く」）
    pub fn open_work(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.only = Some(key);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        // まだ読んでいなければ、読み終わったときに出る。印・メモを書いている途中なら、読み直さない
        if self.data.is_some() {
            if self.edit.is_none() {
                self.load(window, cx);
            } else {
                self.check_only();
                self.update_rows(cx);
            }
        }
    }

    /// only の作品がライブラリになければ、知らせて全部を出す
    fn check_only(&mut self) {
        let Some(key) = &self.only else { return };
        if self.data.as_ref().is_some_and(|d| m::with_key(&d.items, key).is_empty()) {
            self.only = None;
            self.status = Some((
                "その作品は、ライブラリにありません。フォルダを動かしたあとなら、「集め直す」を押してください。".into(),
                false,
            ));
        }
    }

    /// 「この作品だけを出しています」の帯
    fn only_bar(&self, d: &Data, cx: &mut Context<Self>) -> Option<Div> {
        let rows = m::with_key(&d.items, self.only.as_ref()?);
        let title = &d.items[*rows.first()?].title;
        Some(
            ui::buttons().child(ui::help(format!("「{title}」だけを出しています。"))).child(
                Button::new("only-clear")
                    .label("すべての作品を出す")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_rows(cx))),
            ),
        )
    }

    fn build_mark_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let (values, names): (Vec<String>, Vec<String>) = m::mark_choices(d).into_iter().unzip();
        // 選んでいた Playnite のプレイ状況が、もうどの作品にも付いていなければ、すべてに戻す
        let selected = values.iter().position(|v| *v == self.mark).unwrap_or_else(|| {
            self.mark.clear();
            0
        });
        if self.mark_values == values && self.mark_select.is_some() {
            return;
        }
        self.mark_values = values;
        let state = cx.new(|cx| SelectState::new(names, Some(IndexPath::new(selected)), window, cx));
        self._subs
            .push(cx.subscribe_in(&state, window, |this, st, ev: &SelectEvent<Vec<String>>, _, cx| {
                if let SelectEvent::Confirm(Some(_)) = ev {
                    let row = chosen_row(st, cx).unwrap_or(0);
                    this.mark = this.mark_values.get(row).cloned().unwrap_or_default();
                    this.refresh_rows(cx);
                }
            }));
        self.mark_select = Some(state);
    }

    /// 絞り込みの選択肢の数（印やメモを変えたあと）
    fn refresh_counts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let n = m::counts(&d.items);
        let items: Vec<String> = m::SHOWS.iter().zip(&n).map(|((_, l), n)| format!("{l}（{n}）")).collect();
        let show = self.show;
        self.show_select.update(cx, |st, cx| {
            st.set_items(items, window, cx);
            st.set_selected_index(Some(IndexPath::new(show)), window, cx);
        });
    }

    /// 絞り込みや並べ方を変えたとき：並べ直して、先頭から見せる（1 つの作品だけを出していたら、やめる）
    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        self.only = None;
        self.update_rows(cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// 中身（印・メモ）が変わったとき：並べ直すが、見ている場所は動かさない
    fn update_rows(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let text = self.search.read(cx).value().to_string();
        let mut rows = match &self.only {
            Some(key) => m::with_key(&d.items, key),
            None => m::filter(&d.items, &text, m::SHOWS[self.show].0, &self.mark),
        };
        m::sort(&d.items, &mut rows, m::SORTS[self.sort].0);
        self.rows = Rc::new(rows);
        cx.notify();
    }

    fn item(&self, key: &str) -> Option<&Item> {
        self.data.as_ref()?.items.iter().find(|it| it.key == key)
    }

    /// フォルダで探す（番号の鍵は、同じ作品のフォルダが 2 つあると重なるので、起動には使わない）
    fn item_at(&self, path: &str) -> Option<&Item> {
        self.data.as_ref()?.items.iter().find(|it| it.path == path)
    }

    /// 遊んでいる作品がある間、「遊んでいる」の印だけを合わせる（並びと見ている場所は動かさない）
    fn watch_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.watching || !self.data.as_ref().is_some_and(|d| m::any_playing(&d.items)) {
            return;
        }
        self.watching = true;
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(PLAY_REFRESH).await;
                let a = api.clone();
                let Ok(playing) = cx.background_executor().spawn(async move { a.playing() }).await else {
                    continue;
                };
                let still = this.update(cx, |this, cx| {
                    this.set_playing(&playing, cx);
                    this.watching = this.data.as_ref().is_some_and(|d| m::any_playing(&d.items));
                    this.watching
                });
                if !matches!(still, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// 「遊んでいる」の印を今すぐ合わせる（ほかから起動したものも。並びと見ている場所は動かさない）
    fn check_playing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.data.is_none() {
            return;
        }
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            // 印だけのことなので、読めなければ何もしない（一覧を開くときに知らせる）
            let Ok(playing) = cx.background_executor().spawn(async move { api.playing() }).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.set_playing(&playing, cx);
                this.watch_play(window, cx);
            });
        })
        .detach();
    }

    fn set_playing(&mut self, playing: &[String], cx: &mut Context<Self>) {
        if let Some(d) = self.data.as_mut() {
            m::set_playing(&mut d.items, playing);
        }
        cx.notify();
    }

    // ---------- 裏の処理 ----------

    fn collect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        job::start_with(
            self,
            |api: &Api| api.start_collect(),
            "作品を集めています…",
            window,
            cx,
            |this, r, window, cx| match r {
                Ok(v) => {
                    this.status = Some(m::collected_text(v.count, &v.import_leftovers));
                    this.load(window, cx);
                }
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    fn get_covers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        job::start_with(
            self,
            |api: &Api| api.start_covers(),
            "お店から表紙を取っています…",
            window,
            cx,
            |this, r, window, cx| match r {
                Ok(v) => {
                    this.status = Some(m::covers_text(&v));
                    this.load(window, cx);
                }
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    // ---------- 起動・フォルダ ----------

    /// path のフォルダの作品を起動する
    fn launch(&mut self, path: String, exe: String, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        let folder = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.launch(&folder, &exe) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(Launch::Started { exe }) => {
                        let mut title = String::new();
                        if let Some(it) = this.data.as_mut().and_then(|d| d.items.iter_mut().find(|it| it.path == path)) {
                            it.playing = true;
                            title = it.title.clone();
                        }
                        this.choose = None;
                        this.status = Some((format!("「{title}」を起動しました（{exe}）。"), true));
                        this.watch_play(window, cx);
                    }
                    Ok(Launch::Choose(list)) => {
                        this.choose = Some((path, list));
                        this.edit = None;
                    }
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.open_folder(&path) }).await;
            if let Err(e) = r {
                let _ = this.update(cx, |this, cx| {
                    this.status = Some((e, false));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---------- 片付ける ----------

    /// 片付ける作品を選び始める・やめる
    fn toggle_pick(&mut self, cx: &mut Context<Self>) {
        self.picked = match self.picked {
            Some(_) => None,
            None => Some(BTreeSet::new()),
        };
        self.asking = None;
        cx.notify();
    }

    fn pick(&mut self, path: String, on: bool, cx: &mut Context<Self>) {
        if let Some(p) = self.picked.as_mut() {
            if on {
                p.insert(path);
            } else {
                p.remove(&path);
            }
        }
        // 選び直したら、前の確かめは使わない
        self.asking = None;
        cx.notify();
    }

    /// 今の絞り込みで出ている作品を、全部選ぶ（もう全部選んであれば、全部外す）
    fn pick_shown(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let shown: Vec<String> = self
            .rows
            .iter()
            .map(|&i| &d.items[i])
            .filter(|it| it.exists)
            .map(|it| it.path.clone())
            .collect();
        if let Some(p) = self.picked.as_mut() {
            if shown.iter().all(|x| p.contains(x)) {
                shown.iter().for_each(|x| {
                    p.remove(x);
                });
            } else {
                p.extend(shown);
            }
        }
        self.asking = None;
        cx.notify();
    }

    /// 片付ける前に、何が起きるかを出す
    fn ask_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<String> = self.picked.iter().flatten().cloned().collect();
        let api = self.api.clone();
        self.status = None;
        cx.spawn_in(window, async move |this, cx| {
            let ask = paths.clone();
            let r = cx.background_executor().spawn(async move { api.preview_remove_works(&ask) }).await;
            let _ = this.update(cx, |this, cx| {
                // 待っている間に選び直していたら、出さない
                if !this.picked.iter().flatten().eq(paths.iter()) {
                    return;
                }
                match r {
                    Ok(p) => this.asking = Some(p),
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 確かめた作品を片付ける
    fn remove(&mut self, hard: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.asking.take() else { return };
        self.status = None;
        job::start_with(
            self,
            move |api: &Api| api.start_remove_works(&p.paths, hard),
            "片付けています…",
            window,
            cx,
            |this, r, window, cx| match r {
                Ok(r) => {
                    this.status = Some(m::removed_text(&r));
                    this.picked = None;
                    this.load(window, cx);
                }
                Err(e) => this.status = Some((e, false)),
            },
        );
    }

    /// 下の帯：選んだ数と「片付ける…」、または確かめる欄
    fn remove_dock(&self, cx: &mut Context<Self>) -> Option<Div> {
        let picked = self.picked.as_ref()?;
        if let Some(p) = &self.asking {
            let (title, lines) = m::remove_ask(p);
            let soft = p.paths.len() - p.hard.len();
            return Some(
                ui::confirm_box(title, &lines).child(
                    ui::buttons()
                        .when(p.hard.is_empty(), |d| {
                            d.child(
                                Button::new("r-ok")
                                    .label("片付ける")
                                    .small()
                                    .primary()
                                    .on_click(cx.listener(|this, _, window, cx| this.remove(false, window, cx))),
                            )
                        })
                        .when(!p.hard.is_empty(), |d| {
                            d.when(soft > 0, |d| {
                                d.child(
                                    Button::new("r-soft")
                                        .label("ごみ箱へ送れるものだけ片付ける")
                                        .small()
                                        .primary()
                                        .on_click(cx.listener(|this, _, window, cx| this.remove(false, window, cx))),
                                )
                            })
                            .child(
                                Button::new("r-hard")
                                    .label("元に戻せないものも消す")
                                    .small()
                                    .on_click(cx.listener(|this, _, window, cx| this.remove(true, window, cx))),
                            )
                        })
                        .child(
                            Button::new("r-no")
                                .label("やめる")
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.asking = None;
                                    cx.notify();
                                })),
                        ),
                ),
            );
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(ui::border())
                .bg(ui::subtle())
                .child(div().flex_1().child(if picked.is_empty() {
                    "片付ける作品にチェックを入れてください。セーブは退避してから、ごみ箱へ送ります。".to_string()
                } else {
                    format!("選んだ {} 作品", picked.len())
                }))
                .child(
                    Button::new("r-shown")
                        .label("出ている作品を全部選ぶ・外す")
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.pick_shown(cx))),
                )
                .child(
                    Button::new("r-ask")
                        .label("片付ける…")
                        .small()
                        .primary()
                        .disabled(picked.is_empty() || self.job.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.ask_remove(window, cx))),
                ),
        )
    }

    /// 片付ける作品を選んでいるときの、行のチェック
    fn pick_box(&self, i: usize, it: &Item, cx: &mut Context<Self>) -> Option<Checkbox> {
        let picked = self.picked.as_ref()?;
        let path = it.path.clone();
        Some(
            Checkbox::new(("pick", i))
                .checked(picked.contains(&it.path))
                .disabled(!it.exists)
                .on_click(cx.listener(move |this, on: &bool, _, cx| this.pick(path.clone(), *on, cx))),
        )
    }

    // ---------- 取り込む ----------

    /// 「作品を取り込む」の欄を開く・閉じる
    fn toggle_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.add.take().is_none() {
            self.open_add(window, cx);
        }
        cx.notify();
    }

    /// 「作品を取り込む」の欄（なければ開く）
    fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<AddPanel> {
        if let Some((panel, _)) = &self.add {
            return panel.clone();
        }
        let api = self.api.clone();
        let panel = cx.new(|cx| AddPanel::new(api, window, cx));
        let sub = cx.subscribe_in(&panel, window, |this, _, _: &Added, window, cx| this.reopen(window, cx));
        self.add = Some((panel.clone(), sub));
        panel
    }

    // ---------- 届いたもの ----------

    fn toggle_arrivals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_arrivals = !self.show_arrivals;
        if self.show_arrivals {
            self.arrivals.update(cx, |p, cx| p.refresh(window, cx));
        }
        cx.notify();
    }

    /// 「届いたもの」で選んだ取り込み方の欄を、アーカイブを入れて開く（まだ取り込まない）
    fn take_arrival(&mut self, choice: ArrivalChoice, window: &mut Window, cx: &mut Context<Self>) {
        const BUSY: &str = "取り込みやパッチの途中です。終わってから、もう一度押してください。";
        self.status = None;
        self.patch_source = None;
        match choice {
            ArrivalChoice::Settings => cx.emit(Navigate("settings".into())),
            ArrivalChoice::Replace(r) => cx.emit(r),
            ArrivalChoice::New(source) => {
                let panel = self.open_add(window, cx);
                if panel.read(cx).busy() {
                    self.status = Some((BUSY.into(), false));
                    return cx.notify();
                }
                panel.update(cx, |p, cx| p.set_source(source, window, cx));
                self.show_arrivals = false;
            }
            ArrivalChoice::Patch { source, path } => {
                if self.patch.as_ref().is_some_and(|(_, p)| p.read(cx).busy()) {
                    self.status = Some((BUSY.into(), false));
                    return cx.notify();
                }
                self.show_arrivals = false;
                self.patch_source = Some(source);
                self.patch = None;
                // 作品がわからなければ、一覧で「パッチ」を押してもらう（toggle_patch が patch_source を使う）
                if let Some(path) = path {
                    self.toggle_patch(path, window, cx);
                }
            }
        }
        cx.notify();
    }

    /// 「届いたもの」のパッチを当てる作品を選んでもらう帯
    fn patch_pick_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let source = self.patch_source.as_deref()?;
        let name = source.rsplit(['\\', '/']).next().unwrap_or(source);
        Some(
            ui::notice(
                format!("「{name}」を当てる作品の「パッチ」を押してください（まだ当てません。先に中を調べます）。"),
                false,
            )
            .child(
                ui::buttons().mt_1().child(
                    Button::new("patch-pick-cancel")
                        .label("やめる")
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.patch_source = None;
                            cx.notify();
                        })),
                ),
            ),
        )
    }

    // ---------- セーブ ----------

    /// 作品（フォルダ path）のセーブの欄を開く・もう一度押すと閉じる
    fn toggle_saves(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((open, _)) = self.saves.take() {
            // セーブを戻したかもしれないので、数を読み直す
            self.reopen(window, cx);
            if open == path {
                cx.notify();
                return;
            }
        }
        let Some(it) = self.item_at(&path) else { return };
        let work = saves::Work {
            path: path.clone(),
            title: it.title.clone(),
        };
        let api = self.api.clone();
        self.saves = Some((path, cx.new(|cx| SavesPanel::new(api, Some(work), window, cx))));
        cx.notify();
    }

    /// 作品（フォルダ path）のパッチの欄を開く・もう一度押すと閉じる
    fn toggle_patch(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((open, _)) = self.patch.take() {
            // パッチで大きさが変わったかもしれないので、読み直す
            self.reopen(window, cx);
            if open == path {
                cx.notify();
                return;
            }
        }
        let Some(it) = self.item_at(&path) else {
            if self.patch_source.take().is_some() {
                self.status = Some((
                    "その作品が一覧にありません。「集め直す」を押してから、やり直してください。".into(),
                    false,
                ));
                cx.notify();
            }
            return;
        };
        let work = saves::Work {
            path: path.clone(),
            title: it.title.clone(),
        };
        let api = self.api.clone();
        let panel = cx.new(|cx| PatchPanel::new(api, work, window, cx));
        // 「届いたもの」から来たときは、そのアーカイブを調べ始める
        if let Some(source) = self.patch_source.take() {
            panel.update(cx, |p, cx| p.set_source(source, window, cx));
        }
        self.patch = Some((path, panel));
        cx.notify();
    }

    // ---------- 印とメモ ----------

    fn open_editor(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.choose = None;
        if self.edit.as_deref() == Some(key.as_str()) {
            self.edit = None;
            cx.notify();
            return;
        }
        let Some(d) = &self.data else { return };
        let Some(it) = d.items.iter().find(|it| it.key == key) else {
            return;
        };
        let mut names = vec!["印なし".to_string()];
        names.extend(d.marks.iter().map(|(_, l)| l.clone()));
        let selected = d.marks.iter().position(|(v, _)| *v == it.mark).map_or(0, |i| i + 1);
        let memo = it.memo.clone();
        self.edit_mark = Some(cx.new(|cx| SelectState::new(names, Some(IndexPath::new(selected)), window, cx)));
        self.memo.update(cx, |st, cx| st.set_value(memo, window, cx));
        self.edit = Some(key);
        cx.notify();
    }

    fn save_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(key), Some(d)) = (self.edit.clone(), &self.data) else {
            return;
        };
        let row = self.edit_mark.as_ref().and_then(|s| chosen_row(s, cx)).unwrap_or(0);
        let mark = if row == 0 {
            String::new()
        } else {
            d.marks.get(row - 1).map(|(v, _)| v.clone()).unwrap_or_default()
        };
        let memo = self.memo.read(cx).value().to_string();
        let api = self.api.clone();
        let (k, mk, me) = (key.clone(), mark.clone(), memo.clone());
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.save_note(&k, &mk, &me) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(_) => {
                        // 印とメモは番号で覚えるので、同じ番号のフォルダには全部に付く
                        for it in this.data.iter_mut().flat_map(|d| d.items.iter_mut()).filter(|it| it.key == key) {
                            it.mark = mark.clone();
                            it.memo = m::memo_text(&memo);
                        }
                        this.edit = None;
                        this.refresh_counts(window, cx);
                        this.update_rows(cx);
                    }
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- 部品 ----------

    fn cover(&self, it: &Item, w: Length, h: Length, font: f32) -> AnyElement {
        match &it.cover_file {
            Some(p) => img(p.clone())
                .image_cache(&self.covers)
                .w(w)
                .h(h)
                .flex_none()
                .rounded_md()
                .border_1()
                .border_color(ui::line())
                .bg(ui::surface2())
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => div()
                .w(w)
                .h(h)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(ui::line())
                .bg(ui::accent_soft())
                .text_color(ui::faint_color())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(font))
                .child(m::cover_initial(&it.title))
                .into_any_element(),
        }
    }

    fn badges(&self, it: &Item) -> Vec<Div> {
        let a = m::as_state(it);
        let marks = self.data.as_ref().map(|d| d.marks.as_slice()).unwrap_or_default();
        let mark = m::mark_label(marks, &it.mark);
        let mut out = Vec::new();
        if !it.exists {
            out.push(ui::tag(
                "見つかりません（集め直してください）",
                Some(ui::warn_soft()),
                ui::warn(),
                None,
                false,
            ));
        }
        if it.playing {
            out.push(ui::tag("遊んでいます", Some(ui::accent_strong()), rgb(0xffffff), None, true));
        }
        if it.is_archive {
            out.push(ui::tag("アーカイブ", Some(ui::line()), ui::muted(), None, false));
        }
        match a.key {
            "new" => out.push(ui::tag(a.label, Some(ui::accent_soft()), ui::accent_strong(), None, true)),
            "latest" => out.push(ui::tag(a.label, Some(ui::surface2()), ui::muted(), Some(ui::line()), false)),
            "error" => out.push(ui::tag(a.label, Some(ui::warn_soft()), ui::warn(), None, false)),
            "" => {}
            _ => out.push(ui::tag(a.label, Some(ui::line()), ui::muted(), None, false)),
        }
        if a.patch {
            out.push(ui::tag("翻訳あり", Some(ui::ok_soft()), ui::ok_color(), None, true));
        }
        if !mark.is_empty() {
            let (fg, edge) = match it.mark.as_str() {
                "playing" => (ui::accent_strong(), ui::accent()),
                "cleared" => (ui::ok_color(), ui::ok_color()),
                "dropped" => (ui::faint_color(), ui::line_strong()),
                _ => (ui::text(), ui::line_strong()),
            };
            out.push(ui::tag(mark.to_string(), None, fg, Some(edge), false));
        }
        if let Some(p) = it.playnite.as_ref().filter(|p| !p.status.is_empty()) {
            out.push(ui::tag(
                format!("Playnite：{}", p.status),
                None,
                ui::muted(),
                Some(ui::line_strong()),
                false,
            ));
        }
        out
    }

    /// 作品のページ（DLsite か、お店の番号ならそのお店）・AS・ほかの画面へのリンク
    fn links(&self, i: usize, it: &Item, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().flex_wrap().gap_1();
        if let Some((label, url)) = ludifolio_app::library::page_link(&it.code) {
            row = row.child(
                Button::new(("dlsite", i))
                    .label(label)
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
            );
        }
        if let Some(url) = it.as_info.as_ref().and_then(|a| m::safe_url(&a.url)) {
            row = row.child(
                Button::new(("as", i))
                    .label("AS")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
            );
        }
        if m::as_state(it).key == "new" {
            row = row.child(
                Button::new(("to-updates", i))
                    .label("更新の画面へ")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate("updates".into())))),
            );
        }
        if !it.is_archive && it.exists {
            let path = it.path.clone();
            let open = self.saves.as_ref().is_some_and(|(p, _)| *p == it.path);
            row = row.child(
                Button::new(("saves", i))
                    .label(if open { "セーブを閉じる" } else { "セーブ" })
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_saves(path.clone(), window, cx))),
            );
            let path = it.path.clone();
            let open = self.patch.as_ref().is_some_and(|(p, _)| *p == it.path);
            row = row.child(
                Button::new(("patch", i))
                    .label(if open { "パッチを閉じる" } else { "パッチ" })
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_patch(path.clone(), window, cx))),
            );
        }
        if !it.code.is_empty() {
            let route = format!("dedupe?code={}", crate::api::encode(&it.code));
            row = row.child(
                Button::new(("to-dedupe", i))
                    .label("重なりを見る")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone())))),
            );
        }
        row
    }

    fn actions(&self, i: usize, it: &Item, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().flex_wrap().gap_1();
        if !it.is_archive && it.exists {
            let path = it.path.clone();
            row = row.child(
                Button::new(("launch", i))
                    .label("起動")
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| this.launch(path.clone(), String::new(), window, cx))),
            );
        }
        if it.exists {
            let path = it.path.clone();
            row = row.child(
                Button::new(("folder", i))
                    .label("フォルダ")
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| this.open_folder(path.clone(), window, cx))),
            );
        }
        let key = it.key.clone();
        let editing = self.edit.as_deref() == Some(it.key.as_str());
        row.child(
            Button::new(("note", i))
                .label("印・メモ")
                .small()
                .when(editing, |b| b.primary())
                .on_click(cx.listener(move |this, _, window, cx| this.open_editor(key.clone(), window, cx))),
        )
    }

    fn small_faint(text: impl Into<SharedString>) -> Div {
        div().text_size(px(12.)).text_color(ui::faint_color()).truncate().child(text.into())
    }

    // ---------- 表 ----------

    fn table_head(picking: bool) -> Div {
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
            .when(picking, |d| d.child(div().w(px(16.)).flex_none()))
            .child(div().w(px(64.)).flex_none())
            .child(div().flex_1().child("作品"))
            .child(div().w(px(130.)).flex_none().child("AS・印"))
            .child(div().w(px(190.)).flex_none().child("大きさ・セーブ"))
            .child(div().w(px(180.)).flex_none())
    }

    fn table_row(&self, i: usize, now: NaiveDateTime, cx: &mut Context<Self>) -> AnyElement {
        let Some(it) = self.data.as_ref().and_then(|d| d.items.get(self.rows[i])) else {
            return div().into_any_element();
        };
        let facts = div()
            .w(px(190.))
            .flex_none()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .child(div().child(if it.size >= 0 { m::size_text(it.size) } else { "—".into() }))
            .child(match &it.saves {
                Some(s) => div().child(format!("セーブ {}", m::save_text(s, now))),
                None => Self::small_faint("セーブなし"),
            })
            .children(it.playnite.as_ref().map(|p| Self::small_faint(m::played_text(p, now))));
        div()
            .id(("row", i))
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .border_b_1()
            .border_color(ui::line())
            .when(!it.exists, |d| d.opacity(0.6))
            .children(self.pick_box(i, it, cx))
            .child(self.cover(it, px(64.).into(), px(48.).into(), 18.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(it.title.clone()))
                    .child(Self::small_faint(m::sub_line(it)))
                    .when(!it.memo.is_empty(), |d| {
                        d.child(div().text_size(px(12.)).truncate().child(it.memo.clone()))
                    })
                    .child(self.links(i, it, cx)),
            )
            .child(div().w(px(130.)).flex_none().flex().flex_wrap().gap_1().children(self.badges(it)))
            .child(facts)
            .child(div().w(px(180.)).flex_none().child(self.actions(i, it, cx)))
            .into_any_element()
    }

    // ---------- カード ----------

    fn card(&self, i: usize, now: NaiveDateTime, cx: &mut Context<Self>) -> AnyElement {
        let Some(it) = self.data.as_ref().and_then(|d| d.items.get(self.rows[i])) else {
            return div().flex_1().into_any_element();
        };
        let size = if it.size >= 0 {
            m::size_text(it.size)
        } else {
            "大きさ —".into()
        };
        let saves = it
            .saves
            .as_ref()
            .map(|s| format!(" ・ セーブ {}", m::save_text(s, now)))
            .unwrap_or_default();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(ui::line())
            .overflow_hidden()
            .when(!it.exists, |d| d.opacity(0.6))
            .child(self.cover(it, relative(1.).into(), px(170.).into(), 40.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .children(self.pick_box(i, it, cx))
                            .child(div().font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(it.title.clone())),
                    )
                    .child(Self::small_faint(m::sub_line(it)))
                    .child(div().flex().flex_wrap().gap_1().children(self.badges(it)))
                    .child(Self::small_faint(format!("{size}{saves}")))
                    .children(it.playnite.as_ref().map(|p| Self::small_faint(m::played_text(p, now))))
                    .when(!it.memo.is_empty(), |d| {
                        d.child(div().text_size(px(12.)).truncate().child(it.memo.clone()))
                    })
                    .child(self.actions(i, it, cx))
                    .child(self.links(i, it, cx)),
            )
            .into_any_element()
    }

    fn card_row(&self, r: usize, now: NaiveDateTime, cx: &mut Context<Self>) -> AnyElement {
        let cols = self.cols.max(1);
        let start = r * cols;
        let end = (start + cols).min(self.rows.len());
        div()
            .id(("card-row", r))
            .h(px(CARD_H))
            .w_full()
            .flex()
            .gap_3()
            .pb_3()
            .children((start..end).map(|i| self.card(i, now, cx)))
            // 最後の段の空き（カードの幅をほかの段とそろえる）
            .children((end..start + cols).map(|_| div().flex_1()))
            .into_any_element()
    }

    // ---------- 一覧の上の欄 ----------

    fn editor(&self, cx: &mut Context<Self>) -> Option<Div> {
        let it = self.item(self.edit.as_deref()?)?;
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(ui::border())
                .bg(ui::subtle())
                .child(format!("「{}」の印とメモ", it.title))
                .when_some(self.edit_mark.as_ref(), |d, st| d.child(div().w(px(160.)).child(Select::new(st))))
                .child(div().flex_1().min_w(px(240.)).child(Input::new(&self.memo)))
                .child(
                    Button::new("note-save")
                        .label("保存")
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| this.save_note(window, cx))),
                )
                .child(
                    Button::new("note-close")
                        .label("やめる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.edit = None;
                            cx.notify();
                        })),
                ),
        )
    }

    fn chooser(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (path, list) = self.choose.as_ref()?;
        let it = self.item_at(path)?;
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(ui::border())
                .bg(ui::subtle())
                .child(format!(
                    "「{}」で起動する exe を選んでください（次からはこれを起動します）",
                    it.title
                ))
                .children(list.iter().enumerate().map(|(i, exe)| {
                    let (path, exe2) = (path.clone(), exe.clone());
                    Button::new(("choose", i))
                        .label(exe.clone())
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| this.launch(path.clone(), exe2.clone(), window, cx)))
                }))
                .child(
                    Button::new("choose-close")
                        .label("やめる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose = None;
                            cx.notify();
                        })),
                ),
        )
    }

    fn head(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let meta = d
            .scanned_at
            .map(|t| {
                format!(
                    "{} 作品 ・ {} に集めました",
                    d.items.len(),
                    m::when_text(Some(t), Local::now().naive_local())
                )
            })
            .unwrap_or_default();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::page_head("ライブラリ", meta))
            .child(div().flex_1())
            .child({
                let n = self.arrivals.read(cx).count();
                Button::new("arrivals")
                    .label(match (self.show_arrivals, n) {
                        (true, _) => "届いたものを閉じる".to_string(),
                        (false, 0) => "届いたもの".to_string(),
                        (false, n) => format!("届いたもの（{n}）"),
                    })
                    .when(!self.show_arrivals && n > 0, |b| b.primary())
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_arrivals(window, cx)))
            })
            .child(
                Button::new("add-work")
                    .label(if self.add.is_some() {
                        "取り込みを閉じる"
                    } else {
                        "作品を取り込む…"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_add(window, cx))),
            )
            .when(d.scanned_at.is_some(), |h| {
                h.child(
                    Button::new("get-covers")
                        .label("表紙を取る")
                        .on_click(cx.listener(|this, _, window, cx| this.get_covers(window, cx))),
                )
                .child(
                    Button::new("clean-up")
                        .label(if self.picked.is_some() {
                            "片付けをやめる"
                        } else {
                            "片付ける…"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_pick(cx))),
                )
                .child(
                    Button::new("collect-again")
                        .label("集め直す")
                        .on_click(cx.listener(|this, _, window, cx| this.collect(window, cx))),
                )
            })
    }

    fn notes(d: &Data) -> Vec<Div> {
        let mut out = Vec::new();
        if !d.missing_dirs.is_empty() {
            out.push(ui::faint(format!(
                "集めたときに見つからなかったゲームフォルダ：{}",
                d.missing_dirs.join("、")
            )));
        }
        if !d.unreadable_dirs.is_empty() {
            let bad = &d.unreadable_dirs;
            let mut shown = bad.iter().take(10).cloned().collect::<Vec<_>>().join("、");
            if bad.len() > 10 {
                shown.push_str(&format!("、ほか {} か所", bad.len() - 10));
            }
            out.push(ui::faint(format!(
                "集めたときに開けなかったフォルダ（この中の作品は出ていません）：{shown}"
            )));
        }
        if !d.as_received {
            out.push(ui::faint(
                "AS の結果はまだありません（「更新」の画面で「AS で更新を調べる」を押すと、新しい版・翻訳の有無が出ます）。",
            ));
        }
        out
    }

    fn tools(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let view_button = |id: &'static str, label: &'static str, v: View, cx: &mut Context<Self>| {
            Button::new(id)
                .label(label)
                .small()
                .when(self.view == v, |b| b.primary())
                .when(self.view != v, |b| b.ghost())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.view = v;
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }))
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().w(px(220.)).child(Input::new(&self.search)))
            .child(div().w(px(200.)).child(Select::new(&self.show_select)))
            .when_some(self.mark_select.as_ref(), |t, st| t.child(div().w(px(200.)).child(Select::new(st))))
            .child(div().w(px(220.)).child(Select::new(&self.sort_select)))
            .child(view_button("view-table", "表", View::Table, cx))
            .child(view_button("view-cards", "カード", View::Cards, cx))
            .child(ui::faint(m::count_text(self.rows.len(), d.items.len())))
    }

    fn list(&self, d: &Data, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            // 集めた作品が 0 件なのと、絞り込みで 0 件なのとで、することが違う
            let text = if d.items.is_empty() {
                "ゲームフォルダに作品が見つかりませんでした。設定のゲームフォルダが合っているか確かめて、「集め直す」を押してください。"
            } else {
                "当てはまる作品はありません。言葉や絞り込みを変えてください。"
            };
            return div().p_4().child(ui::help(text)).into_any_element();
        }
        match self.view {
            View::Table => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(Self::table_head(self.picked.is_some()))
                .child(
                    uniform_list(
                        "library-rows",
                        self.rows.len(),
                        cx.processor(|this, range: Range<usize>, _, cx| {
                            let now = Local::now().naive_local();
                            range.map(|i| this.table_row(i, now, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .flex_1(),
                )
                .into_any_element(),
            View::Cards => {
                let n = self.rows.len().div_ceil(self.cols.max(1));
                div()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "library-cards",
                            n,
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                let now = Local::now().naive_local();
                                range.map(|r| this.card_row(r, now, cx)).collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Render for LibraryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // カードの 1 段の数は、窓の幅から決める
        let width = f32::from(window.viewport_size().width) - SIDE;
        self.cols = ((width + 12.) / (CARD_W + 12.)).floor().max(1.) as usize;

        let root = div().size_full().flex().flex_col().gap_3();
        let Some(d) = self.data.as_ref() else {
            return root
                .child(ui::page_head("ライブラリ", ""))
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
        let root = root
            .child(self.head(d, cx))
            .when(self.show_arrivals, |r| {
                r.child(
                    div()
                        .id("arrivals-panel")
                        .flex_none()
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .child(self.arrivals.clone()),
                )
            })
            .children(self.patch_pick_bar(cx))
            .children(self.add.as_ref().map(|(panel, _)| {
                div()
                    .id("add-panel")
                    .flex_none()
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .child(panel.clone())
            }))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)));
        if d.scanned_at.is_none() {
            return root
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(ui::line())
                        .child(ui::help(
                            "まだ作品を集めていません。「作品を集める」で、設定のゲームフォルダから持っている作品を集めます（番号のない作品やアーカイブも入ります）。",
                        ))
                        .child(div().child(Button::new("collect").label("作品を集める").primary().on_click(
                            cx.listener(|this, _, window, cx| this.collect(window, cx)),
                        ))),
                )
                .into_any_element();
        }
        root.children(Self::notes(d))
            .child(self.tools(d, cx))
            .children(self.only_bar(d, cx))
            .children(self.editor(cx))
            .children(self.chooser(cx))
            .children(self.patch.as_ref().map(|(path, panel)| {
                let path = path.clone();
                div()
                    .id("patch-panel")
                    .flex_none()
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .child(panel.clone())
                    .child(
                        ui::buttons().mt_1().child(
                            Button::new("patch-close")
                                .label("閉じる")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |this, _, window, cx| this.toggle_patch(path.clone(), window, cx))),
                        ),
                    )
            }))
            .children(self.saves.as_ref().map(|(path, panel)| {
                let path = path.clone();
                div()
                    .id("saves-panel")
                    .flex_none()
                    .max_h(px(380.))
                    .overflow_y_scroll()
                    .child(panel.clone())
                    .child(
                        ui::buttons().mt_1().child(
                            Button::new("saves-close")
                                .label("閉じる")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |this, _, window, cx| this.toggle_saves(path.clone(), window, cx))),
                        ),
                    )
            }))
            .child(self.list(d, cx))
            .children(self.remove_dock(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{ArrivalChoice, LibraryPage, m};
    use crate::api::Api;
    use crate::testkit::{act, api_with, open, read, temp_dir, wait_until};
    use gpui_kit::base::Root;
    use gpui_kit::component::IndexPath;
    use gpui_kit::component::select::SelectEvent;
    use gpui_kit::{Entity, TestAppContext, WindowHandle};
    use ludifolio_app::settings::SettingsPatch;
    use std::path::Path;

    const HOUSE: &str = "[RJ01000060] 架空の館 v1.0";
    const GARDEN: &str = "番号のない庭";

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// 架空の作品 2 つ（exe が 1 つの館と、2 つの庭）のゲームフォルダを設定に入れ、
    /// 起動を作り物にした App でライブラリを開く
    fn page_with_games(cx: &mut TestAppContext, name: &str) -> (Api, WindowHandle<Root>, Entity<LibraryPage>) {
        let t = temp_dir(name);
        let games = t.join("ゲーム");
        write(&games.join(HOUSE).join("Game.exe"), "x");
        write(&games.join(GARDEN).join("Game.exe"), "x");
        write(&games.join(GARDEN).join("Config.exe"), "x");
        let data = t.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let api = api_with(&data, |a| {
            a.fake_launch = true;
            a.no_recycle = true;
        });
        api.update_settings(&SettingsPatch {
            game_dirs: Some(vec![games.to_string_lossy().into_owned()]),
            ..Default::default()
        })
        .unwrap();
        let (w, page) = open(cx, |window, cx| LibraryPage::new(api.clone(), window, cx));
        (api, w, page)
    }

    /// 「作品を集める」を押して、終わるまで待つ
    fn collect(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<LibraryPage>) {
        act(cx, w, page, |p, window, cx| p.collect(window, cx));
        wait_until(cx, page, |p| p.job.is_none());
    }

    fn path_of(cx: &mut TestAppContext, page: &Entity<LibraryPage>, name: &str) -> String {
        read(cx, page, |p| {
            let items = &p.data.as_ref().unwrap().items;
            items.iter().find(|it| it.name == name).expect("作品がある").path.clone()
        })
    }

    fn key_of(cx: &mut TestAppContext, page: &Entity<LibraryPage>, name: &str) -> String {
        read(cx, page, |p| {
            p.data
                .as_ref()
                .unwrap()
                .items
                .iter()
                .find(|it| it.name == name)
                .expect("作品がある")
                .key
                .clone()
        })
    }

    /// いま一覧に出ている作品のフォルダ名（並んだ順）
    fn shown(cx: &mut TestAppContext, page: &Entity<LibraryPage>) -> Vec<String> {
        read(cx, page, |p| {
            let items = &p.data.as_ref().unwrap().items;
            p.rows.iter().map(|&i| items[i].name.clone()).collect()
        })
    }

    #[gpui_kit::test]
    fn collect_lists_works_and_narrows_them(cx: &mut TestAppContext) {
        let (_api, w, page) = page_with_games(cx, "gui-library-collect");
        // 集める前は空
        assert!(read(cx, &page, |p| p.data.as_ref().unwrap().scanned_at.is_none()));
        assert!(shown(cx, &page).is_empty());

        collect(cx, w, &page);
        assert_eq!(
            read(cx, &page, |p| p.status.clone()),
            Some(("2 作品を集めました。".to_string(), true))
        );
        let mut all = shown(cx, &page);
        all.sort();
        let mut want = vec![HOUSE.to_string(), GARDEN.to_string()];
        want.sort();
        assert_eq!(all, want);

        // 言葉で探す（RJ 番号の小文字でも当たる）
        act(cx, w, &page, |p, window, cx| {
            p.search.update(cx, |st, cx| st.set_value("rj01000060", window, cx));
            p.refresh_rows(cx);
        });
        assert_eq!(shown(cx, &page), vec![HOUSE.to_string()]);
        act(cx, w, &page, |p, window, cx| {
            p.search.update(cx, |st, cx| st.set_value("", window, cx));
            p.refresh_rows(cx);
        });

        // 種類で絞る（番号なし）
        let nocode = m::SHOWS.iter().position(|(k, _)| *k == "nocode").unwrap();
        let select = read(cx, &page, |p| p.show_select.clone());
        act(cx, w, &page, |_, window, cx| {
            select.update(cx, |st, cx| {
                st.set_selected_index(Some(IndexPath::new(nocode)), window, cx);
                cx.emit(SelectEvent::Confirm(Some(String::new())));
            });
        });
        assert_eq!(read(cx, &page, |p| p.show), nocode);
        assert_eq!(shown(cx, &page), vec![GARDEN.to_string()]);
    }

    #[gpui_kit::test]
    fn one_work_is_shown_until_narrowed(cx: &mut TestAppContext) {
        let (_api, w, page) = page_with_games(cx, "gui-library-only");
        collect(cx, w, &page);
        // 絞り込みで隠れていても、その作品だけを出す（番号の大文字小文字は区別しない）
        act(cx, w, &page, |p, window, cx| {
            p.search.update(cx, |st, cx| st.set_value("庭", window, cx));
            p.refresh_rows(cx);
        });
        assert_eq!(shown(cx, &page), vec![GARDEN.to_string()]);
        act(cx, w, &page, |p, window, cx| p.open_work("rj01000060".into(), window, cx));
        assert_eq!(shown(cx, &page), vec![HOUSE.to_string()]);
        // 絞り込みを使うと、ふだんの出し方に戻る
        act(cx, w, &page, |p, _, cx| p.refresh_rows(cx));
        assert_eq!(shown(cx, &page), vec![GARDEN.to_string()]);
        // 番号のない作品は、フォルダの鍵で
        let garden = key_of(cx, &page, GARDEN);
        assert!(garden.starts_with("path:"));
        act(cx, w, &page, |p, window, cx| p.open_work(garden, window, cx));
        assert_eq!(shown(cx, &page), vec![GARDEN.to_string()]);
        // ライブラリにない作品は、知らせて、全部の出し方に戻す
        act(cx, w, &page, |p, window, cx| p.open_work("RJ01999999".into(), window, cx));
        assert!(read(cx, &page, |p| p.only.is_none() && p.status.as_ref().is_some_and(|s| !s.1)));
        assert_eq!(shown(cx, &page), vec![GARDEN.to_string()]);
    }

    #[gpui_kit::test]
    fn collect_without_game_dirs_shows_the_error(cx: &mut TestAppContext) {
        let t = temp_dir("gui-library-nodirs");
        let api = api_with(&t, |_| {});
        let (w, page) = open(cx, |window, cx| LibraryPage::new(api.clone(), window, cx));
        collect(cx, w, &page);
        let (_, ok) = read(cx, &page, |p| p.status.clone()).expect("知らせがある");
        assert!(!ok);
        assert!(read(cx, &page, |p| p.data.as_ref().unwrap().items.is_empty()));
    }

    #[gpui_kit::test]
    fn note_editor_saves_mark_and_memo(cx: &mut TestAppContext) {
        let (api, w, page) = page_with_games(cx, "gui-library-note");
        collect(cx, w, &page);
        let key = key_of(cx, &page, HOUSE);

        // 押すと開き、もう一度押すと閉じる
        act(cx, w, &page, |p, window, cx| p.open_editor(key.clone(), window, cx));
        assert_eq!(read(cx, &page, |p| p.edit.clone()), Some(key.clone()));
        act(cx, w, &page, |p, window, cx| p.open_editor(key.clone(), window, cx));
        assert!(read(cx, &page, |p| p.edit.is_none()));

        // 印（選ぶ欄の 0 は「印なし」）とメモを付けて保存する
        act(cx, w, &page, |p, window, cx| p.open_editor(key.clone(), window, cx));
        let row = read(cx, &page, |p| {
            p.data.as_ref().unwrap().marks.iter().position(|(v, _)| v == "playing").unwrap() + 1
        });
        act(cx, w, &page, |p, window, cx| {
            let mark = p.edit_mark.clone().expect("印の欄");
            mark.update(cx, |st, cx| st.set_selected_index(Some(IndexPath::new(row)), window, cx));
            p.memo.update(cx, |st, cx| st.set_value("2 章の途中", window, cx));
            p.save_note(window, cx);
        });
        assert!(read(cx, &page, |p| p.edit.is_none()));
        let (mark, memo) = read(cx, &page, |p| {
            let it = p.item(&key).unwrap();
            (it.mark.clone(), it.memo.clone())
        });
        assert_eq!((mark.as_str(), memo.as_str()), ("playing", "2 章の途中"));
        let saved = api.library().unwrap().items.into_iter().find(|i| i.key == key).unwrap();
        assert_eq!((saved.mark.as_str(), saved.memo.as_str()), ("playing", "2 章の途中"));

        // 印で絞る（「印なし」は 1 番目）
        let select = read(cx, &page, |p| p.mark_select.clone().expect("印の絞り込み"));
        act(cx, w, &page, |_, window, cx| {
            select.update(cx, |st, cx| {
                st.set_selected_index(Some(IndexPath::new(1)), window, cx);
                cx.emit(SelectEvent::Confirm(Some(String::new())));
            });
        });
        assert_eq!(read(cx, &page, |p| p.mark.clone()), "none");
        assert_eq!(shown(cx, &page), vec![GARDEN.to_string()]);
    }

    /// Playnite で付けたプレイ状況で絞り込んで、片付ける作品を選べる
    #[gpui_kit::test]
    fn works_are_picked_by_playnite_status(cx: &mut TestAppContext) {
        let (api, w, page) = page_with_games(cx, "gui-library-playnite");
        collect(cx, w, &page);
        let choose = |cx: &mut TestAppContext, row: usize| {
            act(cx, w, &page, move |p, window, cx| {
                let select = p.mark_select.clone().unwrap();
                select.update(cx, |st, cx| {
                    st.set_selected_index(Some(IndexPath::new(row)), window, cx);
                    cx.emit(SelectEvent::Confirm(Some(String::new())));
                });
            })
        };
        // プラグインがまだ書いていなければ、Ludifolio の印だけ
        let marks = read(cx, &page, |p| p.mark_values.len());
        let key = key_of(cx, &page, HOUSE);
        let played = api.app().paths.playnite_played.clone();
        let game = format!(r#"{{"id":"{key}","status":"Beaten","last":"2020-01-02T03:04:05","seconds":60}}"#);
        write(&played, &format!(r#"{{"format":1,"games":[{game}]}}"#));
        act(cx, w, &page, |p, window, cx| p.reopen(window, cx));
        wait_until(cx, &page, |p| p.mark_values.len() == marks + 1);

        choose(cx, marks);
        assert_eq!(read(cx, &page, |p| p.mark.clone()), "playnite:Beaten");
        assert_eq!(shown(cx, &page), vec![HOUSE.to_string()]);
        act(cx, w, &page, |p, _, cx| p.toggle_pick(cx));
        act(cx, w, &page, |p, _, cx| p.pick_shown(cx));
        assert_eq!(read(cx, &page, |p| p.picked.as_ref().unwrap().len()), 1);

        // どの作品にも付いていなくなったら、すべての印に戻す
        std::fs::remove_file(&played).unwrap();
        act(cx, w, &page, |p, window, cx| p.reopen(window, cx));
        wait_until(cx, &page, |p| p.mark_values.len() == marks);
        assert_eq!(shown(cx, &page).len(), 2);
    }

    #[gpui_kit::test]
    fn finished_works_are_removed_after_asking(cx: &mut TestAppContext) {
        let (api, w, page) = page_with_games(cx, "gui-library-clean-up");
        collect(cx, w, &page);
        let (house, garden) = (path_of(cx, &page, HOUSE), path_of(cx, &page, GARDEN));
        write(&Path::new(&house).join("save").join("1.sav"), "s");

        // 選んで「片付ける…」を押すと、確かめる欄が出る。選び直すと消える
        act(cx, w, &page, |p, _, cx| p.toggle_pick(cx));
        act(cx, w, &page, |p, _, cx| p.pick_shown(cx));
        assert_eq!(read(cx, &page, |p| p.picked.as_ref().unwrap().len()), 2);
        act(cx, w, &page, |p, window, cx| p.ask_remove(window, cx));
        assert_eq!(read(cx, &page, |p| p.asking.as_ref().map(|a| a.paths.len())), Some(2));
        act(cx, w, &page, |p, _, cx| p.pick(garden.clone(), false, cx));
        assert!(read(cx, &page, |p| p.asking.is_none()));

        // 確かめてから消す。セーブは退避され、一覧から外れる
        act(cx, w, &page, |p, window, cx| p.ask_remove(window, cx));
        act(cx, w, &page, |p, window, cx| p.remove(false, window, cx));
        wait_until(cx, &page, |p| {
            p.job.is_none() && p.data.as_ref().is_some_and(|d| d.items.len() == 1)
        });
        let (text, _) = read(cx, &page, |p| p.status.clone()).unwrap();
        assert!(text.starts_with("1 作品を片付けました"), "{text}");
        assert!(read(cx, &page, |p| p.picked.is_none()));
        assert!(!Path::new(&house).exists() && Path::new(&garden).exists());
        assert_eq!(api.save_backups().unwrap().len(), 1);
    }

    #[gpui_kit::test]
    fn saves_are_backed_up_from_the_library(cx: &mut TestAppContext) {
        let (api, w, page) = page_with_games(cx, "gui-library-saves");
        collect(cx, w, &page);
        let house = path_of(cx, &page, HOUSE);
        write(&Path::new(&house).join("save").join("1.sav"), "s");
        act(cx, w, &page, |p, window, cx| p.toggle_saves(house.clone(), window, cx));
        let panel = read(cx, &page, |p| p.saves.as_ref().unwrap().1.clone());
        assert_eq!(panel.read_with(cx, |p, _| p.count()), Some(0));

        // 退避すると、この作品の一覧に出る
        act(cx, w, &panel, |p, window, cx| p.backup(window, cx));
        wait_until(cx, &panel, |p| p.count() == Some(1));
        assert_eq!(api.save_backups().unwrap()[0].target, house);
        // ほかの作品の欄には出ない。もう一度押すと閉じる
        let garden = path_of(cx, &page, GARDEN);
        act(cx, w, &page, |p, window, cx| p.toggle_saves(garden.clone(), window, cx));
        let panel = read(cx, &page, |p| p.saves.as_ref().unwrap().1.clone());
        assert_eq!(panel.read_with(cx, |p, _| p.count()), Some(0));
        act(cx, w, &page, |p, window, cx| p.toggle_saves(garden.clone(), window, cx));
        assert!(read(cx, &page, |p| p.saves.is_none()));
    }

    /// 「届いたもの」で選んだ取り込み方の欄が、アーカイブを入れて開く（まだ何も変えない）
    #[gpui_kit::test]
    fn arrivals_open_the_matching_panel(cx: &mut TestAppContext) {
        let (api, w, page) = page_with_games(cx, "gui-library-arrivals");
        collect(cx, w, &page);
        let house = path_of(cx, &page, HOUSE);
        let games = std::path::PathBuf::from(&api.settings().unwrap().game_dirs[0]);
        // パッチは展開しなくてよいよう、フォルダで渡す（欄に入れるだけなら、アーカイブと同じ）
        let patch = games.parent().unwrap().join("dl").join("館の翻訳パッチ");
        write(&patch.join("Game.exe"), "en");
        let source = patch.to_string_lossy().into_owned();
        act(cx, w, &page, |p, window, cx| p.toggle_arrivals(window, cx));
        assert!(read(cx, &page, |p| p.show_arrivals));

        // パッチ：作品がわかれば、その作品の欄を開いて調べる
        let choice = ArrivalChoice::Patch {
            source: source.clone(),
            path: Some(house.clone()),
        };
        act(cx, w, &page, |p, window, cx| p.take_arrival(choice, window, cx));
        let (open, panel) = read(cx, &page, |p| p.patch.clone()).expect("パッチの欄");
        assert_eq!(open, house);
        wait_until(cx, &panel, |p| !p.busy());
        assert!(read(cx, &page, |p| !p.show_arrivals && p.patch_source.is_none()));
        assert_eq!(std::fs::read_to_string(Path::new(&house).join("Game.exe")).unwrap(), "x");

        // わからなければ、一覧で「パッチ」を押した作品に使う
        let choice = ArrivalChoice::Patch { source, path: None };
        act(cx, w, &page, |p, window, cx| p.take_arrival(choice, window, cx));
        assert!(read(cx, &page, |p| p.patch.is_none() && p.patch_source.is_some()));
        let garden = path_of(cx, &page, GARDEN);
        act(cx, w, &page, |p, window, cx| p.toggle_patch(garden.clone(), window, cx));
        let (open, panel) = read(cx, &page, |p| p.patch.clone()).expect("パッチの欄");
        assert_eq!(open, garden);
        wait_until(cx, &panel, |p| !p.busy());
        assert!(read(cx, &page, |p| p.patch_source.is_none()));

        // 新しく取り込む：「作品を取り込む」の欄を開き、名前から読んで入れておく
        let new = games.parent().unwrap().join("dl").join("RJ01000099 架空の塔 v1.0");
        write(&new.join("Game.exe"), "x");
        let choice = ArrivalChoice::New(new.to_string_lossy().into_owned());
        act(cx, w, &page, |p, window, cx| p.take_arrival(choice, window, cx));
        let panel = read(cx, &page, |p| p.add.as_ref().map(|(a, _)| a.clone())).expect("取り込む欄");
        wait_until(cx, &panel, |p| p.new_name().is_some());
        assert_eq!(read(cx, &panel, |p| p.new_name()).as_deref(), Some("RJ01000099 架空の塔 v1.0"));
        assert!(new.exists() && !games.join("RJ01000099 架空の塔 v1.0").exists());
    }

    #[gpui_kit::test]
    fn launch_starts_the_only_exe_or_asks_which(cx: &mut TestAppContext) {
        let (_api, w, page) = page_with_games(cx, "gui-library-launch");
        collect(cx, w, &page);

        // exe が 1 つなら起動し、遊んでいる印になる
        let house = path_of(cx, &page, HOUSE);
        act(cx, w, &page, |p, window, cx| p.launch(house.clone(), String::new(), window, cx));
        let (text, ok) = read(cx, &page, |p| p.status.clone()).expect("知らせがある");
        assert!(ok && text.contains("起動しました"), "{text}");
        assert!(read(cx, &page, |p| p.item_at(&house).unwrap().playing));

        // 2 つあれば選ばせ、選んだら起動する
        let garden = path_of(cx, &page, GARDEN);
        act(cx, w, &page, |p, window, cx| p.launch(garden.clone(), String::new(), window, cx));
        let choose = read(cx, &page, |p| p.choose.clone());
        assert_eq!(
            choose,
            Some((garden.clone(), vec!["Config.exe".to_string(), "Game.exe".to_string()]))
        );
        act(cx, w, &page, |p, window, cx| {
            p.launch(garden.clone(), "Game.exe".into(), window, cx)
        });
        assert!(read(cx, &page, |p| p.choose.is_none()));
        assert!(read(cx, &page, |p| p.item_at(&garden).unwrap().playing));
    }

    #[gpui_kit::test]
    fn games_started_elsewhere_get_the_playing_mark(cx: &mut TestAppContext) {
        let (_api, w, page) = page_with_games(cx, "gui-library-outside");
        collect(cx, w, &page);
        let house = path_of(cx, &page, HOUSE);
        let playing = |cx: &mut TestAppContext| read(cx, &page, |p| p.item_at(&house).unwrap().playing);
        act(cx, w, &page, |p, window, cx| p.check_playing(window, cx));
        assert!(!playing(cx));
        // ほかから起動して窓に戻ると、読み直さずに印が付く
        let _game = ludifolio_core::testutil::RunningGame::start(&Path::new(&house).join("Game.exe"));
        act(cx, w, &page, |p, window, cx| p.check_playing(window, cx));
        assert!(playing(cx));
        assert!(read(cx, &page, |p| p.watching));
    }

    #[gpui_kit::test]
    fn launch_starts_the_pressed_folder_when_the_number_is_the_same(cx: &mut TestAppContext) {
        const HOUSE2: &str = "[RJ01000060] 架空の館 v1.1";
        let (api, w, page) = page_with_games(cx, "gui-library-same-number");
        let games = std::path::PathBuf::from(&api.settings().unwrap().game_dirs[0]);
        write(&games.join(HOUSE2).join("Game2.exe"), "x");
        collect(cx, w, &page);
        for (name, exe) in [(HOUSE, "Game.exe"), (HOUSE2, "Game2.exe")] {
            let path = path_of(cx, &page, name);
            act(cx, w, &page, |p, window, cx| p.launch(path.clone(), String::new(), window, cx));
            let (text, ok) = read(cx, &page, |p| p.status.clone()).expect("知らせがある");
            assert!(ok && text.contains(&format!("（{exe}）")), "{text}");
        }
        // 遊び終わったら、読み直さずに印だけが外れる
        let rows = shown(cx, &page);
        act(cx, w, &page, |p, _, cx| p.set_playing(&[], cx));
        assert!(!read(cx, &page, |p| m::any_playing(&p.data.as_ref().unwrap().items)));
        assert_eq!(shown(cx, &page), rows);
    }
}
