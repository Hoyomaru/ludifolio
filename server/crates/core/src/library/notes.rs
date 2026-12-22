// ライブラリの印とメモ（library-notes.json の読み書き・印とメモ・起動する exe を決める）。owned-library.ps1 から。
// 目録と、名前を変えた・消したあとの書き換えは mod.rs にある。

use super::now_text;
use crate::fsx;
use crate::pathsep::SEP;
use crate::settings::read_saved;
use crate::title::{ci_eq, ci_key, lower_invariant, upper_invariant};
use crate::values::{get_ci, ps_string, truthy};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

// ---------- 2. 印とメモ ----------

/// 印（鍵, 画面の名前）
pub const MARKS: [(&str, &str); 4] = [
    ("playing", "遊びかけ"),
    ("cleared", "クリア済み"),
    ("later", "あとで遊ぶ"),
    ("dropped", "やめた"),
];
pub const MEMO_MAX: usize = 500;

/// 作品の鍵：番号があれば番号（名前を変えても・集め直しても同じ。RJ番号は大文字、「Steam 1234560」などお店の番号はそのまま）、
/// なければ小文字のパス
pub fn library_key(code: &str, path: &str) -> String {
    if crate::stores::is_store_code(code) {
        return code.to_string();
    }
    if !code.is_empty() {
        return upper_invariant(code);
    }
    format!("path:{}", lower_invariant(path.trim_end_matches(SEP)))
}

/// 作品ごとの記録（印・メモ・起動する exe・変えた日時）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    pub mark: String,
    pub memo: String,
    pub exe: String,
    pub at: String,
}

impl Note {
    /// 印・メモ・exe のどれかがあるか（なければ記録から消す）
    pub fn used(&self) -> bool {
        !self.mark.is_empty() || !self.memo.is_empty() || !self.exe.is_empty()
    }
}

/// 鍵 → 記録。鍵は PowerShell の @{} と同じく大文字小文字を区別しない（元の鍵も覚える）
#[derive(Debug, Clone, Default)]
pub struct Notes {
    items: HashMap<String, (String, Note)>,
}

impl Notes {
    pub fn get(&self, key: &str) -> Option<&Note> {
        self.items.get(&ci_key(key)).map(|x| &x.1)
    }
    pub fn contains(&self, key: &str) -> bool {
        self.items.contains_key(&ci_key(key))
    }
    /// 置く（同じ鍵があれば元の鍵のまま中身だけ変える）
    pub fn set(&mut self, key: &str, n: Note) {
        match self.items.get_mut(&ci_key(key)) {
            Some(x) => x.1 = n,
            None => {
                self.items.insert(ci_key(key), (key.to_string(), n));
            }
        }
    }
    pub fn remove(&mut self, key: &str) -> Option<Note> {
        self.items.remove(&ci_key(key)).map(|x| x.1)
    }
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

fn note_of(v: &Value) -> Note {
    let f = |name: &str| v.as_object().and_then(|o| get_ci(o, name)).cloned().unwrap_or(Value::Null);
    Note {
        mark: ps_string(&f("mark")),
        memo: ps_string(&f("memo")),
        exe: ps_string(&f("exe")),
        at: ps_string(&f("at")),
    }
}

/// library-notes.json（形: { items: { 鍵: { mark; memo; exe; at } } }）。
/// ないときは空。壊れていたら横に写して空。読めなければ Err。前の版が書いた遊んだ時間（playSeconds・lastPlayed・playCount）は読まない（次に書くときに消える）
pub fn read_notes(path: &Path) -> Result<Notes, crate::error::ReadError> {
    let mut notes = Notes::default();
    let Some(v) = read_saved(path)? else { return Ok(notes) };
    if let Some(o) = v
        .as_object()
        .and_then(|o| get_ci(o, "items"))
        .filter(|x| truthy(x))
        .and_then(Value::as_object)
    {
        for (k, n) in o {
            notes.set(k, note_of(n));
        }
    }
    Ok(notes)
}

pub fn save_notes(path: &Path, notes: &Notes) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    // 印・メモ・exe のどれもないもの（前の版の遊んだ時間だけだったもの）は書かない
    let mut list: Vec<&(String, Note)> = notes.items.values().filter(|x| x.1.used()).collect();
    list.sort_by(|a, b| ci_key(&a.0).cmp(&ci_key(&b.0)).then_with(|| a.0.cmp(&b.0)));
    let mut items = Map::new();
    for (k, n) in list {
        items.insert(k.clone(), json!({ "mark": n.mark, "memo": n.memo, "exe": n.exe, "at": n.at }));
    }
    let text = serde_json::to_string_pretty(&json!({ "items": items })).map_err(std::io::Error::other)?;
    fsx::write_text_safely(path, &text)
}

static NEWLINES_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[\r\n]+").unwrap());

/// 印（MARKS の鍵か空）と 1 行のメモ（改行は空白に、前後の空白は取る、500 字まで）を付ける。
/// 全部空になり、起動する exe もなければ消す
pub fn set_note(notes: &mut Notes, key: &str, mark: &str, memo: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("作品が指定されていません。".into());
    }
    let mark = mark.trim();
    // [ordered]@{} の Contains は大文字小文字を区別しない
    if !mark.is_empty() && !MARKS.iter().any(|(k, _)| ci_eq(k, mark)) {
        return Err(format!("知らない印です（{mark}）。"));
    }
    let text = NEWLINES_RE.replace_all(memo, " ").trim().to_string();
    let len = text.encode_utf16().count();
    if len > MEMO_MAX {
        return Err(format!("メモは {MEMO_MAX} 字までです（今 {len} 字）。"));
    }
    let mut n = notes.get(key).cloned().unwrap_or_default();
    n.mark = mark.to_string();
    n.memo = text;
    n.at = now_text();
    if !n.used() {
        notes.remove(key);
        return Ok(());
    }
    notes.set(key, n);
    Ok(())
}

/// 起動する exe（作品のフォルダからの相対パス）を覚える。印・メモはそのまま
pub fn set_exe(notes: &mut Notes, key: &str, exe: &str) {
    let mut n = notes.get(key).cloned().unwrap_or_default();
    n.exe = exe.to_string();
    n.at = now_text();
    notes.set(key, n);
}
