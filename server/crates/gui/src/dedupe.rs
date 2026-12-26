// 「重なった作品」の画面：同じ作品のフォルダ・アーカイブが 2 つ以上あるものを片付ける（組の中で 1 つは必ず残す）。
// web 版との違い：
// - 確かめる欄（セーブをどうするか・ごみ箱が使えないものも消すか）は、画面の下（「消す」の帯の所）に出す
// - 知らせ（web のトーストと帯）は、画面の上に出す

use crate::api::Api;
use crate::dedupe_model::{self as m, Data, Group};
use crate::job::{self, Job, JobPage};
use crate::library_model::size_text;
use crate::saves::SavesPanel;
use crate::ui;
use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ludifolio_app::tools::DedupeDelete;
use std::collections::BTreeSet;

/// 一度に描く組の数（web の GROUP_LIMIT と同じ。残りは「続きを表示」で出す）
const GROUP_LIMIT: usize = 100;

/// 列の幅（消す・版・大きさ・セーブ・ごみ箱とフォルダ）
const CHECK_W: f32 = 36.;
const VER_W: f32 = 90.;
const SIZE_W: f32 = 80.;
const SAVES_W: f32 = 150.;
const END_W: f32 = 130.;

/// 確かめる欄のボタンで決めること
#[derive(Clone, Copy)]
enum Answer {
    /// セーブ：'copy'（退避して残すほうへ写す）か 'backup'（退避だけ）
    Saves(&'static str),
    /// ごみ箱が使えないものも消すか（セーブの決め方, 消すか）
    Hard(&'static str, bool),
    Cancel,
}

struct Asking {
    title: String,
    lines: Vec<String>,
    /// （ボタンの文字, 決めること, 先に選ぶボタンか）
    choices: Vec<(&'static str, Answer, bool)>,
    /// 消すもの（id）
    ids: Vec<String>,
    /// ids を選んだときの一覧の世代（確かめている間に一覧が変わったら、別のものを消さずに断る）
    generation: String,
}

/// 消したあとの知らせ
struct Notice {
    text: String,
    warn: bool,
    /// セーブの退避先（開くボタンを出す）
    backup_dir: String,
}

pub struct DedupePage {
    api: Api,
    data: Option<Data>,
    load_error: Option<String>,
    /// この番号の組だけを出す（ライブラリ・更新の画面から来たとき）
    code: String,
    /// 消すほうにチェックしたもの（id）
    marked: BTreeSet<String>,
    limit: usize,
    job: Option<Job>,
    asking: Option<Asking>,
    /// トーストに当たる知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
    notice: Option<Notice>,
    /// 「退避したセーブを戻す」の欄（開いているとき）
    saves: Option<Entity<SavesPanel>>,
}

impl JobPage for DedupePage {
    fn api(&self) -> &Api {
        &self.api
    }
    fn job(&mut self) -> &mut Option<Job> {
        &mut self.job
    }
}

impl DedupePage {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = DedupePage {
            api,
            data: None,
            load_error: None,
            code: String::new(),
            marked: BTreeSet::new(),
            limit: GROUP_LIMIT,
            job: None,
            asking: None,
            status: None,
            notice: None,
            saves: None,
        };
        page.load(window, cx);
        page
    }

    /// 画面を開く（code が空でなければ、その番号の組だけを出す）
    pub fn open(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        if code != self.code {
            self.limit = GROUP_LIMIT;
        }
        self.code = code;
        self.asking = None;
        self.load(window, cx);
    }

    // ---------- 読む ----------

    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_error = None;
        let api = self.api.clone();
        let code = self.code.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.dedupe(&code) }).await;
            let _ = this.update_in(cx, |this, _, cx| {
                match r {
                    Ok(v) => {
                        let d = Data::from_view(&v);
                        this.marked = d.initial_marked();
                        this.data = Some(d);
                    }
                    Err(e) => this.load_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 裏のスレッドで操作を呼ぶ。失敗したら知らせる
    fn post(&mut self, f: impl FnOnce(&Api) -> Result<(), String> + Send + 'static, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { f(&api) }).await;
            if let Err(e) = r {
                let _ = this.update(cx, |this, cx| {
                    this.status = Some((e, false));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 「退避したセーブを戻す」の欄を開く・閉じる（開くたびに一覧を読み直す）
    fn toggle_saves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saves = match self.saves.take() {
            Some(_) => None,
            None => {
                let api = self.api.clone();
                Some(cx.new(|cx| SavesPanel::new(api, None, window, cx)))
            }
        };
        cx.notify();
    }

    // ---------- 探す ----------

    fn collect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        self.asking = None;
        job::start_with(
            self,
            |api: &Api| api.start_dedupe_collect(),
            "重なった作品を探しています…",
            window,
            cx,
            |this, r, window, cx| {
                if let Err(e) = r {
                    this.status = Some((e, false));
                }
                this.load(window, cx);
            },
        );
    }

    // ---------- 消す ----------

    fn toggle(&mut self, g: usize, id: String, on: bool, cx: &mut Context<Self>) {
        if on {
            let ok = self
                .data
                .as_ref()
                .and_then(|d| d.groups.get(g))
                .is_some_and(|g| m::can_mark(g, &self.marked, &id));
            if !ok {
                self.status = Some((
                    "組の中で 1 つは残します。ほかのものを残したいときは、先にそちらのチェックを外してください。".into(),
                    false,
                ));
                cx.notify();
                return;
            }
            self.marked.insert(id);
        } else {
            self.marked.remove(&id);
        }
        cx.notify();
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.data.as_ref() else { return };
        let sel = d.selected(self.limit, &self.marked);
        if sel.is_empty() {
            return;
        }
        let (title, lines, saves) = m::delete_ask(&sel);
        // セーブのないときは、消すかやめるかだけ
        let choices = if saves {
            vec![
                ("セーブを写してから消す", Answer::Saves("copy"), true),
                ("セーブを退避だけして消す", Answer::Saves("backup"), false),
                ("やめる", Answer::Cancel, false),
            ]
        } else {
            vec![("選んだものを消す", Answer::Saves("copy"), true), ("やめる", Answer::Cancel, false)]
        };
        let ids = sel.iter().map(|it| it.id.clone()).collect();
        let generation = d.generation.clone();
        self.status = None;
        self.asking = Some(Asking {
            title,
            lines,
            choices,
            ids,
            generation,
        });
        cx.notify();
    }

    fn answer(&mut self, a: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asking) = self.asking.take() else { return };
        match a {
            Answer::Cancel => {}
            Answer::Saves(mode) => {
                let hard: Vec<String> = {
                    let Some(d) = self.data.as_ref() else { return };
                    let sel = d.selected(self.limit, &self.marked);
                    let sel: Vec<_> = sel.into_iter().filter(|it| asking.ids.contains(&it.id)).collect();
                    m::hard_lines(&sel)
                };
                if hard.is_empty() {
                    self.delete(asking, mode, true, window, cx);
                } else {
                    let n = asking.ids.iter().filter(|id| self.item_hard(id)).count();
                    self.asking = Some(Asking {
                        title: format!("次の {n} 件はごみ箱が使えない場所にあるので、消すと元に戻せません"),
                        lines: vec![hard.join("\n")],
                        choices: vec![
                            ("元に戻せないものも含めて消す", Answer::Hard(mode, true), false),
                            ("ごみ箱へ送れるものだけ消す", Answer::Hard(mode, false), true),
                            ("やめる", Answer::Cancel, false),
                        ],
                        ids: asking.ids,
                        generation: asking.generation,
                    });
                }
            }
            Answer::Hard(mode, hard) => self.delete(asking, mode, hard, window, cx),
        }
        cx.notify();
    }

    fn item_hard(&self, id: &str) -> bool {
        self.data
            .as_ref()
            .and_then(|d| d.groups.iter().flat_map(|g| g.items.iter()).find(|it| it.id == id))
            .is_some_and(|it| !it.can_recycle)
    }

    fn delete(&mut self, asking: Asking, mode: &'static str, hard: bool, window: &mut Window, cx: &mut Context<Self>) {
        let d = DedupeDelete {
            generation: asking.generation,
            deletes: asking.ids,
            hard,
            saves_backup_only: mode == "backup",
        };
        job::start_with(
            self,
            move |api: &Api| api.start_dedupe_delete(&d),
            "消しています…",
            window,
            cx,
            |this, r, window, cx| {
                match r {
                    Ok(r) => {
                        let (text, warn) = m::result_text(&r);
                        this.notice = Some(Notice {
                            text,
                            warn,
                            backup_dir: r.save_backup_dir,
                        });
                    }
                    Err(e) => this.status = Some((e, false)),
                }
                this.load(window, cx);
            },
        );
    }

    // ---------- 描く ----------

    fn collect_button(&self, id: &'static str, collected: bool, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .label(if collected { "探し直す" } else { "重なりを探す" })
            .when(!collected, |b| b.primary())
            .disabled(self.job.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.collect(window, cx)))
    }

    fn head(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let meta = if d.collected {
            format!("{} 組", d.groups.len())
        } else {
            String::new()
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::page_head("重なった作品", meta))
            .child(div().flex_1())
            .child(
                Button::new("saves")
                    .label(if self.saves.is_some() {
                        "退避したセーブを閉じる"
                    } else {
                        "退避したセーブを戻す…"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_saves(window, cx))),
            )
            // 始める前は、下の案内のほうに同じボタンがある
            .when(d.collected, |h| h.child(self.collect_button("collect", true, cx)))
    }

    fn intro(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::faint(if d.collected {
                "版の新しいほうを残すように選んであります。セーブは、消す前に退避します。"
            } else {
                "ゲームフォルダの中から、番号か作品名が同じ作品を探します。見つけただけでは消しません。"
            }))
            .when(!self.code.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(ui::faint(format!("{} の組だけを出しています。", self.code)))
                        .child(
                            Button::new("show-all")
                                .label("全部の組を出す")
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, window, cx| this.open(String::new(), window, cx))),
                        ),
                )
            })
    }

    fn notice_box(&self, cx: &mut Context<Self>) -> Option<Div> {
        let n = self.notice.as_ref()?;
        let dir = n.backup_dir.clone();
        let mut buttons = ui::buttons();
        if !dir.is_empty() {
            buttons = buttons.child(
                Button::new("open-backup")
                    .label("セーブの退避先を開く")
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let dir = dir.clone();
                        this.post(move |api| api.open_save_backups(&dir), window, cx)
                    })),
            );
        }
        buttons = buttons.child(
            Button::new("notice-close")
                .label("知らせを閉じる")
                .small()
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.notice = None;
                    cx.notify();
                })),
        );
        Some(ui::notice(n.text.clone(), n.warn).child(div().mt_1().child(buttons)))
    }

    fn table_head() -> Div {
        ui::table_head()
            .child(div().w(px(CHECK_W)).flex_none().child("消す"))
            .child(div().flex_1().child("場所"))
            .child(div().w(px(VER_W)).flex_none().child("版"))
            .child(div().w(px(SIZE_W)).flex_none().child("大きさ"))
            .child(div().w(px(SAVES_W)).flex_none().child("セーブ"))
            .child(div().w(px(END_W)).flex_none())
    }

    /// 組の 1 つ（ix0：画面の中で通しの番号の始まり。行とチェックの id に使う）。行を押すと、消すほうのチェックが切り替わる
    fn group_box(&self, gi: usize, g: &Group, ix0: usize, cx: &mut Context<Self>) -> Div {
        let now = Local::now().naive_local();
        let busy = self.job.is_some();
        let how = g.items.first().map(|it| it.how.clone()).unwrap_or_default();
        let mut out = div().flex().flex_col().child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .px_2()
                .pt_2()
                .pb_1()
                .border_b_1()
                .border_color(ui::border())
                .child(div().font_weight(FontWeight::BOLD).child(g.title()))
                .child(ui::faint(how)),
        );
        for (k, it) in g.items.iter().enumerate() {
            let marked = self.marked.contains(&it.id);
            let (id, id2) = (it.id.clone(), it.id.clone());
            let path = it.path.clone();
            let too_big = it.saves.as_ref().is_some_and(|s| s.too_big);
            // 長いパスは頭しか見えなくなるので、名前と、その上のフォルダを分けて出す
            let (parent, leaf) = m::split_path(&it.path);
            out = out.child(
                ui::click_row(("row", ix0 + k), marked)
                    .aria_label(leaf.clone())
                    .aria_selected(marked)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.job.is_none() {
                            this.toggle(gi, id2.clone(), !marked, cx);
                        }
                    }))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .py_2()
                    .border_b_1()
                    .border_color(ui::line())
                    .child(
                        ui::row_buttons(("chk-box", ix0 + k)).w(px(CHECK_W)).child(
                            Checkbox::new(("chk", ix0 + k))
                                .checked(marked)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, on: &bool, _, cx| this.toggle(gi, id.clone(), *on, cx))),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(leaf))
                            .child(ui::faint(parent).truncate()),
                    )
                    .child(div().w(px(VER_W)).flex_none().truncate().child(it.version.clone()))
                    .child(div().w(px(SIZE_W)).flex_none().child(size_text(it.size)))
                    .child(
                        div()
                            .w(px(SAVES_W))
                            .flex_none()
                            .when(too_big, |d| d.text_color(ui::warn()))
                            .child(m::save_cell(it.saves.as_ref(), now)),
                    )
                    .child(
                        div()
                            .w(px(END_W))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .when(!it.can_recycle, |d| d.child(ui::warn_tag("ごみ箱なし")))
                            .child(
                                ui::row_buttons(("folder-box", ix0 + k)).child(
                                    Button::new(("folder", ix0 + k))
                                        .icon(IconName::FolderOpen)
                                        .tooltip("場所を開く")
                                        .accessibility_label("場所を開く")
                                        .small()
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let path = path.clone();
                                            this.post(move |api| api.open_folder(&path), window, cx)
                                        })),
                                ),
                            ),
                    ),
            );
        }
        out
    }

    fn list(&self, d: &Data, cx: &mut Context<Self>) -> Div {
        let shown = d.groups.len().min(self.limit);
        let rest = d.groups.len() - shown;
        // 列の名前は、組ごとに繰り返さず、頭に 1 回だけ出す
        let mut list = div().flex().flex_col().gap_3().child(Self::table_head());
        let mut ix = 0;
        for (gi, g) in d.groups.iter().take(shown).enumerate() {
            list = list.child(self.group_box(gi, g, ix, cx));
            ix += g.items.len();
        }
        list.when(rest > 0, |l| {
            l.child(
                ui::buttons().child(
                    Button::new("more")
                        .label(format!("続きを表示（残り {rest} 組）"))
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.limit += GROUP_LIMIT;
                            cx.notify();
                        })),
                ),
            )
        })
    }

    /// 画面の下：確かめる欄か、「消す」の帯
    fn dock(&self, d: &Data, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(a) = &self.asking {
            let mut b = ui::buttons();
            for (i, &(label, ans, primary)) in a.choices.iter().enumerate() {
                b = b.child(
                    Button::new(("ask", i))
                        .label(label)
                        .small()
                        .when(primary, |b| b.primary())
                        .when(matches!(ans, Answer::Cancel), |b| b.ghost())
                        .disabled(self.job.is_some() && !matches!(ans, Answer::Cancel))
                        .on_click(cx.listener(move |this, _, window, cx| this.answer(ans, window, cx))),
                );
            }
            return Some(ui::confirm_box(a.title.clone(), &a.lines).child(b));
        }
        if !d.collected || d.groups.is_empty() {
            return None;
        }
        let sel = d.selected(self.limit, &self.marked);
        Some(
            ui::dock()
                .child(format!("空く容量 {}", size_text(m::freed(&sel))))
                .child(div().flex_1())
                .child(
                    Button::new("delete")
                        .label(format!("選んだ {} 件を消す…", sel.len()))
                        .primary()
                        .disabled(sel.is_empty() || self.job.is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_delete(cx))),
                ),
        )
    }
}

impl Render for DedupePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().flex().flex_col().gap_3();
        let Some(d) = self.data.as_ref() else {
            return root
                .child(ui::page_head("重なった作品", ""))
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
        let body = div()
            .id("dedupe-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.head(d, cx))
            .child(self.intro(d, cx))
            .children(self.job.as_ref().map(|j| job::bar(j, cx)))
            .when_some(self.status.clone(), |r, (t, ok)| r.child(ui::status_line(t, ok)))
            .children(self.notice_box(cx))
            .children(self.saves.clone().map(|p| ui::panel().child(p)))
            .map(|r| {
                if !d.collected {
                    r.child(ui::buttons().child(self.collect_button("collect-empty", false, cx)))
                } else if d.groups.is_empty() {
                    let msg = if self.code.is_empty() {
                        "重なっている作品はありません。".to_string()
                    } else {
                        format!("{} の重なりはありません（「探し直す」で新しく探せます）。", self.code)
                    };
                    r.child(div().py_4().child(ui::help(msg)))
                } else {
                    r.child(self.list(d, cx))
                }
            });
        root.child(body).children(self.dock(d, cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{Answer, DedupePage};
    use crate::testkit::{act, api_with, open, read, temp_dir, wait_until};
    use gpui_kit::base::Root;
    use gpui_kit::{Entity, TestAppContext, WindowHandle};
    use ludifolio_app::settings::SettingsPatch;
    use std::path::{Path, PathBuf};

    /// 古い版（はじめから消すほうに選ばれる。セーブあり）
    const OLD: &str = "架空の冒険2 v1.02 [RJ01000030]";
    /// 新しい版（残すほう）
    const NEW: &str = "架空の冒険2 v1.10 [RJ01000030]";
    /// 別の作品の組（2 つ）
    const OTHER1: &str = "別の作品 [RJ01000031]";
    const OTHER2: &str = "別の作品 v2 [RJ01000031]";

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// 架空の作品のゲームフォルダを用意して、重なった作品の画面を開く（ごみ箱は使わない）。
    /// 答えは（ゲームフォルダ, 窓, 画面）
    fn page_with_games(cx: &mut TestAppContext, name: &str, names: &[&str]) -> (PathBuf, WindowHandle<Root>, Entity<DedupePage>) {
        let t = temp_dir(name);
        let games = t.join("ゲーム");
        for n in names {
            write(&games.join(n).join("Game.exe"), "x");
        }
        write(&games.join(OLD).join("www").join("save").join("file1.rpgsave"), "old-save");
        let data = t.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let api = api_with(&data, |a| a.no_recycle = true);
        api.update_settings(&SettingsPatch {
            game_dirs: Some(vec![games.to_string_lossy().into_owned()]),
            ..Default::default()
        })
        .unwrap();
        let (w, page) = open(cx, |window, cx| DedupePage::new(api.clone(), window, cx));
        (games, w, page)
    }

    /// 「重なりを探す」を押し、探し終えて読み直すまで待つ
    fn collect(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<DedupePage>) {
        act(cx, w, page, |p, window, cx| p.collect(window, cx));
        wait_until(cx, page, |p| p.job.is_none() && p.data.as_ref().is_some_and(|d| d.collected));
    }

    /// 組の鍵の並び
    fn keys(cx: &mut TestAppContext, page: &Entity<DedupePage>) -> Vec<String> {
        read(cx, page, |p| {
            p.data.as_ref().unwrap().groups.iter().map(|g| g.key.clone()).collect()
        })
    }

    /// パスがその名前で終わるものの（組の番号, id）
    fn item(cx: &mut TestAppContext, page: &Entity<DedupePage>, name: &str) -> (usize, String) {
        read(cx, page, |p| {
            p.data
                .as_ref()
                .unwrap()
                .groups
                .iter()
                .enumerate()
                .find_map(|(gi, g)| {
                    g.items
                        .iter()
                        .find(|it| it.path.trim_end_matches(['\\', '/']).ends_with(name))
                        .map(|it| (gi, it.id.clone()))
                })
                .unwrap()
        })
    }

    fn marked(cx: &mut TestAppContext, page: &Entity<DedupePage>) -> Vec<String> {
        read(cx, page, |p| p.marked.iter().cloned().collect())
    }

    fn asking(cx: &mut TestAppContext, page: &Entity<DedupePage>) -> Option<(String, Vec<&'static str>)> {
        read(cx, page, |p| {
            p.asking
                .as_ref()
                .map(|a| (a.title.clone(), a.choices.iter().map(|c| c.0).collect()))
        })
    }

    fn answer(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<DedupePage>, a: Answer) {
        act(cx, w, page, |p, window, cx| p.answer(a, window, cx));
    }

    #[gpui_kit::test]
    fn collect_marks_older_and_keeps_one(cx: &mut TestAppContext) {
        let (_games, w, page) = page_with_games(cx, "gui-dedupe-mark", &[OLD, NEW, OTHER1]);
        // It: 開いた直後は、まだ探していない
        assert!(read(cx, &page, |p| !p.data.as_ref().unwrap().collected));

        // It: 探すと組ができ、古い版がはじめから消すほうに選ばれる
        collect(cx, w, &page);
        assert_eq!(keys(cx, &page).len(), 1);
        let (g, old) = item(cx, &page, OLD);
        let (_, new) = item(cx, &page, NEW);
        assert_eq!(marked(cx, &page), vec![old.clone()]);

        // It: 組の全部にはチェックを付けられず、理由を出す
        act(cx, w, &page, |p, _, cx| p.toggle(g, new.clone(), true, cx));
        let status = read(cx, &page, |p| p.status.clone()).unwrap();
        assert!(status.0.starts_with("組の中で 1 つは残します"), "{status:?}");
        assert!(!status.1);
        assert_eq!(marked(cx, &page), vec![old.clone()]);

        // It: チェックを付け替えられる
        act(cx, w, &page, |p, _, cx| p.toggle(g, old.clone(), false, cx));
        act(cx, w, &page, |p, _, cx| p.toggle(g, new.clone(), true, cx));
        assert_eq!(marked(cx, &page), vec![new.clone()]);

        // It: チェックが 1 つもなければ、確かめる欄は出ない
        act(cx, w, &page, |p, _, cx| p.toggle(g, new.clone(), false, cx));
        act(cx, w, &page, |p, _, cx| p.confirm_delete(cx));
        assert!(asking(cx, &page).is_none());
    }

    #[gpui_kit::test]
    fn open_with_code_shows_only_that_group(cx: &mut TestAppContext) {
        let (_games, w, page) = page_with_games(cx, "gui-dedupe-code", &[OLD, NEW, OTHER1, OTHER2]);
        collect(cx, w, &page);
        assert_eq!(keys(cx, &page).len(), 2);

        // It: 番号を付けて開くと、その番号の組だけを出す
        act(cx, w, &page, |p, window, cx| p.open("RJ01000031".into(), window, cx));
        assert_eq!(read(cx, &page, |p| p.code.clone()), "RJ01000031");
        assert_eq!(keys(cx, &page).len(), 1);
        item(cx, &page, OTHER1);

        // It: 重なりのない番号なら、組は出ない
        act(cx, w, &page, |p, window, cx| p.open("RJ01999999".into(), window, cx));
        assert!(keys(cx, &page).is_empty());

        // It: 「全部の組を出す」で、全部の組に戻る
        act(cx, w, &page, |p, window, cx| p.open(String::new(), window, cx));
        assert_eq!(keys(cx, &page).len(), 2);
    }

    #[gpui_kit::test]
    fn delete_after_asking_about_saves(cx: &mut TestAppContext) {
        let (games, w, page) = page_with_games(cx, "gui-dedupe-delete", &[OLD, NEW]);
        collect(cx, w, &page);

        // It: セーブのあるものを消すときは、セーブをどうするかを確かめる
        act(cx, w, &page, |p, _, cx| p.confirm_delete(cx));
        let (title, choices) = asking(cx, &page).unwrap();
        assert!(title.starts_with("1 件を消します"), "{title}");
        assert_eq!(choices, vec!["セーブを写してから消す", "セーブを退避だけして消す", "やめる"]);

        // It: 「やめる」なら、何も消さない
        answer(cx, w, &page, Answer::Cancel);
        assert!(asking(cx, &page).is_none());
        assert!(games.join(OLD).exists());

        // It: ごみ箱が使えないもの（ネットワークのドライブなど）は、もう一度確かめる。
        // 一時フォルダはごみ箱が使えるので、画面が読んだ中身だけを書き換えて代える
        act(cx, w, &page, |p, _, _| {
            for it in p.data.as_mut().unwrap().groups.iter_mut().flat_map(|g| g.items.iter_mut()) {
                it.can_recycle = false;
            }
        });
        act(cx, w, &page, |p, _, cx| p.confirm_delete(cx));
        answer(cx, w, &page, Answer::Saves("copy"));
        let (title, choices) = asking(cx, &page).unwrap();
        assert!(title.starts_with("次の 1 件はごみ箱が使えない場所にある"), "{title}");
        assert_eq!(
            choices,
            vec!["元に戻せないものも含めて消す", "ごみ箱へ送れるものだけ消す", "やめる"]
        );
        let lines = read(cx, &page, |p| p.asking.as_ref().unwrap().lines.join("\n"));
        assert!(lines.contains(OLD), "{lines}");
        answer(cx, w, &page, Answer::Cancel);
        assert!(asking(cx, &page).is_none());
        assert!(games.join(OLD).exists());

        // It: 「セーブを写してから消す」なら、セーブを退避して残すほうへ写してから消す（ごみ箱は使わない）
        act(cx, w, &page, |p, window, cx| p.load(window, cx));
        act(cx, w, &page, |p, _, cx| p.confirm_delete(cx));
        answer(cx, w, &page, Answer::Saves("copy"));
        wait_until(cx, &page, |p| p.job.is_none() && p.notice.is_some());
        let (text, warn, dir) = read(cx, &page, |p| {
            let n = p.notice.as_ref().unwrap();
            (n.text.clone(), n.warn, n.backup_dir.clone())
        });
        assert!(text.starts_with("1 件を消しました"), "{text}");
        assert!(!warn, "{text}");
        assert!(!dir.is_empty());
        assert!(!games.join(OLD).exists());
        assert!(games.join(NEW).join("www").join("save").join("file1.rpgsave").exists());

        // It: 消したあとは読み直し、組はなくなる
        assert!(keys(cx, &page).is_empty());
    }

    #[gpui_kit::test]
    fn delete_is_refused_when_the_list_changed_while_asking(cx: &mut TestAppContext) {
        let (games, w, page) = page_with_games(cx, "gui-dedupe-stale", &[OLD, NEW]);
        collect(cx, w, &page);
        act(cx, w, &page, |p, _, cx| p.confirm_delete(cx));

        // It: 確かめている間に一覧が変わったら（世代が変わる）、id が同じでも消さずに知らせる
        let before = read(cx, &page, |p| p.data.as_ref().unwrap().generation.clone());
        let moved = [(games.join(OLD), games.join("動かした先"))].map(|(a, b)| {
            std::fs::rename(&a, &b).unwrap();
            (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned())
        });
        act(cx, w, &page, |p, window, cx| {
            ludifolio_app::tools::follow_in_dedupe(p.api.app(), &moved);
            p.load(window, cx);
        });
        wait_until(cx, &page, |p| p.data.as_ref().unwrap().generation != before);
        answer(cx, w, &page, Answer::Saves("copy"));
        wait_until(cx, &page, |p| p.job.is_none() && p.status.is_some());
        let (text, ok) = read(cx, &page, |p| p.status.clone()).unwrap();
        assert!(!ok && text.contains("一覧が古くなっています"), "{text}");
        assert!(games.join("動かした先").exists());
    }

    #[gpui_kit::test]
    fn delete_with_backup_only_does_not_copy_saves(cx: &mut TestAppContext) {
        let (games, w, page) = page_with_games(cx, "gui-dedupe-backup", &[OLD, NEW]);
        collect(cx, w, &page);

        // It: 「セーブを退避だけして消す」なら、セーブは退避するが、残すほうへは写さない
        act(cx, w, &page, |p, _, cx| p.confirm_delete(cx));
        answer(cx, w, &page, Answer::Saves("backup"));
        wait_until(cx, &page, |p| p.job.is_none() && p.notice.is_some());
        let (text, dir) = read(cx, &page, |p| {
            let n = p.notice.as_ref().unwrap();
            (n.text.clone(), n.backup_dir.clone())
        });
        assert!(text.starts_with("1 件を消しました"), "{text}");
        assert!(!text.contains("写しました"), "{text}");
        assert!(!dir.is_empty());
        assert!(!games.join(OLD).exists());
        assert!(!games.join(NEW).join("www").exists());
    }
}
