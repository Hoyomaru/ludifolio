// 手元のフォルダの候補集めと照らし合わせ（owned-core.ps1 の Get-GameCandidates・Compare-Owned）、
// 確かめた対応（links.json。Read-OwnedLinks・Save-OwnedLinks・Update-OwnedLinks・Set-OwnedLink）

use crate::fsx;
use crate::patterns;
use crate::settings::read_saved;
use crate::title::{self, BestMatch, Cand, ci_eq, ci_is_match, ci_key, find_code, normalize_title};
use crate::values::{items, ps_string};
use crate::wishlist::Wish;
use fancy_regex::Regex;
use md5::{Digest, Md5};
use platform::sys;
use platform::sys::MetadataAttrs;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

// ---------- 候補集め ----------

/// ゲームの中によくあるフォルダ。作品名ではないので候補にせず、中にも入らない（2 段目から）
static GAME_INTERNAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&patterns::GAME_INTERNAL_DIR.to_lowercase()).unwrap());
/// ドライブの直下にある、Windows が使う隠しフォルダ（開けなくて当たり前なので数えない）
static SYSTEM_DIR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&patterns::SYSTEM_DIR.to_lowercase()).unwrap());

const ARCHIVE_EXT: [&str; 4] = [".zip", ".rar", ".7z", ".lzh"];
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// 新しい版の取り込みで、展開の途中に置く作業用のフォルダの名前の頭（古い版と同じフォルダに作る。最後は名前を変えるだけで済むように）。
/// ふつうは取り込みの終わりに消すが、途中で電源が落ちたときなどに残る。作品ではないので候補にしない
pub const IMPORT_TEMP_PREFIX: &str = ".gpt-import-";

/// 手元の作品の候補（フォルダか、アーカイブのファイル）
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// フォルダの名前（ファイルなら拡張子を外した名前）
    pub name: String,
    pub path: String,
    /// 名前の中の RJ 番号など
    pub code: Option<String>,
}

/// 候補の一覧と、比べるための形（同じ番号で並ぶ）
#[derive(Default)]
pub struct Candidates {
    pub list: Vec<Candidate>,
    pub cands: Vec<Cand>,
    /// 途中で止まった取り込みが残した作業用のフォルダ（IMPORT_TEMP_PREFIX。候補には入れない）
    pub leftovers: Vec<String>,
}

impl Candidates {
    pub fn len(&self) -> usize {
        self.list.len()
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    fn push(&mut self, name: String, path: String) {
        let code = find_code(&name);
        self.cands.push(Cand::new(normalize_title(&name)));
        self.list.push(Candidate { name, path, code });
    }
}

/// .NET の Path.GetExtension（最後の . から。. が最後なら空）
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// 名前の最後の部分（Split-Path -Leaf）
pub fn leaf(p: &str) -> &str {
    p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(p)
}

struct Walker {
    depth: i32,
    out: Candidates,
    bad: Vec<String>,
}

impl Walker {
    fn note_bad(&mut self, p: &str) {
        // ドライブの直下の、Windows が使う隠しフォルダ（ごみ箱・System Volume Information など）は、開けなくて当たり前なので数えない
        if ci_is_match(&SYSTEM_DIR_RE, leaf(p)) {
            return;
        }
        if !self.bad.iter().any(|b| b == p) {
            self.bad.push(p.to_string());
        }
    }

    /// dir の中を見る。shown は開けなかったときに知らせるパス（Get-ChildItem に渡した形のまま）
    fn collect(&mut self, dir: &Path, shown: &str, level: i32) {
        if level > self.depth {
            return;
        }
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(_) => {
                self.note_bad(shown);
                return;
            }
        };
        // Get-ChildItem と同じく、フォルダを先に、ファイルを後に（それぞれ Windows が返す順）
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for e in rd {
            let Ok(e) = e else {
                self.note_bad(shown);
                continue;
            };
            let is_dir = e.metadata().is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0);
            let name = e.file_name().to_string_lossy().into_owned();
            if is_dir { dirs.push(name) } else { files.push(name) }
        }
        for name in dirs {
            if level > 1 && ci_is_match(&GAME_INTERNAL_RE, &name) {
                continue;
            }
            let full = dir.join(&name);
            let full_s = full.to_string_lossy().into_owned();
            if name.starts_with(IMPORT_TEMP_PREFIX) {
                self.out.leftovers.push(full_s);
                continue;
            }
            self.out.push(name, full_s.clone());
            self.collect(&full, &full_s, level + 1);
        }
        for name in files {
            self.add_file(dir.join(&name), &name);
        }
    }

    fn add_file(&mut self, full: PathBuf, name: &str) {
        let (stem, ext) = split_ext(name);
        if ARCHIVE_EXT.iter().any(|a| a.eq_ignore_ascii_case(ext)) {
            self.out.push(stem.to_string(), full.to_string_lossy().into_owned());
        }
    }
}

/// ゲームフォルダの中の名前を集める（深さ depth まで）。戻り値: 候補と、開けなかったフォルダ（権限がない・パスが長すぎる など）。
/// 見つからないゲームフォルダは飛ばす（全部見つからなければエラー）
pub fn game_candidates(dirs: &[String], depth: i32) -> Result<(Candidates, Vec<String>), String> {
    let missing: Vec<&String> = dirs.iter().filter(|d| !Path::new(d).exists()).collect();
    if !dirs.is_empty() && missing.len() == dirs.len() {
        let list: Vec<&str> = missing.iter().map(|s| s.as_str()).collect();
        return Err(format!("ゲームフォルダが1つも見つかりません:\n{}", list.join("\n")));
    }
    let mut w = Walker {
        depth,
        out: Candidates::default(),
        bad: Vec::new(),
    };
    for d in dirs {
        let p = Path::new(d);
        if !p.exists() {
            continue;
        }
        // .NET Framework と同じく、~ のある短い名前（RUNNER~1 など）は長い名前に直す（候補のパスがそれで始まる）
        let full = sys::long_path(&std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
        if p.is_file() {
            // Get-ChildItem にファイルを渡すと、そのファイル自身が返る
            let name = full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if 1 <= depth {
                w.add_file(full.clone(), &name);
            }
            continue;
        }
        w.collect(&full, d, 1);
    }
    Ok((w.out, w.bad))
}

// ---------- 照らし合わせ ----------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckRow {
    pub code: String,
    pub url: String,
    pub title: String,
    /// owned（持っている）/ maybe（たぶん）/ notowned（持っていない）
    pub status: &'static str,
    /// 小数 2 けたに丸めたもの
    pub score: f64,
    pub how: &'static str,
    pub confirmed: bool,
    pub match_name: String,
    pub match_path: String,
    pub near_name: String,
    pub near_path: String,
}

pub const NO_TITLE: &str = "(タイトル不明)";

/// [Math]::Round(x, 2)（.NET Framework と同じく、100 倍して偶数への丸め）
fn round2(x: f64) -> f64 {
    (x * 100.0).round_ties_even() / 100.0
}

/// 気になるリストの作品ごとに、手元の候補でいちばん合うものを選ぶ。
/// links: 自分で確かめた対応。same の候補は「持っている」、diff の候補は似ていても選ばない
pub fn compare_owned(wishes: &[Wish], c: &Candidates, threshold: f64, links: Option<&Links>) -> Vec<CheckRow> {
    compare_owned_until(wishes, c, threshold, links, &|| false)
}

/// compare_owned と同じで、cancelled が真になったらすぐ終える（そのときの答えは途中のものなので、使わない）。
/// 作品どうしは左右しないので、いくつかを同時に比べる
pub fn compare_owned_until(
    wishes: &[Wish],
    c: &Candidates,
    threshold: f64,
    links: Option<&Links>,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Vec<CheckRow> {
    let mut by_code: HashMap<&str, usize> = HashMap::new();
    let mut by_path: HashMap<String, usize> = HashMap::new();
    for (i, x) in c.list.iter().enumerate() {
        if let Some(code) = &x.code {
            by_code.entry(code.as_str()).or_insert(i);
        }
        by_path.insert(ci_key(&x.path), i);
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    crate::identify::parallel_map(wishes, threads, |w| {
        if cancelled() {
            return CheckRow::default();
        }
        let (mut best, mut score, mut how, mut confirmed) = (None, 0.0, "", false);
        let same_path = links.and_then(|l| l.same_get(&w.code)).filter(|p| !p.is_empty());
        if let Some(i) = same_path.and_then(|p| by_path.get(&ci_key(p))) {
            (best, score, how, confirmed) = (Some(*i), 1.0, "確かめた対応", true);
        } else if let Some(&i) = by_code.get(w.code.as_str()) {
            (best, score, how) = (Some(i), 1.0, "RJ番号が一致");
        } else {
            let skip: Option<HashSet<usize>> = links
                .and_then(|l| l.diff_get(&w.code))
                .filter(|d| list_truthy(d))
                .map(|d| d.iter().filter_map(|p| by_path.get(&ci_key(p)).copied()).collect());
            // 片方がもう片方を含む（短い方が4文字以上）なら 0.85：「たぶん持っている」に入るよう、判定の厳しさの上限 0.95 より下にしてある
            let wn = Cand::new(normalize_title(&w.title));
            let BestMatch { index, score: s, exact } = title::best(&wn, &c.cands, 4, 0.85, skip.as_ref());
            if index.is_some() {
                (best, score, how) = (index, s, if exact { "作品名が一致" } else { "作品名が似ている" });
            }
        }
        // 「持っている」は RJ番号か作品名の完全一致（1.0）だけ。0.999 なのは小数の誤差よけ。似ているだけなら「たぶん」止まり
        let status = if score >= 0.999 {
            "owned"
        } else if score >= threshold {
            "maybe"
        } else {
            "notowned"
        };
        let b = best.map(|i| &c.list[i]);
        let pick = |on: bool, f: fn(&Candidate) -> &String| b.filter(|_| on).map(|x| f(x).clone()).unwrap_or_default();
        let matched = status != "notowned";
        // 「持っていない」でも 0.4 以上なら参考に「いちばん近い」を出す（判定の厳しさを下げるかの目安。最小 0.3 より少し上）
        let near = status == "notowned" && score >= 0.4;
        CheckRow {
            code: w.code.clone(),
            url: w.url.clone(),
            title: if w.title.is_empty() {
                NO_TITLE.to_string()
            } else {
                w.title.clone()
            },
            status,
            score: round2(score),
            how,
            confirmed,
            match_name: pick(matched, |x| &x.name),
            match_path: pick(matched, |x| &x.path),
            near_name: pick(near, |x| &x.name),
            near_path: pick(near, |x| &x.path),
        }
    })
}

// ---------- 確かめた対応 ----------

/// 「たぶん持っている」を自分で確かめた結果。鍵（RJ 番号）は PowerShell の @{} と同じく大文字小文字を区別しない
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Links {
    /// RJ 番号 → 手元のパス（その候補で「持っている」）
    pub same: Vec<(String, String)>,
    /// RJ 番号 → パスの一覧（その候補は「別の作品」）
    pub diff: Vec<(String, Vec<String>)>,
}

fn find_key<T>(v: &[(String, T)], key: &str) -> Option<usize> {
    v.iter().position(|(k, _)| ci_eq(k, key))
}

fn set_key<T>(v: &mut Vec<(String, T)>, key: &str, value: T) {
    match find_key(v, key) {
        Some(i) => v[i].1 = value,
        None => v.push((key.to_string(), value)),
    }
}

/// PowerShell の if (@(…)) の見方（空でも、空の文字 1 つだけでも偽）
fn list_truthy(v: &[String]) -> bool {
    match v.len() {
        0 => false,
        1 => !v[0].is_empty(),
        _ => true,
    }
}

impl Links {
    pub fn same_get(&self, code: &str) -> Option<&str> {
        find_key(&self.same, code).map(|i| self.same[i].1.as_str())
    }
    pub fn diff_get(&self, code: &str) -> Option<&Vec<String>> {
        find_key(&self.diff, code).map(|i| &self.diff[i].1)
    }
}

/// links.json を読む。ないときは空。壊れているときは、横に写しを残して（次の保存で消えないように）空として読む。読めなければ Err
pub fn read_links(path: &Path) -> Result<Links, crate::error::ReadError> {
    let mut links = Links::default();
    let Some(o) = read_saved(path)? else { return Ok(links) };
    let obj = |name: &str| {
        o.as_object()
            .and_then(|m| crate::values::get_ci(m, name))
            .and_then(Value::as_object)
    };
    if let Some(same) = obj("same") {
        for (k, v) in same {
            set_key(&mut links.same, k, ps_string(v));
        }
    }
    if let Some(diff) = obj("diff") {
        for (k, v) in diff {
            // @($p.Value | ForEach-Object { [string]$_ })：null も 1 つの空の文字になる
            let list = match v {
                Value::Null => vec![String::new()],
                other => items(other).into_iter().map(ps_string).collect(),
            };
            set_key(&mut links.diff, k, list);
        }
    }
    Ok(links)
}

/// 保存する（RJ 番号の順。空の「別の作品」は書かない）
pub fn save_links(path: &Path, links: &Links) -> std::io::Result<()> {
    let mut same = links.same.clone();
    same.sort_by_key(|(k, _)| ci_key(k));
    let mut diff: Vec<&(String, Vec<String>)> = links.diff.iter().filter(|(_, v)| !v.is_empty()).collect();
    diff.sort_by_key(|(k, _)| ci_key(k));
    let same: Map<String, Value> = same.into_iter().map(|(k, v)| (k, json!(v))).collect();
    let diff: Map<String, Value> = diff.into_iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    let text = serde_json::to_string_pretty(&json!({ "same": same, "diff": diff })).map_err(std::io::Error::other)?;
    fsx::write_text_safely(path, &text)
}

/// フォルダを動かした（消した）あとで links.json を直せなかったときの知らせ
pub fn links_not_updated(e: &std::io::Error) -> String {
    format!(
        "確かめた対応（links.json）の場所を直せませんでした（{}）。「照らし合わせる」で「持っている」に出なくなった作品は、もう一度確かめてください。",
        fsx::error_text(e)
    )
}

/// links.json をその場で読み直し、change で変えて保存する。戻り値は保存した中身。
/// 裏の処理と画面の操作が同じファイルを書くので、書く直前に読み直す。読み直しから保存までは、
/// PowerShell 版と同じ名前の Mutex（パスの MD5）で 1 つずつにする
pub fn update_links(path: &Path, change: impl FnOnce(&mut Links)) -> std::io::Result<Links> {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let lower = title::lower_invariant(&full.to_string_lossy());
    let hash: String = Md5::digest(lower.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    sys::with_named_mutex(&format!("Local\\owned-links-{hash}"), || {
        let mut links = read_links(path)?;
        change(&mut links);
        save_links(path, &links)?;
        Ok(links)
    })
}

/// 作品（RJ 番号）と手元のパスの対応を覚える。same なら「同じ作品」、そうでなければ「別の作品」
pub fn set_link(links: &mut Links, code: &str, match_path: &str, same: bool) {
    if same {
        set_key(&mut links.same, code, match_path.to_string());
        if let Some(i) = find_key(&links.diff, code)
            && list_truthy(&links.diff[i].1)
        {
            links.diff[i].1.retain(|p| !ci_eq(p, match_path));
        }
    } else {
        if links.same_get(code).is_some_and(|p| ci_eq(p, match_path)) {
            let i = find_key(&links.same, code).expect("ある");
            links.same.remove(i);
        }
        let mut list: Vec<String> = links.diff_get(code).cloned().unwrap_or_default();
        list.push(match_path.to_string());
        // Select-Object -Unique（大文字小文字を区別する）。空は外す
        let mut seen = HashSet::new();
        list.retain(|p| !p.is_empty() && seen.insert(p.clone()));
        set_key(&mut links.diff, code, list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    #[test]
    #[cfg_attr(not(windows), ignore = "並びが Windows の CompareStringEx と同じになるのは Windows だけ")]
    fn candidates_and_compare() {
        let d = temp_dir("cands");
        for p in [
            "架空の冒険2 v1.02 [RJ01000001]",
            "架空の旅路",
            "夜明けの物語",
            "夜明けの物語/www",
            "夜明けの物語/中の作品",
            "夜明けの物語/中の作品/奥",
        ] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        std::fs::write(d.join("別の作品.zip"), "x").unwrap();
        std::fs::write(d.join("メモ.txt"), "x").unwrap();
        let dirs = vec![d.to_string_lossy().into_owned(), d.join("ない").to_string_lossy().into_owned()];
        let (c, bad) = game_candidates(&dirs, 2).unwrap();
        let names: Vec<&str> = c.list.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "夜明けの物語",
                "中の作品",
                "架空の冒険2 v1.02 [RJ01000001]",
                "架空の旅路",
                "別の作品"
            ]
        );
        assert!(bad.is_empty());
        assert_eq!(c.list[2].code.as_deref(), Some("RJ01000001"));
        assert!(game_candidates(&[d.join("ない").to_string_lossy().into_owned()], 2).is_err());

        let wish = |code: &str, title: &str| Wish {
            code: code.into(),
            url: format!("https://www.dlsite.com/maniax/work/=/product_id/{code}.html"),
            title: title.into(),
        };
        let wishes = [
            wish("RJ01000001", "架空の冒険2"),
            wish("RJ01000006", "架空の旅路"),
            wish("RJ01000007", "夜明けの物語 外伝の章"),
            wish("RJ01000009", ""),
        ];
        let rows = compare_owned(&wishes, &c, 0.6, None);
        let st: Vec<(&str, &str)> = rows.iter().map(|r| (r.status, r.how)).collect();
        assert_eq!(
            st,
            [
                ("owned", "RJ番号が一致"),
                ("owned", "作品名が一致"),
                ("maybe", "作品名が似ている"),
                ("notowned", "")
            ]
        );
        assert_eq!((rows[2].score, rows[2].match_name.as_str()), (0.85, "夜明けの物語"));
        assert_eq!(rows[3].title, NO_TITLE);

        // 確かめた対応：same は持っている、diff は選ばない
        let lp = d.join("links.json");
        let path7 = rows[2].match_path.clone();
        update_links(&lp, |l| set_link(l, "RJ01000007", &path7, true)).unwrap();
        let l = read_links(&lp).unwrap();
        let r = &compare_owned(&wishes[2..3], &c, 0.6, Some(&l))[0];
        assert_eq!((r.status, r.how, r.confirmed), ("owned", "確かめた対応", true));
        let l = update_links(&lp, |l| set_link(l, "rj01000007", &path7.to_uppercase(), false)).unwrap();
        assert!(l.same.is_empty());
        assert_eq!(l.diff_get("RJ01000007").unwrap().len(), 1);
        let r = &compare_owned(&wishes[2..3], &c, 0.6, Some(&l))[0];
        assert_eq!(r.status, "notowned");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn import_leftovers_are_not_works() {
        let d = temp_dir("leftover");
        let (work, left) = (d.join("RJ01000001 作品 v1"), d.join(".gpt-import-20260101-000000-000"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(left.join("RJ01000001 作品 v2")).unwrap();
        let (c, bad) = game_candidates(&[d.to_string_lossy().into_owned()], 3).unwrap();
        assert!(bad.is_empty());
        let names: Vec<&str> = c.list.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["RJ01000001 作品 v1"]);
        assert_eq!(c.leftovers.len(), 1);
        assert!(c.leftovers[0].ends_with(".gpt-import-20260101-000000-000"), "{:?}", c.leftovers);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn broken_links_are_kept_aside() {
        let d = temp_dir("links");
        let lp = d.join("links.json");
        std::fs::write(&lp, "{ 壊れた").unwrap();
        assert_eq!(read_links(&lp).unwrap(), Links::default());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        std::fs::write(&lp, r#"{"same":{"RJ1":"a"},"diff":{"RJ2":"b","RJ3":null,"RJ4":["c","d"]}}"#).unwrap();
        let l = read_links(&lp).unwrap();
        assert_eq!(l.same_get("rj1"), Some("a"));
        assert_eq!(l.diff_get("RJ3").unwrap(), &vec![String::new()]);
        assert_eq!(l.diff_get("RJ4").unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
