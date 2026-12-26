// 重なった作品を片付ける処理のうち、名前から番号と比べる名前を読む・組を作る・残すものを決める。
// owned-dedupe.ps1 から。セーブ探しは saves.rs、消すは mod.rs にある。

use super::{DedupeGroup, DedupeItem, FILE_ATTRIBUTE_REPARSE_POINT, save_info, scan_of};
use crate::pathsep::SEP;
use crate::rename::strip_prefix_ci;
use crate::title::{ci_eq, ci_is_match};
use fancy_regex::Regex;
use platform::sys;
use platform::sys::MetadataAttrs;
use std::fs;
use std::sync::LazyLock;

// ---------- 名前から番号と比べる名前を読む ----------

/// 名前で組にするときの、整えた名前の短さの基準（英数字だけの名前は少し長くないと組にしない）
const NAME_KEY_MIN_LEN: usize = 4;
const NAME_KEY_MIN_LEN_ASCII: usize = 6;

pub(crate) static CODE_CI_RE: LazyLock<Regex> = LazyLock::new(|| crate::title::ci_regex(crate::patterns::CODE));
static STORE_HEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    crate::title::ci_regex(
        r"^\s*(?:steam\s+\d+|fanza\s+[a-z0-9_]+|booth\s+\d+|getchu\s+\d+|digiket\s+itm\d+|(?:melonbooks|toranoana|gyutto|fantia)\s+\d+)(?=\s|$)",
    )
});
static PATCH_NAME_RE: LazyLock<Regex> = LazyLock::new(|| crate::title::ci_regex(crate::patterns::PATCH_NAME));
static EXTRA_NAME_RE: LazyLock<Regex> = LazyLock::new(|| crate::title::ci_regex(crate::patterns::EXTRA_NAME));
static SPLIT_ARCHIVE_RE: LazyLock<Regex> = LazyLock::new(|| crate::title::ci_regex(crate::patterns::SPLIT_ARCHIVE));
static WORK_EDITION_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(crate::patterns::WORK_EDITION).unwrap());
static TRIAL_RE: LazyLock<Regex> = LazyLock::new(|| crate::title::ci_regex(crate::patterns::TRIAL));

/// 名前の頭のお店の番号（「Steam 1234560 」など）を外したもの
pub fn without_store_code(name: &str) -> String {
    crate::title::ci_replace(&STORE_HEAD_RE, name, "").trim().to_string()
}

/// 名前で比べるための形（Get-WorkNameKey）。頭の番号（RJ番号と、Steam・FANZA などのお店の番号）を外してから Normalize-Title。
/// 短すぎるものは空
pub fn work_name_key(name: &str) -> String {
    let s = crate::title::ci_replace(&CODE_CI_RE, name, " ");
    let s = crate::title::ci_replace(&STORE_HEAD_RE, &s, " ");
    let k = crate::title::normalize_title(&s);
    let min = if k.is_ascii() { NAME_KEY_MIN_LEN_ASCII } else { NAME_KEY_MIN_LEN };
    if crate::identify::net_len(&k) < min { String::new() } else { k }
}

/// ゲーム本体ではないもの（パッチ・翻訳・特典・アップデート・サントラなど）か
pub fn is_patch_name(name: &str) -> bool {
    ci_is_match(&PATCH_NAME_RE, name)
}

/// 特典・サントラなど、作品に当てるものでないものだけか（パッチの語もあれば偽）
pub fn is_extra_name(name: &str) -> bool {
    ci_is_match(&EXTRA_NAME_RE, name) && !is_patch_name(&crate::title::ci_replace(&EXTRA_NAME_RE, name, " "))
}

/// パッチの名前から、パッチ・翻訳などの語を外したもの（どの作品のパッチかを、名前で探すため）
pub fn without_patch_words(name: &str) -> String {
    crate::title::ci_replace(&PATCH_NAME_RE, name, " ").trim().to_string()
}

/// 版の種類の印（見つかった語を小文字・重なりなし・並べ替えて「,」でつないだもの。Get-WorkEdition）。なければ空
pub fn work_edition(name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    let s = crate::title::lower_invariant(&crate::title::nfkc_dotnet(name));
    let mut words: Vec<String> = WORK_EDITION_RE
        .find_iter(&s)
        .filter_map(|m| m.ok())
        .map(|m| m.as_str().to_string())
        .collect();
    // Sort-Object -Unique（国の設定の並び。大文字小文字を区別しない）
    words.sort_by(|a, b| sys::compare_culture_ignore_case(a, b));
    words.dedup_by(|a, b| sys::compare_culture_ignore_case(a, b).is_eq());
    words.join(",")
}

/// 体験版（trial・demo を含む）なら真（Test-TrialName）
pub fn is_trial_name(name: &str) -> bool {
    !name.is_empty() && ci_is_match(&TRIAL_RE, &crate::title::lower_invariant(&crate::title::nfkc_dotnet(name)))
}

// ---------- 組を作る ----------

/// 同じ作品の組（2 つ以上のもの。Get-DuplicateGroups）
///   ・パッチ・翻訳・分割アーカイブは除く
///   ・番号の同じものを 1 組に。番号のないものは、名前が同じ番号の組がちょうど 1 つならそこへ入れる
///     （2 つ以上の違う番号の組に当たるものは、どちらの作品か決められないので、どこにも入れない）
///   ・残った番号のないものは、名前ごとに組にする
pub fn duplicate_groups(items: Vec<DedupeItem>) -> Vec<DedupeGroup> {
    use crate::title::ci_key;
    let all: Vec<DedupeItem> = items
        .into_iter()
        .filter(|it| !is_patch_name(&it.name) && !(it.is_archive && ci_is_match(&SPLIT_ARCHIVE_RE, &it.name)))
        .collect();
    // 番号 → 組（[ordered]@{} と同じく、鍵の大文字小文字は区別しない・入れた順）
    let mut by_code: Vec<(String, Vec<DedupeItem>)> = Vec::new();
    let mut code_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut rest: Vec<DedupeItem> = Vec::new();
    for it in all {
        if it.code.is_empty() {
            rest.push(it);
            continue;
        }
        let k = ci_key(&it.code);
        match code_index.get(&k) {
            Some(&i) => by_code[i].1.push(it),
            None => {
                code_index.insert(k, by_code.len());
                by_code.push((it.code.clone(), vec![it]));
            }
        }
    }
    // 名前 → それを持つ番号
    let mut codes_by_key: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for (i, (_, list)) in by_code.iter().enumerate() {
        for it in list.iter().filter(|it| !it.name_key.is_empty()) {
            let e = codes_by_key.entry(ci_key(&it.name_key)).or_default();
            if !e.contains(&i) {
                e.push(i);
            }
        }
    }
    let mut by_name: Vec<(String, Vec<DedupeItem>)> = Vec::new();
    let mut name_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for it in rest {
        if it.name_key.is_empty() {
            continue;
        }
        let k = ci_key(&it.name_key);
        if let Some(hit) = codes_by_key.get(&k) {
            if hit.len() == 1 {
                by_code[hit[0]].1.push(it);
            }
            continue;
        }
        match name_index.get(&k) {
            Some(&i) => by_name[i].1.push(it),
            None => {
                name_index.insert(k, by_name.len());
                by_name.push((it.name_key.clone(), vec![it]));
            }
        }
    }
    let mut out = Vec::new();
    for (key, items) in by_code.into_iter().filter(|g| g.1.len() >= 2) {
        out.push(DedupeGroup {
            key,
            how: "code".into(),
            items,
        });
    }
    for (key, items) in by_name.into_iter().filter(|g| g.1.len() >= 2) {
        out.push(DedupeGroup {
            key,
            how: "name".into(),
            items,
        });
    }
    out
}

// ---------- 残すものを決める ----------

/// 版を比べるための形（ConvertTo-WorkVersion）
#[derive(Debug, Clone, PartialEq)]
enum WorkVersion {
    Date(chrono::NaiveDate),
    /// 数の並び（書いてあるままの数字）と、後ろの英字
    Num(Vec<String>, String),
}

static VERSION_SPLIT_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[._\-]").unwrap());

/// 日付版とみなすのは「4 桁の年.月.日」か「2 桁の年.2 桁の月.2 桁の日」で、本当にある日付のときだけ。読めなければ None
fn work_version(v: &str) -> Option<WorkVersion> {
    if v.is_empty() {
        return None;
    }
    let parts: Vec<&str> = VERSION_SPLIT_RE.split(v).collect();
    let len = |s: &str| crate::identify::net_len(s);
    if parts.len() == 3
        && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && (len(parts[0]) == 4 || (len(parts[0]) == 2 && len(parts[1]) == 2 && len(parts[2]) == 2))
    {
        let mut y: i32 = parts[0].parse().ok()?;
        if len(parts[0]) == 2 {
            y += 2000;
        }
        let (m, d): (u32, u32) = (parts[1].parse().ok()?, parts[2].parse().ok()?);
        if let Some(date) = chrono::NaiveDate::from_ymd_opt(y, m, d).filter(|_| y >= 1) {
            return Some(WorkVersion::Date(date));
        }
    }
    let mut nums = Vec::new();
    let mut tail = String::new();
    for (i, p) in parts.iter().enumerate() {
        let digits = p.bytes().take_while(|b| b.is_ascii_digit()).count();
        let (n, t) = p.split_at(digits);
        if n.is_empty() || !t.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        n.parse::<i64>().ok()?;
        nums.push(n.to_string());
        if !t.is_empty() {
            if i != parts.len() - 1 {
                return None;
            }
            tail = t.to_ascii_lowercase();
        }
    }
    Some(WorkVersion::Num(nums, tail))
}

/// 日付版（「2023-11-13」「23.11.13」など）なら、その日
pub fn version_date(v: &str) -> Option<chrono::NaiveDate> {
    match work_version(v)? {
        WorkVersion::Date(d) => Some(d),
        WorkVersion::Num(..) => None,
    }
}

/// 1（a が新しい）/ -1 / 0（同じ）/ None（比べられない：空・読めない・日付版と番号）（Compare-WorkVersion）。
/// 0 で始まる 2 けた以上のところ（1.02 の 02）は、数として見るか小数として見るかで答えが変わるとき（1.02 と 1.1・1.2）は
/// 比べられないことにする（新しいほうに「消す」を付けないように）
pub fn compare_work_version(a: &str, b: &str) -> Option<i32> {
    use std::cmp::Ordering;
    let sign = |o: Ordering| match o {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    };
    match (work_version(a)?, work_version(b)?) {
        (WorkVersion::Date(x), WorkVersion::Date(y)) => Some(sign(x.cmp(&y))),
        (WorkVersion::Num(xa, ta), WorkVersion::Num(xb, tb)) => {
            for i in 0..xa.len().max(xb.len()) {
                let at = |v: &[String]| v.get(i).cloned().unwrap_or_else(|| "0".into());
                let (sx, sy) = (at(&xa), at(&xb));
                let (x, y): (i64, i64) = (sx.parse().ok()?, sy.parse().ok()?);
                let padded = |s: &str| s.len() > 1 && s.starts_with('0');
                if x != 0 && y != 0 && (padded(&sx) || padded(&sy)) && x.cmp(&y) != sx.cmp(&sy) {
                    return None;
                }
                if x != y {
                    return Some(if x > y { 1 } else { -1 });
                }
            }
            // [string]::CompareOrdinal（UTF-16 の単位で比べる。tail は ASCII）
            Some(sign(ta.cmp(&tb)))
        }
        _ => None,
    }
}

/// 残すものに比べて、it が「古いか同じ版」だと確かに言えるなら真（Test-NotNewerThan）。どちらも版がなければ同じとみなす
fn not_newer_than(it: &DedupeItem, keep: &DedupeItem) -> bool {
    if it.version.is_empty() && keep.version.is_empty() {
        return true;
    }
    compare_work_version(&keep.version, &it.version).is_some_and(|c| c >= 0)
}

/// 組の中で 1 つを残すものに決め、最初の「消す」を付ける（Set-DefaultKeep）。
/// 残すもの：体験版より製品版 → 版が新しい（その中の版が互いに比べられるときだけ）→ フォルダ → 更新日時が新しい。
/// 最初から「消す」を付けるのは、番号の組で、残すものと番号・整えた名前・版の種類が同じで、版が古いか同じ（比べられること）のものだけ
pub fn set_default_keep(group: &mut DedupeGroup) {
    let items = &group.items;
    if items.is_empty() {
        return;
    }
    let mut cands: Vec<usize> = (0..items.len()).filter(|&i| !is_trial_name(&items[i].name)).collect();
    if cands.is_empty() {
        cands = (0..items.len()).collect();
    }
    let comparable = cands.iter().enumerate().all(|(n, &i)| {
        cands[n + 1..]
            .iter()
            .all(|&j| compare_work_version(&items[i].version, &items[j].version).is_some())
    });
    if comparable && cands.len() > 1 {
        let mut best = cands[0];
        for &i in &cands {
            if compare_work_version(&items[i].version, &items[best].version).is_some_and(|c| c > 0) {
                best = i;
            }
        }
        cands.retain(|&i| compare_work_version(&items[i].version, &items[best].version) == Some(0));
    }
    let folders: Vec<usize> = cands.iter().copied().filter(|&i| !items[i].is_archive).collect();
    if !folders.is_empty() {
        cands = folders;
    }
    let mut keep = cands[0];
    for &i in &cands {
        if items[i].modified > items[keep].modified {
            keep = i;
        }
    }
    let k = items[keep].clone();
    let how_code = group.how == "code";
    for (i, it) in group.items.iter_mut().enumerate() {
        it.keep = i == keep;
        it.delete = !it.keep
            && how_code
            && !it.code.is_empty()
            && ci_eq(&it.code, &k.code)
            && ci_eq(&it.name_key, &k.name_key)
            && work_edition(&it.name) == work_edition(&k.name)
            && not_newer_than(it, &k);
    }
}

/// 組の各行の大きさとセーブを埋める（Set-DedupeScans。4 本で同時に数える）
pub fn set_dedupe_scans(groups: &mut [DedupeGroup]) {
    let paths: Vec<String> = groups.iter().flat_map(|g| g.items.iter().map(|i| i.path.clone())).collect();
    if paths.is_empty() {
        return;
    }
    let scans = crate::identify::parallel_map(&paths, 4, |p| {
        let s = scan_of(p);
        (s.size as i64, save_info(&s))
    });
    let mut it = scans.into_iter();
    for g in groups.iter_mut() {
        for item in g.items.iter_mut() {
            if let Some((size, saves)) = it.next() {
                item.size = size;
                item.saves = saves;
            }
        }
    }
}

/// ゲームフォルダより下で、つなぎ（ジャンクション・シンボリックリンク）を通った先にある作品を除く（Remove-LinkedUnits）。
/// 同じ作品が 2 つの道すじで見えると「重なり」になり、片方を消すともう片方も消えてしまうため
pub fn remove_linked_units(units: Vec<crate::identify::WorkUnit>, game_dirs: &[String]) -> Vec<crate::identify::WorkUnit> {
    let roots: Vec<&str> = game_dirs
        .iter()
        .filter(|d| !d.is_empty())
        .map(|d| d.trim_end_matches(SEP))
        .collect();
    units
        .into_iter()
        .filter(|u| {
            let p = u.path.trim_end_matches(SEP);
            // いちばん長い（深い）ゲームフォルダ
            let Some(root) = roots
                .iter()
                .filter(|r| strip_prefix_ci(p, &format!("{r}{SEP}")).is_some())
                .max_by_key(|r| crate::identify::net_len(r))
            else {
                return true;
            };
            let root_len = crate::identify::net_len(root);
            let mut cur = Some(p.to_string());
            while let Some(c) = cur.filter(|c| !c.is_empty() && crate::identify::net_len(c) > root_len) {
                if fs::symlink_metadata(&c).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0) {
                    return false;
                }
                cur = crate::identify::directory_name(&c);
            }
            true
        })
        .collect()
}
