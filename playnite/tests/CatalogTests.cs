// playnite.json の読み取りと、前に写した中身の控え。作品名・番号・場所はすべて作り物
using System;
using System.IO;
using System.Linq;
using Microsoft.VisualStudio.TestTools.UnitTesting;

[assembly: DoNotParallelize]

namespace Ludifolio.Playnite.Tests
{
    [TestClass]
    public sealed class CatalogTests
    {
        private string dir;

        [TestInitialize]
        public void Start()
        {
            dir = Directory.CreateTempSubdirectory("ludifolio-playnite-").FullName;
        }

        [TestCleanup]
        public void End()
        {
            Directory.Delete(dir, true);
        }

        private string Save(string text)
        {
            var file = Path.Combine(dir, Catalog.FileName);
            File.WriteAllText(file, text);
            return file;
        }

        [TestMethod]
        public void ReadsWhatLudifolioWrites()
        {
            // 同じ見本を、書く側（server\crates\core\src\playnite.rs）のテストも見る
            var c = Catalog.Read(Path.Combine(AppContext.BaseDirectory, "sample.json"));
            Assert.AreEqual(@"C:\ludifolio\Ludifolio.exe", c.Ludifolio);
            Assert.AreEqual("-Work \"Steam 1234560\"", c.OpenArguments("Steam 1234560"));
            Assert.AreEqual("", c.OpenArguments(null));
            // 遊び終わったら、作品のフォルダを渡す（終わりの \ は外す）
            Assert.AreEqual("-BackupSaves \"C:\\ゲーム\\RJ01000060 架空の館 v1.0\"", c.BackupArguments(c.Find("rj01000060")));
            Assert.AreEqual("-BackupSaves \"C:\\x\"", c.BackupArguments(new CatalogGame { Path = "C:\\x\\" }));
            Assert.IsNull(c.BackupArguments(c.Find("RJ99999999")));
            Assert.HasCount(2, c.Games);
            var g = c.Games[0];
            Assert.AreEqual("RJ01000060", g.Id);
            Assert.AreEqual("架空の館", g.Title);
            Assert.AreEqual("1.0", g.Version);
            Assert.AreEqual(@"C:\ゲーム\RJ01000060 架空の館 v1.0", g.Path);
            CollectionAssert.AreEqual(new[] { "Config.exe", "Game.exe" }, g.Exes);
            Assert.AreEqual("covers/RJ01000060.jpg", g.Cover);
            Assert.AreEqual("2026-12-01T10%3A00%3A00", g.CoverAt);
            Assert.AreEqual("DLsite", g.Store);
            Assert.AreEqual("https://example.com/RJ01000060", g.Links.Single().Url);
            Assert.IsTrue(g.Installed && g.Update && g.Translated);
            Assert.IsTrue(!g.MaybeUpdate && c.Games[1].MaybeUpdate);
            Assert.AreEqual(1234567890123, g.Size);
            Assert.AreEqual("架空サークル", g.Maker);
            CollectionAssert.AreEqual(new[] { "探索", "パズル" }, g.Genres);
            Assert.AreEqual(new DateTime(2026, 12, 1), g.ReleasedOn());
            Assert.AreEqual("架空の館を歩く話。<br>&lt;鍵&gt; は 3 つ &amp; 扉は 1 つ", g.IntroHtml());
            Assert.AreEqual("covers/RJ01000060_bg.jpg", g.Background);
            Assert.AreEqual(("架空の館シリーズ", 90, "全年齢", "ロールプレイング"), (g.Series, g.Score, g.Age, g.Kind));
            Assert.IsFalse(c.Games[1].Installed);
            Assert.AreEqual(-1, c.Games[1].Size);
            Assert.IsNull(c.Games[1].ReleasedOn());
            Assert.IsNull(c.Games[1].IntroHtml());
        }

        [TestMethod]
        public void HandsOverEachInfoOnce()
        {
            var games = Catalog.Read(Path.Combine(AppContext.BaseDirectory, "sample.json")).Games;
            var full = SyncedGame.Of(games[0]);
            // 初めて・前の版の控え（info がない）・まだ作品情報がなかったときは、全部
            foreach (var last in new[] { null, new SyncedGame { Id = full.Id }, SyncedGame.Of(games[1]) })
            {
                CollectionAssert.AreEquivalent(new[] { "maker", "genres", "released", "intro", "background", "series", "score", "age", "kind" }, SyncedGame.NewInfo(last, full).ToArray());
            }
            // 1 度渡したら、もう渡さない。足りなかったものが来たら、それだけ
            Assert.IsEmpty(SyncedGame.NewInfo(full, full));
            var first = SyncedGame.Of(games[0]);
            first.Info.Remove("background");
            Assert.AreEqual("background", SyncedGame.NewInfo(first, full).Single());
            // プラグイン 1.3.0 の控えには、シリーズ・評価・年齢区分・形式がない
            var before = SyncedGame.Of(games[0]);
            before.Info.RemoveAll(i => new[] { "series", "score", "age", "kind" }.Contains(i));
            CollectionAssert.AreEquivalent(new[] { "series", "score", "age", "kind" }, SyncedGame.NewInfo(before, full).ToArray());
            // Ludifolio のほうから一度なくなって戻っても、渡し直さない
            var gone = SyncedGame.Of(new CatalogGame { Id = full.Id });
            gone.KeepInfo(full);
            Assert.IsEmpty(SyncedGame.NewInfo(gone, full));
            // 4.7.0 の playnite.json には、作品情報の欄がない
            var old = Catalog.Read(Save("{\"format\":1,\"games\":[{\"id\":\"RJ01000062\",\"path\":\"C:\\\\x\"}]}")).Games.Single();
            Assert.IsEmpty(SyncedGame.Of(old).Info);
        }

        [TestMethod]
        public void RefusesWhatItCannotRead()
        {
            // 壊れている・形がちがう・新しすぎるものを、「作品がない」とみなさない
            foreach (var text in new[] { "", "{", "[]", "{}", "{\"format\":1}", "{\"format\":0,\"games\":[]}", "{\"format\":2,\"games\":[]}" })
            {
                Assert.ThrowsExactly<InvalidDataException>(() => Catalog.Read(Save(text)), text);
            }
            // 知らない欄は読み飛ばす。番号や場所のないものは外す
            var c = Catalog.Read(Save("{\"format\":1,\"new\":1,\"games\":[null,{\"id\":\"\"},{\"id\":\"RJ01000061\"},{\"id\":\"RJ01000062\",\"path\":\"C:\\\\x\"}]}"));
            Assert.AreEqual("RJ01000062", c.Games.Single().Id);
            // 4.7.0 の exe には、作品を渡さない（知らない引数として止まる）
            Assert.AreEqual("", c.OpenArguments("RJ01000062"));
            Assert.IsNull(c.BackupArguments(c.Games.Single()));
        }

        [TestMethod]
        public void FindsTheFileFromEitherFolder()
        {
            Assert.IsNull(Catalog.FindFile(null));
            Assert.IsNull(Catalog.FindFile(" "));
            Assert.IsNull(Catalog.FindFile(dir));
            var data = Directory.CreateDirectory(Path.Combine(dir, "data")).FullName;
            var file = Path.Combine(data, Catalog.FileName);
            File.WriteAllText(file, "{}");
            Assert.AreEqual(file, Catalog.FindFile(dir));
            Assert.AreEqual(file, Catalog.FindFile(data));
        }

        [TestMethod]
        public void WaitsUntilTheFileSettles()
        {
            var file = Save("{}");
            var time = new DateTime(2026, 12, 1, 0, 0, 0, DateTimeKind.Utc);
            void Write(int seconds) => File.SetLastWriteTimeUtc(file, time.AddSeconds(seconds));
            Write(0);
            var w = new CatalogWatch();
            // 初めて見たときも、1 回待つ。写すまでは、見るたびに「写すとき」
            Assert.IsFalse(w.Look(file, out _));
            Assert.IsTrue(w.Look(file, out _));
            Assert.IsTrue(w.Look(file, out var at));
            w.Done(at);
            Assert.IsFalse(w.Look(file, out _));
            // 続けて書き変わっている間は写さない
            Write(1);
            Assert.IsFalse(w.Look(file, out _));
            Write(2);
            Assert.IsFalse(w.Look(file, out _));
            Assert.IsTrue(w.Look(file, out at));
            // 写している間に書き変わったら、もう一度
            Write(3);
            w.Done(at);
            Assert.IsFalse(w.Look(file, out _));
            Assert.IsTrue(w.Look(file, out at));
            w.Done(at);
            // 消えても、壊れない（日時は 1601 年になる）
            File.Delete(file);
            Assert.IsFalse(w.Look(file, out _));
        }

        [TestMethod]
        public void WritesWhatLudifolioReads()
        {
            // 同じ見本を、読む側（server\crates\core\src\playnite.rs）のテストも見る
            var games = new[]
            {
                new PlayedGame { Id = @"path:c:\ゲーム\番号のない庭", Status = "", Last = PlayedGame.LastText(null) },
                new PlayedGame { Id = "RJ01000060", Status = "クリア/全部", Last = PlayedGame.LastText(new DateTime(2026, 12, 1, 21, 5, 0)), Seconds = 5400 },
                new PlayedGame { Id = null },
            };
            Assert.IsTrue(PlayedFile.Write(dir, games));
            var file = Path.Combine(dir, PlayedFile.FileName);
            Assert.AreEqual(File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "played.json")).TrimEnd(), File.ReadAllText(file));
            // 変わらなければ書かない。変われば差し替え、途中のものを残さない
            Assert.IsFalse(PlayedFile.Write(dir, games.Reverse()));
            games[0].Seconds = 60;
            Assert.IsTrue(PlayedFile.Write(dir, games));
            StringAssert.Contains(File.ReadAllText(file), "\"seconds\":60,");
            Assert.HasCount(1, Directory.GetFiles(dir));
            // 世界の時刻で持っていても、手元の時刻で書く
            var utc = new DateTime(2026, 12, 1, 0, 0, 0, DateTimeKind.Utc);
            Assert.AreEqual(utc.ToLocalTime().ToString("s"), PlayedGame.LastText(utc));
        }

        [TestMethod]
        public void RemembersWhatWasCopied()
        {
            var game = Catalog.Read(Path.Combine(AppContext.BaseDirectory, "sample.json")).Games[0];
            var file = Path.Combine(dir, "sub", "synced.json");
            Assert.IsEmpty(Synced.Read(file));
            Synced.Write(file, new[] { SyncedGame.Of(game) });
            Synced.Write(file, new[] { SyncedGame.Of(game) });
            var last = Synced.Read(file)["rj01000060"];
            // 変わっていなければ同じ、変わったものだけがちがう
            var same = SyncedGame.Of(game);
            Assert.AreEqual((same.Title, same.Cover, same.Links), (last.Title, last.Cover, last.Links));
            CollectionAssert.AreEqual(same.Info, last.Info);
            game.CoverAt = "2026-12-02T10%3A00%3A00";
            game.Links[0].Url = "https://example.com/2";
            var next = SyncedGame.Of(game);
            Assert.AreEqual(last.Title, next.Title);
            Assert.AreNotEqual(last.Cover, next.Cover);
            Assert.AreNotEqual(last.Links, next.Links);
            // 壊れていたら空から
            File.WriteAllText(file, "{");
            Assert.IsEmpty(Synced.Read(file));
        }
    }
}
