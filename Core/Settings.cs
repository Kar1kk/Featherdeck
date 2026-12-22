using System.Text.Json.Serialization;

namespace Wyspa.Core;

/// <summary>
/// Ustawienia czytane przez wyspę w Ruście (featherdeck-rs). Nazwy sekcji i pól są częścią umowy z nią:
/// Layout.Taskbar, Widgets.*, Hide.*, Palette.*, Panels.*, Chat.*, Animation*. Pola dawnej wyspy C# zniknęły
/// razem z nią; przy pierwszym zapisie wypadają też z pliku.
/// </summary>
public sealed class AppSettings
{
    public int Version { get; set; } = 3;
    public LayoutSettings Layout { get; set; } = new();
    public WidgetSettings Widgets { get; set; } = new();
    public HideSettings Hide { get; set; } = new();
    public PaletteSettings Palette { get; set; } = new();
    public PanelSettings Panels { get; set; } = new();
    public ChatSettings Chat { get; set; } = new();
    /// <summary>Język interfejsu: auto (jak Windows) | pl | en</summary>
    public string Language { get; set; } = "auto";
    /// <summary>full – ruch i przenikanie; reduced – samo przenikanie; off – wszystko od razu.</summary>
    public string Animations { get; set; } = "full";
    /// <summary>standard | snappy | bouncy | calm; liczby w featherdeck-rs/src/motion.rs i SettingsUi/Motion.cs. Styl, tempo i wejście działają tylko przy „full”.</summary>
    public string AnimationStyle { get; set; } = "standard";
    /// <summary>slow | normal | fast</summary>
    public string AnimationSpeed { get; set; } = "normal";
    /// <summary>Rozwijana wyspa i prawy panel: grow (karta wyrasta z pigułki) | slide (zjeżdża zza krawędzi) | fade (przenika w miejscu).</summary>
    public string AnimationEntrance { get; set; } = "grow";
    /// <summary>Odtworzona część paska utworu na wyspie: wave | bars | dots | glow | line</summary>
    public string SongProgress { get; set; } = "wave";
    /// <summary>Kształt przycisku odtwarzania: flower | circle | square | clover</summary>
    public string PlayShape { get; set; } = "flower";
}

public sealed class ChatSettings
{
    /// <summary>W kolejności przycisków w czacie. Pusta lista = dwóch domyślnych (Core/ChatAgents.cs).</summary>
    public List<ChatAgent> Agents { get; set; } = new();
}

/// <summary>Agent czatu. Klucza API tu nie ma i nie może być: leży w Menedżerze poświadczeń (`ChatKeys`).</summary>
public sealed class ChatAgent
{
    /// <summary>Stały; po nim znajduje się rozmowa i klucz API.</summary>
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    /// <summary>ollama | claude (Claude Code) | openai (każdy serwer z tym samym API)</summary>
    public string Kind { get; set; } = "";
    public string Model { get; set; } = "";
    /// <summary>Adres serwera, tylko dla „openai”, np. https://api.openai.com/v1</summary>
    public string Url { get; set; } = "";
    /// <summary>Dodatkowe polecenia dla modelu.</summary>
    public string Prompt { get; set; } = "";
}

/// <summary>Otwieranie prawego panelu i czatu. Wartości domyślne te same co w featherdeck-rs/src/access.rs.</summary>
public sealed class PanelSettings
{
    // Populate: brakujące pola zostają domyślne dla tego panelu.
    [JsonObjectCreationHandling(JsonObjectCreationHandling.Populate)]
    public PanelAccess Right { get; } = new() { Key = "Win+Alt+N", Edge = true };
    // Dawny lewy panel, dziś czat na wyspie: nazwa zostaje, żeby nie zgubić wybranego skrótu.
    [JsonObjectCreationHandling(JsonObjectCreationHandling.Populate)]
    public PanelKey Left { get; } = new() { Key = "Win+Alt+A" };
    /// <summary>Ile ms kursor ma stać przy krawędzi.</summary>
    public double Delay { get; set; } = 250;
}

public class PanelKey
{
    /// <summary>Np. „Win+Alt+N”; pusty = bez skrótu.</summary>
    public string Key { get; set; } = "";
}

public sealed class PanelAccess : PanelKey
{
    /// <summary>Otwieranie dojechaniem myszą do krawędzi ekranu.</summary>
    public bool Edge { get; set; }
    /// <summary>Czynny odcinek krawędzi, w % wysokości ekranu.</summary>
    public double From { get; set; }
    public double To { get; set; } = 20;
}

public sealed class LayoutSettings
{
    /// <summary>windows = pasek Windows zostaje; dock / top = ukryty, aplikacje w doku na dole lub w lewym górnym rogu, zasobnik w prawym górnym.</summary>
    public string Taskbar { get; set; } = "windows";

    // Reszta działa tylko w trybach dock i top; wartości i domyślne te same co w featherdeck-rs/src/taskbar.rs (Options).
    /// <summary>Krawędź ekranu, przy której stoi dok: bottom | left | right</summary>
    public string DockSide { get; set; } = "bottom";
    /// <summary>Dok i górne paski: floating | attached (przyklejone do krawędzi) | islands (osobne tła)</summary>
    public string Shape { get; set; } = "floating";
    /// <summary>small | medium | large</summary>
    public string DockSize { get; set; } = "medium";
    /// <summary>Dok wysuwa się po dojechaniu kursorem do krawędzi i nie zajmuje miejsca na ekranie.</summary>
    public bool DockAutoHide { get; set; } = true;
    public bool ShowChat { get; set; } = true;
    /// <summary>Pulpity wirtualne: dots | numbers | none</summary>
    public string Desktops { get; set; } = "dots";
    public bool ShowTray { get; set; } = true;
    public bool ShowStatus { get; set; } = true;
    /// <summary>Bez przypiętych aplikacji, które nie działają.</summary>
    public bool OnlyRunning { get; set; }
    /// <summary>Znak uruchomionej aplikacji: line | dot | highlight</summary>
    public string RunningMark { get; set; } = "line";
    /// <summary>Które górne rogi widać obok doku: both | left | right | none. Górny pasek ma zawsze oba, bo w lewym stoją aplikacje.</summary>
    public string TopCorners { get; set; } = "both";
    /// <summary>Zasobnik i wskaźniki na końcu doku zamiast w prawym górnym rogu.</summary>
    public bool TrayInDock { get; set; }
    /// <summary>Miejsce doku na jego krawędzi: start (od lewej albo od góry) | middle | end</summary>
    public string DockAlign { get; set; } = "middle";
    /// <summary>Dodatkowy odstęp między aplikacjami, 0–24.</summary>
    public double IconSpacing { get; set; }
    /// <summary>Krycie tła doku i górnych pasków w %.</summary>
    public double BarOpacity { get; set; } = 100;
    /// <summary>Co widać na górze, dopóki kursor nie dotknie krawędzi: line (cienka kreska) | hide | show. Osobno wyspa i oba rogi.</summary>
    public string IslandRest { get; set; } = "line";
    public string LeftRest { get; set; } = "hide";
    public string RightRest { get; set; } = "hide";
}

public sealed class WidgetSettings
{
    public string WeatherCity { get; set; } = "";
    public double WeatherLat { get; set; }
    public double WeatherLon { get; set; }
    public double FocusMinutes { get; set; } = 25;
    public double BreakMinutes { get; set; } = 5;
    public bool TimerSound { get; set; } = true;
    /// <summary>Widżety na tapecie: główny przełącznik (jest też w menu ikony), a niżej każdy z osobna.</summary>
    public bool Desktop { get; set; } = true;
    public bool ShowStats { get; set; } = true;
    public bool ShowCalendar { get; set; } = true;
    public bool ShowClock { get; set; } = true;
    public bool ShowWeather { get; set; } = true;
    public bool ShowTodo { get; set; }
    public bool ShowMedia { get; set; }
    /// <summary>right | left</summary>
    public string Side { get; set; } = "right";
    /// <summary>Nazwa monitora z Windows; pusta = ten z wyspą.</summary>
    public string Screen { get; set; } = "";
    /// <summary>small | normal | large</summary>
    public string Size { get; set; } = "normal";
    /// <summary>solid | glass (przejrzyste) | none (tekst wprost na tapecie)</summary>
    public string Cards { get; set; } = "solid";
    /// <summary>stacked (godziny nad minutami) | line</summary>
    public string ClockStyle { get; set; } = "stacked";
    public bool Hour12 { get; set; }
}

/// <summary>Kiedy wyspa, paski, panel i widżety znikają (featherdeck-rs/src/games.rs). Na listach są same nazwy plików exe.</summary>
public sealed class HideSettings
{
    public bool Fullscreen { get; set; } = true;
    public bool Games { get; set; } = true;
    public List<string> Apps { get; set; } = new();
    /// <summary>Tu wszystko zostaje mimo gry i pełnego ekranu.</summary>
    public List<string> Keep { get; set; } = new();
}

/// <summary>Kolory Material You (liczone przez wyspę, która zapisuje wynik do palette.json).</summary>
public sealed class PaletteSettings
{
    /// <summary>wallpaper | custom</summary>
    public string Source { get; set; } = "wallpaper";
    public string Color { get; set; } = "#FF9B1436";
    /// <summary>exact (kolor użytkownika bez zmian) | pastel | mixed | gray</summary>
    public string Variant { get; set; } = "exact";

    // Role wybrane osobno; pusty tekst = automatycznie z koloru głównego i stylu.
    public string Card { get; set; } = "";
    public string Highlight { get; set; } = "";
    public string Background { get; set; } = "";
    public string SecondAccent { get; set; } = "";
    public string Clock { get; set; } = "";
    /// <summary>Jasność i zabarwienie tła od -100 do 100; 0 = bez zmian.</summary>
    public double BackgroundLight { get; set; }
    public double BackgroundTint { get; set; }

    /// <summary>Logo w zasobniku i w tym oknie: tło i karta; puste = kolory kart motywu.</summary>
    public string LogoBackground { get; set; } = "";
    public string LogoCard { get; set; } = "";

    /// <summary>Akcent Windows (pasek, Start, ramki okien, wybrana karta w Alt+Tab) z tej samej palety. Domyślnie wyłączony: Windows zmienia się dopiero na życzenie.</summary>
    public bool WindowsAccent { get; set; }
    /// <summary>Własny kolor akcentu Windows; pusty = automatycznie.</summary>
    public string WindowsAccentColor { get; set; } = "";
    /// <summary>Ramka aktywnego okna w kolorze primary, pozostałych przygaszona (jak w Hyprlandzie).</summary>
    public bool WindowBorders { get; set; }
}

/// <summary>Kolory generatora tapety: tło i trzy „plamy" światła.</summary>
public sealed class WallpaperColors
{
    public string WallBase { get; set; } = "#FF07080C";
    public string Wall1 { get; set; } = "#FF1B2A6B";
    public string Wall2 { get; set; } = "#FF3B1E6E";
    public string Wall3 { get; set; } = "#FF0E3A5C";
}

[JsonSerializable(typeof(AppSettings))]
[JsonSerializable(typeof(ChatAgent))]
[JsonSerializable(typeof(Dictionary<string, string>))]
internal sealed partial class JsonCtx : JsonSerializerContext { }
