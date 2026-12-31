// Ludifolio が書く data\playnite.json を読む。形を決めているのは server\crates\core\src\playnite.rs で、
// tests\sample.json を両方のテストが読み、形がずれたら落ちる。
// Playnite の部品を使わない（Playnite がなくてもテストできるように）
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Net;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;

namespace Ludifolio.Playnite
{
    [DataContract]
    public sealed class Catalog
    {
        /// <summary>読める形の番号。これより大きければ、プラグインのほうが古い</summary>
        public const int KnownFormat = 1;

        public const string FileName = "playnite.json";

        [DataMember(Name = "format")]
        public int Format { get; set; }

        /// <summary>Ludifolio の exe</summary>
        [DataMember(Name = "ludifolio")]
        public string Ludifolio { get; set; }

        /// <summary>その exe が -Work（この作品を出して開く）を受けるか。4.7.0 の playnite.json にはない（false。渡すと、知らない引数として止まる）</summary>
        [DataMember(Name = "openWork")]
        public bool OpenWork { get; set; }

        /// <summary>Ludifolio を開くときの引数。id は出してほしい作品（なければ null）</summary>
        public string OpenArguments(string id)
        {
            // Windows のパスにも番号にも " は入らない
            return OpenWork && !string.IsNullOrWhiteSpace(id) && !id.Contains("\"") ? "-Work \"" + id + "\"" : "";
        }

        /// <summary>ゲームが終わったら、その exe を -BackupSaves（作品のセーブを退避して終わる）で呼んでほしいか。4.8.0 までの playnite.json にはない（false）</summary>
        [DataMember(Name = "autoSaves")]
        public bool AutoSaves { get; set; }

        /// <summary>遊び終わった作品のセーブを退避してもらうときの引数。頼まないときは null</summary>
        public string BackupArguments(CatalogGame g)
        {
            // 終わりの \ は、後ろの " を文字にしてしまう
            var path = g?.Path?.TrimEnd('\\');
            return AutoSaves && !string.IsNullOrEmpty(path) && !path.Contains("\"") ? "-BackupSaves \"" + path + "\"" : null;
        }

        [DataMember(Name = "games")]
        public List<CatalogGame> Games { get; set; }

        /// <summary>鍵が id の作品。なければ null</summary>
        public CatalogGame Find(string id)
        {
            return Games.FirstOrDefault(g => string.Equals(g.Id, id, StringComparison.OrdinalIgnoreCase));
        }

        /// <summary>選んだフォルダ（Ludifolio のフォルダか、その中の data）の playnite.json。なければ null</summary>
        public static string FindFile(string folder)
        {
            if (string.IsNullOrWhiteSpace(folder))
            {
                return null;
            }
            return new[] { Path.Combine(folder, "data", FileName), Path.Combine(folder, FileName) }.FirstOrDefault(File.Exists);
        }

        /// <summary>読む。形がちがう・新しすぎるときは InvalidDataException</summary>
        public static Catalog Read(string file)
        {
            Catalog c;
            try
            {
                // 書いている途中の Ludifolio のじゃまをしない（Ludifolio は横に書いてから差し替える）
                using (var s = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                {
                    c = (Catalog)new DataContractJsonSerializer(typeof(Catalog)).ReadObject(s);
                }
            }
            catch (SerializationException e)
            {
                throw new InvalidDataException("playnite.json を読めません。Ludifolio を一度開くと、作り直します。", e);
            }
            if (c == null || c.Format < 1 || c.Games == null)
            {
                throw new InvalidDataException("playnite.json の形がちがいます。Ludifolio を一度開くと、作り直します。");
            }
            if (c.Format > KnownFormat)
            {
                throw new InvalidDataException("Ludifolio のほうが新しいので読めません。Ludifolio に付いている Ludifolio.pext を入れ直してください。");
            }
            c.Games = c.Games.Where(g => g != null && !string.IsNullOrEmpty(g.Id) && !string.IsNullOrEmpty(g.Path)).ToList();
            return c;
        }
    }

    [DataContract]
    public sealed class CatalogGame
    {
        /// <summary>作品の鍵（番号。なければパス）。Playnite の GameId</summary>
        [DataMember(Name = "id")]
        public string Id { get; set; }

        [DataMember(Name = "title")]
        public string Title { get; set; }

        [DataMember(Name = "version")]
        public string Version { get; set; }

        [DataMember(Name = "path")]
        public string Path { get; set; }

        [DataMember(Name = "installed")]
        public bool Installed { get; set; }

        /// <summary>起動する exe（作品のフォルダからの相対パス）</summary>
        [DataMember(Name = "exes")]
        public List<string> Exes { get; set; }

        /// <summary>表紙（playnite.json のあるフォルダからの相対パス。なければ空）と、取った日時</summary>
        [DataMember(Name = "cover")]
        public string Cover { get; set; }

        [DataMember(Name = "coverAt")]
        public string CoverAt { get; set; }

        /// <summary>お店の名前（番号がわからなければ空）</summary>
        [DataMember(Name = "store")]
        public string Store { get; set; }

        [DataMember(Name = "links")]
        public List<CatalogLink> Links { get; set; }

        /// <summary>AS に新しい版がある</summary>
        [DataMember(Name = "update")]
        public bool Update { get; set; }

        /// <summary>日付から見て、新しい版があるかもしれない（4.12.2 までの playnite.json にはない。false）</summary>
        [DataMember(Name = "maybeUpdate")]
        public bool MaybeUpdate { get; set; }

        /// <summary>翻訳・パッチがある</summary>
        [DataMember(Name = "translated")]
        public bool Translated { get; set; }

        /// <summary>まだ数えていなければ -1</summary>
        [DataMember(Name = "size")]
        public long Size { get; set; }

        /// <summary>サークルかブランド。ここから Kind までは、Ludifolio の設定で「作品情報も取る」を選んだ作品だけ（ほかは空。4.7.0 の playnite.json にはない）</summary>
        [DataMember(Name = "maker")]
        public string Maker { get; set; }

        [DataMember(Name = "genres")]
        public List<string> Genres { get; set; }

        /// <summary>発売日（2026-12-01 の形）</summary>
        [DataMember(Name = "released")]
        public string Released { get; set; }

        /// <summary>短い説明（書式のない文字）</summary>
        [DataMember(Name = "intro")]
        public string Intro { get; set; }

        /// <summary>背景の画像（playnite.json のあるフォルダからの相対パス）</summary>
        [DataMember(Name = "background")]
        public string Background { get; set; }

        /// <summary>シリーズの名前。ここから Kind までは、4.12.2 までの playnite.json にはない（null と 0）</summary>
        [DataMember(Name = "series")]
        public string Series { get; set; }

        /// <summary>買った人の評価（100 点満点。まだなければ 0）</summary>
        [DataMember(Name = "score")]
        public int Score { get; set; }

        /// <summary>年齢区分（「全年齢」「R-15」「18禁」）</summary>
        [DataMember(Name = "age")]
        public string Age { get; set; }

        /// <summary>作品の形式（「ロールプレイング」など）</summary>
        [DataMember(Name = "kind")]
        public string Kind { get; set; }

        /// <summary>発売日。なければ null</summary>
        public DateTime? ReleasedOn()
        {
            return DateTime.TryParseExact(Released, "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out var d) ? d : (DateTime?)null;
        }

        /// <summary>説明を HTML にしたもの（Playnite の説明の欄は HTML）。なければ null</summary>
        public string IntroHtml()
        {
            return string.IsNullOrEmpty(Intro) ? null : WebUtility.HtmlEncode(Intro).Replace("\n", "<br>");
        }
    }

    [DataContract]
    public sealed class CatalogLink
    {
        [DataMember(Name = "name")]
        public string Name { get; set; }

        [DataMember(Name = "url")]
        public string Url { get; set; }
    }
}
