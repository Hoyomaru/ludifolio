// 前に Playnite へ写した中身の控え（プラグインのデータの置き場の synced.json）。
// 作品名・表紙・リンクは Playnite で手で直せるので、Ludifolio のほうが変わったときだけ書き換え、手で直したものを毎回戻さない。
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

        public static SyncedGame Of(CatalogGame g)
        {
            return new SyncedGame
            {
                Id = g.Id,
                Title = g.Title ?? "",
                Cover = (g.Cover ?? "") + "\n" + (g.CoverAt ?? ""),
                Links = string.Join("\n", (g.Links ?? new List<CatalogLink>()).Select(l => l.Name + "\t" + l.Url)),
            };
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
