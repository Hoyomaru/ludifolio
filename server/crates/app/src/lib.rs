// Ludifolio の App の状態と操作：画面が呼ぶ型のある操作（server::run）・HTTP の 3 本（Incoming → Outgoing の dispatch）・裏の処理の後始末・終わり方の見張り。
// HTTP の部品は持たない（受け口は crates/http）。中身（判定など）は crates/core

pub mod args;
pub mod arrivals;
pub mod bookmark_tools;
pub mod changes;
pub mod check;
pub mod dlsite_news;
pub mod heronite;
pub mod import;
pub mod library;
pub mod old_data;
pub mod playnite;
pub mod server;
pub mod settings;
pub mod shell;
#[cfg(test)]
mod testutil;
pub mod tools;
pub mod updates;
pub mod version_check;
pub mod watch;
pub mod web;

// 中身は crates/core（ludifolio_core）。今までどおり crate::title のように呼べるようにする
pub use ludifolio_core::jobs;
use ludifolio_core::{bookmark_file, covers, dedupe, fsx, identify, owned, playtime, rename, stores, title, values, wishlist, work_info};
