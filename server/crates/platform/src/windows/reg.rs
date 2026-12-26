// レジストリの、利用者の鍵（HKEY_CURRENT_USER の下）の値を読む・入れ替える（Unity のゲームの PlayerPrefs の退避で使う）。
// ほかの OS の代わりは portable/reg.rs

use crate::sys::wide;
pub use crate::types::{RegKey, RegValue};
use std::io;
use std::ptr::{null, null_mut};
use std::time::{Duration, SystemTime};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, FILETIME};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW,
    RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegSetValueExW,
};

/// 開いた鍵（手放すと閉じる）
struct Open(HKEY);

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: 開いたときに受け取った鍵を 1 回だけ閉じる
        unsafe { RegCloseKey(self.0) };
    }
}

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

fn time_of(ft: FILETIME) -> Option<SystemTime> {
    let ticks = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    // 1601 年から 1970 年まで（100 ナノ秒）
    let since = ticks.checked_sub(116_444_736_000_000_000)?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(since.checked_mul(100)?))
}

/// 鍵 path（Software\… の形）の値。鍵がなければ None
pub fn read(path: &str) -> io::Result<Option<RegKey>> {
    let name = wide(path);
    let mut h: HKEY = null_mut();
    // SAFETY: name は 0 で終わる UTF-16。開けたら h に鍵が入る
    match unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, name.as_ptr(), 0, KEY_READ, &mut h) } {
        ERROR_FILE_NOT_FOUND => return Ok(None),
        code => check(code)?,
    }
    let key = Open(h);
    let mut ft = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut max_name, mut max_data) = (0u32, 0u32);
    // SAFETY: 要らない所は null。ほかは書ける変数を渡す
    check(unsafe {
        RegQueryInfoKeyW(
            key.0,
            null_mut(),
            null_mut(),
            null(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut max_name,
            &mut max_data,
            null_mut(),
            &mut ft,
        )
    })?;
    let mut values = Vec::new();
    let (mut name_buf, mut data) = (vec![0u16; max_name as usize + 1], vec![0u8; max_data as usize]);
    loop {
        let (mut name_len, mut kind, mut len) = (name_buf.len() as u32, 0u32, data.len() as u32);
        // SAFETY: 名前と中身の入れ物の大きさを、いっしょに渡している
        let code = unsafe {
            RegEnumValueW(
                key.0,
                values.len() as u32,
                name_buf.as_mut_ptr(),
                &mut name_len,
                null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut len,
            )
        };
        match code {
            ERROR_NO_MORE_ITEMS => break,
            // 数えたあとで、もっと長い値が書かれた
            ERROR_MORE_DATA => {
                name_buf.resize(name_buf.len() * 2, 0);
                data.resize((data.len() * 2).max(len as usize), 0);
                continue;
            }
            code => check(code)?,
        }
        values.push(RegValue {
            name: String::from_utf16_lossy(&name_buf[..name_len as usize]),
            kind,
            data: data[..len as usize].to_vec(),
        });
    }
    Ok(Some(RegKey {
        values,
        modified: time_of(ft),
    }))
}

/// 鍵 path の値のうち remove の名前のものを消し、set を書く。鍵がなければ作る
pub fn change(path: &str, remove: &[String], set: &[RegValue]) -> io::Result<()> {
    let name = wide(path);
    let mut h: HKEY = null_mut();
    // SAFETY: name は 0 で終わる UTF-16。作れたら h に鍵が入る
    check(unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            name.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            null(),
            &mut h,
            null_mut(),
        )
    })?;
    let key = Open(h);
    for n in remove {
        let n = wide(n);
        // SAFETY: n は 0 で終わる UTF-16
        match unsafe { RegDeleteValueW(key.0, n.as_ptr()) } {
            ERROR_FILE_NOT_FOUND => {}
            code => check(code)?,
        }
    }
    for v in set {
        let n = wide(&v.name);
        // SAFETY: n は 0 で終わる UTF-16。中身は長さといっしょに渡す
        check(unsafe { RegSetValueExW(key.0, n.as_ptr(), 0, v.kind, v.data.as_ptr(), v.data.len() as u32) })?;
    }
    Ok(())
}

/// 鍵 path を、中の鍵ごと消す（テストの後始末）。なければ何もしない
pub fn delete_tree(path: &str) -> io::Result<()> {
    let name = wide(path);
    // SAFETY: name は 0 で終わる UTF-16
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, name.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        code => check(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip() {
        let base = format!(r"Software\Ludifolio-test-{}", std::process::id());
        let path = format!(r"{base}\架空の会社\作品");
        assert_eq!(read(&path).unwrap(), None);
        let v = |name: &str, kind: u32, data: &[u8]| RegValue {
            name: name.into(),
            kind,
            data: data.to_vec(),
        };
        let long = vec![7u8; 5000];
        change(
            &path,
            &[],
            &[v("進み_h1", 3, b"abc\0"), v("数_h2", 4, &[1, 0, 0, 0]), v("空_h3", 3, &[])],
        )
        .unwrap();
        change(&path, &["数_h2".into(), "ない".into()], &[v("長い_h4", 3, &long)]).unwrap();
        let k = read(&path).unwrap().unwrap();
        let mut got = k.values;
        got.sort_by(|a, b| a.name.cmp(&b.name));
        let mut want = vec![v("進み_h1", 3, b"abc\0"), v("空_h3", 3, &[]), v("長い_h4", 3, &long)];
        want.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(got, want);
        assert!(k.modified.unwrap().elapsed().unwrap() < Duration::from_secs(60));
        delete_tree(&base).unwrap();
        assert_eq!(read(&path).unwrap(), None);
        delete_tree(&base).unwrap();
    }
}
