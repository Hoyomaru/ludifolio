// 届いたもの：落とし先のフォルダにある、落とし終えたアーカイブ（zip・7z・rar。分割も）を見つけ、
// ライブラリの目録と名前で比べて、取り込み方（新しく取り込む・新しい版に入れ替える・パッチを当てる）を決める。
//   1. scan：落とし先の名前・大きさ・日時を見て、分割したものを 1 つにまとめる
//   2. settle：落としている途中のものを分ける（前に見たときと比べる）
//   3. Shelf::advise：取り込み方を決める
// ここは見る・決めるだけで、何も変えない。中身を読むのは、分割した rar の終わりの印（64 バイト）だけ

use crate::dedupe::{
    compare_work_version, is_extra_name, is_game_folder, is_patch_name, is_trial_name, without_patch_words, work_edition, work_name_key,
};
use crate::fsx;
use crate::identify::work_code;
use crate::library::Item;
use crate::owned::{IMPORT_TEMP_PREFIX, leaf};
use crate::pathsep::SEP;
use crate::rename::{join, parent, same_or_under};
use crate::title::{self, Cand, ci_eq, ci_key};
use crate::updates::{folder_version, folder_version_text};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

// ---------- 1. 見つける ----------

/// 落とし先の何階層下まで見るか（ダウンロードのソフトは、まとまりごとにフォルダを作ることがある）
const MAX_DEPTH: usize = 2;
/// 見るフォルダの数の上限（ドライブの直下などを選んだときに、止まらないように）
const MAX_FOLDERS: usize = 2000;

/// 落としている途中のファイルに付く、名前の終わり（ブラウザ・ダウンロードのソフト）。
/// aria2 は、落とし終えるまで横に「<名前>.aria2」を置く
const LOADING_EXT: [&str; 9] = [
    ".part",
    ".crdownload",
    ".download",
    ".partial",
    ".opdownload",
    ".aria2",
    ".tmp",
    ".!ut",
    ".!qb",
];

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("正規表現をつくれません（{p}）: {e}"))
}
static RAR_PART_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(.+)\.part([0-9]{1,5})\.rar$"));
static NUMBERED_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(.+)\.(?:zip|7z|rar)\.([0-9]{3,4})$"));
static RAR_OLD_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(.+)\.r([0-9]{2,3})$"));
static ZIP_OLD_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(.+)\.z([0-9]{2,3})$"));
static WHOLE_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(.+)\.(zip|7z|rar)$"));

/// アーカイブの形（分割のしかた）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    /// x.7z
    SevenZip,
    /// x.zip（分割なら x.z01・x.z02 … と、最後の x.zip）
    Zip,
    /// x.rar（前からの形の分割なら、続きが x.r00・x.r01 …）
    Rar,
    /// x.part1.rar・x.part2.rar …
    RarPart,
    /// x.7z.001・x.7z.002 …
    Numbered,
}

/// zip の分割の、最後の 1 つ（x.zip）の順番
const ZIP_LAST: u32 = u32::MAX;

/// ファイルの名前から、（拡張子と分割の印を除いた名前, 形, 何番目か）。アーカイブでなければ None
fn volume_of(name: &str) -> Option<(String, Kind, u32)> {
    let numbered = |re: &Regex, kind: Kind, add: u32| {
        let c = re.captures(name)?;
        Some((c[1].to_string(), kind, c[2].parse::<u32>().ok()? + add))
    };
    numbered(&RAR_PART_RE, Kind::RarPart, 0)
        .or_else(|| numbered(&NUMBERED_RE, Kind::Numbered, 0))
        .or_else(|| numbered(&RAR_OLD_RE, Kind::Rar, 1))
        .or_else(|| numbered(&ZIP_OLD_RE, Kind::Zip, 0))
        .or_else(|| {
            let c = WHOLE_RE.captures(name)?;
            let (kind, no) = match c[2].to_ascii_lowercase().as_str() {
                "zip" => (Kind::Zip, ZIP_LAST),
                "7z" => (Kind::SevenZip, 0),
                _ => (Kind::Rar, 0),
            };
            Some((c[1].to_string(), kind, no))
        })
}

/// 取り込むときに選ぶファイル（分割したものは 1 つ目）の順番
fn first_no(kind: Kind) -> u32 {
    match kind {
        Kind::SevenZip | Kind::Rar => 0,
        Kind::RarPart | Kind::Numbered => 1,
        Kind::Zip => ZIP_LAST,
    }
}

/// 落としている途中の印を外した名前（印がなければ None）
fn loading_base(name: &str) -> Option<&str> {
    LOADING_EXT.iter().find_map(|x| {
        let cut = name.len().checked_sub(x.len())?;
        (cut > 0 && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(x)).then(|| &name[..cut])
    })
}

#[derive(Debug, Clone)]
struct Volume {
    path: String,
    size: u64,
    modified: SystemTime,
    created: SystemTime,
}

/// 見つけたアーカイブ 1 つ（分割したものは、全部で 1 つ）
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// 取り込むときに選ぶファイル（分割したものは 1 つ目）
    pub path: String,
    /// 拡張子と分割の印を除いた名前
    pub name: String,
    /// 入っているフォルダの名前（落とし先の直下なら空）。番号や作品名が、こちらにだけあることがある
    pub folder: String,
    /// 全部のファイルの大きさの合計
    pub size: u64,
    /// 落とし先に来た日時
    pub arrived: SystemTime,
    /// Ludifolio では展開できない分割（.001・.z01 など）
    pub other_tool: bool,
    /// 全部のファイル（分割の順）
    pub files: Vec<String>,
    modified: SystemTime,
    /// 落としている途中とわかるもの（.part が横にある・まだ空・分割の間が抜けている）
    loading: bool,
    /// 分割の終わりかが、大きさからはわからないもの（1 つ目しかない・最後の 1 つが 1 つ目と同じ大きさ）
    maybe_more: bool,
    is_rar: bool,
}

/// 落とし先を見た結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scan {
    pub found: Vec<Found>,
    /// 見つからなかった（開けなかった）落とし先
    pub missing_dirs: Vec<String>,
}

/// フォルダ 1 つの中のファイルを、アーカイブごとにまとめる。folder はそのフォルダの名前（落とし先そのものなら空）
fn group(files: Named, folder: &str) -> Vec<Found> {
    let mut sets: BTreeMap<(String, Kind), (String, BTreeMap<u32, Volume>)> = BTreeMap::new();
    let mut loading: HashSet<(String, Kind)> = HashSet::new();
    for (name, v) in files {
        if let Some((stem, kind, _)) = loading_base(&name).and_then(volume_of) {
            loading.insert((ci_key(&stem), kind));
        } else if let Some((stem, kind, no)) = volume_of(&name) {
            let set = sets.entry((ci_key(&stem), kind)).or_insert_with(|| (stem, BTreeMap::new()));
            set.1.insert(no, v);
        }
    }
    let mut out = Vec::new();
    for ((key, kind), (stem, volumes)) in sets {
        // 1 つ目がなければ、取り込めるものではない（落としている途中か、残りだけのもの）
        let Some(first) = volumes.get(&first_no(kind)) else { continue };
        let split = volumes.len() > 1 || matches!(kind, Kind::RarPart | Kind::Numbered);
        // zip の分割は x.z01 から始まり、x.zip で終わる。ほかは、1 つ目から続く
        let start = if kind == Kind::Zip { 1 } else { first_no(kind) };
        let gap = volumes
            .keys()
            .filter(|n| **n != ZIP_LAST)
            .zip(start..)
            .any(|(have, want)| *have != want);
        let last = volumes.values().next_back().expect("1 つ目がある");
        out.push(Found {
            path: first.path.clone(),
            name: stem,
            folder: folder.to_string(),
            size: volumes.values().map(|v| v.size).sum(),
            arrived: volumes.values().map(|v| v.created).max().expect("1 つ目がある"),
            modified: volumes.values().map(|v| v.modified).max().expect("1 つ目がある"),
            other_tool: kind == Kind::Numbered || (kind == Kind::Zip && split),
            loading: gap || loading.contains(&(key, kind)) || volumes.values().any(|v| v.size == 0),
            maybe_more: split && kind != Kind::Zip && (volumes.len() == 1 || last.size >= first.size),
            is_rar: matches!(kind, Kind::Rar | Kind::RarPart),
            files: volumes.into_values().map(|v| v.path).collect(),
        });
    }
    out
}

/// ファイルの名前と、その大きさなど
type Named = Vec<(String, Volume)>;

/// フォルダ 1 つを見る：（アーカイブらしいファイル, 下のフォルダ）。つなぎの先は見ない。開けなければ None
fn read_folder(dir: &str) -> Option<(Named, Vec<String>)> {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for e in fs::read_dir(dir).ok()?.flatten() {
        let Ok(t) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if t.is_dir() {
            if !name.starts_with(IMPORT_TEMP_PREFIX) {
                dirs.push(name);
            }
        } else if t.is_file() && (volume_of(&name).is_some() || loading_base(&name).is_some()) {
            // 書いている途中のファイルの大きさは、一覧（read_dir）では古いことがあるので、ファイルに聞く
            let path = join(dir, &name);
            let Ok(m) = fs::metadata(&path) else { continue };
            let modified = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            files.push((
                name,
                Volume {
                    path,
                    size: m.len(),
                    modified,
                    created: m.created().unwrap_or(modified),
                },
            ));
        }
    }
    Some((files, dirs))
}

/// 落とし先（dirs）にあるアーカイブを見つける。ゲームフォルダの中と、展開してあるゲームの中には入らない
pub fn scan(dirs: &[String], game_dirs: &[String]) -> Scan {
    let mut out = Scan::default();
    let mut seen: HashSet<String> = HashSet::new();
    let games: Vec<String> = game_dirs.iter().filter_map(|g| fsx::full_path(g)).collect();
    let mut left = MAX_FOLDERS;
    for d in dirs {
        let Some(root) = fsx::full_path(d).filter(|r| Path::new(r).is_dir()) else {
            out.missing_dirs.push(d.clone());
            continue;
        };
        // 落とし先がゲームフォルダの中にあるときは、そこを選んだのだから見る（ゲームフォルダそのものは見ない）
        let games: Vec<&String> = games
            .iter()
            .filter(|g| ci_eq(bare(g), bare(&root)) || !same_or_under(&root, g))
            .collect();
        let mut stack = vec![(root, String::new(), 0)];
        while let Some((dir, folder, depth)) = stack.pop() {
            if left == 0 || games.iter().any(|g| same_or_under(&dir, g)) || !seen.insert(ci_key(bare(&dir))) {
                continue;
            }
            left -= 1;
            let Some((files, subs)) = read_folder(&dir) else {
                if depth == 0 {
                    out.missing_dirs.push(d.clone());
                }
                continue;
            };
            out.found.extend(group(files, &folder));
            if depth < MAX_DEPTH && (depth == 0 || !is_game_folder(&dir)) {
                stack.extend(subs.into_iter().rev().map(|n| (join(&dir, &n), n, depth + 1)));
            }
        }
    }
    out
}

/// 終わりの区切りを外したパス
fn bare(p: &str) -> &str {
    p.trim_end_matches(SEP)
}

/// 取り込むときに選んだファイル（path）の、アーカイブ 1 つ分。アーカイブでない・もうなければ None
pub fn find_at(path: &str) -> Option<Found> {
    let dir = parent(path);
    let (files, _) = read_folder(&dir)?;
    group(files, leaf(&dir)).into_iter().find(|f| ci_eq(&f.path, path))
}

// ---------- 2. 落とし終えたか ----------

/// この間、大きさも日時も変わらなければ、落とし終えたとみなす
pub const QUIET: Duration = Duration::from_secs(5);
/// はじめて見たものでも、更新日時がこれより前なら、もう変わらないとみなす
const OLD: Duration = Duration::from_secs(60);

/// 前に見たときの様子
#[derive(Debug, Clone, PartialEq)]
pub struct Watch {
    size: u64,
    files: usize,
    modified: SystemTime,
    /// この様子になったのを見つけた時
    since: SystemTime,
    /// 終わりまでそろっているか（まだ確かめていなければ None）
    whole: Option<bool>,
}

/// アーカイブの場所（小文字）→ 前に見たときの様子
pub type Watches = HashMap<String, Watch>;

/// 落とし終えたものと、落としている途中のもの（.part がある・大きさや日時が変わり続けている・ほかのアプリが書いている・
/// 分割の続きがまだない）に分ける。before は前に見たときの様子。戻り値の 3 つ目を、次に見るときに渡す
pub fn settle(found: Vec<Found>, before: &Watches, now: SystemTime) -> (Vec<Found>, Vec<Found>, Watches) {
    let (mut ready, mut waiting, mut watches) = (Vec::new(), Vec::new(), Watches::new());
    let since = |t: SystemTime| now.duration_since(t).unwrap_or_default();
    for f in found {
        if f.loading {
            waiting.push(f);
            continue;
        }
        let key = ci_key(&f.path);
        let mut w = before
            .get(&key)
            .filter(|w| (w.size, w.files, w.modified) == (f.size, f.files.len(), f.modified))
            .cloned()
            .unwrap_or(Watch {
                size: f.size,
                files: f.files.len(),
                modified: f.modified,
                since: now,
                whole: None,
            });
        let quiet = since(w.since) >= QUIET || since(f.modified) >= OLD;
        if quiet && w.whole.is_none() && !f.files.iter().any(|p| platform::sys::being_written(p)) {
            w.whole = Some(!more_to_come(&f));
        }
        if quiet && w.whole == Some(true) {
            ready.push(f);
        } else {
            waiting.push(f);
        }
        watches.insert(key, w);
    }
    (ready, waiting, watches)
}

/// 分割の続きがまだあるはずか
fn more_to_come(f: &Found) -> bool {
    let mark = f.is_rar.then(|| f.files.last().and_then(|p| rar_has_next(p))).flatten();
    mark.unwrap_or(f.maybe_more)
}

/// 分割した rar の 1 つ（path）の終わりの印から、次の分割があるか。読めない（名前も隠したものなど）なら None
pub fn rar_has_next(path: &str) -> Option<bool> {
    rar_continues(&tail_of(path)?)
}

/// ファイルの終わりの 64 バイト
fn tail_of(path: &str) -> Option<Vec<u8>> {
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(64))).ok()?;
    let mut out = Vec::new();
    f.take(64).read_to_end(&mut out).ok()?;
    Some(out)
}

/// rar の終わりの見出しから、次の分割があるか。読めない（名前も隠したものなど）なら None
fn rar_continues(tail: &[u8]) -> Option<bool> {
    // RAR 5：CRC（4）・大きさ（3）・種類（5）・旗（ふつうは 4：知らなければ飛ばす）・終わりの旗（1 なら次がある）
    if let [.., 3, 5, 0 | 4, end @ (0 | 1)] = tail {
        return Some(*end == 1);
    }
    // RAR 4 まで：CRC（2）・種類（0x7b）・旗（2。1 なら次がある）・大きさ（2）・あれば CRC（4）と番号（2）。
    // 旗に 4 があれば、うしろに 0 が 7 つ付く
    let u16_at = |h: &[u8], i: usize| usize::from(h[i]) | usize::from(h[i + 1]) << 8;
    (7..=tail.len().min(20)).find_map(|n| {
        let h = &tail[tail.len() - n..];
        let (flags, size) = (u16_at(h, 3), u16_at(h, 5));
        (h[2] == 0x7b && (size == n || (flags & 4 != 0 && size + 7 == n))).then_some(flags & 1 != 0)
    })
}

// ---------- 3. 取り込み方を決める ----------

/// 勧める取り込み方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suggest {
    /// 新しく取り込む
    New,
    /// 新しい版に入れ替える
    Replace,
    /// パッチを当てる
    Patch,
}

/// 取り込み方の答え
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Advice {
    /// 勧めるもの（同じ版をもう持っているなど、勧めるものがなければ None）
    pub suggest: Option<Suggest>,
    /// 名前から読んだ番号と版（なければ空）
    pub code: String,
    pub version: String,
    /// そう考えたわけと、気をつけること
    pub lines: Vec<String>,
    /// 相手の作品（目録の番号。勧める順）
    pub works: Vec<usize>,
}

/// 名前で「似ている」とみなすとき、片方がもう片方を含むものの点（照らし合わせと同じ）
const CONTAINS: (usize, f64) = (4, 0.85);

/// 比べる相手（ライブラリの目録）
pub struct Shelf<'a> {
    items: &'a [Item],
    keys: Vec<Cand>,
    /// 「似ている」とみなす点（設定の「判定の厳しさ」）
    threshold: f64,
}

impl<'a> Shelf<'a> {
    pub fn new(items: &'a [Item], threshold: f64) -> Shelf<'a> {
        Shelf {
            keys: items.iter().map(|i| Cand::new(work_name_key(&i.name))).collect(),
            items,
            threshold,
        }
    }

    /// 同じ作品らしいもの：（目録の番号, 見つけ方）。番号 → 名前が同じ → （パッチだけ）名前が似ている、の順に探す
    fn same_works(&self, names: &[&str], code: &str, similar: bool) -> (Vec<usize>, How) {
        let exists = |i: &usize| Path::new(&self.items[*i].path).exists();
        let all = 0..self.items.len();
        if !code.is_empty() {
            let hit: Vec<usize> = all.clone().filter(|&i| ci_eq(&self.items[i].code, code)).filter(exists).collect();
            if !hit.is_empty() {
                return (hit, How::Code);
            }
        }
        // 番号がどちらにもあって違うなら、名前が同じでも別の作品
        let other = |i: &usize| !code.is_empty() && !self.items[*i].code.is_empty();
        let wants: Vec<Cand> = names
            .iter()
            .map(|n| Cand::new(work_name_key(n)))
            .filter(|c| !c.norm.is_empty())
            .collect();
        for w in &wants {
            let hit: Vec<usize> = all
                .clone()
                .filter(|i| self.keys[*i].norm == w.norm && !other(i))
                .filter(exists)
                .collect();
            if !hit.is_empty() {
                return (hit, How::Name);
            }
        }
        if similar {
            let skip: HashSet<usize> = all.filter(other).collect();
            for w in &wants {
                let m = title::best(w, &self.keys, CONTAINS.0, CONTAINS.1, Some(&skip));
                if let Some(i) = m.index.filter(|i| m.score >= self.threshold && exists(i)) {
                    return (vec![i], How::Similar);
                }
            }
        }
        (Vec::new(), How::Name)
    }

    /// 入れ替える相手にするもの（体験版でなく、版がいちばん新しいもの）を先頭にする
    fn newest_first(&self, works: &mut [usize]) {
        let mut best = 0;
        for i in 1..works.len() {
            let (a, b) = (&self.items[works[i]], &self.items[works[best]]);
            let (ta, tb) = (is_trial_name(&a.name), is_trial_name(&b.name));
            if (tb && !ta) || (ta == tb && compare_work_version(a.best_version().0, b.best_version().0) == Some(1)) {
                best = i;
            }
        }
        if let Some(head) = works.get_mut(..=best) {
            head.rotate_right(1);
        }
    }

    /// アーカイブの名前（name）と、入っているフォルダの名前（folder。なければ空）から、取り込み方を決める
    pub fn advise(&self, name: &str, folder: &str) -> Advice {
        let first = |f: &dyn Fn(&str) -> String| Some(f(name)).filter(|x| !x.is_empty()).unwrap_or_else(|| f(folder));
        let mut out = Advice {
            code: first(&work_code),
            version: first(&folder_version),
            ..Default::default()
        };
        if is_extra_name(name) {
            out.lines.push("特典やサントラなど、ゲームではないもののようです。".into());
            return out;
        }
        if is_patch_name(name) {
            self.advise_patch(name, folder, &mut out);
        } else {
            self.advise_work(name, folder, &mut out);
        }
        out
    }

    fn advise_patch(&self, name: &str, folder: &str, out: &mut Advice) {
        out.suggest = Some(Suggest::Patch);
        let bare = without_patch_words(name);
        let (works, how) = self.same_works(&[&bare, &without_patch_words(folder)], &out.code, true);
        let archive = works.iter().find(|&&i| self.items[i].is_archive).map(|&i| &self.items[i].name);
        out.works = works.iter().copied().filter(|&i| !self.items[i].is_archive).collect();
        self.newest_first(&mut out.works);
        match (out.works.first(), archive) {
            (Some(&i), _) => {
                out.lines.push(format!("「{}」に当てるパッチのようです。", self.items[i].name));
                if how != How::Code {
                    out.lines.push(how.warning().into());
                }
                if out.works.len() > 1 {
                    out.lines
                        .push(format!("同じ作品が {} つあります。当てるほうを選んでください。", out.works.len()));
                }
            }
            (None, Some(n)) => {
                out.suggest = None;
                out.lines.push(format!(
                    "「{n}」のパッチのようですが、作品がアーカイブのままなので当てられません。先に展開してください。"
                ));
            }
            (None, None) => out
                .lines
                .push("パッチのようですが、どの作品のものかわかりません。当てる作品を選んでください。".into()),
        }
    }

    fn advise_work(&self, name: &str, folder: &str, out: &mut Advice) {
        let (mut works, how) = self.same_works(&[name, folder], &out.code, false);
        self.newest_first(&mut works);
        out.works = works;
        let Some(it) = out.works.first().map(|&i| &self.items[i]) else {
            out.suggest = Some(Suggest::New);
            out.lines.push(if out.code.is_empty() {
                "ライブラリに、同じ名前の作品はありません。".into()
            } else {
                format!("ライブラリに、{} の作品はありません。", out.code)
            });
            return;
        };
        let (have, new, (old, old_from)) = (&it.name, &out.version, it.best_version());
        let ver = folder_version_text(new);
        let (trial, had_trial) = (is_trial_name(name), is_trial_name(have));
        if trial && !had_trial {
            out.lines.push(format!("体験版のようです。体験版でない「{have}」を持っています。"));
            return;
        }
        let (suggest, line) = if had_trial && !trial {
            (true, format!("持っている「{have}」は体験版です。こちらは体験版ではないようです。"))
        } else {
            match compare_work_version(new, old) {
                Some(1) => (true, format!("持っている「{have}」より新しい版（{ver}）です。")),
                Some(0) => (false, format!("同じ版（{ver}）の「{have}」をもう持っています。")),
                Some(_) => (false, format!("持っている「{have}」より古い版（{ver}）です。")),
                None if new.is_empty() => (
                    false,
                    format!("「{have}」をもう持っています。名前に版がないので、新しい版かどうかはわかりません。"),
                ),
                None => (
                    true,
                    format!("「{have}」と版を比べられません。新しい版（{ver}）か、確かめてください。"),
                ),
            }
        };
        out.suggest = suggest.then_some(Suggest::Replace);
        out.lines.push(line);
        if !had_trial && !old_from.is_empty() && compare_work_version(new, old).is_some() {
            out.lines.push(format!(
                "持っているほうの版（{}）は、{old_from}から読んだものです。合っているか、確かめてください。",
                folder_version_text(old)
            ));
        }
        if how != How::Code {
            out.lines.push(how.warning().into());
        }
        if suggest && !had_trial && work_edition(name) != work_edition(have) {
            out.lines.push("日本語版・英語版などの種類がちがうかもしれません。".into());
        }
        if out.works.len() > 1 {
            out.lines.push(format!(
                "同じ作品が {} つあります。入れ替えるほうを選んでください。",
                out.works.len()
            ));
        }
    }
}

/// 相手の作品の見つけ方
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    Code,
    Name,
    Similar,
}

impl How {
    fn warning(self) -> &'static str {
        match self {
            How::Code => "",
            How::Name => "番号でなく名前で見つけたので、同じ作品か確かめてください。",
            How::Similar => "名前が似ているだけなので、同じ作品か確かめてください。",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::long_temp_dir;
    use std::path::PathBuf;

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    fn put(dir: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = rel.split('/').fold(dir.to_path_buf(), |p, x| p.join(x));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        p
    }

    /// RAR 5 の終わりの見出しで終わるもの（next：次の分割がある）
    fn rar5(len: usize, next: bool) -> Vec<u8> {
        let mut v = vec![b'x'; len];
        v.extend([0x1d, 0x77, 0x56, 0x51, 3, 5, 4, u8::from(next)]);
        v
    }

    #[test]
    fn volumes() {
        let v = volume_of;
        assert_eq!(v("架空.v1.0.ZIP"), Some(("架空.v1.0".into(), Kind::Zip, ZIP_LAST)));
        assert_eq!(v("架空.part02.rar"), Some(("架空".into(), Kind::RarPart, 2)));
        assert_eq!(v("架空.r00"), Some(("架空".into(), Kind::Rar, 1)));
        assert_eq!(v("架空.7z.001"), Some(("架空".into(), Kind::Numbered, 1)));
        assert_eq!(v("架空.z01"), Some(("架空".into(), Kind::Zip, 1)));
        assert_eq!(v("架空.lzh"), None);
        assert_eq!(v("メモ.txt"), None);
        assert_eq!(loading_base("架空.part1.rar.part"), Some("架空.part1.rar"));
        assert_eq!(loading_base("架空.zip.CRDOWNLOAD"), Some("架空.zip"));
        assert_eq!(loading_base("架空.zip"), None);
        assert_eq!(loading_base(".part"), None);
    }

    #[test]
    fn scan_groups_volumes_and_skips_games() {
        let d = long_temp_dir("arrivals-scan");
        let (dl, games) = (d.join("dl"), d.join("dl").join("Games"));
        put(&dl, "単体.zip", b"zz");
        put(&dl, "メモ.txt", b"x");
        put(&dl, "まとまり/分割.part1.rar", b"aaaa");
        put(&dl, "まとまり/分割.part2.rar", b"aa");
        put(&dl, "まとまり/前の形.rar", b"aaaa");
        put(&dl, "まとまり/前の形.r00", b"aa");
        // 1 つ目のない残りだけのもの・間が抜けたもの
        put(&dl, "残り.part2.rar", b"aa");
        put(&dl, "抜け.part1.rar", b"aa");
        put(&dl, "抜け.part3.rar", b"aa");
        put(&dl, "ほか.7z.001", b"aaaa");
        put(&dl, "ほか.7z.002", b"aa");
        // ゲームフォルダの中・展開したゲームの中・深すぎる所は見ない
        put(&games, "作品.zip", b"x");
        put(&dl, "展開した/Game.exe", b"x");
        put(&dl, "展開した/data/中.zip", b"x");
        put(&dl, "一/二/届く.zip", b"x");
        put(&dl, "一/二/三/届かない.zip", b"x");
        let dirs = [s(&dl), s(&dl.join("まとまり")), s(&d.join("ない"))];
        let r = scan(&dirs, &[s(&games)]);
        assert_eq!(r.missing_dirs, [s(&d.join("ない"))]);
        let mut got: Vec<(String, String, usize, bool, bool)> = r
            .found
            .iter()
            .map(|f| (f.name.clone(), f.folder.clone(), f.files.len(), f.loading, f.other_tool))
            .collect();
        got.sort();
        let want = |n: &str, f: &str, c: usize, l: bool, o: bool| (n.to_string(), f.to_string(), c, l, o);
        let mut all = vec![
            want("単体", "", 1, false, false),
            want("分割", "まとまり", 2, false, false),
            want("前の形", "まとまり", 2, false, false),
            want("抜け", "", 2, true, false),
            want("ほか", "", 2, false, true),
            want("届く", "二", 1, false, false),
        ];
        all.sort();
        assert_eq!(got, all);
        let split = r.found.iter().find(|f| f.name == "分割").unwrap();
        assert_eq!(
            (split.path.clone(), split.size),
            (s(&dl.join("まとまり").join("分割.part1.rar")), 6)
        );
        assert_eq!(find_at(&split.path).as_ref().map(|f| f.size), Some(6));
        assert_eq!(find_at(&s(&dl.join("ない.zip"))), None);

        // ゲームフォルダそのものは見ない。その中のフォルダを選んだときは見る
        assert!(scan(&[s(&games)], &[s(&games)]).found.is_empty());
        put(&games, "落とし先/x.zip", b"x");
        assert_eq!(scan(&[s(&games.join("落とし先"))], &[s(&games)]).found.len(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    /// 見た結果の、（落とし終えたもの, 途中のもの）の名前
    fn names(r: &(Vec<Found>, Vec<Found>, Watches)) -> (Vec<&str>, Vec<&str>) {
        (
            r.0.iter().map(|f| f.name.as_str()).collect(),
            r.1.iter().map(|f| f.name.as_str()).collect(),
        )
    }

    #[test]
    fn unfinished_downloads_wait() {
        let d = long_temp_dir("arrivals-settle");
        let dirs = [s(&d)];
        let zip = put(&d, "作品.zip", b"12");
        let look = |w: &Watches, at: SystemTime| settle(scan(&dirs, &[]).found, w, at);
        let t0 = SystemTime::now();
        let after = |n: u64| t0 + Duration::from_secs(n);

        // はじめて見た新しいファイルは待ち、しばらく変わらなければ出す
        let r = look(&Watches::new(), t0);
        assert_eq!(names(&r), (vec![], vec!["作品"]));
        let r = look(&r.2, after(2));
        assert_eq!(names(&r), (vec![], vec!["作品"]));
        // 大きさが変わったら、待ち直す
        fs::write(&zip, b"1234").unwrap();
        let r = look(&r.2, after(6));
        assert_eq!(names(&r), (vec![], vec!["作品"]));
        let r = look(&r.2, after(11));
        assert_eq!(names(&r), (vec!["作品"], vec![]));

        // .part が横にある間は待つ（変わっていなくても）
        let part = put(&d, "作品.zip.part", b"1");
        let r = look(&r.2, after(100));
        assert_eq!(names(&r), (vec![], vec!["作品"]));
        fs::remove_file(part).unwrap();
        // 前から変わっていないファイルは、はじめて見てもすぐ出す
        let r = look(&Watches::new(), after(100));
        assert_eq!(names(&r), (vec!["作品"], vec![]));
        // ブラウザが先に置く、空のファイルは出さない
        fs::write(&zip, b"").unwrap();
        assert_eq!(names(&look(&r.2, after(200))), (vec![], vec!["作品"]));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn split_archives_wait_for_the_rest() {
        let d = long_temp_dir("arrivals-split");
        let dirs = [s(&d)];
        let look = || {
            let r = settle(
                scan(&dirs, &[]).found,
                &Watches::new(),
                SystemTime::now() + Duration::from_secs(100),
            );
            (r.0.len(), r.1.len())
        };
        // 次があると書いてあれば待つ（.part がまだなくても）
        put(&d, "作品.part1.rar", &rar5(100, true));
        assert_eq!(look(), (0, 1));
        put(&d, "作品.part2.rar", &rar5(100, true));
        assert_eq!(look(), (0, 1));
        put(&d, "作品.part2.rar", &rar5(100, false));
        assert_eq!(look(), (1, 0));
        // 終わりの見出しが読めないときは、最後の 1 つが 1 つ目より小さければ、終わりとみなす
        put(&d, "作品.part2.rar", &[b'x'; 108]);
        assert_eq!(look(), (0, 1));
        put(&d, "作品.part2.rar", &[b'x'; 50]);
        assert_eq!(look(), (1, 0));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "書いている途中かがわかるのは Windows だけ")]
    fn a_file_being_written_waits() {
        let d = long_temp_dir("arrivals-writing");
        let p = put(&d, "作品.zip", b"12");
        let hold = fs::OpenOptions::new().write(true).open(&p).unwrap();
        let later = SystemTime::now() + Duration::from_secs(100);
        let r = settle(scan(&[s(&d)], &[]).found, &Watches::new(), later);
        assert_eq!(names(&r), (vec![], vec!["作品"]));
        drop(hold);
        let r = settle(scan(&[s(&d)], &[]).found, &r.2, later);
        assert_eq!(names(&r), (vec!["作品"], vec![]));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn rar_end_marks() {
        assert_eq!(rar_continues(&rar5(9, true)), Some(true));
        assert_eq!(rar_continues(&rar5(9, false)), Some(false));
        assert_eq!(rar_continues(&[1, 2, 3, 4, 3, 5, 0, 1]), Some(true));
        // RAR 4：分割でないもの・続きのある分割（CRC と番号付き）・そのうしろに 0 が 7 つ付くもの
        assert_eq!(rar_continues(&[9, 9, 9, 0xc4, 0x3d, 0x7b, 0, 0x40, 7, 0]), Some(false));
        let mut v = vec![9, 9, 1, 2, 0x7b, 0x0b, 0x40, 13, 0, 1, 2, 3, 4, 0, 0];
        assert_eq!(rar_continues(&v), Some(true));
        v[5] = 0x0f;
        v.extend([0; 7]);
        assert_eq!(rar_continues(&v), Some(true));
        assert_eq!(rar_continues(b"nothing to see here"), None);
        assert_eq!(rar_continues(b""), None);
    }

    /// 架空の目録（フォルダは本当に作る）
    fn shelf_items(d: &Path, names: &[(&str, &str)]) -> Vec<Item> {
        names
            .iter()
            .map(|(name, code)| {
                let p = d.join(name);
                fs::create_dir_all(&p).unwrap();
                let mut it = Item::of_folder(&s(&p));
                if !code.is_empty() {
                    it.code = code.to_string();
                }
                it
            })
            .collect()
    }

    #[test]
    fn advises_by_number_name_and_version() {
        let d = long_temp_dir("arrivals-advise");
        let mut items = shelf_items(
            &d,
            &[
                ("RJ01000060 架空の館 v1.0", ""),
                ("RJ01000060 架空の館 v1.2", ""),
                ("番号のない庭 v2.0", ""),
                ("RJ01000061 星降る港 体験版", ""),
                ("消えた作品", "RJ01000062"),
            ],
        );
        fs::remove_dir(d.join("消えた作品")).unwrap();
        let mut packed = items[2].clone();
        packed.name = "包みの塔".into();
        packed.is_archive = true;
        items.push(packed);
        let shelf = Shelf::new(&items, 0.6);
        let ask = |name: &str, folder: &str| {
            let a = shelf.advise(name, folder);
            (a.suggest, a.works.clone(), a.lines.join("\n"))
        };

        // 持っていない作品
        let (g, w, l) = ask("RJ01000099_ver1.0", "");
        assert_eq!((g, w.len()), (Some(Suggest::New), 0));
        assert!(l.contains("RJ01000099 の作品はありません"), "{l}");
        // 目録にあっても、もうないものは持っていない
        assert_eq!(ask("RJ01000062", "").0, Some(Suggest::New));
        assert_eq!(ask("知らない作品", "").0, Some(Suggest::New));

        // 番号が同じ：いちばん新しい版と比べる
        let (g, w, l) = ask("RJ01000060_ver1.3", "");
        assert_eq!((g, w), (Some(Suggest::Replace), vec![1, 0]));
        assert!(l.contains("架空の館 v1.2」より新しい版（v1.3）"), "{l}");
        assert!(l.contains("2 つあります"), "{l}");
        assert_eq!(ask("RJ01000060 v1.2", "").0, None);
        assert_eq!(ask("RJ01000060 v1.1", "").0, None);
        let (g, w, l) = ask("RJ01000060", "");
        assert_eq!((g, w.len()), (None, 2));
        assert!(l.contains("名前に版がない"), "{l}");

        // 番号が、入っているフォルダの名前にだけある
        let a = shelf.advise("abc123", "RJ01000060 架空の館 v1.3");
        assert_eq!(
            (a.suggest, a.code.as_str(), a.version.as_str()),
            (Some(Suggest::Replace), "RJ01000060", "1.3")
        );

        // 名前が同じ：同じ作品か確かめるように知らせる。番号がどちらにもあって違えば、別の作品
        let (g, w, l) = ask("番号のない庭 v2.1", "");
        assert_eq!((g, w), (Some(Suggest::Replace), vec![2]));
        assert!(l.contains("名前で見つけた"), "{l}");
        assert_eq!(ask("RJ01000070 番号のない庭 v2.1", "").0, Some(Suggest::Replace));
        assert_eq!(ask("RJ01000070 架空の館 v1.3", "").0, Some(Suggest::New));
        // 続編は別の作品
        assert_eq!(ask("番号のない庭2 v1.0", "").0, Some(Suggest::New));

        // 持っている作品のフォルダ名に版がなければ、中から読んだ版と比べ、そのことを出す
        let mut read = shelf_items(&d, &[("RJ01000063 霧の塔", "")]);
        read[0].inside = Some(crate::identify::InsideVersion {
            version: "1.4".into(),
            from: "readme".into(),
        });
        let a = Shelf::new(&read, 0.6).advise("RJ01000063_ver1.5", "");
        assert_eq!(a.suggest, Some(Suggest::Replace));
        assert!(a.lines.join("\n").contains("版（v1.4）は、説明書から読んだ"), "{:?}", a.lines);
        assert_eq!(Shelf::new(&read, 0.6).advise("RJ01000063_ver1.4", "").suggest, None);

        // 体験版
        assert_eq!(ask("RJ01000060 体験版 v1.5", "").0, None);
        assert_eq!(ask("RJ01000061 星降る港", "").0, Some(Suggest::Replace));
        // 種類がちがうかもしれないもの
        assert!(ask("RJ01000060 架空の館 v1.3 英語版", "").2.contains("種類がちがう"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn advises_patches_and_extras() {
        let d = long_temp_dir("arrivals-patch");
        let mut items = shelf_items(&d, &[("RJ01000060 架空の館 v1.0", ""), ("番号のない庭 v2.0", ""), ("包みの塔", "")]);
        items[2].is_archive = true;
        let shelf = Shelf::new(&items, 0.6);
        let ask = |name: &str, folder: &str| {
            let a = shelf.advise(name, folder);
            (a.suggest, a.works.clone(), a.lines.join("\n"))
        };
        assert_eq!(
            ask("RJ01000060 日本語化パッチ", ""),
            (
                Some(Suggest::Patch),
                vec![0],
                "「RJ01000060 架空の館 v1.0」に当てるパッチのようです。".into()
            )
        );
        // 名前が似ているものは、確かめるように知らせる
        let (g, w, l) = ask("番号のない庭の翻訳パッチ", "");
        assert_eq!((g, w), (Some(Suggest::Patch), vec![1]));
        assert!(l.contains("似ているだけ"), "{l}");
        // 名前が「patch」だけでも、入っているフォルダの名前でわかる
        assert_eq!(ask("patch", "番号のない庭").1, vec![1]);
        // どの作品のものかわからなければ、選んでもらう
        let (g, w, l) = ask("english patch", "");
        assert_eq!((g, w.len()), (Some(Suggest::Patch), 0));
        assert!(l.contains("どの作品のものかわかりません"), "{l}");
        // アーカイブのままの作品には当てられない
        let (g, _, l) = ask("包みの塔 翻訳パッチ", "");
        assert_eq!(g, None);
        assert!(l.contains("先に展開"), "{l}");
        // 特典は、作品でもパッチでもない
        assert_eq!(ask("RJ01000060 サントラ", "").0, None);
        let _ = fs::remove_dir_all(&d);
    }
}
