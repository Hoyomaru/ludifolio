// ゲームのフォルダの外（AppData）にあるセーブ。保存先はゲームエンジンごとに決まりがあるので、作品の中の手がかりから割り出す：
//   ・Unity：*_Data\app.info の会社名と作品名 → %LOCALLOW%\会社名\作品名（Unity の Application.persistentDataPath）と、
//     レジストリの PlayerPrefs（prefs.rs）
//   ・Unreal Engine：<名前>\Content\Paks → %LOCALAPPDATA%\<名前>\Saved\SaveGames
//   ・Ren'Py：game\options.rpy の config.save_directory → %APPDATA%\RenPy\<それ>。読めなければ、game\saves と同じセーブのある所
//     （Ren'Py は同じセーブを両方に書き、新しいほうを読む）
//   ・Godot：exe に pck が付いていれば %APPDATA%\Godot\app_userdata\<exe の名前>（今あるときだけ。作品名は pck の中にあり、読まない）
//   ・GameMaker：data.win があれば %LOCALAPPDATA%\<exe の名前>（今あるときだけ）
// ここは場所を割り出して読むだけ。書くのは退避したセーブを戻すとき（restore.rs）だけで、作品を消しても、ここのものは消さない

use super::prefs::{Prefs, read_prefs};
use super::saves::{SaveFile, SaveInfo, game_root, is_game_folder, save_info, scan_all, sub_dirs};
use crate::identify::{name_without_ext, read_text_any_encoding, unity_app_info};
use crate::pathsep::SEP;
use crate::rename::{join, parent};
use crate::title::{ci_eq, ci_key};
use platform::sys;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

const LOCAL_LOW: &str = "%LOCALLOW%";
const ROAMING: &str = "%APPDATA%";
const LOCAL: &str = "%LOCALAPPDATA%";
/// レジストリの HKEY_CURRENT_USER（PlayerPrefs）
pub(super) const REGISTRY: &str = "%HKCU%";

/// 退避の中で、ゲームのフォルダの外のセーブを入れるフォルダの名前か
pub fn is_user_dir_mark(name: &str) -> bool {
    [LOCAL_LOW, ROAMING, LOCAL, REGISTRY].iter().any(|m| ci_eq(m, name))
}

/// 利用者のフォルダと、レジストリの場所（分からないものは空。そこにあるセーブは見ない）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UserDirs {
    local_low: String,
    roaming: String,
    local: String,
    /// PlayerPrefs の鍵（会社名\作品名）のある所。ふだんは Software
    registry: String,
}

impl UserDirs {
    /// この PC の、今の利用者のもの
    pub fn of_user() -> UserDirs {
        let env = |k: &str| std::env::var(k).unwrap_or_default();
        let local = env("LOCALAPPDATA");
        UserDirs {
            // LocalLow の環境変数はない。いつも Local の隣にある
            local_low: if local.is_empty() {
                String::new()
            } else {
                join(&parent(&local), "LocalLow")
            },
            roaming: env("APPDATA"),
            local,
            registry: "Software".into(),
        }
    }

    /// base の中に、同じ形で置いたもの（テスト用）
    pub fn under(base: &Path) -> UserDirs {
        let d = |n: &str| base.join(n).to_string_lossy().into_owned();
        UserDirs {
            local_low: d("LocalLow"),
            roaming: d("Roaming"),
            local: d("Local"),
            registry: format!(r"Software\Ludifolio-test-{}", base.to_string_lossy().replace(['\\', '/', ':'], "_")),
        }
    }

    /// PlayerPrefs の鍵のある所（テストの後始末で消す）
    pub fn registry(&self) -> &str {
        &self.registry
    }

    /// 「%LOCALLOW%\会社名\作品名」の形を、本当の場所にする。利用者のフォルダの外を指すもの・分からないものは None
    pub fn full(&self, at: &str) -> Option<String> {
        let (mark, rest) = at.split_once(SEP)?;
        let base = [(LOCAL_LOW, &self.local_low), (ROAMING, &self.roaming), (LOCAL, &self.local)]
            .iter()
            .find(|(m, _)| ci_eq(m, mark))?
            .1;
        let odd = |p: &str| p.trim_matches(['.', ' ']).is_empty() || p.contains([':', '/', '\\']);
        (!base.is_empty() && !rest.split(SEP).any(odd)).then(|| join(base, rest))
    }
}

/// 割り出した保存先
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub engine: &'static str,
    /// 「%LOCALLOW%\会社名\作品名」の形
    pub at: String,
    /// 直下のもののうち、セーブでないもの（記録・キャッシュ）
    skip: &'static [&'static str],
    /// PlayerPrefs の鍵（Unity だけ）
    prefs_key: Option<String>,
}

impl Place {
    fn new(engine: &'static str, parts: &[&str], skip: &'static [&'static str]) -> Place {
        Place {
            engine,
            at: parts.join(SEP.to_string().as_str()),
            skip,
            prefs_key: None,
        }
    }
}

const UNITY_SKIP: &[&str] = &[
    "Player.log",
    "Player-prev.log",
    "output_log.txt",
    "Unity",
    "com.unity.addressables",
    "il2cpp",
];
const GODOT_SKIP: &[&str] = &["logs", "shader_cache", "vulkan", "objectdb_snapshots"];

/// エンジンがフォルダを作るときの名前（使えない字は _ になる）。名前にならなければ None
fn folder_name(s: &str) -> Option<String> {
    let bad = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    let name: String = s.trim().chars().map(|c| if bad(c) { '_' } else { c }).collect();
    let name = name.trim_end_matches(['.', ' ']);
    (!name.is_empty()).then(|| name.to_string())
}

static SAVE_DIRECTORY_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(?m)^\s*(?:define\s+)?config\.save_directory\s*=\s*u?["']([^"'\r\n]+)["']"#).unwrap());

/// フォルダの直下のセーブ（名前 → 大きさ）
fn renpy_saves(dir: &str) -> HashMap<String, u64> {
    let Ok(rd) = fs::read_dir(dir) else { return HashMap::new() };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let m = e.metadata().ok()?;
            (m.is_file() && name.to_lowercase().ends_with(".save")).then(|| (ci_key(&name), m.len()))
        })
        .collect()
}

/// Ren'Py の作品の、利用者のフォルダの側の名前
fn renpy_name(root: &str, dirs: &UserDirs) -> Option<String> {
    let game = join(root, "game");
    if !Path::new(&join(root, "renpy")).is_dir() || !Path::new(&game).is_dir() {
        return None;
    }
    if let Ok(b) = fs::read(join(&game, "options.rpy"))
        && let Some(c) = SAVE_DIRECTORY_RE.captures(&read_text_any_encoding(&b))
    {
        return folder_name(&c[1]);
    }
    let mine = renpy_saves(&join(&game, "saves"));
    if mine.is_empty() {
        return None;
    }
    let same = |dir: &str| renpy_saves(dir).iter().any(|(n, len)| mine.get(n) == Some(len));
    let mut hits = sub_dirs(&dirs.full(&Place::new("", &[ROAMING, "RenPy"], &[]).at)?)
        .into_iter()
        .filter(|(dir, _)| same(dir));
    match (hits.next(), hits.next()) {
        (Some((_, name)), None) => Some(name),
        _ => None,
    }
}

/// 作品（フォルダ）のエンジンの決まりから割り出した保存先。分からなければ None。
/// Unity・Unreal Engine・Ren'Py は、まだ遊んでいなくて場所がないときも返す
pub fn place_of(work: &str, dirs: &UserDirs) -> Option<Place> {
    let root = game_root(work);
    if *dirs == UserDirs::default() || !is_game_folder(&root) {
        return None;
    }
    if let Some((company, product)) = unity_app_info(&root) {
        let (c, p) = (folder_name(&company)?, folder_name(&product)?);
        // レジストリの鍵の名前に使えないのは \ だけ
        let key = !dirs.registry.is_empty() && ![&company, &product].iter().any(|n| n.contains('\\'));
        return Some(Place {
            prefs_key: key.then(|| format!(r"{}\{company}\{product}", dirs.registry)),
            ..Place::new("Unity", &[LOCAL_LOW, &c, &p], UNITY_SKIP)
        });
    }
    if let Some(name) = renpy_name(&root, dirs) {
        return Some(Place::new("Ren'Py", &[ROAMING, "RenPy", &name], &[]));
    }
    let paks = |dir: &str| Path::new(&join(&join(dir, "Content"), "Paks")).is_dir();
    if let Some((_, name)) = sub_dirs(&root).into_iter().find(|(d, n)| !ci_eq(n, "Engine") && paks(d)) {
        return Some(Place::new("Unreal Engine", &[LOCAL, &name, "Saved", "SaveGames"], &[]));
    }
    let game_maker = Path::new(&join(&root, "data.win")).is_file();
    sys::find_names(&root, "*.exe", false)
        .iter()
        .filter_map(|exe| {
            let name = name_without_ext(exe);
            if game_maker {
                Some(Place::new("GameMaker", &[LOCAL, name], &[]))
            } else if is_godot(&root, exe) {
                Some(Place::new("Godot", &[ROAMING, "Godot", "app_userdata", name], GODOT_SKIP))
            } else {
                None
            }
        })
        .find(|p| dirs.full(&p.at).is_some_and(|d| Path::new(&d).is_dir()))
}

/// Godot の exe か：同じ名前の .pck があるか、exe の終わりに pck が入っている印（GDPC）がある
fn is_godot(root: &str, exe: &str) -> bool {
    if Path::new(&join(root, &format!("{}.pck", name_without_ext(exe)))).is_file() {
        return true;
    }
    let mut end = [0u8; 4];
    fs::File::open(join(root, exe))
        .and_then(|mut f| {
            f.seek(SeekFrom::End(-4))?;
            f.read_exact(&mut end)
        })
        .is_ok()
        && end == *b"GDPC"
}

/// 割り出した保存先と、今そこにあるセーブ
#[derive(Debug, Clone)]
pub struct OutsideSaves {
    pub engine: &'static str,
    /// 「%LOCALLOW%\会社名\作品名」の形
    pub at: String,
    /// 本当の場所
    pub dir: String,
    /// 中のセーブ（dir からの相対パス。なければ None）
    pub saves: Option<SaveInfo>,
    pub files: Vec<SaveFile>,
    /// Unity の作品の PlayerPrefs（値がないこともある）
    pub prefs: Option<Prefs>,
    /// 開けなかった場所（最初の 1 つ）
    pub unreadable: Option<String>,
}

impl OutsideSaves {
    /// 値のある PlayerPrefs
    pub fn prefs_in_use(&self) -> Option<&Prefs> {
        self.prefs.as_ref().filter(|p| !p.values.is_empty())
    }

    /// ファイルと PlayerPrefs（1 個と数える）を合わせた、数・大きさ・最後に書いた日時。どちらもなければ None
    pub fn totals(&self) -> Option<(usize, u64, Option<SystemTime>)> {
        let files = self.saves.as_ref().map(|s| (s.count, s.bytes, s.latest));
        let prefs = self.prefs_in_use().map(|p| (1, p.bytes(), p.modified));
        [files, prefs]
            .into_iter()
            .flatten()
            .reduce(|a, b| (a.0 + b.0, a.1 + b.1, a.2.max(b.2)))
    }
}

/// 作品（フォルダ）の、ゲームのフォルダの外のセーブ。場所が分かれば、セーブがまだなくても返す
pub fn outside_saves(work: &str, dirs: &UserDirs) -> Option<OutsideSaves> {
    let p = place_of(work, dirs)?;
    let dir = dirs.full(&p.at)?;
    let scan = scan_all(&dir, p.skip);
    let mut unreadable = scan.unreadable.as_ref().map(|x| join(&dir, x));
    let prefs = p.prefs_key.and_then(|key| match read_prefs(&key) {
        Ok(x) => Some(x),
        Err(_) => {
            unreadable.get_or_insert(format!("レジストリの {key}"));
            None
        }
    });
    Some(OutsideSaves {
        engine: p.engine,
        at: p.at,
        saves: save_info(&scan),
        files: scan.saves,
        prefs,
        unreadable,
        dir,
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

    struct Case {
        d: PathBuf,
        dirs: UserDirs,
    }
    impl Case {
        fn new(name: &str) -> Case {
            let d = temp_dir(name);
            Case {
                dirs: UserDirs::under(&d.join("user")),
                d,
            }
        }
        /// 作品 work の保存先（エンジン, 場所）
        fn place(&self, work: &str) -> Option<(&'static str, String)> {
            place_of(&self.d.join(work).to_string_lossy(), &self.dirs).map(|p| (p.engine, p.at))
        }
    }

    #[test]
    fn unity_keeps_saves_in_local_low() {
        let c = Case::new("outside-unity");
        // 二重に展開してあっても、中の本体から読む。まだ遊んでいなくても、場所は分かる
        put(&c.d, "庭\\作品\\Garden.exe", "x");
        put(&c.d, "庭\\作品\\Garden_Data\\app.info", "架空の会社\r\n架空の庭: 春");
        let at = win("%LOCALLOW%\\架空の会社\\架空の庭_ 春");
        assert_eq!(c.place("庭"), Some(("Unity", at.clone())));
        let of = || outside_saves(&c.d.join("庭").to_string_lossy(), &c.dirs).unwrap();
        assert!(of().saves.is_none());
        // 記録やキャッシュは数えず、ほかは名前を問わずセーブとみなす
        put(&c.d, "user\\LocalLow\\架空の会社\\架空の庭_ 春\\Player.log", "log");
        put(&c.d, "user\\LocalLow\\架空の会社\\架空の庭_ 春\\Unity\\x\\Analytics\\values", "x");
        assert!(of().saves.is_none());
        put(&c.d, "user\\LocalLow\\架空の会社\\架空の庭_ 春\\slot1.json", "12345");
        put(&c.d, "user\\LocalLow\\架空の会社\\架空の庭_ 春\\data\\Unity\\a.bin", "123");
        let o = of();
        let s = o.saves.unwrap();
        let mut files = s.files.clone();
        files.sort();
        assert_eq!(files, [win("data\\Unity\\a.bin"), "slot1.json".to_string()]);
        assert_eq!((s.count, s.bytes, s.too_big), (2, 8, false));
        assert_eq!(o.at, at);
        assert!(Path::new(&o.dir).join("slot1.json").is_file());
        // 会社名か作品名がないもの・フォルダの名前にならないものは決めない
        for (n, info) in [("a", "会社だけ"), ("b", "\n作品だけ"), ("c", "..\n作品")] {
            put(&c.d, &format!("{n}\\Game.exe"), "x");
            put(&c.d, &format!("{n}\\Game_Data\\app.info"), info);
            assert_eq!(c.place(n), None, "{info}");
        }
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn other_engines_have_their_own_places() {
        let c = Case::new("outside-engines");
        // Unreal Engine：エンジンのフォルダは作品ではない
        put(&c.d, "ue\\Sky.exe", "x");
        put(&c.d, "ue\\Engine\\Content\\Paks\\e.pak", "x");
        put(&c.d, "ue\\SkyProject\\Content\\Paks\\s.pak", "x");
        let at = win("%LOCALAPPDATA%\\SkyProject\\Saved\\SaveGames");
        assert_eq!(c.place("ue"), Some(("Unreal Engine", at)));

        // Godot・GameMaker：同じ名前の場所があるときだけ
        put(&c.d, "gd\\Forest.exe", "x");
        put(&c.d, "gd\\Forest.pck", "x");
        assert_eq!(c.place("gd"), None);
        put(&c.d, "user\\Roaming\\Godot\\app_userdata\\Forest\\save.dat", "x");
        let godot = Some(("Godot", win("%APPDATA%\\Godot\\app_userdata\\Forest")));
        assert_eq!(c.place("gd"), godot);
        // pck が exe に入っているもの。名前が同じだけの、ほかのエンジンの作品は Godot とみなさない
        put(&c.d, "gd1\\Forest.exe", "MZ…GDPC");
        assert_eq!(c.place("gd1"), godot);
        put(&c.d, "gd2\\Forest.exe", "MZ…");
        assert_eq!(c.place("gd2"), None);
        put(&c.d, "gm\\River.exe", "x");
        put(&c.d, "user\\Local\\River\\save.ini", "x");
        assert_eq!(c.place("gm"), None);
        put(&c.d, "gm\\data.win", "x");
        assert_eq!(c.place("gm"), Some(("GameMaker", win("%LOCALAPPDATA%\\River"))));

        // 決まりのないもの・フォルダでないもの・利用者のフォルダが分からないとき
        put(&c.d, "mv\\Game.exe", "x");
        put(&c.d, "mv\\www\\save\\file1.rpgsave", "x");
        assert_eq!(c.place("mv"), None);
        assert_eq!(c.place("ない"), None);
        assert!(place_of(&c.d.join("ue").to_string_lossy(), &UserDirs::default()).is_none());
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn renpy_writes_saves_to_two_places() {
        let c = Case::new("outside-renpy");
        put(&c.d, "読める\\Novel.exe", "x");
        put(&c.d, "読める\\renpy\\a.py", "x");
        put(
            &c.d,
            "読める\\game\\options.rpy",
            "## 説明\r\n# define config.save_directory = \"前の名前\"\r\ndefine config.save_directory = \"novel-123\"\r\n",
        );
        assert_eq!(c.place("読める"), Some(("Ren'Py", win("%APPDATA%\\RenPy\\novel-123"))));

        // 設定を読めない（.rpyc だけの）作品は、同じセーブのある所。決まらなければ決めない
        put(&c.d, "読めない\\Novel.exe", "x");
        put(&c.d, "読めない\\renpy\\a.py", "x");
        put(&c.d, "読めない\\game\\options.rpyc", "x");
        put(&c.d, "user\\Roaming\\RenPy\\tale-1\\1-1-LT1.save", "12345");
        put(&c.d, "user\\Roaming\\RenPy\\tale-2\\1-1-LT1.save", "123");
        assert_eq!(c.place("読めない"), None);
        put(&c.d, "読めない\\game\\saves\\1-1-LT1.save", "12345");
        assert_eq!(c.place("読めない"), Some(("Ren'Py", win("%APPDATA%\\RenPy\\tale-1"))));
        put(&c.d, "user\\Roaming\\RenPy\\tale-3\\1-1-LT1.save", "54321");
        assert_eq!(c.place("読めない"), None);
        let _ = fs::remove_dir_all(&c.d);
    }

    #[test]
    fn marks_stay_inside_the_user_dirs() {
        let dirs = UserDirs::under(Path::new("base"));
        assert!(dirs.full(&win("%localappdata%\\River")).unwrap().ends_with("River"));
        for at in [
            "",
            "%APPDATA%",
            "%APPDATA%\\",
            "%APPDATA%\\..\\x",
            "%TEMP%\\x",
            "River\\x",
            "%APPDATA%\\a\\ \\b",
        ] {
            assert_eq!(dirs.full(&win(at)), None, "{at}");
        }
        assert_eq!(UserDirs::default().full(&win("%APPDATA%\\x")), None);
    }
}
