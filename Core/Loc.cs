using System.Globalization;

namespace Wyspa.Core;

/// <summary>
/// Język interfejsu. Tekstem źródłowym jest polski; angielski to słownik „polski → angielski" (Loc.En.cs).
/// Brak wpisu w słowniku nie jest błędem – zostaje wtedy tekst polski.
/// </summary>
public static class Loc
{
    public static readonly (string Label, string Value)[] Languages =
    {
        ("Automatycznie (język systemu)", "auto"), ("Polski", "pl"), ("English", "en"),
    };

    public static bool English { get; private set; }
    /// <summary>Kultura dla dat i nazw dni – zgodna z wybranym językiem, a nie z ustawieniami regionalnymi.</summary>
    public static CultureInfo Culture { get; private set; } = CultureInfo.CurrentCulture;
    /// <summary>Rozstrzygnięty język: „pl" albo „en".</summary>
    public static string Current => English ? "en" : "pl";

    public static void Set(string? language)
    {
        English = language switch
        {
            "pl" => false,
            "en" => true,
            _ => CultureInfo.CurrentUICulture.TwoLetterISOLanguageName != "pl",
        };
        var system = CultureInfo.CurrentCulture;
        string wanted = English ? "en" : "pl";
        // en-GB: dzień przed miesiącem i tydzień od poniedziałku – naturalne dla użytkownika z Polski
        Culture = system.TwoLetterISOLanguageName == wanted ? system : CultureInfo.GetCultureInfo(English ? "en-GB" : "pl-PL");
    }

    public static string T(string? text)
    {
        if (string.IsNullOrEmpty(text)) return "";
        return English && LocEn.Map.TryGetValue(text, out string? en) ? en : text;
    }

    static readonly Lazy<ILookup<string, string>> ToPolish = new(() => LocEn.Map.ToLookup(kv => kv.Value, kv => kv.Key));

    /// <summary>Polskie teksty, których tłumaczeniem jest ten angielski (wyszukiwarka ustawień); puste, gdy słownik go nie zna.</summary>
    public static string Polish(string english) => string.Join(" ", ToPolish.Value[english]);

    /// <summary>Tłumaczenie wzorca z miejscami {0}, {1}…</summary>
    public static string F(string pattern, params object?[] args) => string.Format(Culture, T(pattern), args);
}
