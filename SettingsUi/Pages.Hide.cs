using System.Diagnostics;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;
using System.Windows.Media.Imaging;

namespace Wyspa.SettingsUi;

/// <summary>Strona „Hide in apps”: przy czym wyspa, paski, panel i widżety znikają.</summary>
internal sealed partial class SettingsWindow
{
    Page HidePage()
    {
        var p = new Page("Hide in apps", "The island, dock, panel and widgets step aside while one of these is the active window.");
        var h = S.Hide;
        p.Toggle("Hide in full-screen apps", "Videos, slide shows and anything else that covers the whole main screen.",
            () => h.Fullscreen, v => { h.Fullscreen = v; Changed(); });
        p.Toggle("Hide in games", "Steam games, Minecraft, Roblox, Valorant and osu!, also in a window. Add others below.",
            () => h.Games, v => { h.Games = v; Changed(); });
        if (S.Layout.Taskbar != "windows")
            p.Note("Maximized windows keep the space of the dock and top bars free also while these are hidden, so nothing jumps when you switch windows.");
        var known = Store.LoadApps();
        p.Section("Always hide in");
        AppRows(p, h.Apps, h.Keep, known, "Everything comes back when you switch to another window (Alt+Tab) or to the desktop.");
        p.Section("Never hide in");
        AppRows(p, h.Keep, h.Apps, known, "Everything stays visible here, even in a game or in full screen.");
        return p;
    }

    void AppRows(Page p, List<string> list, List<string> other, Dictionary<string, string> known, string hint)
    {
        void Edited()
        {
            // Nazwy i ikony programów, których nie ma już na żadnej liście, wypadają z pamięci.
            var used = list.Concat(other).Select(n => n.ToLowerInvariant()).ToHashSet();
            foreach (string key in known.Keys.Where(k => !used.Contains(k.Split('|')[0])).ToList()) known.Remove(key);
            Store.SaveApps(known);
            Changed();
            Rebuild();
        }
        void Add(OpenApp app)
        {
            if (Store.ExeName(app.Exe) is not { } exe)
            {
                MessageBox.Show(this, Loc.T("Featherdeck always stays visible in its own window."), "Featherdeck", MessageBoxButton.OK, MessageBoxImage.Information);
                return;
            }
            bool Same(string n) => n.Equals(exe, StringComparison.OrdinalIgnoreCase);
            other.RemoveAll(Same);
            if (!list.Any(Same)) list.Add(exe);
            string key = exe.ToLowerInvariant();
            known[key] = app.Name;
            if (app.Icon is { } icon) known[key + "|ikona"] = ToBase64(icon);
            Edited();
        }

        foreach (string exe in list)
        {
            string key = exe.ToLowerInvariant();
            string name = known.GetValueOrDefault(key) is { Length: > 0 } n ? n : Path.GetFileNameWithoutExtension(exe);
            var remove = Fl.Btn("Remove", () => { list.Remove(exe); Edited(); });
            System.Windows.Automation.AutomationProperties.SetName(remove, Loc.F("Remove {0}", name));
            var row = p.Row(name, key == "explorer.exe" ? "explorer.exe, only in folder windows, never on the desktop" : exe, remove, raw: true);
            ((FrameworkElement)row.Children[0]).Margin = new Thickness(46, 0, 0, 0);
            var icon = AppIcon(FromBase64(known.GetValueOrDefault(key + "|ikona")), 30);
            icon.HorizontalAlignment = HorizontalAlignment.Left;
            row.Children.Add(icon);
        }

        var open = Fl.Btn("Open apps", () => { });
        open.Click += (_, _) =>
        {
            var menu = new ContextMenu { PlacementTarget = open, Placement = PlacementMode.Bottom };
            foreach (var app in OpenApp.All().Where(a => !list.Contains(a.Exe, StringComparer.OrdinalIgnoreCase)))
            {
                var text = new StackPanel();
                var label = Fl.Text("", 14);
                label.Text = app.Name; // nazwy i tytuły programów bez tłumaczenia
                text.Children.Add(label);
                var title = Fl.Text("", 12, secondary: true);
                title.Text = app.Title;
                (title.MaxWidth, title.TextTrimming) = (320, TextTrimming.CharacterEllipsis);
                text.Children.Add(title); // po samej nazwie nie poznasz np. gry w Javie
                var item = new MenuItem { Header = text, Icon = AppIcon(app.Icon, 20) };
                item.Click += (_, _) => Add(app);
                menu.Items.Add(item);
            }
            if (menu.Items.Count == 0) menu.Items.Add(new MenuItem { Header = Loc.T("No other open apps"), IsEnabled = false });
            menu.IsOpen = true;
        };
        var file = Fl.Btn("Choose a file…", () =>
        {
            var dialog = new Microsoft.Win32.OpenFileDialog { Filter = Loc.T("Programs") + "|*.exe" };
            if (dialog.ShowDialog(this) == true) Add(OpenApp.FromFile(dialog.FileName));
        });
        file.Margin = new Thickness(8, 0, 0, 0);
        var buttons = new StackPanel { Orientation = Orientation.Horizontal };
        buttons.Children.Add(open);
        buttons.Children.Add(file);
        p.Row("Add an app", hint, buttons);
    }

    static FrameworkElement AppIcon(ImageSource? icon, double size)
    {
        if (icon != null) return new Image { Source = icon, Width = size, Height = size, VerticalAlignment = VerticalAlignment.Center };
        var glyph = Fl.Glyph("\uECAA", size * 0.8);
        (glyph.Width, glyph.TextAlignment) = (size, TextAlignment.Center);
        return glyph;
    }

    static string ToBase64(BitmapSource icon)
    {
        var png = new PngBitmapEncoder();
        png.Frames.Add(BitmapFrame.Create(icon));
        using var s = new MemoryStream();
        png.Save(s);
        return Convert.ToBase64String(s.ToArray());
    }

    static BitmapSource? FromBase64(string? text)
    {
        if (text == null) return null;
        try { return BitmapFrame.Create(new MemoryStream(Convert.FromBase64String(text)), BitmapCreateOptions.None, BitmapCacheOption.OnLoad); }
        catch (Exception ex) when (ex is FormatException or NotSupportedException or IOException) { return null; } // plik ruszony ręcznie
    }
}

/// <summary>Program do wyboru: nazwa pliku, nazwa dla ludzi, tytuł okna i ikona. Pełna ścieżka służy tylko do odczytu dwóch z nich.</summary>
internal sealed record OpenApp(string Exe, string Name, string Title, BitmapSource? Icon)
{
    public static OpenApp FromFile(string path, string title = "")
    {
        string name = "";
        try { name = FileVersionInfo.GetVersionInfo(path).FileDescription?.Trim() ?? ""; }
        catch (IOException) { /* plik zniknął albo jest chroniony */ }
        return new(Path.GetFileName(path), name == "" ? Path.GetFileNameWithoutExtension(path) : name, title, IconOf(path));
    }

    /// <summary>Programy z oknami, które Windows pokazuje na pasku zadań, po jednym wpisie na plik exe.</summary>
    public static List<OpenApp> All()
    {
        var found = new Dictionary<string, OpenApp>(StringComparer.OrdinalIgnoreCase);
        Native.EnumWindows((hwnd, _) =>
        {
            string title = Native.WindowText(hwnd);
            long ex = Native.ExStyle(hwnd);
            bool owned = Native.GetWindow(hwnd, 4 /*GW_OWNER*/) != 0;
            if (!Native.IsWindowVisible(hwnd) || title == "" || (ex & Native.WS_EX_TOOLWINDOW) != 0 || owned && (ex & 0x40000 /*WS_EX_APPWINDOW*/) == 0) return true;
            if (Native.DwmGetWindowAttribute(hwnd, Native.DWMWA_CLOAKED, out int cloaked, 4) == 0 && cloaked != 0) return true;
            // Programy ze Sklepu mają wspólną ramkę; liczy się ten w środku, tak samo jak w wyspie.
            nint window = Native.ClassName(hwnd) == "ApplicationFrameWindow" ? Native.FindWindowEx(hwnd, 0, "Windows.UI.Core.CoreWindow", null) : hwnd;
            if (window == 0) return true;
            Native.GetWindowThreadProcessId(window, out uint pid);
            string path = Native.ProcessPath(pid);
            string exe = path != "" ? Path.GetFileName(path) : NameOf(pid);
            if (Store.ExeName(exe) == null || found.ContainsKey(exe)) return true;
            found[exe] = path != "" ? FromFile(path, title) : new(exe, Path.GetFileNameWithoutExtension(exe), title, null);
            return true;
        }, 0);
        return found.Values.OrderBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    /// <summary>Nazwa pliku procesu, który ukrywa swoją ścieżkę (gry z ochroną przed oszustami).</summary>
    static string NameOf(uint pid)
    {
        try
        {
            using var p = Process.GetProcessById((int)pid);
            return p.ProcessName + ".exe";
        }
        catch (Exception ex) when (ex is ArgumentException or InvalidOperationException) { return ""; } // zdążył się zamknąć
    }

    static BitmapSource? IconOf(string path)
    {
        var info = new Native.SHFILEINFO();
        Native.SHGetFileInfo(path, 0, ref info, (uint)System.Runtime.InteropServices.Marshal.SizeOf<Native.SHFILEINFO>(), 0x100 /*SHGFI_ICON*/);
        if (info.hIcon == 0) return null;
        try
        {
            var icon = Imaging.CreateBitmapSourceFromHIcon(info.hIcon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
            icon.Freeze();
            return icon;
        }
        finally { Native.DestroyIcon(info.hIcon); }
    }
}
