// 重なった作品を片付ける処理のうち、ゲームの印・ゲームの本体の場所・セーブ探し（OwnedScan）・セーブを写す。
// owned-dedupe.ps1 と、owned-identify.ps1 の Test-GameFolder から。組を作る・消すは mod.rs と group.rs にある。

use super::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, is_user_dir_mark};
use crate::fsx;
use crate::pathsep::SEP;
use crate::rename::{join, strip_prefix_ci};
use crate::title::{ci_eq, ci_is_match};
use chrono::{DateTime, Local};
use fancy_regex::Regex;
use platform::sys;
use platform::sys::MetadataAttrs;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

// ---------- ゲームの印・本体の場所 ----------

/// 直下にゲームの印があるか：.exe ファイル、*_Data フォルダ、www フォルダ、data\System.json、Game.ini、package.json
pub fn is_game_folder(path: &str) -> bool {
    if path.is_empty() || !Path::new(path).is_dir() {
        return false;
    }
    let system_json = format!("data{SEP}System.json");
    if [system_json.as_str(), "Game.ini", "package.json"]
        .iter()
        .any(|r| Path::new(&join(path, r)).is_file())
    {
        return true;
    }
    if Path::new(&join(path, "www")).is_dir() {
        return true;
    }
    sys::has_match(path, "*.exe", false) || sys::has_match(path, "*_Data", true)
}

/// セーブのフォルダの名前（save・saves・savedata・save_data・savefile・savefiles・save data）
static SAVE_DIR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(save|saves|savedata|save_data|savefile|savefiles|save data)$").unwrap());
/// どこにあってもセーブとみなすファイル
static SAVE_FILE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\.(rpgsave|rmmzsave|sav)$)|(^save\d*\.(rvdata2|rvdata|rxdata)$)|(^save\d+\.lsd$)").unwrap());

pub fn is_save_dir_name(name: &str) -> bool {
    ci_is_match(&SAVE_DIR_RE, name)
}

/// どこにあってもセーブとみなすファイルの名前か
pub fn is_save_file_name(name: &str) -> bool {
    ci_is_match(&SAVE_FILE_RE, name)
}

/// 直下のフォルダ（パス, 名前）。読めなければ空
pub(super) fn sub_dirs(dir: &str) -> Vec<(String, String)> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let a = e.metadata().ok()?.file_attributes();
            (a & FILE_ATTRIBUTE_DIRECTORY != 0).then(|| {
                let name = e.file_name().to_string_lossy().into_owned();
                (join(dir, &name), name)
            })
        })
        .collect()
}

/// ゲームの本体の場所：path から 3 階層下までで、いちばん浅いところにある「印のあるフォルダ」。なければ path
pub fn game_root(path: &str) -> String {
    let mut level = vec![path.to_string()];
    for _depth in 0..=3 {
        if level.is_empty() {
            break;
        }
        if let Some(p) = level.iter().find(|p| is_game_folder(p)) {
            return p.clone();
        }
        let mut next: Vec<String> = Vec::new();
        for p in &level {
            for (d, name) in sub_dirs(p) {
                let reparse = fs::symlink_metadata(&d).map(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0);
                if reparse.unwrap_or(true) || is_save_dir_name(&name) {
                    continue;
                }
                next.push(d);
                if next.len() >= 200 {
                    break;
                }
            }
        }
        level = next;
    }
    path.to_string()
}

// ---------- セーブ探し（OwnedScan） ----------

pub const MAX_SAVE_FILES: usize = 20000;
/// 1 つの作品で、これを超えるセーブは自動で扱わない（セーブ以外が混ざっている恐れがあるため）
pub const SAVE_MAX_BYTES: u64 = 1 << 30;

#[derive(Debug, Clone)]
pub struct SaveFile {
    /// 作品のフォルダからの相対パス
    pub rel: String,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub size: u64,
    pub saves: Vec<SaveFile>,
    pub save_bytes: u64,
    pub too_many: bool,
    /// 開けなかった場所（最初の 1 つ。作品のフォルダからの相対パス）。ここにセーブがあっても見えていない
    pub unreadable: Option<String>,
}

impl Scan {
    fn cannot_read(&mut self, rel: &str) {
        if self.unreadable.is_none() {
            self.unreadable = Some(if rel.is_empty() { ".".into() } else { rel.into() });
        }
    }
}

/// 大きさを数えるついでに、セーブらしいファイルを集める。つなぎの先は見ない。アーカイブ（ファイル）は大きさだけ。
/// 開けない場所があれば unreadable に残して続ける（消す前に数えるときは、これがあれば消さない）。
/// 退避の中の %LOCALLOW% などのフォルダ（ゲームのフォルダの外のセーブ）は、中のものを全部セーブとみなす
pub fn scan_of(path: &str) -> Scan {
    scan(path, false, &[])
}

/// 中のファイルを全部セーブとみなして集める（ゲームのフォルダの外の、その作品の保存先）。直下の skip の名前のものは見ない
pub(super) fn scan_all(path: &str, skip: &[&str]) -> Scan {
    scan(path, true, skip)
}

fn scan(path: &str, all: bool, skip: &[&str]) -> Scan {
    let mut r = Scan::default();
    let p = Path::new(path);
    if p.is_file() {
        r.size = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        return r;
    }
    if !p.is_dir() {
        // ないのではなく、見られないだけのとき
        if fs::metadata(p).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
            r.cannot_read("");
        }
        return r;
    }
    // (場所, 中の相対パス, セーブのフォルダの中か)
    let mut stack: Vec<(String, String, bool)> = vec![(path.to_string(), String::new(), all)];
    while let Some((dir, rel, in_save)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            r.cannot_read(&rel);
            continue;
        };
        let mut dirs = Vec::new();
        for e in rd {
            let Ok(e) = e else {
                r.cannot_read(&rel);
                break;
            };
            let name = e.file_name().to_string_lossy().into_owned();
            if rel.is_empty() && skip.iter().any(|s| ci_eq(s, &name)) {
                continue;
            }
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}{SEP}{name}")
            };
            let Ok(m) = e.metadata() else {
                r.cannot_read(&child_rel);
                continue;
            };
            let a = m.file_attributes();
            if a & FILE_ATTRIBUTE_DIRECTORY != 0 {
                if a & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                    let save = in_save || is_save_dir_name(&name) || (rel.is_empty() && is_user_dir_mark(&name));
                    dirs.push((join(&dir, &name), child_rel, save));
                }
                continue;
            }
            let len = m.len();
            r.size += len;
            if !in_save && !ci_is_match(&SAVE_FILE_RE, &name) {
                continue;
            }
            if r.saves.len() >= MAX_SAVE_FILES {
                r.too_many = true;
                continue;
            }
            r.saves.push(SaveFile {
                rel: child_rel,
                len,
                modified: m.modified().ok(),
            });
            r.save_bytes += len;
        }
        stack.extend(dirs);
    }
    r
}

/// セーブの情報（ConvertTo-SaveInfo）
#[derive(Debug, Clone)]
pub struct SaveInfo {
    pub files: Vec<String>,
    pub count: usize,
    pub bytes: u64,
    /// いちばん新しい書き込み（読めなければ None＝.NET の DateTime.MinValue）
    pub latest: Option<SystemTime>,
    pub too_big: bool,
}

impl SaveInfo {
    /// latest を .NET の ToString('s')（ローカル時刻）の形で
    pub fn latest_text(&self) -> String {
        match self.latest {
            Some(t) => DateTime::<Local>::from(t).format("%Y-%m-%dT%H:%M:%S").to_string(),
            None => "0001-01-01T00:00:00".into(),
        }
    }
}

/// セーブがなければ None
pub fn save_info(scan: &Scan) -> Option<SaveInfo> {
    if scan.saves.is_empty() {
        return None;
    }
    Some(SaveInfo {
        files: scan.saves.iter().map(|f| f.rel.clone()).collect(),
        count: scan.saves.len(),
        bytes: scan.save_bytes,
        latest: scan.saves.iter().filter_map(|f| f.modified).max(),
        too_big: scan.too_many || scan.save_bytes > SAVE_MAX_BYTES,
    })
}

/// 作品のセーブ（アーカイブは見ない）
pub fn saves_of(path: &str) -> Option<SaveInfo> {
    save_info(&scan_of(path))
}

// ---------- セーブを写す ----------

/// src_root の中の rels を dest_root へ写す（行き先の相対パスは dest_rels、なければ同じ相対パス）。あるものは上書きしない（飛ばす）。
/// 写したあとで大きさを確かめる。戻り値 (写した数, 飛ばした数)。写せなければ Err
pub fn copy_save_files(src_root: &str, rels: &[String], dest_root: &str, dest_rels: Option<&[String]>) -> Result<(usize, usize), String> {
    let (mut copied, mut skipped) = (0, 0);
    let err = |e: std::io::Error| fsx::error_text(&e);
    for (i, rel) in rels.iter().enumerate() {
        let src = join(src_root, rel);
        let dst_rel = dest_rels.filter(|d| !d.is_empty()).and_then(|d| d.get(i)).unwrap_or(rel);
        let dst = join(dest_root, dst_rel);
        let dp = Path::new(&dst);
        if dp.exists() {
            skipped += 1;
            continue;
        }
        if let Some(parent) = dp.parent() {
            fs::create_dir_all(parent).map_err(err)?;
        }
        fs::copy(&src, dp).map_err(err)?;
        let sm = fs::metadata(&src).map_err(err)?;
        // 書き込みの日時も合わせる（Windows では写すときに付いてくる）。読み取り専用のファイルは書くために開けず、
        // 日時だけ合わなくても中身は写せているので、できなくても失敗にしない
        if let Ok(t) = sm.modified()
            && fs::metadata(dp).and_then(|m| m.modified()).ok() != Some(t)
        {
            let _ = fs::File::options().write(true).open(dp).and_then(|f| f.set_modified(t));
        }
        if fs::metadata(dp).map_err(err)?.len() != sm.len() {
            return Err(format!("写したファイルの大きさが合いません：{rel}"));
        }
        copied += 1;
    }
    Ok((copied, skipped))
}

/// 消すものの中のセーブ（作品のフォルダからの相対パス）を、残すもののゲームの本体の位置にそろえた相対パスにする。
/// ゲームの本体の外にあるセーブは、作品のフォルダからの相対パスのまま
pub fn save_target_rels(src_path: &str, rels: &[String], kept_path: &str) -> Vec<String> {
    map_rels(rels, &root_prefix(src_path), &root_prefix(kept_path))
}

/// 作品のフォルダの中の、ゲームの本体の場所（作品\ など。フォルダそのものなら空）
pub fn root_prefix(path: &str) -> String {
    let root = game_root(path);
    if root.len() > path.len() {
        format!("{}{SEP}", &root[path.trim_end_matches(SEP).len() + 1..])
    } else {
        String::new()
    }
}

/// 本体の場所が prefix の相対パスを、本体の場所が kept_prefix の相対パスに直す
pub(super) fn map_rels(rels: &[String], prefix: &str, kept_prefix: &str) -> Vec<String> {
    rels.iter()
        .map(|rel| {
            if prefix.is_empty() {
                format!("{kept_prefix}{rel}")
            } else if let Some(rest) = strip_prefix_ci(rel, prefix) {
                format!("{kept_prefix}{rest}")
            } else {
                rel.clone()
            }
        })
        .collect()
}
