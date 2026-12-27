using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Wyspa.Core;

/// <summary>Zapis i odczyt plików w %AppData%\Featherdeck oraz powiadamianie procesu wyspy o zmianach.</summary>
public static class Store
{
    /// <summary>Katalog danych. Zmienna FEATHERDECK_DIR pozwala go przenieść – testy nie dotykają wtedy prawdziwych ustawień.</summary>
    public static readonly string Dir = Environment.GetEnvironmentVariable("FEATHERDECK_DIR") is { Length: > 0 } custom
        ? custom
        : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Featherdeck");
    public static string SettingsPath => Path.Combine(Dir, "settings.json");

    /// <summary>Dawne nazwy programu: Atoll, a wcześniej Wyspa. Przenosi pliki, których w nowym folderze nie ma
    /// (to samo robi wyspa w Ruście, `adopt`). Działająca stara wyspa jeszcze ich używa, wtedy czekamy na start nowej.</summary>
    public static void MigrateOldDir()
    {
        if (Suffix != "" || Native.FindWindow(null, "Atoll.Host") != 0) return;
        string app = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        foreach (string old in new[] { "Atoll", "Wyspa" }.Select(n => Path.Combine(app, n)).Where(Directory.Exists))
        {
            try
            {
                Directory.CreateDirectory(Dir);
                foreach (string from in Directory.GetFileSystemEntries(old))
                {
                    string to = Path.Combine(Dir, Path.GetFileName(from));
                    if (!Path.Exists(to)) Directory.Move(from, to); // działa też dla plików
                }
                if (Directory.GetFileSystemEntries(old).Length == 0) Directory.Delete(old);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { Log.Write("Przeniesienie danych: " + ex.Message); }
        }
    }
    public static string BackupPath => Path.Combine(Dir, "backup.json");
    public static string WallpaperDir => Path.Combine(Dir, "tapety");
    public static string LogPath => Path.Combine(Dir, "ustawienia.log");

    /// <summary>Dopisek do nazw globalnych (okno-gospodarz, muteksy), żeby kopia testowa nie kolidowała z działającą wyspą.</summary>
    public static readonly string Suffix = Environment.GetEnvironmentVariable("FEATHERDECK_DIR") is { Length: > 0 } ? ".Test" : "";
    public static readonly string HostTitle = "Featherdeck.Host" + Suffix;
    public const string SettingsTitle = "Featherdeck – ustawienia";
    /// <summary>Tytuł okna ustawień w obu językach (po nim drugie uruchomienie znajduje już otwarte okno).</summary>
    public static readonly string[] SettingsTitles = { SettingsTitle, "Featherdeck – settings" };
    public const string MsgReload = "Featherdeck.Reload";
    public const string MsgCommand = "Featherdeck.Command";
    public const int CmdQuit = 1;
    /// <summary>Skróty czatu i panelu: zwolnij na czas nagrywania, przywróć, podaj zajęte (featherdeck-rs/src/access.rs).</summary>
    public const int CmdHotkeysOff = 8, CmdHotkeysOn = 9, CmdHotkeysStatus = 10;
    /// <summary>Polecenia dostępne jako „Featherdeck.exe --cmd nazwa" (np. pod skrót klawiszowy).</summary>
    public static int CommandId(string name)
    {
        name = name.ToLowerInvariant();
        return name switch
        {
            "quit" => CmdQuit,
            _ => 0,
        };
    }

    static readonly JsonSerializerOptions Json = new()
    {
        WriteIndented = true,
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
        TypeInfoResolver = JsonCtx.Default,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
    };

    public static string ToJson<T>(T value) => JsonSerializer.Serialize(value, typeof(T), Json);
    public static T? FromJson<T>(string json) => (T?)JsonSerializer.Deserialize(json, typeof(T), Json);
    public static T Clone<T>(T value) => FromJson<T>(ToJson(value))!;

    /// <summary>Plik zajęty przez inny program zgłasza wyjątkiem: domyślne w jego miejscu skasowałyby przy najbliższym zapisie wszystko.</summary>
    public static AppSettings LoadSettings()
    {
        var s = Read<AppSettings>(SettingsPath, strict: true) ?? new AppSettings();
        Normalize(s);
        return s;
    }

    /// <summary>Główny przełącznik widżetów zapisany w pliku; null, gdy pliku nie da się odczytać.</summary>
    public static bool? DesktopSwitch() => Read<AppSettings>(SettingsPath)?.Widgets.Desktop;

    /// <summary>Komentarz albo zbędny przecinek w ręcznie edytowanym pliku: okno je przyjmuje, a wyspa odrzuciłaby cały plik, więc zapisujemy go czysto.</summary>
    public static bool MakeStrict()
    {
        try
        {
            if (!File.Exists(SettingsPath)) return false;
            using var _ = JsonDocument.Parse(File.ReadAllText(SettingsPath));
            return false;
        }
        catch (JsonException) { }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return false; }
        if (Read<AppSettings>(SettingsPath) is not { } s) return false;
        Normalize(s);
        SaveSettings(s);
        return true;
    }

    public static void SaveSettings(AppSettings s) => Write(SettingsPath, ToJson(s));

    /// <summary>Pilnuje sensownych zakresów (plik można edytować ręcznie).</summary>
    public static void Normalize(AppSettings s)
    {
        if (s.Language is not ("pl" or "en")) s.Language = "auto";
        s.Widgets.FocusMinutes = Math.Clamp(s.Widgets.FocusMinutes, 1, 180);
        s.Widgets.BreakMinutes = Math.Clamp(s.Widgets.BreakMinutes, 1, 60);
        if (s.Widgets.Side != "left") s.Widgets.Side = "right";
        if (s.Widgets.Size is not ("small" or "large")) s.Widgets.Size = "normal";
        if (s.Widgets.Cards is not ("glass" or "none")) s.Widgets.Cards = "solid";
        if (s.Widgets.ClockStyle != "line") s.Widgets.ClockStyle = "stacked";
        static List<string> Names(List<string> list) => list.Select(ExeName).OfType<string>().Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        s.Hide.Apps = Names(s.Hide.Apps);
        s.Hide.Keep = Names(s.Hide.Keep);
        if (s.Animations is not ("reduced" or "off")) s.Animations = "full";
        if (s.AnimationStyle is not ("snappy" or "bouncy" or "calm")) s.AnimationStyle = "standard";
        if (s.AnimationSpeed is not ("slow" or "fast")) s.AnimationSpeed = "normal";
        if (s.AnimationEntrance is not ("slide" or "fade")) s.AnimationEntrance = "grow";
        if (s.SongProgress is not ("bars" or "dots" or "glow" or "line")) s.SongProgress = "wave";
        if (s.PlayShape is not ("circle" or "square" or "clover")) s.PlayShape = "flower";
        var l = s.Layout;
        if (l.Taskbar is not ("dock" or "top")) l.Taskbar = "windows";
        if (l.DockSide is not ("left" or "right")) l.DockSide = "bottom";
        if (l.Shape is not ("attached" or "islands")) l.Shape = "floating";
        if (l.DockSize is not ("small" or "large")) l.DockSize = "medium";
        if (l.Desktops is not ("numbers" or "none")) l.Desktops = "dots";
        if (l.RunningMark is not ("dot" or "highlight")) l.RunningMark = "line";
        if (l.TopCorners is not ("left" or "right" or "none")) l.TopCorners = "both";
        if (l.IslandRest is not ("hide" or "show")) l.IslandRest = "line";
        if (l.LeftRest is not ("line" or "show")) l.LeftRest = "hide";
        if (l.RightRest is not ("line" or "show")) l.RightRest = "hide";
        if (l.DockAlign is not ("start" or "end")) l.DockAlign = "middle";
        l.IconSpacing = Math.Clamp(l.IconSpacing, 0, 24);
        l.BarOpacity = Math.Clamp(l.BarOpacity, 0, 100);
        if (s.Palette.Source != "custom") s.Palette.Source = "wallpaper";
        if (s.Palette.Variant is not ("pastel" or "mixed" or "gray")) s.Palette.Variant = "exact";
        // Nieczytelny kolor znaczy dla wyspy „automatycznie"; okno pokazywałoby go jako różowy.
        static string Hex(string v) => v.Length is 7 or 9 && v[0] == '#' && v.Skip(1).All(char.IsAsciiHexDigit) ? v : "";
        if (Hex(s.Palette.Color) == "") (s.Palette.Color, s.Palette.Source) = ("#FF9B1436", "wallpaper");
        s.Palette.Card = Hex(s.Palette.Card);
        s.Palette.Highlight = Hex(s.Palette.Highlight);
        s.Palette.Background = Hex(s.Palette.Background);
        s.Palette.SecondAccent = Hex(s.Palette.SecondAccent);
        s.Palette.Clock = Hex(s.Palette.Clock);
        s.Palette.WindowsAccentColor = Hex(s.Palette.WindowsAccentColor);
        s.Palette.LogoBackground = Hex(s.Palette.LogoBackground);
        s.Palette.LogoCard = Hex(s.Palette.LogoCard);
        s.Palette.BackgroundLight = Math.Clamp(s.Palette.BackgroundLight, -100, 100);
        s.Palette.BackgroundTint = Math.Clamp(s.Palette.BackgroundTint, -100, 100);
        s.Chat.Agents = ChatAgents.Normalize(s.Chat.Agents);
        s.Panels.Delay = Math.Clamp(s.Panels.Delay, 0, 2000);
        foreach (var (p, key) in new[] { (s.Panels.Right, "Win+Alt+N"), (s.Panels.Left, "Win+Alt+A") })
            if (p.Key != "") p.Key = Hotkey.Parse(p.Key ?? key)?.ToString() ?? key;
        var edge = s.Panels.Right;
        edge.From = Math.Clamp(edge.From, 0, 95);
        edge.To = Math.Clamp(edge.To, edge.From + 5, 100);
    }

    /// <summary>Sama nazwa pliku programu; null dla śmieci i dla Featherdecka, który nie może schować się przed sobą.</summary>
    public static string? ExeName(string? path)
    {
        string name = Path.GetFileName(path?.Trim() ?? "");
        return name == "" || name.Equals("Featherdeck.exe", StringComparison.OrdinalIgnoreCase) ? null : name;
    }

    static string AppsPath => Path.Combine(Dir, "programy.json");

    /// <summary>Nazwy i ikony programów z listy chowania, żeby było je widać także wtedy, gdy nie działają. Klucz: nazwa pliku
    /// małymi literami, dla ikony (PNG w base64) z dopiskiem „|ikona”. W ustawieniach zostają same nazwy plików.</summary>
    public static Dictionary<string, string> LoadApps() => Read<Dictionary<string, string>>(AppsPath) ?? new();
    public static void SaveApps(Dictionary<string, string> apps) => Write(AppsPath, ToJson(apps));

    static T? Read<T>(string path, bool strict = false) where T : class
    {
        for (int attempt = 0; attempt < 4; attempt++)
        {
            try
            {
                if (!File.Exists(path)) return null;
                return Tolerant<T>(File.ReadAllText(path));
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                if (strict && attempt == 3) throw;
                System.Threading.Thread.Sleep(25);
            }
            catch (Exception ex)
            {
                Log.Write($"Nie udało się odczytać {Path.GetFileName(path)}: {ex.Message}");
                // Najbliższy zapis nadpisze plik domyślnymi, więc zostaje kopia do odzyskania.
                try { File.Copy(path, path + ".uszkodzona", true); }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Log.Write("Kopia uszkodzonego pliku: " + e.Message); }
                return null;
            }
        }
        return null;
    }

    /// <summary>Jak wyspa: zła wartość (plik edytowany ręcznie) wypada sama i zostaje domyślna. Odrzucenie całego pliku
    /// skasowałoby przy najbliższym zapisie wszystkie pozostałe ustawienia.</summary>
    static T? Tolerant<T>(string json) where T : class
    {
        var root = JsonNode.Parse(json, null, new JsonDocumentOptions { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true });
        DropNulls(root);
        while (true)
        {
            try { return (T?)root.Deserialize(typeof(T), Json); }
            catch (JsonException ex)
            {
                string[] keys = (ex.Path ?? "").Split('.')[1..]; // „$.Palette.Card"
                // „$.Chat.Agents[1].Name" przechodzi przez listę.
                static JsonNode? Step(JsonNode? n, string key) => key.Split('[', ']') is [var name, var i, ..]
                    ? int.TryParse(i, out int k) && (n as JsonObject)?[name] is JsonArray a && k < a.Count ? a[k] : null
                    : (n as JsonObject)?[key];
                var parent = keys.SkipLast(1).Aggregate(root, Step);
                if (keys.Length == 0 || parent is not JsonObject o) throw;
                // „$.Hide.Apps[1]": z listy wypada sam zły wpis.
                string[] item = keys[^1].Split('[', ']');
                if (item.Length > 1 && o[item[0]] is JsonArray list && int.TryParse(item[1], out int at)) list.RemoveAt(at);
                else if (!o.Remove(keys[^1])) throw;
                Log.Write($"Zła wartość {ex.Path} w ustawieniach, zostaje domyślna");
            }
        }
    }

    static void DropNulls(JsonNode? node)
    {
        if (node is JsonArray list)
        {
            foreach (var item in list.ToList()) if (item is null) list.Remove(item); else DropNulls(item);
            return;
        }
        if (node is not JsonObject o) return;
        foreach (var (key, value) in o.ToList())
        {
            if (value is null) o.Remove(key);
            else DropNulls(value);
        }
    }

    static void Write(string path, string text)
    {
        try { Replace(path, text); }
        catch (Exception ex) { Log.Write($"Nie udało się zapisać {Path.GetFileName(path)}: {ex.Message}"); }
    }

    /// <summary>Podmienia cały plik naraz, żeby przerwany zapis nie zostawił połowy. Błąd zgłasza wyjątkiem.</summary>
    public static void Replace(string path, string text)
    {
        Directory.CreateDirectory(Dir);
        string tmp = path + ".tmp";
        // Najpierw dane na dysk: po zaniku prądu sama zmiana nazwy zostawiłaby pusty plik.
        using (var f = File.Create(tmp))
        {
            f.Write(System.Text.Encoding.UTF8.GetBytes(text));
            f.Flush(true);
        }
        File.Move(tmp, path, true);
    }

    /// <summary>Wyspa w Ruście.</summary>
    // W gotowej paczce leży w podfolderze, bo obok nie może: Windows nie odróżnia featherdeck.exe od Featherdeck.exe. Inaczej kompilacja z repo.
    public static string IslandExe => new[] { @"island\featherdeck.exe", @"..\featherdeck-rs\target\release\featherdeck.exe" }
        .Select(p => Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, p))).OrderByDescending(File.Exists).First();

    /// <summary>Okno-gospodarz procesu wyspy albo 0, gdy wyspa nie działa.</summary>
    public static nint FindHost() => Native.FindWindow(null, HostTitle);

    public static void NotifyIsland()
    {
        nint host = FindHost();
        if (host != 0) Native.PostMessage(host, Native.RegisterWindowMessage(MsgReload), 0, 0);
        // Bez działającej wyspy nikt nie przeliczyłby palety, więc zmiana koloru nic by nie robiła.
        else if (Suffix == "" && File.Exists(IslandExe))
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(IslandExe, "--palette") { UseShellExecute = false });
    }

    public static void SendCommand(int command)
    {
        nint host = FindHost();
        if (host != 0) Native.PostMessage(host, Native.RegisterWindowMessage(MsgCommand), command, 0);
    }

    /// <summary>Polecenie z odpowiedzią; null, gdy wyspa nie działa albo go nie zna.</summary>
    public static int? AskIsland(int command)
    {
        nint host = FindHost();
        if (host == 0) return null;
        nint ok = Native.SendMessageTimeout(host, Native.RegisterWindowMessage(MsgCommand), command, null, 0x0002 /*SMTO_ABORTIFHUNG*/, 300, out nint answer);
        return ok != 0 && (answer & 0x100) != 0 ? (int)answer & 0xFF : null;
    }
}

public static class Log
{
    static readonly object Gate = new();

    public static void Write(string message)
    {
        try
        {
            lock (Gate)
            {
                Directory.CreateDirectory(Store.Dir);
                var info = new FileInfo(Store.LogPath);
                if (info.Exists && info.Length > 512 * 1024) info.Delete();
                File.AppendAllText(Store.LogPath, $"{DateTime.Now:yyyy-MM-dd HH:mm:ss}  {message}{Environment.NewLine}");
            }
        }
        catch { /* dziennik nie może wywrócić aplikacji */ }
    }
}
