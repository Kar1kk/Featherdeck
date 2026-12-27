//! Widżety na pulpicie: jedno przezroczyste okno przy krawędzi monitora, pod wszystkimi programami.
//! Kliknięcia przechodzą przez nie do pulpitu. Gdy nic nie jest włączone, okna nie ma. Wskaźniki są mierzone tylko
//! wtedy, gdy je widać; bez nich okno rysuje się po zmianie treści, najwyżej raz na minutę z zegara.
//! Układ jak w Hyprlandzie: u góry wskaźniki i kalendarz, na dole duży zegar i pogoda (`widgets/layout.rs`).

mod layout;

use crate::lang::{tr, trf};
use crate::{calendar, icons, media::Cover, motion::WM_FRAME, palette::{self, Color}, stats::Stats, ui::*, weather::{self, Weather}};
use layout::{Config, G, Part, STAT_H, STAT_W, TODO_ROW, TODO_TOP, W};
use std::{cell::RefCell, path::Path, sync::Arc};
use windows::{
    Data::Json::{JsonObject, JsonValue}, Win32::Foundation::*, Win32::Graphics::Direct2D::ID2D1Bitmap, Win32::Graphics::Gdi::*,
    Win32::System::LibraryLoader::GetModuleHandleW, Win32::System::SystemInformation::GetLocalTime,
    Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI}, Win32::UI::WindowsAndMessaging::*, core::*,
};

const TIMER_TICK: usize = 1;
const TICK_MS: u32 = 5000;
const FIRST_MS: u32 = 500; // procesor i grafikę widać dopiero od drugiego pomiaru
const MARGIN: f32 = 16.0;

struct Desktop {
    hwnd: HWND,
    island: HWND,
    canvas: Canvas,
    stats: Stats,
    cfg: Config,
    /// Treść ostatniej klatki; None = narysuj od nowa.
    data: Option<Data>,
    cover: Option<(Arc<Cover>, ID2D1Bitmap)>,
    /// Układ ostatniej klatki: obszar roboczy zmienia się też bez zmiany treści (pasek zadań, dok).
    place: Place,
    /// Prostokąt okna na ekranie z ostatniej klatki.
    area: RECT,
    /// Wszystko schowane przy grze, pełnym ekranie albo wybranym programie.
    paused: bool,
}

/// Wszystko oprócz wskaźników, co widać na tapecie. Wyłączonych części tu nie ma, więc ich zmiany niczego nie rysują.
#[derive(Clone, PartialEq, Default)]
struct Data {
    /// Godzina, minuta i data.
    clock: Option<[String; 3]>,
    today: (i32, u32, u32),
    weather: Option<Weather>,
    /// Niezrobione zadania.
    todo: Vec<String>,
    /// Dni z niezrobionymi zadaniami.
    marks: Vec<calendar::Mark>,
    song: Option<Song>,
    /// Zmiana języka to też zmiana treści: karty trzeba narysować od nowa.
    english: bool,
}

#[derive(Clone, Default)]
struct Song {
    title: String,
    artist: String,
    playing: bool,
    cover: Option<Arc<Cover>>,
}

impl PartialEq for Song {
    fn eq(&self, o: &Self) -> bool {
        let cover = |s: &Self| s.cover.as_ref().map(Arc::as_ptr);
        (&self.title, &self.artist, self.playing, cover(self)) == (&o.title, &o.artist, o.playing, cover(o))
    }
}

impl Data {
    fn now(cfg: &Config) -> Self {
        let on = |p| cfg.parts.contains(&p);
        let t = unsafe { GetLocalTime() };
        let today = (t.wYear as i32, t.wMonth as u32, t.wDay as u32);
        Data {
            clock: on(Part::Clock).then(|| clock_text(&t, cfg.hour12)),
            today,
            weather: if on(Part::Weather) { weather::STATE.lock().unwrap().clone() } else { None },
            todo: if on(Part::Todo) {
                crate::with_app(|a| a.tools.todo.iter().filter(|t| !t.done).map(|t| t.dated(today)).collect()).unwrap_or_default()
            } else { vec![] },
            marks: if on(Part::Calendar) {
                crate::with_app(|a| a.tools.marks()).unwrap_or_default()
            } else { vec![] },
            song: if on(Part::Media) {
                crate::with_app(|a| Song { title: a.media.title.clone(), artist: a.media.artist.clone(), playing: a.media.playing, cover: a.media.cover.clone() })
                    .filter(|s| !s.title.is_empty())
            } else { None },
            english: crate::lang::en(),
        }
    }

    /// Włączone części, które mają co pokazać.
    fn parts(&self, cfg: &Config) -> Vec<Part> {
        cfg.parts.iter().copied().filter(|p| match p { Part::Weather => self.weather.is_some(), Part::Media => self.song.is_some(), _ => true }).collect()
    }
}

/// Godzina, minuta i data; w zegarze 12-godzinnym z porą dnia przy dacie.
fn clock_text(t: &SYSTEMTIME, hour12: bool) -> [String; 3] {
    let (minute, date) = (format!("{:02}", t.wMinute), crate::dates(t).1);
    if hour12 { [hour12_of(t.wHour), minute, format!("{} · {date}", noon(t.wHour))] } else { [format!("{:02}", t.wHour), minute, date] }
}

fn hour12_of(h: u16) -> String {
    ((h + 11) % 12 + 1).to_string()
}

fn noon(h: u16) -> &'static str {
    if h < 12 { "AM" } else { "PM" }
}

thread_local! {
    static DESK: RefCell<Option<Desktop>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Desktop) -> R) -> Option<R> {
    DESK.with(|d| d.try_borrow_mut().ok()?.as_mut().map(f))
}

fn config() -> Config {
    layout::config(crate::settings().and_then(|o| o.GetNamedObject(h!("Widgets")).ok()).as_ref())
}

/// Start, zmiana ustawień albo nowy Eksplorator (razem ze starym pulpitem ginie nasze okno).
pub fn reload(island: HWND) {
    let cfg = config();
    if cfg.parts.is_empty() {
        return stop();
    }
    if with(|d| unsafe { IsWindow(Some(d.hwnd)).as_bool() }) != Some(true) {
        match unsafe { create(island) } {
            Ok(d) => DESK.set(Some(d)),
            Err(e) => return crate::log(&format!("Widżety: {e}")),
        }
    }
    with(|d| {
        if d.cfg != cfg {
            // Od razu, także pod oknem ustawień: po jego odsunięciu nie może mignąć stary układ.
            (d.cfg, d.data, d.area) = (cfg, None, RECT::default());
        }
    });
    tick();
}

pub fn stop() {
    if let Some(d) = DESK.take() {
        unsafe {
            let _ = DestroyWindow(d.hwnd);
        }
    }
}

/// Do menu ikony: Some(czy widżety są włączone) albo None, gdy każdy z osobna jest wyłączony i nie ma czego pokazać.
pub fn shown() -> Option<bool> {
    let w = crate::settings().and_then(|o| o.GetNamedObject(h!("Widgets")).ok());
    let on = !layout::config(w.as_ref()).parts.is_empty();
    if on {
        return Some(true);
    }
    let w = w?;
    let _ = w.SetNamedValue(h!("Desktop"), &JsonValue::CreateBooleanValue(true).ok()?);
    (!layout::config(Some(&w)).parts.is_empty()).then_some(false)
}

/// Przełącznik `Widgets.Desktop` z menu ikony. Otwarte okno ustawień samo zauważa zmianę pliku.
pub fn toggle(island: HWND) {
    let Some(on) = shown() else { return };
    let Some(app) = std::env::var_os("APPDATA") else { return };
    match store(&Path::new(&app).join(r"Featherdeck\settings.json"), !on) {
        Ok(()) => reload(island),
        Err(e) => crate::log(&format!("Zapis przełącznika widżetów: {e}")),
    }
}

/// Zmienia w pliku ustawień samo `Widgets.Desktop`. Pliku, którego nie umie odczytać, nie rusza.
fn store(path: &Path, on: bool) -> Result<()> {
    let root = match std::fs::read_to_string(path) {
        Ok(text) => JsonObject::Parse(&HSTRING::from(text.trim_start_matches('\u{feff}')))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => JsonObject::new()?,
        Err(e) => return Err(Error::new(E_FAIL, e.to_string())),
    };
    let widgets = root.GetNamedObject(h!("Widgets")).or_else(|_| JsonObject::new())?;
    widgets.SetNamedValue(h!("Desktop"), &JsonValue::CreateBooleanValue(on)?)?;
    root.SetNamedValue(h!("Widgets"), &widgets)?;
    crate::tools::write_atomic(path, &root.Stringify()?.to_string()).map_err(|e| Error::new(E_FAIL, e.to_string()))
}

unsafe fn create(island: HWND) -> Result<Desktop> {
    unsafe {
        let inst = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("Featherdeck.Widgets"), ..Default::default() });
        // Właścicielem jest pulpit: okno zostaje nad nim także po Win+D, a pod resztą trzyma je HWND_BOTTOM.
        let progman = FindWindowW(w!("Progman"), None).ok();
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("Featherdeck.Widgets"), w!("Featherdeck.Widgets"), WS_POPUP, 0, 0, 0, 0, progman, None, Some(inst.into()), None,
        )?;
        Ok(Desktop {
            hwnd, island, canvas: Canvas::new()?, stats: Stats::default(), cfg: layout::config(None), data: None, cover: None, place: Place::default(),
            area: RECT::default(), paused: crate::with_app(|a| a.hidden) == Some(true),
        })
    }
}

/// Czy widać choć jeden z punktów kolumny widżetów. Okno przepuszcza trafienia, więc WindowFromPoint
/// zwraca to, co leży pod nim albo na nim: pulpit znaczy, że nic go tam nie zasłania.
fn visible(area: &RECT) -> bool {
    if area.right == area.left {
        return true; // pierwsza klatka albo nowa paleta
    }
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    [(1, 1), (3, 1), (1, 4), (3, 4), (2, 6), (1, 7), (3, 7)].iter().any(|&(x, y)| unsafe {
        let hit = GetAncestor(WindowFromPoint(POINT { x: area.left + w * x / 4, y: area.top + h * y / 8 }), GA_ROOT);
        let mut class = [0u16; 32];
        let n = GetClassNameW(hit, &mut class) as usize;
        matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW")
    })
}

/// Nowa paleta albo układ ekranu: rysuje także zasłonięte widżety, bo inaczej po odsłonięciu mignąłby stary kolor.
pub fn recolor() {
    with(|d| {
        d.canvas.motion.calm.set(!visible(&d.area)); // pod oknami nie ma komu pokazywać przenikania
        (d.area, d.data) = (RECT::default(), None);
    });
    tick();
    with(|d| d.canvas.motion.calm.set(false));
}

/// Odświeżenie z timera, po zmianie fokusu, pogody i układu ekranu.
pub fn tick() {
    update(true);
}

/// Zmieniła się muzyka albo zadania: bez pomiaru i bez ruszania timera.
pub fn changed() {
    update(false);
}

fn update(tick: bool) {
    with(|d| {
        if d.paused {
            return;
        }
        let data = Data::now(&d.cfg);
        let place = Place::find(d.island, &d.cfg, &data);
        let stats = place.parts.iter().any(|p| p.0 == Part::Stats);
        if tick {
            let t = unsafe { GetLocalTime() };
            let minute = (60 - t.wSecond as u32) * 1000 - t.wMilliseconds as u32 + 30; // początek kolejnej minuty
            unsafe {
                if stats {
                    SetTimer(Some(d.hwnd), TIMER_TICK, minute.min(if d.stats.ram == 0.0 { FIRST_MS } else { TICK_MS }), None);
                } else if d.cfg.parts.iter().any(|p| *p != Part::Media) {
                    // Zadania też: „dziś” i „jutro” zmieniają się o północy.
                    SetTimer(Some(d.hwnd), TIMER_TICK, minute, None);
                } else {
                    let _ = KillTimer(Some(d.hwnd), TIMER_TICK);
                }
            }
        }
        let seen = visible(&d.area);
        if stats && !seen {
            return;
        }
        if tick && seen && d.cfg.parts.contains(&Part::Weather) {
            weather::refresh(d.island); // sama pilnuje, żeby pobierać najwyżej raz na 30 minut
        }
        if stats && tick {
            d.stats.sample();
        } else if d.data.as_ref() == Some(&data) && d.place == place {
            return;
        }
        d.data = Some(data);
        if let Err(e) = paint(d, &place) {
            crate::log(&format!("Widżety, rysowanie: {e}"));
        }
        d.place = place;
    });
}

/// Przy grach, pełnym ekranie i wybranych programach okno znika i nie budzimy się wcale.
pub fn pause(on: bool) {
    with(|d| {
        d.paused = on;
        (d.area, d.data) = (RECT::default(), None); // po powrocie rysuje się od nowa
        if on {
            unsafe {
                let _ = KillTimer(Some(d.hwnd), TIMER_TICK);
                let _ = ShowWindow(d.hwnd, SW_HIDE);
            }
        }
    });
    tick();
}

/// Monitor widżetów: wybrany w ustawieniach, a gdy go nie ma, ten z wyspą.
fn monitor(cfg: &Config, island: HWND) -> HMONITOR {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let find = unsafe { &mut *(lp.0 as *mut (&str, Option<HMONITOR>)) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(m, (&raw mut mi).cast()) }.as_bool() {
            let n = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
            if String::from_utf16_lossy(&mi.szDevice[..n]) == find.0 {
                find.1 = Some(m);
            }
        }
        find.1.is_none().into()
    }
    let mut find = (cfg.screen.as_str(), None);
    if !cfg.screen.is_empty() {
        let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut find as isize)) };
    }
    find.1.unwrap_or_else(|| unsafe { MonitorFromWindow(island, MONITOR_DEFAULTTOPRIMARY) })
}

/// Monitor z widżetami i część jego tapety pod tekstem bez karty (dla koloru zegara).
pub fn bare_spot(island: HWND) -> (HMONITOR, [f32; 4]) {
    let cfg = config();
    (monitor(&cfg, island), layout::bare_spot(&cfg))
}

/// Gdzie na ekranie stają części. Okno obejmuje tylko zajęty kawałek kolumny.
#[derive(PartialEq, Default)]
struct Place {
    /// Lewy górny róg okna w pikselach ekranu.
    at: POINT,
    scale: f32,
    height: f32,
    parts: Vec<(Part, Rect)>,
}

impl Place {
    fn find(island: HWND, cfg: &Config, data: &Data) -> Self {
        let mon = monitor(cfg, island);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut dpi, mut same) = (96, 0);
        unsafe {
            let _ = GetMonitorInfoW(mon, &mut mi);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        }
        let (work, dpi) = (mi.rcWork, dpi as f32 / 96.0);
        let (gap, scale) = ((MARGIN * dpi) as i32, dpi * cfg.size);
        let mut parts = layout::layout(cfg, &data.parts(cfg), data.todo.len(), (work.bottom - work.top - 2 * gap) as f32 / scale);
        let top = parts.iter().map(|p| p.1.top).reduce(f32::min).unwrap_or(0.0);
        let bottom = parts.iter().map(|p| p.1.bottom).fold(0.0, f32::max);
        for (_, r) in &mut parts {
            (r.top, r.bottom) = (r.top - top, r.bottom - top);
        }
        let x = if cfg.left { work.left + gap } else { work.right - gap - (W * scale).ceil() as i32 };
        Self { at: POINT { x, y: work.top + gap + (top * scale) as i32 }, scale, height: bottom - top, parts }
    }
}

fn paint(d: &mut Desktop, place: &Place) -> Result<()> {
    let Some(data) = &d.data else { return Ok(()) };
    if place.parts.is_empty() {
        // Np. sama muzyka, gdy nic nie gra.
        d.area = RECT::default();
        let _ = unsafe { ShowWindow(d.hwnd, SW_HIDE) };
        return Ok(());
    }
    let art = data.song.as_ref().and_then(|s| s.cover.as_ref());
    if art.map(Arc::as_ptr) != d.cover.as_ref().map(|c| Arc::as_ptr(&c.0)) {
        d.cover = art.map(|a| Ok::<_, Error>((a.clone(), d.canvas.bitmap(a.w, a.h, &a.pixels)?))).transpose()?;
    }
    let desk = Desk { cfg: &d.cfg, data, stats: &d.stats, cover: d.cover.as_ref().map(|c| &c.1) };
    d.canvas.frame(W, place.height, place.scale, |c| desk.draw(c, &place.parts))?;
    let (size, pos) = (d.canvas.size(), place.at);
    d.area = RECT { left: pos.x, top: pos.y, right: pos.x + size.cx, bottom: pos.y + size.cy };
    d.canvas.present(d.hwnd, pos, None, 1.0)?;
    unsafe { SetWindowPos(d.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TIMER && wp.0 == TIMER_TICK {
        tick();
        return LRESULT(0);
    }
    if msg == WM_FRAME {
        // Przenikanie kolorów, bez nowego pomiaru.
        with(|d| {
            let place = d.data.as_ref().filter(|_| !d.paused).map(|data| Place::find(d.island, &d.cfg, data));
            place.map_or(Ok(()), |p| paint(d, &p))
        });
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// ------------------------------------------------------------------ rysowanie

const R: f32 = 30.0;

struct Desk<'a> {
    cfg: &'a Config,
    data: &'a Data,
    stats: &'a Stats,
    cover: Option<&'a ID2D1Bitmap>,
}

/// Tekst wprost na tapecie ma poświatę w przeciwnym tonie, czytelną także tam, gdzie tapeta zmienia jasność.
fn halo(ink: Color) -> Option<(Color, Color)> {
    let light = palette::contrast(ink, [1.0; 3]) > palette::contrast(ink, [0.0; 3]);
    Some((ink, if light { [1.0; 3] } else { [0.0; 3] }))
}

impl Desk<'_> {
    fn draw(&self, c: &Canvas, parts: &[(Part, Rect)]) -> Result<()> {
        c.halo.set(if self.cfg.cards == 0.0 { halo(c.pal.clock) } else { None });
        for &(part, r) in parts {
            match part {
                Part::Stats => self.stats(c, r)?,
                Part::Calendar => self.month(c, r)?,
                Part::Media => self.data.song.as_ref().map_or(Ok(()), |s| self.song(c, s, r))?,
                Part::Todo => self.todo(c, r)?,
                Part::Clock => self.data.clock.as_ref().map_or(Ok(()), |t| self.clock(c, t, r))?,
                Part::Weather => self.data.weather.as_ref().map_or(Ok(()), |w| self.weather(c, w, r))?,
            }
        }
        Ok(())
    }

    /// Karta z ustawionym kryciem.
    fn card(&self, c: &Canvas, r: Rect, color: Color) -> Result<()> {
        c.fill(r, R, color, self.cfg.cards)
    }

    /// Kolor tekstu na karcie; bez kart kolor zegara.
    fn ink(&self, c: &Canvas, on_card: Color) -> Color {
        if self.cfg.cards == 0.0 { c.pal.clock } else { on_card }
    }

    fn badge(&self, c: &Canvas, r: Rect, waves: u32, glyph: &str, bg: Color, on: Color) -> Result<()> {
        let half = (r.right - r.left) / 2.0;
        c.cookie(r.left + half, r.top + half, half - 1.0, waves, 0.0, bg, 1.0)?;
        c.glyph(glyph, icon_fill((half * 1.13).round()), r, on, 1.0)
    }

    /// Jasna pigułka z tytułem karty; zwraca jej dolną krawędź.
    fn title(&self, c: &Canvas, r: Rect, text: &str) -> Result<f32> {
        let pill = rect(r.left + 16.0, r.top + 16.0, c.width(text, STRONG)? + 28.0, 32.0);
        c.fill(pill, 16.0, c.pal.bright, 1.0)?;
        c.text(text, STRONG, pill, c.pal.on_bright, 1.0, MID)?;
        Ok(pill.bottom)
    }

    /// Jeden pod drugim obok kalendarza i zegara, a na całej szerokości w rzędzie.
    fn stats(&self, c: &Canvas, r: Rect) -> Result<()> {
        let (p, st) = (&c.pal, self.stats);
        let mut cards = vec![
            ("CPU", st.cpu, icons::MEMORY, 6, p.card, p.on_card, p.bright, p.on_bright),
            ("RAM", Some(st.ram), icons::MEMORY_ALT, 4, p.secondary_container, p.on_secondary_container, p.bright, p.on_bright),
        ];
        if st.gpu.is_some() {
            cards.push(("GPU", st.gpu, icons::DEVELOPER_BOARD, 12, p.tertiary_container, p.on_tertiary_container, p.tertiary, p.on_tertiary));
        }
        let (n, column) = (cards.len() as f32, r.right - r.left == STAT_W);
        let w = if column { STAT_W } else { (r.right - r.left - (n - 1.0) * G) / n };
        for (i, (name, v, glyph, waves, bg, fg, badge_bg, on_badge)) in cards.into_iter().enumerate() {
            let i = i as f32;
            let r = if column { rect(r.left, r.top + i * (STAT_H + G), w, STAT_H) } else { rect(r.left + i * (w + G), r.top, w, STAT_H) };
            self.card(c, r, bg)?;
            self.badge(c, rect(r.right - 46.0, r.top + 10.0, 36.0, 36.0), waves, glyph, badge_bg, on_badge)?;
            c.text(&v.map_or("–".into(), |v| format!("{v:.0}%")), HEAD, rect(r.left + 16.0, r.bottom - 58.0, w - 16.0, 28.0), self.ink(c, fg), 1.0, LEFT)?;
            c.text(name, BODY, rect(r.left + 16.0, r.bottom - 32.0, w - 16.0, 20.0), self.ink(c, palette::soft(fg, bg)), 1.0, LEFT)?;
        }
        Ok(())
    }

    fn month(&self, c: &Canvas, r: Rect) -> Result<()> {
        let (y, m, _) = self.data.today;
        self.card(c, r, c.pal.card)?;
        let top = self.title(c, r, &format!("{} {y}", calendar::month_name(m)))? + 10.0;
        let colors = (self.ink(c, c.pal.on_card), self.ink(c, c.pal.on_card_variant));
        calendar::grid(c, Rect { left: r.left + 12.0, top, right: r.right - 12.0, bottom: r.bottom - 10.0 }, (y, m), self.data.today, &self.data.marks, colors)
    }

    fn todo(&self, c: &Canvas, r: Rect) -> Result<()> {
        let (p, list) = (&c.pal, &self.data.todo);
        self.card(c, r, p.card)?;
        self.title(c, r, tr("Zadania", "Tasks"))?;
        let (ink, dim) = (self.ink(c, p.on_card), self.ink(c, p.on_card_variant));
        let line = |i: usize| rect(r.left + 20.0, r.top + TODO_TOP + i as f32 * TODO_ROW, r.right - r.left - 40.0, TODO_ROW);
        if list.is_empty() {
            return c.text(tr("Wszystko zrobione", "All done"), BODY, line(0), dim, 1.0, LEFT);
        }
        let rows = ((r.bottom - r.top - TODO_TOP - G) / TODO_ROW).round() as usize;
        if list.len() > rows {
            let more = rect(r.left + 16.0, r.top + 16.0, r.right - r.left - 36.0, 32.0);
            c.text(&trf!("{rows} z {}", "{rows} of {}", list.len()), BODY, more, dim, 1.0, RIGHT)?;
        }
        for (i, text) in list.iter().take(rows).enumerate() {
            let at = line(i);
            c.glyph(icons::RADIO_BUTTON_UNCHECKED, icon(20.0), Rect { right: at.left + 20.0, ..at }, dim, 1.0)?;
            c.text(text, BODY, Rect { left: at.left + 32.0, ..at }, ink, 1.0, LEFT)?;
        }
        Ok(())
    }

    fn song(&self, c: &Canvas, s: &Song, r: Rect) -> Result<()> {
        let p = &c.pal;
        self.card(c, r, p.card)?;
        let art = rect(r.left + 12.0, r.top + 12.0, 64.0, 64.0);
        match self.cover {
            Some(b) => c.image(b, art, R - 12.0, 1.0)?,
            None => {
                c.fill(art, R - 12.0, p.bright, 1.0)?;
                c.glyph(icons::MUSIC_NOTE, icon_fill(36.0), art, p.on_bright, 1.0)?;
            }
        }
        let badge = rect(r.right - 60.0, r.top + 22.0, 44.0, 44.0);
        self.badge(c, badge, 9, if s.playing { icons::PLAY_ARROW } else { icons::PAUSE }, p.bright, p.on_bright)?;
        let text = Rect { left: art.right + 14.0, right: badge.left - 12.0, ..art };
        if s.artist.is_empty() {
            return c.text(&s.title, TITLE, text, self.ink(c, p.on_card), 1.0, LEFT);
        }
        c.text(&s.title, TITLE, Rect { top: text.top + 8.0, bottom: text.top + 32.0, ..text }, self.ink(c, p.on_card), 1.0, LEFT)?;
        c.text(&s.artist, BODY, Rect { top: text.top + 33.0, bottom: text.top + 55.0, ..text }, self.ink(c, p.on_card_variant), 1.0, LEFT)
    }

    /// Godziny nad minutami albo w jednej linii, wprost na tapecie; data na własnej pigułce, bo mały tekst ginie na obrazku.
    fn clock(&self, c: &Canvas, [hour, minute, date]: &[String; 3], r: Rect) -> Result<()> {
        let (p, left) = (&c.pal, self.cfg.left);
        let align = if left { LEFT } else { RIGHT };
        let area = Rect { left: r.left + if left { 4.0 } else { 0.0 }, right: r.right - if left { 0.0 } else { 4.0 }, ..r };
        let line = |y: f32| Rect { top: y, bottom: y + layout::CLOCK_H, ..area };
        let around = c.halo.replace(halo(p.clock));
        let bottom = if self.cfg.line {
            let size = 136.0 * ((area.right - area.left) / c.width("00:00", clock(136.0))?).min(1.0);
            c.text(&format!("{hour}:{minute}"), clock(size.floor()), line(r.top), p.clock, 1.0, align)?;
            r.top + layout::CLOCK_H
        } else {
            c.text(hour, clock(136.0), line(r.top), p.clock, 1.0, align)?;
            c.text(minute, clock(136.0), line(r.top + layout::CLOCK_H - 6.0), p.clock, 1.0, align)?;
            r.top + 2.0 * layout::CLOCK_H
        };
        c.halo.set(around);
        let w = c.width(date, STRONG)? + 28.0;
        let pill = rect(if left { r.left } else { r.right - w }, bottom - 2.0, w, 32.0);
        c.fill(pill, 16.0, p.card, self.cfg.cards)?;
        if self.cfg.cards == 0.0 {
            return c.text(date, STRONG, Rect { left: area.left, right: area.right, ..pill }, p.clock, 1.0, align);
        }
        c.text(date, STRONG, pill, p.on_card, 1.0, MID)
    }

    fn weather(&self, c: &Canvas, w: &Weather, r: Rect) -> Result<()> {
        let p = &c.pal;
        let (ink, dim) = (self.ink(c, p.on_card), self.ink(c, p.on_card_variant));
        self.card(c, r, p.card)?;
        let temp = weather::deg(w.temp);
        let after = r.left + 20.0 + c.width(&temp, BIG)? + 12.0;
        c.text(&temp, BIG, rect(r.left + 20.0, r.top + 12.0, 120.0, 38.0), ink, 1.0, LEFT)?;
        let badge = rect(r.right - 64.0, r.top + 10.0, 48.0, 48.0);
        c.cookie(badge.left + 24.0, badge.top + 24.0, 23.0, 9, 0.0, p.bright, 1.0)?;
        c.glyph(weather::icon(w.code, w.day), icon_fill(28.0), badge, p.on_bright, 1.0)?;
        c.text(weather::describe(w.code), BODY, rect(after, r.top + 14.0, badge.left - after - 12.0, 38.0), dim, 1.0, LEFT)?;
        let col = (W - 40.0) / 6.0;
        for (i, h) in w.hours.iter().take(6).enumerate() {
            let cell = rect(r.left + 20.0 + i as f32 * col, r.top + 68.0, col, 18.0);
            let hour = h.hour.split(':').next().and_then(|n| n.parse().ok()).filter(|_| self.cfg.hour12);
            c.text(&hour.map_or(h.hour.clone(), |n| format!("{} {}", hour12_of(n), noon(n))), SMALL, cell, dim, 1.0, LEFT)?;
            let line = Rect { top: cell.bottom + 2.0, bottom: cell.bottom + 24.0, ..cell };
            c.text(weather::icon(h.code, h.day), icon_fill(18.0), line, self.ink(c, p.bright_card), 1.0, LEFT)?;
            c.text(&weather::deg(h.temp), STRONG, Rect { left: line.left + 22.0, ..line }, ink, 1.0, LEFT)?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use layout::tests::from_json;

    /// Widżety z podanymi ustawieniami, z pominięciem pliku.
    pub fn open(island: HWND, json: &str) -> HWND {
        stop();
        let mut d = unsafe { create(island) }.unwrap();
        d.cfg = from_json(json);
        let hwnd = d.hwnd;
        DESK.set(Some(d));
        tick();
        hwnd
    }

    /// Sama muzyka nie ma żadnego timera, a klatka powstaje tylko po zmianie treści.
    #[test]
    fn rysuje_tylko_po_zmianie() {
        let _one = unsafe { crate::tests::test_desktop() };
        let (island, _) = crate::tests::test_island();
        let only = |more: &str| format!(r#"{{"ShowStats": false, "ShowCalendar": false, "ShowClock": false, "ShowWeather": false, {more}}}"#);
        let timer = |h: HWND| unsafe { KillTimer(Some(h), TIMER_TICK) }.is_ok();
        let shown = |h: HWND| unsafe { IsWindowVisible(h) }.as_bool();
        // Klatkę poznajemy po miejscu okna zapisanym przy rysowaniu.
        let drawn = || with(|d| std::mem::take(&mut d.area) != RECT::default()).unwrap();

        let h = open(island, &only(r#""ShowTodo": true, "ShowMedia": true"#));
        assert_eq!((shown(h), drawn(), timer(h)), (true, true, true), "terminy zadań zmieniają się o północy");
        tick();
        changed();
        assert!(!drawn(), "nic się nie zmieniło");
        crate::with_app(|a| a.tools.todo.push(crate::tools::Todo { text: "Podlać kwiaty".into(), done: false, day: None }));
        changed();
        assert!(drawn());
        crate::with_app(|a| a.media = crate::media::Media { title: "Utwór".into(), position: 5, ..Default::default() });
        changed();
        assert!(drawn());
        crate::with_app(|a| a.media.position = 90);
        changed();
        assert!(!drawn(), "sama pozycja utworu nie rysuje");
        with(|d| d.cfg.left = true);
        tick();
        assert!(drawn(), "ta sama treść w innym miejscu, np. po zmianie paska zadań");

        let h = open(island, &only(r#""ShowMedia": true"#));
        assert!(shown(h) && !timer(h));
        crate::with_app(|a| a.media = Default::default());
        changed();
        assert!(!shown(h), "nic nie gra, więc nie ma czego pokazać");

        let h = open(island, &only(r#""ShowClock": true"#));
        assert!(drawn() && timer(h) && with(|d| d.stats.ram) == Some(0.0), "zegar budzi co minutę, a wskaźników nikt nie mierzy");
        let h = open(island, "{}");
        assert!(timer(h) && with(|d| d.stats.ram).unwrap() > 0.0);
        pause(true);
        assert_eq!((shown(h), timer(h)), (false, false));
        changed();
        assert!(!shown(h));
        pause(false);
        assert!(shown(h) && timer(h));
        stop();
        assert!(!unsafe { IsWindow(Some(h)) }.as_bool());
        crate::APP.set(None);
    }

    fn sample() -> (Stats, Data, Canvas) {
        crate::palette::for_tests();
        let mut stats = Stats::default();
        stats.sample();
        std::thread::sleep(std::time::Duration::from_millis(300));
        stats.sample();
        let hours = (20..26).map(|h| weather::Hour { hour: format!("{}:00", h % 24), temp: 5.0 - (h - 20) as f64, code: 61, day: false }).collect();
        let todo = ["Przygotować listę zakupów na weekend: pieczywo, warzywa i coś na obiad", "Oddać książkę", "Podlać kwiaty", "Umówić wizytę", "Naładować aparat", "Kupić bilety", "Zadzwonić do serwisu"];
        let pixels = (0..64 * 64).flat_map(|i| [(i % 64 * 3) as u8, 70, (i / 64 * 3) as u8 + 60, 255]).collect();
        let song = Song { title: "Pierwszy śnieg nad miastem".into(), artist: "Przykładowy zespół".into(), playing: true, cover: Some(Arc::new(Cover { w: 64, h: 64, pixels })) };
        let data = Data { clock: None, today: (2026, 12, 21), weather: Some(Weather { temp: 6.2, code: 61, day: false, hours }), todo: todo.map(String::from).to_vec(), marks: vec![((2026, 12, 21), None), ((2026, 12, 29), None), ((2026, 12, 29), Some([0.9, 0.1, 0.5]))], song: Some(song), english: false };
        (stats, data, Canvas::new().unwrap())
    }

    fn render(c: &mut Canvas, stats: &Stats, data: &Data, json: &str, height: f32) -> shot::Image {
        let cfg = from_json(json);
        let t = SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: 21, wDayOfWeek: 1, wHour: 19, wMinute: 42, ..Default::default() };
        let data = Data { clock: Some(clock_text(&t, cfg.hour12)), ..data.clone() };
        let cover = data.song.as_ref().and_then(|s| s.cover.as_ref()).map(|a| c.bitmap(a.w, a.h, &a.pixels).unwrap());
        let parts = layout::layout(&cfg, &data.parts(&cfg), data.todo.len(), height);
        c.frame(W, height, 1.0, |c| Desk { cfg: &cfg, data: &data, stats, cover: cover.as_ref() }.draw(c, &parts)).unwrap();
        shot::image(c)
    }

    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_pulpitu() {
        let (stats, data, mut c) = sample();
        let mut one = |name: &str, json: &str, height: f32| shot::sheet(&[render(&mut c, &stats, &data, json, height)], 1, name);
        one("20-pulpit", "{}", 1000.0);
        one("21-pulpit-niski", "{}", 688.0);
        let all = r#""ShowTodo": true, "ShowMedia": true"#;
        let sheet: Vec<_> = [
            format!("{{{all}}}"),
            format!(r#"{{{all}, "ShowStats": false, "Side": "left", "Hour12": true}}"#),
            format!(r#"{{{all}, "ShowCalendar": false, "ClockStyle": "line", "Cards": "glass"}}"#),
            format!(r#"{{{all}, "Cards": "none"}}"#),
            r#"{"Cards": "none", "Side": "left", "ClockStyle": "line", "ShowCalendar": false, "Hour12": true}"#.into(),
        ].iter().map(|j| render(&mut c, &stats, &data, j, 1180.0)).collect();
        shot::sheet(&sheet, 5, "22-pulpit-warianty");
        let none = Data { todo: vec![], song: Some(Song { title: "Nagranie bez okładki".into(), ..Default::default() }), ..data.clone() };
        let low: Vec<_> = [
            (&data, r#"{"ShowTodo": true}"#), (&data, r#"{"ShowMedia": true, "ClockStyle": "line"}"#), (&data, r#"{"Side": "left"}"#),
            (&none, r#"{"ShowTodo": true, "ShowMedia": true, "ShowStats": false, "ShowCalendar": false}"#), (&data, r#"{"ShowWeather": false, "ShowStats": false}"#),
        ].iter().map(|(d, j)| render(&mut c, &stats, d, j, 688.0)).collect();
        shot::sheet(&low, 5, "23-pulpit-niski-warianty");
        // Bez kart na tapecie z jasnymi i ciemnymi pasami: tekst ma być czytelny na każdym.
        let bare: Vec<_> = [r#"{"Cards": "none", "ShowTodo": true}"#, r#"{"Cards": "glass", "ShowTodo": true}"#].iter().map(|j| {
            render(&mut c, &stats, &data, j, 1180.0);
            let px = c.pixels().chunks_exact(4).enumerate().flat_map(|(i, p)| {
                let (x, y) = (i % W as usize, i / W as usize);
                let bg = 128.0 + 110.0 * ((x + 2 * y) as f32 / 60.0).sin();
                [0.8, 0.9, 1.0].into_iter().zip(p).map(move |(k, v)| (*v as f32 + bg * k * (255 - p[3]) as f32 / 255.0) as u8)
            }).collect();
            (W as usize, 1180, px)
        }).collect();
        shot::sheet(&bare, 2, "24-pulpit-bez-kart");
    }

    #[test]
    fn zegar_12_i_24() {
        let at = |h| SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: 21, wDayOfWeek: 1, wHour: h, wMinute: 5, ..Default::default() };
        assert_eq!(clock_text(&at(7), false), ["07", "05", "poniedziałek, 21 grudnia"]);
        assert_eq!(clock_text(&at(0), true), ["12", "05", "AM · poniedziałek, 21 grudnia"]);
        assert_eq!([12, 13, 23].map(|h| (hour12_of(h), noon(h))), [("12".into(), "PM"), ("1".into(), "PM"), ("11".into(), "PM")]);
    }

    /// Przełącznik z menu zmienia w pliku jedną wartość, a pliku, którego nie rozumie, nie rusza.
    #[test]
    fn zapis_przelacznika() {
        let dir = std::env::temp_dir().join(format!("featherdeck-test-widzety-{}", std::process::id())); // jeszcze nie istnieje
        let path = dir.join("settings.json");
        let read = || JsonObject::Parse(&HSTRING::from(std::fs::read_to_string(&path).unwrap())).unwrap();
        let desktop = |o: &JsonObject| o.GetNamedObject(h!("Widgets")).unwrap().GetNamedBoolean(h!("Desktop")).unwrap();
        store(&path, false).unwrap();
        assert!(!desktop(&read()));
        std::fs::write(&path, "\u{feff}{\"Animations\": \"off\", \"Widgets\": {\"WeatherLat\": 12.5, \"Desktop\": false}}").unwrap();
        store(&path, true).unwrap();
        let o = read();
        assert!(desktop(&o));
        assert_eq!(o.GetNamedString(h!("Animations")).unwrap(), "off");
        assert_eq!(o.GetNamedObject(h!("Widgets")).unwrap().GetNamedNumber(h!("WeatherLat")).unwrap(), 12.5);
        std::fs::write(&path, "{ zepsuty").unwrap();
        assert!(store(&path, true).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ zepsuty");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
