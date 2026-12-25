# 開発メモ

Ludifolio を直す人のための手引きです。使い方は [README](README.md) と [docs/](docs/README.md) にあります。AI のエージェントに頼むときは、[AGENTS.md](AGENTS.md) と [頼み方の例](docs/dev/prompts.md) も見てください。

変えたら、push の前に下の「[テスト](#テスト)」のコマンドを通します（CI と同じもの）。main へ直接は push できないので、ブランチを切って PR を作ります。PR のタイトルは「領域：何をするか（補足）」、本文は「## 内容」と「## 確かめたこと（手元）」にします（squash でマージされ、そのままコミットになります）。

## ファイル

| ファイル | 内容 |
|---|---|
| `README.md` | 入口（何のツールか・ダウンロード・はじめての 5 分・リンク） |
| `CONTRIBUTING.md` | この手引き（ファイルの役割・文字コード・テスト・版を出す・片付け） |
| `CHANGELOG.md` | 版ごとの変わったこと。Release の説明はここから作る（下の「版を出す」） |
| `.github/dependabot.yml`・`.github/workflows/dependabot-auto-merge.yml` | GitHub Actions と拡張機能の npm の版を毎月まとめて上げる PR（Dependabot。公開から 7 日たった版だけ）と、その PR に auto-merge を付ける仕組み。メジャーの更新は付けずに残すので、中身を見てから手でマージする |
| `tests/` | 手元の片付け（`tools/clean.js`）のテスト（`node --test`。下の「テスト」） |
| `extension/tests/`・`extension/vitest.config.ts` | 拡張機能のテスト（Vitest。下の「テスト」）。`as-patch-finder.test.js` は AS Patch Finder の「解析」（`lib/apf/parse.ts`）、`apf-store.test.js` は保存の写し・`mutateAuto`（`lib/apf/store.ts`）と通信を頼む所（`lib/apf/fetch.ts`）、`background.test.js` は `background.ts` の通信の受け口、`search-page.test.js` は検索結果の整理の設定（`lib/apf/search-page.ts`）、`ext-version.test.js` は版の受け渡し、`bookmark-ops.test.js` はブックマーク係の判定（`bookmark-ops.ts`）。テストは JavaScript のまま（型は確かめない） |
| `.github/workflows/codeql.yml` | コードの安全の点検（CodeQL）。Rust は時間がかかるので週に 1 回だけ、ほかの言語は PR でも回す |
| `.github/workflows/release.yml` | タグ `vX.Y.Z` の push で、Release を出して ZIP を付ける（下の「版を出す」） |
| `docs/` | 使い方のページ（作業ごと。目次は `docs/README.md`。困ったときに見る所と不具合の知らせ方は `docs/troubleshooting.md`） |
| `server/about.toml`・`server/about.hbs` | Release の ZIP に入れるライセンスの一覧（`THIRD-PARTY-LICENSES.html`）を `cargo about` で作るときの設定（使ってよいライセンス）とひな形。新しい依存のライセンスが `accepted` になければ、CI の `build` が落ちる。足してよいかを確かめてから足す |
| `.github/SECURITY.md` | 安全にかかわる不具合の知らせ方（非公開の「Report a vulnerability」へ案内する。GitHub の「Security」タブに出る） |
| `docs/_config.yml`・`docs/favicon.ico` | GitHub Pages（https://hoyomaru.github.io/ludifolio/）の設定とタブのアイコン（`ludifolio.ico` の写し）。Pages は main の `docs/` をそのまま公開する（`docs/dev` は除く）。目次の `docs/README.md` がトップになる。docs から docs の外へのリンクは、Pages と ZIP で切れないよう GitHub の URL で書く。ZIP には入れない |
| `docs/images/` | README と docs の画像。画面の画像は、作品名・表紙・番号をすべて作り物で撮り、名前に版を入れる（`main-3.1.png` なら 3.1 の画面）。`extension-install-*.png`・`extension-reload-*.png` は Edge の拡張機能の画面（ほかの拡張機能が入っていない、まっさらな Edge の利用者データで撮る。赤い枠と番号は後から描く）、`banner.png` は README の頭のバナー、`logo.svg` はロゴ（白い線の L）の元 |
| `server/crates/bin/build.rs`・`server/crates/bin/assets/ludifolio.ico` | exe に入れるアイコンと名前（Windows で組み立てるときだけ。GPUI は窓のアイコンも exe の番号 1 のアイコンから読む） |
| `tools/make-icon.py` | `ludifolio.ico` と拡張機能のアイコン（`extension/public/icons/icon*.png`）を作り直す（Python と Pillow が要る）。ロゴの形を変えたら、`logo.svg` とこのファイルの点を両方直す |
| `docs/dev/` | 開発の経緯（`history.md`。前の設計書 4 つをまとめたもの）と、AI に作業を頼むときの例（`prompts.md`）。Pages と ZIP には載せない |
| `AGENTS.md`・`CLAUDE.md` | AI のエージェントが作業するときの手引き（確かめるコマンド・進め方・気をつけること）。中身は `AGENTS.md` にあり、`CLAUDE.md` は Claude Code がそれを読むための 1 行（`@AGENTS.md`）だけ |
| `.agents/skills/`・`.claude/skills/` | AI のエージェントが決まった作業をするときの手順（`pr`：PR を出す、`release`：版を出す、`screenshot`：docs の画面の画像を撮る。撮るための `cdp.mjs`・`mark.py` も）。中身は `.agents/skills/` にあり、`.claude/skills/` は Claude Code がそれを読むための案内だけ |
| `Ludifolio.exe` | Ludifolio の本体（`server/` を組み立てた物。GPUI の窓を開き、ターミナルの窓は出さない）。Release の ZIP に入っている。git には入らない（git で使うときは、`server/` で `cargo build --release` を回し、`server\target\release\ludifolio-bin.exe` を写す） |
| `tools/clean.js` | 手元の作業フォルダを片付ける（Node.js。下の「片付け」）。リポジトリの中身と個人のデータには触らない。git の出力を読む部分のテストは `tests/clean.test.js` |
| `server/` | 画面のサーバー（Rust。前の PowerShell 版を書き直したもの。組み立てた物を `Ludifolio.exe` の名前で置く）。Cargo の Workspace で、根の `server/Cargo.toml` に依存の版と組み立ての設定をまとめ、中身は今は `server/crates/bin`（exe：起動）、`server/crates/app`（App の状態と道順・後始末・終わり方）、`server/crates/http`（HTTP の受け口）、`server/crates/core`（判定などの中身）、`server/crates/net`（ネットから取る）、`server/crates/platform`（OS の部品）の 6 つと、GPUI の画面 `server/crates/gui`（`docs/dev/history.md`）。土台（待ち受け・合言葉・二重起動の防止・裏の処理・合図が途絶えたら終わる）と、作品名の整え・似かたの計算・設定の API・照らし合わせ（気になるリストの読み込み・手元の候補集め・確かめた対応）・ブックマークを消す API・更新（AS の結果の受け取り・持っている作品集め・版を直す・戻す・新しい版の取り込み）・ライブラリ（目録・印とメモ・起動・表紙・遊んでいる作品の見張り）・フォルダ名をそろえる・重なった作品・まとめて追加・AS で見つかった作品をまとめる・バックアップから戻す（裏の処理。ブラウザが起動中なら戻さない）・フォルダやファイルを選ぶ窓（エクスプローラーと同じ形）・初めてのときにデスクトップへ置くショートカット（置き場の `first-run.done` で 1 回だけにする） |
| `extension/` | Edge の拡張機能「Ludifolio」の元（WXT で組み立てる。`docs/dev/history.md`）。`npm run build` で `extension/.output/chrome-mv3/` に組み立てた物ができ、Edge ではそれを読み込む。`.output/`・`.wxt/`（WXT が作る型）・`node_modules/` は git に入れない |
| `extension/package.json`・`package-lock.json` | 拡張機能の版（WXT が manifest の `version` にする。`server/Cargo.toml` の版とそろえる）と、組み立ての道具（`wxt`・`typescript`）。`npm ci` のときに `wxt prepare` で `.wxt/` を作る |
| `extension/wxt.config.ts` | manifest の中身（名前・説明・`key`・権限・アイコン）と、組み立てを縮めない設定。`key` は Edge・Chrome のときだけ入れる |
| `extension/entrypoints/` | 入口（TypeScript）。`background.ts`（service worker。ブックマーク係の書き換えと、AS Patch Finder の通信の受け口）、`bookmark-panel.content.ts`（ブックマーク係のパネル）、`apf.content.ts`（AS Patch Finder を始める）、`ext-version.content.ts`（Ludifolio が URL に付けた `&gpt-ext=<版>` をページが読む前に外し、拡張機能のほうが古ければ「再読み込みを押してください」と出す）。どのページで動くか（`matches`・`runAt`）は各ファイルに書く。ページやブラウザを触る処理は `main()` の中に書く（組み立てのときに Node で読まれるため） |
| `extension/lib/bookmark-ops.ts` | ブックマーク係の判定（何を消す・足す・移すか。画面もブラウザも触らない）と、頼み・答えの形 |
| `extension/lib/apf/` | AS Patch Finder の本体（前の Tampermonkey 版 `as-patch-finder.user.js` から移したもの）。`index.ts`（ページを見て始める）、`types.ts`（保存の形などのデータの形）、`parse.ts`（解析。画面を触らない）、`store.ts`（保存の写しと `mutateAuto`）、`fetch.ts`（`background.ts` に頼む通信）、`revisions.ts`（DLsite の更新情報）、`works.ts`（作品の印）、`dom.ts`（画面の小さな部品）、`search-page.ts`（検索結果の整理）、`auto-panel.ts`（自動検索のパネル）、`forum-page.ts`（フォーラム・スレッドの印）、`dlsite-box.ts`（DLsite の作品ページの箱） |
| `extension/lib/page-hash.ts` | URL の `#` で渡された作品のリスト・合言葉・ブックマークの操作を、ページのスクリプトから隠す。`ext-version.content.ts` が `document_start` で外して置き、AS Patch Finder とブックマーク係が 1 回だけ取り出す |
| `extension/lib/ext-version.ts` | 版を比べる・URL の `#` から版を外す（`ext-version.content.ts` とテストが使う） |
| `extension/tsconfig.json` | 拡張機能の型の確かめ（`tsc`。`strict`。下の「テスト」）の設定 |
| `extension/public/icons/` | 拡張機能のアイコン（16・32・48・128） |
| `server/crates/core/src/version_check.rs` | Ludifolio 自身の新しい版の知らせの中身（版を比べる・7 日たったか・GitHub の答えを読む・`fetch_latest`）。道順（`GET`・`POST /api/version-check`、`data\update-check.json`）は `server/crates/app/src/version_check.rs`。道順は 1 つずつ順に動くので、GitHub に尋ねるのは画面（`server/crates/gui/src/api.rs` の `check_version_now`）が裏のスレッドで行い、結果を `Action::record` で書く |
| `.github/ISSUE_TEMPLATE/` | issue のフォーム（`bug_report.yml`。日本語。版は必須）と、空の issue を止めて docs へ案内する `config.yml` |
| `docs/dev/history.md` | 開発の経緯（Rust の整理と GPUI の画面・戻す処理を中にした・HTTP を 3 本にした・拡張機能を WXT にした。決めたこととそのわけ、Firefox で考えること） |
| `server/crates/app/` | サーバーの App の状態と操作：画面が呼ぶ型のある操作（`server::run`。1 つずつ順に動かし、終わる途中は変える操作を断る）と、HTTP で受ける 3 本（入ってきた要求から答えを作る `server.rs` の `dispatch`。`as-results`・`show`・`ping`。HTTP の部品は使わない）、照らし合わせ・更新・ライブラリ・設定・ツール・ブックマークの操作、裏の処理の後始末、終わり方の見張り（`watch.rs`：窓を開かないとき（`-NoBrowser`）は合図が途絶えたら終わる・終わる前に AS の途中の結果を書く・裏の処理の区切りまで待つ）、前の版（v3 まで）の名前・場所のデータが残っていれば始めない（`old_data.rs`） |
| `server/crates/app/src/changes.rs` | フォルダを動かした・消したあとの後始末（更新の一覧・ライブラリ・重なった作品・照らし合わせの候補をそろえる）。フォルダを動かす・消す操作を足したら、最後に `after_folder_changes` を呼ぶ |
| `server/crates/core/src/patching.rs` | パッチを作品に当てる・元に戻す中身（重ねる場所を決める・退避してから置く・戻す）。操作は `server/crates/app/src/import/patch.rs`、画面は `server/crates/gui/src/patch.rs` |
| `server/crates/http/` | サーバーの HTTP の受け口（axum）。受けるのは `POST /api/as-results`（拡張機能）・`POST /api/show`（2 つ目の起動）・`GET /api/ping` だけで、ほかは 404（どれを受けるかは app の `dispatch` が決める）。要求を `dispatch` に渡し、答えに安全のための見出しを付ける。待ち受けている間は app の `watch.rs` で終わり方を見張る |
| `server/crates/core/tests/repo_files.rs` | リポジトリの形のテスト（前は Pester の `tests/owned-repo.Tests.ps1`）。拡張機能と画面（GPUI）のファイルが .gitignore に当たらない・`*.ps1` と bat がない・もうないファイルを案内していない、など。Linux でも回る |
| `server/crates/core/tests/unreadable.rs` | 保存したファイルを読めないとき（ほかのソフトが開いている・壊れている・写しを残せない）に、空の中身で上書きしないか。読む入り口は `settings::read_saved` |
| `server/crates/core/tests/after_move.rs` | フォルダの名前を変えた・戻した・消したあとで `links.json` を書けなくても、済んだことが結果に残るか。Windows だけ |
| `server/crates/bin/tests/` | exe そのものを起動して確かめるテスト（前は Pester の `tests/owned-restore.Tests.ps1` など）。起動・二重起動・合図が途絶えたら終わる・port がふさがっている・本物の HTTP の頭・HTTP で受けるのは 3 本だけ（`server.rs`）。exe はふだんと同じ形で起動し（`-NoBrowser` だけ付ける）、終わらせるときは合図を止めて `-IdleSeconds` を待つ。合言葉つきの HTTP は std の TcpStream で送る。Windows だけで回す |
| `server/crates/app/tests/` | サーバーの振る舞いのテスト（前は Pester の `tests/owned-web-server*.Tests.ps1`）。exe を起動せず、App を作って、画面と同じ型のある操作を呼ぶ（`common/mod.rs` の `Srv::read`・`write`・`refused`・`job`。中では `server::run`）。HTTP で来る要求（AS の結果など）は `dispatch` に合言葉つきの要求を直接渡す（`Srv::send`）。`server::run` の守りは `server_api.rs`。Linux では、Windows の答えに頼るもの（ごみ箱・遊んでいる作り物の見張りなど）は ignore |
| `server/crates/core/` | サーバーの中身（作品名の整え・似かたの計算・気になるリストやブックマークの読み書き・手元の候補集め・ライブラリの目録・表紙・遊んでいる作品の見張り・フォルダ名をそろえる・重なった作品・設定の読み込み・裏の処理の仕組みなど）。画面・HTTP・App の状態は持たない。Linux でもテストする（Windows の答えに頼るテストは Linux では ignore）。settings・library・updates は、App を使う所（道順）だけが `crates/app` の同じ名前のファイルにある |
| `server/crates/net/` | ネットから取る部品（表紙・作品名。ureq）。Windows は TLS も証明書もプロキシも Windows のもの、ほかの OS は rustls |
| `server/crates/platform/` | サーバーの OS の部品。`sys`（名前付き Mutex・プロセス・短い名前・文字コード・国の設定の並び・ごみ箱・ファイルを開く）と `ui`（選ぶ窓・ショートカット・知らせの窓）。Windows では Windows の API（`src/windows/`）、ほかの OS ではテストのための代わり（`src/portable/`）を使い、関数の名前と形は同じ。ほかのクレートは `platform::sys::…` のように直接呼ぶ |
| `server/crates/gui/` | GPUI の画面（「ライブラリ」（`library.rs`。絞り込み・並べ替えは `library_model.rs`）・「更新」（`updates/`。状態と操作は `mod.rs`、描く部分は `view.rs`、描かない計算は `updates_model.rs`）・「照らし合わせ」（`check.rs`。描かない計算は `check_model.rs`）・「フォルダ名」（`rename/`。状態と操作は `mod.rs`、描く部分は `view.rs`、描かない計算は `rename_model.rs`）・「重なった作品」（`dedupe.rs`。描かない計算は `dedupe_model.rs`。その中の「退避したセーブを戻す」は `saves.rs`）・「ブックマーク」（`bookmark_page.rs`。描かない計算は `bookmark_page_model.rs`。名前を bookmarks にすると .gitignore の `Bookmarks*` に当たる）・「設定」（`settings.rs`。描かない計算は `settings_model.rs`）で、前の Web 版（ブラウザの画面。段 8 で消した）の画面を全部移した。表紙は目録の欄から `ludifolio_app::web::resolve_cover_file` で置き場のファイルにたどって描く。裏の処理の進み具合と「やめる」は `job.rs`、ブックマークを書き換える流れ（拡張機能の入れ方・Edge の手順）は `bookmark_ops.rs`。画面の操作のテストの部品（窓を出さない GPUI の窓と、一時フォルダの App）は `testkit.rs`）。exe を起動するとこの窓が開き（`-NoBrowser` のときは開かない）、閉じると exe も終わる。2 つ目の起動は `POST /api/show` で、開いている窓を前に出す。Windows だけで組み立てる（Linux では `--exclude ludifolio-gui`）。画面からの操作は、app の型のある操作を同じプロセスの中で呼ぶ（`api.rs`。`server::run` を通す。HTTP の道順は使わない）。拡張機能のための待ち受けはそのまま動く |

## 文字コード

ファイルは UTF-8（BOM なし）で保存します。`.editorconfig` と `.gitattributes` で、文字コードと改行（CRLF。Dependabot が直す `extension/package.json` だけは LF）をそろえています。PowerShell（`*.ps1`）と bat のファイルはもうありません（最後の片付けも Node の `tools/clean.js` にしました）。足すと Windows PowerShell 5.1 の文字コード（BOM）の決まりがまた要るので、`repo_files.rs` が「ない」ことを確かめます。

## ファイルの保存

ファイルは `write_text_safely`（`server/crates/core/src/fsx.rs`）で書きます。横の `.tmp` に書いてから差し替えるので、途中で止まっても元のファイルは壊れません。ウイルス対策ソフトや検索インデックスが一瞬ファイルを開いていると差し替えに失敗するので、そのとき（IOException）だけ、少しずつ長く待って最大 5 回やり直します（合計約 2.5 秒）。フォルダが無いなど、待っても直らないものはすぐ失敗にします。

AS Patch Finder は 1 作品調べるたびに全部の結果を送ってくるので、`as-results.json` には毎回書かず、途中の結果はメモリに置いて 30 秒ごとにまとめて書きます（`save_pending`）。調べ終えたとき・TSV を読み込んだとき・Ludifolio を終えるときは、すぐ書きます。状態を読む・書く所は、メモリの途中結果を重ねる `read_now`・`save_now`（`server/crates/app/src/updates.rs`。`read_web_state` は `server/crates/core/src/updates.rs`）を使います（`read_web_state` をそのまま使うと、古い結果が見えたり、途中の結果を古いファイルで上書きしたりします）。

## 作品の番号とお店

作品の番号は、DLsite の RJ番号（`RJ01234567`。VJ・BJ・RE も）と、DLsite 以外のお店の番号（`Steam 1234560` のように「お店の名前 番号」）の 2 種類です。対応しているお店は `server/crates/core/src/stores.rs` の `STORE_PREFIXES` にまとめてあります（Steam・FANZA・BOOTH・Getchu・DiGiket・Melonbooks・Toranoana・Gyutto・Fantia）。お店の番号は、この書き方（大文字小文字も）のまま扱います。

番号の読み方は 2 つあります。どちらを使うか決めてから書きます。

- `title::find_code`：RJ番号だけ。DLsite でしか使えない所（DLsite の検索・作品名の取得、AS と更新の確認、ブックマークの DLsite の URL）で使う
- `identify::work_code`：RJ番号と、名前の頭のお店の番号。作品を番号で見分ける所（フォルダ名をそろえる・ライブラリ・重なった作品・表紙）で使う

ほかに、貼られた URL や文字から番号を読む `stores::to_store_code`、文の中の URL から番号を拾う `stores::find_store_codes`（readme など）、作品のページを開くリンクの `stores::page_link` があります。印とメモの鍵（`library_key`）と表紙の鍵（`cover_key`）は、RJ番号は大文字にし、お店の番号はそのまま使います。

お店を足すときは、次の所をそろえて直します（DLsite だけで動く所は直しません）。

- `stores.rs`：`STORE_PREFIXES`、作品のページ（`PAGE_RES`）、URL から番号を読む式（`STORE_CODE_RES`）、作品名の取り方（`store_source_title`）、作品情報の取り方（`store_source`。年齢確認の cookie・文字コード）、表紙の画像（`store_source_cover`・`cover_hosts`）、ボタンの名前（`page_link`。日本語の名前にするとき）
- 名前の頭の番号の式：`identify/mod.rs` の `STORE_PREFIX_RE` と `store_code_of`、`dedupe/group.rs` の `STORE_HEAD_RE`
- 表紙のファイル名：`server/crates/app/src/web.rs` の `COVER_RE`
- 画面と文書のお店の一覧：`server/crates/app/src/tools/rename.rs` のエラーの文、`server/crates/gui/src/rename/` の案内、`docs/folder-names.md`・`docs/library.md`・`docs/duplicates.md`

作品名や表紙の取り方は、実際のページを取って形を確かめてから決めます。テストのページは作り物にし、確かめるために本物の番号を使ったテストはコミットしません。

## テスト

拡張機能（AS Patch Finder のバージョンの読み取りや最新の判定、ブックマーク係の判定、通信の受け口など）を変えたら、`extension/` で Vitest のテストを回します（`extension/tests/`。最初に下の `npm ci` が要ります）。`chrome.*` は WXT の作り物（`fakeBrowser`。保存はメモリーの中で、テストごとに `fakeBrowser.reset()` でまっさらにする）になり、`defineBackground` などは自動で読み込まれます。

```
cd extension
npm test
```

手元の片付け（`tools/clean.js`）を変えたら、根で `node --test` を回します（Node.js 22 以上。22・24 はフォルダを渡すと読めないので、ファイルを glob で渡します）。

```
node --test "tests/*.test.js"
```

拡張機能は WXT で組み立てます（`extension/`。Node.js 22 以上）。最初と `package-lock.json` が変わったときに `npm ci` を回し（WXT の型 `.wxt/` もできる）、変えたら `npm run build` で組み立てて、Edge の `edge://extensions` で「再読み込み」を押します。Edge には `extension\.output\chrome-mv3` を読み込みます。WXT の開発の起動（`wxt` / `npm run dev`。別のプロファイルの Edge を開く）は使いません。

```
cd extension
npm ci
npm run build
```

サーバー（`server/`）を変えたら、下の Rust のテスト（`cargo test`）で確かめます。

サーバーのテストは全部 Rust です（前は Pester。`docs/dev/history.md` の 1 で移し、最後に残った起動 `owned-start.ps1` のテストは、起動ごと消しました）。サーバーの振る舞いのテスト（`server/crates/app/tests/*.rs`。共通の部品は `server/crates/app/tests/common/mod.rs`）は、exe を起動せずに App を作って、画面と同じ型のある操作を呼びます（HTTP で来る 3 本は `dispatch` を直接呼ぶ）。`cargo test` で回ります。exe そのものを動かすテスト（起動・二重起動・合図が途絶えたら終わる・port がふさがっている・本物の HTTP の頭など）は `server/crates/bin/tests/*.rs` で、cargo が組み立てた exe をふだんと同じ形で起動します（Windows だけ）。exe を起動するテストは同じプロセスの中で同時に動くので、テストごとに別の port を使います。Rust は https://rustup.rs から入れます。

GPUI の画面の操作のテストは、画面のファイル（`settings.rs` など）の終わりの `mod tests` にあります。gpui-kit の test-support（`[dev-dependencies]` だけで使う）の窓は出ないので、CI（Windows）でも回ります。部品は `server/crates/gui/src/testkit.rs` です：`open` で一時フォルダの App をつないだ画面を開き、`act` で操作を呼び、`read` で状態を読みます（どれも裏の処理が済むまで待ちます）。App の裏の処理（「作品を集める」などの jobs）は本物のスレッドで動くので、`wait_until` で終わるまで待ちます。起動を作り物にするなど、App の引数を変えるときは `api_with` を使います。テストは `#[gpui_kit::test]` を付けて書きます。テストの mod では `use super::*` を使わず、要るものを名前で読み込みます（画面のファイルの `use gpui_kit::*` の `test` が、標準の `#[test]` を上書きしてしまいます）。

JavaScript は Biome の lint でも確かめます（設定は `biome.json`。書式は見ません。`.ts` も見ます）。根には package.json を作らず、版を固定して npx で動かします。指摘が誤りのときは、その行に `biome-ignore` と理由を書きます。

```
npx --yes @biomejs/biome@2.6.10 lint
```

拡張機能は TypeScript で書き、`tsc` で型を確かめます（`extension/tsconfig.json`。WXT の `.wxt/tsconfig.json` を引き継ぐ。`strict: true`）。`extension/entrypoints/`・`extension/lib/` の .ts をすべて確かめます。ブラウザの API は `wxt/browser` の `browser` を `import` して使います（型も WXT から来ます。`chrome.*` は使いません）。データの形は、使う所の近くに書いてあります（AS Patch Finder の保存などは `extension/lib/apf/types.ts`、ブックマーク係の頼みと答えは `extension/lib/bookmark-ops.ts`、通信の頼みは `extension/lib/apf/fetch.ts`）。保存の形（`apf-*`）は前の版と同じにします。変えると、使っている人の保存が読めなくなります。

```
cd extension
npm run typecheck
```

Rust 版のサーバーは、書き方（rustfmt・clippy）と Rust のテスト（`cargo test`）でも確かめます。Rust 版は前の PowerShell 版と同じ答えになるように書き直し、段 8 までは同じ入力（作品名・気になるリスト・フォルダ・AS の結果・取り込みの計画・ライブラリ・ブックマークなど）を両方に通して比べていました。前の版を消したので、その比べるテストも消しました。.NET Framework と Rust で文字の扱いがちがう所（小文字・大文字・文字と数字・語の文字）は、v3 までは PowerShell 5.1 で全部の文字を試して作った表で合わせていましたが、v4.0.0 で表をやめ、Rust の Unicode の扱いにしました（手元の作品名・パスで、整えた形が変わるものはありませんでした。NFKC の新しい文字だけは `title.rs` の `NFKC_KEEP` で今も合わせています）。作品名の `&amp;` などを戻す表（`server/crates/core/src/html_entities.rs`）は、.NET Framework の表から写したものです。PowerShell 5.1 の `Sort-Object` と同じ並べ替え（同じ値のものの並びも）は `server/crates/core/src/values.rs` の `ps_sort` です。

フォルダ・ファイルを選ぶ窓は、テストでは出せないので、`cargo test -- --ignored` で確かめます（画面のある PC で、窓を出して「キャンセル」「フォルダーの選択」を押したことにします）。CI では回しません。

`cargo test` の代わりに `cargo nextest run` でも回せます（CI の `rust` はこちら。テストを全部同時に回すので、手元では約 50 秒が約 22 秒になります）。入れるには `cargo install cargo-nextest --locked` か、https://nexte.st の組み立て済みの exe を使います。テストごとに別のプロセスになるので、port や一時フォルダの名前はテストごとに変えます。doc test は回りません。

```
cd server
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cd ..
```

組み立ての設定は 2 つあります（`server/Cargo.toml`）。ふだんの `--release`（手元で使う exe と CI の `build`）は LTO をかけず、ソースを変えたあとの組み立てが速い（約 10 秒）。配る exe は `--profile dist`（LTO あり。`server\target\dist\ludifolio-bin.exe`）で、Release のときだけ組み立てます（一から 1〜2 分かかり、exe は 1 割ほど小さい）。Rust のテストと clippy は debug で回します（数秒で終わり、数のあふれも調べる）。debug のデバッグ情報は行番号だけ（依存のクレートは持たない）にして、`server\target` を小さくしています（テストの組み立ては一から約 6.7 GB → 約 3.0 GB）。デバッガで変数を見たいときは、`server/Cargo.toml` の `[profile.dev]` の `debug` を外します。

GitHub に push すると、CI（`.github/workflows/ci.yml`）が次を回します。JavaScript（上の拡張機能のテスト（Vitest）と node のテスト・lint・拡張機能の型と組み立て・構文）は Ubuntu のジョブ `js`。サーバーの exe はジョブ `build` で組み立て、窓を持たない exe（ターミナルの窓を出さない）になっているかも確かめます（ソースだけの PR では `build` を飛ばし、同じことを `rust` が debug の exe で確かめます）。Rust の書き方とテスト（サーバーのテストは全部ここ）はジョブ `rust`、Linux で組み立てて Linux で回せるテストを回すのはジョブ `linux` です。必須のチェックは `js`・`build`・`rust`・`linux` です。`build` と `rust` は、依存のクレートの組み立てをキャッシュします（`Swatinem/rust-cache`。保存は main のときだけ）。`build` は、Release の ZIP に入れるライセンスの一覧が作れるか（`cargo about`）も確かめます。PR で `build` が回るのは、依存・組み立ての設定（`Cargo.toml`・`build.rs`）・一覧の設定・`ci.yml` が変わったときだけです。

PR で変わったのが文書だけ（`docs/`・`*.md`・`LICENSE`・`.github/SECURITY.md`・`.github/ISSUE_TEMPLATE/`）のときは、ジョブ `changes` がそれを見分け、`build`・`linux` を飛ばし、`rust` は文書を読むテスト（`repo_files.rs`）だけを回します。飛ばしたジョブは「通った」扱いなので、そのままマージできます。main への push では、いつも全部を回します。

## 版を出す

1. `CHANGELOG.md` の「## [未リリース]」を「## [X.Y.Z] - 日付」に変え、上に空の「## [未リリース]」を作ります。下のリンクの行も足します。`extension/package.json` の `version` と、`server/Cargo.toml` の `[workspace.package]` の `version` が、どちらも X.Y.Z になっているかも見ます（2 つがちがうと `repo_files.rs` のテストが落ちます）。これを PR にしてマージします
2. main で注釈付きのタグを付けて push します：`git tag -a vX.Y.Z -m vX.Y.Z` → `git push origin vX.Y.Z`
3. `.github/workflows/release.yml` が、配る exe（`--profile dist`）を組み立てて `Ludifolio.exe` にし、拡張機能を WXT で組み立て、次の順に Release を出します。ジョブは 2 つで、組み立て（`build`）は読み取りだけの権限、Release に書くのは公開（`publish`）だけです
   - タグと組み立てた manifest の版がちがう、または CHANGELOG にその版の欄がないときは、何も作らずに止まります
   - 下書きの Release を作り、説明は CHANGELOG のその版の欄にします（`docs/…` などのリンクは、そのタグの中を指すように直します）
   - ZIP を 2 つ付けます：`Ludifolio-X.Y.Z-windows-x64.zip` と、同じ中身の `Ludifolio-windows-x64.zip`（README から `releases/latest/download/` でいつも最新を取るため）
   - 最後に公開します
4. ZIP の中は `ludifolio/` フォルダで、使う人に要る物だけです（`Ludifolio.exe`・`extension`・`docs`（`docs/dev` は除く）・`README.md`・`CHANGELOG.md`・`LICENSE`・`THIRD-PARTY-LICENSES.html`）。`extension` は、組み立てた物（`extension/.output/chrome-mv3` の中身）です。`THIRD-PARTY-LICENSES.html` は、exe に入っている依存のクレートのライセンスの一覧で、`release.yml` が `cargo about` で作ります（git には入れない）。開発の物は、GitHub が自動で付ける「Source code」にあります。ZIP に入れる物を変えるときは、`release.yml` の `git archive` の行（拡張機能は、その下の `extension/` に入れる所）を直します

付け直したいときは、Actions の画面で「Release」をタグを指定して動かします（ZIP は置き換え、説明はそのまま）。`release.yml` を変えたときは、`dry_run` にチェックを付けて動かすと、組み立てだけを試せます（Release は変えません）。

ワークフローの `uses:` は、版のタグでなく SHA で指定します（後ろに `# vX.Y.Z` を付ける）。タグは後から別の中身に付け替えられるためです。SHA と版は Dependabot が上げます。

## 片付け

作業に区切りがついたら、`tools/clean.js` で手元を片付けます（Node.js。`--dry-run` を付けると、消さずに消す物を出すだけ）。

```
node tools/clean.js --dry-run
node tools/clean.js
```

1. 手元だけに残ったブランチを消す。GitHub はマージしたブランチを消すが、手元のブランチは残ってたまる（squash でマージするので、`git branch -d` では消えない）
2. `server\target` の大きさを出す。cargo は古い版の組み立て結果を自分では消さないので、たまっていく。15 GB（`--max-gb` で変えられる）を超えたら、`--full` を付けて回すと全部消せる（`cargo clean`。次の組み立てはゼロから）。古い物だけを消す cargo-sweep は、今の cargo の `target` の並べ方を読めず、何も消せなかったので使わない
3. `.gitignore` で隠れている物のうち、個人のデータと組み立て結果を除いた物（ほかのツールが作った作業用のフォルダなど）を一覧に出す。消さないので、要らなければ手で消す

1 だけなら、git の短いコマンド（エイリアス）にしておくと手軽です（1 回だけ登録。どのリポジトリでも `git gone` で使える）。

```
git config --global alias.gone "!git fetch --prune --quiet && git for-each-ref --format='%(refname:short)%(upstream:track)' refs/heads | sed -n 's/\[gone\]$//p' | xargs -r git branch -D"
```

## 拡張機能（AS Patch Finder・ブックマーク係）の更新の出し方

- `extension/package.json` の `version` を上げます（WXT が manifest の版にします）。Ludifolio はこの版を AS・DLsite を開く URL に付けるので、「再読み込み」を押し忘れた拡張機能は「古いままです」と知らせます。`server/Cargo.toml` の `[workspace.package]` の `version` も同じ版にします（exe の版。新しい版の知らせは、これと GitHub のタグを比べます）
- `extension/wxt.config.ts` の `key`（3.1.0 で入れた公開鍵）は消さない・作り直さないでください。拡張機能の ID（`kdgnakgbjhejkflgkjcnodfoloahhdjn`）はこれで決まり、変わると使っている人の保存が読めなくなります（`server/crates/core/tests/repo_files.rs` が確かめます）。秘密鍵は `.crx` に固めるときしか要らないので、持っていません
- AS Patch Finder の本体は `extension/lib/apf/` です（Tampermonkey 版の `as-patch-finder.user.js` は消しました）
