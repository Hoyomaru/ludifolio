# 開発の経緯

大きな作り替えで決めたことと、そのわけの記録です。1〜4 はもとは作業ごとの設計書でしたが、どれも終わったので、今も役に立つことだけをここにまとめました。段ごとの細かい手順や表は、git の履歴（2026-12-15 より前の `docs/dev/`）にあります。今の形は [CONTRIBUTING.md](../../CONTRIBUTING.md) にあります。

| 時期 | したこと | PR |
|---|---|---|
| 2026-12-13〜14 | サーバーを Rust の Workspace に分け、Linux でも回る CI にし、Pester を Rust のテストにし、画面を GPUI にした | #52〜 |
| 2026-12-14 | Edge のブックマークを戻す処理を、別プロセスから同じプロセスの中にした | #117 |
| 2026-12-14 | HTTP で受ける道順を 3 本だけにし、`-TestApi` をなくした | #121 |
| 2026-12-14 | 拡張機能を WXT と TypeScript にした（Firefox は後回し） | #122〜#127 |
| 2026-12-15 | クレートとデータのファイルの名前から「owned-」を外し、文字の扱いを Unicode にした（v4.0.0） | #150〜#152 |
| 2026-12-23〜24 | 3.x 以前からの引っ越しと、Edge を待って戻す処理をなくした（v4.2.0・v4.2.1） | #176・#181 |

## 1. Rust の整理・GPUI の画面・CI（2026-12-13〜14）

### 決めたこと

- 画面を GPUI に移すかは、小さな試作（スパイク）で決めた。合格しなければ、画面は前の Web（Edge のアプリ窓）のままにして、Workspace 化と CI とテストの引っ越しだけをするつもりだった。試作は合格した
- 移す途中は動きを変えなかった。動きの変更（戻す処理を中で行う など）は、移し終わってから別に決めた（下の 2・3）
- 前のデータ（設定・目録・`covers/`・`bookmark-backups/`・`rename-logs/`・`save-backups/` など）は、そのまま読み書きできるようにした。設定は知らない項目も残し、鍵の大文字小文字を区別せず、BOM と UTF-16 も読む
- 起動中の Mutex の名前は前の版と同じ（`Local\owned-web-<小文字の絶対パスの MD5>`）。どちらの版が動いていても、2 つ目が待ち受けないようにするため
- AS・DLsite のページは、決まったブラウザでなく Edge で開く（拡張機能が Edge にあるため）
- 配るのは窓を持たない `Ludifolio.exe` 1 つ（PE のサブシステムが GUI）

### 分け方（`server/crates/`）

- `core`（判定などの中身。Linux でもテストする）・`platform`（OS の部品）・`net`（ネットから取る）・`app`（App の状態と操作・後始末・終わり方）・`http`（受け口）・`gui`（GPUI の画面）・`bin`（起動）
- `platform` は trait でなく、同じ名前と形の関数を `cfg` で切り替える（trait は `MetadataAttrs`・`HideWindow` の 2 つだけ）。`windows`・`windows-sys` は Windows のときだけの依存
- `core` のクレートの名前は、標準の `core` と重ならないよう `ludifolio_core`。`http` も、axum が使う `http` と重ならないよう `ludifolio_http`
- 選ぶ窓・知らせの窓・ショートカットは、Windows の COM のものを使う（rfd にしない）
- 画面は、最初は JSON の道順（`/api/…`）を同じプロセスの中で呼び、画面ごとに型のある操作に置き換えた。裏の処理も型を付けた（`JobId<R>` と `job::start_with`）

### 試作（GPUI）の結果

2026-12-13 に、gpui-kit 0.13.0（gpui-pre と gpui-component をまとめたもの）で確かめた。

- 字体（Yu Gothic UI・Meiryo）：髙・﨑・𠮷・𩸽・①・㈱・絵文字なども欠けない
- 1,000 行の一覧・表紙 500 枚：毎秒約 60 回で流れる。ただし初めて出す字が多いと、1 回だけ 0.1 秒ほど止まる
- 起動は 0.4 秒ほど。何もしないときは 1 コアの約 1%・63 MB
- IME（Microsoft IME・Google 日本語入力）とリモートデスクトップ：問題なし
- exe は約 27 MB（前のサーバーは約 6 MB）。まっさらからの組み立ては手元で約 3 分、CI でキャッシュなしだと約 10 分

ここからの約束：

- **gpui-kit は版を固定する**（`=0.13.0`）。上げると壊れやすいので、上げるときは別の PR にする
- CI は rust-cache が前提。`release.yml`（キャッシュなし・LTO あり）は 15 分以上かかるつもりでいる
- 分かっている弱いところ：gpui-component は派生版の gpui-pre を追う。画面の文字を自由に選んでコピーできない。読み上げの対応が弱い

### テストと CI

- Pester のテストは全部 Rust に移した（`server/crates/app/tests/` と `server/crates/bin/tests/`）。PowerShell のファイルは、もうない
- 答えが Windows と変わりうるもの（ごみ箱・並び・短い名前・文字コード・プロセスの見張り・大文字小文字を区別しないファイルシステム）は、Windows でだけ確かめる。Linux では理由つきで ignore にする
- CI のジョブの名前は変えずに中身を移した（Windows のランナーも無料なので、組み替えても得るものが少ない）。必須は `js`・`build`・`rust`・`linux`
- 必須のチェックの名前を変えるときは、同じ PR でルールセットも直す

### HTTP を残すわけ

- MV3 の拡張機能はファイルを書けないので、AS の結果を受ける口が要る
- Native Messaging にすると、レジストリへの登録・動いているアプリへの中継が要り、Windows に頼る所が増える
- 2 つ目の起動が、動いている窓を前に出す合図にも同じ口を使える

## 2. Edge のブックマークを戻す処理を中にする（2026-12-14・#117）

（4.2.1 で、この「Edge が終わるのを待って戻す」処理はなくした。ほかのブラウザと同じく、終了してから「戻す…」を押す形にした（#181）。下は当時の記録）

前は、Ludifolio が自分の exe を `-Restore` で起動し、その別プロセスが Edge の終わるのを待って戻していた。画面が Edge のアプリ窓だったので、Edge を閉じると Ludifolio も終わってしまうためだった。GPUI の窓になってその理由がなくなったので、裏の処理（`JobId<Restored>`）にした。

- 待ち方は前と同じ：この Windows のサインインの `msedge` だけを待つ。窓が全部閉じても裏で Edge が 20 秒動き続けたら、1 回だけ「裏の Edge を終わらせて戻しますか？」と聞く。10 分で時間切れ。戻し始めたら止めない
- 裏の処理は 1 つずつしか動かないので、待っている間（最大 10 分）はほかの処理を断る。ブックマークを書き換える処理と重ならないほうが安全なので、これでよいとした
- 終わったら知らせの窓を出す（Edge を閉じたあと、Ludifolio の窓を見ていないことが多いため）
- Ludifolio の窓を閉じたら、戻すのをやめる（閉じる前に確かめる）
- `-Restore` とその引数、状態のファイル（`restore-status.json`・`.cancel`）、「前回の戻し」の一行はなくした。前の版が残した状態のファイルは、起動したときに消す
- テストは、Edge の代わりに PING.EXE を毎回ちがう名前で写した物（`FakeWait`）を待つ

## 3. HTTP の道順を 3 本にする（2026-12-14・#121）

画面が型のある操作を直接呼ぶようになり、HTTP の道順は 62 本のうち 59 本がテストのためだけに残っていた。テストが見ているのも、画面が使う型でなく JSON の形だった。

- 受ける道順は、`POST /api/as-results`（拡張機能）・`POST /api/show`（2 つ目の起動）・`GET /api/ping` の 3 本だけにした。ほかは 404
- `-TestApi`（テストのときだけ全部の道順を受ける入口）をなくし、テストの exe もふだんと同じ形で起動する
- app のテストは、画面と同じ型のある操作で確かめる（`Srv` の `read`・`write`・`refused`・`job`）。HTTP の 3 本と要求の確かめ（Host・合言葉・Origin）は、`dispatch` を通して確かめる
- exe のテスト（`bin/tests`）は、exe でないと確かめられないことだけにした。終わらせ方は「終了」の道順でなく、合図を止めて `-IdleSeconds` で終わらせる
- `as-results` の読み方（名前の大文字小文字を区別しない・`done` は文字の `"true"` も受ける）は前と同じ。拡張機能は変えていない

## 4. 拡張機能を WXT にする（2026-12-14・#122〜#127）

Firefox を見据えて、manifest と API の書き分けを WXT に任せることにした。ついでに、1 ファイル 1,800 行ほどあった `apf.js` を分け、TypeScript（`strict: true`）にした。前に一度見送ったのは「組み立ての段と npm の依存が要る」ためで、その条件は「Firefox に出すなら」だった。

### 決めたこと

- **`key` は消さない・作り直さない。** 同じ `key`（同じ ID）なら、別のフォルダから「展開して読み込み」しても保存は残る（一時プロファイルの Edge で確かめた）。「削除」すると保存は消える
- ZIP の中の拡張機能のフォルダ名も `extension/` にした（リポジトリと同じ名前）
- 組み立てた物（`.output/`）は git に入れない。ZIP には `release.yml` が組み立てて入れる
- `package.json` は `extension/` の中に置く（根で Rust と Node を混ぜない）
- テストは Vitest（`WxtVitest()` の `fakeBrowser`）。`tests/clean.test.js` だけは根の `node --test` のまま
- 組み立ては縮めない（Edge の開発者ツールでエラーの場所を読めるように）
- WXT の開発の起動（`web-ext` で別のブラウザを開く仕組み）は使わない。ふだんの Edge で確かめたいので、`npm run build` して「再読み込み」を押す
- 保存のキー（`apf-*`）と形、Ludifolio との約束（`#gpt-bookmarks=`・`#apf-auto`・`&gpt-ext=`・`/api/as-results` と `X-Owned-Token`）は変えていない

### 移すときにわかったこと

- WXT は組み立てのときに `entrypoints/` のファイルを Node で読む。ページやブラウザを触る処理は `main()` の中に書く
- WXT は content script が始まったことを、ページへ `postMessage` で知らせる（拡張機能の ID が入る）。`noScriptStartedPostMessage: true` で止めた
- ブックマーク係の入口を `bookmarks.content.ts` にすると、`.gitignore` の `Bookmarks*` に当たって git に入らない（Windows の git は大文字・小文字を区別しない）。`bookmark-panel.content.ts` にした
- `fakeBrowser` には `runtime.getManifest`・`bookmarks.*` がない。`vi.unstubAllGlobals()` を呼ぶと WXT が置いた `chrome` も外れるので呼ばない
- `noUncheckedIndexedAccess` は切った（正規表現の結果を `m[1]` と読む所が多いため）
- WXT はまだ 0.x で、0.20・0.21 でも大きく変わった。版は `package-lock.json` で固定し、上げるときは手で確かめる（Dependabot も自動でマージしない）

### Firefox で考えること（後回し）

- ブックマーク係は入れない（Firefox のお気に入りは `places.sqlite` で、Ludifolio の側から作り直しになる）。AS Patch Finder だけを入れる
- 署名が要る（AMO に「一覧に出さない」で出すか、署名の確かめを切れる版を使うか）
- MV3 では `host_permissions` を使う人が許す形になる。許してもらう画面にするか、MV2 で出すか
- `data_collection_permissions` を書く（何も集めない）
- 「古いままです」の知らせの案内（`edge://extensions`）を Firefox 用に変える
- Ludifolio が AS を開くとき、Edge を前提にしている所を調べる

## 5. 前の PowerShell 版から離れる（2026-12-15〜24・#150〜#152・#176・#181）

Rust 版は、前の PowerShell 版と同じ答えになるように書き直した。GPUI に移し終わるまでは、同じ入力（作品名・気になるリスト・フォルダ・AS の結果・取り込みの計画・ライブラリ・ブックマークなど）を両方に通して比べていた。前の版を消したので、その比べるテストも消した。

### v4.0.0 の名前の整理

- クレートの名前を `owned-*` から `ludifolio-*` にした。exe のクレートは `ludifolio-bin`（`Ludifolio.exe` と大文字小文字だけちがう名前を避けた）。起動中の Mutex の名前（`Local\owned-web-…`）は、前の版と二重に動かないように残した
- データのファイルの名前から、頭の `owned-` を外した（`owned-gui-settings.json` → `settings.json` など）。データの中の `owned_count` などの「持っている」という意味の語は変えていない
- .NET Framework と Rust で文字の扱いがちがう所（小文字・大文字・文字と数字・語の文字）は、PowerShell 5.1 で全部の文字を試して作った表で合わせていたが、表をやめて Rust の Unicode の扱いにした。先に手元の作品名・パスで数えて、整えた形が変わるものがないのを確かめた

今も前の版に合わせているもの：

- NFKC の新しい文字（`title.rs` の `NFKC_KEEP`）
- 作品名の `&amp;` などを戻す表（`html_entities.rs`。.NET Framework の表から写した）
- PowerShell 5.1 の `Sort-Object` と同じ並べ替え（`values.rs` の `ps_sort`。同じ値のものの並びも）

### 引っ越しの処理をなくす（v4.2.0）

3.x 以前のデータの名前と置き場を、起動のときに今の形へ移す処理は 4.1.1 までで、4.2.0 でなくした。気づかずに空の状態で始めると、設定や印が消えたように見えるので、前の版のデータが残っていれば、始めずに知らせて止まる（`old_data.rs`）。3.x 以前からは、先に 4.1.1 に上げてもらう。
