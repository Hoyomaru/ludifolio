---
name: pr
description: ludifolio で変更を PR にしてマージまで運ぶ手順。ブランチ・テスト・PR のタイトルと本文の形・auto-merge。コードや文書を変えて push するときに使う。
---

# PR を出す

1. main から作業のブランチを切る（main へ直接 push しない。ルールセットで止まる）
   - 名前は `領域/短い説明`（例：`docs/pages`、`ci/docs-skip-and-licenses`）
2. 変える。ファイルを足したら `CONTRIBUTING.md` の「ファイル」の表も、画面のボタンや動きを変えたら `docs/` のページも直す。使う人に見える変更は `CHANGELOG.md` の「未リリース」に書く
3. push の前に確かめる
   - いつも：`node --test "tests/*.test.js"` と、`extension` で `npm test`
   - 拡張機能（TypeScript）や `tools/` の JS を変えたら：`npx --yes @biomejs/biome@2.6.11 lint`・`extension` で `npm run typecheck`・`npm run build`
   - `server/` を変えたら：`server/` で `cargo fmt --check`・`cargo clippy --all-targets -- -D warnings`・直したクレートのテスト（`cargo nextest run --lib -E "package(ludifolio-gui)"`。関係する `tests/` のファイルは `--test import` のように足す）。全体のテスト（`cargo nextest run`）は CI が回すので、手元では、起動・終わり方か、いくつものクレートにまたがる所を直したときだけ
   - 文書だけなら：`server/` で `cargo test --test repo_files`（もうないファイルを案内していないか。`-p` は付けない。付けると依存を作り直す）
4. PR を作る
   - タイトル：「領域：何をするか（補足）」（例：「文書：README の注意を枠にし、困ったときのページと SECURITY.md を足す」）
   - 本文：「## 内容」と「## 確かめたこと（手元）」。日本語で、むずかしい言葉を避ける。手元で確かめられなかったことは、そう書く
   - squash でマージされ、タイトルと本文がそのままコミットになる
5. 手元のテストが通っていれば `gh pr merge <番号> --auto --squash`。必須のチェック `js`・`build`・`rust`・`linux` が通るとマージされる。落ちている PR に auto-merge を付けない
   - 待つときは `gh pr checks <番号> --watch --fail-fast` を、終わったら呼び戻される形で裏に 1 本だけ出し（Claude Code なら Bash の `run_in_background`）、その間に次の作業を進める。終わったら `gh pr view <番号> --json state` でマージされたかを見る
6. マージされたら、main を取り込み、作業のブランチを消す（`git switch main && git pull --ff-only && git branch -D <ブランチ>`）

## 気をつけること

- 変わったのが文書だけ（`docs/`・`*.md`・`LICENSE`・`.agents/`・`.claude/`・`.github/SECURITY.md`・`.github/ISSUE_TEMPLATE/`）なら、CI は `build`・`rust` を飛ばす（1 分かからずに終わる）。飛ばしても「通った」扱い
- PR をいくつも積んだときは、下から 1 つずつマージする
- 個人のデータ（`.gitignore` に並んでいる物）はコミットしない
