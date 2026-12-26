// フォルダ・アーカイブの名前を変える・戻す（owned-rename.ps1 の ConvertTo-SafeFileName・Invoke-FolderRename・Rename-ItemCaseSafe・
// Undo-FolderRename・Update-LinkPaths・Save-LinkPathMoves）と、名前を変える対象を選ぶ・新しい名前を作る（Get-RenameTargets・
// Get-UnknownTargets・New-RenameName・Update-TargetStates など）。
// 変える前に記録（rename-logs\rename-日時.json）に全件を書き、1 件変えるたびに done を書き足すので、途中で止まっても戻せる

use crate::fsx;
use crate::owned::{self, Links, leaf};
use crate::pathsep::SEP;
use crate::settings::read_json;
use crate::title::ci_eq;
use crate::values::{fold_ordinal, get_ci, items, ps_string, set_ci, truthy};
use chrono::Local;
use platform::sys;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static SPACES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Windows のファイル名に使えない文字を全角にし、改行・タブ・続く空白を空白 1 つにまとめ、末尾の点と空白を取る
pub fn safe_file_name(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| match c {
            '\\' => '＼',
            '/' => '／',
            ':' => '：',
            '*' => '＊',
            '?' => '？',
            '"' => '＂',
            '<' => '＜',
            '>' => '＞',
            '|' => '｜',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let t = SPACES_RE.replace_all(&t, " ");
    t.trim().trim_end_matches(|c: char| c.is_whitespace() || c == '.').to_string()
}

/// 親のフォルダ（Split-Path -Parent）
pub fn parent(p: &str) -> String {
    Path::new(p).parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Join-Path
pub fn join(dir: &str, name: &str) -> String {
    PathBuf::from(dir).join(name).to_string_lossy().into_owned()
}

/// s が prefix で始まれば（大文字小文字を区別しない。StartsWith(…, OrdinalIgnoreCase)）、残りを返す
/// path が base と同じか、その中か（大文字小文字は区別しない）
pub fn same_or_under(path: &str, base: &str) -> bool {
    let (p, b) = (path.trim_end_matches(SEP), base.trim_end_matches(SEP));
    ci_eq(p, b) || strip_prefix_ci(p, &format!("{b}{SEP}")).is_some()
}

pub fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let n = prefix.chars().count();
    let end = s.char_indices().nth(n).map_or(s.len(), |(i, _)| i);
    (s.chars().count() >= n && fold_ordinal(&s[..end]) == fold_ordinal(prefix)).then(|| &s[end..])
}

/// 名前を変える対象の 1 件
#[derive(Debug, Clone)]
pub struct RenameTarget {
    pub path: String,
    pub old_name: String,
    pub new_name: String,
    pub new_path: String,
}

#[derive(Debug, Default)]
pub struct RenameResult {
    /// 記録ファイル（変えるものがなければ空）
    pub log: String,
    /// 変えた数
    pub done: usize,
    /// 変えられなかったもの（元の名前, 理由）
    pub failed: Vec<(String, String)>,
    /// 変えたもの（古いパス, 新しいパス）
    pub moves: Vec<(String, String)>,
    /// 名前は変えたが、記録や links.json を書けなかったときの知らせ
    pub notes: Vec<String>,
}

/// links.json に覚えているパスのうち、old そのものと、その下にあるパスを new に書き換える（大文字小文字は区別しない）
pub fn update_link_paths(links: &mut Links, old: &str, new: &str) {
    let old = old.trim_end_matches(SEP);
    let under = format!("{old}{SEP}");
    let fix = |p: &mut String| {
        if ci_eq(p, old) {
            *p = new.to_string();
        } else if let Some(rest) = strip_prefix_ci(p, &under) {
            *p = format!("{new}{SEP}{rest}");
        }
    };
    for (_, v) in links.same.iter_mut() {
        fix(v);
    }
    for (_, list) in links.diff.iter_mut() {
        list.iter_mut().for_each(fix);
    }
}

/// 名前を変えた分だけ、links.json を読み直して直す（前に読んだ中身を丸ごと書き戻すと、その間に画面で覚えた対応が消えるため）
pub fn save_link_path_moves(links_path: Option<&Path>, moves: &[(String, String)]) -> std::io::Result<()> {
    let Some(lp) = links_path else { return Ok(()) };
    if moves.is_empty() {
        return Ok(());
    }
    owned::update_links(lp, |l| {
        for (o, n) in moves {
            update_link_paths(l, o, n);
        }
    })
    .map(|_| ())
}

fn write_log(path: &Path, entries: &[Value]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(&json!({ "entries": entries })).map_err(std::io::Error::other)?;
    fsx::write_text_safely(path, &text)
}

/// 名前を変える。大文字・小文字だけ違う名前（V1.0A → v1.0a）は、そのままだと変えられないので、仮の名前を通す
pub fn rename_case_safe(path: &str, new_name: &str) -> Result<(), String> {
    let old = leaf(path).to_string();
    let dir = parent(path);
    let mv = |from: &str, to: &str| sys::move_no_replace(Path::new(from), Path::new(to)).map_err(|e| fsx::error_text(&e));
    if ci_eq(new_name, &old) && new_name != old {
        let tmp = join(
            &dir,
            &format!("{new_name}.renaming-{}", crate::ids::hex(&crate::ids::random_bytes::<4>())),
        );
        mv(path, &tmp)?;
        if let Err(e) = mv(&tmp, &join(&dir, new_name)) {
            let _ = mv(&tmp, &join(&dir, &old));
            return Err(e);
        }
        Ok(())
    } else {
        mv(path, &join(&dir, new_name))
    }
}

/// 名前を変える。変える前に記録ファイル（log_dir\rename-日時.json）に全件を書き、1 件ごとに done を書き足す。
/// links.json があれば、先に同じ名前の .links.json に写してから書き換える。
/// 使用中などで変えられなかったものは飛ばして続ける。
/// Err になるのは、まだ何も変えていないときだけ。変えたあとで記録や links.json を書けなければ notes で知らせる
pub fn invoke_folder_rename(targets: &[RenameTarget], log_dir: &Path, links_path: Option<&Path>) -> std::io::Result<RenameResult> {
    // 入れ子になった別の作品があっても困らないよう、深い方から変える
    let mut todo: Vec<&RenameTarget> = targets.iter().collect();
    // Sort-Object -Descending（同じ深さのものの並びも 5.1 と同じにする）
    crate::values::ps_sort(&mut todo, &|a, b| b.path.split(SEP).count().cmp(&a.path.split(SEP).count()));
    let mut out = RenameResult::default();
    if todo.is_empty() {
        return Ok(out);
    }
    std::fs::create_dir_all(log_dir)?;
    let log = log_dir.join(format!("rename-{}.json", Local::now().format("%Y%m%d-%H%M%S-%3f")));
    if let Some(lp) = links_path.filter(|p| p.exists()) {
        let _ = std::fs::copy(lp, log.with_extension("links.json"));
    }
    let mut entries: Vec<Value> = todo
        .iter()
        .map(|t| json!({ "old": t.path, "new": t.new_path, "done": false }))
        .collect();
    write_log(&log, &entries)?;
    let mut log_error = None;
    for (i, t) in todo.iter().enumerate() {
        if let Err(e) = rename_case_safe(&t.path, &t.new_name) {
            out.failed.push((t.old_name.clone(), e));
            continue;
        }
        entries[i]["done"] = json!(true);
        out.done += 1;
        out.moves.push((t.path.clone(), t.new_path.clone()));
        // もう変えたので、記録を書けなくても失敗にはしない（次に書けたときに、まとめて書かれる）
        log_error = write_log(&log, &entries).err();
    }
    if let Some(e) = log_error {
        out.notes.push(format!(
            "名前を変えた記録を最後まで書けませんでした（{}）。元の名前に戻せないものがあります。",
            fsx::error_text(&e)
        ));
    }
    if let Err(e) = save_link_path_moves(links_path, &out.moves) {
        out.notes.push(owned::links_not_updated(&e));
    }
    out.log = log.to_string_lossy().into_owned();
    Ok(out)
}

#[derive(Debug, Default)]
pub struct UndoResult {
    pub done: usize,
    /// 戻せなかったもの（今の名前, 理由）
    pub skipped: Vec<(String, String)>,
    /// 戻したもの（今のパス, 戻したパス）
    pub moves: Vec<(String, String)>,
    /// 名前は戻したが、記録や links.json を書けなかったときの知らせ
    pub notes: Vec<String>,
}

/// 記録ファイルの entries（読めなければ Err）
pub fn read_log_entries(log: &Path) -> Result<Vec<Value>, String> {
    let v = read_json(log)?;
    let entries = v.as_object().and_then(|o| get_ci(o, "entries")).cloned().unwrap_or(Value::Null);
    Ok(items(&entries).into_iter().cloned().collect())
}

/// 記録ファイルの done のものを逆の順に元の名前へ戻し、links.json のパスも戻す。戻したものは done を外す（2 回戻しても困らない）。
/// 元の名前のものがもうある・新しい名前のものが見つからない（手で動かした）ものは飛ばす。
/// 入れ子（内側を変えたあとに外側を変えた）で外側を戻せなかったときは、内側を今の場所（外側の新しい名前の下）で見つけて戻す。
/// Err になるのは、記録を読めないとき（まだ何も戻していない）だけ
pub fn undo_folder_rename(log: &Path, links_path: Option<&Path>) -> Result<UndoResult, String> {
    let mut entries = read_log_entries(log)?;
    let field = |e: &Value, name: &str| e.as_object().and_then(|o| get_ci(o, name)).cloned().unwrap_or(Value::Null);
    let mut out = UndoResult::default();
    // 戻せなかったもの（古いパス, 今のパス）。この下のパスは今のほうにある
    let mut still: Vec<(String, String)> = Vec::new();
    let mut log_error = None;
    for i in (0..entries.len()).rev() {
        if !truthy(&field(&entries[i], "done")) {
            continue;
        }
        let old = ps_string(&field(&entries[i], "old"));
        let mut cur = ps_string(&field(&entries[i], "new"));
        for (o, c) in &still {
            if let Some(rest) = strip_prefix_ci(&cur, &format!("{o}{SEP}")) {
                cur = format!("{c}{SEP}{rest}");
            }
        }
        let old_leaf = leaf(&old).to_string();
        let back = join(&parent(&cur), &old_leaf);
        let name = leaf(&cur).to_string();
        if cur.is_empty() || !Path::new(&cur).exists() {
            out.skipped.push((name, "見つかりません（名前を変えたか、動かした）".into()));
            still.push((old, cur));
            continue;
        }
        // 大文字・小文字だけ違う名前なら、元の名前で見つかるのは自分自身なので、あるとみなさない
        if !ci_eq(&back, &cur) && Path::new(&back).exists() {
            out.skipped.push((name, format!("元の名前「{old_leaf}」のものがもうあります")));
            still.push((old, cur));
            continue;
        }
        match rename_case_safe(&cur, &old_leaf) {
            Ok(()) => {
                if let Some(o) = entries[i].as_object_mut() {
                    set_ci(o, "done", json!(false));
                }
                out.done += 1;
                out.moves.push((cur.clone(), back));
                // もう戻したので、記録を書けなくても失敗にはしない（もう一度戻しても、見つからないものは飛ばすだけ）
                log_error = write_log(log, &entries).err();
            }
            Err(e) => {
                out.skipped.push((name, e));
                still.push((old, cur));
            }
        }
    }
    if let Some(e) = log_error {
        out.notes.push(format!(
            "戻した記録を最後まで書けませんでした（{}）。戻したものが、記録では「変えたまま」になっています。",
            fsx::error_text(&e)
        ));
    }
    if let Err(e) = save_link_path_moves(links_path, &out.moves) {
        out.notes.push(owned::links_not_updated(&e));
    }
    Ok(out)
}

// ---------- 新しい名前を作る ----------

/// 新しいフルパスの長さの上限（Windows の 260 文字より少し余裕を持たせる）
const RENAME_MAX_PATH: i64 = 240;

pub(crate) static EMPTY_BRACKETS_RE: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| crate::title::ci_regex(r"\(\s*\)|\[\s*\]|（\s*）|【\s*】"));

fn net_len(s: &str) -> i64 {
    crate::identify::net_len(s) as i64
}

/// .NET の Path.GetExtension（最後の点から。点で終われば空。\・/・: より前は見ない）
fn extension_of(name: &str) -> &str {
    let name = name.rsplit(['\\', '/', ':']).next().unwrap_or(name);
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() => &name[i..],
        _ => "",
    }
}

/// 「番号 正式な作品名 v版」（版は今の名前から読めたときだけ。New-RenameName）。アーカイブは元の拡張子を付ける。
///   ・作品名の中の版の文字は取り除く（残すと、変えたあとに作品名の方の版を読んでしまう）
///   ・親のパスと合わせて 240 文字を超えるときは、作品名を切り詰める
///   ・inner_len（フォルダの中のいちばん長いパスの、フォルダより後ろの長さ）を渡すと、中のファイルも 259 文字に収まるようにする。
///     もともと超えていたものは、今の名前より長くしない
/// 作品名が空になったら空を返す
pub fn new_rename_name(code: &str, title: &str, old_name: &str, is_archive: bool, parent_path: &str, inner_len: usize) -> String {
    let (ext, base) = if is_archive {
        (extension_of(old_name), crate::identify::name_without_ext(old_name))
    } else {
        ("", old_name)
    };
    let ver = crate::updates::folder_version(base);
    let tail = format!("{}{ext}", if ver.is_empty() { String::new() } else { format!(" v{ver}") });
    let t = crate::title::ci_replace(&crate::identify::TERM_VERSION_RE, title, " ");
    let t = crate::title::ci_replace(&EMPTY_BRACKETS_RE, &t, " ");
    let mut t = safe_file_name(&t);
    if t.is_empty() {
        return String::new();
    }
    let p = net_len(parent_path.trim_end_matches(SEP)) + 1;
    let name_max = (RENAME_MAX_PATH - p).min(259 - p - inner_len as i64).max(net_len(old_name));
    let head = if code.is_empty() {
        String::new()
    } else {
        format!("{} ", safe_file_name(code))
    };
    let room = name_max - net_len(&head) - net_len(&tail);
    if net_len(&t) > room {
        // UTF-16 で room まで。2 つで 1 文字のもの（絵文字など）が途中になるなら、その前で切る
        let mut left = room.max(1);
        let cut: String = t
            .chars()
            .take_while(|c| {
                left -= c.len_utf16() as i64;
                left >= 0
            })
            .collect();
        t = safe_file_name(&cut);
    }
    if t.is_empty() {
        return String::new();
    }
    format!("{head}{t}{tail}")
}

/// フォルダの中のいちばん長いパスの、フォルダより後ろの長さ（先頭の \ を含む。Get-InnerPathLength）。中が空なら 0
pub fn inner_path_length(path: &str) -> usize {
    let mut max = 0;
    let mut stack: Vec<(PathBuf, usize)> = vec![(PathBuf::from(path), 0)];
    while let Some((dir, rel_len)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            // フォルダより後ろ：\名前
            let n = rel_len + 1 + crate::identify::net_len(&e.file_name().to_string_lossy());
            max = max.max(n);
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((e.path(), n));
            }
        }
    }
    max
}

// ---------- 名前を変える対象 ----------

/// 自分で調べるときの手がかり（Kind：フォルダ名・ゲームの中の作品名・readme・exe）
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub kind: String,
    pub text: String,
    pub term: String,
}

/// 名前を変える対象の 1 行（New-RenameTarget）。clue（手がかり）: bookmark / inside / search-exact / search / manual / store / 空
#[derive(Debug, Clone, Default)]
pub struct RenameRow {
    pub code: String,
    pub path: String,
    pub old_name: String,
    pub is_archive: bool,
    pub how: String,
    pub state: String,
    pub new_name: String,
    pub new_path: String,
    pub clue: String,
    /// 番号の候補（番号, 作品名）
    pub choices: Vec<(String, String)>,
    /// 最初からチェックを付けるか
    pub auto: bool,
    /// 検索する言葉
    pub term: String,
    /// term がゲームの中の作品名か
    pub from_inner_title: bool,
    /// 中のパスの長さ（数えたら覚える）
    pub inner_len: Option<usize>,
    pub inner_title: String,
    pub exes: Vec<String>,
    pub readmes: Vec<String>,
    pub words: Vec<Word>,
}

impl RenameRow {
    #[allow(clippy::too_many_arguments)]
    pub fn new(code: &str, path: &str, old_name: &str, is_archive: bool, how: &str, state: &str, clue: &str, auto: bool) -> RenameRow {
        RenameRow {
            code: code.into(),
            path: path.into(),
            old_name: old_name.into(),
            is_archive,
            how: how.into(),
            state: state.into(),
            clue: clue.into(),
            auto,
            ..Default::default()
        }
    }
}

/// 番号 → 正式な作品名（鍵は ci_key した番号）
pub type TitleMap = std::collections::HashMap<String, String>;

/// 作品名の表を引く（PowerShell の @{} と同じく、番号の大文字小文字は区別しない）
pub fn title_of<'a>(titles: &'a TitleMap, code: &str) -> Option<&'a String> {
    titles.get(&crate::title::ci_key(code))
}

/// 対象：照らし合わせで「持っている」になった作品の、名前に RJ番号がない手元の候補（Get-RenameTargets）
///   ・1 つの候補に 2 つ以上の作品が当たったら、変えずに state = multi（違う RJ番号を付けないため）
///   ・候補のすぐ外側も同じ名前の候補なら（二重に展開した「作品\作品」）、外側を対象にする
///   ・ゲームフォルダそのものと、その親にあたるものは対象にしない
pub fn rename_targets(
    wishes: &[crate::wishlist::Wish],
    cands: &crate::owned::Candidates,
    threshold: f64,
    links: Option<&Links>,
    game_dirs: &[String],
) -> Vec<RenameRow> {
    use crate::title::ci_key;
    let mut by_path: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, c) in cands.list.iter().enumerate() {
        by_path.entry(ci_key(&c.path)).or_insert(i);
    }
    let roots: Vec<String> = game_dirs
        .iter()
        .filter(|d| !d.is_empty())
        .map(|d| d.trim_end_matches(SEP).to_string())
        .collect();
    // 候補のパス → (候補, 当たった作品)。入れた順
    let mut groups: Vec<(usize, Vec<crate::owned::CheckRow>)> = Vec::new();
    for r in crate::owned::compare_owned(wishes, cands, threshold, links) {
        if r.status != "owned" || r.match_path.is_empty() {
            continue;
        }
        let Some(&ci) = by_path.get(&ci_key(&r.match_path)) else { continue };
        let mut ci = ci;
        if cands.list[ci].code.is_some() {
            continue;
        }
        let par = parent(&cands.list[ci].path);
        if let Some(&pi) = by_path.get(&ci_key(&par))
            && cands.list[pi].code.is_none()
            && ci_eq(&cands.cands[pi].norm, &cands.cands[ci].norm)
        {
            ci = pi;
        }
        let cp = cands.list[ci].path.trim_end_matches(SEP);
        let under = format!("{cp}{SEP}");
        if roots.iter().any(|r| ci_eq(r, cp) || strip_prefix_ci(r, &under).is_some()) {
            continue;
        }
        let key = ci_key(&cands.list[ci].path);
        let g = match groups.iter().position(|(i, _)| ci_key(&cands.list[*i].path) == key) {
            Some(n) => n,
            None => {
                groups.push((ci, Vec::new()));
                groups.len() - 1
            }
        };
        if !groups[g].1.iter().any(|h| ci_eq(&h.code, &r.code)) {
            groups[g].1.push(r);
        }
    }
    let mut out = Vec::new();
    for (ci, hits) in groups {
        let path = &cands.list[ci].path;
        let is_archive = !Path::new(path).is_dir();
        let old_name = leaf(path);
        let state = if hits.len() > 1 { "multi" } else { "pending" };
        for r in hits {
            out.push(RenameRow::new(&r.code, path, old_name, is_archive, r.how, state, "bookmark", true));
        }
    }
    out
}

/// 自分で調べるときの手がかり（New-RenameWords）：フォルダ名・ゲームの中の作品名・readme に書いてある作品名・exe の名前の順。
/// text はそのままの文字（コピー用）、term は版や括弧を除いた検索する言葉。同じ term は 1 つにする
pub fn new_rename_words(row: &RenameRow) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut add = |kind: &str, text: &str, is_archive: bool| {
        if text.is_empty() {
            return;
        }
        let mut term = crate::identify::new_search_term(text, is_archive);
        if term.is_empty() {
            term = text.to_string();
        }
        // @{} の鍵（大文字小文字を区別しない）
        if !seen.insert(crate::title::ci_key(&term)) {
            return;
        }
        out.push(Word {
            kind: kind.into(),
            text: text.into(),
            term,
        });
    };
    add("フォルダ名", &row.old_name, row.is_archive);
    add("ゲームの中の作品名", &row.inner_title, false);
    for r in row.readmes.iter().filter(|r| !r.is_empty()) {
        add("readme", r, false);
    }
    for e in row.exes.iter().filter(|e| !e.is_empty()) {
        add("exe", e, false);
    }
    out
}

static PLAIN_EXE_RE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| crate::title::ci_regex(crate::patterns::PLAIN_EXE));

/// フォルダの中の起動できる exe の名前（拡張子なし・Game などのありふれた名前は除く。Get-ExeWords）
pub fn exe_words(path: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in crate::library::game_exes(path) {
        let n = crate::identify::name_without_ext(&e).to_string();
        if !n.is_empty() && !crate::title::ci_is_match(&PLAIN_EXE_RE, &n) && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// ブックマークに当たらない作品を対象の行にする（Get-UnknownTargets）。
///   中に書いてある RJ番号が 1 つ → code を入れて state = pending、clue = inside、auto
///   それ以外 → state = nocode。中で見つかった番号（RJ番号 2 つ以上・お店のページの URL の番号）は choices に。term はゲームの中の作品名、なければフォルダ名から作る
pub fn unknown_targets(
    cands: &[crate::owned::Candidate],
    exclude_paths: &[String],
    game_dirs: &[String],
    on_progress: &dyn Fn(usize, usize),
) -> Vec<RenameRow> {
    let ws = crate::identify::unknown_works(cands, exclude_paths, game_dirs);
    // 中の RJ番号は、何作品かずつまとめて同時に調べる（間に進み具合を出す）
    let mut inside: Vec<Vec<String>> = Vec::with_capacity(ws.len());
    let step = 4 * crate::identify::INSIDE_PARALLEL;
    for (k, part) in ws.chunks(step).enumerate() {
        on_progress(k * step, ws.len());
        let paths: Vec<String> = part.iter().map(|w| w.path.clone()).collect();
        inside.extend(crate::identify::find_inside_codes_many(&paths));
    }
    if !ws.is_empty() {
        on_progress(ws.len(), ws.len());
    }
    let mut out = Vec::new();
    for (w, codes) in ws.iter().zip(inside) {
        let (exes, readmes) = if w.is_archive {
            (Vec::new(), Vec::new())
        } else {
            (exe_words(&w.path), crate::identify::readme_titles(&w.path, 2))
        };
        // 自動で決めるのは RJ番号が 1 つのときだけ。お店のページの URL はほかの作品の案内のこともあるので、候補にとどめる
        let rj: Vec<&String> = codes.iter().filter(|c| !crate::stores::is_store_code(c)).collect();
        if rj.len() == 1 {
            let mut t = RenameRow::new(rj[0], &w.path, &w.name, w.is_archive, "", "pending", "inside", true);
            t.exes = exes;
            t.readmes = readmes;
            t.words = new_rename_words(&t);
            out.push(t);
            continue;
        }
        let mut t = RenameRow::new("", &w.path, &w.name, w.is_archive, "", "nocode", "", false);
        t.exes = exes;
        t.readmes = readmes;
        t.choices = codes.iter().map(|c| (c.clone(), String::new())).collect();
        // Steam 版の印（steam_appid.txt）があれば、候補の先頭に Steam の番号を置く（チェックは付けない）。
        // 中に RJ番号があるときは足さない（前と同じ）。お店の URL の番号と同じなら、先頭へ移す
        if rj.is_empty() && !w.is_archive {
            let appid = crate::stores::find_steam_app_id(&w.path);
            if !appid.is_empty() {
                let steam = format!("Steam {appid}");
                t.choices.retain(|(c, _)| *c != steam);
                t.choices.insert(0, (steam, String::new()));
            }
        }
        t.inner_title = crate::identify::inner_game_title(&w.path);
        // ゲームの中の作品名にも版が付いていることがあるので、フォルダ名と同じくゴミを取る
        let inner_term = if t.inner_title.is_empty() {
            String::new()
        } else {
            crate::identify::new_search_term(&t.inner_title, false)
        };
        if inner_term.is_empty() {
            t.term = crate::identify::new_search_term(&w.name, w.is_archive);
        } else {
            t.term = inner_term;
            t.from_inner_title = true;
        }
        t.words = new_rename_words(&t);
        out.push(t);
    }
    out
}

/// state = nocode の行に、保存した検索結果から候補を足す（Set-SearchResults）。
/// 自動で決めてよい番号があれば code を入れて state = pending、clue = search-exact、auto。候補だけなら clue = search
pub fn set_search_results(rows: &mut [RenameRow], cache: &crate::identify::SearchCache) {
    for t in rows.iter_mut() {
        if t.state != "nocode" || t.term.is_empty() {
            continue;
        }
        let Some(e) = cache.get(&t.term) else { continue };
        // もうある番号は足さない（大文字小文字を区別しない）。2 つの売り場が同じ作品を返すこともあるので、検索結果の中の重なりも 1 つにする
        for h in &e.hits {
            if !t.choices.iter().any(|(c, _)| ci_eq(c, &h.code)) {
                t.choices.push((h.code.clone(), h.title.clone()));
            }
        }
        // 片方の売り場の検索が失敗していたら「両方合わせて 1 つだけ」を確かめられないので、候補だけにする
        let auto = if e.ok {
            crate::identify::select_auto_code(&e.hits, &t.term, t.from_inner_title)
        } else {
            String::new()
        };
        if !auto.is_empty() {
            t.code = auto;
            t.clue = "search-exact".into();
            t.auto = true;
            t.state = "pending".into();
        } else if !e.hits.is_empty() {
            t.clue = "search".into();
        }
    }
}

/// 自分で入れた番号か作品ページの URL から番号を取り出して行に入れる（Set-TargetCode）。取り出せなければ false
pub fn set_target_code(t: &mut RenameRow, text: &str) -> bool {
    let code = crate::stores::to_store_code(text);
    if code.is_empty() {
        return false;
    }
    t.clue = if crate::stores::is_store_code(&code) { "store" } else { "manual" }.into();
    t.code = code;
    t.state = "pending".into();
    t.new_name.clear();
    t.new_path.clear();
    true
}

/// 作品名（とお店の名前）を自分で入れる（Set-TargetManual）。番号を返す
pub fn set_target_manual(t: &mut RenameRow, store: &str, title: &str) -> String {
    t.code = crate::stores::manual_code(store, title);
    t.clue = "manual".into();
    t.state = "pending".into();
    t.new_name.clear();
    t.new_path.clear();
    t.code.clone()
}

/// 番号が変わったあとに、番号のある行の新しい名前と状態を作り直す（multi と skip はそのまま。Update-TargetStates）。
/// 同じ番号が 2 つ以上のフォルダにあれば、その行はすべて dupcode（違うフォルダに同じ番号を付けない）
pub fn update_target_states(rows: &mut [RenameRow], titles: &TitleMap) {
    for t in rows.iter_mut() {
        if !t.code.is_empty() && t.state != "multi" && t.state != "skip" {
            t.state = "pending".into();
            t.new_name.clear();
            t.new_path.clear();
        }
    }
    set_rename_names(rows, titles);
    // Group-Object Code（大文字小文字を区別しない）
    let live: Vec<usize> = (0..rows.len())
        .filter(|&i| !rows[i].code.is_empty() && !["multi", "skip", "nocode"].contains(&rows[i].state.as_str()))
        .collect();
    let mut dup: Vec<usize> = Vec::new();
    for &i in &live {
        let mut paths: Vec<&str> = Vec::new();
        let same: Vec<usize> = live.iter().copied().filter(|&j| ci_eq(&rows[j].code, &rows[i].code)).collect();
        for &j in &same {
            // Select-Object -Unique（大文字小文字を区別する）
            if !paths.contains(&rows[j].path.as_str()) {
                paths.push(&rows[j].path);
            }
        }
        if paths.len() > 1 {
            dup.extend(same);
        }
    }
    for i in dup {
        rows[i].state = "dupcode".into();
    }
}

/// state = pending の対象に新しい名前を入れる（Set-RenameNames）。
///   作品名が取れなかった → notitle、同じ名前のものがもうある → exists、それ以外 → ok
pub fn set_rename_names(rows: &mut [RenameRow], titles: &TitleMap) {
    for t in rows.iter_mut() {
        if t.state != "pending" {
            continue;
        }
        let Some(title) = title_of(titles, &t.code).filter(|x| !x.is_empty()) else {
            t.state = "notitle".into();
            continue;
        };
        let par = parent(&t.path);
        // 中のパスの長さは、フォルダごとに 1 回だけ数えて覚える（名前を変えてもフォルダより後ろの長さは変わらない）
        let inner = *t
            .inner_len
            .get_or_insert_with(|| if t.is_archive { 0 } else { inner_path_length(&t.path) });
        t.new_name = new_rename_name(&crate::stores::code_prefix(&t.code), title, &t.old_name, t.is_archive, &par, inner);
        if t.new_name.is_empty() {
            t.state = "notitle".into();
            continue;
        }
        t.new_path = join(&par, &t.new_name);
        // 大文字・小文字だけ違う名前なら、新しい名前で見つかるのは自分自身なので「もうある」としない
        t.state = if !ci_eq(&t.new_path, &t.path) && Path::new(&t.new_path).exists() {
            "exists"
        } else {
            "ok"
        }
        .into();
    }
}

/// 中のパスの長さをまだ数えていないフォルダのうち、番号が codes にあるもの（名前を作るときに要る）
pub fn unmeasured_paths(rows: &[RenameRow], has: impl Fn(&str) -> bool) -> Vec<String> {
    rows.iter()
        .filter(|t| t.inner_len.is_none() && !t.is_archive && !t.code.is_empty() && has(&t.code))
        .map(|t| t.path.clone())
        .collect()
}

/// 中のパスの長さを 4 つ同時に数える（フォルダの中を全部たどるので、裏の処理の中で呼ぶ）
pub fn measure_paths(paths: &[String]) -> HashMap<String, usize> {
    let lens = crate::identify::parallel_map(paths, 4, |p| inner_path_length(p));
    paths.iter().cloned().zip(lens).collect()
}

/// 数えた長さを行に入れる（入れておくと、名前を作るときに数え直さない）
pub fn set_inner_lengths(rows: &mut [RenameRow], lens: &HashMap<String, usize>) {
    for t in rows.iter_mut() {
        if let Some(n) = lens.get(&t.path) {
            t.inner_len = Some(*n);
        }
    }
}

/// これまでに名前を変えたフォルダ（rename-*.json の done が真の new。Get-RenamedPaths）。読めない記録は飛ばす
pub fn renamed_paths(log_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let dir = log_dir.to_string_lossy();
    if dir.is_empty() || !log_dir.is_dir() {
        return out;
    }
    for name in sys::find_names(&dir, "rename-*.json", false) {
        if name.to_ascii_lowercase().ends_with(".links.json") {
            continue;
        }
        let Ok(entries) = read_log_entries(&log_dir.join(&name)) else {
            continue;
        };
        for e in entries {
            let f = |n: &str| e.as_object().and_then(|o| get_ci(o, n)).cloned().unwrap_or(Value::Null);
            if truthy(&e) && truthy(&f("done")) && truthy(&f("new")) {
                out.push(ps_string(&f("new")));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{temp_dir, win};

    /// 長い作品名を切るとき、絵文字の途中（UTF-16 の 2 つ組の間）では切らない
    #[test]
    fn long_titles_are_cut_between_characters() {
        for n in 0..4 {
            let title = format!("{}{}", "a".repeat(n), "🌸".repeat(200));
            let name = new_rename_name("RJ01000001", &title, "x", false, &win("C:\\g"), 0);
            assert!(!name.contains('\u{FFFD}') && name.ends_with('🌸'), "{name}");
            assert!((235..=240).contains(&(net_len(&name) + 5)), "{}", net_len(&name));
        }
    }

    #[test]
    fn inside_store_urls() {
        let g = temp_dir("rename-inside-store").join("ゲーム");
        let mk = |name: &str, files: &[(&str, &str)]| {
            let d = g.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("Game.exe"), "x").unwrap();
            for (f, text) in files {
                std::fs::write(d.join(f), text).unwrap();
            }
            crate::owned::Candidate {
                name: name.into(),
                path: d.to_string_lossy().into_owned(),
                code: None,
            }
        };
        let cands = vec![
            mk(
                "架空の作品X",
                &[("readme.txt", "Steam 版 https://store.steampowered.com/app/1234560/")],
            ),
            mk(
                "架空の作品Y",
                &[(
                    "readme.txt",
                    "作品番号 RJ01000030\nhttps://ec.toranoana.jp/tora_rd/digi/item/042000000001/",
                )],
            ),
            mk(
                "架空の作品Z",
                &[
                    ("steam_appid.txt", "7654320"),
                    (
                        "ホームページ.url",
                        "[InternetShortcut]\r\nURL=https://fantia.jp/products/123456\r\n",
                    ),
                ],
            ),
        ];
        let rows = unknown_targets(&cands, &[], &[g.to_string_lossy().into_owned()], &|_, _| {});
        let row = |n: &str| rows.iter().find(|r| r.old_name == n).unwrap();
        // お店のページの URL だけなら、自動では決めず候補にする
        let x = row("架空の作品X");
        assert_eq!((x.state.as_str(), x.code.as_str()), ("nocode", ""));
        assert_eq!(x.choices, vec![("Steam 1234560".to_string(), String::new())]);
        // RJ番号が 1 つあれば、前と同じくそれに決める
        let y = row("架空の作品Y");
        assert_eq!(
            (y.state.as_str(), y.code.as_str(), y.clue.as_str()),
            ("pending", "RJ01000030", "inside")
        );
        // steam_appid.txt の番号は先頭に、URL の番号はその後ろに
        let z: Vec<&str> = row("架空の作品Z").choices.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(z, vec!["Steam 7654320", "Fantia 123456"]);
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("a/b:c*?\"<>|"), "a／b：c＊？＂＜＞｜");
        assert_eq!(safe_file_name("  a\t\n b . . "), "a b");
        assert_eq!(safe_file_name("..."), "");
        assert_eq!(safe_file_name("x\u{7}y"), "x y");
    }

    #[test]
    fn prefix_and_link_paths() {
        assert_eq!(strip_prefix_ci(&win(r"C:\Games\A\b"), &win(r"c:\games\a\")), Some("b"));
        assert_eq!(strip_prefix_ci(&win(r"C:\G"), &win(r"C:\Games\")), None);
        let mut l = Links {
            same: vec![("RJ1".into(), win(r"C:\g\Old")), ("RJ2".into(), win(r"C:\g\old\in"))],
            diff: vec![("RJ3".into(), vec![win(r"C:\g\OLD\x"), win(r"C:\g\other")])],
        };
        update_link_paths(&mut l, &win(r"C:\g\old\"), &win(r"C:\g\new"));
        assert_eq!(l.same[0].1, win(r"C:\g\new"));
        assert_eq!(l.same[1].1, win(r"C:\g\new\in"));
        assert_eq!(l.diff[0].1, vec![win(r"C:\g\new\x"), win(r"C:\g\other")]);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "大文字小文字を区別しないファイルシステムに頼る")]
    fn rename_and_undo() {
        let d = temp_dir("rename");
        let games = d.join("games");
        let a = games.join("作品 V1.0A");
        std::fs::create_dir_all(a.join("中")).unwrap();
        std::fs::write(games.join("別.zip"), "x").unwrap();
        let links = d.join("links.json");
        let a_s = a.to_string_lossy().into_owned();
        owned::update_links(&links, |l| owned::set_link(l, "RJ01000001", &win(&format!("{a_s}\\中")), true)).unwrap();
        let logs = d.join("rename-logs");
        let t = |p: &Path, new: &str| RenameTarget {
            path: p.to_string_lossy().into_owned(),
            old_name: leaf(&p.to_string_lossy()).to_string(),
            new_name: new.into(),
            new_path: p.with_file_name(new).to_string_lossy().into_owned(),
        };
        // 大文字・小文字だけ違う名前と、もうある名前
        let r = invoke_folder_rename(&[t(&a, "作品 v1.0a"), t(&games.join("別.zip"), "作品 v1.0a")], &logs, Some(&links)).unwrap();
        assert_eq!(r.done, 1);
        assert_eq!(r.failed.len(), 1);
        let names: Vec<String> = std::fs::read_dir(&games)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"作品 v1.0a".to_string()), "{names:?}");
        assert!(Path::new(&r.log).with_extension("links.json").exists());
        let moved = owned::read_links(&links).unwrap();
        assert_eq!(
            moved.same_get("RJ01000001"),
            Some(win(&format!("{}\\中", games.join("作品 v1.0a").display())).as_str())
        );

        let u = undo_folder_rename(Path::new(&r.log), Some(&links)).unwrap();
        assert_eq!((u.done, u.skipped.len()), (1, 0));
        assert!(std::fs::read_dir(&games).unwrap().any(|e| e.unwrap().file_name() == "作品 V1.0A"));
        assert_eq!(
            owned::read_links(&links).unwrap().same_get("RJ01000001"),
            Some(win(&format!("{a_s}\\中")).as_str())
        );
        // 2 回目は何もしない
        let u = undo_folder_rename(Path::new(&r.log), Some(&links)).unwrap();
        assert_eq!((u.done, u.skipped.len()), (0, 0));
        let _ = std::fs::remove_dir_all(&d);
    }
}
