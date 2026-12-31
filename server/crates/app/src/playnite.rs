// Playnite と Heronite に渡すライブラリの写し（data\playnite.json）を、いつ書くか。中身は crates/core の playnite.rs。
// Playnite のプラグインはファイルを見張っているが、Heronite の拡張機能は見張れないので、書いたら知らせる（heronite.rs）
// 元のファイル（目録・印とメモ・表紙・作品情報・AS の結果）が変わったかを見張り（watch.rs）から見て、変わっていれば書き直す。
// 操作のほうに「書き直す」を足して回らなくてよく、足し忘れもない。
// exe を探すのにディスクを見るので、書くのは別のスレッドでする（操作を待たせない）

use crate::fsx;
use crate::heronite;
use crate::library;
use crate::server::App;
use crate::settings;
use crate::title::ci_key;
use crate::updates;
use crate::work_info::{info_path, read_work_infos};
use ludifolio_core::playnite::{Export, FORMAT, fill_exes, games};
use std::path::Path;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// 元のファイルの日時と大きさ（なければ None）
type Stamp = Vec<Option<(SystemTime, u64)>>;

#[derive(Default)]
pub struct ExportState {
    looked_at: Option<Instant>,
    /// 前に書いた（書き始めた）ときの、元のファイルの様子
    written: Option<Stamp>,
    writing: Option<JoinHandle<()>>,
}

fn stamp(app: &App) -> Stamp {
    let p = &app.paths;
    [
        &p.library,
        &p.library_notes,
        &p.covers.join("index.json"),
        &info_path(&p.covers),
        &p.state,
        // DLsite の更新情報
        &p.dlsite_news,
        // 「遊び終わったら退避」と、DLsite の更新情報を使うかの設定
        &p.settings,
    ]
    .iter()
    .map(|f| std::fs::metadata(f).ok().and_then(|m| Some((m.modified().ok()?, m.len()))))
    .collect()
}

/// 見張りから呼ぶ（操作の順番 serial を持ってから）。変わっていれば、別のスレッドで書き始める
pub(crate) fn tick(app: &App) {
    let mut st = app.playnite();
    let every = Duration::from_millis(app.args.playnite_look_ms);
    if st.looked_at.is_some_and(|t| t.elapsed() < every) || st.writing.as_ref().is_some_and(|h| !h.is_finished()) {
        return;
    }
    st.looked_at = Some(Instant::now());
    let Some((now, export)) = changed(app, &st) else { return };
    st.written = Some(now);
    let (path, data_dir, tell) = (app.paths.playnite.clone(), app.paths.data_dir.clone(), tells(app));
    st.writing = Some(std::thread::spawn(move || write_logged(&path, &data_dir, export, tell)));
}

/// 終わるとき：書いている途中なら待ち、まだ書いていない変わりがあれば書く
pub(crate) fn finish(app: &App) {
    let mut st = app.playnite();
    if let Some(h) = st.writing.take() {
        let _ = h.join();
    }
    if let Some((now, export)) = changed(app, &st) {
        st.written = Some(now);
        write_logged(&app.paths.playnite, &app.paths.data_dir, export, tells(app));
    }
}

/// 前に書いてから元のファイルが変わっていれば、その様子と中身（ゲームの exe はまだ）。目録がまだない・読めないときは None
fn changed(app: &App, st: &ExportState) -> Option<(Stamp, Export)> {
    let now = stamp(app);
    if now[0].is_none() || st.written.as_ref() == Some(&now) {
        return None;
    }
    // 読めない（ほかのソフトが開いているなど）ときは、次に見たときにまた試す。わけはライブラリの画面が知らせる
    let items = library::rows(app).ok()?;
    let infos = read_work_infos(&app.paths.covers).ok()?;
    // 更新の画面で「新しい版かもしれない」とみるもの。読めなければ、付けずに渡す
    let maybe = updates::read_now(app)
        .ok()
        .and_then(|st| updates::update_dtos(&st).ok())
        .unwrap_or_default()
        .iter()
        .filter(|r| r.maybe())
        .map(|r| ci_key(&r.code))
        .collect();
    let export = Export {
        format: FORMAT,
        ludifolio: std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        open_work: true,
        auto_saves: settings::current(app).ok()?.auto_saves,
        games: games(&items, &infos, &maybe),
    };
    Some((now, export))
}

/// Heronite に知らせるか。置き場を指定して動かしているとき（テストなど）は、ふだん使っている Heronite に関係がないので知らせない
fn tells(app: &App) -> bool {
    app.args.data_dir.is_none()
}

fn write_logged(path: &Path, data_dir: &Path, mut export: Export, tell: bool) {
    fill_exes(&mut export.games);
    match write(path, &export) {
        Ok(true) if tell => heronite::tell(),
        Ok(_) => {}
        Err(e) => fsx::write_log(data_dir, &format!("playnite.json を書けませんでした\n{e}")),
    }
}

/// 中身が同じなら書かない（プラグインは、ファイルの日時で変わったかを見る）。戻り値は、書いたか
fn write(path: &Path, export: &Export) -> Result<bool, String> {
    let text = serde_json::to_string_pretty(export).map_err(|e| e.to_string())?;
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    fsx::write_text_safely(path, &text).map_err(|e| fsx::error_text(&e))?;
    Ok(true)
}
