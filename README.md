![Ludifolio — 持っているゲームと、その更新を、ひと目で。](docs/images/banner.png)

# Ludifolio

A Windows app and Edge extension that checks which games you already own and finds new versions and patches for them.

ゲームの翻訳パッチ探しと、気になる作品の管理を楽にするための個人用ツールです。Windows のアプリ「Ludifolio」と、Edge の拡張機能「Ludifolio」（AS Patch Finder・ブックマーク係）の 2 つでできています。

![Ludifolio のライブラリの画面。持っている作品が表紙・版・大きさと並び、新しい版や翻訳の有無がわかる（作品はすべて作り物）](docs/images/main-4.12.png)

## 何ができるか

- **[ライブラリ](docs/library.md)**：持っている全作品を一覧にし、探す・絞り込む・起動する・印とメモを付ける。落とし終えたアーカイブを見つけて取り込み方を勧める「届いたもの」・新しく手に入れた作品の取り込み・翻訳パッチ・セーブの退避・遊び終わった作品の片付けもできる
- **[更新](docs/update.md)**：持っている作品の新しい版を AS で探し、落とした新しい版を取り込む（展開・セーブの引き継ぎ・古い版の片付け）
- **[照らし合わせ](docs/match.md)**：ブラウザのブックマーク（気になる作品）とゲームフォルダを照らし合わせ、「持っている」「たぶん持っている」「持っていない」に分ける
- **[フォルダ名](docs/folder-names.md)**：フォルダ名を `RJ番号 正式な作品名 v版` にそろえ、次から確実に判定できるようにする
- **[重なった作品](docs/duplicates.md)**：同じ作品が 2 つ以上あるものを見つけて、セーブを守りながら片付ける
- **[ブックマーク](docs/bookmarks.md)**：DLsite の URL のまとめて追加と、バックアップから戻す
- **[Playnite で見る・遊ぶ](docs/playnite.md)**：Ludifolio の作品を、Playnite のライブラリに表紙つきで並べるプラグイン（使わなくてもかまいません）
- **[Heronite で見る・遊ぶ](docs/heronite.md)**：同じことを、Heronite でする拡張機能
- **[AS Patch Finder](docs/extension.md#as-patch-finder)**（拡張機能）：フォーラムの検索結果を作品ごとにまとめて、最新版をハイライトする。結果は Ludifolio の画面に直接届く

## 最初に読むこと

> [!WARNING]
> Ludifolio は、あなたの PC のファイルとブックマークを書き換えます。どれも、押す前に確かめの画面が出ます。
> - **フォルダやアーカイブを消します**（「重なった作品」・「更新」の取り込み・ライブラリの「作品を片付ける…」）。ふだんはごみ箱へ送りますが、**USB メモリやネットワークのドライブのものは元に戻せません**。セーブは先に退避します

- **フォルダの名前を変えます**（「フォルダ名」「更新」）。記録が残り、元に戻せます
- **ブックマークを消す・足す・移します**（「照らし合わせ」「ブックマーク」）。書き換える前に、毎回バックアップを取ります
- ネットに送るのは、作品の番号と検索の言葉だけです（[保存されるもの・安全のこと](docs/data-and-safety.md)）

## ダウンロード

**[最新の版をダウンロード（Ludifolio-windows-x64.zip）](https://github.com/Hoyomaru/ludifolio/releases/latest/download/Ludifolio-windows-x64.zip)**

入手先は [GitHub の Releases](https://github.com/Hoyomaru/ludifolio/releases) だけです。変わったことは [CHANGELOG.md](CHANGELOG.md) にあります。

> [!NOTE]
> GitHub の「Code」→「Download ZIP」や「Tags」の ZIP には、`Ludifolio.exe` が入っていません。Release の ZIP を使ってください。

必要なもの：Windows 10・11（64 ビット）、Edge、Chrome か Edge のブックマーク。追加のインストールは要りません。

## はじめての 5 分

1. ZIP を右クリック →「プロパティ」→「許可する」にチェックを入れてから、好きな場所に展開します
2. `Ludifolio.exe` をダブルクリックします。Ludifolio の窓が開き、デスクトップにショートカットを置きます。青い「Windows によって PC が保護されました」が出たら、「詳細情報」→「実行」で開きます（[なぜ出るか](docs/install.md#初めて開くときの警告smartscreen)）
3. 左の「設定」で、気になるリスト（ブラウザのブックマーク）・ブックマークのフォルダ・ゲームフォルダを選びます（[設定の項目](docs/install.md#最初に設定)）
4. Edge で `edge://extensions` を開き、「開発者モード」をオン →「展開して読み込み」で、展開したフォルダの中の `extension` を選びます（[拡張機能](docs/extension.md#入れ方更新)）
5. 「ライブラリ」で「作品を集める」を押します。そのあと「照らし合わせ」や「更新」を使います

> [!IMPORTANT]
> **更新するとき**は、Ludifolio を終了してから、新しい ZIP を**同じフォルダに上書きで展開**します。拡張機能は、次に Ludifolio から AS や DLsite を開いたときに自動で新しくなります（4.4.1 以前から更新したときだけは、拡張機能の「再読み込み」を押します）。別のフォルダに展開すると、設定や記録が古いほうに残ります（[更新のしかた](docs/install.md#更新)）。
>
> 3.x 以前から更新するときだけは、先に 4.1.1 に上げて一度起動します（[くわしく](docs/install.md#3x-以前から更新するとき)）。

## 使い方・困ったとき

- [使い方の目次（docs/）](docs/README.md)（[Web で読む](https://hoyomaru.github.io/ludifolio/)）
- [入れ方・更新・最初の設定](docs/install.md)（git で入れる場合も）
- [困ったとき](docs/troubleshooting.md)：起動できない・つながらない・[元に戻したい](docs/troubleshooting.md#元に戻したい)・[不具合の知らせ方](docs/troubleshooting.md#不具合の知らせ方)

## 開発する人へ

ファイルの役割・テストのしかた・版の出し方は [CONTRIBUTING.md](CONTRIBUTING.md) にあります。

## ライセンス

[MIT](LICENSE)。`Ludifolio.exe` に入っているほかのソフトウェアのライセンスは、Release の ZIP の `THIRD-PARTY-LICENSES.html` にあります。
