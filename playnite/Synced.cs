// 前に Playnite へ写した中身の控え（プラグインのデータの置き場の synced.json）。
// 作品名・表紙・リンクは Playnite で手で直せるので、Ludifolio のほうが変わったときだけ書き換え、手で直したものを毎回戻さない。
// 作品情報（サークル・ジャンル・発売日・説明・背景・シリーズ・評価・年齢区分・形式）は、空の欄に 1 度だけ入れる。手で空にしたものを、また入れない。
// Playnite の部品を使わない（Playnite がなくてもテストできるように）
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;

namespace Ludifolio.Playnite
{
    [DataContract]
    public sealed class SyncedGame
    {
        [DataMember(Name = "id")]
        public string Id { get; set; }

        [DataMember(Name = "title")]
        public string Title { get; set; }

        [DataMember(Name = "cover")]
        public string Cover { get; set; }

        [DataMember(Name = "links")]
        public string Links { get; set; }

        /// <summary>渡したことのある作品情報（Info* の名前）。前の版の控えにはない（null）</summary>
        [DataMember(Name = "info")]
        public List<string> Info { get; set; }

        public static SyncedGame Of(CatalogGame g)
        {
            return new SyncedGame
            {
                Id = g.Id,
                Title = g.Title ?? "",
                Cover = (g.Cover ?? "") + "\n" + (g.CoverAt ?? ""),
                Links = string.Join("\n", (g.Links ?? new List<CatalogLink>()).Select(l => l.Name + "\t" + l.Url)),
                Info = InfoOf(g).ToList(),
            };
        }

        public const string InfoMaker = "maker";
        public const string InfoGenres = "genres";
        public const string InfoReleased = "released";
        public const string InfoIntro = "intro";
        public const string InfoBackground = "background";
        public const string InfoSeries = "series";
        public const string InfoScore = "score";
        public const string InfoAge = "age";
        public const string InfoKind = "kind";

        /// <summary>g にある作品情報の名前</summary>
        private static IEnumerable<string> InfoOf(CatalogGame g)
        {
            if (!string.IsNullOrEmpty(g.Maker))
            {
                yield return InfoMaker;
            }
            if (g.Genres != null && g.Genres.Count > 0)
            {
                yield return InfoGenres;
            }
            if (g.ReleasedOn() != null)
            {
                yield return InfoReleased;
            }
            if (!string.IsNullOrEmpty(g.Intro))
            {
                yield return InfoIntro;
            }
            if (!string.IsNullOrEmpty(g.Background))
            {
                yield return InfoBackground;
            }
            if (!string.IsNullOrEmpty(g.Series))
            {
                yield return InfoSeries;
            }
            if (g.Score > 0)
            {
                yield return InfoScore;
            }
            if (!string.IsNullOrEmpty(g.Age))
            {
                yield return InfoAge;
            }
            if (!string.IsNullOrEmpty(g.Kind))
            {
                yield return InfoKind;
            }
        }

        /// <summary>now にあって、まだ渡していない作品情報の名前。last は前に写した中身（初めてなら null）</summary>
        public static HashSet<string> NewInfo(SyncedGame last, SyncedGame now)
        {
            var list = new HashSet<string>(now.Info);
            list.ExceptWith(last?.Info ?? new List<string>());
            return list;
        }

        /// <summary>前に渡したものも覚えておく（Ludifolio のほうから一度なくなっても、また入れない）</summary>
        public void KeepInfo(SyncedGame last)
        {
            Info = Info.Union(last?.Info ?? new List<string>()).ToList();
        }
    }

    public static class Synced
    {
        /// <summary>控えを読む。ない・壊れているときは空（次に写すときに作り直す）</summary>
        public static Dictionary<string, SyncedGame> Read(string file)
        {
            var list = new List<SyncedGame>();
            try
            {
                using (var s = File.OpenRead(file))
                {
                    list = (List<SyncedGame>)new DataContractJsonSerializer(typeof(List<SyncedGame>)).ReadObject(s) ?? list;
                }
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException || e is SerializationException)
            {
            }
            var map = new Dictionary<string, SyncedGame>(StringComparer.OrdinalIgnoreCase);
            foreach (var g in list.Where(g => g != null && g.Id != null))
            {
                map[g.Id] = g;
            }
            return map;
        }

        public static void Write(string file, IEnumerable<SyncedGame> games)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(file));
            var tmp = file + ".tmp";
            using (var s = File.Create(tmp))
            {
                new DataContractJsonSerializer(typeof(List<SyncedGame>)).WriteObject(s, games.ToList());
            }
            File.Copy(tmp, file, true);
            File.Delete(tmp);
        }
    }
}
