// 起動の引数。前の版（owned-web.ps1）の param と同じ名前・同じ既定値（PowerShell と同じく、名前の大文字小文字は区別しない）。
// -Work と -BackupSaves は、Playnite のプラグインが使う（playnite/LudifolioPlugin.cs）。
// exe を起動するテストは、この引数で exe を起動する（server/crates/bin/tests/common/mod.rs の Server::start）

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Args {
    /// 設定・記録・バックアップの置き場。None なら Ludifolio の置き場（拡張機能 extension/ のある場所）
    pub data_dir: Option<PathBuf>,
    /// 0 なら 8731〜8740 の空いているもの
    pub port: u16,
    /// 窓（GPUI の画面）を開かない（テスト用）
    pub no_browser: bool,
    /// 窓を開かないとき（-NoBrowser）、合図（/api/ping）がこの秒数途絶えたら終わる
    pub idle_seconds: u64,
    /// ブックマークを直接書き換える前のブラウザの起動確認を飛ばす（テスト用）
    pub skip_browser_check: bool,
    /// DLsite の検索と作品名を <DataDir>\fake-dlsite.json の答えにする（テスト用）
    pub fake_dlsite: bool,
    /// 重なった作品を消すとき、ごみ箱を使わない（テスト用）
    pub no_recycle: bool,
    /// ライブラリの「起動」で、起動せずに <DataDir>\fake-launch.txt に書く（テスト用）
    pub fake_launch: bool,
    /// -FakeLaunch のとき、ゲームの代わりにこの秒数動くものを起動する（テスト用）
    pub fake_play_seconds: u64,
    /// 遊んでいるゲームが動いているかを確かめる間（秒）
    pub play_poll_seconds: u64,
    /// 終わるとき、動いている処理が区切りまで進むのをこの秒数まで待つ
    pub quit_wait_seconds: u64,
    /// playnite.json の元のファイルが変わったかを見る間（ミリ秒）。起動の引数にはなく、テストだけが短くする
    pub playnite_look_ms: u64,
    /// DLsite の更新情報を尋ねる作品があるかを見る間（ミリ秒）。これも、テストだけが短くする
    pub dlsite_look_ms: u64,
    /// ライブラリで、この作品だけを出して開く（作品の鍵。もう動いていれば、そちらに渡す）
    pub work: Option<String>,
    /// 窓を開かず、この作品（フォルダ）のセーブを退避して終わる（遊び終わったとき。設定で切ってあれば何もしない）
    pub backup_saves: Option<String>,
}

impl Default for Args {
    fn default() -> Self {
        Args {
            data_dir: None,
            port: 0,
            no_browser: false,
            idle_seconds: 90,
            skip_browser_check: false,
            fake_dlsite: false,
            no_recycle: false,
            fake_launch: false,
            fake_play_seconds: 0,
            play_poll_seconds: 5,
            quit_wait_seconds: 1800,
            playnite_look_ms: 2000,
            dlsite_look_ms: 60_000,
            work: None,
            backup_saves: None,
        }
    }
}

fn number<T: std::str::FromStr>(name: &str, value: Option<String>) -> Result<T, String> {
    let v = value.ok_or_else(|| format!("-{name} の値がありません"))?;
    v.trim().parse::<T>().map_err(|_| format!("-{name} の値が数ではありません: {v}"))
}

/// 引数を読む（exe の名前は含めない）
pub fn parse<I: IntoIterator<Item = String>>(items: I) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = items.into_iter();
    while let Some(raw) = it.next() {
        let Some(name) = raw.strip_prefix('-') else {
            return Err(format!("知らない引数です: {raw}"));
        };
        match name.to_ascii_lowercase().as_str() {
            "datadir" => {
                let v = it.next().ok_or("-DataDir の値がありません")?;
                a.data_dir = Some(PathBuf::from(v));
            }
            "port" => a.port = number("Port", it.next())?,
            "nobrowser" => a.no_browser = true,
            "idleseconds" => a.idle_seconds = number("IdleSeconds", it.next())?,
            "skipbrowsercheck" => a.skip_browser_check = true,
            "fakedlsite" => a.fake_dlsite = true,
            "norecycle" => a.no_recycle = true,
            "fakelaunch" => a.fake_launch = true,
            "fakeplayseconds" => a.fake_play_seconds = number("FakePlaySeconds", it.next())?,
            "playpollseconds" => a.play_poll_seconds = number("PlayPollSeconds", it.next())?,
            "quitwaitseconds" => a.quit_wait_seconds = number("QuitWaitSeconds", it.next())?,
            "work" => a.work = Some(it.next().filter(|v| !v.trim().is_empty()).ok_or("-Work の値がありません")?),
            "backupsaves" => a.backup_saves = Some(it.next().filter(|v| !v.trim().is_empty()).ok_or("-BackupSaves の値がありません")?),
            _ => return Err(format!("知らない引数です: {raw}")),
        }
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Result<Args, String> {
        parse(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn defaults() {
        let a = p(&[]).unwrap();
        assert_eq!(a.port, 0);
        assert_eq!(a.idle_seconds, 90);
        assert_eq!(a.play_poll_seconds, 5);
        assert_eq!(a.quit_wait_seconds, 1800);
        assert!(!a.no_browser);
        assert!(a.data_dir.is_none());
    }

    #[test]
    fn same_names_as_powershell_any_case() {
        let a = p(&[
            "-DataDir",
            r"C:\架空\データ",
            "-port",
            "18731",
            "-NoBrowser",
            "-IDLESECONDS",
            "3",
            "-FakeDLsite",
            "-NoRecycle",
            "-FakeLaunch",
            "-FakePlaySeconds",
            "2",
            "-PlayPollSeconds",
            "1",
            "-QuitWaitSeconds",
            "60",
            "-SkipBrowserCheck",
        ])
        .unwrap();
        assert_eq!(a.data_dir.unwrap(), PathBuf::from(r"C:\架空\データ"));
        assert_eq!(a.port, 18731);
        assert!(a.no_browser && a.fake_dlsite && a.no_recycle && a.fake_launch && a.skip_browser_check);
        // 段 7 の -Gui は、GPUI がふつうになったのでなくした。-TestApi も、HTTP で受けるのを 3 本だけにしたのでなくした
        assert!(p(&["-Gui"]).is_err());
        assert!(p(&["-TestApi"]).is_err());
        assert_eq!(
            (a.idle_seconds, a.fake_play_seconds, a.play_poll_seconds, a.quit_wait_seconds),
            (3, 2, 1, 60)
        );
    }

    #[test]
    fn work_is_a_key() {
        for key in ["RJ01000060", "Steam 1234560", r"path:c:\架空\番号のない庭"] {
            assert_eq!(p(&["-Work", key]).unwrap().work.as_deref(), Some(key));
        }
        assert!(p(&["-Work"]).is_err());
        assert!(p(&["-Work", " "]).is_err());
        assert_eq!(p(&[]).unwrap().work, None);
        let dir = r"C:\架空\番号のない庭";
        assert_eq!(p(&["-BackupSaves", dir]).unwrap().backup_saves.as_deref(), Some(dir));
        assert!(p(&["-BackupSaves"]).is_err());
    }

    #[test]
    fn rejects_unknown_and_bad_numbers() {
        assert!(p(&["-Nope"]).is_err());
        assert!(p(&["stray"]).is_err());
        assert!(p(&["-Port", "x"]).is_err());
        assert!(p(&["-Port"]).is_err());
        assert!(p(&["-DataDir"]).is_err());
    }
}
