//! Ruch wszystkich okien: sprężyny Material 3 Expressive i jeden wspólny zegar klatek.
//! Widok zawsze czyta prawdziwy stan i podaje tu cel, a dostaje wartość do narysowania, więc kliknięcia i trafienia nigdy
//! nie czekają na animację. Gdy wszystko dojedzie do celu, nikt nie prosi o następną klatkę i wątek zegara śpi.

use crate::ui::{Canvas, Rect, Shot, rect};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Condvar, Mutex, Once, atomic::{AtomicU8, AtomicU32, Ordering::Relaxed}},
    time::{Duration, Instant},
};
use windows::{Win32::Foundation::*, Win32::Graphics::Dwm::DwmFlush, Win32::UI::WindowsAndMessaging::*, core::*};

/// Następna klatka ruchu: okno ma się przerysować.
pub const WM_FRAME: u32 = WM_APP + 30;

// ------------------------------------------------------------------ sprężyny

/// Tłumienie `z` i sztywność `k`. Tłumienie poniżej 1 mają sprężyny przestrzenne (położenie, rozmiar, kształt), równe 1 – efekty
/// (kolor, krycie), które nie mogą przestrzelić. Styl ruchu (`Look`) zmienia obie liczby dopiero w `Value::step`.
#[derive(Clone, Copy)]
pub struct Spring {
    z: f32,
    k: f32,
    /// Najdalej tyle za cel (w jednostkach wartości) w stylu z odbiciem: ile miejsca zostawia widok.
    room: f32,
    size: bool,
}

const fn spring(z: f32, k: f32) -> Spring {
    Spring { z, k, room: 6.0, size: false }
}

impl Spring {
    pub const fn room(self, room: f32) -> Self {
        Self { room, ..self }
    }

    /// Rozmiar powierzchni z treścią: malejący odbija się od celu jak piłka od podłogi, zamiast zejść poniżej i uciąć treść.
    pub const fn size(self, room: f32) -> Self {
        Self { room, size: true, ..self }
    }
}

// Wartości z Material Components dla Androida (motionSpring…): im większa droga albo element, tym wolniejsza.
pub const FAST: Spring = spring(0.9, 1400.0); // przyciski, przełączniki
pub const DEFAULT: Spring = spring(0.9, 700.0); // panele, listy
pub const SLOW: Spring = spring(0.9, 300.0); // rozwijanie wyspy
pub const FX_FAST: Spring = spring(1.0, 3800.0);
pub const FX: Spring = spring(1.0, 1600.0);
pub const FX_SLOW: Spring = spring(1.0, 800.0);

/// Wartość w drodze do celu. Zmiana celu w trakcie zachowuje położenie i prędkość.
#[derive(Clone, Copy, Debug)]
pub struct Value {
    pub x: f32,
    v: f32,
    to: f32,
    /// Bliżej celu niż tyle to już cel: 1% drogi, najwyżej ćwierć piksela.
    eps: f32,
    at: f64,
    /// Tłumienie na tej drodze i ściany po obu stronach celu (względem niego), których styl z odbiciem nie przekracza.
    z: f32,
    walls: (f32, f32),
}

impl Value {
    pub fn at(x: f32) -> Self {
        Self { x, v: 0.0, to: x, eps: 0.0, at: 0.0, z: 1.0, walls: FREE }
    }

    pub fn moving(&self) -> bool {
        self.x != self.to || self.v != 0.0
    }

    /// Stan w chwili `now` na drodze do `to`. Rozwiązanie dokładne, więc wynik nie zależy od liczby klatek.
    pub fn step(&mut self, to: f32, s: Spring, now: f64) -> f32 {
        const FIRST: f64 = 1.0 / 90.0; // ruch widać już w klatce, w której zmienił się cel
        if to != self.to {
            if !self.moving() {
                self.at = now - FIRST;
            }
            self.to = to;
            (self.z, self.walls, self.eps) = self.path(s);
        }
        if !self.moving() {
            return self.x;
        }
        let t = (now - self.at).max(0.0) as f32;
        let (z, k) = (if s.z < 1.0 { self.z } else { 1.0 }, look().stiff(s));
        let (d, v, w0) = (self.x - to, self.v, k.sqrt());
        let a = z * w0;
        let e = (-a * t).exp();
        let (d, v) = if z < 1.0 {
            let w = w0 * (1.0 - z * z).sqrt();
            let (s, c) = (w * t).sin_cos();
            (e * (d * c + (v + a * d) / w * s), e * (v * c - (a * v + k * d) / w * s))
        } else {
            let b = v + w0 * d;
            (e * (d + b * t), e * (v - w0 * b * t))
        };
        let (low, high) = self.walls;
        let (d, v) = if s.size && low == 0.0 && d < 0.0 { (-d, -v) } else { (d, v) }; // malejący odbija się od celu
        let (d, v) = if d < low { (low, v.max(0.0)) } else if d > high { (high, v.min(0.0)) } else { (d, v) };
        (self.x, self.v, self.at) = if d.abs() < self.eps && v.abs() < self.eps * w0 { (to, 0.0, now) } else { (to + d, v, now) };
        self.x
    }

    /// Tłumienie, ściany i dokładność drogi, która się właśnie zaczyna. Długa droga jest tłumiona mocniej, żeby odbicie zmieściło się w `room`,
    /// a ściany pilnują tego także po zawróceniu w pełnym pędzie.
    fn path(&self, s: Spring) -> (f32, (f32, f32), f32) {
        let look = look();
        let d = self.x - self.to;
        let far = d.hypot(self.v / look.stiff(s).sqrt()); // z rozpędem
        let eps = (far * 0.01).clamp(1e-4, 0.25);
        if look.style != Style::Bouncy || s.z >= 1.0 {
            return (if look.style == Style::Standard { s.z } else { look.style.feel().0 }, FREE, eps);
        }
        let part = -(s.room / far).clamp(1e-3, 1.0).ln();
        let z = (part / part.hypot(std::f32::consts::PI)).clamp(look.style.feel().0, s.z);
        (z, (d.min(if s.size { 0.0 } else { -s.room }), d.max(s.room)), eps)
    }
}

const FREE: (f32, f32) = (f32::NEG_INFINITY, f32::INFINITY);

// ------------------------------------------------------------------ ustawienie

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
pub enum Level {
    /// Żadnych klatek przejściowych.
    Off,
    /// Samo przenikanie, bez przesuwania.
    Reduced,
    Full,
}

/// `AnimationStyle`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Standard,
    Snappy,
    Bouncy,
    Calm,
}

impl Style {
    /// (tłumienie sprężyn przestrzennych, mnożnik ich sztywności, mnożnik sztywności przenikania). Podgląd w oknie ustawień
    /// ma te same liczby (`Motion.Feel` w SettingsUi/Motion.cs); pilnuje tego test `podglad_ma_te_same_sprezyny`.
    fn feel(self) -> (f32, f32, f32) {
        match self {
            Style::Standard => (0.9, 1.0, 1.0),
            Style::Snappy => (1.0, 4.0, 3.0),
            Style::Bouncy => (0.5, 1.0, 1.0),
            Style::Calm => (1.0, 0.45, 0.45),
        }
    }
}

/// `AnimationEntrance`: jak pojawiają się rozwinięta wyspa i prawy panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entrance {
    /// Karta wyrasta z pigułki, panel wjeżdża z boku.
    Grow,
    /// Karta zjeżdża zza górnej krawędzi ekranu, panel z boku.
    Slide,
    /// Obie przenikają w miejscu.
    Fade,
}

/// Kształt przycisku odtwarzania.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Play {
    Flower,
    Circle,
    Square,
    Clover,
}

/// `SongProgress`: wygląd odtworzonej części paska utworu na wyspie. Bez pełnych animacji stoi w miejscu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    Wave,
    Bars,
    Dots,
    /// Prosta linia, po której płynie światło.
    Glow,
    Line,
}

impl Progress {
    pub fn parse(s: &str) -> Self {
        match s { "bars" => Self::Bars, "dots" => Self::Dots, "glow" => Self::Glow, "line" => Self::Line, _ => Self::Wave }
    }
}

/// Styl, tempo i wejście; działają tylko przy `Level::Full`.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Look {
    style: Style,
    /// Mnożnik sztywności; czas zmienia się o pierwiastek z niego.
    speed: f32,
    entrance: Entrance,
}

impl Look {
    const DEFAULT: Look = Look { style: Style::Standard, speed: 1.0, entrance: Entrance::Grow };

    /// Brak albo nieznana wartość = dotychczasowy ruch.
    fn parse(style: &str, speed: &str, entrance: &str) -> Self {
        Look {
            style: match style { "snappy" => Style::Snappy, "bouncy" => Style::Bouncy, "calm" => Style::Calm, _ => Style::Standard },
            speed: match speed { "slow" => 0.5, "fast" => 2.0, _ => 1.0 },
            entrance: match entrance { "slide" => Entrance::Slide, "fade" => Entrance::Fade, _ => Entrance::Grow },
        }
    }

    fn stiff(self, s: Spring) -> f32 {
        let (_, space, fx) = self.style.feel();
        s.k * self.speed * if s.z < 1.0 { space } else { fx }
    }
}

thread_local! {
    /// Wszystkie okna rysuje jeden wątek. Testy biorą styl ze zmiennej `STYL` (np. „bouncy fast slide”), więc każdy arkusz
    /// klatek da się obejrzeć w każdym stylu.
    static LOOK: Cell<Look> = Cell::new(start_look());
    pub static PROGRESS: Cell<Progress> = const { Cell::new(Progress::Wave) };
    pub static PLAY: Cell<Play> = const { Cell::new(Play::Flower) };
}

fn start_look() -> Look {
    #[cfg(test)]
    if let Ok(s) = std::env::var("STYL") {
        let has = |all: &[&'static str]| all.iter().copied().find(|w| s.contains(w)).unwrap_or("");
        return Look::parse(has(&["snappy", "bouncy", "calm"]), has(&["slow", "fast"]), has(&["slide", "fade"]));
    }
    Look::DEFAULT
}

fn look() -> Look {
    if level() == Level::Full { LOOK.get() } else { Look::DEFAULT }
}

pub fn entrance() -> Entrance {
    look().entrance
}

static LEVEL: AtomicU8 = AtomicU8::new(Level::Full as u8);

/// `Animations` z ustawień; brak albo nieznana wartość = full. `windows`: czy Windows ma włączone animacje.
fn parse(s: &str, windows: bool) -> Level {
    match s {
        "off" => Level::Off,
        "reduced" => Level::Reduced,
        _ if !windows => Level::Reduced,
        _ => Level::Full,
    }
}

/// Start, zmiana ustawień Featherdecka albo Windows.
pub fn reload() {
    let mut on = BOOL(1);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), Default::default()) };
    let all = crate::settings();
    let text = |key: &HSTRING| all.as_ref().and_then(|o| o.GetNamedString(key).ok()).unwrap_or_default().to_string();
    LEVEL.store(parse(&text(h!("Animations")), on.as_bool()) as u8, Relaxed);
    LOOK.set(Look::parse(&text(h!("AnimationStyle")), &text(h!("AnimationSpeed")), &text(h!("AnimationEntrance"))));
    PROGRESS.set(Progress::parse(&text(h!("SongProgress"))));
    PLAY.set(match text(h!("PlayShape")).as_str() { "circle" => Play::Circle, "square" => Play::Square, "clover" => Play::Clover, _ => Play::Flower });
}

pub fn level() -> Level {
    #[cfg(test)]
    if let Some((l, _)) = test::CLOCK.get() {
        return l;
    }
    [Level::Off, Level::Reduced, Level::Full][LEVEL.load(Relaxed) as usize]
}

/// Sekundy od dowolnej chwili.
pub fn now() -> f64 {
    #[cfg(test)]
    if let Some((_, Some(t))) = test::CLOCK.get() {
        return t;
    }
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() + 1.0
}

// ------------------------------------------------------------------ zegar klatek

/// Najkrótszy odstęp klatek. Przy 180 Hz to co drugie odświeżenie ekranu (90 kl./s): więcej nie widać, a kosztuje dwa razy tyle.
const GAP: Duration = Duration::from_millis(9);
static WANT: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static WAKE: Condvar = Condvar::new();
/// Czas rysowania od ostatniej klatki (µs).
static COST: AtomicU32 = AtomicU32::new(0);

/// Prosi o jedną WM_FRAME w rytmie ekranu. Okno prosi znowu dopiero po narysowaniu, więc kolejka nigdy się nie zatyka.
pub fn request(hwnd: HWND) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn(clock);
    });
    let mut want = WANT.lock().unwrap();
    if !want.contains(&(hwnd.0 as isize)) {
        want.push(hwnd.0 as isize);
        WAKE.notify_one();
    }
}

fn clock() {
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        drop(WAKE.wait_while(WANT.lock().unwrap(), |w| w.is_empty()).unwrap());
        // Rysowanie zajmuje najwyżej połowę czasu: na wolnym komputerze albo dużym ekranie ubywa klatek, a nie procesora.
        let gap = GAP.max(Duration::from_micros(2 * COST.swap(0, Relaxed) as u64));
        loop {
            // Osobny wątek, bo to czekanie na odświeżenie ekranu. Przy dwóch monitorach budzi w rytmie kompozytora, czyli szybszego.
            let t = Instant::now();
            if unsafe { DwmFlush() }.is_err() || t.elapsed() < Duration::from_micros(200) {
                std::thread::sleep(Duration::from_millis(1)); // wygaszony ekran: nie kręcić się w miejscu
            }
            if last.elapsed() >= gap {
                break;
            }
        }
        last = Instant::now();
        for h in std::mem::take(&mut *WANT.lock().unwrap()) {
            let _ = unsafe { PostMessageW(Some(HWND(h as *mut _)), WM_FRAME, WPARAM(0), LPARAM(0)) };
        }
    }
}

pub fn spent(t: Duration) {
    #[cfg(test)]
    test::DRAWN.lock().unwrap().push(t.as_secs_f32() * 1000.0);
    COST.fetch_add(t.as_micros() as u32, Relaxed);
}

// ------------------------------------------------------------------ ruch jednego okna

struct Entry {
    val: Value,
    seen: bool,
    /// `swap`: co jest pokazane, czy to dalej niż poprzednie, i obraz poprzedniej treści.
    id: Option<i64>,
    forward: bool,
    old: Option<Shot>,
}

#[derive(Default)]
struct List {
    /// Pokazane elementy z poprzedniej klatki.
    items: Vec<(u64, Rect)>,
    ghosts: Vec<(Shot, Value)>,
    seen: bool,
}

/// Wartości w ruchu jednego płótna, pod kluczami. Klucz nieużyty w klatce przepada, więc element, który wrócił, zaczyna od nowa.
pub struct Motion {
    vals: RefCell<HashMap<u64, Entry>>,
    lists: RefCell<HashMap<u64, List>>,
    now: Cell<f64>,
    level: Cell<Level>,
    moving: Cell<bool>,
    /// Czy w poprzedniej klatce ruszało się coś w środku okna.
    pub busy: Cell<bool>,
    /// Pierwsza klatka pokazuje stan od razu.
    first: Cell<bool>,
    /// Okno samo właśnie jedzie albo jest zasłonięte: treść nie dokłada własnego ruchu.
    pub calm: Cell<bool>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            vals: Default::default(), lists: Default::default(), now: Cell::new(0.0), level: Cell::new(Level::Off),
            moving: Cell::new(false), busy: Cell::new(false), first: Cell::new(true), calm: Cell::new(false),
        }
    }
}

pub fn key(k: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    k.hash(&mut h);
    h.finish()
}

/// Numery elementów listy, które mają tylko treść; powtórzone wyróżnia kolejność.
pub fn ids<T: Hash>(items: impl Iterator<Item = T>) -> Vec<u64> {
    let mut n: HashMap<u64, u32> = HashMap::new();
    items.map(|x| {
        let k = key(&x);
        let same = n.entry(k).or_default();
        *same += 1;
        key((k, *same))
    }).collect()
}

impl Motion {
    pub fn begin(&self) {
        self.now.set(now());
        self.level.set(if self.calm.get() { Level::Off } else { level() });
        self.moving.set(false);
    }

    pub fn end(&self) {
        self.vals.borrow_mut().retain(|_, e| std::mem::take(&mut e.seen));
        self.lists.borrow_mut().retain(|_, l| std::mem::take(&mut l.seen));
        self.first.set(false);
        self.busy.set(self.moving.get());
    }

    /// Następna klatka od razu pokaże stan docelowy (okno wraca po ukryciu).
    pub fn reset(&self) {
        self.vals.borrow_mut().clear();
        self.lists.borrow_mut().clear();
        self.first.set(true);
        self.busy.set(true); // obraz sprzed ukrycia nie może przenikać w nowe kolory
    }

    /// Czy potrzebna jest następna klatka.
    pub fn moving(&self) -> bool {
        self.moving.get()
    }

    /// Czy przejścia są w ogóle rysowane.
    pub fn on(&self) -> bool {
        self.level.get() != Level::Off
    }

    /// Krok wartości spoza kluczy (np. przenikanie całego okna).
    pub fn step(&self, v: &mut Value, to: f32, s: Spring) -> f32 {
        // Off i samo przenikanie: położenie od razu docelowe.
        if self.level.get() == Level::Off || self.level.get() == Level::Reduced && s.z < 1.0 {
            *v = Value::at(to);
        }
        let x = v.step(to, s, self.now.get());
        self.moving.set(self.moving.get() || v.moving());
        x
    }

    fn entry<R>(&self, k: u64, start: f32, f: impl FnOnce(&mut Entry) -> R) -> R {
        let mut vals = self.vals.borrow_mut();
        let e = vals.entry(k).or_insert_with(|| Entry { val: Value::at(start), seen: true, id: None, forward: false, old: None });
        e.seen = true;
        f(e)
    }

    /// Wartość pokazywana w drodze do `target`; nowy klucz jest od razu u celu.
    pub fn to(&self, k: impl Hash, target: f32, s: Spring) -> f32 {
        self.entry(key(k), target, |e| self.step(&mut e.val, target, s))
    }

    /// Jak `to`, ale element, którego przed chwilą nie było, rusza od `start`.
    pub fn from(&self, k: impl Hash, start: f32, target: f32, s: Spring) -> f32 {
        self.entry(key(k), if self.first.get() { target } else { start }, |e| self.step(&mut e.val, target, s))
    }

    /// Jak `to`, ale droga dłuższa niż `most` to skok (np. przewinięcie utworu).
    pub fn near(&self, k: impl Hash, target: f32, most: f32, s: Spring) -> f32 {
        self.entry(key(k), target, |e| {
            if (target - e.val.to).abs() > most {
                e.val = Value::at(target);
            }
            self.step(&mut e.val, target, s)
        })
    }

    /// Stan włączony/wyłączony: (kształt, kolor) od 0 do 1.
    pub fn flag(&self, k: impl Hash, on: bool) -> (f32, f32) {
        let k = key(k);
        (self.to((k, 0), on as u8 as f32, FAST), self.to((k, 1), on as u8 as f32, FX))
    }

    /// Wartość suwaka: po kliknięciu, kółku i zmianie z zewnątrz dojeżdża, a przeciągany (`held`) idzie równo z kursorem.
    pub fn glide(&self, k: impl Hash, v: f32, held: bool) -> f32 {
        self.entry(key(k), v, |e| {
            if held {
                e.val.x += v - e.val.to;
                e.val.to = v;
            }
            self.step(&mut e.val, v, FAST.room(0.0)) // pokazuje prawdziwą wartość, więc jej nie mija
        })
    }

    /// Treść w `r` zależna od `id`: po jego zmianie stara gaśnie na swoim miejscu, a nowa pojawia się, dosuwając się
    /// o `shift(czy nowe id jest większe)`.
    pub fn swap(&self, c: &Canvas, k: impl Hash, id: i64, r: Rect, shift: impl Fn(bool) -> (f32, f32), f: impl FnOnce() -> Result<()>) -> Result<()> {
        let (t, old, forward) = self.entry(key(k), 1.0, |e| {
            if e.id.is_some_and(|x| x != id) && self.on() {
                e.forward = Some(id) > e.id;
                (e.old, e.val) = (c.before(r), Value { x: 0.0, v: 0.0, to: 0.0, ..e.val });
            }
            e.id = Some(id);
            let t = self.step(&mut e.val, 1.0, FX_SLOW);
            if t >= 1.0 {
                e.old = None;
            }
            (t, e.old.clone(), e.forward)
        });
        if t >= 1.0 {
            return f();
        }
        let (dx, dy) = if self.level.get() == Level::Full { shift(forward) } else { (0.0, 0.0) };
        if let Some(o) = old {
            c.shot(&o, 1.0 - t / 0.5)?;
        }
        c.moved(r, dx * (1.0 - t), dy * (1.0 - t), (t - 0.25) / 0.75, f)
    }

    /// Elementy listy `k` (numer, miejsce docelowe) w oknie `view`; `scroll` to jej przewinięcie. Usunięte gasną tam, gdzie były,
    /// pozostałe dojeżdżają na nowe miejsca, nowe się pojawiają. Zwraca (przesunięcie w pionie, krycie) dla każdego.
    pub fn list(&self, c: &Canvas, k: impl Hash, view: Rect, items: &[(u64, Rect)], scroll: f32) -> Result<Vec<(f32, f32)>> {
        let k = key(k);
        let known = self.lists.borrow().contains_key(&k);
        let out: Vec<_> = items.iter().map(|(id, r)| {
            let y = r.top - view.top + scroll; // względem okna listy, bo ono też może jechać
            (self.to((k, id, 0), y, DEFAULT) - y, self.from((k, id, 1), if known { 0.0 } else { 1.0 }, 1.0, FX))
        }).collect();
        self.fading(c, k, view, items.iter().zip(&out).map(|((id, r), (dy, _))| (*id, rect(r.left, r.top + dy, r.right - r.left, r.bottom - r.top))).collect())?;
        Ok(out)
    }

    /// Rysuje gasnące elementy, których już nie ma wśród `shown`.
    pub fn ghosts(&self, c: &Canvas, k: impl Hash, view: Rect, shown: Vec<(u64, Rect)>) -> Result<()> {
        self.fading(c, key(k), view, shown)
    }

    fn fading(&self, c: &Canvas, k: u64, view: Rect, shown: Vec<(u64, Rect)>) -> Result<()> {
        let mut lists = self.lists.borrow_mut();
        let l = lists.entry(k).or_default();
        l.seen = true;
        for (_, r) in l.items.iter().filter(|(id, _)| self.on() && !shown.iter().any(|s| s.0 == *id)) {
            let part = Rect { left: r.left.max(view.left), top: r.top.max(view.top), right: r.right.min(view.right), bottom: r.bottom.min(view.bottom) };
            l.ghosts.extend(c.before(part).map(|s| (s, Value::at(1.0))));
        }
        l.items = shown;
        for (s, a) in &mut l.ghosts {
            c.shot(s, self.step(a, 0.0, FX))?;
        }
        l.ghosts.retain(|g| g.1.moving());
        Ok(())
    }
}

#[cfg(test)]
pub mod test {
    use super::*;

    thread_local! {
        /// Testy bez własnego zegara nie mają animacji; None w środku = prawdziwy czas.
        pub static CLOCK: Cell<Option<(Level, Option<f64>)>> = const { Cell::new(Some((Level::Off, None))) };
    }

    /// Czas rysowania kolejnych klatek (ms) i chwile pokazania okien (s), do pomiaru.
    pub static DRAWN: Mutex<Vec<f32>> = Mutex::new(Vec::new());
    pub static SHOWN: Mutex<Vec<f64>> = Mutex::new(Vec::new());

    /// Styl, tempo i wejście tego wątku, słowami z ustawień.
    pub fn look(style: &str, speed: &str, entrance: &str) {
        LOOK.set(Look::parse(style, speed, entrance));
    }

    pub fn set(l: Level, t: f64) {
        CLOCK.set(Some((l, Some(t))));
    }

    const ALL: [Spring; 6] = [FAST, DEFAULT, SLOW, FX_FAST, FX, FX_SLOW];
    const STYLES: [&str; 4] = ["", "snappy", "bouncy", "calm"];

    #[test]
    fn sprezyna_nie_zalezy_od_liczby_klatek() {
        let run = |fps: f64, s| {
            let mut v = Value::at(0.0);
            v.step(100.0, s, 1.0);
            for i in 1..=(fps * 0.1) as i32 {
                v.step(100.0, s, 1.0 + i as f64 / fps);
            }
            v.x
        };
        set(Level::Full, 1.0);
        for style in STYLES {
            look(style, "", "");
            for s in ALL {
                assert!((run(30.0, s) - run(180.0, s)).abs() < 0.3, "{style}: {} {}", run(30.0, s), run(180.0, s));
            }
        }
    }

    /// Każdy styl w każdym tempie, także zawracany w losowych chwilach: ruch się kończy, a za cel wychodzi najwyżej o tyle,
    /// ile widok zostawił miejsca. Malejący rozmiar nie schodzi poniżej celu, a krycie nie wychodzi poza zakres wcale.
    #[test]
    fn style_koncza_ruch_i_mieszcza_sie_w_oknie() {
        set(Level::Full, 1.0);
        let mut seed = 1u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) % n
        };
        for (style, speed) in STYLES.iter().flat_map(|s| ["slow", "", "fast"].map(|t| (*s, t))) {
            look(style, speed, "");
            for (i, s) in ALL.into_iter().enumerate() {
                let end = |v: &mut Value, to: f32, s: Spring, from: f64| (0..3000).find(|ms| {
                    v.step(to, s, from + *ms as f64 / 1000.0);
                    !v.moving()
                }).unwrap_or_else(|| panic!("{style} {speed} {i}: ruch się nie kończy"));
                let ms = end(&mut Value::at(0.0), 500.0, s, 1.0);
                assert!(ms < 1400, "{style} {speed} {i}: {ms} ms");
                if style != "bouncy" && s.z < 1.0 {
                    continue; // dotychczasowe sprężyny po zawróceniu niosą rozpęd bez ścian
                }
                for _ in 0..300 {
                    let (s, mut v, mut now) = (if s.z < 1.0 { s.size(12.0) } else { s }, Value::at(40.0), 1.0);
                    let mut to = 40.0;
                    for _ in 0..6 {
                        to = if s.z < 1.0 { [40.0, 264.0, 500.0][next(3) as usize] } else { [40.0, 500.0][next(2) as usize] };
                        for _ in 0..next(40) {
                            now += 1.0 / 90.0;
                            let x = v.step(to, s, now);
                            let most = if s.z < 1.0 { 512.0 } else { 500.1 };
                            assert!((39.9..=most).contains(&x), "{style} {speed} {i}: {x}");
                        }
                    }
                    end(&mut v, to, s, now);
                    assert_eq!(v.x, to);
                }
            }
        }
        // Zwijanie: nigdy poniżej celu, a odbicie widać.
        look("bouncy", "", "");
        let (mut v, mut hit, mut back) = (Value::at(500.0), false, 0f32);
        for i in 0..200 {
            let x = v.step(40.0, DEFAULT.size(12.0), 1.0 + i as f64 / 180.0);
            assert!(x >= 40.0);
            hit |= x < 43.0;
            back = back.max(if hit { x - 40.0 } else { 0.0 });
        }
        assert!((5.0..=12.0).contains(&back), "odbicie {back}");
        // W ograniczonych animacjach styl i wejście nic nie znaczą.
        look("bouncy", "slow", "slide");
        set(Level::Reduced, 1.0);
        assert!(super::look() == Look::DEFAULT && entrance() == Entrance::Grow);
    }

    /// Kafle stylów w oknie ustawień pokazują ruch na tych samych liczbach.
    #[test]
    fn podglad_ma_te_same_sprezyny() {
        let cs = include_str!("../../SettingsUi/Motion.cs");
        for (id, style) in [("standard", Style::Standard), ("snappy", Style::Snappy), ("bouncy", Style::Bouncy), ("calm", Style::Calm)] {
            assert_eq!(Look::parse(id, "", "").style, style);
            let (z, space, fx) = style.feel();
            let line = format!("\"{id}\" => ({z}, {space}, {fx})");
            assert!(cs.contains(&line), "brak w Motion.cs: {line}");
        }
        for (id, name) in [("slow", "0.5"), ("fast", "2")] {
            assert_eq!(Look::parse("", id, "").speed.to_string(), name);
            assert!(cs.contains(&format!("\"{id}\" => {name}")), "brak tempa {id}");
        }
        for (name, s) in [("Fast", FAST), ("Default", DEFAULT), ("Slow", SLOW), ("Fx", FX)] {
            assert!(cs.contains(&format!("{name} = {}", s.k)), "brak sprężyny {name}");
        }
        assert_eq!(Look::parse("x", "x", "x"), Look::DEFAULT);
    }

    #[test]
    fn sprezyna_dojezdza_i_daje_sie_zawrocic() {
        look("", "", "");
        for (s, ms) in [(FAST, 250), (DEFAULT, 350), (SLOW, 500), (FX_FAST, 150), (FX, 200), (FX_SLOW, 300)] {
            let mut v = Value::at(0.0);
            let mut max = 0f32;
            let end = (0..1000).find(|i| {
                max = max.max(v.step(1.0, s, 1.0 + *i as f64 / 1000.0));
                !v.moving()
            }).unwrap();
            assert!(end < ms && v.x == 1.0, "{end} ms");
            assert!(max < 1.01 && (s.z < 1.0 || max <= 1.0), "przestrzelenie {max}");
        }
        // Zawrócenie w połowie: bez skoku położenia i kierunku.
        let mut v = Value::at(0.0);
        v.step(100.0, SLOW, 1.0);
        let a = v.step(100.0, SLOW, 1.05);
        let b = v.step(0.0, SLOW, 1.051);
        assert!(b > a && b - a < 2.0, "rozpęd zostaje: {a} → {b}");
        assert_eq!(v.step(0.0, SLOW, 3.0), 0.0);
    }

    #[test]
    fn poziomy_animacji() {
        assert_eq!([parse("", true), parse("bzdura", true), parse("full", true)], [Level::Full; 3]);
        assert_eq!((parse("off", true), parse("reduced", true)), (Level::Off, Level::Reduced));
        assert_eq!((parse("full", false), parse("off", false)), (Level::Reduced, Level::Off), "animacje wyłączone w Windows");
        let m = Motion::default();
        let go = |l, t, to| {
            set(l, t);
            m.begin();
            let out = (m.to("x", to, DEFAULT), m.to("a", to, FX), m.moving());
            m.end();
            out
        };
        assert_eq!(go(Level::Full, 1.0, 0.0), (0.0, 0.0, false), "pierwsza klatka bez ruchu");
        let (x, a, moving) = go(Level::Full, 1.0, 1.0);
        assert!(x > 0.0 && x < 1.0 && a > 0.0 && a < 1.0 && moving, "ruch od pierwszej klatki");
        let (x, a, moving) = go(Level::Reduced, 1.01, 1.0);
        assert!(x == 1.0 && a < 1.0 && moving, "samo przenikanie");
        assert_eq!(go(Level::Off, 1.02, 0.0), (0.0, 0.0, false), "od razu i bez próśb o klatki");
    }

    #[test]
    fn suwak_dojezdza_a_ciagniety_idzie_z_kursorem() {
        let m = Motion::default();
        let go = |t, v, held| {
            set(Level::Full, t);
            m.begin();
            m.glide("s", v, held)
        };
        go(1.0, 0.2, false);
        let a = go(1.0, 0.8, false);
        assert!(a < 0.4, "po kliknięciu dojeżdża: {a}");
        let b = go(1.0, 0.9, true);
        assert!((b - a - 0.1).abs() < 1e-3, "ruch myszy przenosi się w całości: {a} → {b}");
        go(2.0, 0.9, true);
        assert_eq!(go(2.0, 0.3, true), 0.3, "ciągnięty bez opóźnienia");
    }
}
