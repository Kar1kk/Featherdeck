#![windows_subsystem = "windows"]
//! Wyspa: pigułka u góry ekranu. Proces śpi między zdarzeniami systemu – zegar budzi go raz na minutę,
//! a przy grach i aplikacjach pełnoekranowych okno znika i nic nie jest rysowane.

mod access;
mod bar;
mod borders;
mod calendar;
mod chat;
mod claude;
mod controls;
mod desktops;
mod dim;
mod drop;
mod fonts;
mod games;
mod http;
#[allow(dead_code)] // pełna lista ikon wkompilowanych w font
mod icons;
mod input;
mod island;
mod lang;
mod links;
mod logo;
mod lyrics;
mod media;
mod motion;
mod notes;
mod palette;
#[cfg(test)]
mod pomiar;
mod quick;
mod side;
mod sound;
mod stats;
mod status;
mod system;
mod taskbar;
mod tools;
mod tray;
mod ui;
mod weather;
mod widgets;

use crate::lang::tr;
use island::{Button, Panel};
use motion::Level;
use taskbar::Rest;
use std::{cell::RefCell, sync::mpsc::Sender, time::{Duration, Instant}};
use windows::{
    Win32::Foundation::*, Win32::Graphics::Gdi::*, Win32::System::Diagnostics::ToolHelp::*,
    Win32::System::LibraryLoader::GetModuleHandleW, Win32::System::SystemInformation::*,
    Win32::System::Threading::*, Win32::UI::Accessibility::*, Win32::UI::HiDpi::*,
    Win32::UI::Input::KeyboardAndMouse::*, Win32::UI::Shell::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

// Ten sam tytuł i komunikaty co w wersji C#, żeby okno ustawień (Featherdeck.exe --settings) znalazło wyspę.
const HOST_TITLE: PCWSTR = w!("Featherdeck.Host");
const CMD_QUIT: usize = 1;

const WM_TRAY: u32 = WM_APP + 1;
const WM_APPBAR: u32 = WM_APP + 2;
const WM_FOREGROUND: u32 = WM_APP + 3;
const WM_MOUSELEAVE: u32 = 0x02A3; // w windows-rs siedzi w module kontrolek, którego nie potrzebujemy
const TIMER_CLOCK: usize = 1;
const TIMER_RECHECK: usize = 2;
const TIMER_HOVER: usize = 4;
const TIMER_LEAVE: usize = 5;
const TIMER_TICK: usize = 6;
const TIMER_LYRIC: usize = 7;
const TIMER_STATS: usize = 8; // tylko przy rozwiniętej karcie
const TIMER_COUNT: usize = 9; // odliczanie timera, tylko gdy działa
const TIMER_WAVE: usize = 10; // fala postępu, tylko przy rozwiniętej karcie i odtwarzaniu
const TIMER_CHAT: usize = 11; // odpowiedzi modeli przychodzą po kilka znaków, rysujemy je najwyżej 30 razy na sekundę
const WAVE_MS: u32 = 33;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
// Linijkę zmieniamy o tyle wcześniej, żeby przejście kończyło się na jej znaczniku czasu (jednostki 100 ns).
const LYRIC_LEAD: i64 = 200 * 10_000;
const MENU_SETTINGS: usize = 1;
const MENU_QUIT: usize = 2;
const MENU_WIDGETS: usize = 3;
const TOP_GAP: f32 = 8.0; // odstęp pigułki od górnej krawędzi ekranu (DIP)
const TOP_TRAVEL: f32 = TOP_GAP + island::PILL_H + ui::SHADOW; // tyle wyspa zjeżdża za górną krawędź
const TOP_AWAY: Duration = Duration::from_millis(400); // po odjechaniu kursora
const TOP_PREVIEW: Duration = Duration::from_millis(3000); // po starcie i zmianie ustawień, żeby było wiadomo, gdzie jest
const HOVER_DELAY: u32 = 120; // przelot myszy przez górę ekranu nie rozwija wyspy
const LEAVE_DELAY: u32 = 250;
const EDGE_DELAY: u32 = 600; // otwarta od krawędzi: tyle ma kursor, żeby na nią zjechać
const CALL_DELAY: u32 = 3000; // wyspa otwarta spoza niej, bez klawiatury: tyle czeka na kursor

static ICON_ICO: &[u8] = include_bytes!("../../Assets/featherdeck.ico");

struct App {
    hwnd: HWND,
    island: island::Island,
    hidden: bool,
    icon: HICON,
    /// Kolory, w których narysowano `icon`; None, dopóki to ikona z pliku.
    icon_colors: Option<[palette::Color; 2]>,
    msg_taskbar: u32,
    msg_command: u32,
    msg_reload: u32,
    media: media::Media,
    media_tx: Sender<media::Cmd>,
    open: bool, // karta zamiast pigułki; widok sam do tego dojeżdża
    tracking: bool,
    hover: Option<Button>,
    pressed: Option<Button>,
    stats: stats::Stats,
    weather: Option<weather::Weather>,
    panel: Option<Panel>,
    scroll: usize,
    /// Niepełny wiersz przewijania: gładzik przysyła dużo małych ruchów.
    wheel: f32,
    started: Instant,
    tools: tools::Tools,
    volume: Option<system::Volume>,
    dragging_volume: bool,
    volume_moved: bool, // kursor ruszył się od wciśnięcia suwaka
    drag_from: Option<(u16, f32, f32)>, // plik z półki i punkt wciśnięcia
    claude: Vec<claude::Session>,
    /// Czat ma klawiaturę: wyspa jest aktywnym oknem i nie zwija się po odjechaniu kursora.
    typing: bool,
    /// Okno, któremu czat odda klawiaturę.
    back: HWND,
    chat_h: f32,
    /// Przycisk myszy był wciśnięty, gdy czat miał się zwinąć.
    held: bool,
    /// Góra ekranu (wyspa i górne paski) chowa się za krawędź; `shown` mówi, czy jest teraz wysunięta.
    tuck: bool,
    rest: Rest,
    shown: bool,
    slide: motion::Value,
    away: Option<Instant>,
    /// Ktoś przeciąga coś po ekranie, a wyspa jest schowana: pasek u góry czeka na plik.
    drag: bool,
    /// Przy „hide” pasek na plik albo jego zjazd za krawędź; bez tego odjeżdżałaby cała pigułka.
    strip: bool,
    /// Plik jest nad wyspą.
    over: bool,
    /// Otwarta przez plik: karta to sama półka.
    bare: bool,
}

impl App {
    fn new(hwnd: HWND, media_tx: Sender<media::Cmd>) -> Result<Self> {
        Ok(App {
            hwnd,
            island: island::Island::new()?,
            hidden: true,
            icon: load_icon(),
            icon_colors: None,
            msg_taskbar: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            msg_command: unsafe { RegisterWindowMessageW(w!("Featherdeck.Command")) },
            msg_reload: unsafe { RegisterWindowMessageW(w!("Featherdeck.Reload")) },
            media: Default::default(),
            media_tx,
            open: false,
            tracking: false,
            hover: None,
            pressed: None,
            stats: Default::default(),
            weather: None,
            panel: None,
            scroll: 0,
            wheel: 0.0,
            started: Instant::now(),
            tools: Default::default(),
            volume: None,
            dragging_volume: false,
            volume_moved: false,
            drag_from: None,
            claude: Vec::new(),
            typing: false,
            back: HWND::default(),
            chat_h: 0.0,
            held: false,
            tuck: false,
            rest: Rest::Show,
            shown: false,
            slide: motion::Value::at(0.0),
            away: None,
            drag: false,
            strip: false,
            over: false,
            bare: false,
        })
    }

    /// Schowana i nieruchoma: nic nie rysuje ani nie budzi procesu.
    fn tucked(&self) -> bool {
        self.rest == Rest::Hide && !self.shown && !self.strip && self.slide.x >= TOP_TRAVEL
    }

    /// Sama kreska przy krawędzi.
    fn thin(&self) -> bool {
        (self.rest == Rest::Line || self.strip) && !self.shown
    }

    fn rows(&self, p: Panel) -> usize {
        match p {
            Panel::Clipboard => self.tools.clips.len(),
            Panel::Shelf => self.tools.shelf.len(),
            Panel::Claude => self.claude.len(),
            Panel::Chat => 0,
        }
    }

    fn full_h(&self, p: Panel) -> f32 {
        match (p, self.rows(p)) {
            (Panel::Chat, _) => self.chat_h,
            (_, 0) if self.bare => 0.0, // wystarczy miejsce na upuszczenie
            (_, n) => island::panel_h(n),
        }
    }

    fn chat_open(&self) -> bool {
        self.open && self.panel == Some(Panel::Chat)
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Program nazywał się wcześniej Atoll, a jeszcze wcześniej Wyspa: zamyka działającą starą kopię i przejmuje jej dane.
fn replace_old_program() {
    unsafe {
        if let Ok(old) = FindWindowW(None, w!("Atoll.Host")) {
            let mut pid = 0;
            GetWindowThreadProcessId(old, Some(&mut pid));
            let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
            let _ = PostMessageW(Some(old), RegisterWindowMessageW(w!("Atoll.Command")), WPARAM(1), LPARAM(0)); // zakończ
            if let Ok(p) = process {
                WaitForSingleObject(p, 5000); // oddaje pasek Windows i zapisuje stan
                let _ = CloseHandle(p);
            }
        }
    }
    if let Some(app) = std::env::var_os("APPDATA").map(std::path::PathBuf::from) {
        for old in ["Atoll", "Wyspa"] {
            adopt(&app.join(old), &app.join("Featherdeck"));
        }
    }
}

/// Przenosi pliki, których w nowym folderze jeszcze nie ma; niczego nie nadpisuje ani nie kasuje.
fn adopt(old: &std::path::Path, new: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(old) else { return };
    let _ = std::fs::create_dir_all(new);
    for e in entries.flatten() {
        let to = new.join(e.file_name());
        if !to.exists() {
            let _ = std::fs::rename(e.path(), to);
        }
    }
    let _ = std::fs::remove_dir(old); // uda się tylko z pustym
}

fn main() {
    // Hook Claude Code: krótki proces, który tylko zapisuje stan sesji.
    if std::env::args().nth(1).as_deref() == Some(claude::HOOK_ARG) {
        return claude::hook();
    }
    if std::env::args().nth(1).is_some_and(|a| a.starts_with("chrome-extension://")) {
        return quick::answer_browser();
    }
    if std::env::args().nth(1).as_deref() == Some("--palette") {
        return palette::once();
    }
    if std::env::args().nth(1).as_deref() == Some(chat::image::PICK_ARG) {
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        return chat::image::pick();
    }
    // panic = abort kończy proces bez śladu (w dzienniku Windows tylko 0xc0000409) – zapisujemy, co i gdzie.
    std::panic::set_hook(Box::new(|info| {
        let t = unsafe { GetLocalTime() };
        log(&format!("{}-{:02}-{:02} {:02}:{:02}:{:02} PANIKA: {info}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond));
    }));
    if let Err(e) = run() {
        log(&format!("Błąd krytyczny: {e}"));
    }
    // Zwykłe wyjście najpierw zabija wątki rysujące Direct2D, a potem zwalnia jego zasoby, co kończyło się awarią w ntdll
    // przy każdym zamknięciu. Dane są już zapisane, a pasek Windows oddany (WM_DESTROY), więc nie ma czego sprzątać.
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
}

fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        replace_old_program();
        // OLE: przeciąganie plików z półki i głośność (COM) w wątku okna.
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        // MTA żyje przez cały proces: wątki tła (paleta, pogoda, teksty) używają WinRT/WIC bez własnej inicjalizacji.
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
        // Drugie uruchomienie otwiera ustawienia, jak w wersji C#.
        if FindWindowW(None, HOST_TITLE).is_ok() {
            open_settings();
            return Ok(());
        }
        let inst = GetModuleHandleW(None)?;
        let class = w!("Featherdeck.Pill");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class, HOST_TITLE, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None,
        )?;
        let mut app = App::new(hwnd, media::start(hwnd))?;
        (app.tools, app.claude) = (tools::Tools::load(), claude::sessions());
        APP.with(|a| *a.borrow_mut() = Some(app));

        lang::reload();
        motion::reload();
        chat::reload();
        add_tray(hwnd);
        set_appbar(hwnd, true);
        drop::start(hwnd);
        palette::refresh(hwnd);
        sound::start(hwnd);
        quick::end_preview();
        bar::start(hwnd);
        games::reload();
        widgets::reload(hwnd);
        dim::start(hwnd);
        notes::start(hwnd);
        access::reload(hwnd);
        let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(hwnd);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        update_visibility();
        preview_top();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg); // bez tego nie ma WM_CHAR, czyli pisania w panelach
            DispatchMessageW(&msg);
        }
        let _ = UnhookWinEvent(hook);
        Ok(())
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if wp.0 == TIMER_CLOCK || wp.0 == TIMER_TICK || wp.0 == TIMER_LYRIC => {
                // Raz na minutę także sprzątanie sesji Claude'a, których proces zniknął bez SessionEnd.
                if wp.0 == TIMER_CLOCK {
                    with_app(|a| a.claude = claude::sessions());
                }
                redraw();
            }
            claude::WM_CLAUDE => {
                with_app(|a| a.claude = claude::sessions());
                redraw();
            }
            motion::WM_FRAME => redraw(),
            WM_TIMER if wp.0 == TIMER_HOVER => {
                let _ = KillTimer(Some(hwnd), TIMER_HOVER);
                set_open(true);
            }
            WM_TIMER if wp.0 == TIMER_LEAVE => {
                let _ = KillTimer(Some(hwnd), TIMER_LEAVE);
                // Okno warstwowe zmieniające kształt pod nieruchomym kursorem dostaje fałszywe WM_MOUSELEAVE.
                if with_app(|a| a.typing || a.dragging_volume && access::mouse_down()) == Some(true) {
                    // Zwinie ją utrata klawiatury albo puszczenie suwaka.
                } else if with_app(|a| a.chat_open() && (button_down() || std::mem::take(&mut a.held))) == Some(true) {
                    // Może ktoś właśnie ciągnie tu obraz: czat czeka, aż po puszczeniu przycisku plik zdąży dotrzeć.
                    with_app(|a| a.held = button_down());
                    SetTimer(Some(hwnd), TIMER_LEAVE, LEAVE_DELAY, None);
                } else if cursor_over_shape(hwnd) {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                    with_app(|a| a.tracking = true);
                } else if cursor_above_shape(hwnd) {
                    SetTimer(Some(hwnd), TIMER_LEAVE, LEAVE_DELAY, None);
                } else {
                    set_open(false);
                }
            }
            media::WM_MEDIA => {
                with_app(|a| a.media = media::STATE.lock().unwrap().clone());
                widgets::changed();
                redraw();
            }
            WM_TIMER if wp.0 == TIMER_COUNT => {
                let (beep, running) = with_app(|a| (a.tools.timer.finished() && a.tools.timer.sound, a.tools.timer.ends.is_some())).unwrap_or_default();
                if beep {
                    let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
                }
                if !running {
                    let _ = KillTimer(Some(hwnd), TIMER_COUNT);
                }
                redraw();
                side::redraw();
            }
            WM_TIMER if wp.0 == TIMER_WAVE => redraw(),
            sound::WM_OUTPUT => {
                with_app(|a| if a.volume.is_some() { a.volume = system::Volume::open() });
                bar::reopen_volume();
                quick::open_audio();
                redraw();
                side::redraw();
            }
            WM_HOTKEY => access::pressed(wp.0),
            WM_TIMER if wp.0 == access::TIMER_EDGE => access::poll(hwnd),
            WM_TIMER if wp.0 == access::TIMER_RECORD => access::record(hwnd, false),
            notes::WM_NOTES => side::notes_changed(),
            dim::WM_DIM => dim::changed(hwnd),
            chat::WM_CHAT => {
                SetTimer(Some(hwnd), TIMER_CHAT, WAVE_MS, None);
            }
            WM_TIMER if wp.0 == TIMER_CHAT => {
                let _ = KillTimer(Some(hwnd), TIMER_CHAT);
                if chat::pump(hwnd) && with_app(|a| a.chat_open()) == Some(false) {
                    toggle_chat(true); // na czas wyboru pliku wyspa zeszła z drogi
                }
                if with_app(|a| a.panel == Some(Panel::Chat)) == Some(true) {
                    redraw();
                }
            }
            WM_KEYDOWN | WM_CHAR if with_app(|a| a.typing) == Some(true) => chat_key(hwnd, msg, wp.0 as u32),
            WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => {
                // Klik obok zwija wyspę, chyba że w polu został niewysłany tekst albo obraz, np. ktoś poszedł coś do niego skopiować.
                // Zwija ją wtedy dopiero kursor, który na nią wjedzie i odjedzie.
                if with_app(|a| std::mem::take(&mut a.typing)) == Some(true) {
                    if chat::with(|c| c.drafting()) != Some(true) {
                        SetTimer(Some(hwnd), TIMER_LEAVE, LEAVE_DELAY, None);
                    } else {
                        let _ = KillTimer(Some(hwnd), TIMER_LEAVE); // kursor zjechał z wyspy tuż przed kliknięciem
                    }
                    redraw();
                }
            }
            // Alt+F4 w czacie zamyka czat, nie program.
            WM_CLOSE if with_app(|a| a.typing) == Some(true) => close_chat(hwnd),
            WM_CLIPBOARDUPDATE => {
                if let Some(t) = tools::read_clipboard(hwnd, true) {
                    with_app(|a| a.tools.add_clip(t));
                    redraw();
                }
            }
            WM_MOUSEWHEEL => {
                let delta = (wp.0 >> 16) as i16 as f32 / 120.0;
                with_app(|a| match (a.hover, a.panel) {
                    (Some(Button::Volume | Button::Mute), _) => {
                        if let Some(v) = &a.volume {
                            v.set(v.get().0 + 0.02 * delta);
                        }
                    }
                    (Some(Button::Chat(chat::Act::Agent(_))), _) => chat::scroll_agents(-delta * 80.0),
                    (_, Some(Panel::Chat)) => chat::scroll(delta * 60.0),
                    (_, Some(p)) => {
                        let last = a.rows(p).saturating_sub(island::ROWS);
                        a.wheel = if a.wheel * delta < 0.0 { delta } else { a.wheel + delta };
                        let rows = a.wheel.trunc();
                        a.wheel -= rows;
                        a.scroll = a.scroll.saturating_add_signed(-rows as isize).min(last);
                    }
                    _ => {}
                });
                redraw();
                // Podświetlenie idzie za kursorem; ten komunikat podaje punkt ekranu.
                let mut p = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
                let _ = ScreenToClient(hwnd, &mut p);
                on_mouse_move(hwnd, LPARAM(((p.y as u16 as isize) << 16) | p.x as u16 as isize));
            }
            WM_TIMER if wp.0 == TIMER_STATS => {
                with_app(|a| a.stats.sample());
                redraw();
            }
            weather::WM_WEATHER => {
                with_app(|a| a.weather = weather::STATE.lock().unwrap().clone());
                widgets::tick();
                redraw();
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                // Przycisk puszczony na innym pulpicie (Win+L, UAC): WM_LBUTTONUP już nie przyjdzie.
                if wp.0 & 1 == 0 {
                    with_app(|a| (a.dragging_volume, a.drag_from) = (false, None));
                }
                on_mouse_move(hwnd, lp)
            }
            WM_MOUSELEAVE => {
                let _ = KillTimer(Some(hwnd), TIMER_HOVER);
                with_app(|a| {
                    a.tracking = false;
                    a.hover = None;
                    a.pressed = None;
                });
                SetTimer(Some(hwnd), TIMER_LEAVE, LEAVE_DELAY, None);
                redraw();
            }
            WM_LBUTTONDOWN => {
                let (x, y) = dip_point(hwnd, lp);
                let input = Button::Chat(chat::Act::Input);
                let volume = with_app(|a| {
                    // Lista mogła się przesunąć pod nieruchomym kursorem, więc trafienie liczy się od nowa.
                    a.hover = a.island.hits.at(x, y);
                    a.volume_moved = false;
                    a.pressed = a.hover;
                    a.drag_from = match a.hover { Some(Button::ShelfItem(i)) => Some((i, x, y)), _ => None };
                    a.dragging_volume = a.hover == Some(Button::Volume);
                    a.dragging_volume
                });
                if volume == Some(true) {
                    SetCapture(hwnd);
                    set_volume_at(x);
                }
                if with_app(|a| a.pressed == Some(input) && a.chat_open()) == Some(true) {
                    take_keyboard(hwnd);
                    with_app(|a| {
                        let r = a.island.hits.rect(input)?;
                        chat::with(|c| controls::click_field(&a.island.canvas, &mut c.draft, r, x, y))
                    });
                }
                redraw();
            }
            WM_LBUTTONUP => {
                let click = with_app(|a| {
                    a.drag_from = None;
                    if std::mem::take(&mut a.dragging_volume) {
                        a.pressed = None;
                        return None;
                    }
                    a.pressed.take().filter(|&b| Some(b) == a.hover)
                });
                let _ = ReleaseCapture();
                if let Some(Some(b)) = click {
                    on_click(hwnd, b);
                }
                redraw();
                on_mouse_move(hwnd, lp); // lista mogła się skrócić pod nieruchomym kursorem
            }
            WM_TIMER if wp.0 == TIMER_RECHECK => {
                let _ = KillTimer(Some(hwnd), TIMER_RECHECK);
                update_visibility();
                bar::foreground_changed(); // Windows czasem pokazuje pasek dopiero po zmianie okna
            }
            WM_FOREGROUND => {
                update_visibility();
                bar::foreground_changed();
                borders::focus(GetForegroundWindow());
                dim::raise();
                widgets::tick(); // pulpit mógł się właśnie odsłonić
                // Okno często zmienia rozmiar (i tytuł, np. Minecraft) chwilę po aktywacji.
                SetTimer(Some(hwnd), TIMER_RECHECK, 400, None);
            }
            WM_APPBAR if wp.0 == ABN_FULLSCREENAPP as usize => {
                SetTimer(Some(hwnd), TIMER_RECHECK, 100, None);
            }
            WM_TRAY => match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => open_settings(),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            },
            WM_RBUTTONUP => show_menu(hwnd),
            palette::WM_PALETTE => {
                let p = palette::current();
                recolor_tray(hwnd, [p.logo_back, p.logo_card]);
                bar::redraw_all();
                borders::refresh();
                redraw();
                side::redraw();
                widgets::recolor();
            }
            WM_SETTINGCHANGE if wp.0 == SPI_SETDESKWALLPAPER.0 as usize => palette::refresh(hwnd),
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                bar::rescaled();
                redraw();
                dim::sync(true);
                widgets::recolor(); // dawne miejsce widżetów może być już poza ekranem
            }
            WM_TIMECHANGE | WM_SETTINGCHANGE => {
                motion::reload(); // „Efekty animacji” w ustawieniach Windows
                redraw();
                widgets::tick();
            }
            // Przy wylogowaniu WM_DESTROY nie przychodzi, a pasek Windows zostałby przestawiony na autoukrywanie.
            WM_ENDSESSION if wp.0 != 0 => {
                bar::stop();
                dim::stop(hwnd);
            }
            WM_DESTROY => {
                let _ = windows::Win32::System::DataExchange::RemoveClipboardFormatListener(hwnd);
                remove_tray(hwnd);
                set_appbar(hwnd, false);
                side::close_now();
                quick::end_preview();
                chat::stop();
                bar::stop();
                widgets::stop();
                dim::stop(hwnd);
                borders::reset();
                drop::stop(hwnd);
                PostQuitMessage(0);
            }
            _ => {
                let (taskbar, command, reload) = with_app(|a| (a.msg_taskbar, a.msg_command, a.msg_reload)).unwrap_or_default();
                if msg == taskbar && msg != 0 {
                    // Eksplorator uruchomił się ponownie: ikona i rejestracja paska przepadły.
                    // To samo rozgłasza nasz zastępczy zasobnik, żeby programy zgłosiły mu ikony.
                    add_tray(hwnd);
                    set_appbar(hwnd, false);
                    set_appbar(hwnd, true);
                    bar::explorer_restarted();
                    widgets::reload(hwnd);
                    update_visibility();
                } else if msg == reload && msg != 0 {
                    lang::reload();
                    motion::reload();
                    chat::reload();
                    weather::reload(hwnd);
                    bar::reload(hwnd);
                    games::reload();
                    widgets::reload(hwnd);
                    palette::refresh(hwnd);
                    borders::refresh();
                    update_visibility();
                    with_app(|a| a.tools.timer.reload());
                    preview_top();
                    access::reload(hwnd);
                    redraw();
                } else if msg == command && msg != 0 {
                    if wp.0 == CMD_QUIT {
                        let _ = DestroyWindow(hwnd);
                    }
                    return access::command(hwnd, wp.0);
                } else {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
            }
        }
        LRESULT(0)
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if let Some(hwnd) = with_app(|a| a.hwnd) {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_FOREGROUND, WPARAM(0), LPARAM(0));
        }
    }
}

// ------------------------------------------------------------------ widoczność

fn update_visibility() {
    let Some((hwnd, was_hidden)) = with_app(|a| (a.hwnd, a.hidden)) else { return };
    let hide = unsafe { should_hide(hwnd) };
    if hide == was_hidden {
        // Paski i widżety utworzone, gdy wyspa jest już schowana (start przy grze, zmiana ustawień), rodzą się widoczne.
        if hide {
            bar::set_hidden(true);
            widgets::pause(true);
        }
        return;
    }
    with_app(|a| {
        a.hidden = hide;
        (a.open, a.hover, a.pressed) = (false, None, None);
        a.island.canvas.motion.reset();
        (a.panel, a.typing) = (None, false);
        (a.drag, a.strip, a.over, a.bare) = (false, false, false, false);
        (a.shown, a.slide) = (false, motion::Value::at(if a.rest == Rest::Hide { TOP_TRAVEL } else { 0.0 }));
    });
    bar::show_top(false); // zapowiedź mogła przyjść w trakcie gry; po niej góra wraca schowana, tak jak wyspa
    bar::set_hidden(hide);
    widgets::pause(hide);
    access::watch(hwnd);
    unsafe {
        if hide {
            side::close_now();
            for t in [TIMER_CLOCK, TIMER_HOVER, TIMER_LEAVE, TIMER_TICK, TIMER_LYRIC, TIMER_STATS, TIMER_WAVE] {
                let _ = KillTimer(Some(hwnd), t);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
        } else {
            redraw();
        }
    }
}

// ------------------------------------------------------------------ chowana góra ekranu

/// Czy krawędzi ma pilnować zegar w `access`.
fn top_hides() -> bool {
    with_app(|a| a.tuck) == Some(true)
}

fn top_tucked() -> bool {
    with_app(|a| a.tuck && !a.shown && !a.hidden) == Some(true)
}

/// Kursor dotknął górnej krawędzi. Z kreski od razu wyrasta cała karta: na pigułkę trzeba by celować drugi raz.
fn touch_top(middle: bool) {
    match with_app(|a| (a.hwnd, a.rest)) {
        Some((hwnd, Rest::Line)) if middle => {
            set_open(true);
            unsafe { SetTimer(Some(hwnd), TIMER_LEAVE, EDGE_DELAY, None) };
        }
        _ => show_top(true),
    }
}

fn show_top(shown: bool) {
    let changed = with_app(|a| {
        if shown && a.tucked() {
            a.island.canvas.motion.reset(); // od ostatniego razu zmienił się utwór i godzina
        }
        if shown && !a.shown {
            a.claude = claude::sessions(); // na kresce i w ukryciu nie działa zegar, który sprząta martwe sesje
        }
        a.away = None;
        let bare = a.bare && a.open;
        if shown {
            a.strip = false;
        }
        (std::mem::replace(&mut a.shown, shown) != shown).then_some(bare)
    }).flatten();
    if let Some(bare) = changed {
        bar::show_top(shown && !bare); // do półki pod plikiem rogi są zbędne
        redraw();
    }
}

/// Ustawienie od nowa; chowana góra pokazuje się przy tym na chwilę.
fn preview_top() {
    preview(taskbar::Options::read().rest);
}

fn preview(rest: [Rest; 3]) {
    let hwnd = with_app(|a| {
        (a.tuck, a.rest, a.shown) = (rest.iter().any(|&r| r != Rest::Show), rest[0], false);
        a.hwnd
    });
    show_top(true);
    with_app(|a| a.away = Some(Instant::now() + TOP_PREVIEW));
    if let Some(h) = hwnd {
        access::watch(h);
    }
}

/// Z zegara krawędzi: przeciągany plik wysuwa pasek, na który można najechać.
fn check_drag() {
    let down = button_down();
    let image = down && dragging();
    let (lost, changed) = with_app(|a| {
        let lost = !down && std::mem::take(&mut a.over); // program źródłowy zniknął bez słowa
        let drag = !a.hidden && down && (a.over || image);
        if drag && !a.drag && a.rest == Rest::Hide && !a.shown {
            if a.tucked() {
                a.island.canvas.motion.reset();
            }
            a.strip = true;
        }
        (lost.then_some(a.hwnd), std::mem::replace(&mut a.drag, drag) != drag)
    }).unwrap_or_default();
    if let Some(hwnd) = lost {
        unsafe { SetTimer(Some(hwnd), TIMER_LEAVE, LEAVE_DELAY, None) };
    }
    if changed || lost.is_some() {
        redraw();
    }
}

/// Plik wjechał na wyspę: zwinięta otwiera od razu półkę, a otwarta karta albo czat czeka tak, jak jest.
fn files_over() {
    let Some((hwnd, open)) = with_app(|a| {
        a.over = true;
        if !a.open {
            (a.bare, a.panel, a.scroll) = (true, Some(Panel::Shelf), 0);
            a.tools.prune_shelf();
        }
        (a.hwnd, a.open)
    }) else { return };
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_LEAVE);
        let _ = KillTimer(Some(hwnd), TIMER_HOVER);
    }
    if open { redraw() } else { unfold(true) }
}

/// Plik odjechał albo został upuszczony. Kartę zwinie zegar, o ile kursor nie jest nadal nad nią.
fn files_left() {
    if let Some(hwnd) = with_app(|a| {
        a.over = false;
        a.hwnd
    }) {
        unsafe { SetTimer(Some(hwnd), TIMER_LEAVE, LEAVE_DELAY, None) };
        redraw();
    }
}

fn files_dropped(files: Vec<String>) {
    let Some((hwnd, chat, bare)) = with_app(|a| (a.hwnd, a.chat_open(), a.open && a.bare)) else { return };
    // Obraz upuszczony na otwarty czat idzie do wiadomości, wszystko inne na półkę.
    let (images, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| chat && chat::image::is_image(f));
    let shelf = images.is_empty();
    if !shelf {
        chat::attach(images, hwnd);
    }
    if !files.is_empty() {
        with_app(|a| {
            a.tools.add_files(files);
            if bare {
                a.scroll = a.tools.shelf.len().saturating_sub(island::ROWS); // nowe są na końcu
            }
        });
    }
    if shelf && !bare {
        set_open(true);
        open_panel(Panel::Shelf);
    }
    redraw();
}

/// Kreska przepuszcza kliknięcia do okna pod spodem; wysuwa ją sama krawędź.
fn click_through(hwnd: HWND, on: bool) {
    unsafe {
        let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new = if on { old | WS_EX_TRANSPARENT.0 as isize } else { old & !(WS_EX_TRANSPARENT.0 as isize) };
        if new != old {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new);
        }
    }
}

/// Wysunięta góra chowa się chwilę po odjechaniu kursora, ale nie wtedy, gdy karta jest rozwinięta albo ktoś pisze w czacie.
fn check_top(p: POINT) {
    let Some(Some((hwnd, shape))) = with_app(|a| (a.tuck && a.shown && !a.hidden).then_some((a.hwnd, a.island.shape))) else { return };
    let (m, scale) = (side::monitor(hwnd).rcMonitor, unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0);
    let near = (24.0 * scale) as i32;
    let half = ((shape.right - shape.left) / 2.0 * scale) as i32 + near;
    // Z rogami cały górny pas, żeby dało się do nich dojechać.
    let across = if bar::has_top() { m.left..m.right } else { (m.left + m.right) / 2 - half..(m.left + m.right) / 2 + half };
    let band = m.top..m.top + ((TOP_GAP + island::PILL_H) * scale) as i32 + near;
    // Otwarte menu wyspy znikłoby razem z jej oknem.
    let mut gui = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let menu = unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(hwnd, None), &mut gui) }.is_ok() && gui.flags.contains(GUI_INMENUMODE);
    let over = menu || across.contains(&p.x) && band.contains(&p.y) || access::at_top(p, m, near);
    let gone = with_app(|a| {
        if over || a.open || a.typing {
            // Zapowiedź po starcie trwa dalej, dopóki kursor tu nie zajrzy.
            a.away = None;
            return false;
        }
        a.away.get_or_insert_with(Instant::now).elapsed() >= TOP_AWAY
    });
    if gone == Some(true) {
        show_top(false);
    }
}

unsafe fn should_hide(own: HWND) -> bool {
    unsafe {
        let fg = foreground();
        if fg.is_invalid() || fg == own || side::is_ours(fg) {
            return false;
        }
        let (mut exe, path) = process_of(fg);
        if exe.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
            // Ramka wspólna dla programów ze Sklepu: liczy się ten w środku.
            exe = taskbar::window_exe(fg).and_then(|p| Some(p.rsplit('\\').next()?.to_string())).unwrap_or(exe);
        }
        games::hides(&games::Window { exe: &exe, path: &path, title: &window_text(fg), class: &class_name(fg) }, || is_fullscreen(fg, own))
    }
}

unsafe fn class_name(hwnd: HWND) -> String {
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    String::from_utf16_lossy(&class[..n])
}

/// Przeniesione z IslandApp.IsForegroundFullscreen (C#).
unsafe fn is_fullscreen(fg: HWND, own: HWND) -> bool {
    unsafe {
        if matches!(class_name(fg).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        let mon = MonitorFromWindow(own, MONITOR_DEFAULTTOPRIMARY);
        if MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) != mon {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        if !GetMonitorInfoW(mon, &mut mi).as_bool() || GetWindowRect(fg, &mut r).is_err() {
            return false;
        }
        let s = mi.rcMonitor;
        if r.left > s.left || r.top > s.top || r.right < s.right || r.bottom < s.bottom {
            return false;
        }
        // Zmaksymalizowane okno bez ramki (Discord, VS Code) przy autoukrywaniu paska też zajmuje cały ekran.
        let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
        if style & WS_MAXIMIZE.0 != 0 {
            return SHQueryUserNotificationState() == Ok(QUNS_RUNNING_D3D_FULL_SCREEN);
        }
        style & WS_CAPTION.0 != WS_CAPTION.0
    }
}

/// Nazwa pliku i pełna ścieżka procesu okna. Nazwę daje migawka procesów – działa też dla
/// procesów chronionych (Valorant), których nie da się otworzyć.
unsafe fn process_of(hwnd: HWND) -> (String, String) {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut path = String::new();
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok() {
                path = String::from_utf16_lossy(&buf[..len as usize]);
            }
            let _ = CloseHandle(h);
        }
        let mut exe = String::new();
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                if e.th32ProcessID == pid {
                    let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                    exe = String::from_utf16_lossy(&e.szExeFile[..n]);
                    break;
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        (exe, path)
    }
}

unsafe fn window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

// ------------------------------------------------------------------ mysz i rozwijanie

/// Punkt z lParam komunikatu myszy w DIP okna.
fn dip_point(hwnd: HWND, lp: LPARAM) -> (f32, f32) {
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    ((lp.0 & 0xFFFF) as i16 as f32 / scale, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / scale)
}

fn set_volume_at(x: f32) {
    with_app(|a| {
        if let (Some(v), Some(r)) = (&a.volume, a.island.hits.rect(Button::Volume)) {
            v.set((x - r.left) / (r.right - r.left));
        }
    });
}

fn on_mouse_move(hwnd: HWND, lp: LPARAM) {
    let (x, y) = dip_point(hwnd, lp);
    if with_app(|a| a.dragging_volume) == Some(true) {
        with_app(|a| a.volume_moved = true);
        set_volume_at(x);
        redraw();
        return;
    }
    // Przeciągnięcie pliku z półki zaczyna się po kilku pikselach ruchu z wciśniętym przyciskiem.
    let drag = with_app(|a| {
        let (i, x0, y0) = a.drag_from?;
        ((x - x0).abs() + (y - y0).abs() > 5.0).then(|| {
            (a.drag_from, a.pressed) = (None, None);
            a.tools.shelf.get(i as usize).cloned()
        })?
    });
    if let Some(Some(path)) = drag {
        if tools::drag_out(hwnd, &path) {
            with_app(|a| {
                a.tools.shelf.retain(|p| *p != path);
                a.tools.save();
            });
        }
        unsafe { SetTimer(Some(hwnd), TIMER_LEAVE, LEAVE_DELAY, None) };
        redraw();
        return;
    }
    let changed = with_app(|a| {
        if !a.tracking {
            a.tracking = true;
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
                let _ = KillTimer(Some(hwnd), TIMER_LEAVE);
                if !a.open {
                    SetTimer(Some(hwnd), TIMER_HOVER, HOVER_DELAY, None);
                }
            }
        }
        let hover = a.island.hits.at(x, y);
        std::mem::replace(&mut a.hover, hover) != hover
    });
    if changed == Some(true) {
        redraw();
    }
}

/// Kursor w pikselach ekranu; None na ekranie blokady i przy pytaniu UAC.
fn cursor() -> Option<POINT> {
    #[cfg(test)]
    if let Some(p) = tests::CURSOR.get() {
        return Some(p);
    }
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok().map(|_| p)
}

fn dragging() -> bool {
    #[cfg(test)]
    return tests::DRAG.get();
    #[cfg(not(test))]
    drop::in_progress()
}

/// Przycisk myszy wciśnięty gdziekolwiek na ekranie.
fn button_down() -> bool {
    #[cfg(test)]
    return tests::BUTTON.get();
    #[cfg(not(test))]
    access::mouse_down()
}

/// Kursor przy samej krawędzi, nad kartą: wyspa wisi trochę niżej, więc okna pod nim nie ma, a nikt od niej nie odjechał.
fn cursor_above_shape(hwnd: HWND) -> bool {
    let (Some(p), Some(shape)) = (cursor(), with_app(|a| a.island.shape)) else { return false };
    let (m, scale) = (side::monitor(hwnd).rcMonitor, unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0);
    let gap = ((TOP_GAP + 2.0) * scale) as i32;
    let half = ((shape.right - shape.left) / 2.0 * scale) as i32;
    access::at_middle(p, m, gap) || (0..gap).contains(&(p.y - m.top)) && (p.x - (m.left + m.right) / 2).abs() <= half
}

/// Czy kursor leży w kształcie narysowanym w ostatniej klatce. Liczone geometrycznie, bo testy trafienia
/// okna warstwowego (WindowFromPoint) bywają nieaktualne, gdy kształt zmienia się pod kursorem.
fn cursor_over_shape(hwnd: HWND) -> bool {
    let mut w = RECT::default();
    let (Some(p), Ok(())) = (cursor(), unsafe { GetWindowRect(hwnd, &mut w) }) else { return false };
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let (x, y) = ((p.x - w.left) as f32 / scale, (p.y - w.top) as f32 / scale);
    with_app(|a| {
        ui::contains(&a.island.shape, x, y)
    })
    .unwrap_or(false)
}

/// Rozwija albo zwija wyspę. Stan i pola klikalne zmieniają się od razu, ruch jest tylko w rysowaniu.
fn set_open(open: bool) {
    let bare = with_app(|a| if open { std::mem::take(&mut a.bare) } else { a.bare && a.open }) == Some(true);
    unfold(open);
    if bare && !open && top_hides() {
        with_app(|a| a.strip = a.rest == Rest::Hide);
        show_top(false); // po odłożeniu pliku pigułka nie ma po co zostawać
    }
}

fn unfold(open: bool) {
    if open {
        show_top(true); // także skrótem, gdy wyspa jest schowana
    }
    let Some(hwnd) = with_app(|a| {
        if open && !a.open {
            a.stats.reset();
            a.stats.sample();
            a.volume = system::Volume::open();
        }
        if !open {
            (a.panel, a.hover, a.pressed) = (None, None, None);
        }
        a.open = open;
        a.hwnd
    }) else { return };
    unsafe {
        if open {
            SetTimer(Some(hwnd), TIMER_STATS, 1000, None);
            weather::refresh(hwnd);
        } else {
            let _ = KillTimer(Some(hwnd), TIMER_STATS);
        }
    }
    redraw();
}

// ------------------------------------------------------------------ rysowanie

fn redraw() {
    with_app(|a| {
        if a.hidden || a.tucked() {
            return;
        }
        if let Err(e) = unsafe { paint(a) } {
            log(&format!("Rysowanie: {e}"));
        }
    });
}

unsafe fn paint(a: &mut App) -> Result<()> {
    unsafe {
        let (gone, alpha) = side::slide(&mut a.slide, a.rest != Rest::Hide || a.shown || a.drag, TOP_TRAVEL, TOP_GAP);
        if a.slide.x >= TOP_TRAVEL && !a.drag {
            a.strip = false;
        }
        if a.tucked() {
            for t in [TIMER_CLOCK, TIMER_TICK, TIMER_LYRIC, TIMER_WAVE] {
                let _ = KillTimer(Some(a.hwnd), t);
            }
            let _ = ShowWindow(a.hwnd, SW_HIDE);
            return Ok(());
        }
        if a.slide.moving() {
            motion::request(a.hwnd);
        }
        let t = GetLocalTime();
        let clock = format!("{}:{:02}", t.wHour, t.wMinute);
        let (date, date_long) = dates(&t);
        // Następne budzenie na początku kolejnej minuty.
        let ms = (60 - t.wSecond as u32) * 1000 - t.wMilliseconds as u32 + 30;
        let thin = a.thin();
        click_through(a.hwnd, thin && !a.drag);
        if thin {
            let _ = KillTimer(Some(a.hwnd), TIMER_CLOCK); // na kresce nie ma zegara
        } else {
            SetTimer(Some(a.hwnd), TIMER_CLOCK, ms, None);
        }

        // Pasek postępu odświeżany co sekundę tylko wtedy, gdy karta jest rozwinięta i coś gra.
        if a.open && a.media.playing {
            SetTimer(Some(a.hwnd), TIMER_TICK, 1000, None);
        } else {
            let _ = KillTimer(Some(a.hwnd), TIMER_TICK);
        }
        let now = GetSystemTimeAsFileTime();
        let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;

        // Tekst piosenki: bieżąca linijka i budzik na początek następnej.
        let pos = a.media.position_at(now) + if a.media.playing && motion::level() != Level::Off { LYRIC_LEAD } else { 0 };
        let line = a.media.lyrics.as_ref().and_then(|l| lyrics::line_at(l, pos));
        let next_line = a.media.lyrics.as_ref().and_then(|l| l.get(line.map_or(0, |i| i + 1))).map(|n| n.0);
        match next_line.filter(|_| a.media.playing && !thin) {
            Some(t) => {
                SetTimer(Some(a.hwnd), TIMER_LYRIC, ((t - pos) as f64 / a.media.speed() / 10_000.0).clamp(10.0, 60_000.0) as u32 + 5, None);
            }
            None => {
                let _ = KillTimer(Some(a.hwnd), TIMER_LYRIC);
            }
        }

        let scale = GetDpiForWindow(a.hwnd) as f32 / 96.0;
        let mi = side::monitor(a.hwnd);
        let s = mi.rcMonitor;
        a.chat_h = island::chat_h((mi.rcWork.bottom - s.top) as f32 / scale - 2.0 * TOP_GAP);

        let full = motion::level() == Level::Full;
        let frame = island::Frame {
            clock: &clock,
            media: &a.media,
            open: a.open,
            thin,
            drag: a.drag,
            over: a.over,
            bare: a.bare,
            hover: a.hover,
            pressed: a.pressed,
            now,
            line,
            date: &date,
            date_long: &date_long,
            stats: &a.stats,
            weather: a.weather.as_ref(),
            panel: a.panel,
            panel_h: a.panel.map_or(0.0, |p| a.full_h(p)),
            chat_h: a.chat_h,
            typing: a.typing,
            scroll: a.scroll,
            tools: &a.tools,
            // Też w trakcie zwijania, żeby suwak zgasł razem z resztą.
            volume: if a.open || a.island.card.is_some() || a.island.shape.bottom > ui::SHADOW + island::PILL_H + 1.0 { a.volume.as_ref().map(|v| v.get()) } else { None },
            dragged: a.volume_moved,
            claude: &a.claude,
            wave: if full { a.started.elapsed().as_secs_f32() % 1000.0 } else { 0.0 },
        };
        a.island.render(&frame, scale)?;
        // Fala płynie sama tylko wtedy, gdy klatek nie daje już inny ruch.
        if full && a.open && a.media.playing && !a.island.canvas.motion.moving() {
            SetTimer(Some(a.hwnd), TIMER_WAVE, WAVE_MS, None);
        } else {
            let _ = KillTimer(Some(a.hwnd), TIMER_WAVE);
        }

        let pos = POINT {
            x: (s.left + s.right - a.island.canvas.size().cx) / 2,
            y: s.top + ((TOP_GAP - ui::SHADOW) * scale).round() as i32 - (gone * scale).round() as i32,
        };
        // Zjeżdżająca wyspa nie może wyjść na monitor powyżej.
        let size = a.island.canvas.size();
        let cut = if gone > 0.0 { (s.top - pos.y).clamp(0, size.cy - 1) } else { 0 };
        a.island.canvas.present_part(a.hwnd, POINT { y: pos.y + cut, ..pos }, RECT { left: 0, top: cut, right: size.cx, bottom: size.cy }, alpha)?;
        if !IsWindowVisible(a.hwnd).as_bool() {
            let _ = ShowWindow(a.hwnd, SW_SHOWNOACTIVATE);
            dim::raise(); // wysunięta wyspa wchodzi nad przyciemnienie
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ panele i kliknięcia

fn open_panel(p: Panel) {
    if p == Panel::Chat {
        chat::to_end();
    } else {
        give_keyboard_back();
    }
    with_app(|a| {
        a.bare = false;
        a.panel = Some(p);
        a.scroll = 0;
        if p == Panel::Shelf {
            a.tools.prune_shelf();
        }
    });
    redraw();
}

fn close_panel() {
    give_keyboard_back();
    with_app(|a| a.panel = None);
    redraw();
}

/// Otwiera albo zamyka czat spoza wyspy. Skrót (`keys`) stawia od razu kursor w polu, przycisk na pasku nie zabiera klawiatury.
pub fn toggle_chat(keys: bool) {
    let Some((hwnd, false, open, typing)) = with_app(|a| (a.hwnd, a.hidden, a.chat_open(), a.typing)) else { return };
    if open && (typing || !keys) {
        return close_chat(hwnd);
    }
    set_open(true);
    if !open {
        open_panel(Panel::Chat);
    }
    if keys {
        take_keyboard(hwnd);
        redraw();
    } else {
        unsafe { SetTimer(Some(hwnd), TIMER_LEAVE, CALL_DELAY, None) };
    }
}

fn close_chat(hwnd: HWND) {
    if cursor_over_shape(hwnd) {
        close_panel();
    } else {
        give_keyboard_back();
        set_open(false);
    }
}

// Testy okien działają na osobnym pulpicie, który nie ma aktywnego okna systemu, tylko aktywne okno wątku. Dzięki temu
// nie ruszają też fokusu użytkownika i nie zależą od tego, czy Windows pozwoli im go zabrać.

fn foreground() -> HWND {
    unsafe { if cfg!(test) { GetActiveWindow() } else { GetForegroundWindow() } }
}

fn focus(hwnd: HWND) {
    unsafe {
        if cfg!(test) {
            let _ = SetActiveWindow(hwnd);
        } else {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

/// Jedyne miejsce, w którym wyspa staje się aktywnym oknem na dłużej: klik w pole czatu albo skrót.
fn take_keyboard(hwnd: HWND) {
    if with_app(|a| a.typing) != Some(false) {
        return;
    }
    unsafe {
        let back = foreground();
        focus(hwnd);
        let typing = foreground() == hwnd;
        with_app(|a| (a.typing, a.back) = (typing, back));
        dim::raise(); // aktywne okno wchodzi nad przyciemnienie
        bar::foreground_changed(); // zmian fokusu na własne okna nie dostajemy, a pasek Windows mógł zostać po Starcie
        if !typing {
            SetTimer(Some(hwnd), TIMER_LEAVE, CALL_DELAY, None); // Windows odmówił
        }
    }
}

/// Klawiatura wraca do okna sprzed czatu, a gdy go już nie ma – do następnego z wierzchu.
fn give_keyboard_back() {
    let Some(Some((hwnd, back))) = with_app(|a| std::mem::take(&mut a.typing).then_some((a.hwnd, a.back))) else { return };
    hand_over(hwnd, back);
}

/// Oddaje klawiaturę oknu `back`, a gdy już go nie ma, temu na wierzchu.
fn hand_over(hwnd: HWND, back: HWND) {
    unsafe {
        // Prawy panel chowa się, gdy traci klawiaturę, więc nie ma jej do kogo oddać.
        let usable = back != hwnd && !side::is_ours(back) && IsWindowVisible(back).as_bool() && !IsIconic(back).as_bool() && !taskbar::is_cloaked(back);
        focus(if usable { back } else { taskbar::front().unwrap_or(GetShellWindow()) });
    }
}

fn chat_key(hwnd: HWND, msg: u32, vk: u32) {
    if msg == WM_KEYDOWN && vk == VK_ESCAPE.0 as u32 {
        return close_chat(hwnd);
    }
    let paste = controls::pasted(hwnd, msg, vk);
    if paste.is_none() && msg == WM_CHAR && vk == 0x16 {
        if chat::paste(hwnd) {
            redraw();
        }
        return;
    }
    let key = with_app(|a| {
        let r = a.island.hits.rect(Button::Chat(chat::Act::Input));
        chat::with(|c| controls::field_key(&a.island.canvas, &mut c.draft, r, msg, vk, paste))
    });
    match key.flatten() {
        Some(input::Key::Submit) => chat::click(chat::Act::Send, hwnd),
        Some(input::Key::Changed) => _ = chat::with(|c| c.typed()),
        _ => return,
    }
    redraw();
}

fn on_click(hwnd: HWND, b: Button) {
    use Button as B;
    match b {
        B::Prev | B::Toggle | B::Next => {
            with_app(|a| {
                let _ = a.media_tx.send(match b { B::Prev => media::Cmd::Prev, B::Next => media::Cmd::Next, _ => media::Cmd::Toggle });
            });
        }
        B::Mute => {
            with_app(|a| a.volume.as_ref().map(|v| v.toggle_mute()));
        }
        B::Volume => {}
        B::Tool(p) => {
            if with_app(|a| a.panel == Some(p)) == Some(true) { close_panel() } else { open_panel(p) }
        }
        B::Settings => open_settings(),
        B::Side => side::toggle(),
        // Wyspa jest nad wszystkimi oknami i zasłoniłaby okno wyboru, więc schodzi z drogi; czat wraca po wybraniu.
        B::Chat(chat::Act::Attach) => {
            give_keyboard_back();
            set_open(false);
            chat::pick(hwnd);
        }
        B::Chat(act) => chat::click(act, hwnd),
        B::Date => side::open_calendar(),
        B::ClaudeSession(i) => {
            if let Some(Some(s)) = with_app(|a| a.claude.get(i as usize).cloned()) {
                s.focus();
            }
        }
        B::Clip(i) => {
            if let Some(Some(text)) = with_app(|a| a.tools.clips.get(i as usize).cloned()) {
                tools::write_clipboard(hwnd, &text);
            }
        }
        B::ShelfItem(i) => {
            if let Some(Some(path)) = with_app(|a| a.tools.shelf.get(i as usize).cloned()) {
                tools::open(&path);
            }
        }
        B::ShelfRemove(i) => {
            with_app(|a| {
                if (i as usize) < a.tools.shelf.len() {
                    a.tools.shelf.remove(i as usize);
                    a.tools.save();
                }
            });
        }
    }
}

/// Timer uruchomiony, wstrzymany albo zmieniony w panelu: odliczanie w pigułce.
fn timer_changed() {
    let Some((hwnd, running)) = with_app(|a| (a.hwnd, a.tools.timer.ends.is_some())) else { return };
    unsafe {
        if running {
            SetTimer(Some(hwnd), TIMER_COUNT, 1000, None);
        } else {
            let _ = KillTimer(Some(hwnd), TIMER_COUNT);
        }
    }
    redraw();
}

/// Data w języku interfejsu: krótka do paska („niedz., 21 gru”, „Mon, 21 Dec”) i pełna („niedziela, 21 grudnia”, „Monday, 21 December”).
fn dates(t: &SYSTEMTIME) -> (String, String) {
    let (d, m) = (t.wDayOfWeek as usize % 7, (t.wMonth as usize).clamp(1, 12) - 1);
    let day = [
        tr("niedziela", "Sunday"), tr("poniedziałek", "Monday"), tr("wtorek", "Tuesday"), tr("środa", "Wednesday"),
        tr("czwartek", "Thursday"), tr("piątek", "Friday"), tr("sobota", "Saturday"),
    ][d];
    let day_short = [
        tr("niedz.", "Sun"), tr("pon.", "Mon"), tr("wt.", "Tue"), tr("śr.", "Wed"), tr("czw.", "Thu"), tr("pt.", "Fri"), tr("sob.", "Sat"),
    ][d];
    let month = [
        tr("stycznia", "January"), tr("lutego", "February"), tr("marca", "March"), tr("kwietnia", "April"), tr("maja", "May"), tr("czerwca", "June"),
        tr("lipca", "July"), tr("sierpnia", "August"), tr("września", "September"), tr("października", "October"), tr("listopada", "November"),
        tr("grudnia", "December"),
    ][m];
    let month_short = [
        tr("sty", "Jan"), tr("lut", "Feb"), tr("mar", "Mar"), tr("kwi", "Apr"), tr("maj", "May"), tr("cze", "Jun"),
        tr("lip", "Jul"), tr("sie", "Aug"), tr("wrz", "Sep"), tr("paź", "Oct"), tr("lis", "Nov"), tr("gru", "Dec"),
    ][m];
    (format!("{day_short}, {} {month_short}", t.wDay), format!("{day}, {} {month}", t.wDay))
}

// ------------------------------------------------------------------ zasobnik i powłoka

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

fn add_tray(hwnd: HWND) {
    let mut d = tray_data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = with_app(|a| a.icon).unwrap_or_default();
    for (dst, src) in d.szTip.iter_mut().zip("Featherdeck".encode_utf16()) {
        *dst = src;
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
    }
}

/// Ikona zasobnika w kolorach logo. Gdy rysowanie się nie uda, zostaje dotychczasowa.
fn recolor_tray(hwnd: HWND, colors: [palette::Color; 2]) {
    if with_app(|a| a.icon_colors == Some(colors)) != Some(false) {
        return;
    }
    let icon = match logo::icon(unsafe { GetSystemMetrics(SM_CXSMICON) }, colors[0], colors[1]) {
        Ok(i) => i,
        Err(e) => return log(&format!("Ikona zasobnika: {e}")),
    };
    // Najpierw podmiana, potem zwolnienie starej: po restarcie Eksploratora add_tray bierze `a.icon`.
    let old = with_app(|a| {
        a.icon_colors = Some(colors);
        std::mem::replace(&mut a.icon, icon)
    });
    let mut d = tray_data(hwnd);
    (d.uFlags, d.hIcon) = (NIF_ICON, icon);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        if let Some(old) = old {
            let _ = DestroyIcon(old);
        }
    }
}

fn remove_tray(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
    }
}

/// Rejestracja jako pasek aplikacji bez rezerwowania miejsca – tylko po to, by powłoka zgłaszała pełny ekran.
fn set_appbar(hwnd: HWND, on: bool) {
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: WM_APPBAR, ..Default::default() };
    unsafe {
        SHAppBarMessage(if on { ABM_NEW } else { ABM_REMOVE }, &mut d);
    }
}

fn show_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, MENU_SETTINGS, &HSTRING::from(tr("Ustawienia", "Settings")));
        let look = match widgets::shown() { Some(true) => MF_CHECKED, Some(false) => MF_STRING, None => MF_GRAYED };
        let _ = AppendMenuW(menu, look, MENU_WIDGETS, &HSTRING::from(tr("Widżety na tapecie", "Desktop widgets")));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, &HSTRING::from(tr("Zamknij", "Quit")));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let back = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd); // bez tego menu nie zamknie się po kliknięciu obok
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, p.x, p.y, hwnd, None).0 as usize;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        // Zostawiona z klawiaturą wyspa zjadałaby pisanie, a Alt+F4 zamknąłby cały program. Ustawienia same biorą fokus.
        if cmd != MENU_SETTINGS && GetForegroundWindow() == hwnd && with_app(|a| a.typing) == Some(false) {
            hand_over(hwnd, back);
        }
        match cmd {
            MENU_SETTINGS => open_settings(),
            MENU_WIDGETS => {
                widgets::toggle(hwnd);
                palette::refresh(hwnd); // zegar dobiera kolor do miejsca, w którym teraz stoi
            }
            MENU_QUIT => {
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

/// Okno ustawień zostaje w wersji C#. Otwarte wyciąga na wierzch sama wyspa: to ona dostała klik, więc tylko jej Windows
/// na to pozwala (nowy proces ustawień mógłby najwyżej mrugnąć przyciskiem na pasku).
fn open_settings() {
    if let Some(h) = [w!("Featherdeck – ustawienia"), w!("Featherdeck – settings")].into_iter().find_map(|t| unsafe { FindWindowW(None, t).ok() }) {
        return raise(h);
    }
    // Gotowa paczka (Featherdeck.exe nad folderem island) albo układ z repo; jak Store.IslandExe w C#.
    let Some(exe) = std::env::current_exe().ok().and_then(|e| {
        let packed = e.ancestors().nth(2)?.join("Featherdeck.exe");
        if packed.exists() { Some(packed) } else { Some(e.ancestors().nth(4)?.join(r"dist\Featherdeck.exe")) }
    }) else { return };
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        ShellExecuteW(None, w!("open"), &HSTRING::from(exe.as_path()), w!("--settings"), None, SW_SHOWNORMAL);
    }
}

/// Okno na wierzch z fokusem; zminimalizowane wraca, zmaksymalizowane zostaje zmaksymalizowane.
fn raise(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE); // zajęte okno ustawień nie może zatrzymać wyspy
        }
        let _ = SetForegroundWindow(GetLastActivePopup(h)); // otwarte pytanie blokuje swoje okno
        // Gdy Windows odmówi fokusu, okno i tak ma wyjść na wierzch; ASYNC z tego samego powodu co wyżej.
        for z in [HWND_TOPMOST, HWND_NOTOPMOST] {
            let _ = SetWindowPos(h, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
}

/// Ikona zasobnika z pliku .ico wkompilowanego w program: wybiera obraz najbliższy rozmiarowi małej ikony.
fn load_icon() -> HICON {
    let want = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let ico = ICON_ICO;
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let best = (0..count)
        .map(|i| &ico[6 + 16 * i..22 + 16 * i])
        .min_by_key(|e| {
            let w = if e[0] == 0 { 256 } else { e[0] as i32 };
            (w - want).abs() + if w < want { 1000 } else { 0 } // wolimy pomniejszać niż powiększać
        });
    let Some(e) = best else { return HICON::default() };
    let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
    let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
    unsafe {
        CreateIconFromResourceEx(&ico[off..off + len], true, 0x30000, want, want, LR_DEFAULTCOLOR)
            .unwrap_or_default()
    }
}

/// `%APPDATA%\Featherdeck\settings.json` zapisywany przez okno ustawień (C#).
fn settings() -> Option<windows::Data::Json::JsonObject> {
    let path = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join(r"Featherdeck\settings.json");
    let text = std::fs::read_to_string(path).ok()?;
    windows::Data::Json::JsonObject::Parse(&HSTRING::from(text.trim_start_matches('\u{feff}'))).ok()
}

fn log(line: &str) {
    use std::io::Write;
    let Ok(dir) = std::env::var("APPDATA") else { return };
    let path = std::path::Path::new(&dir).join("Featherdeck").join("featherdeck.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn dane_sprzed_zmiany_nazwy() {
        let dir = std::env::temp_dir().join(format!("featherdeck-test-nazwa-{}", std::process::id()));
        let (old, new) = (dir.join("Atoll"), dir.join("Featherdeck"));
        let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default();
        std::fs::create_dir_all(old.join("teksty")).unwrap();
        std::fs::create_dir_all(new.join("claude")).unwrap(); // hook zdążył założyć folder przed pierwszym startem
        std::fs::write(old.join("settings.json"), "stare").unwrap();
        std::fs::write(old.join("state.json"), "stary").unwrap();
        std::fs::write(new.join("state.json"), "nowy").unwrap();
        adopt(&old, &new);
        assert_eq!(read(&new.join("settings.json")), "stare");
        assert!(new.join("teksty").is_dir());
        assert_eq!((read(&new.join("state.json")), read(&old.join("state.json"))), ("nowy".into(), "stary".into()), "bez nadpisywania i kasowania");
        adopt(&dir.join("nie-ma"), &dir.join("nie-powstanie"));
        assert!(!dir.join("nie-powstanie").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    thread_local! {
        /// Udawany kursor: na pulpicie testu prawdziwego nie da się odczytać.
        pub static CURSOR: std::cell::Cell<Option<POINT>> = const { std::cell::Cell::new(None) };
        pub static BUTTON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        pub static DRAG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Niewidoczny pulpit dla testów okien: niczego nie zabiera użytkownikowi. Fokus jest wspólny, więc testy idą po kolei.
    pub unsafe fn test_desktop() -> std::sync::MutexGuard<'static, ()> {
        windows_core::link!("user32.dll" "system" fn CreateDesktopW(name: PCWSTR, device: PCWSTR, mode: *const u8, flags: u32, access: u32, sa: *const u8) -> *mut u8);
        windows_core::link!("user32.dll" "system" fn SetThreadDesktop(desktop: *mut u8) -> BOOL);
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // Pulpit o tej samej nazwie byłby wspólny z testami puszczonymi obok, a te zabierałyby sobie fokus.
        let name = HSTRING::from(format!("Featherdeck.Test.{}", std::process::id()));
        unsafe {
            let desktop = CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), std::ptr::null(), 0, GENERIC_ALL.0, std::ptr::null());
            assert!(!desktop.is_null() && SetThreadDesktop(desktop).as_bool());
            // Okna poprzedniego testu giną dopiero z jego wątkiem, już po zwolnieniu blokady; znikając, psują przegląd okien.
            unsafe extern "system" fn any(_: HWND, found: LPARAM) -> BOOL {
                unsafe { *(found.0 as *mut bool) = true };
                false.into()
            }
            for _ in 0..40 {
                let mut found = false;
                let _ = EnumWindows(Some(any), LPARAM(&raw mut found as isize));
                if !found {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        guard
    }

    /// Na osobnym, niewidocznym pulpicie: nie widzi prawdziwego okna ustawień i nie zabiera nikomu fokusu.
    #[test]
    fn otwarte_ustawienia_ida_na_wierzch() {
        std::thread::spawn(|| unsafe {
            let _one = test_desktop();
            let window = |title: PCWSTR| CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), title, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 300, 200, None, None, None, None).unwrap();
            let settings = window(w!("Featherdeck – settings"));
            let cover = window(w!("inne okno"));
            let above = |a: HWND, b: HWND| std::iter::successors(GetWindow(a, GW_HWNDNEXT).ok(), |&h| GetWindow(h, GW_HWNDNEXT).ok()).any(|h| h == b);
            for state in [SW_SHOWNORMAL, SW_SHOWMAXIMIZED] {
                let _ = ShowWindow(settings, state);
                for minimized in [false, true] {
                    if minimized {
                        let _ = ShowWindow(settings, SW_MINIMIZE);
                    }
                    let _ = SetWindowPos(cover, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                    assert!(minimized || above(cover, settings));
                    open_settings();
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m); // tu dochodzi ShowWindowAsync
                    }
                    assert!(above(settings, cover), "na wierzchu ({state:?}, zminimalizowane: {minimized})");
                    assert!(!IsIconic(settings).as_bool() && IsZoomed(settings).as_bool() == (state == SW_SHOWMAXIMIZED), "rozmiar bez zmian");
                }
            }
        })
        .join()
        .unwrap();
    }

    /// Na niewidocznym pulpicie nie ma Eksploratora, więc zasobnik udaje okno testu: widać, co dostałaby powłoka.
    #[test]
    fn zasobnik_idzie_za_motywem() {
        static SEEN: std::sync::Mutex<Vec<(u32, bool)>> = std::sync::Mutex::new(Vec::new());
        extern "system" fn shell(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            unsafe {
                if msg != WM_COPYDATA {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let data = *((*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT)).lpData as *const [u32; 8]);
                let copy = CopyIcon(HICON(data[7] as i32 as isize as *mut _)); // uda się tylko z żywą ikoną
                SEEN.lock().unwrap().push((data[1], copy.is_ok()));
                let _ = copy.map(|i| DestroyIcon(i));
                LRESULT(1)
            }
        }
        std::thread::spawn(|| unsafe {
            let _one = test_desktop();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(shell), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() });
            let window = |class: PCWSTR| CreateWindowExW(Default::default(), class, None, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();
            window(w!("Shell_TrayWnd"));
            let hwnd = window(w!("Static"));
            APP.set(Some(App::new(hwnd, std::sync::mpsc::channel().0).unwrap()));
            add_tray(hwnd);
            let handles = || [GR_GDIOBJECTS, GR_USEROBJECTS].map(|k| GetGuiResources(GetCurrentProcess(), k) as i32);
            let color = |i: i32| [[i as f32 / 60.0, 0.2, 0.4], [1.0; 3]];
            recolor_tray(hwnd, color(0));
            let before = handles();
            for i in 1..=50 {
                recolor_tray(hwnd, color(i));
                recolor_tray(hwnd, color(i)); // te same kolory: bez rysowania i bez komunikatu
            }
            let after = handles();
            println!("uchwyty GDI i USER: {before:?} -> {after:?}");
            // Inne testy biegną obok i też mają uchwyty; wyciek jednego na zmianę dałby 50.
            assert!(after.iter().zip(before).all(|(a, b)| a - b < 25), "{before:?} -> {after:?}");
            add_tray(hwnd); // Eksplorator wrócił
            let seen = std::mem::take(&mut *SEEN.lock().unwrap());
            assert!(seen.iter().all(|s| s.1), "każda wysłana ikona jest żywa");
            let kinds: Vec<u32> = seen.iter().map(|s| s.0).collect();
            assert_eq!(kinds, [&[NIM_ADD.0][..], &[NIM_MODIFY.0; 51], &[NIM_ADD.0]].concat());
            assert!(with_app(|a| a.icon_colors) == Some(Some(color(50))), "po powrocie Eksploratora ikona w ostatnich kolorach");
            APP.set(None);
        })
        .join()
        .unwrap();
    }

    /// Prawdziwe okno wyspy, widoczne na pulpicie testu, i okno innego programu, które ma klawiaturę.
    pub fn test_island() -> (HWND, HWND) {
        motion::test::CLOCK.set(Some((Level::Full, None)));
        *weather::NEXT.lock().unwrap() = Some(Instant::now() + std::time::Duration::from_secs(3600)); // bez sieci
        let hwnd = unsafe {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: w!("Featherdeck.PillTest"), ..Default::default() });
            CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Featherdeck.PillTest"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap()
        };
        let other = unsafe { CreateWindowExW(Default::default(), w!("Static"), w!("Inny program"), WS_POPUP | WS_VISIBLE, 0, 900, 50, 50, None, None, None, None) }.unwrap();
        let mut app = App::new(hwnd, std::sync::mpsc::channel().0).unwrap();
        app.hidden = false;
        APP.set(Some(app));
        redraw();
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        focus(other);
        (hwnd, other)
    }

    /// Program z listy na wierzchu: znika wyspa i widżety, a po zdjęciu go z listy wszystko wraca bez zmiany fokusu.
    #[test]
    fn chowa_sie_przy_programie_z_listy() {
        let _one = unsafe { test_desktop() };
        let (hwnd, other) = test_island();
        let desk = widgets::tests::open(hwnd, "{}");
        let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_uppercase();
        let shown = |json: &str| {
            games::tests::set(json);
            update_visibility();
            [hwnd, desk].map(|h| unsafe { IsWindowVisible(h) }.as_bool())
        };
        let list = format!(r#"{{"Apps": ["{exe}"]}}"#);
        assert_eq!(shown("{}"), [true; 2]);
        assert_eq!(shown(&list), [false; 2]);
        assert_eq!(shown("{}"), [true; 2]);
        assert_eq!(shown(&list), [false; 2]);
        focus(hwnd); // wyspa nigdy nie chowa się sama przed sobą
        assert_eq!(shown(&list), [true; 2]);
        focus(other);
        assert_eq!(shown(&format!(r#"{{"Apps": ["{exe}"], "Keep": ["{exe}"]}}"#)), [true; 2]);
        widgets::stop();
        APP.set(None);
    }

    /// Schowana góra: dotknięcie środka górnej krawędzi ją wysuwa, rogi i przelot nie, a odjechanie chowa. Skrót czatu działa bez myszy.
    #[test]
    fn gora_wysuwa_sie_od_krawedzi() {
        let _one = unsafe { test_desktop() };
        let (hwnd, _) = test_island();
        motion::test::CLOCK.set(Some((Level::Off, None)));
        access::set_delay(Duration::from_millis(100));
        let m = side::monitor(hwnd).rcMonitor;
        let (w, mid) = (m.right - m.left, (m.left + m.right) / 2);
        let cursor = |x: i32, y: i32| CURSOR.set(Some(POINT { x, y }));
        let wait = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                access::poll(hwnd);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();
        cursor(mid, m.top + 500);
        preview([Rest::Hide; 3]);
        wait(700);
        assert!(visible(), "zapowiedź po starcie trwa dłużej niż zwykłe chowanie");
        with_app(|a| a.away = Some(Instant::now()));
        wait(600);
        assert!(!visible(), "schowana");
        for x in [m.left + w / 5, m.right - 1] {
            cursor(x, m.top);
            wait(300);
            assert!(!visible(), "karty przeglądarki i przycisk zamykania zostają wolne");
        }
        cursor(mid, m.top + 5);
        wait(300);
        assert!(!visible(), "blisko to za mało, trzeba dotknąć krawędzi");
        cursor(mid, m.top);
        wait(50);
        assert!(!visible(), "przelot");
        wait(200);
        assert!(visible(), "wysunięta");
        wait(600);
        assert!(visible(), "kursor dalej przy krawędzi");
        cursor(mid, m.top + 30);
        wait(600);
        assert!(visible(), "kursor na wyspie");
        set_open(true);
        cursor(mid, m.top + 500);
        wait(600);
        assert!(visible(), "rozwinięta zwija się swoją drogą");
        set_open(false);
        wait(600);
        assert!(!visible(), "schowana po odjechaniu");
        toggle_chat(false);
        assert!(visible() && with_app(|a| a.chat_open()) == Some(true), "czat skrótem");
        set_open(false);
        wait(600);
        assert!(!visible());
        update_visibility();
        redraw();
        assert!(!visible(), "zmiana okna ani nowa minuta jej nie wyciąga");
        preview([Rest::Show; 3]);
        wait(600);
        assert!(visible() && !top_tucked(), "wyłączone: zawsze widoczna");
        let through = || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TRANSPARENT.0 != 0;
        let height = || with_app(|a| (a.island.shape.bottom - a.island.shape.top).round()).unwrap();
        preview([Rest::Line, Rest::Hide, Rest::Hide]);
        with_app(|a| a.away = Some(Instant::now()));
        wait(600);
        assert!(visible() && through() && height() == island::THIN_H, "kreska przepuszcza kliknięcia");
        with_app(|a| a.claude = vec![claude::Session::parse("working\n0\n\nmartwa\n").unwrap()]);
        cursor(mid, m.top);
        wait(300);
        let open = || with_app(|a| a.open) == Some(true);
        let leave = || unsafe { SendMessageW(hwnd, WM_TIMER, Some(WPARAM(TIMER_LEAVE)), None) };
        assert!(!through() && open() && height() > island::PILL_H, "z kreski od razu cała karta");
        assert!(with_app(|a| a.claude.is_empty()) == Some(true), "sesja bez procesu znika przy otwarciu z kreski");
        leave();
        assert!(open(), "kursor dalej przy krawędzi, nad kartą");
        cursor(mid, m.top + 500);
        leave();
        assert!(!open(), "odjechał, nie wchodząc na kartę");
        wait(600);
        assert!(through() && height() == island::THIN_H);
        APP.set(None);
    }

    /// Obraz przeciągany z innego okna: czat czeka na niego otwarty, a przy innej liście i zamkniętym czacie plik idzie na półkę.
    #[test]
    fn upuszczony_obraz_trafia_do_czatu() {
        let _one = unsafe { test_desktop() };
        let (hwnd, other) = test_island();
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
        let send = |msg: u32, wp: usize, lp: isize| unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(LPARAM(lp))) };
        let dir = std::env::temp_dir().join(format!("featherdeck-obrazy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (photo, text) = (dir.join("a.BMP"), dir.join("b.txt"));
        std::fs::write(&photo, chat::image::tests::bmp(40, 20)).unwrap();
        std::fs::write(&text, "").unwrap();
        let drop = |files: &[&std::path::Path]| files_dropped(files.iter().map(|f| f.to_str().unwrap().to_string()).collect());
        let state = || (with_app(|a| (a.open.then_some(a.panel).flatten(), a.tools.shelf.len())).unwrap(), chat::tests::draft_images());

        toggle_chat(true);
        BUTTON.set(true);
        focus(other); // wciśnięcie pliku w Eksploratorze
        for _ in 0..3 {
            send(WM_TIMER, TIMER_LEAVE, 0);
        }
        BUTTON.set(false);
        send(WM_TIMER, TIMER_LEAVE, 0);
        assert_eq!(state(), ((Some(Panel::Chat), 0), (0, 0)), "czat czeka na upuszczenie");
        drop(&[&photo, &text]);
        assert_eq!(state(), ((Some(Panel::Chat), 1), (0, 1)), "tekst idzie na półkę, a obraz się wczytuje");
        let end = Instant::now() + Duration::from_secs(5);
        while chat::tests::draft_images().1 > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
            send(WM_TIMER, TIMER_CHAT, 0);
        }
        assert_eq!(state(), ((Some(Panel::Chat), 1), (1, 0)));
        focus(hwnd);
        with_app(|a| a.typing = true);
        focus(other);
        send(WM_ACTIVATE, WA_INACTIVE as usize, 0);
        assert!(unsafe { KillTimer(Some(hwnd), TIMER_LEAVE) }.is_err(), "sam obraz bez tekstu też trzyma czat otwarty");

        open_panel(Panel::Clipboard);
        drop(&[&photo]);
        assert_eq!(state(), ((Some(Panel::Shelf), 2), (1, 0)), "inna lista: półka");
        set_open(false);
        drop(&[&photo]);
        assert_eq!(state(), ((Some(Panel::Shelf), 2), (1, 0)), "zwinięta: półka");
        std::fs::remove_dir_all(dir).unwrap();
        APP.set(None);
    }

    /// Prawdziwy obiekt danych Eksploratora podany oknu tak, jak robi to OLE, przy schowanej górze i przy kresce.
    #[test]
    fn plik_nad_paskiem_otwiera_sama_polke() {
        use windows::Win32::System::{Com::IDataObject, Ole::*, SystemServices::MODIFIERKEYS_FLAGS};
        let _one = unsafe { test_desktop() };
        let _ = unsafe { OleInitialize(None) };
        let (hwnd, _) = test_island();
        motion::test::CLOCK.set(Some((Level::Off, None)));
        let m = side::monitor(hwnd).rcMonitor;
        let mid = (m.left + m.right) / 2;
        let wait = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                access::poll(hwnd);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let leave = || unsafe { SendMessageW(hwnd, WM_TIMER, Some(WPARAM(TIMER_LEAVE)), None) };
        let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();
        let through = || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TRANSPARENT.0 != 0;
        let height = || with_app(|a| (a.island.shape.bottom - a.island.shape.top).round()).unwrap();
        let shelf = || with_app(|a| (a.open && a.bare, a.tools.shelf.len())).unwrap();
        let file = std::env::temp_dir().join(format!("featherdeck-plik-{}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let data = |path: &std::path::Path| -> IDataObject {
            unsafe {
                let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).unwrap();
                item.BindToHandler(None, &BHID_DataObject).unwrap()
            }
        };
        let (target, at, keys) = (drop::target(hwnd), POINTL { x: mid, y: m.top }, MODIFIERKEYS_FLAGS(1));
        let mut files = 0;
        for rest in [Rest::Hide, Rest::Line] {
            CURSOR.set(Some(POINT { x: mid, y: m.top + 500 }));
            preview([rest, Rest::Hide, Rest::Hide]);
            with_app(|a| a.away = Some(Instant::now()));
            wait(600);
            assert_eq!((visible(), through() || !visible()), (rest == Rest::Line, true), "spoczynek");
            BUTTON.set(true);
            wait(50);
            assert_eq!(visible(), rest == Rest::Line, "samo wciśnięcie, np. zaznaczanie tekstu, nic nie zmienia");
            DRAG.set(true);
            wait(50);
            assert!(visible() && !through() && height() == island::DROP_H, "pasek czeka na plik");
            assert!(with_app(|a| a.shown) == Some(false));

            // Odjechanie bez upuszczenia.
            let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            unsafe { target.DragEnter(&data(&file), keys, at, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY, "nigdy przeniesienie");
            assert_eq!(shelf(), (true, files), "od razu sama półka");
            unsafe { target.DragLeave().unwrap() };
            leave();
            wait(50);
            assert!(!shelf().0 && height() == island::DROP_H, "przeciąganie trwa, pasek czeka dalej");

            // Upuszczenie; karta zostaje pod kursorem, a potem wraca do spoczynku.
            unsafe { target.DragEnter(&data(&file), keys, at, &mut effect).unwrap() };
            CURSOR.set(Some(POINT { x: mid, y: m.top + 30 }));
            (BUTTON.set(false), DRAG.set(false));
            unsafe { target.Drop(&data(&file), keys, at, &mut effect).unwrap() };
            files = 1; // ten sam plik drugi raz się nie powtarza
            leave();
            wait(600);
            assert_eq!(shelf(), (true, 1), "odłożony, karta czeka pod kursorem");
            CURSOR.set(Some(POINT { x: mid, y: m.top + 500 }));
            leave();
            wait(50);
            assert_eq!((shelf().0, visible(), through() || !visible()), (false, rest == Rest::Line, true), "z powrotem spoczynek");
            assert!(rest == Rest::Hide || height() == island::THIN_H);
        }
        // Zwykłe otwarcie po półce pokazuje całą kartę.
        set_open(true);
        assert!(!shelf().0 && height() > 200.0);
        std::fs::remove_file(file).unwrap();
        CURSOR.set(None);
        APP.set(None);
    }

    /// Nazwa okna z miniaturą przeciąganego pliku nie jest opisana przez Microsoft, więc pilnuje jej prawdziwy pomocnik Windows.
    #[test]
    fn windows_pokazuje_miniature_w_znanym_oknie() {
        use windows::Win32::System::{Com::*, Ole::*};
        let _one = unsafe { test_desktop() };
        let _ = unsafe { OleInitialize(None) };
        let (hwnd, _) = test_island();
        unsafe {
            assert!(!drop::in_progress());
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(std::env::current_exe().unwrap().as_path()), None).unwrap();
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).unwrap();
            let source: IDragSourceHelper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).unwrap();
            let image = SHDRAGIMAGE { sizeDragImage: SIZE { cx: 32, cy: 32 }, ptOffset: POINT::default(), hbmpDragImage: CreateBitmap(32, 32, 1, 32, None), crColorKey: COLORREF(0) };
            source.InitializeFromBitmap(&image, &data).unwrap();
            let target: IDropTargetHelper = source.cast().unwrap();
            target.DragEnter(hwnd, &data, &POINT { x: 50, y: 50 }, DROPEFFECT_COPY).unwrap();
            target.Show(true).unwrap();
            assert!(drop::in_progress());
            target.DragLeave().unwrap();
        }
        APP.set(None);
    }

    /// Okno wyboru plików na niewidocznym pulpicie: pojawia się, a zamknięte nic nie wybiera.
    #[test]
    #[ignore = "ładuje rozszerzenia Eksploratora do procesu testu"]
    fn okno_wyboru_obrazow() {
        static SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        // Okno trzyma ten wątek, więc zamyka je zegar działający w jego pętli komunikatów.
        unsafe extern "system" fn close(_: HWND, _: u32, _: usize, _: u32) {
            unsafe {
                if let Ok(h) = FindWindowW(w!("#32770"), None) && IsWindowVisible(h).as_bool() {
                    SEEN.store(true, std::sync::atomic::Ordering::Relaxed);
                    let _ = PostMessageW(Some(h), WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0));
                }
            }
        }
        unsafe {
            let _one = test_desktop();
            SetTimer(None, 0, 300, Some(close));
            chat::image::pick();
        }
        assert!(SEEN.load(std::sync::atomic::Ordering::Relaxed), "okno się nie pokazało");
    }

    #[test]
    fn czat_bierze_i_oddaje_klawiature() {
        let _one = unsafe { test_desktop() };
        let (hwnd, other) = test_island();
        let send = |msg: u32, wp: usize, lp: isize| unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(LPARAM(lp))) };
        let to_other = || focus(other);
        let state = || with_app(|a| (a.chat_open(), a.typing)).unwrap();
        let draft = || chat::with(|c| c.draft.text.clone()).unwrap();
        let leaving = || unsafe { KillTimer(Some(hwnd), TIMER_LEAVE) }.is_ok();
        let height = || with_app(|a| a.island.canvas.size().cy).unwrap();
        let settle = || for _ in 0..12 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            send(motion::WM_FRAME, 0, 0);
        };
        let small = height();

        // Skrót: klawiatura od razu, a litery wpisane przed pierwszą klatką nie giną.
        toggle_chat(true);
        assert_eq!((state(), foreground()), ((true, true), hwnd));
        for c in "Cześć".encode_utf16() {
            send(WM_CHAR, c as usize, 0);
        }
        settle();
        assert_eq!(draft(), "Cześć");
        assert!(height() > small);
        send(WM_TIMER, TIMER_LEAVE, 0);
        assert_eq!(state(), (true, true), "kursor odjechał w trakcie pisania");
        send(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
        assert_eq!((state(), foreground(), draft().as_str()), ((false, false), other, "Cześć"), "Esc oddaje klawiaturę, a tekst zostaje");
        settle();
        assert_eq!(height(), small, "zwinięta wyspa nie trzyma dużej bitmapy");

        // Klik obok: z niewysłanym tekstem zostaje, dopóki kursor nie wjedzie i nie odjedzie; z pustym polem się zwija.
        toggle_chat(true);
        send(WM_MOUSELEAVE, 0, 0);
        to_other();
        assert_eq!((state(), leaving()), ((true, false), false));
        send(WM_CHAR, 'x' as usize, 0);
        assert_eq!(draft(), "Cześć", "bez klawiatury nic się nie wpisuje");
        send(WM_TIMER, TIMER_LEAVE, 0);
        assert_eq!(state(), (false, false));
        chat::with(|c| c.draft.take());
        toggle_chat(true);
        to_other();
        assert!(leaving());

        // Drugi skrót przy otwartym czacie bez klawiatury daje ją z powrotem, trzeci zamyka; Alt+F4 zamyka czat, nie program.
        toggle_chat(true);
        assert_eq!(state(), (true, true));
        toggle_chat(true);
        assert_eq!((state(), foreground()), ((false, false), other));
        toggle_chat(true);
        send(WM_CLOSE, 0, 0);
        assert_eq!((state(), foreground()), ((false, false), other));
        assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool());

        // Przycisk na pasku i kliknięcia w wyspę nie zabierają klawiatury; dopiero klik w pole.
        toggle_chat(false);
        assert_eq!((state(), foreground(), leaving()), ((true, false), other, true));
        settle();
        let press = |b: Button| {
            let r = with_app(|a| a.island.hits.rect(b)).unwrap().unwrap();
            let at = ((((r.top + r.bottom) / 2.0) as isize) << 16) | ((r.left + r.right) / 2.0) as isize;
            send(WM_LBUTTONDOWN, 1, at);
            send(WM_LBUTTONUP, 0, at);
        };
        press(Button::Chat(chat::Act::Agent(1)));
        assert_eq!((state(), foreground()), ((true, false), other));
        press(Button::Chat(chat::Act::Input));
        assert_eq!((state(), foreground()), ((true, true), hwnd));
        press(Button::Tool(Panel::Clipboard));
        assert_eq!((state(), foreground()), ((false, false), other), "lista zamiast czatu oddaje klawiaturę");

        // Okno sprzed czatu ukryło się (np. menu Start) albo zniknęło: klawiatura idzie do następnego.
        use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
        let gone = unsafe { CreateWindowExW(Default::default(), w!("Static"), None, WS_POPUP | WS_VISIBLE, 0, 900, 50, 50, None, None, None, None) }.unwrap();
        focus(gone);
        toggle_chat(true);
        let on = BOOL(1);
        unsafe { DwmSetWindowAttribute(gone, DWMWA_CLOAK, (&raw const on).cast(), 4) }.unwrap();
        toggle_chat(true);
        assert_eq!(foreground(), other, "ukryte okno nie dostaje klawiatury");
        focus(gone);
        toggle_chat(true);
        let _ = unsafe { DestroyWindow(gone) };
        toggle_chat(true);
        assert_eq!(foreground(), other);
        APP.set(None); // bez sprzątania po całym programie w WM_DESTROY
    }
}
