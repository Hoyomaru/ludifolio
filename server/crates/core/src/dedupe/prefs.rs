// Unity の PlayerPrefs：Windows ではレジストリの HKEY_CURRENT_USER\Software\会社名\作品名 に置かれる（Unity の PlayerPrefs の説明）。
// 進み具合をここに書く作品があるので、ファイルのセーブと一緒に退避して戻す。
// 退避の中では %HKCU%\PlayerPrefs.json の 1 つのファイルにする。
// 画面の大きさなど、Unity が自分で書く値（どの作品にもある）はセーブとみなさず、戻すときも触らない

use super::outside::REGISTRY;
use crate::fsx;
use crate::pathsep::SEP;
use crate::rename::join;
use crate::settings::read_json;
use platform::reg::{self, RegValue};
use serde_json::{Value, json};
use std::path::Path;
use std::time::SystemTime;

/// 作品の PlayerPrefs（Unity が自分で書く値は除く）
#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    /// レジストリの鍵（Software\会社名\作品名）
    pub key: String,
    /// 値。鍵がない・Unity が書いた値しかないときは空
    pub values: Vec<RegValue>,
    /// 最後に書いた日時
    pub modified: Option<SystemTime>,
}

impl Prefs {
    pub fn bytes(&self) -> u64 {
        self.values.iter().map(|v| v.data.len() as u64).sum()
    }

    /// 名前の順の値（比べるため）
    pub(super) fn sorted(&self) -> Vec<&RegValue> {
        let mut v: Vec<&RegValue> = self.values.iter().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.values.iter().map(|v| v.name.clone()).collect()
    }
}

/// Unity が自分で書く値の名前の頭（画面の大きさ・画質・解析の印）
const UNITY_OWN: [&str; 4] = ["Screenmanager ", "UnityGraphicsQuality", "UnitySelectMonitor", "unity."];

/// 鍵 key の PlayerPrefs を読む
pub(super) fn read_prefs(key: &str) -> Result<Prefs, String> {
    let found = reg::read(key).map_err(|e| format!("レジストリの {key} を読めません（{}）", fsx::error_text(&e)))?;
    let (mut values, modified) = found.map_or((Vec::new(), None), |k| (k.values, k.modified));
    values.retain(|v| !UNITY_OWN.iter().any(|own| v.name.starts_with(own)));
    Ok(Prefs {
        key: key.to_string(),
        values,
        modified,
    })
}

/// 退避（作品の退避のフォルダ）の中の、PlayerPrefs のファイルの場所
pub(super) fn prefs_rel() -> String {
    format!("{REGISTRY}{SEP}PlayerPrefs.json")
}

/// 退避（フォルダ backup）に、PlayerPrefs を書く
pub(super) fn save_prefs(backup: &str, p: &Prefs) -> Result<(), String> {
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let values: Vec<Value> = p
        .values
        .iter()
        .map(|v| json!({ "name": v.name, "type": v.kind, "data": hex(&v.data) }))
        .collect();
    let text = serde_json::to_string_pretty(&json!({ "key": p.key, "values": values })).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(join(backup, REGISTRY))
        .and_then(|()| fsx::write_text_safely(Path::new(&join(backup, &prefs_rel())), &text))
        .map_err(|e| fsx::error_text(&e))
}

/// 退避（フォルダ backup）の中の PlayerPrefs を読む
pub(super) fn load_prefs(backup: &str) -> Result<Prefs, String> {
    let v = read_json(Path::new(&join(backup, &prefs_rel())))?;
    let byte = |i: usize, s: &str| s.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok());
    let value = |v: &Value| -> Option<RegValue> {
        let hex = v.get("data")?.as_str()?;
        Some(RegValue {
            name: v.get("name")?.as_str()?.to_string(),
            kind: u32::try_from(v.get("type")?.as_u64()?).ok()?,
            data: (0..hex.len().next_multiple_of(2))
                .step_by(2)
                .map(|i| byte(i, hex))
                .collect::<Option<Vec<u8>>>()?,
        })
    };
    let read = || -> Option<Prefs> {
        Some(Prefs {
            key: v.get("key")?.as_str()?.to_string(),
            values: v.get("values")?.as_array()?.iter().map(value).collect::<Option<Vec<_>>>()?,
            modified: None,
        })
    };
    read().ok_or_else(|| "PlayerPrefs.json の形が違います".into())
}

/// 今の値（now）を消して、values を書く
pub(super) fn swap_prefs(now: &Prefs, values: &[RegValue]) -> Result<(), String> {
    reg::change(&now.key, &now.names(), values).map_err(|e| format!("レジストリの {}：{}", now.key, fsx::error_text(&e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    #[test]
    fn file_round_trip_and_broken() {
        let d = temp_dir("prefs-file");
        let dir = d.to_string_lossy().into_owned();
        let p = Prefs {
            key: r"Software\架空の会社\架空の庭".into(),
            values: vec![
                RegValue {
                    name: "進み_h1".into(),
                    kind: 3,
                    data: vec![0, 10, 255],
                },
                RegValue {
                    name: "空_h2".into(),
                    kind: 3,
                    data: vec![],
                },
            ],
            modified: None,
        };
        save_prefs(&dir, &p).unwrap();
        assert_eq!(load_prefs(&dir).unwrap(), p);
        assert_eq!(p.bytes(), 3);
        for broken in [
            "{}",
            r#"{"key":"x","values":[{"name":"a","type":3,"data":"0"}]}"#,
            r#"{"key":"x","values":[{"name":"a","type":3,"data":"あ"}]}"#,
            "壊れた",
        ] {
            std::fs::write(join(&dir, &prefs_rel()), broken).unwrap();
            assert!(load_prefs(&dir).is_err(), "{broken}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
