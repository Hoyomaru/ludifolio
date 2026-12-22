// 操作や中身の処理が返す失敗（画面に出す文言・HTTP の答えにするのは crates/app の server.rs）

#[derive(Debug)]
pub enum ApiError {
    /// 利用者向けの文言（400 の { error }）
    User(String),
    /// バグ（中身を記録に書いて 500）
    Bug(String),
}

/// 保存したファイルを読めなかった（settings::read_saved）。中身は画面に出す文言。
/// これが返ったら、読んだつもりの空の中身で上書きしない（前に覚えた分が消えるため）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError(pub String);

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReadError {}

impl From<ReadError> for ApiError {
    fn from(e: ReadError) -> Self {
        ApiError::User(e.0)
    }
}

impl From<ReadError> for crate::jobs::JobError {
    fn from(e: ReadError) -> Self {
        crate::jobs::JobError::User(e.0)
    }
}

impl From<ReadError> for String {
    fn from(e: ReadError) -> Self {
        e.0
    }
}

impl From<ReadError> for std::io::Error {
    fn from(e: ReadError) -> Self {
        std::io::Error::other(e)
    }
}
