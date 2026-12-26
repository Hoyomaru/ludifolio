// プラグインの設定（Ludifolio のフォルダ）と、その画面
using System.Collections.Generic;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using Playnite.SDK;
using Playnite.SDK.Data;

namespace Ludifolio.Playnite
{
    public sealed class LudifolioSettings : ObservableObject, ISettings
    {
        private readonly LudifolioPlugin plugin;
        private string folder = "";
        private string before = "";

        /// <summary>Ludifolio のフォルダ（Ludifolio.exe のある所）</summary>
        public string Folder
        {
            get => folder;
            set => SetValue(ref folder, value);
        }

        /// <summary>保存したものを読むとき（LoadPluginSettings）に使われる</summary>
        public LudifolioSettings()
        {
        }

        public LudifolioSettings(LudifolioPlugin plugin)
        {
            this.plugin = plugin;
            folder = plugin.LoadPluginSettings<LudifolioSettings>()?.Folder ?? "";
        }

        public void BeginEdit()
        {
            before = Folder;
        }

        public void CancelEdit()
        {
            Folder = before;
        }

        public void EndEdit()
        {
            Folder = Folder.Trim().Trim('"');
            plugin.SavePluginSettings(this);
        }

        public bool VerifySettings(out List<string> errors)
        {
            errors = new List<string>();
            if (Catalog.FindFile((Folder ?? "").Trim().Trim('"')) == null)
            {
                errors.Add("このフォルダに、Ludifolio の data\\playnite.json がありません。Ludifolio.exe のあるフォルダを選んでください。"
                    + "合っているときは、Ludifolio（4.7.0 以上）を開き、ライブラリの「作品を集める」を押してから、もう一度試してください。");
            }
            return errors.Count == 0;
        }
    }

    /// <summary>設定の画面。小さいので XAML を使わずに組む（DataContext は、Playnite が LudifolioSettings を入れる）</summary>
    public sealed class LudifolioSettingsView : UserControl
    {
        public LudifolioSettingsView(IPlayniteAPI api)
        {
            var box = new TextBox { MinWidth = 320, VerticalAlignment = VerticalAlignment.Center };
            box.SetBinding(TextBox.TextProperty, new Binding(nameof(LudifolioSettings.Folder)) { UpdateSourceTrigger = UpdateSourceTrigger.PropertyChanged });
            var pick = new Button { Content = "選ぶ…", Margin = new Thickness(8, 0, 0, 0) };
            pick.Click += (_, __) =>
            {
                var dir = api.Dialogs.SelectFolder();
                if (!string.IsNullOrEmpty(dir))
                {
                    box.Text = dir;
                }
            };
            var row = new DockPanel { Margin = new Thickness(0, 6, 0, 10) };
            DockPanel.SetDock(pick, Dock.Right);
            row.Children.Add(pick);
            row.Children.Add(box);
            var panel = new StackPanel { Margin = new Thickness(20) };
            panel.Children.Add(new TextBlock { Text = "Ludifolio のフォルダ（Ludifolio.exe のある所）" });
            panel.Children.Add(row);
            panel.Children.Add(new TextBlock
            {
                Text = "保存したら、メニューの「ゲームライブラリを更新」から「Ludifolio」を選ぶと、作品が並びます。",
                TextWrapping = TextWrapping.Wrap,
            });
            Content = panel;
        }
    }
}
