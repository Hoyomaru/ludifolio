// 「設定」の画面：気になるリスト・ブックマークのフォルダ・ゲームフォルダ・見る深さ・判定の厳しさ。
// 変えたらすぐ保存する（ludifolio_app::settings::update → settings.json）

use crate::api::Api;
use crate::settings_model as model;
use crate::ui;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::*;
use gpui_kit::component::{Disableable, IndexPath, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::settings::{Settings, SettingsPatch};
use ludifolio_app::shell::FileKind;
use ludifolio_app::version_check::{Action, View};
use std::sync::{Arc, Mutex};

/// ブックマークのフォルダの選ぶ欄の、最初の項目（選ばない＝全体）
const WHOLE: &str = "ブックマーク全体";

pub struct SettingsPage {
    api: Api,
    /// 保存を 1 つずつ順に送る（送る直前の最新の設定から中身を作る。web 版の serial と同じ）
    save_lock: Arc<Mutex<()>>,
    /// 今の設定
    s: Option<Settings>,
    load_error: Option<String>,
    /// ブックマークのフォルダの一覧（読んだ元, 一覧か読めなかったわけ）
    folders: Option<(String, Result<Vec<String>, String>)>,
    folder_select: Option<Entity<SelectState<Vec<String>>>>,
    /// まだ足していないブラウザのブックマーク（名前, パス）。None なら選ぶ欄を出さない
    chooser: Option<Vec<(String, String)>>,
    game_dir: Entity<InputState>,
    depth: Entity<InputState>,
    threshold: Entity<InputState>,
    depth_error: Option<String>,
    threshold_error: Option<String>,
    /// 画面の下に出す知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
    /// 新しい版の知らせと、GitHub に尋ねている途中か
    version: Option<View>,
    version_busy: bool,
    _subs: Vec<Subscription>,
}

/// パスの一覧の欄（気になるリスト・ゲームフォルダ・落とし先）
#[derive(Clone, Copy, PartialEq)]
enum ListKey {
    Sources,
    GameDirs,
    ArrivalDirs,
}

impl ListKey {
    /// ボタンの名前に使う
    fn id(self) -> &'static str {
        match self {
            ListKey::Sources => "sources",
            ListKey::GameDirs => "gameDirs",
            ListKey::ArrivalDirs => "arrivalDirs",
        }
    }

    fn of(self, s: &Settings) -> &[String] {
        match self {
            ListKey::Sources => &s.sources,
            ListKey::GameDirs => &s.game_dirs,
            ListKey::ArrivalDirs => &s.arrival_dirs,
        }
    }

    /// この一覧を list にする変更
    fn patch(self, list: Vec<String>) -> SettingsPatch {
        match self {
            ListKey::Sources => SettingsPatch {
                sources: Some(list),
                ..Default::default()
            },
            ListKey::GameDirs => SettingsPatch {
                game_dirs: Some(list),
                ..Default::default()
            },
            ListKey::ArrivalDirs => SettingsPatch {
                arrival_dirs: Some(list),
                ..Default::default()
            },
        }
    }
}

impl SettingsPage {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let game_dir = cx.new(|cx| InputState::new(window, cx).placeholder("フォルダのパスを貼り付ける"));
        let depth = cx.new(|cx| InputState::new(window, cx));
        let threshold = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![
            cx.subscribe_in(&game_dir, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_typed_game_dir(window, cx);
                }
            }),
            cx.subscribe_in(&depth, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.number_changed(NumKey::Depth, window, cx);
                }
            }),
            cx.subscribe_in(&threshold, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.number_changed(NumKey::Threshold, window, cx);
                }
            }),
        ];
        let mut page = SettingsPage {
            api,
            save_lock: Arc::new(Mutex::new(())),
            s: None,
            load_error: None,
            folders: None,
            folder_select: None,
            chooser: None,
            game_dir,
            depth,
            threshold,
            depth_error: None,
            threshold_error: None,
            status: None,
            version: None,
            version_busy: false,
            _subs: subs,
        };
        page.load(window, cx);
        page.load_version(window, cx);
        page
    }

    /// 新しい版の知らせの状態を読み直す（画面を開くたびに Shell から呼ぶ）
    pub fn load_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.version_status() }).await;
            let _ = this.update_in(cx, |this, _, cx| {
                if let Ok(v) = r {
                    this.version = Some(v);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 「今すぐ確かめる」（None）か、確かめる・確かめないの切り替え（Allow・Deny）
    fn version_action(&mut self, action: Option<Action>, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        self.version_busy = action.is_none();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    match action {
                        None => crate::api::check_version_now(&api),
                        Some(a) => api.version_act(&a),
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.version_busy = false;
                match r {
                    Ok(v) => this.version = Some(v),
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_error = None;
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.settings() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(s) => this.set_settings(s, &[NumKey::Depth, NumKey::Threshold], window, cx),
                    Err(e) => this.load_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 設定を受け取ったとき。sync に挙げた数の欄は、受け取った値に書き直す（打ちかけの欄は書き直さない）
    fn set_settings(&mut self, s: Settings, sync: &[NumKey], window: &mut Window, cx: &mut Context<Self>) {
        for key in sync {
            let (input, text) = match key {
                NumKey::Depth => (&self.depth, model::number_text(f64::from(s.depth), 0)),
                NumKey::Threshold => (&self.threshold, model::number_text(s.threshold, 2)),
            };
            input.update(cx, |st, cx| st.set_value(text, window, cx));
        }
        self.s = Some(s);
        self.refresh_folders(window, cx);
    }

    /// 保存する。patch は送る直前の最新の設定から、変える所を作る。失敗したら知らせるだけ（打ち込んだものは消さない）
    fn save(
        &mut self,
        patch: impl FnOnce(&Settings) -> SettingsPatch + Send + 'static,
        ok_text: &str,
        sync: &'static [NumKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_then(patch, ok_text, sync, |_, _, _| {}, window, cx);
    }

    /// save と同じ。保存できたときだけ on_ok も呼ぶ
    fn save_then(
        &mut self,
        patch: impl FnOnce(&Settings) -> SettingsPatch + Send + 'static,
        ok_text: &str,
        sync: &'static [NumKey],
        on_ok: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let api = self.api.clone();
        let lock = self.save_lock.clone();
        let ok_text = ok_text.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
                    let cur = api.settings()?;
                    api.update_settings(&patch(&cur))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(s) => {
                        this.set_settings(s, sync, window, cx);
                        on_ok(this, window, cx);
                        this.status = Some((ok_text, true));
                    }
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sources(&self) -> Vec<String> {
        self.s.as_ref().map(|s| s.sources.clone()).unwrap_or_default()
    }

    // ---------- 気になるリスト ----------

    fn show_browser_bookmarks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.browser_bookmarks() }).await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(found) => this.chooser = Some(model::left_browsers(&found, &this.sources())),
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 選ぶ窓を出して、選んだパスを足す（folder ならフォルダを、でなければファイルを選ぶ）
    fn pick_and_add(&mut self, folder: bool, title: &'static str, key: ListKey, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    if folder {
                        api.pick_folder(title)
                    } else {
                        api.pick_file(title, FileKind::Any)
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(Some(p)) if !p.is_empty() => {
                        this.save(
                            move |cur| key.patch(model::with_added(key.of(cur), &p)),
                            "足しました",
                            &[],
                            window,
                            cx,
                        );
                    }
                    Ok(_) => {}
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_path(&mut self, key: ListKey, p: String, window: &mut Window, cx: &mut Context<Self>) {
        self.save(move |cur| key.patch(model::without(key.of(cur), &p)), "外しました", &[], window, cx);
    }

    // ---------- ブックマークのフォルダ ----------

    /// 気になるリストのブラウザのブックマークが変わったら、フォルダの一覧を読み直す（同じなら読み直さない）
    fn refresh_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.sources().into_iter().find(|p| model::is_bookmarks(p)) else {
            self.folders = None;
            self.folder_select = None;
            return;
        };
        if self.folders.as_ref().is_some_and(|(s, _)| *s == src) {
            self.rebuild_folder_select(window, cx);
            return;
        }
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let from = src.clone();
            let r = cx.background_executor().spawn(async move { api.bookmark_folders(&from) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.folders = Some((src, r));
                this.rebuild_folder_select(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn rebuild_folder_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.s.as_ref().map(|s| s.bookmark_folder.clone()).unwrap_or_default();
        let list = match &self.folders {
            Some((_, Ok(list))) => list.clone(),
            _ => Vec::new(),
        };
        let items = model::folder_items(WHOLE, &list, &chosen);
        let selected = items.iter().position(|i| if chosen.is_empty() { i == WHOLE } else { *i == chosen });
        let state = cx.new(|cx| SelectState::new(items, selected.map(IndexPath::new), window, cx));
        self._subs.push(
            cx.subscribe_in(&state, window, |this, _, ev: &SelectEvent<Vec<String>>, window, cx| {
                let SelectEvent::Confirm(Some(v)) = ev else { return };
                let folder = if v == WHOLE { String::new() } else { v.clone() };
                this.save(
                    move |_| SettingsPatch {
                        bookmark_folder: Some(folder),
                        ..Default::default()
                    },
                    "保存しました",
                    &[],
                    window,
                    cx,
                );
            }),
        );
        self.folder_select = Some(state);
    }

    // ---------- ゲームフォルダ ----------

    fn add_typed_game_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = model::typed_path(&self.game_dir.read(cx).value());
        if v.is_empty() {
            return;
        }
        // 欄は足せたときだけ空にする（断られたら打ち込んだものを残して直せるようにする）
        let added = v.clone();
        self.save_then(
            move |cur| ListKey::GameDirs.patch(model::with_added(&cur.game_dirs, &v)),
            "足しました",
            &[],
            move |this, window, cx| {
                // 保存を待つあいだに打ち直していたら、そちらは消さない
                if model::typed_path(&this.game_dir.read(cx).value()) == added {
                    this.game_dir.update(cx, |st, cx| st.set_value("", window, cx));
                }
            },
            window,
            cx,
        );
    }

    // ---------- 判定 ----------

    fn number_changed(&mut self, key: NumKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.s.as_ref() else { return };
        let (input, now, min, max) = match key {
            NumKey::Depth => (&self.depth, f64::from(s.depth), 1.0, 6.0),
            NumKey::Threshold => (&self.threshold, s.threshold, 0.3, 0.95),
        };
        let text = input.read(cx).value().to_string();
        let parsed = model::parse_number(&text, min, max);
        let error = match key {
            NumKey::Depth => &mut self.depth_error,
            NumKey::Threshold => &mut self.threshold_error,
        };
        match parsed {
            Err(e) => *error = Some(e),
            Ok(v) => {
                *error = None;
                // 変わっていなければ保存しない（欄から出るたびに保存しない）
                if now != v {
                    let (sync, patch): (&'static [NumKey], SettingsPatch) = match key {
                        NumKey::Depth => (
                            &[NumKey::Depth],
                            SettingsPatch {
                                depth: Some(v as i32),
                                ..Default::default()
                            },
                        ),
                        NumKey::Threshold => (
                            &[NumKey::Threshold],
                            SettingsPatch {
                                threshold: Some(v),
                                ..Default::default()
                            },
                        ),
                    };
                    self.save(move |_| patch, "保存しました", sync, window, cx);
                }
            }
        }
        cx.notify();
    }

    // ---------- 描く ----------

    fn path_list(&self, key: ListKey, items: &[String], empty: &'static str, cx: &mut Context<Self>) -> AnyElement {
        if items.is_empty() {
            return ui::faint(empty).into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(items.iter().enumerate().map(|(i, p)| {
                let p2 = p.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(ui::subtle())
                    .child(div().flex_1().min_w_0().child(p.clone()))
                    .child(
                        Button::new((SharedString::from(format!("remove-{}", key.id())), i))
                            .label("外す")
                            .small()
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| this.remove_path(key, p2.clone(), window, cx))),
                    )
            }))
            .into_any_element()
    }

    fn sources_section(&self, s: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        ui::section("気になるリスト")
            .child(ui::help(
                "気になる作品の URL を読む場所です。ブラウザのブックマークか、Session Buddy などから書き出したファイルを使えます。",
            ))
            .child(self.path_list(ListKey::Sources, &s.sources, "まだありません。", cx))
            .child(
                ui::buttons()
                    .child(
                        Button::new("add-browser")
                            .label("ブラウザのブックマークを足す…")
                            .on_click(cx.listener(|this, _, window, cx| this.show_browser_bookmarks(window, cx))),
                    )
                    .child(
                        Button::new("add-source-file")
                            .label("ファイルを足す…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_and_add(false, "気になるリストのファイルを選ぶ", ListKey::Sources, window, cx)
                            })),
                    ),
            )
            .when_some(self.chooser.clone(), |card, left| {
                card.child(
                    ui::buttons()
                        .child(if left.is_empty() {
                            "このPCのブラウザのブックマークは、もう全部入っています。"
                        } else {
                            "足すブラウザを選んでください"
                        })
                        .children(left.into_iter().enumerate().map(|(i, (label, path))| {
                            let done = format!("{label} を足しました");
                            Button::new(("browser", i))
                                .label(label)
                                .small()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.chooser = None;
                                    let path = path.clone();
                                    this.save(
                                        move |cur| ListKey::Sources.patch(model::with_added(&cur.sources, &path)),
                                        &done,
                                        &[],
                                        window,
                                        cx,
                                    );
                                }))
                        }))
                        .child(
                            Button::new("chooser-close")
                                .label("やめる")
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.chooser = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
    }

    fn folder_section(&self, s: &Settings) -> impl IntoElement {
        let card =
            ui::section("ブックマークのフォルダ").child(ui::help("選ぶと、そのフォルダの中だけを読み、消すのもその中だけになります。"));
        let has_src = s.sources.iter().any(|p| model::is_bookmarks(p));
        if !has_src {
            return card.child(ui::faint("気になるリストにブラウザのブックマークを足すと選べます。"));
        }
        let chosen = s.bookmark_folder.as_str();
        card.when_some(self.folder_select.as_ref(), |card, st| {
            card.child(div().w(px(320.)).child(Select::new(st)))
        })
        .map(|card| match &self.folders {
            Some((_, Err(e))) => card.child(ui::error_text(e.clone())),
            Some((_, Ok(list))) if !chosen.is_empty() && !list.iter().any(|f| f == chosen) => card.child(ui::error_text(format!(
                "選んでいるフォルダ「{chosen}」が、今のブックマークに見つかりません。"
            ))),
            _ => card,
        })
    }

    fn game_dirs_section(&self, s: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        ui::section("ゲームフォルダ")
            .child(ui::help("手元のゲームを置いているフォルダです。"))
            .child(self.path_list(
                ListKey::GameDirs,
                &s.game_dirs,
                "まだありません。ライブラリや更新を使うには、1 つ以上足してください。",
                cx,
            ))
            .child(
                ui::buttons()
                    .child(Button::new("pick-game-dir").label("ゲームフォルダを選んで足す…").on_click(
                        cx.listener(|this, _, window, cx| this.pick_and_add(true, "ゲームフォルダを選ぶ", ListKey::GameDirs, window, cx)),
                    ))
                    .child(div().flex_1().min_w(px(200.)).child(Input::new(&self.game_dir)))
                    .child(
                        Button::new("add-game-dir")
                            .label("このパスを足す")
                            .on_click(cx.listener(|this, _, window, cx| this.add_typed_game_dir(window, cx))),
                    ),
            )
    }

    fn arrival_dirs_section(&self, s: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        let downloads = ludifolio_app::shell::downloads_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .filter(|d| !s.arrival_dirs.iter().any(|x| x.to_lowercase() == d.to_lowercase()));
        ui::section("落とし先")
            .child(ui::help(
                "落とし終えたアーカイブを、ライブラリの「届いたもの」に並べます（中のフォルダも 2 階層下まで見ます）。",
            ))
            .child(self.path_list(ListKey::ArrivalDirs, &s.arrival_dirs, "まだありません。", cx))
            .child(
                ui::buttons()
                    .child(Button::new("pick-arrival-dir").label("落とし先を選んで足す…").on_click(
                        cx.listener(|this, _, window, cx| this.pick_and_add(true, "落とし先を選ぶ", ListKey::ArrivalDirs, window, cx)),
                    ))
                    .when_some(downloads, |b, dir| {
                        b.child(Button::new("add-downloads").label("「ダウンロード」を足す").on_click(cx.listener(
                            move |this, _, window, cx| {
                                let dir = dir.clone();
                                this.save(
                                    move |cur| ListKey::ArrivalDirs.patch(model::with_added(&cur.arrival_dirs, &dir)),
                                    "足しました",
                                    &[],
                                    window,
                                    cx,
                                );
                            },
                        )))
                    }),
            )
    }

    fn number_field(label: &'static str, help: &'static str, input: &Entity<InputState>, error: Option<&String>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .mb_2()
            .child(label)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(96.)).child(Input::new(input)))
                    .when_some(error.cloned(), |d, e| d.child(ui::error_text(e))),
            )
            .child(ui::faint(help))
    }

    fn judge_section(&self) -> impl IntoElement {
        ui::section("判定")
            .child(Self::number_field(
                "見る深さ",
                "ゲームフォルダの何階層下まで作品を探すか（1〜6）。深いほど時間がかかります。",
                &self.depth,
                self.depth_error.as_ref(),
            ))
            .child(Self::number_field(
                "判定の厳しさ",
                "高いほど、名前がよく似ていないと「持っている」とみなしません（0.3〜0.95。ふつうは 0.60）。",
                &self.threshold,
                self.threshold_error.as_ref(),
            ))
    }

    fn playnite_section(&self, s: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        ui::section("Playnite")
            .child(ui::help(
                "Playnite のプラグインを使うときだけの設定です。表紙を取るときに、サークル・ジャンル・発売日・説明・背景の画像・シリーズ・評価・年齢区分・形式も取ります。送るのは作品の番号だけです。1 作品に 2 秒ほど、画像は 1 枚 0.5 MB ほどです。",
            ))
            .child(
                Checkbox::new("playnite-info")
                    .label("DLsite の作品の、Playnite に出す情報も取る")
                    .checked(s.playnite_info)
                    .on_click(cx.listener(|this, on: &bool, window, cx| this.set_playnite_info(*on, window, cx))),
            )
    }

    fn updates_section(&self, s: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        ui::section("更新")
            .child(ui::help(
                "Ludifolio を開いている間に、持っている作品を 1 つずつ DLsite に尋ね、手元より新しい更新があれば「更新」の画面と Playnite に出します。同じ作品は 7 日に 1 回です。送るのは作品の番号だけです。",
            ))
            .child(
                Checkbox::new("dlsite-news")
                    .label("DLsite の更新情報を自動で調べる")
                    .checked(s.dlsite_news)
                    .on_click(cx.listener(|this, on: &bool, window, cx| this.set_dlsite_news(*on, window, cx))),
            )
    }

    fn set_dlsite_news(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.save(
            move |_| SettingsPatch {
                dlsite_news: Some(on),
                ..Default::default()
            },
            "保存しました",
            &[],
            window,
            cx,
        );
    }

    fn saves_section(&self, s: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        ui::section("セーブ")
            .child(ui::help(
                "Ludifolio の「起動」か Playnite から遊んだ作品だけです。1 作品につき新しい 10 個を残し、自動で退避したものだけを古いほうから消します。200 MB を超えるセーブは退避しません。",
            ))
            .child(
                Checkbox::new("auto-saves")
                    .label("遊び終わったときに、セーブを自動で退避する")
                    .checked(s.auto_saves)
                    .on_click(cx.listener(|this, on: &bool, window, cx| this.set_auto_saves(*on, window, cx))),
            )
    }

    fn set_auto_saves(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.save(
            move |_| SettingsPatch {
                auto_saves: Some(on),
                ..Default::default()
            },
            "保存しました",
            &[],
            window,
            cx,
        );
    }

    fn set_playnite_info(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = if on {
            "保存しました。もう持っている作品の分は、ライブラリの「…」の「表紙を取る」を押すと取ります。"
        } else {
            "保存しました"
        };
        self.save(
            move |_| SettingsPatch {
                playnite_info: Some(on),
                ..Default::default()
            },
            text,
            &[],
            window,
            cx,
        );
    }

    fn version_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = ui::section("新しい版のお知らせ").child(ui::help(
            "GitHub に、出ている版を問い合わせるだけです。作品やフォルダのことは送りません。入れ替えは自動ではしません。",
        ));
        let Some(v) = self.version.clone() else {
            return card.child(ui::faint("読み込んでいます…"));
        };
        let allowed = v.allow == Some(true);
        card.child(
            Checkbox::new("version-check")
                .label("7 日に 1 回、新しい版が出ているか確かめる")
                .checked(allowed)
                .on_click(cx.listener(|this, on: &bool, window, cx| {
                    this.version_action(Some(if *on { Action::Allow } else { Action::Deny }), window, cx)
                })),
        )
        .child(model::version_summary(&v))
        .when_some(v.last_error.clone(), |d, e| d.child(ui::error_text(e)))
        .child(
            ui::buttons().child(
                Button::new("version-now")
                    .label(if self.version_busy {
                        "確かめています…"
                    } else {
                        "今すぐ確かめる"
                    })
                    .disabled(self.version_busy)
                    .on_click(cx.listener(|this, _, window, cx| this.version_action(None, window, cx))),
            ),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum NumKey {
    Depth,
    Threshold,
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let head = ui::page_head("設定", "変えると、すぐ保存します");
        let Some(s) = self.s.clone() else {
            return div()
                .flex()
                .flex_col()
                .gap_3()
                .child(head)
                .map(|d| match &self.load_error {
                    Some(e) => d.child(ui::error_text(e.clone())).child(
                        ui::buttons().child(
                            Button::new("reload")
                                .label("読み直す")
                                .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                        ),
                    ),
                    None => d.child(ui::faint("読み込んでいます…")),
                })
                .into_any_element();
        };
        let body = div().id("settings-body").flex_1().min_h_0().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .max_w(px(760.))
                .child(self.sources_section(&s, cx))
                .child(self.folder_section(&s))
                .child(self.game_dirs_section(&s, cx))
                .child(self.arrival_dirs_section(&s, cx))
                .child(self.judge_section())
                .child(self.updates_section(&s, cx))
                .child(self.saves_section(&s, cx))
                .child(self.playnite_section(&s, cx))
                .child(self.version_section(cx)),
        );
        // 知らせは、下までスクロールしなくても見えるように、画面の下に置いたままにする
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(head)
            .child(body)
            .when_some(self.status.clone(), |d, (text, ok)| d.child(ui::status_line(text, ok)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{ListKey, NumKey, SettingsPage, WHOLE};
    use crate::testkit::{act, api, open, read, temp_dir};
    use gpui_kit::component::select::SelectEvent;
    use gpui_kit::{Context, TestAppContext, Window};
    use ludifolio_app::settings::SettingsPatch;

    fn status(cx: &mut TestAppContext, page: &gpui_kit::Entity<SettingsPage>) -> Option<(String, bool)> {
        read(cx, page, |p| p.status.clone())
    }

    fn set_input(page: &mut SettingsPage, key: NumKey, text: &str, window: &mut Window, cx: &mut Context<SettingsPage>) {
        let input = match key {
            NumKey::Depth => &page.depth,
            NumKey::Threshold => &page.threshold,
        };
        input.update(cx, |st, cx| st.set_value(text.to_string(), window, cx));
    }

    #[gpui_kit::test]
    fn opens_with_settings_and_saves_a_changed_depth(cx: &mut TestAppContext) {
        let d = temp_dir("gui-settings-depth");
        let api = api(&d);
        let (w, page) = open(cx, |window, cx| SettingsPage::new(api.clone(), window, cx));
        let depth = read(cx, &page, |p| p.s.as_ref().expect("設定を読んだ").depth);
        // 欄には読んだ値が入る
        let shown = read(cx, &page, |p| p.depth.clone());
        assert_eq!(cx.read(|cx| shown.read(cx).value().to_string()), depth.to_string());

        // 範囲の外はエラーを出し、保存しない
        act(cx, w, &page, |p, window, cx| {
            set_input(p, NumKey::Depth, "9", window, cx);
            p.number_changed(NumKey::Depth, window, cx);
        });
        assert!(read(cx, &page, |p| p.depth_error.is_some()));
        assert_eq!(api.settings().unwrap().depth, depth);

        // 範囲の中の別の値は保存する
        let next = if depth == 2 { 3 } else { 2 };
        act(cx, w, &page, |p, window, cx| {
            set_input(p, NumKey::Depth, &next.to_string(), window, cx);
            p.number_changed(NumKey::Depth, window, cx);
        });
        assert!(read(cx, &page, |p| p.depth_error.is_none()));
        assert_eq!(read(cx, &page, |p| p.status.clone()), Some(("保存しました".to_string(), true)));
        assert_eq!(read(cx, &page, |p| p.s.as_ref().unwrap().depth), next);
        assert_eq!(api.settings().unwrap().depth, next);
    }

    #[gpui_kit::test]
    fn threshold_rejects_text_and_rewrites_the_saved_value(cx: &mut TestAppContext) {
        let d = temp_dir("gui-settings-threshold");
        let api = api(&d);
        let (w, page) = open(cx, |window, cx| SettingsPage::new(api.clone(), window, cx));
        let before = api.settings().unwrap().threshold;

        // 数でないものはエラー
        act(cx, w, &page, |p, window, cx| {
            set_input(p, NumKey::Threshold, "架空", window, cx);
            p.number_changed(NumKey::Threshold, window, cx);
        });
        assert!(read(cx, &page, |p| p.threshold_error.is_some()));
        assert_eq!(api.settings().unwrap().threshold, before);

        // 保存したら、欄は保存した値（小数 2 けた）に書き直す
        let next = if before == 0.5 { 0.7 } else { 0.5 };
        act(cx, w, &page, |p, window, cx| {
            set_input(p, NumKey::Threshold, &format!(" {next} "), window, cx);
            p.number_changed(NumKey::Threshold, window, cx);
        });
        assert!(read(cx, &page, |p| p.threshold_error.is_none()));
        assert_eq!(api.settings().unwrap().threshold, next);
        let shown = read(cx, &page, |p| p.threshold.clone());
        assert_eq!(cx.read(|cx| shown.read(cx).value().to_string()), format!("{next:.2}"));

        // 同じ値のまま欄を出ても、保存しない（知らせも出し直さない）
        act(cx, w, &page, |p, _, _| p.status = None);
        act(cx, w, &page, |p, window, cx| p.number_changed(NumKey::Threshold, window, cx));
        assert_eq!(status(cx, &page), None);
    }

    #[gpui_kit::test]
    fn game_dirs_add_typed_path_and_remove(cx: &mut TestAppContext) {
        let d = temp_dir("gui-settings-gamedirs");
        let api = api(&d);
        let (w, page) = open(cx, |window, cx| SettingsPage::new(api.clone(), window, cx));
        let dir = r"C:\架空\ゲーム";

        // 引用符つきで貼り付けても、外して足す。欄は空にする
        act(cx, w, &page, |p, window, cx| {
            p.game_dir.update(cx, |st, cx| st.set_value(format!("\"{dir}\""), window, cx));
            p.add_typed_game_dir(window, cx);
        });
        assert_eq!(status(cx, &page), Some(("足しました".to_string(), true)));
        assert!(api.settings().unwrap().game_dirs.iter().any(|g| g == dir));
        assert!(read(cx, &page, |p| p.s.as_ref().unwrap().game_dirs.iter().any(|g| g == dir)));
        let typed = read(cx, &page, |p| p.game_dir.clone());
        assert_eq!(cx.read(|cx| typed.read(cx).value().to_string()), "");

        // 空のまま「このパスを足す」を押しても、何もしない
        act(cx, w, &page, |p, _, _| p.status = None);
        act(cx, w, &page, |p, window, cx| p.add_typed_game_dir(window, cx));
        assert_eq!(status(cx, &page), None);

        // 外す
        act(cx, w, &page, |p, window, cx| {
            p.remove_path(ListKey::GameDirs, dir.to_string(), window, cx)
        });
        assert_eq!(status(cx, &page), Some(("外しました".to_string(), true)));
        assert!(!api.settings().unwrap().game_dirs.iter().any(|g| g == dir));

        // 断られた（フルパスでない）ときは、知らせを出すだけ。打ち込んだものは欄に残す
        act(cx, w, &page, |p, window, cx| {
            p.game_dir.update(cx, |st, cx| st.set_value(r"架空\ゲーム", window, cx));
            p.add_typed_game_dir(window, cx);
        });
        let (_, ok) = status(cx, &page).expect("知らせ");
        assert!(!ok);
        assert!(!api.settings().unwrap().game_dirs.iter().any(|g| g.contains("架空")));
        assert_eq!(cx.read(|cx| typed.read(cx).value().to_string()), r"架空\ゲーム");
    }

    #[gpui_kit::test]
    fn playnite_info_is_off_until_chosen(cx: &mut TestAppContext) {
        let d = temp_dir("gui-settings-playnite");
        let api = api(&d);
        let (w, page) = open(cx, |window, cx| SettingsPage::new(api.clone(), window, cx));
        assert!(!api.settings().unwrap().playnite_info);
        for on in [true, false] {
            act(cx, w, &page, |p, window, cx| p.set_playnite_info(on, window, cx));
            assert_eq!(api.settings().unwrap().playnite_info, on);
            assert_eq!(read(cx, &page, |p| p.s.as_ref().unwrap().playnite_info), on);
            assert!(status(cx, &page).is_some_and(|(_, ok)| ok));
        }
    }

    #[gpui_kit::test]
    fn dlsite_news_is_off_until_chosen(cx: &mut TestAppContext) {
        let d = temp_dir("gui-settings-news");
        let api = api(&d);
        let (w, page) = open(cx, |window, cx| SettingsPage::new(api.clone(), window, cx));
        assert!(!api.settings().unwrap().dlsite_news);
        for on in [true, false] {
            act(cx, w, &page, |p, window, cx| p.set_dlsite_news(on, window, cx));
            assert_eq!(api.settings().unwrap().dlsite_news, on);
        }
    }

    #[gpui_kit::test]
    fn bookmark_folder_is_listed_and_chosen(cx: &mut TestAppContext) {
        let d = temp_dir("gui-settings-folder");
        let bm = d.join("Bookmarks");
        std::fs::write(
            &bm,
            r#"{"roots":{"bookmark_bar":{"name":"ブックマーク バー","type":"folder","children":[{"name":"架空の棚","type":"folder","children":[]}]}}}"#,
        )
        .unwrap();
        let api = api(&d);
        api.update_settings(&SettingsPatch {
            sources: Some(vec![bm.to_string_lossy().into_owned()]),
            ..Default::default()
        })
        .unwrap();
        let (w, page) = open(cx, |window, cx| SettingsPage::new(api.clone(), window, cx));
        let shelf = "ブックマーク バー / 架空の棚";

        // 気になるリストのブックマークから、フォルダの一覧を読む
        let listed = read(cx, &page, |p| match &p.folders {
            Some((_, Ok(list))) => list.clone(),
            other => panic!("一覧を読めていない: {other:?}"),
        });
        assert!(listed.iter().any(|f| f == shelf), "{listed:?}");

        // 選ぶと保存する。「全体」を選ぶと空に戻す
        for (choice, saved) in [(shelf, shelf), (WHOLE, "")] {
            let select = read(cx, &page, |p| p.folder_select.clone().expect("選ぶ欄"));
            act(cx, w, &page, |_, _, cx| {
                select.update(cx, |_, cx| cx.emit(SelectEvent::Confirm(Some(choice.to_string()))));
            });
            assert_eq!(api.settings().unwrap().bookmark_folder, saved);
            assert_eq!(status(cx, &page), Some(("保存しました".to_string(), true)));
        }
    }
}
