# 変わったこと

Ludifolio（Windows のアプリと Edge の拡張機能）の版ごとの変わったことです。形は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) に合わせています。版の番号は、Ludifolio の exe（`server/Cargo.toml`）と拡張機能（`extension/package.json`。3.2.0 までは `edge-extension/manifest.json`）の版です。

Release の説明は、ここのその版の欄から作ります。出す前の変更は「未リリース」に書きます。

## [未リリース]

### 修正

- ウイルス対策ソフトなどが `data` のファイル（設定・確かめた対応・目録・印とメモ・AS の結果など）を開いている間に操作すると、読めなかったものを「空」とみなして保存し、前の中身を消すことがあったのを直しました。少し待って読み直し、それでも読めなければ、何も変えずに「読めません」と知らせます。空から始めるのは、中身が壊れていて、写しを横に残せたときだけです
- 重なった作品を消すとき・新しい版を取り込むときに、次のように直しました
  - 残すほうがまだあるかを、1 つ消すたびに確かめます（前は始めるときだけで、消している間に残すほうがなくなると、両方なくなることがありました）
  - 消すフォルダの中に開けない場所があるときは、消しません（前は、そこにあるセーブを見落としたまま消していました）
  - 読み取り専用のセーブがあると、セーブを退避できず、その作品を消せなかったのを直しました
- フォルダの名前を変えた・戻した・消した・新しい版を取り込んだあとで、`data` の記録や確かめた対応（links.json）を書けなかったとき、「失敗」と出て、更新の一覧やライブラリが古いままになるのを直しました。済んだことは済んだこととして扱い、書けなかったものだけを知らせます
- 新しい版の取り込みは、記録やセーブの退避を書けない状態なら、新しい版を置く前に止まるようにしました
- ブックマークを「バックアップから戻す」途中で失敗しても、ブックマークが壊れないようにしました（前は直接上書きしていたので、途中で止まると壊れたファイルが残りました）
- `data` のファイルを保存した直後に電源が落ちても、中身が空にならないように、ディスクに届いたのを待ってから差し替えます
- 処理の途中で窓を閉じてすぐ起動し直すと、前の処理が続いている間に 2 つ目が同じ `data` を使うことがあったのを直しました。前の処理が区切りまで終わるのを待ってから窓を開きます（2 秒より長くかかるときは、そのことを知らせます）
- 新しい版の取り込みが途中で止まった（電源が落ちたなど）ときに残る作業用のフォルダ（`.gpt-import-…`）が、ライブラリや重なった作品に作品として出ていたのを直しました。残っていれば、ライブラリの「集め直す」のあとに場所を知らせます
- 持っている作品が多すぎて AS に渡せないときに、「AS で調べている途中」のまま、届かない結果を待ち続けていたのを直しました
- ブックマークを消す相手が 2 つ以上あるとき、途中の 1 つで失敗すると、先に消した分の結果も出なかったのを直しました。失敗したものは「変えていません」と理由を出し、残りは続けます
- 拡張機能からの通信は、合言葉を確かめてから中身を受け取るようにしました。受け取る大きさの上限も 512 MB から 64 MB に下げました

## [4.1.0] - 2026-12-16

Steam・FANZA・メロンブックスなど、DLsite 以外のお店の番号を扱えるようにした版です。

- 拡張機能の中身は変わっていませんが、版が 4.1.0 になります。更新するときは、`edge://extensions` で「Ludifolio」の「再読み込み」を押します

### 追加

- メロンブックス・とらのあな・Gyutto・Fantia の作品も、番号で扱えるようにしました。「フォルダ名をそろえる」で作品ページの URL を貼ると、`Melonbooks 番号`・`Toranoana 番号`・`Gyutto 番号`・`Fantia 番号` の形の名前になり、正式な作品名をそのお店から取ります。ライブラリの「表紙を取る」も、このお店の表紙を取ります。重なった作品も、この番号で見分けます
- 「フォルダ名をそろえる」で、作品のフォルダの readme などのテキストファイル（`.url` のショートカットも）にお店の作品ページの URL（Steam・FANZA・BOOTH など）があれば、その番号を候補に出すようにしました。ほかの作品の案内のこともあるので、最初からチェックは付きません

### 変更

- ライブラリで、フォルダ名の頭に `Steam 番号`・`FANZA 番号` などお店の番号がある作品を、その番号の作品として扱うようにしました。「番号なし」の絞り込みに入らなくなり、「DLsite」の代わりにそのお店のページを開くボタン（「Steam」「とらのあな」など）が出ます。印とメモも番号で覚えるので、フォルダ名を変えても消えません（前の版で付けた印・メモは、集め直したときに移ります）

### 修正

- 「フォルダ名をそろえる」で、名前の頭に `Steam 番号`・`FANZA 番号`・`BOOTH 番号`・`Getchu 番号`・`DiGiket 番号` があるフォルダが、「RJ番号が決まっていない」として一覧に出ていたのを直しました。お店の番号があるフォルダは、もう対象に出ません。状態の言葉も「番号が決まっていない」にしました

## [4.0.0] - 2026-12-15

名前の整理の版です。データのファイル名が変わるので、大きい番号を上げました。使い方は変わりません。

- 4.0.0 を一度起動すると、`data` のファイルが新しい名前になります。そのあと 3.x に戻すと、設定や目録を読めません（戻すときは、下の「変更」に書いた名前のとおりに、手で前の名前へ戻します）
- 拡張機能の版も 4.0.0 になります。更新するときは、`edge://extensions` で「Ludifolio」の「再読み込み」を押します

### 変更

- 自分で組み立てる人向け：`server/` の crate の名前を `owned-*` から `ludifolio-*` に変えました。`cargo build --release` でできる exe は `server\target\release\ludifolio-bin.exe` になります（これを `Ludifolio.exe` の名前で写すのは今までどおり）。Release の ZIP の `Ludifolio.exe` を使う人には変わりはありません
- 作品名を比べるときの文字の扱い（小文字・大文字・文字と数字）を、前の PowerShell 版に合わせた .NET の表から、ふつうの Unicode の扱いにしました。𠮷 など一部の漢字が、比べるときに消されずに残るようになります。ふだんの作品名では結果は変わりません
- `data` フォルダのファイルの名前から、頭の `owned-` などを外しました（`owned-gui-settings.json` → `settings.json`、`owned-links.json` → `links.json`、`owned-library.json` → `library.json`、`owned-library-notes.json` → `library-notes.json`、`owned-first-run.done` → `first-run.done`、`owned-web-error.log` → `error.log`、`owned-web.lock` → `ludifolio.lock`）。起動すると前の名前のファイルを新しい名前に変えるので、設定や目録はそのまま使えます。不具合を知らせるときに貼る記録は `data\error.log` になります

### 修正

- 設定の画面で、ゲームフォルダを打ち込んで「足す」を押し、足せなかったとき（フルパスでないなど）に、打ち込んだパスが欄から消えていたのを直しました。足せたときだけ欄を空にします

## [3.4.0] - 2026-12-15

### 変更

- 拡張機能を TypeScript で書き直しました（AS Patch Finder を部品に分け、型をきびしく確かめるようにしました）。動きは変わりません。AS Patch Finder の保存（印・手元の版・自動検索の結果）は、そのまま読めます。更新するときは、`edge://extensions` で「Ludifolio」の「再読み込み」を押します

## [3.3.0] - 2026-12-14

### 変更

- **拡張機能のフォルダの名前を `edge-extension` から `extension` に変えました**。更新するときは、`edge://extensions` で「Ludifolio」の「削除」は押さずに、「展開して読み込み」で新しい `extension` フォルダを選び直します。ID が同じなので、AS Patch Finder の保存はそのまま残ります。古い `edge-extension` フォルダは、そのあと消してかまいません（[拡張機能](docs/extension.md#入れ方更新)）
- 拡張機能を WXT という道具で組み立てるようにしました（あとで Firefox にも出せるようにするため）。動きは変わりません。ZIP の `extension` は組み立てた物です。git で入れた人は、`extension` フォルダで `npm ci` → `npm run build` を回し、`extension\.output\chrome-mv3` を読み込みます（[入れ方](docs/install.md#インストール)）
- Edge のブックマークを戻すとき、Edge が終わるのを Ludifolio の中で待つようにしました（前は別のプロセスが待っていました）。待っている様子はブックマークの画面の上の帯に出し、「やめる」も帯のものを使います（[ブックマーク](docs/bookmarks.md)）
- Edge が終わるのを待っている間に Ludifolio の窓を閉じると、確かめてから、戻さずに終わるようにしました（前は Ludifolio を閉じても、裏で待って戻していました）
- Edge が終わるのを待っている間は、ほかの処理（集める・照らし合わせなど）を始められなくなりました

### 削除

- ブックマークの画面の「前回の Edge のブックマークの戻し」の一行をなくしました。結果は、終わったときの知らせの窓と、ブックマークの画面の知らせに出ます

## [3.2.0] - 2026-12-14

### 追加

- 困ったときに見る所をまとめたページを足しました（[困ったとき](docs/troubleshooting.md)）
- 安全にかかわる不具合を、公開せずに知らせる方法を書きました（[SECURITY.md](.github/SECURITY.md)）
- Release の ZIP に、`Ludifolio.exe` に入っているほかのソフトウェアのライセンスの一覧（`THIRD-PARTY-LICENSES.html`）を入れるようにしました
- 使い方のページを Web でも読めるようにしました（[hoyomaru.github.io/ludifolio](https://hoyomaru.github.io/ludifolio/)）
- 拡張機能の入れ方と更新のしかたに、Edge の画面の画像を足しました（[拡張機能](docs/extension.md#入れ方更新)）

### 変更

- 今の Edge には ↻ の印がなく「再読み込み」のボタンなので、使い方の「↻ を押す」を「再読み込みを押す」に直しました
- 拡張機能が古いときにページの上に出る知らせも、「↻（再読み込み）」ではなく「再読み込み」を押すように書き直しました

### 削除

- git で入れた人のための起動 `Ludifolio.bat`（と、それが呼ぶ `owned-start.ps1`）をなくしました。git で使うときは、Release の ZIP の `Ludifolio.exe` を置くか、自分で組み立てて置きます（[入れ方](docs/install.md#インストール)）

## [3.1.0] - 2026-12-14

### 追加

- 使い方を作業ごとのページに分けました（[docs/](docs/README.md)）。README は入口だけにし、画面の画像を置きました
- 「初めて開くときの警告（SmartScreen）」の説明を足しました（[入れ方](docs/install.md#初めて開くときの警告smartscreen)）
- 拡張機能がつながらないときに調べる順の表を足しました（[拡張機能](docs/extension.md#つながらないとき)）
- 不具合を知らせる日本語のフォームを足しました（[issue を作る](https://github.com/Hoyomaru/ludifolio/issues/new/choose)）
- この `CHANGELOG.md` を始めました
- 新しい版のお知らせ：Ludifolio の新しい版が出たかを GitHub に 7 日に 1 回確かめ、出ていれば画面の上に知らせます。初めて開いたときに、確かめてよいかを尋ねます。「設定」に「今すぐ確かめる」があります。版を上げたあとの最初の起動では「vX.Y.Z に更新しました」と 1 回だけ出ます（[設定](docs/install.md#最初に設定)）
- 左のメニューのいちばん下に、今の版を出します
- Ludifolio のアイコン（白い線の L）を作りました。exe・窓・タスクバーと、拡張機能に出ます。exe の「プロパティ」の「詳細」の名前も Ludifolio にしました
- README の頭にバナーを置きました

### 変更

- Ludifolio の exe の版を、拡張機能の版にそろえました（前は exe の中の版が 0.1.0 のままでした）
- 更新のしかたを 1 つに決めました：Ludifolio を終了して、新しい ZIP を**同じフォルダに上書きで展開**し、拡張機能の ↻ を押します（[更新](docs/install.md#更新)）
- 拡張機能の ID を決めました（`kdgnakgbjhejkflgkjcnodfoloahhdjn`）。これからは、置いたフォルダで ID が変わりません
- Release の ZIP を、使う人に要る物だけにしました（`Ludifolio.exe`・`edge-extension`・`docs`・`README.md`・`CHANGELOG.md`・`LICENSE`）。名前は `Ludifolio-<版>-windows-x64.zip` です。同じ物を `Ludifolio-windows-x64.zip` の名前でも付けるので、いつも最新の版を取れるリンクになります
- 開発のための説明は [CONTRIBUTING.md](CONTRIBUTING.md) に移しました

### 注意

- **拡張機能は、↻ ではなく入れ直してください**。ID が変わるので、`edge://extensions` で「Ludifolio」を「削除」してから、「展開して読み込み」で `edge-extension` を選び直します。AS Patch Finder の保存（「確認済み」「見送り」の印・手元の版・自動検索の結果）は引き継がれません。2 つのリストは、Ludifolio の「照らし合わせ」「更新」から AS を開き直すと戻ります
- 前の ZIP にあった `server`・`tests`・`tools` フォルダや `owned-start.ps1`・`Ludifolio.bat` などは、ZIP で使う人には要りません。上書きしても残るので、気になれば消してかまいません（`data` フォルダは消さないでください）

## [3.0.0] - 2026-12-14

### 変更

- 名前を **Ludifolio** に変えました。Windows のアプリ（前は「所持チェック」）、Edge の拡張機能（前は「Game Patch Tools」）、リポジトリ（前は game-patch-tools）が、どれも Ludifolio になります。中身の動きは 2.2.0 と同じです
- exe は `Ludifolio.exe`、git で入れた人の起動は `Ludifolio.bat` になりました。デスクトップの「所持チェック」のショートカットは、初めて開いたときに「Ludifolio」に置き換えます
- 個人のデータを、exe の横の `data` フォルダにまとめました。前の置き場に残っている物は、起動のときに移します

### 注意

- ZIP の中のフォルダの名前が `ludifolio` に変わりました。くわしい更新の順番は [v3.0.0 の Release](https://github.com/Hoyomaru/ludifolio/releases/tag/v3.0.0) にあります
- 拡張機能はフォルダの場所が変わるので入れ直します。拡張機能の保存は引き継がれません

## それより前

2.2.0 までの変わったことは、[GitHub の Releases](https://github.com/Hoyomaru/ludifolio/releases) にあります。

[未リリース]: https://github.com/Hoyomaru/ludifolio/compare/v4.1.0...HEAD
[4.1.0]: https://github.com/Hoyomaru/ludifolio/compare/v4.0.0...v4.1.0
[4.0.0]: https://github.com/Hoyomaru/ludifolio/compare/v3.4.0...v4.0.0
[3.4.0]: https://github.com/Hoyomaru/ludifolio/compare/v3.3.0...v3.4.0
[3.3.0]: https://github.com/Hoyomaru/ludifolio/compare/v3.2.0...v3.3.0
[3.2.0]: https://github.com/Hoyomaru/ludifolio/compare/v3.1.0...v3.2.0
[3.1.0]: https://github.com/Hoyomaru/ludifolio/compare/v3.0.0...v3.1.0
[3.0.0]: https://github.com/Hoyomaru/ludifolio/releases/tag/v3.0.0
