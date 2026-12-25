// 道具の操作のうち、フォルダ名をそろえる（/api/rename/*。rename.rs）・重なった作品（/api/dedupe/*。dedupe.rs）・
// セーブの退避先を開く・退避したセーブを戻す（saves.rs）・ライブラリで選んだ作品を片付ける（cleanup.rs）
// （owned-web-tools.ps1 の前半）。一覧はサーバーのメモリに持つ（起動し直したら集め直す）。
// 一覧の世代（gen）は、集め直す・名前を変える・消すたびに変わる。古い一覧のまま（行の番号がずれたまま）操作されないよう、画面はこれを送り返す。
// ここには 2 つの画面が共に使うもの（一覧の世代・ほかの処理が動いていないか・テスト用の DLsite）を置く

mod cleanup;
mod dedupe;
mod rename;
mod saves;

pub use cleanup::*;
pub use dedupe::*;
pub use rename::*;
pub use saves::*;

use crate::fsx;
use crate::server::{ApiError, App};
use crate::settings::read_json;
use crate::title::ci_eq;
use crate::values::get_ci;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn search_cache_path(app: &App) -> PathBuf {
    app.paths.data_dir.join("dlsite-search-cache.json")
}

/// 一覧の世代（New-Gen）
fn new_gen() -> String {
    crate::web::hex(&crate::web::random_bytes::<6>())
}

fn assert_gen(sent: &str, current: &str) -> Result<(), ApiError> {
    if sent.is_empty() || !ci_eq(sent, current) {
        return Err(ApiError::User(
            "一覧が古くなっています（ほかの操作で変わりました）。画面を開き直すか、集め直してから、もう一度選んでください。".into(),
        ));
    }
    Ok(())
}

fn assert_not_busy(app: &App) -> Result<(), ApiError> {
    if app.jobs.is_busy() {
        return Err(ApiError::User("ほかの処理が動いています。終わるのを待ってください。".into()));
    }
    Ok(())
}

/// テスト用（-FakeDLsite）：fake-dlsite.json の search（言葉 → [{code,title}] か 'fail'）と titles（番号 → 作品名）
#[derive(Clone)]
pub(crate) struct FakeDlsite {
    search: serde_json::Map<String, Value>,
    pub(crate) titles: serde_json::Map<String, Value>,
}

pub(crate) fn read_fake_dlsite(app: &App) -> Result<Option<FakeDlsite>, ApiError> {
    if !app.args.fake_dlsite {
        return Ok(None);
    }
    let v = read_json(&app.paths.data_dir.join("fake-dlsite.json")).map_err(ApiError::Bug)?;
    let part = |name: &str| {
        v.as_object()
            .and_then(|o| get_ci(o, name))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    Ok(Some(FakeDlsite {
        search: part("search"),
        titles: part("titles"),
    }))
}

/// セーブの退避先（dir。空なら退避先の置き場）をエクスプローラーで開く。退避先の外は断る
pub fn open_save_backups(app: &App, dir: &str) -> Result<(), ApiError> {
    let mut dir = dir.to_string();
    let root = app.paths.save_backups.to_string_lossy().into_owned();
    if !dir.is_empty() {
        if !fsx::path_under_dirs(&dir, std::slice::from_ref(&root)) {
            return Err(ApiError::User("セーブの退避先の中だけ開けます。".into()));
        }
        if !Path::new(&dir).is_dir() {
            return Err(ApiError::User(format!("見つかりません: {dir}")));
        }
    } else {
        std::fs::create_dir_all(&root).map_err(|e| ApiError::Bug(fsx::error_text(&e)))?;
        dir = root;
    }
    platform::sys::shell_open("explorer.exe", Some(&format!("\"{dir}\"")));
    Ok(())
}

pub fn register_finishers(app: &mut App) {
    rename::register_finishers(app);
    dedupe::register_finishers(app);
    saves::register_finishers(app);
    cleanup::register_finishers(app);
}
