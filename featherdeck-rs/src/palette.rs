//! Paleta Material You z tapety (jak matugen na Linuksie): kolor źródłowy z obrazka, schemat TonalSpot
//! w trybie ciemnym. Z tej samej palety idzie akcent Windows (pasek zadań, Start, ramki okien).

use crate::ui::mix;
use material_colors::{
    color::Rgb,
    dynamic_color::{DynamicScheme, Variant},
    hct::Hct,
    quantize::{Quantizer, QuantizerCelebi},
    score::Score,
};
use std::sync::{Mutex, atomic::{AtomicBool, AtomicU32, Ordering}};
use windows::{
    Win32::Foundation::*, Win32::Graphics::Imaging::*, Win32::System::Com::*, Win32::System::Registry::*,
    Win32::Graphics::Gdi::*, Win32::UI::Shell::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const WM_PALETTE: u32 = WM_APP + 12;
pub type Color = [f32; 3];

/// Role kolorów M3 używane przez wyspę (nazwy jak w specyfikacji).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Palette {
    pub source: Color,
    pub surface: Color,
    pub surface_container_low: Color,
    pub surface_container: Color,
    pub surface_container_high: Color,
    pub surface_container_highest: Color,
    pub on_surface: Color,
    pub on_surface_variant: Color,
    pub outline: Color,
    pub outline_variant: Color,
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub on_tertiary: Color,
    pub tertiary_container: Color,
    pub on_tertiary_container: Color,
    /// Drugi akcent jako znak na karcie i jako tekst na powierzchni: odcień ten sam, ton poprawiony tylko w razie potrzeby.
    pub tertiary_card: Color,
    pub tertiary_surface: Color,
    /// Wypełnienie wyróżnień (godzina, przyciski, przełączniki): w stylu Exact dokładnie kolor użytkownika.
    /// Primary służy do tekstu i wskaźników, bo ciemny kolor byłby na ciemnym tle nieczytelny.
    pub fill: Color,
    pub on_fill: Color,
    /// Karta na tapecie, chip na pasku i zaznaczenie: kolor użytkownika w ciemnym tonie.
    pub card: Color,
    pub on_card: Color,
    pub on_card_variant: Color,
    /// Najjaśniejsze wyróżnienie (godzina, odtwarzanie, uchwyty suwaków). Leży na karcie i na powierzchni.
    pub bright: Color,
    pub on_bright: Color,
    /// Wyróżnienie bez własnego tła (wskaźniki, suwaki, ikony): na karcie, jako tekst na karcie i na powierzchni.
    /// To samo co `bright`, dopóki je tam widać.
    pub bright_card: Color,
    pub bright_text: Color,
    pub bright_surface: Color,
    /// Duży zegar wprost na tapecie: na jasnej ciemny, na ciemnej jasny.
    pub clock: Color,
    /// Logo w zasobniku i w ustawieniach: tło i przednia karta, zawsze do odróżnienia.
    pub logo_back: Color,
    pub logo_card: Color,
    /// Tony 90, 80, 70, 60, 50, 40, 30 palety podstawowej – na akcent Windows.
    pub accent_tones: [[u8; 3]; 7],
}

pub static STATE: Mutex<Option<Palette>> = Mutex::new(None);

/// Bieżąca paleta; do czasu policzenia jej z tapety bazowy fiolet Material 3.
pub fn current() -> Palette {
    #[cfg(test)]
    if let Some(p) = TEST.get() {
        return p;
    }
    STATE.lock().unwrap().unwrap_or_else(|| Palette::from_source(Rgb::new(0x67, 0x50, 0xA4)))
}

fn c(rgb: Rgb) -> Color {
    [rgb.red as f32 / 255.0, rgb.green as f32 / 255.0, rgb.blue as f32 / 255.0]
}

/// Styl palety. Schematy Material w trybie ciemnym rozjaśniają każdy kolor do pastelu, a część z nich zmienia
/// też odcień (czerwony daje róż), dlatego domyślny Exact liczymy sami.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Style {
    Exact,
    Pastel,
    Mixed,
    Gray,
}

impl Style {
    const ALL: [(Style, &str); 4] = [(Style::Exact, "exact"), (Style::Pastel, "pastel"), (Style::Mixed, "mixed"), (Style::Gray, "gray")];

    /// Nieznana wartość (także dawne nazwy schematów) znaczy Exact.
    fn parse(s: &str) -> Self {
        Self::ALL.iter().find(|x| x.1 == s).map_or(Style::Exact, |x| x.0)
    }

    fn palette(self, source: Rgb) -> Palette {
        match self {
            Style::Exact => Palette::exact(source),
            Style::Pastel => Palette::from_source(source),
            Style::Mixed => Palette::with_variant(source, &Variant::Expressive),
            Style::Gray => Palette::with_variant(source, &Variant::Monochrome),
        }
    }
}

/// Role wybrane osobno; None i 0 znaczą „automatycznie”.
#[derive(Clone, Copy, Debug, Default)]
struct Parts {
    card: Option<Rgb>,
    bright: Option<Rgb>,
    background: Option<Rgb>,
    accent: Option<Rgb>,
    clock: Option<Rgb>,
    /// Akcent Windows razem z ramką wybranej karty w Alt+Tab.
    windows: Option<Rgb>,
    logo_back: Option<Rgb>,
    logo_card: Option<Rgb>,
    /// Jaśniej/ciemniej i mocniej/słabiej zabarwione tło, od -1 do 1.
    light: f64,
    tint: f64,
}

/// Sekcja `Palette` ustawień: źródło koloru, styl, osobne role i to, czy barwić nim Windows.
struct Config {
    custom: Option<Rgb>,
    style: Style,
    parts: Parts,
    accent: bool,
}

fn config() -> Config {
    let p = crate::settings().and_then(|o| o.GetNamedObject(h!("Palette")).ok());
    let text = |k: &HSTRING| p.as_ref().and_then(|p| p.GetNamedString(k).ok()).map(|s| s.to_string().to_lowercase()).unwrap_or_default();
    let custom = (text(h!("Source")) == "custom").then(|| parse_hex(&text(h!("Color")))).flatten();
    let accent = p.as_ref().and_then(|p| p.GetNamedBoolean(h!("WindowsAccent")).ok()).unwrap_or(false);
    let part = |k: &HSTRING| parse_hex(&text(k));
    let level = |k: &HSTRING| p.as_ref().and_then(|p| p.GetNamedNumber(k).ok()).map_or(0.0, |v| (v / 100.0).clamp(-1.0, 1.0));
    let parts = Parts {
        card: part(h!("Card")), bright: part(h!("Highlight")), background: part(h!("Background")),
        accent: part(h!("SecondAccent")), clock: part(h!("Clock")), windows: part(h!("WindowsAccentColor")),
        logo_back: part(h!("LogoBackground")), logo_card: part(h!("LogoCard")),
        light: level(h!("BackgroundLight")), tint: level(h!("BackgroundTint")),
    };
    Config { custom, style: Style::parse(&text(h!("Variant"))), parts, accent }
}

/// „#RRGGBB” albo „#AARRGGBB” (format okna ustawień).
fn parse_hex(s: &str) -> Option<Rgb> {
    let h = s.trim_start_matches('#');
    let h = if h.len() == 8 { h.get(2..)? } else { h };
    let v = u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6)?;
    Some(Rgb::new((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn rgb(c: Color) -> Rgb {
    let [r, g, b] = c.map(|v| (v * 255.0).round() as u8);
    Rgb::new(r, g, b)
}

/// Kolor z pliku („#C2185B”).
pub fn from_hex(s: &str) -> Option<Color> {
    parse_hex(s).map(c)
}

pub fn hex(c: Color) -> String {
    let c = rgb(c);
    format!("#{:02X}{:02X}{:02X}", c.red, c.green, c.blue)
}

// ------------------------------------------------------------------ kontrast

/// Kontrast WCAG, od 1 do 21.
pub fn contrast(a: Color, b: Color) -> f32 {
    let y = |c: Color| {
        let l = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
    };
    let (a, b) = (y(a), y(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn tone(hue: f64, chroma: f64, tone: f64) -> Color {
    c(Rgb::from(Hct::from(hue, chroma, tone.clamp(0.0, 100.0))))
}

/// Ten sam odcień z tonem przesuniętym tylko o tyle, ile trzeba, żeby kontrast z `on` wyniósł co najmniej `min`
/// (do 4,5 zawsze się da: czerń albo biel ma tyle na każdym tle).
fn legible(color: Color, on: Color, min: f32) -> Color {
    legible_all(color, &[(on, min)])
}

/// To samo dla kilku teł naraz: poprawka pod jedno nie może zepsuć kontrastu z drugim.
fn legible_all(color: Color, on: &[(Color, f32)]) -> Color {
    let ok = |x: &Color| on.iter().all(|(b, min)| contrast(*x, *b) >= *min);
    if ok(&color) {
        return color;
    }
    let h = Hct::new(rgb(color));
    (1..=100)
        .flat_map(|d| [h.get_tone() + d as f64, h.get_tone() - d as f64])
        .map(|t| tone(h.get_hue(), h.get_chroma(), t))
        .find(ok)
        .unwrap_or(color)
}

/// Główny tekst na dowolnym tle: prawie biały albo prawie czarny, z nutą odcienia tła.
fn ink(on: Color) -> Color {
    let h = Hct::new(rgb(on));
    let [light, dark] = [96.0, 8.0].map(|t| tone(h.get_hue(), h.get_chroma().min(4.0), t));
    legible(if contrast(light, on) >= contrast(dark, on) { light } else { dark }, on, 4.5)
}

/// Tekst drugorzędny: `fg` przygaszony w stronę tła, ale dalej czytelny.
pub fn soft(fg: Color, on: Color) -> Color {
    legible(c(rgb(mix(fg, on, 0.25))), on, 4.5)
}

/// Paleta dla okna ustawień (C# nie liczy Material You sam), `%APPDATA%\Featherdeck\palette.json`.
/// Obok ról: podgląd każdego stylu dla bieżącego koloru („style.exact.fill”) i propozycje z tapety („wall.0”).
fn export(p: &Palette, source: Rgb, wall: &[Rgb]) {
    let roles = [
        ("source", p.source), ("surface", p.surface), ("surfaceContainerLow", p.surface_container_low),
        ("surfaceContainer", p.surface_container), ("surfaceContainerHigh", p.surface_container_high),
        ("surfaceContainerHighest", p.surface_container_highest), ("onSurface", p.on_surface),
        ("onSurfaceVariant", p.on_surface_variant), ("outline", p.outline), ("outlineVariant", p.outline_variant),
        ("primary", p.primary), ("onPrimary", p.on_primary), ("primaryContainer", p.primary_container),
        ("onPrimaryContainer", p.on_primary_container), ("secondary", p.secondary), ("secondaryContainer", p.secondary_container),
        ("onSecondaryContainer", p.on_secondary_container), ("tertiary", p.tertiary), ("onTertiary", p.on_tertiary),
        ("tertiaryContainer", p.tertiary_container), ("tertiaryCard", p.tertiary_card), ("brightCard", p.bright_card),
        ("brightSurface", p.bright_surface), ("clock", p.clock), ("windowsAccent", p.accent_tones[OUTLINE_DARK].map(|v| v as f32 / 255.0)),
        ("fill", p.fill), ("onFill", p.on_fill), ("card", p.card), ("onCard", p.on_card), ("bright", p.bright), ("onBright", p.on_bright),
        ("logoBackground", p.logo_back), ("logoCard", p.logo_card),
    ];
    let mut body: Vec<(String, Color)> = roles.iter().map(|(k, c)| (k.to_string(), *c)).collect();
    for (style, name) in Style::ALL {
        let q = style.palette(source);
        body.extend([("fill", q.fill), ("onFill", q.on_fill), ("primary", q.primary), ("surface", q.surface_container), ("selected", q.secondary_container),
            ("card", q.card), ("onCard", q.on_card), ("bright", q.bright), ("onBright", q.on_bright)]
            .map(|(k, c)| (format!("style.{name}.{k}"), c)));
    }
    body.extend(wall.iter().enumerate().map(|(i, w)| (format!("wall.{i}"), c(*w))));
    let body: Vec<String> = body.iter().map(|(k, c)| format!("  \"{k}\": \"{}\"", hex(*c))).collect();
    let text = format!("{{\n{}\n}}\n", body.join(",\n"));
    if let Some(dir) = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Featherdeck")) {
        let file = dir.join("palette.json");
        if std::fs::read_to_string(&file).ok().as_ref() != Some(&text) {
            let _ = std::fs::write(file, text);
        }
    }
}

impl Palette {
    pub fn from_source(source: Rgb) -> Self {
        Self::with_variant(source, &Variant::TonalSpot)
    }

    fn with_variant(source: Rgb, variant: &Variant) -> Self {
        let s = DynamicScheme::by_variant(source, variant, true, None);
        let tone = |t| {
            let r = s.primary_palette.tone(t);
            [r.red, r.green, r.blue]
        };
        Self {
            source: c(source),
            surface: c(s.surface()),
            surface_container_low: c(s.surface_container_low()),
            surface_container: c(s.surface_container()),
            surface_container_high: c(s.surface_container_high()),
            surface_container_highest: c(s.surface_container_highest()),
            on_surface: c(s.on_surface()),
            on_surface_variant: c(s.on_surface_variant()),
            outline: c(s.outline()),
            outline_variant: c(s.outline_variant()),
            primary: c(s.primary()),
            on_primary: c(s.on_primary()),
            primary_container: c(s.primary_container()),
            on_primary_container: c(s.on_primary_container()),
            secondary: c(s.secondary()),
            secondary_container: c(s.secondary_container()),
            on_secondary_container: c(s.on_secondary_container()),
            tertiary: c(s.tertiary()),
            tertiary_container: c(s.tertiary_container()),
            fill: c(s.primary()),
            on_fill: c(s.on_primary()),
            // Tony wprost, bo role stylu szarego są odwrócone (jasny kontener).
            card: c(s.primary_palette.tone(30)),
            on_card: c(s.primary_palette.tone(94)),
            on_card_variant: c(s.primary_palette.tone(80)),
            bright: c(s.primary_palette.tone(80)),
            on_bright: c(s.primary_palette.tone(20)),
            clock: c(s.primary_palette.tone(80)),
            accent_tones: [90, 80, 70, 60, 50, 40, 30].map(tone),
            ..Default::default()
        }
        .readable()
    }
}

impl Palette {
    /// Styl Exact: wyróżnienia dokładnie w kolorze użytkownika, tekst i wskaźniki w tym samym odcieniu, ale nasycone
    /// zamiast pastelowych, a zwykły tekst i tła prawie neutralne.
    pub fn exact(source: Rgb) -> Self {
        let h = Hct::new(source);
        let (hue, chroma, t) = (h.get_hue(), h.get_chroma(), h.get_tone());
        let gray = chroma < 12.0;
        let rgb = |hue: f64, chroma: f64, tone: f64| Rgb::from(Hct::from(hue.rem_euclid(360.0), if gray { chroma.min(4.0) } else { chroma }, tone));
        let at = |chroma: f64, tone: f64| c(rgb(hue, chroma, tone));
        let bytes = |tone: f64| {
            let r = rgb(hue, chroma, tone);
            [r.red, r.green, r.blue]
        };
        // Prawie czarny kolor zniknąłby na ciemnym tle, więc tylko taki rozjaśniamy.
        let fill = if t < 22.0 { rgb(hue, chroma, 22.0) } else { source };
        let light = |k: f64| t + (95.0 - t).max(0.0) * k;
        // Dokładny kolor użytkownika ma być widoczny wprost: ciemny jest kartą (a wyróżnienie prawie białe),
        // jasny jest wyróżnieniem (a karta jego ciemnym tonem).
        let dark = t < 46.0;
        let (card, bright) = if dark { (fill, rgb(hue, chroma.min(4.0), 92.0)) } else { (rgb(hue, chroma.min(48.0), (t - 36.0).min(28.0)), source) };
        Self {
            source: c(source),
            surface: at(5.0, 6.0),
            surface_container_low: at(6.0, 10.0),
            surface_container: at(6.0, 12.0),
            surface_container_high: at(7.0, 17.0),
            surface_container_highest: at(8.0, 22.0),
            on_surface: at(2.0, 92.0),
            on_surface_variant: at(4.0, 78.0),
            outline: at(6.0, 58.0),
            outline_variant: at(8.0, 30.0),
            // Ton 62 daje kontrast 4,5:1 na surface_container_high.
            primary: at(chroma.max(72.0), t.max(62.0)),
            on_primary: at(chroma.min(30.0), 10.0),
            primary_container: at(chroma.min(56.0), 30.0),
            on_primary_container: at(6.0, 95.0),
            secondary: at(chroma.min(30.0), 72.0),
            secondary_container: at(chroma.min(32.0), 26.0),
            on_secondary_container: at(4.0, 94.0),
            tertiary: c(rgb(hue + 60.0, 55.0, 78.0)),
            tertiary_container: c(rgb(hue + 40.0, 30.0, 30.0)),
            fill: c(fill),
            // Ton 49 to w M3 granica, przy której biały tekst ma jeszcze kontrast 4,5:1.
            on_fill: if t < 49.0 { [1.0; 3] } else { [0.0; 3] },
            card: c(card),
            on_card: at(4.0, 96.0),
            // Wyraźnie bledszy od on_card, ale z kontrastem 4,5:1 na każdej karcie.
            on_card_variant: at(12.0, (Hct::new(card).get_tone() + 48.0).clamp(72.0, 97.0)),
            bright: c(bright),
            clock: c(bright),
            on_bright: if dark { at(chroma.min(40.0), 14.0) } else if t < 49.0 { [1.0; 3] } else { at(chroma.min(24.0), 6.0) },
            accent_tones: [bytes(light(0.85)), bytes(light(0.65)), bytes(light(0.3)), [fill.red, fill.green, fill.blue],
                bytes(t * 0.8), bytes(t * 0.6), bytes(t * 0.4)],
            ..Default::default()
        }
        .readable()
    }

    /// Kolory tekstów i znaków dopasowane do teł, na których leżą. Wypełnień nie rusza: wybrany kolor ma być widoczny wprost.
    fn readable(mut self) -> Self {
        let (low, high, top) = (self.surface, self.surface_container_high, self.surface_container_highest);
        // Powierzchnie różnią się tonem, więc tekst musi pasować do obu skrajnych.
        let on_surface = |x: Color| legible_all(x, &[(high, 4.5), (low, 4.5)]);
        self.on_surface = legible_all(self.on_surface, &[(top, 4.5), (low, 4.5)]);
        self.on_surface_variant = legible_all(self.on_surface_variant, &[(top, 4.5), (low, 4.5)]);
        self.outline = legible(self.outline, high, 3.0);
        self.primary = on_surface(self.primary);
        self.on_primary = legible(self.on_primary, self.primary, 4.5);
        self.secondary = on_surface(self.secondary);
        self.on_secondary_container = legible(self.on_secondary_container, self.secondary_container, 4.5);
        self.on_fill = legible(self.on_fill, self.fill, 4.5);
        self.on_card = legible(self.on_card, self.card, 4.5);
        self.on_card_variant = legible(self.on_card_variant, self.card, 4.5);
        self.on_bright = legible(self.on_bright, self.bright, 4.5);
        self.on_tertiary = ink(self.tertiary);
        self.on_tertiary_container = ink(self.tertiary_container);
        self.tertiary_card = legible(self.tertiary, self.card, 3.0);
        self.tertiary_surface = on_surface(self.tertiary);
        self.bright_card = if contrast(self.bright, self.card) >= 3.0 { self.bright } else { self.on_card };
        self.bright_text = legible(self.bright_card, self.card, 4.5);
        // Wyróżnienie zlane z tłem ustępuje karcie, bo samo przyciemnienie dałoby bury szary.
        let base = if contrast(self.bright, low) < 2.0 && contrast(self.card, low) >= 3.0 { self.card } else { self.bright };
        self.bright_surface = legible_all(base, &[(high, 3.0), (low, 4.5)]);
        (self.logo_back, self.logo_card) = (self.card, self.on_card);
        self
    }

    /// Osobno wybrane role. Reszta zostaje automatyczna i dopasowuje się do nich. `light_wall`: jasna tapeta pod zegarem.
    fn with_parts(mut self, o: &Parts, light_wall: bool) -> Self {
        let main = Hct::new(rgb(self.source));
        let repaint = o.background.is_some() || o.light != 0.0 || o.tint != 0.0;
        if repaint {
            self.background(o);
        }
        if let Some(accent) = o.accent {
            self.tertiary = c(accent);
        }
        if let Some(card) = o.card {
            let h = Hct::new(card);
            self.card = c(card);
            self.on_card = ink(self.card);
            self.on_card_variant = soft(self.on_card, self.card);
            self.secondary_container = tone(h.get_hue(), h.get_chroma().min(32.0), (h.get_tone() - 8.0).max(12.0));
            self.on_secondary_container = ink(self.secondary_container);
        }
        if o.card.is_some() || o.accent.is_some() {
            let h = Hct::new(rgb(self.tertiary));
            let t = Hct::new(rgb(self.card)).get_tone();
            // Na jasnej karcie sam akcent rozjaśniony do jej tonu byłby różowy albo kanarkowy, więc tylko zabarwia kartę.
            let container = if t < 50.0 { tone(h.get_hue(), h.get_chroma().min(30.0), 30.0) } else { c(rgb(mix(self.card, self.tertiary, 0.2))) };
            if o.accent.is_none() {
                self.tertiary = legible(self.tertiary, container, 3.0);
            }
            self.tertiary_container = legible(container, self.tertiary, 3.0);
        }
        if let Some(bright) = o.bright {
            self.bright = c(bright);
            self.on_bright = ink(self.bright);
        } else {
            let before = self.bright;
            if contrast(self.bright, self.card) < 3.0 {
                let light = contrast([1.0; 3], self.card) > contrast([0.0; 3], self.card);
                // Jasny ton prawie bez barwy, bo z czerwieni wyszedłby róż.
                let (chroma, t) = if light { (4.0, 92.0) } else { (24.0, 20.0) };
                self.bright = if contrast(self.fill, self.card) >= 3.0 { self.fill } else { tone(main.get_hue(), main.get_chroma().min(chroma), t) };
            }
            // Prawie białe wyróżnienie na jasnym tle: godzina straciłaby kształt pigułki.
            if repaint && self.bright != self.source && contrast(self.bright, self.surface) < 1.25 {
                self.bright = tone(main.get_hue(), main.get_chroma().min(5.0), if contrast(self.surface, [0.0; 3]) > 4.5 { 80.0 } else { 30.0 });
            }
            if self.bright != before {
                self.on_bright = ink(self.bright);
            }
        }
        if let Some(windows) = o.windows {
            self.accent_tones = Self::exact(windows).accent_tones;
            // Ramka ma być dokładnie w wybranym kolorze. Ten sam odcień wypełnia przyciski Windows z czarnym (tryb ciemny)
            // albo białym tekstem (jasny), stąd poprawka tonu, gdy tekst byłby nieczytelny.
            for (i, ink) in [(OUTLINE_DARK, [0.0; 3]), (OUTLINE_LIGHT, [1.0; 3])] {
                let shade = rgb(legible(c(windows), ink, 4.5));
                self.accent_tones[i] = [shade.red, shade.green, shade.blue];
            }
        }
        self.clock = o.clock.map(c).unwrap_or_else(|| {
            // Na jasnej tapecie ciemniejszy z dwóch kolorów, na ciemnej jaśniejszy.
            let against = if light_wall { [1.0; 3] } else { [0.0; 3] };
            let pick = if contrast(self.card, against) > contrast(self.bright, against) { self.card } else { self.bright };
            legible(pick, against, 4.0)
        });
        let mut p = self.readable();
        (p.logo_back, p.logo_card) = (o.logo_back.map_or(p.card, c), o.logo_card.map_or(p.on_card, c));
        // Za podobne kolory zlałyby się w plamę. Ustępuje ten automatyczny, a przy dwóch własnych karta;
        // tę samą granicę sprawdza okno ustawień, żeby o tym powiedzieć (SettingsWindow.PalettePage).
        if contrast(p.logo_back, p.logo_card) < 3.0 {
            if o.logo_card.is_some() && o.logo_back.is_none() { p.logo_back = ink(p.logo_card) } else { p.logo_card = ink(p.logo_back) }
        }
        p
    }

    /// Powierzchnie od koloru użytkownika (dokładnie) albo od automatycznego tła, z poprawką jasności i zabarwienia.
    fn background(&mut self, o: &Parts) {
        let h = Hct::new(o.background.unwrap_or(rgb(self.surface)));
        // d < 0 przybliża wartość do zera, d > 0 do `max`.
        let shift = |v: f64, d: f64, max: f64| if d < 0.0 { v * (1.0 + d) } else { v + (max - v).max(0.0) * d };
        let (t, chroma) = (shift(h.get_tone(), o.light, 100.0), shift(h.get_chroma(), o.tint, 40.0));
        // Szare tło nie ma własnego odcienia, więc zabarwia je kolor główny.
        let source = Hct::new(rgb(self.source));
        let hue = if h.get_chroma() < 3.0 && source.get_chroma() >= 12.0 { source.get_hue() } else { h.get_hue() };
        self.surface = match o.background {
            Some(b) if o.light == 0.0 && o.tint == 0.0 => c(b),
            _ => tone(hue, chroma, t),
        };
        // Kolejne powierzchnie odchodzą od tła; przy średnich tonach w stronę, w której tekst zyskuje kontrast.
        // Biel ma 4,5:1 tylko do tonu 49,9, czerń dopiero od 48,9, stąd próg pomiędzy.
        let up = t < 32.0 || (49.4..66.0).contains(&t);
        let step = |d: f64| tone(hue, chroma, if up { t + d } else { t - d * 0.75 });
        self.surface_container_low = step(4.0);
        self.surface_container = step(6.0);
        self.surface_container_high = step(11.0);
        self.surface_container_highest = step(16.0);
        self.on_surface = ink(self.surface);
        self.on_surface_variant = soft(self.on_surface, self.surface_container_highest);
        self.outline = c(rgb(mix(self.on_surface, self.surface, 0.45)));
        self.outline_variant = c(rgb(mix(self.on_surface, self.surface, 0.75)));
    }
}

/// Numer ostatniego przeliczenia: przy przeciąganiu koloru starszy wątek nie może nadpisać nowszego wyniku.
static GENERATION: AtomicU32 = AtomicU32::new(0);

/// Liczy paletę w tle (dekodowanie i kwantyzacja trwają kilkadziesiąt ms) i budzi okno.
pub fn refresh(hwnd: HWND) {
    let mine = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let hwnd = hwnd.0 as usize;
    // Wątek bez własnej inicjalizacji COM pracuje w MTA utrzymywanym przez cały proces (CoIncrementMTAUsage
    // w main). Własne CoInitialize/CoUninitialize mogłoby zlikwidować MTA pod innymi wątkami WinRT.
    std::thread::spawn(move || {
        let hwnd = HWND(hwnd as *mut _);
        if compute(hwnd, mine) {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_PALETTE, WPARAM(0), LPARAM(0));
            }
        }
    });
}

/// `featherdeck.exe --palette`: okno ustawień przelicza tak kolory, gdy wyspa jest wyłączona.
pub fn once() {
    unsafe {
        let _ = CoIncrementMTAUsage();
    }
    compute(HWND::default(), 0);
}

/// true, gdy paleta się zmieniła.
fn compute(hwnd: HWND, mine: u32) -> bool {
    let cfg = config();
    let mut light = false; // jasna tapeta pod zegarem
    let home = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
    let (desk, spot) = crate::widgets::bare_spot(hwnd);
    let wall = match wallpaper_pixels(home) {
        Ok((px, w)) => {
            // Zegar bywa na innym monitorze niż wyspa, z osobną tapetą.
            light = if desk == home { light_spot(&px, w, screen_aspect(home), spot) }
                else { wallpaper_pixels(desk).is_ok_and(|(px, w)| light_spot(&px, w, screen_aspect(desk), spot)) };
            Score::score(&QuantizerCelebi::quantize(&px, 128).color_to_count, None, None, None)
        }
        Err(e) => {
            crate::log(&format!("Paleta z tapety: {e}"));
            vec![]
        }
    };
    let found = cfg.custom.or(wall.first().copied());
    // Bez tapety (pulpit w jednym kolorze) zostaje ostatni kolor albo bazowy fiolet: osobno wybrane części mają działać i wtedy.
    let source = found.unwrap_or_else(|| rgb(current().source));
    let p = cfg.style.palette(source).with_parts(&cfg.parts, light);
    let mut state = STATE.lock().unwrap();
    if GENERATION.load(Ordering::SeqCst) != mine {
        return false;
    }
    let before = state.replace(p);
    let changed = before != Some(p);
    let last = last_accent();
    export(&p, source, &wall);
    // Także po samym włączeniu opcji, gdy kolory zostały te same.
    static ACCENT_ON: AtomicBool = AtomicBool::new(false);
    let accent = cfg.accent && (found.is_some() || cfg.parts.windows.is_some());
    let was_on = ACCENT_ON.swap(accent, Ordering::SeqCst);
    if accent && (changed || !was_on) {
        if backup_once() {
            write_values(&accent_values(&p));
            announce_accent(hwnd.is_invalid());
        } else {
            ACCENT_ON.store(false, Ordering::SeqCst); // następne przeliczenie spróbuje znowu
        }
    } else if !cfg.accent && restore_accent(&[Some(p), before], last, was_on) {
        announce_accent(hwnd.is_invalid());
    }
    changed
}

/// Tapeta monitora. Przy osobnych tapetach na monitorach SPI_GETDESKWALLPAPER wskazuje
/// TranscodedWallpaper z dawnej, wspólnej tapety – stąd najpierw IDesktopWallpaper.
fn wallpaper_path(mon: HMONITOR) -> Option<String> {
    let exists = |p: &String| !p.is_empty() && std::path::Path::new(p).exists();
    let own = unsafe { monitor_wallpaper(mon) }.and_then(|(i, path)| {
        // Gdy oryginał usunięto, Windows rysuje z kopii Transcoded_NNN, numerowanej jak monitory w IDesktopWallpaper.
        let copy = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join(format!(r"Microsoft\Windows\Themes\Transcoded_{i:03}"));
        Some(path).filter(exists).or_else(|| Some(copy.to_string_lossy().into_owned()).filter(exists))
    });
    own.or_else(desk_wallpaper)
}

/// (numer monitora, ścieżka tapety).
unsafe fn monitor_wallpaper(mon: HMONITOR) -> Option<(u32, String)> {
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(mon, &mut mi).ok().ok()?;
        for i in 0..dw.GetMonitorDevicePathCount().ok()? {
            let id = dw.GetMonitorDevicePathAt(i).ok()?;
            let hit = dw.GetMonitorRECT(PCWSTR(id.0)).ok() == Some(mi.rcMonitor);
            let path = if hit { dw.GetWallpaper(PCWSTR(id.0)).ok() } else { None };
            CoTaskMemFree(Some(id.0 as _));
            if hit {
                let path = path?;
                let s = path.to_string().ok();
                CoTaskMemFree(Some(path.0 as _));
                return s.map(|s| (i, s));
            }
        }
        None
    }
}

/// Wspólna tapeta pulpitu; przy pokazie slajdów i Spotlight ścieżka bywa pusta – wtedy kopia, którą trzyma Windows.
fn desk_wallpaper() -> Option<String> {
    let mut buf = [0u16; 1024];
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr().cast()), Default::default());
    }
    let n = buf.iter().position(|&ch| ch == 0).unwrap_or(0);
    let path = String::from_utf16_lossy(&buf[..n]);
    if !path.is_empty() && std::path::Path::new(&path).exists() {
        return Some(path);
    }
    let t = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    t.exists().then(|| t.to_string_lossy().into_owned())
}

/// Piksele tapety pomniejszonej do 128 px (więcej nie zmienia wyniku, a kwantyzacja rośnie z liczbą pikseli).
fn wallpaper_pixels(mon: HMONITOR) -> Result<(Vec<Rgb>, usize)> {
    let path = wallpaper_path(mon).ok_or_else(|| Error::new(E_FAIL, "brak tapety"))?;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let k = 128.0 / w.max(h).max(1) as f32;
        let (sw, sh) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let stride = (sw * 3 + 3) & !3;
        let mut buf = vec![0u8; (stride * sh) as usize];
        conv.CopyPixels(std::ptr::null(), stride, &mut buf)?;
        let px = (0..sh)
            .flat_map(|y| (0..sw).map(move |x| (y * stride + x * 3) as usize))
            .map(|i| Rgb::new(buf[i + 2], buf[i + 1], buf[i]))
            .collect();
        Ok((px, sw as usize))
    }
}

fn screen_aspect(mon: HMONITOR) -> f32 {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let ok = unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool();
    let r = mi.rcMonitor;
    if ok { (r.right - r.left) as f32 / (r.bottom - r.top) as f32 } else { 16.0 / 9.0 }
}

/// Czy tapeta jest jasna tam, gdzie leży na niej tekst: domyślnie przy prawej krawędzi nad pogodą, gdzie stoi duży zegar.
/// `aspect` to proporcje ekranu, a `spot` jego część z `widgets::bare_spot`.
/// shortcut: zakłada dopasowanie „Wypełnij”; przy wyśrodkowanej małej tapecie ocenia inny kawałek.
fn light_spot(px: &[Rgb], w: usize, aspect: f32, [left, right, top, bottom]: [f32; 4]) -> bool {
    let (iw, ih) = (w as f32, (px.len() / w.max(1)) as f32);
    let (vw, vh) = (iw.min(ih * aspect), ih.min(iw / aspect)); // widoczna część obrazka
    let at = |size: f32, seen: f32, k: f32| ((size - seen) / 2.0 + seen * k) as usize;
    let luma = |x: usize, y: usize| {
        let p = &px[y * w + x];
        0.299 * p.red as f32 + 0.587 * p.green as f32 + 0.114 * p.blue as f32
    };
    let (mut sum, mut n) = (0.0, 0.0);
    for y in at(ih, vh, top)..at(ih, vh, bottom) {
        for x in at(iw, vw, left)..at(iw, vw, right) {
            sum += luma(x, y);
            n += 1.0;
        }
    }
    sum > 128.0 * n
}

// ------------------------------------------------------------------ akcent Windows

const ACCENT_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");
const DWM_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\DWM");

fn abgr(c: [u8; 3]) -> u32 {
    0xFF00_0000 | (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32
}

fn read_value(key: PCWSTR, name: PCWSTR) -> Vec<u8> {
    let mut buf = vec![0u8; 64];
    let mut len = buf.len() as u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_ANY, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    if ok.is_ok() { buf.truncate(len as usize) } else { buf.clear() }
    buf
}

fn write_value(key: PCWSTR, name: PCWSTR, kind: REG_VALUE_TYPE, data: &[u8]) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, kind.0, Some(data.as_ptr().cast()), data.len() as u32);
    }
}

const VALUES: [(PCWSTR, PCWSTR); 6] = [
    (ACCENT_KEY, w!("AccentPalette")), (ACCENT_KEY, w!("AccentColorMenu")), (ACCENT_KEY, w!("StartColorMenu")),
    (DWM_KEY, w!("AccentColor")), (DWM_KEY, w!("ColorizationColor")), (DWM_KEY, w!("ColorizationAfterglow")),
];

/// Miejsce w AccentPalette, z którego Windows bierze ramkę wybranej karty w Alt+Tab (SystemAccentColorLight2 i Dark1
/// w zasobach ShellComponents.Switcher). Tym samym odcieniem wypełnia przyciski swoich aplikacji.
const OUTLINE_DARK: usize = 1;
const OUTLINE_LIGHT: usize = 4;

fn backup_file() -> Option<std::path::PathBuf> {
    Some(backup_in(&std::path::Path::new(&std::env::var_os("APPDATA")?).join("Featherdeck")))
}

/// Do grudnia 2026 plik miał w nazwie „wyspa”. Gdy nie da się go przemianować, zostaje w użyciu: to jedyny ślad pierwotnego akcentu.
fn backup_in(dir: &std::path::Path) -> std::path::PathBuf {
    let (old, new) = (dir.join("akcent-przed-wyspa.txt"), dir.join("akcent-przed-featherdeck.txt"));
    if !new.exists() && old.exists() && std::fs::rename(&old, &new).is_err() { old } else { new }
}

/// Kopia akcentu sprzed pierwszej zmiany (heks, wartość na linijkę); wraca po wyłączeniu opcji.
/// Zwraca, czy kopia jest: bez niej akcentu nie wolno zmienić.
fn backup_once() -> bool {
    backup_file().is_some_and(|f| f.exists() || backup_to(&f))
}

fn backup_to(file: &std::path::Path) -> bool {
    let lines: Vec<String> = VALUES
        .iter()
        .map(|(k, n)| format!("{}\\{}={}", unsafe { k.to_string().unwrap_or_default() }, unsafe { n.to_string().unwrap_or_default() },
            read_value(*k, *n).iter().map(|b| format!("{b:02X}")).collect::<String>()))
        .collect();
    let saved = crate::tools::write_atomic(file, &lines.join("\r\n"));
    if let Err(e) = &saved {
        crate::log(&format!("Akcent Windows zostaje, bo nie da się zapisać jego kopii: {e}"));
    }
    saved.is_ok()
}

/// Wartości z kopii w kolejności VALUES (pusta = nie istniała); None, gdy plik jest niepełny albo uszkodzony.
fn parse_backup(text: &str) -> Option<Vec<Vec<u8>>> {
    let bytes = |hex: &str| (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect::<Option<Vec<u8>>>();
    let values = text.lines().map(|l| bytes(l.split_once('=')?.1.trim())).collect::<Option<Vec<_>>>()?;
    let size = |i: usize| if i == 0 { 32 } else { 4 };
    (values.len() == VALUES.len() && values.iter().enumerate().all(|(i, v)| v.is_empty() || v.len() == size(i))).then_some(values)
}

/// Akcent z ostatnio zapisanej palety. Po zmianie tapety przy wyłączonej wyspie tylko po nim widać, że kolor w rejestrze jest nasz.
fn last_accent() -> Option<Rgb> {
    let file = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join(r"Featherdeck\palette.json");
    let o = windows::Data::Json::JsonObject::Parse(&HSTRING::from(std::fs::read_to_string(file).ok()?)).ok()?;
    parse_hex(&o.GetNamedString(h!("windowsAccent")).ok()?.to_string())
}

/// Po wyłączeniu opcji oddaje akcent sprzed Featherdecka. Akcentu wybranego w międzyczasie w Windows nie rusza: `ours` to palety,
/// które mógł zapisać Featherdeck, `last` to akcent z poprzedniego uruchomienia, a `was_on` mówi, że zapisał którąś na pewno. Kopia znika, żeby następne włączenie zapamiętało nowy stan.
fn restore_accent(ours: &[Option<Palette>], last: Option<Rgb>, was_on: bool) -> bool {
    let Some(file) = backup_file() else { return false };
    let Some(old) = std::fs::read_to_string(&file).ok().and_then(|t| parse_backup(&t)) else { return false };
    let now = read_value(ACCENT_KEY, w!("AccentPalette"));
    let at = 4 * OUTLINE_DARK;
    let old_ours = last.is_some_and(|c| now.get(at..at + 3) == Some(&[c.red, c.green, c.blue][..]));
    if !old_ours && !ours.iter().flatten().any(|p| accent_values(p)[0] == now) {
        if was_on {
            let _ = std::fs::remove_file(file); // użytkownik ma już nowszy akcent niż w kopii
        }
        return false;
    }
    write_values(&old);
    let _ = std::fs::remove_file(file);
    true
}

/// Port Tweaks/Accent.cs: paleta ośmiu odcieni (siódmy zostaje systemowy), kolory menu Start i DWM; kolejność jak VALUES.
fn accent_values(p: &Palette) -> Vec<Vec<u8>> {
    let mut palette = read_value(ACCENT_KEY, w!("AccentPalette"));
    palette.resize(32, 0);
    for (i, t) in p.accent_tones.iter().enumerate() {
        palette[i * 4..i * 4 + 4].copy_from_slice(&[t[0], t[1], t[2], 0]);
    }
    let base = p.accent_tones[3];
    let argb = 0xC400_0000 | (base[0] as u32) << 16 | (base[1] as u32) << 8 | base[2] as u32;
    let dwords = [abgr(base), abgr(p.accent_tones[4]), abgr(base), argb, argb].map(|v| v.to_le_bytes().to_vec());
    std::iter::once(palette).chain(dwords).collect()
}

/// Wartości w kolejności VALUES; pusta usuwa wpis.
fn write_values(values: &[Vec<u8>]) {
    for ((key, name), data) in VALUES.into_iter().zip(values) {
        if data.is_empty() {
            unsafe {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name);
            }
        } else {
            write_value(key, name, if data.len() == 4 { REG_DWORD } else { REG_BINARY }, data);
        }
    }
}

/// `wait`: proces zaraz się skończy, a razem z nim wątki, które to rozgłaszają.
fn announce_accent(wait: bool) {
    let told = ["ImmersiveColorSet", "WindowsThemeElement"].map(crate::system::broadcast);
    if wait {
        told.into_iter().for_each(|t| _ = t.join());
    }
}

/// Paleta do zrzutów: z ustawień (inny profil: zmienna APPDATA), kolor i styl także z COLOR i STYLE; bez zapisu i bez akcentu Windows.
#[cfg(test)]
pub fn for_tests() {
    colors_for_tests(None);
}

// Na wątek, bo testy idą równolegle, a niektóre zmieniają kolory w trakcie.
#[cfg(test)]
thread_local! { static TEST: std::cell::Cell<Option<Palette>> = const { std::cell::Cell::new(None) }; }

#[cfg(test)]
pub fn colors_for_tests(color: Option<Rgb>) {
    let cfg = config();
    let color = color.or_else(|| parse_hex(&std::env::var("COLOR").ok()?)).or(cfg.custom).unwrap_or(Rgb::new(0x7A, 0x14, 0x20));
    let style = std::env::var("STYLE").map_or(cfg.style, |s| Style::parse(&s));
    TEST.set(Some(style.palette(color).with_parts(&cfg.parts, false)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stara_kopia_akcentu_zmienia_nazwe_i_nie_nadpisuje_nowej() {
        let dir = std::env::temp_dir().join("featherdeck-akcent");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("akcent-przed-wyspa.txt");
        std::fs::write(&old, "pierwszy").unwrap();
        assert_eq!(std::fs::read_to_string(backup_in(&dir)).unwrap(), "pierwszy");
        std::fs::write(&old, "drugi").unwrap();
        assert_eq!(std::fs::read_to_string(backup_in(&dir)).unwrap(), "pierwszy");
    }

    #[test]
    fn paleta_z_koloru() {
        let p = Palette::from_source(Rgb::new(0xB0, 0x5A, 0x3C)); // ceglasty, jak na zrzucie referencyjnym
        let lum = |c: Color| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        assert!(lum(p.surface_container) < 0.15, "ciemna powierzchnia");
        assert!(lum(p.primary) > 0.5, "jasny primary w trybie ciemnym");
        assert!(p.primary[0] > p.primary[2], "odcień źródła zachowany");
        let tl = |t: [u8; 3]| lum(t.map(|v| v as f32 / 255.0));
        assert!(p.accent_tones.windows(2).all(|w| tl(w[0]) > tl(w[1])), "tony od jasnego do ciemnego");
    }

    #[test]
    fn styl_exact() {
        let hue = |c: Color| Hct::new(parse_hex(&hex(c)).unwrap()).get_hue();
        for src in ["#7A1420", "#1E7FE8", "#3FB950", "#E8B93A", "#8A5CFF", "#808080", "#FFFFFF", "#000000"] {
            let rgb = parse_hex(src).unwrap();
            let p = Palette::exact(rgb);
            if src != "#000000" {
                assert_eq!(hex(p.fill), src, "dokładnie kolor użytkownika");
            }
            assert!(contrast(p.primary, p.surface_container_high) >= 4.4, "{src}: wskaźniki");
            assert!(contrast(p.on_fill, p.fill) >= 4.3, "{src}: tekst na wypełnieniu {}", contrast(p.on_fill, p.fill));
            assert!(contrast(p.on_secondary_container, p.secondary_container) >= 4.5, "{src}: zaznaczenie");
            assert!(contrast(p.on_card, p.card) >= 4.5 && contrast(p.on_card_variant, p.card) >= 4.4, "{src}: tekst na karcie");
            assert!(contrast(p.on_bright, p.bright) >= 4.3, "{src}: tekst na wyróżnieniu {}", contrast(p.on_bright, p.bright));
            assert!(contrast(p.bright, p.card) >= 2.0 && contrast(p.bright, p.surface) >= 4.3, "{src}: wyróżnienie na karcie {}", contrast(p.bright, p.card));
            if src != "#000000" {
                assert!(hex(p.card) == src || hex(p.bright) == src, "{src}: dokładny kolor widać na karcie albo w wyróżnieniu");
            }
            let sum = |t: [u8; 3]| t.iter().map(|&v| v as u32).sum::<u32>();
            assert!(p.accent_tones.windows(2).all(|w| sum(w[0]) >= sum(w[1])), "{src}: {:?}", p.accent_tones);
        }
        let p = Palette::exact(Rgb::new(0x7A, 0x14, 0x20));
        let d = (hue(p.primary) - hue(p.fill)).abs();
        assert!(d.min(360.0 - d) < 8.0, "ten sam odcień: {}", hex(p.primary));
        assert!(p.primary[0] - p.primary[2] > 0.4, "czerwony, nie różowy: {}", hex(p.primary));
        assert_eq!(Style::parse("fruitsalad"), Style::Exact, "dawne schematy");
    }

    /// Tekst na karcie i na wyróżnieniu musi być czytelny w każdym stylu i dla każdego koloru.
    #[test]
    fn kontrast_kart() {
        for source in COLORS.map(from_u32) {
            for (style, name) in Style::ALL {
                let p = style.palette(source);
                check(&p, &format!("{name} {source:?}"));
                for (what, a, b, min) in [
                    ("on_card", p.on_card, p.card, 4.5), ("on_card_variant", p.on_card_variant, p.card, 4.5),
                    ("on_bright", p.on_bright, p.bright, 4.5), ("bright na karcie", p.bright, p.card, 3.0), ("bright na tle", p.bright, p.surface, 3.0),
                    ("on_surface_variant", p.on_surface_variant, p.surface_container_high, 4.5),
                ] {
                    assert!(contrast(a, b) >= min, "{name} {source:?} {what}: {:.2}", contrast(a, b));
                }
            }
        }
    }

    const COLORS: [u32; 10] = [0x7A1420, 0x000000, 0xFFFFFF, 0x808080, 0xFFD400, 0x00C853, 0x2962FF, 0x5E3A1A, 0xFF7A90, 0x123456];

    fn from_u32(v: u32) -> Rgb {
        Rgb::new((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// Każda para tekst–tło i znak–tło, którą rysuje wyspa albo okno ustawień.
    fn check(p: &Palette, what: &str) {
        for (name, a, b, min) in [
            ("on_card", p.on_card, p.card, 4.5), ("on_card_variant", p.on_card_variant, p.card, 4.5), ("bright_text", p.bright_text, p.card, 4.5),
            ("on_bright", p.on_bright, p.bright, 4.5), ("on_fill", p.on_fill, p.fill, 4.5), ("on_primary", p.on_primary, p.primary, 4.5),
            ("on_secondary_container", p.on_secondary_container, p.secondary_container, 4.5),
            ("on_tertiary", p.on_tertiary, p.tertiary, 4.5), ("on_tertiary_container", p.on_tertiary_container, p.tertiary_container, 4.5),
            ("primary", p.primary, p.surface_container_high, 4.5), ("bright_surface", p.bright_surface, p.surface, 4.5),
            ("tertiary_surface", p.tertiary_surface, p.surface, 4.5), ("tertiary_surface na wierszu", p.tertiary_surface, p.surface_container_high, 4.5),
            ("suwak", p.bright_surface, p.surface_container_high, 3.0), ("suwak na karcie", p.bright_card, p.card, 3.0),
            ("znak na karcie", p.tertiary_card, p.card, 3.0), ("outline", p.outline, p.surface_container_high, 3.0),
        ] {
            assert!(contrast(a, b) >= min, "{what}, {name}: {:.2}", contrast(a, b));
        }
        for bg in [p.surface, p.surface_container_low, p.surface_container, p.surface_container_high, p.surface_container_highest] {
            for (name, fg) in [("on_surface", p.on_surface), ("on_surface_variant", p.on_surface_variant)] {
                assert!(contrast(fg, bg) >= 4.5, "{what}, {name} na {}: {:.2}", hex(bg), contrast(fg, bg));
            }
        }
    }

    /// Logo: kolory motywu albo własne. Własne tło zostaje zawsze, własna karta, dopóki widać ją na własnym tle.
    #[test]
    fn kolory_logo() {
        let all: Vec<Option<Rgb>> = std::iter::once(None).chain(COLORS.map(|x| Some(from_u32(x)))).collect();
        for (style, _) in Style::ALL {
            for source in COLORS.map(from_u32) {
                for (logo_back, logo_card) in all.iter().flat_map(|b| all.iter().map(move |k| (*b, *k))) {
                    let p = style.palette(source).with_parts(&Parts { logo_back, logo_card, ..Default::default() }, false);
                    let what = format!("{style:?} {source:?} {logo_back:?} {logo_card:?}");
                    assert!(contrast(p.logo_back, p.logo_card) >= 3.0, "{what}");
                    assert!(logo_back.is_none_or(|b| b == rgb(p.logo_back)), "{what}: tło");
                    let clash = logo_back.zip(logo_card).is_some_and(|(b, k)| contrast(c(b), c(k)) < 3.0);
                    assert!(clash || logo_card.is_none_or(|k| k == rgb(p.logo_card)), "{what}: karta");
                    if (logo_back, logo_card) == (None, None) {
                        assert_eq!((p.logo_back, p.logo_card), (p.card, p.on_card), "{what}: automatycznie");
                    }
                }
            }
        }
    }

    /// Dowolna, także gryząca się mieszanka: wybrane kolory zostają dokładnie takie, a wszystkie teksty czytelne.
    #[test]
    fn wlasne_role() {
        let all: Vec<Option<Rgb>> = std::iter::once(None).chain(COLORS.map(|x| Some(from_u32(x)))).collect();
        let n = all.len();
        for i in 0..n * n * n {
            let (card, background, bright) = (all[i % n], all[i / n % n], all[i / n / n]);
            let o = Parts { card, bright, background, accent: all[(i * 7 + 3) % n], clock: all[(i * 5 + 1) % n], ..Default::default() };
            let p = Style::ALL[i % 4].0.palette(from_u32(COLORS[i % 7])).with_parts(&o, i % 2 == 0);
            for (want, got) in [(card, p.card), (bright, p.bright), (background, p.surface), (o.accent, p.tertiary), (o.clock, p.clock)] {
                assert!(want.is_none_or(|w| w == rgb(got)), "{o:?}: {}", hex(got));
            }
            check(&p, &format!("{o:?}"));
        }
    }

    #[test]
    fn akcent_windows() {
        let base = Palette::exact(Rgb::new(0x4C, 0x7D, 0xF0));
        assert_eq!(base.with_parts(&Parts::default(), false).accent_tones, base.accent_tones, "automatycznie jak dotąd");
        for v in COLORS {
            let p = base.with_parts(&Parts { windows: Some(from_u32(v)), ..Default::default() }, false);
            let shade = |i: usize| p.accent_tones[i].map(|v| v as f32 / 255.0);
            for (i, ink) in [(OUTLINE_DARK, [0.0; 3]), (OUTLINE_LIGHT, [1.0; 3])] {
                assert!(contrast(shade(i), ink) >= 4.5, "{v:06X}: tekst na przycisku Windows");
                assert!(contrast(c(from_u32(v)), ink) < 4.5 || rgb(shade(i)) == from_u32(v), "{v:06X}: ramka w wybranym kolorze");
            }
            assert_eq!((p.card, p.bright, p.surface), (base.card, base.bright, base.surface), "wygląd wyspy bez zmian");
        }
        // Ciemna czerwień rozjaśnia się do czerwieni, nie do różu.
        let red = base.with_parts(&Parts { windows: Some(Rgb::new(0x7A, 0x14, 0x20)), ..Default::default() }, false).accent_tones[OUTLINE_DARK];
        assert!(red[0] as i32 - red[2] as i32 > 90, "{red:?}");
    }

    #[test]
    fn kopia_akcentu() {
        let line = |v: &str| format!("Klucz\\Nazwa={v}");
        let file = |first: &str| std::iter::once(line(first)).chain((0..5).map(|_| line("203040FF"))).collect::<Vec<_>>().join("\r\n");
        let good = parse_backup(&file(&"0A".repeat(32))).unwrap();
        assert_eq!((good[0].clone(), good[5].clone()), (vec![10; 32], vec![0x20, 0x30, 0x40, 0xFF]));
        assert_eq!(parse_backup(&file("")).unwrap()[0], Vec::<u8>::new(), "wartości wcześniej nie było");
        for bad in [String::new(), line("203040FF"), file("0A"), file(&"€".repeat(8)), file(&"0A".repeat(32)).replace('=', ":")] {
            assert_eq!(parse_backup(&bad), None, "{bad}");
        }
    }

    #[test]
    fn bez_kopii_akcentu_nie_ma_zmiany() {
        let dir = std::env::temp_dir().join(format!("akcent-{}", std::process::id()));
        std::fs::write(&dir, "plik zamiast folderu").unwrap();
        assert!(!backup_to(&dir.join("kopia.txt")), "nie ma gdzie zapisać");
        std::fs::remove_file(&dir).unwrap();
        assert!(backup_to(&dir.join("kopia.txt")));
        assert!(parse_backup(&std::fs::read_to_string(dir.join("kopia.txt")).unwrap()).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Włączenie i wyłączenie opcji na podstawionym rejestrze. Podmienia HKCU i APPDATA całego procesu, więc osobno:
    /// `cargo test -- --ignored przywracanie_akcentu`.
    #[test]
    #[ignore = "podmienia HKCU i APPDATA procesu"]
    fn przywracanie_akcentu() {
        let dir = std::env::temp_dir().join("featherdeck-test-akcent");
        let _ = std::fs::remove_dir_all(&dir);
        let mut fake = HKEY::default();
        unsafe {
            std::env::set_var("APPDATA", &dir);
            RegCreateKeyW(HKEY_CURRENT_USER, w!(r"Software\Featherdeck.Test"), &mut fake).ok().unwrap();
            RegOverridePredefKey(HKEY_CURRENT_USER, Some(fake)).ok().unwrap();
        }
        let read = || VALUES.map(|(k, n)| read_value(k, n)).to_vec();
        let (blue, red) = (Palette::exact(Rgb::new(0x1E, 0x7F, 0xE8)), Palette::exact(Rgb::new(0x9B, 0x14, 0x36)));
        // Paleta i kolory użytkownika; ostatniej wartości na świeżym koncie nie ma.
        let user: Vec<Vec<u8>> = vec![(1..=32).collect(), vec![1, 2, 3, 255], vec![4, 5, 6, 255], vec![7, 8, 9, 255], vec![1, 1, 1, 196], vec![]];
        let result = std::panic::catch_unwind(|| {
            write_values(&user);
            assert_eq!(read(), user);
            backup_once();
            write_values(&accent_values(&blue));
            backup_once(); // kolejny kolor nie nadpisuje kopii
            write_values(&accent_values(&red));
            assert_eq!(read()[0][28..], user[0][28..], "ósmy odcień zostaje systemowy");
            assert!(!restore_accent(&[Some(blue)], None, false), "akcent spoza Featherdecka zostaje");
            let [r, g, b] = red.accent_tones[OUTLINE_DARK];
            assert!(restore_accent(&[Some(blue)], Some(Rgb::new(r, g, b)), false), "kolor zapisany przez poprzednie uruchomienie");
            backup_once();
            write_values(&accent_values(&red));
            assert!(restore_accent(&[Some(blue), Some(red)], None, true));
            assert_eq!(read(), user);
            assert!(!restore_accent(&[Some(blue), Some(red)], None, true), "drugi raz nie ma czego przywracać");
            // Akcent zmieniony w Windows przy włączonej opcji: zostaje, a następne wyłączenie wraca do niego, nie do starej kopii.
            let picked: Vec<Vec<u8>> = user.iter().map(|v| v.iter().map(|b| b ^ 0x55).collect()).collect();
            backup_once();
            write_values(&picked);
            assert!(!restore_accent(&[Some(blue)], None, true));
            backup_once();
            write_values(&accent_values(&blue));
            assert!(restore_accent(&[Some(blue)], None, true));
            assert_eq!(read()[0], picked[0]);
        });
        unsafe {
            let _ = RegOverridePredefKey(HKEY_CURRENT_USER, None);
            let _ = RegCloseKey(fake);
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\Featherdeck.Test"));
        }
        let _ = std::fs::remove_dir_all(&dir);
        result.unwrap();
    }

    #[test]
    fn jasnosc_i_zabarwienie_tla() {
        let red = Rgb::new(0x9B, 0x14, 0x36);
        let at = |light: f64, tint: f64| Palette::exact(red).with_parts(&Parts { light, tint, ..Default::default() }, false);
        assert_eq!(at(0.0, 0.0), Palette::exact(red), "zero niczego nie zmienia");
        let hct = |p: &Palette| Hct::new(rgb(p.surface));
        for i in -20..=20 {
            for tint in [-1.0, 0.0, 1.0] {
                check(&at(i as f64 / 20.0, tint), &format!("jasność {i}, zabarwienie {tint}"));
            }
        }
        assert!(hct(&at(0.2, 0.0)).get_tone() > hct(&at(0.0, 0.0)).get_tone() && hct(&at(-0.5, 0.0)).get_tone() < hct(&at(0.0, 0.0)).get_tone());
        assert!(hct(&at(0.1, 1.0)).get_chroma() > 20.0 && hct(&at(0.1, -1.0)).get_chroma() < 3.0);
        // Automatyczny zegar pasuje do tapety także wtedy, gdy karta jest jasna.
        let white = Parts { card: Some(Rgb::new(255, 255, 255)), ..Default::default() };
        assert!(contrast(Palette::exact(red).with_parts(&white, true).clock, [1.0; 3]) >= 4.0);
    }

    #[test]
    fn jasnosc_pod_zegarem() {
        // Obrazek 128×32 na ekranie 2:1: widać środkowe 64 kolumny, więc zegar stoi przy kolumnie 95, a nie 127.
        let wall = |clock: u8, rest: u8| (0..32 * 128).map(|i| if (88..96).contains(&(i % 128)) { clock } else { rest }).map(|v| Rgb::new(v, v, v)).collect::<Vec<_>>();
        let corner = [0.92, 1.0, 0.65, 0.87];
        assert!(light_spot(&wall(220, 10), 128, 2.0, corner));
        assert!(!light_spot(&wall(10, 220), 128, 2.0, corner));
        assert!(light_spot(&wall(10, 220), 128, 2.0, [0.0, 0.08, 0.65, 0.87]), "zegar po lewej ma własną część tapety");
        assert!(!light_spot(&[], 0, 2.0, corner));
    }

    #[test]
    fn kolor_z_ustawien() {
        assert_eq!(parse_hex("#FF8A5CFF"), Some(Rgb::new(0x8A, 0x5C, 0xFF)), "z kanałem alfa z okna ustawień");
        assert_eq!(parse_hex("#336699"), Some(Rgb::new(0x33, 0x66, 0x99)));
        assert_eq!(parse_hex("zly"), None);
        assert_eq!(parse_hex("a€€b"), None, "osiem bajtów, ale nie osiem znaków");
        assert_ne!(Style::Mixed.palette(Rgb::new(0xB0, 0x5A, 0x3C)), Style::Pastel.palette(Rgb::new(0xB0, 0x5A, 0x3C)));
    }

    /// Mieszanki, w których poprawka pod jedno tło psuła kontrast z drugim, i jasne wyróżnienie dobrane do ciemnej karty.
    #[test]
    fn role_na_granicy() {
        let role = |style: Style, src: u32, o: Parts| style.palette(from_u32(src)).with_parts(&o, false);
        let part = |v: u32| Some(from_u32(v));
        check(&role(Style::Gray, 0x9F55CB, Parts { background: part(0x0E7FAF), accent: part(0x2FCE23), ..Default::default() }), "tło na granicy czerni i bieli");
        check(&role(Style::Mixed, 0x28C3DC, Parts { background: part(0xFA647F), bright: part(0xDCE801), light: -0.2, ..Default::default() }), "przyciemniony róż");
        let p = role(Style::Exact, 0xE5484D, Parts { card: part(0x9B1436), ..Default::default() });
        assert!(p.bright[0] - p.bright[2] < 0.1, "z czerwieni nie robi się róż: {}", hex(p.bright));
    }

    #[test]
    #[ignore = "czyta tapetę"]
    fn paleta_z_tapety() {
        unsafe { CoIncrementMTAUsage().unwrap() };
        let (mon, spot) = crate::widgets::bare_spot(HWND::default());
        eprintln!("tapeta {:?}", wallpaper_path(mon));
        let (px, w) = wallpaper_pixels(mon).unwrap();
        eprintln!("jasna pod zegarem: {}", light_spot(&px, w, screen_aspect(mon), spot));
        let p = Palette::exact(Score::score(&QuantizerCelebi::quantize(&px, 128).color_to_count, None, None, None)[0]);
        let hex = |c: Color| format!("#{:02X}{:02X}{:02X}", (c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8);
        eprintln!("źródło {} primary {} kontener {} powierzchnia {}", hex(p.source), hex(p.primary), hex(p.primary_container), hex(p.surface_container));
    }
}
