// アーカイブを展開する（新しい版の取り込みの 1 段目。owned-import.ps1 から）。
// 展開のしかた：
//   ・zip はこの exe で読む（名前は UTF-8 の印があれば UTF-8、なければ日本語の Windows の CP932。.NET の ZipFile と同じく、
//     圧縮は「なし」と deflate だけ。パスワード付きは AES と前からの ZipCrypto）
//   ・7z・rar は 7-Zip か NanaZip があればそれで、なければ Windows に入っている tar.exe（libarchive）で
// 展開したものの中身の場所（content_root）と、ゲームがあるか（has_game）もここに置く。

use crate::dedupe;
use crate::fsx;
use crate::jobs::{JobCtx, JobError};
use crate::owned::leaf;
use crate::rename::join;
use crate::title::{ci_eq, ci_group, ci_is_match};
use crate::values::fold_ordinal;
use fancy_regex::Regex;
use ludifolio_core::arrivals::rar_has_next;
use ludifolio_core::pathsep::{SEP, SEP_STR};
use platform::clock::{self, DateTime};
use platform::sys;
use platform::sys::HideWindow;
use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub use ludifolio_core::owned::IMPORT_TEMP_PREFIX as TEMP_PREFIX;
/// アーカイブの中で数えないもの（Mac の付けるもの、エクスプローラーの付けるもの）
const JUNK_DIRS: [&str; 1] = ["__MACOSX"];
const JUNK_FILES: [&str; 3] = ["desktop.ini", "Thumbs.db", ".DS_Store"];

const NEED_PASSWORD: &str = "パスワード付きのアーカイブです。「アーカイブのパスワード」の欄に入れて、もう一度取り込んでください。";
const WRONG_PASSWORD: &str = "パスワードが違うか、アーカイブが壊れています。パスワードを確かめて、もう一度取り込んでください。";
const OTHER_TOOL: &str = "ほかのツール（7-Zip など）で展開して、「展開したフォルダを選ぶ」で選んでください。";

// ---------- 展開のしかた ----------

/// Windows に入っている tar.exe（bsdtar）。Git などの GNU tar を拾わないよう、場所を決めて使う
fn tar_path() -> Option<String> {
    let root = std::env::var("SystemRoot").ok()?;
    let p = join(&root, "System32\\tar.exe");
    Path::new(&p).is_file().then_some(p)
}

/// 7-Zip（7z.exe）か NanaZip（NanaZipC.exe）
fn seven_zip_path() -> Option<String> {
    for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        let Ok(pf) = std::env::var(var) else { continue };
        if pf.is_empty() {
            continue;
        }
        let p = join(&pf, "7-Zip\\7z.exe");
        if Path::new(&p).is_file() {
            return Some(p);
        }
    }
    // NanaZip（ストアのアプリ）は WindowsApps の実行エイリアスで呼べる（エイリアスは開けないので、あるかだけ見る）
    let local = std::env::var("LOCALAPPDATA").ok().filter(|s| !s.is_empty())?;
    let n = join(&local, "Microsoft\\WindowsApps\\NanaZipC.exe");
    fs::symlink_metadata(&n).is_ok().then_some(n)
}

/// 7-Zip か NanaZip が入っているか
#[cfg(test)]
pub(super) fn has_seven_zip() -> bool {
    seven_zip_path().is_some()
}

/// 7-Zip をどう探すか（テストでは決めて渡す）
#[derive(Debug, Clone)]
pub enum SevenZip {
    /// 探す
    Auto,
    /// この場所のもの（None なら使わない。テスト用）
    #[cfg(test)]
    Use(Option<String>),
}

impl SevenZip {
    fn resolve(&self) -> Option<String> {
        match self {
            SevenZip::Auto => seven_zip_path(),
            #[cfg(test)]
            SevenZip::Use(p) => p.clone().filter(|s| !s.is_empty()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Extractor {
    Zip,
    SevenZip(String),
    Tar(String),
    Nothing,
}

fn extractor(archive: &str, sz: Option<String>) -> Extractor {
    if archive.len() >= 4 && archive.is_char_boundary(archive.len() - 4) && archive[archive.len() - 4..].eq_ignore_ascii_case(".zip") {
        return Extractor::Zip;
    }
    if let Some(s) = sz {
        return Extractor::SevenZip(s);
    }
    match tar_path() {
        Some(t) => Extractor::Tar(t),
        None => Extractor::Nothing,
    }
}

static PART_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.part0*(\d+)\.rar$").unwrap());
static SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.(\d{3}|z\d{2}|r\d{2})$").unwrap());
static ARCHIVE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.(zip|7z|rar)$").unwrap());

/// 取り込めるアーカイブの名前か。だめなら理由
pub fn archive_problem(path: &str) -> Option<&'static str> {
    let name = leaf(path);
    if let Some(n) = crate::title::ci_capture1(&PART_RE, name)
        && n.parse::<u64>().map_or(true, |v| v > 1)
    {
        return Some("分割したアーカイブの 2 つ目以降です。1 つ目（.part1.rar など）を選んでください。");
    }
    if ci_is_match(&SPLIT_RE, name) {
        return Some(
            "分割したアーカイブ（.001・.z01 など）は展開できません。ほかのツールで展開して、「展開したフォルダを選ぶ」で選んでください。",
        );
    }
    if !ci_is_match(&ARCHIVE_RE, name) {
        return Some("取り込めるのは zip・7z・rar のアーカイブか、展開したフォルダです。");
    }
    None
}

/// 分割した rar の 1 つか：名前（.part1.rar など）か、中の頭の印（分けたものなら 1）で見る。
/// 名前を変えたものや、前からの形（game.rar・game.r00 …）は、名前ではわからない
fn is_split_rar(path: &str) -> bool {
    if ci_is_match(&PART_RE, leaf(path)) {
        return true;
    }
    let mut head = Vec::new();
    fs::File::open(path).is_ok_and(|f| f.take(64).read_to_end(&mut head).is_ok()) && has_volume_mark(&head)
}

/// rar の頭（始めの 64 バイトほど）に、分割の印があるか。rar でない・頭が読めない（名前も隠したもの）なら false
fn has_volume_mark(head: &[u8]) -> bool {
    // RAR 4 まで：印（7 バイト）・CRC（2）・種類（0x73）・旗（2）
    if let Some(h) = head.strip_prefix(b"Rar!\x1a\x07\x00") {
        return h.len() >= 5 && h[2] == 0x73 && h[3] & 1 != 0;
    }
    // RAR 5：印（8 バイト）・CRC（4）・大きさ・種類（1）・旗・（あれば）追加の大きさ・アーカイブの旗。数は 7 ビットずつ、下の桁から
    let Some(mut h) = head.strip_prefix(b"Rar!\x1a\x07\x01\x00").and_then(|h| h.get(4..)) else {
        return false;
    };
    let mut number = || {
        let end = h.iter().take(10).position(|b| b & 0x80 == 0)?;
        let n = h[..=end].iter().rev().fold(0u64, |n, b| (n << 7) | u64::from(b & 0x7f));
        h = &h[end + 1..];
        Some(n)
    };
    let mut volume = || {
        let (_size, kind, flags) = (number()?, number()?, number()?);
        if flags & 1 != 0 {
            number()?;
        }
        Some(kind == 1 && number()? & 1 != 0)
    };
    volume().unwrap_or(false)
}

static PART_DIGITS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.part(\d+)\.rar$").unwrap());
static OLD_VOLUME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.([r-y]\d{2})$").unwrap());

/// 分割した rar の、次のファイル（あるかは見ない）。展開するソフトと同じ数え方：
/// .part1.rar → .part2.rar（.part09.rar → .part10.rar）、前からの形は .rar → .r00 → .r01 … .r99 → .s00
fn next_volume(path: &str) -> Option<String> {
    if let Some((a, b)) = ci_group(&PART_DIGITS_RE, path, 1) {
        let n = path[a..b].parse::<u64>().ok()? + 1;
        return Some(format!("{}{n:0width$}{}", &path[..a], &path[b..], width = b - a));
    }
    if let Some((a, b)) = ci_group(&OLD_VOLUME_RE, path, 1) {
        let (letter, n) = (path[a..].chars().next()?, path[a + 1..b].parse::<u32>().ok()?);
        return Some(if n < 99 {
            format!("{}{letter}{:02}", &path[..a], n + 1)
        } else {
            format!("{}{}00", &path[..a], char::from_u32(letter as u32 + 1)?)
        });
    }
    let stem = path.get(..path.len().checked_sub(4)?)?;
    path[stem.len()..].eq_ignore_ascii_case(".rar").then(|| format!("{stem}.r00"))
}

/// アーカイブのファイル全部。分割した rar なら 1 つ目（archive）から最後まで、ほかは archive だけ。
/// ごみ箱へ送るものを決めるのに使うので、終わりの印のあるものより先（同じ名前の、別の残り）と、rar でないものは入れない
pub(super) fn archive_files(archive: &str) -> Vec<String> {
    let mut out = vec![archive.to_string()];
    if !is_split_rar(archive) {
        return out;
    }
    let is_rar = |p: &str| {
        let mut head = [0u8; 4];
        fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"Rar!"
    };
    let mut now = archive.to_string();
    while rar_has_next(&now) != Some(false) {
        let Some(next) = next_volume(&now).filter(|p| is_rar(p)) else {
            break;
        };
        out.push(next.clone());
        now = next;
    }
    out
}

static PASSWORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"passphrase|encrypt|wrong password|crypto codec").unwrap());
static SPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"no space|disk full|not enough space").unwrap());
static FILENAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"unreadable filename|failed to open").unwrap());
static BROKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"unrecognized archive format|truncated|damaged|corrupt|invalid|bad .* header|unsupported|can ?not open the file as archive|is not archive|unexpected end|data error|crc failed|headers error",
    )
    .unwrap()
});
static DELAYED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"error exit delayed").unwrap());

/// 展開のエラーの文（tar.exe・7-Zip）を、することがわかる文にする。locked はパスワードのせいで失敗したときの文
fn expand_error(err: &str, locked: &str) -> String {
    if ci_is_match(&PASSWORD_RE, err) {
        return locked.into();
    }
    if ci_is_match(&SPACE_RE, err) {
        return "ドライブの空きが足りないので、展開できませんでした。古い版と同じドライブの空きを増やしてください。".into();
    }
    if ci_is_match(&FILENAME_RE, err) {
        return format!(
            "名前に、この PC の文字コードで表せない文字（♥ など）があるので、Windows の機能では展開できませんでした。7-Zip か NanaZip を入れると展開できます。または、{OTHER_TOOL}"
        );
    }
    if ci_is_match(&BROKEN_RE, err) {
        return format!("アーカイブが壊れているか、読めない形式です。落とし直すか、{OTHER_TOOL}");
    }
    let last = err
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .rfind(|l| !l.trim().is_empty() && !ci_is_match(&DELAYED_RE, l))
        .unwrap_or("");
    format!("展開できませんでした（{}）。{OTHER_TOOL}", last.trim())
}

// ---------- 展開 ----------

/// 進み具合（done / total）を数えて裏の処理に知らせる
pub(super) struct Prog<'a, 'b> {
    pub(super) ctx: Option<&'a JobCtx<'b>>,
    pub(super) done: i64,
    pub(super) total: i64,
}

impl Prog<'_, '_> {
    fn set_total(&mut self, total: i64) {
        self.total = total;
        self.done = 0;
        self.show();
    }
    fn step(&mut self) {
        self.done += 1;
        self.show();
    }
    fn finish(&mut self) {
        self.done = self.total;
        self.show();
    }
    fn show(&self) {
        if let Some(c) = self.ctx {
            c.progress(self.done, self.total);
        }
    }
    pub(super) fn cancelled(&self) -> bool {
        self.ctx.is_some_and(|c| c.cancelled())
    }
    pub(super) fn say(&self, text: &str) {
        if let Some(c) = self.ctx {
            c.message(text);
        }
    }
}

struct ExtractOut {
    code: i32,
    /// 進み具合でない標準出力の空でない行の数
    out_count: i64,
    /// 標準エラーの行（最後の 30 行まで）
    err: String,
}

/// バイト列を行に分ける（.NET の ReadLine と同じく \r・\n・\r\n で区切る）。区切りごとに send を呼ぶ
fn read_lines(mut r: impl Read, decode: fn(&[u8]) -> String, mut send: impl FnMut(String)) {
    let mut r = BufReader::new(&mut r);
    let mut line: Vec<u8> = Vec::new();
    let mut after_cr = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &b in &buf[..n] {
            if after_cr && b == b'\n' {
                after_cr = false;
                continue;
            }
            after_cr = b == b'\r';
            if b == b'\r' || b == b'\n' {
                send(decode(&line));
                line.clear();
            } else {
                line.push(b);
            }
        }
    }
    if !line.is_empty() {
        send(decode(&line));
    }
}

/// 展開のコマンドを動かす。標準出力・標準エラーの行のうち progress（大文字小文字を区別しない頭）に当たるものを数えて進める。
/// 「やめる」が頼まれたら止めて Err(Cancelled)。
/// password は、聞かれたときに標準入力で答えるもの（ほかのアプリから見えるコマンドの引数には書かない）。None なら答えない。
/// 渡すときは文字を UTF-8 でやりとりする（-sccUTF-8 を付けて呼ぶ）
fn run_extract(exe: &str, args: &[&str], prog: &mut Prog, progress: Option<&str>, password: Option<&str>) -> Result<ExtractOut, JobError> {
    let mut child = Command::new(exe)
        .args(args)
        .stdin(if password.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .hide_window()
        .spawn()
        .map_err(|e| JobError::User(format!("展開のコマンドを動かせません（{}）。{OTHER_TOOL}", fsx::error_text(&e))))?;
    if let (Some(mut to), Some(p)) = (child.stdin.take(), password) {
        // 聞く前に終わったとき（名前が違うなど）は書けないが、そのときは終わり方でわかる
        let _ = to.write_all(format!("{p}\n").as_bytes());
    }
    let decode = if password.is_some() {
        |b: &[u8]| String::from_utf8_lossy(b).into_owned()
    } else {
        sys::decode_oem
    };
    let (tx, rx) = mpsc::channel::<(usize, Option<String>)>();
    let mut readers = Vec::new();
    for (k, pipe) in [
        (0usize, child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>)),
        (1, child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>)),
    ] {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            if let Some(p) = pipe {
                read_lines(p, decode, |l| {
                    let _ = tx.send((k, Some(l)));
                });
            }
            let _ = tx.send((k, None));
        }));
    }
    drop(tx);
    let mut errs: Vec<String> = Vec::new();
    let mut out_count = 0;
    let mut open = 2;
    while open > 0 {
        if prog.cancelled() {
            let _ = child.kill();
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until && matches!(child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(50));
            }
            return Err(JobError::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok((_, None)) => open -= 1,
            Ok((k, Some(line))) => {
                let head =
                    progress.filter(|p| line.len() >= p.len() && line.is_char_boundary(p.len()) && line[..p.len()].eq_ignore_ascii_case(p));
                if head.is_some() {
                    prog.step();
                } else if k == 1 {
                    errs.push(line);
                    if errs.len() > 30 {
                        errs.remove(0);
                    }
                } else if !line.trim().is_empty() && !line.contains("Enter password") {
                    out_count += 1;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child
        .wait()
        .map_err(|e| JobError::Bug(format!("展開のコマンドを待てません: {e}")))?;
    for r in readers {
        let _ = r.join();
    }
    Ok(ExtractOut {
        code: status.code().unwrap_or(-1),
        out_count,
        err: errs.join("\n"),
    })
}

/// 作業用に作ったフォルダを消す（作ったものなので、ごみ箱には送らない）。消せなくても止まらない
pub(super) fn remove_temp(dir: &str) {
    if !dir.is_empty() && Path::new(dir).is_dir() {
        let _ = dedupe::force_remove(dir);
    }
}

const ZIP_BROKEN: &str = "壊れているか、読めない形式のアーカイブです。落とし直すか、ほかのツール（7-Zip など）で展開して、「展開したフォルダを選ぶ」で選んでください。";

fn zip_error(e: zip::result::ZipError) -> JobError {
    match e {
        zip::result::ZipError::InvalidPassword => JobError::User(WRONG_PASSWORD.into()),
        zip::result::ZipError::Io(io) if io.kind() != std::io::ErrorKind::UnexpectedEof => JobError::User(fsx::error_text(&io)),
        _ => JobError::User(ZIP_BROKEN.into()),
    }
}

/// アーカイブの中の名前が Windows で使えるか（.NET Framework の GetFullPath が断るもの：" < > | ? * と制御文字、2 文字目より後ろの :）
fn usable_entry_path(combined: &str) -> bool {
    !combined.chars().any(|c| c < ' ' || "\"<>|?*".contains(c)) && !combined.char_indices().any(|(i, c)| c == ':' && i != 1)
}

/// zip を展開する。先に全部の名前を確かめ、外へ書き出す名前（..\・ドライブ名など）があれば何も書かない
fn expand_zip(archive: &str, dest: &str, prog: &mut Prog, password: &str) -> Result<(), JobError> {
    let root = format!(
        "{}{SEP}",
        fsx::full_path(dest)
            .ok_or_else(|| JobError::Bug(format!("展開先が使えません: {dest}")))?
            .trim_end_matches(SEP)
    );
    let f = fs::File::open(archive).map_err(|e| JobError::User(fsx::error_text(&e)))?;
    let mut zip = zip::ZipArchive::new(BufReader::new(f)).map_err(zip_error)?;
    // パスワードが要るのに入っていなければ、何も書かずに止まるよう、先に暗号の印（汎用フラグの 1 ビット目）を見る
    let mut names: Vec<String> = Vec::with_capacity(zip.len());
    let mut locked: Vec<bool> = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let e = zip.by_index_raw(i).map_err(zip_error)?;
        let flags = e.flags().as_u16();
        locked.push(flags & 1 != 0);
        if flags & 1 != 0 && password.is_empty() {
            return Err(JobError::User(NEED_PASSWORD.into()));
        }
        let raw = e.name_raw();
        names.push(if flags & 0x0800 != 0 {
            String::from_utf8_lossy(raw).into_owned()
        } else {
            sys::decode_codepage(raw, 932)
        });
    }
    // (中の番号, 書き出す場所, フォルダか)
    let mut todo: Vec<(usize, String, bool)> = Vec::new();
    let root_fold = fold_ordinal(&root);
    for (i, name) in names.iter().enumerate() {
        let rel = name.replace(['/', '\\'], SEP_STR);
        if rel.trim_matches(SEP).is_empty() {
            continue;
        }
        // Path.Combine：rel がドライブや \ から始まれば rel のまま
        let rooted = rel.starts_with(SEP) || rel.chars().nth(1) == Some(':');
        let combined = if rooted { rel.clone() } else { format!("{root}{rel}") };
        let full = usable_entry_path(&combined)
            .then(|| fsx::full_path(&combined))
            .flatten()
            .ok_or_else(|| {
                JobError::User(format!(
                    "アーカイブの中に Windows で使えない名前があるので、展開しませんでした（{rel}）。"
                ))
            })?;
        if !fold_ordinal(&full).starts_with(&root_fold) {
            return Err(JobError::User(
                "アーカイブの中に外へ書き出す名前（..\\ など）があるので、展開しませんでした。".into(),
            ));
        }
        todo.push((i, full, rel.ends_with(SEP)));
    }
    prog.set_total(todo.len() as i64);
    fs::create_dir_all(dest).map_err(|e| JobError::User(fsx::error_text(&e)))?;
    let io = |e: std::io::Error| JobError::User(fsx::error_text(&e));
    for (i, full, is_dir) in todo {
        if prog.cancelled() {
            return Err(JobError::Cancelled);
        }
        if is_dir {
            fs::create_dir_all(&full).map_err(io)?;
        } else {
            if let Some(p) = Path::new(&full).parent() {
                fs::create_dir_all(p).map_err(io)?;
            }
            // パスワードが違っても、始めの確かめを偶然通ることがある。そのときは中身を読む途中で合わないとわかる
            let (mut entry, broken) = if locked[i] {
                (zip.by_index_decrypt(i, password.as_bytes()).map_err(zip_error)?, WRONG_PASSWORD)
            } else {
                (zip.by_index(i).map_err(zip_error)?, ZIP_BROKEN)
            };
            let modified = entry.last_modified();
            let mut out = fs::File::create(&full).map_err(io)?;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = entry.read(&mut buf).map_err(|_| JobError::User(broken.into()))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n]).map_err(io)?;
            }
            // .NET の ExtractToFile と同じく、中の日時（ローカル時刻）を書いた日時にする
            if let Some(t) = modified.and_then(zip_time) {
                let _ = out.set_modified(t);
            }
        }
        prog.step();
    }
    Ok(())
}

/// zip の中の日時（ローカル時刻）を時点にする。ありえない日時は None
fn zip_time(m: zip::DateTime) -> Option<std::time::SystemTime> {
    let part = |n: u8| i8::try_from(n).ok();
    let year = i16::try_from(m.year()).ok()?;
    let (month, day) = (part(m.month())?, part(m.day())?);
    let (hour, minute, second) = (part(m.hour())?, part(m.minute())?, part(m.second())?);
    let d = DateTime::new(year, month, day, hour, minute, second, 0).ok()?;
    clock::instant(d)?.try_into().ok()
}

/// 7-Zip（NanaZip）で展開する。パスワードがないときは -p に違う文字を渡しておき、パスワード付きは聞かずに失敗させる
fn expand_seven_zip(exe: &str, archive: &str, dest: &str, prog: &mut Prog, password: &str) -> Result<(), JobError> {
    let (pass, answer, locked) = if password.is_empty() {
        ("-pX", None, NEED_PASSWORD)
    } else {
        ("-sccUTF-8", Some(password), WRONG_PASSWORD)
    };
    let list = run_extract(exe, &["l", "-ba", pass, archive], prog, None, answer)?;
    if list.code != 0 {
        return Err(JobError::User(expand_error(&list.err, locked)));
    }
    prog.set_total(list.out_count);
    fs::create_dir_all(dest).map_err(|e| JobError::User(fsx::error_text(&e)))?;
    let out = format!("-o{dest}");
    let r = run_extract(exe, &["x", "-y", "-bb1", "-bsp0", pass, &out, archive], prog, Some("- "), answer)?;
    if r.code != 0 {
        return Err(JobError::User(expand_error(&r.err, locked)));
    }
    Ok(())
}

/// Windows の tar.exe で展開する（7-Zip がないとき）。パスワード付きの 7z・rar は扱えない。-v の「x 名前」の行で進み具合を数える
fn expand_tar(exe: &str, archive: &str, dest: &str, prog: &mut Prog) -> Result<(), JobError> {
    let locked =
        format!("パスワード付きの 7z・rar を展開するには、7-Zip か NanaZip が要ります。入れてからもう一度取り込むか、{OTHER_TOOL}");
    let list = run_extract(exe, &["-tf", archive], prog, None, None)?;
    if list.code != 0 {
        return Err(JobError::User(expand_error(&list.err, &locked)));
    }
    prog.set_total(list.out_count);
    fs::create_dir_all(dest).map_err(|e| JobError::User(fsx::error_text(&e)))?;
    let r = run_extract(exe, &["-xvf", archive, "-C", dest], prog, Some("x "), None)?;
    if r.code != 0 {
        return Err(JobError::User(expand_error(&r.err, &locked)));
    }
    Ok(())
}

/// archive を dest（まだないこと）へ展開する。password は空ならなし。失敗した・やめたときは dest を消してから Err
pub(super) fn expand_archive(archive: &str, dest: &str, prog: &mut Prog, seven_zip: &SevenZip, password: &str) -> Result<(), JobError> {
    if Path::new(dest).exists() {
        return Err(JobError::User(format!("展開先がもうあります: {dest}")));
    }
    let how = extractor(archive, seven_zip.resolve());
    // tar.exe は、分割した rar の 2 つ目から先を読まず、足りない分を 0 で埋めて「成功」で終わる。
    // そのまま進むと、欠けた新しい版を置いて古い版を消してしまうので、始めずに断る
    if matches!(how, Extractor::Tar(_) | Extractor::Nothing) && is_split_rar(archive) {
        return Err(JobError::User(format!(
            "分割した rar を展開するには、7-Zip か NanaZip が要ります。入れてからやり直すか、{OTHER_TOOL}"
        )));
    }
    let r = match how {
        Extractor::Zip => expand_zip(archive, dest, prog, password),
        Extractor::SevenZip(exe) => expand_seven_zip(&exe, archive, dest, prog, password),
        Extractor::Tar(exe) => expand_tar(&exe, archive, dest, prog),
        Extractor::Nothing => Err(JobError::User(
            "7z・rar を展開できるものがありません。7-Zip か NanaZip を入れるか、ほかのツールで展開して、「展開したフォルダを選ぶ」で選んでください。".into(),
        )),
    };
    match r {
        Ok(()) => {
            prog.finish();
            mark_from_net(archive, dest);
            Ok(())
        }
        Err(e) => {
            remove_temp(dest);
            Err(e)
        }
    }
}

/// ネットから来た印を付けるファイル（起動できるもの）。dll には付けない（.NET のゲームは、印のある dll を読めずに動かないことがある）
const RUNNABLE_EXT: [&str; 8] = ["exe", "com", "scr", "msi", "bat", "cmd", "lnk", "hta"];

/// アーカイブに「ネットから来た」印（Zone.Identifier）があれば、展開した中の起動できるファイルにも付ける。
/// エクスプローラーで展開したときと同じく、はじめて起動するときに Windows（SmartScreen）が確かめられるように。
/// 印は代わりのストリームなので、NTFS でなければ付かない（付けられなくても、取り込みは続ける）
fn mark_from_net(archive: &str, dest: &str) {
    let Ok(mark) = fs::read(format!("{archive}:Zone.Identifier")) else {
        return;
    };
    // 3 がインターネット、4 が制限付きサイト
    let Some(zone) = String::from_utf8_lossy(&mark)
        .lines()
        .find_map(|l| l.trim().strip_prefix("ZoneId=").and_then(|n| n.trim().parse::<u8>().ok()))
        .filter(|z| *z >= 3)
    else {
        return;
    };
    // 落とした場所（URL）は引き継がない
    let text = format!("[ZoneTransfer]\r\nZoneId={zone}\r\n");
    let mut stack = vec![std::path::PathBuf::from(dest)];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let (path, Ok(t)) = (e.path(), e.file_type()) else { continue };
            if t.is_dir() {
                stack.push(path);
            } else if t.is_file()
                && path
                    .extension()
                    .is_some_and(|x| RUNNABLE_EXT.iter().any(|r| x.eq_ignore_ascii_case(r)))
            {
                let modified = e.metadata().and_then(|m| m.modified());
                let mut stream = path.clone().into_os_string();
                stream.push(":Zone.Identifier");
                // 印を書くと更新日時が今になるので、元に戻す
                if fs::write(&stream, &text).is_ok()
                    && let Ok(at) = modified
                    && let Ok(f) = fs::OpenOptions::new().write(true).open(&path)
                {
                    let _ = f.set_modified(at);
                }
            }
        }
    }
}

/// 展開したものの中身の場所：中が 1 つのフォルダだけ（数えないものは除く）で、そこがゲームの印のあるフォルダでなければ、その中へ入る（3 階層まで）。
/// 「作品.zip の中の 作品\Game.exe」を「新しい名前\作品\Game.exe」にしないため
pub fn content_root(dir: &str) -> String {
    let mut cur = dir.to_string();
    for _ in 0..3 {
        if dedupe::is_game_folder(&cur) {
            break;
        }
        let Ok(rd) = fs::read_dir(&cur) else { break };
        let (mut files, mut dirs) = (0, Vec::new());
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()));
            if is_dir {
                if !JUNK_DIRS.iter().any(|j| ci_eq(j, &name)) {
                    dirs.push(join(&cur, &name));
                }
            } else if !JUNK_FILES.iter().any(|j| ci_eq(j, &name)) {
                files += 1;
            }
        }
        if files > 0 || dirs.len() != 1 {
            break;
        }
        cur = dirs.remove(0);
    }
    cur
}

/// 3 階層下までにゲームの印のあるフォルダがあるか
pub fn has_game(dir: &str) -> bool {
    dedupe::is_game_folder(&dedupe::game_root(dir))
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{listing, make_zip, s, user_err};
    use super::*;
    use crate::testutil::temp_dir;

    fn none() -> Prog<'static, 'static> {
        Prog {
            ctx: None,
            done: 0,
            total: 0,
        }
    }

    #[test]
    fn archive_names() {
        assert_eq!(archive_problem("C:\\dl\\作品 v1.10.zip"), None);
        assert_eq!(archive_problem("a.7Z"), None);
        assert_eq!(archive_problem("a.part1.rar"), None);
        assert_eq!(archive_problem("a.part01.rar"), None);
        assert!(archive_problem("a.part2.rar").unwrap().contains("2 つ目以降"));
        assert!(archive_problem("a.7z.001").unwrap().contains("分割したアーカイブ（"));
        assert!(archive_problem("a.z01").unwrap().contains("分割したアーカイブ（"));
        assert!(archive_problem("a.tar.gz").unwrap().contains("zip・7z・rar"));
        assert_eq!(extractor("x.ZIP", None), Extractor::Zip);
        assert_eq!(extractor("x.7z", Some("7z.exe".into())), Extractor::SevenZip("7z.exe".into()));
    }

    #[test]
    fn expand_errors() {
        let expand_error = |e: &str| expand_error(e, "パスワード");
        assert_eq!(expand_error("ERROR: Wrong password : x"), "パスワード");
        assert_eq!(
            expand_error("Data Error in encrypted file. Wrong password? : a/Game.exe"),
            "パスワード"
        );
        assert_eq!(
            expand_error("a/Game.exe: Crypto codec not supported yet (ID: 0x6F10701)"),
            "パスワード"
        );
        assert!(expand_error("tar.exe: Unrecognized archive format").starts_with("アーカイブが壊れて"));
        assert!(expand_error("tar.exe: x: Unreadable filename").contains("7-Zip か NanaZip"));
        assert!(expand_error("No space left on device").starts_with("ドライブの空き"));
        assert_eq!(
            expand_error("first\r\n  something odd  \nError exit delayed from previous errors.\n"),
            format!("展開できませんでした（something odd）。{OTHER_TOOL}")
        );
        assert_eq!(expand_error(""), format!("展開できませんでした（）。{OTHER_TOOL}"));
    }

    #[test]
    fn lines_like_dotnet() {
        let mut got = Vec::new();
        read_lines(&b"a\r\nb\rc\n\nd"[..], sys::decode_oem, |l| got.push(l));
        assert_eq!(got, ["a", "b", "c", "", "d"]);
    }

    #[cfg(windows)]
    #[test]
    fn mark_from_net_is_carried_to_programs() {
        let d = temp_dir("import-zone");
        let zip = d.join("作品 v1.10.zip");
        make_zip(&zip, &[("作品/Game.exe", "new"), ("作品/lib.dll", "d"), ("作品/readme.txt", "r")]);
        let zone = |p: &Path| fs::read_to_string(format!("{}:Zone.Identifier", p.display())).ok();
        let expand = |name: &str| {
            let dest = d.join(name);
            expand_archive(&s(&zip), &s(&dest), &mut none(), &SevenZip::Use(None), "").unwrap();
            dest.join("作品")
        };
        // 印のないアーカイブなら付けない
        assert_eq!(zone(&expand("a").join("Game.exe")), None);
        fs::write(
            format!("{}:Zone.Identifier", zip.display()),
            "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.invalid/x\r\n",
        )
        .unwrap();
        let out = expand("b");
        // 起動できるものだけに付け、落とした場所は書かない。中身と日時はそのまま
        assert_eq!(zone(&out.join("Game.exe")).as_deref(), Some("[ZoneTransfer]\r\nZoneId=3\r\n"));
        assert_eq!((zone(&out.join("lib.dll")), zone(&out.join("readme.txt"))), (None, None));
        assert_eq!(fs::read_to_string(out.join("Game.exe")).unwrap(), "new");
        let at = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
        assert_eq!(at(&out.join("Game.exe")), at(&out.join("readme.txt")));
    }

    /// 本物の 7-Zip・NanaZip でパスワード付きを展開する（入っていなければ何もしない）
    #[cfg(windows)]
    #[test]
    fn real_seven_zip_takes_the_password() {
        let Some(exe) = seven_zip_path() else { return };
        let d = temp_dir("import-7z-password");
        fs::write(d.join("Game.exe"), "new").unwrap();
        let archive = s(&d.join("作品 v1.10.7z"));
        let r = Command::new(&exe)
            .args(["a", "-mhe=on", "-pひみつ♥ 1", &archive, &s(&d.join("Game.exe"))])
            .stdout(Stdio::null())
            .hide_window()
            .status()
            .unwrap();
        assert!(r.success());
        let run = |name: &str, password: &str| {
            let dest = d.join(name);
            let mut prog = none();
            let r = expand_archive(&archive, &s(&dest), &mut prog, &SevenZip::Auto, password);
            r.map(|()| (fs::read_to_string(dest.join("Game.exe")).unwrap(), prog.total))
        };
        assert_eq!(run("a", "ひみつ♥ 1").ok(), Some(("new".to_string(), 1)));
        assert_eq!(user_err(run("b", "ちがう").map(|_| ())), WRONG_PASSWORD);
        assert_eq!(user_err(run("c", "").map(|_| ())), NEED_PASSWORD);
    }

    #[test]
    fn zip_expand_and_refuse() {
        let d = temp_dir("import-zip");
        let zip = d.join("作品 v1.10.zip");
        make_zip(
            &zip,
            &[
                ("作品/", ""),
                ("作品/Game.exe", "new"),
                ("作品/www/img♥.png", "p"),
                ("作品/save/", ""),
            ],
        );
        let dest = s(&d.join("out"));
        let mut prog = none();
        expand_archive(&s(&zip), &dest, &mut prog, &SevenZip::Use(None), "").unwrap();
        assert_eq!((prog.done, prog.total), (4, 4));
        assert_eq!(
            listing(Path::new(&dest)),
            [
                "作品\\",
                "作品\\Game.exe=new",
                "作品\\save\\",
                "作品\\www\\",
                "作品\\www\\img♥.png=p"
            ]
        );
        // 展開先がもうあれば触らない
        let e = user_err(expand_archive(&s(&zip), &dest, &mut none(), &SevenZip::Use(None), ""));
        assert!(e.starts_with("展開先がもうあります"));
        assert!(Path::new(&dest).join("作品\\Game.exe").exists());

        // 外へ書き出す名前・使えない名前は、何も書かずに断る
        for (name, want) in [
            ("../evil.txt", "外へ書き出す"),
            ("a/b:c.txt", "使えない名前"),
            ("x/<y>.txt", "使えない名前"),
        ] {
            let z = d.join("bad.zip");
            make_zip(&z, &[("ok/Game.exe", "x"), (name, "evil")]);
            let out = d.join("bad-out");
            let e = user_err(expand_archive(&s(&z), &s(&out), &mut none(), &SevenZip::Use(None), ""));
            assert!(e.contains(want), "{name}: {e}");
            assert!(!out.exists());
            assert!(!d.join("evil.txt").exists());
        }

        // 壊れたもの
        let broken = d.join("broken.zip");
        fs::write(&broken, b"PK\x03\x04 this is not a zip").unwrap();
        let out = d.join("broken-out");
        assert_eq!(
            user_err(expand_archive(&s(&broken), &s(&out), &mut none(), &SevenZip::Use(None), "")),
            ZIP_BROKEN
        );
        assert!(!out.exists());

        let _ = fs::remove_dir_all(&d);
    }

    /// パスワード付きの zip（AES と、前からの ZipCrypto）。パスワードのないファイルが混ざっていても読む
    #[test]
    fn zip_with_password() {
        use zip::unstable::write::FileOptionsExt;
        let d = temp_dir("import-zip-pass");
        let plain = zip::write::SimpleFileOptions::default();
        for (name, opt) in [
            ("aes", plain.with_aes_encryption(zip::AesMode::Aes256, "ひみつ pass")),
            ("old", plain.with_deprecated_encryption("ひみつ pass".as_bytes()).unwrap()),
        ] {
            let a = d.join(format!("{name}.zip"));
            let mut z = zip::ZipWriter::new(fs::File::create(&a).unwrap());
            z.start_file("readme.txt", plain).unwrap();
            z.write_all(b"plain").unwrap();
            z.start_file("a/Game.exe", opt).unwrap();
            z.write_all("secret".repeat(100).as_bytes()).unwrap();
            z.finish().unwrap();
            let out = d.join(format!("{name}-out"));
            let run = |pass: &str| expand_archive(&s(&a), &s(&out), &mut none(), &SevenZip::Use(None), pass);

            // ない・違うときは、することを知らせ、途中のものを残さない
            assert_eq!(user_err(run("")), NEED_PASSWORD, "{name}");
            assert!(!out.exists());
            assert_eq!(user_err(run("ちがう")), WRONG_PASSWORD, "{name}");
            assert!(!out.exists());
            run("ひみつ pass").unwrap();
            assert_eq!(
                listing(&out),
                ["a\\", &format!("a\\Game.exe={}", "secret".repeat(100)), "readme.txt=plain"],
                "{name}"
            );
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// パスワード付きの 7z（中の名前も隠したもの）。7-Zip があるときだけ確かめる
    #[test]
    fn seven_zip_with_password() {
        let Some(sz) = seven_zip_path() else { return };
        let d = temp_dir("import-7z-pass");
        fs::create_dir_all(d.join("game")).unwrap();
        fs::write(d.join("game").join("Game.exe"), "new").unwrap();
        let a = d.join("game v2.7z");
        let made = Command::new(&sz)
            .args(["a", "-pabc 123", "-mhe=on", &s(&a), &s(&d.join("game"))])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .hide_window()
            .status()
            .unwrap();
        assert!(made.success());
        let out = d.join("out");
        let run = |tool: Option<String>, pass: &str| expand_archive(&s(&a), &s(&out), &mut none(), &SevenZip::Use(tool), pass);
        assert_eq!(user_err(run(Some(sz.clone()), "")), NEED_PASSWORD);
        assert_eq!(user_err(run(Some(sz.clone()), "ちがう")), WRONG_PASSWORD);
        assert!(!out.exists());
        run(Some(sz), "abc 123").unwrap();
        assert_eq!(listing(&out), ["game\\", "game\\Game.exe=new"]);
        fs::remove_dir_all(&out).unwrap();
        // tar.exe では開けないので、7-Zip を入れるよう案内する
        if tar_path().is_some() {
            let e = user_err(run(None, "abc 123"));
            assert!(e.contains("7-Zip か NanaZip"), "{e}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// 作り物の rar（RAR 5・圧縮なし）。Game.exe（中身は game_exe）を 2 つに分けたもの（1 つ目, 2 つ目）と、分けないもの
    pub(in crate::import) fn make_rars() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        fn crc(b: &[u8]) -> [u8; 4] {
            let c = b.iter().fold(!0u32, |c, &x| {
                (0..8).fold(c ^ u32::from(x), |c, _| if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 })
            });
            (!c).to_le_bytes()
        }
        fn num(mut n: usize) -> Vec<u8> {
            let mut o = Vec::new();
            while n > 0x7f {
                o.push((n & 0x7f) as u8 | 0x80);
                n >>= 7;
            }
            o.push(n as u8);
            o
        }
        fn block(body: &[u8]) -> Vec<u8> {
            let h = [num(body.len()), body.to_vec()].concat();
            [crc(&h).to_vec(), h].concat()
        }
        // 旗：0x08 は前の続き、0x10 は次へ続く
        let file = |part: &[u8], check: &[u8], more: usize| {
            let head = [
                num(2),
                num(2 | more),
                num(part.len()),
                num(4),
                num(game_exe().len()),
                num(0x20),
                crc(check).to_vec(),
                num(0),
                num(0),
                num(13),
                b"work/Game.exe".to_vec(),
            ]
            .concat();
            [block(&head), part.to_vec()].concat()
        };
        let sig = b"Rar!\x1a\x07\x01\x00".to_vec();
        let exe = game_exe();
        let (a, b) = exe.split_at(3000);
        (
            [sig.clone(), block(&[1, 0, 1]), file(a, a, 0x10), block(&[5, 0, 1])].concat(),
            [sig.clone(), block(&[1, 0, 3, 1]), file(b, &exe, 0x08), block(&[5, 0, 0])].concat(),
            [sig, block(&[1, 0, 0]), file(&exe, &exe, 0), block(&[5, 0, 0])].concat(),
        )
    }

    fn game_exe() -> Vec<u8> {
        (0..5000u32).map(|i| (i * 7 + 3) as u8).collect()
    }

    /// 分割した rar：7-Zip がなければ断る（tar.exe は、2 つ目の分を 0 で埋めたまま成功で終わる）
    #[test]
    fn split_rar_needs_seven_zip() {
        let d = temp_dir("import-split-rar");
        let (one, two, whole) = make_rars();
        for (name, bytes) in [
            ("作品 v1.10.part1.rar", &one),
            ("作品 v1.10.part2.rar", &two),
            // 名前では分割とわからないもの
            ("renamed.rar", &one),
            ("whole.rar", &whole),
        ] {
            fs::write(d.join(name), bytes).unwrap();
        }
        let out = d.join("out");
        let run = |name: &str, tool: Option<String>| expand_archive(&s(&d.join(name)), &s(&out), &mut none(), &SevenZip::Use(tool), "");
        for name in ["作品 v1.10.part1.rar", "renamed.rar"] {
            let e = user_err(run(name, None));
            assert!(
                e.starts_with("分割した rar を展開するには、7-Zip か NanaZip が要ります。"),
                "{name}: {e}"
            );
            assert!(!out.exists());
        }
        let exe = || fs::read(out.join("work").join("Game.exe")).unwrap();
        // 分けていない rar は、今までどおり tar.exe でも展開できる
        if tar_path().is_some() {
            run("whole.rar", None).unwrap();
            assert!(exe() == game_exe());
            fs::remove_dir_all(&out).unwrap();
        }
        if let Some(sz) = seven_zip_path() {
            run("作品 v1.10.part1.rar", Some(sz.clone())).unwrap();
            assert!(exe() == game_exe());
            fs::remove_dir_all(&out).unwrap();
            // 2 つ目がなければ、7-Zip は失敗で終わる（途中まで展開したものは残さない）
            fs::remove_file(d.join("作品 v1.10.part2.rar")).unwrap();
            let e = user_err(run("作品 v1.10.part1.rar", Some(sz)));
            println!("2 つ目がないとき：{e}");
            assert!(!out.exists());
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn next_volume_names() {
        let n = |p: &str| next_volume(p).unwrap();
        assert_eq!(n("C:\\dl\\作品.part1.rar"), "C:\\dl\\作品.part2.rar");
        assert_eq!(n("作品.part9.rar"), "作品.part10.rar");
        assert_eq!(n("作品.PART09.RAR"), "作品.PART10.RAR");
        assert_eq!(n("作品.part001.rar"), "作品.part002.rar");
        assert_eq!(n("作品.rar"), "作品.r00");
        assert_eq!(n("作品.r09"), "作品.r10");
        assert_eq!(n("作品.r99"), "作品.s00");
        assert_eq!(next_volume("作品.zip"), None);
        assert_eq!(next_volume("♥"), None);
    }

    /// ごみ箱へ送るもの：分割した rar は終わりの印のあるものまで。ほかのファイルは入れない
    #[test]
    fn files_of_an_archive() {
        let d = temp_dir("import-volumes");
        let (one, two, whole) = make_rars();
        let put = |name: &str, bytes: &[u8]| {
            fs::write(d.join(name), bytes).unwrap();
            s(&d.join(name))
        };
        let first = put("作品.part1.rar", &one);
        let second = put("作品.part2.rar", &two);
        // 前に落とした、同じ名前の別の残り・桁の違うもの・名前の似たもの
        put("作品.part3.rar", &two);
        put("作品.part02.rar", &two);
        put("作品2.part2.rar", &two);
        assert_eq!(archive_files(&first), [first.clone(), second.clone()]);
        // 間のもの（次がある）も、最後まで
        put("作品.part2.rar", &one);
        assert_eq!(archive_files(&first).len(), 3);
        // rar でないものに行き当たったら、そこまで
        put("作品.part2.rar", b"memo");
        assert_eq!(archive_files(&first), std::slice::from_ref(&first));

        // 前からの形（.rar・.r00・.r01）。終わりの印が読めなくても、続いている分だけ
        let old = |flags: u8| [b"Rar!\x1a\x07\x00".as_slice(), &[0, 0, 0x73, flags, 0, 13, 0], &[9; 20]].concat();
        let rar = put("前の形.rar", &old(1));
        put("前の形.r00", &old(1));
        put("前の形.r01", &old(1));
        put("前の形.r03", &old(1));
        assert_eq!(archive_files(&rar).len(), 3);
        // 分割でないものは、横に .r00 があっても自分だけ
        let single = put("単体.rar", &whole);
        put("単体.r00", &old(1));
        assert_eq!(archive_files(&single), std::slice::from_ref(&single));
        let zip = put("単体.zip", b"PK\x03\x04");
        assert_eq!(archive_files(&zip), std::slice::from_ref(&zip));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn volume_marks() {
        let (one, two, whole) = make_rars();
        assert!(has_volume_mark(&one) && has_volume_mark(&two) && !has_volume_mark(&whole));
        // RAR 4 まで（旗の 1 つ目が分割の印）
        let old = |flag: u8| [b"Rar!\x1a\x07\x00".as_slice(), &[0, 0, 0x73, flag, 0, 13, 0]].concat();
        assert!(has_volume_mark(&old(0x11)) && !has_volume_mark(&old(0x10)));
        // rar でない・途中で切れている
        for b in [
            b"".as_slice(),
            b"PK\x03\x04",
            b"Rar!\x1a\x07\x00",
            b"Rar!\x1a\x07\x01\x00\0\0",
            &one[..14],
        ] {
            assert!(!has_volume_mark(b), "{b:?}");
        }
    }

    #[test]
    fn tar_and_seven_zip() {
        let d = temp_dir("import-tar");
        // tar.exe も 7-Zip も、拡張子ではなく中身で zip とわかる
        let a = d.join("game v2.7z");
        make_zip(&a, &[("game/Game.exe", "new"), ("game/www/a.png", "p")]);
        let want = ["game\\", "game\\Game.exe=new", "game\\www\\", "game\\www\\a.png=p"];
        if tar_path().is_some() {
            let out = d.join("tar-out");
            let mut prog = none();
            expand_archive(&s(&a), &s(&out), &mut prog, &SevenZip::Use(None), "").unwrap();
            assert_eq!(listing(&out), want);
            assert_eq!(prog.done, prog.total);
            let bad = d.join("bad.7z");
            fs::write(&bad, "not an archive").unwrap();
            let out = d.join("tar-bad");
            assert!(user_err(expand_archive(&s(&bad), &s(&out), &mut none(), &SevenZip::Use(None), "")).starts_with("アーカイブが壊れて"));
            assert!(!out.exists());
        }
        if let Some(sz) = seven_zip_path() {
            let out = d.join("7z-out");
            let mut prog = none();
            expand_archive(&s(&a), &s(&out), &mut prog, &SevenZip::Use(Some(sz)), "").unwrap();
            assert_eq!(listing(&out), want);
            // 7-Zip の一覧はファイルだけ（フォルダの行は zip に入っていなければ出ない）
            assert_eq!((prog.done, prog.total), (2, 2));
        }
        let _ = fs::remove_dir_all(&d);
    }
}
