namespace Wyspa;

/// <summary>
/// Jeden plik wykonywalny, dwa tryby:
///   Featherdeck.exe             – lekki proces wyspy działający w tle,
///   Featherdeck.exe --settings  – okno ustawień w osobnym procesie (po zamknięciu zwalnia całą pamięć).
/// </summary>
internal static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        try
        {
            Store.MigrateOldDir();
            int cmd = Array.IndexOf(args, "--cmd");
            if (cmd >= 0 && cmd + 1 < args.Length)
            {
                int id = Store.CommandId(args[cmd + 1]);
                if (id == 0 || Store.FindHost() == 0) return 2;
                Store.SendCommand(id);
                return 0;
            }
            if (args.Contains("--settings"))
            {
                string? Arg(string name) => Array.IndexOf(args, name) is >= 0 and int i && i + 1 < args.Length ? args[i + 1] : null;
                return SettingsUi.SettingsApp.Run(Arg("--page") ?? "palette", Arg("--shot"), Arg("--search"), Arg("--size"), args.Contains("--open"), args.Contains("--check"));
            }
            // Wyspa już działa: menu Start otwiera ustawienia. Robi to ten proces, bo tylko on ma od Windows prawo do fokusu.
            return Store.FindHost() != 0 ? SettingsUi.SettingsApp.Run("palette") : RunIsland();
        }
        catch (Exception ex)
        {
            Log.Write("Błąd krytyczny: " + ex);
            return 1;
        }
    }

    /// <summary>Sama wyspa jest teraz w Ruście (featherdeck-rs); Featherdeck.exe bez argumentów tylko ją uruchamia,
    /// więc skrót w Menu Start, autostart i przycisk „Uruchom” w ustawieniach działają jak dawniej.</summary>
    static int RunIsland()
    {
        string exe = Store.IslandExe;
        if (!File.Exists(exe))
        {
            Log.Write("Brak wyspy w Ruście: " + exe);
            return 1;
        }
        System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(exe) { UseShellExecute = false });
        return 0;
    }
}
