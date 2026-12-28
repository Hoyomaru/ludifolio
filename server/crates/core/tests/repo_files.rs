// リポジトリの形のテスト：入れ忘れ・起動ファイル・もうないファイル（前は tests/owned-repo.Tests.ps1）。
// サーバーの中身とは関係ないが、Linux でも回る core のテストに置く（CI の linux ジョブと Windows の rust ジョブの両方で回る。文書だけの PR では linux だけ）。
// Pester の Describe 1 つを #[test] のまとまりにし、It は 1 つずつ #[test] にした（前の結果を使わないので）

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// リポジトリの根
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap()
}

/// 根からの相対パス（区切りは /）
fn rel(p: &Path) -> String {
    p.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/")
}

/// フォルダの中のファイルを全部（下も）。skip に当たる名前のフォルダには入らない
fn files_under(dir: &Path, skip: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.filter_map(Result::ok) {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if !skip(&name) {
                files_under(&p, skip, out);
            }
        } else {
            out.push(p);
        }
    }
}

/// git check-ignore に当たるもの（パスは根からの相対）。
/// --no-index：もう git に入れた（add した）物も、.gitignore だけで見る（入れる前の手元と同じ答えにする）
fn ignored(paths: &[String]) -> Vec<String> {
    let mut c = Command::new("git")
        .arg("-C")
        .arg(root())
        .args(["check-ignore", "--no-index", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git がありません");
    c.stdin.take().unwrap().write_all(paths.join("\n").as_bytes()).unwrap();
    let out = c.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()
}

// ---------- Describe: リポジトリに入れるファイル ----------

#[test]
fn source_files_are_not_ignored() {
    // It: 拡張機能（組み立てる前の元）と画面（GPUI）のファイルは、どれも .gitignore に当たらない
    // Windows の git は大文字・小文字を区別しないので、「Bookmarks*」が前の Web 版の bookmarks.js に当たったことがある
    // 拡張機能の組み立てた物（.output）・WXT が作る型（.wxt）・npm の依存（node_modules）は入れない物なので見ない
    let mut files = Vec::new();
    files_under(
        &root().join("extension"),
        &|n| [".output", ".wxt", "node_modules"].contains(&n),
        &mut files,
    );
    files_under(
        &root().join("server").join("crates").join("gui").join("src"),
        &|_| false,
        &mut files,
    );
    assert!(!files.is_empty());
    let names: Vec<String> = files.iter().map(|p| rel(p)).collect();
    assert_eq!(ignored(&names), Vec::<String>::new());
}

// ---------- Describe: 起動ファイル ----------

#[test]
fn git_launcher_is_gone() {
    // It: git で入れた人の起動（Ludifolio.bat・owned-start.ps1）と、Pester を回す test.ps1 はもうない。
    // 使うのは Release の Ludifolio.exe か、自分で組み立てた exe だけ
    for name in ["Ludifolio.bat", "owned-start.ps1", "test.ps1", "tests/owned-start.Tests.ps1"] {
        assert!(!root().join(name).exists(), "{name} が残っている");
    }
}

#[test]
fn no_powershell_or_bat_files() {
    // It: PowerShell と bat のファイルはもうない（最後の片付けも Node の tools/clean.js にした）。
    // 足すと、5.1 の文字コード（BOM）・書き方の決まりがまた要る
    let skip = |n: &str| [".git", "target", "node_modules"].contains(&n);
    let mut files = Vec::new();
    files_under(&root(), &skip, &mut files);
    let left: Vec<String> = files
        .iter()
        .filter(|p| {
            p.extension()
                .is_some_and(|e| ["ps1", "psm1", "bat", "cmd"].iter().any(|x| e.eq_ignore_ascii_case(x)))
        })
        .map(|p| rel(p))
        .collect();
    assert_eq!(left, Vec::<String>::new());
}

#[test]
fn built_exe_and_first_run_mark_are_ignored() {
    // It: Ludifolio.exe（Rust 版を組み立てた物か Release の物）と、初回の印は git に入れない
    let names = vec!["Ludifolio.exe".to_string(), "owned-first-run.done".to_string()];
    assert_eq!(ignored(&names).len(), 2);
}

#[test]
fn data_dir_is_ignored() {
    // It: 個人のデータの置き場（exe の横の data\）は、中身ごと git に入れない
    let names = vec![
        "data/settings.json".to_string(),
        "data/covers/index.json".to_string(),
        "data/bookmark-backups/Bookmarks-Edge-1".to_string(),
    ];
    assert_eq!(ignored(&names).len(), 3);
}

#[test]
fn csharp_launcher_is_gone() {
    // It: C# の起動役（owned-launcher.cs・owned-launcher.ps1）はもうない
    assert!(!root().join("owned-launcher.cs").exists());
    assert!(!root().join("owned-launcher.ps1").exists());
}

#[test]
fn winforms_and_trial_launcher_are_gone() {
    // It: WinForms 版（owned-gui.ps1）と、試し用の起動ファイルはもうない
    assert!(!root().join("owned-gui.ps1").exists());
    assert!(!root().join("Ludifolio（新しい画面）.bat").exists());
}

#[test]
fn no_guide_to_removed_files() {
    // It: もうないファイルを案内しているところがない（docs/dev の設計の記録は除く。docs の使い方のページは見る）
    let gone = regex::Regex::new(concat!(
        r"owned-gui\.ps1|新しい画面）\.bat|WinForms|owned-launcher\.(cs|ps1)|check-owned\.ps1|owned-restore\.ps1|clean\.ps1|",
        r"owned-(web|web-core|web-routes|web-tools|web-library|jobs|core|identify|rename|stores|dedupe|updates|import|library)\.ps1"
    ))
    .unwrap();
    // Rust のコメント（*.rs）は前の版の名前を「元にしたもの」として書くので見ない
    let skip = |n: &str| {
        [
            ".git",
            "dev",
            ".claude",
            ".superpowers",
            ".impeccable",
            "node_modules",
            "bookmark-backups",
            "rename-logs",
            "target",
        ]
        .contains(&n)
    };
    let mut files = Vec::new();
    files_under(&root(), &skip, &mut files);
    let exts = ["ps1", "bat", "js", "md", "html", "css", "json"];
    let hits: Vec<String> = files
        .iter()
        .filter(|p| {
            p.extension()
                .is_some_and(|e| exts.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()))
        })
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|t| gone.is_match(&t)))
        .map(|p| rel(p))
        .collect();
    assert_eq!(hits.join(", "), "");
}

#[test]
fn exe_and_extension_versions_match() {
    // It: exe の版（server/Cargo.toml の workspace の版）と拡張機能の版（extension/package.json。WXT が manifest の版にする）が同じ。
    // 新しい版の知らせは exe の版と GitHub のタグを比べ、タグは拡張機能の版と同じにする（release.yml が確かめる）
    let package: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root().join("extension/package.json")).unwrap()).unwrap();
    let cargo = std::fs::read_to_string(root().join("server/Cargo.toml")).unwrap();
    let workspace = cargo.split("[workspace.package]").nth(1).expect("[workspace.package] がない");
    let version = workspace
        .lines()
        .find_map(|l| l.trim().strip_prefix("version = \"").and_then(|r| r.strip_suffix('"')))
        .expect("[workspace.package] に version がない");
    assert_eq!(
        version,
        package["version"].as_str().unwrap(),
        "server/Cargo.toml の版と extension/package.json の版をそろえてください"
    );
}

#[test]
fn only_the_exe_crate_has_the_release_version() {
    // It: 版（workspace の版）を使うのは exe の crates/bin だけ。ほかのクレートは 0.0.0 のまま。
    // クレートの版が変わると、cargo は中身が同じでも全部を組み立て直し、前の組み立て結果も target に残す
    let crates = root().join("server/crates");
    let mut seen = 0;
    for dir in std::fs::read_dir(&crates).unwrap() {
        let name = dir.unwrap().file_name().into_string().unwrap();
        let Ok(toml) = std::fs::read_to_string(crates.join(&name).join("Cargo.toml")) else {
            continue;
        };
        seen += 1;
        let want = if name == "bin" {
            "version.workspace = true"
        } else {
            "version = \"0.0.0\""
        };
        assert!(
            toml.lines().any(|l| l.trim() == want),
            "crates/{name}/Cargo.toml の版は「{want}」にしてください"
        );
    }
    assert!(seen >= 7, "server/crates のクレートを読めていない（{seen}）");
}

#[test]
fn playnite_plugin_id_is_kept() {
    // It: Playnite のプラグインの番号が、はじめのままで、2 か所でそろっている。
    // 変えると、使っている人の Playnite に入っている作品が、このプラグインのものでなくなる
    const ID: &str = "f925e9ab-5cad-4eba-9c1d-95f77b73bab4";
    for name in ["playnite/LudifolioPlugin.cs", "playnite/extension.yaml"] {
        let text = std::fs::read_to_string(root().join(name)).unwrap();
        assert!(text.contains(ID), "{name} の番号が変わっている");
    }
}

#[test]
fn extension_key_is_kept() {
    // It: 拡張機能の manifest の設定（extension/wxt.config.ts）に、ID を決める key（3.1.0 で入れた公開鍵）がそのまま入っている。
    // key を消す・作り直すと ID が変わり、使っている人の拡張機能の保存が読めなくなる
    let text = std::fs::read_to_string(root().join("extension/wxt.config.ts")).unwrap();
    let key = regex::Regex::new(r"'(MIIB[A-Za-z0-9+/=]+)'")
        .unwrap()
        .captures(&text)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    assert!(
        key.ends_with("yK4z2D34ss7qli6bl80PoqMJq8DTfuf1wwIDAQAB"),
        "extension/wxt.config.ts の key が 3.1.0 のものと違う"
    );
    assert!(
        text.contains("key: KEY"),
        "extension/wxt.config.ts で key を manifest に入れていない"
    );
}

#[test]
fn doc_links_point_to_committed_files() {
    // It: README・CONTRIBUTING・docs の中の相対リンクの先があり、.gitignore に当たらない（リポジトリに入る）。
    // docs/bookmarks.md が「Bookmarks*」に当たって入っておらず、GitHub と Pages でリンクが切れていたことがある
    let mut pages = vec![root().join("README.md"), root().join("CONTRIBUTING.md")];
    files_under(&root().join("docs"), &|n| n == "dev", &mut pages);
    pages.retain(|p| p.extension().is_some_and(|e| e == "md"));
    let link = regex::Regex::new(r"\]\(([^)#\s]+)(?:#[^)]*)?\)").unwrap();
    let mut missing = Vec::new();
    let mut targets = Vec::new();
    for page in &pages {
        let text = std::fs::read_to_string(page).unwrap();
        for c in link.captures_iter(&text) {
            let to = &c[1];
            if to.contains(':') {
                continue; // https: など
            }
            let path = page.parent().unwrap().join(to);
            match path.canonicalize() {
                Ok(p) => targets.push(rel(&p)),
                Err(_) => missing.push(format!("{} → {to}", rel(page))),
            }
        }
    }
    assert_eq!(missing, Vec::<String>::new(), "リンクの先がない");
    targets.sort();
    targets.dedup();
    assert_eq!(ignored(&targets), Vec::<String>::new(), "リンクの先が .gitignore に当たる");
}
