// Ludifolio のライブラリを Playnite に並べるプラグイン。
//   足す・場所を直す：GetGames（Playnite が GameId で照らし合わせ、新しいものを足し、前からあるものは場所と「導入済み」を直す）
//   残りを合わせる：OnLibraryUpdated（版・タグ・大きさと、変わった作品名・表紙・リンク、空の欄に入れる作品情報。Playnite は 2 回目からは直さない）
//   開いたままでも合わせる：Look（playnite.json が書き変わったら、足す・合わせるを自分でする。Playnite の更新を始める口はプラグインにない）
//   「メタデータを取得」：GetMetadataDownloader（取り直したいときに、playnite.json の中身を渡す。ネットには出ない）
//   起動：GetPlayActions（そのときの playnite.json から探すので、フォルダ名が変わった直後でも動く）
//   遊び終わったら：OnGameStopped（Ludifolio の exe に、その作品のセーブの退避を頼む）
//   Playnite の記録を渡す：WritePlayed（プレイ状況・遊んだ日と時間が変わったら、data\playnite-played.json に書く）
// Ludifolio のデータは読むだけで、書くのは playnite-played.json だけ
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Windows.Controls;
using System.Windows.Threading;
using Playnite.SDK;
using Playnite.SDK.Events;
using Playnite.SDK.Models;
using Playnite.SDK.Plugins;

namespace Ludifolio.Playnite
{
    public sealed class LudifolioPlugin : LibraryPlugin
    {
        private const string UpdateTag = "新しい版あり";
        private const string MaybeTag = "新しい版かも";
        private const string TranslatedTag = "翻訳あり";
        private const string NoticeId = "ludifolio-catalog";

        private static readonly ILogger logger = LogManager.GetLogger();

        /// <summary>playnite.json が書き変わったかを見る間</summary>
        private static readonly TimeSpan LookEvery = TimeSpan.FromSeconds(5);

        /// <summary>Playnite の更新の終わりを待つ長さ（終わりの知らせが来なかったときのため）</summary>
        private static readonly TimeSpan UpdateLimit = TimeSpan.FromMinutes(30);

        private readonly LudifolioSettings settings;
        private readonly CatalogWatch watch = new CatalogWatch();
        private DispatcherTimer timer;

        /// <summary>作品を足すところを 1 つずつにする（Playnite の更新と重なって、同じ作品を 2 つ足さない）</summary>
        private readonly object adding = new object();

        /// <summary>Playnite がライブラリを更新し始めたとき（GetGames から OnLibraryUpdated まで）</summary>
        private DateTime? updating;

        /// <summary>作品の記録が変わった（まだ playnite-played.json に書いていない）。知らせは、画面とは別のスレッドからも来る</summary>
        private volatile bool playedChanged = true;

        /// <summary>変えない（変えると、Playnite に入っている作品がこのプラグインのものでなくなる）</summary>
        public override Guid Id { get; } = Guid.Parse("f925e9ab-5cad-4eba-9c1d-95f77b73bab4");

        public override string Name => "Ludifolio";

        public override string LibraryIcon => Path.Combine(Path.GetDirectoryName(typeof(LudifolioPlugin).Assembly.Location), "icon.png");

        public LudifolioPlugin(IPlayniteAPI api) : base(api)
        {
            settings = new LudifolioSettings(this);
            Properties = new LibraryPluginProperties { HasSettings = true };
        }

        public override ISettings GetSettings(bool firstRunSettings) => settings;

        public override UserControl GetSettingsView(bool firstRunSettings) => new LudifolioSettingsView(PlayniteApi);

        // ---------- 読む ----------

        /// <summary>playnite.json を読む。読めなければ null で、わけを text に入れる</summary>
        private Catalog ReadCatalog(out string file, out string text)
        {
            text = null;
            file = Catalog.FindFile(settings.Folder);
            if (file == null)
            {
                text = string.IsNullOrWhiteSpace(settings.Folder)
                    ? "Ludifolio：設定で、Ludifolio のフォルダを選んでください。"
                    : "Ludifolio：選んだフォルダに data\\playnite.json がありません。設定を確かめてください。";
                return null;
            }
            try
            {
                return Catalog.Read(file);
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException || e is InvalidDataException)
            {
                logger.Error(e, "playnite.json を読めません");
                text = "Ludifolio：" + e.Message;
                return null;
            }
        }

        private Catalog ReadCatalogOrNotify(out string file)
        {
            var c = ReadCatalog(out file, out var text);
            PlayniteApi.Notifications.Remove(NoticeId);
            if (c == null)
            {
                PlayniteApi.Notifications.Add(new NotificationMessage(NoticeId, text, NotificationType.Error, () => OpenSettingsView()));
            }
            return c;
        }

        /// <summary>表紙か背景（name は playnite.json のあるフォルダからの相対パス）。空か、もうなければ null</summary>
        private static string ImageFile(string catalogFile, string name)
        {
            if (string.IsNullOrEmpty(name))
            {
                return null;
            }
            var path = Path.Combine(Path.GetDirectoryName(catalogFile), name.Replace('/', '\\'));
            return File.Exists(path) ? path : null;
        }

        // ---------- 足す ----------

        public override IEnumerable<GameMetadata> GetGames(LibraryGetGamesArgs args)
        {
            // 画面とは別のスレッドで呼ばれる
            lock (adding)
            {
                updating = DateTime.UtcNow;
            }
            var c = ReadCatalogOrNotify(out var file);
            return c == null ? new List<GameMetadata>() : c.Games.Select(g => ToMetadata(file, g)).ToList();
        }

        private static GameMetadata ToMetadata(string file, CatalogGame g)
        {
            var cover = ImageFile(file, g.Cover);
            var background = ImageFile(file, g.Background);
            var released = g.ReleasedOn();
            return new GameMetadata
            {
                GameId = g.Id,
                Name = g.Title,
                Version = g.Version,
                InstallDirectory = g.Path,
                IsInstalled = g.Installed,
                InstallSize = g.Size >= 0 ? (ulong?)g.Size : null,
                CoverImage = cover == null ? null : new MetadataFile(cover),
                BackgroundImage = background == null ? null : new MetadataFile(background),
                Developers = OneName(g.Maker),
                Genres = Names(g.Genres ?? new List<string>()),
                ReleaseDate = released == null ? (ReleaseDate?)null : new ReleaseDate(released.Value),
                Description = g.IntroHtml(),
                Series = OneName(g.Series),
                CommunityScore = g.Score > 0 ? (int?)g.Score : null,
                AgeRatings = OneName(g.Age),
                Features = OneName(g.Kind),
                Links = ToLinks(g),
                Source = string.IsNullOrEmpty(g.Store) ? null : new MetadataNameProperty(g.Store),
                Platforms = new HashSet<MetadataProperty> { new MetadataSpecProperty("pc_windows") },
            };
        }

        private static HashSet<MetadataProperty> Names(IEnumerable<string> names)
        {
            return new HashSet<MetadataProperty>(names.Select(n => new MetadataNameProperty(n)));
        }

        private static HashSet<MetadataProperty> OneName(string name)
        {
            return string.IsNullOrEmpty(name) ? null : Names(new[] { name });
        }

        private static List<Link> ToLinks(CatalogGame g)
        {
            return (g.Links ?? new List<CatalogLink>()).Select(l => new Link(l.Name, l.Url)).ToList();
        }

        // ---------- 残りを合わせる ----------

        public override void OnLibraryUpdated(OnLibraryUpdatedEventArgs args)
        {
            lock (adding)
            {
                updating = null;
            }
            // 読めなかったわけは、GetGames がもう知らせている。読めないときに「作品が全部なくなった」とみなさない。
            // 写したことにはしない（このあとの Look が、GetGames より後に書き変わった分も拾う）
            var c = ReadCatalog(out var file, out _);
            if (c != null)
            {
                TrySync(file, c);
            }
        }

        private void TrySync(string file, Catalog c)
        {
            try
            {
                Sync(file, c);
            }
            catch (Exception e)
            {
                // ほかのプラグインの更新まで止めない
                logger.Error(e, "Ludifolio の作品を合わせられません");
                PlayniteApi.Notifications.Add(new NotificationMessage(NoticeId, "Ludifolio：作品を合わせられませんでした（" + e.Message + "）", NotificationType.Error));
            }
        }

        private void Sync(string file, Catalog c)
        {
            var db = PlayniteApi.Database;
            var syncedFile = Path.Combine(GetPluginUserDataPath(), "synced.json");
            var synced = Synced.Read(syncedFile);
            var byId = new Dictionary<string, CatalogGame>(StringComparer.OrdinalIgnoreCase);
            foreach (var g in c.Games)
            {
                byId[g.Id] = g;
            }
            using (db.BufferedUpdate())
            {
                foreach (var game in db.Games.Where(g => g.PluginId == Id).ToList())
                {
                    bool changed;
                    if (game.GameId != null && byId.TryGetValue(game.GameId, out var now))
                    {
                        synced.TryGetValue(now.Id, out var last);
                        var next = SyncedGame.Of(now);
                        changed = Update(file, game, now, last, next);
                        next.KeepInfo(last);
                        synced[now.Id] = next;
                    }
                    else
                    {
                        changed = MarkGone(game);
                    }
                    if (changed)
                    {
                        db.Games.Update(game);
                    }
                }
            }
            Synced.Write(syncedFile, synced.Values);
        }

        /// <summary>Ludifolio のライブラリからなくなった作品。遊んだ時間が残るように、消さずに「未導入」にする</summary>
        private bool MarkGone(Game game)
        {
            var changed = SetTag(game, UpdateTag, false);
            changed |= SetTag(game, MaybeTag, false);
            if (game.IsInstalled && !game.OverrideInstallState)
            {
                game.IsInstalled = false;
                changed = true;
            }
            return changed;
        }

        /// <summary>last は前に写した中身（初めてなら null）、next は今の中身</summary>
        private bool Update(string file, Game game, CatalogGame now, SyncedGame last, SyncedGame next)
        {
            var changed = SetTag(game, UpdateTag, now.Update);
            changed |= SetTag(game, MaybeTag, now.MaybeUpdate);
            changed |= SetTag(game, TranslatedTag, now.Translated);
            // 場所と「導入済み」は、Playnite が更新するときと同じ直し方
            if (!game.OverrideInstallState)
            {
                if (game.IsInstalled != now.Installed)
                {
                    game.IsInstalled = now.Installed;
                    changed = true;
                }
                if (!string.Equals(game.InstallDirectory, now.Path, StringComparison.OrdinalIgnoreCase))
                {
                    game.InstallDirectory = now.Path;
                    changed = true;
                }
            }
            if ((game.Version ?? "") != (now.Version ?? ""))
            {
                game.Version = now.Version;
                changed = true;
            }
            if (now.Size >= 0 && game.InstallSize != (ulong)now.Size)
            {
                game.InstallSize = (ulong)now.Size;
                changed = true;
            }
            if (last != null && last.Title != next.Title && !string.IsNullOrEmpty(now.Title))
            {
                game.Name = now.Title;
                changed = true;
            }
            if (last != null && last.Links != next.Links)
            {
                // 手で足したリンクは残し、前に渡したものを入れ替える
                var old = new HashSet<string>(last.Links.Split('\n').Select(l => l.Split('\t').Last()));
                var links = ToLinks(now);
                links.AddRange((game.Links ?? new ObservableCollection<Link>()).Where(l => !old.Contains(l.Url) && links.All(x => x.Url != l.Url)));
                game.Links = new ObservableCollection<Link>(links);
                changed = true;
            }
            if (string.IsNullOrEmpty(game.CoverImage) || (last != null && last.Cover != next.Cover))
            {
                changed |= SetCover(game, ImageFile(file, now.Cover));
            }
            changed |= FillInfo(file, game, now, SyncedGame.NewInfo(last, next));
            return changed;
        }

        /// <summary>作品情報のうち、まだ渡していないもの（info）を、空の欄にだけ入れる</summary>
        private bool FillInfo(string file, Game game, CatalogGame now, HashSet<string> info)
        {
            var db = PlayniteApi.Database;
            var changed = false;
            if (info.Contains(SyncedGame.InfoMaker) && IsEmpty(game.DeveloperIds))
            {
                game.DeveloperIds = new List<Guid> { db.Companies.Add(now.Maker).Id };
                changed = true;
            }
            if (info.Contains(SyncedGame.InfoGenres) && IsEmpty(game.GenreIds))
            {
                game.GenreIds = db.Genres.Add(now.Genres).Select(g => g.Id).ToList();
                changed = true;
            }
            if (info.Contains(SyncedGame.InfoReleased) && game.ReleaseDate == null)
            {
                game.ReleaseDate = new ReleaseDate(now.ReleasedOn().Value);
                changed = true;
            }
            if (info.Contains(SyncedGame.InfoIntro) && string.IsNullOrEmpty(game.Description))
            {
                game.Description = now.IntroHtml();
                changed = true;
            }
            if (info.Contains(SyncedGame.InfoBackground) && string.IsNullOrEmpty(game.BackgroundImage))
            {
                var background = ImageFile(file, now.Background);
                if (background != null)
                {
                    game.BackgroundImage = db.AddFile(background, game.Id);
                    changed = true;
                }
            }
            if (info.Contains(SyncedGame.InfoSeries) && IsEmpty(game.SeriesIds))
            {
                game.SeriesIds = new List<Guid> { db.Series.Add(now.Series).Id };
                changed = true;
            }
            if (info.Contains(SyncedGame.InfoScore) && game.CommunityScore == null)
            {
                game.CommunityScore = now.Score;
                changed = true;
            }
            if (info.Contains(SyncedGame.InfoAge) && IsEmpty(game.AgeRatingIds))
            {
                game.AgeRatingIds = new List<Guid> { db.AgeRatings.Add(now.Age).Id };
                changed = true;
            }
            if (info.Contains(SyncedGame.InfoKind) && IsEmpty(game.FeatureIds))
            {
                game.FeatureIds = new List<Guid> { db.Features.Add(now.Kind).Id };
                changed = true;
            }
            return changed;
        }

        private static bool IsEmpty(List<Guid> ids)
        {
            return ids == null || ids.Count == 0;
        }

        private bool SetCover(Game game, string cover)
        {
            if (cover == null)
            {
                return false;
            }
            var old = game.CoverImage;
            game.CoverImage = PlayniteApi.Database.AddFile(cover, game.Id);
            if (!string.IsNullOrEmpty(old))
            {
                PlayniteApi.Database.RemoveFile(old);
            }
            return true;
        }

        private bool SetTag(Game game, string name, bool on)
        {
            var tag = PlayniteApi.Database.Tags.FirstOrDefault(t => t.Name == name);
            var has = tag != null && game.TagIds != null && game.TagIds.Contains(tag.Id);
            if (has == on)
            {
                return false;
            }
            tag = tag ?? PlayniteApi.Database.Tags.Add(name);
            var ids = (game.TagIds ?? new List<Guid>()).Where(i => i != tag.Id).ToList();
            if (on)
            {
                ids.Add(tag.Id);
            }
            game.TagIds = ids;
            return true;
        }

        // ---------- メタデータを取得 ----------

        /// <summary>Playnite の「メタデータを取得」の「公式ストア」。1 回の操作につき 1 つ作られる</summary>
        public override LibraryMetadataProvider GetMetadataDownloader() => new Downloader(this);

        private sealed class Downloader : LibraryMetadataProvider
        {
            private readonly Lazy<Tuple<string, Catalog>> read;

            public Downloader(LudifolioPlugin plugin)
            {
                // まとめて取るときに、作品の数だけ読み直さない
                read = new Lazy<Tuple<string, Catalog>>(() =>
                {
                    var c = plugin.ReadCatalog(out var file, out _);
                    return Tuple.Create(file, c);
                });
            }

            public override GameMetadata GetMetadata(Game game)
            {
                var g = read.Value.Item2?.Find(game.GameId);
                // 作品がなければ、空のものを返す（欄は変わらない）
                return g == null ? new GameMetadata() : ToMetadata(read.Value.Item1, g);
            }
        }

        // ---------- 開いたままでも合わせる ----------

        public override void OnApplicationStarted(OnApplicationStartedEventArgs args)
        {
            var games = PlayniteApi.Database.Games;
            games.ItemUpdated += (s, e) => PlayedMayChange(e.UpdatedItems.Select(u => u.NewData));
            games.ItemCollectionChanged += (s, e) => PlayedMayChange(e.AddedItems.Concat(e.RemovedItems));
            // 画面と同じスレッドで動くので、OnLibraryUpdated とは重ならない
            timer = new DispatcherTimer(DispatcherPriority.Background) { Interval = LookEvery };
            timer.Tick += (s, e) =>
            {
                Look();
                WritePlayed();
            };
            timer.Start();
        }

        public override void OnApplicationStopped(OnApplicationStoppedEventArgs args)
        {
            timer?.Stop();
            WritePlayed();
        }

        /// <summary>playnite.json が書き変わっていれば、作品を足し、残りを合わせる</summary>
        private void Look()
        {
            var file = Catalog.FindFile(settings.Folder);
            if (file == null || !watch.Look(file, out var at))
            {
                return;
            }
            lock (adding)
            {
                if (updating != null && DateTime.UtcNow - updating < UpdateLimit)
                {
                    return;
                }
                Catalog c;
                try
                {
                    c = Catalog.Read(file);
                }
                catch (InvalidDataException)
                {
                    // 次に書き変わるまで、同じ知らせを出し直さない
                    watch.Done(at);
                    ReadCatalogOrNotify(out _);
                    return;
                }
                catch (Exception e) when (e is IOException || e is UnauthorizedAccessException)
                {
                    logger.Warn(e, "playnite.json をまだ読めません（次に見たときに、また試します）");
                    return;
                }
                watch.Done(at);
                PlayniteApi.Notifications.Remove(NoticeId);
                using (PlayniteApi.Database.BufferedUpdate())
                {
                    AddNew(file, c);
                    TrySync(file, c);
                }
            }
        }

        /// <summary>まだ Playnite にない作品を足す（Playnite が更新するときと同じ足し方。インポートの除外リストにあるものは足さない）</summary>
        private void AddNew(string file, Catalog c)
        {
            var db = PlayniteApi.Database;
            var skip = new HashSet<string>(db.Games.Where(g => g.PluginId == Id && g.GameId != null).Select(g => g.GameId), StringComparer.OrdinalIgnoreCase);
            skip.UnionWith(db.ImportExclusions.Where(x => x.LibraryId == Id && x.GameId != null).Select(x => x.GameId));
            var status = PlayniteApi.ApplicationSettings.CompletionStatus.DefaultStatus;
            foreach (var g in c.Games.Where(g => !skip.Contains(g.Id)))
            {
                try
                {
                    var game = db.ImportGame(ToMetadata(file, g), this);
                    if (status != Guid.Empty)
                    {
                        game.CompletionStatusId = status;
                        db.Games.Update(game);
                    }
                }
                catch (Exception e)
                {
                    logger.Error(e, "作品を足せません");
                }
            }
        }

        // ---------- Playnite の記録を渡す ----------

        private void PlayedMayChange(IEnumerable<Game> games)
        {
            if (games.Any(g => g.PluginId == Id))
            {
                playedChanged = true;
            }
        }

        /// <summary>作品の記録が変わっていれば、playnite-played.json に書く。書けなければ、次に変わったときに、また書く</summary>
        private void WritePlayed()
        {
            var file = playedChanged ? Catalog.FindFile(settings.Folder) : null;
            if (file == null)
            {
                return;
            }
            playedChanged = false;
            try
            {
                // 新しく足した作品や、遊んだ作品に、Playnite が自動で付けるプレイ状況は、自分で付けたものとみなさない
                var auto = PlayniteApi.ApplicationSettings.CompletionStatus;
                var games = PlayniteApi.Database.Games.Where(g => g.PluginId == Id).Select(g => new PlayedGame
                {
                    Id = g.GameId,
                    Status = g.CompletionStatusId == auto.DefaultStatus || g.CompletionStatusId == auto.PlayedStatus ? "" : g.CompletionStatus?.Name ?? "",
                    Last = PlayedGame.LastText(g.LastActivity),
                    Seconds = (long)Math.Min(g.Playtime, long.MaxValue),
                });
                PlayedFile.Write(Path.GetDirectoryName(file), games);
            }
            catch (Exception e)
            {
                // 見るだけの記録なので、知らせは出さない
                logger.Error(e, "playnite-played.json を書けません");
            }
        }

        // ---------- 起動 ----------

        public override IEnumerable<PlayController> GetPlayActions(GetPlayActionsArgs args)
        {
            if (args.Game.PluginId != Id)
            {
                yield break;
            }
            var g = ReadCatalog(out _, out _)?.Find(args.Game.GameId);
            if (g == null || !g.Installed)
            {
                yield break;
            }
            foreach (var exe in g.Exes ?? new List<string>())
            {
                var path = Path.Combine(g.Path, exe);
                yield return new AutomaticPlayController(args.Game)
                {
                    Name = exe,
                    Type = AutomaticPlayActionType.File,
                    Path = path,
                    WorkingDir = Path.GetDirectoryName(path),
                    // 起動した exe がすぐ終わり、同じフォルダの別の exe が動くゲームも、終わるまで数える
                    TrackingMode = TrackingMode.Directory,
                    TrackingPath = g.Path,
                };
            }
        }

        /// <summary>遊び終わったら、Ludifolio にセーブの退避を頼む（窓は出ない。変わっていなければ、Ludifolio は何もしない）</summary>
        public override void OnGameStopped(OnGameStoppedEventArgs args)
        {
            if (args.Game.PluginId != Id)
            {
                return;
            }
            var c = ReadCatalog(out _, out _);
            var arguments = c?.BackupArguments(c.Find(args.Game.GameId));
            if (arguments == null || string.IsNullOrEmpty(c.Ludifolio))
            {
                return;
            }
            try
            {
                Process.Start(new ProcessStartInfo(c.Ludifolio, arguments) { WorkingDirectory = Path.GetDirectoryName(c.Ludifolio) })?.Dispose();
            }
            catch (Exception e) when (e is System.ComponentModel.Win32Exception || e is IOException)
            {
                // 遊び終わるたびに窓は出さない
                logger.Error(e, "セーブの退避を頼めません");
            }
        }

        // ---------- メニュー ----------

        public override IEnumerable<MainMenuItem> GetMainMenuItems(GetMainMenuItemsArgs args)
        {
            yield return new MainMenuItem { MenuSection = "@", Description = "Ludifolio を開く", Action = _ => OpenLudifolio(null) };
        }

        /// <summary>作品の右クリックのメニュー</summary>
        public override IEnumerable<GameMenuItem> GetGameMenuItems(GetGameMenuItemsArgs args)
        {
            if (args.Games.Count == 1 && args.Games[0].PluginId == Id)
            {
                yield return new GameMenuItem { Description = "Ludifolio で開く", Action = a => OpenLudifolio(a.Games[0].GameId) };
            }
        }

        /// <summary>Ludifolio を開き、id の作品を出す（null なら開くだけ）。もう開いていれば、Ludifolio が自分の窓を前に出す</summary>
        private void OpenLudifolio(string id)
        {
            var c = ReadCatalogOrNotify(out _);
            var exe = c?.Ludifolio;
            if (string.IsNullOrEmpty(exe))
            {
                return;
            }
            try
            {
                Process.Start(new ProcessStartInfo(exe, c.OpenArguments(id)) { WorkingDirectory = Path.GetDirectoryName(exe) })?.Dispose();
            }
            catch (Exception e) when (e is System.ComponentModel.Win32Exception || e is IOException)
            {
                logger.Error(e, "Ludifolio を開けません");
                PlayniteApi.Dialogs.ShowErrorMessage("Ludifolio を開けませんでした。\n" + e.Message, "Ludifolio");
            }
        }
    }
}
