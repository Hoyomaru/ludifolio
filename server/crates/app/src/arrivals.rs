// 届いたもの：設定の「落とし先」に落とし終えたアーカイブを一覧にし、取り込み方を勧める。
// 見つける・決めるのは crates/core の arrivals.rs。ここは App の状態（前に見たときの様子・「あとで」）と、
// 「出さない」の記録（arrivals.json）と、画面に渡す形。取り込みはしない（画面が、今ある取り込み・パッチの欄に渡す）。
// 落とし先はネットワークのドライブのこともあるので、見るところ（Look::scan）は操作の順番の外で行う：
//   begin（設定を読む）→ Look::scan（ディスクを見る。App に触らない）→ finish（目録と比べて、画面に渡す）

pub use ludifolio_core::arrivals::Suggest;

use crate::fsx;
use crate::library;
use crate::owned::leaf;
use crate::rename::{parent, same_or_under};
use crate::server::{ApiError, App};
use crate::settings::{self, read_saved, set_broken_aside};
use crate::title::ci_eq;
use chrono::{DateTime, Local};
use ludifolio_core::arrivals::{self, Found, Shelf, Watches};
use ludifolio_core::pathsep::SEP;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::SystemTime;

/// 出さないもの 1 つ。大きさも覚え、同じ名前で別のものを落としたら、また出す
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pick {
    /// 取り込むときに選ぶファイル（分割したものは 1 つ目）
    pub path: String,
    /// 大きさの合計
    pub size: u64,
    /// 取り込んだ・当てたので出さない（偽なら「出さない」を押した）
    pub done: bool,
}

impl Pick {
    fn is(&self, path: &str, size: u64) -> bool {
        self.size == size && ci_eq(&self.path, path)
    }
}

/// arrivals.json の中身
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    hidden: Vec<Pick>,
}

/// 起動している間だけ覚えるもの
#[derive(Default)]
pub struct ArrivalState {
    watches: Watches,
    /// 「あとで」を押したもの（次に Ludifolio を開くまで出さない）
    later: Vec<Pick>,
}

fn read(app: &App) -> Result<Saved, ApiError> {
    let path = &app.paths.arrivals;
    let Some(v) = read_saved(path)? else {
        return Ok(Saved::default());
    };
    match serde_json::from_value(v) {
        Ok(s) => Ok(s),
        Err(_) => {
            set_broken_aside(path)?;
            Ok(Saved::default())
        }
    }
}

/// 書く。もうないファイル（落とし先は開けるのに見つからないもの）の記録は外す
fn save(app: &App, mut s: Saved, dirs: &[String]) -> Result<(), ApiError> {
    s.hidden.retain(|p| {
        let gone = dirs.iter().any(|d| same_or_under(&p.path, d) && Path::new(d).is_dir()) && !Path::new(&p.path).exists();
        !gone
    });
    let text = serde_json::to_string_pretty(&s).map_err(|e| ApiError::Bug(e.to_string()))?;
    fsx::write_text_safely(&app.paths.arrivals, &text)
        .map_err(|e| ApiError::Bug(format!("arrivals.json を書けません: {}", fsx::error_text(&e))))
}

// ---------- 一覧 ----------

/// 落とし先を見る前に、App から取り出しておくもの
pub struct Look {
    dirs: Vec<String>,
    game_dirs: Vec<String>,
    watches: Watches,
}

/// 落とし先を見た結果
pub struct Looked {
    dirs: Vec<String>,
    missing_dirs: Vec<String>,
    ready: Vec<Found>,
    waiting: Vec<Found>,
    watches: Watches,
}

pub fn begin(app: &App) -> Result<Look, ApiError> {
    let s = settings::current(app)?;
    Ok(Look {
        dirs: s.arrival_dirs,
        game_dirs: s.game_dirs,
        watches: app.arrivals().watches.clone(),
    })
}

impl Look {
    /// 落とし先が 1 つもない（見るものがない）
    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }

    /// 落とし先を見る（時間がかかることがある）
    pub fn scan(self) -> Looked {
        self.scan_at(SystemTime::now())
    }

    /// scan の中身（now：今の時刻。テストで進める）
    pub fn scan_at(self, now: SystemTime) -> Looked {
        let scan = arrivals::scan(&self.dirs, &self.game_dirs);
        let (ready, waiting, watches) = arrivals::settle(scan.found, &self.watches, now);
        Looked {
            dirs: self.dirs,
            missing_dirs: scan.missing_dirs,
            ready,
            waiting,
            watches,
        }
    }
}

/// 相手の作品
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalWork {
    pub path: String,
    pub name: String,
    pub is_archive: bool,
}

/// 届いたもの 1 つ
#[derive(Debug, Clone, PartialEq)]
pub struct Arrival {
    /// 取り込むときに選ぶファイル（分割したものは 1 つ目）
    pub path: String,
    /// そのファイルの名前
    pub name: String,
    /// ファイルの数（分割していなければ 1）と、大きさの合計
    pub files: usize,
    pub size: u64,
    /// 届いた日時（%Y-%m-%dT%H:%M:%S）
    pub at: String,
    /// 名前から読んだ版（なければ空）
    pub version: String,
    pub suggest: Option<Suggest>,
    /// そう考えたわけと、気をつけること
    pub lines: Vec<String>,
    /// 相手の作品（勧める順。なければ空）
    pub works: Vec<ArrivalWork>,
    /// Ludifolio では展開できない分割（.001・.z01 など）
    pub other_tool: bool,
}

impl Arrival {
    pub fn pick(&self) -> Pick {
        Pick {
            path: self.path.clone(),
            size: self.size,
            done: false,
        }
    }
}

/// 画面に渡すもの
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArrivalsView {
    /// 設定の落とし先
    pub dirs: Vec<String>,
    pub missing_dirs: Vec<String>,
    /// ライブラリの目録があるか（ないと、持っている作品と比べられない）
    pub collected: bool,
    /// 届いたもの（新しい順）
    pub items: Vec<Arrival>,
    /// 落としている途中のもの（分割の続きを待っているものも）の名前
    pub waiting: Vec<String>,
    /// 出さないもの（今も落とし先にあるものだけ）
    pub hidden: Vec<Pick>,
}

/// 見た結果を持っている作品と比べて、画面に渡す形にする
pub fn finish(app: &App, looked: Looked) -> Result<ArrivalsView, ApiError> {
    let later = {
        let mut st = app.arrivals();
        st.watches = looked.watches;
        st.later.clone()
    };
    let mut out = ArrivalsView {
        dirs: looked.dirs,
        missing_dirs: looked.missing_dirs,
        collected: true,
        waiting: looked.waiting.iter().map(|f| leaf(&f.path).to_string()).collect(),
        ..Default::default()
    };
    if looked.ready.is_empty() {
        return Ok(out);
    }
    let hidden = read(app)?.hidden;
    let mut cat = library::read_catalog(&app.paths.library)?;
    out.collected = cat.scanned_at.is_some();
    // 落とし先がゲームフォルダの中にあると、落としたアーカイブも目録に入る。自分とは比べない
    cat.items
        .retain(|i| !(i.is_archive && out.dirs.iter().any(|d| same_or_under(&i.path, d))));
    let mut ready = looked.ready;
    ready.sort_by(|a, b| b.arrived.cmp(&a.arrived).then_with(|| a.path.cmp(&b.path)));
    let mut show = Vec::new();
    for f in ready {
        if let Some(p) = hidden.iter().find(|p| p.is(&f.path, f.size)) {
            out.hidden.push(p.clone());
        } else if !later.iter().any(|p| p.is(&f.path, f.size)) {
            show.push(f);
        }
    }
    if show.is_empty() {
        return Ok(out);
    }
    let threshold = settings::current(app)?.threshold;
    let shelf = Shelf::new(&cat.items, threshold);
    out.items = show
        .into_iter()
        .map(|f| {
            let mut a = shelf.advise(&f.name, &f.folder);
            if f.other_tool {
                a.suggest = None;
                a.lines.push(
                    "この形の分割（.001・.z01 など）は、Ludifolio では展開できません。ほかのツール（7-Zip など）で展開してから、取り込む欄の「展開したフォルダを選ぶ…」で選んでください。"
                        .into(),
                );
            }
            Arrival {
                name: leaf(&f.path).to_string(),
                files: f.files.len(),
                size: f.size,
                at: DateTime::<Local>::from(f.arrived).format("%Y-%m-%dT%H:%M:%S").to_string(),
                version: a.version,
                suggest: a.suggest,
                lines: a.lines,
                works: a
                    .works
                    .iter()
                    .map(|&i| ArrivalWork {
                        path: cat.items[i].path.clone(),
                        name: cat.items[i].name.clone(),
                        is_archive: cat.items[i].is_archive,
                    })
                    .collect(),
                other_tool: f.other_tool,
                path: f.path,
            }
        })
        .collect();
    Ok(out)
}

// ---------- あとで・出さない ----------

/// 「あとで」：次に Ludifolio を開くまで出さない
pub fn later(app: &App, pick: &Pick) {
    app.arrivals().later.push(pick.clone());
}

/// 「出さない」：同じものは、もう出さない
pub fn hide(app: &App, picks: &[Pick]) -> Result<(), ApiError> {
    let mut s = read(app)?;
    for p in picks {
        s.hidden.retain(|x| !ci_eq(&x.path, &p.path));
        s.hidden.push(p.clone());
    }
    save(app, s, &settings::current(app)?.arrival_dirs)
}

/// 「出さない」（取り込んだので出さないものも）をやめて、また出す
pub fn unhide(app: &App, paths: &[String]) -> Result<(), ApiError> {
    let mut s = read(app)?;
    s.hidden.retain(|p| !paths.iter().any(|x| ci_eq(&p.path, x)));
    save(app, s, &settings::current(app)?.arrival_dirs)
}

/// 取り込んだ・当てたアーカイブ（source）は、残っていてももう出さない。落とし先の外のものなら何もしない。
/// 書けなくても、取り込みは失敗にしない（記録にだけ書く）
pub(crate) fn mark_done(app: &App, source: &str) {
    let r = settings::current(app).and_then(|s| {
        if !fsx::path_under_dirs(source, &s.arrival_dirs) {
            return Ok(());
        }
        let Some(f) = arrivals::find_at(source) else { return Ok(()) };
        hide(
            app,
            &[Pick {
                path: f.path,
                size: f.size,
                done: true,
            }],
        )
    });
    if let Err(ApiError::User(e) | ApiError::Bug(e)) = r {
        app.log(&format!("取り込んだアーカイブを「届いたもの」から外せませんでした\n{e}"));
    }
}

/// 落とし先の中のフォルダに入っているファイル（source）なら、そのフォルダの名前（落とし先の直下・外なら空）
pub(crate) fn folder_name(app: &App, source: &str) -> String {
    let dir = parent(source);
    let Ok(s) = settings::current(app) else { return String::new() };
    if fsx::path_under_dirs(&dir, &s.arrival_dirs) && !s.arrival_dirs.iter().any(|d| ci_eq(d.trim_end_matches(SEP), &dir)) {
        leaf(&dir).to_string()
    } else {
        String::new()
    }
}
