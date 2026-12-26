// フォルダ名に版がない作品の版を、作品の中から読む：
//   ・中のフォルダ・exe・テキストファイルの名前（「架空の冒険 v1.02\Game.exe」「readme_ver1.02.txt」など）
//   ・説明書・更新履歴のテキスト（「Ver.1.02」「バージョン：1.02」と書いてある行）
//   ・ゲームの題名（ツクールの gameTitle など。「架空の冒険 ver1.02」）
//   ・ゲームの設定：Unity の bundleVersion（*_Data\globalgamemanagers）と、Ren'Py の config.version（game\options.rpy）
// 上の 3 つは、いちばん新しいものにする（直し忘れて古いままのことはあっても、まだない版が書いてあることはまずない）。
// ゲームの設定は、直していない作者が多いので、ほかになかったときだけ使い、エンジンがはじめに入れる値なら読まなかったことにする。
// ここは読むだけ。まちがうこともあるので、消すものを決める所（重なった作品）では使わない

use super::{inner_game_title, name_without_ext, read_text_any_encoding, unity_app_info};
use crate::dedupe::{compare_work_version, game_root, is_extra_name, is_patch_name, is_trial_name};
use crate::pathsep::SEP;
use crate::patterns;
use crate::rename::{join, strip_prefix_ci};
use crate::title::{ci_is_match, ci_regex, lower_invariant, nfkc_dotnet};
use crate::updates::folder_version;
use fancy_regex::Regex;
use std::cmp::Reverse;
use std::path::Path;
use std::sync::LazyLock;

/// 読むテキストファイルの大きさと数の上限
const MAX_TEXT_BYTES: u64 = 200 * 1024;
const MAX_TEXTS: usize = 20;
/// Unity の設定のファイルの大きさの上限（ふつうは数 MB まで）
const MAX_UNITY_BYTES: u64 = 64 * 1024 * 1024;
/// 題名とみなす、説明書の頭の行の数
const HEAD_LINES: usize = 6;

/// 版を読んだ所（目録に書く値, 画面の言葉）
pub const VERSION_FROM: [(&str, &str); 4] = [
    ("name", "中のフォルダやファイルの名前"),
    ("readme", "説明書"),
    ("title", "ゲームの題名"),
    ("engine", "ゲームの設定"),
];

/// 作品の中から読んだ版
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InsideVersion {
    pub version: String,
    /// 読んだ所（VERSION_FROM の値）
    pub from: String,
}

/// 読んだ所の、画面の言葉（知らない値は空）
pub fn version_from_label(from: &str) -> &'static str {
    VERSION_FROM.iter().find(|(k, _)| *k == from).map_or("", |(_, l)| l)
}

/// 作品（フォルダ）の中から読んだ版。読めなければ（アーカイブ・ないパスも）None
pub fn inside_version(work: &str) -> Option<InsideVersion> {
    if !Path::new(work).is_dir() {
        return None;
    }
    let root = game_root(work);
    let layers = layers(work, &root);
    let from_text = [
        ("name", name_version(&layers)),
        ("readme", readme_version(work, &layers)),
        ("title", some(folder_version(&nfkc_dotnet(&inner_game_title(&root))))),
    ];
    let mut best: Option<InsideVersion> = None;
    for (from, version) in from_text {
        let Some(version) = version else { continue };
        if best.as_ref().is_none_or(|b| compare_work_version(&version, &b.version) == Some(1)) {
            best = Some(InsideVersion {
                version,
                from: from.into(),
            });
        }
    }
    best.or_else(|| {
        engine_version(&root).map(|version| InsideVersion {
            version,
            from: "engine".into(),
        })
    })
}

fn some(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// 作品のフォルダから、ゲームの本体のあるフォルダまで（どちらも入る。「作品\作品\Game.exe」のような入れ子）
fn layers(work: &str, root: &str) -> Vec<String> {
    let mut out = vec![work.to_string()];
    let rest = strip_prefix_ci(root, &format!("{}{SEP}", work.trim_end_matches(SEP))).unwrap_or_default();
    for name in rest.split(SEP).filter(|s| !s.is_empty()) {
        out.push(join(&out[out.len() - 1], name));
    }
    out
}

/// 直下のもの（名前, フォルダか, 大きさ）。読めなければ空
fn entries(dir: &str) -> Vec<(String, bool, u64)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), m.is_dir(), m.len()))
        })
        .collect()
}

// ---------- 名前 ----------

static NOT_GAME_EXE_RE: LazyLock<Regex> = LazyLock::new(|| ci_regex(patterns::NOT_GAME_EXE));
static README_RE: LazyLock<Regex> = LazyLock::new(|| ci_regex(patterns::README_NAME));
/// 更新履歴らしい名前
static HISTORY_RE: LazyLock<Regex> = LazyLock::new(|| {
    ci_regex(
        r"更新|履歴|アップデート|バージョン|change[\s_-]?log|history|(?:release|patch|update)[\s_-]?notes?|^(?:update|version|ver)(?![a-z])",
    )
});
/// 作品の版が書いてあっても、作品のものではないテキスト（ライセンス・記録・部品の説明など）
static NOT_ABOUT_WORK_RE: LazyLock<Regex> = LazyLock::new(|| {
    ci_regex(
        r"licen[sc]e|copying|copyright|credit|third[\s_-]?party|ライセンス|規約|クレジット|フォント|font|plugin|プラグイン|appid|traceback|errors?|(?<![a-z])log(?![a-z])",
    )
});

fn is_text(name: &str) -> bool {
    let lower = name.to_lowercase();
    let stem = name_without_ext(name);
    let doc = lower.ends_with(".txt") || lower.ends_with(".md") || (!name.contains('.') && ci_is_match(&README_RE, name));
    // 翻訳パッチなどの説明書の版は、作品の版ではない
    doc && (ci_is_match(&HISTORY_RE, stem) || (!is_patch_name(stem) && !is_extra_name(stem) && !ci_is_match(&NOT_ABOUT_WORK_RE, stem)))
}

/// 中のフォルダ（作品のフォルダとゲームの本体の間のもの）・exe・テキストファイルの名前の版
fn name_version(layers: &[String]) -> Option<String> {
    let mut found: Vec<String> = Vec::new();
    let mut add = |name: &str| found.extend(some(folder_version(&nfkc_dotnet(name))));
    for (i, dir) in layers.iter().enumerate() {
        if i > 0 {
            add(crate::owned::leaf(dir));
        }
        for (name, is_dir, _) in entries(dir) {
            let stem = name_without_ext(&name);
            let exe = name.to_lowercase().ends_with(".exe") && !ci_is_match(&NOT_GAME_EXE_RE, &name) && !is_patch_name(stem);
            if !is_dir && (exe || is_text(&name)) {
                add(stem);
            }
        }
    }
    newest(&found)
}

// ---------- 説明書・更新履歴 ----------

/// 説明書の入っていそうなフォルダ
static DOC_DIR_RE: LazyLock<Regex> = LazyLock::new(|| ci_regex(r"^(?:docs?|documents?|説明|更新履歴)"));

fn readme_version(work: &str, layers: &[String]) -> Option<String> {
    // (説明書らしい名前か, パス, 名前)
    let mut files: Vec<(bool, String, String)> = Vec::new();
    let mut take = |dir: &str, list: Vec<(String, bool, u64)>| {
        for (name, is_dir, len) in list {
            if !is_dir && len < MAX_TEXT_BYTES && is_text(&name) {
                let known = ci_is_match(&README_RE, &name) || ci_is_match(&HISTORY_RE, &name);
                files.push((known, join(dir, &name), name));
            }
        }
    };
    for dir in layers {
        let list = entries(dir);
        for (name, _, _) in list.iter().filter(|e| e.1) {
            let doc = ci_is_match(&DOC_DIR_RE, name) || ci_is_match(&README_RE, name);
            let sub = join(dir, name);
            if doc && !is_trial_name(name) && !is_patch_name(name) && !is_extra_name(name) && !layers.contains(&sub) {
                take(&sub, entries(&sub));
            }
        }
        take(dir, list);
    }
    debug_assert!(layers.first().is_some_and(|l| l == work));
    // 数が多すぎるときも、説明書らしいものは見る
    files.sort_by(|a, b| (Reverse(a.0), &a.1).cmp(&(Reverse(b.0), &b.1)));
    let found: Vec<String> = files
        .iter()
        .take(MAX_TEXTS)
        .filter_map(|(_, path, name)| {
            let b = std::fs::read(path).ok()?;
            newest(&text_versions(&read_text_any_encoding(&b), ci_is_match(&HISTORY_RE, name)))
        })
        .collect();
    newest(&found)
}

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("正規表現をつくれません（{p}）: {e}"))
}

/// 版の数字（「1.02」「1.0.3a」「2026.12.01」）。点のない「ver2」は、部品や OS の名前と紛れるので読まない
const NUM: &str = r"(\d+(?:[._]\d+)+[a-z]?)(?![a-z0-9]|[._]\d)";
/// 版の前の書き方
const VER: &str = r"(?:バージョン|ヴァージョン|(?<![a-z0-9])(?:version|ver|v))[\s.:】\])」』〕-]*v?";
const DATE: &str = r"(?<![\d.])(?:20\d{2}|\d{2})\s?[./年-]\s?\d{1,2}\s?[./月-]\s?\d{1,2}(?:\s?日)?(?!\d|\.\d)";

// どれも、NFKC で全角をそろえて小文字にした行に当てる
static VER_RE: LazyLock<Regex> = LazyLock::new(|| re(&format!("{VER}{NUM}")));
static VER_HEAD_RE: LazyLock<Regex> = LazyLock::new(|| re(&format!("^{VER}{NUM}")));
/// 「ver1.00 → ver1.01」の後ろ
static VER_TO_RE: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"^\s*(?:→|⇒|->|=>|から|~|〜)\s*(?:{VER})?{NUM}")));
/// 数字だけの版。「1.5 倍」のような量は除く
static BARE_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^{NUM}(?!\s*(?:倍|%|秒|分|時|年|月|日|人|個|円|章|話|割|周|[kmg]b|px))(.*)$"
    ))
});
/// 「バージョン」だけの行（版は次の行）
static VER_LABEL_RE: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:バージョン|ヴァージョン|version|ver)(?:情報)?[\s.:】\])」』〕]*$"));
static NEXT_LINE_RE: LazyLock<Regex> = LazyLock::new(|| re(&format!("^v?{NUM}")));
static DATE_RE: LazyLock<Regex> = LazyLock::new(|| re(DATE));
/// 行の頭の飾り・日付・曜日
static DECO_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^(?:[\s■□◆◇●○★☆◎▼▽▲△♦※=\-−─━_*#~〜・•>|+【】\[\]()「」『』〔〕<>《》〈〉:、,/]+|{DATE}|[日月火水木金土](?=\s*\)))+"
    ))
});
/// 版の前に付く言葉
static LEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:最新|現在|更新|変更|修正|改訂|履歴|内容|情報|点|アップデート|公開|作品|ゲーム|本作|の|updated?|current|latest|game|release|[\s:】\])」』〕-])+",
    )
});
/// ここから後ろは更新履歴
static HISTORY_HEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:(?:更新|変更|修正|改訂|改版|アップデート|バージョン|version|update)\s*(?:履歴|情報|内容|history|log)|履歴|change\s*log|history|release\s*notes?)",
    )
});
/// 題名の行の版でも、作品のものではない（エンジン・部品・動作環境）
static NOT_WORK_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"ツクール|rpg\s*maker|unity|unreal|吉里吉里|kirikiri|krkr|ティラノ|tyrano|ウディタ|wolf|ren'?py|godot|game\s*maker|nw\.?js|electron|directx|live2d|spine|windows|android|chrome|プラグイン|plugin|素材|フォント|font|runtime|ランタイム|\.net|java|動作|対応",
    )
});

/// テキストに書いてある版（書いてある順）。history は更新履歴のファイルか
fn text_versions(text: &str, history: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut in_history = history;
    let mut after_label = false;
    let mut seen = 0;
    for raw in text.lines() {
        let line = lower_invariant(&nfkc_dotnet(raw));
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        seen += 1;
        let cut = |re: &Regex, s: &str| re.find(s).ok().flatten().map_or(0, |m| m.end());
        let body = &line[cut(&DECO_RE, line)..];
        let labeled = std::mem::replace(&mut after_label, is(&VER_LABEL_RE, body));
        in_history |= is(&HISTORY_HEAD_RE, body);
        // これから出す版
        if line.contains("予定") {
            continue;
        }
        let head = &body[cut(&LEAD_RE, body)..];
        let head = &head[cut(&DECO_RE, head)..];
        let found = capture(&VER_HEAD_RE, head)
            .or_else(|| capture(&VER_HEAD_RE, body))
            .or_else(|| labeled.then(|| capture(&NEXT_LINE_RE, body)).flatten())
            .or_else(|| in_history.then(|| bare_version(line, head)).flatten())
            .or_else(|| {
                (seen <= HEAD_LINES && !is(&NOT_WORK_LINE_RE, line))
                    .then(|| capture(&VER_RE, line))
                    .flatten()
            });
        if let Some((v, rest)) = found {
            out.push(v);
            out.extend(capture(&VER_TO_RE, rest).map(|(v, _)| v));
        }
    }
    out
}

fn is(re: &Regex, s: &str) -> bool {
    re.is_match(s).unwrap_or(false)
}

/// 1 つ目の組（版）と、その後ろ
fn capture<'a>(re: &Regex, s: &'a str) -> Option<(String, &'a str)> {
    let g = re.captures(s).ok()??.get(1)?;
    Some((g.as_str().replace('_', "."), &s[g.end()..]))
}

/// 更新履歴の「1.02（2026/12/01）」「2026/12/01 1.02 …」のような、数字だけの版。日付のない行は、版だけの行のときだけ
fn bare_version<'a>(line: &str, head: &'a str) -> Option<(String, &'a str)> {
    let (v, rest) = capture(&BARE_RE, head)?;
    let alone = rest.chars().all(|c| !c.is_alphanumeric());
    // 「26.12.01」は版でなく日付
    let date = is(&DATE_RE, &v);
    (!date && (alone || is(&DATE_RE, line))).then_some((v, rest))
}

/// いちばん新しいもの。「1.02」と「1.1」のように比べられないものが混ざるときは、更新履歴の向き（古い順か新しい順か）から決める。
/// 向きもわからなければ None
fn newest(list: &[String]) -> Option<String> {
    let mut best = list.first()?;
    let mut sure = true;
    for v in &list[1..] {
        match compare_work_version(v, best) {
            Some(1) => best = v,
            Some(_) => {}
            None => sure = false,
        }
    }
    if sure {
        return Some(best.clone());
    }
    let steps: i32 = list.windows(2).filter_map(|w| compare_work_version(&w[1], &w[0])).sum();
    match steps {
        1.. => list.last().cloned(),
        0 => None,
        _ => list.first().cloned(),
    }
}

// ---------- ゲームの設定 ----------

/// エンジンがはじめに入れておく値（作者が決めたものとは言えない）
const UNTOUCHED: [&str; 4] = ["0.1", "0.1.0", "1.0", "1.0.0"];

static RENPY_VERSION_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(?m)^\s*(?:define\s+)?config\.version\s*=\s*u?["']([^"'\r\n]+)["']"#).unwrap());

fn engine_version(root: &str) -> Option<String> {
    let v = unity_version(root).or_else(|| {
        let b = std::fs::read(join(&join(root, "game"), "options.rpy")).ok()?;
        let text = read_text_any_encoding(&b);
        setting_version(&RENPY_VERSION_RE.captures(&text)?[1])
    })?;
    (!UNTOUCHED.contains(&v.as_str())).then_some(v)
}

static SETTING_VERSION_RE: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"^\s*(?:ver(?:sion)?\.?\s*|v)?{NUM}")));

/// 設定の版の文字（「1.02」「v1.02 体験版」など）から、版
fn setting_version(s: &str) -> Option<String> {
    capture(&SETTING_VERSION_RE, &lower_invariant(&nfkc_dotnet(s))).map(|(v, _)| v)
}

fn unity_version(root: &str) -> Option<String> {
    let (company, product) = unity_app_info(root)?;
    platform::sys::find_names(root, "*_Data", true).iter().find_map(|d| {
        let p = Path::new(root).join(d).join("globalgamemanagers");
        if std::fs::metadata(&p).ok()?.len() > MAX_UNITY_BYTES {
            return None;
        }
        bundle_version(&std::fs::read(p).ok()?, &company, &product)
    })
}

/// Unity の文字の書き方：長さ（4 バイト）と中身。4 の倍数まで 0 で埋める
fn unity_string(s: &str) -> Vec<u8> {
    let mut b = (s.len() as u32).to_le_bytes().to_vec();
    b.extend(s.as_bytes());
    b.resize(b.len().next_multiple_of(4), 0);
    b
}

/// PlayerSettings は、会社名・作品名・…（数や真偽）…・bundleVersion の順に並ぶ（Unity 5.6〜6 で同じ）。
/// 会社名と作品名は app.info でわかるので、そこを目印にして、後ろの、版の形をした最初の文字を読む
fn bundle_version(b: &[u8], company: &str, product: &str) -> Option<String> {
    /// 作品名から bundleVersion までの、見る長さ（ふつうは 600 バイトほど）
    const REACH: usize = 4 * 1024;
    let mark = [unity_string(company), unity_string(product)].concat();
    let mut from = 0;
    while let Some(i) = b.get(from..)?.windows(mark.len()).position(|w| w == mark) {
        let start = from + i + mark.len();
        let hit = (start..b.len().min(start + REACH)).step_by(4).find_map(|at| version_at(b, at));
        if let Some((mut version, mut next)) = hit {
            // Unity 6 は、visionOS と tvOS の版が、すぐ前に並ぶ
            while let Some((v, n)) = version_at(b, next) {
                (version, next) = (v, n);
            }
            return Some(version);
        }
        from = start;
    }
    None
}

/// at に、版の形をした Unity の文字があれば、版と、その次の場所
fn version_at(b: &[u8], at: usize) -> Option<(String, usize)> {
    let len = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize;
    if !(3..=40).contains(&len) {
        return None;
    }
    let end = at + 4 + len;
    let next = end.next_multiple_of(4);
    let text = std::str::from_utf8(b.get(at + 4..end)?).ok()?;
    let clean = !text.chars().any(char::is_control) && b.get(end..next)?.iter().all(|&x| x == 0);
    Some((setting_version(text).filter(|_| clean)?, next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{temp_dir, win};
    use std::path::PathBuf;

    fn put(dir: &Path, rel: &str, bytes: &[u8]) {
        let p = dir.join(win(rel));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    fn work(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = temp_dir(name).join("架空の冒険");
        for (rel, text) in files {
            put(&d, rel, text.as_bytes());
        }
        d
    }

    fn read(d: &Path) -> Option<(String, String)> {
        inside_version(&d.to_string_lossy()).map(|v| (v.version, v.from))
    }

    fn got(version: &str, from: &str) -> Option<(String, String)> {
        Some((version.into(), from.into()))
    }

    fn last(text: &str) -> Option<String> {
        newest(&text_versions(text, false))
    }

    #[test]
    fn names_inside() {
        let d = work(
            "version-name",
            &[("架空の冒険 Ver1.03\\Game.exe", ""), ("あらすじ.txt", "むかしむかし")],
        );
        assert_eq!(read(&d), got("1.03", "name"));
        // 部品・パッチの名前の版は、作品の版ではない
        let d = work(
            "version-name-parts",
            &[
                ("Game.exe", ""),
                ("v8_context_snapshot.bin", ""),
                ("vc_redist_v14.2.exe", ""),
                ("update_v1.1.exe", ""),
                ("翻訳パッチ v0.9.txt", "ver0.9"),
                ("license_v2.0.txt", "Version 2.0"),
            ],
        );
        assert_eq!(read(&d), None);
        assert_eq!(inside_version(&d.join("Game.exe").to_string_lossy()), None);
    }

    #[test]
    fn readme_lines() {
        for (text, want) in [
            ("架空の冒険　Ｖｅｒ１．０２\n\n遊んでくれてありがとう", Some("1.02")),
            ("【作品名】架空の冒険\n【バージョン】1.10\n", Some("1.10")),
            ("■バージョン\n　1.05b\n", Some("1.05b")),
            // 新しい順・古い順
            (
                "はじめに\n■更新履歴\n・2026/12/01 ver1.10 直した\n・2026/11/01 ver1.9\n・ver1.0 公開",
                Some("1.10"),
            ),
            ("更新履歴\nver1.00 公開\nver1.01 直した\nver1.02 直した\n", Some("1.02")),
            // 1.02 と 1.1 は比べられないので、並びの向きから
            (
                "更新履歴\n1.0 (2026/01/01)\n1.01 (2026/02/01)\n1.02 (2026/03/01)\n1.1 (2026/04/01)",
                Some("1.1"),
            ),
            ("更新履歴\n1.1 (2026/04/01)\n1.02 (2026/03/01)\n1.01 (2026/02/01)\n", Some("1.1")),
            ("修正履歴\nver1.00 → ver1.01：直した", Some("1.01")),
            ("最新バージョン：2.0.1\n", Some("2.0.1")),
            ("Changelog\nv1.2.3 - fixed\nv1.2.2 - fixed\n", Some("1.2.3")),
            ("架空の冒険 ver2026.12.01\n", Some("2026.12.01")),
            // 作品のものではない・版ではない
            ("RPGツクールMZ Ver1.5.0 で作りました", None),
            ("動作環境：DirectX Ver9.0", None),
            ("ver1.5 で追加する予定", None),
            ("更新履歴\n2026/12/01 1.5倍速を足した\n2026.12.01\n", None),
            ("本文は 1.02 と書いてあるだけ", None),
            ("ver2 のころの話", None),
            // 頭の行より後ろは、行の頭にあるものだけ
            ("1\n2\n3\n4\n5\n6\n7\n使ったもの：架空の部品 ver3.4.5\n", None),
        ] {
            assert_eq!(last(text).as_deref(), want, "{text}");
        }
        // 向きがわからなければ、決めない
        assert_eq!(newest(&["1.02".into(), "1.1".into()]), None);
    }

    #[test]
    fn readme_files() {
        // Shift_JIS の「架空 ver1.04」
        let sjis = [&[0x89, 0xCB, 0x8B, 0xF3][..], b" ver1.04\r\n"].concat();
        let d = work("version-readme", &[("Game.exe", ""), ("www\\js\\readme.txt", "Ver 9.9")]);
        put(&d, "はじめに.txt", &sjis);
        assert_eq!(read(&d), got("1.04", "readme"));
        // 説明書のフォルダの中と、名前。新しいほうにする
        put(&d, "説明書\\更新履歴.txt", "1.05\n1.04\n".as_bytes());
        assert_eq!(read(&d), got("1.05", "readme"));
        put(&d, "readme_v1.06.txt", b"");
        assert_eq!(read(&d), got("1.06", "name"));
    }

    #[test]
    fn game_title() {
        let d = work(
            "version-title",
            &[
                ("Game.exe", ""),
                ("www\\data\\System.json", r#"{"gameTitle":"架空の冒険 ver1.07"}"#),
            ],
        );
        assert_eq!(read(&d), got("1.07", "title"));
    }

    /// Unity の PlayerSettings の作り物：会社名・作品名のあとに数をはさんで strings
    fn settings(company: &str, product: &str, strings: &[&str]) -> Vec<u8> {
        let mut b = vec![7u8; 64];
        b.extend(unity_string(company));
        b.extend(unity_string(product));
        for i in [0u32, 1, 3, 1920, 1080, 16, 0x3F80_0000] {
            b.extend(i.to_le_bytes());
        }
        for s in strings {
            b.extend(unity_string(s));
        }
        b.extend([0u8; 64]);
        b
    }

    #[test]
    fn unity_settings() {
        let v = |strings: &[&str]| bundle_version(&settings("架空堂", "架空の冒険", strings), "架空堂", "架空の冒険");
        assert_eq!(v(&["public.app-category.games", "1.2.3"]).as_deref(), Some("1.2.3"));
        // visionOS・tvOS・bundleVersion
        assert_eq!(v(&["1.0", "1.0", "1.08"]).as_deref(), Some("1.08"));
        assert_eq!(v(&["v1.09 体験版"]).as_deref(), Some("1.09"));
        assert_eq!(v(&["beta"]), None);
        assert_eq!(
            bundle_version(&settings("ほか", "架空の冒険", &["1.2"]), "架空堂", "架空の冒険"),
            None
        );
        assert_eq!(bundle_version(&[], "", "x"), None);

        let d = work("version-unity", &[("Game.exe", ""), ("Game_Data\\app.info", "架空堂\n架空の冒険")]);
        put(&d, "Game_Data\\globalgamemanagers", &settings("架空堂", "架空の冒険", &["1.11"]));
        assert_eq!(read(&d), got("1.11", "engine"));
        // 説明書があれば、そちら（設定は直していないことが多い）
        put(&d, "readme.txt", "ver1.10".as_bytes());
        assert_eq!(read(&d), got("1.10", "readme"));
    }

    #[test]
    fn untouched_settings_are_not_versions() {
        let rpy = |v: &str| format!("define config.name = _(\"架空\")\ndefine config.version = \"{v}\"\n");
        let d = work("version-renpy", &[("Game.exe", ""), ("game\\options.rpy", &rpy("1.0"))]);
        assert_eq!(read(&d), None);
        put(&d, "game\\options.rpy", rpy("1.2").as_bytes());
        assert_eq!(read(&d), got("1.2", "engine"));
    }
}
