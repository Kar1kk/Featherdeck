//! Elementy wspólne wyspy i prawego panelu: przyciski, grupy przycisków, podpowiedź i pole tekstowe z obsługą klawiszy.
//! `B` to to, co da się kliknąć w danym oknie.

use crate::{input::{Field, Key}, motion::{FAST, FX, FX_FAST}, palette::Color, ui::*};
use windows::{Win32::Foundation::HWND, Win32::UI::Input::KeyboardAndMouse::*, Win32::UI::WindowsAndMessaging::WM_CHAR, core::Result};
use std::hash::Hash;

/// Stan myszy przekazywany rysowaniu.
pub struct Mouse<B> {
    pub hits: Hits<B>,
    pub hover: Option<B>,
    pub pressed: Option<B>,
    /// Kursor ruszył się od wciśnięcia: suwak idzie wtedy równo z nim.
    pub dragged: bool,
}

impl<B> Default for Mouse<B> {
    fn default() -> Self {
        Self { hits: Default::default(), hover: None, pressed: None, dragged: false }
    }
}

impl<B: Copy + PartialEq + Hash> Mouse<B> {
    /// Najechanie i wciśnięcie od 0 do 1, już w ruchu.
    pub fn heat(&self, c: &Canvas, b: B) -> (f32, f32) {
        self.row(c, b, self.hover == Some(b))
    }

    /// Jak `heat`, gdy najechanie obejmuje też inne pole (krzyżyk w wierszu).
    pub fn row(&self, c: &Canvas, b: B, hover: bool) -> (f32, f32) {
        (c.motion.to((b, "najechany"), hover as u8 as f32, FX_FAST), c.motion.to((b, "wciśnięty"), (self.pressed == Some(b)) as u8 as f32, FAST))
    }

    /// Suwak `b` o wartości `v`: (pokazywana wartość, złapany 0–1).
    pub fn slider(&self, c: &Canvas, b: B, v: f32) -> (f32, f32) {
        let held = self.pressed == Some(b);
        (c.motion.glide((b, "suwak"), v, held && self.dragged), c.motion.to((b, "wciśnięty"), held as u8 as f32, FAST))
    }
}

/// Okrągły przycisk z ikoną; `bg` None = bez tła.
pub fn icon_button<B: Copy + PartialEq + Hash>(c: &Canvas, m: &Mouse<B>, b: B, g: &str, r: Rect, bg: Option<Color>, on: Color) -> Result<()> {
    m.hits.push(b, r);
    let heat = m.heat(c, b);
    let rad = lerp((r.bottom - r.top) / 2.0, 12.0, heat.1);
    if let Some(bg) = bg {
        c.fill(r, rad, bg, 1.0)?;
    }
    c.state(r, rad, on, heat, 1.0)?;
    c.glyph(g, icon_fill(20.0), r, on, 1.0)
}

/// Grupa połączonych przycisków M3 Expressive: wybrany jest osobną pigułką, reszta ma małe promienie od środka.
pub fn segments<B: Copy + PartialEq + Hash, const N: usize>(c: &Canvas, m: &Mouse<B>, r: Rect, items: [(B, &str, &str, bool); N]) -> Result<()> {
    const GAP: f32 = 4.0;
    // Wybrany dostaje miejsce na podpis, pozostałe dzielą resztę.
    let w = (r.right - r.left - GAP * (N - 1) as f32) / N as f32;
    for (i, (a, g, name, on)) in items.into_iter().enumerate() {
        let b = rect(r.left + i as f32 * (w + GAP), r.top, w, r.bottom - r.top);
        m.hits.push(a, b);
        segment(c, m, b, a, g, name, on)?;
    }
    Ok(())
}

/// Jeden przycisk takiej grupy; za długi podpis kończy się wielokropkiem. Pole klikalne zgłasza wołający.
pub fn segment<B: Copy + PartialEq + Hash>(c: &Canvas, m: &Mouse<B>, b: Rect, a: B, g: &str, name: &str, on: bool) -> Result<()> {
    let p = &c.pal;
    let (heat, (shape, color)) = (m.heat(c, a), c.motion.flag((a, "wybrany"), on));
    let (bg, fg) = (mix(p.surface_container_high, p.card, color), mix(p.on_surface_variant, p.on_card, color));
    let rad = lerp(lerp(12.0, (b.bottom - b.top) / 2.0, shape), 8.0, heat.1);
    c.fill(b, rad, bg, 1.0)?;
    c.state(b, rad, fg, heat, 1.0)?;
    let w = b.right - b.left;
    let tw = c.width(name, STRONG)?.min(w - 26.0 - 24.0);
    let x = b.left + (w - 20.0 - 6.0 - tw) / 2.0;
    c.glyph(g, if on { icon_fill(20.0) } else { icon(20.0) }, Rect { left: x, right: x + 20.0, ..b }, fg, 1.0)?;
    c.text(name, STRONG, Rect { left: x + 26.0, right: b.right - 11.0, ..b }, fg, 1.0, LEFT)
}

/// Podpowiedź do ikony: dymek dosunięty prawym brzegiem do `right`.
pub fn tip(c: &Canvas, s: &str, right: f32, top: f32, a: f32) -> Result<()> {
    if a <= 0.0 {
        return Ok(());
    }
    let w = c.width(s, SMALL)? + 24.0;
    let r = rect(right - w, top, w, 28.0);
    c.fill(r, 14.0, c.pal.surface_container_highest, a)?;
    c.text(s, SMALL, r, c.pal.on_surface, a, MID)
}

// ------------------------------------------------------------------ pole tekstowe

pub const FIELD_PAD: f32 = 14.0;
pub const FIELD_LINE: f32 = 20.0;

/// Układ tekstu pola i przesunięcie w górę, przy którym długi tekst pokazuje linijkę z kursorem.
fn field_para(c: &Canvas, f: &Field, r: Rect) -> Result<(Para, f32)> {
    let para = c.para(&f.text, BODY, r.right - r.left - 2.0 * FIELD_PAD, 0)?;
    let over = para.caret(f.caret16())?.1 + FIELD_LINE - (r.bottom - r.top - 2.0 * FIELD_PAD);
    Ok((para, over.max(0.0)))
}

/// Pole tekstowe `b`: tło, tekst albo podpowiedź, kursor. Wysokość podaje wołający.
pub fn draw_field<B: Copy + PartialEq + Hash>(c: &Canvas, m: &Mouse<B>, b: B, f: &Field, r: Rect, hint: &str, typing: bool) -> Result<()> {
    let p = &c.pal;
    m.hits.push(b, r);
    c.fill(r, 22.0, p.surface_container_high, 1.0)?;
    c.stroke(r, 22.0, p.bright_surface, 0.7 * c.motion.to((b, "pisanie"), typing as u8 as f32, FX), 1.5)?;
    let x = r.left + FIELD_PAD;
    if f.text.is_empty() {
        c.text(hint, BODY, Rect { left: x + 4.0, bottom: r.top + 2.0 * FIELD_PAD + 18.0, ..r }, p.on_surface_variant, 1.0, LEFT)?;
    }
    let (para, over) = field_para(c, f, r)?;
    let y = r.top + FIELD_PAD;
    c.clip(inset(r, 6.0), || {
        let (cx, cy) = para.caret(f.caret16())?;
        c.draw_para(&para, x, y - over, p.on_surface, 1.0)?;
        if typing {
            c.fill(rect(x + cx, y + cy - over + 1.0, 2.0, 18.0), 1.0, p.bright_surface, 1.0)?;
        }
        Ok(())
    })
}

/// Przestawia kursor pola narysowanego w `r` na znak najbliższy punktowi okna.
pub fn click_field(c: &Canvas, f: &mut Field, r: Rect, x: f32, y: f32) {
    if let Ok(at) = field_para(c, f, r).and_then(|(p, over)| p.index_at(x - r.left - FIELD_PAD, y - r.top - FIELD_PAD + over)) {
        f.set_caret16(at);
    }
}

/// Tekst do wklejenia, gdy to Ctrl+V. Osobno, bo schowek potrafi czekać na inny program – wtedy stan okna nie może być zajęty.
pub fn pasted(hwnd: HWND, msg: u32, vk: u32) -> Option<String> {
    (msg == WM_CHAR && vk == 0x16).then(|| crate::tools::read_clipboard(hwnd, false)).flatten()
}

/// WM_CHAR i WM_KEYDOWN w polu; `r` to jego miejsce z ostatniej klatki, potrzebne tylko strzałkom w górę i w dół.
pub fn field_key(c: &Canvas, f: &mut Field, r: Option<Rect>, msg: u32, vk: u32, paste: Option<String>) -> Key {
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) < 0 };
    if let Some(t) = paste {
        f.insert(&t);
        return Key::Changed;
    }
    if msg == WM_CHAR {
        return f.char(vk, down(VK_SHIFT));
    }
    let by = match VIRTUAL_KEY(vk as u16) {
        VK_UP => -FIELD_LINE,
        VK_DOWN => FIELD_LINE,
        _ => return f.key(vk, down(VK_CONTROL)),
    };
    let at = r.and_then(|r| field_para(c, f, r).and_then(|(p, _)| {
        let (x, y) = p.caret(f.caret16())?;
        p.index_at(x, y + FIELD_LINE / 2.0 + by)
    }).ok());
    if let Some(at) = at {
        f.set_caret16(at);
    }
    Key::Changed
}
