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
            Assert.AreEqual(1234567890123, g.Size);
            Assert.IsFalse(c.Games[1].Installed);
            Assert.AreEqual(-1, c.Games[1].Size);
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
