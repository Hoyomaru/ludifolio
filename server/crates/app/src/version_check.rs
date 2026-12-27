// Ludifolio 自身の新しい版を知らせる操作（data\update-check.json）。中身は crates/core の version_check.rs。
// 操作は 1 つずつ順に動く（server::run）ので、GitHub に尋ねる所（fetch_latest）は操作の中では呼ばない。
// 画面が裏のスレッドで尋ね、結果を act(Action::Record) で書く

pub use ludifolio_core::version_check::*;

use crate::fsx;
use crate::server::{ApiError, App};
use crate::settings::{read_saved, set_broken_aside};
use platform::clock::Timestamp;

/// 今の Ludifolio の版（server/Cargo.toml の workspace の版。extension/package.json の版（拡張機能の manifest の版になる）とそろえる）
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn now() -> i64 {
    Timestamp::now().as_second()
}

/// 状態を読む。ないときは空。壊れていたら横に写しを残して空から続ける。読めなければ Err
fn read_state(app: &App) -> Result<State, ApiError> {
    let path = &app.paths.version_check;
    let Some(v) = read_saved(path)? else {
        return Ok(State::default());
    };
    match serde_json::from_value(v) {
        Ok(s) => Ok(s),
        Err(_) => {
            set_broken_aside(path)?;
            Ok(State::default())
        }
    }
}

fn save_state(app: &App, s: &State) -> Result<(), ApiError> {
    let text = serde_json::to_string_pretty(s).map_err(|e| ApiError::Bug(e.to_string()))?;
    fsx::write_text_safely(&app.paths.version_check, &text)
        .map_err(|e| ApiError::Bug(format!("新しい版の知らせの状態を保存できません: {e}")))
}

/// 新しい版の知らせへの操作
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// 確かめてよい
    Allow,
    /// 自分からは確かめない
    Deny,
    /// 帯を閉じる：今の最新の版は、もう帯に出さない
    Dismiss,
    /// 「更新しました」を見た
    Seen,
    /// 画面が GitHub に尋ねた結果（版・Release のページか、うまくいかなかったわけ）
    Record {
        version: Option<String>,
        url: Option<String>,
        error: Option<String>,
    },
}

impl Action {
    /// GitHub に尋ねた結果（fetch_latest の答え）
    pub fn record(fetched: Result<(String, String), String>) -> Action {
        match fetched {
            Ok((version, url)) => Action::Record {
                version: Some(version),
                url: Some(url),
                error: None,
            },
            Err(e) => Action::Record {
                version: None,
                url: None,
                error: Some(e),
            },
        }
    }
}

/// 今の状態。初めて動いたとき（前の版の記録がない）は、今の版を覚えるだけ（「更新しました」は出さない）
pub fn status(app: &App) -> Result<View, ApiError> {
    let mut s = read_state(app)?;
    if s.last_run.is_none() {
        s.last_run = Some(CURRENT.to_string());
        save_state(app, &s)?;
    }
    Ok(view(&s, CURRENT, now()))
}

/// 操作して保存する。答えは操作したあとの状態
pub fn act(app: &App, a: &Action) -> Result<View, ApiError> {
    let mut s = read_state(app)?;
    match a {
        Action::Allow => s.allow = Some(true),
        Action::Deny => s.allow = Some(false),
        Action::Dismiss => s.dismissed = s.latest.clone(),
        Action::Seen => s.last_run = Some(CURRENT.to_string()),
        Action::Record { version, url, error } => {
            let result = match (version.as_deref(), error.as_deref()) {
                (Some(v), _) if parse_version(v).is_some() => {
                    let v = v.trim_start_matches(['v', 'V']).to_string();
                    let url = url
                        .as_deref()
                        .filter(|u| u.starts_with("https://github.com/"))
                        .map_or_else(|| release_page(&v), str::to_string);
                    Ok((v, url))
                }
                (_, Some(e)) => Err(e.to_string()),
                _ => return Err(ApiError::User("確かめた結果がありません".into())),
            };
            record(&mut s, now(), result);
        }
    }
    save_state(app, &s)?;
    Ok(view(&s, CURRENT, now()))
}
