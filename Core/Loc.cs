using System.Globalization;
using System.Runtime.InteropServices;

namespace Wyspa.Core;

/// <summary>
/// Język interfejsu. Teksty źródłowe są po polsku (starsze strony) albo po angielsku (nowsze), więc słowniki są dwa:
/// Loc.En.cs (polski → angielski) i Loc.Pl.cs (angielski → polski). Brak wpisu zostawia tekst źródłowy; pilnuje tego --check.
/// </summary>
public static class Loc
{
    public static bool English { get; private set; }
    /// <summary>Kultura dla dat i nazw dni – zgodna z wybranym językiem, a nie z ustawieniami regionalnymi.</summary>
    public static CultureInfo Culture { get; private set; } = CultureInfo.CurrentCulture;
    /// <summary>Rozstrzygnięty język: „pl" albo „en".</summary>
    public static string Current => English ? "en" : "pl";

    /// <summary>„auto” i wszystko nieznane = język wyświetlania Windows: polski albo angielski. Tak samo jak w wyspie.</summary>
    public static void Set(string? language)
    {
        English = language switch
        {
            "pl" => false,
            "en" => true,
            _ => (GetUserDefaultUILanguage() & 0x3FF) != 0x15 /*LANG_POLISH*/,
        };
        var system = CultureInfo.CurrentCulture;
        string wanted = English ? "en" : "pl";
        // en-GB: dzień przed miesiącem i tydzień od poniedziałku – naturalne dla użytkownika z Polski
        Culture = system.TwoLetterISOLanguageName == wanted ? system : CultureInfo.GetCultureInfo(English ? "en-GB" : "pl-PL");
        CultureInfo.CurrentUICulture = Culture; // menu pól tekstowych (Wytnij, Kopiuj) bierze język stąd
    }

    static Dictionary<string, string> Map => English ? LocEn.Map : LocPl.Map;

    public static string T(string? text)
    {
        if (string.IsNullOrEmpty(text)) return "";
        return Map.TryGetValue(text, out string? found) ? found : text;
    }

    /// <summary>Tłumaczenie wzorca z miejscami {0}, {1}…</summary>
    public static string F(string pattern, params object?[] args) => string.Format(Culture, T(pattern), args);

    static readonly Lazy<ILookup<string, string>> FromEn = new(() => LocEn.Map.ToLookup(kv => kv.Value, kv => kv.Key));
    static readonly Lazy<ILookup<string, string>> FromPl = new(() => LocPl.Map.ToLookup(kv => kv.Value, kv => kv.Key));

    /// <summary>Ten sam napis w drugim języku (wyszukiwarka ustawień); pusty, gdy słowniki go nie znają.</summary>
    public static string Other(string shown)
    {
        var (source, forward) = English ? (FromEn.Value, LocPl.Map) : (FromPl.Value, LocEn.Map);
        return string.Join(" ", source[shown].Append(forward.GetValueOrDefault(shown, "")));
    }

    [DllImport("kernel32.dll")] static extern ushort GetUserDefaultUILanguage();
}
