# 開発メモ

Ludifolio を直す人のための手引きです。使い方は [README](README.md) と [docs/](docs/README.md) に、大きな作り替えで決めたこととそのわけは [開発の経緯](docs/dev/history.md) にあります。AI のエージェントに頼むときは、[AGENTS.md](AGENTS.md) と [頼み方の例](docs/dev/prompts.md) も見てください。

- [進め方](#進め方)
- [ファイル](#ファイル)：[アプリ](#アプリserver)・[画面とファイル](#画面とファイル)・[拡張機能](#拡張機能extension)・[Playnite のプラグイン](#playnite-のプラグインplaynite)・[Heronite の拡張機能](#heronite-の拡張機能heronite)・[文書](#文書)・[GitHub と道具](#github-と道具)
- 決まりごと：[画面の決まり](#画面の決まり)・[文字コード](#文字コード)・[ファイルの保存](#ファイルの保存)・[フォルダを動かす消す操作](#フォルダを動かす消す操作)・[作品の番号とお店](#作品の番号とお店)
- [テスト](#テスト)：[サーバー（Rust）](#サーバーrust)・[拡張機能](#拡張機能のテストと組み立て)・[CI](#ci)
- [版を出す](#版を出す)・[拡張機能の版と ID](#拡張機能の版と-id)・[片付け](#片付け)

## 進め方

1. main からブランチを切ります（main へ直接は push できません）
2. 変えます。ファイルを足したら下の [ファイル](#ファイル) の表も、画面のボタンや動きを変えたら `docs/` のページも直します。使う人に見える変更は、`CHANGELOG.md` の「未リリース」に書きます
3. push の前に、変えた所の [テスト](#テスト) を通します（全体のテストは CI が回します）
4. PR を作ります。タイトルは「領域：何をするか（補足）」、本文は「## 内容」と「## 確かめたこと（手元）」にします（squash でマージされ、そのままコミットになります）

| 変えた所 | 回すもの |
|---|---|
| `server/` | `server/` で `cargo fmt --check`・`cargo clippy --all-targets -- -D warnings`・直したクレートのテスト（[サーバー](#サーバーrust)） |
| `extension/` | `extension/` で `npm test`・`npm run typecheck`・`npm run build`、根で lint |
| `playnite/` | 根で `dotnet build playnite -c Release` と `dotnet test playnite/tests`。形（`playnite.json`）を変えたら `server/` の `cargo test` も |
| `heronite/` | 根で `node --test "tests/*.test.js"` と lint。形（`playnite.json`）を変えたら `server/` の `cargo test` も |
| `tools/clean.js` | 根で `node --test "tests/*.test.js"` と lint |
| 文書だけ | `server/` で `cargo test --test repo_files`（リンクの先があるか・もうないファイルを案内していないか） |

lint は、根で `npx --yes @biomejs/biome@2.6.11 lint` です。

## ファイル

### アプリ（`server/`）

Rust の Cargo の Workspace です。根の `server/Cargo.toml` に、依存の版と組み立ての設定をまとめています。組み立てた物を `Ludifolio.exe` の名前で置きます（git には入れません。git で使うときは、`server/` で `cargo build --release` を回し、`server\target\release\ludifolio-bin.exe` を写します）。

| クレート（`server/crates/`） | 内容 |
|---|---|
| `bin` | exe。起動・二重起動の防止・終わり方。窓を持たない exe で、GPUI の窓を開く（`-NoBrowser` のときは開かない）。`build.rs` と `assets/ludifolio.ico` は exe に入れるアイコンと名前 |
| `gui` | GPUI の画面。Windows だけで組み立てる（Linux では `--exclude ludifolio-gui`）。操作は `api.rs` から、app の型のある操作を同じプロセスの中で呼ぶ |
| `app` | App の状態と操作。画面が呼ぶ型のある操作（`server::run`。1 つずつ順に動かし、終わる途中は変える操作を断る）、HTTP で受ける 3 本（`server.rs` の `dispatch`）、裏の処理の後始末、終わり方の見張り（`watch.rs`）、前の版（3.x まで）のデータが残っていれば始めない（`old_data.rs`） |
| `http` | HTTP の受け口（axum）。受けるのは `POST /api/as-results`（拡張機能）・`POST /api/show`（2 つ目の起動が、開いている窓を前に出す。`-Work` で頼まれた作品も渡す）・`GET /api/ping` だけで、ほかは 404。要求を `dispatch` に渡し、答えに安全のための見出しを付ける |
| `core` | 判定などの中身。画面・HTTP・App の状態は持たない。Linux でもテストする |
| `net` | ネットから取る部品（表紙・作品名。ureq）。Windows は TLS も証明書もプロキシも Windows のもの、ほかの OS は rustls |
| `platform` | OS の部品。`sys`（名前付き Mutex・プロセス・文字コード・ごみ箱・ファイルを開く など）・`reg`（レジストリの利用者の鍵）・`ui`（選ぶ窓・ショートカット・知らせの窓）・`clock`（日付と時刻。どの OS でも同じ。ほかのクレートは jiff をじかに使わず、ここを通す）。`clock` のほかは、Windows では `src/windows/`、ほかの OS ではテストのための代わり（`src/portable/`）を使い、関数の名前と形は同じ。ほかのクレートは `platform::sys::…` のように直接呼ぶ |

いろいろな画面で使う core の部品は、`title.rs`（作品名の整え・似かた・RJ番号）、`stores.rs`（お店の番号・作品名・表紙の取り方）、`owned.rs`（手元の候補集め・照らし合わせ・`links.json`）、`fsx.rs`（ファイルの読み書き）、`jobs.rs`（裏の処理）、`playtime.rs`（遊んでいる作品の見張り）、`covers.rs`（表紙）、`work_info.rs`（Playnite に出す作品情報）、`dlsite_news.rs`（DLsite の更新情報）です。

Rust のコメントに出てくる `owned-*.ps1` は、書き直す元にした前の PowerShell 版のファイルの名前です（git の履歴にあります）。

### 画面とファイル

画面は、描く所（`gui`）・操作（`app`）・中身（`core`）の 3 つに分かれています。`gui` の `*_model.rs` は、描かない計算だけを置く所です。

| 画面 | `gui/src/` | `app/src/` | `core/src/` |
|---|---|---|---|
| ライブラリ | `library.rs`・`library_model.rs`・`covers.rs`（表紙をメモリーに持つ数） | `library.rs` | `library/`・`identify/version.rs`（作品の中から読む版） |
| 　届いたもの | `arrivals.rs`（取り込みは下の欄と「更新」に渡す） | `arrivals.rs` | `arrivals.rs` |
| 　作品を取り込む | `add_work.rs` | `import/new_work.rs`・`import/expand.rs`（展開） | `rename.rs`（名前） |
| 　パッチ | `patch.rs` | `import/patch.rs` | `patching.rs` |
| 　セーブ | `saves.rs`（「重なった作品」でも使う） | `tools/saves.rs` | `dedupe/saves.rs`・`dedupe/outside.rs`（AppData の保存先）・`dedupe/prefs.rs`（Unity の PlayerPrefs）・`dedupe/auto.rs`（遊び終わったとき）・`dedupe/restore.rs` |
| 　片付ける | `library.rs` | `tools/cleanup.rs` | `dedupe/cleanup.rs`・`playnite.rs`（Playnite の記録を読む） |
| 　Playnite に渡す写し | （画面はない） | `playnite.rs`（いつ書くか） | `playnite.rs`（中身の形） |
| 　Heronite に知らせる | （画面はない） | `heronite.rs`（写しを書き直したら、動いている Heronite に渡す） | |
| 更新 | `updates/`・`updates_model.rs` | `updates.rs`・`dlsite_news.rs`（DLsite の更新情報を、いつ尋ねるか）・`import/mod.rs`（新しい版の取り込み） | `updates.rs`・`dlsite_news.rs`・`work_date.rs`（ファイルの日付から、いつの版かを推す） |
| 照らし合わせ | `check.rs`・`check_model.rs` | `check.rs` | `wishlist.rs`・`owned.rs` |
| フォルダ名 | `rename/`・`rename_model.rs` | `tools/rename.rs` | `rename.rs`・`identify/` |
| 重なった作品 | `dedupe.rs`・`dedupe_model.rs` | `tools/dedupe.rs` | `dedupe/` |
| ブックマーク | `bookmark_page.rs`・`bookmark_page_model.rs` | `bookmark_tools/` | `bookmark_file.rs` |
| 設定・新しい版のお知らせ | `settings.rs`・`settings_model.rs` | `settings.rs`・`version_check.rs`・`shell.rs`（選ぶ窓） | `settings.rs`・`version_check.rs` |

- どの画面でも使う部品：`ui.rs`（見出し・枠・知らせ）、`job.rs`（裏の処理の進み具合と「やめる」）、`bookmark_ops.rs`（ブックマークを書き換える流れ・Edge の手順）、`testkit.rs`（画面のテストの部品）
- `gui` のファイルの名前を `bookmarks…` で始めないでください。`.gitignore` の `Bookmarks*` に当たって、git に入りません（`repo_files.rs` が確かめます）
- 裏の処理を足すときは、結果の型（`JobResult` を付けた struct）を作り、`app.jobs.start_for::<型>` で始めて `JobId<型>` を返します。画面は `job::start_with` で、型のまま受け取ります
- app の操作は 1 つずつ順に動くので、その中でネットに尋ねません。時間のかかることは裏の処理にします（新しい版の知らせは、`gui` の `api.rs` の `check_version_now` が裏のスレッドで尋ねます。「届いたもの」の落とし先は、`api.rs` の `arrivals` が操作の順番の外で見ます）

### 拡張機能（`extension/`）

Edge の拡張機能「Ludifolio」の元です。WXT で組み立て、`npm run build` で `extension/.output/chrome-mv3/` にできた物を Edge で読み込みます。`.output/`・`.wxt/`（WXT が作る型）・`node_modules/` は git に入れません。

| ファイル | 内容 |
|---|---|
| `package.json`・`package-lock.json` | 拡張機能の版（WXT が manifest の `version` にする）と、組み立ての道具 |
| `wxt.config.ts` | manifest の中身（名前・説明・`key`・権限・アイコン）と、組み立てを縮めない設定 |
| `entrypoints/background.ts` | service worker。ブックマーク係の書き換え、AS Patch Finder の通信の受け口、拡張機能の読み込み直し |
| `entrypoints/bookmark-panel.content.ts` | ブックマーク係のパネル |
| `entrypoints/apf.content.ts` | AS Patch Finder を始める |
| `entrypoints/ext-version.content.ts` | Ludifolio が URL に付けた版（`&gpt-ext=<版>`）をページが読む前に外し、拡張機能のほうが古ければ、読み込み直しを `background.ts` に頼む（できなければ知らせる） |
| `lib/bookmark-ops.ts` | ブックマーク係の判定（何を消す・足す・移すか）と、頼み・答えの形。画面もブラウザも触らない |
| `lib/page-hash.ts` | URL の `#` で渡された作品のリスト・合言葉・ブックマークの操作を、ページのスクリプトから隠す。`ext-version.content.ts` が `document_start` で外して置き、使う側が 1 回だけ取り出す |
| `lib/ext-version.ts` | 版を比べる・URL の `#` から版を外す |
| `lib/self-update.ts` | 拡張機能が古いとき、自分を読み込み直して、開こうとしていたページを開き直す |
| `lib/apf/` | AS Patch Finder の本体。`index.ts`（ページを見て始める）、`types.ts`（データの形）、`parse.ts`（解析。画面を触らない）、`store.ts`（保存の写しと `mutateAuto`）、`fetch.ts`（`background.ts` に頼む通信）、`revisions.ts`（DLsite の更新情報）、`works.ts`（作品の印）、`dom.ts`（画面の小さな部品）、`search-page.ts`（検索結果の整理）、`auto-panel.ts`（自動検索のパネル）、`forum-page.ts`（フォーラム・スレッドの印）、`dlsite-box.ts`（DLsite の作品ページの箱） |
| `public/icons/` | 拡張機能のアイコン（16・32・48・128） |
| `tests/`・`vitest.config.ts`・`tsconfig.json` | テスト（Vitest。JavaScript のまま）と、型の確かめの設定 |

- どのページで動くか（`matches`・`runAt`）は、`entrypoints/` の各ファイルに書きます。ページやブラウザを触る処理は `main()` の中に書きます（組み立てのときに Node で読まれるため）
- ブラウザの API は、`wxt/browser` の `browser` を `import` して使います（`chrome.*` は使いません）
- AS Patch Finder の保存（`auto`）は、必ず `mutateAuto(a => …)` を通して変えます。直接書き換えると、AS のタブを 2 つ開いたときに、もう片方の結果や設定を消します
- 保存の形（`apf-*`）は変えません。変えると、使っている人の保存が読めなくなります

### Playnite のプラグイン（`playnite/`）

Ludifolio のライブラリを Playnite 10 に並べるプラグインです（C#。Playnite 10 に合わせて .NET Framework 4.6.2）。Ludifolio が書く `data\playnite.json` を読み、Playnite の記録を `data\playnite-played.json` に書くだけで、Ludifolio とは直接つながりません。

| ファイル | 内容 |
|---|---|
| `LudifolioPlugin.cs` | Playnite とのやりとり（足す・合わせる・開いたままでも合わせる・起動・メニュー。「Ludifolio で開く」は、exe を `-Work <作品の鍵>` で起動する） |
| `LudifolioSettings.cs` | 設定（Ludifolio のフォルダ）と、その画面 |
| `Catalog.cs` | `playnite.json` を読む。形を決めているのは `server/crates/core/src/playnite.rs` |
| `CatalogWatch.cs` | `playnite.json` が書き変わったかを見る（Playnite を開いたままでも合わせるため） |
| `Played.cs` | Playnite の記録（プレイ状況・遊んだ日と時間）を `playnite-played.json` に書く。読むのは `server/crates/core/src/playnite.rs` |
| `Synced.cs` | 前に写した中身の控え（Playnite で手で直したもの・空にしたものを戻さないため） |
| `extension.yaml` | プラグインの名前と版。プラグインを変えたら `Version` を上げる（Ludifolio の版とは別） |
| `Ludifolio.Playnite.csproj` | 組み立ての設定。`PlayniteSDK` の版は、いちばん古い対応の Playnite を決めるので、要るときだけ上げる（Dependabot に入れていない） |
| `tests/` | Playnite の部品を使わないファイルのテスト（MSTest）。`sample.json` は `playnite.json` の見本で、Rust のテストも読み、形がずれたら落ちる |

- `playnite.json` に欄を足すのはかまいません（古いプラグインは読み飛ばします）。前のプラグインで読めなくなる変え方なら、`playnite.rs` の `FORMAT` と `Catalog.KnownFormat` を上げます
- プラグインの番号（`LudifolioPlugin.Id` と `extension.yaml` の `Id`）は変えません。変えると、使っている人の Playnite に入っている作品が、このプラグインのものでなくなります
- 本物の Playnite で試すときは、`Playnite.DesktopApp.exe --userdatadir <一時フォルダ>` で起動し、その中の `Extensions\Ludifolio\` に組み立てた物を置きます。ふだんのライブラリには触りません（Playnite は 1 つしか動かないので、先に閉じておく）
- Playnite 11 は .NET 10 で、プラグインの書き方も変わります。出たら作り直すので、薄いままにしておきます

### Heronite の拡張機能（`heronite/`）

Ludifolio のライブラリを Heronite に並べる拡張機能です（JavaScript。組み立ては要りません）。Playnite のプラグインと同じ `data\playnite.json` を読み、何も書きません。

| ファイル | 内容 |
|---|---|
| `extension.toml` | 名前・版・使う権限。変えたら `version` を上げる（Ludifolio の版とは別） |
| `main.js` | 一覧を読んで、作品・情報・表紙を合わせる |
| `README.md`・`icon.svg` | Heronite の画面に出る説明と印。`icon.svg` は `docs/images/logo.svg` の写し |

- テストは `tests/heronite.test.js`（Heronite の代わりに作り物を渡す。`playnite/tests/sample.json` を読む）
- `id` と `[library]` の `store` は変えません。変えると、もう並んでいる作品が、この拡張機能のものでなくなります
- `store.sync` の `coverUrl` を空にしません。空にすると、Heronite が作品名を外のサイトに送って表紙を探します
- 拡張機能はファイルを見張れないので、写しを書き直したら Ludifolio（`server/crates/app/src/heronite.rs`）が知らせます
- 本物の Heronite で試すときは、持ち運び版を使います。環境変数 `HERONITE_DATA_DIR` に一時フォルダを入れ、`heronite.exe --ext-dev <heronite のフォルダ>` で起動します（保存のたびに読み直します）。`heronite.exe ext check heronite` で、入れられる形かを確かめられます

### 文書

| ファイル | 内容 |
|---|---|
| `README.md` | 入口（何のツールか・ダウンロード・はじめての 5 分・リンク） |
| `CHANGELOG.md` | 版ごとの変わったこと。Release の説明はここから作る（[版を出す](#版を出す)） |
| `CONTRIBUTING.md` | この手引き |
| `docs/` | 使い方のページ（作業ごと。目次は `docs/README.md`）。Release の ZIP にも入れる |
| `docs/images/` | README と docs の画像。`banner.png` は README の頭のバナー、`logo.svg` はロゴの元。画面の画像は、作品名・表紙・番号をすべて作り物で撮り、名前に版を入れる（撮り方は `.agents/skills/screenshot`）。`main-*.png` は「ライブラリ」、`arrivals-*.png` はその「届いたもの」の欄、`extension-install-*.png`・`extension-reload-*.png` は Edge の拡張機能の画面 |
| `docs/_config.yml`・`docs/favicon.ico` | GitHub Pages（https://hoyomaru.github.io/ludifolio/）の設定とタブのアイコン。Pages は main の `docs/` をそのまま公開する（`docs/dev` は除く） |
| `docs/dev/` | 開発の経緯（`history.md`）と、AI に作業を頼むときの例（`prompts.md`）。Pages と ZIP には載せない |
| `AGENTS.md`・`CLAUDE.md` | AI のエージェントの手引き。中身は `AGENTS.md` にあり、`CLAUDE.md` は Claude Code がそれを読むための 1 行だけ |
| `.agents/skills/`・`.claude/skills/` | AI のエージェントが決まった作業をするときの手順（`pr`・`release`・`screenshot`）。`screenshot` の `gui.py` は、作り物のデータで Ludifolio を見えない所に起動し、押す・打つ・写す道具。中身は `.agents/skills/` にあり、`.claude/skills/` は案内だけ |

- docs から docs の外へのリンクは、Pages と ZIP で切れないよう、GitHub の URL で書きます
- 画面のボタンの名前は、画面と同じ字で「」に入れて書きます。画面のほうを変えたら、docs も探して直します

### GitHub と道具

| ファイル | 内容 |
|---|---|
| `.github/workflows/ci.yml` | テストと組み立て（[CI](#ci)） |
| `.github/workflows/codeql.yml` | コードの安全の点検（CodeQL）。Rust は時間がかかるので週に 1 回だけ、ほかの言語は PR でも回す |
| `.github/workflows/release.yml` | タグ `vX.Y.Z` の push で、Release を出して ZIP を付ける（[版を出す](#版を出す)） |
| `.github/dependabot.yml`・`.github/workflows/dependabot-auto-merge.yml` | GitHub Actions・拡張機能の npm・サーバーの Rust の依存の版を、毎月まとめて上げる PR（公開から 7 日たった版だけ）と、その PR に auto-merge を付ける仕組み。メジャーの更新と、`wxt`（0.x）・`gpui-kit`（画面の部品）は、中身を見てから手でマージする。`gpui-kit` を上げるときは、窓を写して前の版と比べる |
| `.github/ISSUE_TEMPLATE/` | issue のフォーム（`bug_report.yml`）と、空の issue を止めて docs へ案内する `config.yml` |
| `.github/SECURITY.md` | 安全にかかわる不具合の知らせ方 |
| `server/about.toml`・`server/about.hbs` | Release の ZIP に入れるライセンスの一覧（`THIRD-PARTY-LICENSES.html`）を `cargo about` で作るときの設定とひな形。新しい依存のライセンスが `accepted` になければ、CI の `linux` が落ちる。足してよいかを確かめてから足す |
| `biome.json` | JavaScript・TypeScript の lint の設定（書式は見ない） |
| `tools/clean.js`・`tests/clean.test.js` | 手元の作業フォルダの片付け（[片付け](#片付け)）と、そのテスト |
| `tests/heronite.test.js` | [Heronite の拡張機能](#heronite-の拡張機能heronite)のテスト |
| `tools/make-icon.py` | `ludifolio.ico` と拡張機能のアイコンを作り直す（Python と Pillow が要る）。ロゴの形を変えたら、`logo.svg` とこのファイルの点を両方直す。`docs/favicon.ico` は `ludifolio.ico` の写し |

## 画面の決まり

Ludifolio の窓（`server/crates/gui`）に画面や部品を足す・直すときの決まりです。飾りと説明を減らし、することがひと目でわかる画面にするためです。部品は `ui.rs` にあるものを使い、画面ごとに色や大きさを決めません。

- **飾り**：光る効果・グラデーション・見出しの上の小さな札・行やカードの左端の色の線は使いません。アイコンは絵文字でなく Lucide を使います（部品にないものは、`ui.rs` の `icon_assets!` に足します）。文字のないボタンには `tooltip` と `accessibility_label` を付けます
- **文字の大きさ**：見出し 22・区切り 16・本文 14・補助 12 の 4 つだけにします。差は、太さと色（`faint_color`）で付けます
- **文**：読まなくてもわかる説明や、同じ内容のくり返しは書きません。書くのは、元に戻せない操作のこと・外へ送るもの・押す前の判断に要る条件です。根拠のない数字は出しません
- **ボタンの名前**：「OK」「送る」「消す」だけにせず、何をどうするかを書きます（「選んだものを消す」「このセーブに戻す…」）。押したあとにもう一度確かめる・選ぶものには「…」を付けます
- **ボタンの見た目**：黒いボタン（`primary`）は、出ている間いちばんすることの多い 1 つだけにします（「届いたもの」のように 1 件ずつ勧めるときは、1 件に 1 つ）。「やめる」は枠なし（`ghost`）にします
- **札**：気をつけること（`warn_tag`）と、することがあるもの（`todo_tag`）だけに付けます。「最新」「持っている」などのふつうの状態は、文字で出します。「動いています」のような印は、本当に動いている間だけ出します
- **一覧の行**：行の全体を押せるようにします（`click_row`）。行の中のボタンやチェックは `row_buttons` で包みます（包まないと、行も押したことになります）
- **入力の部品**：同じ役割のものは同じ部品にします（オン・オフはどれもチェックボックス）
- **確かめる欄**：別の窓を重ねず、その画面の中に出します（`confirm_box`）
- **スクロール**：画面ごとに 1 つにします。例外は、ライブラリの一覧の上と下に開く欄（届いたもの・セーブなど）だけです。長くなっても、一覧が見えなくならないようにするためです
- **窓の幅**：いちばん小さい大きさ（940×560。`lib.rs`）でも、列が重ならないことを見ます。表紙の大きさは決めておき、読み込みの前後で行の高さが変わらないようにします

## 文字コード

ファイルは UTF-8（BOM なし）で保存します。`.editorconfig` と `.gitattributes` で、文字コードと改行（CRLF。Dependabot が直す `extension/package.json` だけは LF）をそろえています。

PowerShell（`*.ps1`）と bat のファイルは足しません。Windows PowerShell 5.1 の文字コード（BOM）の決まりがまた要るためで、`repo_files.rs` が「ない」ことを確かめます。手元の道具は Node（`tools/*.js`）か Rust で書きます。

## ファイルの保存

ファイルは `write_text_safely`（`server/crates/core/src/fsx.rs`）で書きます。横の `.tmp` に書いてから差し替えるので、途中で止まっても元のファイルは壊れません。ウイルス対策ソフトや検索インデックスが一瞬ファイルを開いていると差し替えに失敗するので、そのとき（IOException）だけ、少しずつ長く待って最大 5 回やり直します（合計約 2.5 秒）。フォルダが無いなど、待っても直らないものはすぐ失敗にします。

保存したファイルは `settings::read_saved` で読みます。ほかのソフトが開いている・壊れているときに、空の中身で上書きしないためです（`tests/unreadable.rs` が確かめます）。

AS Patch Finder は 1 作品調べるたびに全部の結果を送ってくるので、`as-results.json` には毎回書かず、途中の結果はメモリに置いて 30 秒ごとにまとめて書きます（`save_pending`）。調べ終えたとき・TSV を読み込んだとき・Ludifolio を終えるときは、すぐ書きます。状態を読む・書く所は、メモリの途中結果を重ねる `read_now`・`save_now`（`server/crates/app/src/updates.rs`）を使います。core の `read_web_state` をそのまま使うと、古い結果が見えたり、途中の結果を古いファイルで上書きしたりします。

## フォルダを動かす・消す操作

作品のフォルダの場所は、更新の一覧・ライブラリ・重なった作品・照らし合わせの候補が、それぞれ覚えています。フォルダを動かす・消す操作を足したら、最後に `after_folder_changes`（`server/crates/app/src/changes.rs`）を呼んで、全部にそろって伝えます。

## 作品の番号とお店

作品の番号は、DLsite の RJ番号（`RJ01234567`。VJ・BJ・RE も）と、DLsite 以外のお店の番号（`Steam 1234560` のように「お店の名前 番号」）の 2 種類です。対応しているお店は `server/crates/core/src/stores.rs` の `STORE_PREFIXES` にまとめてあります（Steam・FANZA・BOOTH・Getchu・DiGiket・Melonbooks・Toranoana・Gyutto・Fantia）。お店の番号は、この書き方（大文字小文字も）のまま扱います。

番号の読み方は 2 つあります。どちらを使うか決めてから書きます。

- `title::find_code`：RJ番号だけ。DLsite でしか使えない所（DLsite の検索・作品名の取得、ブックマークの DLsite の URL）で使う
- `identify::work_code`：RJ番号と、名前の頭のお店の番号。作品を番号で見分ける所（フォルダ名をそろえる・ライブラリ・更新・重なった作品・表紙）で使う

ほかに、貼られた URL や文字から番号を読む `stores::to_store_code`、文の中の URL から番号を拾う `stores::find_store_codes`（readme など）、作品のページを開くリンクの `stores::page_link` があります。印とメモの鍵（`library_key`）と表紙の鍵（`cover_key`）は、RJ番号は大文字にし、お店の番号はそのまま使います。

お店を足すときは、次の所をそろえて直します（DLsite だけで動く所は直しません）。

- `stores.rs`：`STORE_PREFIXES`、作品のページ（`PAGE_RES`）、URL から番号を読む式（`STORE_CODE_RES`）、作品名の取り方（`store_source_title`）、作品情報の取り方（`store_source`。年齢確認の cookie・文字コード）、表紙の画像（`store_source_cover`・`cover_hosts`）、ボタンの名前（`page_link`。日本語の名前にするとき）
- 名前の頭の番号の式：`identify/mod.rs` の `STORE_PREFIX_RE` と `store_code_of`、`dedupe/group.rs` の `STORE_HEAD_RE`
- 表紙のファイル名：`server/crates/app/src/web.rs` の `COVER_RE`
- 画面と文書のお店の一覧：`server/crates/app/src/tools/rename.rs` のエラーの文、`server/crates/gui/src/rename/` の案内、`docs/folder-names.md` の「DLsite 以外で買った作品」（ほかのページは、ここへリンクしています）

作品名や表紙の取り方は、実際のページを取って形を確かめてから決めます。テストのページは作り物にし、確かめるために本物の番号を使ったテストはコミットしません。

## 作品の版

- `updates::folder_version`：フォルダ名の版。名前を変える・消すものを決める所（フォルダ名をそろえる・重なった作品・新しい版の取り込み）は、これだけを使う
- `identify::inside_version`：フォルダ名に版がない作品の、中から読んだ版と読んだ所。まちがうことがあるので、画面に出すときは、どこから読んだかも出す
- 目録の行（`library::Item`）の `best_version` は、フォルダ名の版、なければ中から読んだもの。ライブラリ・届いたもの・Playnite に渡す写しで使う
- `work_date::work_date`：中のファイルの日付から推した、いつの版か。版の番号では比べられない作品を、更新の画面で、AS の日付版か DLsite のいちばん新しい更新（拡張機能が結果に付けて送る。設定で選べば `dlsite_news.rs` が自分で尋ねる）と比べるときだけに使う。推定なので、版で比べた答え（「新しい版あり」）とは混ぜない

## テスト

### サーバー（Rust）

Rust は https://rustup.rs から入れます（1.100 以上。`server/Cargo.toml` の `rust-version`）。

```
cd server
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cd ..
```

`cargo test` の代わりに `cargo nextest run` でも回せます（CI はこちら。テストを全部同時に回すので、手元では組み立てのあと約 10 秒で終わります）。入れるには `cargo install cargo-nextest --locked` か、https://nexte.st の組み立て済みの exe を使います。テストごとに別のプロセスになるので、port や一時フォルダの名前はテストごとに変えます。全体の長さはいちばん長いテストで決まるので、決まった時間を待つテストは短くします（ふだんの待ちが長い所は、`App` の `Args` や引数で短くできるようにする）。

push の前に手元で回すのは、直したクレートのテストだけで足ります（全体は CI が回し、落ちた PR はマージされません）。全体の約 3 分の 1 の時間で済みます。

```
cargo nextest run --lib -E "package(ludifolio-gui)"                  # gui を直したとき
cargo nextest run --lib --test import -E "package(ludifolio-app)"    # app の取り込みを直したとき（関係する tests/ のファイルを --test で足す）
```

起動・終わり方（`crates/bin`）や、いくつものクレートにまたがる所を直したときは、手元でも全体を回します。

`-p ludifolio-core` のようにクレートを選ぶと、cargo は依存を別の機能の組で作り直します（全体のテストの後でも、初めは約 20 秒かかり、`server\target` も 0.3 GB ほど増えます）。1 つのテストのファイルだけを回すなら、`-p` を付けずに `--test 名前` で選びます。

| 場所（`server/crates/`） | 確かめること |
|---|---|
| 各ファイルの `mod tests` | 計算や判定。`gui` の画面のファイルには、画面の操作のテストもある |
| `app/tests/` | サーバーの振る舞い。exe を起動せずに App を作り、画面と同じ型のある操作を呼ぶ（`common/mod.rs` の `Srv::read`・`write`・`refused`・`job`）。HTTP で来る 3 本は、`dispatch` に合言葉つきの要求を直接渡す（`Srv::send`） |
| `bin/tests/` | exe でないと確かめられないこと（起動・二重起動・合図が途絶えたら終わる・port がふさがっている・本物の HTTP の頭）。Windows だけ。`-NoBrowser` を付けて起動し、終わらせるときは合図を止めて `-IdleSeconds` を待つ。テストごとに別の port を使う |
| `core/tests/repo_files.rs` | リポジトリの形。`.gitignore` に当たるファイル・`*.ps1` と bat・もうないファイルの案内・リンク切れ・版の食い違い・拡張機能の `key` |
| `core/tests/unreadable.rs` | 保存したファイルを読めないときに、空の中身で上書きしないか |
| `core/tests/after_move.rs` | フォルダを動かしたあとで `links.json` を書けなくても、済んだことが結果に残るか。Windows だけ |

Linux では、Windows の答えに頼るもの（ごみ箱・並び・短い名前・遊んでいる作品の見張りなど）を ignore にしています。フォルダ・ファイルを選ぶ窓のテストは、`cargo test -- --ignored` で回します（画面のある PC で、窓を出して「キャンセル」「フォルダーの選択」を押したことにします。CI では回しません）。

**画面の操作のテスト**は、窓を出さない gpui-kit の test-support で回します（CI でも回ります）。

- 部品は `gui/src/testkit.rs` です。`open` で一時フォルダの App をつないだ画面を開き、`act` で操作を呼び、`read` で状態を読みます（どれも裏の処理が済むまで待ちます）。「作品を集める」などの App の裏の処理は、`wait_until` で終わるまで待ちます。起動を作り物にするなど、App の引数を変えるときは `api_with` を使います
- テストには `#[gpui_kit::test]` を付けます。テストの mod では `use super::*` を使わず、要るものを名前で読み込みます（画面のファイルの `use gpui_kit::*` の `test` が、標準の `#[test]` を上書きしてしまいます）

**組み立ての設定**は 2 つあります（`server/Cargo.toml`）。

- `--release`：手元で使う exe と、CI の `build`。LTO をかけないので、ソースを変えたあとの組み立てが速い（約 10 秒）
- `--profile dist`：配る exe（`server\target\dist\ludifolio-bin.exe`）。LTO があり、Release のときだけ組み立てる（exe は 1 割ほど小さい）

テストと clippy は debug で回します。`server\target` を小さくするため、debug のデバッグ情報は行番号だけにしています。デバッガで変数を見たいときは、`[profile.dev]` の `debug` を外します。

同時に組み立てる数は、`server/.cargo/config.toml` で 8 にしています（メモリを使いすぎないため）。変えたいときは、環境変数 `CARGO_BUILD_JOBS` に数を入れて回します。CI は、runner の CPU の数（4）をこれで入れています。

### 拡張機能のテストと組み立て

Node.js 22 以上を使います。最初と、`package-lock.json` が変わったときに `npm ci` を回します（WXT の型 `.wxt/` もできます）。

```
cd extension
npm ci
npm test
npm run typecheck
npm run build
```

組み立てたら、Edge の `edge://extensions` で「再読み込み」を押します。Edge には `extension\.output\chrome-mv3` を読み込んでおきます。WXT の開発の起動（別のプロファイルの Edge を開く `wxt`）は使いません。

- テスト（Vitest。`extension/tests/`）では、ブラウザの API が WXT の作り物（`fakeBrowser`）になります。保存はメモリーの中で、テストごとに `fakeBrowser.reset()` でまっさらにします。`defineBackground` などは自動で読み込まれます
- 型は `tsc` で確かめます（`strict: true`。テストの JavaScript は見ません）

### lint と、手元の道具のテスト

根で回します。根には package.json を作らず、Biome は版を固定して npx で動かします。指摘が誤りのときは、その行に `biome-ignore` と理由を書きます。

```
npx --yes @biomejs/biome@2.6.11 lint
node --test "tests/*.test.js"
```

### CI

push と PR で、`.github/workflows/ci.yml` が次を回します。**必須のチェックは `js`・`build`・`rust`・`linux`** です。

| ジョブ | すること |
|---|---|
| `changes` | 変わったのが文書だけかなどを見分け、要らないジョブを飛ばす |
| `js`（Ubuntu） | 拡張機能のテスト・型・組み立て、Playnite のプラグインの組み立てとテスト、手元の道具のテストと構文、lint |
| `build`（Windows） | exe の組み立て（`--release`）、ターミナルの窓を出さない exe か |
| `rust`（Windows） | 書き方（rustfmt・clippy）と Rust のテスト全部（nextest） |
| `linux`（Ubuntu） | Linux で組み立てて、Linux で回せるテスト。依存や一覧の設定が変わったときは、ライセンスの一覧が作れるかも見る |

- PR で変わったのが文書だけ（`docs/`・`*.md`・`LICENSE`・`.agents/`・`.claude/`・`.github/SECURITY.md`・`.github/ISSUE_TEMPLATE/`）のときは、`build`・`rust` を飛ばし、`linux` は `repo_files.rs` だけを回します
- PR で `build` が回るのは、依存・組み立ての設定（`Cargo.toml`・`Cargo.lock`・`build.rs`）・ライセンスの一覧の設定・`ci.yml` が変わったときだけです。版の番号の行だけが変わったとき（版を出す PR）は回しません。飛ばしたときは、`rust` が debug の exe で、ターミナルの窓を出さない exe かを確かめます
- 飛ばしたジョブは「通った」扱いなので、そのままマージできます。main への push では、いつも全部を回します
- `build` と `rust` は、依存のクレートの組み立てをキャッシュします（保存は main のときだけ）。依存の置き場（`CARGO_HOME`）は、広げるのが速い作業フォルダのドライブ（`D:`）に移しています

## 版を出す

1. `CHANGELOG.md` の「## [未リリース]」を「## [X.Y.Z] - 日付」に変え、上に空の「## [未リリース]」を作ります。いちばん下のリンクの行も足します。`extension/package.json` と `server/Cargo.toml` の版が、どちらも X.Y.Z になっているかも見ます（[拡張機能の版と ID](#拡張機能の版と-id)）。これを PR にしてマージします
2. main で注釈付きのタグを付けて push します：`git tag -a vX.Y.Z -m vX.Y.Z` → `git push origin vX.Y.Z`。`v*` のタグは、あとから付け替え・削除ができません（ルールセット）
3. `.github/workflows/release.yml` が、配る exe と拡張機能を組み立てて、Release を出します。exe（`exe`）と、拡張機能・プラグイン・ライセンスの一覧（`parts`）を並べて組み立て、`pack` が ZIP にします。ここまでは読み取りだけの権限で、Release に書くのは `publish` だけです
   - タグと組み立てた manifest の版がちがう、または CHANGELOG にその版の欄がないときは、Release を作らずに止まります（`parts` が数分で落ちます）
   - 下書きの Release を作り、説明は CHANGELOG のその版の欄にします（`docs/…` などのリンクは、そのタグの中を指すように直します）
   - ZIP を 2 つ付けてから公開します：`Ludifolio-X.Y.Z-windows-x64.zip` と、同じ中身の `Ludifolio-windows-x64.zip`（README から `releases/latest/download/` でいつも最新を取るため）

ZIP の中は `ludifolio/` フォルダで、使う人に要る物だけです：`Ludifolio.exe`・`extension`（組み立てた物）・`playnite/Ludifolio.pext`（組み立てたプラグインをまとめた物）・`heronite/Ludifolio.heronite-ext`（`heronite/` をまとめた物）・`docs`（`docs/dev` は除く）・`README.md`・`CHANGELOG.md`・`LICENSE`・`THIRD-PARTY-LICENSES.html`（`cargo about` で作る）。入れる物を変えるときは、`release.yml` の `pack` の `git archive` の行（拡張機能は、その下の `extension/` に入れる所）を直します。

付け直したいときは、Actions の画面で「Release」をタグを指定して動かします（ZIP は置き換え、説明はそのまま）。`release.yml` を変えたときは、`dry_run` にチェックを付けて動かすと、組み立てだけを試せます。

ワークフローの `uses:` は、版のタグでなく SHA で指定します（後ろに `# vX.Y.Z` を付ける）。タグは後から別の中身に付け替えられるためです。SHA と版は Dependabot が上げます。

## 拡張機能の版と ID

- `extension/` を変えたら、`extension/package.json` の `version` を上げます（WXT が manifest の版にします）。Ludifolio はこの版を AS・DLsite を開く URL に付けるので、古い拡張機能は自分を読み込み直します（できないときは「古いままです」と知らせます）
- `server/Cargo.toml` の `[workspace.package]` の `version` も同じ版にします（ちがうと `repo_files.rs` が落ちます）。exe の版で、新しい版の知らせは、これと GitHub のタグを比べます。この版を使うのは exe の `crates/bin` だけで、`App::new` に渡します。ほかのクレートの版は `0.0.0` のまま変えません（変えると、中身が同じでも全部の組み立て直しになります）
- `extension/wxt.config.ts` の `key`（公開鍵）は、消さない・作り直さないでください。拡張機能の ID（`kdgnakgbjhejkflgkjcnodfoloahhdjn`）はこれで決まり、変わると使っている人の保存が読めなくなります。秘密鍵は `.crx` に固めるときしか要らないので、持っていません

## 片付け

作業に区切りがついたら、`tools/clean.js` で手元を片付けます（`--dry-run` を付けると、消さずに消す物を出すだけ）。リポジトリの中身と個人のデータには触りません。

```
node tools/clean.js --dry-run
node tools/clean.js
```

1. 手元だけに残ったブランチを消す。GitHub はマージしたブランチを消すが、手元のブランチは残ってたまる（squash でマージするので、`git branch -d` では消えない）
2. `server\target` から、もう使わない組み立て結果を消す（cargo は自分では消さないので、たまっていく）。消すのは、`Cargo.lock` にもうない版の依存と、1 日（`--keep-days` で変えられる）作り直していない自分のクレート・増分だけ。今の依存は残るので、次の組み立てが遅くなるのは、多くても自分のクレートの分（1〜2 分）。それでも 15 GB（`--max-gb` で変えられる）を超えていたら、`--full` を付けて回すと全部消せる（`cargo clean`。次の組み立てはゼロから）。cargo が動いている間は回さない
3. `.gitignore` で隠れている物のうち、個人のデータと組み立て結果を除いた物（ほかのツールが作った作業用のフォルダなど）を一覧に出す。消さないので、要らなければ手で消す

1 だけなら、git の短いコマンド（エイリアス）にしておくと手軽です（1 回だけ登録。どのリポジトリでも `git gone` で使える）。

```
git config --global alias.gone "!git fetch --prune --quiet && git for-each-ref --format='%(refname:short)%(upstream:track)' refs/heads | sed -n 's/\[gone\]$//p' | xargs -r git branch -D"
```
