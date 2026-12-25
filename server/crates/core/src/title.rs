// 作品名を比べるための形と、似かたの計算（owned-core.ps1 の Normalize-Title・Get-Bigrams・OwnedMatch2）、RJ 番号の式（$script:CodeRe）。
// 前の PowerShell 版と同じ答えになるように書き直したもの。.NET Framework の文字の表（小文字・大文字・文字と数字・語の文字）は
// v4.0.0 でやめ、Rust の Unicode の扱いにした（手元の作品名・パス 1929 件で、整えた形が変わるものはなかった）。残している所：
//   - 小文字・大文字：1 文字ずつ変える。1 文字が 2 文字以上になるもの（İ・ŉ など）は変えない（見つけた場所を元の名前に戻せるように）
//   - NFKC：Windows の表は Rust の unicode-normalization より古く、新しい文字（㋿ など 239 字）を変えない → NFKC_KEEP の文字は変えない
//   - 長さと 2 文字ずつの区切り：.NET の文字（UTF-16 の単位）で数える（絵文字などは 2 単位）
//   - 最後の「文字と数字だけ残す」：Unicode の \p{L}・\p{N}（.NET とちがい、𠮷 など BMP の外の文字も残す）
//   - \b：「語の文字」（\w と ZWJ・ZWNJ）で見る
//   - 大文字小文字を区別しない -match：.NET は文字を小文字にしてから比べる → 同じく小文字にしてから、小文字の式で探す

use crate::patterns;
use fancy_regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use unicode_normalization::UnicodeNormalization;

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("正規表現をつくれません（{p}）: {e}"))
}

/// \b で見る語の文字（\w と ZWJ・ZWNJ）の文字の組。\b の代わりに、前の文字がこれでないことを見る
const NET_WORD: &str = r"[\w\x{200C}\x{200D}]";

/// RJ 番号など。PowerShell の -match（大文字小文字を区別しない）と同じく、小文字にした名前を小文字の式で探す
static CODE_RE: LazyLock<Regex> = LazyLock::new(|| {
    // 小文字にして意味が変わる書き方（\D・\S・\W・\P など）がないこと
    assert!(
        !patterns::CODE
            .as_bytes()
            .windows(2)
            .any(|w| w[0] == b'\\' && w[1].is_ascii_uppercase())
    );
    re(&patterns::CODE.to_lowercase())
});
static SEQUEL_RE: LazyLock<Regex> = LazyLock::new(|| re(patterns::SEQUEL_MARK));
/// 「| DLsite …」から後ろ。.NET の $ は「終わり」か「最後の改行の前」
static DLSITE_TAIL_RE: LazyLock<Regex> = LazyLock::new(|| re(r"\s*[|｜]\s*dlsite.*(?=\n?\z)"));
static BRACKET_RE: LazyLock<Regex> = LazyLock::new(|| re(r"\[[^\]]*\]|【[^】]*】|\([^)]*\)|〔[^〕]*〕"));
static VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?:(?<!{w})ver(?:sion)?\.?\s*|(?<!{w})v)\d+(?:[._\-]\d+)*[a-z]?",
        w = NET_WORD
    ))
});
static EDITION_RE: LazyLock<Regex> = LazyLock::new(|| re(patterns::EDITION_WORDS));
static ROMAN_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?<![a-z])(viii|vii|iii|ii|ix|iv|vi)(?![a-z])"));

/// 名前の中の RJ 番号など（大文字にして返す）。なければ None
pub fn find_code(s: &str) -> Option<String> {
    let lower = CiView::new(&lower_invariant(s)).view;
    let caps = CODE_RE.captures(&lower).ok()??;
    Some(caps.get(1)?.as_str().to_ascii_uppercase())
}

/// 大文字小文字を区別しない .NET の正規表現は、文字を国の設定（CultureInfo）の ToLower で小文字にしてから比べる。
/// ToLowerInvariant のあとでも、さらに変わる文字（ja-JP と en-US で同じ。PowerShell 5.1 で BMP の全部の文字を試した）
const CULTURE_LOWER_EXTRA: [(char, char); 13] = [
    ('\u{130}', 'i'),
    ('\u{1C5}', '\u{1C6}'),
    ('\u{1C8}', '\u{1C9}'),
    ('\u{1CB}', '\u{1CC}'),
    ('\u{1F2}', '\u{1F3}'),
    ('\u{3D2}', '\u{3C5}'),
    ('\u{3D3}', '\u{3CD}'),
    ('\u{3D4}', '\u{3CB}'),
    ('\u{3F4}', '\u{3B8}'),
    ('\u{1E9E}', '\u{DF}'),
    ('\u{2126}', '\u{3C9}'),
    ('\u{212A}', 'k'),
    ('\u{212B}', '\u{E5}'),
];

fn culture_extra(c: char) -> Option<char> {
    CULTURE_LOWER_EXTRA.iter().find(|&&(from, _)| from == c).map(|&(_, to)| to)
}

/// 大文字小文字を区別しない比べ方で見る形（小文字にしてある名前に、さらに CULTURE_LOWER_EXTRA をかけたもの）。
/// 見つけた場所を元の名前の場所に戻せるよう、文字ごとの位置を覚えておく（その文字がなければ、元の名前のまま）
struct CiView {
    view: String,
    /// (見る形の位置, 元の位置)。文字の境目ごと（最後は長さ）
    map: Option<Vec<(usize, usize)>>,
}

impl CiView {
    fn new(s: &str) -> CiView {
        if !s.chars().any(|c| culture_extra(c).is_some()) {
            return CiView {
                view: s.to_string(),
                map: None,
            };
        }
        let mut view = String::with_capacity(s.len());
        let mut map = Vec::new();
        for (i, c) in s.char_indices() {
            map.push((view.len(), i));
            view.push(culture_extra(c).unwrap_or(c));
        }
        map.push((view.len(), s.len()));
        CiView { view, map: Some(map) }
    }

    /// 小文字にしていない名前から作る（1 文字ずつ ToLowerInvariant と CULTURE_LOWER_EXTRA をかける）
    fn raw(s: &str) -> CiView {
        let mut view = String::with_capacity(s.len());
        let mut map = Vec::new();
        let mut moved = false;
        for (i, c) in s.char_indices() {
            map.push((view.len(), i));
            let l = lower_char(c);
            moved |= l.len_utf8() != c.len_utf8();
            view.push(l);
        }
        map.push((view.len(), s.len()));
        CiView {
            view,
            map: moved.then_some(map),
        }
    }

    fn orig(&self, pos: usize) -> usize {
        match &self.map {
            None => pos,
            Some(m) => m[m.binary_search_by_key(&pos, |&(v, _)| v).expect("文字の境目")].1,
        }
    }
}

/// 1 文字を小文字にする（2 文字以上になるものは変えない）
fn lower_one(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// 1 文字を大文字にする（2 文字以上になるものは変えない）
fn upper_one(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// 大文字小文字を区別しない比べ方で見る 1 文字（小文字にしたあとに CULTURE_LOWER_EXTRA）
fn lower_char(c: char) -> char {
    let l = lower_one(c);
    culture_extra(l).unwrap_or(l)
}

/// 小文字の式を、小文字にしていない文字に、PowerShell の -match（大文字小文字を区別しない）と同じく当てる。
/// 式は小文字で書く（\D・\S などの大文字の書き方は使わない）
pub fn ci_is_match(re: &Regex, s: &str) -> bool {
    re.is_match(&CiView::raw(s).view).unwrap_or(false)
}

/// PowerShell の -match・-replace（大文字小文字を区別しない）に使う式を作る（ci_is_match・ci_replace などに渡す）。
/// 頭の (?i) は外し、小文字にする。小文字にして意味が変わる書き方（\D・\S・\W・\P など）は使えない
pub fn ci_regex(p: &str) -> Regex {
    let p = p.strip_prefix("(?i)").unwrap_or(p);
    assert!(
        !p.as_bytes().windows(2).any(|w| w[0] == b'\\' && w[1].is_ascii_uppercase()),
        "小文字にできない式です: {p}"
    );
    re(&p.to_lowercase())
}

/// ci_is_match の置き換え（PowerShell の -replace）
pub fn ci_replace(re: &Regex, s: &str, rep: &str) -> String {
    let v = CiView::raw(s);
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for m in re.find_iter(&v.view).filter_map(|m| m.ok()) {
        let (a, b) = (v.orig(m.start()), v.orig(m.end()));
        out.push_str(&s[last..a]);
        out.push_str(rep);
        last = b;
    }
    out.push_str(&s[last..]);
    out
}

/// ci_is_match の最初に合ったところ（( ) の 1 つ目。元の文字で返す）
pub fn ci_capture1(re: &Regex, s: &str) -> Option<String> {
    let v = CiView::raw(s);
    let caps = re.captures(&v.view).ok()??;
    let g = caps.get(1)?;
    Some(s[v.orig(g.start())..v.orig(g.end())].to_string())
}

/// ci_is_match の最初に合ったところの、( ) の group 番目の場所（元の文字での位置）
pub fn ci_group(re: &Regex, s: &str, group: usize) -> Option<(usize, usize)> {
    let v = CiView::raw(s);
    let caps = re.captures(&v.view).ok()??;
    let g = caps.get(group)?;
    Some((v.orig(g.start()), v.orig(g.end())))
}

/// 語の文字（\w）を、正規表現の [ ] の中に書く形にしたもの（[{NET_W}.] のように使う）
pub const NET_W: &str = r"\w";

/// 大文字にする（1 文字ずつ。2 文字以上になるものは変えない）
pub fn upper_invariant(s: &str) -> String {
    s.chars().map(upper_one).collect()
}

/// 文字に合わせた正規表現の式（PowerShell の [regex]::Escape の文字を、大文字小文字を区別しない比べ方の形にしたもの）
pub fn ci_literal(s: &str) -> String {
    fancy_regex::escape(&CiView::raw(s).view).into_owned()
}

/// 大文字小文字を区別しない等しさ（PowerShell の -eq に近いもの。1 文字ずつ小文字にして比べる）
pub fn ci_eq(a: &str, b: &str) -> bool {
    a.chars().map(lower_char).eq(b.chars().map(lower_char))
}

/// 大文字小文字をそろえた形（覚えておく表の鍵に使う）
pub fn ci_key(s: &str) -> String {
    s.chars().map(lower_char).collect()
}

/// 「| DLsite …」から後ろを外す（Read-Wishlist の作品名。-replace '\s*[|｜]\s*DLsite.*$'）
pub fn strip_dlsite_tail(s: &str) -> String {
    ci_replace(&DLSITE_TAIL_RE, s, "")
}

/// PowerShell の -replace（大文字小文字を区別しない）と同じ置き換え
fn replace_ci(re: &Regex, s: &str, rep: &str) -> String {
    let v = CiView::new(s);
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for m in re.find_iter(&v.view).filter_map(|m| m.ok()) {
        let (a, b) = (v.orig(m.start()), v.orig(m.end()));
        out.push_str(&s[last..a]);
        out.push_str(rep);
        last = b;
    }
    out.push_str(&s[last..]);
    out
}

/// PowerShell の -match（大文字小文字を区別しない）
fn is_match_ci(re: &Regex, s: &str) -> bool {
    re.is_match(&CiView::new(s).view).unwrap_or(false)
}

/// 小文字にする（1 文字ずつ。2 文字以上になるものは変えない）
pub fn lower_invariant(s: &str) -> String {
    s.chars().map(lower_one).collect()
}

/// Windows の NFKC が知らない（変えない）文字。Rust の表では変わるもの（2026 年、Windows 11 の PowerShell 5.1 で調べた）
const NFKC_KEEP: [(u32, u32); 17] = [
    (0x558, 0x558),
    (0x58B, 0x58C),
    (0x209D, 0x209F),
    (0x32FF, 0x32FF),
    (0xA7F1, 0xA7F4),
    (0xAB69, 0xAB69),
    (0x10781, 0x10785),
    (0x10787, 0x107B0),
    (0x107B2, 0x107BF),
    (0x1B123, 0x1B126),
    (0x1CCD6, 0x1CCF9),
    (0x1D6A6, 0x1D6A6),
    (0x1DF95, 0x1DF95),
    (0x1DFCD, 0x1DFFF),
    (0x1E030, 0x1E06D),
    (0x1F16C, 0x1F16C),
    (0x1FBF0, 0x1FBF9),
];

fn nfkc_keep(c: char) -> bool {
    let c = c as u32;
    NFKC_KEEP.iter().any(|&(a, b)| a <= c && c <= b)
}

/// .NET の Normalize(FormKC)。NFKC_KEEP の文字はそのまま残し、その前後を別々に整える
pub fn nfkc_dotnet(s: &str) -> String {
    if !s.chars().any(nfkc_keep) {
        return s.nfkc().collect();
    }
    let mut out = String::with_capacity(s.len());
    let mut seg = String::new();
    for c in s.chars() {
        if nfkc_keep(c) {
            out.extend(seg.nfkc());
            seg.clear();
            out.push(c);
        } else {
            seg.push(c);
        }
    }
    out.extend(seg.nfkc());
    out
}

/// 同じ名前は何度も整えるので、結果を覚えて使い回す（とても多くなったら忘れて、覚え直す）
static NORM_CACHE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const NORM_CACHE_MAX: usize = 50_000;

/// 比較用に作品名を整える：全角半角統一・小文字化・[サークル名] や (Ver..) などの付加情報を除去・記号除去
pub fn normalize_title(title: &str) -> String {
    if title.is_empty() {
        return String::new();
    }
    if let Some(v) = NORM_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(title) {
        return v.clone();
    }
    let s = normalize_uncached(title);
    let mut cache = NORM_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= NORM_CACHE_MAX {
        cache.clear();
    }
    cache.insert(title.to_string(), s.clone());
    s
}

fn normalize_uncached(title: &str) -> String {
    // PowerShell の -replace・-match は大文字小文字を区別しない（replace_ci・is_match_ci）。[regex]::Replace は区別する
    let mut s = lower_invariant(&nfkc_dotnet(title));
    s = replace_ci(&DLSITE_TAIL_RE, &s, "");
    // 括弧の中（サークル名・版・体験版・言語など）は外す。ただし続き物を見分ける印（前編・後編・第2章など）は残す。
    // 外してしまうと【前編】と【後編】が同じ名前になり、片方しか持っていなくても「持っている」になるため
    if s.contains(['[', '【', '(', '〔']) {
        s = BRACKET_RE
            .replace_all(&s, |m: &Captures<'_, str>| {
                let marks: Vec<&str> = SEQUEL_RE.find_iter(&m[0]).filter_map(|x| x.ok()).map(|x| x.as_str()).collect();
                format!(" {} ", marks.join(" "))
            })
            .into_owned();
    }
    s = replace_ci(&VERSION_RE, &s, " ");
    // 英語の語は単語のときだけ外す（Demon の demo、Patchwork の patch を消さない）
    s = replace_ci(&EDITION_RE, &s, " ");
    // ローマ数字だけの語（ii〜ix）を数字にして、「作品Ⅱ」「作品II」「作品2」をそろえる（Ⅱ は NFKC で II になっている）。
    // PowerShell 版は先に -match で確かめ、合ったときだけ置き換える（確かめは区別しない・置き換えは区別するので、İ の前などでずれる）
    if !is_match_ci(&ROMAN_RE, &s) {
        return keep_letters_and_numbers(&s);
    }
    s = ROMAN_RE
        .replace_all(&s, |m: &Captures<'_, str>| {
            match &m[0] {
                "ii" => "2",
                "iii" => "3",
                "iv" => "4",
                "vi" => "6",
                "vii" => "7",
                "viii" => "8",
                _ => "9",
            }
            .to_string()
        })
        .into_owned();
    keep_letters_and_numbers(&s)
}

/// 文字と数字でないものの続き（[^\p{L}\p{N}]+）
static NOT_LETTER_OR_NUMBER: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"[^\p{L}\p{N}]+").expect("文字と数字でないものの式"));

/// 文字と数字だけ残す（[^\p{L}\p{N}] を消す）
fn keep_letters_and_numbers(s: &str) -> String {
    NOT_LETTER_OR_NUMBER.replace_all(s, "").into_owned()
}

/// -replace '[^\p{L}\p{N}]+', ' '（文字と数字でないものの続きを空白 1 つにする）
pub fn letters_and_numbers_spaced(s: &str) -> String {
    NOT_LETTER_OR_NUMBER.replace_all(s, " ").into_owned()
}

/// 名前の中の RJ 番号などを全部（大文字・見つけた順・重なりなし）。OwnedInside.Add
pub fn find_codes(s: &str, found: &mut Vec<String>) {
    let lower = CiView::new(&lower_invariant(s)).view;
    for c in CODE_RE.captures_iter(&lower).filter_map(|c| c.ok()) {
        if let Some(g) = c.get(1) {
            let code = g.as_str().to_ascii_uppercase();
            if !found.contains(&code) {
                found.push(code);
            }
        }
    }
}

/// 2 文字ずつに区切った集まり（.NET の文字＝UTF-16 の単位で区切る。1 文字ならその 1 文字、空なら空）。
/// 並べて重複を外した数の列にしておき、重なりは突き合わせで数える
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bigrams(Vec<u32>);

impl Bigrams {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub fn bigrams(s: &str) -> Bigrams {
    let u: Vec<u16> = s.encode_utf16().collect();
    let mut v: Vec<u32> = match u.len() {
        0 => Vec::new(),
        // 1 文字は上の 16 ビットが 0。2 文字の組の 1 文字目が U+0000 になることはない（整えた名前に残らない）
        1 => vec![u[0] as u32],
        _ => u.windows(2).map(|w| ((w[0] as u32) << 16) | w[1] as u32).collect(),
    };
    v.sort_unstable();
    v.dedup();
    Bigrams(v)
}

/// 2 文字ずつに区切った重なり具合（0〜1）
pub fn dice(a: &Bigrams, b: &Bigrams) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    dice_of(common(a, b), a, b)
}

/// 両方にある組の数
fn common(a: &Bigrams, b: &Bigrams) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0usize);
    while i < a.0.len() && j < b.0.len() {
        match a.0[i].cmp(&b.0[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                n += 1;
                i += 1;
                j += 1;
            }
        }
    }
    n
}

fn dice_of(n: usize, a: &Bigrams, b: &Bigrams) -> f64 {
    2.0 * n as f64 / (a.len() + b.len()) as f64
}

/// 比べる相手（整えた名前と、その 2 文字ずつの集まり）
pub struct Cand {
    pub norm: String,
    pub bigrams: Bigrams,
    /// .NET の長さ（UTF-16 の単位）
    pub len16: usize,
}

impl Cand {
    pub fn new(norm: String) -> Cand {
        Cand {
            bigrams: bigrams(&norm),
            len16: norm.encode_utf16().count(),
            norm,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BestMatch {
    /// いちばん似ている候補の番号（なければ None）
    pub index: Option<usize>,
    pub score: f64,
    /// 完全に一致した
    pub exact: bool,
}

/// 作品名にいちばん似ている候補を探す（OwnedMatch2.Best）
///   完全一致 → 1.0 ですぐ返す
///   片方がもう片方を含む（短い方が contain_min 文字以上）→ 少なくとも contain_score
///   skip に入っている候補は見ない（「別の作品」と確かめた候補）
pub fn best(w: &Cand, cands: &[Cand], contain_min: usize, contain_score: f64, skip: Option<&HashSet<usize>>) -> BestMatch {
    let mut out = BestMatch {
        index: None,
        score: 0.0,
        exact: false,
    };
    if w.norm.is_empty() {
        return out;
    }
    for (i, c) in cands.iter().enumerate() {
        if skip.is_some_and(|s| s.contains(&i)) || c.norm.is_empty() {
            continue;
        }
        if c.norm == w.norm {
            return BestMatch {
                index: Some(i),
                score: 1.0,
                exact: true,
            };
        }
        let (a, b) = (&w.bigrams, &c.bigrams);
        let short = w.len16.min(c.len16);
        // 全部の組が重なったとしても、今のいちばんに届かないなら、細かく比べない（作品が多いとき、ほとんどはここで済む）
        let all = a.len().min(b.len());
        if dice_of(all, a, b) <= out.score && (short < contain_min || contain_score <= out.score) {
            continue;
        }
        let n = common(a, b);
        let mut s = dice_of(n, a, b);
        // 片方がもう片方を含むなら、短いほうの組は全部重なる（1 文字だけのときは、組が 2 文字の組と合わないので見分けられない）
        if short >= contain_min && (n == all || short < 2) && (w.norm.contains(&c.norm) || c.norm.contains(&w.norm)) {
            s = s.max(contain_score);
        }
        if s > out.score {
            out.score = s;
            out.index = Some(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_like_powershell_tests() {
        let n = normalize_title;
        let want = n("架空の冒険2");
        assert_eq!(n("架空の冒険Ⅱ"), want);
        assert_eq!(n("架空の冒険II"), want);
        assert_eq!(n("架空の冒険ＩＩ"), want);
        assert_eq!(n("架空の冒険 ii"), want);
        assert_ne!(n("架空の冒険II"), n("架空の冒険III"));
        assert_eq!(n("Fictional Mix"), "fictionalmix");
        assert_eq!(n("Via Fiction"), "viafiction");
        assert_eq!(n("I Am Fiction"), "iamfiction");
        assert_ne!(n("架空の冒険【前編】"), n("架空の冒険【後編】"));
        assert_eq!(n("架空の冒険（上巻）"), n("架空の冒険 上巻"));
        assert_eq!(n("Fiction Tale (Part 2)"), "fictiontalepart2");
        assert_eq!(n("Fiction Tale [Vol.3]"), "fictiontalevol3");
        assert_eq!(n("Demon Castle"), "demoncastle");
        assert_eq!(n("Patchwork Girl"), "patchworkgirl");
        assert_eq!(n("Fiction Tale English Patch"), "fictiontale");
        assert_eq!(n("Fiction Tale_trial"), "fictiontale");
        assert_eq!(n("ＦＩＣＴＩＯＮ　Ｔａｌｅ"), "fictiontale");
        assert_eq!(n("架空①"), n("架空1"));
        assert_eq!(n("架空〜物語～"), "架空物語");
        assert_eq!(n("架空の冒険 ver1.02 | DLsite 同人"), "架空の冒険");
        assert_eq!(n(""), "");
    }

    #[test]
    fn letters_case_and_nfkc() {
        // 1 文字ずつ小文字・大文字にする。2 文字以上になるもの（İ・ß の大文字）は変えない
        assert_eq!(lower_invariant("AǅẞΣİ"), "aǆßσİ");
        assert_eq!(upper_invariant("aßǆ"), "AßǄ");
        // 大文字小文字を区別しない比べ方では、İ も i と同じに見る
        assert!(ci_eq("İ", "i"));
        // ㋿ を NFKC で変えない（Windows の表に合わせる）
        assert_eq!(nfkc_dotnet("㋿ＡⅡ"), "㋿AII");
        // 文字と数字だけ残す。BMP の外の文字（𠮷）も残し、絵文字は消す
        assert_eq!(normalize_title("𠮷の架空😀"), "𠮷の架空");
        assert_eq!(letters_and_numbers_spaced("架空・物語!!2"), "架空 物語 2");
    }

    #[test]
    fn codes() {
        assert_eq!(find_code("[架空] rj01000001 作品").as_deref(), Some("RJ01000001"));
        assert_eq!(find_code("xRJ123456"), None);
        assert_eq!(find_code("RJ123456789"), None);
        assert_eq!(find_code("VJ0123456").as_deref(), Some("VJ0123456"));
    }

    /// 途中で飛ばしても、全部をそのまま比べたときと同じ答えになる
    #[test]
    fn best_is_the_same_as_comparing_everything() {
        // 短い字の並びを、決まった順でばらばらに作る（含む・同じ・少しだけ似ている、が全部出る）
        let mut x = 12345u32;
        let mut next = |n: u32| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (x >> 16) % n
        };
        let mut word = |max: u32| -> String { (0..next(max)).map(|_| ['あ', 'い', 'う', 'a', '𠮷'][next(5) as usize]).collect() };
        let cands: Vec<Cand> = (0..400).map(|_| Cand::new(word(9))).collect();
        for _ in 0..400 {
            let w = Cand::new(word(9));
            for (min, score) in [(4, 0.85), (1, 0.5), (2, 0.999)] {
                let mut want = BestMatch {
                    index: None,
                    score: 0.0,
                    exact: false,
                };
                for (i, c) in cands.iter().enumerate().filter(|(_, c)| !w.norm.is_empty() && !c.norm.is_empty()) {
                    if c.norm == w.norm {
                        want = BestMatch {
                            index: Some(i),
                            score: 1.0,
                            exact: true,
                        };
                        break;
                    }
                    let mut s = dice(&w.bigrams, &c.bigrams);
                    if w.len16.min(c.len16) >= min && (w.norm.contains(&c.norm) || c.norm.contains(&w.norm)) {
                        s = s.max(score);
                    }
                    if s > want.score {
                        (want.index, want.score) = (Some(i), s);
                    }
                }
                assert_eq!(best(&w, &cands, min, score, None), want, "{}", w.norm);
            }
        }
    }

    #[test]
    fn similarity() {
        assert_eq!(bigrams("a").len(), 1);
        assert_eq!(bigrams("").len(), 0);
        assert_eq!(bigrams("abab").len(), 2);
        assert_eq!(dice(&bigrams("abcd"), &bigrams("abce")), 2.0 * 2.0 / 6.0);
        let cands: Vec<Cand> = ["架空の冒険", "架空の冒険外伝", "ちがう名前"]
            .iter()
            .map(|s| Cand::new(s.to_string()))
            .collect();
        let w = Cand::new("架空の冒険".into());
        assert_eq!(
            best(&w, &cands, 4, 0.85, None),
            BestMatch {
                index: Some(0),
                score: 1.0,
                exact: true
            }
        );
        let skip: HashSet<usize> = [0].into();
        let m = best(&w, &cands, 4, 0.85, Some(&skip));
        assert_eq!((m.index, m.score, m.exact), (Some(1), 0.85, false));
    }
}
