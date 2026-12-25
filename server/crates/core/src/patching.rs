// 翻訳パッチなどを、作品のフォルダに上書きで当てる・元に戻す。
//   ・当てる前に下見（plan_patch）：パッチの中のどのフォルダを、作品のどこに重ねるかを、もうあるファイルとの重なりで決める
//   ・上書きするファイルは、先に全部 patch-backups\<日時>\files\ へ写し、記録（patch.json）を書いてから置く。
//     途中で失敗したら、置いた分を元に戻す
//   ・元に戻す（undo_patch）：置いたファイルが、置いたときのままのものだけを戻す（あとで変わったものは触らずに知らせる）
//   ・今あるセーブは上書きしない

use crate::dedupe::{force_remove, game_root, is_save_dir_name, is_save_file_name};
use crate::fsx;
use crate::jobs::JobError;
use crate::owned::leaf;
use crate::pathsep::SEP;
use crate::rename::{join, parent};
use crate::settings::read_json;
use crate::title::{ci_eq, ci_key};
use crate::values::{get_ci, ps_string, truthy};
use chrono::{DateTime, Local, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::SystemTime;

/// パッチとして扱わないファイル・フォルダ（Mac やエクスプローラーが付けるもの）
const JUNK: [&str; 4] = ["__MACOSX", "desktop.ini", "Thumbs.db", ".DS_Store"];
/// パッチの中で、重ねるフォルダを探す深さと数
const MAX_DEPTH: usize = 4;
const MAX_ROOTS: usize = 300;

/// 記録のファイルの名前
const MANIFEST: &str = "patch.json";

/// 置くファイル 1 つ
#[derive(Debug, Clone, PartialEq)]
pub struct PatchFile {
    /// パッチのフォルダからの相対パス
    pub from: String,
    /// 作品のフォルダからの相対パス
    pub to: String,
    /// 作品にもうある（上書きする）
    pub had: bool,
}

/// 当てるときの計画（まだ何も変えていない）
#[derive(Debug, Clone, Default)]
pub struct PatchPlan {
    pub source: String,
    pub target: String,
    pub files: Vec<PatchFile>,
    /// 重ねる場所（作品のフォルダからの相対パス。作品のフォルダそのものなら空）
    pub place: String,
    /// 使わないファイル（重ねるフォルダの外にある説明書など）の数
    pub left_out: usize,
    /// 上書きしない今のセーブの数
    pub kept_saves: usize,
}

impl PatchPlan {
    pub fn overwrites(&self) -> usize {
        self.files.iter().filter(|f| f.had).count()
    }
}

/// dir の中のファイル（相対パス）を全部。つなぎの先は見ない
fn list_files(dir: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(rel) = stack.pop() {
        let at = if rel.is_empty() { dir.to_string() } else { join(dir, &rel) };
        let rd = fs::read_dir(&at).map_err(|e| format!("パッチの中を読めません（{}）: {at}", fsx::error_text(&e)))?;
        for e in rd {
            let e = e.map_err(|e| format!("パッチの中を読めません（{}）: {at}", fsx::error_text(&e)))?;
            let name = e.file_name().to_string_lossy().into_owned();
            if JUNK.iter().any(|j| ci_eq(j, &name)) {
                continue;
            }
            let Ok(t) = e.file_type() else { continue };
            let child = if rel.is_empty() { name } else { format!("{rel}{SEP}{name}") };
            if t.is_dir() {
                stack.push(child);
            } else if t.is_file() {
                out.push(child);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn is_save_rel(rel: &str) -> bool {
    let mut parts: Vec<&str> = rel.split(SEP).collect();
    let name = parts.pop().unwrap_or_default();
    is_save_file_name(name) || parts.iter().any(|p| is_save_dir_name(p))
}

/// source（展開したパッチのフォルダ）を target（作品のフォルダ）に当てる計画を立てる。
/// パッチの中のフォルダ（浅いほうから）と、作品の中の重ねられる場所の組のうち、もうあるファイルといちばん多く重なるものを選ぶ
pub fn plan_patch(source: &str, target: &str) -> Result<PatchPlan, String> {
    let target = target.trim_end_matches(SEP).to_string();
    let files = list_files(source)?;
    if files.is_empty() {
        return Err("パッチの中にファイルがありません。".into());
    }
    // 重ねるもとにするフォルダの候補（浅い順）
    let mut roots: Vec<String> = vec![String::new()];
    let mut seen: HashSet<String> = HashSet::new();
    for depth in 1..=MAX_DEPTH {
        for f in &files {
            let parts: Vec<&str> = f.split(SEP).collect();
            if parts.len() > depth {
                let r = parts[..depth].join(&SEP.to_string());
                if seen.insert(ci_key(&r)) && roots.len() < MAX_ROOTS {
                    roots.push(r);
                }
            }
        }
    }
    // 重ねる先の候補：ゲームの本体の場所・作品のフォルダ・エンジンの中のフォルダ（www や game だけのパッチがある）
    let base = game_root(&target);
    let rel_of = |p: &str| p.get(target.len()..).unwrap_or_default().trim_start_matches(SEP).to_string();
    let mut places: Vec<String> = vec![rel_of(&base), String::new()];
    for sub in ["www", "game", "data"] {
        let p = join(&base, sub);
        if Path::new(&p).is_dir() {
            places.push(rel_of(&p));
        }
    }
    places.dedup();
    let under = |f: &str, root: &str| -> Option<String> {
        if root.is_empty() {
            Some(f.to_string())
        } else {
            crate::rename::strip_prefix_ci(f, &format!("{root}{SEP}")).map(String::from)
        }
    };
    let put = |place: &str, rest: &str| {
        if place.is_empty() {
            rest.to_string()
        } else {
            format!("{place}{SEP}{rest}")
        }
    };
    let mut exists: HashMap<String, bool> = HashMap::new();
    let mut best: Option<((usize, usize), &String, &String)> = None;
    for root in &roots {
        for place in &places {
            let (mut hits, mut dirs) = (0, 0);
            for rest in files.iter().filter_map(|f| under(f, root)) {
                let to = put(place, &rest);
                if *exists.entry(to.clone()).or_insert_with(|| Path::new(&join(&target, &to)).is_file()) {
                    hits += 1;
                } else if rest.contains(SEP) {
                    let d = parent(&to);
                    if *exists
                        .entry(format!("{d}{SEP}"))
                        .or_insert_with(|| Path::new(&join(&target, &d)).is_dir())
                    {
                        dirs += 1;
                    }
                }
            }
            // 同じなら、先のもの（浅いフォルダ・ゲームの本体の場所）
            if best.as_ref().is_none_or(|(s, _, _)| (hits, dirs) > *s) {
                best = Some(((hits, dirs), root, place));
            }
        }
    }
    let ((_, _), root, place) = best.expect("候補は 1 つはある");
    let mut plan = PatchPlan {
        source: source.trim_end_matches(SEP).to_string(),
        place: place.clone(),
        ..Default::default()
    };
    for f in &files {
        let Some(rest) = under(f, root) else {
            plan.left_out += 1;
            continue;
        };
        let to = put(place, &rest);
        let at = join(&target, &to);
        let had = Path::new(&at).is_file();
        if had && is_save_rel(&to) {
            plan.kept_saves += 1;
            continue;
        }
        if Path::new(&at).is_dir() {
            return Err(format!("作品の中に、パッチのファイルと同じ名前のフォルダがあります: {to}"));
        }
        plan.files.push(PatchFile { from: f.clone(), to, had });
    }
    if plan.files.is_empty() {
        return Err("パッチの中に、当てられるファイルがありません（セーブだけのようです）。".into());
    }
    plan.target = target;
    Ok(plan)
}

/// 記録の中の、置いたファイル 1 つ
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Placed {
    rel: String,
    /// 上書きした（files\ に元のファイルがある）
    had: bool,
    /// 置いたあとの大きさと更新日時（元に戻すとき、あとで変わっていないかを見る）。まだ置いていなければ None
    after: Option<(u64, i64)>,
}

/// 記録（patch.json）
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Manifest {
    /// パッチの名前（アーカイブかフォルダの名前）
    name: String,
    /// 当てたときの、作品のフォルダ
    target: String,
    /// 全部置き終えた（偽なら、途中で止まった）
    done: bool,
    files: Vec<Placed>,
    /// 当てるときに作ったフォルダ（浅い順）
    dirs: Vec<String>,
}

fn write_manifest(dir: &Path, m: &Manifest) -> Result<(), String> {
    let text = serde_json::to_string(m).map_err(|e| e.to_string())?;
    fsx::write_text_safely(&dir.join(MANIFEST), &text).map_err(|e| fsx::error_text(&e))
}

fn read_manifest(dir: &Path) -> Option<Manifest> {
    serde_json::from_value(read_json(&dir.join(MANIFEST)).ok()?).ok()
}

/// 大きさと更新日時（ミリ秒）
fn stamp_of(path: &str) -> Option<(u64, i64)> {
    let m = fs::metadata(path).ok()?;
    let at = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    Some((m.len(), DateTime::<Local>::from(at).timestamp_millis()))
}

/// src を dst に写す（dst があれば置き換える）。大きさも確かめる。
/// 更新日時も合わせる：戻したファイルが、先に当てたパッチから見て「あとで変わったもの」にならないように
/// （Windows では写すときに付いてくるが、ほかの OS では今になる）
fn put_file(src: &str, dst: &str) -> Result<(), String> {
    if let Ok(m) = fs::metadata(dst)
        && m.permissions().readonly()
    {
        // 読み取り専用のままだと上書きできない
        force_remove(dst)?;
    }
    fs::copy(src, dst).map_err(|e| fsx::error_text(&e))?;
    if fs::metadata(src).map(|m| m.len()).ok() != fs::metadata(dst).map(|m| m.len()).ok() {
        return Err("写したファイルの大きさが合いません".into());
    }
    if let Ok(t) = fs::metadata(src).and_then(|m| m.modified())
        && fs::metadata(dst).and_then(|m| m.modified()).ok() != Some(t)
    {
        let _ = fs::File::options().write(true).open(dst).and_then(|f| f.set_modified(t));
    }
    Ok(())
}

/// 当てた結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchApplied {
    pub id: String,
    pub overwritten: usize,
    pub added: usize,
}

/// 計画どおりに当てる。step は 1 つ置くごとに呼び、偽なら止めて元に戻す。失敗したときも元に戻す
pub fn apply_patch(plan: &PatchPlan, name: &str, patch_dir: &Path, step: &mut dyn FnMut(usize) -> bool) -> Result<PatchApplied, JobError> {
    let user = |m: String| JobError::User(m);
    let id = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let dir = patch_dir.join(&id);
    let kept = dir.join("files").to_string_lossy().into_owned();
    let drop_backup = || {
        let _ = force_remove(&dir.to_string_lossy());
    };
    let mut m = Manifest {
        name: name.to_string(),
        target: plan.target.clone(),
        done: false,
        files: plan
            .files
            .iter()
            .map(|f| Placed {
                rel: f.to.clone(),
                had: f.had,
                after: None,
            })
            .collect(),
        dirs: Vec::new(),
    };
    // 1. 上書きするファイルを写し、記録を書く。ここまでは、作品に触らない
    let ready = (|| -> Result<(), String> {
        fs::create_dir_all(&dir).map_err(|e| fsx::error_text(&e))?;
        for f in plan.files.iter().filter(|f| f.had) {
            let to = join(&kept, &f.to);
            fs::create_dir_all(parent(&to)).map_err(|e| fsx::error_text(&e))?;
            put_file(&join(&plan.target, &f.to), &to).map_err(|e| format!("{}：{e}", f.to))?;
        }
        write_manifest(&dir, &m)
    })();
    if let Err(e) = ready {
        drop_backup();
        return Err(user(format!("元のファイルを退避できなかったので、当てませんでした（{e}）。")));
    }
    // 2. 置く
    let mut cancelled = false;
    let placed = (|| -> Result<(), String> {
        for (i, f) in plan.files.iter().enumerate() {
            if !step(i) {
                cancelled = true;
                return Err("やめました".into());
            }
            let dst = join(&plan.target, &f.to);
            // なかったフォルダを覚える（元に戻すとき、空なら消す）
            let mut missing = Vec::new();
            let mut d = parent(&f.to);
            while !d.is_empty() && !Path::new(&join(&plan.target, &d)).exists() {
                missing.push(d.clone());
                d = parent(&d);
            }
            m.dirs.extend(missing.into_iter().rev());
            fs::create_dir_all(parent(&dst)).map_err(|e| format!("{}：{}", f.to, fsx::error_text(&e)))?;
            // 置いている途中で失敗しても、戻す対象に入るように、先に印を付ける
            m.files[i].after = Some((0, 0));
            put_file(&join(&plan.source, &f.from), &dst).map_err(|e| format!("{}：{e}", f.to))?;
            m.files[i].after = stamp_of(&dst);
        }
        m.done = true;
        write_manifest(&dir, &m)
    })();
    if let Err(e) = placed {
        m.done = false;
        let left = put_back(&m, &plan.target, &kept, true);
        if left.is_empty() {
            drop_backup();
            return Err(if cancelled {
                JobError::Cancelled
            } else {
                user(format!(
                    "パッチを当てられなかったので、元に戻しました（{e}）。ゲームが動いていれば、閉じてからもう一度押してください。"
                ))
            });
        }
        let _ = write_manifest(&dir, &m);
        return Err(user(format!(
            "パッチを当てられませんでした（{e}）。{} 個のファイルは元に戻せませんでした（{}：{}）。元のファイルはここにあります: {kept}",
            left.len(),
            left[0].0,
            left[0].1
        )));
    }
    let overwritten = plan.overwrites();
    Ok(PatchApplied {
        id,
        overwritten,
        added: plan.files.len() - overwritten,
    })
}

/// 置いたファイルを元に戻す。always なら、置いたあとで変わっていても戻す（当てる途中で失敗したとき）。
/// 戻り値: 戻さなかったもの（相対パス, 理由）
fn put_back(m: &Manifest, target: &str, kept: &str, always: bool) -> Vec<(String, String)> {
    let mut left = Vec::new();
    for f in m.files.iter().rev() {
        let Some(after) = f.after else { continue };
        let at = join(target, &f.rel);
        let now = stamp_of(&at);
        if !always && now != Some(after) {
            // 足したものがもうないなら、することはない
            if f.had || now.is_some() {
                left.push((f.rel.clone(), "当てたあとで変わっているので、そのままにしました".into()));
            }
            continue;
        }
        let r = if f.had {
            put_file(&join(kept, &f.rel), &at)
        } else if now.is_some() {
            force_remove(&at)
        } else {
            Ok(())
        };
        if let Err(e) = r {
            left.push((f.rel.clone(), e));
        }
    }
    // 当てるときに作ったフォルダは、空なら消す
    for d in m.dirs.iter().rev() {
        let _ = fs::remove_dir(join(target, d));
    }
    left
}

/// 当てたパッチ 1 つ
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedPatch {
    pub id: String,
    pub at: Option<NaiveDateTime>,
    pub name: String,
    /// 作品の今の場所
    pub target: String,
    pub overwritten: usize,
    pub added: usize,
    /// 途中で止まったもの（電源が切れたなど）
    pub unfinished: bool,
}

/// 名前を変えた記録（rename-logs の done のもの）：前の場所 → 今の場所
fn renames(log_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(rd) = fs::read_dir(log_dir) else { return out };
    let mut names: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = leaf(&p.to_string_lossy()).to_lowercase();
            n.starts_with("rename-") && n.ends_with(".json") && !n.ends_with(".links.json")
        })
        .collect();
    names.sort();
    for p in names {
        let Ok(v) = read_json(&p) else { continue };
        let entries = v.as_object().and_then(|o| get_ci(o, "entries")).and_then(Value::as_array);
        for e in entries.into_iter().flatten().filter_map(Value::as_object) {
            let text = |k: &str| get_ci(e, k).map(ps_string).unwrap_or_default();
            if get_ci(e, "done").is_some_and(truthy) && !text("old").is_empty() {
                out.insert(ci_key(&text("old")), text("new"));
            }
        }
    }
    out
}

/// 当てたパッチの一覧（新しい順）。作品が見つからないものは出さない。
/// 名前を変えたことだけをたどる（新しい版に入れ替えた作品には、もう当たっていないため）
pub fn applied_patches(patch_dir: &Path, log_dir: &Path) -> Vec<AppliedPatch> {
    let Ok(rd) = fs::read_dir(patch_dir) else { return Vec::new() };
    let moved = renames(log_dir);
    let now_at = |path: &str| -> Option<String> {
        let mut cur = path.to_string();
        for _ in 0..50 {
            if Path::new(&cur).is_dir() {
                return Some(cur);
            }
            cur = moved.get(&ci_key(&cur))?.clone();
        }
        None
    };
    let mut out: Vec<AppliedPatch> = rd
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let at = NaiveDateTime::parse_from_str(id.get(..15)?, "%Y%m%d-%H%M%S").ok()?;
            let m = read_manifest(&e.path())?;
            let overwritten = m.files.iter().filter(|f| f.had).count();
            Some(AppliedPatch {
                id,
                at: Some(at),
                target: now_at(&m.target)?,
                overwritten,
                added: m.files.len() - overwritten,
                unfinished: !m.done,
                name: m.name,
            })
        })
        .collect();
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// 元に戻した結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchUndone {
    pub target: String,
    pub files: usize,
    /// 戻さなかったもの（相対パス, 理由）。あるときは、元のファイルの退避を残す
    pub left: Vec<(String, String)>,
    /// 退避を残した場所（全部戻せたときは空）
    pub backup_dir: String,
}

/// 当てたパッチ（id）を元に戻す。同じ作品に、あとから当てたパッチがあれば、そちらを先に戻してもらう
pub fn undo_patch(patch_dir: &Path, log_dir: &Path, id: &str) -> Result<PatchUndone, String> {
    let list = applied_patches(patch_dir, log_dir);
    let p = list
        .iter()
        .find(|p| p.id == id)
        .ok_or("当てたパッチの記録が見つかりません。作品のフォルダが見つからないときも、戻せません。")?;
    if let Some(later) = list.iter().find(|x| x.id > p.id && ci_eq(&x.target, &p.target)) {
        return Err(format!("あとから当てたパッチ「{}」を、先に元に戻してください。", later.name));
    }
    let dir = patch_dir.join(&p.id);
    let mut m = read_manifest(&dir).ok_or("当てたパッチの記録を読めません。")?;
    if !m.done {
        // 途中で止まったときの記録には、どこまで置いたかがない。上書きしたかもしれないものは全部元のファイルに戻し、
        // なかったはずのファイルがあれば、当てる途中で足したものなので消す
        for f in m.files.iter_mut().filter(|f| f.after.is_none()) {
            let now = stamp_of(&join(&p.target, &f.rel));
            f.after = if f.had { now.or(Some((0, 0))) } else { now };
        }
    }
    let kept = dir.join("files").to_string_lossy().into_owned();
    let total = m.files.iter().filter(|f| f.after.is_some()).count();
    let left = put_back(&m, &p.target, &kept, !m.done);
    let files = total - left.len();
    if left.is_empty() {
        let _ = force_remove(&dir.to_string_lossy());
        return Ok(PatchUndone {
            target: p.target.clone(),
            files,
            ..Default::default()
        });
    }
    // 戻したものは記録から外し、一覧から消す（もう一度押しても、戻していないものを上書きしないように）
    let _ = fs::rename(dir.join(MANIFEST), dir.join("undone.json"));
    Ok(PatchUndone {
        target: p.target.clone(),
        files,
        left,
        backup_dir: kept,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{temp_dir, win};
    use std::path::PathBuf;

    fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(win(rel));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn get(dir: &Path, rel: &str) -> Option<String> {
        fs::read_to_string(dir.join(win(rel))).ok()
    }
    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    /// 二重に展開した作品と、説明書の横のフォルダにパッチがあるもの
    fn case(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let d = temp_dir(name);
        let (game, patch) = (d.join("架空の旅"), d.join("patch"));
        put(&game, "作品\\Game.exe", "exe");
        put(&game, "作品\\www\\data\\Map1.json", "jp1");
        put(&game, "作品\\www\\data\\Map2.json", "jp2");
        put(&game, "作品\\www\\save\\file1.rpgsave", "my-save");
        put(&patch, "読んでね.txt", "r");
        put(&patch, "翻訳\\Game\\www\\data\\Map1.json", "en1!");
        put(&patch, "翻訳\\Game\\www\\fonts\\en.ttf", "font");
        put(&patch, "翻訳\\Game\\www\\save\\file1.rpgsave", "their-save");
        (d, game, patch)
    }

    #[test]
    fn finds_where_to_put_and_can_go_back() {
        let (d, game, patch) = case("patch-basic");
        let plan = plan_patch(&s(&patch), &s(&game)).unwrap();
        assert_eq!(plan.place, "作品");
        assert_eq!((plan.overwrites(), plan.files.len(), plan.left_out, plan.kept_saves), (1, 2, 1, 1));
        let (backups, logs) = (d.join("patch-backups"), d.join("rename-logs"));
        let r = apply_patch(&plan, "英語パッチ.zip", &backups, &mut |_| true).unwrap();
        assert_eq!((r.overwritten, r.added), (1, 1));
        assert_eq!(get(&game, "作品\\www\\data\\Map1.json").as_deref(), Some("en1!"));
        assert_eq!(get(&game, "作品\\www\\fonts\\en.ttf").as_deref(), Some("font"));
        // 今のセーブは上書きしない
        assert_eq!(get(&game, "作品\\www\\save\\file1.rpgsave").as_deref(), Some("my-save"));

        // 名前を変えたあとでも、その作品のパッチとして出る
        let moved = d.join("架空の旅 v1.0");
        fs::rename(&game, &moved).unwrap();
        put(
            &logs,
            "rename-1.json",
            &serde_json::json!({ "entries": [{ "old": s(&game), "new": s(&moved), "done": true }] }).to_string(),
        );
        let list = applied_patches(&backups, &logs);
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].name.as_str(), list[0].target.as_str()),
            ("英語パッチ.zip", s(&moved).as_str())
        );

        // 元に戻すと、足したファイルとフォルダも消え、退避も片付く
        let u = undo_patch(&backups, &logs, &r.id).unwrap();
        assert_eq!((u.files, u.left.len()), (2, 0));
        assert_eq!(get(&moved, "作品\\www\\data\\Map1.json").as_deref(), Some("jp1"));
        assert!(!moved.join(win("作品\\www\\fonts")).exists());
        assert!(applied_patches(&backups, &logs).is_empty() && !backups.join(&r.id).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_patch_for_an_inner_folder_is_put_there() {
        let (d, game, _) = case("patch-inner");
        // www の中身だけのパッチ
        let patch = d.join("inner");
        put(&patch, "data\\Map2.json", "en2");
        let plan = plan_patch(&s(&patch), &s(&game)).unwrap();
        assert_eq!((plan.place.clone(), plan.overwrites()), (win("作品\\www"), 1));
        // 重なるものがないパッチは、ゲームの本体の場所に置く（上書きは 0）
        let new = d.join("new");
        put(&new, "patch.rpa", "x");
        let plan = plan_patch(&s(&new), &s(&game)).unwrap();
        assert_eq!((plan.place.as_str(), plan.overwrites()), ("作品", 0));
        // 空のものは断る
        fs::create_dir_all(d.join("empty")).unwrap();
        assert!(plan_patch(&s(&d.join("empty")), &s(&game)).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn stopping_leaves_the_work_as_it_was() {
        let (d, game, patch) = case("patch-stop");
        let backups = d.join("patch-backups");
        let plan = plan_patch(&s(&patch), &s(&game)).unwrap();
        let r = apply_patch(&plan, "p", &backups, &mut |i| i < 1);
        assert!(matches!(r, Err(JobError::Cancelled)));
        // 途中で置けないものがあっても同じ
        let mut broken = plan.clone();
        broken.files.last_mut().unwrap().from = "ない".into();
        let Err(JobError::User(m)) = apply_patch(&broken, "p", &backups, &mut |_| true) else {
            panic!()
        };
        assert!(m.contains("元に戻しました"), "{m}");
        assert_eq!(get(&game, "作品\\www\\data\\Map1.json").as_deref(), Some("jp1"));
        assert!(!game.join(win("作品\\www\\fonts")).exists());
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&d);
    }

    /// 当てている途中で電源が切れたとき：一覧に残り、元に戻せる
    #[test]
    fn an_unfinished_patch_can_be_undone() {
        let (d, game, patch) = case("patch-unfinished");
        let backups = d.join("patch-backups");
        let plan = plan_patch(&s(&patch), &s(&game)).unwrap();
        let r = apply_patch(&plan, "p", &backups, &mut |_| true).unwrap();
        // 置く前に書いた記録（どこまで置いたかがない）に戻す
        let dir = backups.join(&r.id);
        let mut m = read_manifest(&dir).unwrap();
        m.done = false;
        m.files.iter_mut().for_each(|f| f.after = None);
        write_manifest(&dir, &m).unwrap();
        assert!(applied_patches(&backups, &d)[0].unfinished);
        assert!(undo_patch(&backups, &d, &r.id).unwrap().left.is_empty());
        assert_eq!(get(&game, "作品\\www\\data\\Map1.json").as_deref(), Some("jp1"));
        assert!(!game.join(win("作品\\www\\fonts\\en.ttf")).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn undo_keeps_what_changed_later_and_goes_newest_first() {
        let (d, game, patch) = case("patch-later");
        let (backups, logs) = (d.join("patch-backups"), d.join("rename-logs"));
        let plan = plan_patch(&s(&patch), &s(&game)).unwrap();
        let first = apply_patch(&plan, "一つ目", &backups, &mut |_| true).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = apply_patch(&plan_patch(&s(&patch), &s(&game)).unwrap(), "二つ目", &backups, &mut |_| true).unwrap();
        assert!(undo_patch(&backups, &logs, &first.id).unwrap_err().contains("「二つ目」を、先に"));
        assert!(undo_patch(&backups, &logs, "ない").is_err());
        undo_patch(&backups, &logs, &second.id).unwrap();
        // 当てたあとで変わったファイルは触らず、元のファイルの退避を残す
        put(&game, "作品\\www\\data\\Map1.json", "自分で直した");
        let u = undo_patch(&backups, &logs, &first.id).unwrap();
        assert_eq!(u.left.len(), 1);
        assert_eq!(get(&game, "作品\\www\\data\\Map1.json").as_deref(), Some("自分で直した"));
        assert!(!game.join(win("作品\\www\\fonts\\en.ttf")).exists());
        assert_eq!(
            fs::read_to_string(Path::new(&u.backup_dir).join(win("作品\\www\\data\\Map1.json"))).unwrap(),
            "jp1"
        );
        assert!(applied_patches(&backups, &logs).is_empty());
        let _ = fs::remove_dir_all(&d);
    }
}
