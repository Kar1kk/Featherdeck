using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace Wyspa.Tweaks;

internal enum TweakKind { Toggle, Choice, Slider, Special }

/// <summary>
/// Jedna niezależna poprawka wyglądu Windows. Wartość zawsze czytana jest z systemu (nie z naszych plików),
/// a przed pierwszą zmianą oryginał trafia do kopii – każdą poprawkę da się cofnąć osobno.
/// </summary>
internal sealed class Tweak
{
    public required string Id { get; init; }
    public required string Group { get; init; }
    public required string Title { get; init; }
    public string Desc { get; init; } = "";
    public TweakKind Kind { get; init; } = TweakKind.Toggle;
    public (string Label, string Value)[] Options { get; init; } = Array.Empty<(string, string)>();
    public double Min { get; init; }
    public double Max { get; init; } = 100;
    public double Step { get; init; } = 1;
    public string Unit { get; init; } = "";
    /// <summary>Zmiana jest widoczna dopiero po ponownym uruchomieniu Eksploratora.</summary>
    public bool NeedsExplorer { get; init; }
    public required Func<string> Read { get; init; }
    public required Action<string> Write { get; init; }

    public string Current()
    {
        try { return Read(); }
        catch (Exception ex)
        {
            Log.Write($"Odczyt „{Title}”: {ex.Message}");
            return "";
        }
    }

    /// <summary>Zapisuje wartość; zwraca false, gdy system odmówił.</summary>
    public bool Apply(string value)
    {
        try
        {
            Backup.Remember(Id, Read);
            Write(value);
            return true;
        }
        catch (Exception ex)
        {
            Log.Write($"Zapis „{Title}”: {ex.Message}");
            return false;
        }
    }

    public string Describe(string value)
    {
        if (Kind == TweakKind.Toggle) return Loc.T(value == "1" ? "włączone" : "wyłączone");
        if (Kind == TweakKind.Choice) return Loc.T(Options.FirstOrDefault(o => o.Value == value).Label ?? value);
        if (Kind == TweakKind.Slider) return value + Loc.T(Unit);
        return Loc.T("wartość początkowa");
    }
}

/// <summary>Kopia oryginalnych wartości (%AppData%\Featherdeck\backup.json): identyfikator poprawki → wartość sprzed zmian.</summary>
internal static class Backup
{
    static readonly object Gate = new();
    static Dictionary<string, string>? _data;
    static DateTime _stamp;

    /// <summary>
    /// Kopię zapisują dwa procesy (okno ustawień i wyspa z jej szybkimi przełącznikami), więc przed każdym użyciem
    /// sprawdzamy, czy plik nie zmienił się na dysku – inaczej jeden proces nadpisałby wpisy drugiego.
    /// </summary>
    static Dictionary<string, string> Data
    {
        get
        {
            DateTime stamp = File.Exists(Store.BackupPath) ? File.GetLastWriteTimeUtc(Store.BackupPath) : default;
            if (_data != null && stamp == _stamp) return _data;
            _data = null;
            Dictionary<string, string>? data = null;
            if (stamp != default)
            {
                // Plik zajęty albo niedostępny to wyjątek: pusta kopia skasowałaby przy najbliższym zapisie wszystkie oryginały.
                string text = File.ReadAllText(Store.BackupPath);
                try { data = Store.FromJson<Dictionary<string, string>>(text); }
                catch (System.Text.Json.JsonException ex)
                {
                    File.Move(Store.BackupPath, Store.BackupPath + ".uszkodzona", true);
                    Log.Write("Uszkodzona kopia odłożona do backup.json.uszkodzona: " + ex.Message);
                    stamp = default;
                }
            }
            _stamp = stamp;
            return _data = data ?? new Dictionary<string, string>();
        }
    }

    public static IReadOnlyDictionary<string, string> All
    {
        get
        {
            lock (Gate)
            {
                try { return new Dictionary<string, string>(Data); }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    Log.Write("Kopia: " + ex.Message);
                    return new Dictionary<string, string>();
                }
            }
        }
    }

    /// <summary>Wyjątek, gdy oryginału nie udało się zapisać: wtedy ustawienia nie wolno zmienić.</summary>
    public static void Remember(string id, Func<string> current)
    {
        lock (Gate)
        {
            var data = Data;
            if (data.ContainsKey(id)) return;
            data[id] = current();
            Save(data);
        }
    }

    public static void Forget(string id)
    {
        lock (Gate)
        {
            var data = Data;
            if (data.Remove(id)) Save(data);
        }
    }

    static void Save(Dictionary<string, string> data)
    {
        try
        {
            Store.Replace(Store.BackupPath, Store.ToJson(data));
            _stamp = File.GetLastWriteTimeUtc(Store.BackupPath);
        }
        catch
        {
            _data = null; // w pamięci jest już zmiana, której nie ma na dysku
            throw;
        }
    }

    /// <summary>Przywraca jedną poprawkę do stanu sprzed zmian.</summary>
    public static bool Restore(Tweak tweak)
    {
        if (!All.TryGetValue(tweak.Id, out string? original)) return false;
        try
        {
            tweak.Write(original);
            Forget(tweak.Id);
            return true;
        }
        catch (Exception ex)
        {
            Log.Write($"Przywracanie „{tweak.Title}”: {ex.Message}");
            return false;
        }
    }
}

/// <summary>Rejestr bieżącego użytkownika – nic tu nie wymaga uprawnień administratora.</summary>
internal static class Reg
{
    public static int Int(string path, string name, int fallback)
    {
        using var key = Registry.CurrentUser.OpenSubKey(path);
        return key?.GetValue(name) is int v ? v : fallback;
    }

    public static string Str(string path, string name, string fallback)
    {
        using var key = Registry.CurrentUser.OpenSubKey(path);
        return key?.GetValue(name)?.ToString() ?? fallback;
    }

    public static byte[]? Bytes(string path, string name)
    {
        using var key = Registry.CurrentUser.OpenSubKey(path);
        return key?.GetValue(name) as byte[];
    }

    public static void Set(string path, string name, object value, RegistryValueKind kind)
    {
        using var key = Registry.CurrentUser.CreateSubKey(path, true);
        key.SetValue(name, value, kind);
    }

    public static void SetInt(string path, string name, int value) => Set(path, name, value, RegistryValueKind.DWord);

    public static void Delete(string path, string name)
    {
        using var key = Registry.CurrentUser.OpenSubKey(path, true);
        key?.DeleteValue(name, false);
    }
}

/// <summary>Czynności na powłoce: restart Eksploratora, odświeżenie widoków, autostart.</summary>
internal static class Shell
{
    const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    /// <summary>Tu Menedżer zadań i Ustawienia Windows zapisują wyłączenie wpisu z Run (nieparzysty pierwszy bajt).</summary>
    const string ApprovedKey = @"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    static readonly string RunName = "Featherdeck" + Store.Suffix;

    public static void RefreshExplorerViews() => Native.SHChangeNotify(0x08000000 /*SHCNE_ASSOCCHANGED*/, 0, 0, 0);

    public static void RestartExplorer()
    {
        foreach (var p in System.Diagnostics.Process.GetProcessesByName("explorer"))
        {
            try { p.Kill(); } catch { /* proces innego użytkownika */ }
            p.Dispose();
        }
        // Windows zwykle sam wznawia powłokę; jeśli nie – uruchamiamy ją ręcznie
        System.Threading.Thread.Sleep(2200);
        if (System.Diagnostics.Process.GetProcessesByName("explorer").Length == 0)
            System.Diagnostics.Process.Start("explorer.exe");
    }

    public static bool Autostart
    {
        // Wpis do nieistniejącego pliku (przeniesiony folder) nic nie uruchomi, więc znaczy „wyłączone”.
        get => File.Exists(Reg.Str(RunKey, RunName, "").Trim('"')) && !(Reg.Bytes(ApprovedKey, RunName) is { Length: > 0 } b && (b[0] & 1) == 1);
        set
        {
            if (value && Environment.ProcessPath is string exe)
            {
                Reg.Set(RunKey, RunName, $"\"{exe}\"", RegistryValueKind.String);
                Reg.Delete(ApprovedKey, RunName);
            }
            else Reg.Delete(RunKey, RunName);
        }
    }

    /// <summary>Widok pulpitu (okno z ikonami) – siedzi w Progman albo w jednym z okien WorkerW.</summary>
    static nint DesktopView()
    {
        nint view = Native.FindWindowEx(Native.FindWindow("Progman", null), 0, "SHELLDLL_DefView", null);
        nint worker = 0;
        while (view == 0 && (worker = Native.FindWindowEx(0, worker, "WorkerW", null)) != 0)
            view = Native.FindWindowEx(worker, 0, "SHELLDLL_DefView", null);
        return view;
    }

    /// <summary>Stan opcji „Pokaż ikony pulpitu" z menu kontekstowego pulpitu.</summary>
    public static bool DesktopIconsVisible => Reg.Int(@"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "HideIcons", 0) == 0;

    /// <summary>To samo, co „Widok → Pokaż ikony pulpitu": Eksplorator sam chowa ikony i zapamiętuje wybór.</summary>
    public static void ToggleDesktopIcons()
    {
        nint view = DesktopView();
        if (view != 0) Native.PostMessage(view, Native.WM_COMMAND, 0x7402, 0);
    }

    public static bool TaskbarAutoHide
    {
        get
        {
            var data = new Native.APPBARDATA { cbSize = Marshal.SizeOf<Native.APPBARDATA>() };
            return ((long)Native.SHAppBarMessage(Native.ABM_GETSTATE, ref data) & 1) != 0;
        }
        set
        {
            var data = new Native.APPBARDATA
            {
                cbSize = Marshal.SizeOf<Native.APPBARDATA>(),
                hWnd = Native.FindWindow("Shell_TrayWnd", null),
                lParam = value ? 1 : 2, // ABS_AUTOHIDE albo ABS_ALWAYSONTOP
            };
            Native.SHAppBarMessage(Native.ABM_SETSTATE, ref data);
        }
    }
}
