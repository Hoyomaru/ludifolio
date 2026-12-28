---
name: release
description: ludifolio の新しい版（vX.Y.Z）を出す手順。版の番号をそろえ、CHANGELOG を版の欄にし、タグを push して Release を出す。版を上げるときや「リリースして」と頼まれたときに使う。
---

# 版を出す

くわしくは `CONTRIBUTING.md` の「版を出す」。ここは順番だけ。

1. 版の番号を決める（拡張機能や画面の振る舞いが変わる → 小さい番号、壊れる変更 → 大きい番号）
2. 番号をそろえる（ちがうと `repo_files.rs` が落ちる）
   - `extension/package.json` の `version`（WXT が manifest の版にする）
   - `server/Cargo.toml` の `[workspace.package]` の `version`（`server/Cargo.lock` も `cargo build` で直る）
   - Playnite のプラグイン（`playnite/`）を前の版から変えていれば、`playnite/extension.yaml` の `Version` も上げる（Ludifolio の版とは別の番号）
3. `CHANGELOG.md` の「## [未リリース]」を「## [X.Y.Z] - YYYY-MM-DD」に変え、上に空の「## [未リリース]」を作る。いちばん下のリンクの行も足す
   - 欄の中身は使う人に向けて書く（Release の説明になる）。中身が空なら先に埋める
4. 2 と 3 を PR にしてマージする（`.agents/skills/pr`）。題は「リリース：CHANGELOG の未リリースを X.Y.Z にする」
5. main を最新にして、注釈付きのタグを付けて push する
   ```
   git switch main && git pull --ff-only
   git tag -a vX.Y.Z -m vX.Y.Z
   git push origin vX.Y.Z
   ```
6. `.github/workflows/release.yml` が動き、exe を組み立て、ライセンスの一覧（`cargo about`）を作り、ZIP を 2 つ付けて Release を公開する。約 15 分かかるので、`gh run watch <実行の番号> --exit-status` を、終わったら呼び戻される形で裏に 1 本だけ出し（Claude Code なら Bash の `run_in_background`）、待たずに 8 か次の作業へ進む。終わったら 7 を確かめ、失敗したらログを読む
   - タグと組み立てた manifest の版がちがう、または CHANGELOG に欄がないと、何も作らずに止まる
7. Release のページで、ZIP が 2 つ（`Ludifolio-X.Y.Z-windows-x64.zip`・`Ludifolio-windows-x64.zip`）あることを確かめる
8. `node tools/clean.js` で、マージ済みのブランチと、もう使わない組み立て結果（`server\target` の古い物）を片付ける。cargo が動いていないときに回す

## 気をつけること

- 拡張機能（`extension/`）を変えたのに版を上げ忘れると、使う人に「再読み込み」の知らせが出ない
- `extension/wxt.config.ts` の `key` は消さない・作り直さない
- `v*` のタグは、あとから付け替え・削除ができない（ルールセット `protect-release-tags`）。押す前に、main が最新で、版と CHANGELOG の欄がそろっているかを見る
- ZIP を付け直すときは、Actions の画面で「Release」をタグを指定して動かす（ZIP は置き換え、説明はそのまま）
