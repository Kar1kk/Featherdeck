//! Co i gdzie stoi na tapecie: ustawienia widżetów i układ kolumny, bez rysowania.
//! Podgląd w oknie ustawień liczy to samo (`DeskLayout` w SettingsUi/Pages.Widgets.cs), więc zmieniaj oba naraz.

use crate::ui::{Rect, rect};
use windows::{Data::Json::JsonObject, core::*};

pub const W: f32 = 440.0;
pub const G: f32 = 12.0;
pub const STAT_W: f32 = 132.0;
pub const STAT_H: f32 = 120.0;
/// Trzy wskaźniki jeden pod drugim i kalendarz obok nich.
const TOP_H: f32 = 3.0 * STAT_H + 2.0 * G;
const CALENDAR_H: f32 = 320.0; // kalendarz bez wskaźników, na całą szerokość
const MEDIA_H: f32 = 88.0;
pub const CLOCK_H: f32 = 118.0; // jedna linia zegara
const DATE_H: f32 = 42.0; // pigułka z datą i odstęp pod nią
const WEATHER_H: f32 = 128.0;
pub const TODO_TOP: f32 = 56.0; // nagłówek karty zadań
pub const TODO_ROW: f32 = 30.0;
const TODO_MOST: usize = 6;
const TODO_LEAST: usize = 3; // zanim zadania zejdą poniżej tylu wierszy, ustępuje kalendarz

/// Kolejność od góry; zegar i pogoda trzymają się dołu ekranu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Stats,
    Calendar,
    Media,
    Todo,
    Clock,
    Weather,
}
use Part::*;

/// Klucz w `Widgets` i wartość domyślna.
const KEYS: [(Part, &str, bool); 6] = [
    (Stats, "ShowStats", true), (Calendar, "ShowCalendar", true), (Media, "ShowMedia", false),
    (Todo, "ShowTodo", false), (Clock, "ShowClock", true), (Weather, "ShowWeather", true),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Włączone części w kolejności z góry na dół; pusto = okna nie ma.
    pub parts: Vec<Part>,
    pub left: bool,
    /// Nazwa monitora z Windows; pusta albo nieobecna = monitor wyspy.
    pub screen: String,
    pub size: f32,
    /// Krycie kart; 0 = bez tła, tekst wprost na tapecie.
    pub cards: f32,
    /// Godzina w jednej linii.
    pub line: bool,
    pub hour12: bool,
}

/// `Widgets` z ustawień; brak klucza albo zła wartość = domyślna.
pub fn config(w: Option<&JsonObject>) -> Config {
    let flag = |k: &str, or: bool| w.and_then(|w| w.GetNamedBoolean(&HSTRING::from(k)).ok()).unwrap_or(or);
    let text = |k: &str| w.and_then(|w| w.GetNamedString(&HSTRING::from(k)).ok()).unwrap_or_default().to_string();
    Config {
        parts: KEYS.iter().filter(|k| flag("Desktop", true) && flag(k.1, k.2)).map(|k| k.0).collect(),
        left: text("Side") == "left",
        screen: text("Screen"),
        size: match text("Size").as_str() { "small" => 0.8, "large" => 1.25, _ => 1.0 },
        cards: match text("Cards").as_str() { "glass" => 0.72, "none" => 0.0, _ => 1.0 },
        line: text("ClockStyle") == "line",
        hour12: flag("Hour12", false),
    }
}

/// Miejsca części w kolumnie `W` × `height`. Gdy się nie mieszczą, najpierw skraca się lista zadań, a potem części
/// ustępują po kolei: kalendarz, wskaźniki, muzyka, zadania, pogoda. `parts` to włączone części, które mają co pokazać.
pub fn layout(cfg: &Config, parts: &[Part], todos: usize, height: f32) -> Vec<(Part, Rect)> {
    let (mut on, mut out) = (parts.to_vec(), Vec::new());
    let clock_h = DATE_H + if cfg.line { CLOCK_H } else { 2.0 * CLOCK_H };
    let most = todos.clamp(1, TODO_MOST);
    'fit: for drop in [None, Some(Calendar), Some(Stats), Some(Media), Some(Todo), Some(Weather)] {
        if let Some(p) = drop {
            if !on.contains(&p) || on.len() == 1 {
                continue;
            }
            on.retain(|x| *x != p);
            // Same wskaźniki i zegar mieszczą się obok siebie, więc nie muszą się układać w rząd.
            if p == Calendar && !cfg.line && on.starts_with(&[Stats, Clock]) {
                let bottom = if on.contains(&Weather) { height - WEATHER_H - G } else { height };
                if bottom >= TOP_H {
                    out = stack(&on[1..], 0, clock_h, height).0;
                    out.iter_mut().filter(|p| p.0 == Clock).for_each(|p| p.1.right = W - STAT_W - G);
                    out.push((Stats, rect(W - STAT_W, 0.0, STAT_W, TOP_H)));
                    break;
                }
            }
        }
        let least = if on.contains(&Calendar) { most.min(TODO_LEAST) } else { 1 };
        for rows in (least..=most).rev() {
            let (places, fits) = stack(&on, rows, clock_h, height);
            out = places;
            if fits {
                break 'fit;
            }
        }
    }
    if cfg.left {
        for (_, r) in &mut out {
            (r.left, r.right) = (W - r.right, W - r.left);
        }
    }
    out
}

/// Części od góry, zegar i pogoda od dołu; drugi wynik mówi, czy się nie zderzają.
fn stack(on: &[Part], rows: usize, clock_h: f32, height: f32) -> (Vec<(Part, Rect)>, bool) {
    let both = on.contains(&Stats) && on.contains(&Calendar);
    let (mut out, mut top, mut bottom) = (Vec::new(), 0.0, height + G);
    if both {
        out.push((Stats, rect(W - STAT_W, 0.0, STAT_W, TOP_H)));
    }
    for &p in on {
        let (w, h) = match p {
            Clock | Weather => continue,
            Stats if both => continue,
            Calendar if both => (W - STAT_W - G, TOP_H),
            Stats => (W, STAT_H),
            Calendar => (W, CALENDAR_H),
            Media => (W, MEDIA_H),
            Todo => (W, TODO_TOP + rows as f32 * TODO_ROW + G),
        };
        out.push((p, rect(0.0, top, w, h)));
        top += h + G;
    }
    for (p, h) in [(Weather, WEATHER_H), (Clock, clock_h)] {
        if on.contains(&p) {
            out.push((p, rect(0.0, bottom - G - h, W, h)));
            bottom -= G + h;
        }
    }
    (out, top <= bottom && bottom >= 0.0)
}

/// Część ekranu (lewa, prawa, góra, dół; 0–1), w której tekst leży wprost na tapecie: od jej jasności zależy jego kolor.
pub fn bare_spot(cfg: &Config) -> [f32; 4] {
    let (l, t, b) = match cfg {
        _ if cfg.cards == 0.0 => (0.87, 0.02, 0.98),
        _ if cfg.parts.contains(&Weather) => (0.92, 0.65, 0.87),
        _ => (0.92, 0.74, 0.97),
    };
    if cfg.left { [0.0, 1.0 - l, t, b] } else { [l, 1.0, t, b] }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn from_json(json: &str) -> Config {
        config(Some(&JsonObject::Parse(&HSTRING::from(json)).unwrap()))
    }

    const ALL: [Part; 6] = [Stats, Calendar, Media, Todo, Clock, Weather];

    #[test]
    fn ustawienia_widzetow() {
        let usual = Config { parts: vec![Stats, Calendar, Clock, Weather], left: false, screen: String::new(), size: 1.0, cards: 1.0, line: false, hour12: false };
        assert_eq!(config(None), usual);
        assert_eq!(from_json("{}"), usual);
        assert_eq!(from_json(r#"{"Desktop": "nie", "ShowStats": 0, "ShowTodo": "tak", "Side": 1, "Screen": null, "Size": "ogromny", "Cards": [], "ClockStyle": true, "Hour12": "x"}"#), usual, "złe typy");
        assert!(from_json(r#"{"Desktop": false, "ShowTodo": true}"#).parts.is_empty(), "główny przełącznik gasi wszystko");
        assert!(from_json(r#"{"ShowStats": false, "ShowCalendar": false, "ShowClock": false, "ShowWeather": false}"#).parts.is_empty());
        let set = from_json(r#"{"ShowStats": false, "ShowTodo": true, "ShowMedia": true, "Side": "left", "Screen": "\\\\.\\DISPLAY2", "Size": "small", "Cards": "none", "ClockStyle": "line", "Hour12": true}"#);
        assert_eq!(set, Config { parts: ALL[1..].to_vec(), left: true, screen: r"\\.\DISPLAY2".into(), size: 0.8, cards: 0.0, line: true, hour12: true });
    }

    /// Dla każdego zestawu części, wysokości, strony i zegara: nic nie wystaje, nic na siebie nie zachodzi i nie ma dziur.
    #[test]
    fn uklad_bez_dziur_i_nakladania() {
        for mask in 1..64u32 {
            let parts: Vec<Part> = ALL.iter().enumerate().filter(|(i, _)| mask & 1 << i != 0).map(|p| *p.1).collect();
            for height in [320.0, 420.0, 535.0, 536.0, 600.0, 688.0, 800.0, 1000.0, 1376.0] {
                for (line, left, todos) in [(false, false, 0), (true, false, 2), (false, true, 40), (true, true, 4)] {
                    let cfg = Config { line, left, ..config(None) };
                    let out = layout(&cfg, &parts, todos, height);
                    let what = format!("{parts:?} {height} {line} {left} {todos}: {out:?}");
                    assert!(!out.is_empty() && out.iter().all(|p| parts.contains(&p.0)), "{what}");
                    for (i, (_, a)) in out.iter().enumerate() {
                        assert!(a.left >= 0.0 && a.right <= W && a.top >= 0.0 && a.bottom <= height, "wystaje: {what}");
                        for (_, b) in &out[i + 1..] {
                            assert!(a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top, "zachodzi: {what}");
                        }
                    }
                    // Zegar i pogoda stoją na dole, reszta na górze, a w obu grupach odstęp to zawsze G.
                    for top in [true, false] {
                        let mut group: Vec<Rect> = out.iter().filter(|p| matches!(p.0, Clock | Weather) != top).map(|p| p.1).collect();
                        group.sort_by(|a, b| a.top.total_cmp(&b.top));
                        let Some(edge) = (if top { group.first().map(|r| r.top) } else { group.last().map(|r| height - r.bottom) }) else { continue };
                        assert!(edge.abs() < 0.01, "odstaje od krawędzi: {what}");
                        for w in group.windows(2) {
                            assert!((w[1].top - w[0].bottom - G).abs() < 0.01 || w[0].top == w[1].top, "dziura: {what}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn uklad_domyslny_i_niski() {
        let cfg = config(None);
        let at = |parts: &[Part], todos, height, p: Part| layout(&cfg, parts, todos, height).into_iter().find(|x| x.0 == p).map(|x| x.1);
        // Miejsca sprzed dodania ustawień: komu nic się nie przestawiło, temu nic się nie przesunęło.
        assert_eq!(at(&cfg.parts, 0, 1000.0, Stats), Some(rect(308.0, 0.0, 132.0, 384.0)));
        assert_eq!(at(&cfg.parts, 0, 1000.0, Calendar), Some(rect(0.0, 0.0, 296.0, 384.0)));
        assert_eq!(at(&cfg.parts, 0, 1000.0, Clock).unwrap().top, 582.0);
        assert_eq!(at(&cfg.parts, 0, 688.0, Calendar), None);
        assert_eq!(at(&cfg.parts, 0, 688.0, Stats), Some(rect(308.0, 0.0, 132.0, 384.0)));
        assert_eq!(at(&cfg.parts, 0, 688.0, Clock), Some(rect(0.0, 270.0, 296.0, 278.0)));
        // Zadania najpierw tracą wiersze, potem ustępuje kalendarz, a wtedy wiersze wracają.
        let rows = |h| at(&ALL, 9, h, Todo).map(|r| ((r.bottom - r.top - TODO_TOP - G) / TODO_ROW) as i32);
        assert_eq!((rows(1376.0), rows(1100.0), at(&ALL, 9, 1100.0, Calendar).is_some()), (Some(6), Some(3), true));
        assert_eq!((rows(1000.0), at(&ALL, 9, 1000.0, Calendar)), (Some(6), None));
        let low: Vec<Part> = layout(&cfg, &ALL, 9, 656.0).iter().map(|p| p.0).collect();
        assert_eq!(low, [Media, Todo, Weather, Clock], "1080p przy skali 150%: ustępuje to, co włączone fabrycznie");
        assert_eq!(layout(&cfg, &ALL, 9, 300.0).iter().map(|p| p.0).collect::<Vec<_>>(), [Clock], "zegar zostaje ostatni");
    }
}
