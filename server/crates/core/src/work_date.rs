// 作品がいつの版かを、中のファイルの日付から推す（版の番号で比べられないときに使う。updates.rs）。
// アーカイブから展開したファイルには、作者が作ったときの日付が残る。そのうちいちばん新しいものを、その版の日付とみなす。
// この PC に置いたあとで書かれたもの（セーブ・設定・ログなど）は、日付がファイルを作った日時より前にならないので、数えない。
// 見るのは名前と日時だけで、ファイルの中は読まない

use crate::dedupe::{is_save_dir_name, is_save_file_name};
use chrono::{DateTime, Local, NaiveDate};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// 日付がファイルを作った日時よりこれだけ前なら、置く前の日付が残っているとみる（展開しながら書いたものと分ける）
const BEFORE_PLACED: Duration = Duration::from_secs(60);

/// 作品（フォルダ）の中のファイルの、いちばん新しい元の日付。
/// 元の日付が残っているものが半分もなければ（展開したときの日付になっている など）わからないことにする。アーカイブのままのものも None
pub fn work_date(work: &str) -> Option<NaiveDate> {
    let mut times = Vec::new();
    let mut stack = vec![PathBuf::from(work)];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            // つなぎ（ジャンクション・シンボリックリンク）は、フォルダでもファイルでもない
            let Ok(m) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if m.is_dir() {
                if !is_save_dir_name(&name) {
                    stack.push(e.path());
                }
            } else if m.is_file()
                && !is_added_later(&name)
                && let (Ok(modified), Ok(created)) = (m.modified(), m.created())
            {
                times.push((modified, created));
            }
        }
    }
    newest_original(&times).map(|t| DateTime::<Local>::from(t).date_naive())
}

/// 作者が作ったのでないファイルの名前か：セーブと、配った人が足すインターネットのショートカット
/// （ほかの場所から写した作品では、日時だけでは見分けられない）
fn is_added_later(name: &str) -> bool {
    is_save_file_name(name) || name.to_lowercase().ends_with(".url")
}

/// （書いた日時, 作った日時）の並びから、置く前の日付が残っているもののうち、いちばん新しい日時
fn newest_original(times: &[(SystemTime, SystemTime)]) -> Option<SystemTime> {
    let original: Vec<SystemTime> = times
        .iter()
        .filter(|(modified, created)| modified.checked_add(BEFORE_PLACED).is_some_and(|t| t < *created))
        .map(|(modified, _)| *modified)
        .collect();
    if original.len() * 2 < times.len() {
        return None;
    }
    original.into_iter().max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{temp_dir, write_dated};

    #[test]
    fn newest_of_the_original_dates() {
        let at = |days: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(days * 86400);
        let placed = at(1000);
        // あとから書いたもの（セーブ・設定）は数えない
        assert_eq!(
            newest_original(&[(at(10), placed), (at(30), placed), (at(1200), placed)]),
            Some(at(30))
        );
        // 展開しながら書いたもの（日付が残っていない）だけ・半分より多いとき・何もないとき
        let now = placed + Duration::from_secs(5);
        assert_eq!(newest_original(&[(now, placed), (placed, placed)]), None);
        assert_eq!(newest_original(&[(at(10), placed), (now, placed), (now, placed)]), None);
        assert_eq!(newest_original(&[]), None);
        // ちょうど半分なら使う
        assert_eq!(newest_original(&[(at(10), placed), (now, placed)]), Some(at(10)));
    }

    #[test]
    fn date_of_a_work_folder() {
        let d = temp_dir("work-date");
        write_dated(&d.join("架空").join("Game.exe"), "x", "2015-02-03");
        write_dated(&d.join("架空").join("data").join("map.bin"), "x", "2023-11-12");
        // セーブと、配った人が足したものは数えない
        write_dated(&d.join("架空").join("save").join("file1.dat"), "x", "2024-01-01");
        write_dated(&d.join("架空").join("Save01.rvdata2"), "x", "2024-01-02");
        write_dated(&d.join("ここから.URL"), "x", "2024-01-03");
        // 遊んだときに書いた設定
        std::fs::write(d.join("架空").join("config.ini"), "x").unwrap();
        let path = d.to_string_lossy().into_owned();
        assert_eq!(work_date(&path), NaiveDate::from_ymd_opt(2023, 11, 12));
        // アーカイブ・ないもの
        assert_eq!(work_date(&d.join("ここから.URL").to_string_lossy()), None);
        assert_eq!(work_date(&d.join("ない").to_string_lossy()), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
