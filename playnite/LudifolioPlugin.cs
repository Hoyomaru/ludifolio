// Ludifolio のライブラリを Playnite に並べるプラグイン。
//   足す・場所を直す：GetGames（Playnite が GameId で照らし合わせ、新しいものを足し、前からあるものは場所と「導入済み」を直す）
//   残りを合わせる：OnLibraryUpdated（版・タグ・大きさと、変わった作品名・表紙・リンク。Playnite は 2 回目からは直さない）
//   起動：GetPlayActions（そのときの playnite.json から探すので、フォルダ名が変わった直後でも動く）
// Ludifolio のデータは読むだけで、書かない
using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Windows.Controls;
using Playnite.SDK;
using Playnite.SDK.Events;
using Playnite.SDK.Models;
using Playnite.SDK.Plugins;

namespace Ludifolio.Playnite
{
    public sealed class LudifolioPlugin : LibraryPlugin
    {
        private const string UpdateTag = "新しい版あり";
        private const string TranslatedTag = "翻訳あり";
        private const string NoticeId = "ludifolio-catalog";

        private static readonly ILogger logger = LogManager.GetLogger();

        private readonly LudifolioSettings settings;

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

        private static string CoverFile(string catalogFile, CatalogGame g)
        {
            if (string.IsNullOrEmpty(g.Cover))
            {
                return null;
            }
            var path = Path.Combine(Path.GetDirectoryName(catalogFile), g.Cover.Replace('/', '\\'));
            return File.Exists(path) ? path : null;
        }

        // ---------- 足す ----------

        public override IEnumerable<GameMetadata> GetGames(LibraryGetGamesArgs args)
        {
            var c = ReadCatalogOrNotify(out var file);
            return c == null ? new List<GameMetadata>() : c.Games.Select(g => ToMetadata(file, g)).ToList();
        }

        private static GameMetadata ToMetadata(string file, CatalogGame g)
        {
            var cover = CoverFile(file, g);
            return new GameMetadata
            {
                GameId = g.Id,
                Name = g.Title,
                Version = g.Version,
                InstallDirectory = g.Path,
                IsInstalled = g.Installed,
                InstallSize = g.Size >= 0 ? (ulong?)g.Size : null,
                CoverImage = cover == null ? null : new MetadataFile(cover),
                Links = ToLinks(g),
                Source = string.IsNullOrEmpty(g.Store) ? null : new MetadataNameProperty(g.Store),
                Platforms = new HashSet<MetadataProperty> { new MetadataSpecProperty("pc_windows") },
            };
        }

        private static List<Link> ToLinks(CatalogGame g)
        {
            return (g.Links ?? new List<CatalogLink>()).Select(l => new Link(l.Name, l.Url)).ToList();
        }

        // ---------- 残りを合わせる ----------

        public override void OnLibraryUpdated(OnLibraryUpdatedEventArgs args)
        {
            // 読めなかったわけは、GetGames がもう知らせている。読めないときに「作品が全部なくなった」とみなさない
            var c = ReadCatalog(out var file, out _);
            if (c == null)
            {
                return;
            }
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
                        changed = Update(file, game, now, last);
                        synced[now.Id] = SyncedGame.Of(now);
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
            if (game.IsInstalled && !game.OverrideInstallState)
            {
                game.IsInstalled = false;
                changed = true;
            }
            return changed;
        }

        /// <summary>last は前に写した中身（初めてなら null）</summary>
        private bool Update(string file, Game game, CatalogGame now, SyncedGame last)
        {
            var next = SyncedGame.Of(now);
            var changed = SetTag(game, UpdateTag, now.Update);
            changed |= SetTag(game, TranslatedTag, now.Translated);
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
                changed |= SetCover(game, CoverFile(file, now));
            }
            return changed;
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

        // ---------- 起動 ----------

        public override IEnumerable<PlayController> GetPlayActions(GetPlayActionsArgs args)
        {
            if (args.Game.PluginId != Id)
            {
                yield break;
            }
            var g = ReadCatalog(out _, out _)?.Games.FirstOrDefault(x => string.Equals(x.Id, args.Game.GameId, StringComparison.OrdinalIgnoreCase));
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

        // ---------- メニュー ----------

        public override IEnumerable<MainMenuItem> GetMainMenuItems(GetMainMenuItemsArgs args)
        {
            yield return new MainMenuItem { MenuSection = "@", Description = "Ludifolio を開く", Action = _ => OpenLudifolio() };
        }

        /// <summary>もう開いていれば、Ludifolio が自分の窓を前に出す</summary>
        private void OpenLudifolio()
        {
            var exe = ReadCatalogOrNotify(out _)?.Ludifolio;
            if (string.IsNullOrEmpty(exe))
            {
                return;
            }
            try
            {
                Process.Start(new ProcessStartInfo(exe) { WorkingDirectory = Path.GetDirectoryName(exe) })?.Dispose();
            }
            catch (Exception e) when (e is System.ComponentModel.Win32Exception || e is IOException)
            {
                logger.Error(e, "Ludifolio を開けません");
                PlayniteApi.Dialogs.ShowErrorMessage("Ludifolio を開けませんでした。\n" + e.Message, "Ludifolio");
            }
        }
    }
}
