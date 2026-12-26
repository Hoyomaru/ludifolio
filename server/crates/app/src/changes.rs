// ゲームフォルダの中のものを動かした（名前を変えた・戻した・新しい版を取り込んだ）・消したあとの後始末。
// 場所を覚えている所（更新の一覧・ライブラリ・重なった作品・照らし合わせの候補）を、どの操作のあとも同じようにそろえる。
// フォルダを動かす・消す操作を足したら、最後に after_folder_changes を呼ぶ（links.json は、動かす処理の中でもう直してある）

use crate::server::App;
use crate::updates::{self, WebState};
use std::path::Path;

/// 変わったこと（パスの組はどれも、作品のフォルダかアーカイブ）
#[derive(Default)]
pub struct FolderChanges<'a> {
    /// 動かした（元の場所, 今の場所）
    pub moves: &'a [(String, String)],
    /// 消した（消したもの, 残したほう。残したものがなければ空）
    pub removed: &'a [(String, String)],
    /// 中身が変わったもの（大きさとセーブを数え直し、ファイルの日付を読み直す）
    pub rescan: &'a [String],
    /// 更新の一覧に、あわせてすること（名前を変えた記録を覚えるなど）
    pub also: Option<&'a dyn Fn(&mut WebState)>,
}

/// 後始末をする。フォルダはもう変わったので、直せない所があっても残りは続ける。戻り値は画面に出す知らせ
pub fn after_folder_changes(app: &App, c: &FolderChanges) -> Vec<String> {
    let notes = updates::follow_changes(app, c.moves, c.removed, c.rescan, c.also)
        .into_iter()
        .collect();
    crate::library::update_after_changes(app, c.moves, c.removed, c.rescan);
    crate::tools::follow_in_dedupe(app, c.moves);
    crate::check::clear_candidates(app);
    notes
}

/// 本当に動いたか（元の場所になく、今の場所にある）。古い版を残して取り込んだときは、元の場所にもある
pub(crate) fn is_moved(old: &str, new: &str) -> bool {
    !new.is_empty() && !Path::new(old).exists() && Path::new(new).exists()
}
