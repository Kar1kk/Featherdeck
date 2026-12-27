namespace Wyspa.SettingsUi;

/// <summary>
/// Okno ustawień działa jako osobny proces i używa systemowego stylu Fluent (jasny/ciemny jak Windows, tło Mica).
/// Dzięki temu proces wyspy nie ładuje nic z tego interfejsu, a po zamknięciu okna pamięć wraca do systemu.
/// </summary>
internal static class SettingsApp
{
    /// <param name="page">Strona startowa („Featherdeck.exe --settings --page widgets").</param>
    /// <param name="shot">Diagnostyka: zapisz wygląd okna do tego pliku i zakończ („--shot plik.png").</param>
    /// <param name="search">Diagnostyka: tekst wpisany w wyszukiwarkę przed zrzutem; `open` otwiera pierwszy wynik.</param>
    /// <param name="size">Diagnostyka: rozmiar okna do zrzutu, np. „980x700”.</param>
    /// <param name="check">Test okna (SelfCheck.cs) zamiast zwykłej pracy; wynik w dzienniku i w kodzie wyjścia.</param>
    public static int Run(string page, string? shot = null, string? search = null, string? size = null, bool open = false, bool check = false)
    {
        using var mutex = new System.Threading.Mutex(true, @"Local\Featherdeck.Settings" + Store.Suffix, out bool first);
        if (!first)
        {
            if (shot != null || check) return 2; // nic nie sprawdzono, więc to nie może wyglądać na sukces
            nint existing = Store.SettingsTitles.Select(t => Native.FindWindow(null, t)).FirstOrDefault(h => h != 0);
            if (existing != 0)
            {
                if (Native.IsIconic(existing)) Native.ShowWindow(existing, 9 /*SW_RESTORE*/); // zmaksymalizowane by zmniejszył
                Native.SetForegroundWindow(Native.GetLastActivePopup(existing));
            }
            return 0;
        }

        if (shot == null && !check && Store.MakeStrict()) Store.NotifyIsland();
        int Busy(Exception ex)
        {
            Loc.Set(null);
            Log.Write("Ustawienia zajęte przez inny program: " + ex.Message);
            if (shot == null && !check) MessageBox.Show(Loc.T("Coś poszło nie tak:") + "\n" + ex.Message, "Featherdeck", MessageBoxButton.OK, MessageBoxImage.Warning);
            return 1;
        }
        try { Loc.Set(Store.LoadSettings().Language); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return Busy(ex); }
        // Paleta M3 wyspy jest zawsze ciemna, więc okno też.
        var app = new Application { ThemeMode = ThemeMode.Dark };
        M3.Install(app);
        app.DispatcherUnhandledException += (_, e) =>
        {
            Log.Write("Ustawienia – nieobsłużony wyjątek: " + e.Exception);
            e.Handled = true;
            MessageBox.Show(Loc.T("Coś poszło nie tak:") + "\n" + e.Exception.Message, "Featherdeck", MessageBoxButton.OK, MessageBoxImage.Warning);
        };
        SettingsWindow window;
        try { window = new SettingsWindow(page); } // czyta plik drugi raz
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return Busy(ex); }
        if (shot != null || check)
        {
            // Poza ekranem i bez fokusu, żeby nie przeszkadzać komuś, kto pracuje na komputerze.
            (window.WindowStartupLocation, window.Left, window.ShowActivated, window.ShowInTaskbar) = (WindowStartupLocation.Manual, -20000, false, false);
            if (size?.Split('x') is [var w, var h]) (window.Width, window.Height) = (double.Parse(w), double.Parse(h));
        }
        if (check) window.Loaded += async (_, _) => app.Shutdown(await window.SelfCheck() ? 0 : 1);
        if (shot != null)
        {
            window.Loaded += async (_, _) =>
            {
                if (search != null) await window.Type(search, open);
                var delay = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(700) };
                delay.Tick += (_, _) =>
                {
                    delay.Stop();
                    try
                    {
                        if (window.Content is FrameworkElement root)
                            Ui.SaveVisual(root, shot, Fl.Dark ? Color.FromRgb(0x20, 0x20, 0x20) : Color.FromRgb(0xF3, 0xF3, 0xF3));
                    }
                    catch (Exception ex) { Log.Write("Podgląd ustawień: " + ex); }
                    app.Shutdown();
                };
                delay.Start();
            };
        }
        if (Environment.GetEnvironmentVariable("FEATHERDECK_DIAG") == "1") DumpResourceKeys(app);
        return app.Run(window);
    }

    /// <summary>Diagnostyka: które klucze stylu Fluent istnieją w tej wersji .NET.</summary>
    static void DumpResourceKeys(Application app)
    {
        var keys = new SortedSet<string>(StringComparer.Ordinal);
        void Walk(ResourceDictionary d)
        {
            foreach (var k in d.Keys) if (k is string s) keys.Add(s);
            foreach (var m in d.MergedDictionaries) Walk(m);
        }
        Walk(app.Resources);
        string[] wanted =
        {
            "TextFillColorPrimaryBrush", "TextFillColorSecondaryBrush", "CardBackgroundFillColorDefaultBrush", "CardStrokeColorDefaultBrush",
            "DividerStrokeColorDefaultBrush", "AccentFillColorDefaultBrush", "TextOnAccentFillColorPrimaryBrush", "AccentButtonStyle",
        };
        Log.Write($"DIAG klucze: {keys.Count}; brak: {string.Join(", ", wanted.Where(w => !keys.Contains(w)))}");
        Log.Write("DIAG style: " + string.Join(", ", keys.Where(k => k.Contains("Style") && (k.Contains("Button") || k.Contains("Accent")))));
        Log.Write("DIAG akcent: " + string.Join(", ", keys.Where(k => k.Contains("Accent")).Take(40)));
    }
}

/// <summary>Dostęp do pędzli motywu Fluent z bezpiecznym zapasem, gdyby klucza zabrakło w danej wersji .NET.</summary>
internal static class Fl
{
    public static bool Dark => Tweaks.Reg.Int(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme", 1) == 0;

    public static void Bind(FrameworkElement el, DependencyProperty property, string key, string darkFallback, string lightFallback)
    {
        if (Application.Current.TryFindResource(key) is Brush) el.SetResourceReference(property, key);
        else el.SetValue(property, Ui.Brush(Dark ? darkFallback : lightFallback));
    }

    public static T Primary<T>(T t) where T : TextBlock
    {
        Bind(t, TextBlock.ForegroundProperty, "TextFillColorPrimaryBrush", "#FFFFFFFF", "#E4000000");
        return t;
    }

    public static T Secondary<T>(T t) where T : TextBlock
    {
        Bind(t, TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush", "#C5FFFFFF", "#9E000000");
        return t;
    }

    public static Border Card(Border b)
    {
        Bind(b, Border.BackgroundProperty, "CardBackgroundFillColorDefaultBrush", "#0DFFFFFF", "#B3FFFFFF");
        Bind(b, Border.BorderBrushProperty, "CardStrokeColorDefaultBrush", "#19000000", "#0F000000");
        b.BorderThickness = new Thickness(0);
        b.CornerRadius = new CornerRadius(20);
        return b;
    }

    public static Border Divider()
    {
        var d = new Border { Height = 1 };
        Bind(d, Border.BackgroundProperty, "DividerStrokeColorDefaultBrush", "#15FFFFFF", "#0F000000");
        return d;
    }

    public static TextBlock Text(string text, double size = 14, FontWeight? weight = null, bool secondary = false, bool wrap = false)
    {
        var t = new TextBlock { Text = Loc.T(text), FontSize = size, FontWeight = weight ?? FontWeights.Normal };
        if (wrap) t.TextWrapping = TextWrapping.Wrap;
        return secondary ? Secondary(t) : Primary(t);
    }

    public static TextBlock Glyph(string glyph, double size = 16)
        => Primary(new TextBlock { Text = glyph, FontFamily = Ui.IconFont, FontSize = size, VerticalAlignment = VerticalAlignment.Center });

    public static Button Btn(string text, Action onClick, bool accent = false)
    {
        var b = new Button { Content = Loc.T(text), Padding = new Thickness(14, 6, 14, 7), MinWidth = 90 };
        if (accent && Application.Current.TryFindResource("AccentButtonStyle") is Style style) b.Style = style;
        b.Click += (_, _) => onClick();
        return b;
    }
}
