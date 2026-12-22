using System.Diagnostics;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>Okno ustawień: nawigacja po lewej, strona po prawej. Zmiany zapisują się same i od razu widać je na wyspie.</summary>
internal sealed partial class SettingsWindow : Window
{
    AppSettings S;
    readonly ListBox _nav = new() { BorderThickness = new Thickness(0), Background = Brushes.Transparent };
    readonly ScrollViewer _scroll = new() { VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false };
    readonly TextBlock _title = Fl.Text("", 32);
    readonly TextBlock _subtitle = Fl.Text("", 13, secondary: true, wrap: true);
    readonly TextBlock _status = Fl.Text("", 12, secondary: true);
    readonly Button _statusButton;
    readonly ToggleSwitch _autostart = new(Tweaks.Shell.Autostart);
    readonly DispatcherTimer _saveTimer = new() { Interval = TimeSpan.FromMilliseconds(60) };
    readonly DispatcherTimer _statusTimer = new() { Interval = TimeSpan.FromSeconds(2) };
    string _page = "palette";
    Page _shown = null!;
    readonly Border _pinned = new() { Margin = new Thickness(32, 0, 32, 0), MaxWidth = 980 };
    /// <summary>Okno bez treści, które tylko buduje strony dla wyszukiwarki: na kopii ustawień i z własnymi polami stron.</summary>
    readonly bool _probe;

    SettingsWindow(AppSettings copy) => (S, _probe, _statusButton) = (copy, true, null!);

    public SettingsWindow(string startPage = "palette")
    {
        S = Store.LoadSettings();
        Motion.S = S;
        Title = Loc.English ? Store.SettingsTitles[1] : Store.SettingsTitle;
        Width = 1120;
        Height = 800; // niższe chowa ostatnią pozycję menu
        MinWidth = 980; // węższe ucina rząd gotowych kolorów
        MinHeight = 540;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        FontFamily = new FontFamily("Segoe UI Variable Text");
        SetResourceReference(BackgroundProperty, "M3.surface");
        _title.FontFamily = new FontFamily("Segoe UI Variable Display");
        _nav.SetResourceReference(ItemsControl.ItemContainerStyleProperty, "M3.NavItem");
        SourceInitialized += (_, _) => M3.TitleBar(this);
        ShowIcon();
        M3.Changed += () =>
        {
            M3.TitleBar(this);
            ShowIcon();
            if (_page != "palette") return;
            if (!_wallShown.SequenceEqual(M3.Wallpaper)) Rebuild(); // nowa tapeta = nowe propozycje
            _showRoles?.Invoke();
        };

        // ---- lewa kolumna
        var brand = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(20, 18, 12, 14) };
        brand.Children.Add(new Logo(32) { Margin = new Thickness(0, 0, 12, 0) });
        var name = Fl.Text("Featherdeck", 18, FontWeights.SemiBold);
        name.VerticalAlignment = VerticalAlignment.Center;
        brand.Children.Add(name);

        AddHeader("ISLAND");
        AddNav("palette", "\uE790", "Colors");
        AddNav("dock", "\uE7C4", "Dock & tray");
        AddNav("panels", "\uE90D", "Panels");
        AddNav("widgets", "\uECA5", "Widgets");
        AddNav("hide", "\uED1A", "Hide in apps");
        AddHeader("WINDOWS");
        AddNav("colors", "", "Light & dark mode");
        AddNav("taskbar", "", "Pasek zadań");
        AddNav("explorer", "", "Eksplorator i pulpit");
        AddNav("effects", "", "Efekty i animacje");
        AddNav("wallpaper", "", "Tapeta");
        AddHeader("OTHER");
        AddNav("restore", "", "Kopia i przywracanie");
        _nav.SelectionChanged += (_, _) =>
        {
            if (_nav.SelectedItem is ListBoxItem { Tag: string id }) Navigate(id);
        };

        _statusButton = Fl.Btn("Uruchom", ToggleIsland);
        _statusButton.MinWidth = 0;
        _statusButton.Padding = new Thickness(10, 3, 10, 4);
        _statusButton.FontSize = 12;
        var statusRow = new DockPanel { Margin = new Thickness(20, 10, 14, 16) };
        DockPanel.SetDock(_statusButton, Dock.Right);
        statusRow.Children.Add(_statusButton);
        _status.VerticalAlignment = VerticalAlignment.Center;
        statusRow.Children.Add(_status);

        var autostartRow = new DockPanel { Margin = new Thickness(20, 10, 14, 0) };
        DockPanel.SetDock(_autostart, Dock.Right);
        autostartRow.Children.Add(_autostart);
        var autostartText = Fl.Text("Start with Windows", 14);
        autostartText.VerticalAlignment = VerticalAlignment.Center;
        autostartRow.Children.Add(autostartText);
        _autostart.Toggled += v =>
        {
            try { Tweaks.Shell.Autostart = v; }
            catch (Exception ex) { Log.Write("Autostart: " + ex.Message); }
            UpdateStatus(); // gdy zapis się nie udał, przełącznik wraca
        };

        var menu = new Grid();
        menu.Children.Add(new ScrollViewer { Content = _nav, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Padding = new Thickness(8, 0, 8, 0) });
        var search = SearchBox(menu);

        var left = new DockPanel();
        left.SetResourceReference(Panel.BackgroundProperty, "M3.surfaceContainerLow");
        DockPanel.SetDock(brand, Dock.Top);
        DockPanel.SetDock(search, Dock.Top);
        DockPanel.SetDock(statusRow, Dock.Bottom);
        DockPanel.SetDock(autostartRow, Dock.Bottom);
        left.Children.Add(brand);
        left.Children.Add(search);
        left.Children.Add(statusRow);
        left.Children.Add(autostartRow);
        left.Children.Add(menu);

        // ---- prawa kolumna
        var header = new StackPanel { Margin = new Thickness(32, 22, 32, 12), MaxWidth = 980 };
        _subtitle.Margin = new Thickness(0, 4, 0, 0);
        header.Children.Add(_title);
        header.Children.Add(_subtitle);
        var right = new DockPanel();
        DockPanel.SetDock(header, Dock.Top);
        right.Children.Add(header);
        DockPanel.SetDock(_pinned, Dock.Top);
        right.Children.Add(_pinned);
        right.Children.Add(_scroll);

        var grid = new Grid();
        grid.SetResourceReference(Panel.BackgroundProperty, "M3.surface");
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(250) });
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        Grid.SetColumn(right, 1);
        grid.Children.Add(left);
        grid.Children.Add(right);
        Content = grid;

        _saveTimer.Tick += (_, _) =>
        {
            _saveTimer.Stop();
            Store.SaveSettings(S);
            Store.NotifyIsland();
        };
        WatchDesktopSwitch();
        _statusTimer.Tick += (_, _) => UpdateStatus();
        _statusTimer.Start();
        UpdateStatus();
        Closed += (_, _) =>
        {
            if (_saveTimer.IsEnabled) { Store.SaveSettings(S); Store.NotifyIsland(); }
        };

        _nav.SelectedItem = _nav.Items.OfType<ListBoxItem>().FirstOrDefault(i => i.Tag as string == startPage) ?? _nav.Items[0];
    }

    (Color, Color) _iconColors;

    /// <summary>Ikona na pasku tytułu i pasku zadań; rysowana od nowa tylko po zmianie kolorów logo.</summary>
    void ShowIcon()
    {
        if (_iconColors == Logo.Theme) return;
        _iconColors = Logo.Theme;
        Icon = Logo.Icon(_iconColors);
    }

    void AddNav(string id, string glyph, string title)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        var icon = Fl.Glyph(glyph, 15);
        icon.Width = 22;
        icon.Margin = new Thickness(2, 0, 10, 0);
        row.Children.Add(icon);
        row.Children.Add(Fl.Text(title, 14));
        var item = new ListBoxItem { Tag = id, Content = row, Padding = new Thickness(14, 7, 14, 7), Margin = new Thickness(0, 1, 0, 1) };
        // Wybrana pozycja ma inne tło niż okno, więc i kolor tekstu bierze z pozycji.
        foreach (TextBlock t in row.Children) t.SetBinding(TextBlock.ForegroundProperty, new System.Windows.Data.Binding(nameof(Foreground)) { Source = item });
        _nav.Items.Add(item);
    }

    void AddHeader(string text)
    {
        var t = Fl.Text(text, 11, FontWeights.SemiBold, secondary: true);
        t.Margin = new Thickness(12, 16, 0, 4);
        _nav.Items.Add(new ListBoxItem { Content = t, IsEnabled = false, Focusable = false, IsHitTestVisible = false, Padding = new Thickness(0), MinHeight = 0 });
    }

    /// <summary>Zapis z krótkim opóźnieniem – przeciąganie suwaka nie zapisuje pliku przy każdym pikselu.</summary>
    void Changed()
    {
        if (_probe) return;
        _saveTimer.Stop();
        _saveTimer.Start();
    }

    /// <summary>Buduje stronę. Wywołuje to także wyszukiwarka, więc samo zbudowanie nie może niczego zapisać ani zmienić.</summary>
    Page Build(string id) => id switch
    {
        "dock" => TaskbarModePage(),
        "panels" => PanelsPage(),
        "widgets" => WidgetsPage(),
        "hide" => HidePage(),
        "colors" => ColorsPage(),
        "taskbar" => TaskbarPage(),
        "explorer" => ExplorerPage(),
        "effects" => EffectsPage(),
        "wallpaper" => WallpaperPage(),
        "restore" => RestorePage(),
        _ => PalettePage(),
    };

    void Navigate(string id)
    {
        _page = id;
        _panelStatus = null;
        var page = _shown = Build(id);
        _panelStatus?.Invoke();
        _pinned.Child = page.Pinned;
        _title.Text = page.Title;
        _subtitle.Text = page.Subtitle;
        _subtitle.Visibility = page.Subtitle.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        double offset = _scroll.Content == null ? 0 : _scroll.VerticalOffset;
        _scroll.Content = page.Root;
        if (!_rebuilding && IsLoaded) Motion.Enter(page.Root);
        _scroll.ScrollToVerticalOffset(_rebuilding ? offset : 0);
    }

    bool _rebuilding;

    /// <summary>Buduje bieżącą stronę od nowa (po zmianie, która wpływa na inne wiersze), zachowując pozycję przewijania.</summary>
    void Rebuild()
    {
        _rebuilding = true;
        try { Navigate(_page); }
        finally { _rebuilding = false; }
    }

    void UpdateStatus()
    {
        bool running = Store.FindHost() != 0;
        _status.Text = Loc.T(running ? "●  Featherdeck działa" : "○  Featherdeck wyłączony");
        _statusButton.Content = Loc.T(running ? "Zamknij" : "Uruchom");
        _autostart.IsOn = Tweaks.Shell.Autostart; // można go też wyłączyć w Menedżerze zadań
        _panelStatus?.Invoke();
    }

    void ToggleIsland()
    {
        if (Store.FindHost() != 0) Store.SendCommand(Store.CmdQuit);
        else if (Environment.ProcessPath is string exe)
        {
            if (_saveTimer.IsEnabled) { _saveTimer.Stop(); Store.SaveSettings(S); }
            Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false });
        }
        var once = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(900) };
        once.Tick += (_, _) => { once.Stop(); UpdateStatus(); };
        once.Start();
    }
}
