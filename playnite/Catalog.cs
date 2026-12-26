// Ludifolio が書く data\playnite.json を読む。形を決めているのは server\crates\core\src\playnite.rs で、
// tests\sample.json を両方のテストが読み、形がずれたら落ちる。
// Playnite の部品を使わない（Playnite がなくてもテストできるように）
using System.Collections.Generic;
using System.IO;
using System.Linq;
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

        [DataMember(Name = "games")]
        public List<CatalogGame> Games { get; set; }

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

        /// <summary>翻訳・パッチがある</summary>
        [DataMember(Name = "translated")]
        public bool Translated { get; set; }

        /// <summary>まだ数えていなければ -1</summary>
        [DataMember(Name = "size")]
        public long Size { get; set; }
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
