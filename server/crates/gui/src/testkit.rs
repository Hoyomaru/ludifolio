// 画面の操作のテストで使う部品（テストのときだけ組み立てる）。
// 窓は出さない（gpui-kit の test-support の窓）。App は一時フォルダをデータの置き場にして作る。
// 作品名・パスはすべて架空のもの

use crate::api::Api;
use gpui_kit::base::Root;
use gpui_kit::{AppContext, Context, Entity, Render, TestAppContext, Window, WindowHandle};
use ludifolio_app::args::Args;
use ludifolio_app::server::{App, Paths};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// テストの App は待ち受けないので、port は Host を作るためだけのもの
const PORT: u16 = 18710;
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// テストごとの一時フォルダ（長い名前）
pub use ludifolio_core::testutil::long_temp_dir as temp_dir;

/// リポジトリの根（拡張機能 extension/ のある所）
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap()
}

/// data をデータの置き場にした Api（ブラウザは開かない）
pub fn api(data: &Path) -> Api {
    api_with(data, |_| {})
}

/// api と同じで、起動の引数を変えたもの（例：起動を作り物にする fake_launch）
pub fn api_with(data: &Path, change: impl FnOnce(&mut Args)) -> Api {
    let mut a = Args {
        data_dir: Some(data.to_path_buf()),
        port: PORT,
        no_browser: true,
        idle_seconds: 30,
        ..Args::default()
    };
    change(&mut a);
    let mut paths = Paths::new(repo_root(), data.to_path_buf());
    paths.user_dirs = ludifolio_core::dedupe::UserDirs::under(&data.join("user"));
    Api::new(Arc::new(App::new(
        a,
        paths,
        PORT,
        TOKEN.to_string(),
        chrono::Local::now().naive_local(),
    )))
}

/// ブックマークのファイルを書く。ブックマーク バーのフォルダ shelf に、作品（番号, 作品名）を入れる
/// （synced：同期がオンの印を付ける）
pub fn write_bookmarks(path: &Path, shelf: &str, items: &[(&str, &str)], synced: bool) {
    let urls: Vec<String> = items
        .iter()
        .map(|(code, name)| {
            format!(r#"{{"type":"url","name":"{name} | DLsite","url":"https://www.dlsite.com/maniax/work/=/product_id/{code}.html"}}"#)
        })
        .collect();
    let sync = if synced { r#","sync_metadata":"abc""# } else { "" };
    let text = format!(
        r#"{{"roots":{{"bookmark_bar":{{"name":"ブックマーク バー","type":"folder","children":[{{"name":"{shelf}","type":"folder","children":[{}]}}]}},"other":{{"name":"その他のブックマーク","type":"folder","children":[]}}}},"version":1{sync}}}"#,
        urls.join(",")
    );
    std::fs::create_dir_all(path.parent().expect("親のフォルダ")).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Edge のブックマークの置き場の形（base\Microsoft\Edge\User Data\Default\Bookmarks）
pub fn edge_bookmarks(base: &Path) -> PathBuf {
    base.join("Microsoft")
        .join("Edge")
        .join("User Data")
        .join("Default")
        .join("Bookmarks")
}

/// 画面を窓に入れて開く（本物と同じく Root で包む）。裏の処理（読み込みなど）が済むまで待つ
pub fn open<V: Render>(cx: &mut TestAppContext, build: impl FnOnce(&mut Window, &mut Context<V>) -> V) -> (WindowHandle<Root>, Entity<V>) {
    cx.update(gpui_kit::init);
    let mut page = None;
    let window = cx.add_window(|window, cx| {
        let view = cx.new(|cx| build(window, cx));
        page = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.run_until_parked();
    (window, page.expect("窓を作った"))
}

/// 画面の操作を呼ぶ（window と cx が要るもの）。呼んだあと、裏の処理が済むまで待つ
pub fn act<V: 'static, R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    page: &Entity<V>,
    f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
) -> R {
    let r = cx
        .update_window(window.into(), |_, window, cx| page.update(cx, |p, cx| f(p, window, cx)))
        .expect("窓がある");
    cx.run_until_parked();
    r
}

/// 画面の状態を読む
pub fn read<V: 'static, R>(cx: &mut TestAppContext, page: &Entity<V>, f: impl FnOnce(&V) -> R) -> R {
    cx.read(|cx| f(page.read(cx)))
}

/// 画面が done になるまで待つ。App の裏の処理（jobs）は本物のスレッドで動き、画面は時計（テストでは
/// 進めないと進まない）を使って様子を見に行くので、少し寝ては時計を進める
pub fn wait_until<V: 'static>(cx: &mut TestAppContext, page: &Entity<V>, done: impl Fn(&V) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        if read(cx, page, &done) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
        cx.executor().advance_clock(Duration::from_millis(500));
    }
    panic!("待っても終わらない");
}
