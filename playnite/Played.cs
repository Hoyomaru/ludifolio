// Playnite の記録（プレイ状況・遊んだ日と時間）を、Ludifolio の data\playnite-played.json に書く。Ludifolio の「片付ける」で、遊び終わった作品を探すため。
// プラグインが Ludifolio のほうに書くのは、このファイルだけ。読むのは server\crates\core\src\playnite.rs で、
// tests\played.json を両方のテストが見て、形がずれたら落ちる。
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
    public sealed class PlayedGame
    {
        /// <summary>作品の鍵（Playnite の GameId）</summary>
        [DataMember(Name = "id")]
        public string Id { get; set; }

        /// <summary>自分で付けたプレイ状況の名前。はじめのまま・遊ぶと自動で付くものは空</summary>
        [DataMember(Name = "status")]
        public string Status { get; set; }

        /// <summary>最後に遊んだ日時（2026-12-01T21:05:00 の形。まだなら空）</summary>
        [DataMember(Name = "last")]
        public string Last { get; set; }

        /// <summary>遊んだ時間（秒）</summary>
        [DataMember(Name = "seconds")]
        public long Seconds { get; set; }

        public static string LastText(DateTime? at)
        {
            if (at == null)
            {
                return "";
            }
            var local = at.Value.Kind == DateTimeKind.Utc ? at.Value.ToLocalTime() : at.Value;
            return local.ToString("s");
        }
    }

    [DataContract]
    public sealed class PlayedFile
    {
        public const string FileName = "playnite-played.json";

        /// <summary>形の番号。Ludifolio は、知っている番号でなければ読まない</summary>
        [DataMember(Name = "format")]
        public int Format { get; set; } = 1;

        [DataMember(Name = "games")]
        public List<PlayedGame> Games { get; set; }

        /// <summary>folder（playnite.json のあるフォルダ）に書く。中身が前と同じなら書かない。戻り値：書いたか</summary>
        public static bool Write(string folder, IEnumerable<PlayedGame> games)
        {
            var file = Path.Combine(folder, FileName);
            var now = Bytes(games);
            if (File.Exists(file) && File.ReadAllBytes(file).SequenceEqual(now))
            {
                return false;
            }
            // 横に書いてから差し替える（Ludifolio が、書いている途中のものを読まないように）
            var tmp = file + ".tmp";
            File.WriteAllBytes(tmp, now);
            if (File.Exists(file))
            {
                File.Replace(tmp, file, null);
            }
            else
            {
                File.Move(tmp, file);
            }
            return true;
        }

        private static byte[] Bytes(IEnumerable<PlayedGame> games)
        {
            var list = games.Where(g => !string.IsNullOrEmpty(g.Id)).OrderBy(g => g.Id, StringComparer.Ordinal).ToList();
            using (var s = new MemoryStream())
            {
                new DataContractJsonSerializer(typeof(PlayedFile)).WriteObject(s, new PlayedFile { Games = list });
                return s.ToArray();
            }
        }
    }
}
