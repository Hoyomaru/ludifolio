// 手元の作品の見分け・中の手がかり・DLsite の検索（owned-identify.ps1 と、owned-dedupe.ps1 の Get-WorkCode）。
// ネットに送るのは、検索する言葉（ゲームの中の作品名か、フォルダ名を整えたもの）だけ
// 中の手がかりは inside.rs、中から読む版は version.rs、検索する言葉と DLsite の検索は search.rs にある。ここには作品の見分けを置く。

mod inside;
mod search;
mod version;
pub use inside::*;
pub use search::*;
pub use version::*;

use crate::dedupe::is_game_folder;
use crate::owned::Candidate;
use crate::pathsep::SEP;
use crate::title::{ci_key, find_code, lower_invariant};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

/// .NET の [IO.Path]::GetDirectoryName（\ で区切ったパス）。根（C:\・\\server\share）とそれより短いものは None
pub fn directory_name(p: &str) -> Option<String> {
    let root = root_len(p);
    if p.len() <= root {
        return None;
    }
    let cut = p.rfind(SEP)?;
    if cut < root {
        // 根のすぐ下（C:\a → C:\）
        return Some(p[..root].to_string());
    }
    // 区切りが続くとき（C:\a\\b）は、まとめて外す
    let parent = p[..cut].trim_end_matches(SEP);
    if parent.len() < root {
        return Some(p[..root].to_string());
    }
    Some(parent.to_string())
}

/// UNC の頭（\\server\share の \\。ほかの OS では //）
const UNC: &str = if SEP == '\\' { r"\\" } else { "//" };

/// 根の長さ（C:\ は 3、C: は 2、\\server\share は末尾の \ を含めない長さ。.NET の GetPathRoot）
fn root_len(p: &str) -> usize {
    let b = p.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        return if b.len() >= 3 && b[2] == SEP as u8 { 3 } else { 2 };
    }
    if let Some(rest) = p.strip_prefix(UNC) {
        // \\server\share
        let mut parts = 0;
        for (i, c) in rest.char_indices() {
            if c == SEP {
                parts += 1;
                if parts == 2 {
                    return 2 + i;
                }
            }
        }
        return p.len();
    }
    usize::from(b.first() == Some(&(SEP as u8)))
}

/// パスの親を近い順に（自分は含まない。末尾の \ は外す）。OwnedMatch2.Ancestors
pub fn ancestors(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut p = directory_name(path);
    while let Some(d) = p {
        out.push(d.trim_end_matches(SEP).to_string());
        p = directory_name(&d);
    }
    out
}

/// 作品の単位（フォルダかアーカイブ）
#[derive(Debug, Clone, PartialEq)]
pub struct WorkUnit {
    pub path: String,
    pub name: String,
    pub is_archive: bool,
}

/// 手元の作品の単位を見分ける（名前に番号があるものも返す）。
///   作品のもと：印のあるフォルダ（外側に印のあるフォルダがないもの）・アーカイブ（ゲームのフォルダの中にあるものは除く）・
///   印のない候補で、下に候補の印のあるフォルダがなく、直下の子にディスクで見て印のあるフォルダがちょうど 1 つのもの。
///   印のあるフォルダのすぐ外側が印のない候補で、その下にあるユニットがそれ 1 つだけなら、外側を作品にする。
///   ゲームフォルダとその親は除く。作品の下にある作品は除く。
/// パスの比べ方は PowerShell の @{} と同じく大文字小文字を区別しない。並びは候補の順（PowerShell 版は @{} の順で決まらない）
pub fn work_units(cands: &[Candidate], game_dirs: &[String]) -> Vec<WorkUnit> {
    // 鍵（小文字）→ (パス, フォルダか)。同じ鍵があれば後のもの（$byPath[$p] = $c）
    let mut order: Vec<String> = Vec::new();
    let mut by_path: HashMap<String, (String, bool)> = HashMap::new();
    for c in cands {
        let p = c.path.trim_end_matches(SEP).to_string();
        let k = ci_key(&p);
        let is_dir = Path::new(&p).is_dir();
        if !by_path.contains_key(&k) {
            order.push(k.clone());
        }
        by_path.insert(k, (p, is_dir));
    }
    let anc = |p: &str| -> Vec<String> { ancestors(p).iter().map(|a| ci_key(a)).collect() };
    let marker: HashSet<String> = order
        .iter()
        .filter(|k| by_path[*k].1 && is_game_folder(&by_path[*k].0))
        .cloned()
        .collect();
    let under_marker: HashSet<String> = order
        .iter()
        .filter(|k| anc(&by_path[*k].0).iter().any(|a| marker.contains(a)))
        .cloned()
        .collect();
    let top_markers: Vec<String> = order
        .iter()
        .filter(|k| marker.contains(*k) && !under_marker.contains(*k))
        .cloned()
        .collect();
    let mut archives: Vec<String> = order
        .iter()
        .filter(|k| !by_path[*k].1 && !under_marker.contains(*k))
        .cloned()
        .collect();
    let mut has_marker_below: HashSet<String> = HashSet::new();
    for m in &top_markers {
        has_marker_below.extend(anc(&by_path[m].0));
    }
    let mut disk_works: Vec<String> = Vec::new();
    for k in &order {
        let (p, is_dir) = &by_path[k];
        if !is_dir || marker.contains(k) || has_marker_below.contains(k) || under_marker.contains(k) {
            continue;
        }
        let mut kids = 0;
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink())
                    && Path::new(&e.path()).is_dir()
                    && is_game_folder(&format!("{p}{SEP}{}", e.file_name().to_string_lossy()))
                {
                    kids += 1;
                    if kids > 1 {
                        break;
                    }
                }
            }
        }
        if kids == 1 {
            disk_works.push(k.clone());
        }
    }
    // ディスクで見た作品のさらに下の候補は、その作品の中のもの
    let disk_set: HashSet<String> = disk_works.iter().cloned().collect();
    if !disk_set.is_empty() {
        disk_works.retain(|d| !anc(&by_path[d].0).iter().any(|a| disk_set.contains(a)));
        archives.retain(|a| !anc(&by_path[a].0).iter().any(|x| disk_set.contains(x)));
    }
    // フォルダごとに、その下にあるユニットの数
    let mut below: HashMap<String, usize> = HashMap::new();
    for u in top_markers.iter().chain(&archives).chain(&disk_works) {
        for a in anc(&by_path[u].0) {
            *below.entry(a).or_default() += 1;
        }
    }
    // 作品（鍵 → (パス, アーカイブか)）。入れた順を覚え、同じ鍵は前の場所のまま値だけ変える
    let mut works: Vec<(String, String, bool)> = Vec::new();
    let mut put = |k: String, p: String, archive: bool| match works.iter_mut().find(|w| w.0 == k) {
        Some(w) => w.2 = archive,
        None => works.push((k, p, archive)),
    };
    for m in &top_markers {
        let mp = &by_path[m].0;
        let mut w = (m.clone(), mp.clone());
        if let Some(parent) = directory_name(mp) {
            let pk = ci_key(&parent);
            if by_path.get(&pk).is_some_and(|(_, d)| *d) && below.get(&pk) == Some(&1) {
                w = (pk.clone(), by_path[&pk].0.clone());
            }
        }
        put(w.0, w.1, false);
    }
    for d in &disk_works {
        put(d.clone(), by_path[d].0.clone(), false);
    }
    for a in &archives {
        put(a.clone(), by_path[a].0.clone(), true);
    }
    let work_set: HashSet<String> = works.iter().map(|w| w.0.clone()).collect();
    let mut blocked: HashSet<String> = HashSet::new();
    for r in game_dirs.iter().filter(|r| !r.is_empty()) {
        let r = r.trim_end_matches(SEP);
        blocked.insert(ci_key(r));
        blocked.extend(anc(r));
    }
    works
        .into_iter()
        .filter(|(k, p, _)| !blocked.contains(k) && !anc(p).iter().any(|a| work_set.contains(a)))
        .map(|(_, p, archive)| WorkUnit {
            name: p.rsplit(SEP).next().unwrap_or(&p).to_string(),
            path: p,
            is_archive: archive,
        })
        .collect()
}

static STORE_PREFIX_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^\s*(steam\s+(\d+)|fanza\s+([a-z0-9_]+)|booth\s+(\d+)|getchu\s+(\d+)|digiket\s+(itm\d+)|(melonbooks|toranoana|gyutto|fantia)\s+(\d+))(?:\s|$)",
    )
    .unwrap()
});

/// 名前の番号：RJ番号（大文字）、名前の頭の「Steam 数字」「FANZA 番号」「BOOTH 数字」「Getchu 数字」「DiGiket ITM番号」
/// 「Melonbooks 数字」「Toranoana 数字」「Gyutto 数字」「Fantia 数字」。なければ空
pub fn work_code(name: &str) -> String {
    if let Some(c) = find_code(name) {
        return c;
    }
    // .NET の (?i) は国の設定で小文字にして比べる。番号の部分は ASCII だけなので、ASCII のまま取り出す
    let lower = lower_invariant(name);
    if lower.len() != name.len() {
        // 小文字にすると長さが変わる文字があるときは、位置がずれないよう ASCII だけ小文字にして比べる
        return store_code_of(&name.to_ascii_lowercase(), name);
    }
    store_code_of(&lower, name)
}

fn store_code_of(lower: &str, orig: &str) -> String {
    let Some(c) = STORE_PREFIX_RE.captures(lower) else {
        return String::new();
    };
    let g = |i: usize| c.get(i).map(|m| &orig[m.start()..m.end()]);
    if let Some(n) = g(2) {
        format!("Steam {n}")
    } else if let Some(n) = g(3) {
        format!("FANZA {}", n.to_ascii_lowercase())
    } else if let Some(n) = g(4) {
        format!("BOOTH {n}")
    } else if let Some(n) = g(5) {
        format!("Getchu {n}")
    } else if let Some(n) = g(6) {
        format!("DiGiket {}", n.to_ascii_uppercase())
    } else if let (Some(store), Some(n)) = (c.get(7), g(8)) {
        // お店の名前は STORE_PREFIXES の書き方にそろえる
        let prefix = crate::stores::STORE_PREFIXES
            .iter()
            .find(|p| p.eq_ignore_ascii_case(store.as_str()))
            .copied()
            .unwrap_or_default();
        format!("{prefix} {n}")
    } else {
        String::new()
    }
}

/// 名前に番号（RJ番号と、頭の「Steam 番号」などのお店の番号。work_code）のない手元の作品（ブックマークに当たらないもの）を
/// 見分ける（Get-UnknownWorks）。exclude_paths（ブックマークで当たった候補・「たぶん」の候補）とその親は除く
pub fn unknown_works(cands: &[Candidate], exclude_paths: &[String], game_dirs: &[String]) -> Vec<WorkUnit> {
    let mut blocked: HashSet<String> = HashSet::new();
    for r in exclude_paths.iter().filter(|r| !r.is_empty()) {
        let r = r.trim_end_matches(SEP);
        blocked.insert(ci_key(r));
        blocked.extend(ancestors(r).iter().map(|a| ci_key(a)));
    }
    work_units(cands, game_dirs)
        .into_iter()
        .filter(|u| work_code(&u.name).is_empty() && !blocked.contains(&ci_key(&u.path)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{temp_dir, win};

    #[test]
    fn directory_names_like_dotnet() {
        assert_eq!(directory_name(&win(r"C:\a\b")), Some(win(r"C:\a")));
        assert_eq!(directory_name(&win(r"C:\a")), Some(win(r"C:\")));
        assert_eq!(directory_name(&win(r"C:\")), None);
        assert_eq!(directory_name(&win(r"C:\a\b\")), Some(win(r"C:\a\b")));
        assert_eq!(directory_name(&win(r"\\srv\share\a")), Some(win(r"\\srv\share")));
        assert_eq!(directory_name(&win(r"\\srv\share")), None);
        assert_eq!(ancestors(&win(r"C:\a\b\c")), vec![win(r"C:\a\b"), win(r"C:\a"), "C:".into()]);
        assert!(ancestors("").is_empty());
    }

    #[test]
    fn codes() {
        assert_eq!(work_code("[rj01000001] 架空"), "RJ01000001");
        assert_eq!(work_code("Steam 1234560 架空の空"), "Steam 1234560");
        assert_eq!(work_code("  FANZA D_123 x"), "FANZA d_123");
        assert_eq!(work_code("digiket itm0123 x"), "DiGiket ITM0123");
        assert_eq!(work_code("Melonbooks 1234567 架空の島"), "Melonbooks 1234567");
        assert_eq!(work_code("toranoana 040000000001 架空"), "Toranoana 040000000001");
        assert_eq!(work_code("GYUTTO 123456 架空"), "Gyutto 123456");
        assert_eq!(work_code("Fantia 123456"), "Fantia 123456");
        assert_eq!(work_code("Fantia ABC 架空"), "");
        assert_eq!(work_code("Steam1234"), "");
        assert_eq!(work_code("番号のない作品"), "");
    }

    fn cand(p: &std::path::Path) -> Candidate {
        let s = p.to_string_lossy().into_owned();
        Candidate {
            name: s.rsplit(SEP).next().unwrap().to_string(),
            path: s,
            code: None,
        }
    }

    #[test]
    fn units() {
        let d = temp_dir("identify-units");
        let g = d.join("ゲーム");
        let mk = |rel: &str| {
            let p = g.join(win(rel));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        mk("作品A\\Game.exe");
        mk("作品B\\Game\\Game.exe"); // 外側をまとめる
        mk("サークル\\作品C\\Game.exe");
        mk("サークル\\作品D.zip");
        mk("作品A\\中.zip"); // ゲームの中のアーカイブ
        mk("包み.zip");
        let c: Vec<Candidate> = [
            "作品A",
            "作品B",
            "作品B\\Game",
            "サークル",
            "サークル\\作品C",
            "サークル\\作品D.zip",
            "作品A\\中.zip",
            "包み.zip",
        ]
        .iter()
        .map(|r| cand(&g.join(win(r))))
        .collect();
        let u = work_units(&c, &[g.to_string_lossy().into_owned()]);
        let names: Vec<(&str, bool)> = u.iter().map(|w| (w.name.as_str(), w.is_archive)).collect();
        assert_eq!(
            names,
            vec![
                ("作品A", false),
                ("作品B", false),
                ("作品C", false),
                ("作品D.zip", true),
                ("包み.zip", true)
            ]
        );
    }
}
