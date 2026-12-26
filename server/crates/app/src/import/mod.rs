// 新しい版を取り込む（owned-import.ps1 と、owned-web-routes.ps1 の /api/updates/new-version* から。後始末は 'new-version'）。
// 落としたアーカイブを古い版の横に展開し、セーブを引き継いで古い版を片付け、フォルダ名の版を新しくします。ネットには何も送りません。
// アーカイブの展開（zip・7z・rar）は expand.rs、ここは計画・取り込み・画面からの操作。
// ライブラリ（段 5）ができたら、遊んでいる途中の作品は断り（Assert-NotPlaying）、取り込んだあとに目録も直す（Update-LibraryAfterChanges）。
// 「重なった作品」の一覧から消えたものを外すのは段 6

mod expand;
mod new_work;
mod patch;

use crate::changes::{FolderChanges, after_folder_changes};
use expand::{Prog, archive_files, expand_archive, remove_temp};
pub use expand::{SevenZip, TEMP_PREFIX, archive_problem, content_root, has_game};
pub use new_work::*;
pub use patch::*;

use crate::dedupe::{self, DedupeGroup, DedupeItem, Remover, SaveInfo};
use crate::fsx;
use crate::jobs::{JobCtx, JobError, JobId, JobResult, Payload};
use crate::library;
use crate::owned::leaf;
use crate::rename::{join, parent};
use crate::server::{ApiError, App};
use crate::settings;
use crate::title::ci_eq;
use crate::updates::{self, BUSY, OwnedWork, folder_version_text, version_reads_back, versioned_name};
use chrono::Local;
use ludifolio_core::pathsep::SEP;
use platform::sys;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Component, Path};
use std::time::{Duration, Instant};

pub use crate::rename::same_or_under;

/// [IO.Path]::GetPathRoot（"C:\"・"\\server\share\" など）
fn path_root(p: &str) -> String {
    let mut s = String::new();
    for c in Path::new(p).components() {
        match c {
            Component::Prefix(x) => s.push_str(&x.as_os_str().to_string_lossy()),
            Component::RootDir => s.push(SEP),
            _ => break,
        }
    }
    s
}

/// GetFileNameWithoutExtension
fn name_without_ext(path: &str) -> String {
    let l = leaf(path);
    l.rfind('.').map_or(l, |i| &l[..i]).to_string()
}

// ---------- 計画と取り込み ----------

#[derive(Debug, Clone)]
pub struct ImportPlan {
    pub code: String,
    pub old_path: String,
    pub old_is_archive: bool,
    pub old_saves: Option<SaveInfo>,
    pub old_can_recycle: bool,
    pub source: String,
    pub source_is_archive: bool,
    pub source_can_recycle: bool,
    pub new_name: String,
    pub new_path: String,
}

/// 取り込みの計画。owned は持っている作品の 1 件。source は落としたアーカイブか、展開したフォルダ。だめなら Err（することがわかる文）
pub fn import_plan(owned: &OwnedWork, source: &str, version: &str, game_dirs: &[String]) -> Result<ImportPlan, String> {
    import_plan_with(owned, source, version, game_dirs, dedupe::saves_of)
}

/// import_plan の中身（saves_of：古い版のフォルダのセーブの数え方）
fn import_plan_with(
    owned: &OwnedWork,
    source: &str,
    version: &str,
    game_dirs: &[String],
    saves_of: impl FnOnce(&str) -> Option<SaveInfo>,
) -> Result<ImportPlan, String> {
    let old = owned.path.trim_end_matches(SEP).to_string();
    if old.is_empty() || !Path::new(&old).exists() {
        return Err("古い版が見つかりません。「AS で更新を調べる」をやり直してください。".into());
    }
    if !fsx::path_under_dirs(&old, game_dirs) {
        return Err("古い版が設定のゲームフォルダの中にないので、取り込めません。".into());
    }
    let source = source.trim();
    if source.is_empty() {
        return Err("取り込むアーカイブか、展開したフォルダを選んでください。".into());
    }
    let source = fsx::full_path(source)
        .ok_or_else(|| format!("その場所は使えません: {source}"))?
        .trim_end_matches(SEP)
        .to_string();
    let is_file = Path::new(&source).is_file();
    if !is_file && !Path::new(&source).is_dir() {
        return Err(format!("見つかりません: {source}"));
    }

    let old_is_archive = Path::new(&old).is_file();
    let readable = "数字と . - _ で入れてください（1.10 / v1.10 / 2023-11-13 など）。";
    let ver = folder_version_text(version);
    if ver.is_empty() {
        return Err(format!("新しい版を入れてください。{readable}"));
    }
    let old_name = if old_is_archive {
        name_without_ext(&old)
    } else {
        leaf(&old).to_string()
    };
    let new_name = versioned_name(&old_name, &ver, "");
    if !version_reads_back(&new_name, &ver, "") {
        return Err(format!("「{ver}」はフォルダ名の版として読めない形です。{readable}"));
    }
    let new_path = join(&parent(&old), &new_name);
    if ci_eq(&new_path, &old) {
        return Err("古い版と同じ名前になります。新しい版を入れてください。".into());
    }

    if is_file {
        if ci_eq(&source, &old) {
            return Err("選んだアーカイブは、今持っている古い版そのものです。新しい版のアーカイブを選んでください。".into());
        }
        if let Some(why) = archive_problem(&source) {
            return Err(why.into());
        }
    } else {
        if same_or_under(&source, &old) || same_or_under(&old, &source) {
            return Err(
                "古い版のフォルダ（とその中・それを含むフォルダ）は選べません。新しい版を展開したフォルダを選んでください。".into(),
            );
        }
        if game_dirs.iter().any(|g| !g.is_empty() && same_or_under(g, &source)) {
            return Err("ゲームフォルダそのもの（とそれを含むフォルダ）は選べません。".into());
        }
        if !ci_eq(&path_root(&source), &path_root(&old)) {
            return Err(
                "古い版と別のドライブのフォルダは取り込めません。アーカイブを選ぶか、フォルダを古い版と同じドライブへ移してから選んでください。"
                    .into(),
            );
        }
        if !has_game(&source) {
            return Err("そのフォルダにはゲームが見つかりません（.exe・www などがありません）。".into());
        }
    }
    // 展開したフォルダが、もう新しい名前で古い版の横にあるときは、それを使う
    let in_place = !is_file && ci_eq(&source, &new_path);
    if !in_place && Path::new(&new_path).exists() {
        return Err(format!("同じ名前のものがもうあります: {new_name}"));
    }
    Ok(ImportPlan {
        code: owned.code.clone(),
        old_saves: if old_is_archive { None } else { saves_of(&old) },
        old_can_recycle: dedupe::recycle_available(&old),
        source_can_recycle: is_file && dedupe::recycle_available(&source),
        old_path: old,
        old_is_archive,
        source,
        source_is_archive: is_file,
        new_name,
        new_path,
    })
}

#[derive(Debug, Clone, Default)]
pub struct ImportResult {
    pub new_path: String,
    pub old_path: String,
    pub old_removed: bool,
    /// ごみ箱へ送った
    pub old_recycled: bool,
    pub saves_backed_up: usize,
    pub saves_copied: usize,
    pub save_backup_dir: String,
    /// 消した記録（なければ空）
    pub log: String,
    /// 落としたアーカイブを（分割した rar なら全部）ごみ箱へ送った
    pub archive_removed: bool,
    /// ごみ箱へ送ったアーカイブのファイル
    pub archive_files_removed: Vec<String>,
    pub notes: Vec<String>,
}

/// 取り込みのしかた
pub struct ImportOptions<'a> {
    /// true：重なった作品と同じく、セーブを退避して新しい版へ写し、古い版を消す / false：新しい版にセーブを写すだけ
    pub recycle_old: bool,
    /// ごみ箱が使えない場所の古い版も消してよいか（元に戻せない）
    pub hard_ok: bool,
    /// 全部うまくいったときだけ、落としたアーカイブをごみ箱へ（ごみ箱が使えない場所なら送らずに知らせる）
    pub recycle_archive: bool,
    pub log_dir: &'a Path,
    pub links_path: Option<&'a Path>,
    pub save_backup_dir: Option<&'a Path>,
    pub remover: &'a Remover,
    pub seven_zip: SevenZip,
    /// アーカイブのパスワード（なければ空）
    pub password: Password,
}

/// ゲームフォルダに置くもの
struct Place<'a> {
    /// 落としたアーカイブか、展開したフォルダ
    source: &'a str,
    is_archive: bool,
    /// 置く先のフォルダ
    dir: &'a str,
    seven_zip: &'a SevenZip,
    password: &'a str,
    /// ゲームが見つからなかったときの文
    no_game: &'a str,
}

/// アーカイブは dir の中の作業用のフォルダに展開してから、フォルダはそのまま、dir の「name が返す名前」に移す。戻り値は置いた場所。
/// name には、中身のあるフォルダ（展開したものの、ゲームのある所）を渡す。失敗した・やめたときは、何も置かない
fn place(p: &Place, name: &dyn Fn(&str) -> String, prog: &mut Prog) -> Result<String, JobError> {
    let exists = |n: &str| JobError::User(format!("同じ名前のものがもうあります: {n}"));
    if !p.is_archive {
        let new_name = name(p.source);
        let new = join(p.dir, &new_name);
        // もうその名前でそこにあるなら、それを使う
        if ci_eq(p.source, &new) {
            return Ok(new);
        }
        if Path::new(&new).exists() {
            return Err(exists(&new_name));
        }
        prog.say("フォルダを移しています…");
        sys::move_no_replace(Path::new(p.source), Path::new(&new)).map_err(|e| {
            JobError::User(format!(
                "展開したフォルダを移せませんでした（{}）。そのフォルダを開いているアプリを閉じてください。",
                fsx::error_text(&e)
            ))
        })?;
        return Ok(new);
    }
    let tmp = join(p.dir, &format!("{TEMP_PREFIX}{}", Local::now().format("%Y%m%d-%H%M%S-%3f")));
    prog.say("展開しています…");
    expand_archive(p.source, &tmp, prog, p.seven_zip, p.password)?;
    let placed = (|| {
        let content = content_root(&tmp);
        if !has_game(&content) {
            return Err(JobError::User(p.no_game.into()));
        }
        if prog.cancelled() {
            return Err(JobError::Cancelled);
        }
        let new_name = name(&content);
        let new = join(p.dir, &new_name);
        if Path::new(&new).exists() {
            return Err(exists(&new_name));
        }
        sys::move_no_replace(Path::new(&content), Path::new(&new)).map_err(|e| JobError::User(fsx::error_text(&e)))?;
        Ok(new)
    })();
    remove_temp(&tmp);
    placed
}

/// 落としたアーカイブを（分割した rar なら、続きも全部）ごみ箱へ送る。戻り値: 送ったファイルと、送れなかったときの知らせ。
/// 1 つでも送れなければ、そこで止める（取り消したのに、残りの数だけ聞き返さないように）
fn recycle_archive(archive: &str, remover: &Remover) -> (Vec<String>, Option<String>) {
    let files = archive_files(archive);
    let mut done = Vec::new();
    for f in &files {
        if let Err(e) = remover(f, true, true) {
            let note = if done.is_empty() {
                format!("落としたアーカイブをごみ箱へ送れませんでした（{e}）。")
            } else {
                format!(
                    "分割したアーカイブ {} 個のうち、{} から後ろをごみ箱へ送れませんでした（{e}）。残りは手で消してください。",
                    files.len(),
                    leaf(f)
                )
            };
            return (done, Some(note));
        }
        done.push(f.clone());
    }
    (done, None)
}

/// 取り込む。新しい版を置く前の失敗・やめたときは、古い版に触らずに Err。置いたあとの失敗（古い版を消せないなど）は notes で知らせる
pub fn invoke_import(plan: &ImportPlan, o: &ImportOptions, ctx: Option<&JobCtx>) -> Result<ImportResult, JobError> {
    let (old, new) = (plan.old_path.as_str(), plan.new_path.as_str());
    let mut prog = Prog { ctx, done: 0, total: 0 };
    let mut out = ImportResult {
        new_path: new.to_string(),
        old_path: old.to_string(),
        ..Default::default()
    };

    // ---- 始める前に確かめ直す ----
    if !Path::new(old).exists() {
        return Err(JobError::User("古い版が見つかりません。".into()));
    }
    let in_place = !plan.source_is_archive && ci_eq(&plan.source, new);
    if !in_place && Path::new(new).exists() {
        return Err(JobError::User(format!("同じ名前のものがもうあります: {}", plan.new_name)));
    }
    if !Path::new(&plan.source).exists() {
        return Err(JobError::User(format!("見つかりません: {}", plan.source)));
    }
    if o.recycle_old && !plan.old_can_recycle && !o.hard_ok {
        return Err(JobError::User(
            "古い版はごみ箱が使えない場所（USB メモリやネットワークのドライブなど）にあり、消すと元に戻せません。消してよいか確かめてから、もう一度押してください。".into(),
        ));
    }

    // 古い版を消す記録とセーブの退避を書けないなら、新しい版を置く前に止まる
    if o.recycle_old {
        let backup = o.save_backup_dir.filter(|_| plan.old_saves.is_some());
        for dir in [Some(o.log_dir), backup].into_iter().flatten() {
            fsx::check_can_write(dir).map_err(|e| {
                JobError::User(format!(
                    "記録やセーブの退避を書けないので、始めませんでした（{}）。このフォルダに書けるか確かめてください: {}",
                    fsx::error_text(&e),
                    dir.display()
                ))
            })?;
        }
    }

    // ---- 1. 新しい版を古い版の横に置く ----
    place(
        &Place {
            source: &plan.source,
            is_archive: plan.source_is_archive,
            dir: &parent(old),
            seven_zip: &o.seven_zip,
            password: o.password.as_str(),
            no_game: "アーカイブの中にゲームが見つかりませんでした（.exe・www などがありません）。パッチだけのアーカイブかもしれません。古い版はそのままです。",
        },
        &|_| plan.new_name.clone(),
        &mut prog,
    )?;
    // ここから先は「やめる」を見ない（新しい版はもう置いたので、終わりまで進める）

    // ---- 2. セーブと古い版 ----
    if o.recycle_old {
        prog.say("古い版のセーブを退避して、古い版を消しています…");
        let keep = DedupeItem::new(new, false);
        let mut del = DedupeItem::new(old, plan.old_is_archive);
        del.delete = true;
        del.can_recycle = plan.old_can_recycle;
        del.size = if plan.old_is_archive {
            fs::metadata(old).map_or(-1, |m| m.len() as i64)
        } else {
            dedupe::scan_of(old).size as i64
        };
        let group = DedupeGroup {
            key: plan.new_name.clone(),
            items: vec![keep, del],
            ..Default::default()
        };
        let not_removed =
            |why: &str| format!("古い版を消せませんでした（{why}）。新しい版は置いてあります。古い版は「重なった作品」で消せます。");
        match dedupe::dedupe_delete(&[group], o.log_dir, o.links_path, o.remover, "copy", o.save_backup_dir) {
            Ok(r) => {
                out.old_removed = r.done >= 1;
                out.saves_backed_up = r.saves_backed_up;
                out.saves_copied = r.saves_copied;
                out.save_backup_dir = r.save_backup_dir;
                out.log = r.log;
                out.notes.extend(r.notes);
                out.notes.extend(r.failed.iter().map(|(_, why)| not_removed(why)));
            }
            // 新しい版はもう置いたので、ここで失敗にしない（失敗にすると、一覧と目録が古い版のままになる）
            Err(e) => out
                .notes
                .push(not_removed(&format!("消す前の記録を書けません：{}", fsx::error_text(&e)))),
        }
    } else if !plan.old_is_archive {
        let scan = dedupe::scan_of(old);
        if let Some(place) = &scan.unreadable {
            out.notes.push(format!(
                "古い版に開けない場所（{place}）があります。そこにセーブがあれば写していません。古い版に残っています。"
            ));
        }
        let saves = dedupe::save_info(&scan);
        if saves.as_ref().is_some_and(|s| s.too_big) {
            out.notes
                .push("古い版のセーブらしいものが 1 GB を超える（か多すぎる）ので、写していません。".into());
        } else if saves.is_some() && dedupe::saves_of(new).is_some() {
            out.notes.push(
                "新しい版にもうセーブがあるので、古い版のセーブは写していません（混ぜると、片方のセーブが見えなくなることがあるため）。古い版は残してあります。".into(),
            );
        } else if let Some(saves) = saves {
            prog.say("セーブを写しています…");
            let rels = dedupe::save_target_rels(old, &saves.files, new);
            match dedupe::copy_save_files(old, &saves.files, new, Some(&rels)) {
                Ok((c, _)) => out.saves_copied = c,
                Err(e) => out.notes.push(format!("セーブを写せませんでした（{e}）。古い版に残っています。")),
            }
        }
    }

    // ---- 3. 落としたアーカイブ ----
    if o.recycle_archive && plan.source_is_archive && Path::new(&plan.source).exists() {
        if o.recycle_old && !out.old_removed {
            out.notes.push("古い版を消せなかったので、落としたアーカイブは残しました。".into());
        } else if !plan.source_can_recycle {
            out.notes
                .push("落としたアーカイブはごみ箱が使えない場所にあるので、残しました。".into());
        } else {
            let (files, note) = recycle_archive(&plan.source, o.remover);
            out.archive_removed = note.is_none();
            out.archive_files_removed = files;
            out.notes.extend(note);
        }
    }
    out.old_recycled = out.old_removed && plan.old_can_recycle;
    Ok(out)
}

// ---------- 操作 ----------

/// 取り込むもの：作品（code か path）と、新しい版（source：アーカイブか展開したフォルダ）と、フォルダ名に入れる版
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewVersion {
    /// 「更新」の一覧の作品（path があれば使わない）
    pub code: String,
    /// ライブラリの作品の場所（番号のない作品や、AS で調べていない作品も選べる）
    pub path: String,
    pub source: String,
    pub version: String,
}

/// 取り込む相手の作品を、ライブラリの目録（path）か、「更新」の一覧（code）から探す
fn owned_of(app: &App, nv: &NewVersion) -> Result<OwnedWork, ApiError> {
    if !nv.path.is_empty() {
        let path = nv.path.trim_end_matches(SEP);
        return library::read_catalog(&app.paths.library)?
            .items
            .into_iter()
            .find(|i| ci_eq(i.path.trim_end_matches(SEP), path))
            .map(|i| OwnedWork {
                code: i.code,
                path: i.path,
                name: i.name,
                version: i.version,
                version_from: String::new(),
            })
            .ok_or_else(|| ApiError::User("その作品はライブラリにありません。「集め直す」を押してください。".into()));
    }
    updates::read_now(app)?
        .owned
        .into_iter()
        .find(|o| ci_eq(&o.code, &nv.code))
        .ok_or_else(|| ApiError::User("その作品が見つかりません。「AS で更新を調べる」をやり直してください。".into()))
}

/// 取り込みの計画（持っている作品を探してから）
fn new_version_plan(app: &App, nv: &NewVersion, saves_of: impl FnOnce(&str) -> Option<SaveInfo>) -> Result<ImportPlan, ApiError> {
    let o = owned_of(app, nv)?;
    let s = settings::current(app)?;
    let plan = import_plan_with(&o, &nv.source, &nv.version, &s.game_dirs, saves_of).map_err(ApiError::User)?;
    app.assert_not_playing(std::slice::from_ref(&plan.old_path), "取り込んでください")?;
    Ok(plan)
}

/// 取り込みの下見（POST /api/updates/new-version/preview の中身）
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewVersionPreview {
    pub old_name: String,
    pub old_is_archive: bool,
    pub new_name: String,
    pub source_name: String,
    pub source_is_archive: bool,
    pub old_can_recycle: bool,
    pub source_can_recycle: bool,
    /// アーカイブのファイルの数（分割した rar なら全部。フォルダなら 0）
    pub source_files: usize,
    /// 古い版のセーブ（なければ None）
    pub old_saves: Option<OldSaves>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OldSaves {
    pub count: i64,
    pub latest: String,
    /// 多すぎて写さない
    pub too_big: bool,
}

/// 下見で数えた古い版のセーブ（フォルダ・数えたとき・数）。版を 1 文字打つたびに下見するので、少しの間だけ使い回す
pub type PreviewSaves = Option<(String, Instant, Option<SaveInfo>)>;
const PREVIEW_SAVES_FOR: Duration = Duration::from_secs(60);

/// 下見のためのセーブの数（取り込むときは使わず、数え直す）
fn preview_saves(app: &App, old: &str) -> Option<SaveInfo> {
    let mut last = app.preview_saves.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((path, at, saves)) = &*last
        && ci_eq(path, old)
        && at.elapsed() < PREVIEW_SAVES_FOR
    {
        return saves.clone();
    }
    let saves = dedupe::saves_of(old);
    *last = Some((old.to_string(), Instant::now(), saves.clone()));
    saves
}

/// 新しい版を取り込んだら何が起きるか（何も変えない）
pub fn preview_new_version(app: &App, nv: &NewVersion) -> Result<NewVersionPreview, ApiError> {
    let p = new_version_plan(app, nv, |old| preview_saves(app, old))?;
    Ok(NewVersionPreview {
        old_name: leaf(&p.old_path).to_string(),
        old_is_archive: p.old_is_archive,
        new_name: p.new_name.clone(),
        source_name: leaf(&p.source).to_string(),
        source_is_archive: p.source_is_archive,
        old_can_recycle: p.old_can_recycle,
        source_can_recycle: p.source_can_recycle,
        source_files: if p.source_is_archive { archive_files(&p.source).len() } else { 0 },
        old_saves: p.old_saves.as_ref().map(|s| OldSaves {
            count: s.count as i64,
            latest: s.latest_text(),
            too_big: s.too_big,
        }),
    })
}

/// アーカイブのパスワード。展開に使うだけで、保存も記録もしない（{:?} でも出さない）
#[derive(Clone, PartialEq, Default)]
pub struct Password(String);

impl Password {
    /// 貼り付けたときに付いた前後の空白は除く
    pub fn new(text: &str) -> Password {
        Password(text.trim().to_string())
    }
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "Password(なし)" } else { "Password(…)" })
    }
}

/// 取り込むときの扱い
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportChoice {
    /// 古い版をごみ箱へ送る（偽なら残す）
    pub recycle_old: bool,
    /// うまくいったら、落としたアーカイブをごみ箱へ送る
    pub recycle_archive: bool,
    /// ごみ箱が使えない場所の古い版を、元に戻せない形で消してよい
    pub hard: bool,
    pub password: Password,
}

/// 裏の処理から後始末に渡すもの
struct ImportOutput {
    result: ImportResult,
    code: String,
    new_name: String,
    source: String,
    old_mode: String,
}

/// 新しい版を取り込んだ結果（裏の処理 new-version の結果）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub new_name: String,
    pub new_path: String,
    pub old_removed: bool,
    /// ごみ箱へ送った
    pub old_recycled: bool,
    /// 古い版のしかた（recycle・keep）
    pub old_mode: String,
    pub saves_backed_up: usize,
    pub saves_copied: usize,
    pub save_backup_dir: String,
    pub archive_removed: bool,
    pub notes: Vec<String>,
}

impl JobResult for Imported {}

/// 新しい版を取り込む裏の処理を始める。答えは処理の id（結果は Imported）
pub fn start_new_version(app: &App, nv: &NewVersion, choice: ImportChoice) -> Result<JobId<Imported>, ApiError> {
    if app.jobs.is_busy() {
        return Err(ApiError::User(BUSY.into()));
    }
    let plan = new_version_plan(app, nv, dedupe::saves_of)?;
    let hard = choice.hard;
    let old_mode = if choice.recycle_old { "recycle" } else { "keep" }.to_string();
    let log_dir = app.paths.rename_logs.clone();
    let links = app.paths.links.clone();
    let backups = app.paths.save_backups.clone();
    let no_recycle = app.args.no_recycle;
    app.jobs
        .start_for(
            "new-version",
            Box::new(move |ctx| {
                let remover: &Remover = if no_recycle {
                    &dedupe::no_recycle_remove
                } else {
                    &dedupe::default_remove
                };
                let opts = ImportOptions {
                    recycle_old: choice.recycle_old,
                    hard_ok: hard,
                    recycle_archive: choice.recycle_archive,
                    log_dir: &log_dir,
                    links_path: Some(&links),
                    save_backup_dir: Some(&backups),
                    remover,
                    seven_zip: SevenZip::Auto,
                    password: choice.password,
                };
                let result = invoke_import(&plan, &opts, Some(ctx))?;
                ctx.keep(ImportOutput {
                    result,
                    code: plan.code.clone(),
                    new_name: plan.new_name.clone(),
                    source: plan.source.clone(),
                    old_mode,
                });
                Ok(Value::Null)
            }),
        )
        .map_err(ApiError::User)
}

fn finish_new_version(app: &App, _: Value, payload: Option<Payload>) -> Result<Value, ApiError> {
    let out = payload
        .and_then(|p| p.0.downcast::<ImportOutput>().ok())
        .ok_or_else(|| ApiError::Bug("取り込みの結果がありません".into()))?;
    let r = &out.result;
    let mut notes = r.notes.clone();
    // 更新の一覧とライブラリの行は新しい版へ移す（印・メモ・遊んだ時間はそのまま）。ごみ箱へ送ったアーカイブが目録にあれば外す
    let removed: Vec<(String, String)> = r.archive_files_removed.iter().map(|f| (f.clone(), r.new_path.clone())).collect();
    notes.extend(after_folder_changes(
        app,
        &FolderChanges {
            moves: &[(r.old_path.clone(), r.new_path.clone())],
            removed: &removed,
            rescan: std::slice::from_ref(&r.new_path),
            also: Some(&|st| st.logs.retain(|(k, _)| !ci_eq(k, &out.code))),
        },
    ));
    crate::arrivals::mark_done(app, &out.source);
    Ok(Imported {
        new_name: out.new_name,
        new_path: r.new_path.clone(),
        old_removed: r.old_removed,
        old_recycled: r.old_recycled,
        old_mode: out.old_mode,
        saves_backed_up: r.saves_backed_up,
        saves_copied: r.saves_copied,
        save_backup_dir: r.save_backup_dir.clone(),
        archive_removed: r.archive_removed,
        notes,
    }
    .into_value())
}

pub fn register_finishers(app: &mut App) {
    app.finisher("new-version", finish_new_version);
    new_work::register_finishers(app);
    patch::register_finishers(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;
    use std::io::Write;
    use std::path::PathBuf;

    pub(super) fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    pub(super) fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    /// zip を作る（名前は UTF-8。/ で終わるものはフォルダ）
    pub(super) fn make_zip(path: &Path, files: &[(&str, &str)]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let opt = zip::write::SimpleFileOptions::default();
        for (name, text) in files {
            if name.ends_with('/') {
                z.add_directory(*name, opt).unwrap();
            } else {
                z.start_file(*name, opt).unwrap();
                z.write_all(text.as_bytes()).unwrap();
            }
        }
        z.finish().unwrap();
    }

    /// dir の中のファイル（相対パス=中身）を並べたもの
    pub(super) fn listing(dir: &Path) -> Vec<String> {
        fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
            let Ok(rd) = fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
                if p.is_dir() {
                    out.push(format!("{rel}\\"));
                    walk(base, &p, out);
                } else {
                    out.push(format!("{rel}={}", fs::read_to_string(&p).unwrap_or_default()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    pub(super) fn user_err(r: Result<(), JobError>) -> String {
        match r {
            Err(JobError::User(m)) => m,
            other => panic!("利用者向けの失敗ではありません: {other:?}"),
        }
    }

    #[test]
    fn content_roots() {
        let d = temp_dir("import-root");
        put(&d, "a\\作品\\Game.exe", "x");
        put(&d, "b\\__MACOSX\\x", "x");
        put(&d, "b\\Thumbs.db", "x");
        put(&d, "b\\作品\\Game.exe", "x");
        put(&d, "c\\x\\y\\z\\w\\Game.exe", "x");
        put(&d, "e\\readme.txt", "x");
        put(&d, "e\\作品\\Game.exe", "x");
        put(&d, "f\\作品\\www\\index.html", "x");
        assert_eq!(content_root(&s(&d.join("a"))), s(&d.join("a\\作品")));
        assert_eq!(content_root(&s(&d.join("b"))), s(&d.join("b\\作品")));
        assert_eq!(content_root(&s(&d.join("c"))), s(&d.join("c\\x\\y\\z")));
        assert_eq!(content_root(&s(&d.join("e"))), s(&d.join("e")));
        assert_eq!(content_root(&s(&d.join("f"))), s(&d.join("f\\作品")));
        assert!(has_game(&s(&d.join("e"))));
        assert!(!has_game(&s(&d.join("c"))));
        assert!(same_or_under("C:\\A\\b\\", "c:\\a"));
        assert!(!same_or_under("C:\\Ab", "C:\\A"));
        assert_eq!(path_root("C:\\x\\y"), "C:\\");
        let _ = fs::remove_dir_all(&d);
    }

    /// 持っている作品 1 つ（セーブあり）とゲームフォルダ
    fn setup(name: &str) -> (PathBuf, PathBuf, OwnedWork, Vec<String>) {
        // 選んだものは長い名前に直るので、古い版も長い名前にしておく（短い名前のままだと「古い版の中」と見分けられない。PowerShell 版も同じ）
        let d = crate::testutil::long_temp_dir(name);
        let games = d.join("Games");
        let old = games.join("RJ01000080 かくうのげーむ v1.00");
        put(&old, "Game.exe", "old");
        put(&old, "www\\save\\file1.rpgsave", "old-save");
        let o = OwnedWork {
            code: "RJ01000080".into(),
            path: s(&old),
            name: "RJ01000080 かくうのげーむ v1.00".into(),
            version: "1.00".into(),
            version_from: String::new(),
        };
        (d.clone(), games.clone(), o, vec![s(&games)])
    }

    fn opts<'a>(d: &'a Path, recycle_old: bool, recycle_archive: bool, links: &'a Path) -> ImportOptions<'a> {
        ImportOptions {
            recycle_old,
            hard_ok: false,
            recycle_archive,
            log_dir: d,
            links_path: Some(links),
            save_backup_dir: Some(d),
            remover: &dedupe::no_recycle_remove,
            seven_zip: SevenZip::Use(None),
            password: Password::default(),
        }
    }

    #[test]
    fn plan_checks() {
        let (d, games, o, dirs) = setup("import-plan");
        let zip = d.join("dl\\RJ01000080 v1.10.zip");
        make_zip(&zip, &[("x/Game.exe", "n")]);
        let p = import_plan(&o, &format!("  {}  ", s(&zip)), "v1.10", &dirs).unwrap();
        assert_eq!(p.new_name, "RJ01000080 かくうのげーむ v1.10");
        assert_eq!(p.new_path, s(&games.join("RJ01000080 かくうのげーむ v1.10")));
        assert!(p.source_is_archive && !p.old_is_archive);
        assert_eq!(p.old_saves.as_ref().map(|x| x.count), Some(1));
        let err = |src: &str, ver: &str| import_plan(&o, src, ver, &dirs).unwrap_err();
        assert!(err(&s(&zip), "あ").contains("読めない形"));
        assert!(err(&s(&zip), "").starts_with("新しい版を入れてください"));
        assert!(err(&s(&zip), "v1.00").starts_with("古い版と同じ名前"));
        assert!(err("", "1.1").starts_with("取り込むアーカイブか"));
        assert!(err(&s(&d.join("nai.zip")), "1.1").starts_with("見つかりません"));
        assert!(err(&o.path, "1.1").starts_with("古い版のフォルダ"));
        assert!(err(&s(&games), "1.1").starts_with("古い版のフォルダ"));
        put(&d, "dl\\nogame\\readme.txt", "x");
        assert!(err(&s(&d.join("dl\\nogame")), "1.1").contains("ゲームが見つかりません"));
        put(&games, "RJ01000080 かくうのげーむ v1.20\\Game.exe", "x");
        assert!(err(&s(&zip), "1.20").starts_with("同じ名前のものがもうあります"));
        // もう新しい名前で横にある展開したフォルダは、それを使う
        let p = import_plan(&o, &s(&games.join("RJ01000080 かくうのげーむ v1.20")), "1.20", &dirs).unwrap();
        assert!(!p.source_is_archive);
        // ゲームフォルダの外の古い版
        assert!(
            import_plan(&o, &s(&zip), "1.1", &[s(&d.join("other"))])
                .unwrap_err()
                .contains("ゲームフォルダの中にない")
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn import_archive_recycle_old() {
        let (d, games, o, dirs) = setup("import-archive");
        let zip = d.join("dl\\RJ01000080 v1.10.zip");
        make_zip(&zip, &[("かくうのげーむ/Game.exe", "new"), ("かくうのげーむ/www/img.png", "p")]);
        let links = d.join("links.json");
        let plan = import_plan(&o, &s(&zip), "v1.10", &dirs).unwrap();
        let r = invoke_import(&plan, &opts(&d, true, true, &links), None).unwrap();
        assert!(r.old_removed, "{:?}", r.notes);
        assert_eq!((r.saves_backed_up, r.saves_copied), (1, 1));
        let new = games.join("RJ01000080 かくうのげーむ v1.10");
        assert_eq!(fs::read_to_string(new.join("Game.exe")).unwrap(), "new");
        assert_eq!(fs::read_to_string(new.join("www\\save\\file1.rpgsave")).unwrap(), "old-save");
        assert!(!Path::new(&o.path).exists());
        assert!(r.archive_removed && !zip.exists());
        assert!(!r.log.is_empty() && !r.save_backup_dir.is_empty());
        let left: Vec<_> = fs::read_dir(&games)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(TEMP_PREFIX))
            .collect();
        assert!(left.is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    /// 分割した rar は、うまくいったら全部ごみ箱へ送る（展開には 7-Zip か NanaZip が要るので、なければ何もしない）
    #[test]
    fn import_split_rar_recycles_every_volume() {
        let (d, games, o, dirs) = setup("import-split-recycle");
        let dl = d.join("dl");
        fs::create_dir_all(&dl).unwrap();
        let (one, two, _) = expand::tests::make_rars();
        let (first, second, other) = (
            dl.join("新しい版.part1.rar"),
            dl.join("新しい版.part2.rar"),
            dl.join("別の作品.part2.rar"),
        );
        fs::write(&first, one).unwrap();
        for p in [&second, &other] {
            fs::write(p, &two).unwrap();
        }
        let links = d.join("links.json");
        let plan = import_plan(&o, &s(&first), "1.10", &dirs).unwrap();
        let mut op = opts(&d, false, true, &links);
        // 7-Zip がなければ断り、アーカイブには触らない
        assert!(user_err(invoke_import(&plan, &op, None).map(|_| ())).contains("7-Zip か NanaZip"));
        assert!(first.exists() && second.exists());
        op.seven_zip = SevenZip::Auto;
        if !expand::has_seven_zip() {
            return;
        }
        let r = invoke_import(&plan, &op, None).unwrap();
        assert!(r.archive_removed && r.notes.is_empty(), "{:?}", r.notes);
        assert_eq!(r.archive_files_removed, [s(&first), s(&second)]);
        assert!(!first.exists() && !second.exists() && other.exists());
        assert!(games.join("RJ01000080 かくうのげーむ v1.10").join("Game.exe").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// 途中で送れなくなったら、そこで止めて知らせる
    #[test]
    fn recycling_stops_at_the_first_failure() {
        let d = temp_dir("import-recycle-fail");
        let (one, two, _) = expand::tests::make_rars();
        let names = ["a.part1.rar", "a.part2.rar", "a.part3.rar"];
        for (n, b) in names.iter().zip([&one, &one, &two]) {
            fs::write(d.join(n), b).unwrap();
        }
        let first = s(&d.join(names[0]));
        let refuse = |bad: &'static str| {
            move |p: &str, _: bool, _: bool| {
                if p.ends_with(bad) {
                    Err("使用中".to_string())
                } else {
                    fs::remove_file(p).map_err(|e| e.to_string())
                }
            }
        };
        let (done, note) = recycle_archive(&first, &refuse("part1.rar"));
        assert!(done.is_empty() && note.unwrap().starts_with("落としたアーカイブをごみ箱へ送れませんでした（使用中）"));
        assert!(names.iter().all(|n| d.join(n).exists()));
        let (done, note) = recycle_archive(&first, &refuse("part2.rar"));
        assert_eq!(done, [first]);
        let note = note.unwrap();
        assert!(note.contains("3 個のうち、a.part2.rar から後ろ"), "{note}");
        assert!(!d.join(names[0]).exists() && d.join(names[2]).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn import_folder_keep_old() {
        let (d, games, o, dirs) = setup("import-folder");
        let folder = d.join("dl\\展開した");
        put(&folder, "Game.exe", "new");
        let links = d.join("links.json");
        let plan = import_plan(&o, &s(&folder), "1.10", &dirs).unwrap();
        let r = invoke_import(&plan, &opts(&d, false, true, &links), None).unwrap();
        assert!(!r.old_removed && !r.archive_removed);
        assert_eq!(r.saves_copied, 1);
        assert!(Path::new(&o.path).exists() && !folder.exists());
        let new = games.join("RJ01000080 かくうのげーむ v1.10");
        assert_eq!(fs::read_to_string(new.join("www\\save\\file1.rpgsave")).unwrap(), "old-save");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn import_without_game_leaves_old() {
        let (d, games, o, dirs) = setup("import-nogame");
        let zip = d.join("dl\\patch.zip");
        make_zip(&zip, &[("patch/readme.txt", "x")]);
        let links = d.join("links.json");
        let plan = import_plan(&o, &s(&zip), "1.20", &dirs).unwrap();
        let e = user_err(invoke_import(&plan, &opts(&d, true, false, &links), None).map(|_| ()));
        assert!(e.contains("ゲームが見つかりません"));
        assert!(Path::new(&o.path).join("www\\save\\file1.rpgsave").exists());
        let names: Vec<String> = fs::read_dir(&games)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["RJ01000080 かくうのげーむ v1.00"]);
        // ごみ箱が使えない古い版は、確かめの印がなければ何もしない
        let mut p2 = plan.clone();
        p2.old_can_recycle = false;
        let e = user_err(invoke_import(&p2, &opts(&d, true, false, &links), None).map(|_| ()));
        assert!(e.contains("元に戻せません"));
        let _ = fs::remove_dir_all(&d);
    }
}
