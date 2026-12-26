// 退避したセーブ（save-backups\<日時>\<組の名前>\<消したものの名前>\）を、ゲームのフォルダへ戻す。
//   ・戻す先のはじめの候補は、消した記録（rename-logs の dedupe-日時.json）の「残したほう」。そのあとの名前の変更・入れ替えもたどる
//   ・戻す先に今あるセーブは、先に同じ形で退避してから、まるごと入れ替える（混ぜると、片方のセーブが見えなくなることがあるため）
//   ・途中で失敗したら、今あったセーブを元に戻す
//   ・ゲームのフォルダの外（AppData）のセーブは、退避の中の %LOCALLOW%\会社名\作品名 などのフォルダに入れる（outside.rs）。
//     Unity の PlayerPrefs（レジストリ）は %HKCU%\PlayerPrefs.json にする（prefs.rs）。
//     戻すときは、退避に入っているものだけを入れ替える（中だけの退避を戻しても、外のセーブには触らない）

use super::outside::{OutsideSaves, UserDirs, is_user_dir_mark, outside_saves};
use super::prefs::{Prefs, load_prefs, prefs_rel, read_prefs, save_prefs, swap_prefs};
use super::saves::{
    SaveFile, SaveInfo, Scan, game_root, is_game_folder, is_save_dir_name, map_rels, root_prefix, save_info, scan_all, scan_of,
};
use super::{copy_save_files, force_remove};
use crate::fsx;
use crate::jobs::JobError;
use crate::owned::leaf;
use crate::pathsep::SEP;
use crate::rename::{join, parent, safe_file_name, strip_prefix_ci};
use crate::settings::read_json;
use crate::title::{ci_eq, ci_key};
use crate::values::{get_ci, ps_string, truthy};
use chrono::{Local, NaiveDateTime};
use platform::reg::RegValue;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// 退避したセーブの 1 つ
#[derive(Debug, Clone)]
pub struct SaveBackup {
    /// 退避先の置き場からの相対パス（日時\組の名前\消したものの名前）
    pub id: String,
    /// 退避したとき
    pub at: Option<NaiveDateTime>,
    /// 消したものの名前（戻す前の退避なら、戻した先の名前）
    pub name: String,
    pub saves: SaveInfo,
    /// 戻す前に退避したもの
    pub before_restore: bool,
    /// 自分で退避したもの（backup_saves）
    pub by_hand: bool,
    /// 遊び終わったときに、自動で退避したもの（auto.rs）
    pub auto: bool,
    /// 戻す先の候補（今もあるフォルダだけ）
    pub target: Option<String>,
}

/// 記録に残っている、退避したときのこと
pub(super) struct Logged {
    /// 退避先の置き場からの相対パス（日時\組の名前\消したものの名前）
    pub(super) id: String,
    pub(super) kept: String,
    /// 消したものの中の、ゲームの本体の場所（なければ前の版の記録）
    root: Option<String>,
    /// 一緒に退避した、ゲームのフォルダの外の場所（%LOCALLOW%\会社名\作品名 の形）
    outside: Option<String>,
    before_restore: bool,
    by_hand: bool,
    pub(super) auto: bool,
}

#[derive(Default)]
pub(super) struct Logs {
    /// 退避先の id → 記録
    pub(super) backups: HashMap<String, Logged>,
    /// 前の場所 → 今の場所（名前を変えた・消して残したほう）
    moved: HashMap<String, String>,
}

/// 記録を読む。読めない記録は飛ばす（候補が出ないだけで、戻す先は選べる）
pub(super) fn read_logs(log_dir: &Path) -> Logs {
    let mut out = Logs::default();
    let Ok(rd) = fs::read_dir(log_dir) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if !name.ends_with(".json") || name.ends_with(".links.json") {
            continue;
        }
        let Ok(v) = read_json(&e.path()) else { continue };
        let entries = v.as_object().and_then(|o| get_ci(o, "entries")).and_then(Value::as_array);
        for e in entries.into_iter().flatten().filter_map(Value::as_object) {
            let text = |k: &str| get_ci(e, k).map(ps_string).unwrap_or_default();
            let done = get_ci(e, "done").is_some_and(truthy);
            let (old, new, path, kept, backup) = (text("old"), text("new"), text("path"), text("kept"), text("saveBackup"));
            if done && !old.is_empty() && !new.is_empty() {
                out.moved.insert(ci_key(&old), new);
            }
            if done && !path.is_empty() && !kept.is_empty() {
                out.moved.insert(ci_key(&path), kept.clone());
            }
            // Ludifolio のフォルダを移しても合うよう、後ろの 3 つ（日時\組\名前）で覚える
            let parts: Vec<&str> = backup.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
            if let [.., a, b, c] = parts[..] {
                let root = get_ci(e, "saveRoot").filter(|x| x.is_string()).map(ps_string);
                let before_restore = get_ci(e, "restore").is_some_and(truthy);
                let id = format!("{a}{SEP}{b}{SEP}{c}");
                out.backups.insert(
                    ci_key(&id),
                    Logged {
                        id,
                        kept,
                        root,
                        outside: Some(text("outside")).filter(|x| !x.is_empty()),
                        before_restore,
                        by_hand: get_ci(e, "byHand").is_some_and(truthy),
                        auto: get_ci(e, "auto").is_some_and(truthy),
                    },
                );
            }
        }
    }
    out
}

impl Logs {
    /// path の今の場所。名前の変更や入れ替えを、今もあるフォルダに着くまでたどる
    pub(super) fn now_at(&self, path: &str) -> Option<String> {
        let mut cur = path.to_string();
        for _ in 0..50 {
            if cur.is_empty() {
                return None;
            }
            if Path::new(&cur).is_dir() {
                return Some(cur);
            }
            cur = self.moved.get(&ci_key(&cur))?.clone();
        }
        None
    }
}

fn sub_dir_names(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// 退避したセーブの一覧（新しい順）。セーブのないものは出さない
pub fn save_backups(save_dir: &Path, log_dir: &Path) -> Vec<SaveBackup> {
    let logs = read_logs(log_dir);
    let mut out = Vec::new();
    for stamp in sub_dir_names(save_dir) {
        // 日時の形でないものは、退避したものではない
        let Some(at) = stamp.get(..15).and_then(|s| NaiveDateTime::parse_from_str(s, "%Y%m%d-%H%M%S").ok()) else {
            continue;
        };
        for group in sub_dir_names(&save_dir.join(&stamp)) {
            for name in sub_dir_names(&save_dir.join(&stamp).join(&group)) {
                let id = format!("{stamp}{SEP}{group}{SEP}{name}");
                let Some(saves) = save_info(&scan_of(&save_dir.join(&id).to_string_lossy())) else {
                    continue;
                };
                let logged = logs.backups.get(&ci_key(&id));
                out.push(SaveBackup {
                    at: Some(at),
                    name,
                    saves,
                    before_restore: logged.is_some_and(|l| l.before_restore),
                    by_hand: logged.is_some_and(|l| l.by_hand),
                    auto: logged.is_some_and(|l| l.auto),
                    target: logged.and_then(|l| logs.now_at(&l.kept)),
                    id,
                });
            }
        }
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// 記録のない（前の版の）退避で、退避した中の「ゲームの本体の場所」を推す。戻り値は頭の部分（作品\ など。なければ空）。
/// 戻す先に今あるフォルダといちばん合うものを選び、決まらなければ www・*_Data・data・game・セーブのフォルダのすぐ上にする
fn guess_prefix(rels: &[String], target_root: &str) -> String {
    // どのセーブにも共通する、セーブのフォルダより上の並び
    let mut common: Option<Vec<&str>> = None;
    for rel in rels {
        let mut dirs: Vec<&str> = rel.split(SEP).collect();
        dirs.pop();
        let above: Vec<&str> = dirs.into_iter().take_while(|d| !is_save_dir_name(d)).collect();
        common = Some(match common {
            None => above,
            Some(c) => c.iter().zip(&above).take_while(|(a, b)| ci_eq(a, b)).map(|(a, _)| *a).collect(),
        });
    }
    let common = common.unwrap_or_default();
    let score = |k: usize| -> usize {
        rels.iter()
            .map(|rel| {
                let mut at = target_root.to_string();
                let parts: Vec<&str> = rel.split(SEP).skip(k).collect();
                parts[..parts.len().saturating_sub(1)]
                    .iter()
                    .take_while(|d| {
                        at = join(&at, d);
                        Path::new(&at).is_dir()
                    })
                    .count()
            })
            .sum()
    };
    let inside = |d: &str| ["www", "data", "game"].iter().any(|x| ci_eq(x, d)) || d.to_lowercase().ends_with("_data");
    let usual = common.iter().position(|d| inside(d)).unwrap_or(common.len());
    let best = (0..=common.len()).map(score).max().unwrap_or(0);
    let k = if score(usual) == best {
        usual
    } else {
        (0..=common.len()).find(|&k| score(k) == best).unwrap_or(usual)
    };
    common[..k].iter().map(|d| format!("{d}{SEP}")).collect()
}

/// 戻す場所の 1 つ（作品のフォルダか、ゲームのフォルダの外の保存先）
#[derive(Debug, Clone)]
pub struct RestorePart {
    /// 退避した中の場所
    pub source: String,
    /// 戻す先の場所（外の保存先は、まだないこともある）
    pub root: String,
    /// 退避の中での置き場。作品のフォルダなら空、外なら %LOCALLOW%\会社名\作品名 など
    pub at: String,
    /// source からの相対パスと、root からの相対パス（同じ順）
    pub from: Vec<String>,
    pub to: Vec<String>,
    /// root に今あるセーブ（退避して入れ替える）
    pub now: Option<SaveInfo>,
}

impl RestorePart {
    fn now_files(&self) -> &[String] {
        self.now.as_ref().map_or(&[], |s| &s.files)
    }
}

/// 戻す PlayerPrefs（レジストリ）
#[derive(Debug, Clone)]
pub struct RestorePrefs {
    /// 今の値（退避して入れ替える）。鍵は、戻す先のもの
    pub now: Prefs,
    pub values: Vec<RegValue>,
}

/// 戻すときの計画（まだ何も変えていない）
#[derive(Debug, Clone)]
pub struct RestorePlan {
    pub target: String,
    pub parts: Vec<RestorePart>,
    pub prefs: Option<RestorePrefs>,
    /// 退避には入っていない、ゲームのフォルダの外のセーブが今ある（それはそのまま残す）
    pub outside_left: bool,
}

/// 退避の中の、ゲームのフォルダの外のセーブ（rel は %LOCALLOW%\… から始まる）か
fn is_outside(rel: &str) -> bool {
    rel.split(SEP).next().is_some_and(is_user_dir_mark)
}

/// 戻す先（place）に今あるセーブ now を、退避して入れ替えられるか。開けない場所がある・多すぎるときは理由
fn replaceable(now: Option<SaveInfo>, unreadable: Option<&str>, place: &str) -> Result<Option<SaveInfo>, String> {
    if let Some(at) = unreadable {
        return Err(format!(
            "{place}に開けない場所（{at}）があり、今のセーブを確かめられないので、戻せません。"
        ));
    }
    if now.as_ref().is_some_and(|s| s.too_big) {
        return Err(format!(
            "{place}のセーブらしいものが 1 GB を超える（か多すぎる）ので、入れ替えられません。退避先を開いて、手で写してください。"
        ));
    }
    Ok(now)
}

/// 退避の中の、ゲームのフォルダの外のセーブ（files）を戻す計画。logged は退避したときの場所、here は戻す先の今の場所
fn outside_part(
    source: &str,
    files: &[String],
    logged: Option<String>,
    here: Option<&OutsideSaves>,
    dirs: &UserDirs,
) -> Result<RestorePart, String> {
    let place = logged.or_else(|| here.map(|o| o.at.clone())).and_then(|at| {
        let head = format!("{at}{SEP}");
        let from: Option<Vec<String>> = files.iter().map(|f| strip_prefix_ci(f, &head).map(str::to_string)).collect();
        from.map(|from| (at, from))
    });
    let Some((at, from)) = place else {
        return Err(
            "退避したセーブのうち、ゲームのフォルダの外（AppData）のものを、どこへ戻すのか分かりません。退避先を開いて、手で写してください。".into(),
        );
    };
    let source = join(source, &at);
    // 版が上がって作品名などが変わっていれば、今の版の場所へ戻す
    let at = here.map_or(at, |o| o.at.clone());
    let root = dirs
        .full(&at)
        .ok_or("この PC の利用者のフォルダ（AppData）が分からないので、戻せません。")?;
    let (now, unreadable) = match here {
        Some(o) => (o.saves.clone(), o.unreadable.clone()),
        None => {
            let scan = scan_all(&root, &[]);
            (save_info(&scan), scan.unreadable)
        }
    };
    Ok(RestorePart {
        now: replaceable(now, unreadable.as_deref(), &format!("戻す先（{root}）"))?,
        source,
        root,
        at,
        to: from.clone(),
        from,
    })
}

/// 退避の中の PlayerPrefs を戻す計画。版が上がって作品名などが変わっていれば、今の版の鍵へ戻す
fn prefs_part(source: &str, here: Option<&OutsideSaves>, dirs: &UserDirs) -> Result<RestorePrefs, String> {
    let saved = load_prefs(source).map_err(|e| format!("退避した PlayerPrefs（レジストリの分）を読めないので、戻せません（{e}）。"))?;
    let now = match here.and_then(|o| o.prefs.clone()) {
        Some(p) => p,
        // 退避のファイルに書いてある鍵は、PlayerPrefs のある所の中だけを使う
        None if !dirs.registry().is_empty() && strip_prefix_ci(&saved.key, &format!(r"{}\", dirs.registry())).is_some() => {
            read_prefs(&saved.key).map_err(|e| format!("{e}。戻せません。"))?
        }
        None => return Err("退避した PlayerPrefs（レジストリの分）を、どこへ戻すのか分からないので、戻せません。".into()),
    };
    Ok(RestorePrefs { now, values: saved.values })
}

/// id の退避を target へ戻す計画を立てる。だめなら理由
pub fn restore_plan(save_dir: &Path, log_dir: &Path, dirs: &UserDirs, id: &str, target: &str) -> Result<RestorePlan, String> {
    let parts: Vec<&str> = id.split(['\\', '/']).collect();
    if parts.len() != 3 || parts.iter().any(|p| p.trim_matches(['.', ' ']).is_empty() || p.contains(':')) {
        return Err("退避したセーブを選び直してください。".into());
    }
    let id = parts.join(SEP.to_string().as_str());
    let source = save_dir.join(&id).to_string_lossy().into_owned();
    let scan = scan_of(&source);
    if scan.unreadable.is_some() {
        return Err("退避したセーブの中に、開けない場所があります。".into());
    }
    let saves = save_info(&scan).ok_or("退避したセーブが見つかりません。")?;
    if saves.too_big {
        return Err("退避したセーブが 1 GB を超える（か多すぎる）ので、戻せません。退避先を開いて、手で写してください。".into());
    }
    let target = target.trim_end_matches(SEP).to_string();
    if !Path::new(&target).is_dir() {
        return Err(format!("戻す先のフォルダが見つかりません: {target}"));
    }
    let root = game_root(&target);
    if !is_game_folder(&root) {
        return Err("そのフォルダにはゲームが見つかりません（.exe・www などがありません）。ゲームのフォルダを選んでください。".into());
    }
    let logged = read_logs(log_dir).backups.remove(&ci_key(&id));
    let here = outside_saves(&target, dirs);
    let (mut outside, inside): (Vec<String>, Vec<String>) = saves.files.into_iter().partition(|f| is_outside(f));
    let has_prefs = outside.iter().any(|f| ci_eq(f, &prefs_rel()));
    outside.retain(|f| !ci_eq(f, &prefs_rel()));
    let has_outside = !outside.is_empty();
    let mut parts = Vec::new();
    if !inside.is_empty() {
        let scan = scan_of(&target);
        let now = replaceable(save_info(&scan), scan.unreadable.as_deref(), "戻す先")?;
        let prefix = logged
            .as_ref()
            .and_then(|l| l.root.clone())
            .unwrap_or_else(|| guess_prefix(&inside, &root));
        parts.push(RestorePart {
            source: source.clone(),
            root: target.clone(),
            at: String::new(),
            to: map_rels(&inside, &prefix, &root_prefix(&target)),
            from: inside,
            now,
        });
    }
    if has_outside {
        parts.push(outside_part(
            &source,
            &outside,
            logged.and_then(|l| l.outside),
            here.as_ref(),
            dirs,
        )?);
    }
    Ok(RestorePlan {
        prefs: has_prefs.then(|| prefs_part(&source, here.as_ref(), dirs)).transpose()?,
        outside_left: here.is_some_and(|o| (!has_outside && o.saves.is_some()) || (!has_prefs && o.prefs_in_use().is_some())),
        target,
        parts,
    })
}

/// 自分で退避した結果
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackedUp {
    /// 退避したファイルの数
    pub files: usize,
    /// そのうち、ゲームのフォルダの外のもの（AppData のファイルと、PlayerPrefs は 1 個と数える）
    pub outside: usize,
    pub backup_dir: String,
}

/// 作品の今のセーブ（作品のフォルダの中と外）
pub(super) struct NowSaves {
    inside: Scan,
    outside: Option<OutsideSaves>,
}

/// 作品（フォルダ target）の今のセーブを集める。中に開けない場所があれば、その理由
pub(super) fn saves_now(target: &str, dirs: &UserDirs) -> Result<NowSaves, String> {
    let now = NowSaves {
        inside: scan_of(target),
        outside: outside_saves(target, dirs),
    };
    let outside = now.outside.as_ref().and_then(|o| o.unreadable.as_ref());
    match now.inside.unreadable.as_ref().or(outside) {
        Some(place) => Err(format!(
            "中に開けない場所（{place}）があり、セーブを全部は確かめられないので、退避しませんでした。"
        )),
        None => Ok(now),
    }
}

impl NowSaves {
    /// PlayerPrefs（Unity の作品で、値があるときだけ）
    pub(super) fn prefs(&self) -> Option<&Prefs> {
        self.outside.as_ref().and_then(OutsideSaves::prefs_in_use)
    }

    /// 外のファイル
    fn outside_files(&self) -> &[SaveFile] {
        self.outside.as_ref().map_or(&[], |o| &o.files)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.inside.saves.is_empty() && self.outside_files().is_empty() && self.prefs().is_none()
    }

    pub(super) fn bytes(&self) -> u64 {
        self.inside.save_bytes + self.outside.as_ref().and_then(OutsideSaves::totals).map_or(0, |t| t.1)
    }

    /// 多すぎて扱わない場所
    pub(super) fn too_big<'a>(&'a self, target: &'a str) -> Option<&'a str> {
        let big = |s: Option<&SaveInfo>| s.is_some_and(|s| s.too_big);
        if big(save_info(&self.inside).as_ref()) {
            return Some(target);
        }
        self.outside.as_ref().filter(|o| big(o.saves.as_ref())).map(|o| o.dir.as_str())
    }

    /// 全部のファイル。rel は、退避の中での相対パス
    pub(super) fn files(&self) -> Vec<SaveFile> {
        let at = self.outside.as_ref().map(|o| o.at.as_str()).unwrap_or_default();
        let outside = self.outside_files().iter().map(|f| SaveFile {
            rel: join(at, &f.rel),
            ..f.clone()
        });
        self.inside.saves.iter().cloned().chain(outside).collect()
    }
}

/// どうして退避するか（記録に書く名前）
#[derive(Clone, Copy)]
pub(super) enum Why {
    ByHand,
    Auto,
}

/// 作品（フォルダ target）の今のセーブを、そのまま退避する（作品の中も外も、何も変えない）。戻すときは、ほかの退避と同じ
pub fn backup_saves(target: &str, dirs: &UserDirs, save_dir: &Path, log_dir: &Path) -> Result<BackedUp, JobError> {
    let target = target.trim_end_matches(SEP);
    let now = saves_now(target, dirs).map_err(JobError::User)?;
    if now.is_empty() {
        return Err(JobError::User(match &now.outside {
            Some(o) => format!("まだセーブがありません（ゲームのフォルダの中と、{} を見ました）。", o.dir),
            None => {
                "このフォルダの中には、セーブが見つかりませんでした（ゲームによっては、ユーザーのフォルダなど、別の場所に保存します）。"
                    .into()
            }
        }));
    }
    if let Some(place) = now.too_big(target) {
        return Err(JobError::User(format!(
            "セーブらしいものが 1 GB を超える（か多すぎる）ので、退避しませんでした。フォルダを開いて、手で写してください（{place}）。"
        )));
    }
    write_backup(target, &now, Why::ByHand, save_dir, log_dir)
}

/// 集めたセーブ now を退避して、記録を書く
pub(super) fn write_backup(target: &str, now: &NowSaves, why: Why, save_dir: &Path, log_dir: &Path) -> Result<BackedUp, JobError> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let run = save_dir.join(&stamp);
    let name = leaf(target);
    let backup = join(&join(&run.to_string_lossy(), &safe_file_name(name)), name);
    let rels = |files: &[SaveFile]| files.iter().map(|f| f.rel.clone()).collect::<Vec<_>>();
    let copy = || -> Result<(), String> {
        copy_save_files(target, &rels(&now.inside.saves), &backup, None)?;
        if let Some(o) = &now.outside {
            copy_save_files(&o.dir, &rels(&o.files), &join(&backup, &o.at), None)?;
        }
        now.prefs().map_or(Ok(()), |p| save_prefs(&backup, p))
    };
    let r = copy().map_err(|e| format!("セーブを退避できませんでした（{e}）。")).and_then(|()| {
        // 戻す先の候補を出すための記録。done は付けない（作品を消した・動かした記録ではないので）
        let entry = json!({ "path": target, "kept": target, "done": false, "saveBackup": backup, "saveRoot": root_prefix(target),
                "outside": now.outside.as_ref().map_or("", |o| o.at.as_str()),
                "byHand": matches!(why, Why::ByHand), "auto": matches!(why, Why::Auto) });
        fs::create_dir_all(log_dir)
            .and_then(|()| {
                fsx::write_text_safely(
                    &log_dir.join(format!("saves-{stamp}.json")),
                    &json!({ "entries": [entry] }).to_string(),
                )
            })
            .map_err(|e| format!("記録を書けないので、退避しませんでした（{}）。", fsx::error_text(&e)))
    });
    if let Err(e) = r {
        let _ = force_remove(&run.to_string_lossy());
        return Err(JobError::User(e));
    }
    let outside = now.outside_files().len() + usize::from(now.prefs().is_some());
    Ok(BackedUp {
        files: now.inside.saves.len() + outside,
        outside,
        backup_dir: backup,
    })
}

/// 退避（backup）の中の置き場 at（作品のフォルダのものなら空）の、本当の場所
fn place_in(backup: &str, at: &str) -> String {
    if at.is_empty() { backup.to_string() } else { join(backup, at) }
}

#[derive(Debug, Default)]
pub struct Restored {
    /// 戻したファイルの数
    pub files: usize,
    /// 今あったセーブを退避した場所（なかったときは空）
    pub backup_dir: String,
}

/// 計画どおりに戻す。始める前の失敗・途中の失敗では、戻す先のセーブは元のまま
pub fn restore_saves(plan: &RestorePlan, save_dir: &Path, log_dir: &Path, cancelled: &dyn Fn() -> bool) -> Result<Restored, JobError> {
    restore_saves_with(plan, save_dir, log_dir, cancelled, &force_remove)
}

/// restore_saves の中身（remove：戻す先のセーブの消し方。テストで失敗させるために分けてある）
fn restore_saves_with(
    plan: &RestorePlan,
    save_dir: &Path,
    log_dir: &Path,
    cancelled: &dyn Fn() -> bool,
    remove: &dyn Fn(&str) -> Result<(), String>,
) -> Result<Restored, JobError> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let target = plan.target.as_str();
    let user = |m: String| JobError::User(m);
    let run = save_dir.join(&stamp);
    let name = leaf(target);
    let backup = join(&join(&run.to_string_lossy(), &safe_file_name(name)), name);
    let log = log_dir.join(format!("saves-{stamp}.json"));
    let prefs_now = plan.prefs.as_ref().map(|p| &p.now).filter(|p| !p.values.is_empty());
    let had = prefs_now.is_some() || plan.parts.iter().any(|p| !p.now_files().is_empty());
    // 戻すセーブを置いておく場所。入れ替えは名前の変更だけで済むよう、戻す先の中に作る
    let staging = |p: &RestorePart| join(&p.root, &format!(".ludifolio-saves-{stamp}"));

    let clear_staging = || {
        for p in &plan.parts {
            let _ = force_remove(&staging(p));
        }
    };
    let undo_start = || {
        clear_staging();
        let _ = force_remove(&run.to_string_lossy());
        let _ = fs::remove_file(&log);
    };
    // 1. 今のセーブを退避し、戻すセーブを写しておく。ここまでは、今のセーブに触らない
    let ready = (|| -> Result<(), JobError> {
        if had {
            for p in &plan.parts {
                copy_save_files(&p.root, p.now_files(), &place_in(&backup, &p.at), None)
                    .map_err(|e| user(format!("今のセーブを退避できなかったので、戻しませんでした（{e}）。")))?;
            }
            if let Some(p) = prefs_now {
                save_prefs(&backup, p).map_err(|e| user(format!("今のセーブを退避できなかったので、戻しませんでした（{e}）。")))?;
            }
            let outside = plan.parts.iter().map(|p| p.at.as_str()).find(|at| !at.is_empty());
            let entry = json!({ "path": target, "kept": target, "done": false, "saveBackup": backup, "saveRoot": root_prefix(target),
                "outside": outside.unwrap_or(""), "restore": true });
            fs::create_dir_all(log_dir)
                .and_then(|()| fsx::write_text_safely(&log, &json!({ "entries": [entry] }).to_string()))
                .map_err(|e| user(format!("記録を書けないので、戻しませんでした（{}）。", fsx::error_text(&e))))?;
        }
        for p in &plan.parts {
            if cancelled() {
                return Err(JobError::Cancelled);
            }
            copy_save_files(&p.source, &p.from, &staging(p), Some(&p.to))
                .map_err(|e| user(format!("セーブを写せなかったので、戻しませんでした（{e}）。")))?;
        }
        if cancelled() {
            return Err(JobError::Cancelled);
        }
        Ok(())
    })();
    if let Err(e) = ready {
        undo_start();
        return Err(e);
    }

    // 2. 入れ替える
    let mut placed: Vec<String> = Vec::new();
    let swapped = plan.parts.iter().try_for_each(|p| -> Result<(), String> {
        for rel in p.now_files() {
            remove(&join(&p.root, rel)).map_err(|e| format!("{rel}：{e}"))?;
        }
        for rel in &p.to {
            let dst = join(&p.root, rel);
            if Path::new(&dst).exists() {
                return Err(format!("{rel}：同じ名前のものがもうあります"));
            }
            fs::create_dir_all(parent(&dst))
                .and_then(|()| fs::rename(join(&staging(p), rel), &dst))
                .map_err(|e| format!("{rel}：{}", fsx::error_text(&e)))?;
            placed.push(dst);
        }
        Ok(())
    });
    // レジストリは最後（ここまでの失敗なら、触らずに済む）
    let mut prefs_back = None;
    let swapped = swapped.and_then(|()| {
        let Some(p) = &plan.prefs else { return Ok(()) };
        swap_prefs(&p.now, &p.values).inspect_err(|_| {
            let written = Prefs {
                values: p.values.clone(),
                ..p.now.clone()
            };
            prefs_back = swap_prefs(&written, &p.now.values).err();
        })
    });
    if let Err(e) = swapped {
        // 置いたセーブを消せないと、同じ名前の元のセーブは戻らない（下の写しは、もうあるものを飛ばす）
        let stuck: Vec<String> = placed
            .iter()
            .filter_map(|p| remove(p).err().map(|e| format!("{}：{e}", leaf(p))))
            .collect();
        // 消した分だけ戻る（消していないものは、もうあるので飛ばす）。1 つの場所で失敗しても、ほかの場所は戻す
        let mut back: Vec<String> = plan
            .parts
            .iter()
            .filter_map(|p| copy_save_files(&place_in(&backup, &p.at), p.now_files(), &p.root, None).err())
            .collect();
        back.extend(prefs_back);
        clear_staging();
        if let Some(first) = stuck.first() {
            // 元のセーブは退避にしかないかもしれないので、退避と記録は消さない
            let place = if had {
                format!("元のセーブはここにあります: {backup}")
            } else {
                String::new()
            };
            return Err(user(format!(
                "セーブを入れ替えられませんでした（{e}）。途中まで置いたセーブ {} 個も消せず、元に戻しきれていません（{first}）。ゲームが動いていれば、閉じてから確かめてください。{place}",
                stuck.len()
            )));
        }
        return Err(user(match back.first() {
            None => {
                undo_start();
                format!("セーブを入れ替えられなかったので、元に戻しました（{e}）。ゲームが動いていれば、閉じてからもう一度押してください。")
            }
            Some(b) => format!(
                "セーブを入れ替えられませんでした（{e}）。元のセーブも全部は戻せませんでした（{b}）。元のセーブはここにあります: {backup}"
            ),
        }));
    }
    clear_staging();
    Ok(Restored {
        files: placed.len() + usize::from(plan.prefs.is_some()),
        backup_dir: if had { backup } else { String::new() },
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
    const NO: &dyn Fn() -> bool = &|| false;
    const ID: &str = "20261201-100000-000\\作品\\架空の旅 v1.0";

    struct Case {
        d: PathBuf,
        dirs: UserDirs,
        saves: PathBuf,
        logs: PathBuf,
        game: PathBuf,
    }
    /// 二重に展開した「架空の旅\作品\」の退避と、ゲームが直下にある新しい版
    fn case(name: &str) -> Case {
        let d = temp_dir(name);
        let c = Case {
            saves: d.join("save-backups"),
            logs: d.join("rename-logs"),
            game: d.join("架空の旅 v1.1"),
            dirs: UserDirs::under(&d.join("user")),
            d,
        };
        put(&c.saves, &format!("{ID}\\作品\\www\\save\\file1.rpgsave"), "old1");
        put(&c.saves, &format!("{ID}\\作品\\www\\save\\file2.rpgsave"), "old2");
        put(&c.game, "Game.exe", "x");
        put(&c.game, "www\\index.html", "x");
        c
    }
    fn log(c: &Case, file: &str, entry: Value) {
        fs::create_dir_all(&c.logs).unwrap();
        fs::write(c.logs.join(file), json!({ "entries": [entry] }).to_string()).unwrap();
    }

    #[test]
    fn list_follows_renames_to_the_kept_folder() {
        let c = case("restore-list");
        let first = s(&c.d.join("前の名前"));
        // Ludifolio を別の場所へ移す前の記録でも、後ろの 3 つで合う
        log(
            &c,
            "dedupe-1.json",
            json!({ "path": "x", "kept": first, "done": true, "saveBackup": format!("Q:{SEP}前の場所{SEP}{}", win(ID)) }),
        );
        assert_eq!(save_backups(&c.saves, &c.logs)[0].target, None);
        log(&c, "rename-1.json", json!({ "old": first, "new": s(&c.game), "done": true }));
        // 日時の形でないフォルダと、セーブのないものは出さない
        put(&c.saves, "メモ\\a\\b\\save\\1.sav", "x");
        put(&c.saves, "20261202-100000-000\\作品\\空\\readme.txt", "x");
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id.as_str(), list[0].name.as_str()), (win(ID).as_str(), "架空の旅 v1.0"));
        assert_eq!(list[0].saves.count, 2);
        assert_eq!(list[0].target.as_deref(), Some(s(&c.game).as_str()));
        assert!(!list[0].before_restore);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn swaps_saves_and_can_go_back() {
        let c = case("restore-swap");
        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        put(&c.game, "www\\save\\file9.rpgsave", "now9");
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, ID, &s(&c.game)).unwrap();
        assert_eq!(plan.parts[0].now.as_ref().unwrap().count, 2);
        let r = restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(r.files, 2);
        // まるごと入れ替わり、作業用のものは残らない
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("old1"));
        assert_eq!(get(&c.game, "www\\save\\file2.rpgsave").as_deref(), Some("old2"));
        assert_eq!(get(&c.game, "www\\save\\file9.rpgsave"), None);
        assert_eq!(sub_dir_names(&c.game), ["www"]);

        // 戻す前のセーブも一覧に出て、同じように戻せる
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 2);
        assert!(list[0].before_restore && list[0].target.as_deref() == Some(s(&c.game).as_str()));
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &list[0].id, &s(&c.game)).unwrap();
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        assert_eq!(get(&c.game, "www\\save\\file9.rpgsave").as_deref(), Some("now9"));
        assert_eq!(get(&c.game, "www\\save\\file2.rpgsave"), None);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn saves_are_backed_up_by_hand_and_restored() {
        let c = case("backup-by-hand");
        // セーブがなければ、理由を知らせて何も作らない
        let Err(JobError::User(m)) = backup_saves(&s(&c.game), &c.dirs, &c.saves, &c.logs) else {
            panic!()
        };
        assert!(m.contains("セーブが見つかりませんでした"), "{m}");
        assert_eq!(save_backups(&c.saves, &c.logs).len(), 1);

        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        let r = backup_saves(&s(&c.game), &c.dirs, &c.saves, &c.logs).unwrap();
        assert_eq!(r.files, 1);
        // 作品の中は変わらない
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        // あとで名前を変えても、戻す先としてたどれる
        let moved = c.d.join("架空の旅 v1.2");
        fs::rename(&c.game, &moved).unwrap();
        log(&c, "rename-9.json", json!({ "old": s(&c.game), "new": s(&moved), "done": true }));
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 2);
        assert!(list[0].by_hand && !list[0].before_restore && !list[1].by_hand);
        assert_eq!(list[0].target.as_deref(), Some(s(&moved).as_str()));

        // 進めたあとで、退避したところへ戻せる
        put(&moved, "www\\save\\file1.rpgsave", "後");
        put(&moved, "www\\save\\file2.rpgsave", "後");
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &list[0].id, &s(&moved)).unwrap();
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(get(&moved, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        assert_eq!(get(&moved, "www\\save\\file2.rpgsave"), None);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn failures_leave_the_saves_as_they_were() {
        let c = case("restore-fail");
        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, ID, &s(&c.game)).unwrap();
        // やめたら、退避も記録も残さない
        assert!(matches!(
            restore_saves(&plan, &c.saves, &c.logs, &|| true),
            Err(JobError::Cancelled)
        ));
        assert_eq!(save_backups(&c.saves, &c.logs).len(), 1);
        // 入れ替えの途中で置けないもの（同じ名前のフォルダ）があれば、元に戻す
        fs::create_dir_all(c.game.join(win("www\\save\\file2.rpgsave"))).unwrap();
        let Err(JobError::User(m)) = restore_saves(&plan, &c.saves, &c.logs, NO) else {
            panic!()
        };
        assert!(m.contains("元に戻しました"), "{m}");
        assert_eq!(get(&c.game, "www\\save\\file1.rpgsave").as_deref(), Some("now1"));
        assert_eq!(sub_dir_names(&c.game), ["www"]);
        assert_eq!(save_backups(&c.saves, &c.logs).len(), 1);

        // 戻せない相手・おかしな id は、始める前に断る
        let plan_err = |id: &str, t: &Path| restore_plan(&c.saves, &c.logs, &c.dirs, id, &s(t)).unwrap_err();
        assert!(plan_err(ID, &c.d.join("ない")).contains("見つかりません"));
        fs::create_dir_all(c.d.join("空")).unwrap();
        assert!(plan_err(ID, &c.d.join("空")).contains("ゲームが見つかりません"));
        for id in ["", "..\\..\\x", "a\\b", "C:\\a\\b", "20261201-100000-000\\作品\\ない"] {
            restore_plan(&c.saves, &c.logs, &c.dirs, id, &s(&c.game)).unwrap_err();
        }
        let _ = fs::remove_dir_all(&c.d);
    }

    /// ゲームのフォルダの外（AppData）のセーブも、一緒に退避して戻す
    #[test]
    fn saves_outside_the_game_go_together() {
        let c = case("backup-outside");
        let place = c.d.join(win("user\\LocalLow\\架空の会社\\架空の旅"));
        put(&c.game, "Game_Data\\app.info", "架空の会社\n架空の旅");
        // 場所は分かるが、まだ遊んでいない
        let Err(JobError::User(m)) = backup_saves(&s(&c.game), &c.dirs, &c.saves, &c.logs) else {
            panic!()
        };
        assert!(m.contains("まだセーブがありません") && m.contains("架空の会社"), "{m}");

        put(&place, "slot1.json", "外1");
        put(&place, "Player.log", "記録");
        put(&c.game, "save\\config.dat", "中1");
        let r = backup_saves(&s(&c.game), &c.dirs, &c.saves, &c.logs).unwrap();
        assert_eq!((r.files, r.outside), (2, 1));
        assert!(
            Path::new(&r.backup_dir)
                .join(win("%LOCALLOW%\\架空の会社\\架空の旅\\slot1.json"))
                .is_file()
        );
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list[0].saves.count, 2);
        let id = list[0].id.clone();

        // 進めたあとで戻すと、中も外も入れ替わる。記録など、セーブでないものには触らない
        put(&place, "slot1.json", "後");
        put(&place, "deep\\slot2.json", "後");
        put(&c.game, "save\\config.dat", "後");
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &id, &s(&c.game)).unwrap();
        assert_eq!((plan.parts.len(), plan.outside_left), (2, false));
        let r = restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(r.files, 2);
        assert_eq!(get(&place, "slot1.json").as_deref(), Some("外1"));
        assert_eq!(get(&place, "deep\\slot2.json"), None);
        assert_eq!(get(&place, "Player.log").as_deref(), Some("記録"));
        assert_eq!(get(&c.game, "save\\config.dat").as_deref(), Some("中1"));
        assert!(!sub_dir_names(&place).iter().any(|n| n.starts_with(".ludifolio")));

        // 戻す前の分も、同じように戻せる
        let before = save_backups(&c.saves, &c.logs).remove(0);
        assert!(before.before_restore && before.saves.count == 3);
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &before.id, &s(&c.game)).unwrap();
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(get(&place, "deep\\slot2.json").as_deref(), Some("後"));

        // 中だけの退避（前の版のものなど）を戻しても、外のセーブには触らない
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, ID, &s(&c.game)).unwrap();
        assert_eq!((plan.parts.len(), plan.outside_left), (1, true));
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        assert_eq!(get(&place, "slot1.json").as_deref(), Some("後"));

        // 版が上がって作品名が変わっていれば、今の版の場所へ戻す
        put(&c.game, "Game_Data\\app.info", "架空の会社\n架空の旅 完全版");
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &id, &s(&c.game)).unwrap();
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        let new_place = place.with_file_name("架空の旅 完全版");
        assert_eq!(get(&new_place, "slot1.json").as_deref(), Some("外1"));
        assert_eq!(get(&place, "slot1.json").as_deref(), Some("後"));

        // 利用者のフォルダが分からなければ、始める前に断る
        let e = restore_plan(&c.saves, &c.logs, &UserDirs::default(), &id, &s(&c.game)).unwrap_err();
        assert!(e.contains("AppData"), "{e}");
        let _ = fs::remove_dir_all(&c.d);
    }

    /// Unity の PlayerPrefs（レジストリ）も、一緒に退避して戻す。Unity が自分で書く値には触らない
    #[test]
    #[cfg(windows)]
    fn player_prefs_go_together() {
        use platform::reg;
        let c = case("backup-prefs");
        put(&c.game, "Game_Data\\app.info", "架空の会社\n架空の旅: 春");
        let key = format!(r"{}\架空の会社\架空の旅: 春", c.dirs.registry());
        let v = |name: &str, data: &[u8]| RegValue {
            name: name.into(),
            kind: 3,
            data: data.to_vec(),
        };
        let values = || {
            let mut all = reg::read(&key).unwrap().unwrap().values;
            all.sort_by(|a, b| a.name.cmp(&b.name));
            all.into_iter().map(|v| (v.name, v.data)).collect::<Vec<_>>()
        };
        // Unity が書く値だけなら、まだセーブはない
        reg::change(&key, &[], &[v("Screenmanager Resolution Width_h1", b"1")]).unwrap();
        assert!(matches!(
            backup_saves(&s(&c.game), &c.dirs, &c.saves, &c.logs),
            Err(JobError::User(_))
        ));
        reg::change(&key, &[], &[v("章_h2", b"3")]).unwrap();
        let r = backup_saves(&s(&c.game), &c.dirs, &c.saves, &c.logs).unwrap();
        assert_eq!((r.files, r.outside), (1, 1));
        let id = save_backups(&c.saves, &c.logs).remove(0).id;

        // 進めたあとで戻す
        let later = [v("Screenmanager Resolution Width_h1", b"2"), v("章_h2", b"9"), v("鍵_h3", b"1")];
        reg::change(&key, &[], &later).unwrap();
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &id, &s(&c.game)).unwrap();
        assert!(plan.parts.is_empty() && !plan.outside_left);
        assert_eq!(restore_saves(&plan, &c.saves, &c.logs, NO).unwrap().files, 1);
        let screen = ("Screenmanager Resolution Width_h1".to_string(), b"2".to_vec());
        assert_eq!(values(), [screen.clone(), ("章_h2".into(), b"3".to_vec())]);

        // 戻す前の分も、同じように戻せる
        let before = save_backups(&c.saves, &c.logs).remove(0);
        assert!(before.before_restore);
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &before.id, &s(&c.game)).unwrap();
        restore_saves(&plan, &c.saves, &c.logs, NO).unwrap();
        let after = [screen, ("章_h2".into(), b"9".to_vec()), ("鍵_h3".into(), b"1".to_vec())];
        assert_eq!(values(), after);

        // 作品の中だけの退避を戻しても、レジストリには触らない
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, ID, &s(&c.game)).unwrap();
        assert!(plan.prefs.is_none() && plan.outside_left);

        // PlayerPrefs のある所の外の鍵が書いてある退避は、戻さない（作品から鍵が分からないとき）
        let file = c.saves.join(&id).join(prefs_rel());
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.replace("Ludifolio-test-", "ほか-")).unwrap();
        fs::remove_file(c.game.join(win("Game_Data\\app.info"))).unwrap();
        let e = restore_plan(&c.saves, &c.logs, &c.dirs, &id, &s(&c.game)).unwrap_err();
        assert!(e.contains("どこへ戻すのか分からない"), "{e}");
        reg::delete_tree(c.dirs.registry()).unwrap();
        let _ = fs::remove_dir_all(&c.d);
    }

    /// 外のセーブを置けなかったら、先に入れ替えた中のセーブも元に戻す
    #[test]
    fn a_failure_outside_puts_everything_back() {
        let c = case("restore-outside-fail");
        let place = c.d.join(win("user\\LocalLow\\架空の会社\\架空の旅"));
        put(&c.game, "Game_Data\\app.info", "架空の会社\n架空の旅");
        put(&place, "slot1.json", "外1");
        put(&c.game, "save\\config.dat", "中1");
        backup_saves(&s(&c.game), &c.dirs, &c.saves, &c.logs).unwrap();
        let id = save_backups(&c.saves, &c.logs).remove(0).id;
        put(&c.game, "save\\config.dat", "後");
        fs::remove_file(place.join("slot1.json")).unwrap();
        put(&place, "slot0.json", "後");
        // 同じ名前のフォルダがあって置けない
        fs::create_dir_all(place.join("slot1.json")).unwrap();
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, &id, &s(&c.game)).unwrap();
        let Err(JobError::User(m)) = restore_saves(&plan, &c.saves, &c.logs, NO) else {
            panic!()
        };
        assert!(m.contains("元に戻しました"), "{m}");
        assert_eq!(get(&c.game, "save\\config.dat").as_deref(), Some("後"));
        assert_eq!(get(&place, "slot0.json").as_deref(), Some("後"));
        assert_eq!(sub_dir_names(&place), ["slot1.json"]);
        // 途中で作った退避と記録は残さない（はじめからあるものと、自分で退避したものだけ）
        assert_eq!(save_backups(&c.saves, &c.logs).len(), 2);
        let _ = fs::remove_dir_all(&c.d);
    }

    /// 途中まで置いたセーブを消せないときは「元に戻した」と言わず、元のセーブの退避を残す
    #[test]
    fn keeps_the_backup_when_it_cannot_go_back() {
        let c = case("restore-stuck");
        put(&c.game, "www\\save\\file1.rpgsave", "now1");
        let mut plan = restore_plan(&c.saves, &c.logs, &c.dirs, ID, &s(&c.game)).unwrap();
        // file1 を置いたあと、file2 で止まるようにする（並びもそろえておく）
        plan.parts[0].from.sort();
        plan.parts[0].to.sort();
        fs::create_dir_all(c.game.join(win("www\\save\\file2.rpgsave"))).unwrap();
        // 置いたセーブ（中身が old）だけ消せない
        let remove = |p: &str| match fs::read_to_string(p) {
            Ok(t) if t.starts_with("old") => Err("使用中です".to_string()),
            _ => force_remove(p),
        };
        let Err(JobError::User(m)) = restore_saves_with(&plan, &c.saves, &c.logs, NO, &remove) else {
            panic!()
        };
        assert!(!m.contains("元に戻しました") && m.contains("元のセーブはここにあります"), "{m}");
        // 退避は一覧に残り、中身は入れ替える前のセーブ
        let list = save_backups(&c.saves, &c.logs);
        assert_eq!(list.len(), 2);
        let kept = c.saves.join(&list[0].id).join(win("www\\save\\file1.rpgsave"));
        assert_eq!(fs::read_to_string(kept).unwrap(), "now1");
        assert_eq!(sub_dir_names(&c.game), ["www"]);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn finds_the_place_in_the_game() {
        let d = temp_dir("restore-prefix");
        let root = s(&d);
        let g = |rels: &[&str]| guess_prefix(&rels.iter().map(|r| win(r)).collect::<Vec<_>>(), &root);
        // 戻す先に手がかりがなければ、よくある形で決める
        assert_eq!(g(&["save\\1.sav"]), "");
        assert_eq!(g(&["作品\\save\\1.sav"]), win("作品\\"));
        assert_eq!(g(&["作品\\www\\save\\1.rpgsave", "作品\\www\\save\\2.rpgsave"]), win("作品\\"));
        assert_eq!(g(&["Save01.rvdata2"]), "");
        assert_eq!(g(&["作品\\Save01.rvdata2"]), win("作品\\"));
        // 戻す先に同じ形のフォルダがあれば、それに合わせる
        fs::create_dir_all(d.join(win("content\\inner"))).unwrap();
        assert_eq!(g(&["作品\\content\\inner\\save\\1.sav"]), win("作品\\"));
        // 記録に本体の場所があれば、推さずにそれを使う
        let c = case("restore-logged");
        log(
            &c,
            "dedupe-1.json",
            json!({ "saveBackup": win(ID), "saveRoot": win("作品\\www\\") }),
        );
        let plan = restore_plan(&c.saves, &c.logs, &c.dirs, ID, &s(&c.game)).unwrap();
        let mut to = plan.parts[0].to.clone();
        to.sort();
        assert_eq!(to, [win("save\\file1.rpgsave"), win("save\\file2.rpgsave")]);
        let _ = fs::remove_dir_all(&c.d);
        let _ = fs::remove_dir_all(&d);
    }
}
