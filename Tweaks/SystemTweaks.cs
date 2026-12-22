using System.Globalization;
using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace Wyspa.Tweaks;

/// <summary>Katalog poprawek wyglądu Windows. Każda jest niezależna od pozostałych.</summary>
internal static class SystemTweaks
{
    const string Personalize = @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const string Dwm = @"Software\Microsoft\Windows\DWM";
    const string Advanced = @"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    const string Search = @"Software\Microsoft\Windows\CurrentVersion\Search";
    const string ClassicMenuKey = @"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";
    const uint Persist = Native.SPIF_UPDATEINIFILE | Native.SPIF_SENDCHANGE;

    public const string Colors = "colors", Taskbar = "taskbar", Explorer = "explorer", Effects = "effects", Special = "special";

    static readonly (string, string)[] LightDark = { ("Jasny", "1"), ("Ciemny", "0") };

    public static readonly IReadOnlyList<Tweak> All = Build();

    public static Tweak Get(string id) => All.First(t => t.Id == id);
    public static IEnumerable<Tweak> InGroup(string group) => All.Where(t => t.Group == group);

    static List<Tweak> Build() => new()
    {
        // ---------------------------------------------------------------- kolory i tryb
        RegChoice("apps-theme", Colors, "Tryb aplikacji", "Jasne lub ciemne okna aplikacji, Eksploratora i ustawień.",
            Personalize, "AppsUseLightTheme", LightDark, 1, "ImmersiveColorSet"),
        RegChoice("system-theme", Colors, "Tryb systemu", "Kolor paska zadań, menu Start i centrum powiadomień.",
            Personalize, "SystemUsesLightTheme", LightDark, 1, "ImmersiveColorSet"),
        RegToggle("transparency", Colors, "Efekty przezroczystości", "Półprzezroczyste tła paska zadań, menu i okien (Mica, akryl).",
            Personalize, "EnableTransparency", 1, 0, 1, "ImmersiveColorSet"),
        RegToggle("accent-taskbar", Colors, "Akcent na pasku zadań i w menu Start", "Działa tylko w ciemnym trybie systemu.",
            Personalize, "ColorPrevalence", 1, 0, 0, "ImmersiveColorSet"),
        RegToggle("accent-titlebars", Colors, "Akcent na paskach tytułu i obramowaniach okien", "",
            Dwm, "ColorPrevalence", 1, 0, 0, "ImmersiveColorSet"),
        new Tweak
        {
            Id = "accent", Group = Special, Title = "Kolor akcentu", Kind = TweakKind.Special,
            Read = Accent.Snapshot, Write = Accent.Write,
        },

        // ---------------------------------------------------------------- pasek zadań
        RegChoice("taskbar-align", Taskbar, "Wyrównanie ikon", "", Advanced, "TaskbarAl",
            new[] { ("Do lewej", "0"), ("Na środku", "1") }, 1, "TraySettings"),
        RegChoice("taskbar-search", Taskbar, "Wyszukiwanie", "", Search, "SearchboxTaskbarMode",
            new[] { ("Ukryte", "0"), ("Sama ikona", "1"), ("Pole wyszukiwania", "2"), ("Ikona z etykietą", "3") }, 2, "TraySettings"),
        RegToggle("taskbar-taskview", Taskbar, "Przycisk Widok zadań", "", Advanced, "ShowTaskViewButton", 1, 0, 1, "TraySettings"),
        RegChoice("taskbar-combine", Taskbar, "Łączenie przycisków i ukrywanie etykiet", "", Advanced, "TaskbarGlomLevel",
            new[] { ("Zawsze", "0"), ("Gdy pasek jest pełny", "1"), ("Nigdy", "2") }, 0, "TraySettings"),
        RegToggle("taskbar-seconds", Taskbar, "Sekundy w zegarze systemowym", "Zegar w zasobniku odświeża się wtedy co sekundę.",
            Advanced, "ShowSecondsInSystemClock", 1, 0, 0, "TraySettings"),
        RegToggle("taskbar-animations", Taskbar, "Animacje na pasku zadań", "", Advanced, "TaskbarAnimations", 1, 0, 1, "TraySettings"),
        new Tweak
        {
            Id = "taskbar-autohide", Group = Taskbar, Title = "Automatyczne ukrywanie paska zadań",
            Desc = "Pasek chowa się i wysuwa po najechaniu na krawędź ekranu.",
            Read = () => Shell.TaskbarAutoHide ? "1" : "0",
            Write = v => Shell.TaskbarAutoHide = v == "1",
        },

        // ---------------------------------------------------------------- Eksplorator i pulpit
        new Tweak
        {
            Id = "classic-menu", Group = Explorer, Title = "Klasyczne menu kontekstowe",
            Desc = "Pełne menu prawego przycisku myszy od razu, bez „Pokaż więcej opcji”.", NeedsExplorer = true,
            Read = () =>
            {
                using var key = Registry.CurrentUser.OpenSubKey(ClassicMenuKey + @"\InprocServer32");
                return key != null ? "1" : "0";
            },
            Write = v =>
            {
                if (v == "1") Reg.Set(ClassicMenuKey + @"\InprocServer32", "", "", RegistryValueKind.String);
                else Registry.CurrentUser.DeleteSubKeyTree(ClassicMenuKey, false);
            },
        },
        RegToggle("file-ext", Explorer, "Pokazuj rozszerzenia plików", "", Advanced, "HideFileExt", 0, 1, 1, null, refresh: true),
        RegToggle("hidden-files", Explorer, "Pokazuj ukryte pliki i foldery", "", Advanced, "Hidden", 1, 2, 2, null, refresh: true),
        RegToggle("compact-mode", Explorer, "Widok kompaktowy", "Mniejsze odstępy między plikami w Eksploratorze.",
            Advanced, "UseCompactMode", 1, 0, 0, null, refresh: true),
        RegToggle("check-boxes", Explorer, "Pola wyboru przy elementach", "", Advanced, "AutoCheckSelect", 1, 0, 0, null, refresh: true),
        RegChoice("launch-to", Explorer, "Eksplorator otwiera", "", Advanced, "LaunchTo",
            new[] { ("Ten komputer", "1"), ("Strona główna", "2"), ("Pobrane", "3") }, 2, null),
        RegToggle("icon-shadows", Explorer, "Cienie pod podpisami ikon pulpitu", "", Advanced, "ListviewShadow", 1, 0, 1, null, refresh: true),

        // ---------------------------------------------------------------- efekty i animacje
        new Tweak
        {
            Id = "fx-window-anim", Group = Effects, Title = "Animacja minimalizowania i maksymalizowania okien",
            Read = () =>
            {
                var info = new Native.ANIMATIONINFO { cbSize = (uint)Marshal.SizeOf<Native.ANIMATIONINFO>() };
                Native.SpiAnimation(0x0048, info.cbSize, ref info, 0);
                return info.iMinAnimate != 0 ? "1" : "0";
            },
            Write = v =>
            {
                var info = new Native.ANIMATIONINFO { cbSize = (uint)Marshal.SizeOf<Native.ANIMATIONINFO>(), iMinAnimate = v == "1" ? 1 : 0 };
                Must(Native.SpiAnimation(0x0049, info.cbSize, ref info, Persist));
            },
        },
        Spi("fx-client-anim", "Animacje kontrolek i elementów w oknach", "Płynne przejścia przycisków, list i paneli.", 0x1042, 0x1043),
        Spi("fx-menu-anim", "Animowane otwieranie menu", "", 0x1002, 0x1003),
        Spi("fx-combo-anim", "Animowane listy rozwijane", "", 0x1004, 0x1005),
        Spi("fx-tooltip-anim", "Animowane etykietki narzędzi", "", 0x1016, 0x1017),
        Spi("fx-selection-fade", "Zanikanie zaznaczonej pozycji menu", "", 0x1014, 0x1015),
        Spi("fx-smooth-scroll", "Płynne przewijanie list", "", 0x1006, 0x1007),
        Spi("fx-drop-shadow", "Cienie pod oknami", "", 0x1024, 0x1025),
        Spi("fx-cursor-shadow", "Cień pod wskaźnikiem myszy", "", 0x101A, 0x101B),
        Spi("fx-drag-full", "Pokazuj zawartość okna podczas przeciągania", "", 0x0026, 0x0025, viaParam: true),
        Spi("fx-font-smoothing", "Wygładzanie krawędzi czcionek", "", 0x004A, 0x004B, viaParam: true),
        new Tweak
        {
            Id = "fx-menu-delay", Group = Effects, Title = "Opóźnienie otwierania podmenu", Kind = TweakKind.Slider,
            Desc = "Im mniej, tym szybciej reagują menu.", Min = 0, Max = 600, Step = 10, Unit = " ms",
            Read = () => Native.SpiGet(0x006A, 0, out int v, 0) ? v.ToString(CultureInfo.InvariantCulture) : "400",
            Write = v => Must(Native.SpiSet(0x006B, uint.Parse(v, CultureInfo.InvariantCulture), 0, Persist)),
        },
        RegToggle("fx-scrollbars", Effects, "Zawsze pokazuj paski przewijania", "Dotyczy nowoczesnych aplikacji; działa po ich ponownym otwarciu.",
            @"Control Panel\Accessibility", "DynamicScrollbars", 0, 1, 1, null),

        // ---------------------------------------------------------------- tapeta
        new Tweak
        {
            Id = "wallpaper", Group = Special, Title = "Tapeta pulpitu", Kind = TweakKind.Special,
            Read = Wallpaper.Snapshot, Write = Wallpaper.Restore,
        },
    };

    static Tweak RegToggle(string id, string group, string title, string desc, string path, string name,
        int on, int off, int fallback, string? broadcast, bool refresh = false, bool explorer = false) => new()
    {
        Id = id, Group = group, Title = title, Desc = desc, NeedsExplorer = explorer,
        Read = () => Reg.Int(path, name, fallback) == on ? "1" : "0",
        Write = v =>
        {
            Reg.SetInt(path, name, v == "1" ? on : off);
            Announce(broadcast, refresh);
        },
    };

    static Tweak RegChoice(string id, string group, string title, string desc, string path, string name,
        (string, string)[] options, int fallback, string? broadcast) => new()
    {
        Id = id, Group = group, Title = title, Desc = desc, Kind = TweakKind.Choice, Options = options,
        Read = () => Reg.Int(path, name, fallback).ToString(CultureInfo.InvariantCulture),
        Write = v =>
        {
            Reg.SetInt(path, name, int.Parse(v, CultureInfo.InvariantCulture));
            Announce(broadcast, false);
        },
    };

    /// <param name="viaParam">Starsze parametry przekazują wartość w uiParam zamiast w pvParam.</param>
    static Tweak Spi(string id, string title, string desc, uint get, uint set, bool viaParam = false) => new()
    {
        Id = id, Group = Effects, Title = title, Desc = desc,
        Read = () => Native.SpiGet(get, 0, out int v, 0) && v != 0 ? "1" : "0",
        Write = v =>
        {
            bool on = v == "1";
            Must(viaParam ? Native.SpiSet(set, on ? 1u : 0u, 0, Persist) : Native.SpiSet(set, 0, on ? 1 : 0, Persist));
        },
    };

    /// <summary>Odmowa Windows jako wyjątek: inaczej uchodziłaby za udaną zmianę, a przywracanie zapomniałoby oryginał.</summary>
    static void Must(bool ok)
    {
        if (!ok) throw new System.ComponentModel.Win32Exception();
    }

    static void Announce(string? area, bool refreshViews)
    {
        Native.BroadcastSettingChange(area);
        if (refreshViews) Shell.RefreshExplorerViews();
    }
}
