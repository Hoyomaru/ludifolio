// 遊んでいる作品（owned-library.ps1 の「5. 遊んだ時間」から、時間の記録を外したもの）。ライブラリの「起動」で起動したゲームが
// 終わるまでを見張り、その作品のフォルダを消す・名前を変えるなどの操作を断る
// （サーバーの輪の中で PlayPollSeconds ごとに確かめる）。「遊んでいる」とみなすのは、次のどれかが動いている間:
//   ・起動したプロセス
//   ・起動から 60 秒以内に生まれたその子・孫（Game.exe → nw.exe のように、ランチャーがすぐ終わるゲーム）
//   ・作品のフォルダの中の exe（親が分からなくても）
// 60 秒を過ぎて生まれたフォルダの外の子（ゲームから開いたブラウザなど）は数えない。番号の使い回しは、作られた時刻で見分ける。
// ほかから起動したゲーム（Playnite・エクスプローラーなど）は、作品のフォルダの中の exe が動いているかで見つける（works_running）

use crate::pathsep::SEP;
use crate::rename::strip_prefix_ci;
use crate::title::ci_key;
use chrono::{DateTime, Local, TimeDelta};
use platform::sys::ProcInfo;
use std::collections::{HashMap, HashSet};

/// 起動からこの秒数までに生まれた子・孫を追う
pub const HANDOFF_SECONDS: i64 = 60;
/// 続けてこの回数見つからなければ終わり
pub const END_MISSES: u32 = 2;

/// 追っているプロセス
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub created: Option<DateTime<Local>>,
    /// この時刻までに生まれた子を追う
    pub until: DateTime<Local>,
}

/// 遊んでいる 1 作品
#[derive(Debug, Clone)]
pub struct PlaySession {
    /// 作品のフォルダ（末尾の \ は外す）
    pub path: String,
    pub misses: u32,
    pub known: HashMap<u32, Known>,
}

/// 作品のフォルダ（folder_key）→ 遊んでいるもの。同じ番号のフォルダが 2 つあっても、起動したほうだけを見張る
pub type Sessions = HashMap<String, PlaySession>;

/// 見張りの鍵：作品のフォルダ（末尾の \ を外し、大文字小文字をそろえる）
pub fn folder_key(path: &str) -> String {
    ci_key(path.trim_end_matches(SEP))
}

/// 作られた時刻が同じか（どちらか分からなければ同じとみなす。取り方で 1 秒未満ずれることがある）
fn same_created(a: Option<DateTime<Local>>, b: Option<DateTime<Local>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).num_milliseconds().abs() < 1000,
        _ => true,
    }
}

/// 起動したものを見張り始める。同じフォルダを見張っている途中なら、そのプロセスも見る。
/// process_id が 0（起動したプロセスが分からない）なら、作品のフォルダの中の exe だけで見る
pub fn add_session(s: &mut Sessions, path: &str, process_id: u32, created: Option<DateTime<Local>>, now: DateTime<Local>) {
    let ses = s.entry(folder_key(path)).or_insert_with(|| PlaySession {
        path: path.trim_end_matches(SEP).to_string(),
        misses: 0,
        known: HashMap::new(),
    });
    if process_id != 0 {
        ses.known.insert(
            process_id,
            Known {
                created,
                until: now + TimeDelta::seconds(HANDOFF_SECONDS),
            },
        );
    }
}

/// 遊んでいるか。起動から 60 秒以内に生まれた子・孫を known に足していく
pub fn is_alive(ses: &mut PlaySession, procs: &[ProcInfo]) -> bool {
    let mut added = true;
    while added {
        added = false;
        for p in procs {
            if ses.known.contains_key(&p.id) {
                continue;
            }
            let Some(parent) = ses.known.get(&p.parent_id) else { continue };
            let Some(created) = p.created else { continue };
            // 親より前に作られた（番号の使い回し）
            if parent.created.is_some_and(|pc| created < pc - TimeDelta::seconds(1)) {
                continue;
            }
            if created > parent.until {
                continue;
            }
            let until = parent.until;
            ses.known.insert(
                p.id,
                Known {
                    created: Some(created),
                    until,
                },
            );
            added = true;
        }
    }
    let prefix = format!("{}{SEP}", ses.path);
    procs.iter().any(|p| {
        ses.known.get(&p.id).is_some_and(|k| same_created(k.created, p.created))
            || (!p.path.is_empty() && strip_prefix_ci(&p.path, &prefix).is_some())
    })
}

/// PlayPollSeconds ごとに呼ぶ。続けて 2 回見つからなければ終わり。戻り値: 終わったもの（sessions から外す）
pub fn update_sessions(s: &mut Sessions, procs: &[ProcInfo]) -> Vec<PlaySession> {
    let mut ended = Vec::new();
    let keys: Vec<String> = s.keys().cloned().collect();
    for key in keys {
        let Some(ses) = s.get_mut(&key) else { continue };
        if is_alive(ses, procs) {
            ses.misses = 0;
        } else {
            ses.misses += 1;
            if ses.misses >= END_MISSES
                && let Some(done) = s.remove(&key)
            {
                ended.push(done);
            }
        }
    }
    ended
}

/// works（作品のフォルダ）のうち、中の exe が動いているもの。だれが起動したかは問わない
pub fn works_running(works: &[String], procs: &[ProcInfo]) -> Vec<String> {
    // 作品もプロセスも多いので、exe の場所から上へたどって探す（総当たりにしない）
    let mut running = HashSet::new();
    for p in procs {
        let path = ci_key(&p.path);
        let mut dir = path.as_str();
        while let Some(i) = dir.rfind(SEP) {
            dir = &dir[..i];
            running.insert(dir.to_string());
        }
    }
    works
        .iter()
        .filter(|w| !w.trim_end_matches(SEP).is_empty() && running.contains(&folder_key(w)))
        .cloned()
        .collect()
}

/// 遊んでいる途中なので断る文。what は「〜してください」の部分
pub fn playing_text(path: &str, what: &str) -> String {
    let leaf = path.trim_end_matches(SEP).rsplit(SEP).next().unwrap_or(path);
    format!("「{leaf}」を遊んでいる途中です。ゲームを終えてから{what}。")
}

/// 遊んでいる作品のフォルダ（同じか、その中か、それを含む）に触る操作を断る（owned-web-routes.ps1 の Assert-NotPlaying）。
/// what は「〜してください」の部分
pub fn assert_not_playing(s: &Sessions, paths: &[String], what: &str) -> Result<(), String> {
    use crate::rename::same_or_under;
    for ses in s.values() {
        if ses.path.is_empty() {
            continue;
        }
        for p in paths.iter().filter(|p| !p.is_empty()) {
            if same_or_under(&ses.path, p) || same_or_under(p, &ses.path) {
                return Err(playing_text(p, what));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::win;
    use chrono::TimeZone;

    fn t0() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap()
    }

    fn at(s: i64) -> DateTime<Local> {
        t0() + TimeDelta::seconds(s)
    }

    fn proc(id: u32, parent: u32, path: &str, created: i64) -> ProcInfo {
        ProcInfo {
            id,
            parent_id: parent,
            path: path.into(),
            created: Some(at(created)),
        }
    }

    const WORK: &str = r"C:\ゲーム\作品";

    fn new_sessions(pid: u32) -> Sessions {
        let mut s = Sessions::new();
        add_session(&mut s, &win(&format!("{WORK}\\")), pid, Some(at(0)), at(0));
        s
    }

    #[test]
    fn launcher_and_children() {
        let alive = |s: &Sessions| s.contains_key(&folder_key(&win(WORK)));
        // 起動したものが動いている間は続く
        let mut s = new_sessions(100);
        let launcher = proc(100, 1, r"C:\x\launcher.exe", 0);
        for _ in 0..3 {
            assert!(update_sessions(&mut s, std::slice::from_ref(&launcher)).is_empty());
        }
        assert!(alive(&s));
        // ランチャーが終わっても、60 秒以内に生まれた子・孫が動いていれば続く
        let mut s = new_sessions(100);
        let child = proc(101, 100, r"C:\x\nw.exe", 2);
        let grand = proc(102, 101, r"C:\x\nw2.exe", 4);
        update_sessions(&mut s, &[child]);
        update_sessions(&mut s, std::slice::from_ref(&grand));
        assert!(update_sessions(&mut s, std::slice::from_ref(&grand)).is_empty());
        assert!(update_sessions(&mut s, &[grand]).is_empty());
        // 作品のフォルダの中の exe（親が分からなくても）
        let mut s = new_sessions(0);
        let inside = proc(200, 9, &win(&format!("{WORK}\\Game.exe")), -100);
        update_sessions(&mut s, std::slice::from_ref(&inside));
        assert!(update_sessions(&mut s, &[inside]).is_empty());
        // 関係ないものは見ない
        let mut s = new_sessions(0);
        let other = proc(300, 9, r"C:\ほか\作品2\Game.exe", 0);
        update_sessions(&mut s, std::slice::from_ref(&other));
        assert_eq!(update_sessions(&mut s, &[other]).len(), 1);
    }

    #[test]
    fn late_children_and_reused_ids() {
        // 60 秒を過ぎて生まれたフォルダの外の子（ブラウザ）は見ない
        let mut s = new_sessions(100);
        let game = proc(100, 1, r"C:\x\game.exe", 0);
        let browser = proc(150, 100, r"C:\x\msedge.exe", 120);
        update_sessions(&mut s, &[game]);
        assert!(update_sessions(&mut s, std::slice::from_ref(&browser)).is_empty());
        assert_eq!(update_sessions(&mut s, &[browser]).len(), 1);
        // 番号の使い回し（同じ番号でも作られた時刻が違う）は別のもの。親より前に作られた子も追わない
        let mut s = new_sessions(100);
        let reused = proc(100, 1, r"C:\x\other.exe", 30);
        let old_child = proc(160, 100, r"C:\x\old.exe", -10);
        update_sessions(&mut s, &[reused.clone(), old_child.clone()]);
        assert_eq!(update_sessions(&mut s, &[reused, old_child]).len(), 1);
    }

    #[test]
    fn ends_after_two_misses() {
        let mut s = new_sessions(100);
        let g = proc(100, 1, r"C:\x\g.exe", 0);
        update_sessions(&mut s, std::slice::from_ref(&g));
        assert!(update_sessions(&mut s, &[]).is_empty());
        // 1 回見つからなくても、また見つかれば続く
        assert!(update_sessions(&mut s, std::slice::from_ref(&g)).is_empty());
        assert!(update_sessions(&mut s, &[]).is_empty());
        let ended = update_sessions(&mut s, &[]);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].path, win(WORK));
        assert!(s.is_empty());
    }

    #[test]
    fn finds_games_started_elsewhere() {
        let works = [win(r"C:\ゲーム\作品"), win(r"C:\ゲーム\作品2\"), win(r"C:\ゲーム\作品3")];
        let running = |path: &str| works_running(&works, &[proc(1, 0, &win(path), 0)]);
        // 直下でも、深い所でも、大文字小文字がちがっても見つける
        assert_eq!(running(r"C:\ゲーム\作品\Game.exe"), [works[0].clone()]);
        assert_eq!(running(r"c:\ゲーム\作品2\bin\x64\GAME.EXE"), [works[1].clone()]);
        // 名前の頭が同じだけの別の作品・作品の外・場所のわからないものは見ない
        assert_eq!(running(r"C:\ゲーム\作品20\Game.exe"), Vec::<String>::new());
        assert_eq!(running(r"C:\ゲーム\launcher.exe"), Vec::<String>::new());
        assert_eq!(works_running(&works, &[proc(1, 0, "", 0)]), Vec::<String>::new());
        assert_eq!(
            works_running(&[String::new()], &[proc(1, 0, &win(r"C:\x\a.exe"), 0)]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn not_playing_guard() {
        let s = new_sessions(0);
        assert!(assert_not_playing(&s, &[win(r"C:\ゲーム\作品2")], "消してください").is_ok());
        let e = assert_not_playing(&s, &[win(r"C:\ゲーム\作品\www")], "消してください").unwrap_err();
        assert_eq!(e, "「www」を遊んでいる途中です。ゲームを終えてから消してください。");
        assert!(assert_not_playing(&s, &[win(r"C:\ゲーム")], "x").is_err());
    }
}
