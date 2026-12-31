# AGENTS.md — ludifolio

AI のエージェント（Claude Code・Codex など）がこのリポジトリで作業するときの手引き。Claude Code は `CLAUDE.md` からこのファイルを読む。
決まった作業の手順は `.agents/skills/`（版を出す・PR を出す・画面を写す）、人が AI に頼むときの例は `docs/dev/prompts.md` にある。

Ludifolio は 2 つでできている（ほかに、作品を Playnite に並べるプラグインが `playnite/` に（C#）、Heronite に並べる拡張機能が `heronite/` に（JavaScript）ある）。

- Windows のアプリ `Ludifolio.exe`（`server/`。Rust。画面は GPUI の窓で、HTTP は拡張機能などのための 3 本だけ受ける）
- Edge の拡張機能「Ludifolio」（`extension/`。TypeScript。WXT で組み立てる。AS Patch Finder とブックマーク係）

使い方は README.md と docs/、ファイルの役割（どの画面がどのファイルか）・文字コード・テストは CONTRIBUTING.md、前に決めたこととそのわけは docs/dev/history.md にある。触る前に CONTRIBUTING.md を読む。

## 確かめるコマンド

変えたら push の前にこれを通す（CI と同じもの）。

```
cd extension && npm ci && cd ..   # 拡張機能の依存（最初と、package-lock.json が変わったとき）
node --test "tests/*.test.js"   # 手元の片付け（tools/clean.js）と Heronite の拡張機能（heronite/）のテスト
npx --yes @biomejs/biome@2.6.11 lint   # JS の lint
cd extension && npm test && npm run typecheck && npm run build && cd ..   # 拡張機能のテスト（Vitest。extension/tests）・型（TypeScript。strict）・組み立て（WXT。.output/chrome-mv3）
dotnet build playnite -c Release && dotnet test playnite/tests   # Playnite のプラグイン（playnite/ か playnite.json の形を変えたとき。.NET SDK 10 以上）
```

Rust 版のサーバー（`server/`）を変えたら、fmt・clippy と、直したクレートのテストを通す（`cargo nextest run --lib -E "package(ludifolio-gui)"`。回し方は CONTRIBUTING.md の「テスト」）。全体のテストは CI が回すので、手元では、起動・終わり方か、いくつものクレートにまたがる所を直したときだけ回す（`cargo nextest run`）。型のある操作と HTTP の 3 本（as-results・show・ping）は `server/crates/app/tests/`（exe を起動せず、画面と同じ操作や dispatch を直接呼ぶ）、exe そのものの動き（起動・二重起動・終わり方）は `server/crates/bin/tests/`（cargo が組み立てた exe をふだんと同じ形で起動する）。

## 進め方

- main へ直接 push しない（ルールセットで止まる）。ブランチを切って PR を作る。
- 必須のチェック `js`・`build`・`rust`・`linux` が通ると auto-merge でマージされる（`gh pr merge --auto --squash`）。テストが落ちている PR に auto-merge を付けない。
- squash でマージされ、PR のタイトルと本文がそのままコミットになる。タイトルは「領域：何をするか（補足）」、本文は「## 内容」と「## 確かめたこと（手元）」。
- Dependabot の PR は、メジャーと `wxt`・`gpui-kit` 以外は CI が通れば自動でマージされる（`.github/workflows/dependabot-auto-merge.yml`）。
- 手元の重い組み立て（全体の clippy・全体のテスト・`--release`）は、1 つずつ回す。始める前に、ほかの cargo が動いていないかを `tasklist` で見て（`cargo.exe`。ほかのプロジェクトの物も）、動いていたら 10 分までは終わるのを待つ。重なるとメモリの空きがほとんどなくなる。10 分たっても終わらなければ、並べる数を減らして回す（環境変数 `CARGO_BUILD_JOBS=4`）。
- CI と Release を待つときは、待つコマンドを 1 本だけ裏で動かし、その間に次の作業を進める（`gh pr checks <PRの番号> --watch --fail-fast`、`gh run watch <実行の番号> --exit-status`）。`sleep` をはさんで何度も見に行かない。
  - 終わったら呼び戻される形で動かす（Claude Code なら Bash の `run_in_background`）。セッションを読む呼び出し（fastsh の `session` の `read` など）で終わりを待つと、その間は何もできない。次にすることがなければ、待っていることを伝えて手番を終える（終われば呼び戻される）。
  - 待つ呼び出しは、ほかの呼び出しと同じ束（1 回の返事で並べて出すもの）に入れない。束の中は順に動くことがあり、後ろの呼び出しが、待ちが終わるまで始まらない。
- 文章（README・docs・コメント・PR）は日本語で、むずかしい言葉を避けて書く。ファイルを足したら CONTRIBUTING.md の「ファイル」の表も直す。
- 画面のボタンの名前や動きを変えたら、docs の使い方のページも同じ PR で直す（docs はボタンの名前を画面と同じ字で書いている。前の名前で探して直す）。
- 画面や部品を足す・直すときは、CONTRIBUTING.md の「画面の決まり」に合わせる（飾りと説明を減らす・ボタンは何をどうするかを書く・札は例外だけ・行の全体を押せる）。
- 使う人に見える変更は、CHANGELOG.md の「未リリース」に書く。版を上げたら、Release（タグと GitHub の Release）も出す（`.agents/skills/release`）。
- 画面の画像やテストのデータは、作品名・表紙・番号をすべて作り物にする。画面を写すときは、ほかの窓が写らない方法で写す（`.agents/skills/screenshot`）。

## 気をつけること

- Rust のコメントに出てくる `owned-*.ps1` の名前は、書き直す元にした前の PowerShell 版のもの（消した。git の履歴にある）。
- PowerShell（`*.ps1`）と bat のファイルは足さない（`repo_files.rs` が落ちる）。手元の道具は Node（`tools/*.js`。テストは `tests/*.test.js`。拡張機能のテストは `extension/tests/` の Vitest）か Rust で書く。テストの作り物も `powershell.exe` を呼ばない（`cmd.exe` や Rust で書く）。
- exe を起動するテスト（`server/crates/bin/tests/`）は、テストごとに別の port を使う（同じプロセスの中で同時に動く）。新しく足すときもほかと重ならない port にする（今は 18820〜18829）。
- 裏の処理を足すときは、結果の型（`JobResult` を付けた struct。`camelCase`）を作り、`app.jobs.start_for::<型>` で始めて `JobId<型>` を返す。処理・後始末はその型を `into_value()` で返す。画面は `job::start_with` で型のまま受け取る（`v["名前"]` のように JSON を名前で読まない）。
- `data\playnite.json` の形は、書く側（`server/crates/core/src/playnite.rs`）と読む側（`playnite/Catalog.cs`・`heronite/main.js`）を同じ PR で直す。逆向きの `data\playnite-played.json`（書くのは `playnite/Played.cs`、読むのは同じ `playnite.rs`）も同じ。プラグインの番号（`Id`）は変えない（使っている人の Playnite の作品が、このプラグインのものでなくなる）。
- 作品のフォルダを動かす・消す操作を足すときは、最後に `after_folder_changes`（`server/crates/app/src/changes.rs`）を呼ぶ。呼ばないと、ほかの画面に前の場所が残る。
- テストにドライブ文字（`E:` など）を決め打ちしない（CI で落ちる）。
- 個人のデータ（`.gitignore` に並んでいるもの：設定・ライブラリの目録・ブックマークの写し・セーブの退避など）はコミットしない。テストのデータは作り物（架空の作品名・番号）だけを使う。
- `bookmark-backups/` は「消したブックマーク＝持っている作品」の判定に使う。片付けや削除を勝手にしない。
- 拡張機能（AS Patch Finder の本体 `extension/lib/apf/` を含む。TypeScript で書き、ブラウザの API は `wxt/browser` の `browser` を使う）を変えたら `extension/package.json` の `version` を上げる（WXT が manifest の版にする。`server/Cargo.toml` の `[workspace.package]` の `version` も同じ版にする。ちがうと `repo_files.rs` が落ちる）（Ludifolio がこの版を URL に付け、「再読み込み」を押し忘れた拡張機能が「古い」と知らせる）。
- `extension/wxt.config.ts` の `key` は消さない・作り直さない（拡張機能の ID が変わり、保存が読めなくなる。`repo_files.rs` が確かめる）。
- 拡張機能の組み立てた物（`extension/.output/`）は git に入れない。Release の ZIP には `release.yml` が組み立てて入れる。WXT の `entrypoints/` のファイルは組み立てのときに Node で読まれるので、ページやブラウザを触る処理は `main()` の中に書く（外に書くと組み立てが落ちる）。WXT は 0.x なので、上げるときは手で確かめる（Dependabot も自動でマージしない）。
- AS Patch Finder の保存（`auto`）を変えるときは、必ず `mutateAuto(a => …)` を通す（読み直してから書く）。`auto` を直接書き換えて保存すると、AS のタブを 2 つ開いたときに、もう片方の結果や設定を消す。
- 「開けないフォルダ」のテストを作るときは、`icacls` で自分に読めない（deny）を付けて作り、`finally` で外す。外さないと一時フォルダを消せない。
