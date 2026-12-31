// Ludifolio の中身（判定・ファイルの読み書き・名前をそろえる処理など）。
// 画面・HTTP・App の状態は持たない（それは crates/bin）。Linux でもテストする（CI の core）。
// 答えが Windows と変わりうるテスト（並び・短い名前・文字コード・ごみ箱・プロセス）は #[cfg(windows)] にしてある

pub mod arrivals;
pub mod bookmark_file;
pub mod covers;
pub mod dedupe;
pub mod dlsite_news;
pub mod error;
pub mod fsx;
pub mod heronite;
pub mod html_entities;
pub mod identify;
pub mod ids;
pub mod jobs;
pub mod library;
pub mod owned;
pub mod patching;
pub mod pathsep;
pub mod patterns;
pub mod playtime;
pub mod rename;
pub mod settings;
pub mod stores;
#[doc(hidden)]
pub mod testutil;
pub mod title;
pub mod updates;
pub mod values;
pub mod version_check;
pub mod wishlist;
pub mod work_date;
pub mod work_info;
