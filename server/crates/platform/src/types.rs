// Windows とほかの OS で同じ形にする型と定数（sys・ui から公開する）

use chrono::{DateTime, Local};

/// 動いているプロセスの 1 つ（Toolhelp の写しから）
#[derive(Debug, Clone, PartialEq)]
pub struct ProcInfo {
    pub id: u32,
    pub parent_id: u32,
    /// exe のパス（取れなければ空）
    pub path: String,
    /// 作られた時刻（取れなければ None＝.NET の DateTime.MinValue）
    pub created: Option<DateTime<Local>>,
}

/// 起動したプロセスの番号と作られた時刻
pub type Launched = (u32, Option<DateTime<Local>>);

/// ファイルの属性（Windows の FILE_ATTRIBUTE_*。ほかの OS では近いものを作る）
pub const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// std::fs::Metadata にファイルの属性を足す（Windows の MetadataExt::file_attributes と同じ値）
pub trait MetadataAttrs {
    fn file_attributes(&self) -> u32;
}

/// std::process::Command に「窓を出さない」を足す（Windows の CREATE_NO_WINDOW。ほかの OS では何もしない）
pub trait HideWindow {
    fn hide_window(&mut self) -> &mut Self;
}

/// レジストリの値の 1 つ
#[derive(Debug, Clone, PartialEq)]
pub struct RegValue {
    pub name: String,
    /// 種類（REG_DWORD は 4、REG_BINARY は 3 など）
    pub kind: u32,
    pub data: Vec<u8>,
}

/// レジストリの鍵の中身
#[derive(Debug, Clone, PartialEq)]
pub struct RegKey {
    pub values: Vec<RegValue>,
    /// 最後に書いた日時
    pub modified: Option<std::time::SystemTime>,
}

/// 何を選ぶか
#[derive(Clone, Debug)]
pub enum Pick {
    Folder,
    /// filters は（見せる名前、*.zip;*.7z のような形）の組
    File {
        filters: Vec<(String, String)>,
    },
}
