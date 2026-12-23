// ほかの OS（Linux など）での代わり。windows/ui.rs と関数の名前と形をそろえる。
// 選ぶ窓・ショートカット・知らせの窓は出せない（失敗にするか、標準エラーに書く）

pub use crate::types::{BoxIcon, Pick};
use std::path::{Path, PathBuf};

/// デスクトップのフォルダ（$HOME/Desktop）
pub fn desktop_dir() -> Option<PathBuf> {
    profile_dir().map(|h| h.join("Desktop"))
}

/// ユーザーのフォルダ（$HOME）
pub fn profile_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// 選ぶ窓は出せない
pub fn pick(_kind: Pick, _title: String, _folder: Option<PathBuf>, _caption: &str) -> Result<Option<String>, String> {
    Err("この OS では選ぶ窓を出せません".into())
}

/// ショートカットは作れない
pub fn create_shortcut(_lnk: &Path, _target: &Path, _work_dir: &Path, _description: &str) -> Result<(), String> {
    Err("この OS ではショートカットを作れません".into())
}

pub fn shortcut_target(_lnk: &Path) -> Result<String, String> {
    Err("この OS ではショートカットを読めません".into())
}

/// 知らせの窓の代わり（標準エラーに書く）
pub fn note_box(text: &str, caption: &str, _icon: BoxIcon) {
    eprintln!("{caption}: {text}");
}

/// 聞けないので「いいえ」
pub fn ask_box(text: &str, caption: &str) -> bool {
    eprintln!("{caption}: {text}");
    false
}
