//! Wspólna warstwa rysowania wszystkich okien Featherdecka: Direct2D w trybie programowym (bez sterownika GPU
//! w procesie) do bitmapy okna warstwowego, fonty, kształty Material 3. Wymiary w DIP.

use crate::{motion::{self, FX_SLOW, Motion, Play, Progress, Value}, palette::{Color, Palette}};
use std::{cell::{Cell, RefCell}, collections::HashMap, mem::ManuallyDrop, rc::Rc};
pub use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F as Rect;
use windows::{
    Win32::Foundation::*, Win32::Graphics::Direct2D::Common::*, Win32::Graphics::Direct2D::*, Win32::Graphics::DirectWrite::*,
    Win32::Graphics::Dxgi::Common::*, Win32::Graphics::Gdi::*, Win32::Graphics::Imaging::*, Win32::System::Com::*,
    Win32::UI::WindowsAndMessaging::*, core::*,
};
use windows_numerics::{Matrix3x2, Vector2};

pub const SHADOW: f32 = 14.0; // margines okna na cień

// ------------------------------------------------------------------ geometria

pub const fn rect(l: f32, t: f32, w: f32, h: f32) -> Rect {
    Rect { left: l, top: t, right: l + w, bottom: t + h }
}

pub const fn inset(r: Rect, d: f32) -> Rect {
    Rect { left: r.left + d, top: r.top + d, right: r.right - d, bottom: r.bottom - d }
}

pub fn contains(r: &Rect, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Kwadrat o boku `d` pośrodku prostokąta.
pub fn center(r: Rect, d: f32) -> Rect {
    rect((r.left + r.right - d) / 2.0, (r.top + r.bottom - d) / 2.0, d, d)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| lerp(a[i], b[i], t.clamp(0.0, 1.0)))
}

/// Pola klikalne z ostatniej klatki; wcześniej dodane wygrywają.
pub struct Hits<B>(RefCell<Vec<(B, Rect)>>);

impl<B> Default for Hits<B> {
    fn default() -> Self {
        Self(RefCell::new(Vec::new()))
    }
}

impl<B: Copy + PartialEq> Hits<B> {
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
    pub fn push(&self, b: B, r: Rect) {
        self.0.borrow_mut().push((b, r));
    }
    pub fn at(&self, x: f32, y: f32) -> Option<B> {
        self.0.borrow().iter().find(|(_, r)| contains(r, x, y)).map(|h| h.0)
    }
    pub fn rect(&self, b: B) -> Option<Rect> {
        self.0.borrow().iter().find(|h| h.0 == b).map(|h| h.1)
    }
}

// ------------------------------------------------------------------ fonty

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Text(u16),
    /// Cyfry dużego zegara.
    Clock,
    Icon,
    IconFill,
}

#[derive(Clone, Copy)]
pub struct Font {
    face: Face,
    size: f32,
}

const fn text(size: f32, weight: u16) -> Font {
    Font { face: Face::Text(weight), size }
}

pub const TINY: Font = text(10.0, 500);
pub const SMALL: Font = text(12.0, 400);
pub const LABEL: Font = text(12.0, 500);
pub const BODY: Font = text(14.0, 400);
pub const STRONG: Font = text(14.0, 500);
pub const TITLE: Font = text(16.0, 700);
pub const HEAD: Font = text(22.0, 700);
pub const BIG: Font = text(32.0, 700);

pub const fn clock(size: f32) -> Font {
    Font { face: Face::Clock, size }
}
pub const fn icon(size: f32) -> Font {
    Font { face: Face::Icon, size }
}
/// Ta sama ikona wypełniona: stan włączony, zaznaczenie.
pub const fn icon_fill(size: f32) -> Font {
    Font { face: Face::IconFill, size }
}

pub const LEFT: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT_LEADING;
pub const MID: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT_CENTER;
pub const RIGHT: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT_TRAILING;

// ------------------------------------------------------------------ zasoby wspólne dla wszystkich okien

struct Gfx {
    /// Ostatni obrazek cienia: (promień, szerokość, wysokość, skala).
    shadow: RefCell<Option<((f32, f32, f32, f32), ID2D1Bitmap)>>,
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    rt: ID2D1DCRenderTarget,
    fonts: IDWriteFontCollection1,
    formats: RefCell<HashMap<(Face, u32), IDWriteTextFormat>>,
    tabular: IDWriteTypography,
    round: ID2D1StrokeStyle,
}

thread_local! {
    static GFX: RefCell<Option<Rc<Gfx>>> = const { RefCell::new(None) };
}

fn gfx() -> Result<Rc<Gfx>> {
    if let Some(g) = GFX.with_borrow(|g| g.clone()) {
        return Ok(g);
    }
    let g = Rc::new(unsafe { Gfx::new()? });
    GFX.set(Some(g.clone()));
    Ok(g)
}

impl Gfx {
    unsafe fn new() -> Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: PIXEL,
                ..Default::default()
            };
            let rt = d2d.CreateDCRenderTarget(&props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE); // ClearType nie działa na przezroczystym tle
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fonts = crate::fonts::collection(&dw)?;
            let tabular = dw.CreateTypography()?;
            tabular.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 })?;
            let caps = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1.0, ..Default::default()
            };
            let round = d2d.CreateStrokeStyle(&caps, None)?;
            Ok(Self { d2d, dw, rt, fonts, formats: Default::default(), tabular, round, shadow: Default::default() })
        }
    }

    fn format(&self, f: Font) -> Result<IDWriteTextFormat> {
        let key = (f.face, f.size.to_bits());
        if let Some(x) = self.formats.borrow().get(&key) {
            return Ok(x.clone());
        }
        let (family, weight) = match f.face {
            Face::Text(w) => (w!("Atoll Sans"), DWRITE_FONT_WEIGHT(w as i32)),
            Face::Clock => (w!("Atoll Clock"), DWRITE_FONT_WEIGHT_NORMAL),
            Face::Icon => (w!("Atoll Icons"), DWRITE_FONT_WEIGHT_NORMAL),
            Face::IconFill => (w!("Atoll Icons Fill"), DWRITE_FONT_WEIGHT_NORMAL),
        };
        let x = unsafe {
            let x = self.dw.CreateTextFormat(family, &self.fonts, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, f.size, w!("pl"))?;
            x.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            x.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let sign = self.dw.CreateEllipsisTrimmingSign(&x)?;
            x.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &sign)?;
            if let Face::Text(_) = f.face {
                // Stała linia bazowa: zapasowy font (japoński tytuł, emoji) inaczej przesuwa tekst o piksel.
                x.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, f.size * 1.252, f.size * 0.966)?;
            }
            x
        };
        self.formats.borrow_mut().insert(key, x.clone());
        Ok(x)
    }
}

const PIXEL: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

fn rounded(r: Rect, rad: f32) -> D2D1_ROUNDED_RECT {
    let rad = rad.min((r.right - r.left) / 2.0).min((r.bottom - r.top) / 2.0).max(0.0);
    D2D1_ROUNDED_RECT { rect: r, radiusX: rad, radiusY: rad }
}

// ------------------------------------------------------------------ płótno okna

/// Bitmapa jednego okna warstwowego i rysowanie na niej.
pub struct Canvas {
    g: Rc<Gfx>,
    dc: HDC,
    bitmap: HBITMAP,
    /// Piksele `bitmap` (BGRA od góry): do końca klatki jest w nich poprzednia.
    pub bits: *const u8,
    px: (i32, i32),
    scale: f32,
    pub pal: Palette,
    pub motion: Motion,
    /// Poprzednia klatka gasnąca po zmianie kolorów.
    theme: Option<(Shot, Value)>,
    /// Bieżące przesunięcie rysunku (`moved`).
    off: Cell<(f32, f32)>,
    /// (kolor tekstu, poświata): tekst w tym kolorze leży wprost na tapecie i dostaje obwódkę.
    pub halo: Cell<Option<(Color, Color)>>,
}

/// Wycinek poprzedniej klatki i jego miejsce.
#[derive(Clone)]
pub struct Shot(ID2D1Bitmap, Rect);

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
        }
    }
}

impl Canvas {
    pub fn new() -> Result<Self> {
        Ok(Self { g: gfx()?, dc: unsafe { CreateCompatibleDC(None) }, bitmap: HBITMAP::default(), bits: std::ptr::null(), px: (0, 0), scale: 1.0,
            pal: crate::palette::current(), motion: Default::default(), theme: None, off: Default::default(), halo: Default::default() })
    }

    /// Jedna klatka: czyści bitmapę `w`×`h` DIP i woła `f` do narysowania zawartości.
    pub fn frame<R>(&mut self, w: f32, h: f32, scale: f32, f: impl FnOnce(&Self) -> Result<R>) -> Result<R> {
        let px = ((w * scale).ceil().max(1.0) as i32, (h * scale).ceil().max(1.0) as i32);
        let start = std::time::Instant::now();
        self.motion.begin();
        let pal = crate::palette::current();
        if pal != self.pal {
            // Zmiana kolorów: całe okno przenika. Nie w trakcie innego ruchu, bo stary obraz miałby już inny kształt.
            let still = px == self.px && self.motion.on() && !self.motion.busy.get();
            self.theme = if still { self.before(rect(0.0, 0.0, w, h)).map(|s| (s, Value::at(1.0))) } else { None };
            self.pal = pal;
        }
        self.ensure_bitmap(px)?;
        self.scale = scale;
        let mut theme = self.theme.take();
        let rt = &self.g.rt;
        unsafe {
            rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: px.0, bottom: px.1 })?;
            rt.SetDpi(96.0 * scale, 96.0 * scale);
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&D2D1_COLOR_F::default()));
            let mut r = f(self);
            self.motion.end();
            if self.motion.moving() {
                theme = None; // ruch zaczął się w trakcie przenikania: stary kształt zostałby pod nowym
            }
            if let Some((shot, a)) = &mut theme {
                r = r.and_then(|r| self.shot(shot, self.motion.step(a, 0.0, FX_SLOW)).map(|_| r));
            }
            rt.EndDraw(None, None)?;
            self.theme = theme.filter(|t| t.1.moving());
            motion::spent(start.elapsed());
            r
        }
    }

    pub fn size(&self) -> SIZE {
        SIZE { cx: self.px.0, cy: self.px.1 }
    }

    /// Piksele BGRA ostatniej klatki (kolory pomnożone przez krycie).
    pub fn pixels(&self) -> &[u8] {
        if self.bits.is_null() {
            return &[]; // przed pierwszą klatką
        }
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, (self.px.0 * self.px.1 * 4) as usize)
        }
    }

    /// Pokazuje bitmapę (albo jej lewą część o szerokości `width` pikseli) w oknie warstwowym.
    pub fn present(&self, hwnd: HWND, pos: POINT, width: Option<i32>, alpha: f32) -> Result<()> {
        self.present_part(hwnd, pos, RECT { left: 0, top: 0, right: width.unwrap_or(self.px.0), bottom: self.px.1 }, alpha)
    }

    /// Pokazuje sam wycinek bitmapy; `pos` to miejsce jego lewego górnego rogu.
    pub fn present_part(&self, hwnd: HWND, pos: POINT, part: RECT, alpha: f32) -> Result<()> {
        let size = SIZE { cx: (part.right - part.left).max(1), cy: (part.bottom - part.top).max(1) };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if self.motion.moving() {
            motion::request(hwnd);
        }
        #[cfg(test)]
        motion::test::SHOWN.lock().unwrap().push(motion::now());
        unsafe {
            UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&size), Some(self.dc), Some(&POINT { x: part.left, y: part.top }), COLORREF(0), Some(&blend), ULW_ALPHA)
        }
    }

    fn ensure_bitmap(&mut self, px: (i32, i32)) -> Result<()> {
        if px == self.px {
            return Ok(());
        }
        unsafe {
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: px.0, biHeight: -px.1,
                    biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(self.dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            if !self.bitmap.is_invalid() {
                // Poprzednia klatka przechodzi do nowej bitmapy, bo może być jeszcze potrzebna w `before`.
                let old = CreateCompatibleDC(None);
                SelectObject(self.dc, bitmap.into()); // najpierw, bo bitmapa może być tylko w jednym DC naraz
                SelectObject(old, self.bitmap.into());
                let _ = BitBlt(self.dc, 0, 0, self.px.0, self.px.1, Some(old), 0, 0, SRCCOPY);
                let _ = DeleteDC(old);
                let _ = DeleteObject(self.bitmap.into());
            } else {
                SelectObject(self.dc, bitmap.into());
            }
            (self.bitmap, self.bits, self.px) = (bitmap, bits.cast(), px);
        }
        Ok(())
    }

    // -------------------------------------------------------------- kształty

    fn brush(&self, c: Color, a: f32) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.g.rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a }, None) }
    }

    /// Wypełniony prostokąt o zaokrągleniu `rad` (za duże zaokrąglenie daje pigułkę).
    pub fn fill(&self, r: Rect, rad: f32, c: Color, a: f32) -> Result<()> {
        if a > 0.0 && r.right > r.left && r.bottom > r.top {
            unsafe { self.g.rt.FillRoundedRectangle(&rounded(r, rad), &self.brush(c, a)?) };
        }
        Ok(())
    }

    /// Obrys w całości wewnątrz prostokąta.
    pub fn stroke(&self, r: Rect, rad: f32, c: Color, a: f32, width: f32) -> Result<()> {
        unsafe { self.g.rt.DrawRoundedRectangle(&rounded(inset(r, width / 2.0), rad - width / 2.0), &self.brush(c, a)?, width, None) };
        Ok(())
    }

    /// Cień z kawałków małego obrazka: rogi bez zmian, boki rozciągnięte, a zasłoniętego środka nie ma wcale.
    /// Osiem pełnych kształtów pod spodem zajmowało większość pracy całej klatki.
    fn shadow(&self, r: Rect, rad: f32) -> Result<()> {
        const OUT: f32 = 11.0; // najdalej cień sięga na dole
        const DOWN: f32 = 3.0;
        const MID: f32 = 2.0; // rozciągany odcinek boku
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let rad = rad.min(h / 2.0).round();
        let m = rad + DOWN; // tyle od rogu bok jest już prosty
        // Niski pasek nie ma prostego boku w pionie (a krótki w poziomie), więc jego obrazek ma cały ten wymiar.
        let side = |len: f32| if len > 2.0 * m + MID { (m, MID, 2.0 * m + MID) } else { ((len / 2.0).floor(), 0.0, len) };
        let ((left, wide, tw), (top, mid, th)) = (side(w), side(h));
        let key = (rad, tw, th, self.scale);
        let mut tile = self.g.shadow.borrow_mut();
        if tile.as_ref().is_none_or(|t| t.0 != key) {
            let part = unsafe { self.g.rt.CreateCompatibleRenderTarget(Some(&D2D_SIZE_F { width: tw + 2.0 * OUT, height: th + 2.0 * OUT }), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)? };
            let brush = self.brush([0.0; 3], 0.035)?;
            *tile = Some((key, unsafe {
                part.BeginDraw();
                part.Clear(Some(&D2D1_COLOR_F::default()));
                for i in 1..=8 {
                    let s = i as f32;
                    part.FillRoundedRectangle(&rounded(rect(OUT - s, OUT - s + DOWN, tw + 2.0 * s, th + 2.0 * s), rad + s), &brush);
                }
                part.EndDraw(None, None)?;
                part.GetBitmap()?
            }));
        }
        let Some((_, bmp)) = tile.as_ref() else { return Ok(()) };
        let px = |v: f32| (v * self.scale).round() / self.scale; // na całych pikselach kawałki stykają się bez szwu
        let (x, y) = (px(r.left - OUT), px(r.top - OUT));
        let (right, bottom) = (px(r.left + w + OUT), px(r.top + h + OUT));
        let to = |start: f32, end: f32, a: f32, b: f32| [start, px(start + a), px(end - b), end];
        let (xs, ys) = (to(x, right, OUT + left, OUT + tw - wide - left), to(y, bottom, OUT + top, OUT + th - mid - top));
        let (sx, sy) = ([0.0, OUT + left, OUT + left + wide, tw + 2.0 * OUT], [0.0, OUT + top, OUT + top + mid, th + 2.0 * OUT]);
        for (i, j) in (0..9).map(|k| (k % 3, k / 3)).filter(|&p| p != (1, 1)) {
            let part = |x: &[f32; 4], y: &[f32; 4]| Rect { left: x[i], top: y[j], right: x[i + 1], bottom: y[j + 1] };
            let (dst, src) = (part(&xs, &ys), part(&sx, &sy));
            if dst.right > dst.left && dst.bottom > dst.top {
                unsafe { self.g.rt.DrawBitmap(bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&src)) };
            }
        }
        Ok(())
    }

    /// Powierzchnia okna: miękki cień, tło i obwódka o grubości piksela, żeby okno nie ginęło na ciemnej tapecie.
    pub fn sheet(&self, r: Rect, rad: f32, c: Color) -> Result<()> {
        self.sheets(&[r], rad, c, 1.0)
    }

    /// Kilka powierzchni obok siebie: cień jednej nie pada na sąsiednią. Przejrzyste (`a` < 1) nie mają cienia, bo byłoby go widać przez tło.
    pub fn sheets(&self, all: &[Rect], rad: f32, c: Color, a: f32) -> Result<()> {
        if a >= 1.0 {
            all.iter().try_for_each(|&r| self.shadow(r, rad))?;
        }
        all.iter().try_for_each(|&r| {
            // Zupełnie przezroczyste piksele przepuszczałyby kliknięcia do okna pod spodem.
            self.fill(r, rad, c, a.max(0.01))?;
            self.stroke(r, rad, self.pal.outline_variant, 0.5 * a, 1.0 / self.scale)
        })
    }

    /// Warstwa stanu M3: 8% koloru treści po najechaniu, 12% po wciśnięciu; `heat` to oba od 0 do 1.
    pub fn state(&self, r: Rect, rad: f32, on: Color, heat: (f32, f32), a: f32) -> Result<()> {
        self.fill(r, rad, on, a * lerp(heat.0 * 0.08, 0.12, heat.1.clamp(0.0, 1.0)))
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: Color, a: f32) -> Result<()> {
        self.fill(rect(cx - r, cy - r, 2.0 * r, 2.0 * r), r, c, a)
    }

    fn path(&self, points: impl IntoIterator<Item = Vector2>, closed: bool) -> Result<ID2D1PathGeometry> {
        unsafe {
            let path = self.g.d2d.CreatePathGeometry()?;
            let sink = path.Open()?;
            let mut points = points.into_iter();
            let begin = if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
            sink.BeginFigure(points.next().unwrap_or_default(), begin);
            for p in points {
                sink.AddLine(p);
            }
            sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close()?;
            Ok(path)
        }
    }

    /// Ścieżka SVG złożona tylko z bezwzględnych `M L C Z`, powiększona `k` razy; obrys leży na niej środkiem i ją przykrywa.
    pub fn svg_path(&self, d: &str, k: f32, c: Color, line: Option<(Color, f32)>) -> Result<()> {
        let point = |s: &str| {
            let (x, y) = s.trim_start_matches(['M', 'L', 'C']).split_once(',').unwrap_or_default();
            Vector2 { X: x.parse().unwrap_or(0.0) * k, Y: y.parse().unwrap_or(0.0) * k }
        };
        unsafe {
            let path = self.g.d2d.CreatePathGeometry()?;
            let sink = path.Open()?;
            let mut parts = d.split(' ');
            while let Some(s) = parts.next() {
                let mut next = || point(parts.next().unwrap_or_default());
                match s.as_bytes().first() {
                    Some(b'M') => sink.BeginFigure(point(s), D2D1_FIGURE_BEGIN_FILLED),
                    Some(b'L') => sink.AddLine(point(s)),
                    Some(b'C') => sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: point(s), point2: next(), point3: next() }),
                    _ => sink.EndFigure(D2D1_FIGURE_END_CLOSED),
                }
            }
            sink.Close()?;
            self.g.rt.FillGeometry(&path, &self.brush(c, 1.0)?, None);
            if let Some((c, width)) = line {
                self.g.rt.DrawGeometry(&path, &self.brush(c, 1.0)?, width, None);
            }
        }
        Ok(())
    }

    /// Kreska w miejscu schowanej wyspy: ciemna z jasnym środkiem, żeby było ją widać na każdym oknie.
    /// `drop`: ile brakuje jej do czarnego paska na przeciągany plik, w którym jasny zostaje tylko krótki uchwyt.
    pub fn line(&self, r: Rect, a: f32, drop: f32) -> Result<()> {
        self.fill(r, (r.bottom - r.top) / 2.0, self.pal.surface, a)?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = (lerp(1.5, (w - 48.0) / 2.0, drop), lerp(1.5, (h - 4.0) / 2.0, drop).max((h - 5.0) / 2.0)); // w trakcie zwijania karty też cienka
        let core = Rect { left: r.left + x, top: r.top + y, right: r.right - x, bottom: r.bottom - y };
        self.fill(core, (core.bottom - core.top) / 2.0, self.pal.bright, a)
    }

    /// Tło przycisku odtwarzania w kształcie wybranym w ustawieniach.
    pub fn play_back(&self, cx: f32, cy: f32, r: f32, turn: f32, c: Color, a: f32) -> Result<()> {
        match motion::PLAY.get() {
            Play::Flower => self.cookie(cx, cy, r, 9, turn, c, a),
            Play::Clover => self.cookie(cx, cy, r, 4, turn, c, a),
            Play::Circle => self.fill(rect(cx - r, cy - r, 2.0 * r, 2.0 * r), r, c, a),
            Play::Square => self.fill(rect(cx - r, cy - r, 2.0 * r, 2.0 * r), r * 0.55, c, a),
        }
    }

    /// „Ciasteczko” M3 Expressive: okrąg z `waves` łagodnymi falami, obrócony o `turn` radianów.
    pub fn cookie(&self, cx: f32, cy: f32, r: f32, waves: u32, turn: f32, c: Color, a: f32) -> Result<()> {
        const N: u32 = 120;
        let depth = if waves < 6 { 0.15 } else { 0.05 }; // cztery fale to wyraźna „koniczyna”
        let pt = |i: u32| {
            let th = i as f32 / N as f32 * std::f32::consts::TAU;
            let rr = r * (1.0 + depth * (waves as f32 * th).cos());
            Vector2 { X: cx + rr * (th + turn).cos(), Y: cy + rr * (th + turn).sin() }
        };
        let path = self.path((0..N).map(pt), true)?;
        unsafe { self.g.rt.FillGeometry(&path, &self.brush(c, a)?, None) };
        Ok(())
    }

    /// Falująca linia postępu M3 Expressive od `x` o długości `w`; amplituda 0 daje prostą.
    pub fn wave(&self, x: f32, y: f32, w: f32, amp: f32, phase: f32, thick: f32, c: Color, a: f32) -> Result<()> {
        const LEN: f32 = 36.0; // długość fali
        if w <= 0.0 {
            return Ok(());
        }
        let n = (w / 2.0).ceil().max(1.0) as u32;
        let pt = |i: u32| {
            let dx = w * i as f32 / n as f32;
            // Przy końcach fala gaśnie, żeby zaczynała się i kończyła na osi.
            let edge = (dx / 8.0).min((w - dx) / 8.0).clamp(0.0, 1.0);
            Vector2 { X: x + dx, Y: y + amp * edge * ((dx / LEN) * std::f32::consts::TAU + phase).sin() }
        };
        let path = self.path((0..=n).map(pt), false)?;
        unsafe { self.g.rt.DrawGeometry(&path, &self.brush(c, a)?, thick, &self.g.round) };
        Ok(())
    }

    /// Odtworzona część paska utworu od `x` o długości `w`. `k`: 1 gra, 0 pauza, w której każdy styl się uspokaja; `t` to czas w sekundach.
    /// Ten sam wzór rysuje podgląd w SettingsUi/Motion.cs.
    pub fn progress(&self, style: Progress, x: f32, y: f32, w: f32, k: f32, t: f32, c: Color, a: f32) -> Result<()> {
        // Elementy co `step`; ostatni pojawia się stopniowo, w miarę jak robi się na niego miejsce.
        let each = |step: f32, draw: &dyn Fn(f32, f32, f32) -> Result<()>| {
            (0..(w / step).ceil().max(0.0) as u32).try_for_each(|i| draw(i as f32, x + (i as f32 + 0.5) * step, a * (w / step - i as f32).min(1.0)))
        };
        match style {
            Progress::Wave => self.wave(x, y, w, 3.0 * k, -t * 4.0, 4.0, c, a),
            Progress::Line => self.wave(x, y, w, 0.0, 0.0, 4.0, c, a),
            Progress::Bars => each(6.0, &|i, cx, a| {
                let h = 4.0 + 10.0 * k * ((i * 0.9 + t * 5.0).sin() * (i * 0.37 - t * 3.1).cos()).abs();
                self.fill(rect(cx - 1.5, y - h / 2.0, 3.0, h), 1.5, c, a)
            }),
            Progress::Dots => each(9.0, &|i, cx, a| self.circle(cx, y, 2.4 + 1.4 * k * (i * 0.8 - t * 4.0).sin(), c, a)),
            Progress::Glow => {
                const REACH: f32 = 36.0;
                let k = if t == 0.0 { 0.0 } else { k }; // bez ruchu zwykła linia
                self.wave(x, y, w, 0.0, 0.0, 4.0, c, a * (1.0 - 0.55 * k))?;
                // Stały czas przebiegu: przy stałej prędkości rosnące `w` cofałoby światło.
                let at = x - REACH + (t / 4.0).fract() * (w.max(0.0) + 2.0 * REACH);
                (1..=6).try_for_each(|i| {
                    let half = REACH / 6.0 * i as f32;
                    self.fill(Rect { left: (at - half).max(x), top: y - 2.0, right: (at + half).min(x + w), bottom: y + 2.0 }, 2.0, c, 0.25 * k * a)
                })
            }
        }
    }

    /// Łuk wskaźnika kołowego od godziny dwunastej; `v` w zakresie 0–1.
    pub fn arc(&self, cx: f32, cy: f32, r: f32, v: f32, thick: f32, c: Color, a: f32) -> Result<()> {
        if v <= 0.0 {
            return Ok(());
        }
        let sweep = v.min(1.0) * std::f32::consts::TAU;
        let n = (sweep * r / 1.5).ceil().max(2.0) as u32;
        let pt = |i: u32| {
            let th = sweep * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
            Vector2 { X: cx + r * th.cos(), Y: cy + r * th.sin() }
        };
        let path = self.path((0..=n).map(pt), false)?;
        unsafe { self.g.rt.DrawGeometry(&path, &self.brush(c, a)?, thick, &self.g.round) };
        Ok(())
    }

    /// Suwak M3 Expressive: tor rozcięty przerwą, cienki uchwyt (złapany się zwęża, `grabbed` 0–1), kropka na końcu.
    pub fn slider(&self, r: Rect, v: f32, on: Color, off: Color, grabbed: f32, a: f32) -> Result<()> {
        const GAP: f32 = 4.0;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let handle = 4.0 - 2.0 * grabbed;
        let x = r.left + (w - handle) * v.clamp(0.0, 1.0); // lewy brzeg uchwytu
        let rad = (h / 2.0).min(10.0);
        // Końce przy uchwycie są ucięte prosto: tor narysowany szerzej i przycięty.
        let (l, right) = (Rect { right: x - GAP, ..r }, Rect { left: x + handle + GAP, ..r });
        if l.right > l.left {
            self.clip(l, || self.fill(Rect { right: l.right + rad, ..l }, rad, on, a))?;
        }
        if right.right > right.left {
            self.clip(right, || self.fill(Rect { left: right.left - rad, ..right }, rad, off, a))?;
            if right.right - right.left > h {
                self.circle(r.right - h / 2.0, (r.top + r.bottom) / 2.0, 2.0, on, a)?;
            }
        }
        self.fill(rect(x, r.top - 5.0, handle, h + 10.0), handle / 2.0, on, a)
    }

    // -------------------------------------------------------------- przycinanie

    pub fn clip(&self, r: Rect, f: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe { self.g.rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        let out = f();
        unsafe { self.g.rt.PopAxisAlignedClip() };
        out
    }

    /// Zawartość przycięta do zaokrąglonego kształtu.
    pub fn mask(&self, r: Rect, rad: f32, f: impl FnOnce() -> Result<()>) -> Result<()> {
        self.layer(r, rad, 1.0, f)
    }

    /// Zawartość jako całość z kryciem `a`: dla rysowania, które samo go nie zna.
    pub fn fade(&self, r: Rect, a: f32, f: impl FnOnce() -> Result<()>) -> Result<()> {
        if a >= 1.0 { f() } else { self.layer(r, 0.0, a.max(0.0), f) }
    }

    /// Zawartość `r` przesunięta i przygaszona jako całość. Pola klikalne zostają na docelowym miejscu.
    pub fn moved(&self, r: Rect, dx: f32, dy: f32, a: f32, f: impl FnOnce() -> Result<()>) -> Result<()> {
        // Całe piksele, żeby tekst w ruchu był tak samo ostry.
        let px = |v: f32| (v * self.scale).round() / self.scale;
        let old = self.off.get();
        self.shifted((old.0 + px(dx), old.1 + px(dy)), || self.fade(r, a, f))
    }

    /// Samo przesunięcie w pionie, bez przygaszania i przycinania.
    pub fn shifted_by(&self, dy: f32, f: impl FnOnce() -> Result<()>) -> Result<()> {
        let old = self.off.get();
        self.shifted((old.0, old.1 + (dy * self.scale).round() / self.scale), f)
    }

    fn shifted(&self, off: (f32, f32), f: impl FnOnce() -> Result<()>) -> Result<()> {
        let old = self.off.replace(off);
        let to = |(x, y)| unsafe { self.g.rt.SetTransform(&Matrix3x2::translation(x, y)) };
        to(off);
        let out = f();
        to(old);
        self.off.set(old);
        out
    }

    /// To, co poprzednia klatka pokazywała w `r`; None poza bitmapą. Direct2D przenosi rysunek do bitmapy dopiero na końcu klatki.
    pub fn before(&self, r: Rect) -> Option<Shot> {
        let ((ox, oy), (w, h), s) = (self.off.get(), self.px, self.scale);
        let (l, t) = ((((r.left + ox) * s).round() as i32).max(0), (((r.top + oy) * s).round() as i32).max(0));
        let (right, bottom) = ((((r.right + ox) * s).round() as i32).min(w), (((r.bottom + oy) * s).round() as i32).min(h));
        if right <= l || bottom <= t || self.bits.is_null() {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: PIXEL, dpiX: 96.0, dpiY: 96.0 };
        let size = D2D_SIZE_U { width: (right - l) as u32, height: (bottom - t) as u32 };
        let bmp = unsafe {
            let _ = GdiFlush();
            self.g.rt.CreateBitmap(size, Some(self.bits.add(((t * w + l) * 4) as usize).cast()), w as u32 * 4, &props).ok()?
        };
        Some(Shot(bmp, Rect { left: l as f32 / s, top: t as f32 / s, right: right as f32 / s, bottom: bottom as f32 / s }))
    }

    pub fn shot(&self, s: &Shot, a: f32) -> Result<()> {
        if a <= 0.0 {
            return Ok(());
        }
        self.shifted((0.0, 0.0), || {
            unsafe { self.g.rt.DrawBitmap(&s.0, Some(&s.1), a, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None) };
            Ok(())
        })
    }

    fn layer(&self, r: Rect, rad: f32, opacity: f32, f: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            let mask: ID2D1Geometry = self.g.d2d.CreateRoundedRectangleGeometry(&rounded(r, rad))?.into();
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: r,
                geometricMask: ManuallyDrop::new(Some(mask)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity,
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.g.rt.PushLayer(&params, None);
            let out = f();
            self.g.rt.PopLayer();
            ManuallyDrop::into_inner(params.geometricMask);
            out
        }
    }

    // -------------------------------------------------------------- obrazy

    /// Bitmapa z pikseli BGRA (premultiplied).
    pub fn bitmap(&self, w: u32, h: u32, pixels: &[u8]) -> Result<ID2D1Bitmap> {
        assert!(pixels.len() >= (w * h * 4) as usize);
        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: PIXEL, dpiX: 96.0, dpiY: 96.0 };
        unsafe { self.g.rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pixels.as_ptr().cast()), w * 4, &props) }
    }

    pub fn bitmap_from_icon(&self, icon: HICON) -> Result<ID2D1Bitmap> {
        unsafe { self.bitmap_from_wic(&wic()?.CreateBitmapFromHICON(icon)?.into()) }
    }

    /// Obraz z pliku pomniejszony tak, by krótszy bok miał `side` pikseli.
    pub fn bitmap_from_file(&self, path: &str, side: u32) -> Result<ID2D1Bitmap> {
        unsafe {
            let wic = wic()?;
            let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = dec.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            let k = (side as f32 / w.min(h).max(1) as f32).min(1.0);
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&frame, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1), WICBitmapInterpolationModeFant)?;
            self.bitmap_from_wic(&scaler.into())
        }
    }

    fn bitmap_from_wic(&self, src: &IWICBitmapSource) -> Result<ID2D1Bitmap> {
        unsafe {
            let conv = wic()?.CreateFormatConverter()?;
            conv.Initialize(src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            self.g.rt.CreateBitmapFromWicBitmap(&conv, None)
        }
    }

    /// Obraz wypełniający prostokąt o zaokrągleniu `rad`; nadmiar dłuższego boku jest ucinany po równo.
    pub fn image(&self, bmp: &ID2D1Bitmap, r: Rect, rad: f32, a: f32) -> Result<()> {
        unsafe {
            let s = bmp.GetSize();
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let k = (w / s.width).max(h / s.height);
            let brush = self.g.rt.CreateBitmapBrush(bmp, None, None)?;
            brush.SetTransform(&Matrix3x2 {
                M11: k, M12: 0.0, M21: 0.0, M22: k,
                M31: r.left + (w - s.width * k) / 2.0, M32: r.top + (h - s.height * k) / 2.0,
            });
            brush.SetOpacity(a);
            self.g.rt.FillRoundedRectangle(&rounded(r, rad), &brush);
        }
        Ok(())
    }

    // -------------------------------------------------------------- tekst

    fn layout(&self, s: &str, f: Font, w: f32, h: f32) -> Result<IDWriteTextLayout> {
        let utf16: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let l = self.g.dw.CreateTextLayout(&utf16, &self.g.format(f)?, w.max(0.0), h.max(0.0))?;
            l.SetTypography(&self.g.tabular, DWRITE_TEXT_RANGE { startPosition: 0, length: utf16.len() as u32 })?;
            Ok(l)
        }
    }

    pub fn width(&self, s: &str, f: Font) -> Result<f32> {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { self.layout(s, f, 8000.0, 100.0)?.GetMetrics(&mut m)? };
        Ok(m.widthIncludingTrailingWhitespace.ceil())
    }

    /// Jedna linijka wyśrodkowana w pionie; za długa kończy się wielokropkiem.
    pub fn text(&self, s: &str, f: Font, r: Rect, c: Color, a: f32, align: DWRITE_TEXT_ALIGNMENT) -> Result<()> {
        if a <= 0.0 {
            return Ok(());
        }
        let l = self.layout(s, f, r.right - r.left, r.bottom - r.top)?;
        unsafe {
            l.SetTextAlignment(align)?;
            if let Some((_, halo)) = self.halo.get().filter(|h| h.0 == c) {
                let brush = self.brush(halo, a * if f.size > 100.0 { 0.25 } else { 0.5 })?; // mały tekst łatwiej ginie
                for (dx, dy) in [(0.0, 1.5), (0.0, -1.0), (1.0, 0.0), (-1.0, 0.0)] {
                    self.g.rt.DrawTextLayout(Vector2 { X: r.left + dx, Y: r.top + dy }, &l, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            }
            // Opcja kolorowych glifów: emoji w tytułach i powiadomieniach.
            self.g.rt.DrawTextLayout(Vector2 { X: r.left, Y: r.top }, &l, &self.brush(c, a)?, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
        Ok(())
    }

    /// Ikona pośrodku prostokąta.
    pub fn glyph(&self, g: &str, f: Font, r: Rect, c: Color, a: f32) -> Result<()> {
        self.text(g, f, r, c, a, MID)
    }

    /// Akapit zawijany do szerokości `w`, najwyżej `lines` linijek (0 = bez ograniczenia).
    pub fn para(&self, s: &str, f: Font, w: f32, lines: u32) -> Result<Para> {
        unsafe {
            let l = self.layout(s, f, w, 100_000.0)?;
            l.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            let line = (f.size * 1.4).round();
            l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, line * 0.78)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            let mut h = m.lineCount as f32 * line;
            if lines > 0 && m.lineCount > lines {
                h = lines as f32 * line;
                l.SetMaxHeight(h)?; // wielokropek na końcu ostatniej widocznej linijki
            }
            Ok(Para { l, w: m.widthIncludingTrailingWhitespace.ceil(), h })
        }
    }

    pub fn draw_para(&self, p: &Para, x: f32, y: f32, c: Color, a: f32) -> Result<()> {
        unsafe { self.g.rt.DrawTextLayout(Vector2 { X: x, Y: y }, &p.l, &self.brush(c, a)?, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
        Ok(())
    }
}

/// Ułożony akapit: wymiary znane przed narysowaniem.
pub struct Para {
    l: IDWriteTextLayout,
    pub w: f32,
    pub h: f32,
}

impl Para {
    /// Grubość tekstu od `start` (w jednostkach UTF-16).
    pub fn bold(&self, start: u32, len: u32) -> Result<()> {
        unsafe { self.l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_RANGE { startPosition: start, length: len }) }
    }

    pub fn strike(&self) -> Result<()> {
        unsafe { self.l.SetStrikethrough(true, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX }) }
    }

    /// Położenie kursora przed znakiem `at` (UTF-16) względem akapitu.
    pub fn caret(&self, at: u32) -> Result<(f32, f32)> {
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe { self.l.HitTestTextPosition(at, false, &mut x, &mut y, &mut m)? };
        Ok((x, m.top))
    }

    /// Miejsce kursora (UTF-16) najbliższe punktowi.
    pub fn index_at(&self, x: f32, y: f32) -> Result<u32> {
        let (mut trailing, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        unsafe { self.l.HitTestPoint(x, y, &mut trailing, &mut inside, &mut m)? };
        Ok(m.textPosition + if trailing.as_bool() { m.length } else { 0 })
    }
}

fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

// ------------------------------------------------------------------ testy

#[cfg(test)]
pub mod shot {
    use super::*;

    /// Klatka na jednolitym tle: szerokość, wysokość i piksele BGR.
    pub type Image = (usize, usize, Vec<u8>);

    pub fn image(c: &Canvas) -> Image {
        let (w, h) = (c.px.0 as usize, c.px.1 as usize);
        let px = c.pixels();
        let over = |p: &[u8]| [0x4A, 0x46, 0x52].into_iter().zip(p).map(|(bg, v)| (*v as u32 + bg * (255 - p[3] as u32) / 255) as u8).collect::<Vec<_>>();
        (w, h, px.chunks_exact(4).flat_map(over).collect())
    }

    pub fn save(c: &Canvas, name: &str) {
        sheet(&[image(c)], 1, name);
    }

    /// Surowa klatka z przezroczystością (szerokość, wysokość, BGRA) dla `tools/gif.py`: `%TEMP%\featherdeck-zrzuty\gif\<nazwa>.raw`.
    pub fn raw(c: &Canvas, name: &str) {
        let dir = std::env::temp_dir().join(r"featherdeck-zrzuty\gif");
        std::fs::create_dir_all(&dir).unwrap();
        let mut out = [c.px.0 as u32, c.px.1 as u32].map(u32::to_le_bytes).concat();
        out.extend_from_slice(c.pixels());
        std::fs::write(dir.join(format!("{name}.raw")), out).unwrap();
    }

    /// Klatki obok siebie, po `cols` w rzędzie, jako 24-bitowy BMP: `%TEMP%\featherdeck-zrzuty\<nazwa>.bmp`.
    pub fn sheet(frames: &[Image], cols: usize, name: &str) {
        let dir = std::env::temp_dir().join("featherdeck-zrzuty");
        std::fs::create_dir_all(&dir).unwrap();
        let (cw, ch) = (frames.iter().map(|f| f.0).max().unwrap(), frames.iter().map(|f| f.1).max().unwrap());
        let (w, h) = (cw * cols.min(frames.len()), ch * frames.len().div_ceil(cols));
        let row = (w * 3 + 3) & !3;
        let mut px = vec![0x40u8; row * h];
        for (i, (fw, fh, data)) in frames.iter().enumerate() {
            for y in 0..*fh {
                let at = (i / cols * ch + y) * row + i % cols * cw * 3;
                px[at..at + fw * 3].copy_from_slice(&data[y * fw * 3..(y + 1) * fw * 3]);
            }
        }
        let mut out = b"BM".to_vec();
        for v in [54 + px.len() as u32, 0, 54, 40, w as u32, (h as i32).wrapping_neg() as u32, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend(px);
        std::fs::write(dir.join(format!("{name}.bmp")), out).unwrap();
    }

    /// Ruch odtworzony w 90 kl./s na zegarze testu od chwili `*now`; zwraca klatki po `at` milisekundach.
    /// `draw` rysuje klatkę i podaje jej płótno.
    pub fn film<T>(on: &mut T, level: motion::Level, now: &mut f64, at: &[u32], draw: impl Fn(&mut T) -> &Canvas) -> Vec<Image> {
        let (mut out, mut t) = (Vec::new(), 0.0);
        for &ms in at {
            let end = ms as f64 / 1000.0;
            loop {
                motion::test::set(level, *now + t);
                let c = draw(on);
                if t >= end {
                    out.push(image(c));
                    break;
                }
                t = (t + 1.0 / 90.0).min(end);
            }
        }
        *now += t;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn akapit_i_kursor() {
        let c = Canvas::new().unwrap();
        let p = c.para("zażółć gęślą jaźń ".repeat(12).trim(), BODY, 200.0, 0).unwrap();
        assert!(p.h > 60.0 && p.w <= 200.0, "zawinięty: {}×{}", p.w, p.h);
        assert_eq!(c.para("zażółć gęślą jaźń ".repeat(12).trim(), BODY, 200.0, 2).unwrap().h, 40.0, "dwie linijki po 20");
        let (x, y) = p.caret(5).unwrap();
        assert_eq!(p.index_at(x + 0.5, y + 5.0).unwrap(), 5);
    }
}
