//! Okna paska w trybach bez paska Windows. Układ jak w Hyprlandzie: workspace'y w lewym górnym
//! rogu, zasobnik i wskaźniki w prawym, a aplikacje obok workspace'ów albo w doku na dole lub z boku. To małe okna
//! warstwowe w stylu wyspy. Rezerwują miejsce na ekranie (appbar), żeby zmaksymalizowane okna na nie nie wchodziły;
//! dok może też chować się za krawędź, wtedy niczego nie rezerwuje.

use crate::{
    access, controls, desktops, icons,
    island::{self, PILL_H},
    motion::{self, DEFAULT, FAST, FX, Value, WM_FRAME},
    side,
    status::{self, Status, Watcher},
    taskbar::{self, Align, Apps, Desktops, Mark, Mode, Options, Rest, Shape, Side, Size},
    tray,
    ui::*,
};
use std::{cell::RefCell, collections::HashMap, time::{Duration, Instant}};
use windows::{
    Win32::Foundation::*, Win32::Graphics::Direct2D::ID2D1Bitmap, Win32::Graphics::Gdi::*,
    Win32::System::LibraryLoader::GetModuleHandleW, Win32::UI::HiDpi::GetDpiForWindow,
    Win32::UI::Input::KeyboardAndMouse::*, Win32::UI::Shell::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

const GAP: f32 = 8.0; // jak odstęp wyspy od krawędzi
const GROUP_GAP: f32 = 6.0;
const DESK_OUT: f32 = 6.0; // tyle chip pulpitów wystaje poza swoje pola
const IN: f32 = 4.0; // odstęp chipów od krawędzi paska, jak w wyspie
const WM_STRIP_APPBAR: u32 = WM_APP + 21;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_RESERVE: usize = 1;
const TIMER_STATUS: usize = 2; // bateria, Bluetooth, siła Wi-Fi i zmiana urządzenia audio
const STATUS_MS: u32 = 60_000;
const TIMER_TASKBAR: usize = 3;
/// Windows potrafi pokazać schowany pasek jeszcze raz: po starcie wyspy i na końcu animacji po zamknięciu Startu (ok. 0,45 s).
const TASKBAR_MS: u32 = 1000;
/// Chowany dok: tyle po odjechaniu kursora i tyle poza dokiem to jeszcze nie odjechanie, jak w prawym panelu.
const AWAY: Duration = Duration::from_millis(400);
const AWAY_GAP: f32 = 24.0;
/// Po zmianie ustawień chowany dok pokazuje się na chwilę, żeby było widać, co się zmieniło.
const PREVIEW: Duration = Duration::from_millis(1500);
/// Zmiana stanu paska Windows przelicza obszar roboczy z opóźnieniem i potrafi zgubić naszą rezerwację.
const RESERVE_DELAY: u32 = 1500;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// Prawy górny róg: zasobnik i wskaźniki, które otwierają prawy panel.
    Right,
    /// Lewy górny róg: czat, workspace'y i (w trybie „top”) aplikacje.
    Left,
    Dock,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Item {
    App(usize),
    Tray(usize),
    Desktop(usize),
    Status(status::Kind),
    Chat,
}

/// Co narysować w polu paska.
#[derive(Clone, Copy)]
enum Look {
    /// Ikona programu i stan kreski pod nią: 0 brak, 1 uruchomiona, 2 aktywna.
    Icon(HICON, u8),
    Glyph(&'static str),
    /// Pulpit; bieżący jest wydłużoną pigułką.
    Desktop(bool),
    /// Pulpit z numerem od 1; bieżący w kółku.
    Number(usize, bool),
}

/// Kształt i wymiary jednego paska (DIP). Pasek boczny ma układ poziomego obrócony tak, że „dół” to krawędź ekranu.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Form {
    kind: Kind,
    /// Krawędź ekranu (ABE_…).
    edge: u32,
    shape: Shape,
    mark: Mark,
    h: f32,
    /// Odstęp pól od brzegu tła.
    pad: f32,
    slot: f32,
    /// Odstęp między grupami.
    gap: f32,
    icon: f32,
    rad: f32,
    /// Której strony trzyma się pasek, gdy zmienia długość: 0 początku, 0,5 środka, 1 końca.
    align: f32,
    /// Dodatkowy odstęp między programami.
    spacing: f32,
    /// Krycie tła.
    back: f32,
    /// Czy zajmuje miejsce na ekranie.
    reserves: bool,
    /// Czy chowa się za krawędź: dok sam, a górne paski razem z wyspą.
    hides: bool,
    /// Schowany pasek zostawia po sobie kreskę.
    line: bool,
    /// Czy na górnych paskach w ogóle coś jest.
    top: bool,
}

impl Form {
    fn new(kind: Kind, o: &Options) -> Self {
        let islands = o.shape == Shape::Islands;
        let (edge, slot, pad, icon, rad) = if kind == Kind::Dock {
            let edge = match o.side { Side::Bottom => ABE_BOTTOM, Side::Left => ABE_LEFT, Side::Right => ABE_RIGHT };
            let (slot, pad, icon, rad) = match o.size { Size::Small => (36.0, 6.0, 24.0, 18.0), Size::Medium => (44.0, 8.0, 32.0, 22.0), Size::Large => (58.0, 10.0, 44.0, 28.0) };
            (edge, slot, if islands { IN } else { pad }, icon, if islands { rad - 4.0 } else { rad })
        } else {
            (ABE_TOP, PILL_H - 2.0 * IN, IN, if kind == Kind::Right { 16.0 } else { 20.0 }, PILL_H / 2.0)
        };
        // Górne paski, na których nic nie ma, nie trzymają pustego pasa nad oknami.
        let top = o.mode == Mode::Top || o.chat || o.desktops != Desktops::None || (o.tray || o.status) && !o.in_dock;
        let rest = o.rest[if kind == Kind::Left { 1 } else { 2 }];
        Self {
            kind, edge, shape: o.shape, mark: o.mark, h: slot + 2.0 * pad, pad, slot, gap: if islands { 2.0 * pad + GROUP_GAP } else { GROUP_GAP }, icon, rad,
            align: match (kind, o.align) { (Kind::Left, _) | (Kind::Dock, Align::Start) => 0.0, (Kind::Dock, Align::Middle) => 0.5, _ => 1.0 },
            spacing: o.spacing as f32, back: o.back as f32 / 100.0,
            reserves: if kind == Kind::Dock { !o.auto_hide } else {
                // Oba rogi to jeden pas na całą szerokość: rezerwowany dwa razy odsuwałby okna o podwójną wysokość.
                top && rest == Rest::Show && (kind == Kind::Left || o.rest[1] != Rest::Show)
            },
            hides: if kind == Kind::Dock { o.auto_hide } else { rest != Rest::Show }, line: kind != Kind::Dock && rest == Rest::Line, top,
        }
    }

    fn dock(&self) -> bool {
        self.kind == Kind::Dock
    }

    fn vertical(&self) -> bool {
        matches!(self.edge, ABE_LEFT | ABE_RIGHT)
    }

    /// Odstęp od krawędzi ekranu. Górne paski stoją zawsze w jednej linii z wyspą, przyklejone dostają tylko szersze tło.
    fn out(&self) -> f32 {
        if self.dock() && self.shape == Shape::Attached { 0.0 } else { GAP }
    }

    /// Grubość pasa ekranu, na który nie wchodzą zmaksymalizowane okna.
    fn reserve(&self) -> Option<f32> {
        self.reserves.then_some(self.out() + self.h + GAP)
    }

    /// Pas, który górne paski zajmują, gdy je widać; boczny dok staje pod nim także wtedy, gdy są schowane.
    fn band(&self) -> Option<f32> {
        self.top.then_some(self.out() + self.h + GAP)
    }

    /// Układ poziomy ↔ pionowy.
    fn turn(&self, r: Rect) -> Rect {
        if self.vertical() { Rect { left: r.top, top: r.left, right: r.bottom, bottom: r.right } } else { r }
    }

    /// Zmniejszony tak, żeby wszystkie pola zmieściły się na długości `room`.
    fn fit(self, items: &[(Item, Look)], room: f32) -> Self {
        let k = (room / place(items, &self).1).min(1.0);
        Self { h: self.h * k, pad: self.pad * k, slot: self.slot * k, gap: self.gap * k, spacing: self.spacing * k, icon: self.icon * k, rad: self.rad * k, ..self }
    }
}

struct Strip {
    form: Form,
    hwnd: HWND,
    canvas: Canvas,
    mouse: controls::Mouse<Item>,
    tracking: bool,
    /// Bitmapy ikon z ostatniej klatki (po uchwycie HICON).
    icons: HashMap<isize, ID2D1Bitmap>,
    /// Ostatnia rezerwacja (monitor, grubość). Ponawiana tylko przy zmianie, bo każde ABM_SETPOS
    /// powiadamia pozostałe appbary – dwa nasze odbijałyby to w nieskończoność.
    reserved: Option<(RECT, i32)>,
    /// Długość paska, na jaką było okno w ostatniej klatce.
    room: f32,
    /// Chowany pasek: czy ma być widać i ile go jest za krawędzią.
    shown: bool,
    hidden: Value,
    away: Option<Instant>,
    /// Miejsce na ekranie po wysunięciu, razem z odstępem od krawędzi; puste bez pól.
    area: RECT,
    /// Lewy górny róg pokazanego wycinka bitmapy.
    cut: POINT,
}

impl Strip {
    fn new(form: Form, hwnd: HWND) -> Result<Self> {
        Ok(Self {
            form, hwnd, canvas: Canvas::new()?, mouse: Default::default(), tracking: false, icons: HashMap::new(), reserved: None, room: 0.0,
            shown: false, hidden: Value::at(if form.hides { travel(&form) } else { 0.0 }), away: None, area: RECT::default(), cut: POINT::default(),
        })
    }

    /// Rysuje klatkę w kształcie `form` i zwraca długość paska, na jaką jest teraz okno. W trakcie ruchu jest to największa
    /// z dotychczasowych: okno zwężane razem z paskiem przesuwałoby stojące ikony o ułamki piksela, a gasnące o całą zmianę.
    fn frame(&mut self, form: &Form, items: &[(Item, Look)], ids: &[u64], scale: f32) -> Result<f32> {
        let full = place(items, form).1;
        let w = full.max(self.room);
        let (old, mouse) = (std::mem::take(&mut self.icons), &self.mouse);
        mouse.hits.clear();
        let size = form.turn(rect(0.0, 0.0, w + 2.0 * SHADOW, form.h + 2.0 * SHADOW));
        self.icons = self.canvas.frame(size.right, size.bottom, scale, |c| draw(c, form, items, w, ids, mouse, &old))?;
        self.room = if self.canvas.motion.moving() { w } else { full };
        Ok(w)
    }

    /// Pokazuje chowany pasek na chwilę, dopóki kursor do niego nie zajrzy.
    fn announce(&mut self) {
        (self.shown, self.away) = (true, Some(Instant::now() + crate::TOP_PREVIEW));
    }

    fn auto_hides(&self) -> bool {
        self.form.hides
    }

    /// Punkt z komunikatu myszy we współrzędnych rysunku.
    fn point(&self, lp: LPARAM, scale: f32) -> (f32, f32) {
        (((lp.0 & 0xFFFF) as i16 as i32 + self.cut.x) as f32 / scale, (((lp.0 >> 16) & 0xFFFF) as i16 as i32 + self.cut.y) as f32 / scale)
    }

    /// Okno znika, a następna klatka od razu pokaże gotowy obraz.
    fn hide(&mut self) {
        self.canvas.motion.reset();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn release(&mut self) {
        let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, ..Default::default() };
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
        self.reserved = None;
    }

    /// Nowe ustawienia na działającym pasku.
    fn restyle(&mut self, form: Form) {
        if form.edge != self.form.edge || form.reserve().is_none() {
            self.release();
        }
        (self.form, self.room, self.shown, self.away) = (form, 0.0, true, Some(Instant::now() + PREVIEW));
        if form.out() == 0.0 {
            self.hidden = Value::at(0.0); // rozpędzony jeszcze pod dawny kształt odskoczyłby od krawędzi
        }
        self.icons.clear();
        self.canvas.motion.reset();
    }
}

/// Droga chowanego paska za krawędź.
fn travel(f: &Form) -> f32 {
    f.out() + f.h + SHADOW
}

struct Bar {
    opt: Options,
    island: HWND,
    strips: Vec<Strip>,
    apps: Apps,
    watcher: Watcher,
    status: Status,
    msg_shell: u32,
    hidden: bool,
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

/// Zagnieżdżony komunikat (np. podczas SetForegroundWindow) nie może drugi raz pożyczyć stanu – wtedy go pomijamy.
fn with_bar<R>(f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    BAR.with(|b| b.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Pierwsze uruchomienie: tryb z ustawień; w trybie „windows” przywraca pasek ukryty przez przerwane uruchomienie.
pub fn start(island: HWND) {
    apply(island, Options::read());
}

/// Wyjście dźwięku mogło się zmienić: ikona, kółko i wyciszanie od nowa.
pub fn reopen_volume() {
    let hwnd = with_bar(|b| {
        b.watcher.reopen();
        b.strips.first().map(|s| s.hwnd)
    });
    if let Some(Some(h)) = hwnd {
        unsafe {
            let _ = PostMessageW(Some(h), status::WM_STATUS, WPARAM(0), LPARAM(0));
        }
    }
}

/// Ustawienia się zmieniły (Wyspa.Reload).
pub fn reload(island: HWND) {
    let opt = Options::read();
    match with_bar(|b| b.opt) {
        Some(old) if old == opt => {}
        Some(old) if old.mode == opt.mode => {
            with_bar(|b| b.restyle(opt));
            redraw_all();
        }
        _ => apply(island, opt),
    }
}

impl Bar {
    /// Numer paska z zasobnikiem i wskaźnikami: prawy róg albo dok, który jest zawsze ostatni. Komunikaty o nich i tak przychodzą do prawego rogu.
    fn tray_strip(&self) -> usize {
        if self.opt.in_dock { self.strips.len() - 1 } else { 0 }
    }

    fn restyle(&mut self, opt: Options) {
        if self.opt.size != opt.size {
            self.apps.forget_icons();
        }
        self.opt = opt;
        for s in &mut self.strips {
            s.restyle(Form::new(s.form.kind, &opt));
        }
    }
}

fn apply(island: HWND, opt: Options) {
    teardown();
    if opt.mode == Mode::Windows {
        taskbar::restore();
        return;
    }
    let made = (|| -> Result<Bar> {
        unsafe {
            let inst = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                style: CS_DBLCLKS, // część ikon zasobnika otwiera się dwuklikiem
                lpfnWndProc: Some(proc),
                hInstance: inst.into(),
                lpszClassName: w!("Featherdeck.Strip"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            });
            let kinds: &[Kind] = if opt.mode == Mode::Dock { &[Kind::Right, Kind::Left, Kind::Dock] } else { &[Kind::Right, Kind::Left] };
            let mut strips = Vec::new();
            for &kind in kinds {
                let hwnd = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("Featherdeck.Strip"), w!("Featherdeck.Strip"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None,
                )?;
                let mut s = Strip::new(Form::new(kind, &opt), hwnd)?;
                if kind == Kind::Dock {
                    s.announce(); // pasek Windows właśnie znika, więc musi być widać, co jest zamiast niego
                }
                strips.push(s);
            }
            let watcher = Watcher::new(strips[0].hwnd);
            let status = watcher.read();
            Ok(Bar { opt, island, strips, apps: Apps::default(), watcher, status, msg_shell: RegisterWindowMessageW(w!("SHELLHOOK")), hidden: false })
        }
    })();
    let bar = match made {
        Ok(b) => b,
        Err(e) => {
            crate::log(&format!("Pasek: {e}"));
            return;
        }
    };
    let tray_hwnd = bar.strips[0].hwnd;
    BAR.with(|b| *b.borrow_mut() = Some(bar));
    taskbar::hide();
    tray::start(tray_hwnd);
    unsafe {
        let _ = RegisterShellHookWindow(tray_hwnd);
    }
    desktops::watch();
    with_bar(|b| b.apps.refresh());
    redraw_all();
    unsafe {
        SetTimer(Some(tray_hwnd), TIMER_STATUS, STATUS_MS, None);
        SetTimer(Some(tray_hwnd), TIMER_RESERVE, RESERVE_DELAY, None);
        SetTimer(Some(tray_hwnd), TIMER_TASKBAR, TASKBAR_MS, None);
    }
}

/// Zamyka okna paska, zastępczy zasobnik i przywraca pasek Windows.
pub fn stop() {
    teardown();
    taskbar::restore();
}

fn teardown() {
    if let Some(mut b) = BAR.with(|b| b.borrow_mut().take()) {
        unsafe {
            let _ = DeregisterShellHookWindow(b.strips[0].hwnd);
            for s in &mut b.strips {
                s.release();
                let _ = DestroyWindow(s.hwnd);
            }
        }
        tray::stop();
    }
}

/// Wyspa chowa się przy pełnym ekranie i grach – paski razem z nią.
pub fn set_hidden(hidden: bool) {
    let changed = with_bar(|b| std::mem::replace(&mut b.hidden, hidden) != hidden).unwrap_or(false);
    if !changed {
        return;
    }
    if hidden {
        with_bar(|b| {
            for s in &mut b.strips {
                s.hide(); // po grze pasek wraca od razu gotowy, jak wyspa
                if s.auto_hides() {
                    (s.shown, s.hidden) = (false, Value::at(travel(&s.form)));
                }
            }
        });
    } else {
        redraw_all();
    }
}

/// Zmieniło się aktywne okno: pasek Windows ma być widoczny tylko przy Starcie i wyszukiwaniu.
pub fn foreground_changed() {
    let Some(hwnd) = with_bar(|b| b.strips[0].hwnd) else { return };
    if taskbar::only_with_start() {
        unsafe { SetTimer(Some(hwnd), TIMER_TASKBAR, TASKBAR_MS, None) };
    }
}

/// Po restarcie Explorera pasek wraca na wierzch, a nasz zasobnik trzeba postawić przed nim.
pub fn explorer_restarted() {
    if with_bar(|_| ()).is_some() && tray::explorer_restarted() {
        taskbar::hide();
        // Nowy Explorer nie zna naszych appbarów.
        with_bar(|b| {
            b.strips.iter_mut().for_each(|s| s.reserved = None);
            unsafe { SetTimer(Some(b.strips[0].hwnd), TIMER_TASKBAR, TASKBAR_MS, None) };
        });
        redraw_all();
    }
}

/// Paski biorą skalę i monitor od wyspy, a ona mogła dowiedzieć się o zmianie dopiero po nich.
pub fn rescaled() {
    with_bar(|b| b.apps.forget_icons());
    redraw_all();
}

pub fn redraw_all() {
    let n = with_bar(|b| b.strips.len()).unwrap_or(0);
    for i in 0..n {
        redraw(i);
    }
}

fn redraw_tray() {
    if let Some(i) = with_bar(|b| b.tray_strip()) {
        redraw(i);
    }
}

fn redraw(i: usize) {
    with_bar(|b| {
        if let Err(e) = render(b, i) {
            crate::log(&format!("Pasek, rysowanie: {e}"));
        }
    });
}

// ------------------------------------------------------------------ chowany dok i krawędź wspólna z prawym panelem

fn with_dock<R>(f: impl FnOnce(&mut Strip, HWND) -> R) -> Option<R> {
    with_bar(|b| {
        let island = b.island;
        b.strips.iter_mut().find(|s| s.form.dock()).map(|s| f(s, island))
    })
    .flatten()
}

/// Czy dok trzeba wysuwać dojechaniem do krawędzi (pilnuje tego zegar w `access`).
pub fn auto_hides() -> bool {
    with_dock(|s, _| s.auto_hides()) == Some(true)
}

/// Czy dok jest schowany albo właśnie się chowa.
pub fn is_tucked() -> bool {
    with_dock(|s, _| s.auto_hides() && !s.shown) == Some(true)
}

/// Odcinek krawędzi, który należy do doku (od–do w % jej długości).
pub fn dock_zone() -> Option<(Side, f64, f64)> {
    with_dock(|s, island| zone(&s.form, s.area, monitor(island)))
}

/// Dok na stałe zajmuje tyle, na ile jest długi. Schowany wysuwa się z całej środkowej połowy krawędzi: krótkiego
/// trudno byłoby szukać na ślepo. Dosunięty do rogu wysuwa się też z niego, ale prawy górny róg zostaje dla prawego panelu.
fn zone(f: &Form, area: RECT, m: RECT) -> (Side, f64, f64) {
    let (side, from, to, len) = match f.edge {
        ABE_LEFT => (Side::Left, area.top - m.top, area.bottom - m.top, m.bottom - m.top),
        ABE_RIGHT => (Side::Right, area.top - m.top, area.bottom - m.top, m.bottom - m.top),
        _ => (Side::Bottom, area.left - m.left, area.right - m.left, m.right - m.left),
    };
    let empty = area == RECT::default();
    let part = |v: i32| v as f64 * 100.0 / len.max(1) as f64;
    let (from, to) = if empty { (50.0, 50.0) } else { (part(from), part(to)) };
    if f.reserves {
        return (side, from, to);
    }
    let first = if f.align > 0.0 { 25.0 } else if side == Side::Right { 10.0 } else { 0.0 };
    (side, from.min(first), to.max(if f.align == 1.0 { 100.0 } else { 75.0 }))
}

/// Ile pikseli przy prawej krawędzi zajmuje na stałe dok; prawy panel staje obok niego.
pub fn right_inset() -> i32 {
    with_dock(|s, _| if s.form.edge == ABE_RIGHT && s.form.reserves { s.area.right - s.area.left } else { 0 }).unwrap_or(0)
}

/// Wysokość górnych pasków w DIP, także schowanych; prawy panel zaczyna się pod nimi.
pub fn top_inset() -> f32 {
    with_bar(|b| b.strips.first().and_then(|s| s.form.band())).flatten().unwrap_or(0.0)
}

/// Górne paski wysuwają się i chowają razem z wyspą.
pub fn show_top(shown: bool) {
    let n = with_bar(|b| {
        b.strips.iter_mut().filter(|s| !s.form.dock()).for_each(|s| s.shown = shown);
        b.strips.len()
    });
    (0..n.unwrap_or(0).min(2)).for_each(redraw);
}

/// Które górne rogi zostawiają kreskę (lewy, prawy).
pub fn lines() -> (bool, bool) {
    let has = |k| with_bar(|b| b.strips.iter().any(|s| s.form.kind == k && s.form.line && s.form.top)) == Some(true);
    (has(Kind::Left), has(Kind::Right))
}

/// Czy na którymś górnym pasku coś widać.
pub fn has_top() -> bool {
    with_bar(|b| b.strips.iter().any(|s| !s.form.dock() && s.area != RECT::default())) == Some(true)
}

pub fn reveal() {
    show_dock(true);
}

fn show_dock(shown: bool) {
    let i = with_bar(|b| {
        let i = b.strips.iter().position(|s| s.form.dock())?;
        (b.strips[i].shown, b.strips[i].away) = (shown, None);
        Some(i)
    });
    if let Some(Some(i)) = i {
        redraw(i);
    }
}

/// Wysunięty dok chowa się chwilę po odjechaniu kursora.
pub fn check_away(p: POINT) {
    let gone = with_dock(|s, island| {
        if !s.auto_hides() || !s.shown {
            return false;
        }
        let near = (AWAY_GAP * unsafe { GetDpiForWindow(island) } as f32 / 96.0) as i32;
        let (a, m) = (s.area, monitor(island));
        let over = (a.left - near..a.right + near).contains(&p.x) && (a.top - near..a.bottom + near).contains(&p.y);
        // Krawędź wysuwa dok także poza jego końcami; bez tego kursor stojący tam na zmianę by go chował i wysuwał.
        if over || access::in_zone(p, m, near, zone(&s.form, a, m)) {
            s.away = None;
            return false;
        }
        s.away.get_or_insert_with(Instant::now).elapsed() >= AWAY
    });
    if gone == Some(true) {
        show_dock(false);
    }
}

fn monitor(island: HWND) -> RECT {
    unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(island, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        mi.rcMonitor
    }
}

fn render(b: &mut Bar, i: usize) -> Result<()> {
    if b.hidden {
        return Ok(());
    }
    let (kind, opt) = (b.strips[i].form.kind, b.opt);
    let scale = unsafe { GetDpiForWindow(b.island) } as f32 / 96.0;
    let mut items: Vec<(Item, Look)> = Vec::new();
    if kind == Kind::Left {
        if opt.chat {
            items.push((Item::Chat, Look::Glyph(icons::AUTO_AWESOME)));
        }
        if opt.desktops != Desktops::None {
            let (count, current) = desktops::state();
            let look = |k| if opt.desktops == Desktops::Numbers { Look::Number(k + 1, k == current) } else { Look::Desktop(k == current) };
            items.extend((0..count).map(|k| (Item::Desktop(k), look(k))));
        }
    }
    if kind == Kind::Dock || (kind == Kind::Left && opt.mode == Mode::Top) {
        let px = (b.strips[i].form.icon * scale).round() as i32;
        for k in 0..b.apps.list.len() {
            let a = &b.apps.list[k];
            if opt.only_running && a.windows.is_empty() {
                continue;
            }
            let state = if a.active { 2 } else { u8::from(!a.windows.is_empty()) };
            items.push((Item::App(k), Look::Icon(b.apps.icon(k, px), state)));
        }
    }
    if i == b.tray_strip() {
        tray::prune();
        if opt.tray {
            tray::ICONS.with_borrow(|v| {
                let shown = v.iter().enumerate().filter(|(_, t)| !t.hidden && !t.icon.is_invalid());
                items.extend(shown.map(|(k, t)| (Item::Tray(k), Look::Icon(t.icon, 0))));
            });
        }
        if opt.status {
            items.extend(b.status.glyphs().into_iter().map(|(k, g)| (Item::Status(k), Look::Glyph(g))));
        }
    }
    // Numer pola to miejsce na liście, a program albo ikona zasobnika ma zostać sobą także po usunięciu sąsiada.
    let ids = motion::ids(items.iter().map(|&(item, _)| match item {
        Item::App(k) => motion::key(&b.apps.list[k].key),
        Item::Tray(k) => tray::ICONS.with_borrow(|v| motion::key((v[k].hwnd.0 as isize, v[k].uid))),
        other => motion::key(other),
    }));
    let mon = monitor(b.island);
    let top = b.strips[0].form.band();
    b.strips[i].show(&items, &ids, (mon, top), scale)
}

impl Strip {
    /// Rezerwuje miejsce, rysuje i ustawia pasek na monitorze `mon`, na którym górne paski zajmują pas `top`.
    fn show(&mut self, items: &[(Item, Look)], ids: &[u64], (mon, top): (RECT, Option<f32>), scale: f32) -> Result<()> {
        let px = |v: f32| (v * scale).round() as i32;
        let want = self.form.reserve().map(|h| (mon, px(h)));
        if let Some((_, height)) = want.filter(|w| self.reserved != Some(*w)) {
            self.reserved = want;
            reserve(self.hwnd, self.form.edge, mon, height);
        }
        let tucked = self.auto_hides() && !self.shown;
        // Dok przyklejony do krawędzi nie może się od niej odbić: zostałaby pod nim szpara.
        let bounce = if self.form.out() > 0.0 { side::BOUNCE } else { 0.0 };
        let (gone, alpha) = side::slide(&mut self.hidden, !tucked, travel(&self.form), bounce);
        if self.hidden.moving() {
            motion::request(self.hwnd);
        }
        if items.is_empty() {
            self.area = RECT::default();
        }
        // Pusty pasek: bez wyzerowania ruchu następna ikona pojawiłaby się razem z gasnącą dawną.
        if items.is_empty() || tucked && !self.hidden.moving() {
            if items.is_empty() || !self.form.line {
                self.hide();
                return Ok(());
            }
            self.canvas.motion.reset();
            self.area = RECT::default();
            let w = island::THIN_W / 2.0;
            self.canvas.frame(w + 2.0 * SHADOW, island::THIN_H + 2.0 * SHADOW, scale, |c| c.line(rect(SHADOW, SHADOW, w, island::THIN_H), 1.0, 0.0))?;
            let x = if self.form.kind == Kind::Right { mon.right - px(GAP + w + SHADOW) } else { mon.left + px(GAP - SHADOW) };
            self.canvas.present_part(self.hwnd, POINT { x, y: mon.top }, RECT { left: 0, top: px(SHADOW - island::THIN_TOP), right: self.canvas.size().cx, bottom: self.canvas.size().cy }, 1.0)?;
            crate::click_through(self.hwnd, true);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            return Ok(());
        }
        crate::click_through(self.hwnd, false);
        let mut f = self.form;
        let above = if f.vertical() { mon.top + px(top.unwrap_or(0.0)) } else { mon.left };
        let below = if f.vertical() { mon.bottom } else { mon.right };
        if f.dock() {
            f = f.fit(items, (below - above) as f32 / scale - 2.0 * GAP);
        }
        let w = self.frame(&f, items, ids, scale)?;

        let size = self.canvas.size();
        // Pod górnymi paskami odstęp już jest.
        let start = if f.vertical() && top.is_some() { above } else { above + px(GAP) } - px(SHADOW);
        let at = |far: i32, len: i32| if f.align == 0.5 { (above + far - len) / 2 } else if f.align == 0.0 { start } else { far - px(GAP) + px(SHADOW) - len };
        let (out, h) = (f.out(), f.h);
        let (x, y) = match f.edge {
            ABE_LEFT => (mon.left + px(out - SHADOW) - px(gone), at(below, size.cy)),
            ABE_RIGHT => (mon.right - px(out + h + SHADOW) + px(gone), at(below, size.cy)),
            ABE_BOTTOM => (at(below, size.cx), mon.bottom - px(out + h + SHADOW) + px(gone)),
            _ => (if f.kind == Kind::Right { mon.right - px(out + w + SHADOW) } else { mon.left + px(out - SHADOW) }, mon.top + px(out - SHADOW) - px(gone)),
        };
        let s = px(SHADOW);
        self.area = match f.edge {
            ABE_LEFT => RECT { left: mon.left, top: y + s, right: mon.left + px(out + h), bottom: y + size.cy - s },
            ABE_RIGHT => RECT { left: mon.right - px(out + h), top: y + s, right: mon.right, bottom: y + size.cy - s },
            ABE_BOTTOM => RECT { left: x + s, top: mon.bottom - px(out + h), right: x + size.cx - s, bottom: mon.bottom },
            _ => RECT { left: x + s, top: mon.top, right: x + size.cx - s, bottom: mon.top + px(out + h) },
        };
        // Wysuwany dok nie może wyjść na sąsiedni monitor.
        let part = if gone == 0.0 {
            RECT { left: 0, top: 0, right: size.cx, bottom: size.cy }
        } else {
            RECT { left: (mon.left - x).max(0), top: (mon.top - y).max(0), right: size.cx.min(mon.right - x), bottom: size.cy.min(mon.bottom - y) }
        };
        self.cut = POINT { x: part.left, y: part.top };
        self.canvas.present_part(self.hwnd, POINT { x: x + part.left, y: y + part.top }, part, alpha)?;
        unsafe {
            let new = self.auto_hides() && !IsWindowVisible(self.hwnd).as_bool();
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if new {
                crate::dim::raise(); // wysunięty pasek wchodzi nad przyciemnienie
            }
        }
        Ok(())
    }
}

/// Rysuje pasek w oknie długości `room`. Zwraca bitmapy użytych ikon; reszta z poprzedniej klatki (`old`) przepada.
fn draw(
    c: &Canvas, f: &Form, items: &[(Item, Look)], room: f32,
    ids: &[u64], m: &controls::Mouse<Item>, old: &HashMap<isize, ID2D1Bitmap>,
) -> Result<HashMap<isize, ID2D1Bitmap>> {
    let (dock, kind, h) = (f.dock(), f.kind, f.h);
    let mut used = HashMap::new();
    let p = &c.pal;
    let (cells, full) = place(items, f);
    let w = c.motion.to("pasek", full, DEFAULT.size(6.0));
    let align = f.align; // położenia pól liczą się od strony, której trzyma się pasek
    let cells: Vec<Rect> = cells.into_iter().zip(items).zip(ids).map(|((r, (item, _)), id)| {
        m.hits.push(*item, f.turn(Rect { left: r.left + (room - full) * align, right: r.right + (room - full) * align, ..r }));
        let x = c.motion.to((id, "x"), r.left - full * align, DEFAULT) + room * align;
        f.turn(rect(x, r.top, c.motion.to((id, "szerokość"), r.right - r.left, DEFAULT), r.bottom - r.top))
    }).collect();
    let seen: Vec<f32> = ids.iter().map(|id| c.motion.from((id, "widoczne"), 0.0, 1.0, FX)).collect();
    let (body, rad) = (rect(SHADOW + (room - w) * align, SHADOW, w, h), f.rad);
    let sheet = f.turn(body);
    match f.shape {
        Shape::Floating => c.sheets(&[sheet], rad, p.surface, f.back)?,
        Shape::Attached => {
            // Tło sięga za krawędź ekranu, więc zaokrąglone zostają tylko rogi od środka.
            let (mut all, mut seen) = (body, rect(0.0, 0.0, room + 2.0 * SHADOW, h + 2.0 * SHADOW));
            // Górne paski mają nad polami odstęp wyspy, więc pod nimi też dostają trochę miejsca.
            let out = if dock { 0.0 } else { GAP };
            all.bottom += if dock { 0.0 } else { IN };
            if matches!(f.edge, ABE_TOP | ABE_LEFT) {
                (seen.top, all.top) = (body.top - out, body.top - out - rad);
            } else {
                (seen.bottom, all.bottom) = (body.bottom + out, body.bottom + out + rad);
            }
            match kind {
                Kind::Left => (seen.left, all.left) = (body.left - out, body.left - out - rad),
                Kind::Right => (seen.right, all.right) = (body.right + out, body.right + out + rad),
                Kind::Dock => {}
            }
            c.clip(f.turn(seen), || c.sheets(&[f.turn(all)], rad, p.surface, f.back))?;
        }
        Shape::Islands => {
            let mut all: Vec<Rect> = Vec::new();
            for (k, ((item, _), r)) in items.iter().zip(&cells).enumerate() {
                let side = f.pad + if matches!(item, Item::Desktop(_)) { DESK_OUT } else { 0.0 };
                if k == 0 || splits(f, &items[k - 1].0, item) {
                    // Nowa wysepka wyrasta ze środka.
                    let (dx, dy) = ((r.right - r.left + 2.0 * side) / 2.0 * (1.0 - seen[k]), (r.bottom - r.top + 2.0 * f.pad) / 2.0 * (1.0 - seen[k]));
                    all.push(Rect { left: r.left - side + dx, top: r.top - f.pad + dy, right: r.right + side - dx, bottom: r.bottom + f.pad - dy });
                } else if let Some(last) = all.last_mut() {
                    (last.right, last.bottom) = (r.right + side, r.bottom + f.pad);
                }
            }
            c.sheets(&all, rad, p.surface, f.back)?;
        }
    }
    // Zamknięty program albo ikona gaśnie na swoim dawnym miejscu.
    let shown = ids.iter().copied().zip(cells.iter().copied()).collect();
    c.mask(sheet, rad, || c.motion.ghosts(c, "pola", sheet, shown))?;
    // Zasobnik i wskaźniki w doku są mniejsze od programów.
    let cells: Vec<Rect> = items.iter().zip(cells).map(|((item, _), r)| if small(f, item) { center(r, f.slot * SMALL_SLOT) } else { r }).collect();
    // Tło grupy: pulpity w chipie koloru użytkownika, wskaźniki w jednej jasnej pigułce.
    let group = |of: fn(&Item) -> bool| {
        let mut it = items.iter().zip(&cells).filter(|(i, _)| of(&i.0)).map(|(_, r)| *r);
        it.next().map(|first| it.last().map_or(first, |last| Rect { right: last.right, bottom: last.bottom, ..first }))
    };
    if let Some(r) = group(|i| matches!(i, Item::Desktop(_))) {
        c.fill(Rect { left: r.left - DESK_OUT, right: r.right + DESK_OUT, ..r }, 99.0, p.card, 1.0)?;
    }
    if let Some(r) = group(|i| matches!(i, Item::Status(_))) {
        c.fill(r, 99.0, p.bright, 1.0)?;
    }
    for (((&(item, ref look), r), id), seen) in items.iter().zip(cells).zip(ids).zip(seen) {
        let heat = m.heat(c, item);
        match look {
            Look::Glyph(g) => {
                let on = if item == Item::Chat { p.on_card } else { p.on_bright };
                if item == Item::Chat {
                    c.fill(r, 99.0, p.card, 1.0)?;
                }
                c.state(r, 99.0, on, heat, 1.0)?;
                c.glyph(g, icon_fill(18.0), r, on, seen)?;
            }
            Look::Desktop(current) => {
                let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                let ((_, k), on) = (c.motion.flag((id, "bieżący"), *current), m.hover == Some(item));
                let half = c.motion.to((id, "kropka"), if *current { 13.0 } else if on { 5.0 } else { 4.0 }, DEFAULT);
                c.fill(rect(cx - half, cy - 5.0, 2.0 * half, 10.0), 5.0, mix(p.on_card, p.bright_card, k), lerp(lerp(0.45, 0.9, heat.0), 1.0, k))?;
            }
            Look::Number(n, current) => {
                let (shape, k) = c.motion.flag((id, "bieżący"), *current);
                let on = if p.bright_card == p.bright { p.on_bright } else { p.card };
                c.fill(center(r, 24.0 * shape), 99.0, p.bright_card, k)?;
                c.state(center(r, 24.0), 99.0, p.on_card, heat, 1.0 - k)?;
                c.text(&n.to_string(), STRONG, r, mix(p.on_card, on, k), seen * lerp(lerp(0.75, 1.0, heat.0), 1.0, k), MID)?;
            }
            Look::Icon(hicon, state) => {
                let app = matches!(item, Item::App(_));
                let rad = if dock && app { f.slot * 14.0 / 44.0 } else { 99.0 };
                let active = c.motion.flag((id, "aktywna"), *state == 2).1;
                if f.mark == Mark::Highlight {
                    let running = c.motion.to((id, "uruchomiona"), (*state == 1) as u8 as f32, FX);
                    let r = inset(r, if dock { 2.0 } else { 1.0 }); // tła sąsiadów się nie stykają
                    c.fill(r, rad, p.on_surface, 0.12 * running)?;
                    c.fill(r, rad, p.card, active)?;
                } else if !dock && f.mark == Mark::Line {
                    c.fill(r, rad, p.card, active)?;
                }
                c.state(r, rad, p.on_surface, heat, 1.0)?;
                let key = hicon.0 as isize;
                if let Some(bmp) = old.get(&key).cloned().or_else(|| c.bitmap_from_icon(*hicon).ok()) {
                    // W doku ikona ustępuje miejsca znakowi przy krawędzi ekranu.
                    let (dx, dy) = match f.edge {
                        _ if f.mark == Mark::Highlight || !app => (0.0, 0.0),
                        ABE_BOTTOM => (0.0, -2.0),
                        ABE_LEFT => (2.0, 0.0),
                        ABE_RIGHT => (-2.0, 0.0),
                        _ => (0.0, 0.0),
                    };
                    let size = if small(f, &item) { f.icon.min(16f32.max(f.icon * 0.5)) } else { f.icon };
                    let at = center(r, size);
                    c.image(&bmp, rect(at.left + dx, at.top + dy, size, size), 0.0, seen)?;
                    used.insert(key, bmp);
                }
                // Znak od strony krawędzi ekranu, na górnym pasku pod ikoną. Kreska aktywnej aplikacji jest dłuższa i jasna.
                let (line, half, thick) = match f.mark {
                    Mark::Line => (*state > 0 && (dock || *state == 1), if *state == 2 { 8.0 } else { 2.0 }, 4.0),
                    Mark::Dot => (*state > 0, if dock { 3.0 } else { 2.5 }, if dock { 6.0 } else { 5.0 }),
                    Mark::Highlight => (false, 0.0, 0.0),
                };
                let half = c.motion.to((id, "kreska"), if line { half } else { 0.0 }, FAST);
                let a = c.motion.to((id, "kreska widoczna"), line as u8 as f32, FX);
                let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                let mark = match f.edge {
                    ABE_LEFT => rect(r.left, cy - half, thick, 2.0 * half),
                    ABE_RIGHT => rect(r.right - thick, cy - half, thick, 2.0 * half),
                    _ => rect(cx - half, r.bottom - thick, 2.0 * half, thick),
                };
                c.fill(mark, 3.0, mix(p.on_surface_variant, p.bright_surface, active), a)?;
            }
        }
    }
    Ok(used)
}

/// Czy między sąsiednimi polami kończy się grupa (czat, pulpity, aplikacje, zasobnik). W doku z wysepek każdy program jest osobno.
fn splits(f: &Form, a: &Item, b: &Item) -> bool {
    std::mem::discriminant(a) != std::mem::discriminant(b) || f.dock() && f.shape == Shape::Islands && matches!(a, Item::App(_))
}

/// Ikony zasobnika i wskaźniki w doku zajmują tyle pola programu.
const SMALL_SLOT: f32 = 0.7;

fn small(f: &Form, item: &Item) -> bool {
    f.dock() && !matches!(item, Item::App(_))
}

/// Miejsca kolejnych pól i długość paska, w układzie poziomym.
fn place(items: &[(Item, Look)], f: &Form) -> (Vec<Rect>, f32) {
    let (slot, pad) = (f.slot, f.pad);
    let desk = |i: &Item| matches!(i, Item::Desktop(_));
    let mut x = SHADOW + pad;
    let mut cells: Vec<Rect> = Vec::with_capacity(items.len());
    for (k, (item, look)) in items.iter().enumerate() {
        // Chip pulpitów wystaje poza swoje pola.
        if k > 0 && splits(f, &items[k - 1].0, item) {
            x += f.gap + if desk(item) || desk(&items[k - 1].0) { DESK_OUT } else { 0.0 };
        } else if k == 0 && desk(item) {
            x += DESK_OUT;
        }
        if k > 0 && matches!((&items[k - 1].0, item), (Item::App(_), Item::App(_))) {
            x += f.spacing;
        }
        let cw = match look {
            Look::Desktop(true) => 34.0,
            Look::Desktop(false) => 18.0,
            Look::Number(..) => 26.0,
            Look::Glyph(_) | Look::Icon(..) => if small(f, item) { slot * SMALL_SLOT } else { slot },
        };
        cells.push(rect(x, SHADOW + pad, cw, slot));
        x += cw;
    }
    let tail = if items.last().is_some_and(|i| desk(&i.0)) { DESK_OUT } else { 0.0 };
    (cells, x + tail + pad - SHADOW)
}

/// Pas grubości `size` przy krawędzi `edge` prostokąta `r`.
fn strip(r: RECT, edge: u32, size: i32) -> RECT {
    match edge {
        ABE_TOP => RECT { bottom: r.top + size, ..r },
        ABE_LEFT => RECT { right: r.left + size, ..r },
        ABE_RIGHT => RECT { left: r.right - size, ..r },
        _ => RECT { top: r.bottom - size, ..r },
    }
}

/// Rezerwacja pasa ekranu jak przez pasek zadań: Windows dopasowuje do niego obszar roboczy.
fn reserve(hwnd: HWND, edge: u32, mon: RECT, size: i32) {
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: WM_STRIP_APPBAR, uEdge: edge, rc: mon, ..Default::default() };
    unsafe {
        SHAppBarMessage(ABM_NEW, &mut d); // przy już zarejestrowanym oknie nic nie robi
        d.rc = strip(d.rc, edge, size);
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        d.rc = strip(d.rc, edge, size);
        SHAppBarMessage(ABM_SETPOS, &mut d);
    }
}

thread_local! {
    /// Dwuklik ikony zasobnika poszedł już do jej programu razem z puszczeniem przycisku.
    static DOUBLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

enum Action {
    App(taskbar::App, bool),
    Tray(usize, u32, POINT),
    Desktop(usize),
    Volume,
    Panel,
    Chat,
}

fn on_click(hwnd: HWND, lp: LPARAM, button: u32) {
    let action = with_bar(|b| {
        let s = b.strips.iter().find(|s| s.hwnd == hwnd)?;
        let scale = unsafe { GetDpiForWindow(b.island) } as f32 / 96.0;
        let (x, y) = s.point(lp, scale);
        let item = s.mouse.hits.at(x, y)?;
        let r = s.mouse.hits.rect(item)?;
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(hwnd, &mut wr);
        }
        let middle = POINT { x: wr.left + ((r.left + r.right) / 2.0 * scale) as i32, y: wr.top + ((r.top + r.bottom) / 2.0 * scale) as i32 };
        match item {
            Item::App(_) if button == WM_LBUTTONDBLCLK => None, // drugi klik przyjdzie jeszcze jako puszczenie
            Item::App(k) => Some(Action::App(b.apps.list.get(k)?.clone(), button == WM_MBUTTONUP)),
            Item::Tray(k) => {
                DOUBLE.set(button == WM_LBUTTONDBLCLK);
                Some(Action::Tray(k, button, middle))
            }
            _ if button != WM_LBUTTONUP => None,
            Item::Desktop(k) => Some(Action::Desktop(k)),
            Item::Status(status::Kind::Volume) => Some(Action::Volume),
            Item::Status(_) => Some(Action::Panel),
            Item::Chat => Some(Action::Chat),
        }
    })
    .flatten();
    // Poza pożyczonym stanem: aktywacja cudzego okna może zagnieździć nasze komunikaty.
    match action {
        Some(Action::App(a, true)) => a.launch(),
        Some(Action::App(a, false)) => a.click(),
        Some(Action::Tray(k, button, anchor)) => tray::click(k, button, anchor),
        Some(Action::Desktop(k)) => desktops::switch_to(k),
        Some(Action::Volume) => {
            with_bar(|b| b.watcher.volume.as_ref().map(|v| v.toggle_mute()));
        }
        Some(Action::Panel) => side::toggle(),
        Some(Action::Chat) => crate::toggle_chat(false),
        None => {}
    }
}

fn index_of(hwnd: HWND) -> Option<usize> {
    with_bar(|b| b.strips.iter().position(|s| s.hwnd == hwnd)).flatten()
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                let Some(i) = index_of(hwnd) else { return LRESULT(0) };
                let changed = with_bar(|b| {
                    let scale = GetDpiForWindow(b.island) as f32 / 96.0;
                    let s = &mut b.strips[i];
                    let (x, y) = s.point(lp, scale);
                    if !s.tracking {
                        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut t);
                        s.tracking = true;
                    }
                    let hit = s.mouse.hits.at(x, y);
                    std::mem::replace(&mut s.mouse.hover, hit) != hit
                });
                if changed == Some(true) {
                    redraw(i);
                }
            }
            WM_FRAME => {
                if let Some(i) = index_of(hwnd) {
                    redraw(i);
                }
            }
            WM_MOUSELEAVE => {
                if let Some(i) = index_of(hwnd) {
                    with_bar(|b| (b.strips[i].tracking, b.strips[i].mouse.hover) = (false, None));
                    redraw(i);
                }
            }
            WM_MOUSEWHEEL => {
                let step = (wp.0 >> 16) as i16 as f32 / 120.0 * 0.02;
                with_bar(|b| {
                    let over = b.strips.iter().any(|s| s.hwnd == hwnd && s.mouse.hover == Some(Item::Status(status::Kind::Volume)));
                    if let Some(v) = b.watcher.volume.as_ref().filter(|_| over) {
                        v.set(v.get().0 + step);
                    }
                });
            }
            status::WM_STATUS => {
                // Suwak głośności zgłasza zmianę wiele razy na sekundę; rysujemy tylko, gdy zmienia się obraz.
                let changed = with_bar(|b| {
                    let new = b.watcher.read();
                    std::mem::replace(&mut b.status, new).glyphs() != new.glyphs()
                });
                if changed == Some(true) {
                    redraw_tray();
                }
            }
            WM_TIMER if wp.0 == TIMER_STATUS => reopen_volume(),
            desktops::WM_DESKTOPS => {
                with_bar(|b| b.apps.refresh()); // okna innych pulpitów znikają z listy
                redraw_all();
            }
            WM_LBUTTONDOWN => DOUBLE.set(false), // przycisk po dwukliku mógł zostać puszczony poza paskiem
            WM_LBUTTONUP if DOUBLE.take() => {} // puszczenie po dwukliku, już wysłane
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_LBUTTONDBLCLK => on_click(hwnd, lp, msg),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            tray::WM_TRAY_CHANGED => redraw_tray(),
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                if msg == WM_DPICHANGED {
                    with_bar(|b| b.apps.forget_icons()); // wczytane w dawnym rozmiarze byłyby rozmyte
                }
                redraw_all();
            }
            WM_STRIP_APPBAR if wp.0 == ABN_STATECHANGE as usize => {
                SetTimer(Some(hwnd), TIMER_RESERVE, RESERVE_DELAY, None);
            }
            WM_TIMER if wp.0 == TIMER_TASKBAR => {
                let _ = KillTimer(Some(hwnd), TIMER_TASKBAR);
                foreground_changed();
            }
            WM_TIMER if wp.0 == TIMER_RESERVE => {
                let _ = KillTimer(Some(hwnd), TIMER_RESERVE);
                with_bar(|b| b.strips.iter_mut().for_each(|s| s.reserved = None));
                redraw_all();
            }
            _ => {
                let shell = with_bar(|b| b.msg_shell).unwrap_or(0);
                if msg == shell && shell != 0 {
                    // Okno powstało, zniknęło albo zmienił się fokus: lista aplikacji i nasz zasobnik z przodu.
                    // HSHELL_WINDOWCREATED, _WINDOWDESTROYED, _WINDOWACTIVATED, _RUDEAPPACTIVATED
                    if matches!(wp.0, 1 | 2 | 4 | 0x8004) {
                        with_bar(|b| b.apps.refresh());
                        tray::raise();
                        let n = with_bar(|b| b.strips.len()).unwrap_or(0);
                        for i in 1..n {
                            redraw(i);
                        }
                    }
                } else {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
            }
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Data::Json::JsonObject;

    fn options(json: &str) -> Options {
        Options::parse(Some(&JsonObject::Parse(&HSTRING::from(json)).unwrap()))
    }

    fn form(kind: Kind) -> Form {
        Form::new(kind, &options("{}"))
    }

    /// Pola górnych rogów i doku jak w programie, z ikonami systemowymi.
    fn sample(kind: Kind, o: &Options) -> Vec<(Item, Look)> {
        let app = |k: usize| {
            let (id, state) = [(IDI_APPLICATION, 2), (IDI_SHIELD, 1), (IDI_INFORMATION, 1), (IDI_WARNING, 0), (IDI_QUESTION, 0)][k];
            (Item::App(k), Look::Icon(unsafe { LoadIconW(None, id) }.unwrap(), state))
        };
        let status = [(status::Kind::Volume, icons::VOLUME_UP), (status::Kind::Network, icons::WIFI), (status::Kind::Notifications, icons::NOTIFICATIONS)];
        let tray = || (2..5).map(|k| (Item::Tray(k), app(if k == 2 { 3 } else { k }).1)).chain(status.map(|(k, g)| (Item::Status(k), Look::Glyph(g))));
        match kind {
            Kind::Dock => (0..5).map(app).chain(tray().filter(|_| o.in_dock)).collect(),
            Kind::Right if !o.tray || o.in_dock => vec![],
            Kind::Left if !o.chat => vec![],
            Kind::Right => tray().collect(),
            Kind::Left => {
                let desk = |k: usize| if o.desktops == Desktops::Numbers { Look::Number(k + 1, k == 1) } else { Look::Desktop(k == 1) };
                let apps = (0..if o.mode == Mode::Top { 4 } else { 0 }).map(app);
                [(Item::Chat, Look::Glyph(icons::AUTO_AWESOME))].into_iter().chain((0..4).map(|k| (Item::Desktop(k), desk(k)))).chain(apps).collect()
            }
        }
    }

    fn window() -> HWND {
        unsafe { CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None) }.unwrap()
    }

    /// Paski z ustawień `o` w prawdziwych oknach na monitorze `m`; miejsca na ekranie nikt nie rezerwuje.
    fn strips(o: &Options, m: RECT) -> Vec<Strip> {
        [Kind::Right, Kind::Left, Kind::Dock].into_iter().filter(|k| *k != Kind::Dock || o.mode == Mode::Dock).map(|kind| {
            let mut s = Strip::new(Form::new(kind, o), window()).unwrap();
            s.reserved = s.form.reserve().map(|h| (m, h as i32));
            s.shown = true;
            show(&mut s, o, m);
            s
        }).collect()
    }

    fn show(s: &mut Strip, o: &Options, m: RECT) {
        let items = sample(s.form.kind, o);
        let ids = motion::ids(items.iter().map(|i| i.0));
        let top = Form::new(Kind::Right, o).band();
        s.show(&items, &ids, (m, top), 1.0).unwrap();
    }

    fn place_of(h: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r) }.unwrap();
        r
    }

    /// Cały ekran z wyspą, paskami i dokiem w każdym miejscu, kształcie i rozmiarze.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_ukladow() {
        let _one = unsafe { crate::tests::test_desktop() };
        crate::palette::for_tests();
        crate::tests::test_island();
        motion::test::CLOCK.set(Some((motion::Level::Off, None)));
        let island = crate::with_app(|a| shot::image(&a.island.canvas)).unwrap();
        const M: RECT = RECT { left: 0, top: 0, right: 960, bottom: 540 };
        let screen = |json: &str| {
            let o = options(json);
            let (w, h) = (M.right as usize, M.bottom as usize);
            let mut px: Vec<u8> = [0x4A, 0x46, 0x52].repeat(w * h);
            let mut put = |(iw, ih, data): &shot::Image, x: i32, y: i32, part: RECT| {
                for (sy, sx) in (0..*ih as i32).flat_map(|sy| (0..*iw as i32).map(move |sx| (sy, sx))) {
                    let (dx, dy) = (x + sx, y + sy);
                    // Tylko to, co widać na monitorze; cień nie zamalowuje sąsiadów.
                    let at = (sy as usize * iw + sx as usize) * 3;
                    let inside = sx >= part.left && sy >= part.top && (0..M.right).contains(&dx) && (0..M.bottom).contains(&dy);
                    if inside && data[at..at + 3] != [0x4A, 0x46, 0x52] {
                        let to = (dy as usize * w + dx as usize) * 3;
                        px[to..to + 3].copy_from_slice(&data[at..at + 3]);
                    }
                }
            };
            put(&island, (M.right - island.0 as i32) / 2, (GAP - SHADOW) as i32, RECT::default());
            for s in strips(&o, M) {
                let r = place_of(s.hwnd);
                put(&shot::image(&s.canvas), r.left - s.cut.x, r.top - s.cut.y, RECT { left: s.cut.x, top: s.cut.y, ..Default::default() });
                let _ = unsafe { DestroyWindow(s.hwnd) };
            }
            (w, h, px)
        };
        let dock = |rest: &str| screen(&format!(r#"{{"Taskbar":"dock",{rest}}}"#));
        let mut all = Vec::new();
        for shape in ["floating", "attached", "islands"] {
            all.extend(["bottom", "left", "right"].map(|side| dock(&format!(r#""Shape":"{shape}","DockSide":"{side}""#))));
        }
        shot::sheet(&all, 3, "53-dok-miejsca-i-ksztalty");
        let sizes = ["small", "medium", "large"].map(|size| dock(&format!(r#""DockSize":"{size}","RunningMark":"dot""#)));
        let marks = ["line", "dot", "highlight"].map(|mark| dock(&format!(r#""DockSide":"left","DockSize":"large","RunningMark":"{mark}","Desktops":"numbers""#)));
        let tops = ["floating", "attached", "islands"].map(|shape| screen(&format!(r#"{{"Taskbar":"top","Shape":"{shape}","Desktops":"numbers"}}"#)));
        let marks_top = ["line", "dot", "highlight"].map(|mark| screen(&format!(r#"{{"Taskbar":"top","RunningMark":"{mark}"}}"#)));
        shot::sheet(&[sizes, marks, tops, marks_top].concat(), 3, "54-dok-rozmiary-i-znaki");
        let corners = ["left", "right", "none"].map(|c| dock(&format!(r#""TopCorners":"{c}""#)));
        let trays = ["floating", "attached", "islands"].map(|s| dock(&format!(r#""TopCorners":"none","TrayInDock":true,"Shape":"{s}""#)));
        let upright = [("left", "start"), ("right", "end"), ("left", "middle")].map(|(s, a)| dock(&format!(r#""TopCorners":"left","TrayInDock":true,"DockSide":"{s}","DockAlign":"{a}","Shape":"islands""#)));
        let places = [("start", 0, 100), ("end", 12, 60), ("middle", 24, 0)].map(|(a, gap, back)| dock(&format!(r#""DockAlign":"{a}","IconSpacing":{gap},"BarOpacity":{back},"DockSize":"large""#)));
        shot::sheet(&[corners, trays, upright, places].concat(), 3, "57-dok-rogi-zasobnik-polozenie-i-tlo");
        crate::APP.set(None);
    }

    /// Wysuwanie doku zza każdej krawędzi i nowy program w wysepkach.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_wysuwania() {
        let _one = unsafe { crate::tests::test_desktop() };
        crate::palette::for_tests();
        const M: RECT = RECT { left: 0, top: 0, right: 420, bottom: 420 };
        let mut film = Vec::new();
        for side in ["bottom", "left", "right"] {
            let o = options(&format!(r#"{{"Taskbar":"dock","DockSide":"{side}","Shape":"islands","DockAutoHide":true}}"#));
            let mut s = Strip::new(Form::new(Kind::Dock, &o), window()).unwrap();
            s.shown = true;
            for i in 0..30 {
                motion::test::set(motion::Level::Full, 1.0 + i as f64 / 90.0);
                show(&mut s, &o, M);
                if [0, 3, 6, 9, 14, 29].contains(&i) {
                    let (r, (w, _, data)) = (place_of(s.hwnd), shot::image(&s.canvas));
                    // Na miejscu za krawędź wystaje najwyżej sam cień.
                    let over = if s.hidden.moving() { 0 } else { (SHADOW - GAP) as i32 };
                    assert!(r.left >= M.left - over && r.right <= M.right + over && r.bottom <= M.bottom + over, "okno nie wychodzi na sąsiedni ekran: {r:?}");
                    let mut px = vec![0x60u8; (M.right * M.bottom * 3) as usize];
                    for (y, x) in (r.top.max(0)..r.bottom.min(M.bottom)).flat_map(|y| (r.left.max(0)..r.right.min(M.right)).map(move |x| (y, x))) {
                        let from = ((y - r.top + s.cut.y) as usize * w + (x - r.left + s.cut.x) as usize) * 3;
                        let to = (y * M.right + x) as usize * 3;
                        px[to..to + 3].copy_from_slice(&data[from..from + 3]);
                    }
                    film.push((M.right as usize, M.bottom as usize, px));
                }
            }
        }
        shot::sheet(&film, 6, "55-dok-wysuwanie");
        motion::test::CLOCK.set(Some((motion::Level::Off, None)));
    }

    /// Ikony programów w dużym doku przy skali 100% i 150%: ostre, a nie powiększone z małych.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_duzych_ikon() {
        crate::palette::for_tests();
        let windir = std::env::var("WINDIR").unwrap();
        let mut all = Vec::new();
        for scale in [1.0, 1.5] {
            let mut apps = Apps::default();
            apps.list = ["explorer.exe", "notepad.exe", "regedit.exe"].map(|n| taskbar::App { key: format!(r"{windir}\{n}"), link: None, windows: vec![], active: false }).into();
            let f = Form::new(Kind::Dock, &options(r#"{"DockSize":"large"}"#));
            let items: Vec<_> = (0..3).map(|k| (Item::App(k), Look::Icon(apps.icon(k, (f.icon * scale) as i32), 1))).collect();
            let mut s = Strip::new(f, HWND::default()).unwrap();
            s.frame(&f, &items, &motion::ids(items.iter().map(|i| i.0)), scale).unwrap();
            assert_eq!(s.icons.len(), 3);
            all.push(shot::image(&s.canvas));
        }
        shot::sheet(&all, 2, "56-duze-ikony");
    }

    #[test]
    fn miejsce_i_rezerwacja_na_kazdej_krawedzi() {
        let _one = unsafe { crate::tests::test_desktop() };
        const M: RECT = RECT { left: -1600, top: 100, right: 0, bottom: 1000 }; // drugi monitor na lewo od głównego
        for (size, h) in [("small", 48), ("medium", 60), ("large", 78)] {
            for (side, edge) in [("bottom", ABE_BOTTOM), ("left", ABE_LEFT), ("right", ABE_RIGHT)] {
                for shape in ["floating", "attached", "islands"] {
                    let name = format!("{side} {size} {shape}");
                    let o = options(&format!(r#"{{"Taskbar":"dock","DockSide":"{side}","DockSize":"{size}","Shape":"{shape}","DockAutoHide":false}}"#));
                    let all = strips(&o, M);
                    let (f, area) = (all[2].form, all[2].area);
                    let thick = match shape { "floating" => h + 8, "attached" => h, _ => f.slot as i32 + 8 + 8 };
                    assert_eq!((f.edge, f.reserve()), (edge, Some(thick as f32 + 8.0)), "{name}");
                    let (room, along) = if f.vertical() { (area.right - area.left, area.top + area.bottom) } else { (area.bottom - area.top, area.left + area.right) };
                    assert_eq!(room, thick, "{name}");
                    // Między górnymi paskami a dołem ekranu albo na środku dolnej krawędzi.
                    assert!((along - if f.vertical() { M.top + 56 + M.bottom } else { M.left + M.right }).abs() <= 1, "{name}: {area:?}");
                    let touches = match side { "bottom" => area.bottom == M.bottom, "left" => area.left == M.left, _ => area.right == M.right };
                    let clear = all[..2].iter().all(|s| s.area.bottom <= M.top + 56 && (!f.vertical() || s.area.bottom <= area.top));
                    assert!(touches && clear, "{name}: {area:?}");
                    // Pasek rezerwacji mieści cały dok.
                    let r = strip(M, edge, thick + 8);
                    assert!(r.left <= area.left && r.top <= area.top && r.right >= area.right && r.bottom >= area.bottom, "{name}");
                    // Pola nie nachodzą na siebie i leżą na tle.
                    let cells: Vec<Rect> = (0..5).map(|k| all[2].mouse.hits.rect(Item::App(k)).unwrap()).collect();
                    let apart = |a: &Rect, b: &Rect| if f.vertical() { a.bottom <= b.top + 0.01 } else { a.right <= b.left + 0.01 };
                    assert!(cells.windows(2).all(|c| apart(&c[0], &c[1])), "{name}");
                    all.iter().for_each(|s| _ = unsafe { DestroyWindow(s.hwnd) });
                }
            }
        }
        let form = |json: &str, kind| Form::new(kind, &options(json));
        assert_eq!(form(r#"{"Taskbar":"dock"}"#, Kind::Dock).reserve(), None, "domyślnie dok się chowa i nie zabiera miejsca");
        assert_eq!(form(r#"{"Taskbar":"dock","DockAutoHide":true,"LeftRest":"show"}"#, Kind::Left).reserve(), Some(56.0), "a górne paski dalej tak");
        let both = r#"{"Taskbar":"dock","LeftRest":"show","RightRest":"show"}"#;
        assert_eq!([Kind::Left, Kind::Right].map(|k| form(both, k).reserve()), [Some(56.0), None], "dwa rogi to jeden pas");
        assert_eq!(form(r#"{"Taskbar":"dock","RightRest":"show"}"#, Kind::Right).reserve(), Some(56.0), "sam prawy róg");
        let hidden = form(r#"{"Taskbar":"dock"}"#, Kind::Left);
        assert_eq!((hidden.reserve(), hidden.band()), (None, Some(56.0)), "chowana góra oddaje miejsce oknom, ale boczny dok staje pod nią");
        let bare = r#""ShowChat":false,"Desktops":"none","ShowTray":false,"ShowStatus":false"#;
        assert_eq!(form(&format!(r#"{{"Taskbar":"dock",{bare}}}"#), Kind::Right).reserve(), None, "puste górne rogi");
        assert_eq!(form(&format!(r#"{{"Taskbar":"top","LeftRest":"show",{bare}}}"#), Kind::Left).reserve(), Some(56.0), "na górze są jeszcze aplikacje");
    }

    /// Każde położenie, odstęp i zasobnik w doku: wszystko mieści się na ekranie, pola się nie nakładają, a bez rogów górny pas jest wolny.
    #[test]
    fn dok_bez_gornych_rogow() {
        let _one = unsafe { crate::tests::test_desktop() };
        const M: RECT = RECT { left: 0, top: 0, right: 1600, bottom: 900 };
        for side in ["bottom", "left", "right"] {
            for align in ["start", "middle", "end"] {
                for shape in ["floating", "attached", "islands"] {
                    for (corners, top) in [("none", 0), ("left", 56)] {
                        let name = format!("{side} {align} {shape} {corners}");
                        let o = options(&format!(r#"{{"Taskbar":"dock","DockSide":"{side}","DockAlign":"{align}","Shape":"{shape}","TopCorners":"{corners}","TrayInDock":true,"IconSpacing":10}}"#));
                        let all = strips(&o, M);
                        assert_eq!(all[0].form.band(), (top > 0).then_some(56.0), "{name}");
                        assert_eq!((all[0].area, all[1].area == RECT::default()), (RECT::default(), top == 0), "{name}");
                        let (f, a) = (all[2].form, all[2].area);
                        let (from, to, low, high) = if f.vertical() { (a.top, a.bottom, top.max(8), M.bottom - 8) } else { (a.left, a.right, 8, M.right - 8) };
                        assert!(from >= low && to <= high, "{name}: {a:?}");
                        match align {
                            "start" => assert_eq!(from, low, "{name}"),
                            "end" => assert_eq!(to, high, "{name}"),
                            _ => assert!((from + to - if f.vertical() { top + M.bottom } else { M.right }).abs() <= 1, "{name}: {a:?}"),
                        }
                        let items = sample(Kind::Dock, &o);
                        assert_eq!(items.len(), 11, "5 programów, 3 ikony zasobnika i 3 wskaźniki");
                        let cells: Vec<Rect> = items.iter().map(|i| all[2].mouse.hits.rect(i.0).unwrap()).collect();
                        let gap = |k: usize| if f.vertical() { cells[k + 1].top - cells[k].bottom } else { cells[k + 1].left - cells[k].right };
                        assert!((0..10).all(|k| gap(k) >= -0.01) && gap(0) >= 9.9 && gap(6).abs() < 0.01, "{name}");
                        all.iter().for_each(|s| _ = unsafe { DestroyWindow(s.hwnd) });
                    }
                }
            }
        }
    }

    #[test]
    fn dlugi_dok_miesci_sie_na_ekranie() {
        let f = Form::new(Kind::Dock, &options(r#"{"DockSide":"left","DockSize":"large","Shape":"islands"}"#));
        let items: Vec<_> = (0..20).map(|k| (Item::App(k), Look::Icon(HICON::default(), 0))).collect();
        let small = f.fit(&items, 600.0);
        assert!((place(&items, &small).1 - 600.0).abs() < 0.1 && small.h < f.h);
        assert_eq!(f.fit(&items[..3], 600.0), f, "krótki bez zmian");
    }

    #[test]
    fn krawedz_doku() {
        let m = RECT { left: 0, top: 0, right: 1000, bottom: 1000 };
        let dock = |json: &str, area| zone(&Form::new(Kind::Dock, &options(json)), area, m);
        let area = RECT { left: 940, top: 400, right: 1000, bottom: 700 };
        assert_eq!(dock(r#"{"DockSide":"right","DockAutoHide":false}"#, area), (Side::Right, 40.0, 70.0));
        assert_eq!(dock(r#"{"DockSide":"right","DockAutoHide":true}"#, area), (Side::Right, 25.0, 75.0), "krótki dok i tak łatwo znaleźć");
        let long = RECT { left: 100, top: 940, right: 900, bottom: 1000 };
        assert_eq!(dock(r#"{"DockAutoHide":true}"#, long), (Side::Bottom, 10.0, 90.0));
        assert_eq!(dock(r#"{"DockSide":"left","DockAutoHide":true}"#, RECT::default()), (Side::Left, 25.0, 75.0), "przed pierwszym pokazaniem");
        let hidden = |side: &str, align: &str| dock(&format!(r#"{{"DockSide":"{side}","DockAlign":"{align}","DockAutoHide":true}}"#), RECT::default());
        assert_eq!((hidden("bottom", "start"), hidden("left", "end")), ((Side::Bottom, 0.0, 75.0), (Side::Left, 25.0, 100.0)), "z rogu, w którym stoi");
        assert_eq!(hidden("right", "start"), (Side::Right, 10.0, 75.0), "górny róg otwiera prawy panel");
    }

    /// Zapowiedź góry, która przyszła w trakcie gry, nie zostawia po niej rogów na wierzchu; prawy panel staje pod rogami także wtedy, gdy są schowane.
    #[test]
    fn rogi_po_grze_wracaja_schowane() {
        let _one = unsafe { crate::tests::test_desktop() };
        let (hwnd, _) = crate::tests::test_island();
        motion::test::CLOCK.set(Some((motion::Level::Off, None)));
        let o = options(r#"{"Taskbar":"dock"}"#);
        let strip = Strip::new(Form::new(Kind::Left, &o), window()).unwrap();
        let h = strip.hwnd;
        let watcher = Watcher::new(h);
        let status = watcher.read();
        BAR.set(Some(Bar { opt: o, island: hwnd, strips: vec![strip], apps: Apps::default(), watcher, status, msg_shell: 0, hidden: false }));
        let visible = || unsafe { IsWindowVisible(h) }.as_bool();
        assert_eq!(top_inset(), 56.0);
        show_top(true);
        assert!(visible(), "wysunięte");
        set_hidden(true);
        show_top(true);
        assert!(!visible(), "gra ma pierwszeństwo");
        show_top(false); // tę kolejność ma `update_visibility`
        set_hidden(false);
        assert!(!visible(), "po grze dalej schowane");
        show_top(true);
        assert!(visible(), "i dają się wysunąć");
        BAR.set(None);
    }

    /// Prawdziwe okna na niewidocznym pulpicie: krawędź wysuwa dok, odjechanie go chowa, a klik trafia także w trakcie ruchu.
    #[test]
    fn chowany_dok() {
        let _one = unsafe { crate::tests::test_desktop() };
        let (hwnd, _) = crate::tests::test_island();
        motion::test::CLOCK.set(Some((motion::Level::Off, None)));
        access::set_delay(Duration::from_millis(100)); // bez czekania dok chowany i wysuwany w jednym kroku wygląda na stojący
        let m = monitor(hwnd);
        let cursor = |x: i32, y: i32| crate::tests::CURSOR.set(Some(POINT { x, y }));
        let mid = ((m.left + m.right) / 2, (m.top + m.bottom) / 2);
        let wait = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                access::poll(hwnd);
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        for (side, at) in [("bottom", (mid.0, m.bottom - 1)), ("left", (m.left, mid.1)), ("right", (m.right - 1, mid.1))] {
            let o = options(&format!(r#"{{"Taskbar":"dock","DockSide":"{side}","DockAutoHide":true}}"#));
            let strip = Strip::new(Form::new(Kind::Dock, &o), window()).unwrap();
            let h = strip.hwnd;
            let mut apps = Apps::default();
            apps.list = (0..3).map(|k| taskbar::App { key: format!("nie-ma-{k}.exe"), link: None, windows: vec![], active: false }).collect();
            let watcher = Watcher::new(h);
            let status = watcher.read();
            BAR.set(Some(Bar { opt: o, island: hwnd, strips: vec![strip], apps, watcher, status, msg_shell: 0, hidden: false }));
            access::watch(hwnd);
            let visible = || unsafe { IsWindowVisible(h) }.as_bool();
            cursor(mid.0, mid.1);
            redraw_all();
            wait(60);
            assert!(!visible() && is_tucked() && right_inset() == 0, "{side}: na starcie schowany");
            cursor(at.0, at.1);
            wait(400);
            assert!(visible() && !side::is_open(), "{side}: wysunięty");
            let r = place_of(h);
            assert!(r.left < at.0 + 1 && r.right > at.0 && r.top <= at.1 && r.bottom > at.1, "{side}: przy swojej krawędzi {r:?}");
            wait(500);
            assert!(visible(), "{side}: kursor dalej na doku");
            cursor(mid.0, mid.1);
            wait(200);
            assert!(visible(), "{side}: nie od razu");
            wait(400);
            assert!(!visible(), "{side}: schowany po odjechaniu");
            // Krótki dok wysuwa się też z dala od swoich końców; kursor spoczywa wtedy na krawędzi poza nim.
            let beside = if side == "bottom" { (m.left + (m.right - m.left) * 27 / 100, at.1) } else { (at.0, m.top + (m.bottom - m.top) * 27 / 100) };
            cursor(beside.0, beside.1);
            wait(400);
            assert!(visible(), "{side}: wysunięty obok kursora");
            for _ in 0..50 {
                wait(1); // po każdym odczycie kursora
                assert!(visible(), "{side}: nie miga pod kursorem stojącym przy krawędzi");
            }
            cursor(mid.0, mid.1);
            wait(600);
            assert!(!visible(), "{side}: znów schowany");
            // Zmiana ustawień pokazuje go na chwilę, a wyłączenie chowania na stałe.
            if side == "right" {
                with_bar(|b| b.restyle(Options { size: Size::Small, ..o }));
                redraw_all();
                wait(500);
                assert!(visible(), "podgląd zmiany");
                wait(1700);
                assert!(!visible(), "koniec podglądu");
                with_bar(|b| {
                    b.restyle(Options { auto_hide: false, ..o });
                    b.strips[0].reserved = Some((m, (76.0 * unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0).round() as i32)); // test niczego nie rezerwuje
                });
                redraw_all();
                wait(600);
                assert!(visible() && !auto_hides(), "na stałe");
                let width = (68.0 * unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0).round() as i32;
                assert_eq!(right_inset(), width, "prawy panel staje obok doku");
                assert!(matches!(dock_zone(), Some((Side::Right, a, b)) if a > 25.0 && b < 75.0));
            }
            BAR.set(None);
            let _ = unsafe { DestroyWindow(h) };
        }
        crate::APP.set(None);
    }

    /// Klik w lewy dok, którego część jest jeszcze za krawędzią, trafia w to, co widać pod kursorem.
    #[test]
    fn klik_w_trakcie_wysuwania() {
        let _one = unsafe { crate::tests::test_desktop() };
        let o = options(r#"{"Taskbar":"dock","DockSide":"left","DockAutoHide":true}"#);
        let mut s = Strip::new(Form::new(Kind::Dock, &o), window()).unwrap();
        s.shown = true;
        let m = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        motion::test::set(motion::Level::Full, 1.0);
        show(&mut s, &o, m);
        motion::test::set(motion::Level::Full, 1.06);
        show(&mut s, &o, m);
        let r = place_of(s.hwnd);
        assert!(s.cut.x > 0 && r.left == 0, "w połowie drogi: {:?} {r:?}", s.cut);
        let cell = s.mouse.hits.rect(Item::App(2)).unwrap();
        let (x, y) = (cell.right as i32 - 3 - s.cut.x, (cell.top + cell.bottom) as i32 / 2 - s.cut.y);
        let (x, y) = s.point(LPARAM(((y as isize) << 16) | x as isize), 1.0);
        assert_eq!(s.mouse.hits.at(x, y), Some(Item::App(2)));
        motion::test::CLOCK.set(Some((motion::Level::Off, None)));
    }

    /// Pasek w trybach Dock i Top, z ikonami systemowymi w miejscu programów.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_paska() {
        crate::palette::for_tests();
        let icon = |id: PCWSTR| unsafe { LoadIconW(None, id) }.unwrap();
        let apps = [(IDI_APPLICATION, 2), (IDI_SHIELD, 1), (IDI_INFORMATION, 1), (IDI_WARNING, 0), (IDI_QUESTION, 0)];
        let app = |k: usize| (Item::App(k), Look::Icon(icon(apps[k].0), apps[k].1));
        let status = [(status::Kind::Volume, icons::VOLUME_UP), (status::Kind::Network, icons::WIFI), (status::Kind::Bluetooth, icons::BLUETOOTH)];
        let mut left = vec![(Item::Chat, Look::Glyph(icons::AUTO_AWESOME))];
        left.extend((0..4).map(|k| (Item::Desktop(k), Look::Desktop(k == 1))));
        left.extend((0..4).map(app));
        let mut right: Vec<_> = (0..3).map(|k| (Item::Tray(k), Look::Icon(icon(apps[k].0), 0))).collect();
        right.extend(status.map(|(k, g)| (Item::Status(k), Look::Glyph(g))));
        for (kind, items, name) in [(Kind::Left, left, "50-pasek-lewy"), (Kind::Right, right, "51-pasek-prawy"), (Kind::Dock, (0..5).map(app).collect(), "52-dok")] {
            let f = form(kind);
            let w = place(&items, &f).1;
            let ids = motion::ids(items.iter().map(|i| i.0));
            let mut c = Canvas::new().unwrap();
            let m = controls::Mouse { hover: Some(items[2].0), ..Default::default() };
            c.frame(w + 2.0 * SHADOW, f.h + 2.0 * SHADOW, 1.0, |c| draw(c, &f, &items, w, &ids, &m, &HashMap::new())).unwrap();
            shot::save(&c, name);
        }
    }

    /// Zmiana pulpitu i okna, nowa i zamknięta aplikacja; potem to samo zawrócone w połowie.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_ruchu_paska() {
        use crate::motion::Level;
        const AT: [u32; 7] = [0, 33, 67, 100, 167, 250, 900];
        crate::palette::for_tests();
        let look = |id: PCWSTR, state| Look::Icon(unsafe { LoadIconW(None, id) }.unwrap(), state);
        // (numer programu, pole)
        let bar = |desktop: usize, apps: &[(u64, PCWSTR, u8)]| {
            let mut v: Vec<_> = (0..4).map(|k| (100 + k as u64, (Item::Desktop(k), Look::Desktop(k == desktop)))).collect();
            v.extend(apps.iter().enumerate().map(|(k, a)| (a.0, (Item::App(k), look(a.1, a.2)))));
            v
        };
        let a = bar(1, &[(1, IDI_APPLICATION, 2), (2, IDI_SHIELD, 1), (3, IDI_WARNING, 1)]);
        let b = bar(3, &[(1, IDI_APPLICATION, 1), (3, IDI_WARNING, 2), (4, IDI_QUESTION, 0), (5, IDI_INFORMATION, 1)]);
        for (level, kind, name) in [(Level::Full, Kind::Left, "80-ruch-pasek"), (Level::Full, Kind::Dock, "81-ruch-dok"), (Level::Reduced, Kind::Left, "82-ruch-pasek-ograniczony")] {
            let f = form(kind);
            let (mut c, mut now, m) = (Canvas::new().unwrap(), 1.0, controls::Mouse::default());
            let mut step = |state: &[(u64, (Item, Look))], at: &[u32]| {
                let (ids, items): (Vec<_>, Vec<_>) = state.iter().copied().unzip();
                shot::film(&mut c, level, &mut now, at, |c| {
                    m.hits.clear();
                    // Stała szerokość okna, żeby klatki w arkuszu dało się porównać.
                    c.frame(420.0, f.h + 2.0 * SHADOW, 1.0, |c| draw(c, &f, &items, 420.0 - 2.0 * SHADOW, &ids, &m, &HashMap::new())).unwrap();
                    c
                })
            };
            step(&a, &[900]);
            let mut film = step(&b, &AT);
            film.extend(step(&a, &AT));
            film.extend(step(&b, &[0, 50]));
            film.extend(step(&a, &[0, 33, 67, 133, 900]));
            shot::sheet(&film, AT.len(), name);
        }
        motion::test::CLOCK.set(Some((Level::Off, None)));
    }

    /// Po zniknięciu ikon zasobnika wskaźniki przy krawędzi ekranu stoją co do piksela, w ruchu i na końcu.
    #[test]
    fn zwezany_pasek_nie_rusza_wskaznikow() {
        use crate::motion::Level;
        let mut s = Strip::new(form(Kind::Right), HWND::default()).unwrap();
        let mut end = |t, trays: &[u64]| {
            motion::test::set(Level::Full, t);
            let mut items: Vec<_> = (0..trays.len()).map(|k| (Item::Tray(k), Look::Icon(HICON::default(), 0))).collect();
            items.extend([(Item::Status(status::Kind::Volume), Look::Glyph(icons::VOLUME_UP)), (Item::Status(status::Kind::Network), Look::Glyph(icons::WIFI))]);
            let ids: Vec<_> = trays.iter().copied().chain([100, 101]).collect();
            s.frame(&form(Kind::Right), &items, &ids, 1.0).unwrap();
            let (w, h, px) = shot::image(&s.canvas);
            // Okno trzyma się prawej krawędzi ekranu: 80 pikseli od niej to oba wskaźniki, margines i cień.
            (0..h).flat_map(|y| px[(y * w + w - 80) * 3..(y + 1) * w * 3].to_vec()).collect::<Vec<u8>>()
        };
        let still = end(1.0, &[1, 2, 3, 4]);
        for i in 0..60 {
            assert!(end(2.0 + i as f64 / 90.0, &[1, 4]) == still, "klatka {i}");
        }
        motion::test::CLOCK.set(Some((Level::Off, None)));
    }

    #[test]
    fn rozstaw_pol() {
        let items = [
            (Item::Chat, Look::Glyph(icons::AUTO_AWESOME)), (Item::Desktop(0), Look::Desktop(true)), (Item::Desktop(1), Look::Desktop(false)),
        ];
        let (cells, w) = place(&items, &form(Kind::Left));
        assert!(cells.windows(2).all(|c| c[0].right <= c[1].left), "pola się nie nakładają");
        assert_eq!(cells[1].left - cells[0].right, GROUP_GAP + 6.0, "chip pulpitów nie wchodzi na czat");
        assert_eq!(w, cells[2].right + 6.0 + IN - SHADOW);
    }
}
