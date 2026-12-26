// ほかの OS での代わり。レジストリはないので、いつも「鍵がない」と答える（windows/reg.rs と関数の名前と形をそろえる）

pub use crate::types::{RegKey, RegValue};
use std::io;

pub fn read(_path: &str) -> io::Result<Option<RegKey>> {
    Ok(None)
}

pub fn change(_path: &str, _remove: &[String], _set: &[RegValue]) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn delete_tree(_path: &str) -> io::Result<()> {
    Ok(())
}
