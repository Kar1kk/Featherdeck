//! Prawy panel: konto i zasilanie, przełączniki, suwaki, plan zasilania, powiadomienia, a na dole kalendarz,
//! zadania i timer.

mod drawer;

use crate::lang::{tr, trf};
use super::{Act, FIELD_PAD, Mouse, draw_field, icon_button, segments, with};
use crate::{
    calendar, icons,
    input::Field,
    links,
    motion::{DEFAULT, FX},
    notes::{self, Note},
    quick::{self, Level, Switch},
    sound, status,
    tools::{MAX_TODO_LEN, Tools},
    ui::*,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};
use windows::{
    Win32::Graphics::Direct2D::ID2D1Bitmap, Win32::System::Power::SetSuspendState, Win32::System::Shutdown::LockWorkStation,
    Win32::System::SystemInformation::*, Win32::UI::Shell::ShellExecuteW, Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const W: f32 = 400.0;
const GAP: f32 = 8.0;
const R: f32 = 20.0; // bloki; koncentrycznie z ramą panelu
const TILE_H: f32 = 56.0;
const ARROW_W: f32 = 42.0; // pole strzałki na kafelku
const LEVEL_H: f32 = 48.0;
const APP_H: f32 = 40.0; // ikona programu pod głośnością
const APPS_IN_ROW: usize = 8;
const TAB_H: f32 = 236.0;
const TODO_H: f32 = 36.0;
const TEXT_L: f32 = 56.0; // tekst powiadomienia za obrazkiem
const NOTES_MIN: f32 = 96.0; // nagłówek i jedno krótkie

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tab {
    Calendar,
    Todo,
    Timer,
}

pub struct Right {
    pub tab: Tab,
    pub field: Field,
    /// Program, którego suwak jest rozwinięty (`sound::App::id`).
    app: Option<u32>,
    month: i32, // przesunięcie względem bieżącego
    /// Dzień, którego lista jest otwarta w kalendarzu.
    pub day: Option<calendar::Day>,
    power: bool,
    /// Restart albo wyłączenie po pierwszym kliknięciu, czeka na drugie.
    armed: Option<u8>,
    ticks: u32,
    /// Kafelek, pod którym rozwinięta jest lista.
    pub drawer: Option<Switch>,
    /// Czyta dane rozwiniętej listy; znika, gdy nie ma komu ich pokazać.
    links: Option<links::Session>,
    links_at: Scroll,
    /// Góra i dół rozwiniętej listy, dla kółka myszy.
    links_span: Cell<(f32, f32)>,
    /// Cały panel, gdy nie mieści się na niskim ekranie.
    page: Scroll,
    notes_at: Scroll,
    todo_at: Scroll,
    /// Górne krawędzie powiadomień i dolnego bloku: od nich zależy, co przewija kółko myszy.
    split: Cell<(f32, f32)>,
    pictures: RefCell<HashMap<String, Option<ID2D1Bitmap>>>,
}

impl Default for Right {
    fn default() -> Self {
        Self {
            tab: Tab::Calendar, field: Field::new(MAX_TODO_LEN, false), app: None, month: 0, day: None, power: false, armed: None, ticks: 0,
            drawer: None, links: None, links_at: Default::default(), links_span: Default::default(),
            page: Default::default(), notes_at: Default::default(), todo_at: Default::default(), split: Default::default(), pictures: Default::default(),
        }
    }
}

/// Przewinięcie listy; zakres zna dopiero rysowanie.
#[derive(Default)]
struct Scroll {
    at: Cell<f32>,
    max: Cell<f32>,
}

impl Scroll {
    /// false = już na końcu, nie ma dokąd.
    fn by(&self, d: f32) -> bool {
        let to = (self.at.get() - d).clamp(0.0, self.max.get());
        self.at.replace(to) != to
    }

    fn fit(&self, content: f32, view: f32) -> f32 {
        self.max.set((content - view).max(0.0));
        self.at.set(self.at.get().min(self.max.get()));
        self.at.get()
    }

    /// Pasek przewijania przy prawej krawędzi, gdy jest co przewijać.
    fn bar(&self, c: &Canvas, r: Rect) -> Result<()> {
        let (max, h) = (self.max.get(), r.bottom - r.top);
        if max <= 0.0 {
            return Ok(());
        }
        let len = (h * h / (h + max)).max(24.0);
        c.fill(rect(r.right - 3.0, r.top + (h - len) * self.at.get() / max, 3.0, len), 2.0, c.pal.outline, 0.7)
    }
}

/// Dane jednej klatki, żeby rysowanie dało się sprawdzić bez działającego programu.
struct Data<'a> {
    q: &'a quick::State,
    links: Option<&'a links::List>,
    notes: &'a [Note],
    readable: bool,
    tools: &'a Tools,
    now: i64, // sekundy uniksowe
    uptime: u64,
    today: (i32, u32, u32),
}

impl Right {
    pub fn show_calendar(&mut self) {
        (self.tab, self.day) = (Tab::Calendar, None);
        self.page.at.set(f32::MAX); // na niskim ekranie kalendarz jest na samym dole
    }

    pub fn scroll(&mut self, d: f32, y: f32) {
        let ((notes, bottom), (top, end)) = (self.split.get(), self.links_span.get());
        if (top..end).contains(&y) {
            let _ = self.links_at.by(d) || self.page.by(d);
            return;
        }
        let list = if y >= bottom { (self.tab == Tab::Todo || self.day.is_some()).then_some(&self.todo_at) } else { (y >= notes).then_some(&self.notes_at) };
        // Najpierw lista pod kursorem, na jej końcu cały panel, a gdy ten się mieści – powiadomienia z dowolnego miejsca.
        if !list.is_some_and(|l| l.by(d)) && !self.page.by(d) && self.page.max.get() == 0.0 && y < bottom {
            self.notes_at.by(d);
        }
    }

    pub fn draw(&self, c: &Canvas, m: &Mouse, r: Rect, typing: bool) -> Result<()> {
        let (q, (notes, readable)) = (quick::state(), notes::snapshot());
        let list = self.links.as_ref().map(|l| l.list());
        let t = unsafe { GetLocalTime() };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        crate::with_app(|a| {
            let d = Data {
                q: &q, links: list.as_ref(), notes: &notes, readable, tools: &a.tools, now, uptime: unsafe { GetTickCount64() } / 1000,
                today: (t.wYear as i32, t.wMonth as u32, t.wDay as u32),
            };
            self.paint(c, m, r, typing, &d)
        })
        .unwrap_or(Ok(()))
    }

    fn paint(&self, c: &Canvas, m: &Mouse, view: Rect, typing: bool, d: &Data) -> Result<()> {
        let at = self.page.at.get().min(self.page.max.get());
        let r = Rect { top: view.top - at, bottom: view.bottom - at, ..view };
        c.mask(inset(view, -super::PAD), super::R, || self.content(c, m, r, typing, d))
    }

    fn content(&self, c: &Canvas, m: &Mouse, r: Rect, typing: bool, d: &Data) -> Result<()> {
        let (p, mo) = (&c.pal, &c.motion);
        let row = |y: f32, h: f32| rect(r.left, y, r.right - r.left, h);
        // Układ i pola klikalne są od razu docelowe; blok, który zmienił miejsce, dojeżdża na nie z poprzedniego.
        let glide = |name: &str, y: f32| mo.to((name, "y"), y - r.top, DEFAULT) - (y - r.top);
        let mut y = r.top;
        self.header(c, m, row(y, 48.0), d)?;
        y += 48.0 + GAP;
        let power = row(y, 64.0);
        for (dy, a) in mo.list(c, "zasilanie", r, &[(0, power)][..self.power as usize], 0.0)? {
            c.moved(power, 0.0, dy, a, || self.power_row(c, m, power))?;
            y += 64.0 + GAP;
        }
        let top = y;
        c.shifted_by(glide("przełączniki", y), || {
            y = self.toggles(c, m, Rect { top, ..r }, d)? + GAP;
            Ok(())
        })?;

        let levels = levels(d.q);
        if !levels.is_empty() {
            let h = levels.iter().map(|l| LEVEL_H + self.apps_h(d.q, l.level)).sum::<f32>() + 12.0;
            c.shifted_by(glide("suwaki", y), || {
                c.fill(row(y, mo.to("suwaki", h, DEFAULT)), R, p.surface_container, 1.0)?;
                let mut at = y + 6.0;
                for l in &levels {
                    let dy = mo.to((l.level, "y"), at - y, DEFAULT) - (at - y);
                    c.shifted_by(dy, || level(c, m, rect(r.left + 8.0, at, r.right - r.left - 22.0, LEVEL_H), l))?;
                    at += LEVEL_H;
                    let h = self.apps_h(d.q, l.level);
                    if h > 0.0 {
                        self.apps(c, m, rect(r.left + 8.0, at, r.right - r.left - 16.0, h), d.q)?;
                        at += h;
                    }
                }
                Ok(())
            })?;
            y += h + GAP;
        }
        if !d.q.plans.is_empty() {
            c.shifted_by(glide("plany", y), || plans(c, m, row(y, 40.0), d.q))?;
            y += 40.0 + GAP;
        }

        // Na niskim ekranie dolny blok schodzi poniżej krawędzi, a panel się przewija.
        const BLOCK: f32 = TAB_H + 40.0 + 28.0;
        // Rozwinięty kalendarz zabiera miejsce powiadomień; zostaje po nich sam nagłówek.
        const TALL_MIN: f32 = 68.0 + 56.0 + 6.0 * 58.0;
        let tall = d.tools.tall && self.tab == Tab::Calendar;
        let bottom = if tall {
            let top = y + 32.0 + GAP;
            rect(r.left, top, r.right - r.left, (r.bottom - top).max(TALL_MIN))
        } else {
            rect(r.left, (r.bottom - BLOCK).max(y + NOTES_MIN + GAP), r.right - r.left, BLOCK)
        };
        self.page.fit(bottom.bottom - r.top, r.bottom - r.top);
        self.split.set((y, bottom.top));
        c.shifted_by(glide("powiadomienia", y), || self.notes(c, m, Rect { left: r.left, top: y, right: r.right, bottom: if tall { bottom.bottom } else { bottom.top - GAP } }, d, tall))?;
        c.shifted_by(glide("dół", bottom.top), || self.bottom(c, m, bottom, typing, d))
    }

    fn bottom(&self, c: &Canvas, m: &Mouse, bottom: Rect, typing: bool, d: &Data) -> Result<()> {
        c.fill(bottom, R, c.pal.surface_container, 1.0)?;
        let inner = inset(bottom, 8.0);
        let tab = |t: Tab, g, name| (Act::Tab(t), g, name, self.tab == t);
        segments(c, m, Rect { bottom: inner.top + 40.0, ..inner }, [
            tab(Tab::Calendar, icons::CALENDAR_MONTH, tr("Kalendarz", "Calendar")), tab(Tab::Todo, icons::TASK_ALT, tr("Zadania", "Tasks")), tab(Tab::Timer, icons::TIMER, tr("Timer", "Timer")),
        ])?;
        let body = Rect { left: inner.left + 4.0, top: inner.top + 52.0, right: inner.right - 4.0, bottom: inner.bottom };
        c.motion.swap(c, "karta", self.tab as i64, body, sideways, || match self.tab {
            Tab::Calendar => c.motion.swap(c, "dzień", self.day.is_some() as i64, body, sideways, || match self.day {
                Some(day) => self.day(c, m, body, typing, d, day),
                None => self.calendar(c, m, body, d),
            }),
            Tab::Todo => self.todo(c, m, body, typing, d, None),
            Tab::Timer => timer(c, m, body, d),
        })
    }

    // -------------------------------------------------------------- góra

    fn header(&self, c: &Canvas, m: &Mouse, r: Rect, d: &Data) -> Result<()> {
        let p = &c.pal;
        let face = rect(r.left + 2.0, r.top + 2.0, 44.0, 44.0);
        match self.picture(d.q.picture.as_deref(), |path| c.bitmap_from_file(path, 96).ok()) {
            Some(b) => c.image(&b, face, 22.0, 1.0)?,
            None => {
                c.fill(face, 22.0, p.card, 1.0)?;
                c.glyph(icons::PERSON, icon_fill(26.0), face, p.on_card, 1.0)?;
            }
        }
        let text = Rect { left: face.right + 12.0, right: r.right - 92.0, ..r };
        c.text(&d.q.name, TITLE, Rect { top: r.top + 4.0, bottom: r.top + 25.0, ..text }, p.on_surface, 1.0, LEFT)?;
        c.text(&trf!("Włączony od {}", "On for {}", span(d.uptime)), SMALL, Rect { top: r.top + 25.0, bottom: r.top + 43.0, ..text }, p.on_surface_variant, 1.0, LEFT)?;
        icon_button(c, m, Act::Settings, icons::SETTINGS, rect(r.right - 84.0, r.top + 4.0, 40.0, 40.0), None, p.on_surface)?;
        let k = c.motion.flag("zasilanie", self.power).1;
        let (bg, on) = (mix(p.bright, p.card, k), mix(p.on_bright, p.on_card, k));
        icon_button(c, m, Act::Power, icons::POWER_SETTINGS_NEW, rect(r.right - 40.0, r.top + 4.0, 40.0, 40.0), Some(bg), on)
    }

    /// Bitmapa z podręcznej pamięci panelu; nieudane wczytanie też jest zapamiętane.
    fn picture(&self, name: Option<&str>, load: impl FnOnce(&str) -> Option<ID2D1Bitmap>) -> Option<ID2D1Bitmap> {
        let name = name?;
        self.pictures.borrow_mut().entry(name.to_string()).or_insert_with(|| load(name)).clone()
    }

    fn power_row(&self, c: &Canvas, m: &Mouse, r: Rect) -> Result<()> {
        let items = [(icons::LOCK, tr("Zablokuj", "Lock")), (icons::BEDTIME, tr("Uśpij", "Sleep")), (icons::RESTART_ALT, tr("Restart", "Restart")), (icons::POWER_SETTINGS_NEW, tr("Wyłącz", "Shut down"))];
        for (cell, (i, (g, name))) in cells(r, 4).zip(items.into_iter().enumerate()) {
            let (a, p, armed) = (Act::PowerDo(i as u8), &c.pal, self.armed == Some(i as u8));
            m.hits.push(a, cell);
            let k = c.motion.flag((a, "pewno"), armed).1;
            let (bg, fg) = (mix(p.card, p.bright, k), mix(p.on_card, p.on_bright, k));
            c.fill(cell, R, bg, 1.0)?;
            c.state(cell, R, fg, m.heat(c, a), 1.0)?;
            c.glyph(g, icon_fill(24.0), Rect { top: cell.top + 8.0, bottom: cell.top + 36.0, ..cell }, fg, 1.0)?;
            c.text(if armed { tr("Na pewno?", "Sure?") } else { name }, LABEL, Rect { top: cell.top + 38.0, bottom: cell.top + 56.0, ..cell }, fg, 1.0, MID)?;
        }
        Ok(())
    }

    /// Cztery szerokie kafelki ze stanem, lista rozwinięta pod jednym z nich i pięć małych z podpisem. Zwraca dolną krawędź.
    fn toggles(&self, c: &Canvas, m: &Mouse, r: Rect, d: &Data) -> Result<f32> {
        let (q, p) = (d.q, &c.pal);
        let onoff = |v: Option<bool>| if v == Some(true) { tr("Włączone", "On") } else { tr("Wyłączone", "Off") }.to_string();
        let wifi = match (q.wifi, &q.ssid) {
            (Some(true), Some(s)) => s.clone(),
            (Some(true), None) => tr("Bez połączenia", "Not connected").into(),
            _ => tr("Wyłączone", "Off").into(),
        };
        let bt = match (q.bluetooth, &q.devices[..]) {
            (Some(true), []) => tr("Włączony", "On").into(),
            (Some(true), [one]) => one.clone(),
            (Some(true), many) => trf!("Urządzenia: {}", "Devices: {}", many.len()),
            _ => tr("Wyłączony", "Off").into(),
        };
        let wide = [
            (Switch::Wifi, if q.wifi == Some(true) { icons::WIFI } else { icons::WIFI_OFF }, "Wi-Fi", wifi),
            (Switch::Bluetooth, if q.bluetooth == Some(true) { icons::BLUETOOTH } else { icons::BLUETOOTH_DISABLED }, "Bluetooth", bt),
            (Switch::Dnd, icons::DO_NOT_DISTURB_ON, tr("Nie przeszkadzać", "Do not disturb"), onoff(q.dnd)),
            (Switch::Night, icons::NIGHTLIGHT, tr("Światło nocne", "Night light"), onoff(q.night)),
        ];
        let mut y = r.top;
        // Bez radia albo nieznany stan: kafelka nie ma, zamiast udawać wyłączony.
        let shown: Vec<_> = wide.into_iter().filter(|w| q.on(w.0).is_some()).collect();
        self.links_span.set((0.0, 0.0));
        let glide = |i: usize, y: f32| c.motion.to(("rząd", i), y - r.top, DEFAULT) - (y - r.top);
        for (i, pair) in shown.chunks(2).enumerate() {
            c.shifted_by(glide(i, y), || self.tiles(c, m, rect(r.left, y, r.right - r.left, TILE_H), pair, q))?;
            y += TILE_H + GAP;
            let open = self.drawer.filter(|d| pair.iter().any(|w| w.0 == *d));
            y += self.links(c, m, Rect { top: y, ..r }, (i, open), d)?;
        }
        let small = [
            (Switch::Dark, icons::DARK_MODE, tr("Ciemny", "Dark")), (Switch::Awake, icons::COFFEE, tr("Nie usypiaj", "Stay awake")), (Switch::Icons, icons::DESKTOP_WINDOWS, tr("Ikony", "Icons")),
            (Switch::AutoHide, icons::DOCK_TO_BOTTOM, tr("Ukryj pasek", "Hide taskbar")), (Switch::Glass, icons::BLUR_ON, tr("Szkło", "Glass")),
        ];
        let small: Vec<_> = small.into_iter().filter(|s| q.on(s.0).is_some()).collect();
        c.shifted_by(glide(9, y), || {
            for (cell, (s, g, name)) in cells(rect(r.left, y, r.right - r.left, 60.0), small.len()).zip(small) {
                let (a, on) = (Act::Switch(s), q.on(s) == Some(true));
                m.hits.push(a, cell);
                let (heat, (shape, k)) = (m.heat(c, a), c.motion.flag((a, "włączony"), on));
                let tile = Rect { bottom: cell.top + 40.0, ..cell };
                let rad = lerp(lerp(20.0, 14.0, shape), 10.0, heat.1);
                let (bg, fg) = (mix(p.surface_container_high, p.card, k), mix(p.on_surface_variant, p.on_card, k));
                c.fill(tile, rad, bg, 1.0)?;
                c.state(tile, rad, fg, heat, 1.0)?;
                c.glyph(g, if on { icon_fill(22.0) } else { icon(22.0) }, tile, fg, 1.0)?;
                c.text(name, SMALL, Rect { top: tile.bottom + 2.0, ..cell }, if on { p.on_surface } else { p.on_surface_variant }, 1.0, MID)?;
            }
            Ok(())
        })?;
        Ok(y + 60.0)
    }

    /// Rząd szerokich kafelków.
    fn tiles(&self, c: &Canvas, m: &Mouse, r: Rect, pair: &[(Switch, &str, &str, String)], q: &quick::State) -> Result<()> {
        let p = &c.pal;
        for (cell, (s, g, name, state)) in cells(r, 2).zip(pair) {
            let (a, on) = (Act::Switch(*s), q.on(*s) == Some(true));
            // Strzałka to osobne pole na całą wysokość kafelka, dodane pierwsze, żeby wygrało trafienie.
            let arrow = matches!(s, Switch::Wifi | Switch::Bluetooth).then_some(Act::Drawer(*s));
            if let Some(open) = arrow {
                m.hits.push(open, Rect { left: cell.right - ARROW_W, ..cell });
            }
            m.hits.push(a, cell);
            let (heat, (shape, k)) = (m.heat(c, a), c.motion.flag((a, "włączony"), on));
            // Kształt też mówi o stanie: wyłączony to pigułka, włączony zaokrąglony prostokąt.
            let rad = lerp(lerp(TILE_H / 2.0, 18.0, shape), 14.0, heat.1);
            let (bg, fg, dim) = (mix(p.surface_container_high, p.card, k), mix(p.on_surface, p.on_card, k), mix(p.on_surface_variant, p.on_card_variant, k));
            c.fill(cell, rad, bg, 1.0)?;
            c.state(cell, rad, fg, heat, 1.0)?;
            let badge = rect(cell.left + 8.0, cell.top + 8.0, 40.0, 40.0);
            let (bb, bf) = (mix(p.surface_container_highest, p.bright, k), mix(p.on_surface_variant, p.on_bright, k));
            c.fill(badge, rad - 6.0, bb, 1.0)?;
            c.glyph(g, if on { icon_fill(22.0) } else { icon(22.0) }, badge, bf, 1.0)?;
            let text = Rect { left: badge.right + 10.0, right: cell.right - if arrow.is_some() { ARROW_W } else { 12.0 }, ..cell };
            c.text(name, STRONG, Rect { top: cell.top + 9.0, bottom: cell.top + 28.0, ..text }, fg, 1.0, LEFT)?;
            c.text(state, SMALL, Rect { top: cell.top + 28.0, bottom: cell.top + 46.0, ..text }, dim, 1.0, LEFT)?;
            if let Some(open) = arrow {
                let (heat, turned) = (m.heat(c, open), c.motion.flag((open, "rozwinięta"), self.drawer == Some(*s)));
                let b = rect(cell.right - 36.0, cell.top + 8.0, 28.0, 40.0);
                let (bb, bf) = (mix(bb, p.bright, turned.1), mix(bf, p.on_bright, turned.1));
                let rad = lerp(14.0, 10.0, turned.0.max(heat.1));
                c.fill(b, rad, bb, 1.0)?;
                c.state(b, rad, bf, heat, 1.0)?;
                c.glyph(icons::EXPAND_MORE, icon(20.0), b, bf, 1.0 - turned.1)?;
                c.glyph(icons::EXPAND_LESS, icon(20.0), b, bf, turned.1)?;
            }
        }
        Ok(())
    }

    // -------------------------------------------------------------- programy z dźwiękiem

    fn open_app<'a>(&self, q: &'a quick::State) -> Option<&'a sound::App> {
        q.apps.iter().find(|a| Some(a.id) == self.app)
    }

    /// Wysokość programów pod suwakiem `l`: są tylko pod głośnością.
    fn apps_h(&self, q: &quick::State, l: Level) -> f32 {
        if l != Level::Volume || q.apps.is_empty() {
            return 0.0;
        }
        q.apps.len().div_ceil(APPS_IN_ROW) as f32 * (APP_H + 4.0) + if self.open_app(q).is_some() { LEVEL_H } else { 4.0 }
    }

    /// Rzędy ikon, a pod nimi suwak wybranego programu.
    fn apps(&self, c: &Canvas, m: &Mouse, r: Rect, q: &quick::State) -> Result<()> {
        let p = &c.pal;
        let mut y = r.top;
        for line in q.apps.chunks(APPS_IN_ROW) {
            for (cell, app) in cells(rect(r.left, y, r.right - r.left, APP_H), APPS_IN_ROW).zip(line) {
                let (a, on) = (Act::App(app.id), self.app == Some(app.id));
                m.hits.push(a, cell);
                let (heat, (shape, k)) = (m.heat(c, a), c.motion.flag((a, "rozwinięty"), on));
                let rad = lerp(lerp(20.0, 14.0, shape), 10.0, heat.1);
                let (bg, fg) = (mix(p.surface_container_high, p.card, k), mix(p.on_surface, p.on_card, k));
                c.fill(cell, rad, bg, 1.0)?;
                c.state(cell, rad, fg, heat, 1.0)?;
                let dim = if app.muted { 0.35 } else { 1.0 };
                match self.picture(Some(&app.key), |_| app.icon.as_ref().and_then(|i| c.bitmap(i.w, i.h, &i.pixels).ok())) {
                    Some(b) => c.image(&b, center(cell, 24.0), 4.0, dim)?,
                    None => c.text(initial(&app.name), TITLE, cell, fg, dim, MID)?,
                }
            }
            y += APP_H + 4.0;
        }
        let (open, at) = (self.open_app(q), rect(r.left, y, r.right - r.left - 6.0, LEVEL_H));
        let shown: Vec<_> = open.iter().map(|a| (a.id as u64, at)).collect();
        // Suwak programu odsłania się dokładnie o tyle, o ile zjechał następny, więc nigdy na siebie nie nachodzą.
        let room = c.motion.to("miejsce na program", if open.is_some() { LEVEL_H } else { 4.0 }, DEFAULT);
        c.clip(Rect { bottom: y + room, ..at }, || {
            for (a, (_, seen)) in open.iter().zip(c.motion.list(c, "program", at, &shown, 0.0)?) {
                let row = LevelRow { level: Level::App(a.id), icon: status::volume_icon(a.v, a.muted), name: a.name.clone(), v: a.v, muted: a.muted };
                c.fade(at, seen, || level(c, m, at, &row))?;
            }
            Ok(())
        })
    }

    // -------------------------------------------------------------- powiadomienia

    fn notes(&self, c: &Canvas, m: &Mouse, r: Rect, d: &Data, folded: bool) -> Result<()> {
        let p = &c.pal;
        let head = Rect { left: r.left + 6.0, bottom: r.top + 32.0, ..r };
        c.text(tr("Powiadomienia", "Notifications"), STRONG, head, p.on_surface, 1.0, LEFT)?;
        if !d.notes.is_empty() {
            let n = d.notes.len().to_string();
            let at = head.left + c.width(tr("Powiadomienia", "Notifications"), STRONG)? + 8.0;
            let pill = rect(at, r.top + 6.0, c.width(&n, LABEL)?.max(8.0) + 12.0, 20.0);
            c.fill(pill, 10.0, p.bright, 1.0)?;
            c.text(&n, LABEL, pill, p.on_bright, 1.0, MID)?;
            let clear = rect(r.right - 100.0, r.top, 100.0, 32.0);
            m.hits.push(Act::NotesClear, clear);
            c.state(clear, 16.0, p.on_surface, m.heat(c, Act::NotesClear), 1.0)?;
            c.glyph(icons::CLEAR_ALL, icon(18.0), rect(clear.left + 10.0, clear.top, 18.0, 32.0), p.on_surface_variant, 1.0)?;
            c.text(tr("Wyczyść", "Clear"), LABEL, Rect { left: clear.left + 34.0, ..clear }, p.on_surface_variant, 1.0, LEFT)?;
        }
        let list = Rect { top: r.top + 36.0, ..r };
        if folded {
            return c.motion.ghosts(c, "powiadomienia", list, vec![]);
        }
        if d.notes.is_empty() {
            c.motion.ghosts(c, "powiadomienia", list, vec![])?;
            let a = c.motion.from("nic nowego", 0.0, 1.0, FX);
            let (g, s) = if d.readable { (icons::NOTIFICATIONS, tr("Nic nowego", "Nothing new")) } else { (icons::NOTIFICATIONS_OFF, tr("Windows blokuje odczyt powiadomień – kliknij, żeby zezwolić", "Windows blocks access to notifications – click to allow")) };
            let mid = (list.top + list.bottom) / 2.0;
            let badge = rect((r.left + r.right) / 2.0 - 28.0, mid - 42.0, 56.0, 56.0);
            c.cookie(badge.left + 28.0, badge.top + 28.0, 28.0, 9, 0.0, p.surface_container_high, a)?;
            c.glyph(g, icon(28.0), badge, p.on_surface_variant, a)?;
            c.text(s, SMALL, Rect { top: mid + 18.0, bottom: mid + 38.0, ..list }, p.on_surface_variant, a, MID)?;
            if !d.readable {
                m.hits.push(Act::NotesAllow, list);
            }
            return Ok(());
        }
        let w = r.right - r.left - TEXT_L - 14.0;
        let cards = d.notes.iter().map(|n| {
            let body = if n.body.is_empty() { None } else { Some(c.para(n.body.trim(), SMALL, w, 3)?) };
            let h = 10.0 + 16.0 + 20.0 + body.as_ref().map_or(0.0, |b| b.h + 2.0) + 10.0;
            Ok((n, body, h))
        }).collect::<Result<Vec<_>>>()?;
        let total = cards.iter().map(|x| x.2 + 4.0).sum::<f32>() - 4.0;
        let at = self.notes_at.fit(total, list.bottom - list.top);
        let mut y = list.top - at;
        let places: Vec<_> = cards.iter().map(|(n, _, h)| {
            y += h + 4.0;
            (n.id as u64, rect(r.left, y - h - 4.0, r.right - r.left, *h))
        }).collect();
        c.mask(list, 16.0, || {
            let shown = c.motion.list(c, "powiadomienia", list, &places, at)?;
            for (((n, body, _), (_, card)), (dy, a)) in cards.iter().zip(places).zip(shown) {
                if card.bottom + dy.max(0.0) < list.top || card.top + dy.min(0.0) > list.bottom {
                    continue;
                }
                c.moved(card, 0.0, dy, a, || self.note(c, m, card, list, n, body.as_ref(), d.now))?;
            }
            Ok(())
        })?;
        self.notes_at.bar(c, Rect { right: list.right + 6.0, ..list })
    }

    #[allow(clippy::too_many_arguments)]
    fn note(&self, c: &Canvas, m: &Mouse, card: Rect, list: Rect, n: &Note, body: Option<&Para>, now: i64) -> Result<()> {
        let p = &c.pal;
        let (open, close) = (Act::Note(n.id), Act::NoteClose(n.id));
        let hot = m.hover == Some(open) || m.hover == Some(close);
        let heat = m.row(c, open, hot);
        c.fill(card, 16.0, p.surface_container, 1.0)?;
        c.state(card, 16.0, p.on_surface, heat, 1.0)?;
        self.note_icon(c, rect(card.left + 10.0, card.top + 12.0, 36.0, 36.0), n)?;
        let text = Rect { left: card.left + TEXT_L, right: card.right - 14.0, ..card };
        let top = Rect { top: card.top + 9.0, bottom: card.top + 25.0, ..text };
        c.text(&n.app, SMALL, Rect { right: top.right - 70.0, ..top }, p.on_surface_variant, 1.0, LEFT)?;
        let x = rect(card.right - 34.0, card.top + 4.0, 28.0, 28.0);
        if hot {
            push_visible(m, close, x, list); // przed kartą, żeby wygrał trafienie
        }
        c.state(x, 14.0, p.on_surface, m.heat(c, close), heat.0)?;
        c.glyph(icons::CLOSE, icon(18.0), x, p.on_surface_variant, heat.0)?;
        c.text(&ago(now - n.time), SMALL, top, p.on_surface_variant, 1.0 - heat.0, RIGHT)?;
        push_visible(m, open, card, list);
        c.text(&n.title, STRONG, Rect { top: card.top + 25.0, bottom: card.top + 45.0, ..text }, p.on_surface, 1.0, LEFT)?;
        if let Some(b) = body {
            c.draw_para(b, text.left, card.top + 46.0, p.on_surface_variant, 1.0)?;
        }
        Ok(())
    }

    /// Obrazek z powiadomienia (awatar, okładka), ikona programu albo pierwsza litera nazwy.
    fn note_icon(&self, c: &Canvas, r: Rect, n: &Note) -> Result<()> {
        let load = |name: &str| notes::image(name).and_then(|i| c.bitmap(i.w, i.h, &i.pixels).ok());
        if let Some(b) = self.picture(n.picture.as_deref(), load) {
            return c.image(&b, r, 18.0, 1.0);
        }
        c.fill(r, 18.0, c.pal.surface_container_highest, 1.0)?;
        match self.picture(Some(&n.icon), load) {
            Some(b) => c.image(&b, center(r, 22.0), 4.0, 1.0),
            None => c.text(initial(&n.app), TITLE, r, c.pal.on_surface, 1.0, MID),
        }
    }

    /// Obrazki, które doszły po poprzedniej klatce, trzeba spróbować wczytać jeszcze raz.
    pub fn forget_missing(&self) {
        self.pictures.borrow_mut().retain(|_, b| b.is_some());
    }

    // -------------------------------------------------------------- dół

    fn calendar(&self, c: &Canvas, m: &Mouse, r: Rect, d: &Data) -> Result<()> {
        let p = &c.pal;
        let (y, mo) = calendar::shift((d.today.0, d.today.1), self.month);
        let name = format!("{} {y}", calendar::month_name(mo));
        let title = rect(r.left, r.top, c.width(&name, TITLE)? + 20.0, 32.0);
        m.hits.push(Act::Month(0), title); // klik w nazwę wraca do bieżącego miesiąca
        if self.month != 0 {
            c.state(title, 16.0, p.on_surface, m.heat(c, Act::Month(0)), 1.0)?;
        }
        c.text(&name, TITLE, Rect { left: r.left + 10.0, ..title }, p.on_surface, 1.0, LEFT)?;
        icon_button(c, m, Act::Month(-1), icons::CHEVRON_LEFT, rect(r.right - 68.0, r.top, 32.0, 32.0), None, p.on_surface)?;
        icon_button(c, m, Act::Month(1), icons::CHEVRON_RIGHT, rect(r.right - 32.0, r.top, 32.0, 32.0), None, p.on_surface)?;
        let tall = d.tools.tall;
        icon_button(c, m, Act::CalendarTall, if tall { icons::EXPAND_MORE } else { icons::EXPAND_LESS }, rect(r.right - 104.0, r.top, 32.0, 32.0), None, p.on_surface)?;
        let grid = Rect { top: r.top + 34.0, ..r };
        c.motion.swap(c, "miesiąc", self.month as i64, grid, sideways, || {
            if tall {
                calendar::tall(c, grid, (y, mo), d.today, d.tools)?;
                for (day, cell) in calendar::tall_days(grid, (y, mo)) {
                    let a = Act::Day(Some(day));
                    m.hits.push(a, cell);
                    c.state(cell, 8.0, p.on_surface, m.heat(c, a), 1.0)?;
                }
                return Ok(());
            }
            for (day, cell) in calendar::days(grid, (y, mo)) {
                let a = Act::Day(Some(day));
                m.hits.push(a, cell);
                c.state(calendar::round(cell), 16.0, p.on_surface, m.heat(c, a), 1.0)?;
            }
            calendar::grid(c, grid, (y, mo), d.today, &d.tools.marks(), (p.on_surface, p.on_surface_variant))
        })
    }

    /// Zadania jednego dnia, otwarte kliknięciem w kalendarzu.
    fn day(&self, c: &Canvas, m: &Mouse, r: Rect, typing: bool, d: &Data, day: calendar::Day) -> Result<()> {
        icon_button(c, m, Act::Day(None), icons::ARROW_BACK, rect(r.left, r.top, 32.0, 32.0), None, c.pal.on_surface)?;
        c.text(&calendar::names(day).1, TITLE, Rect { left: r.left + 40.0, bottom: r.top + 32.0, ..r }, c.pal.on_surface, 1.0, LEFT)?;
        self.todo(c, m, Rect { top: r.top + 38.0, ..r }, typing, d, Some(day))
    }

    /// Wszystkie zadania albo tylko te z dnia `day`.
    fn todo(&self, c: &Canvas, m: &Mouse, r: Rect, typing: bool, d: &Data, day: Option<calendar::Day>) -> Result<()> {
        let p = &c.pal;
        // Numer z całej listy, bo po nim trafia kliknięcie.
        let list: Vec<_> = d.tools.todo.iter().enumerate().filter(|(_, t)| day.is_none() || t.day == day).collect();
        let key = if day.is_some() { "zadania dnia" } else { "zadania" };
        let input = Rect { top: r.bottom - (2.0 * FIELD_PAD + 20.0), ..r };
        draw_field(c, m, Act::Input, &self.field, input, tr("Dodaj zadanie i wciśnij Enter", "Add a task and press Enter"), typing)?;
        let area = Rect { bottom: input.top - 8.0, ..r };
        if list.is_empty() {
            c.motion.ghosts(c, key, area, vec![])?;
            return c.text(tr("Brak zadań", "No tasks"), BODY, area, p.on_surface_variant, c.motion.from((key, "brak"), 0.0, 1.0, FX), MID);
        }
        // Długie zadanie zajmuje do trzech linijek; miejsce na krzyżyk jest zawsze, żeby tekst nie przeskakiwał.
        let rows = list.iter().map(|(_, t)| c.para(&if day.is_some() { t.text.clone() } else { t.dated(d.today) }, BODY, r.right - r.left - 40.0 - 38.0, 3)).collect::<Result<Vec<_>>>()?;
        let at = self.todo_at.fit(rows.iter().map(|p| p.h + TODO_H - 20.0).sum(), area.bottom - area.top);
        let mut y = area.top - at;
        // Zadania nie mają numerów: wyróżnia je treść, a powtórzone także kolejność.
        let ids = crate::motion::ids(list.iter().map(|(_, t)| &t.text));
        let places: Vec<_> = ids.into_iter().zip(&rows).map(|(id, para)| {
            let line = rect(r.left, y, r.right - r.left, para.h + TODO_H - 20.0);
            y = line.bottom;
            (id, line)
        }).collect();
        c.clip(area, || {
            let shown = c.motion.list(c, key, area, &places, at)?;
            for ((((i, t), para), (id, line)), (dy, a)) in list.into_iter().zip(&rows).zip(places).zip(shown) {
                if line.bottom + dy.max(0.0) < area.top || line.top + dy.min(0.0) > area.bottom {
                    continue;
                }
                c.moved(line, 0.0, dy, a, || {
                    let (check, remove) = (Act::TodoCheck(i as u16), Act::TodoRemove(i as u16));
                    let hot = m.hover == Some(check) || m.hover == Some(remove);
                    let heat = m.row(c, check, hot);
                    if dy != 0.0 {
                        c.fill(line, 0.0, p.surface_container, 1.0)?; // jadący wiersz zasłania gasnący, zamiast mieszać napisy
                    }
                    c.state(line, 12.0, p.on_surface, heat, 1.0)?;
                    let x = rect(line.right - 34.0, line.top + 3.0, 30.0, 30.0);
                    if hot {
                        push_visible(m, remove, x, area);
                    }
                    c.state(x, 15.0, p.on_surface, m.heat(c, remove), heat.0)?;
                    c.glyph(icons::CLOSE, icon(18.0), x, p.on_surface_variant, heat.0)?;
                    push_visible(m, check, line, area);
                    let tick = rect(line.left + 8.0, line.top, 22.0, TODO_H);
                    let done = c.motion.flag((id, "zrobione"), t.done).1;
                    c.glyph(icons::RADIO_BUTTON_UNCHECKED, icon(22.0), tick, p.on_surface_variant, 1.0 - done)?;
                    c.glyph(icons::CHECK_CIRCLE, icon_fill(22.0), tick, p.bright_surface, done)?;
                    if t.done {
                        para.strike()?;
                    }
                    c.draw_para(para, line.left + 40.0, line.top + (TODO_H - 20.0) / 2.0, mix(p.on_surface, p.on_surface_variant, done), 1.0)
                })?;
            }
            Ok(())
        })?;
        self.todo_at.bar(c, area)
    }
}

/// Dalsza karta albo miesiąc dosuwa się z prawej, wcześniejsza z lewej.
fn sideways(forward: bool) -> (f32, f32) {
    (if forward { 12.0 } else { -12.0 }, 0.0)
}

/// Pierwsza litera nazwy, gdy program nie ma ikony.
fn initial(name: &str) -> &str {
    &name[..name.chars().next().map_or(0, char::len_utf8)]
}

fn timer(c: &Canvas, m: &Mouse, r: Rect, d: &Data) -> Result<()> {
    let (p, t) = (&c.pal, &d.tools.timer);
    let running = t.ends.is_some();
    let (cx, cy, rad) = (r.left + 100.0, (r.top + r.bottom) / 2.0, 84.0);
    let total = if t.on_break { t.pause } else { t.focus }.as_secs_f32();
    c.arc(cx, cy, rad, 1.0, 10.0, p.surface_container_highest, 1.0)?;
    c.arc(cx, cy, rad, t.remaining().as_secs_f32() / total, 10.0, p.bright_surface, 1.0)?;
    c.text(&t.label(), BIG, rect(cx - 80.0, cy - 28.0, 160.0, 40.0), p.on_surface, 1.0, MID)?;
    c.text(if t.on_break { tr("Przerwa", "Break") } else { tr("Skupienie", "Focus") }, SMALL, rect(cx - 80.0, cy + 12.0, 160.0, 18.0), p.on_surface_variant, 1.0, MID)?;

    let col = Rect { left: r.left + 212.0, ..r };
    let mins = |d: std::time::Duration| d.as_secs() / 60;
    for (i, (on_break, g, name)) in [
        (false, icons::HOURGLASS_TOP, trf!("Skupienie {} min", "Focus {} min", mins(t.focus))), (true, icons::COFFEE, trf!("Przerwa {} min", "Break {} min", mins(t.pause))),
    ].into_iter().enumerate() {
        let (a, on) = (Act::TimerBreak(on_break), t.on_break == on_break);
        let b = rect(col.left, r.top + 18.0 + i as f32 * 44.0, col.right - col.left, 40.0);
        m.hits.push(a, b);
        let (shape, k) = c.motion.flag((a, "wybrany"), on);
        let (bg, fg, rad) = (mix(p.surface_container_high, p.card, k), mix(p.on_surface_variant, p.on_card, k), lerp(12.0, 20.0, shape));
        c.fill(b, rad, bg, 1.0)?;
        c.state(b, rad, fg, m.heat(c, a), 1.0)?;
        c.glyph(g, icon(18.0), rect(b.left + 10.0, b.top, 18.0, 40.0), fg, 1.0)?;
        c.text(&name, LABEL, Rect { left: b.left + 34.0, ..b }, fg, 1.0, LEFT)?;
    }
    let go = rect(col.left, r.bottom - 74.0, col.right - col.left - 56.0, 48.0);
    m.hits.push(Act::TimerGo, go);
    let heat = m.heat(c, Act::TimerGo);
    let rad = lerp(24.0, 14.0, c.motion.flag("odlicza", running).0.max(heat.1));
    c.fill(go, rad, p.bright, 1.0)?;
    c.state(go, rad, p.on_bright, heat, 1.0)?;
    let name = if running { tr("Pauza", "Pause") } else { tr("Start", "Start") };
    let x = (go.left + go.right - 28.0 - c.width(name, STRONG)?) / 2.0;
    c.glyph(if running { icons::PAUSE } else { icons::PLAY_ARROW }, icon_fill(22.0), rect(x, go.top, 22.0, 48.0), p.on_bright, 1.0)?;
    c.text(name, STRONG, Rect { left: x + 28.0, ..go }, p.on_bright, 1.0, LEFT)?;
    icon_button(c, m, Act::TimerReset, icons::REFRESH, rect(go.right + 8.0, go.top, 48.0, 48.0), Some(p.surface_container_high), p.on_surface)
}

/// Pole klikalne przycięte do widocznej części listy.
fn push_visible(m: &Mouse, a: Act, r: Rect, view: Rect) {
    m.hits.push(a, Rect { top: r.top.max(view.top), bottom: r.bottom.min(view.bottom), ..r });
}

/// `n` równych pól w rzędzie z odstępem `GAP` (mniejszym przy małych kafelkach).
fn cells(r: Rect, n: usize) -> impl Iterator<Item = Rect> {
    let gap = if n > 4 { 4.0 } else { GAP };
    let w = (r.right - r.left - gap * (n - 1) as f32) / n as f32;
    (0..n).map(move |i| rect(r.left + i as f32 * (w + gap), r.top, w, r.bottom - r.top))
}

// ------------------------------------------------------------------ suwaki i plan zasilania

struct LevelRow {
    level: Level,
    icon: &'static str,
    name: String,
    v: f32,
    muted: bool,
}

fn levels(q: &quick::State) -> Vec<LevelRow> {
    let mut out = Vec::new();
    if let Some((v, muted)) = q.volume {
        out.push(LevelRow { level: Level::Volume, icon: status::volume_icon(v, muted), name: tr("Głośność", "Volume").into(), v, muted });
    }
    if let Some((v, muted)) = q.mic {
        out.push(LevelRow { level: Level::Mic, icon: if muted { icons::MIC_OFF } else { icons::MIC }, name: tr("Mikrofon", "Microphone").into(), v, muted });
    }
    for (i, s) in q.screens.iter().enumerate() {
        let name = if q.screens.len() > 1 { trf!("Jasność · {}", "Brightness · {}", s.name) } else { tr("Jasność", "Brightness").into() };
        out.push(LevelRow { level: Level::Screen(i as u8), icon: icons::LIGHT_MODE, name, v: s.level, muted: false });
    }
    if let Some(v) = q.warmth.filter(|_| q.night == Some(true)) {
        out.push(LevelRow { level: Level::Night, icon: icons::NIGHTLIGHT, name: tr("Siła światła nocnego", "Night light strength").into(), v, muted: false });
    }
    out
}

fn level(c: &Canvas, m: &Mouse, r: Rect, l: &LevelRow) -> Result<()> {
    let p = &c.pal;
    let mute = rect(r.left, r.top + 6.0, 36.0, 36.0);
    if matches!(l.level, Level::Screen(_) | Level::Night) {
        c.glyph(l.icon, icon(20.0), mute, p.on_surface_variant, 1.0)?;
    } else {
        icon_button(c, m, Act::Mute(l.level), l.icon, mute, None, if l.muted { p.on_surface_variant } else { p.on_surface })?;
    }
    let bar = rect(mute.right + 8.0, r.top + 25.0, r.right - mute.right - 8.0, 12.0);
    let label = Rect { top: r.top + 1.0, bottom: r.top + 18.0, ..bar };
    c.text(&l.name, SMALL, Rect { right: label.right - 80.0, ..label }, p.on_surface_variant, 1.0, LEFT)?;
    let value = if l.muted { tr("Wyciszony", "Muted").into() } else { format!("{:.0}%", l.v * 100.0) };
    c.text(&value, LABEL, label, p.on_surface, 1.0, RIGHT)?;
    let a = Act::Level(l.level);
    m.hits.push(a, Rect { top: bar.top - 8.0, bottom: bar.bottom + 8.0, ..bar });
    let ((v, held), muted) = (m.slider(c, a, l.v), c.motion.flag((a, "wyciszony"), l.muted).1);
    c.slider(bar, v, mix(p.bright_surface, p.outline, muted), p.surface_container_highest, held, 1.0)
}

/// Plany zasilania: wybrany z nazwą, pozostałe jako same ikony od cichego do najszybszego.
fn plans(c: &Canvas, m: &Mouse, r: Rect, q: &quick::State) -> Result<()> {
    const GAP: f32 = 4.0;
    let p = &c.pal;
    // Najechany plan też się rozwija, żeby było wiadomo, co się włączy.
    let named = |i: usize| q.plans[i].id == q.active || m.hover == Some(Act::Plan(i as u8));
    let n = q.plans.len() as f32;
    // Długie nazwy są ucinane, żeby każdej ikonie zostało 36 DIP.
    let shown = (0..q.plans.len()).filter(|&i| named(i)).count().max(1) as f32;
    let most = ((r.right - r.left - GAP * (n - 1.0) - 36.0 * n) / shown).max(0.0);
    let mut names = Vec::new();
    for (i, plan) in q.plans.iter().enumerate() {
        names.push(if named(i) { (c.width(crate::system::plan_label(&plan.name), STRONG)? + 6.0).min(most) } else { 0.0 });
    }
    let cells = |names: &[f32]| {
        let base = (r.right - r.left - GAP * (n - 1.0) - names.iter().sum::<f32>()) / n;
        let mut x = r.left;
        names.iter().map(|w| {
            x += base + w + GAP;
            rect(x - base - w - GAP, r.top, base + w, r.bottom - r.top)
        }).collect::<Vec<_>>()
    };
    for (i, b) in cells(&names).into_iter().enumerate() {
        m.hits.push(Act::Plan(i as u8), b);
    }
    let full = names.clone();
    for (i, w) in names.iter_mut().enumerate() {
        *w = c.motion.to((Act::Plan(i as u8), "nazwa"), *w, DEFAULT).max(0.0);
    }
    for ((i, plan), b) in q.plans.iter().enumerate().zip(cells(&names)) {
        let (a, on) = (Act::Plan(i as u8), plan.id == q.active);
        let (heat, (shape, k)) = (m.heat(c, a), c.motion.flag((a, "wybrany"), on));
        let (bg, fg) = (mix(p.surface_container_high, p.card, k), mix(p.on_surface_variant, p.on_card, k));
        let rad = lerp(lerp(12.0, 20.0, shape), 8.0, heat.1);
        c.fill(b, rad, bg, 1.0)?;
        c.state(b, rad, fg, heat, 1.0)?;
        let g = match plan.name.as_str() {
            "Cichy" => icons::BEDTIME,
            "Oszczędny" => icons::ECO,
            "Balans" => icons::BALANCE,
            "Wydajny" => icons::BOLT,
            "Maksymalny" => icons::ROCKET_LAUNCH,
            _ => icons::TUNE,
        };
        let left = (b.left + b.right - 20.0 - names[i]) / 2.0;
        c.glyph(g, if on { icon_fill(20.0) } else { icon(20.0) }, rect(left, r.top, 20.0, r.bottom - r.top), fg, 1.0)?;
        if names[i] > 6.0 {
            // W ruchu nazwa jest odsłaniana, a nie skracana wielokropkiem.
            let name = Rect { left: left + 26.0, right: left + 21.0 + names[i], ..b };
            let a = if full[i] > 0.0 { names[i] / full[i] } else { names[i] / 40.0 };
            c.clip(name, || c.text(crate::system::plan_label(&plan.name), STRONG, Rect { right: if names[i] == full[i] { name.right } else { name.left + 200.0 }, ..name }, fg, a.min(1.0), LEFT))?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ czas słownie

/// „2 dni 3 godz.”, „3 godz. 12 min”, „12 min”.
fn span(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, _) => trf!("{h} godz. {m} min", "{h} h {m} min"),
        (1, _) => trf!("1 dnia {h} godz.", "1 day {h} h"),
        _ => trf!("{d} dni {h} godz.", "{d} days {h} h"),
    }
}

/// Wiek powiadomienia.
fn ago(secs: i64) -> String {
    match secs {
        ..60 => tr("teraz", "now").into(),
        60..3600 => format!("{} min", secs / 60),
        3600..86400 => trf!("{} godz.", "{} h", secs / 3600),
        86400..172800 => tr("wczoraj", "yesterday").into(),
        _ => trf!("{} dni", "{} days", secs / 86400),
    }
}

// ------------------------------------------------------------------ kliknięcia

/// Co sekundę przy otwartym panelu: odliczanie i głośność zmieniona gdzie indziej; co trzecią także przełączniki.
pub fn tick() {
    let poll = with(|s| {
        s.view.ticks += 1;
        (s.view.ticks % 3 == 0 && !matches!(s.mouse.pressed, Some(Act::Level(_)))).then_some(s.hwnd)
    });
    if let Some(Some(hwnd)) = poll { quick::poll(hwnd) } else { quick::read_audio() }
    super::redraw();
}

pub fn click(a: Act) {
    // Zmiana stanu samego panelu.
    let view = |f: &mut dyn FnMut(&mut Right)| {
        with(|s| f(&mut s.view));
    };
    let tools = |f: &mut dyn FnMut(&mut Tools)| {
        crate::with_app(|a| f(&mut a.tools));
        crate::widgets::changed(); // zadania na tapecie
    };
    let hwnd = with(|s| s.hwnd).unwrap_or_default();
    let mut armed = None;
    view(&mut |v| armed = v.armed.take()); // każde inne kliknięcie odwołuje restart
    match a {
        Act::Settings => {
            super::close();
            crate::open_settings();
        }
        Act::Power => view(&mut |v| v.power = !v.power),
        // Rząd zasilania otwiera się tam, gdzie był kafelek Bluetooth, więc jedno kliknięcie to za mało.
        Act::PowerDo(i @ 2..) if armed != Some(i) => view(&mut |v| v.armed = Some(i)),
        Act::PowerDo(i) => {
            super::close();
            power(i);
        }
        Act::Switch(s) => quick::flip(s, hwnd),
        Act::Drawer(d) => view(&mut |v| {
            v.drawer = (v.drawer != Some(d)).then_some(d);
            v.links_at = Default::default();
        }),
        Act::Link(_) | Act::LinkDrop(_) | Act::LinkAllow | Act::LinkAdd | Act::LinkMore => {
            // Windows pokazuje swoje okna w tym samym miejscu, więc panel ustępuje.
            if let Some(uri) = with(|s| s.view.link(a)).flatten() {
                super::close();
                crate::tools::open(uri);
            }
        }
        Act::Mute(l) => quick::toggle_mute(l),
        Act::App(id) => view(&mut |v| v.app = (v.app != Some(id)).then_some(id)),
        Act::Plan(i) => quick::set_plan(i as usize),
        Act::Note(id) => notes::open(id),
        Act::NoteClose(id) => notes::dismiss(vec![id]),
        Act::NotesClear => notes::dismiss(notes::snapshot().0.iter().map(|n| n.id).collect()),
        Act::NotesAllow => crate::tools::open("ms-settings:privacy-notifications"),
        Act::Tab(t) => view(&mut |v| (v.tab, v.day) = (t, None)),
        Act::Day(day) => view(&mut |v| {
            v.day = day;
            v.todo_at = Default::default();
        }),
        Act::Month(0) => view(&mut |v| v.month = 0),
        Act::Month(by) => view(&mut |v| v.month += by as i32),
        Act::CalendarTall => tools(&mut |t| {
            t.tall = !t.tall;
            t.save();
        }),
        Act::TodoCheck(i) => tools(&mut |t| {
            if let Some(x) = t.todo.get_mut(i as usize) {
                x.done = !x.done;
                t.save();
            }
        }),
        Act::TodoRemove(i) => tools(&mut |t| {
            if (i as usize) < t.todo.len() {
                t.todo.remove(i as usize);
                t.save();
            }
        }),
        Act::Send => {
            let (mut text, mut day) = (String::new(), None);
            view(&mut |v| (text, day) = (v.field.take(), v.day));
            tools(&mut |t| t.add_todo(&text, day));
        }
        Act::TimerGo | Act::TimerReset | Act::TimerBreak(_) => {
            tools(&mut |t| match a {
                Act::TimerGo => t.timer.toggle(),
                Act::TimerReset => t.timer.reset(),
                Act::TimerBreak(on) => t.timer.set_break(on),
                _ => {}
            });
            crate::timer_changed();
        }
        _ => {}
    }
}

fn power(what: u8) {
    let shutdown = |args| unsafe {
        ShellExecuteW(None, w!("open"), w!("shutdown.exe"), args, None, SW_HIDE);
    };
    match what {
        0 => unsafe {
            let _ = LockWorkStation();
        },
        1 => unsafe {
            let _ = SetSuspendState(false, false, false);
        },
        2 => shutdown(w!("/r /t 0")),
        3 => shutdown(w!("/s /t 0")),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{links::{List, Tap, Trouble, test::row}, system, tools::Todo};

    #[test]
    fn czas_slownie() {
        assert_eq!((span(59), span(3 * 3600 + 720), span(2 * 86400 + 3600)), ("0 min".into(), "3 godz. 12 min".into(), "2 dni 1 godz.".into()));
        assert_eq!((ago(-5), ago(300), ago(90_000), ago(3 * 86400)), ("teraz".into(), "5 min".into(), "wczoraj".into(), "3 dni".into()));
    }

    fn sample() -> (quick::State, Vec<Note>, Tools) {
        let plan = |id: u128, name: &str| system::Plan { id: GUID::from_u128(id), name: name.into() };
        let q = quick::State {
            name: "Jan Kowalski".into(), wifi: Some(true), ssid: Some("Domowa 5G".into()), bluetooth: Some(true), dnd: Some(false), night: Some(true), warmth: Some(0.35),
            dark: true, awake: false, icons: true, autohide: Some(false), glass: true, volume: Some((0.62, false)), mic: Some((0.8, true)),
            screens: vec![quick::Screen { name: "Monitor A".into(), level: 0.7 }, quick::Screen { name: "Monitor B".into(), level: 0.35 }],
            plans: vec![plan(1, "Cichy"), plan(2, "Oszczędny"), plan(3, "Balans"), plan(4, "Wydajny"), plan(5, "Maksymalny")],
            active: GUID::from_u128(3), ..Default::default()
        };
        let note = |id: u32, app: &str, title: &str, body: &str, time: i64| {
            let mut n = Note::default();
            (n.id, n.app, n.title, n.body, n.time) = (id, app.into(), title.into(), body.into(), time);
            n
        };
        let notes = vec![
            note(1, "Discord", "Znajomi", "Przykładowa długa wiadomość, która nie mieści się w jednym wierszu karty, więc kończy się dopiero w trzecim z nich", 99_900),
            note(2, "Kalendarz", "Spotkanie zespołu", "Jutro o 10:00, sala A", 96_000),
            note(3, "Steam", "Pobieranie zakończone", "", 10_000),
        ];
        let mut tools = Tools::default();
        tools.todo = [("Przygotować listę zakupów na weekend: pieczywo, warzywa, coś na obiad i środki czystości", false), ("Oddać książkę", true), ("Podlać kwiaty", false)].map(|(t, done)| Todo { text: t.into(), done, day: None }).to_vec();
        (q, notes, tools)
    }

    fn render(v: &Right, m: &Mouse, h: f32, typing: bool) -> Canvas {
        render_apps(v, m, h, typing, Vec::new())
    }

    fn render_apps(v: &Right, m: &Mouse, h: f32, typing: bool, apps: Vec<sound::App>) -> Canvas {
        let mut c = Canvas::new().unwrap();
        let mut data = sample();
        data.0.apps = apps;
        data.2.timer.toggle();
        draw(&mut c, v, m, h, typing, &data, None);
        c
    }

    fn render_links(v: &Right, m: &Mouse, h: f32, l: Option<&List>) -> Canvas {
        let mut c = Canvas::new().unwrap();
        draw(&mut c, v, m, h, false, &sample(), l);
        c
    }

    fn draw(c: &mut Canvas, v: &Right, m: &Mouse, h: f32, typing: bool, (q, notes, tools): &(quick::State, Vec<Note>, Tools), links: Option<&List>) {
        let d = Data { q, links, notes, readable: true, tools, now: 100_000, uptime: 11_520, today: (2026, 12, 21) };
        m.hits.clear();
        c.frame(W + 2.0 * SHADOW, h + 2.0 * SHADOW, 1.0, |c| {
            let r = rect(SHADOW, SHADOW, W, h);
            c.sheet(r, 28.0, c.pal.surface)?;
            v.paint(c, m, inset(r, super::super::PAD), typing, &d)
        }).unwrap();
    }

    fn mouse(hover: Option<Act>) -> Mouse {
        Mouse { hover, ..Default::default() }
    }

    #[test]
    fn sila_swiatla_tylko_przy_wlaczonym() {
        let mut q = sample().0;
        let shown = |q: &quick::State| levels(q).iter().any(|l| l.level == Level::Night);
        assert!(shown(&q));
        for night in [Some(false), None] {
            q.night = night;
            assert!(!shown(&q), "{night:?}");
        }
    }

    #[test]
    fn wszystko_da_sie_kliknac() {
        let (v, m) = (Right::default(), mouse(None));
        render(&v, &m, 1376.0, false);
        for a in [
            Act::Settings, Act::Power, Act::Switch(Switch::Wifi), Act::Switch(Switch::Glass), Act::Level(Level::Screen(1)), Act::Level(Level::Night), Act::Mute(Level::Mic),
            Act::Plan(4), Act::Note(2), Act::NotesClear, Act::Tab(Tab::Timer), Act::Month(1),
        ] {
            let r = m.hits.rect(a).unwrap_or_else(|| panic!("brak {a:?}"));
            assert_eq!(m.hits.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(a));
        }
        // Na niskim ekranie bloki nie nachodzą na siebie, a do dolnego da się dojechać kółkiem.
        for h in [900.0, 712.0] {
            let mut v = Right { power: true, ..Default::default() };
            render(&v, &m, h, false);
            assert!(m.hits.rect(Act::Plan(0)).unwrap().bottom <= m.hits.rect(Act::Tab(Tab::Todo)).unwrap().top);
            v.scroll(-2000.0, 100.0);
            render(&v, &m, h, false);
            let last = m.hits.rect(Act::Tab(Tab::Todo)).unwrap();
            assert!((last.top - 8.0 + TAB_H + 68.0 - (SHADOW + h - super::super::PAD)).abs() < 0.5, "dół panelu przy {h}");
        }
    }

    /// Programy z ikonami z Windows; co trzeci wyciszony, co piąty bez ikony.
    fn apps(n: u32) -> Vec<sound::App> {
        let icons = ["explorer.exe", r"system32\notepad.exe", r"system32\mspaint.exe", "regedit.exe", r"system32\cmd.exe"].map(|f| {
            notes::load_image(&format!(r"{}\{f}", std::env::var("WINDIR").unwrap())).ok().map(std::sync::Arc::new)
        });
        (0..n).map(|i| sound::App {
            id: i + 10, key: format!("{i}"), name: format!("{}. program", i + 1), v: 0.45, muted: i % 3 == 2,
            icon: if i % 5 == 4 { None } else { icons[i as usize % 4].clone() },
        }).collect()
    }

    #[test]
    fn programy_pod_glosnoscia() {
        unsafe { windows::Win32::System::Com::CoIncrementMTAUsage().unwrap() };
        let m = mouse(None);
        let at = |a| m.hits.rect(a).unwrap_or_else(|| panic!("brak {a:?}"));
        let (bar, mute) = (Act::Level(Level::App(27)), Act::Mute(Level::App(27)));
        render_apps(&Right::default(), &m, 1376.0, false, apps(20));
        assert!(m.hits.rect(bar).is_none(), "suwak dopiero po kliknięciu");
        let v = Right { app: Some(27), ..Default::default() };
        for h in [1376.0, 948.0, 712.0] {
            render_apps(&v, &m, h, false, apps(20));
            for l in [Level::Volume, Level::App(27), Level::Mic, Level::Screen(0), Level::Screen(1), Level::Night] {
                let r = at(Act::Level(l));
                assert_eq!(m.hits.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(Act::Level(l)), "kółko nad suwakiem przy {h}");
            }
            assert!(at(Act::App(10)).top >= at(Act::Level(Level::Volume)).bottom && at(Act::App(29)).right <= SHADOW + W);
            assert!(at(Act::App(17)).bottom <= at(Act::App(18)).top, "dziewiąty w drugim rzędzie");
            assert!(at(Act::App(29)).bottom <= at(mute).top && at(bar).bottom <= at(Act::Mute(Level::Mic)).top, "nic się nie nakłada");
            assert!(at(Act::Plan(0)).bottom <= at(Act::Tab(Tab::Todo)).top);
        }
        // Program zamknięty z rozwiniętym suwakiem: suwak znika, reszta wraca na miejsce.
        render_apps(&v, &m, 1376.0, false, apps(3));
        assert!(m.hits.rect(bar).is_none() && m.hits.rect(Act::App(12)).is_some());
    }

    fn nets() -> List {
        let mut home = row("Domowa 5G", icons::WIFI, crate::lang::tr("Połączono na 2 kartach", "Connected on 2 adapters"), true, true, Tap::None);
        home.ties = vec![(1, "Wi-Fi (internet)".into()), (2, "Wi-Fi 2".into())];
        List { rows: Some(vec![
            home, row("Telefon", icons::WIFI_2_BAR, crate::lang::tr("Zapisana", "Saved"), false, true, Tap::Join), row("Kawiarnia pod Lipą", icons::WIFI, crate::lang::tr("Otwarta", "Open"), false, false, Tap::Join),
            row("Sieć o wyjątkowo długiej nazwie, 32 zn.", icons::WIFI_2_BAR, crate::lang::tr("Wymaga hasła", "Password needed"), false, true, Tap::Windows), row("Goście", icons::WIFI_1_BAR, crate::lang::tr("Otwarta", "Open"), false, false, Tap::Join),
            row("Drukarka", icons::WIFI_1_BAR, crate::lang::tr("Wymaga hasła", "Password needed"), false, true, Tap::Windows), row("Sąsiad", icons::SIGNAL_WIFI_0_BAR, crate::lang::tr("Wymaga hasła", "Password needed"), false, true, Tap::Windows),
        ]), ..Default::default() }
    }

    fn devices() -> List {
        let mut mouse = row("Mysz biurowa", icons::MOUSE, crate::lang::tr("Połączono · bateria 65%", "Connected · battery 65%"), true, false, Tap::None);
        mouse.ties.clear();
        List { rows: Some(vec![
            mouse, row("Słuchawki", icons::HEADPHONES, crate::lang::tr("Połączono · bateria 80%", "Connected · battery 80%"), true, false, Tap::None),
            row("Głośnik", icons::HEADPHONES, crate::lang::tr("Kliknij, żeby połączyć", "Click to connect"), false, false, Tap::Join), row("Klawiatura", icons::KEYBOARD, crate::lang::tr("Niepołączone", "Not connected"), false, false, Tap::None),
            row("Pad", icons::SPORTS_ESPORTS, crate::lang::tr("Niepołączone", "Not connected"), false, false, Tap::None),
        ]), ..Default::default() }
    }

    #[test]
    fn strzalka_i_lista_pod_kafelkiem() {
        let m = mouse(None);
        let at = |a| m.hits.rect(a).unwrap_or_else(|| panic!("brak {a:?}"));
        let top = |a| { let r = m.hits.rect(a).unwrap(); m.hits.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0) };
        let (l, id) = (nets(), |i: usize| nets().rows.unwrap()[i].id);
        for h in [1376.0, 712.0] {
            let mut v = Right::default();
            render_links(&v, &m, h, None);
            let (tile, arrow, below) = (at(Act::Switch(Switch::Wifi)), at(Act::Drawer(Switch::Wifi)), at(Act::Switch(Switch::Dnd)));
            assert_eq!((top(Act::Drawer(Switch::Wifi)), top(Act::Switch(Switch::Wifi))), (Some(Act::Drawer(Switch::Wifi)), Some(Act::Switch(Switch::Wifi))));
            assert!(arrow.right == tile.right && arrow.bottom - arrow.top >= 48.0 && m.hits.rect(Act::Drawer(Switch::Dnd)).is_none());
            v.drawer = Some(Switch::Wifi);
            render_links(&v, &m, h, Some(&l));
            assert_eq!(at(Act::Switch(Switch::Wifi)).top, tile.top, "kafelek zostaje pod kursorem");
            let more = at(Act::LinkMore);
            assert!(at(Act::LinkDrop(1)).top > tile.bottom && more.bottom < at(Act::Switch(Switch::Dnd)).top && at(Act::Switch(Switch::Dnd)).top > below.top);
            assert!(at(Act::LinkDrop(2)).top > at(Act::LinkDrop(1)).top, "każda karta rozłącza się osobno");
            assert!(m.hits.rect(Act::Link(id(0))).is_none(), "połączonej nie łączy się drugi raz");
            // Kółko nad listą rusza najpierw ją, na jej końcu panel; ucięte wiersze nie dają się kliknąć poza listą.
            let (y, page) = (at(Act::LinkDrop(1)).top, v.page.at.get());
            v.scroll(-2000.0, y);
            assert!(v.links_at.at.get() > 0.0 && v.page.at.get() == page, "{h}");
            render_links(&v, &m, h, Some(&l));
            assert_eq!(top(Act::Link(id(6))), Some(Act::Link(id(6))), "ostatni wiersz");
            for i in 0..7 {
                assert!(m.hits.rect(Act::Link(id(i))).is_none_or(|r| r.bottom <= more.top && r.top > tile.bottom || r.bottom <= r.top), "{i} przy {h}");
            }
            v.scroll(-2000.0, y);
            assert_eq!(v.page.at.get() > page, v.page.max.get() > 0.0);
            v.page.at.set(f32::MAX);
            render_links(&v, &m, h, Some(&l));
            assert!((at(Act::Tab(Tab::Todo)).top - 8.0 + TAB_H + 68.0 - (SHADOW + h - super::super::PAD)).abs() < 0.5, "do dołu da się dojechać");
        }
        // W trakcie łączenia następny klik nie ma w co trafić.
        let v = Right { drawer: Some(Switch::Wifi), ..Default::default() };
        render_links(&v, &m, 1376.0, Some(&List { busy: Some((id(1), true)), ..nets() }));
        assert!(m.hits.rect(Act::Link(id(2))).is_none() && m.hits.rect(Act::LinkDrop(1)).is_none());
        render_links(&v, &m, 1376.0, Some(&List { trouble: Some(Trouble::Denied), ..Default::default() }));
        assert_eq!((v.link(Act::LinkAllow), top(Act::LinkAllow)), (Some("ms-settings:privacy-location"), Some(Act::LinkAllow)));
    }

    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_list() {
        use crate::motion::{self, Level as Motion};
        crate::palette::for_tests();
        let id = |i: usize| nets().rows.unwrap()[i].id;
        let (wifi, bt) = (Some(Switch::Wifi), Some(Switch::Bluetooth));
        let shot = |name: &str, drawer, l: Option<List>, hover: Option<Act>, h: f32| {
            let v = Right { drawer, ..Default::default() };
            shot::save(&render_links(&v, &mouse(hover), h, l.as_ref()), name);
        };
        shot("50-lista-wifi", wifi, Some(nets()), Some(Act::Link(id(1))), 1376.0);
        shot("51-lista-bluetooth", bt, Some(devices()), Some(Act::LinkDrop(devices().rows.unwrap()[1].id)), 1376.0);
        shot("52-lista-laczenie", wifi, Some(List { busy: Some((id(1), true)), ..nets() }), None, 948.0);
        shot("53-lista-blad", wifi, Some(List { error: Some((id(1), crate::lang::tr("Sieć jest poza zasięgiem", "Network is out of range"))), ..nets() }), None, 948.0);
        shot("54-lista-pusta", bt, Some(List { rows: Some(vec![]), ..Default::default() }), None, 948.0);
        shot("55-lista-brak-zgody", wifi, Some(List { trouble: Some(Trouble::Denied), ..Default::default() }), None, 948.0);
        shot("56-lista-szukanie", wifi, Some(List::default()), Some(Act::Drawer(Switch::Wifi)), 948.0);
        shot("57-lista-wylaczone", wifi, None, None, 948.0);
        shot("57-lista-jedna-karta", wifi, Some(List { rows: Some(vec![row("Sieć o wyjątkowo długiej nazwie, 32 zn.", icons::WIFI, crate::lang::tr("Połączono · Wi-Fi 2 (internet)", "Connected · Wi-Fi 2 (internet)"), true, true, Tap::None)]), ..Default::default() }), None, 948.0);
        shot("58-lista-niski", wifi, Some(nets()), None, 712.0);
        // Ruch: rozwinięcie, wczytanie sieci, przejście na drugą listę i zwinięcie; po ruchu obraz jak bez animacji.
        type All = (Canvas, Right, Mouse, Option<List>);
        let data = sample();
        for (level, tag) in [(Motion::Full, ""), (Motion::Reduced, "-ograniczony")] {
            let mut s: All = (Canvas::new().unwrap(), Right::default(), mouse(None), None);
            let mut now = 1.0;
            let mut film = Vec::new();
            let mut step = |s: &mut All, at: &[u32]| shot::film(s, level, &mut now, at, |s| { draw(&mut s.0, &s.1, &s.2, 948.0, false, &data, s.3.as_ref()); &s.0 });
            step(&mut s, &[900]);
            for (drawer, list) in [(wifi, Some(List::default())), (wifi, Some(nets())), (bt, Some(devices())), (None, None)] {
                (s.1.drawer, s.3) = (drawer, list);
                let out = step(&mut s, &[0, 33, 67, 133, 250, 900]);
                assert!(!s.0.motion.moving(), "ruch się nie kończy");
                s.0.motion.reset();
                draw(&mut s.0, &s.1, &s.2, 948.0, false, &data, s.3.as_ref());
                assert!(*out.last().unwrap() == shot::image(&s.0), "po ruchu zostały stare piksele");
                film.extend(out);
            }
            shot::sheet(&film, 6, &format!("59-ruch-listy{tag}"));
        }
        motion::test::CLOCK.set(Some((Motion::Off, None)));
    }

    /// Arkusze klatek ruchu panelu: rząd to jedno przejście. Po ruchu obraz musi być taki sam jak bez animacji.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_ruchu_prawego() {
        use crate::motion::{self, Level as Motion};
        const AT: [u32; 7] = [0, 33, 67, 100, 167, 250, 900];
        crate::palette::for_tests();
        unsafe { windows::Win32::System::Com::CoIncrementMTAUsage().unwrap() };
        type All = (Canvas, Right, Mouse, bool, (quick::State, Vec<Note>, Tools));
        let mut now = 1.0;
        let mut step = |s: &mut All, level, at: &[u32]| {
            let out = shot::film(s, level, &mut now, at, |s| { draw(&mut s.0, &s.1, &s.2, 1376.0, s.3, &s.4, None); &s.0 });
            if at.last() == Some(&900) {
                assert!(!s.0.motion.moving(), "ruch się nie kończy");
                s.0.motion.reset();
                draw(&mut s.0, &s.1, &s.2, 1376.0, s.3, &s.4, None);
                assert!(*out.last().unwrap() == shot::image(&s.0), "po ruchu zostały stare piksele");
            }
            out
        };
        for (level, tag) in [(Motion::Full, ""), (Motion::Reduced, "-ograniczony")] {
            let mut data = sample();
            data.0.apps = apps(5);
            let mut s: All = (Canvas::new().unwrap(), Right::default(), mouse(None), false, data);
            step(&mut s, level, &[900]);
            let changes: [(&str, &dyn Fn(&mut All)); 10] = [
                ("70-ruch-zasilanie", &|s| s.1.power = true),
                ("71-ruch-suwak-programu", &|s| (s.1.power, s.1.app) = (false, Some(11))),
                ("72-ruch-przelaczniki", &|s| {
                    (s.1.app, s.2.hover) = (None, Some(Act::Switch(Switch::Glass)));
                    (s.4.0.wifi, s.4.0.dnd, s.4.0.dark, s.4.0.volume, s.4.0.active) = (Some(false), Some(true), false, Some((0.2, true)), GUID::from_u128(5));
                }),
                ("73-ruch-nowe-powiadomienie", &|s| {
                    let mut n = Note::default();
                    (n.id, n.app, n.title, n.body, n.time) = (9, "Poczta".into(), "Nowa wiadomość".into(), "Treść przykładowa".into(), 99_990);
                    (s.2.hover, _) = (None, s.4.1.insert(0, n));
                }),
                ("74-ruch-usuniete-powiadomienie", &|s| { s.4.1.remove(1); s.2.hover = Some(Act::Note(2)); }),
                ("75-ruch-karta-zadan", &|s| (s.1.tab, s.2.hover) = (Tab::Todo, None)),
                ("76-ruch-usuniete-zadanie", &|s| { s.4.2.todo.remove(0); s.4.2.todo[1].done = true; }),
                ("77-ruch-miesiac", &|s| (s.1.tab, s.1.month) = (Tab::Calendar, 1)),
                ("80-ruch-rozwiniety-kalendarz", &|s| s.4.2.tall = true),
                ("81-ruch-zwiniety-kalendarz", &|s| s.4.2.tall = false),
            ];
            for (name, change) in changes {
                change(&mut s);
                shot::sheet(&step(&mut s, level, &AT), AT.len(), &format!("{name}{tag}"));
            }
            // Zawrócone w połowie: karta tam i z powrotem, usunięte wszystkie powiadomienia i zaraz nowe.
            s.1.tab = Tab::Timer;
            let mut film = step(&mut s, level, &[0, 50]);
            s.1.tab = Tab::Calendar;
            let kept = std::mem::take(&mut s.4.1);
            film.extend(step(&mut s, level, &[0, 50]));
            s.4.1 = kept;
            film.extend(step(&mut s, level, &[0, 50, 900]));
            shot::sheet(&film, 7, &format!("78-ruch-przerwany{tag}"));
            // Zmiana kolorów: przenika całe okno.
            crate::palette::colors_for_tests(Some(material_colors::color::Rgb::new(0x1F, 0x6F, 0x4A)));
            shot::sheet(&step(&mut s, level, &AT), AT.len(), &format!("79-ruch-kolory{tag}"));
            crate::palette::for_tests();
        }
        motion::test::CLOCK.set(Some((Motion::Off, None)));
    }

    #[test]
    #[ignore = "klatki do filmu w README"]
    fn klatki_filmu_panel() {
        crate::palette::colors_for_tests(Some(material_colors::color::Rgb::new(0x7A, 0x5C, 0xE0)));
        let mut data = sample();
        (data.0.name, data.0.ssid) = ("Alex".into(), Some("Home".into()));
        for (n, (app, title, body)) in data.1.iter_mut().zip([("Messages", "Sam", "Are we still on for tomorrow?"), ("Calendar", "Team meeting", "Tomorrow at 10:00"), ("Store", "Download finished", "")]) {
            (n.app, n.title, n.body) = (app.into(), title.into(), body.into());
        }
        let mut c = Canvas::new().unwrap();
        draw(&mut c, &Right::default(), &mouse(None), 660.0, false, &data, None);
        shot::raw(&c, "panel");
    }

    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_prawego() {
        crate::palette::for_tests();
        let shot = |name: &str, v: &Right, hover: Option<Act>, h: f32, typing: bool| shot::save(&render(v, &mouse(hover), h, typing), name);
        shot("30-prawy", &Right::default(), Some(Act::Note(1)), 1376.0, false);
        let mut todo = Right { tab: Tab::Todo, power: true, ..Default::default() };
        todo.field.insert("Zadzwonić do serwisu");
        todo.armed = Some(2);
        shot("31-prawy-zadania", &todo, Some(Act::TodoCheck(0)), 1376.0, true);
        let mut data = sample();
        for (text, day) in [("Ogród · zamówić nasiona i doniczki", (2027, 1, 12)), ("Rower · serwis", (2027, 1, 12)), ("Auto · przegląd", (2026, 12, 22)), ("Paczka", (2026, 12, 21))] {
            data.2.add_todo(text, Some(day));
        }
        data.2.colors = [("Ogród", "#C2185B"), ("Rower", "#00897B"), ("Paczka", "#5E35B1")].map(|(n, h)| (n.into(), crate::palette::from_hex(h).unwrap())).to_vec();
        for (name, tab, month, day, hover) in [
            ("38-kalendarz-kropki", Tab::Calendar, 0, None, Some((2026, 12, 9))), ("39-kalendarz-styczen", Tab::Calendar, 1, None, Some((2027, 1, 12))),
            ("40-kalendarz-dzien", Tab::Calendar, 1, Some((2027, 1, 12)), None), ("41-zadania-z-datami", Tab::Todo, 0, None, None),
        ] {
            let mut c = Canvas::new().unwrap();
            draw(&mut c, &Right { tab, month, day, ..Default::default() }, &mouse(hover.map(|h| Act::Day(Some(h)))), 948.0, false, &data, None);
            shot::save(&c, name);
        }
        data.2.tall = true;
        for (i, day) in (4..30).chain([8, 8, 8]).enumerate() {
            data.2.add_todo(["Ogród · podlewanie", "Rower · nowy łańcuch"][i % 2], Some((2027, 1, day)));
        }
        data.2.todo.iter_mut().filter(|t| t.day == Some((2027, 1, 5))).for_each(|t| t.done = true);
        for (name, h) in [("42-kalendarz-wysoki", 1376.0), ("43-kalendarz-wysoki-niski-ekran", 948.0)] {
            let (mut c, v) = (Canvas::new().unwrap(), Right { month: 1, ..Default::default() });
            draw(&mut c, &v, &mouse(None), h, false, &data, None);
            v.page.at.set(f32::MAX);
            draw(&mut c, &v, &mouse(Some(Act::Day(Some((2027, 1, 14))))), h, false, &data, None);
            shot::save(&c, name);
        }
        shot("32-prawy-timer-niski", &Right { tab: Tab::Timer, ..Default::default() }, Some(Act::Plan(4)), 1000.0, false);
        let mut low = Right::default();
        render(&low, &mouse(None), 712.0, false);
        low.scroll(-150.0, 100.0);
        shot("33-prawy-przewiniety", &low, None, 712.0, false);
        unsafe { windows::Win32::System::Com::CoIncrementMTAUsage().unwrap() };
        for (name, open, hover, n, h) in [
            ("34-prawy-programy", None, Some(11), 5, 1376.0), ("35-prawy-program-suwak", Some(11), None, 5, 1376.0),
            ("36-prawy-wiele-programow", Some(20), None, 20, 712.0), ("37-prawy-948", Some(12), None, 9, 948.0),
        ] {
            let v = Right { app: open, ..Default::default() };
            shot::save(&render_apps(&v, &mouse(hover.map(Act::App)), h, false, apps(n)), name);
            if h < 1376.0 {
                v.page.by(-2000.0);
                shot::save(&render_apps(&v, &mouse(None), h, false, apps(n)), &format!("{name}-dol"));
            }
        }
    }
}

#[cfg(test)]
mod jezyk {
    use super::*;
    use crate::lang::test::with;

    #[test]
    fn czas_slownie_w_obu_jezykach() {
        let all = || [span(720), span(11_520), span(97_200), span(183_600), ago(5), ago(7200), ago(90_000), ago(200_000)];
        assert_eq!(with(false, all), ["12 min", "3 godz. 12 min", "1 dnia 3 godz.", "2 dni 3 godz.", "teraz", "2 godz.", "wczoraj", "2 dni"]);
        assert_eq!(with(true, all), ["12 min", "3 h 12 min", "1 day 3 h", "2 days 3 h", "now", "2 h", "yesterday", "2 days"]);
    }
}
