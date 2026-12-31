// Heronite に渡すライブラリの写し（data\heronite.json）の中身。読むのは Heronite の拡張機能（heronite\main.js）。
// 形を変えるときは、拡張機能も同じ PR で直す。前の拡張機能で読めなくなる変え方なら FORMAT を上げる。
// いつ書くかは crates/app の heronite にある。
// 逆向きに、拡張機能が書く Heronite の記録（data\heronite-played\。状態・遊んだ日と時間）を読む所も、ここに置く

use crate::covers::cover_key;
use crate::dedupe::compare_work_version;
use crate::library::{ItemView, game_exes};
use crate::stores;
use crate::title::{ci_eq, ci_key};
use crate::work_info::WorkInfos;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 形の番号。拡張機能は、知っている番号より大きければ読まずに知らせる
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub format: u32,
    pub games: Vec<Game>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    /// 作品の鍵（番号。なければパス）。Heronite の storeGameId にする
    pub id: String,
    pub title: String,
    pub version: String,
    /// 作品のフォルダ
    pub path: String,
    /// フォルダが今あるか（USB メモリを抜いているときなどは false）
    pub installed: bool,
    /// 起動する exe（作品のフォルダからの相対パス）。2 つ以上あれば、拡張機能が 1 つを選ぶ。Ludifolio で選んであれば、それだけ
    pub exes: Vec<String>,
    /// 表紙のファイル（data からの相対パス。なければ空）と、取った日時（変わったら Heronite の表紙も入れ替える）
    pub cover: String,
    pub cover_at: String,
    /// お店の名前（番号がわからなければ空）
    pub store: String,
    pub links: Vec<Link>,
    /// AS に新しい版がある
    pub update: bool,
    /// 日付から見て、新しい版があるかもしれない（更新の画面の「新しい版かもしれないもの」「DLsite に、もっと新しい版が出ているもの」）
    pub maybe_update: bool,
    /// 翻訳・パッチがある
    pub translated: bool,
    /// まだ数えていなければ -1
    pub size: i64,
    /// サークルかブランド。ここから kind までは、設定で「作品情報も取る」を選んだ DLsite の作品だけ（ほかは空。work_info.rs）
    pub maker: String,
    pub genres: Vec<String>,
    /// 発売日（2026-12-01 の形）
    pub released: String,
    /// 短い説明（書式のない文字）
    pub intro: String,
    /// 背景の画像のファイル（data からの相対パス）
    pub background: String,
    /// シリーズの名前
    pub series: String,
    /// 買った人の評価（100 点満点。まだなければ 0）
    pub score: u32,
    /// 年齢区分（「全年齢」「R-15」「18禁」）
    pub age: String,
    /// 作品の形式（「ロールプレイング」など）
    pub kind: String,
    /// Ludifolio で選んだ exe（書かない。exes を決めるのに使う）
    #[serde(skip)]
    pub saved_exe: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub name: String,
    pub url: String,
}

/// ライブラリの行から作る。maybe は、日付から見て新しい版があるかもしれない作品の番号（ci_key の形）。アーカイブは起動できないので出さない。exe はまだ（ディスクを見るので fill_exes で）。
/// 同じ番号のフォルダが 2 つ以上あれば、フォルダがあるもの・新しい版・あとで変わったものの順に 1 つを選ぶ（Heronite は番号ごとに 1 つ）
pub fn games(items: &[ItemView], infos: &WorkInfos, maybe: &HashSet<String>) -> Vec<Game> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut picked: Vec<&ItemView> = Vec::new();
    for it in items.iter().filter(|i| !i.is_archive) {
        match at.get(&ci_key(&it.key)) {
            Some(&i) if is_better(it, picked[i]) => picked[i] = it,
            Some(_) => {}
            None => {
                at.insert(ci_key(&it.key), picked.len());
                picked.push(it);
            }
        }
    }
    picked.into_iter().map(|it| game_of(it, infos, maybe)).collect()
}

fn is_better(a: &ItemView, b: &ItemView) -> bool {
    if a.exists != b.exists {
        return a.exists;
    }
    match compare_work_version(&a.version, &b.version) {
        Some(c) if c != 0 => c > 0,
        _ => a.modified > b.modified,
    }
}

fn game_of(it: &ItemView, infos: &WorkInfos, maybe: &HashSet<String>) -> Game {
    let mut links: Vec<Link> = Vec::new();
    let mut store = "";
    if let Some((name, url)) = stores::page_link(&it.code) {
        store = name;
        links.push(Link { name: name.into(), url });
    }
    let found = it.as_info.as_ref().filter(|a| a.found);
    if let Some(a) = found.filter(|a| a.url.starts_with("https://")) {
        links.push(Link {
            name: "AS のスレッド".into(),
            url: a.url.clone(),
        });
    }
    // 「/covers/<ファイル>?v=<日時>」の形（library_dtos）
    let (cover, cover_at) = it
        .cover
        .as_deref()
        .and_then(|c| c.strip_prefix('/'))
        .map(|c| c.split_once("?v=").unwrap_or((c, "")))
        .unwrap_or_default();
    let update = found.is_some_and(|a| a.cmp == "新しい版あり");
    let info = infos.get(&cover_key(&it.code, &it.name)).cloned().unwrap_or_default();
    Game {
        id: it.key.clone(),
        title: it.title.clone(),
        version: it.version.clone(),
        path: it.path.clone(),
        installed: it.exists,
        exes: Vec::new(),
        cover: cover.into(),
        cover_at: cover_at.into(),
        store: store.into(),
        links,
        update,
        maybe_update: !update && maybe.contains(&ci_key(&it.code)),
        translated: it.as_info.as_ref().is_some_and(|a| a.patch),
        size: it.size,
        maker: info.maker,
        genres: info.genres,
        released: info.released,
        intro: info.intro,
        background: if info.background.is_empty() {
            String::new()
        } else {
            format!("covers/{}", info.background)
        },
        series: info.series,
        score: info.score,
        age: info.age,
        kind: info.kind,
        saved_exe: it.exe.clone(),
    }
}

/// 起動する exe を調べて入れる（ライブラリの「起動」と同じ探し方）
pub fn fill_exes(games: &mut [Game]) {
    for g in games.iter_mut().filter(|g| g.installed) {
        g.exes = choose_exes(game_exes(&g.path), &g.saved_exe);
    }
}

/// Ludifolio で選んであり、今もあれば、それだけ
fn choose_exes(list: Vec<String>, saved: &str) -> Vec<String> {
    match list.iter().find(|x| !saved.is_empty() && ci_eq(x, saved)) {
        Some(x) => vec![x.clone()],
        None => list,
    }
}

// ---------- Heronite の記録 ----------

/// 読める形の番号（書くのは heronite\main.js の writeBack）
const PLAYED_FORMAT: u32 = 1;

/// Heronite の記録の、作品 1 つ
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Played {
    /// 作品の鍵（heronite.json の id）
    pub id: String,
    /// 自分で付けた状態の名前（Heronite で自由に足せる。はじめのまま・遊ぶと自動で付くものは空）
    pub status: String,
    /// 最後に遊んだ日時（2026-12-01T21:05:00 の形。まだなら空）
    pub last: String,
    /// 遊んだ時間（秒）
    pub seconds: i64,
}

/// 作品の鍵 → 記録（大文字小文字は区別しない）
#[derive(Debug, Clone, Default)]
pub struct PlayedWorks(HashMap<String, Played>);

impl PlayedWorks {
    pub fn get(&self, key: &str) -> Option<&Played> {
        self.0.get(&ci_key(key))
    }
}

/// 記録を 1 つ読む。読めない・形が新しすぎるときは None
fn read_one(path: &Path) -> Option<PlayedWorks> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct File {
        format: u32,
        games: Vec<Played>,
    }
    let f: File = serde_json::from_value(crate::settings::read_json(path).ok()?).ok()?;
    (f.format == PLAYED_FORMAT).then(|| PlayedWorks(f.games.into_iter().map(|g| (ci_key(&g.id), g)).collect()))
}

/// 記録のファイル（新しい順）。名前は、書いた時刻（1970 年からのミリ秒）.json。
/// Heronite は、裏で動いている拡張機能に上書きをさせないので、書くたびに新しいファイルが増える
fn played_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.parse().ok()?, p)))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files.into_iter().map(|(_, p)| p).collect()
}

/// いちばん新しい、読める記録。before は 4.x の Playnite のプラグインが書いたもの（Heronite の記録がまだなければ、これを使う）
pub fn read_played(dir: &Path, before: &Path) -> PlayedWorks {
    played_files(dir)
        .iter()
        .find_map(|p| read_one(p))
        .or_else(|| read_one(before))
        .unwrap_or_default()
}

/// 読める記録より古いものを消す（書いている途中かもしれない、もっと新しいものは残す）
pub fn drop_old_played(dir: &Path) {
    let files = played_files(dir);
    if files.len() < 2 {
        return;
    }
    if let Some(i) = files.iter().position(|p| read_one(p).is_some()) {
        for p in &files[i + 1..] {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::AsView;
    use crate::work_info::WorkInfo;

    fn item(key: &str, version: &str) -> ItemView {
        ItemView {
            key: key.into(),
            path: format!("/ゲーム/{key} {version}"),
            name: format!("{key} 架空の館 {version}"),
            title: "架空の館".into(),
            code: key.into(),
            version: version.into(),
            version_from: String::new(),
            is_archive: false,
            exists: true,
            size: 10,
            modified: None,
            saves: None,
            outside_saves: None,
            as_info: None,
            cover: None,
            mark: String::new(),
            memo: String::new(),
            exe: String::new(),
            playing: false,
            played: None,
        }
    }

    #[test]
    fn reads_what_the_plugin_writes() {
        // It: 拡張機能のテストが書く形と比べる見本（tests\heronite\played.json）を読める
        let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/heronite/played.json");
        let p = read_one(&sample).unwrap();
        assert_eq!(
            p.get("rj01000060"),
            Some(&Played {
                id: "RJ01000060".into(),
                status: "クリア/全部".into(),
                last: "2026-12-01T21:05:00".into(),
                seconds: 5400,
            })
        );
        let garden = p.get(r"path:C:\ゲーム\番号のない庭").unwrap();
        assert_eq!((garden.status.as_str(), garden.last.as_str(), garden.seconds), ("", "", 0));
        assert_eq!(p.get("RJ01000099"), None);
    }

    #[test]
    fn newest_readable_record_wins() {
        let t = crate::testutil::temp_dir("heronite-played");
        let (dir, before) = (t.join("heronite-played"), t.join("playnite-played.json"));
        let status = |s: &str| format!(r#"{{"format":1,"games":[{{"id":"RJ01","status":"{s}"}}]}}"#);
        let now = || read_played(&dir, &before).get("RJ01").map(|p| p.status.clone());
        // It: まだなければ、Playnite のプラグインが書いたものを使う
        assert_eq!(now(), None);
        std::fs::write(&before, status("前の記録")).unwrap();
        assert_eq!(now().as_deref(), Some("前の記録"));
        // It: 数の大きいもの（あとで書いたもの）を使う。読めないものは飛ばす
        std::fs::create_dir_all(&dir).unwrap();
        let put = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        put("999.json", &status("古い"));
        put("1000.json", &status("新しい"));
        for (name, text) in [
            ("1001.json", ""),
            ("1002.json", "{"),
            ("1003.json", "[]"),
            ("1004.json", r#"{"format":2,"games":[{"id":"RJ01"}]}"#),
            ("1005.json", r#"{"format":1,"games":5}"#),
            ("メモ.json", "{}"),
        ] {
            put(name, text);
        }
        assert_eq!(now().as_deref(), Some("新しい"));
        // It: 消すのは、読める記録より古いものだけ
        drop_old_played(&dir);
        assert!(!dir.join("999.json").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 7);
        assert_eq!(now().as_deref(), Some("新しい"));
    }

    #[test]
    fn maps_what_heronite_shows() {
        let mut it = item("RJ01000060", "1.0");
        it.cover = Some("/covers/RJ01000060.jpg?v=2026-12-01T10%3A00%3A00".into());
        it.as_info = Some(AsView {
            found: true,
            kind: String::new(),
            cmp: "新しい版あり".into(),
            latest: "1.1".into(),
            patch: true,
            url: "https://example.com/thread/1".into(),
            by_title: false,
        });
        let info = WorkInfo {
            maker: "架空サークル".into(),
            genres: vec!["探索".into()],
            released: "2026-12-01".into(),
            intro: "架空の館を歩く話".into(),
            background: "RJ01000060_bg.jpg".into(),
            series: "架空の館シリーズ".into(),
            score: 90,
            age: "全年齢".into(),
            kind: "ロールプレイング".into(),
            ..WorkInfo::default()
        };
        let infos = WorkInfos::from([("RJ01000060".to_string(), info)]);
        let maybe = HashSet::from([ci_key("RJ01000060")]);
        let g = games(std::slice::from_ref(&it), &infos, &maybe).remove(0);
        assert_eq!(
            (g.id.as_str(), g.title.as_str(), g.version.as_str()),
            ("RJ01000060", "架空の館", "1.0")
        );
        assert_eq!(
            (g.cover.as_str(), g.cover_at.as_str()),
            ("covers/RJ01000060.jpg", "2026-12-01T10%3A00%3A00")
        );
        // 版で比べて新しいとわかっていれば、「かも」は付けない
        assert!(g.installed && g.update && !g.maybe_update && g.translated);
        it.as_info = None;
        let g2 = games(std::slice::from_ref(&it), &infos, &maybe).remove(0);
        assert!(!g2.update && g2.maybe_update);
        assert_eq!(
            g.links.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            ["DLsite", "AS のスレッド"]
        );
        assert!(g.links[0].url.contains("RJ01000060"));
        assert_eq!(g.store, "DLsite");
        assert_eq!(
            (g.maker.as_str(), g.genres.as_slice(), g.released.as_str(), g.intro.as_str()),
            ("架空サークル", ["探索".to_string()].as_slice(), "2026-12-01", "架空の館を歩く話")
        );
        assert_eq!(g.background, "covers/RJ01000060_bg.jpg");
        assert_eq!(
            (g.series.as_str(), g.score, g.age.as_str(), g.kind.as_str()),
            ("架空の館シリーズ", 90, "全年齢", "ロールプレイング")
        );
        // 番号も AS の結果も表紙もないもの
        let mut it = item("path:/ゲーム/x", "");
        it.code = String::new();
        let g = games(&[it], &infos, &maybe).remove(0);
        assert!(g.links.is_empty() && g.store.is_empty() && g.cover.is_empty() && !g.update && !g.maybe_update && !g.translated);
        assert!(g.maker.is_empty() && g.genres.is_empty() && g.background.is_empty());
    }

    #[test]
    fn extension_reads_the_same_shape() {
        // It: 書く形が、拡張機能のテストが読む見本（tests\heronite\sample.json）と同じ
        let house = Game {
            id: "RJ01000060".into(),
            title: "架空の館".into(),
            version: "1.0".into(),
            path: r"C:\ゲーム\RJ01000060 架空の館 v1.0".into(),
            installed: true,
            exes: vec!["Config.exe".into(), "Game.exe".into()],
            cover: "covers/RJ01000060.jpg".into(),
            cover_at: "2026-12-01T10%3A00%3A00".into(),
            store: "DLsite".into(),
            links: vec![Link {
                name: "DLsite".into(),
                url: "https://example.com/RJ01000060".into(),
            }],
            update: true,
            maybe_update: false,
            translated: true,
            size: 1_234_567_890_123,
            maker: "架空サークル".into(),
            genres: vec!["探索".into(), "パズル".into()],
            released: "2026-12-01".into(),
            intro: "架空の館を歩く話。\n<鍵> は 3 つ & 扉は 1 つ".into(),
            background: "covers/RJ01000060_bg.jpg".into(),
            series: "架空の館シリーズ".into(),
            score: 90,
            age: "全年齢".into(),
            kind: "ロールプレイング".into(),
            saved_exe: "Game.exe".into(),
        };
        let garden = Game {
            id: r"path:c:\ゲーム\番号のない庭".into(),
            title: "番号のない庭".into(),
            path: r"C:\ゲーム\番号のない庭".into(),
            maybe_update: true,
            size: -1,
            ..Game::default()
        };
        let e = Export {
            format: FORMAT,
            games: vec![house, garden],
        };
        let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/heronite/sample.json");
        let sample = std::fs::read_to_string(sample).unwrap().replace("\r\n", "\n");
        assert_eq!(serde_json::to_string_pretty(&e).unwrap(), sample.trim_end());
    }

    #[test]
    fn one_game_for_each_number() {
        let (old, new) = (item("RJ01000060", "1.9"), item("RJ01000060", "1.10"));
        let mut gone = item("RJ01000060", "2.0");
        gone.exists = false;
        let mut zip = item("RJ01000061", "1.0");
        zip.is_archive = true;
        let other = item("RJ01000062", "");
        // 並びによらず、あるもののうち新しい版。アーカイブは出さない
        for list in [
            [old.clone(), new.clone(), gone.clone(), zip.clone(), other.clone()],
            [gone, zip, new, other, old],
        ] {
            let g = games(&list, &WorkInfos::new(), &HashSet::new());
            assert_eq!(g.len(), 2);
            assert_eq!(g.iter().find(|g| g.id == "RJ01000060").unwrap().version, "1.10");
        }
    }

    #[test]
    fn chosen_exe_comes_alone() {
        let list = || vec!["Config.exe".to_string(), "Game.exe".to_string()];
        assert_eq!(choose_exes(list(), ""), list());
        assert_eq!(choose_exes(list(), "game.EXE"), ["Game.exe"]);
        // 選んだものがもうなければ、全部
        assert_eq!(choose_exes(list(), "Old.exe"), list());
    }
}
