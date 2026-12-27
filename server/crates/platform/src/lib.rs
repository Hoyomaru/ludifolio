//! Ludifolio の OS の部品。
//!
//! - `sys`：名前付き Mutex、プロセス、ファイルの名前と属性、文字コード、並び、ごみ箱、ファイルを開く、知らせの窓（エラー）
//! - `reg`：レジストリの、利用者の鍵の値
//! - `clock`：日付と時刻（どの OS でも同じ）
//! - `ui`：フォルダ・ファイルを選ぶ窓、ショートカット、デスクトップの場所、知らせの窓
//!
//! どれも、Windows では Windows の API を使い（`windows/`）、ほかの OS ではテストのための代わりを使う（`portable/`）。
//! 関数の名前と形は両方で同じにしてあり、使う側は `cfg` を書かずに呼べる。
//! 代わりの答えは Windows と同じとは限らない（並び・短い名前・文字コード・ごみ箱・プロセス）。
//! 答えが Windows と変わりうるもののテストは、Windows でだけ回す（docs/dev/history.md）。

pub mod clock;
mod types;

#[cfg_attr(windows, path = "windows/sys.rs")]
#[cfg_attr(not(windows), path = "portable/sys.rs")]
pub mod sys;

#[cfg_attr(windows, path = "windows/reg.rs")]
#[cfg_attr(not(windows), path = "portable/reg.rs")]
pub mod reg;

#[cfg_attr(windows, path = "windows/ui.rs")]
#[cfg_attr(not(windows), path = "portable/ui.rs")]
pub mod ui;

#[cfg(test)]
mod testutil;
