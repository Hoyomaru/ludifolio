// 「更新」の画面：持っている作品のうち、AS に手元より新しい版があるものと、日付から見てあるかもしれないもの。
// AS で調べる・結果が届くのを待つ・TSV を読み込む・フォルダ名の版を直す／戻す・新しい版を取り込む。
// web 版との違い：
// - AS のページは Edge で開く（この画面はブラウザではないので。AS Patch Finder は Edge の拡張機能）
// - TSV は選ぶ窓で選ぶ
// - 知らせ（web のトーストと帯）は、画面の上に並べて出す
// - 一覧は全部描く（「残りも表示」はない。新しい版がある作品は多くても数百）
// 描く部分（上の帯・知らせ・表・版を直す欄・取り込む欄）は view.rs にある。

mod view;

use crate::api::{Api, open_in_edge};
use crate::arrivals::Replace;
use crate::job::{self, CANCELLED, Job, JobPage};
use crate::library::Navigate;
use crate::library_model::{safe_url, ver_text, when_text};
use crate::updates_model::{self as m, Data, Old, Row};
use chrono::Local;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use ludifolio_app::import::{ImportChoice, NewVersion, NewVersionPreview, Password};
use ludifolio_app::shell::FileKind;
use ludifolio_app::updates::NamePreview;
use std::time::Duration;

/// AS で調べている途中に、結果が届いたかを見に行く間（web と同じ）
const POLL: Duration = Duration::from_secs(5);
/// 版を打ち込んでから下見するまでの間（web と同じ）
const PREVIEW_WAIT: Duration = Duration::from_millis(300);

/// 開いた行の下に出す欄
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// 場所・版・リンク
    Detail,
    /// フォルダ名の版を書き換える
    Edit,
    /// 新しい版を取り込む
    Import,
}

/// 新しい版を取り込む欄で選んだもの
struct Imp {
    /// アーカイブか、展開したフォルダ（空：まだ選んでいない）
    source: String,
    old: Old,
    /// うまくいったら、落としたアーカイブをごみ箱へ送る
    archive_recycle: bool,
    /// 古い版を消すと元に戻せないことを確かめた
    hard: bool,
}

impl Imp {
    fn new() -> Imp {
        Imp {
            source: String::new(),
            old: Old::Recycle,
            archive_recycle: false,
            hard: false,
        }
    }
}

/// 入れ替える作品（ライブラリの作品）の場所と名前
struct Target {
    path: String,
    name: String,
}

enum Shown {
    /// 下見できない理由（版が空など）
    Hint(String),
    Error(String),
    /// サーバーの下見の答え
    Ok(Answer),
}

/// 下見の答え（版を書き換える・新しい版を取り込む）
enum Answer {
    Rename(NamePreview),
    Import(NewVersionPreview),
}

/// 下見の結果。key（下見した版・選んだもの）が今と違えば、決めるボタンは押せない
struct Preview {
    key: String,
    shown: Shown,
}

/// 新しい版を取り込んだあとの知らせ
struct Imported {
    lines: Vec<String>,
    warn: bool,
    new_path: String,
    backup_dir: String,
}

pub struct UpdatesPage {
    api: Api,
    data: Option<Data>,
    load_error: Option<String>,
    /// 絞り込んで並べた行（data.rows の番号）
    rows: Vec<usize>,
    /// 日付の差が小さく、同じ版らしいものも並べる
    show_near: bool,
    search: Entity<InputState>,
    /// 版の欄（書き換える欄と取り込む欄で使う）
    version: Entity<InputState>,
    /// アーカイブのパスワードの欄（取り込む欄を開くたびに空にする。保存しない）
    password: Entity<InputState>,
    /// 開いている行の code と、その下に出す欄
    open: Option<String>,
    /// ライブラリの「届いたもの」から来たときの、入れ替える作品（一覧にない作品のこともあるので、一覧の上に欄を出す）
    target: Option<Target>,
    mode: Mode,
    imp: Imp,
    /// 下見の番号（打ち込むたびに増やし、古い下見の答えを捨てる）
    seq: u64,
    preview: Option<Preview>,
    /// 名前を変える・取り込むで失敗したときの文（開いた欄の中に出す）
    row_error: Option<String>,
    renaming: bool,
    job: Option<Job>,
    /// トーストに当たる知らせ（文, うまくいったか）
    status: Option<(String, bool)>,
    /// AS の結果を待っている・届いた・調べ終わった、の帯
    waiting: Option<String>,
    /// AS のページ（Edge で開けなかったとき、もう一度開くため）
    as_url: Option<String>,
    imported: Option<Imported>,
    polling: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Navigate> for UpdatesPage {}

impl JobPage for UpdatesPage {
    fn api(&self) -> &Api {
        &self.api
    }
    fn job(&mut self) -> &mut Option<Job> {
        &mut self.job
    }
}

/// 下見の答えから：古い版をごみ箱へ送れないのに、送る（消す）を選んでいる
fn need_hard(p: &Answer, old: Old) -> bool {
    matches!(p, Answer::Import(p) if old == Old::Recycle && !p.old_can_recycle)
}

impl UpdatesPage {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("作品名・RJ 番号・フォルダ名で絞り込む"));
        let version = cx.new(|cx| InputState::new(window, cx).placeholder("v1.10 / 2023-11-13 など"));
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("付いているときだけ"));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.refresh_rows(cx);
                }
            }),
            cx.subscribe_in(&version, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => this.schedule_preview(true, window, cx),
                InputEvent::PressEnter { .. } if this.mode == Mode::Edit => this.rename(window, cx),
                _ => {}
            }),
        ];
        let mut page = UpdatesPage {
            api,
            data: None,
            load_error: None,
            rows: Vec::new(),
            show_near: false,
            search,
            version,
            password,
            open: None,
            target: None,
            mode: Mode::Detail,
            imp: Imp::new(),
            seq: 0,
            preview: None,
            row_error: None,
            renaming: false,
            job: None,
            status: None,
            waiting: None,
            as_url: None,
            imported: None,
            polling: false,
            _subs: subs,
        };
        page.load(window, cx);
        page
    }

    // ---------- 読む ----------

    /// 読み直す（画面を開いたとき・変えたあと）
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_error = None;
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.updates() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(v) => {
                        this.set_data(Data::from_view(&v), cx);
                        // AS で調べている途中なら（別の画面から戻ってきたときも）、届くのを待ち続ける
                        this.poll(window, cx);
                    }
                    Err(e) => this.load_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_data(&mut self, d: Data, cx: &mut Context<Self>) {
        // 開いていた行がなくなったら閉じる
        if let Some(code) = &self.open
            && !d.rows.iter().any(|r| r.code == *code)
        {
            self.close_row();
        }
        self.data = Some(d);
        self.refresh_rows(cx);
    }

    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let text = self.search.read(cx).value().to_string();
        self.rows = m::shown_rows(&d.rows, &text, self.show_near);
        cx.notify();
    }

    fn row(&self, code: &str) -> Option<&Row> {
        self.data.as_ref()?.rows.iter().find(|r| r.code == code)
    }

    /// 調べている途中は、結果が届くのを待つ。サーバーが「調べ終わった」と言うまで続ける（サーバーは 24 時間で途中扱いをやめる）。
    /// 版を入れている・取り込みを選んでいる途中は、描き直さずに次に回す
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.polling || !self.data.as_ref().is_some_and(|d| d.checking) {
            return;
        }
        self.polling = true;
        let mut last = self.data.as_ref().and_then(|d| d.received_at);
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok(busy) = this.update(cx, |this, _| this.mode != Mode::Detail) else {
                    break;
                };
                if busy {
                    continue;
                }
                let a = api.clone();
                let Ok(v) = cx.background_executor().spawn(async move { a.updates() }).await else {
                    continue;
                };
                let d = Data::from_view(&v);
                let changed = d.received_at.is_some() && d.received_at != last;
                if changed {
                    last = d.received_at;
                }
                let stop = this.update(cx, |this, cx| {
                    let now = Local::now().naive_local();
                    let checking = d.checking;
                    if !checking {
                        this.polling = false;
                        this.waiting = d
                            .done
                            .then(|| format!("調べ終わりました（{}）。{}", when_text(d.done_at, now), m::found_text(&d)));
                    } else if changed {
                        this.waiting = Some(format!(
                            "AS から結果が届きました（{}）。検索が続いている間は、届くたびに新しくなります。",
                            when_text(d.received_at, now)
                        ));
                    }
                    if changed || !checking {
                        this.set_data(d, cx);
                    }
                    !checking
                });
                if !matches!(stop, Ok(false)) {
                    break;
                }
            }
        })
        .detach();
    }

    // ---------- AS で調べる・TSV ----------

    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        job::start_with(
            self,
            |api: &Api| api.start_check(),
            "ゲームフォルダを調べています…",
            window,
            cx,
            |this, r, window, cx| {
                match r {
                    Ok(v) => {
                        let head = m::handed_text(&v);
                        this.as_url = safe_url(&v.url);
                        if let Some(url) = this.as_url.clone()
                            && !this.api.app().args.no_browser
                        {
                            open_in_edge(url);
                        }
                        this.waiting = Some(format!(
                            "{head}\nEdge で開いた AS のページで「開始」を押してください。検索が進むと、結果がここに届きます。"
                        ));
                    }
                    Err(e) => this.status = Some((e, false)),
                }
                this.load(window, cx);
            },
        );
    }

    /// AS から直接届かなかったときに、AS Patch Finder で保存した結果（TSV）を読み込む
    fn read_tsv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let picked = api.pick_file("AS Patch Finder で保存した結果（TSV）を選ぶ", FileKind::Any)?;
                    let Some(path) = picked.as_deref().filter(|p| !p.is_empty()) else {
                        return Ok(None);
                    };
                    let bytes = std::fs::read(path).map_err(|e| format!("読めません: {e}"))?;
                    let text = String::from_utf8_lossy(&bytes);
                    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                    let count = api.import_tsv(text)?;
                    let name = std::path::Path::new(path)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    Ok::<_, String>(Some((name, count)))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(Some((name, n))) => {
                        this.status = Some((format!("{name} を読み込みました（{n} 作品）。"), true));
                        this.load(window, cx);
                    }
                    Ok(None) => {}
                    Err(e) => this.status = Some((e, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- 行を開く ----------

    fn close_row(&mut self) {
        self.open = None;
        self.target = None;
        self.mode = Mode::Detail;
        self.preview = None;
        self.row_error = None;
        self.seq += 1;
    }

    fn toggle(&mut self, code: String, cx: &mut Context<Self>) {
        let was = self.open.as_deref() == Some(code.as_str());
        self.close_row();
        if !was {
            self.open = Some(code);
        }
        cx.notify();
    }

    fn open_mode(&mut self, code: String, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let suggested = self.row(&code).map(|r| r.suggested.clone()).unwrap_or_default();
        self.close_row();
        self.open = Some(code);
        self.mode = mode;
        self.imp = Imp::new();
        self.password.update(cx, |st, cx| st.set_value("", window, cx));
        self.version.update(cx, |st, cx| {
            st.set_value(suggested, window, cx);
            st.focus(window, cx);
        });
        self.schedule_preview(false, window, cx);
    }

    /// ライブラリの「届いたもの」から：入れ替える作品とアーカイブを入れて、取り込む欄を開く（まだ取り込まない）
    pub fn open_import(&mut self, r: &Replace, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.is_some() {
            self.status = Some((job::BUSY.into(), false));
            cx.notify();
            return;
        }
        // 名前から版がわからなければ、AS の最新の版（一覧にあれば）を入れておく
        let version = if r.version.is_empty() {
            let rows = self.data.as_ref().map(|d| d.rows.as_slice()).unwrap_or_default();
            rows.iter()
                .find(|x| x.path == r.path)
                .map(|x| x.suggested.clone())
                .unwrap_or_default()
        } else {
            ver_text(&r.version)
        };
        self.close_row();
        self.status = None;
        self.imported = None;
        self.target = Some(Target {
            path: r.path.clone(),
            name: r.name.clone(),
        });
        self.mode = Mode::Import;
        self.imp = Imp::new();
        self.imp.source = r.source.clone();
        self.password.update(cx, |st, cx| st.set_value("", window, cx));
        self.version.update(cx, |st, cx| st.set_value(version, window, cx));
        self.schedule_preview(false, window, cx);
    }

    /// 取り込む欄で選んだもの（作品がなければ None）
    fn new_version(&self, cx: &App) -> Option<NewVersion> {
        let (code, path) = match &self.target {
            Some(t) => (String::new(), t.path.clone()),
            None => (self.open.clone()?, String::new()),
        };
        Some(NewVersion {
            code,
            path,
            source: self.imp.source.clone(),
            version: self.version.read(cx).value().to_string(),
        })
    }

    // ---------- 下見 ----------

    /// 今の選び方の key（下見した選び方と比べる）
    fn preview_key(&self, cx: &App) -> String {
        let version = self.version.read(cx).value().to_string();
        match self.mode {
            Mode::Import => format!("{}\n{version}", self.imp.source),
            _ => version,
        }
    }

    /// 下見し直す（wait：打ち込んでいる途中なら、少し待ってから）。下見が済むまで、決めるボタンは押せない
    fn schedule_preview(&mut self, wait: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.seq += 1;
        let seq = self.seq;
        self.preview = None;
        self.row_error = None;
        cx.notify();
        let Some(nv) = self.new_version(cx) else { return };
        let (code, version) = (nv.code.clone(), nv.version.clone());
        let key = self.preview_key(cx);
        let import = match self.mode {
            Mode::Detail => return,
            Mode::Edit => None,
            Mode::Import if self.imp.source.is_empty() => return,
            Mode::Import => Some(nv),
        };
        if version.trim().is_empty() {
            self.preview = Some(Preview {
                key,
                shown: Shown::Hint("新しい版を入れてください。".into()),
            });
            return;
        }
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            if wait {
                cx.background_executor().timer(PREVIEW_WAIT).await;
                if this.update(cx, |this, _| this.seq != seq).unwrap_or(true) {
                    return;
                }
            }
            let r = cx
                .background_executor()
                .spawn(async move {
                    match import {
                        Some(nv) => api.preview_new_version(&nv).map(Answer::Import),
                        None => api.preview_rename(&code, &version).map(Answer::Rename),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.seq != seq {
                    return;
                }
                if let Ok(p) = &r
                    && !need_hard(p, this.imp.old)
                {
                    this.imp.hard = false;
                }
                this.preview = Some(Preview {
                    key,
                    shown: match r {
                        Ok(v) => Shown::Ok(v),
                        Err(e) => Shown::Error(e),
                    },
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// 下見が今の選び方で済んでいて、決めてよいか
    fn ready(&self, cx: &App) -> Option<&Answer> {
        let p = self.preview.as_ref().filter(|p| p.key == self.preview_key(cx))?;
        let Shown::Ok(v) = &p.shown else { return None };
        (self.mode != Mode::Import || !need_hard(v, self.imp.old) || self.imp.hard).then_some(v)
    }

    // ---------- 版を直す・戻す ----------

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming || self.mode != Mode::Edit {
            return;
        }
        // 下見した版と今の欄が違えば、名前は変えずに下見し直す
        if self.ready(cx).is_none() {
            self.schedule_preview(false, window, cx);
            return;
        }
        let Some(code) = self.open.clone() else { return };
        let version = self.version.read(cx).value().to_string();
        self.renaming = true;
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move { api.rename_version(&code, &version) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.renaming = false;
                match r {
                    Ok(v) => {
                        this.mode = Mode::Detail;
                        this.preview = None;
                        this.status = Some(m::with_notes(format!("名前を変えました：{}", v.new_name), &v.notes));
                        this.load(window, cx);
                    }
                    Err(e) => this.row_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn undo(&mut self, log: String, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.undo_rename(&log) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.status = Some(match r {
                    Ok(v) if v.done > 0 => m::with_notes("名前を元に戻しました。".into(), &v.notes),
                    Ok(v) => {
                        let why: Vec<String> = v.skipped.into_iter().map(|s| s.reason).collect();
                        let why = if why.is_empty() {
                            "理由が分かりません".into()
                        } else {
                            why.join("、")
                        };
                        (format!("戻せませんでした：{why}"), false)
                    }
                    Err(e) => (e, false),
                });
                this.load(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 日付から見て「新しい版かも」と出た作品を、同じ版だと確かめたことにする（on が偽なら取り消す）
    fn mark_same(&mut self, code: String, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { api.mark_same(&code, on) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.status = r.err().map(|e| (e, false));
                this.load(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- 新しい版を取り込む ----------

    fn pick_source(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    if folder {
                        api.pick_folder("新しい版を展開したフォルダを選ぶ")
                    } else {
                        api.pick_file("新しい版のアーカイブを選ぶ", FileKind::Archive)
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(v) => {
                        if let Some(p) = v.filter(|p| !p.is_empty()) {
                            this.imp.source = p;
                            this.schedule_preview(false, window, cx);
                        }
                    }
                    Err(e) => this.row_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_old(&mut self, old: Old, cx: &mut Context<Self>) {
        self.imp.old = old;
        if let Some(Preview { shown: Shown::Ok(p), .. }) = &self.preview
            && !need_hard(p, old)
        {
            self.imp.hard = false;
        }
        cx.notify();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ready(cx).is_none() {
            self.schedule_preview(false, window, cx);
            return;
        }
        let Some(nv) = self.new_version(cx) else { return };
        let choice = ImportChoice {
            recycle_old: self.imp.old == Old::Recycle,
            recycle_archive: self.imp.archive_recycle,
            hard: self.imp.hard,
            password: Password::new(&self.password.read(cx).value()),
        };
        self.row_error = None;
        self.status = None;
        job::start_with(
            self,
            move |api: &Api| api.start_new_version(&nv, choice),
            "新しい版を取り込んでいます…",
            window,
            cx,
            |this, r, window, cx| match r {
                Ok(res) => {
                    this.imported = Some(Imported {
                        lines: m::import_result_lines(&res),
                        warn: !res.notes.is_empty(),
                        new_path: res.new_path,
                        backup_dir: res.save_backup_dir,
                    });
                    this.mode = Mode::Detail;
                    this.target = None;
                    this.preview = None;
                    this.load(window, cx);
                }
                Err(e) if e == CANCELLED => this.status = Some(("やめました。古い版はそのままです。".into(), true)),
                Err(e) => this.row_error = Some(e),
            },
        );
    }

    // ---------- フォルダを開く ----------

    /// 開くだけの操作（失敗したときだけ知らせる）
    fn open_quiet(&mut self, open: impl FnOnce(&Api) -> Result<(), String> + Send + 'static, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx.background_executor().spawn(async move { open(&api) }).await;
            if let Err(e) = r {
                let _ = this.update(cx, |this, cx| {
                    this.status = Some((e, false));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_quiet(move |api| api.open_folder(&path), window, cx);
    }
}

#[cfg(test)]
mod tests {
    // use super::* にしない（gpui_kit::* の test が、標準の #[test] を上書きしてしまう）
    use super::{Answer, Mode, Shown, UpdatesPage, m};
    use crate::api::Api;
    use crate::arrivals::Replace;
    use crate::testkit::{act, api, open, read, temp_dir, wait_until};
    use crate::updates_model::Old;
    use gpui_kit::base::Root;
    use gpui_kit::{Entity, TestAppContext, WindowHandle};
    use ludifolio_app::settings::SettingsPatch;
    use std::path::{Path, PathBuf};

    const BRAVE: &str = "架空の冒険4 v1.02 [RJ01000090]";
    const BRAVE_CODE: &str = "RJ01000090";
    const SEA: &str = "架空の海 v2.0 [RJ01000091]";
    const SEA_CODE: &str = "RJ01000091";

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// AS Patch Finder で保存した結果（TSV）。どちらの作品も、手元より新しい版がある
    fn tsv() -> String {
        let head =
            "作品コード\t種類\t見つけ方\t最新\tバージョン\tパッチ/翻訳\t新着/更新\tURL\tタイトル\t印\tリスト\t手元の版\t手元と比べて";
        let row = |code: &str, ver: &str, local: &str| {
            format!(
                "{code}\tスレッド\tコード\t★\t{ver}\t\t\thttps://example.invalid/{code}\tタイトル {code}\t\t持っている\t{local}\t新しい版あり"
            )
        };
        format!("{head}\n{}\n{}\n", row(BRAVE_CODE, "v1.10", "v1.02"), row(SEA_CODE, "v2.1", "v2.0"))
    }

    /// 架空の作品 2 つのゲームフォルダを設定に入れて、更新の画面を開く。答えは（Api, ゲームフォルダ, 窓, 画面）
    fn page_with_games(cx: &mut TestAppContext, name: &str) -> (Api, PathBuf, WindowHandle<Root>, Entity<UpdatesPage>) {
        let t = temp_dir(name);
        let games = t.join("ゲーム");
        write(&games.join(BRAVE).join("Game.exe"), "x");
        write(&games.join(SEA).join("Game.exe"), "x");
        let data = t.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let api = api(&data);
        api.update_settings(&SettingsPatch {
            game_dirs: Some(vec![games.to_string_lossy().into_owned()]),
            ..Default::default()
        })
        .unwrap();
        let (w, page) = open(cx, |window, cx| UpdatesPage::new(api.clone(), window, cx));
        (api, games, w, page)
    }

    /// 「AS で更新を調べる」を押し、AS の結果（TSV）を読み込んで、画面が「調べ終わった」を受け取るまで待つ
    fn check_and_receive(cx: &mut TestAppContext, api: &Api, w: WindowHandle<Root>, page: &Entity<UpdatesPage>) {
        act(cx, w, page, |p, window, cx| p.check(window, cx));
        wait_until(cx, page, |p| p.job.is_none() && p.polling);
        assert_eq!(api.import_tsv(&tsv()), Ok(2));
        wait_until(cx, page, |p| !p.polling);
    }

    fn codes(cx: &mut TestAppContext, page: &Entity<UpdatesPage>) -> Vec<String> {
        read(cx, page, |p| {
            let d = p.data.as_ref().unwrap();
            p.rows.iter().map(|&i| d.rows[i].code.clone()).collect()
        })
    }

    fn set_version(cx: &mut TestAppContext, w: WindowHandle<Root>, page: &Entity<UpdatesPage>, v: &str) {
        act(cx, w, page, |p, window, cx| {
            p.version.update(cx, |st, cx| st.set_value(v, window, cx))
        });
    }

    /// 下見の答えが届くまで待つ
    fn wait_preview(cx: &mut TestAppContext, page: &Entity<UpdatesPage>) {
        wait_until(cx, page, |p| p.preview.is_some());
    }

    #[gpui_kit::test]
    fn check_hands_off_to_as_and_waits_for_results(cx: &mut TestAppContext) {
        let (api, _, w, page) = page_with_games(cx, "gui-updates-check");

        // It: 結果がまだないときは、始めの案内を出す
        assert_eq!(read(cx, &page, |p| p.data.as_ref().map(m::view)), Some(m::View::Start));

        // It: 調べると、持っている作品を AS Patch Finder に渡し、結果が届くのを待つ
        act(cx, w, &page, |p, window, cx| p.check(window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.polling);
        let (waiting, url) = read(cx, &page, |p| (p.waiting.clone().unwrap_or_default(), p.as_url.clone()));
        assert!(
            waiting.starts_with("持っている 2 作品（版がわかるもの 2 作品）を AS Patch Finder に渡しました。"),
            "{waiting}"
        );
        assert!(url.is_some_and(|u| u.starts_with("https://www.anime-sharing.com/")));

        // It: 結果が届いて調べ終わると、待つのをやめ、新しい版がある作品を並べる
        assert_eq!(api.import_tsv(&tsv()), Ok(2));
        wait_until(cx, &page, |p| !p.polling);
        let waiting = read(cx, &page, |p| p.waiting.clone().unwrap_or_default());
        assert!(waiting.starts_with("調べ終わりました"), "{waiting}");
        assert!(waiting.ends_with("新しい版がある作品は 2 です。"), "{waiting}");
        assert_eq!(codes(cx, &page).len(), 2);

        // It: RJ 番号（小文字でも）で絞り込める
        act(cx, w, &page, |p, window, cx| {
            p.search.update(cx, |st, cx| st.set_value("rj01000091", window, cx));
            p.refresh_rows(cx);
        });
        assert_eq!(codes(cx, &page), vec![SEA_CODE.to_string()]);
    }

    /// 版の番号で比べられない作品は、日付で比べたものとして分けて出す
    #[gpui_kit::test]
    fn works_compared_by_date(cx: &mut TestAppContext) {
        use ludifolio_core::testutil::write_dated;
        let (api, games, w, page) = page_with_games(cx, "gui-updates-dates");
        write_dated(&games.join(BRAVE).join("Game.exe"), "x", "2023-10-01");
        write_dated(&games.join(SEA).join("Game.exe"), "x", "2023-11-11");
        let text = tsv()
            .replace("v1.10", "2023-11-13")
            .replace("v2.1", "2023-11-13")
            .replace("新しい版あり", "手元と比べられない");
        act(cx, w, &page, |p, window, cx| p.check(window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.polling);
        assert_eq!(api.import_tsv(&text), Ok(2));
        wait_until(cx, &page, |p| !p.polling);

        // It: 差が大きいものだけを並べ、数も分けて知らせる
        assert_eq!(codes(cx, &page), vec![BRAVE_CODE.to_string()]);
        let waiting = read(cx, &page, |p| p.waiting.clone().unwrap_or_default());
        assert!(
            waiting.ends_with("新しい版がある作品は 0 です。ほかに、日付から見て新しい版かもしれない作品が 1 あります。"),
            "{waiting}"
        );

        // It: 同じ版らしいものは、「同じ版らしい作品も並べる」で後ろに出る
        act(cx, w, &page, |p, _, cx| {
            p.show_near = true;
            p.refresh_rows(cx);
        });
        assert_eq!(codes(cx, &page), vec![BRAVE_CODE.to_string(), SEA_CODE.to_string()]);

        // It: 「同じ版だった」を押すと済んだものになり、「未確認に戻す」で戻る
        act(cx, w, &page, |p, window, cx| p.mark_same(BRAVE_CODE.into(), true, window, cx));
        wait_until(cx, &page, |p| p.row(BRAVE_CODE).is_some_and(|r| r.done()));
        assert_eq!(codes(cx, &page), vec![SEA_CODE.to_string(), BRAVE_CODE.to_string()]);
        act(cx, w, &page, |p, window, cx| p.mark_same(BRAVE_CODE.into(), false, window, cx));
        wait_until(cx, &page, |p| p.row(BRAVE_CODE).is_some_and(|r| r.maybe()));
        assert_eq!(read(cx, &page, |p| p.status.clone()), None);
    }

    #[gpui_kit::test]
    fn rename_previews_first_then_renames_and_undoes(cx: &mut TestAppContext) {
        let (api, games, w, page) = page_with_games(cx, "gui-updates-rename");
        check_and_receive(cx, &api, w, &page);
        let new_name = "架空の冒険4 v1.10 [RJ01000090]";

        // It: 行を開くと、欄に AS の最新の版が入り、新しい名前を下見する
        act(cx, w, &page, |p, window, cx| p.open_mode(BRAVE_CODE.into(), Mode::Edit, window, cx));
        wait_preview(cx, &page);
        let (version, shown) = cx.read(|app| {
            let p = page.read(app);
            let shown = match &p.preview.as_ref().unwrap().shown {
                Shown::Ok(Answer::Rename(n)) => n.new_name.clone(),
                _ => String::new(),
            };
            (p.version.read(app).value().to_string(), shown)
        });
        assert_eq!((version.as_str(), shown.as_str()), ("v1.10", new_name));

        // It: 下見していない版では名前を変えず、まず下見する。読めない版は理由を出す
        set_version(cx, w, &page, "最新");
        act(cx, w, &page, |p, window, cx| p.rename(window, cx));
        wait_preview(cx, &page);
        let error = read(cx, &page, |p| match &p.preview.as_ref().unwrap().shown {
            Shown::Error(e) => e.clone(),
            _ => String::new(),
        });
        assert!(error.contains("数字と"), "{error}");
        assert!(games.join(BRAVE).exists());

        // It: 下見した版なら名前を変え、行は「直した」になる
        set_version(cx, w, &page, "v1.10");
        act(cx, w, &page, |p, window, cx| p.rename(window, cx));
        wait_preview(cx, &page);
        act(cx, w, &page, |p, window, cx| p.rename(window, cx));
        wait_until(cx, &page, |p| !p.renaming && p.row(BRAVE_CODE).is_some_and(|r| r.fixed));
        assert_eq!(
            read(cx, &page, |p| p.status.clone()),
            Some((format!("名前を変えました：{new_name}"), true))
        );
        assert!(read(cx, &page, |p| p.mode == Mode::Detail));
        assert!(games.join(new_name).exists());

        // It: 戻すと元の名前になる
        let log = read(cx, &page, |p| p.row(BRAVE_CODE).unwrap().undo_log.clone());
        act(cx, w, &page, |p, window, cx| p.undo(log, window, cx));
        wait_until(cx, &page, |p| p.row(BRAVE_CODE).is_some_and(|r| !r.fixed));
        assert_eq!(read(cx, &page, |p| p.status.clone()), Some(("名前を元に戻しました。".into(), true)));
        assert!(games.join(BRAVE).exists());

        // It: 戻せない記録は断る
        act(cx, w, &page, |p, window, cx| p.undo("ない記録".into(), window, cx));
        wait_until(cx, &page, |p| p.status.as_ref().is_some_and(|s| !s.1));
        assert_eq!(
            read(cx, &page, |p| p.status.clone()),
            Some(("その記録は戻せません。".into(), false))
        );
    }

    #[gpui_kit::test]
    fn import_new_version_keeping_the_old_one(cx: &mut TestAppContext) {
        let (api, games, w, page) = page_with_games(cx, "gui-updates-import");
        check_and_receive(cx, &api, w, &page);
        let source = games.parent().unwrap().join("dl").join("架空の冒険4 新しい版");
        write(&source.join("Game.exe"), "new");

        // It: 取り込む欄を開いても、新しい版を選ぶまでは下見しない
        act(cx, w, &page, |p, window, cx| {
            p.open_mode(BRAVE_CODE.into(), Mode::Import, window, cx)
        });
        assert!(read(cx, &page, |p| p.preview.is_none()));

        // It: 選ぶと下見し、古い版を残すなら取り込める
        let src = source.to_string_lossy().into_owned();
        act(cx, w, &page, |p, window, cx| {
            p.imp.source = src;
            p.set_old(Old::Keep, cx);
            p.schedule_preview(false, window, cx);
        });
        wait_preview(cx, &page);
        assert!(read(cx, &page, |p| matches!(
            p.preview.as_ref().unwrap().shown,
            Shown::Ok(Answer::Import(_))
        )));
        assert!(cx.read(|app| page.read(app).ready(app).is_some()));

        // It: 取り込むと、新しい版ができ、古い版は残る
        act(cx, w, &page, |p, window, cx| p.import(window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.imported.is_some());
        let (new_path, error, mode) = read(cx, &page, |p| {
            (p.imported.as_ref().unwrap().new_path.clone(), p.row_error.clone(), p.mode)
        });
        assert_eq!(error, None);
        assert!(mode == Mode::Detail);
        assert!(Path::new(&new_path).join("Game.exe").exists(), "{new_path}");
        assert!(games.join(BRAVE).join("Game.exe").exists());
    }

    /// ライブラリの「届いたもの」から：AS で調べていない作品も、選んだアーカイブを入れて取り込む欄を開く
    #[gpui_kit::test]
    fn import_from_the_arrivals(cx: &mut TestAppContext) {
        let (api, games, w, page) = page_with_games(cx, "gui-updates-arrivals");
        let id = api.start_collect().unwrap();
        while api.job_status(&id).unwrap().state == ludifolio_app::jobs::JobState::Running {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let source = games.parent().unwrap().join("dl").join("新しい海");
        write(&source.join("Game.exe"), "new");
        let r = Replace {
            source: source.to_string_lossy().into_owned(),
            path: games.join(SEA).to_string_lossy().into_owned(),
            name: SEA.into(),
            version: "2.1".into(),
        };

        // It: 開いただけでは取り込まない。下見には、入れ替える作品と新しい名前が出る
        act(cx, w, &page, |p, window, cx| p.open_import(&r, window, cx));
        wait_preview(cx, &page);
        let names = read(cx, &page, |p| match &p.preview.as_ref().unwrap().shown {
            Shown::Ok(Answer::Import(p)) => (p.old_name.clone(), p.new_name.clone()),
            Shown::Error(e) | Shown::Hint(e) => panic!("{e}"),
            _ => panic!("取り込みの下見でない"),
        });
        assert_eq!(names, (SEA.to_string(), "架空の海 v2.1 [RJ01000091]".to_string()));
        assert!(source.exists());

        // It: 「やめる」と同じく、行を開くと欄は閉じる
        act(cx, w, &page, |p, _, cx| p.toggle(SEA_CODE.into(), cx));
        assert!(read(cx, &page, |p| p.target.is_none()));

        // It: 取り込むと、新しい版ができ、欄は閉じる
        act(cx, w, &page, |p, window, cx| {
            p.open_import(&r, window, cx);
            p.set_old(Old::Keep, cx);
        });
        wait_preview(cx, &page);
        act(cx, w, &page, |p, window, cx| p.import(window, cx));
        wait_until(cx, &page, |p| p.job.is_none() && p.imported.is_some());
        assert!(read(cx, &page, |p| p.target.is_none() && p.mode == Mode::Detail));
        assert!(games.join("架空の海 v2.1 [RJ01000091]").join("Game.exe").exists());
    }
}
