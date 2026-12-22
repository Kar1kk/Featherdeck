//! Skróty klawiszowe czatu i prawego panelu oraz otwieranie panelu dojechaniem myszą do krawędzi ekranu (`Panels`
//! w ustawieniach; `Left` to dawny lewy panel, dziś czat na wyspie, i liczy się z niego tylko `Key`).
//! Krawędź sprawdza rzadki odczyt położenia kursora: hak myszy budziłby proces przy każdym ruchu,
//! a okno przy krawędzi zabierałoby kliknięcia paskom przewijania i przyciskowi zamykania.

use crate::{bar, side, taskbar::Side};
use std::{cell::RefCell, time::{Duration, Instant}};
use windows::{
    Data::Json::JsonObject, Win32::Foundation::*, Win32::Graphics::Gdi::*, Win32::UI::HiDpi::GetDpiForWindow,
    Win32::UI::Input::KeyboardAndMouse::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const TIMER_EDGE: usize = 40;
/// Okno ustawień zniknęło w trakcie nagrywania skrótu: skróty wracają same.
pub const TIMER_RECORD: usize = 41;
const RECORD_MS: u32 = 15_000; // dłużej niż trwa nagrywanie w ustawieniach (10 s)

// Polecenia okna ustawień (Store.CmdHotkeys*).
const CMD_OFF: usize = 8;
const CMD_ON: usize = 9;
const CMD_STATUS: usize = 10;
/// Odróżnia odpowiedź „nic nie jest zajęte” od braku odpowiedzi.
const STATUS_OK: isize = 0x100;

const IDLE_MS: u32 = 100;
const NEAR_MS: u32 = 25; // kursor czeka przy krawędzi
/// Za krawędzią jest drugi monitor: kursor się na niej nie zatrzymuje, więc pas musi być szerszy (DIP).
const SOFT: f32 = 12.0;

// Numery skrótów i ich bity w odpowiedzi na CMD_STATUS (tak samo w Pages.Panels.cs).
const CHAT: usize = 0;
const PANEL: usize = 1;

/// Klawisze poza literami, cyframi, F1–F24 i Num0–Num9. Ta sama lista jest w Core/Hotkey.cs (pilnuje tego test).
const KEYS: &[(&str, u32)] = &[
    ("Pause", 0x13), ("Space", 0x20), ("PageUp", 0x21), ("PageDown", 0x22), ("End", 0x23), ("Home", 0x24),
    ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28), ("Insert", 0x2D), ("Delete", 0x2E), ("ScrollLock", 0x91),
    (";", 0xBA), ("=", 0xBB), (",", 0xBC), ("-", 0xBD), (".", 0xBE), ("/", 0xBF), ("`", 0xC0), ("[", 0xDB), ("\\", 0xDC), ("]", 0xDD), ("'", 0xDE),
];

type Hotkey = (HOT_KEY_MODIFIERS, u32);

#[derive(Clone, Debug, PartialEq)]
struct Zone {
    edge: bool,
    from: f64, // % wysokości ekranu
    to: f64,
}

struct Access {
    keys: [Option<Hotkey>; 2],
    zone: Zone,
    delay: Duration,
    edge: Edge,
    /// To samo dla schowanego doku i schowanej góry ekranu.
    dock: Edge,
    top: Edge,
    busy: isize, // bity w kolejności `keys`
    recording: bool,
    every: u32, // bieżący odstęp zegara; 0 = nie działa
}

thread_local! {
    static STATE: RefCell<Access> = RefCell::new(Access {
        keys: [None; 2], zone: zone(None), delay: Duration::ZERO, edge: Edge::Used, dock: Edge::Used, top: Edge::Used, busy: 0, recording: false, every: 0,
    });
}

// ------------------------------------------------------------------ ustawienia

fn vk(name: &str) -> Option<u32> {
    let number = |prefix: &str| name.get(..prefix.len()).filter(|p| p.eq_ignore_ascii_case(prefix)).and_then(|_| name[prefix.len()..].parse::<u32>().ok());
    match name.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase() as u32),
        _ => number("F").filter(|n| (1..=24).contains(n)).map(|n| 0x6F + n)
            .or_else(|| number("Num").filter(|n| *n <= 9).map(|n| 0x60 + n))
            .or_else(|| KEYS.iter().find(|k| k.0.eq_ignore_ascii_case(name)).map(|k| k.1)),
    }
}

/// Skrót zapisany jak „Win+Alt+N”; None = nieznany albo taki, który przeszkadzałby w pisaniu.
fn hotkey(text: &str) -> Option<Hotkey> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = vk(parts.pop()?)?;
    let mut mods = HOT_KEY_MODIFIERS(0);
    for m in parts {
        mods |= match m.to_ascii_lowercase().as_str() { "win" => MOD_WIN, "ctrl" => MOD_CONTROL, "alt" => MOD_ALT, "shift" => MOD_SHIFT, _ => return None };
    }
    let alone = matches!(key, 0x13 | 0x91 | 0x7C..=0x87); // Pause, ScrollLock, F13–F24
    let types = matches!(key, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0xBA..=0xDE);
    let alt_gr = mods.contains(MOD_CONTROL | MOD_ALT) && !mods.contains(MOD_WIN); // Ctrl+Alt+A to „ą”
    let strong = mods.0 & !MOD_SHIFT.0 != 0; // sam Shift zabrałby wielkie litery
    ((alone || strong) && !(types && alt_gr)).then_some((mods, key))
}

// Brak klucza albo zła wartość = domyślna.

fn keys(all: Option<&JsonObject>) -> [Option<Hotkey>; 2] {
    [(h!("Left"), "Win+Alt+A"), (h!("Right"), "Win+Alt+N")].map(|(name, key)| {
        let text = all.and_then(|p| p.GetNamedObject(name).ok()?.GetNamedString(h!("Key")).ok()).map(|k| k.to_string());
        match text.as_deref() { Some("") => None, t => t.and_then(hotkey).or_else(|| hotkey(key)) }
    })
}

fn zone(all: Option<&JsonObject>) -> Zone {
    let o = all.and_then(|p| p.GetNamedObject(h!("Right")).ok());
    let number = |k: &HSTRING, or: f64| o.as_ref().and_then(|o| o.GetNamedNumber(k).ok()).unwrap_or(or);
    let from = number(h!("From"), 0.0).clamp(0.0, 95.0);
    Zone {
        edge: o.as_ref().and_then(|o| o.GetNamedBoolean(h!("Edge")).ok()).unwrap_or(true),
        from,
        to: number(h!("To"), 20.0).clamp(from + 5.0, 100.0),
    }
}

/// Start i zmiana ustawień.
pub fn reload(hwnd: HWND) {
    let all = crate::settings().and_then(|o| o.GetNamedObject(h!("Panels")).ok());
    let delay = all.as_ref().and_then(|p| p.GetNamedNumber(h!("Delay")).ok()).unwrap_or(250.0).clamp(0.0, 2000.0);
    STATE.with_borrow_mut(|s| (s.keys, s.zone, s.delay) = (keys(all.as_ref()), zone(all.as_ref()), Duration::from_millis(delay as u64)));
    register(hwnd);
    watch(hwnd);
}

// ------------------------------------------------------------------ skróty

fn register(hwnd: HWND) {
    STATE.with_borrow_mut(|s| {
        let mut busy = 0;
        for id in 0..s.keys.len() {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), id as i32 + 1);
            }
        }
        for (id, key) in s.keys.iter().enumerate().filter(|_| !s.recording) {
            let Some((mods, key)) = *key else { continue };
            if unsafe { RegisterHotKey(Some(hwnd), id as i32 + 1, mods | MOD_NOREPEAT, key) }.is_err() {
                busy |= 1 << id;
            }
        }
        if busy & !s.busy != 0 {
            crate::log("Skrót czatu albo panelu jest zajęty przez inny program (Ustawienia, Panels)");
        }
        s.busy = busy;
    });
}

pub fn pressed(id: usize) {
    match id.wrapping_sub(1) {
        CHAT => crate::toggle_chat(true),
        PANEL => side::toggle(),
        _ => {}
    }
}

/// Polecenia okna ustawień. Na czas nagrywania skróty są wyrejestrowane, bo inaczej klawisze trafiałyby
/// tutaj, a nie do pola nagrywania.
pub fn command(hwnd: HWND, cmd: usize) -> LRESULT {
    match cmd {
        CMD_OFF | CMD_ON => record(hwnd, cmd == CMD_OFF),
        // Program, który zajmował skrót, mógł się w międzyczasie zamknąć.
        CMD_STATUS if STATE.with_borrow(|s| s.busy != 0) => register(hwnd),
        CMD_STATUS => {}
        _ => return LRESULT(0),
    }
    LRESULT(STATUS_OK | STATE.with_borrow(|s| s.busy))
}

pub fn record(hwnd: HWND, on: bool) {
    STATE.with_borrow_mut(|s| s.recording = on);
    unsafe {
        if on {
            SetTimer(Some(hwnd), TIMER_RECORD, RECORD_MS, None);
        } else {
            let _ = KillTimer(Some(hwnd), TIMER_RECORD);
        }
    }
    register(hwnd);
}

// ------------------------------------------------------------------ krawędź ekranu

#[derive(Clone, Copy, PartialEq, Debug)]
enum Edge {
    Out,
    Waiting(Instant),
    /// Panel (albo dok) już się otworzył albo ktoś tu klika: znów zadziała dopiero po odjechaniu kursora.
    Used,
}

impl Edge {
    /// Następny stan i czy otworzyć panel.
    fn next(self, inside: bool, busy: bool, now: Instant, delay: Duration) -> (Self, bool) {
        let since = if let Self::Waiting(t) = self { t } else { now };
        match self {
            _ if !inside => (Self::Out, false),
            Self::Used => (Self::Used, false),
            _ if busy => (Self::Used, false),
            _ if now.duration_since(since) >= delay => (Self::Used, true),
            _ => (Self::Waiting(since), false),
        }
    }
}

/// Środek górnej krawędzi, który wysuwa wyspę (w % szerokości). Dalej na boki są karty przeglądarki i przycisk zamykania okna.
const TOP_ZONE: (f64, f64) = (40.0, 60.0);
/// Róg reaguje tylko wtedy, gdy ma widoczną kreskę (%).
const CORNER: f64 = 4.0;

/// Czy kursor jest przy środku górnej krawędzi albo przy rogu z kreską, nie dalej niż `depth` pikseli.
pub fn at_top(p: POINT, m: RECT, depth: i32) -> bool {
    let at = (p.x - m.left) as f64 * 100.0 / (m.right - m.left).max(1) as f64;
    at_middle(p, m, depth) || (0..depth).contains(&(p.y - m.top)) && {
        let (left, right) = bar::lines();
        left && at <= CORNER || right && at >= 100.0 - CORNER
    }
}

/// Sam środek górnej krawędzi, bez rogów.
pub fn at_middle(p: POINT, m: RECT, depth: i32) -> bool {
    let at = (p.x - m.left) as f64 * 100.0 / (m.right - m.left).max(1) as f64;
    (0..depth).contains(&(p.y - m.top)) && (TOP_ZONE.0..=TOP_ZONE.1).contains(&at)
}

/// Czy punkt leży w pasie `depth` pikseli przy krawędzi monitora, w podanej części jej długości (od–do w %).
pub fn in_zone(p: POINT, m: RECT, depth: i32, (side, from, to): (Side, f64, f64)) -> bool {
    let (away, at, len) = match side {
        Side::Bottom => (m.bottom - 1 - p.y, p.x - m.left, m.right - m.left),
        Side::Left => (p.x - m.left, p.y - m.top, m.bottom - m.top),
        Side::Right => (m.right - 1 - p.x, p.y - m.top, m.bottom - m.top),
    };
    (0..depth).contains(&away) && (0..len).contains(&at) && (from..=to).contains(&(at as f64 * 100.0 / len as f64))
}

/// Czy tuż za krawędzią (None = górną) zaczyna się inny monitor.
fn neighbour(m: RECT, side: Option<Side>) -> bool {
    let strip = match side {
        None => RECT { top: m.top - 1, bottom: m.top, ..m },
        Some(Side::Bottom) => RECT { top: m.bottom, bottom: m.bottom + 1, ..m },
        Some(Side::Left) => RECT { left: m.left - 1, right: m.left, ..m },
        Some(Side::Right) => RECT { left: m.right, right: m.right + 1, ..m },
    };
    !unsafe { MonitorFromRect(&strip, MONITOR_DEFAULTTONULL) }.is_invalid()
}

pub fn mouse_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

/// Włącza zegar tylko wtedy, gdy jest na co czekać: przy grze i pełnym ekranie nie działa.
pub fn watch(hwnd: HWND) {
    let on = crate::with_app(|a| a.hidden) == Some(false);
    STATE.with_borrow_mut(|s| {
        if !on || !(s.zone.edge || bar::auto_hides() || crate::top_hides()) {
            (s.every, s.edge, s.dock, s.top) = (0, Edge::Used, Edge::Used, Edge::Used); // po powrocie kursor może już stać przy krawędzi
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_EDGE);
            }
        } else if s.every == 0 {
            s.every = IDLE_MS;
            unsafe { SetTimer(Some(hwnd), TIMER_EDGE, IDLE_MS, None) };
        }
    });
}

pub fn poll(hwnd: HWND) {
    // Ekran blokady albo pytanie UAC: kursora tu nie ma, więc wysunięte rzeczy mogą się schować.
    let p = crate::cursor().unwrap_or(POINT { x: i32::MIN / 2, y: i32::MIN / 2 });
    let m = side::monitor(hwnd).rcMonitor;
    let soft = (SOFT * unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0) as i32;
    bar::check_away(p);
    crate::check_drag();
    crate::check_top(p);
    let at_top = crate::top_tucked() && at_top(p, m, soft) && (at_top(p, m, 1) || neighbour(m, None));
    let dock = bar::dock_zone();
    let at = |zone: (Side, f64, f64)| in_zone(p, m, soft, zone) && (in_zone(p, m, 1, zone) || neighbour(m, Some(zone.0)));
    let (open, reveal, top) = STATE.with_borrow_mut(|s| {
        // Na krawędzi wspólnej z dokiem jego odcinek należy do niego.
        let at_dock = dock.is_some_and(at);
        let inside = s.zone.edge && !at_dock && at((Side::Right, s.zone.from, s.zone.to));
        let busy = inside && (mouse_down() || side::is_open());
        let now = Instant::now();
        let (next, open) = s.edge.next(inside, busy, now, s.delay);
        let hidden = at_dock && bar::is_tucked();
        let covered = hidden && (mouse_down() || dock.is_some_and(|d| d.0 == Side::Right) && side::is_open());
        let (dock, reveal) = s.dock.next(hidden, covered, now, s.delay);
        let (top, show_top) = s.top.next(at_top, at_top && mouse_down(), now, s.delay);
        (s.edge, s.dock, s.top) = (next, dock, top);
        let every = if [next, dock, top].iter().any(|e| matches!(e, Edge::Waiting(_))) { NEAR_MS } else { IDLE_MS };
        if std::mem::replace(&mut s.every, every) != every {
            unsafe { SetTimer(Some(hwnd), TIMER_EDGE, every, None) };
        }
        (open, reveal, show_top)
    });
    if top {
        crate::touch_top(at_middle(p, m, soft));
    }
    if open {
        side::open_by_mouse();
    }
    if reveal {
        bar::reveal();
    }
}

/// Czas czekania przy krawędzi, w programie z ustawień.
#[cfg(test)]
pub fn set_delay(delay: Duration) {
    STATE.with_borrow_mut(|s| s.delay = delay);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_json(json: &str) -> ([Option<Hotkey>; 2], Zone) {
        let o = JsonObject::Parse(&HSTRING::from(json)).unwrap();
        (keys(Some(&o)), zone(Some(&o)))
    }

    #[test]
    fn skroty_z_ustawien() {
        assert_eq!(hotkey("Win+Alt+N"), Some((MOD_WIN | MOD_ALT, 0x4E)));
        assert_eq!(hotkey("ctrl+shift+f5"), Some((MOD_CONTROL | MOD_SHIFT, 0x74)));
        assert_eq!(hotkey("F13"), Some((HOT_KEY_MODIFIERS(0), 0x7C)));
        assert_eq!(hotkey("Ctrl+Alt+Left"), Some((MOD_CONTROL | MOD_ALT, 0x25)));
        assert_eq!(hotkey("Alt+Num3"), Some((MOD_ALT, 0x63)));
        assert_eq!(hotkey("Alt+F"), Some((MOD_ALT, 0x46)));
        // Bez modyfikatora, sam Shift i AltGr zabierałyby zwykłe pisanie; reszta to śmieci.
        for bad in ["N", "F12", "Shift+N", "Ctrl+Alt+A", "Ctrl+Alt+Shift+;", "Win+", "Win", "", "Win+Alt+F25", "Hyper+N", "Alt+ą", "+"] {
            assert_eq!(hotkey(bad), None, "{bad}");
        }
    }

    #[test]
    fn brak_kluczy_to_domyslne() {
        let (chat, panel) = (hotkey("Win+Alt+A"), hotkey("Win+Alt+N"));
        let usual = Zone { edge: true, from: 0.0, to: 20.0 };
        assert_eq!((keys(None), zone(None)), ([chat, panel], usual.clone()));
        assert_eq!(from_json(r#"{"Right": {"Key": "N", "From": "x"}}"#), ([chat, panel], usual.clone()), "złe wartości");
        assert_eq!(from_json(r#"{"Right": null}"#), ([chat, panel], usual.clone()));
        assert_eq!(from_json(r#"{"Right": {"Key": 5, "Edge": "nie", "From": null, "To": 60}}"#), ([chat, panel], Zone { to: 60.0, ..usual.clone() }), "złe typy");
        let set = from_json(r#"{"Right": {"Key": "", "Edge": false, "From": 98, "To": 3}}"#);
        assert_eq!(set, ([chat, None], Zone { edge: false, from: 95.0, to: 100.0 }));
        let old = from_json(r#"{"Left": {"Key": "Alt+F2", "Edge": true, "From": 40, "To": 60}}"#);
        assert_eq!(old, ([hotkey("Alt+F2"), panel], usual), "z dawnego lewego panelu zostaje sam skrót");
    }

    /// Ustawienia (C#) muszą znać te same nazwy klawiszy.
    #[test]
    fn ta_sama_lista_klawiszy_w_ustawieniach() {
        let cs = include_str!("../../Core/Hotkey.cs");
        for (name, key) in KEYS {
            let entry = format!("({name:?}, 0x{key:02X})");
            assert!(cs.contains(&entry), "brak {entry}");
        }
        assert_eq!(cs.matches(", 0x").count(), KEYS.len());
    }

    #[test]
    fn krawedz_czeka_i_dziala_raz() {
        let (t, d) = (Instant::now(), Duration::from_millis(250));
        let at = |ms| t + Duration::from_millis(ms);
        let (e, fire) = Edge::Out.next(true, false, at(0), d);
        assert_eq!((e, fire), (Edge::Waiting(at(0)), false));
        assert_eq!(e.next(false, false, at(100), d), (Edge::Out, false), "przelot");
        assert_eq!(e.next(true, true, at(100), d), (Edge::Used, false), "przeciąganie albo klik");
        assert_eq!(e.next(true, false, at(249), d), (e, false));
        assert_eq!(e.next(true, false, at(250), d), (Edge::Used, true));
        // Panel zamknięty ręcznie, kursor dalej stoi przy krawędzi.
        assert_eq!(Edge::Used.next(true, false, at(9000), d), (Edge::Used, false));
        assert_eq!(Edge::Used.next(false, false, at(9000), d), (Edge::Out, false));
        assert_eq!(Edge::Out.next(true, false, at(0), Duration::ZERO), (Edge::Used, true));
    }

    #[test]
    fn pas_przy_krawedzi() {
        let m = RECT { left: 0, top: 0, right: 3440, bottom: 1440 };
        let hit = |x, y, depth| in_zone(POINT { x, y }, m, depth, (Side::Right, 0.0, 20.0));
        assert!(hit(3439, 0, 1) && hit(3439, 288, 1) && hit(3428, 10, 12));
        assert!(!hit(3438, 0, 1) && !hit(3439, 300, 1) && !hit(3439, -1, 1));
        assert!(!hit(3440, 10, 12) && !hit(3427, 10, 12), "drugi monitor i dalej od krawędzi");
        // Monitor po lewej od głównego ma ujemne współrzędne.
        let m = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
        let hit = |side, x, y| in_zone(POINT { x, y }, m, 1, (side, 25.0, 75.0));
        assert!(hit(Side::Bottom, -960, 1079) && hit(Side::Left, -1920, 540) && hit(Side::Right, -1, 540));
        assert!(!hit(Side::Bottom, -960, 1078) && !hit(Side::Bottom, -1900, 1079), "nad krawędzią i w rogu");
        assert!(!hit(Side::Left, -1921, 540) && !hit(Side::Left, -1920, 1000) && !hit(Side::Bottom, -960, 1080));
    }

    /// Prawdziwa rejestracja w Windows na skrótach, których nikt nie używa; okno jest niewidoczne.
    #[test]
    fn zajety_skrot_i_nagrywanie() {
        let window = || unsafe { CreateWindowExW(Default::default(), w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None) }.unwrap();
        let (ours, other) = (window(), window());
        let (mods, key) = hotkey("Win+Ctrl+Alt+Shift+F23").unwrap();
        STATE.with_borrow_mut(|s| s.keys = [Some((mods, key)), hotkey("Win+Ctrl+Alt+Shift+F22")]);
        let take = || unsafe { RegisterHotKey(Some(other), 1, mods, key) };
        assert!(take().is_ok());
        register(ours);
        assert_eq!(command(ours, CMD_STATUS).0, STATUS_OK | 1, "czat zajęty");
        unsafe { UnregisterHotKey(Some(other), 1) }.unwrap();
        assert_eq!(command(ours, CMD_STATUS).0, STATUS_OK, "zwolniony, więc przejęty");
        assert!(take().is_err());
        command(ours, CMD_OFF);
        register(ours); // zapis ustawień w trakcie nagrywania
        assert!(take().is_ok(), "nagrywanie oddaje skrót");
        unsafe { UnregisterHotKey(Some(other), 1) }.unwrap();
        assert_eq!(command(ours, CMD_ON).0, STATUS_OK);
        assert!(take().is_err());
        assert_eq!(command(ours, 1).0, 0, "obce polecenie");
        unsafe {
            let _ = DestroyWindow(ours);
            let _ = DestroyWindow(other);
        }
    }

    #[test]
    #[ignore = "pomiar: 20 s zegara krawędzi w spoczynku"]
    fn koszt_krawedzi() {
        use windows::Win32::System::Threading::*;
        let hwnd = unsafe { CreateWindowExW(Default::default(), w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None) }.unwrap();
        STATE.with_borrow_mut(|s| {
            (s.zone.edge, s.every, s.delay) = (true, IDLE_MS, Duration::from_secs(9999));
        });
        let cpu = || unsafe {
            let (mut c, mut e, mut k, mut u) = Default::default();
            GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u).unwrap();
            (k.dwLowDateTime + u.dwLowDateTime) as f64 / 10_000.0
        };
        let (before, start, mut polls, mut busy) = (cpu(), Instant::now(), 0, Duration::ZERO);
        unsafe { SetTimer(Some(hwnd), TIMER_EDGE, IDLE_MS, None) };
        let mut msg = MSG::default();
        while start.elapsed().as_secs() < 20 && unsafe { GetMessageW(&mut msg, None, 0, 0) }.into() {
            if msg.message == WM_TIMER {
                let t = Instant::now();
                poll(hwnd);
                (polls, busy) = (polls + 1, busy + t.elapsed());
            }
        }
        println!("{polls} odczytów w {:?}: {} ms CPU wątku, średnio {:?} na odczyt", start.elapsed(), cpu() - before, busy / polls);
    }
}
