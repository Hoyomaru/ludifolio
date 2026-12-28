---
name: screenshot
description: ludifolio の docs に載せる画面の画像を撮る手順。Ludifolio の窓（GPUI）と Edge の拡張機能の画面を、ほかの窓が写らない方法で撮り、赤い枠と番号を描く。画面の画像を足す・撮り直すときや、窓の動きを手で確かめるときに使う。
---

# 画面の画像を撮る

## 決まり

- 作品名・表紙・番号は、すべて作り物にする。本物のライブラリやブックマークは写さない
- **前に出してクリックしない・画面全体を写さない**。使っている人のほかの窓（作業中のアプリ・ファイル名など）が写ったり、クリックがほかのアプリに入ったりする
- 画面がロックされている間は、窓を写せない
- 置き場は `docs/images/`。名前に版を入れる（`main-4.4.png` なら 4.4 の画面）。差し替えたら、前の画像を消し、README と docs のリンクを直す。新しい種類の画像を足したら、`CONTRIBUTING.md` の「ファイル」の表の `docs/images/` の説明も直す

## Ludifolio の窓（GPUI）

このフォルダの `gui.py`（Python と Pillow が要る）を使う。窓を動かすスクリプトを、その場で書き起こさない。足りない操作があれば `gui.py` に足す。

```
cd server && cargo build -p ludifolio-bin && cd ..
python .agents/skills/screenshot/gui.py demo  <作業フォルダ> 40      # 作り物のデータ（40 件）
python .agents/skills/screenshot/gui.py start <作業フォルダ>         # 窓が閉じるまで動き続けるので、裏で動かす
python .agents/skills/screenshot/gui.py do    <作業フォルダ> i s:first c:320,115 "t:灯台" i s:search
python .agents/skills/screenshot/gui.py stop  <作業フォルダ>
```

- 作業フォルダは一時フォルダに作る。ふだん使っている Ludifolio の `data` を使わない
- `start` は、fastsh の `session` か Bash の `run_in_background` で動かす。`do` は、窓が出るまで自分で待つ
- 操作（`c:` 押す・`t:` 打つ・`w:` ホイール・`s:` 写す など）の一覧は、`gui.py` の頭にある。場所は、写した画像のピクセルと同じ
- 操作のあとは `i`（画面が止まるまで待つ）を使う。`z:秒` は、時間そのものを確かめるときだけ
- 見えない別のデスクトップで動かし、入力も撮影もこの窓だけにする。使っている人の画面・マウス・キーボードには触らない（`SetForegroundWindow`・本物のマウス・`CopyFromScreen` は使わない）
- ネットにもごみ箱にも触らない引数（`-FakeDLsite -FakeLaunch -NoRecycle`）で起動する
- `demo` が作るのは、ライブラリの目録・表紙・設定・ブックマーク。ほかの画面のデータ（`as-results.json`・`library-notes.json` など）は、起動の前に `<作業フォルダ>/data` に作り物を足す

## Edge の拡張機能の画面

画面に出さない Edge（`--headless=new`）を、まっさらな利用者データで動かし、DevTools の口（CDP）で操作して写す。このフォルダの `cdp.mjs` を使う。

```powershell
$p = "<作業用のフォルダ>\edgeprof"   # まっさらな利用者データ（使っている Edge のものは使わない）
$ext = "<リポジトリ>\extension\.output\chrome-mv3"   # 先に extension で npm run build しておく
$edge = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
Start-Process $edge -ArgumentList @('--headless=new', "--user-data-dir=$p", '--lang=ja', '--no-first-run', '--hide-scrollbars',
  '--window-size=1280,800', '--remote-debugging-port=9333', "--disable-extensions-except=$ext", "--load-extension=$ext", 'about:blank')
node .agents/skills/screenshot/cdp.mjs 9333 edge://extensions out.png "<写す前に動かす JS（なくてよい）>"
# 終わったら、その利用者データの Edge だけを止める
Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | Where-Object CommandLine -like '*edgeprof*' | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
```

- `--disable-extensions-except` で、Edge に最初から入っている拡張機能を出さない
- 明るい見た目にするには、1 回動かしたあとに `<利用者データ>\Default\Preferences` の `browser.theme.color_scheme` と `color_scheme2` を 1 にする
- 開発者モードのスイッチは、影の DOM の中の `id="dev-switch"`（`FLUENT-SWITCH`）を JS で `click()` する
- 今の Edge には ↻ の印がなく、「再読み込み」という文字のボタン

## 赤い枠と番号

このフォルダの `mark.py`（Python と Pillow が要る）で描く。

```
python .agents/skills/screenshot/mark.py in.png out.png "x0,y0,x1,y1,1;x0,y0,x1,y1,2" [切り抜く x0,y0,x1,y1]
```

番号を空にすると枠だけ描く。描いたら画像を開いて、枠の位置と、作り物でない物が写っていないかを見る。

## 撮れないもの

- SmartScreen の「Windows によって PC が保護されました」：印（Zone.Identifier）を付けた exe を開いても、PC によっては出ない。出ないときは撮らない（Windows のセキュリティの設定は変えない）
