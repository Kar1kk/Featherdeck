using System.Windows.Input;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>Test okna na prawdziwych stronach: „Featherdeck.exe --settings --check” z własnym FEATHERDECK_DIR. Niczego w Windows nie zmienia.</summary>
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
        if (Store.Suffix == "") { Log.Write("Test okna wymaga FEATHERDECK_DIR, bo zmienia ustawienia"); return false; }
        bool ok = true;
        void Is(bool good, string what) { if (!good) { ok = false; Log.Write("TEST ŹLE: " + what); } }
        string Files() => string.Join("|", new[] { Store.SettingsPath, Store.BackupPath }.Select(f => File.Exists(f) ? File.ReadAllText(f) : "-"));

        // Nowy użytkownik: Windows bez zmian, a pogoda bez miejsca, więc nic nie jest wysyłane.
        Is(new AppSettings() is { Layout: { Taskbar: "windows", IslandRest: "line", LeftRest: "hide", RightRest: "hide" }, Palette: { WindowsAccent: false, WindowBorders: false }, Widgets: { WeatherCity: "", WeatherLat: 0, WeatherLon: 0 } }, "zmienione ustawienia domyślne");

        SetLanguage("en"); // sprawdzenia niżej pytają o angielskie nazwy; oba języki są na końcu
        _saveTimer.Stop();
        await CheckChat(Is);
        S.Chat.Agents = ChatAgents.Defaults(); // wyniki wyszukiwania niżej zależą od rodzaju pierwszego agenta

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
                     ("dock", "Dock & tray"), ("chat", "Chat"), ("api key", "Add an agent"), ("pastel", "Pastel"), ("REDUCED", "Reduced"), ("weather", "Weather"), ("wine", "Wine"),
                     ("rozszerzenia plikow", "Show file extensions"), ("plików ROZSZERZENIA", "Show file extensions"), ("tapeta", "Wallpaper"),
                     ("alt+tab", "Alt+Tab outline and Windows accent"), ("12:30", null), ("qwerty", null), ("  ", null),
                 })
            Is(Hit.Find(_index, query).FirstOrDefault()?.Title == first, $"„{query}” daje „{Hit.Find(_index, query).FirstOrDefault()?.Title}”");

        Is(new SettingsWindow(new AppSettings()).Build("island").Entries().Count > 8, "strona Island jest niepełna");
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
        // Strona czatu: dodany agent, jego pola i klucz.
        S.Chat.Agents = ChatAgents.Defaults();
        S.Chat.Agents.Add(new() { Id = "proba", Name = "Próba", Kind = "openai", Url = "https://api.example.com/v1" });
        _agent = "proba";
        Navigate("chat");
        UpdateLayout(); // pole w liście modeli powstaje dopiero z szablonu
        T Box<T>(string title) where T : FrameworkElement => (T)Inside(_shown.Entries().First(e => e.Title == title && e.Section == "Selected agent").Control!).First(e => e is T);
        static IEnumerable<DependencyObject> Inside(DependencyObject at) => LogicalTreeHelper.GetChildren(at).OfType<DependencyObject>().SelectMany(Inside).Prepend(at);
        Box<TextBox>("Name").Text = "Inna";
        Box<ComboBox>("Model").Text = "model-1";
        Is(S.Chat.Agents[2] is { Name: "Inna", Model: "model-1" } && _saveTimer.IsEnabled, "pola agenta nie trafiają do ustawień");
        Is(_shown.Entries().Any(e => e.Element is Grid g && Line(g, 0).Text == "Inna"), "lista agentów pokazuje starą nazwę");
        Box<PasswordBox>("API key").Password = "tajny-klucz-123";
        Box<Button>("API key").RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));
        Is(ChatKeys.Read("proba", "https://api.example.com:443") == "tajny-klucz-123" && Box<PasswordBox>("API key").Password == "", "klucz nie został zapisany");
        Store.SaveSettings(S);
        Is(!Directory.GetFiles(Store.Dir).Any(f => File.ReadAllText(f).Contains("tajny-klucz-123")), "klucz trafił do pliku");
        foreach (string url in new[] { "https://example.com/v1?key=tajny-klucz-123", "https://user:tajny-klucz-123@example.com/v1" })
        {
            Box<TextBox>("Server address").Text = url;
            Store.SaveSettings(S);
            Is(!File.ReadAllText(Store.SettingsPath).Contains("tajny-klucz-123"), "klucz wklejony w adresie trafił do pliku: " + url);
            Is(Line((Grid)_shown.Entries().First(e => e.Title == "Server address").Element, 1).Text.Contains("can't contain"), "brak powodu odrzucenia adresu: " + url);
        }
        Box<TextBox>("Server address").Text = "https://example.net/v1";
        Is(Line((Grid)_shown.Entries().First(e => e.Title == "API key").Element, 1).Text.StartsWith("No key"), "klucz przeszedł na inny serwer");
        ChatKeys.Delete("proba");
        Is(ChatKeys.Read("proba", "https://api.example.com:443") == null, "klucz nie został usunięty");

        await CheckLanguages(Is);

        Log.Write(ok ? "Test okna: dobrze" : "Test okna: są błędy");
        return ok;
    }

    /// <summary>Ustawienie „Language”, przełączenie otwartego okna i każda strona w obu językach: napis, który w obu jest taki sam, nie ma tłumaczenia.</summary>
    async Task CheckLanguages(Action<bool, string> Is)
    {
        foreach (var (json, want) in new[]
                 {
                     ("{}", "auto"), ("""{"Language":"pl"}""", "pl"), ("""{"Language":"en"}""", "en"), ("""{"Language":"auto"}""", "auto"),
                     ("""{"Language":"PL"}""", "auto"), ("""{"Language":"de"}""", "auto"), ("""{"Language":5}""", "auto"), ("""{"Language":null}""", "auto"),
                 })
        {
            File.WriteAllText(Store.SettingsPath, json);
            Is(Store.LoadSettings().Language == want, $"z {json} wychodzi „{Store.LoadSettings().Language}”");
        }
        Loc.Set("auto");
        bool system = Loc.English;
        foreach (string? other in new[] { null, "", "de" }) { Loc.Set(other); Is(Loc.English == system, $"„{other}” to nie to samo co auto"); }
        Loc.Set("pl");
        Is(!Loc.English, "pl daje angielski");
        Is(ChatAgents.Server("x", out string address) == null && address.StartsWith("Wpisz"), "błąd adresu nie po polsku");
        Is(new Hotkey(ModifierKeys.None, 'A').Problem?.StartsWith("Przytrzymaj") == true, "błąd skrótu nie po polsku");
        Loc.Set("en");
        Is(Loc.English, "en daje polski");
        static string Holes(string s) => string.Join("", System.Text.RegularExpressions.Regex.Matches(s, @"\{\d[^}]*\}").Select(m => m.Value).Distinct().Order());
        foreach (var (from, to) in LocPl.Map.Concat(LocEn.Map)) Is(Holes(from) == Holes(to), "inne miejsca {0} w tłumaczeniu: " + from);

        // Przełączenie w otwartym oknie, tak jak z listy.
        async Task Pick(string language)
        {
            _language.SelectedItem = _language.Items.OfType<ComboBoxItem>().First(i => i.Tag as string == language);
            await Dispatcher.Yield(DispatcherPriority.Background);
        }
        Navigate("island");
        _page = "island";
        await Pick("pl");
        Is(S.Language == "pl" && Title == Store.SettingsTitle && _title.Text == "Wyspa" && _saveTimer.IsEnabled, $"po przełączeniu na polski: „{Title}”, „{_title.Text}”");
        await RefreshIndex();
        foreach (var (query, first) in new[] { ("kolory", "Kolory"), ("colors", "Kolory"), ("cienka kreska", "Cienka kreska"), ("thin line", "Cienka kreska"), ("pogoda", "Pogoda"), ("tapeta", "Tapeta") })
            Is(Hit.Find(_index, query).FirstOrDefault()?.Title == first, $"po polsku „{query}” daje „{Hit.Find(_index, query).FirstOrDefault()?.Title}”");
        foreach (var same in _index.GroupBy(h => (h.Page, h.Title, h.Section)).Where(g => g.Count() > 1))
            Is(false, $"po polsku dwa razy ta sama nazwa: {same.First().Where} › {same.First().Title}");
        await Pick("en");
        Is(S.Language == "en" && Title == Store.SettingsTitles[1] && _title.Text == "Island", $"po przełączeniu na angielski: „{Title}”, „{_title.Text}”");

        // Strony z jak największą liczbą wierszy: trzeci agent, program na liście, zmienione ustawienia Windows.
        var defaults = ChatAgents.Defaults();
        defaults.Add(new() { Id = "proba", Name = "Próba", Kind = "openai", Url = "https://api.example.com/v1" });
        Motion.S = S = new AppSettings { Language = "en" };
        S.Chat.Agents = defaults;
        S.Hide.Apps.Add("explorer.exe");
        File.WriteAllText(Store.BackupPath, """{"apps-theme":"1","taskbar-search":"2","fx-menu-delay":"400","accent":"x","wallpaper":"x"}""");
        var alike = new HashSet<string>
        {
            "Featherdeck", "Windows", "WINDOWS", "Polski", "English", "Język / Language", "Ctrl+F", "Logo", "Model", "Magenta", "Noir", "Sakura", "Matcha",
            "Ollama", "Claude", "Claude Code", "OpenAI", "OpenRouter", "Google Gemini", "Gemma", "Próba", "explorer", "explorer.exe", "Win+Alt+N", "Win+Alt+A",
            Store.Dir, Tweaks.Wallpaper.CurrentPath(),
        };
        var states = _nav.Items.OfType<ListBoxItem>().Select(i => i.Tag).OfType<string>().SelectMany(id => id == "chat" ? defaults.Select(a => (id, a.Id)) : new[] { (id, "") }).ToList();
        var seen = new Dictionary<(string, string), HashSet<string>>();
        foreach (string language in new[] { "en", "pl" })
        {
            SetLanguage(language);
            foreach (var (id, agent) in states)
            {
                (_agent, _page) = (agent, id);
                Navigate(id);
                var texts = Shown((DependencyObject)Content).Where(t => t.Any(char.IsLetter) && !t.StartsWith('#') && !alike.Contains(t)
                    && !System.Text.RegularExpressions.Regex.IsMatch(t, @"^(\d+ (px|ms|min)|DISPLAY\d+ .*)$")).ToHashSet(); // jednostki i nazwy monitorów
                Is(texts.Count > 10, $"prawie pusta strona {id}");
                if (language == "en") seen[(id, agent)] = texts;
                else foreach (string t in texts.Intersect(seen[(id, agent)])) Is(false, $"bez tłumaczenia, strona {id}: „{t}”");
            }
        }
        foreach (var (label, _) in AgentPresets)
            Is(alike.Contains(label) || Loc.T(label) != label, "bez tłumaczenia w menu agentów: " + label);
        // Nazwy od użytkownika i programów zostają, choć są też kluczami słownika: na stronie i w wyszukiwarce.
        S.Chat.Agents[2].Name = "Chat";
        S.Hide.Apps.Add("Clock.exe");
        foreach (var (id, name) in new[] { ("chat", "Chat"), ("hide", "Clock") })
        {
            _page = id;
            Navigate(id);
            Is(_shown.Entries().Any(e => e.Title == name && e.Element is Grid g && Line(g, 0).Text == name), "przetłumaczona nazwa własna: " + name);
            await RefreshIndex();
            _search.Text = name;
            Is(_hits.Items.OfType<ListBoxItem>().Any(i => ((TextBlock)((StackPanel)i.Content).Children[0]).Text == name), "przetłumaczona nazwa w wynikach: " + name);
            _search.Clear();
        }
        _saveTimer.Stop();
        File.Delete(Store.BackupPath);

        // Uszkodzone ustawienia zostawiają kopię, a zbędny przecinek znika, bo wyspa by go nie przyjęła.
        string saved = File.ReadAllText(Store.SettingsPath);
        File.WriteAllText(Store.SettingsPath, "{\"Language\":");
        Is(Store.DesktopSwitch() == null && !Store.MakeStrict() && File.ReadAllText(Store.SettingsPath + ".uszkodzona") == "{\"Language\":", "uszkodzone ustawienia bez kopii");
        File.Delete(Store.SettingsPath + ".uszkodzona");
        File.WriteAllText(Store.SettingsPath, "{\"SongProgress\":\"dots\",}");
        Is(Store.MakeStrict() && !Store.MakeStrict() && Store.LoadSettings().SongProgress == "dots", "zbędny przecinek w ustawieniach");
        File.WriteAllText(Store.SettingsPath, saved);

        // Plik zajęty przez inny program to nie brak ustawień: domyślne nadpisałyby go przy najbliższym zapisie.
        bool refused = false;
        using (File.Open(Store.SettingsPath, FileMode.Open, FileAccess.Read, FileShare.None))
        {
            try { Store.LoadSettings(); } catch (IOException) { refused = true; }
            Is(refused && Store.DesktopSwitch() == null, "zajęte ustawienia odczytane jako domyślne");
        }
        Is(File.ReadAllText(Store.SettingsPath) == saved && !File.Exists(Store.SettingsPath + ".uszkodzona"), "zajęte ustawienia uznane za uszkodzone");

        // Kopia ustawień Windows: bez zapisanego oryginału nie ma zmiany, a uszkodzony plik zostaje na dysku.
        string value = "1";
        var tweak = new Tweaks.Tweak { Id = "proba", Group = "", Title = "Próba", Read = () => value, Write = v => value = v };
        Directory.CreateDirectory(Store.BackupPath + ".tmp"); // blokuje zapis
        Is(!tweak.Apply("0") && value == "1", "ustawienie zmienione mimo nieudanej kopii");
        Is(!tweak.Apply("0") && value == "1", "druga próba uznała niezapisaną kopię za zapisaną");
        Directory.Delete(Store.BackupPath + ".tmp");
        Is(tweak.Apply("0") && value == "0" && Tweaks.Backup.Restore(tweak) && value == "1", "ustawienie nie wróciło z kopii");
        File.WriteAllText(Store.BackupPath, "{\"accent\":");
        Is(tweak.Apply("0") && File.ReadAllText(Store.BackupPath + ".uszkodzona") == "{\"accent\":", "uszkodzona kopia nadpisana");
        File.Delete(Store.BackupPath);
        File.Delete(Store.BackupPath + ".uszkodzona");

        static IEnumerable<string> Shown(DependencyObject at)
        {
            if (at is TextBlock block) yield return block.Text;
            if (at is FrameworkElement el)
            {
                if (el.ToolTip is string tip) yield return tip;
                yield return System.Windows.Automation.AutomationProperties.GetName(el);
                yield return System.Windows.Automation.AutomationProperties.GetHelpText(el);
                if (el is TextBox { Tag: string hint }) yield return hint;
                if (el is ContentControl { Content: string content }) yield return content;
            }
            foreach (var child in LogicalTreeHelper.GetChildren(at).OfType<DependencyObject>())
                foreach (string t in Shown(child)) yield return t;
        }
    }

    /// <summary>Te same dane i wyniki co w testach featherdeck-rs/src/chat/agent.rs. Sieć: tylko serwer udawany na tym komputerze.</summary>
    static async Task CheckChat(Action<bool, string> Is)
    {
        static string Show(IEnumerable<ChatAgent> list) => string.Join(";", list.Select(a => $"{a.Id},{a.Name},{a.Kind},{a.Model},{a.Url}"));
        List<ChatAgent> Load(string chat)
        {
            File.WriteAllText(Store.SettingsPath, $$"""{"Animations":"off","Chat":{{chat}}}""");
            var s = Store.LoadSettings();
            Is(s.Animations == "off", "zły agent skasował resztę ustawień: " + chat);
            return s.Chat.Agents;
        }
        string saved = File.Exists(Store.SettingsPath) ? File.ReadAllText(Store.SettingsPath) : "";
        string first = "gemma,Gemma,ollama,gemma4:12b,;claude,Claude,claude,haiku,";
        foreach (string json in new[] { "{}", """{"Agents":[]}""", """{"Agents":"x"}""", """{"Agents":[1,null,"a",{},{"Kind":"inny"}]}""", "7", "null" })
            Is(Show(Load(json)) == first, "domyślni agenci dla " + json);
        string got = Show(Load("""
            {"Agents":[
            {"Id":"a b","Kind":"openai","Name":"  ","Model":" m1 ","Url":" https://api.example.com/v1/chat/completions/ ","Prompt":7},
            {"Id":"x","Kind":"ollama","Name":5},
            {"Id":"x","Kind":"claude","Name":"Ąę","Model":null,"Extra":1},
            {"Id":"y","Kind":"OLLAMA"}]}
            """));
        Is(got == "agent-1,m1,openai,m1,https://api.example.com/v1;x,Ollama,ollama,,;agent-3,Ąę,claude,,", "agenci ze złymi wartościami: " + got);
        Is(Load("""{"Agents":[{"Id":"x","Kind":"openai","Url":"https://example.com/v1?key=x"}]}""")[0].Url == "", "klucz w adresie z pliku zostaje na następny zapis");
        if (saved == "") File.Delete(Store.SettingsPath); else File.WriteAllText(Store.SettingsPath, saved);

        foreach (var (url, here, near) in new[]
                 {
                     ("https://api.openai.com/v1", false, false), ("https://openrouter.ai/api/v1/", false, false), ("http://127.0.0.1:1234/v1", true, true),
                     ("http://localhost:8080", true, true), ("http://192.168.1.5:11434/v1", false, true), ("http://10.0.0.2/v1", false, true),
                     ("http://[::1]:8080/v1", true, true), ("http://[fd00::5]/v1", false, true), ("https://192.168.1.5/v1", false, true),
                 })
            Is(ChatAgents.Server(url, out _) is { } s && s.Here == here && s.Near == near, "adres " + url);
        foreach (string url in new[]
                 {
                     "", "x", "ftp://127.0.0.1/", "file:///c:/x", "http://example.com/v1", "http://8.8.8.8/v1", "http://127.0.0.1.example.com/v1", "http://192.168.1.5.example.com",
                     "http://172.32.0.1/v1", "http://[2001:db8::1]/v1", "https://user:pass@example.com/v1", "https://example.com/v1?key=x", "https://example.com/v1#x", "http://nas/v1",
                 })
            Is(ChatAgents.Server(url, out string error) == null && error != "", "adres powinien odpaść: " + url);
        Is(ChatAgents.Server("https://api.example.com/v1/chat/completions", out _)?.Origin == "https://api.example.com:443", "właściciel klucza");
        Is(!ChatKeys.Save("proba", "x", "a\r\nX: y") && !ChatKeys.Save("proba", "x", "ą") && !ChatKeys.Save("proba", "x", ""), "klucz z niedozwolonymi znakami");

        const string key = "tajny-klucz-123";
        using var server = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0);
        server.Start();
        var to = ChatAgents.Server($"http://{server.LocalEndpoint}/v1", out _)!;
        foreach (var (answer, withKey, good, says) in new[]
                 {
                     ("200 OK|{\"choices\":[]}", true, true, "answered"), ("200 OK|<html>", true, false, "/v1"), ("401 No|{}", true, false, "rejected"), ("401 No|{}", false, false, "needs an API key"),
                     ("400 Bad|{\"error\":\"" + new string('x', 290) + key + "\"}", true, false, "x•••"),
                     ("400 Bad|[{\"error\":{\"message\":\"zły " + key + "\"}}]", true, false, "zły •••"), ("302 Found|", true, false, "302"), ("404 No|x", true, false, "address or model"),
                 })
        {
            var asked = Answer(answer.Split('|'));
            var (ok, text) = await ChatAgents.CheckServer(to, "m1", withKey ? key : null);
            string request = await asked;
            Is(ok == good && text.Contains(says) && !text.Contains(key), $"sprawdzanie serwera, {answer}: {text}");
            Is(request.StartsWith("POST /v1/chat/completions ") && request.Contains("Authorization: Bearer " + key) == withKey, "zapytanie próbne: " + request.Replace(key, "•••"));
        }
        server.Stop();
        Is((await ChatAgents.CheckServer(to, "m1", key)) is { Ok: false } off && off.Text.Contains("Can't connect"), "wyłączony serwer");

        async Task<string> Answer(string[] a)
        {
            using var client = await server.AcceptTcpClientAsync();
            var net = client.GetStream();
            var buffer = new byte[8192];
            string request = "";
            while (!request.EndsWith('}')) request += System.Text.Encoding.UTF8.GetString(buffer, 0, await net.ReadAsync(buffer));
            var body = System.Text.Encoding.UTF8.GetBytes(a[1]);
            await net.WriteAsync(System.Text.Encoding.UTF8.GetBytes($"HTTP/1.1 {a[0]}\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: {body.Length}\r\nConnection: close\r\n\r\n"));
            await net.WriteAsync(body);
            return request;
        }
    }
}
