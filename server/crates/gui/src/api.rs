// 画面から App の操作を呼ぶ。どれも型のある操作で、server::run を通して dispatch と同じく 1 つずつ順に動かす
// （最初は JSON の道順（/api/…）で呼び、画面ごとに型のある操作に置き換えた。
// HTTP で受けるのは拡張機能と 2 つ目の起動が使う 3 本だけになった。docs/dev/history.md）。
// 待つことがある（フォルダを選ぶ窓など）ので、画面のスレッドでは呼ばず、裏のスレッドから呼ぶ

use ludifolio_app::arrivals::{ArrivalsView, Pick};
use ludifolio_app::bookmark_tools::{BackupsView, BulkAdd, BulkPreview, MovePreview, Restored};
use ludifolio_app::check::{CheckView, Checked, WriteResult};
use ludifolio_app::import::{
    ImportChoice, Imported, NewVersion, NewVersionPreview, NewWork, NewWorkChoice, NewWorkGuess, NewWorkPreview, Password, PatchDone,
    PatchLook, PatchReverted, PatchView, StoreTitle, WorkAdded,
};
use ludifolio_app::jobs::{JobId, JobView};
use ludifolio_app::library::{Collected, CoversTaken, Launch, LibraryView};
use ludifolio_app::server::{self, ApiError, App, BrokenCopy};
use ludifolio_app::settings::{BrowserBookmarks, Settings, SettingsPatch};
use ludifolio_app::shell::FileKind;
use ludifolio_app::tools::{
    Applied, CodeSet, DedupeCollected, DedupeDelete, DedupeDeleted, DedupeView, OutsideView, RemovePreview, RenameCollected,
    RenameSearched, RenameView, RestorePreview, SaveBackupView, SavesBackedUp, SavesRestored, TitlesFetched, WorksRemoved,
};
use ludifolio_app::updates::{AsHandoff, NamePreview, Renamed, Undone, UpdatesView, WishArrival};
use ludifolio_app::version_check::{Action, View};
use std::sync::{Arc, Mutex, TryLockError};

#[derive(Clone)]
pub struct Api {
    app: Arc<App>,
}

impl Api {
    pub fn new(app: Arc<App>) -> Api {
        Api { app }
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    /// 型のある操作を呼ぶ。changes（変える操作）は、終わる途中なら断られる
    fn run<T>(&self, label: &str, changes: bool, f: impl FnOnce(&App) -> Result<T, ApiError>) -> Result<T, String> {
        server::run(&self.app, label, changes, f)
    }

    // ---------- 設定 ----------

    pub fn settings(&self) -> Result<Settings, String> {
        self.run("設定を読む", false, ludifolio_app::settings::current)
    }

    /// 設定を変えて保存する。答えは保存したあとの設定
    pub fn update_settings(&self, p: &SettingsPatch) -> Result<Settings, String> {
        self.run("設定を保存する", true, |app| ludifolio_app::settings::update(app, p))
    }

    /// この PC のブラウザのブックマーク
    pub fn browser_bookmarks(&self) -> Result<Vec<BrowserBookmarks>, String> {
        self.run("ブラウザのブックマークを探す", false, |_| {
            Ok(ludifolio_app::settings::find_browser_bookmarks())
        })
    }

    /// ブラウザのブックマークのファイルの中のフォルダ
    pub fn bookmark_folders(&self, source: &str) -> Result<Vec<String>, String> {
        self.run("ブックマークのフォルダを読む", false, |_| {
            ludifolio_app::settings::bookmark_folders(source)
        })
    }

    // ---------- 新しい版の知らせ ----------

    pub fn version_status(&self) -> Result<View, String> {
        self.run("新しい版の知らせを読む", false, ludifolio_app::version_check::status)
    }

    pub fn version_act(&self, a: &Action) -> Result<View, String> {
        self.run("新しい版の知らせを書く", true, |app| {
            ludifolio_app::version_check::act(app, a)
        })
    }

    // ---------- ライブラリ ----------

    pub fn library(&self) -> Result<LibraryView, String> {
        self.run("ライブラリを読む", false, ludifolio_app::library::view)
    }

    /// 作品（key）の印とメモを書く
    pub fn save_note(&self, key: &str, mark: &str, memo: &str) -> Result<(), String> {
        self.run("印とメモを書く", true, |app| {
            ludifolio_app::library::save_note(app, key, mark, memo)
        })
    }

    /// 作品を起動する。exe は選んだもの（空なら覚えたもの・1 つだけのもの）
    pub fn launch(&self, path: &str, exe: &str) -> Result<Launch, String> {
        self.run("作品を起動する", true, |app| ludifolio_app::library::launch(app, path, exe))
    }

    /// ゲームフォルダの中のものをエクスプローラーで開く
    pub fn open_folder(&self, path: &str) -> Result<(), String> {
        self.run("フォルダを開く", true, |app| ludifolio_app::updates::open_folder(app, path))
    }

    /// 作品を集め直す裏の処理を始める。答えは処理の id
    pub fn start_collect(&self) -> Result<JobId<Collected>, String> {
        self.run("作品を集める", true, ludifolio_app::library::start_collect)
    }

    /// いま遊んでいる作品のフォルダ
    pub fn playing(&self) -> Result<Vec<String>, String> {
        self.run("遊んでいる作品を読む", false, ludifolio_app::library::playing)
    }

    /// 取り込むアーカイブ（か展開したフォルダ）の名前から、番号・作品名・版を読む
    pub fn guess_new_work(&self, source: &str) -> Result<NewWorkGuess, String> {
        self.run("名前を読む", false, |app| ludifolio_app::import::guess_new_work(app, source))
    }

    /// 新しい作品の取り込みの下見（何も変えない）
    pub fn preview_new_work(&self, w: &NewWork) -> Result<NewWorkPreview, String> {
        self.run("取り込みの下見", false, |app| {
            ludifolio_app::import::preview_new_work(app, w)
        })
    }

    /// 番号から、お店の作品名を取る裏の処理を始める。答えは処理の id
    pub fn start_new_work_title(&self, code: &str) -> Result<JobId<StoreTitle>, String> {
        self.run("作品名を取る", true, |app| {
            ludifolio_app::import::start_new_work_title(app, code)
        })
    }

    /// 新しい作品を取り込む裏の処理を始める。答えは処理の id
    pub fn start_new_work(&self, w: &NewWork, choice: NewWorkChoice) -> Result<JobId<WorkAdded>, String> {
        self.run("作品を取り込む", true, |app| {
            ludifolio_app::import::start_new_work(app, w, choice)
        })
    }

    /// 表紙を取る裏の処理を始める。答えは処理の id
    pub fn start_covers(&self) -> Result<JobId<CoversTaken>, String> {
        self.run("表紙を取る", true, ludifolio_app::library::start_covers)
    }

    // ---------- 届いたもの ----------

    /// 落とし先に落とし終えたアーカイブと、勧める取り込み方。
    /// 落とし先を見る間（ネットワークのドライブだと長いことがある）は、ほかの操作を止めない
    pub fn arrivals(&self) -> Result<ArrivalsView, String> {
        const LABEL: &str = "届いたものを見る";
        let look = self.run(LABEL, false, ludifolio_app::arrivals::begin)?;
        if look.is_empty() {
            return Ok(ArrivalsView::default());
        }
        let looked = server::run_waiting(&self.app, LABEL, || Ok(look.scan()))?;
        self.run(LABEL, false, |app| ludifolio_app::arrivals::finish(app, looked))
    }

    /// 次に Ludifolio を開くまで出さない
    pub fn arrival_later(&self, pick: &Pick) -> Result<(), String> {
        self.run("届いたものをあとにする", true, |app| {
            ludifolio_app::arrivals::later(app, pick);
            Ok(())
        })
    }

    /// もう出さない
    pub fn hide_arrivals(&self, picks: &[Pick]) -> Result<(), String> {
        self.run("届いたものを出さない", true, |app| {
            ludifolio_app::arrivals::hide(app, picks)
        })
    }

    /// 出さないのをやめる
    pub fn unhide_arrivals(&self, paths: &[String]) -> Result<(), String> {
        self.run("届いたものをまた出す", true, |app| {
            ludifolio_app::arrivals::unhide(app, paths)
        })
    }

    // ---------- 更新 ----------

    pub fn updates(&self) -> Result<UpdatesView, String> {
        self.run("更新を読む", false, ludifolio_app::updates::view)
    }

    /// 持っている作品を集める裏の処理を始める（終わったら AS Patch Finder に渡す URL ができる）。答えは処理の id
    pub fn start_check(&self) -> Result<JobId<AsHandoff>, String> {
        self.run("AS で更新を調べる", true, ludifolio_app::updates::start_check)
    }

    /// AS Patch Finder で保存した結果（TSV の中身）を読み込む。答えは作品の数
    pub fn import_tsv(&self, text: &str) -> Result<usize, String> {
        self.run("AS の結果を読み込む", true, |app| {
            ludifolio_app::updates::import_tsv(app, text)
        })
    }

    /// フォルダ名の版を直したときの名前（変えない）
    pub fn preview_rename(&self, code: &str, version: &str) -> Result<NamePreview, String> {
        self.run("フォルダ名の版を下見する", true, |app| {
            ludifolio_app::updates::preview_rename(app, code, version)
        })
    }

    /// フォルダ名の版を直す
    pub fn rename_version(&self, code: &str, version: &str) -> Result<Renamed, String> {
        self.run("フォルダ名の版を直す", true, |app| {
            ludifolio_app::updates::rename_version(app, code, version)
        })
    }

    /// 日付から見て「新しい版かも」と出た作品を、同じ版だと確かめたことにする（on が偽なら取り消す）
    pub fn mark_same(&self, code: &str, on: bool) -> Result<(), String> {
        self.run("同じ版の印を付ける", true, |app| {
            ludifolio_app::updates::mark_same(app, code, on)
        })
    }

    /// フォルダ名を変えた記録で元に戻す
    pub fn undo_rename(&self, log: &str) -> Result<Undone, String> {
        self.run("フォルダ名を戻す", true, |app| {
            ludifolio_app::updates::undo_rename(app, log)
        })
    }

    /// 新しい版を取り込んだら何が起きるか（変えない）
    pub fn preview_new_version(&self, nv: &NewVersion) -> Result<NewVersionPreview, String> {
        self.run("新しい版の取り込みを下見する", true, |app| {
            ludifolio_app::import::preview_new_version(app, nv)
        })
    }

    /// 新しい版を取り込む裏の処理を始める。答えは処理の id
    pub fn start_new_version(&self, nv: &NewVersion, choice: ImportChoice) -> Result<JobId<Imported>, String> {
        self.run("新しい版を取り込む", true, |app| {
            ludifolio_app::import::start_new_version(app, nv, choice)
        })
    }

    /// セーブの退避先をエクスプローラーで開く
    pub fn open_save_backups(&self, dir: &str) -> Result<(), String> {
        self.run("退避先を開く", true, |app| ludifolio_app::tools::open_save_backups(app, dir))
    }

    // ---------- 照らし合わせ ----------

    pub fn check(&self) -> Result<CheckView, String> {
        self.run("照らし合わせを読む", false, ludifolio_app::check::view)
    }

    /// 照らし合わせる裏の処理を始める（reuse：前回の手元の候補を使う）。答えは処理の id
    pub fn start_check_run(&self, reuse: bool) -> Result<JobId<Checked>, String> {
        self.run("照らし合わせる", true, |app| ludifolio_app::check::start_run(app, reuse))
    }

    /// この候補で合っている（same）・別の作品だと覚える。答えは覚えたあとの一覧
    pub fn check_link(&self, code: &str, same: bool) -> Result<CheckView, String> {
        self.run("候補を覚える", true, |app| ludifolio_app::check::link(app, code, same))
    }

    /// 選んだ作品のブックマークを消す
    pub fn check_delete(&self, codes: &[String]) -> Result<Vec<WriteResult>, String> {
        self.run("ブックマークを消す", true, |app| ludifolio_app::check::delete(app, codes))
    }

    /// 「持っていない作品を AS で検索」の結果（TSV の中身）を読み込む。答えは作品の数
    pub fn import_check_tsv(&self, text: &str) -> Result<usize, String> {
        self.run("AS の結果を読み込む", true, |app| {
            ludifolio_app::updates::import_check_tsv(app, text)
        })
    }

    /// 「持っていない作品を AS で検索」で開くページ
    pub fn wish_search_url(&self, codes: &[&str]) -> String {
        ludifolio_app::updates::wish_search_url(&self.app, codes)
    }

    /// 気になる作品の AS の結果が届いた様子
    pub fn wish_arrival(&self) -> WishArrival {
        ludifolio_app::updates::wish_arrival(&self.app)
    }

    /// AS で見つかった作品をサブフォルダ（name）へまとめる下見（変えない）
    pub fn as_move_preview(&self, name: &str) -> Result<MovePreview, String> {
        self.run("まとめる下見をする", true, |app| {
            ludifolio_app::bookmark_tools::as_move_preview(app, name, "")
        })
    }

    pub fn as_move_apply(&self, plan_id: &str) -> Result<Vec<WriteResult>, String> {
        self.run("ブックマークをまとめる", true, |app| {
            ludifolio_app::bookmark_tools::as_move_apply(app, plan_id)
        })
    }

    // ---------- ブックマークを書き換える（拡張機能の手順） ----------

    /// 拡張機能で書き換える操作（id）の step 回目を Edge で開く
    pub fn bookmark_op_open(&self, id: &str, step: usize) -> Result<String, String> {
        self.run("Edge で開く", true, |app| ludifolio_app::check::op_open(app, id, step as i64))
    }

    /// Edge がブックマークを書き出すのを待つ（最大 10 秒。その間もほかの操作は動く）。答えはファイルが書き換わったか
    pub fn bookmark_op_done(&self, id: &str, step: usize) -> Result<bool, String> {
        const LABEL: &str = "Edge の書き出しを待つ";
        let w = self.run(LABEL, true, |app| ludifolio_app::check::op_wait(app, id, step as i64))?;
        server::run_waiting(&self.app, LABEL, || Ok(w.wait()))
    }

    // ---------- ブックマーク ----------

    pub fn backups(&self) -> Result<BackupsView, String> {
        self.run("バックアップを読む", false, ludifolio_app::bookmark_tools::backups)
    }

    /// まとめて追加の下見をする裏の処理を始める。答えは処理の id
    pub fn start_bulk_preview(&self, b: &BulkAdd) -> Result<JobId<BulkPreview>, String> {
        self.run("まとめて追加の下見をする", true, |app| {
            ludifolio_app::bookmark_tools::start_bulk_preview(app, b)
        })
    }

    pub fn bulk_apply(&self, plan_id: &str) -> Result<Vec<WriteResult>, String> {
        self.run("まとめて追加する", true, |app| {
            ludifolio_app::bookmark_tools::bulk_apply(app, plan_id)
        })
    }

    /// バックアップ（name）で、ブックマークのファイル（target）を上書きする裏の処理を始める。答えは処理の id
    /// （Edge のブックマークは、Edge が全部終わるのを待ってから戻す）
    pub fn restore(&self, name: &str, target: &str) -> Result<JobId<Restored>, String> {
        self.run("バックアップから戻す", true, |app| {
            ludifolio_app::bookmark_tools::restore(app, name, target)
        })
    }

    pub fn open_backups(&self) -> Result<(), String> {
        self.run("バックアップの置き場を開く", true, ludifolio_app::bookmark_tools::open_backups)
    }

    // ---------- フォルダ名をそろえる ----------

    pub fn rename(&self) -> Result<RenameView, String> {
        self.run("フォルダ名の一覧を読む", false, |app| {
            Ok(ludifolio_app::tools::rename_view(app))
        })
    }

    /// 名前を変えるフォルダを集める裏の処理を始める。答えは処理の id
    pub fn start_rename_collect(&self) -> Result<JobId<RenameCollected>, String> {
        self.run("フォルダを集める", true, ludifolio_app::tools::start_rename_collect)
    }

    /// DLsite で検索する裏の処理を始める。答えは処理の id
    pub fn start_rename_search(&self) -> Result<JobId<RenameSearched>, String> {
        self.run("DLsite で検索する", true, |app| {
            ludifolio_app::tools::start_rename_search(app).map(|(id, _)| id)
        })
    }

    /// 作品名を取る裏の処理を始める（code が空なら、まだの番号を全部）。答えは処理の id
    pub fn start_rename_titles(&self, code: &str) -> Result<JobId<TitlesFetched>, String> {
        self.run("作品名を取る", true, |app| {
            ludifolio_app::tools::start_rename_titles(app, code)
        })
    }

    pub fn set_rename_code(&self, id: usize, generation: &str, text: &str) -> Result<CodeSet, String> {
        self.run("番号を入れる", true, |app| {
            ludifolio_app::tools::set_rename_code(app, id, generation, text)
        })
    }

    pub fn set_rename_manual(&self, id: usize, generation: &str, store: &str, title: &str) -> Result<RenameView, String> {
        self.run("作品名を入れる", true, |app| {
            ludifolio_app::tools::set_rename_manual(app, id, generation, store, title)
        })
    }

    pub fn apply_rename(&self, generation: &str, ids: &[i32]) -> Result<Applied, String> {
        self.run("フォルダ名を変える", true, |app| {
            ludifolio_app::tools::apply_rename(app, generation, ids)
        })
    }

    /// フォルダ名をそろえる画面から、名前を変えた記録で戻す
    pub fn undo_rename_list(&self, log: &str) -> Result<Undone, String> {
        self.run("フォルダ名を戻す", true, |app| ludifolio_app::tools::undo_rename(app, log))
    }

    // ---------- 重なった作品 ----------

    /// 重なった作品の一覧（code を渡すと、その作品を含む組だけ）
    pub fn dedupe(&self, code: &str) -> Result<DedupeView, String> {
        self.run("重なった作品を読む", false, |app| {
            Ok(ludifolio_app::tools::dedupe_view(app, code))
        })
    }

    pub fn start_dedupe_collect(&self) -> Result<JobId<DedupeCollected>, String> {
        self.run("重なった作品を探す", true, ludifolio_app::tools::start_dedupe_collect)
    }

    pub fn start_dedupe_delete(&self, d: &DedupeDelete) -> Result<JobId<DedupeDeleted>, String> {
        self.run("重なった作品を消す", true, |app| {
            ludifolio_app::tools::start_dedupe_delete(app, d)
        })
    }

    // ---------- 退避したセーブ ----------

    pub fn save_backups(&self) -> Result<Vec<SaveBackupView>, String> {
        self.run("退避したセーブを読む", false, |app| {
            Ok(ludifolio_app::tools::save_backups_view(app))
        })
    }

    /// 作品の、ゲームのフォルダの外の保存先（割り出せなければ None）
    pub fn outside_saves(&self, path: &str) -> Result<Option<OutsideView>, String> {
        self.run("ゲームのフォルダの外のセーブを見る", false, |app| {
            Ok(ludifolio_app::tools::outside_view(app, path))
        })
    }

    /// 戻す前の下見（変えない）
    pub fn preview_restore_saves(&self, id: &str, target: &str) -> Result<RestorePreview, String> {
        self.run("セーブを戻す下見をする", true, |app| {
            ludifolio_app::tools::preview_restore_saves(app, id, target)
        })
    }

    /// 作品の今のセーブを退避する裏の処理を始める。答えは処理の id
    pub fn start_backup_saves(&self, path: &str) -> Result<JobId<SavesBackedUp>, String> {
        self.run("セーブを退避する", true, |app| {
            ludifolio_app::tools::start_backup_saves(app, path)
        })
    }

    /// 退避したセーブを戻す裏の処理を始める。答えは処理の id
    pub fn start_restore_saves(&self, id: &str, target: &str) -> Result<JobId<SavesRestored>, String> {
        self.run("退避したセーブを戻す", true, |app| {
            ludifolio_app::tools::start_restore_saves(app, id, target)
        })
    }

    /// 退避したセーブ（id）のフォルダを開く
    pub fn open_save_backup(&self, id: &str) -> Result<(), String> {
        self.open_save_backups(&self.app.paths.save_backups.join(id).to_string_lossy())
    }

    // ---------- 裏の処理 ----------

    /// 裏の処理の様子
    pub fn job_status(&self, id: &str) -> Result<JobView, String> {
        self.run("裏の処理の様子を見る", false, |app| {
            ludifolio_app::server::job_status(app, id)
        })?
        .ok_or_else(|| "その処理はありません".to_string())
    }

    /// 裏の処理に「やめる」を頼む（終わっていれば何もしない）
    pub fn job_cancel(&self, id: &str) -> Result<bool, String> {
        self.run("裏の処理をやめる", false, |app| ludifolio_app::server::job_cancel(app, id))
    }

    // ---------- パッチ ----------

    /// 作品（フォルダ path）に当ててあるパッチ
    pub fn patches(&self, path: &str) -> Result<Vec<PatchView>, String> {
        self.run("当てたパッチを読む", false, |app| {
            Ok(ludifolio_app::import::patches_view(app, path))
        })
    }

    /// パッチを当てたらどうなるかを調べる裏の処理を始める（作品には触らない）。答えは処理の id
    pub fn start_patch_look(&self, path: &str, source: &str, password: Password) -> Result<JobId<PatchLook>, String> {
        self.run("パッチを調べる", true, |app| {
            ludifolio_app::import::start_patch_look(app, path, source, password)
        })
    }

    /// 調べたパッチ（id）を当てずにやめる
    pub fn cancel_patch(&self, id: &str) -> Result<(), String> {
        self.run("パッチをやめる", false, |app| ludifolio_app::import::cancel_patch(app, id))
    }

    /// 調べたパッチ（id）を当てる裏の処理を始める。答えは処理の id
    pub fn start_patch_apply(&self, id: &str) -> Result<JobId<PatchDone>, String> {
        self.run("パッチを当てる", true, |app| {
            ludifolio_app::import::start_patch_apply(app, id)
        })
    }

    /// 当てたパッチ（id）を元に戻す裏の処理を始める。答えは処理の id
    pub fn start_patch_undo(&self, path: &str, id: &str) -> Result<JobId<PatchReverted>, String> {
        self.run("パッチを元に戻す", true, |app| {
            ludifolio_app::import::start_patch_undo(app, path, id)
        })
    }

    // ---------- 片付ける ----------

    /// 選んだ作品を片付けたら何が起きるか（何も変えない）
    pub fn preview_remove_works(&self, paths: &[String]) -> Result<RemovePreview, String> {
        self.run("片付けの下見", false, |app| {
            ludifolio_app::tools::preview_remove_works(app, paths)
        })
    }

    /// 選んだ作品を片付ける裏の処理を始める（hard：ごみ箱が使えないものも消す）。答えは処理の id
    pub fn start_remove_works(&self, paths: &[String], hard: bool) -> Result<JobId<WorksRemoved>, String> {
        self.run("作品を片付ける", true, |app| {
            ludifolio_app::tools::start_remove_works(app, paths, hard)
        })
    }

    // ---------- 保存の置き場 ----------

    /// 起動してから、中身が壊れていて読めなかった保存ファイル
    pub fn broken_files(&self) -> Result<Vec<BrokenCopy>, String> {
        self.run("壊れた保存を探す", false, |app| Ok(server::broken_files(app)))
    }

    /// 保存の置き場（data）をエクスプローラーで開く
    pub fn open_data_dir(&self) -> Result<(), String> {
        self.run("保存の置き場を開く", true, server::open_data_dir)
    }

    // ---------- 選ぶ窓 ----------

    /// 選ぶ窓を出して、選ぶのを待つ（その間もほかの操作は動く）。窓は 1 つだけで、もう出ていれば何もしない（None）
    fn pick(&self, label: &str, f: impl FnOnce() -> Result<Option<String>, ApiError>) -> Result<Option<String>, String> {
        static OPEN: Mutex<()> = Mutex::new(());
        let _one = match OPEN.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(None),
        };
        server::run_waiting(&self.app, label, f)
    }

    /// フォルダを選ぶ窓。答えは選んだフォルダ（やめたら None）
    pub fn pick_folder(&self, title: &str) -> Result<Option<String>, String> {
        self.pick("フォルダを選ぶ", || ludifolio_app::shell::pick_folder(title))
    }

    /// ファイルを選ぶ窓。答えは選んだファイル（やめたら None）
    pub fn pick_file(&self, title: &str, kind: FileKind) -> Result<Option<String>, String> {
        // アーカイブは、落とし先から選べるようにする（設定を読めなくても、窓は出す）
        let dirs = self.settings().map(|s| s.arrival_dirs).unwrap_or_default();
        self.pick("ファイルを選ぶ", || ludifolio_app::shell::pick_file(title, kind, &dirs))
    }
}

/// AS のページを Edge で開く（AS Patch Finder は Edge の拡張機能）。Edge で開けなければ、ふだんのブラウザで開く
pub fn open_in_edge(url: String) {
    std::thread::spawn(move || {
        if !platform::sys::shell_open("msedge.exe", Some(&url)) {
            platform::sys::shell_open(&url, None);
        }
    });
}

/// ふだんのブラウザで開く（Release のページなど）
pub fn open_url(url: String) {
    std::thread::spawn(move || {
        platform::sys::shell_open(&url, None);
    });
}

/// GitHub に最新の Release を尋ね、結果を書く。答えは新しい知らせの状態。
/// 尋ねる間（最大 15 秒）はほかの操作を止めないよう、尋ねるのは操作の外で行う。裏のスレッドから呼ぶ
pub fn check_version_now(api: &Api) -> Result<View, String> {
    api.version_act(&Action::record(ludifolio_app::version_check::fetch_latest()))
}

/// URL の ?a=b の値にする（%XX にする）
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 選ぶ窓を出している間も、ほかの操作が動く。窓は 1 つだけ。終わる途中なら出さない
    #[test]
    fn other_operations_run_while_picking() {
        let api = crate::testkit::api(&crate::testkit::temp_dir("gui-api-pick"));
        let got = api.pick("選ぶ", || {
            assert!(api.app.serial.try_lock().is_ok(), "順番を持ったまま待っている");
            assert_eq!(api.playing(), Ok(vec![]));
            // もう 1 つは出さない
            assert_eq!(api.pick("選ぶ", || panic!("2 つ目の窓")), Ok(None));
            Ok(Some("選んだもの".into()))
        });
        assert_eq!(got, Ok(Some("選んだもの".to_string())));
        api.app.life().running = false;
        assert!(api.pick("選ぶ", || panic!("終わる途中の窓")).is_err());
    }

    #[test]
    fn encode_like_encode_uri_component() {
        assert_eq!(encode("C:\\a b\\Bookmarks"), "C%3A%5Ca%20b%5CBookmarks");
        assert_eq!(encode("日"), "%E6%97%A5");
        assert_eq!(encode("a-_.~"), "a-_.~");
    }
}
