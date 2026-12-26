// 「ライブラリ」の画面：持っている作品の一覧（探す・絞り込む・並べ替える・表とカード）と、
// 起動・表紙・印とメモ。
// web 版との違い：
// - 一覧は見えている所だけを描く（uniform_list）。300 件ずつの「もっと見る」はない
// - 行に出すボタンは「起動」とフォルダだけ。行を押すと、一覧の下に、その作品の欄（リンク・セーブ・パッチ・印とメモ・
//   起動する exe）を出す。上に出すと、押した行がずれるため
// - 表とカードのどちらで並べるかは、開いている間だけ覚える
// - ほかの画面へのリンク（更新・重なり）は、GPUI のその画面を開く

use crate::add_work::{AddPanel, Added};
use crate::api::Api;
use crate::arrivals::{ArrivalsPanel, Choice as ArrivalChoice, Replace};
use crate::covers::CoverCache;
use crate::job::{self, Job, JobPage};
use crate::library_model::{self as m, Data, Item};
use crate::patch::PatchPanel;
use crate::saves::SavesPanel;
use crate::ui;
use chrono::{Local, NaiveDateTime};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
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
const ROW_H: f32 = 72.;
/// カードの幅（これより狭くはしない）と、1 段の高さ
const CARD_W: f32 = 240.;
const CARD_H: f32 = 400.;
/// 一覧の横の余り（メニューの幅・余白・スクロールバー）
const SIDE: f32 = crate::NAV_W + crate::PAD * 2. + 16.;
/// 表の列の幅（版と印・大きさとセーブ・ボタン）
const STATE_W: f32 = 140.;
const FACTS_W: f32 = 150.;
const ACTIONS_W: f32 = 96.;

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
    /// 選んでいる作品（フォルダ。番号の鍵は、同じ作品のフォルダが 2 つあると重なる）。一覧の下に、その欄を出す
    selected: Option<String>,
    /// 起動する exe を選んでいる作品（フォルダ, exe の一覧）
    choose: Option<(String, Vec<String>)>,
    /// セーブの欄を開いている作品（フォルダ）と、その欄（開いているのは、選んでいる作品のものだけ）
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
    /// 一覧の下に出す知らせ（文, うまくいったか）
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
            selected: None,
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

    /// ほかの画面から戻ったとき：読み直す（見ている場所は動かさない）。印・メモを書き換えている途中なら、そのままにする
    pub fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.arrivals.update(cx, |p, cx| p.refresh(window, cx));
        if self.data.is_some() && !self.note_changed(cx) {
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
                        let writing = this.note_changed(cx);
                        this.data = Some(d);
                        if this.selected_item().is_none() {
                            // 選んでいた作品がなくなった（消した・動かした）
                            (this.selected, this.choose) = (None, None);
                            (this.saves, this.patch) = (None, None);
                        } else if !writing {
                            this.fill_note(window, cx);
                        }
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
        // まだ読んでいなければ、読み終わったときに出る。印・メモを書き換えている途中なら、読み直さない
        if self.data.is_some() {
            if !self.note_changed(cx) {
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
                        if this.show_work(&path, window, cx) {
                            this.choose = Some((path, list));
                        }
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

    // ---------- 作品を選ぶ ----------

    fn selected_item(&self) -> Option<&Item> {
        self.item_at(self.selected.as_deref()?)
    }

    /// 行・カードを押したとき
    fn press(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((exists, is_archive)) = self.item_at(&path).map(|it| (it.exists, it.is_archive)) else {
            return;
        };
        if let Some(picked) = &self.picked {
            if exists {
                let on = !picked.contains(&path);
                self.pick(path, on, cx);
            }
        } else if self.patch_source.is_some() {
            if exists && !is_archive {
                self.toggle_patch(path, window, cx);
            } else {
                self.status = Some((
                    "この作品には、パッチを当てられません（アーカイブのままか、フォルダが見つかりません）。".into(),
                    false,
                ));
                cx.notify();
            }
        } else if self.selected.as_deref() == Some(path.as_str()) {
            self.leave_work(window, cx);
        } else {
            self.show_work(&path, window, cx);
        }
    }

    /// 作品の欄を一覧の下に出す。戻り値：出せたか（ほかの作品の欄を閉じられないときは、わけを知らせる）
    fn show_work(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.selected.as_deref() == Some(path) {
            return true;
        }
        if self.item_at(path).is_none() || !self.leave_work(window, cx) {
            return false;
        }
        self.selected = Some(path.to_string());
        // 前の操作の知らせは、もう要らない
        self.status = None;
        self.fill_note(window, cx);
        cx.notify();
        true
    }

    /// 選んでいる作品の欄を閉じる。書きかけの印・メモか、動いている処理があれば閉じずに知らせる
    fn leave_work(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let why = if self.note_changed(cx) {
            "印・メモをまだ保存していません。「印とメモを保存」か「元に戻す」を押してください。"
        } else if self.saves.as_ref().is_some_and(|(_, p)| p.read(cx).busy()) || self.patch.as_ref().is_some_and(|(_, p)| p.read(cx).busy())
        {
            job::BUSY
        } else {
            ""
        };
        cx.notify();
        if !why.is_empty() {
            self.status = Some((why.into(), false));
            return false;
        }
        self.selected = None;
        self.choose = None;
        self.close_side(window, cx);
        true
    }

    /// セーブ・パッチの欄を閉じる（セーブの数や大きさが変わったかもしれないので、読み直す）
    fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (saves, patch) = (self.saves.take(), self.patch.take());
        if saves.is_some() || patch.is_some() {
            self.reopen(window, cx);
        }
    }

    // ---------- 片付ける ----------

    /// 片付ける作品を選び始める
    fn start_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picked.is_none() {
            self.toggle_pick(window, cx);
        }
    }

    /// 片付ける作品を選び始める・やめる
    fn toggle_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picked.is_none() && !self.leave_work(window, cx) {
            return;
        }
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

    /// 下の帯：選んだ数と「選んだ作品を片付ける…」、または確かめる欄
    fn remove_dock(&self, cx: &mut Context<Self>) -> Option<Div> {
        let picked = self.picked.as_ref()?;
        if let Some(p) = &self.asking {
            let (title, lines) = m::remove_ask(p);
            let all = p.paths.len();
            let soft = all - p.hard.len();
            return Some(
                ui::confirm_box(title, &lines).child(
                    ui::buttons()
                        .when(p.hard.is_empty(), |d| {
                            d.child(
                                Button::new("r-ok")
                                    .label(format!("{all} 作品をごみ箱へ送る"))
                                    .small()
                                    .primary()
                                    .on_click(cx.listener(|this, _, window, cx| this.remove(false, window, cx))),
                            )
                        })
                        .when(!p.hard.is_empty(), |d| {
                            d.when(soft > 0, |d| {
                                d.child(
                                    Button::new("r-soft")
                                        .label(format!("ごみ箱へ送れる {soft} 作品だけ片付ける"))
                                        .small()
                                        .primary()
                                        .on_click(cx.listener(|this, _, window, cx| this.remove(false, window, cx))),
                                )
                            })
                            .child(
                                Button::new("r-hard")
                                    .label("元に戻せないものも含めて消す")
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
            ui::dock()
                .child(div().flex_1().child(if picked.is_empty() {
                    "片付ける作品を選んでください。セーブは退避してから、ごみ箱へ送ります。".to_string()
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
                        .label("選んだ作品を片付ける…")
                        .small()
                        .primary()
                        .disabled(picked.is_empty() || self.job.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.ask_remove(window, cx))),
                )
                .child(
                    Button::new("r-stop")
                        .label("やめる")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_pick(window, cx))),
                ),
        )
    }

    /// 片付ける作品を選んでいるときの、行のチェック
    fn pick_box(&self, i: usize, it: &Item, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let picked = self.picked.as_ref()?;
        let path = it.path.clone();
        Some(
            ui::row_buttons(("pick-box", i)).child(
                Checkbox::new(("pick", i))
                    .checked(picked.contains(&it.path))
                    .disabled(!it.exists)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| this.pick(path.clone(), *on, cx))),
            ),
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
                // 作品がわからなければ、一覧で選んでもらう（toggle_patch が patch_source を使う）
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
                format!("「{name}」を当てる作品を、一覧から選んでください（まだ当てません。先に中を調べます）。"),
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
        let open = self.saves.as_ref().is_some_and(|(p, _)| *p == path);
        if !open && !self.show_work(&path, window, cx) {
            return;
        }
        // 欄は 1 つずつ出す
        self.close_side(window, cx);
        cx.notify();
        if open {
            return;
        }
        let (api, work) = (self.api.clone(), path.clone());
        self.saves = Some((path, cx.new(|cx| SavesPanel::new(api, Some(work), window, cx))));
        cx.notify();
    }

    /// 作品（フォルダ path）のパッチの欄を開く・もう一度押すと閉じる
    fn toggle_patch(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.item_at(&path).is_none() && self.patch_source.take().is_some() {
            self.status = Some((
                "その作品が一覧にありません。「集め直す」を押してから、やり直してください。".into(),
                false,
            ));
            cx.notify();
            return;
        }
        let open = self.patch.as_ref().is_some_and(|(p, _)| *p == path);
        if !open && !self.show_work(&path, window, cx) {
            return;
        }
        // 欄は 1 つずつ出す
        self.close_side(window, cx);
        cx.notify();
        if open {
            return;
        }
        let (api, work) = (self.api.clone(), path.clone());
        let panel = cx.new(|cx| PatchPanel::new(api, work, window, cx));
        // 「届いたもの」から来たときは、そのアーカイブを調べ始める
        if let Some(source) = self.patch_source.take() {
            panel.update(cx, |p, cx| p.set_source(source, window, cx));
        }
        self.patch = Some((path, panel));
        cx.notify();
    }

    // ---------- 印とメモ ----------

    /// 選んでいる作品の印とメモを、欄に入れる
    fn fill_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(d), Some(it)) = (&self.data, self.selected_item()) else {
            return;
        };
        let mut names = vec!["印なし".to_string()];
        names.extend(d.marks.iter().map(|(_, l)| l.clone()));
        let row = d.marks.iter().position(|(v, _)| *v == it.mark).map_or(0, |i| i + 1);
        let memo = it.memo.clone();
        self.edit_mark = Some(cx.new(|cx| SelectState::new(names, Some(IndexPath::new(row)), window, cx)));
        self.memo.update(cx, |st, cx| st.set_value(memo, window, cx));
        cx.notify();
    }

    /// 欄の印（値。印なしは空）とメモ
    fn note_fields(&self, cx: &App) -> (String, String) {
        let marks = self.data.as_ref().map(|d| d.marks.as_slice()).unwrap_or_default();
        let row = self.edit_mark.as_ref().and_then(|s| chosen_row(s, cx)).unwrap_or(0);
        let mark = row.checked_sub(1).and_then(|i| marks.get(i));
        (
            mark.map(|(v, _)| v.clone()).unwrap_or_default(),
            self.memo.read(cx).value().to_string(),
        )
    }

    /// 印かメモを書き換えて、まだ保存していないか
    fn note_changed(&self, cx: &App) -> bool {
        let (Some(d), Some(it)) = (&self.data, self.selected_item()) else {
            return false;
        };
        let (mark, memo) = self.note_fields(cx);
        // 選ぶ欄にない印（古い保存のもの）は「印なし」と出るので、変えたとは見ない
        let saved = if d.marks.iter().any(|(v, _)| *v == it.mark) {
            it.mark.as_str()
        } else {
            ""
        };
        mark != saved || m::memo_text(&memo) != m::memo_text(&it.memo)
    }

    fn save_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected_item().map(|it| it.key.clone()) else {
            return;
        };
        let (mark, memo) = self.note_fields(cx);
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
                        this.status = None;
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

    /// 表紙（なければ頭文字）。大きさは決めておく（読み込みの前後で、行がずれない）
    fn cover(&self, it: &Item, w: Length, h: Length, font: f32) -> AnyElement {
        // カードでは、カードの枠がそのまま表紙の枠になる
        let framed = self.view == View::Table;
        match &it.cover_file {
            Some(p) => img(p.clone())
                .image_cache(&self.covers)
                .w(w)
                .h(h)
                .flex_none()
                .when(framed, |d| d.rounded_md().border_1().border_color(ui::line()))
                .bg(ui::subtle())
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => div()
                .w(w)
                .h(h)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(framed, |d| d.rounded_md().border_1().border_color(ui::line()))
                .bg(ui::subtle())
                .text_color(ui::faint_color())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(font))
                .child(m::cover_initial(&it.title))
                .into_any_element(),
        }
    }

    /// 版と印の欄。札にするのは、することがあるもの・うまくいっていないものだけで、ほかは文字で出す
    fn state(&self, it: &Item) -> Div {
        let a = m::as_state(it);
        let marks = self.data.as_ref().map(|d| d.marks.as_slice()).unwrap_or_default();
        let mark = m::mark_label(marks, &it.mark);
        let small = |t: &str| div().text_size(px(12.)).child(t.to_string());
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_2()
            .when(!it.exists, |d| d.child(ui::warn_tag("見つかりません")))
            .when(it.playing, |d| d.child(ui::todo_tag("遊んでいます")))
            .map(|d| match a.key {
                "" => d,
                "new" => d.child(ui::todo_tag(a.label)),
                "error" => d.child(ui::warn_tag(a.label)),
                _ => d.child(ui::faint(a.label)),
            })
            .when(a.patch, |d| d.child(small("翻訳あり")))
            .when(!mark.is_empty(), |d| d.child(small(mark)))
            .children(
                it.playnite
                    .as_ref()
                    .filter(|p| !p.status.is_empty())
                    .map(|p| ui::faint(format!("Playnite：{}", p.status))),
            )
    }

    /// 起動とフォルダ（ほかの操作は、行を押すと一覧の下に出る）
    fn actions(&self, i: usize, it: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut row = ui::row_buttons(("actions", i));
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
                    .icon(IconName::FolderOpen)
                    .tooltip("フォルダを開く")
                    .accessibility_label("フォルダを開く")
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| this.open_folder(path.clone(), window, cx))),
            );
        }
        row
    }

    fn small_faint(text: impl Into<SharedString>) -> Div {
        ui::faint(text).truncate()
    }

    /// 遊んだ日と時間（まだ遊んでいなければ出さない）
    fn played(it: &Item, now: NaiveDateTime) -> Option<Div> {
        let p = it.playnite.as_ref().filter(|p| !p.never())?;
        Some(Self::small_faint(m::played_text(p, now)))
    }

    /// 一覧の行・カードの、押せる外側
    fn work_box(&self, id: &'static str, i: usize, it: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = match &self.picked {
            Some(p) => p.contains(&it.path),
            None => self.selected.as_deref() == Some(it.path.as_str()),
        };
        let path = it.path.clone();
        ui::click_row((id, i), on)
            .aria_label(it.title.clone())
            .when(!it.exists, |d| d.opacity(0.6))
            .on_click(cx.listener(move |this, _, window, cx| this.press(path.clone(), window, cx)))
    }

    // ---------- 表 ----------

    fn table_head(picking: bool) -> Div {
        ui::table_head()
            .when(picking, |d| d.child(div().w(px(16.)).flex_none()))
            .child(div().w(px(64.)).flex_none())
            .child(div().flex_1().child("作品"))
            .child(div().w(px(STATE_W)).flex_none().child("版・印"))
            .child(div().w(px(FACTS_W)).flex_none().child("大きさ・セーブ"))
            .child(div().w(px(ACTIONS_W)).flex_none())
    }

    fn table_row(&self, i: usize, now: NaiveDateTime, cx: &mut Context<Self>) -> AnyElement {
        let Some(it) = self.data.as_ref().and_then(|d| d.items.get(self.rows[i])) else {
            return div().into_any_element();
        };
        let facts = div()
            .w(px(FACTS_W))
            .flex_none()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .when(it.size >= 0, |d| d.child(m::size_text(it.size)))
            .children(it.saves.as_ref().map(|s| div().child(format!("セーブ {}", m::save_text(s, now)))))
            .children(Self::played(it, now));
        self.work_box("row", i, it, cx)
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .border_b_1()
            .border_color(ui::line())
            .children(self.pick_box(i, it, cx))
            .child(self.cover(it, px(64.).into(), px(48.).into(), 16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(it.title.clone()))
                    .children(Some(m::sub_line(it)).filter(|s| !s.is_empty()).map(Self::small_faint))
                    .when(!it.memo.is_empty(), |d| {
                        d.child(div().text_size(px(12.)).truncate().child(it.memo.clone()))
                    }),
            )
            .child(self.state(it).w(px(STATE_W)).flex_none())
            .child(facts)
            .child(
                div()
                    .w(px(ACTIONS_W))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(self.actions(i, it, cx)),
            )
            .into_any_element()
    }

    // ---------- カード ----------

    fn card(&self, i: usize, now: NaiveDateTime, cx: &mut Context<Self>) -> AnyElement {
        let Some(it) = self.data.as_ref().and_then(|d| d.items.get(self.rows[i])) else {
            return div().flex_1().into_any_element();
        };
        let mut facts = Vec::new();
        if it.size >= 0 {
            facts.push(m::size_text(it.size));
        }
        if let Some(s) = &it.saves {
            facts.push(format!("セーブ {}", m::save_text(s, now)));
        }
        self.work_box("card", i, it, cx)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(ui::line())
            .overflow_hidden()
            .child(self.cover(it, relative(1.).into(), px(170.).into(), 22.))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .min_h_0()
                    .child(
                        div().flex().gap_2().children(self.pick_box(i, it, cx)).child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .line_clamp(2)
                                .text_ellipsis()
                                .child(it.title.clone()),
                        ),
                    )
                    .children(Some(m::sub_line(it)).filter(|s| !s.is_empty()).map(Self::small_faint))
                    .child(self.state(it))
                    .when(!facts.is_empty(), |d| d.child(Self::small_faint(facts.join(" ・ "))))
                    .children(Self::played(it, now))
                    .when(!it.memo.is_empty(), |d| {
                        d.child(div().text_size(px(12.)).truncate().child(it.memo.clone()))
                    })
                    .child(div().flex_1())
                    .child(self.actions(i, it, cx).justify_between()),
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

    // ---------- 選んでいる作品の欄 ----------

    /// 作品のページ（DLsite か、お店の番号ならそのお店）・AS・ほかの画面へのリンクと、セーブ・パッチのボタン
    fn work_buttons(&self, it: &Item, cx: &mut Context<Self>) -> Div {
        let mut row = ui::buttons();
        if !it.is_archive && it.exists {
            let path = it.path.clone();
            row = row.child(
                Button::new("w-saves")
                    .label(if self.saves.is_some() {
                        "セーブの欄を閉じる"
                    } else {
                        "セーブを退避・戻す…"
                    })
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_saves(path.clone(), window, cx))),
            );
            let path = it.path.clone();
            row = row.child(
                Button::new("w-patch")
                    .label(if self.patch.is_some() {
                        "パッチの欄を閉じる"
                    } else {
                        "パッチを当てる…"
                    })
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_patch(path.clone(), window, cx))),
            );
        }
        if let Some((label, url)) = ludifolio_app::library::page_link(&it.code) {
            row = row.child(
                Button::new("w-page")
                    .label(label)
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
            );
        }
        if let Some(url) = it.as_info.as_ref().and_then(|a| m::safe_url(&a.url)) {
            row = row.child(
                Button::new("w-as")
                    .label("AS のスレッド")
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
            );
        }
        if m::as_state(it).key == "new" {
            row = row.child(
                Button::new("w-updates")
                    .label("更新の画面へ")
                    .small()
                    .ghost()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate("updates".into())))),
            );
        }
        if !it.code.is_empty() {
            let route = format!("dedupe?code={}", crate::api::encode(&it.code));
            row = row.child(
                Button::new("w-dedupe")
                    .label("重なりを見る")
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Navigate(route.clone())))),
            );
        }
        row
    }

    /// 印とメモの欄
    fn note_row(&self, cx: &mut Context<Self>) -> Div {
        let changed = self.note_changed(cx);
        div()
            .flex()
            .items_center()
            .gap_2()
            .when_some(self.edit_mark.as_ref(), |d, st| {
                d.child(div().w(px(140.)).flex_none().child(Select::new(st)))
            })
            .child(div().flex_1().min_w_0().child(Input::new(&self.memo)))
            .child(
                Button::new("note-save")
                    .label("印とメモを保存")
                    .when(changed, |b| b.primary())
                    .disabled(!changed)
                    .on_click(cx.listener(|this, _, window, cx| this.save_note(window, cx))),
            )
            .child(
                Button::new("note-undo")
                    .label("元に戻す")
                    .ghost()
                    .disabled(!changed)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.status = None;
                        this.fill_note(window, cx);
                    })),
            )
    }

    /// 起動する exe を選ぶ
    fn chooser(&self, path: &str, list: &[String], cx: &mut Context<Self>) -> Div {
        ui::buttons()
            .child("起動する exe を選んでください（次からはこれを起動します）")
            .children(list.iter().enumerate().map(|(i, exe)| {
                let (path, exe2) = (path.to_string(), exe.clone());
                Button::new(("choose", i))
                    .label(exe.clone())
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| this.launch(path.clone(), exe2.clone(), window, cx)))
            }))
            .child(
                Button::new("choose-close")
                    .label("起動をやめる")
                    .small()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.choose = None;
                        cx.notify();
                    })),
            )
    }

    /// 一覧の下の欄：選んでいる作品のリンク・セーブ・パッチ・印とメモ。
    /// セーブとパッチの一覧は長くなるので、欄の中でスクロールする（一覧が見えなくならないように）
    fn work_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let it = self.selected_item()?;
        let side = |id: &'static str, panel: AnyElement| div().id(id).max_h(px(300.)).overflow_y_scroll().child(panel);
        Some(
            ui::panel()
                .flex_none()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(it.title.clone()))
                                .child(Self::small_faint(it.path.clone())),
                        )
                        .child(
                            Button::new("work-close")
                                .icon(IconName::Close)
                                .tooltip("閉じる")
                                .accessibility_label("作品の欄を閉じる")
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.leave_work(window, cx);
                                })),
                        ),
                )
                .when(!it.exists, |d| {
                    d.child(
                        div()
                            .text_color(ui::warn())
                            .child("フォルダが見つかりません。動かしたか消したあとなら、「集め直す」を押すと一覧に反映します。"),
                    )
                })
                .child(self.work_buttons(it, cx))
                .map(|d| match (&self.choose, &self.saves, &self.patch) {
                    (Some((path, list)), _, _) => d.child(self.chooser(path, list, cx)),
                    (_, Some((_, p)), _) => d.child(side("saves-panel", p.clone().into_any_element())),
                    (_, _, Some((_, p))) => d.child(side("patch-panel", p.clone().into_any_element())),
                    _ => d.child(self.note_row(cx)),
                }),
        )
    }

    // ---------- 一覧の上 ----------

    fn head(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let meta = d
            .scanned_at
            .map(|t| {
                format!(
                    "{}（{} に集めました）",
                    m::count_text(self.rows.len(), d.items.len()),
                    m::when_text(Some(t), Local::now().naive_local())
                )
            })
            .unwrap_or_default();
        let n = self.arrivals.read(cx).count();
        // 届いたものがあれば目立たせる。ほかに主なボタンが出ている間は、ふつうのボタンにする
        let busy_side = self.add.is_some() || self.picked.is_some() || self.saves.is_some() || self.patch.is_some();
        let stand_out = n > 0 && !self.show_arrivals && !busy_side && d.scanned_at.is_some();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::page_head("ライブラリ", meta))
            .child(div().flex_1())
            .child(
                Button::new("arrivals")
                    .label(match (self.show_arrivals, n) {
                        (true, _) => "届いたものを閉じる".to_string(),
                        (false, 0) => "届いたもの".to_string(),
                        (false, n) => format!("届いたもの（{n}）"),
                    })
                    .when(stand_out, |b| b.primary())
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_arrivals(window, cx))),
            )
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
                let page = cx.entity();
                h.child(
                    Button::new("collect-again")
                        .label("集め直す")
                        .on_click(cx.listener(|this, _, window, cx| this.collect(window, cx))),
                )
                // たまにしか使わないもの
                .child(
                    Button::new("other")
                        .icon(IconName::Ellipsis)
                        .tooltip("ほかの操作")
                        .accessibility_label("ほかの操作")
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            let (covers, clean) = (page.clone(), page.clone());
                            menu.item(
                                PopupMenuItem::new("表紙を取る")
                                    .on_click(move |_, window, cx| covers.update(cx, |p, cx| p.get_covers(window, cx))),
                            )
                            .item(
                                PopupMenuItem::new("作品を片付ける…")
                                    .on_click(move |_, window, cx| clean.update(cx, |p, cx| p.start_pick(window, cx))),
                            )
                        }),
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
                "新しい版と翻訳の有無は、「更新」の画面で「AS で更新を調べる」を押すと出ます。",
            ));
        }
        out
    }

    fn tools(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w(px(120.)).child(Input::new(&self.search)))
            .child(div().w(px(190.)).flex_none().child(Select::new(&self.show_select)))
            .when_some(self.mark_select.as_ref(), |t, st| {
                t.child(div().w(px(150.)).flex_none().child(Select::new(st)))
            })
            .child(div().w(px(180.)).flex_none().child(Select::new(&self.sort_select)))
            .child(
                ToggleGroup::new("view")
                    .segmented()
                    .single()
                    .child(
                        Toggle::new("view-table")
                            .icon(IconName::List)
                            .tooltip("表で並べる")
                            .checked(self.view == View::Table),
                    )
                    .child(
                        Toggle::new("view-cards")
                            .icon(IconName::LayoutGrid)
                            .tooltip("カードで並べる")
                            .checked(self.view == View::Cards),
                    )
                    .on_click(cx.listener(|this, on: &Vec<bool>, _, cx| {
                        // 今の並べ方をもう一度押したとき（どちらも外れる）は、そのまま
                        this.view = match on.as_slice() {
                            [true, _] => View::Table,
                            [_, true] => View::Cards,
                            _ => return,
                        };
                        this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    })),
            )
    }

    fn list(&self, d: &Data, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            // 集めた作品が 0 件なのと、絞り込みで 0 件なのとで、することが違う
            let text = if d.items.is_empty() {
                "ゲームフォルダに作品が見つかりませんでした。設定のゲームフォルダが合っているか確かめて、「集め直す」を押してください。"
            } else {
                "当てはまる作品はありません。言葉や絞り込みを変えてください。"
            };
            return div().flex_1().py_4().child(ui::help(text)).into_any_element();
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
            }));
        // 知らせは一覧の下に出す（上に出すと、押した行がずれる）
        let messages = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)));
        if d.scanned_at.is_none() {
            return root
                .child(ui::help(
                    "設定のゲームフォルダから、持っている作品を集めます（番号のない作品やアーカイブも入ります）。",
                ))
                .child(
                    ui::buttons().child(
                        Button::new("collect")
                            .label("作品を集める")
                            .primary()
                            .disabled(self.job.is_some())
                            .on_click(cx.listener(|this, _, window, cx| this.collect(window, cx))),
                    ),
                )
                .child(messages)
                .into_any_element();
        }
        root.children(Self::notes(d))
            .child(self.tools(cx))
            .children(self.only_bar(d, cx))
            .child(self.list(d, cx))
            .when(self.job.is_some() || self.status.is_some(), |r| r.child(messages))
            .children(self.work_panel(cx))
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
    fn note_is_saved_from_the_panel_of_the_pressed_work(cx: &mut TestAppContext) {
        let (api, w, page) = page_with_games(cx, "gui-library-note");
        collect(cx, w, &page);
        let (house, garden) = (path_of(cx, &page, HOUSE), path_of(cx, &page, GARDEN));
        let selected = |cx: &mut TestAppContext| read(cx, &page, |p| p.selected.clone());

        // 行を押すと欄が開き、もう一度押すと閉じる
        act(cx, w, &page, |p, window, cx| p.press(house.clone(), window, cx));
        assert_eq!(selected(cx), Some(house.clone()));
        act(cx, w, &page, |p, window, cx| p.press(house.clone(), window, cx));
        assert_eq!(selected(cx), None);

        // 印（選ぶ欄の 0 は「印なし」）とメモを書き換える。保存するまでは、ほかの作品を押しても移らない
        act(cx, w, &page, |p, window, cx| p.press(house.clone(), window, cx));
        let row = read(cx, &page, |p| {
            p.data.as_ref().unwrap().marks.iter().position(|(v, _)| v == "playing").unwrap() + 1
        });
        act(cx, w, &page, |p, window, cx| {
            assert!(!p.note_changed(cx));
            let mark = p.edit_mark.clone().expect("印の欄");
            mark.update(cx, |st, cx| st.set_selected_index(Some(IndexPath::new(row)), window, cx));
            p.memo.update(cx, |st, cx| st.set_value("2 章の途中", window, cx));
            p.press(garden.clone(), window, cx);
        });
        assert_eq!(selected(cx), Some(house.clone()));
        let (text, ok) = read(cx, &page, |p| p.status.clone()).expect("知らせがある");
        assert!(!ok && text.contains("まだ保存していません"), "{text}");

        act(cx, w, &page, |p, window, cx| p.save_note(window, cx));
        assert!(page.read_with(cx, |p, cx| !p.note_changed(cx) && p.status.is_none()));
        let (key, mark, memo) = read(cx, &page, |p| {
            let it = p.item_at(&house).unwrap();
            (it.key.clone(), it.mark.clone(), it.memo.clone())
        });
        assert_eq!((mark.as_str(), memo.as_str()), ("playing", "2 章の途中"));
        let saved = api.library().unwrap().items.into_iter().find(|i| i.key == key).unwrap();
        assert_eq!((saved.mark.as_str(), saved.memo.as_str()), ("playing", "2 章の途中"));

        // 保存したら、ほかの作品へ移れて、欄の中身も入れ替わる
        act(cx, w, &page, |p, window, cx| p.press(garden.clone(), window, cx));
        assert_eq!(selected(cx), Some(garden));
        assert!(page.read_with(cx, |p, cx| p.note_fields(cx) == (String::new(), String::new())));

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
        act(cx, w, &page, |p, window, cx| p.start_pick(window, cx));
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

        // 選んで「選んだ作品を片付ける…」を押すと、確かめる欄が出る。行を押して選び直すと消える
        act(cx, w, &page, |p, window, cx| p.start_pick(window, cx));
        act(cx, w, &page, |p, _, cx| p.pick_shown(cx));
        assert_eq!(read(cx, &page, |p| p.picked.as_ref().unwrap().len()), 2);
        act(cx, w, &page, |p, window, cx| p.ask_remove(window, cx));
        assert_eq!(read(cx, &page, |p| p.asking.as_ref().map(|a| a.paths.len())), Some(2));
        act(cx, w, &page, |p, window, cx| p.press(garden.clone(), window, cx));
        assert!(read(cx, &page, |p| p.asking.is_none() && p.selected.is_none()));
        assert_eq!(read(cx, &page, |p| p.picked.as_ref().unwrap().len()), 1);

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

        // わからなければ、一覧で押した作品に使う
        let choice = ArrivalChoice::Patch { source, path: None };
        act(cx, w, &page, |p, window, cx| p.take_arrival(choice, window, cx));
        assert!(read(cx, &page, |p| p.patch.is_none() && p.patch_source.is_some()));
        let garden = path_of(cx, &page, GARDEN);
        act(cx, w, &page, |p, window, cx| p.press(garden.clone(), window, cx));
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

        // 2 つあれば、その作品の欄を開いて選ばせ（ほかの作品のセーブの欄は閉じる）、選んだら起動する
        act(cx, w, &page, |p, window, cx| p.toggle_saves(house.clone(), window, cx));
        let garden = path_of(cx, &page, GARDEN);
        act(cx, w, &page, |p, window, cx| p.launch(garden.clone(), String::new(), window, cx));
        let choose = read(cx, &page, |p| p.choose.clone());
        assert_eq!(
            choose,
            Some((garden.clone(), vec!["Config.exe".to_string(), "Game.exe".to_string()]))
        );
        assert!(read(cx, &page, |p| p.selected.as_ref() == Some(&garden) && p.saves.is_none()));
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
