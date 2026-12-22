//! Wygląd wyspy. Zwinięta: ciemny pasek z chipami w kolorze użytkownika. Rozwinięta: ta sama ciemna rama,
//! a w niej karta multimediów (albo „dzień”, gdy nic nie gra), wskaźniki i narzędzia. Kalendarz, zadania,
//! timer i ustawienia systemu są w prawym panelu (`side`), a wygląd czatu w `chat/view.rs`.

use crate::lang::tr;
use crate::{
    chat,
    claude::{Session, State},
    controls::{self, tip},
    icons,
    media::Media,
    motion::{self, DEFAULT, Entrance, FAST, FX, FX_SLOW, Level, SLOW},
    stats::Stats,
    tools::Tools,
    ui::*,
    weather::{self, Weather},
};
use windows::{Win32::Graphics::Direct2D::ID2D1Bitmap, core::Result};

pub const PILL_H: f32 = 40.0;
pub const THIN_W: f32 = 112.0; // kreska, do której wyspa kurczy się w spoczynku
pub const THIN_H: f32 = 5.0;
pub const THIN_TOP: f32 = 2.0; // odstęp kreski od krawędzi ekranu
const DROP_W: f32 = 176.0; // pasek czekający na przeciągany plik
pub const DROP_H: f32 = 16.0;
const SHELF_W: f32 = 400.0; // sama półka, otwarta przez plik
const ZONE_H: f32 = 56.0; // miejsce na upuszczenie nad listą
const CHIP_IN: f32 = 4.0; // odstęp chipów od krawędzi pigułki
const IN: f32 = 8.0; // odstęp karty od ramy; promienie są koncentryczne
const CARD_W: f32 = 624.0;
const LYRICS_W: f32 = 200.0;
const TOP_H: f32 = 152.0; // karta multimediów albo „dzień”
const STATS_H: f32 = 44.0;
const TOOLS_H: f32 = 40.0;
const EXP_H: f32 = IN + TOP_H + 4.0 + STATS_H + TOOLS_H + IN;
const WIN_W: f32 = CARD_W + 2.0 * SHADOW;
const WIN_H: f32 = EXP_H + panel_h(ROWS) + 2.0 * SHADOW;
const EXP_R: f32 = 28.0;
const LINE_H: f32 = 24.0;
const BOUNCE_W: f32 = 12.0; // odbicie mieści się razem z cieniem w marginesach okna
const BOUNCE_H: f32 = 20.0;
const PILL_SLIDE: f32 = 4.0; // przesunięcie linijki w pigułce przy zmianie
const COVER: f32 = 128.0;
const MINI: f32 = 24.0;
const TITLE_MAX: f32 = 240.0;
const ROW_H: f32 = 32.0;

/// Wysokość listy narzędzia dla `n` wierszy; pusta mieści zdanie wyjaśnienia.
pub const fn panel_h(n: usize) -> f32 {
    let rows = if n == 0 { 2 } else if n > ROWS { ROWS } else { n };
    rows as f32 * ROW_H + IN
}
pub const ROWS: usize = 6;

/// Wysokość czatu, gdy od góry wyspy w dół jest `free` miejsca (DIP).
pub fn chat_h(free: f32) -> f32 {
    (free - EXP_H).clamp(240.0, 520.0)
}

/// Wysokość bitmapy okna, gdy wyspa ma teraz `shown`. Czat potrzebuje prawie dwa razy większej, więc jest taka tylko wtedy,
/// gdy go widać; z zapasem na przestrzelenie sprężyny, żeby nie zmieniać jej w trakcie ruchu.
fn window_h(f: &Frame, shown: f32) -> f32 {
    if f.panel == Some(Panel::Chat) || shown > EXP_H + panel_h(ROWS) + BOUNCE_H { EXP_H + f.chat_h + BOUNCE_H + 2.0 * SHADOW } else { WIN_H + BOUNCE_H }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Button {
    Prev,
    Toggle,
    Next,
    Mute,
    Volume,
    Tool(Panel),
    /// Data: otwiera prawy panel z kalendarzem.
    Date,
    Side,
    Chat(chat::Act),
    Settings,
    Clip(u16),
    ShelfItem(u16),
    ShelfRemove(u16),
    ClaudeSession(u16),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Panel {
    Clipboard,
    Shelf,
    Claude,
    Chat,
}

type Mouse = controls::Mouse<Button>;

#[derive(Clone, Copy, PartialEq, Hash)]
enum Chip {
    Media,
    Timer,
    Claude,
    Date,
}

pub struct Frame<'a> {
    pub clock: &'a str,
    pub media: &'a Media,
    pub open: bool, // karta zamiast pigułki
    pub thin: bool, // sama kreska przy krawędzi
    pub drag: bool, // kreska jest paskiem, na który można najechać plikiem
    pub over: bool, // plik jest nad wyspą
    pub bare: bool, // karta to sama półka
    pub hover: Option<Button>,
    pub pressed: Option<Button>,
    pub now: i64, // UTC jako FILETIME, do pozycji utworu
    pub line: Option<usize>, // bieżąca linijka tekstu
    pub date: &'a str,      // krótka data do paska: „niedz., 21 gru”
    pub date_long: &'a str, // „niedziela, 21 grudnia”
    pub stats: &'a Stats,
    pub weather: Option<&'a Weather>,
    pub panel: Option<Panel>,
    pub panel_h: f32, // wysokość listy; 0 bez niej
    pub chat_h: f32,  // pełna wysokość czatu na tym ekranie
    pub typing: bool, // pole czatu ma klawiaturę
    pub scroll: usize, // pierwszy widoczny wiersz listy
    pub tools: &'a Tools,
    pub volume: Option<(f32, bool)>,
    pub dragged: bool, // suwak głośności idzie za kursorem
    pub claude: &'a [Session],
    pub wave: f32, // faza fali postępu i obrót przycisku odtwarzania (radiany)
}

pub struct Island {
    pub canvas: Canvas,
    pub hits: Hits<Button>,
    cover: Option<(u64, ID2D1Bitmap)>,
    /// Kształt z ostatniej klatki (DIP okna) – do sprawdzania, czy kursor jest nad wyspą.
    pub shape: Rect,
    /// Lista i jej wysokość na karcie, która przy wejściu „slide” i „fade” jeszcze widać nad pigułką: zwijana odchodzi z całą treścią.
    pub card: Option<(Option<Panel>, f32)>,
}

impl Frame<'_> {
    /// Szerokość karty i jej wysokość bez listy.
    fn card(&self) -> (f32, f32) {
        if self.bare { (SHELF_W, IN + ZONE_H + IN) } else { (CARD_W, EXP_H) }
    }
}

/// Tekst do zwiniętej pigułki: bieżąca linijka, a w przerwach (i bez tekstu) tytuł.
fn pill_text<'a>(f: &'a Frame) -> &'a str {
    f.media.lyrics.as_ref().zip(f.line).and_then(|(l, i)| l.get(i)).map(|x| x.1.as_str()).filter(|s| !s.is_empty()).unwrap_or(&f.media.title)
}

fn mmss(t: i64) -> String {
    let s = t / 10_000_000;
    format!("{}:{:02}", s / 60, s % 60)
}

const DOT: f32 = 8.0;
const DOT_GAP: f32 = 5.0;

fn dot_width(s: State) -> f32 {
    if s == State::Waiting { 18.0 } else { DOT }
}

impl Island {
    pub fn new() -> Result<Self> {
        Ok(Self { canvas: Canvas::new()?, hits: Default::default(), cover: None, shape: Rect::default(), card: None })
    }

    pub fn render(&mut self, f: &Frame, scale: f32) -> Result<()> {
        if self.cover.as_ref().map(|c| c.0) != f.media.cover.as_ref().map(|_| f.media.cover_id) {
            self.cover = match &f.media.cover {
                Some(c) => Some((f.media.cover_id, self.canvas.bitmap(c.w, c.h, &c.pixels)?)),
                None => None,
            };
        }
        let m = Mouse { hits: std::mem::take(&mut self.hits), hover: f.hover, pressed: f.pressed, dragged: f.dragged };
        m.hits.clear();
        let cover = self.cover.as_ref().map(|c| &c.1);
        // Bez animacji kształt nie ma drogi do przebycia, więc duża bitmapa znika od razu.
        let shown = if motion::level() == Level::Full { self.shape.bottom - self.shape.top } else { 0.0 };
        let kept = self.card.filter(|_| !f.open);
        let old = kept.map(|(panel, panel_h)| Frame { panel, panel_h, ..*f });
        let now = old.as_ref().unwrap_or(f);
        let over;
        (self.shape, over) = self.canvas.frame(WIN_W, window_h(now, shown), scale, |c| Scene { c, f: now, m: &m, cover }.draw())?;
        self.card = over.then_some((now.panel, now.panel_h));
        if !f.open {
            m.hits.clear(); // karta jeszcze znika, ale kliknąć jej już nie można
        }
        self.hits = m.hits;
        if kept.is_some() && !over { self.render(f, scale) } else { Ok(()) } // karta zniknęła: od razu mała bitmapa
    }
}

/// Jedna klatka: płótno, dane i miejsca kliknięć.
struct Scene<'a> {
    c: &'a Canvas,
    f: &'a Frame<'a>,
    m: &'a Mouse,
    cover: Option<&'a ID2D1Bitmap>,
}

impl Scene<'_> {
    /// Zwraca kształt wyspy dla kursora i to, czy osobną kartę widać nad pigułką.
    fn draw(&self) -> Result<(Rect, bool)> {
        let (c, f, pal) = (self.c, self.f, &self.c.pal);
        let mo = &c.motion;
        let label = pill_text(f);
        let has_title = !f.media.title.is_empty();
        // Z tekstem piosenki szerokość jest stała – pigułka nie skacze przy każdej linijce.
        let title_w = if f.media.lyrics.is_some() { TITLE_MAX } else { c.width(label, BODY)?.min(TITLE_MAX) };
        let timer = f.tools.timer.ends.is_some().then(|| f.tools.timer.label());
        let mut chips: Vec<(Chip, f32)> = Vec::new();
        if has_title {
            chips.push((Chip::Media, 4.0 + MINI + 8.0 + title_w + 14.0));
        }
        if let Some(t) = &timer {
            chips.push((Chip::Timer, 10.0 + 18.0 + 6.0 + c.width(t, STRONG)? + 14.0));
        }
        if !f.claude.is_empty() {
            let dots = f.claude.iter().map(|s| dot_width(s.state) + DOT_GAP).sum::<f32>() - DOT_GAP;
            chips.push((Chip::Claude, 10.0 + 18.0 + 8.0 + dots + 14.0));
        }
        chips.push((Chip::Date, 14.0 + c.width(f.date, BODY)? + 10.0 + self.time_w()? + 4.0));
        // Timer i kilka sesji Claude'a obok długiego tytułu: ustępuje tytuł, bo okno nie jest szersze.
        let wide = CHIP_IN + chips.iter().map(|c| c.1 + CHIP_IN).sum::<f32>();
        if has_title && wide > CARD_W {
            chips[0].1 -= wide - CARD_W;
        }
        // Miejsca chipów razem z odstępem: nowy rozsuwa pigułkę, a po usuniętym się zsuwa.
        let slots = [Chip::Media, Chip::Timer, Chip::Claude, Chip::Date].map(|k| {
            let w = chips.iter().find(|c| c.0 == k).map_or(0.0, |c| c.1 + CHIP_IN);
            (k, mo.to((k, "miejsce"), w, DEFAULT.size(6.0)).max(0.0))
        });
        let pill_w = CHIP_IN + slots.iter().map(|s| s.1).sum::<f32>();

        // Kreska: ta sama wyspa zwężona, spłaszczona i dosunięta do krawędzi; treść gaśnie w pierwszej połowie drogi.
        let k = mo.to("kreska", f.thin as u8 as f32, DEFAULT.room(0.0)).clamp(0.0, 1.0);
        let d = mo.to("cel", (f.thin && f.drag) as u8 as f32, DEFAULT.room(0.0)).clamp(0.0, 1.0);
        let (pill_w, lost, top) = (lerp(pill_w, lerp(THIN_W, DROP_W, d), k), (PILL_H - lerp(THIN_H, DROP_H, d)) * k, SHADOW - (crate::TOP_GAP - THIN_TOP) * k);
        if f.thin && f.drag {
            // Prawie niewidoczne pole aż do krawędzi ekranu: plik dociśnięty do góry też trafia w pasek.
            c.fill(rect((WIN_W - DROP_W) / 2.0 - 12.0, SHADOW - crate::TOP_GAP, DROP_W + 24.0, DROP_H + 8.0), 0.0, pal.surface, 0.02)?;
        }
        let pill = |shape, a: f32| {
            if k < 0.5 {
                self.pill(shape, &chips, &slots, label, timer.as_deref(), a * (1.0 - 2.0 * k))
            } else {
                c.line(shape, a * (2.0 * k - 1.0), d)
            }
        };
        if motion::entrance() != Entrance::Grow {
            let shape = rect((WIN_W - pill_w) / 2.0, top, pill_w, PILL_H - lost);
            let rad = (PILL_H - lost) / 2.0;
            return self.card_over(shape, || {
                c.sheet(shape, rad, pal.surface)?;
                c.mask(shape, rad, || pill(shape, 1.0))
            });
        }

        // Kształt idzie sprężyną przestrzenną, a treść przenika osobno: najpierw znika stara, potem wchodzi nowa.
        let t = mo.to("treść", f.open as u8 as f32, if f.open { FX_SLOW } else { FX });
        let s = if f.open && (t < 1.0 || f.panel == Some(Panel::Chat)) { SLOW } else { DEFAULT };
        let (card_w, base) = f.card();
        let e = mo.to("szerokość", f.open as u8 as f32 * card_w, s.size(BOUNCE_W)) / card_w;
        let h = mo.to("wysokość", if f.open { base + f.panel_h } else { PILL_H }, s.size(BOUNCE_H)) - lost;
        let w = lerp(pill_w, card_w, e);
        let shape = rect((WIN_W - w) / 2.0, top, w, h);
        let rad = lerp(PILL_H / 2.0, EXP_R, ((h - PILL_H) / (EXP_H - PILL_H)).clamp(0.0, 1.0)).min(h / 2.0);
        c.sheet(shape, rad, pal.surface)?;
        let content = || {
            const OUT: f32 = 0.5; // tu kończy się znikanie pigułki, a karta jest już trochę widoczna
            if f.open || t > 0.3 {
                self.expanded(shape, t)?; // pola klikalne są od pierwszej klatki
            }
            if t < OUT { pill(shape, 1.0 - t / OUT) } else { Ok(()) }
        };
        // Rozwinięta i nieruchoma karta mieści się w swoim kształcie; przycinanie to druga bitmapa wielkości okna.
        // W Reduced wysokość jest od razu docelowa, a gasnący wyższy panel wystawałby poza róg.
        if motion::level() != Level::Reduced && t >= 1.0 && w == card_w && h == base + f.panel_h { content()? } else { c.mask(shape, rad, content)? }
        Ok((shape, false))
    }

    /// Wejście „slide” i „fade”: pigułka stoi na swoim miejscu, a karta zjeżdża na nią zza krawędzi ekranu albo się nad nią przenika.
    fn card_over(&self, small: Rect, pill: impl FnOnce() -> Result<()>) -> Result<(Rect, bool)> {
        let (c, f, mo, on) = (self.c, self.f, &self.c.motion, self.f.open as u8 as f32);
        let slides = motion::entrance() == Entrance::Slide;
        let (card_w, base) = f.card();
        let room = BOUNCE_W / (base + f.panel_h); // `t` to ułamek drogi, a miejsce jest w punktach
        let t = match (slides, f.open) {
            (true, true) => mo.to("wjazd", on, SLOW.room(room)),
            (true, false) => mo.to("wjazd", on, DEFAULT.room(0.0)),
            (false, _) => mo.to("treść", on, if f.open { FX_SLOW } else { FX }),
        };
        if t < 1.0 {
            pill()?;
        }
        if t <= 0.0 {
            return Ok((small, false));
        }
        let s = if f.panel == Some(Panel::Chat) { SLOW } else { DEFAULT };
        let h = mo.to("karta", base + f.panel_h, s.size(BOUNCE_H));
        let card = rect((WIN_W - card_w) / 2.0, SHADOW, card_w, h);
        let (dy, a) = if slides { ((h + 2.0 * SHADOW) * (t - 1.0), 1.0) } else { (0.0, t) };
        c.moved(rect(0.0, 0.0, WIN_W, h + BOUNCE_H + 2.0 * SHADOW), 0.0, dy, a, || {
            c.sheet(card, EXP_R, c.pal.surface)?;
            let content = || self.expanded(card, 1.0);
            if h == base + f.panel_h { content() } else { c.mask(card, EXP_R, content) }
        })?;
        Ok((if f.open { card } else { small }, true))
    }

    // -------------------------------------------------------------- pigułka

    fn pill(&self, shape: Rect, chips: &[(Chip, f32)], slots: &[(Chip, f32); 4], label: &str, timer: Option<&str>, a: f32) -> Result<()> {
        let (c, mo) = (self.c, &self.c.motion);
        let mut x = (WIN_W - CHIP_IN - slots.iter().map(|s| s.1).sum::<f32>()) / 2.0 + CHIP_IN;
        let mut shown = Vec::new();
        for (k, slot) in slots {
            if chips.iter().any(|c| c.0 == *k) {
                shown.push((*k, rect(x, SHADOW + CHIP_IN, (slot - CHIP_IN).max(0.0), PILL_H - 2.0 * CHIP_IN)));
            }
            x += slot;
        }
        mo.ghosts(c, "chipy", shape, shown.iter().map(|(k, r)| (*k as u64, *r)).collect())?;
        for (k, r) in shown {
            let a = a * mo.from((k, "widoczny"), 0.0, 1.0, FX);
            c.clip(r, || self.chip(k, r, label, timer, a))?;
        }
        Ok(())
    }

    fn chip(&self, chip: Chip, r: Rect, label: &str, timer: Option<&str>, a: f32) -> Result<()> {
        let (c, f, pal) = (self.c, self.f, &self.c.pal);
        let h = r.bottom - r.top;
        c.fill(r, h / 2.0, pal.card, a)?;
        let ic = rect(r.left + 10.0, r.top, 18.0, h);
        let after = Rect { left: r.left + 34.0, ..r };
        match chip {
            Chip::Media => {
                self.cover_at(rect(r.left + 4.0, r.top + (h - MINI) / 2.0, MINI, MINI), MINI / 2.0, a)?;
                // Nowa linijka albo tytuł wjeżdża od dołu, a stara gaśnie.
                let r = Rect { left: r.left + 4.0 + MINI + 8.0, right: r.right - 10.0, ..r };
                c.motion.swap(c, "napis", motion::key(label) as i64, r, |_| (0.0, PILL_SLIDE), || c.text(label, BODY, r, pal.on_card, a, LEFT))
            }
            Chip::Timer => {
                c.glyph(icons::TIMER, icon_fill(18.0), ic, pal.on_card, a)?;
                c.text(timer.unwrap_or(""), STRONG, after, pal.on_card, a, LEFT)
            }
            Chip::Claude => {
                c.glyph(icons::SMART_TOY, icon_fill(18.0), ic, pal.on_card, a)?;
                let mut x = after.left + 2.0;
                for s in f.claude {
                    self.session_dot(s.state, x, r.top + h / 2.0, true, a)?;
                    x += dot_width(s.state) + DOT_GAP;
                }
                Ok(())
            }
            Chip::Date => {
                c.text(f.date, BODY, Rect { left: r.left + 14.0, ..r }, pal.on_card, a, LEFT)?;
                self.time_pill(r.right - 4.0, r.top + 4.0, h - 8.0, a)
            }
        }
    }

    fn time_w(&self) -> Result<f32> {
        Ok(self.c.width(self.f.clock, STRONG)? + 22.0)
    }

    /// Godzina w jasnej pigułce, dosunięta do prawej – ta sama w pasku i w karcie.
    fn time_pill(&self, right: f32, top: f32, h: f32, a: f32) -> Result<()> {
        let (c, w) = (self.c, self.time_w()?);
        let r = rect(right - w, top, w, h);
        c.fill(r, h / 2.0, c.pal.bright, a)?;
        c.text(self.f.clock, STRONG, r, c.pal.on_bright, a, MID)
    }

    /// Stan sesji Claude'a. Różni się też kształtem, nie tylko kolorem: pracuje – kropka, czeka na użytkownika –
    /// kreska, skończył – pusty pierścień.
    fn session_dot(&self, state: State, x: f32, cy: f32, on_card: bool, a: f32) -> Result<()> {
        let (c, p, r) = (self.c, &self.c.pal, rect(x, cy - DOT / 2.0, dot_width(state), DOT));
        let (work, wait, ring) = if on_card { (p.bright_card, p.tertiary_card, p.on_card_variant) } else { (p.bright_surface, p.tertiary_surface, p.outline) };
        match state {
            State::Working => c.fill(r, DOT / 2.0, work, a),
            State::Waiting => c.fill(r, DOT / 2.0, wait, a),
            State::Done => c.stroke(r, DOT / 2.0, ring, a, 1.5),
        }
    }

    /// Okładka; bez niej tło z ikoną nuty.
    fn cover_at(&self, r: Rect, rad: f32, a: f32) -> Result<()> {
        let c = self.c;
        if let Some(b) = self.cover {
            return c.image(b, r, rad, a);
        }
        c.fill(r, rad, c.pal.bright, a)?;
        c.glyph(icons::MUSIC_NOTE, icon_fill((r.right - r.left) * 0.62), r, c.pal.on_bright, a)
    }

    // -------------------------------------------------------------- karta

    /// `t`: ile przejścia z pigułki do karty już minęło.
    fn expanded(&self, shape: Rect, t: f32) -> Result<()> {
        let (c, f, mo, a) = (self.c, self.f, &self.c.motion, ((t - 0.3) / 0.7).max(0.0));
        if f.bare {
            return self.shelf(t, a);
        }
        let (l, w) = (SHADOW + IN, CARD_W - 2.0 * IN);
        let top = rect(l, SHADOW + IN, w, TOP_H);
        c.fill(top, EXP_R - IN, c.pal.card, (t * 2.0).min(1.0))?; // przed treścią, żeby kolor pigułki nie mrugał
        let song = motion::key((&f.media.title, f.media.cover_id)) as i64;
        mo.swap(c, "góra", song, top, |_| (0.0, 0.0), || if f.media.title.is_empty() { self.day(top, a) } else { self.media(top, a) })?;
        self.stats(rect(l + 6.0, top.bottom + 4.0, w - 12.0, STATS_H), a)?;
        self.tool_row(rect(l, top.bottom + 4.0 + STATS_H, w, TOOLS_H), a)?;
        // Stara lista gaśnie w całej dotychczasowej wysokości, a nowa jest od razu w docelowej: odsłania ją krawędź wyspy.
        let area = Rect { left: l, top: SHADOW + EXP_H, right: l + w, bottom: shape.bottom.max(SHADOW + EXP_H + f.panel_h) };
        let slide = if motion::entrance() == Entrance::Slide { -LINE_H } else { 0.0 };
        let list = || mo.swap(c, "lista", f.panel.map_or(-1, |p| p as i64), area, |_| (0.0, slide), || match f.panel {
            Some(p) => self.panel(p, rect(l, SHADOW + EXP_H, w, f.panel_h - IN), a),
            None => Ok(()),
        });
        if slide == 0.0 { list() } else { c.clip(area, list) } // wysuwana spod narzędzi, a nie po nich
    }

    /// Karta otwarta przez przeciągany plik: miejsce na upuszczenie i to, co już leży na półce.
    fn shelf(&self, t: f32, a: f32) -> Result<()> {
        let (c, f, pal) = (self.c, self.f, &self.c.pal);
        let (l, w) = ((WIN_W - SHELF_W) / 2.0 + IN, SHELF_W - 2.0 * IN);
        let zone = rect(l, SHADOW + IN, w, ZONE_H);
        let k = c.motion.to("plik", f.over as u8 as f32, FX);
        let (bg, fg) = (mix(pal.card, pal.bright, k), mix(pal.on_card, pal.on_bright, k));
        c.fill(zone, EXP_R - IN, bg, (t * 2.0).min(1.0))?;
        let label = if f.over { tr("Upuść tutaj", "Drop here") } else { tr("Półka", "Shelf") };
        let x = zone.left + (w - 32.0 - c.width(label, STRONG)?) / 2.0;
        c.glyph(icons::FOLDER, icon_fill(24.0), rect(x, zone.top, 24.0, ZONE_H), fg, a)?;
        c.text(label, STRONG, Rect { left: x + 32.0, ..zone }, fg, a, LEFT)?;
        if f.tools.shelf.is_empty() {
            return Ok(());
        }
        self.panel(Panel::Shelf, rect(l, zone.bottom + IN, w, panel_h(f.tools.shelf.len()) - IN), a)
    }

    fn heat(&self, b: Button) -> (f32, f32) {
        self.m.heat(self.c, b)
    }

    /// Okrągły przycisk z ikoną. `on` to kolor treści powierzchni pod spodem.
    fn icon_button(&self, b: Button, g: &str, size: f32, r: Rect, on: crate::palette::Color, a: f32) -> Result<()> {
        self.m.hits.push(b, r);
        let d = center(r, (r.right - r.left).min(r.bottom - r.top));
        self.c.state(d, 99.0, on, self.heat(b), a)?;
        self.c.glyph(g, icon_fill(size), d, on, a)
    }

    fn media(&self, r: Rect, a: f32) -> Result<()> {
        let (c, f, m, pal) = (self.c, self.f, self.f.media, &self.c.pal);
        let art = rect(r.left + 12.0, r.top + 12.0, COVER, COVER);
        if self.cover.is_some() { self.cover_at(art, 16.0, a)? } else { c.glyph(icons::MUSIC_NOTE, icon_fill(72.0), art, pal.bright_card, a)? }
        let x = r.left + 12.0 + COVER + 16.0;
        let right = r.right - 16.0;
        // Data i godzina w prawym górnym rogu, jak w pigułce.
        let time_l = r.right - 12.0 - self.time_w()?;
        self.time_pill(r.right - 12.0, r.top + 12.0, 26.0, a)?;
        let date_w = c.width(f.date, SMALL)?;
        self.date(rect(time_l - date_w - 20.0, r.top + 12.0, date_w + 16.0, 26.0), f.date, SMALL, MID, a)?;
        let edge = if m.lyrics.is_some() { r.right - LYRICS_W - 12.0 } else { right };
        let text_r = edge.min(time_l - date_w - 32.0);
        c.text(&m.title, TITLE, Rect { left: x, top: r.top + 13.0, right: text_r, bottom: r.top + 37.0 }, pal.on_card, a, LEFT)?;
        c.text(&m.artist, BODY, Rect { left: x, top: r.top + 37.0, right: edge, bottom: r.top + 57.0 }, pal.on_card_variant, a, LEFT)?;
        if let Some(lyrics) = &m.lyrics {
            self.lyrics(lyrics, Rect { left: r.right - LYRICS_W, top: r.top + 44.0, right, bottom: r.bottom - 10.0 }, a)?;
        }
        if m.end > 0 {
            let y = r.top + 78.0;
            let pos = m.position_at(f.now);
            let (el, left) = (mmss(pos), format!("-{}", mmss(m.end - pos)));
            let slot = c.width(&format!("-{}", mmss(m.end)), SMALL)?.max(c.width("-00:00", SMALL)?);
            c.text(&el, SMALL, rect(x, y - 9.0, slot, 18.0), pal.on_card_variant, a, LEFT)?;
            c.text(&left, SMALL, rect(edge - slot, y - 9.0, slot, 18.0), pal.on_card_variant, a, RIGHT)?;
            let (bl, br) = (x + slot + 4.0, edge - slot - 4.0);
            let at = bl + (br - bl) * pos as f32 / m.end as f32;
            // Część już odtworzona się rusza, a w pauzie uspokaja. Reszta jest cienką linią z kropką na końcu.
            let playing = c.motion.to("fala", m.playing as u8 as f32, DEFAULT);
            c.progress(motion::PROGRESS.get(), bl, y, at - bl, playing, f.wave, pal.bright_card, a)?;
            if br - at > 10.0 {
                c.fill(Rect { left: at + 6.0, top: y - 2.0, right: br, bottom: y + 2.0 }, 2.0, pal.on_card, a * 0.24)?;
                c.circle(br - 2.0, y, 2.0, pal.bright_card, a)?;
            }
        }
        let cy = r.top + 118.0;
        let side = |cx: f32| rect(cx - 18.0, cy - 18.0, 36.0, 36.0);
        self.icon_button(Button::Prev, icons::SKIP_PREVIOUS, 24.0, side(x + 16.0), pal.on_card, a)?;
        self.icon_button(Button::Next, icons::SKIP_NEXT, 24.0, side(x + 116.0), pal.on_card, a)?;
        let grow = if f.pressed == Some(Button::Toggle) { -1.5 } else if f.hover == Some(Button::Toggle) { 1.5 } else { 0.0 };
        let grow = c.motion.to("odtwarzanie", grow, FAST);
        self.m.hits.push(Button::Toggle, rect(x + 42.0, cy - 24.0, 48.0, 48.0));
        c.play_back(x + 66.0, cy, 23.0 + grow, f.wave * 0.25, pal.bright, a)?;
        c.glyph(if m.playing { icons::PAUSE } else { icons::PLAY_ARROW }, icon_fill(26.0), side(x + 66.0), pal.on_bright, a)?;
        // Głośność: ikona wycisza, suwak ustawia (klik, przeciąganie, kółko myszy).
        if let Some((v, muted)) = f.volume {
            let g = if muted || v <= 0.0 { icons::VOLUME_OFF } else { icons::VOLUME_UP };
            // Obok tekstu piosenki jest ciaśniej: krótszy suwak nie wchodzi na „następny”.
            let bar_w = if m.lyrics.is_some() { 60.0 } else { 88.0 };
            let bar = rect(edge - bar_w - 4.0, cy - 5.0, bar_w, 10.0);
            self.icon_button(Button::Mute, g, 20.0, rect(bar.left - 42.0, cy - 17.0, 34.0, 34.0), pal.on_card, a)?;
            self.m.hits.push(Button::Volume, Rect { top: cy - 18.0, bottom: cy + 18.0, ..bar });
            let (v, held) = self.m.slider(c, Button::Volume, if muted { 0.0 } else { v });
            c.slider(bar, v, pal.bright_card, mix(pal.card, pal.on_card, 0.24), held, a)?;
        }
        Ok(())
    }

    fn date(&self, r: Rect, s: &str, font: Font, align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT, a: f32) -> Result<()> {
        self.m.hits.push(Button::Date, r);
        self.c.state(r, 99.0, self.c.pal.on_card, self.heat(Button::Date), a)?;
        self.c.text(s, font, Rect { left: r.left + 8.0, right: r.right - 8.0, ..r }, self.c.pal.on_card_variant, a, align)
    }

    /// „Dzień”, gdy nic nie gra: duży zegar i data po lewej, pogoda po prawej, pod spodem prognoza godzinowa.
    fn day(&self, r: Rect, a: f32) -> Result<()> {
        let (c, f, pal) = (self.c, self.f, &self.c.pal);
        c.text(f.clock, clock(56.0), Rect { left: r.left + 20.0, top: r.top + 10.0, right: r.right, bottom: r.top + 66.0 }, pal.bright_text, a, LEFT)?;
        self.date(rect(r.left + 12.0, r.top + 66.0, c.width(f.date_long, BODY)? + 16.0, 24.0), f.date_long, BODY, LEFT, a)?;
        let Some(w) = f.weather else { return Ok(()) };
        let badge = rect(r.right - 20.0 - 56.0, r.top + 16.0, 56.0, 56.0);
        c.cookie(badge.left + 28.0, badge.top + 28.0, 28.0, 9, 0.0, pal.bright, a)?;
        c.glyph(weather::icon(w.code, w.day), icon_fill(32.0), badge, pal.on_bright, a)?;
        let col = Rect { left: r.left + 240.0, right: badge.left - 14.0, ..r };
        c.text(&weather::deg(w.temp), BIG, Rect { top: r.top + 12.0, bottom: r.top + 52.0, ..col }, pal.on_card, a, RIGHT)?;
        c.text(weather::describe(w.code), BODY, Rect { top: r.top + 52.0, bottom: r.top + 72.0, ..col }, pal.on_card_variant, a, RIGHT)?;
        let step = (r.right - r.left - 40.0) / 6.0;
        for (i, h) in w.hours.iter().take(6).enumerate() {
            let cell = rect(r.left + 20.0 + i as f32 * step, r.top + 100.0, step, 18.0);
            c.text(&h.hour, SMALL, cell, pal.on_card_variant, a, LEFT)?;
            let line = Rect { top: cell.bottom, bottom: cell.bottom + 24.0, ..cell };
            c.text(weather::icon(h.code, h.day), icon_fill(18.0), line, pal.bright_card, a, LEFT)?;
            c.text(&weather::deg(h.temp), STRONG, Rect { left: line.left + 24.0, ..line }, pal.on_card, a, LEFT)?;
        }
        Ok(())
    }

    /// Linijki wokół bieżącej, dalsze coraz bledsze. Przy zmianie kolumna przesuwa się o jedną linijkę.
    fn lyrics(&self, lyrics: &crate::lyrics::Lyrics, r: Rect, a: f32) -> Result<()> {
        let (c, f) = (self.c, self.f);
        let cur = f.line.map_or(-1, |i| i as isize);
        // Płynnie tylko o jedną linijkę; przewinięcie utworu skacze od razu.
        let mid = (r.top + r.bottom) / 2.0 + (cur as f32 * LINE_H - c.motion.near("linijka", cur as f32 * LINE_H, 1.5 * LINE_H, DEFAULT));
        c.clip(r, || {
            for d in -2isize..=3 {
                let Some((_, line)) = usize::try_from(cur + d).ok().and_then(|i| lyrics.get(i)) else { continue };
                let y = mid + d as f32 * LINE_H - LINE_H / 2.0;
                let (font, color) = if d == 0 { (STRONG, c.pal.bright_text) } else { (SMALL, c.pal.on_card_variant) };
                // Linijka gaśnie, zanim dojdzie do krawędzi, więc nigdy nie jest ucięta w połowie.
                let off = (y + LINE_H / 2.0 - (r.top + r.bottom) / 2.0).abs() / LINE_H;
                let alpha = (2.0 - off).clamp(0.0, 1.0);
                c.text(line, font, Rect { top: y, bottom: y + LINE_H, ..r }, color, a * alpha, LEFT)?;
            }
            Ok(())
        })
    }

    /// Wskaźniki kołowe CPU, RAM i GPU oraz szybkość sieci, w stałych kolumnach, żeby nic nie skakało.
    fn stats(&self, r: Rect, a: f32) -> Result<()> {
        let (c, st, pal) = (self.c, self.f.stats, &self.c.pal);
        let mut rings = vec![("CPU", st.cpu, icons::MEMORY), ("RAM", Some(st.ram), icons::MEMORY_ALT)];
        if st.gpu.is_some() {
            rings.push(("GPU", st.gpu, icons::DEVELOPER_BOARD));
        }
        let nets = [(st.down, icons::ARROW_DOWNWARD), (st.up, icons::ARROW_UPWARD)];
        let step = (r.right - r.left) / (rings.len() + nets.len()) as f32;
        let mut cell = rect(r.left, r.top, step, r.bottom - r.top);
        let mut next = || {
            let now = cell;
            (cell.left, cell.right) = (cell.right, cell.right + step);
            now
        };
        for (name, v, g) in rings {
            let r = next();
            let (cx, cy) = (r.left + 15.0, (r.top + r.bottom) / 2.0);
            c.arc(cx, cy, 13.0, 1.0, 3.0, pal.surface_container_highest, a)?;
            c.arc(cx, cy, 13.0, v.unwrap_or(0.0) / 100.0, 3.0, if v.is_some_and(|v| v >= 90.0) { pal.tertiary_surface } else { pal.bright_surface }, a)?;
            c.glyph(g, icon(14.0), rect(cx - 10.0, cy - 10.0, 20.0, 20.0), pal.on_surface_variant, a)?;
            c.text(&v.map_or("–".into(), |v| format!("{v:.0}%")), STRONG, Rect { left: cx + 20.0, ..r }, pal.on_surface, a, LEFT)?;
            c.text(name, SMALL, Rect { left: cx + 65.0, ..r }, pal.on_surface_variant, a, LEFT)?;
        }
        for (v, g) in nets {
            let r = next();
            c.glyph(g, icon(18.0), rect(r.left + 2.0, r.top, 20.0, r.bottom - r.top), pal.on_surface_variant, a)?;
            c.text(&v.map_or("–".into(), crate::stats::speed), STRONG, Rect { left: r.left + 28.0, ..r }, pal.on_surface, a, LEFT)?;
        }
        Ok(())
    }

    /// Po lewej listy i czat (z podpisami, bo same ikony nic nie mówiły), po prawej panel boczny i ustawienia.
    fn tool_row(&self, r: Rect, a: f32) -> Result<()> {
        let (c, f, pal) = (self.c, self.f, &self.c.pal);
        let mut x = r.left;
        for (p, g, name, count) in [
            (Panel::Clipboard, icons::CONTENT_PASTE, tr("Schowek", "Clipboard"), 0),
            (Panel::Shelf, icons::FOLDER, tr("Półka", "Shelf"), f.tools.shelf.len()),
            (Panel::Claude, icons::SMART_TOY, "Claude Code", f.claude.len()),
            (Panel::Chat, icons::AUTO_AWESOME, tr("Czat", "Chat"), 0),
        ] {
            let (b, on) = (Button::Tool(p), f.panel == Some(p));
            let count = (count > 0).then(|| count.to_string());
            let count_w = match &count {
                Some(n) => c.width(n, LABEL)? + 8.0,
                None => 0.0,
            };
            let name_w = c.width(name, STRONG)?;
            let b_r = rect(x, r.top, 12.0 + 20.0 + 8.0 + name_w + count_w + 16.0, r.bottom - r.top);
            let (shape, k) = c.motion.flag((b, "wybrany"), on);
            let (bg, fg, rad) = (mix(pal.surface_container_high, pal.card, k), mix(pal.on_surface, pal.on_card, k), lerp(20.0, 14.0, shape));
            self.m.hits.push(b, b_r);
            c.fill(b_r, rad, bg, a)?;
            c.state(b_r, rad, fg, self.heat(b), a)?;
            c.glyph(g, if on { icon_fill(20.0) } else { icon(20.0) }, rect(x + 12.0, r.top, 20.0, r.bottom - r.top), fg, a)?;
            c.text(name, STRONG, Rect { left: x + 40.0, ..b_r }, fg, a, LEFT)?;
            if let Some(n) = count {
                c.text(&n, LABEL, Rect { left: x + 40.0 + name_w + 8.0, ..b_r }, if on { pal.on_card_variant } else { pal.on_surface_variant }, a, LEFT)?;
            }
            x = b_r.right + 6.0;
        }
        let mut x = r.right;
        for (b, g, name) in [(Button::Settings, icons::SETTINGS, tr("Ustawienia", "Settings")), (Button::Side, icons::RIGHT_PANEL_OPEN, tr("Panel", "Panel"))] {
            x -= 40.0;
            self.icon_button(b, g, 20.0, rect(x, r.top, 40.0, 40.0), pal.on_surface, a)?;
            tip(c, name, x + 40.0, r.top - 32.0, a * self.heat(b).0)?;
        }
        Ok(())
    }

    // -------------------------------------------------------------- listy

    fn panel(&self, p: Panel, r: Rect, a: f32) -> Result<()> {
        let f = self.f;
        let empty = |s: &str| self.c.text(s, BODY, r, self.c.pal.on_surface_variant, a, MID);
        match p {
            Panel::Clipboard if f.tools.clips.is_empty() => empty(tr("Skopiowany tekst pojawi się tutaj. Klik wkłada go z powrotem do schowka.", "Copied text shows up here. Click to put it back on the clipboard.")),
            Panel::Shelf if f.tools.shelf.is_empty() => empty(tr("Upuść pliki na wyspę, żeby je tu odłożyć.", "Drop files on the island to keep them here.")),
            Panel::Claude if f.claude.is_empty() => empty(tr("Brak działających sesji Claude Code.", "No Claude Code sessions running.")),
            Panel::Clipboard => self.rows(r, motion::ids(f.tools.clips.iter()), a, |i, r| {
                self.c.text(&crate::tools::one_line(&f.tools.clips[i]), BODY, r, self.c.pal.on_surface, a, LEFT)
            }, |i| (Button::Clip(i), None)),
            Panel::Shelf => self.rows(r, motion::ids(f.tools.shelf.iter()), a, |i, r| self.shelf_row(&f.tools.shelf[i], r, a), |i| (Button::ShelfItem(i), Some(Button::ShelfRemove(i)))),
            Panel::Claude => self.rows(r, (0..f.claude.len() as u64).collect(), a, |i, r| self.session_row(&f.claude[i], r, a), |i| (Button::ClaudeSession(i), None)),
            // Od razu w pełnej wysokości: w trakcie rozwijania odsłania go krawędź wyspy.
            Panel::Chat => {
                let r = Rect { bottom: r.top + f.chat_h - IN, ..r };
                self.c.fade(r, a, || chat::draw(self.c, self.m, r, f.typing))
            }
        }
    }

    /// Lista elementów o numerach `ids` z przewijaniem kółkiem; `row` rysuje treść, `buttons` podaje akcję wiersza i usuwania.
    fn rows(
        &self, r: Rect, ids: Vec<u64>, a: f32,
        row: impl Fn(usize, Rect) -> Result<()>, buttons: impl Fn(u16) -> (Button, Option<Button>),
    ) -> Result<()> {
        let (c, pal, n) = (self.c, &self.c.pal, ids.len());
        let first = self.f.scroll.min(n.saturating_sub(ROWS));
        let line = |i: usize| rect(r.left, r.top + (i - first) as f32 * ROW_H, r.right - r.left, ROW_H);
        let places: Vec<_> = ids.into_iter().enumerate().skip(first).take(ROWS).map(|(i, id)| (id, line(i))).collect();
        // Przewinięcie to nowa lista: wiersze skaczą od razu, zamiast gasnąć i pojawiać się na brzegach.
        let shown = c.motion.list(c, ("wiersze", self.f.panel, first), r, &places, 0.0)?;
        for ((i, (_, line)), (dy, seen)) in places.into_iter().enumerate().zip(shown) {
            let i = i + first;
            c.moved(line, 0.0, dy, seen, || {
                let (open, remove) = buttons(i as u16);
                let mut text = Rect { left: line.left + 12.0, right: line.right - 20.0, ..line };
                let hot = self.m.hover.is_some_and(|h| h == open || Some(h) == remove);
                let heat = self.m.row(c, open, hot);
                if dy != 0.0 {
                    c.fill(line, 0.0, pal.surface, a)?; // jadący wiersz zasłania gasnący, zamiast mieszać napisy
                }
                c.state(line, 12.0, pal.on_surface, heat, a)?;
                if let Some(b) = remove {
                    text.right -= 28.0;
                    let x = rect(line.right - 42.0, line.top, 32.0, ROW_H);
                    if hot {
                        self.m.hits.push(b, x);
                    }
                    c.state(x, 99.0, pal.on_surface_variant, self.heat(b), a * heat.0)?;
                    c.glyph(icons::CLOSE, icon_fill(18.0), x, pal.on_surface_variant, a * heat.0)?;
                }
                self.m.hits.push(open, line);
                row(i, text)
            })?;
        }
        if n > ROWS {
            // Pasek przewijania pokazuje, że jest coś poza listą.
            let (track, k) = (ROWS as f32 * ROW_H - 8.0, ROWS as f32 / n as f32);
            let y = r.top + 4.0 + track * first as f32 / n as f32;
            c.fill(rect(r.right - 6.0, y, 4.0, track * k), 2.0, pal.outline, a * 0.7)?;
        }
        Ok(())
    }

    fn shelf_row(&self, path: &str, r: Rect, a: f32) -> Result<()> {
        let (c, pal) = (self.c, &self.c.pal);
        let p = std::path::Path::new(path);
        c.glyph(if !crate::tools::remote(path) && p.is_dir() { icons::FOLDER } else { icons::DRAFT }, icon(20.0), rect(r.left, r.top, 20.0, ROW_H), pal.on_surface_variant, a)?;
        let name = p.file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        let left = r.left + 30.0;
        let w = c.width(&name, BODY)?.min((r.right - left) * 0.6);
        c.text(&name, BODY, rect(left, r.top, w, ROW_H), pal.on_surface, a, LEFT)?;
        let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        c.text(&dir, SMALL, Rect { left: left + w + 12.0, ..r }, pal.on_surface_variant, a, LEFT)
    }

    /// Stan i ostatnie polecenie sesji; klik wyciąga okno terminala na wierzch.
    fn session_row(&self, s: &Session, r: Rect, a: f32) -> Result<()> {
        let (c, pal) = (self.c, &self.c.pal);
        self.session_dot(s.state, r.left, r.top + ROW_H / 2.0, false, a)?;
        let (state, color) = match s.state {
            State::Working => (tr("pracuje", "working"), pal.on_surface_variant),
            State::Waiting => (tr("czeka na Ciebie", "waiting for you"), pal.tertiary_surface),
            State::Done => (tr("gotowe", "done"), pal.on_surface_variant),
        };
        c.text(&s.label, BODY, Rect { left: r.left + 30.0, right: r.right - 116.0, ..r }, pal.on_surface, a, LEFT)?;
        c.text(state, SMALL, Rect { left: r.right - 108.0, ..r }, color, a, RIGHT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::Hour;

    use chat::{Act, Who};

    fn frame<'a>(media: &'a Media, stats: &'a Stats, tools: &'a Tools) -> Frame<'a> {
        Frame {
            clock: "19:42", media, open: true, thin: false, drag: false, over: false, bare: false, hover: None, pressed: None, now: 0, line: Some(3), date: crate::lang::tr("pon., 21 gru", "Mon, 21 Dec"), date_long: crate::lang::tr("poniedziałek, 21 grudnia", "Wednesday, 30 September"), stats, weather: None,
            panel: None, panel_h: 0.0, chat_h: 520.0, typing: false, scroll: 0, tools,
            volume: Some((0.62, false)), dragged: false, claude: &[], wave: 1.0,
        }
    }

    /// Style paska utworu: kolumny to kolejne chwile, a na końcu pauza; w wierszach krótki i długi utwór.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_paska_utworu() {
        crate::palette::for_tests();
        let mut film = Vec::new();
        for style in ["wave", "bars", "dots", "glow", "line"] {
            for (t, k) in [(0.0, 1.0), (0.5, 1.0), (1.0, 1.0), (1.5, 1.0), (1.5, 0.0)] {
                let mut c = Canvas::new().unwrap();
                c.frame(180.0, 60.0, 1.0, |c| {
                    c.fill(rect(0.0, 0.0, 180.0, 60.0), 12.0, c.pal.card, 1.0)?;
                    for (y, w) in [(15.0, 2.0), (30.0, 40.0), (45.0, 160.0)] {
                        c.progress(motion::Progress::parse(style), 10.0, y, w, k, t, c.pal.bright_card, 1.0)?;
                    }
                    Ok(())
                }).unwrap();
                film.push(shot::image(&c));
            }
        }
        shot::sheet(&film, 5, "45-pasek-utworu");
    }

    #[test]
    fn trafienie_przyciskow() {
        let mut p = Island::new().unwrap();
        let media = Media { title: "Utwór".into(), ..Default::default() };
        let (stats, tools) = (Stats::default(), Tools::default());
        let f = frame(&media, &stats, &tools);
        p.render(&f, 1.0).unwrap();
        for b in [Button::Toggle, Button::Volume, Button::Date, Button::Side, Button::Tool(Panel::Shelf), Button::Tool(Panel::Chat)] {
            let r = p.hits.rect(b).unwrap_or_else(|| panic!("brak {b:?}"));
            assert_eq!(p.hits.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(b));
        }
        assert_eq!(p.hits.at(SHADOW + 3.0, SHADOW + 3.0), None);

        // Najszersza pigułka: długi tytuł, timer i dziesięć sesji nadal mieszczą się w oknie.
        let media = Media { title: "Bardzo długi tytuł utworu, który nie ma końca".into(), ..Default::default() };
        let mut tools = Tools::default();
        tools.timer.toggle();
        let claude: Vec<Session> = (0..10).map(|_| Session::parse("waiting\n1\n\nx\n").unwrap()).collect();
        p.render(&Frame { open: false, media: &media, tools: &tools, claude: &claude, ..f }, 1.0).unwrap();
        assert!(p.shape.left >= SHADOW && p.shape.right <= WIN_W - SHADOW);
    }

    #[test]
    fn pola_klikalne_sa_od_pierwszej_klatki_ruchu() {
        let (mut p, media, stats, tools) = (Island::new().unwrap(), Media::default(), Stats::default(), Tools::default());
        let open = Frame { panel: Some(Panel::Shelf), panel_h: panel_h(1), ..frame(&media, &stats, &tools) };
        let spots = |p: &Island| [Button::Date, Button::Settings, Button::Tool(Panel::Chat)].map(|b| p.hits.rect(b).map(|r| (r.left, r.top, r.right, r.bottom)));
        for entrance in ["grow", "slide", "fade"] {
            motion::test::look("", "", entrance);
            motion::test::set(Level::Off, 1.0);
            p.render(&open, 1.0).unwrap();
            let end = spots(&p);
            motion::test::set(Level::Full, 1.0);
            p.render(&Frame { open: false, panel: None, panel_h: 0.0, ..open }, 1.0).unwrap();
            motion::test::set(Level::Full, 2.0);
            p.render(&Frame { open: false, panel: None, panel_h: 0.0, ..open }, 1.0).unwrap();
            motion::test::set(Level::Full, 2.01);
            p.render(&open, 1.0).unwrap();
            assert!(p.canvas.motion.moving() && (entrance != "grow" || p.shape.bottom - p.shape.top < 80.0), "{entrance}: karta dopiero rusza");
            assert!(end.iter().all(Option::is_some) && spots(&p) == end, "a kliknąć można już wszystko, na docelowych miejscach");
            motion::test::set(Level::Full, 2.02);
            p.render(&Frame { open: false, panel: None, panel_h: 0.0, ..open }, 1.0).unwrap();
            assert_eq!(p.hits.at(WIN_W / 2.0, SHADOW + 20.0), None, "zwijanej karty kliknąć już nie można");
        }
        motion::test::look("", "", "");

        // Kółko przewija listę od razu, bez klatek przejściowych.
        let tools = Tools { clips: (0..9).map(|i| format!("{i}")).collect(), ..Default::default() };
        let list = Frame { panel: Some(Panel::Clipboard), panel_h: panel_h(9), ..frame(&media, &stats, &tools) };
        for (t, scroll, moving) in [(2.03, 0, true), (5.0, 0, false), (5.1, 1, false)] {
            motion::test::set(Level::Full, t);
            p.render(&Frame { scroll, ..list }, 1.0).unwrap();
            assert_eq!(p.canvas.motion.moving(), moving, "przewinięcie {scroll} w {t} s");
        }
    }

    /// Zmiana kolorów przenika, ale stary obraz nie może zostać pod kształtem, który zaczął się ruszać, ani wrócić po ukryciu.
    #[test]
    fn dawne_kolory_nie_zostaja_pod_nowym_ksztaltem() {
        let (mut p, media, stats, tools) = (Island::new().unwrap(), Media::default(), Stats::default(), Tools::default());
        let open = frame(&media, &stats, &tools);
        let closed = Frame { open: false, ..open };
        let at = |p: &mut Island, t: f64, f: &Frame| {
            motion::test::set(Level::Full, t);
            p.render(f, 1.0).unwrap();
        };
        motion::test::look("", "", "");
        let color = |c| crate::palette::colors_for_tests(Some(material_colors::color::Rgb::new(c, 0x6F, 0x4A)));
        color(0x7A);
        at(&mut p, 1.0, &open);
        color(0x1F);
        at(&mut p, 3.0, &open);
        assert!(p.canvas.motion.moving(), "kolory przenikają");
        for i in 0..10 {
            at(&mut p, 3.02 + i as f64 / 90.0, &closed);
        }
        let below = unsafe { *p.canvas.bits.add(((SHADOW + EXP_H - 20.0) as usize * p.canvas.size().cx as usize + 100) * 4 + 3) };
        assert!(p.shape.bottom < SHADOW + EXP_H - 40.0 && below == 0, "resztka dawnej karty: {below}");
        at(&mut p, 5.0, &open);
        at(&mut p, 7.0, &open);
        p.canvas.motion.reset();
        color(0x7A);
        at(&mut p, 9.0, &closed);
        assert!(!p.canvas.motion.moving(), "po grze od razu nowe kolory");
        motion::test::CLOCK.set(Some((Level::Off, None)));
    }

    /// Każdy styl i wejście: odbicie nie dotyka brzegu okna (tam byłoby ucięte), a po ruchu nie zostaje ani karta, ani duża bitmapa.
    #[test]
    fn ruch_miesci_sie_w_oknie_i_nic_nie_zostawia() {
        let (mut p, media, stats, tools) = (Island::new().unwrap(), Media { title: "Tytuł".into(), ..Default::default() }, Stats::default(), Tools::default());
        chat::sample(0, &[], false, false, "");
        let chat = Frame { panel: Some(Panel::Chat), panel_h: 440.0, chat_h: 440.0, ..frame(&media, &stats, &tools) };
        let list = Frame { panel: Some(Panel::Clipboard), panel_h: panel_h(ROWS), ..chat };
        let card = Frame { panel: None, panel_h: 0.0, ..chat };
        let closed = Frame { open: false, ..card };
        let mut now = 1.0;
        for (style, entrance) in ["", "snappy", "bouncy", "calm"].iter().flat_map(|s| ["grow", "slide", "fade"].map(|e| (*s, e))) {
            motion::test::look(style, "", entrance);
            p.canvas.motion.reset();
            // Pełne przejścia, a na końcu zawrócone po kilku klatkach.
            for (f, frames) in [(&closed, 1), (&chat, 50), (&card, 50), (&list, 50), (&closed, 50), (&card, 5), (&closed, 3), (&chat, 6), (&closed, 50)] {
                for i in 0..frames {
                    now += 1.0 / 45.0;
                    motion::test::set(Level::Full, now);
                    p.render(f, 1.0).unwrap();
                    let (w, h, px) = (p.canvas.size().cx as usize, p.canvas.size().cy as usize, p.canvas.pixels());
                    let solid = |x: usize, y: usize| px[(y * w + x) * 4 + 3] > 0;
                    assert!(!(0..h).any(|y| solid(0, y) || solid(w - 1, y)) && !(0..w).any(|x| solid(x, h - 1)), "{style} {entrance}, klatka {i}: ucięte");
                }
                assert!(frames < 50 || !p.canvas.motion.moving(), "{style} {entrance}: ruch się nie kończy");
            }
            assert!(p.card.is_none() && p.canvas.size().cy as f32 == WIN_H + BOUNCE_H, "{style} {entrance}: została duża bitmapa");
            let last = p.canvas.pixels().to_vec();
            p.canvas.motion.reset();
            p.render(&closed, 1.0).unwrap();
            assert!(last == p.canvas.pixels(), "{style} {entrance}: zostały stare piksele");
        }
        // Inna, niższa lista w połowie zjeżdżania: karta jedzie dalej bez skoku.
        motion::test::look("", "", "slide");
        let mut bottom = 0i32;
        for (i, f) in [&closed; 60].into_iter().chain([&chat; 8]).chain([&card; 30]).enumerate() {
            now += 1.0 / 90.0;
            motion::test::set(Level::Full, now);
            p.render(f, 1.0).unwrap();
            let (w, h, px) = (p.canvas.size().cx as usize, p.canvas.size().cy as usize, p.canvas.pixels());
            let low = (0..h).rev().find(|y| px[(y * w + 60) * 4 + 3] == 255).unwrap_or(0) as i32;
            assert!(i < 61 || (low - bottom).abs() < 60, "klatka {i}: {bottom} → {low}");
            bottom = low;
        }
        motion::test::look("", "", "");
        motion::test::CLOCK.set(Some((Level::Off, None)));
    }

    #[test]
    fn stary_panel_nie_wystaje_poza_rog() {
        let (mut p, media, stats, tools) = (Island::new().unwrap(), Media::default(), Stats::default(), Tools::default());
        let tall = Frame { panel: Some(Panel::Chat), panel_h: 520.0, chat_h: 520.0, ..frame(&media, &stats, &tools) };
        let small = Frame { panel: Some(Panel::Claude), panel_h: panel_h(1), ..tall };
        let corner = |p: &Island| {
            let (x, y) = (p.shape.left as usize + 9, p.shape.bottom as usize - 2); // już za zaokrągleniem, a jeszcze w polu treści
            unsafe { *p.canvas.bits.add((y * p.canvas.size().cx as usize + x) * 4 + 3) }
        };
        for level in [Level::Reduced, Level::Full] {
            motion::test::set(Level::Off, 1.0);
            p.render(&small, 1.0).unwrap();
            let clean = corner(&p);
            motion::test::set(level, 2.0);
            p.render(&tall, 1.0).unwrap();
            motion::test::set(level, 4.0);
            p.render(&tall, 1.0).unwrap();
            for i in 0..20 {
                motion::test::set(level, 4.01 + i as f64 * 0.01);
                p.render(&small, 1.0).unwrap();
                assert!(corner(&p).abs_diff(clean) < 12, "{level:?}, klatka {i}: {} zamiast {clean}", corner(&p));
            }
        }
    }

    #[test]
    fn czat_miesci_sie_na_kazdym_ekranie() {
        let mut p = Island::new().unwrap();
        let (media, stats, tools) = (Media::default(), Stats::default(), Tools::default());
        p.render(&frame(&media, &stats, &tools), 1.0).unwrap();
        let closed = p.canvas.size().cy;
        // Miejsce od góry wyspy do dołu ekranu 1080 i 712 punktów (z paskiem zadań i bez), a na końcu mniej niż minimum.
        for (free, h) in [(1016.0, 520.0), (696.0, 440.0), (648.0, 392.0), (400.0, 240.0)] {
            assert_eq!(chat_h(free), h);
            chat::sample(0, &[(Who::User, "a"), (Who::Model, "b")], false, false, &"długi szkic ".repeat(200));
            let f = Frame { panel: Some(Panel::Chat), panel_h: h, chat_h: h, typing: true, ..frame(&media, &stats, &tools) };
            p.render(&f, 1.0).unwrap();
            assert_eq!(p.shape.bottom, SHADOW + EXP_H + h);
            assert!(p.canvas.size().cy as f32 > p.shape.bottom + SHADOW, "jest miejsce na przestrzelenie sprężyny");
            let at = |a| p.hits.rect(Button::Chat(a)).unwrap_or_else(|| panic!("brak {a:?} przy {h}"));
            let (tabs, input, send) = (at(Act::Agent(0)), at(Act::Input), at(Act::Send));
            assert!(tabs.top >= p.hits.rect(Button::Tool(Panel::Chat)).unwrap().bottom);
            assert!(input.top > tabs.bottom + 24.0 && input.bottom <= p.shape.bottom - IN && send.bottom == input.bottom);
            for (a, r) in [(Act::Input, input), (Act::Send, send), (Act::New, at(Act::New))] {
                assert_eq!(p.hits.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(Button::Chat(a)));
            }
        }
        p.render(&frame(&media, &stats, &tools), 1.0).unwrap();
        assert_eq!(p.canvas.size().cy, closed, "po zamknięciu czatu wraca mała bitmapa");
    }

    /// Zrzuty stanów wyspy do oceny bez klikania po ekranie: `cargo test --release -- --ignored zrzuty`,
    /// pliki BMP w %TEMP%\featherdeck-zrzuty. `COLOR=#7A1420` podstawia inny kolor (styl Exact).
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_wyspy() {
        crate::palette::for_tests();
        let mut p = Island::new().unwrap();
        let mut tools = Tools::default();
        tools.clips = (0..9).map(|i| format!("Skopiowany tekst numer {i}: https://lrclib.net/api/get")).collect();
        tools.shelf = vec![r"C:\Windows\notepad.exe".into(), r"C:\Windows\System32".into()];
        tools.timer.toggle();
        let mut stats = Stats::default();
        stats.sample();
        std::thread::sleep(std::time::Duration::from_millis(300));
        stats.sample();
        let weather = Weather {
            temp: 6.2, code: 61, day: false,
            hours: (20..26).map(|h| Hour { hour: format!("{}:00", h % 24), temp: 5.0 - (h - 20) as f64, code: [3, 61, 71, 0, 2, 45][h - 20], day: false }).collect(),
        };
        let media = Media { title: "Jak powstają zorze polarne i skąd ich barwy".into(), artist: "Przykładowy kanał".into(), playing: true, position: 3_000_000_000, end: 18_000_000_000, ..Default::default() };
        let lyrics = (0..8).map(|i| (i * 10_000_000, format!("Linijka tekstu piosenki {i}"))).collect::<Vec<_>>();
        let song = Media { title: "Pierwszy śnieg".into(), artist: "Przykładowy zespół i goście".into(), lyrics: Some(std::sync::Arc::new(lyrics)), ..media.clone() };
        let none = Media::default();
        let claude: Vec<Session> = [("working", "Dodaj nową funkcję do paska narzędzi"), ("waiting", "Popraw eksport do PDF"), ("done", "projekt")]
            .iter()
            .map(|(s, l)| Session::parse(&format!("{s}\n1\n\n{l}\n")).unwrap())
            .collect();
        let cases: [(&str, &Media, bool, Option<Panel>, Option<Button>); 8] = [
            ("1-pigulka", &media, false, None, None),
            ("2-pigulka-spokoj", &none, false, None, None),
            ("3-multimedia", &media, true, None, None),
            ("4-tekst-piosenki", &song, true, None, Some(Button::Side)),
            ("5-dzien", &none, true, None, None),
            ("6-schowek", &media, true, Some(Panel::Clipboard), Some(Button::Clip(1))),
            ("7-polka", &none, true, Some(Panel::Shelf), Some(Button::ShelfItem(0))),
            ("8-claude", &song, true, Some(Panel::Claude), None),
        ];
        for (name, m, open, panel, hover) in cases {
            let rows = match panel { Some(Panel::Clipboard) => tools.clips.len(), Some(Panel::Shelf) => tools.shelf.len(), _ => claude.len() };
            let f = Frame {
                open, hover, weather: Some(&weather), panel, panel_h: panel.map_or(0.0, |_| panel_h(rows)), claude: &claude,
                ..frame(m, &stats, &tools)
            };
            timed(&mut p, &f, name);
        }

        let ask = (Who::User, "Jak policzyć pole trójkąta, gdy znam trzy boki?");
        let heron = (Who::Model, "Użyj **wzoru Herona**. Dla boków a, b, c:\n- policz p = (a + b + c) / 2\n- pole to √(p(p − a)(p − b)(p − c))\n\nPrzykład: dla boków 3, 4, 5 mamy p = 6, więc pole to √(6·3·2·1) = **6**.");
        let code = (Who::Model, "Tak, wystarczy pętla:\n```rust\nfn heron(a: f64, b: f64, c: f64) -> Option<f64> {\n    let p = (a + b + c) / 2.0;\n    let s = p * (p - a) * (p - b) * (p - c);\n    (s > 0.0).then(|| s.sqrt())\n}\n```\nDla boków, z których nie da się złożyć trójkąta, zwraca `None`.");
        let long = [ask, heron, (Who::User, "A gdy trójkąt nie istnieje?"), (Who::Model, "Wtedy pod pierwiastkiem wychodzi liczba ujemna albo zero. Trójkąt istnieje tylko wtedy, gdy każdy bok jest krótszy od sumy dwóch pozostałych, więc sprawdź to przed liczeniem."),
            (Who::User, "Napisz to w Ruście, najlepiej tak, żeby funkcja sama rozpoznawała boki, z których trójkąta nie ma, i nie zwracała wtedy żadnej liczby"), code];
        let half = [ask, (Who::Model, "Użyj **wzoru Herona**. Dla boków a, b, c:\n- policz p = (a + b")];
        let waiting = [ask, (Who::Model, "")];
        let failed = [(Who::Error, crate::lang::tr("Ollama nie działa. Uruchom ją z menu Start i wyślij wiadomość jeszcze raz.", "Ollama isn’t running. Start it from the Start menu and send the message again."))];
        let draft = "Druga wiadomość pisana w tej samej chwili, w kilku linijkach, z przykładem do sprawdzenia:\n\nboki 5, 12, 13\nboki 1, 2, 9\n\nKtóre z nich tworzą trójkąt i jakie ma on pole?";
        let (gemma, sonnet) = (0, 1);
        let chats: [(&str, &Media, usize, &[(Who, &str)], bool, &str, Option<Act>, f32); 10] = [
            ("40-czat-pusty", &none, gemma, &[], false, "", None, 520.0),
            ("41-czat-pusty-niski", &media, sonnet, &[], true, "", None, 392.0),
            ("42-czat-dlugi", &song, gemma, &long, false, "", Some(Act::Copy(5)), 520.0),
            ("43-czat-szkic", &media, sonnet, &long[..4], false, draft, None, 520.0),
            ("44-czat-pisze", &media, gemma, &half, true, "A gdy", Some(Act::Stop), 520.0),
            ("45-czat-czeka", &none, gemma, &waiting, true, "", None, 520.0),
            ("46-czat-blad", &none, gemma, &failed, false, ask.1, Some(Act::Send), 520.0),
            ("47-czat-niski", &media, gemma, &long, false, draft, Some(Act::New), 440.0),
            ("48-czat-najnizszy", &media, gemma, &long, false, "", None, 392.0),
            ("48a-czat-minimum", &none, sonnet, &[], true, "", None, 240.0),
        ];
        for (name, m, agent, msgs, flag, text, hover, h) in chats {
            chat::sample(agent, msgs, flag && !msgs.is_empty(), flag && msgs.is_empty(), text);
            let f = Frame {
                hover: hover.map(Button::Chat), weather: Some(&weather), panel: Some(Panel::Chat), panel_h: h, chat_h: h, typing: name != "42-czat-dlugi",
                claude: &claude, ..frame(m, &stats, &tools)
            };
            timed(&mut p, &f, name);
        }

        use chat::{image::tests::sample as photo, tests::{dress, six}};
        let (wide, tall) = (photo(400, 200), photo(200, 500));
        let refused = [ask, heron, (Who::Error, crate::lang::tr("Model gemma4:12b nie widzi obrazów. Usuń obraz albo wybierz innego agenta.", "The model gemma4:12b can’t see images. Remove the image or choose another agent."))];
        let shown = [ask, heron, (Who::User, "Co jest na tych obrazach?"), (Who::Model, "Na obu lewa połowa jest czerwona, a prawa niebieska.")];
        let only = [(Who::User, ""), (Who::Model, "Dwa kolory.")];
        type Case<'a> = (&'a str, usize, &'a [(Who, &'a str)], &'a str, usize, usize, usize, &'a str, Option<Act>, f32);
        let cases: [Case; 8] = [
            // nazwa, agent, rozmowa, szkic, obrazy szkicu, wczytywane, wysłane, uwaga, najechanie, wysokość
            ("49-agenci-pierwszy", 0, &[], "", 0, 0, 0, "", None, 520.0),
            ("49a-agenci-dlugi", 2, &[heron], "", 0, 0, 0, "", Some(Act::Agent(3)), 520.0),
            ("49b-agenci-ostatni", 5, &[], "", 0, 0, 0, "", Some(Act::Attach), 520.0),
            ("49c-obrazy-szkicu", 1, &long[..4], "Co jest na tych obrazach?", 3, 1, 0, "", Some(Act::Detach(1)), 520.0),
            ("49d-obrazy-wyslane", 1, &shown, "", 0, 0, 2, "", None, 520.0),
            ("49e-obraz-bez-tekstu", 4, &only, "", 0, 0, 1, "Nie udało się otworzyć: zdjęcie z wakacji.heic", None, 520.0),
            ("49f-blad-obrazu", 0, &refused, "Co tu widać?", 1, 0, 0, "", None, 520.0),
            ("49g-obrazy-najnizszy", 3, &[], "", 2, 0, 0, crate::lang::tr("Jedna wiadomość mieści 4 obrazy.", "A message can hold 4 images."), None, 240.0),
        ];
        for (name, at, msgs, text, draft, loading, sent, note, hover, h) in cases {
            dress(six(), vec![], vec![], 0, "");
            chat::sample(at, msgs, false, false, text);
            let some = |n: usize| [&wide, &tall].into_iter().cycle().take(n).cloned().collect::<Vec<_>>();
            dress(six(), some(draft), some(sent), loading, note);
            let f = Frame { hover: hover.map(Button::Chat), panel: Some(Panel::Chat), panel_h: h, chat_h: h, typing: true, claude: &claude, ..frame(&media, &stats, &tools) };
            timed(&mut p, &f, name);
        }
    }

    /// Wielu agentów: wybrany zawsze widać w całości, kółko pokazuje resztę, a pola klikalne nie wychodzą pod przycisk nowej rozmowy.
    #[test]
    fn wielu_agentow_przewija_sie() {
        let (mut p, media, stats, tools) = (Island::new().unwrap(), Media::default(), Stats::default(), Tools::default());
        chat::tests::dress(chat::tests::six(), vec![], vec![], 0, "");
        let f = Frame { panel: Some(Panel::Chat), panel_h: 440.0, chat_h: 440.0, ..frame(&media, &stats, &tools) };
        let spot = |p: &Island, i| p.hits.rect(Button::Chat(Act::Agent(i))).map(|r| r.right - r.left);
        for i in 0..6 {
            chat::sample(i, &[], false, false, "");
            p.render(&f, 1.0).unwrap();
            let (r, new) = (p.hits.rect(Button::Chat(Act::Agent(i as u16))).unwrap(), p.hits.rect(Button::Chat(Act::New)).unwrap());
            assert!(r.right - r.left > 70.0 && r.right < new.left, "agent {i}: {r:?}");
            for j in 0..6 {
                assert!(p.hits.rect(Button::Chat(Act::Agent(j))).is_none_or(|r| r.right < new.left && r.left >= SHADOW), "agent {j}");
            }
        }
        assert!(spot(&p, 0).is_none(), "pierwszy schowany");
        chat::scroll_agents(-5000.0);
        p.render(&f, 1.0).unwrap();
        assert!(spot(&p, 0).is_some() && spot(&p, 5).is_none(), "kółko wraca na początek i tam się zatrzymuje");
        chat::scroll_agents(80.0);
        p.render(&f, 1.0).unwrap();
        assert!(spot(&p, 0).unwrap() < 70.0, "pierwszy częściowo za krawędzią");
    }

    /// Arkusze klatek ruchu wyspy: rząd to jedno przejście. Na końcu każdego obraz musi być taki sam jak bez animacji.
    /// Klatki do filmu w README, na zmyślonych danych: `JEZYK=en cargo test klatki -- --ignored`, potem `python tools/gif.py`.
    #[test]
    #[ignore = "klatki do filmu w README"]
    fn klatki_filmu() {
        const FPS: usize = 15;
        let colors = [[0x7A, 0x5C, 0xE0], [0x1F, 0x8A, 0x70], [0xE0, 0x7A, 0x2F]].map(|[r, g, b]| material_colors::color::Rgb::new(r, g, b));
        crate::palette::colors_for_tests(Some(colors[0]));
        let mut p = Island::new().unwrap();
        let pixels = (0..96 * 96).flat_map(|i| {
            let (x, y) = ((i % 96) as f32 / 95.0, (i / 96) as f32 / 95.0);
            let sun = (((x - 0.5).powi(2) + (y - 0.62).powi(2)).sqrt() < 0.22 && y < 0.62) as u8 as f32;
            [(150.0 - 90.0 * y + 20.0 * sun) as u8, (70.0 + 60.0 * y + 90.0 * sun) as u8, (110.0 + 120.0 * y + 25.0 * sun).min(255.0) as u8, 255]
        });
        let words = ["Lights are coming on below", "And the river takes them slow", "One by one they learn to glow", "Hold the evening, let it go", "Every window has a song", "We were humming all along"];
        let song = Media {
            title: "Slow River Lights".into(), artist: "Paper Harbour".into(), playing: true, position: 730_000_000, end: 2_140_000_000, updated: 1,
            lyrics: Some(std::sync::Arc::new(words.iter().enumerate().map(|(i, w)| (700_000_000 + i as i64 * 25_000_000, w.to_string())).collect())),
            cover: Some(std::sync::Arc::new(crate::media::Cover { w: 96, h: 96, pixels: pixels.collect() })), cover_id: 7, ..Default::default()
        };
        let tools = Tools { clips: ["https://example.com/recipe", "Meeting moved to 3 pm", "Milk, bread, coffee"].map(String::from).to_vec(), ..Default::default() };
        let none = Tools::default();
        // Sekunda, od której obowiązuje stan: (kreska, otwarta, lista, kolor).
        let scenes = [
            (0.0, true, false, None, 0), (1.6, false, false, None, 0), (3.0, false, true, None, 0), (5.2, false, true, Some(Panel::Clipboard), 0),
            (7.0, false, true, None, 0), (8.0, false, true, None, 1), (9.4, false, true, None, 2), (10.8, false, true, None, 0),
            (12.2, false, false, None, 0), (13.0, true, false, None, 0),
        ];
        let mut now = 1.0;
        for i in 0..14 * FPS {
            let t = i as f64 / FPS as f64;
            let &(_, thin, open, panel, color) = scenes.iter().rfind(|s| s.0 <= t).unwrap();
            crate::palette::colors_for_tests(Some(colors[color]));
            let at = 1 + (t * 1e7) as i64;
            let mut stats = Stats::default();
            (stats.cpu, stats.ram, stats.gpu) = (Some(7.0 + (t as i32 % 3) as f32), 41.0, Some(4.0));
            (stats.down, stats.up) = (Some(320_000.0), Some(18_000.0));
            let line = song.lyrics.as_ref().and_then(|l| crate::lyrics::line_at(l, song.position_at(at)));
            let f = Frame {
                thin, open, panel, panel_h: if panel.is_some() { panel_h(3) } else { 0.0 }, line, now: at, wave: t as f32, hover: None,
                date: "Mon, 21 Dec", date_long: "Monday, 21 December", ..frame(&song, &stats, if panel.is_some() { &tools } else { &none })
            };
            let film = shot::film(&mut p, Level::Full, &mut now, &[1000 / FPS as u32], |p| { p.render(&f, 1.25).unwrap(); &p.canvas });
            drop(film);
            shot::raw(&p.canvas, &format!("wyspa-{i:03}"));
        }
    }

    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_ruchu_wyspy() {
        crate::palette::for_tests();
        const AT: [u32; 7] = [0, 33, 67, 100, 167, 250, 1500]; // najwolniejszy styl i tempo kończą ruch przed 1,4 s
        let mut p = Island::new().unwrap();
        let (stats, none, mut now) = (Stats::default(), Media::default(), 1.0);
        let tools = Tools { clips: (0..6).map(|i| format!("Skopiowany tekst numer {i}")).collect(), ..Default::default() };
        let lyrics = (0..8).map(|i| (i * 10_000_000, format!("Linijka tekstu piosenki {i}"))).collect::<Vec<_>>();
        let media = Media { title: "Jak powstają zorze polarne".into(), artist: "Przykładowy kanał".into(), end: 18_000_000_000, ..Default::default() };
        let song = Media { title: "Pierwszy śnieg".into(), cover_id: 1, lyrics: Some(std::sync::Arc::new(lyrics)), ..media.clone() };
        let claude = [Session::parse("working\n1\n\nDodaj status\n").unwrap()];
        chat::sample(0, &[(Who::User, "Jak policzyć pole trójkąta?"), (Who::Model, "Użyj wzoru Herona.")], false, false, "");
        let end = |p: &mut Island, f: &Frame, last: &shot::Image, name: &str| {
            p.canvas.motion.reset();
            p.render(f, 1.0).unwrap();
            assert!(*last == shot::image(&p.canvas), "{name}: po ruchu zostały stare piksele");
        };
        let mut step = |p: &mut Island, level, f: &Frame, at: &[u32], name: &str| {
            let out = shot::film(p, level, &mut now, at, |p| { p.render(f, 1.0).unwrap(); &p.canvas });
            if at.last() == Some(&1500) {
                assert!(!p.canvas.motion.moving(), "{name}: ruch się nie kończy");
                end(p, f, out.last().unwrap(), name);
            }
            out
        };
        use Level::{Full, Reduced};
        let base = |media, open, panel: Option<Panel>, tools| {
            let panel_h = match panel { Some(Panel::Chat) => 440.0, Some(Panel::Clipboard) => panel_h(ROWS), Some(_) => panel_h(1), None => 0.0 };
            Frame { open, panel, panel_h, chat_h: 440.0, claude: &claude, ..frame(media, &stats, tools) }
        };
        for (level, name) in [(Full, "60-ruch-wyspa"), (Reduced, "61-ruch-wyspa-ograniczony")] {
            let clip = |i| Some(Button::Clip(i));
            let rows = [
                (base(&media, true, None, &tools), "rozwinięcie"),
                (Frame { hover: clip(1), ..base(&media, true, Some(Panel::Clipboard), &tools) }, "schowek"),
                (base(&media, true, Some(Panel::Chat), &tools), "czat"),
                (base(&song, true, Some(Panel::Claude), &tools), "sesje i inny utwór"),
                (base(&song, false, None, &tools), "zwinięcie"),
                (Frame { line: Some(4), claude: &[], ..base(&song, false, None, &tools) }, "następna linijka i koniec sesji"),
                (base(&none, false, None, &tools), "koniec muzyki"),
            ];
            step(&mut p, level, &base(&media, false, None, &tools), &[1500], "start");
            let film: Vec<_> = rows.iter().flat_map(|(f, name)| step(&mut p, level, f, &AT, name)).collect();
            shot::sheet(&film, AT.len(), name);
        }
        // Przerwane w połowie: rozwijanie zawrócone, potem zmiana listy w trakcie rozwijania.
        let (closed, open) = (base(&media, false, None, &tools), base(&media, true, Some(Panel::Clipboard), &tools));
        step(&mut p, Full, &closed, &[1500], "start");
        let mut film = step(&mut p, Full, &open, &[0, 33, 67, 100], "otwarcie");
        film.extend(step(&mut p, Full, &closed, &[0, 33, 67, 133, 1500], "zawrócone zwijanie"));
        film.extend(step(&mut p, Full, &open, &[0, 33, 67, 100], "otwarcie"));
        film.extend(step(&mut p, Full, &base(&media, true, Some(Panel::Claude), &tools), &[0, 33, 67, 133, 1500], "inna lista w trakcie"));
        shot::sheet(&film, 9, "62-ruch-przerwany");
        // Pigułka kurczy się do kreski, wraca, a z kreski otwiera się od razu karta.
        let thin = Frame { thin: true, ..base(&media, false, None, &tools) };
        step(&mut p, Full, &closed, &[1500], "start");
        let mut film = step(&mut p, Full, &thin, &AT, "kreska");
        film.extend(step(&mut p, Full, &closed, &AT, "pigułka"));
        step(&mut p, Full, &thin, &[1500], "kreska");
        film.extend(step(&mut p, Full, &base(&media, true, None, &tools), &AT, "karta z kreski"));
        shot::sheet(&film, AT.len(), "64-ruch-kreska");
        // Przeciągany plik: kreska rośnie w pasek, pasek otwiera pustą półkę, przybywa plik, a po odjechaniu wraca kreska.
        let (none, two) = (Tools::default(), Tools { shelf: vec![r"C:\Zdjęcia\wakacje.jpg".into(), r"D:\Szkoła\notatki.pdf".into()], ..Default::default() });
        let strip = Frame { drag: true, tools: &none, ..thin };
        let wait = Frame { thin: false, open: true, bare: true, over: true, panel: Some(Panel::Shelf), ..strip };
        let full = Frame { over: false, drag: false, tools: &two, panel_h: panel_h(two.shelf.len()), ..wait };
        step(&mut p, Full, &thin, &[1500], "kreska");
        let film: Vec<_> = [(strip, "pasek"), (wait, "plik nad paskiem"), (full, "upuszczony"), (Frame { bare: true, tools: &two, ..thin }, "odjechanie")]
            .iter().flat_map(|(f, name)| step(&mut p, Full, f, &AT, name)).collect();
        shot::sheet(&film, AT.len(), "65-ruch-plik");
        // Usunięty i nowy wiersz listy.
        let fewer = Tools { clips: tools.clips.iter().enumerate().filter(|c| c.0 != 1).map(|c| c.1.clone()).collect(), ..Default::default() };
        step(&mut p, Full, &base(&media, true, Some(Panel::Clipboard), &tools), &[1500], "lista");
        let mut film = step(&mut p, Full, &base(&media, true, Some(Panel::Clipboard), &fewer), &AT, "usunięty wiersz");
        film.extend(step(&mut p, Full, &base(&media, true, Some(Panel::Clipboard), &tools), &AT, "nowy wiersz"));
        shot::sheet(&film, AT.len(), "63-ruch-lista");
    }

    fn timed(p: &mut Island, f: &Frame, name: &str) {
        let t = std::time::Instant::now();
        for _ in 0..20 {
            p.render(f, 1.0).unwrap();
        }
        eprintln!("{name}: {:.2} ms na klatkę", t.elapsed().as_secs_f64() * 50.0);
        shot::save(&p.canvas, name);
    }
}
