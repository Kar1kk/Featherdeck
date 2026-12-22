using System.Windows.Input;

namespace Wyspa.SettingsUi;

/// <summary>Test okna na prawdziwych stronach: „Featherdeck.exe --settings --check” z własnym WYSPA_DIR. Niczego w Windows nie zmienia.</summary>
internal sealed partial class SettingsWindow
{
    /// <summary>Wpisuje tekst w wyszukiwarkę jak użytkownik (zrzuty i test).</summary>
    internal async Task Type(string text, bool open)
    {
        await RefreshIndex();
        _search.Text = text;
        if (open) Open(_hits.SelectedItem);
    }

    internal async Task<bool> SelfCheck()
    {
        if (Store.Suffix == "") { Log.Write("Test okna wymaga WYSPA_DIR, bo zmienia ustawienia"); return false; }
        bool ok = true;
        void Is(bool good, string what) { if (!good) { ok = false; Log.Write("TEST ŹLE: " + what); } }
        string Files() => string.Join("|", new[] { Store.SettingsPath, Store.BackupPath }.Select(f => File.Exists(f) ? File.ReadAllText(f) : "-"));

        // Nowy użytkownik: Windows bez zmian, a pogoda bez miejsca, więc nic nie jest wysyłane.
        Is(new AppSettings() is { Layout: { Taskbar: "windows", HideTop: true }, Palette: { WindowsAccent: false, WindowBorders: false }, Widgets: { WeatherCity: "", WeatherLat: 0, WeatherLon: 0 } }, "zmienione ustawienia domyślne");

        // Budowanie spisu i otwieranie wyników niczego nie zapisuje.
        string files = Files(), settings = Store.ToJson(S);
        for (int i = 0; i < 3; i++)
        {
            await RefreshIndex();
            Log.Write($"Spis wyszukiwarki: {_index.Count} pozycji, {_indexMs.Total:0} ms, najdłuższa strona {_indexMs.Longest:0} ms");
        }
        Is(Application.Current.Windows.Count == 1, "okno budujące spis zostało otwarte");
        foreach (var hit in _index.Where(h => h.Where != "Page"))
        {
            var found = Open(new System.Windows.Controls.ListBoxItem { Tag = hit });
            var entry = _shown.Entries().FirstOrDefault(e => e.Title == hit.Title && e.Section == hit.Section);
            Is(entry != null && (found == entry.Element || entry.Element.Visibility == Visibility.Collapsed || hit.Title == "Some parts have their own colors"), $"wynik nie prowadzi do wiersza: {hit.Where} › {hit.Title}");
        }
        foreach (var same in _index.GroupBy(h => (h.Page, h.Title, h.Section)).Where(g => g.Count() > 1))
            Is(false, $"dwa razy ta sama nazwa, a wynik trafi tylko w pierwszy wiersz: {same.First().Where} › {same.First().Title}");
        Is(!_saveTimer.IsEnabled && settings == Store.ToJson(S) && files == Files(), "samo szukanie zmieniło ustawienia");

        foreach (var (query, first) in new[]
                 {
                     ("dock", "Dock & tray"), ("pastel", "Pastel"), ("REDUCED", "Reduced"), ("weather", "Weather"), ("wine", "Wine"),
                     ("rozszerzenia plikow", "Show file extensions"), ("plików ROZSZERZENIA", "Show file extensions"), ("tapeta", "Wallpaper"),
                     ("alt+tab", "Alt+Tab outline and Windows accent"), ("12:30", null), ("qwerty", null), ("  ", null),
                 })
            Is(Hit.Find(_index, query).FirstOrDefault()?.Title == first, $"„{query}” daje „{Hit.Find(_index, query).FirstOrDefault()?.Title}”");

        // Klawiatura: Ctrl+F, strzałka, Enter, Esc. Obrys znika sam, także bez animacji.
        void Press(Key key) => _search.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, PresentationSource.FromVisual(this), 0, key) { RoutedEvent = PreviewKeyDownEvent });
        string level = S.Animations;
        S.Animations = "off"; // Motion czyta te same ustawienia
        ApplicationCommands.Find.Execute(null, this);
        Is(FocusManager.GetFocusedElement(this) == _search, "Ctrl+F nie ustawia kursora w polu");
        _search.Text = "weather";
        Press(Key.Down);
        Is(_hits.SelectedIndex == 1 && _hits.IsVisible && !_nav.IsVisible, "strzałka w dół nie wybiera drugiego wyniku");
        Press(Key.Up);
        Press(Key.Enter);
        var row = _shown.Entries().First(e => e.Title == "Weather").Element;
        int Rings() => System.Windows.Documents.AdornerLayer.GetAdornerLayer(row)?.GetAdorners(row)?.Length ?? 0;
        Is(_page == "widgets" && Rings() == 1, "Enter nie otwiera i nie obrysowuje wyniku");
        await Task.Delay(2300);
        Is(Rings() == 0, "obrys nie znika");
        _search.Text = "qwerty";
        Is(_noHits.IsVisible, "brak komunikatu, gdy nic nie znaleziono");
        Press(Key.Escape);
        Is(_search.Text == "" && _nav.IsVisible && !_hits.IsVisible && !_noHits.IsVisible, "Esc nie wraca do menu");
        S.Animations = level;

        // Źródła koloru: zestaw nie zabiera na zawsze kolorów ustawionych po swojemu, a przełączniki Windows zostają.
        _nav.SelectedIndex = -1;
        S.Palette = new PaletteSettings { Source = "custom", Color = "#FF123456", Card = "#FF654321", BackgroundTint = 20, Variant = "pastel" };
        Navigate("palette");
        string own = Store.ToJson(S);
        void Click(string tile) => ((RadioButton)_shown.Entries().First(e => e.Title == tile && e.Element is RadioButton).Element).IsChecked = true;
        Is(_fine, "Fine-tune zamknięte mimo własnej karty");
        Click("Ready-made set");
        Is(Store.ToJson(S) == own, "samo zajrzenie do zestawów zmieniło kolory");
        Click("Wine");
        Click("Sakura");
        Is(S.Palette is { Color: "#FFC2476B", Variant: "exact", BackgroundTint: 0 }, "zestaw nie ustawił kolorów");
        Click("Your own color");
        Is(Store.ToJson(S) == own, "powrót z zestawu nie oddał własnych kolorów");
        Click("Wallpaper");
        Is(S.Palette is { Source: "wallpaper", Color: "#FF123456", Card: "#FF654321" }, "tapeta skasowała własne kolory");
        // Wyszukiwarka tylko pokazuje opcje innego źródła; kafel zaznaczony przez nią musi dać się kliknąć.
        Open(new System.Windows.Controls.ListBoxItem { Tag = _index.First(h => h.Title == "Any color") });
        Is(S.Palette.Source == "wallpaper", "wynik wyszukiwania zmienił źródło koloru");
        _shown.Entries().First(e => e.Title == "Your own color").Element.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));
        Is(S.Palette.Source == "custom", "kliknięcie zaznaczonego kafla nie zmieniło źródła koloru");
        // Ostrzeżenie nad suwakiem pojawia się przy pierwszym ruchu; suwak nie może uciec spod kursora.
        S.Palette = new PaletteSettings();
        Navigate("palette");
        Open(new System.Windows.Controls.ListBoxItem { Tag = _index.First(h => h.Title == "Background tint") });
        var tint = _shown.Entries().First(e => e.Title == "Background tint").Element;
        double Top() { UpdateLayout(); return tint.TranslatePoint(new Point(), this).Y; }
        double top = Top();
        ((Panel)((Grid)tint).Children[1]).Children.OfType<Slider>().First().Value = 20;
        Is(Math.Abs(Top() - top) < 1, $"suwak uciekł spod kursora o {Top() - top:0} px");
        foreach (var s in Sets)
        {
            var (card, back) = (Ui.Col(s.Card), Ui.Col(s.Background));
            Is(M3.Contrast(card, Ui.Col(s.Highlight)) >= 3 && M3.Contrast(card, back) >= 1.2 && M3.Contrast(back, Ui.Col(s.Highlight)) >= 1.1,
                $"zestaw {s.Name}: karta–wyróżnienie {M3.Contrast(card, Ui.Col(s.Highlight)):0.0}, karta–tło {M3.Contrast(card, back):0.0}");
        }
        Log.Write(ok ? "Test okna: dobrze" : "Test okna: są błędy");
        return ok;
    }
}
