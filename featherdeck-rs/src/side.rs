//! Panel wysuwany od prawej krawędzi ekranu: system, powiadomienia, kalendarz, zadania i timer (treść w `side/right.rs`).
//! Tutaj jest mechanika okna: wysuwanie, mysz, klawiatura, przewijanie. Okno powstaje przy otwarciu i znika po schowaniu,
//! więc zamknięty panel nic nie zajmuje.

mod right;

use crate::{access, bar, controls::{self, FIELD_PAD, draw_field, icon_button, segments}, input, motion::{self, DEFAULT, Entrance, FX, Level, Value, WM_FRAME}, quick, taskbar::Side, ui::*};
use std::{cell::RefCell, time::{Duration, Instant}};
use windows::{
    Win32::Foundation::*, Win32::Graphics::Gdi::*, Win32::System::LibraryLoader::GetModuleHandleW, Win32::UI::HiDpi::GetDpiForWindow,
    Win32::UI::Input::KeyboardAndMouse::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

const GAP: f32 = 8.0; // odstęp od krawędzi ekranu, jak w pasku
const R: f32 = 28.0;
pub const PAD: f32 = 12.0;
const TIMER_TICK: usize = 2; // czas w panelu: minuty, odliczanie
const TIMER_AWAY: usize = 3; // tylko w panelu otwartym myszą: czy kursor odjechał
const AWAY: Duration = Duration::from_millis(400);
const AWAY_GAP: f32 = 24.0; // tyle poza panelem to jeszcze nie odjechanie
const WM_MOUSELEAVE: u32 = 0x02A3;
const TRAVEL: f32 = right::W + GAP + SHADOW; // tyle panel przejeżdża spoza krawędzi
pub const BOUNCE: f32 = 16.0; // najdalej tyle odjeżdża od krawędzi w stylu z odbiciem

/// Wszystko, co da się kliknąć w panelu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Act {
    Settings,
    Power,
    PowerDo(u8),
    Switch(quick::Switch),
    /// Strzałka na kafelku: lista sieci albo urządzeń.
    Drawer(quick::Switch),
    Link(u64),    // wiersz listy
    LinkDrop(u64), // „Rozłącz”
    LinkAllow,
    LinkAdd,
    LinkMore,
    Level(quick::Level),
    Mute(quick::Level),
    App(u32), // ikona programu pod głośnością
    Plan(u8),
    Note(u32),
    NoteClose(u32),
    NotesClear,
    NotesAllow,
    Tab(right::Tab),
    Month(i8), // przesunięcie; 0 = bieżący
    Day(Option<crate::calendar::Day>), // lista zadań dnia; None = z powrotem do miesiąca
    CalendarTall,
    TodoCheck(u16),
    TodoRemove(u16),
    TimerGo,
    TimerReset,
    TimerBreak(bool),
    Input,
    Send,
}

type Mouse = controls::Mouse<Act>;

struct Sheet {
    hwnd: HWND,
    /// Wyznacza monitor i skalę: samo okno w trakcie wysuwania może leżeć już na sąsiednim ekranie.
    island: HWND,
    canvas: Canvas,
    mouse: Mouse,
    tracking: bool,
    open: bool,
    /// Ile panelu jest za krawędzią; `TRAVEL` = całkiem schowany.
    hidden: Value,
    view: right::Right,
    typing: bool, // pole tekstowe ma kursor
    /// Otwarty dojechaniem do krawędzi: nie zabiera klawiatury i chowa się, gdy kursor odjedzie.
    by_mouse: bool,
    away: Option<Instant>,
}

thread_local! {
    static SHEET: RefCell<Option<Sheet>> = const { RefCell::new(None) };
    /// Niedokończone zadanie: panel znika po kliknięciu obok, np. żeby coś sprawdzić.
    static DRAFT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn with<R>(f: impl FnOnce(&mut Sheet) -> R) -> Option<R> {
    SHEET.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Czy to okno panelu (nie ma chować wyspy ani liczyć się jako pełny ekran).
pub fn is_ours(hwnd: HWND) -> bool {
    with(|s| s.hwnd) == Some(hwnd)
}

pub fn toggle() {
    if is_open() { close() } else { open(false) }
}

pub fn is_open() -> bool {
    with(|s| s.open) == Some(true)
}

pub fn open_by_mouse() {
    open(true);
}

/// Panel od razu na kalendarzu.
pub fn open_calendar() {
    open(false);
    with(|s| s.view.show_calendar());
    redraw();
}

fn open(by_mouse: bool) {
    if crate::with_app(|a| a.hidden) != Some(false) {
        return; // gra albo pełny ekran
    }
    if with(|_| ()).is_none() {
        match unsafe { create() } {
            Ok(s) => SHEET.set(Some(s)),
            Err(e) => return crate::log(&format!("Panel boczny: {e}")),
        }
    }
    let Some(hwnd) = with(|s| {
        (s.open, s.by_mouse, s.away, s.typing) = (true, by_mouse, None, false);
        s.hwnd
    }) else { return };
    quick::refresh(hwnd);
    crate::notes::kick(); // np. użytkownik właśnie zezwolił na odczyt
    redraw();
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        if by_mouse {
            SetTimer(Some(hwnd), TIMER_AWAY, 100, None);
        } else {
            crate::focus(hwnd); // klawiatura i zamykanie po kliknięciu obok
            crate::bar::foreground_changed(); // pasek Windows mógł zostać po Starcie
        }
        crate::dim::raise(); // nowe okno wchodzi nad przyciemnienie, a zmian fokusu na własne okna nie dostajemy
        SetTimer(Some(hwnd), TIMER_TICK, 1000, None);
    }
}

fn close() {
    let Some(hwnd) = with(|s| {
        s.open = false;
        s.view.sync(s.hwnd, false);
        s.hwnd
    }) else { return };
    // Komunikatem, bo zamknięcie bywa w środku obsługi innego, a schowane okno znika.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_FRAME, WPARAM(0), LPARAM(0)) };
}

/// Bez animacji: gra przejęła ekran albo Featherdeck się zamyka.
pub fn close_now() {
    // Poza pożyczonym stanem: DestroyWindow wysyła komunikaty od razu.
    if let Some(mut s) = SHEET.with(|x| x.try_borrow_mut().ok().and_then(|mut x| x.take())) {
        DRAFT.set(s.view.field.take());
        unsafe {
            let _ = DestroyWindow(s.hwnd);
        }
    }
}

unsafe fn create() -> Result<Sheet> {
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let class = w!("Featherdeck.Side");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default()
        });
        let island = crate::with_app(|a| a.hwnd).unwrap_or_default();
        let mon = monitor(island);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class, w!("Featherdeck.Side"), WS_POPUP,
            mon.rcMonitor.left, mon.rcMonitor.top, 0, 0, None, None, Some(inst.into()), None,
        )?;
        let mut view = right::Right::default();
        view.field.insert(&DRAFT.take());
        Ok(Sheet {
            hwnd, island, canvas: Canvas::new()?,
            mouse: Default::default(), tracking: false, open: true, hidden: Value::at(TRAVEL),
            typing: false, by_mouse: false, away: None,
            view,
        })
    }
}

pub fn monitor(island: HWND) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromWindow(island, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    }
    mi
}

pub fn redraw() {
    with(|s| {
        s.view.sync(s.hwnd, s.open);
        if let Err(e) = paint(s) {
            crate::log(&format!("Panel boczny, rysowanie: {e}"));
        }
    });
}

/// Doszły nowe obrazki powiadomień.
pub fn notes_changed() {
    with(|s| s.view.forget_missing());
    redraw();
}

/// Rysuje całość do bitmapy okna, potem pokazuje jej wysuniętą część.
fn paint(s: &mut Sheet) -> Result<()> {
    let mi = monitor(s.island);
    let scale = dpi(s);
    let (top, bottom) = span(&mi, scale);
    let (w, h) = (right::W, (bottom - top) as f32 / scale);
    let (view, mouse, typing) = (&s.view, &s.mouse, s.typing);
    mouse.hits.clear();
    // Dane przychodzą zwykle w trakcie wysuwania; treść nie skacze wtedy osobno, a klatki to samo przesunięcie gotowej bitmapy.
    s.canvas.motion.calm.set(s.hidden.x != 0.0);
    s.canvas.frame(w + 2.0 * SHADOW, h + 2.0 * SHADOW, scale, |c| {
        let r = rect(SHADOW, SHADOW, w, h);
        c.sheet(r, R, c.pal.surface)?;
        view.draw(c, mouse, inset(r, PAD), typing)
    })?;
    place(s, &mi, scale)
}

/// Pion panelu w pikselach ekranu: obszar roboczy, z odstępem tam, gdzie nie robi go już nasz pasek.
fn span(mi: &MONITORINFO, scale: f32) -> (i32, i32) {
    let gap = (GAP * scale).round() as i32;
    let (m, w) = (mi.rcMonitor, mi.rcWork);
    let top = w.top + if w.top == m.top { gap } else { 0 };
    (top.max(m.top + (bar::top_inset() * scale).round() as i32), w.bottom - if w.bottom == m.bottom { gap } else { 0 })
}

/// Wysuwanie okna zza krawędzi ekranu, wspólne z dokiem: `hidden` dąży do 0 (pokazane) albo do `travel`; w stylu z odbiciem
/// pokazywane okno odjeżdża najdalej o `bounce`. Zwraca, ile okna jest teraz za krawędzią, i jego krycie.
pub fn slide(hidden: &mut Value, shown: bool, travel: f32, bounce: f32) -> (f32, f32) {
    let to = if shown { 0.0 } else { travel };
    let level = motion::level();
    if level == Level::Off {
        *hidden = Value::at(to);
    }
    // Przy ograniczonych animacjach i wejściu „fade” okno stoi na miejscu i przenika.
    let slides = level == Level::Full && motion::entrance() != Entrance::Fade;
    let gone = hidden.step(to, if slides { DEFAULT.room(if shown { bounce } else { 0.0 }) } else { FX }, motion::now());
    if slides { (gone, 1.0) } else { (0.0, 1.0 - gone / travel) }
}

/// Ustawia okno w bieżącym wysunięciu. Część za krawędzią monitora jest ucinana, żeby panel nie wychodził na sąsiedni ekran,
/// a przy doku po prawej za krawędzią doku: panel wysuwa się wtedy obok niego.
fn place(s: &mut Sheet, mi: &MONITORINFO, scale: f32) -> Result<()> {
    let (gone, alpha) = slide(&mut s.hidden, s.open, TRAVEL, BOUNCE);
    if s.hidden.moving() {
        motion::request(s.hwnd);
    }
    let edge = mi.rcMonitor.right - bar::right_inset();
    let full = s.canvas.size().cx;
    let x = edge - ((GAP - SHADOW) * scale).round() as i32 - full + (gone * scale).round() as i32;
    let y = span(mi, scale).0 - (SHADOW * scale).round() as i32;
    s.canvas.present(s.hwnd, POINT { x, y }, Some((edge - x).min(full)), alpha)
}

/// Klatka ruchu: samo wysuwanie nie rysuje treści od nowa.
fn frame() {
    let gone = with(|s| {
        let drawn = if s.canvas.motion.moving() { paint(s) } else { place(s, &monitor(s.island), dpi(s)) };
        if let Err(e) = drawn {
            crate::log(&format!("Panel boczny, klatka: {e}"));
        }
        !s.open && !s.hidden.moving()
    });
    if gone == Some(true) {
        close_now();
    }
}

/// Panel otwarty myszą chowa się chwilę po odjechaniu kursora, chyba że ktoś w nim pisze albo ciągnie suwak.
fn check_away() {
    let Some(p) = crate::cursor() else { return };
    let gone = with(|s| {
        let reach = ((right::W + GAP + AWAY_GAP) * dpi(s)) as i32 + bar::right_inset();
        let used = s.mouse.pressed.is_some() && access::mouse_down() || s.typing && crate::foreground() == s.hwnd;
        if !s.open || !s.by_mouse || used || access::in_zone(p, monitor(s.island).rcMonitor, reach, (Side::Right, 0.0, 100.0)) {
            s.away = None;
            return false;
        }
        s.away.get_or_insert_with(Instant::now).elapsed() >= AWAY
    });
    if gone == Some(true) {
        close();
    }
}

// ------------------------------------------------------------------ wejście

fn dpi(s: &Sheet) -> f32 {
    unsafe { GetDpiForWindow(s.island) as f32 / 96.0 }
}

/// Punkt z komunikatu myszy we współrzędnych rysunku; `screen` – komunikat podaje punkt ekranu.
fn point(s: &Sheet, lp: LPARAM, screen: bool) -> (f32, f32) {
    let mut p = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
    if screen {
        unsafe {
            let _ = ScreenToClient(s.hwnd, &mut p);
        }
    }
    (p.x as f32 / dpi(s), p.y as f32 / dpi(s))
}

/// Podświetla to, co jest teraz pod kursorem; true = coś się zmieniło.
fn hover(s: &mut Sheet, x: f32, y: f32) -> bool {
    let now = s.mouse.hits.at(x, y);
    std::mem::replace(&mut s.mouse.hover, now) != now
}

/// Jak `hover`, ale po przerysowaniu: treść mogła się przesunąć pod nieruchomym kursorem.
fn rehover(lp: LPARAM, screen: bool) {
    redraw();
    if with(|s| { let (x, y) = point(s, lp, screen); hover(s, x, y) }) == Some(true) {
        redraw();
    }
}

/// Suwak pod kursorem w położeniu `x`.
fn set_level(s: &Sheet, l: quick::Level, x: f32) {
    if let Some(r) = s.mouse.hits.rect(Act::Level(l)) {
        quick::set_level(l, (x - r.left) / (r.right - r.left));
    }
}

fn keyboard(hwnd: HWND, msg: u32, vk: u32) {
    if msg == WM_KEYDOWN && vk == VK_ESCAPE.0 as u32 {
        let back = with(|s| {
            let day = s.view.drawer.is_none() && s.view.day.take().is_some();
            s.typing &= !day; // pole zniknęło razem z listą dnia
            day || s.view.drawer.take().is_some()
        });
        return if back == Some(true) { redraw() } else { close() };
    }
    if with(|s| s.typing) != Some(true) {
        return;
    }
    let paste = controls::pasted(hwnd, msg, vk);
    match with(|s| controls::field_key(&s.canvas, &mut s.view.field, s.mouse.hits.rect(Act::Input), msg, vk, paste)) {
        Some(input::Key::Submit) => right::click(Act::Send),
        Some(input::Key::Changed) => {}
        _ => return,
    }
    redraw();
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !is_ours(hwnd) {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    match msg {
        WM_FRAME => frame(),
        WM_TIMER if wp.0 == TIMER_AWAY => check_away(),
        WM_TIMER if wp.0 == TIMER_TICK => right::tick(),
        quick::WM_QUICK => redraw(),
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => close(),
        WM_CLOSE => close(), // Alt+F4; domyślna obsługa zniszczyłaby okno, a panel by o tym nie wiedział
        WM_MOUSEMOVE => {
            let changed = with(|s| {
                let (x, y) = point(s, lp, false);
                if !s.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    s.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
                }
                // Przycisk puszczony na innym pulpicie (Win+L, UAC): WM_LBUTTONUP już nie przyjdzie.
                if wp.0 & 1 == 0 {
                    s.mouse.pressed = None;
                }
                if let Some(Act::Level(l)) = s.mouse.pressed {
                    s.mouse.dragged = true;
                    set_level(s, l, x);
                    return true;
                }
                hover(s, x, y)
            });
            if changed == Some(true) {
                redraw();
            }
        }
        WM_MOUSELEAVE => {
            with(|s| (s.tracking, s.mouse.hover) = (false, None));
            redraw();
        }
        WM_LBUTTONDOWN => {
            with(|s| {
                let (x, y) = point(s, lp, false);
                hover(s, x, y);
                (s.mouse.pressed, s.mouse.dragged) = (s.mouse.hover, false);
                s.typing = s.mouse.hover == Some(Act::Input);
                if let Some(Act::Level(l)) = s.mouse.pressed {
                    set_level(s, l, x);
                }
                if let Some(r) = s.mouse.hits.rect(Act::Input).filter(|_| s.typing) {
                    controls::click_field(&s.canvas, &mut s.view.field, r, x, y);
                }
            });
            unsafe { SetCapture(hwnd) };
            redraw();
        }
        WM_LBUTTONUP => {
            let act = with(|s| {
                let (x, y) = point(s, lp, false);
                s.mouse.pressed.take().filter(|&a| s.mouse.hits.at(x, y) == Some(a))
            }).flatten();
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(a) = act.filter(|a| !matches!(a, Act::Input | Act::Level(_))) {
                right::click(a);
            }
            rehover(lp, false);
        }
        WM_MOUSEWHEEL => {
            let notches = (wp.0 >> 16) as i16 as f32 / 120.0;
            with(|s| {
                let y = point(s, lp, true).1;
                match s.mouse.hover {
                    Some(Act::Level(l) | Act::Mute(l)) => quick::nudge(l, notches * 0.02),
                    _ => s.view.scroll(notches * 60.0, y),
                }
            });
            rehover(lp, true);
        }
        WM_CHAR | WM_KEYDOWN => keyboard(hwnd, msg, wp.0 as u32),
        WM_DISPLAYCHANGE | WM_DPICHANGED => redraw(),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chat, chat::tests::{fake_ollama, last}, island::{Button, Panel}, quick::{Level, Switch, tests::{night, put_night}}, tests::*};
    use crate::foreground;
    use windows::Win32::System::Registry::*;

    /// Czat, listy wyspy, prawy panel i światło nocne w jednym przebiegu: prawdziwe okna, zegary i wątki na niewidocznym
    /// pulpicie, z udawaną Ollamą i podstawionym rejestrem. Podmienia HKCU i APPDATA całego procesu, więc osobno:
    /// `cargo test calosc -- --ignored`.
    #[test]
    #[ignore = "podmienia HKCU i APPDATA procesu"]
    fn calosc() {
        let dir = std::env::temp_dir().join("featherdeck-test-calosc");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Featherdeck")).unwrap();
        // Dawny lewy panel, zły typ i nieużywane przez nikogo skróty.
        let settings = r#"{"Panels":{"Left":{"Key":"Ctrl+Alt+Shift+F21","Edge":true,"From":40},"Right":{"Key":"Ctrl+Alt+Shift+F22","Edge":true,"From":"x"}},"Palette":{"WindowsAccent":false}}"#;
        std::fs::write(dir.join(r"Featherdeck\settings.json"), settings).unwrap();
        let mut fake = HKEY::default();
        let key = HSTRING::from(format!(r"Software\Featherdeck.Test.{}", std::process::id())); // HKCU jest wspólny dla równoległych przebiegów
        unsafe {
            std::env::set_var("APPDATA", &dir);
            let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &key);
            RegCreateKeyW(HKEY_CURRENT_USER, &key, &mut fake).ok().unwrap();
            RegOverridePredefKey(HKEY_CURRENT_USER, Some(fake)).ok().unwrap();
        }
        let result = std::panic::catch_unwind(run);
        unsafe {
            let _ = RegOverridePredefKey(HKEY_CURRENT_USER, None);
            let _ = RegCloseKey(fake);
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &key);
        }
        let _ = std::fs::remove_dir_all(&dir);
        result.unwrap();
    }

    /// Arkusz wysuwania i chowania: prawe 480 punktów ekranu, okno tam, gdzie postawiłby je `place`.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_wysuwania_panelu() {
        crate::palette::for_tests();
        const AT: [u32; 8] = [0, 33, 67, 100, 167, 250, 350, 900];
        const SCREEN: usize = 480;
        const H: f32 = 200.0;
        let mut c = Canvas::new().unwrap();
        c.frame(right::W + 2.0 * SHADOW, H, 1.0, |c| {
            c.sheet(rect(SHADOW, SHADOW, right::W, H - 2.0 * SHADOW), R, c.pal.surface)?;
            c.text("Prawy panel", HEAD, rect(SHADOW, 0.0, right::W, H), c.pal.on_surface, 1.0, MID)
        }).unwrap();
        let (w, h, px) = shot::image(&c);
        let (mut hidden, mut now, mut film) = (Value::at(TRAVEL), 1.0, Vec::new());
        for open in [true, false] {
            for i in 0..=900 {
                motion::test::set(motion::Level::Full, now + i as f64 / 1000.0);
                let (gone, alpha) = slide(&mut hidden, open, TRAVEL, BOUNCE);
                if !AT.contains(&i) {
                    continue;
                }
                let at = (SCREEN as f32 - GAP + SHADOW - w as f32 + gone).round() as usize;
                let mut out = [0x4A, 0x46, 0x52].repeat(SCREEN * h);
                for (y, x) in (0..h).flat_map(|y| (at..SCREEN.min(at + w)).map(move |x| (y, x))) {
                    for k in 0..3 {
                        let (o, p) = (&mut out[(y * SCREEN + x) * 3 + k], px[(y * w + x - at) * 3 + k]);
                        *o = lerp(*o as f32, p as f32, alpha) as u8;
                    }
                }
                film.push((SCREEN, h, out));
            }
            assert!(!hidden.moving() && hidden.x == if open { 0.0 } else { TRAVEL });
            now += 1.0;
        }
        shot::sheet(&film, 4, "65-ruch-panel");
    }

    fn pump(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            let mut m = MSG::default();
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    /// Pompuje komunikaty, aż warunek się spełni.
    fn until(what: &str, ok: impl Fn() -> bool) {
        let start = Instant::now();
        while !ok() {
            assert!(start.elapsed() < Duration::from_secs(5), "nie doczekałem się: {what}");
            pump(20);
        }
    }

    /// Prawdziwe okno panelu z podstawioną kartą: niczego nie czyta ani nie zmienia w Windows.
    #[test]
    fn lista_zyje_tylko_rozwinieta() {
        use crate::links::{Tap, test::{FAKE, Fake, row}};
        use std::sync::atomic::Ordering::SeqCst;
        let _one = unsafe { test_desktop() };
        let _ = test_island();
        let fake = Fake::default();
        *fake.rows.lock().unwrap() = vec![row("Dom", "", "", true, true, Tap::None), row("Biuro", "", "", false, true, Tap::Join), row("Nowa", "", "", false, true, Tap::Windows)];
        FAKE.set(Some(fake.clone()));
        let id = |i: usize| fake.rows.lock().unwrap()[i].id;
        let radio = |on| quick::update(|q| (q.wifi, q.bluetooth) = (Some(on), Some(on)));
        // Bez `open`, bo ono czyta prawdziwe przełączniki.
        let show = || {
            SHEET.set(Some(unsafe { create() }.unwrap()));
            with(|s| s.hidden = Value::at(0.0));
            redraw();
            with(|s| s.hwnd).unwrap()
        };
        radio(true);
        let hwnd = show();
        let send = |msg: u32, wp: usize, lp: isize| unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(LPARAM(lp))) };
        let press = |a: Act| {
            let (r, k) = with(|s| (s.mouse.hits.rect(a), dpi(s))).unwrap();
            let r = r.unwrap_or_else(|| panic!("brak {a:?}"));
            let at = (((r.top + r.bottom) / 2.0 * k) as isize) << 16 | ((r.left + r.right) / 2.0 * k) as isize;
            send(WM_LBUTTONDOWN, 1, at);
            send(WM_LBUTTONUP, 0, at);
        };
        let esc = || send(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
        let drawer = || with(|s| s.view.drawer).unwrap();
        let alive = |n| until("liczba wątków", || fake.alive.load(SeqCst) == n);
        let row = |a: Act| until("wiersz", || with(|s| s.mouse.hits.rect(a)).flatten().is_some());

        assert_eq!(fake.alive.load(SeqCst), 0, "zwinięta lista nic nie czyta");
        press(Act::Drawer(Switch::Wifi));
        assert_eq!((drawer(), fake.alive.load(SeqCst)), (Some(Switch::Wifi), 1));
        press(Act::Drawer(Switch::Bluetooth));
        assert_eq!(drawer(), Some(Switch::Bluetooth));
        alive(1); // jedna naraz
        press(Act::Drawer(Switch::Bluetooth));
        assert_eq!(drawer(), None, "ponowny klik zwija");
        alive(0);

        press(Act::Drawer(Switch::Wifi));
        row(Act::Link(id(1)));
        press(Act::Link(id(1)));
        until("prośba o połączenie", || *fake.asked.lock().unwrap() == [(id(1), true)]);
        assert_eq!(with(|s| s.view.link(Act::Link(id(2)))).unwrap(), Some("ms-availablenetworks:"), "hasło tylko w Windows");
        assert_eq!(fake.asked.lock().unwrap().len(), 1);

        // Wyłączone radio zatrzymuje czytanie, ale lista zostaje rozwinięta i wraca z radiem.
        radio(false);
        send(quick::WM_QUICK, 0, 0);
        alive(0);
        assert_eq!(drawer(), Some(Switch::Wifi));
        radio(true);
        send(quick::WM_QUICK, 0, 0);
        alive(1);
        row(Act::LinkDrop(id(0)));
        press(Act::LinkDrop(id(0)));
        until("prośba o rozłączenie", || fake.asked.lock().unwrap().last() == Some(&(id(0), false)));

        esc();
        assert_eq!((drawer(), is_open()), (None, true), "pierwszy Esc zwija listę");
        alive(0);
        press(Act::Drawer(Switch::Wifi));
        alive(1);
        super::close();
        alive(0); // od razu, nie dopiero po wysunięciu panelu
        close_now();

        let hwnd = show();
        with(|s| s.view.drawer = Some(Switch::Wifi));
        redraw();
        alive(1);
        close_now();
        alive(0);
        let _ = show();
        esc();
        assert!(is_open(), "Esc poszedł do dawnego okna");
        keyboard(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as u32);
        assert!(!is_open(), "bez listy Esc zamyka panel");
        close_now();
        FAKE.set(None);
        crate::APP.set(None);
    }

    fn run() {
        put_night();
        let go = fake_ollama(&["Pole ", "to √(p(p − a)(p − b)(p − c)), ", "gdzie p ", "to połowa ", "obwodu.", " Dla 3, 4, 5 ", "wychodzi 6."], Duration::from_millis(150));
        let _one = unsafe { test_desktop() };
        let (hwnd, other) = test_island();
        access::reload(hwnd);
        crate::palette::for_tests();
        let send = |h: HWND, msg: u32, wp: usize, lp: isize| unsafe { SendMessageW(h, msg, Some(WPARAM(wp)), Some(LPARAM(lp))) };
        let shot = |name: &str| _ = crate::with_app(|a| shot::save(&a.island.canvas, name));
        let hotkey = |id: usize| send(hwnd, WM_HOTKEY, id, 0);
        let (chat_key, panel_key) = (|| hotkey(1), || hotkey(2));
        let esc = |h: HWND| send(h, WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
        let expanded = || crate::with_app(|a| a.open).unwrap();
        let shown = || crate::with_app(|a| a.open.then_some(a.panel).flatten()).unwrap();
        let typing = || crate::with_app(|a| a.typing).unwrap();
        let height = || crate::with_app(|a| a.island.canvas.size().cy).unwrap();
        let at = |r: Rect, k: f32| ((((r.top + r.bottom) / 2.0) as isize) << 16) | (r.left + (r.right - r.left) * k) as isize;
        // Prawdziwy kursor jest gdzie indziej, więc Windows co chwilę zgłasza odjechanie; wyspa ma wtedy sprawdzić, gdzie naprawdę jest.
        let mouse = |h: HWND, at: isize| {
            let mut p = POINT { x: at as i16 as i32, y: (at >> 16) as i32 };
            let _ = unsafe { ClientToScreen(h, &mut p) };
            CURSOR.set(Some(p));
            send(h, WM_MOUSEMOVE, 0, at);
            p
        };
        let press = |h: HWND, at: isize| { mouse(h, at); send(h, WM_LBUTTONDOWN, 1, at); send(h, WM_LBUTTONUP, 0, at); };
        let screen = monitor(hwnd).rcMonitor;
        let away = || CURSOR.set(Some(POINT { x: (screen.left + screen.right) / 2, y: screen.bottom - 200 }));
        away();
        // Pulpit testu ma skalę głównego ekranu; punkty z rysunku są w DIP.
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let px = |r: Rect| Rect { left: r.left * scale, top: r.top * scale, right: r.right * scale, bottom: r.bottom * scale };
        let island = |b: Button| {
            let r = crate::with_app(|a| a.island.hits.rect(b)).unwrap().unwrap_or_else(|| panic!("brak {b:?}"));
            press(hwnd, at(px(r), 0.5));
        };
        let spot = |a: Act| with(|s| s.mouse.hits.rect(a)).flatten().map(px);
        let panel = || with(|s| s.hwnd).unwrap();
        let small = height();

        // Skrót czatu, pisanie i odpowiedź, która dopisuje się także po odjechaniu kursora.
        chat_key();
        for c in "Pole trójkąta 3, 4, 5?".encode_utf16() {
            send(hwnd, WM_CHAR, c as usize, 0);
        }
        send(hwnd, WM_CHAR, VK_RETURN.0 as usize, 0);
        assert_eq!((shown(), typing(), foreground()), (Some(Panel::Chat), true, hwnd));
        send(hwnd, WM_MOUSELEAVE, 0, 0);
        until("pierwszy kawałek odpowiedzi", || last().0.starts_with("Pole"));
        shot("90-calosc-odpowiedz");
        assert!(last().1 && height() > small);

        // W środku odpowiedzi skrót panelu: panel bierze klawiaturę, pusty czat zwija się, a odpowiedź idzie dalej.
        panel_key();
        assert_eq!((is_open(), foreground(), typing()), (true, panel(), false));
        until("zwinięcie wyspy", || !expanded() && height() == small);
        go.send(()).unwrap(); // reszta odpowiedzi dopiero teraz, więc na pewno dopisuje się przy otwartym panelu
        until("koniec odpowiedzi", || !last().1);
        assert!(last().0.ends_with("wychodzi 6."));

        // Suwak siły światła nocnego jest tylko przy włączonym świetle.
        let toggle = || press(panel(), at(spot(Act::Switch(Switch::Night)).unwrap(), 0.5));
        until("przełącznik światła nocnego", || spot(Act::Switch(Switch::Night)).is_some() && quick::state().night == Some(false));
        pump(300); // dojechanie panelu i odczyt monitorów, który dokłada suwaki nad tym
        assert!(spot(Act::Level(Level::Night)).is_none());
        toggle();
        // Siła światła nocnego: ciągnięcie i kółko zapisują od razu z podglądem, a po chwili podgląd znika i siła zostaje.
        until("suwak światła nocnego", || spot(Act::Level(Level::Night)).is_some());
        pump(300);
        assert_eq!((night(), quick::state().night), ((4910, false), Some(true)));
        let bar = spot(Act::Level(Level::Night)).unwrap();
        let hold = |on| crate::quick::tests::HOLD.store(on, std::sync::atomic::Ordering::Relaxed); // podgląd czeka, aż test go zobaczy
        hold(true);
        send(panel(), WM_LBUTTONDOWN, 1, at(bar, 0.2));
        send(panel(), WM_MOUSEMOVE, 1, at(bar, 0.5));
        until("zapis siły z podglądem", || night() == (3850, true));
        hold(false);
        send(panel(), WM_LBUTTONUP, 0, at(bar, 0.5));
        until("koniec podglądu", || night() == (3850, false));
        let bar = spot(Act::Level(Level::Night)).unwrap(); // odczyt monitorów mógł dołożyć suwaki wyżej
        let p = mouse(panel(), at(bar, 0.5));
        assert_eq!(with(|s| s.mouse.hover).flatten(), Some(Act::Level(Level::Night)), "kółko nie może trafić w prawdziwy monitor");
        hold(true);
        send(panel(), WM_MOUSEWHEEL, 120 << 16, ((p.y as isize) << 16) | p.x as u16 as isize);
        until("krok kółkiem", || night() == (3744, true));
        hold(false);
        until("koniec podglądu po kółku", || night() == (3744, false));
        assert_eq!(quick::state().on(Switch::Night), Some(true), "samo światło dalej włączone");
        with(|s| shot::save(&s.canvas, "91-calosc-panel"));
        toggle();
        until("suwak znika razem ze światłem", || spot(Act::Level(Level::Night)).is_none());

        // Pole zadania ma własną klawiaturę: litery nie trafiają do szkicu czatu.
        press(panel(), at(spot(Act::Tab(right::Tab::Todo)).unwrap(), 0.5));
        press(panel(), at(spot(Act::Input).unwrap(), 0.5));
        send(panel(), WM_CHAR, 'z' as usize, 0);
        send(panel(), WM_CHAR, VK_RETURN.0 as usize, 0);
        assert_eq!(crate::with_app(|a| a.tools.todo.iter().map(|t| t.text.clone()).collect::<Vec<_>>()).unwrap(), ["z"]);

        // Dzień w kalendarzu: zadanie dodane na jego liście dostaje datę, a Esc wraca do miesiąca zamiast zamykać panel.
        press(panel(), at(spot(Act::Tab(right::Tab::Calendar)).unwrap(), 0.5));
        press(panel(), at(spot(Act::Month(1)).unwrap(), 0.5));
        let low = spot(Act::CalendarTall).unwrap().top;
        press(panel(), at(spot(Act::CalendarTall).unwrap(), 0.5));
        assert!(spot(Act::CalendarTall).unwrap().top < low, "rozwinięty kalendarz sięga wyżej");
        press(panel(), at(spot(Act::CalendarTall).unwrap(), 0.5));
        assert_eq!(spot(Act::CalendarTall).unwrap().top, low);
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let (y, m) = crate::calendar::shift((t.wYear as i32, t.wMonth as u32), 1);
        let day = Some((y, m, 12));
        press(panel(), at(spot(Act::Day(day)).unwrap(), 0.5));
        press(panel(), at(spot(Act::Input).unwrap(), 0.5));
        send(panel(), WM_CHAR, 't' as usize, 0);
        send(panel(), WM_CHAR, VK_RETURN.0 as usize, 0);
        assert_eq!(crate::with_app(|a| a.tools.todo.iter().map(|t| (t.text.clone(), t.day)).collect::<Vec<_>>()).unwrap(), [("t".into(), day), ("z".into(), None)]);
        assert!(spot(Act::TodoCheck(0)).is_some() && spot(Act::TodoCheck(1)).is_none(), "na liście dnia tylko jego zadania");
        esc(panel());
        assert!(is_open() && spot(Act::Day(day)).is_some() && with(|s| s.typing) == Some(false));
        assert_eq!(chat::with(|c| c.draft.text.clone()).unwrap(), "");

        away();
        pump(600);
        assert!(is_open(), "panel ze skrótu nie chowa się po odjechaniu kursora");

        // Skrót czatu przy otwartym panelu: panel się chowa, a Esc oddaje klawiaturę programowi, nie znikającemu panelowi.
        chat_key();
        assert_eq!((is_open(), typing(), foreground()), (false, true, hwnd));
        until("schowanie panelu", || with(|_| ()).is_none());
        pump(400);
        shot("92-calosc-gotowa-odpowiedz");
        assert!(!last().1 && shown() == Some(Panel::Chat));
        esc(hwnd);
        assert_eq!((foreground(), typing()), (other, false));
        until("zwinięcie po Esc", || !expanded() && height() == small);

        // Myszą: najechanie rozwija, listy zmieniają się w miejscu, a odjechanie zwija; klawiatura cały czas u innego programu.
        send(hwnd, WM_TIMER, crate::TIMER_HOVER, 0);
        until("rozwinięcie", || crate::with_app(|a| !a.island.canvas.motion.moving()).unwrap());
        for p in [Panel::Clipboard, Panel::Shelf, Panel::Claude, Panel::Chat, Panel::Clipboard] {
            island(Button::Tool(p));
            pump(700);
            assert_eq!((shown(), foreground(), height() > small), (Some(p), other, p == Panel::Chat), "{p:?}");
        }
        away();
        until("zwinięcie po odjechaniu", || !expanded() && height() == small);

        // Panel z przycisku wyspy i drugi raz ten sam przycisk; niewysłany szkic czatu przeżywa to wszystko.
        chat_key();
        send(hwnd, WM_CHAR, 'x' as usize, 0);
        pump(500);
        assert_eq!(shown(), Some(Panel::Chat), "kursor jest gdzie indziej, ale ktoś pisze");
        island(Button::Side);
        assert_eq!((is_open(), foreground(), typing()), (true, panel(), false));
        pump(400);
        shot("93-calosc-szkic-obok-panelu");
        island(Button::Side);
        until("schowanie panelu przyciskiem", || with(|_| ()).is_none());
        assert_eq!((shown(), chat::with(|c| c.draft.take()).unwrap().as_str()), (Some(Panel::Chat), "x"));
        away();
        until("zwinięcie na koniec", || !expanded() && height() == small);

        // Kursor przy górze prawej krawędzi: panel nie zabiera klawiatury i chowa się dopiero po odjechaniu.
        crate::focus(other);
        CURSOR.set(Some(POINT { x: screen.right - 1, y: screen.top + 50 }));
        until("otwarcie przy krawędzi", is_open);
        pump(900);
        assert_eq!((is_open(), foreground()), (true, other));
        away();
        until("schowanie po odjechaniu kursora", || with(|_| ()).is_none());
        pump(400);
        assert!(!is_open());
        panel_key();
        esc(panel());
        until("schowanie po Esc", || with(|_| ()).is_none());
        crate::APP.set(None);
    }
}

/// Obsługa prawdziwego okna panelu bez myszy i klawiatury, do pomiarów.
#[cfg(test)]
pub mod test {
    use super::*;

    /// Otwiera bez zabierania klawiatury i bez pilnowania prawdziwego kursora.
    pub fn open() {
        super::open(true);
        with(|s| {
            s.tracking = true; // kursora tu nie ma, więc Windows od razu zgłosiłby odjechanie
            let _ = unsafe { KillTimer(Some(s.hwnd), TIMER_AWAY) };
        });
    }

    pub fn close() {
        super::close();
    }

    /// Okno panelu i punkt nazwanego pola.
    pub fn spot(name: &str) -> Option<(HWND, i32, i32)> {
        let act = match name {
            "wifi" => Act::Switch(quick::Switch::Wifi),
            "bluetooth" => Act::Switch(quick::Switch::Bluetooth),
            "dnd" => Act::Switch(quick::Switch::Dnd),
            "dark" => Act::Switch(quick::Switch::Dark),
            "power" => Act::Power,
            "calendar" => Act::Tab(right::Tab::Calendar),
            "todo" => Act::Tab(right::Tab::Todo),
            "timer" => Act::Tab(right::Tab::Timer),
            "month" => Act::Month(1),
            "note" => return with(|s| (1..6).find_map(|i| s.mouse.hits.rect(Act::Note(i))).map(|r| at(s, r))).flatten(),
            _ => panic!("nieznane pole {name}"),
        };
        with(|s| s.mouse.hits.rect(act).map(|r| at(s, r))).flatten()
    }

    fn at(s: &Sheet, r: Rect) -> (HWND, i32, i32) {
        (s.hwnd, ((r.left + r.right) / 2.0 * dpi(s)) as i32, ((r.top + r.bottom) / 2.0 * dpi(s)) as i32)
    }
}
