//! Wygląd czatu z Gemmą (lokalnie) albo Claude'em w rozwiniętej wyspie.

use super::{Act, Backend, Line, Talk, Who, with};
use crate::{
    controls::{self, FIELD_LINE, FIELD_PAD, draw_field, icon_button, segments, tip},
    icons,
    input::Field,
    island::Button,
    ui::*,
};
use std::cell::Cell;
use windows::core::Result;

type Mouse = controls::Mouse<Button>;

const BUBBLE_MAX: f32 = 440.0;
const TEXT_MAX: f32 = 540.0; // dłuższe linijki źle się czyta
const FIELD_LINES: f32 = 7.0;

#[derive(Default)]
pub struct View {
    /// Odległość od końca rozmowy: 0 trzyma się najnowszej wiadomości.
    up: Cell<f32>,
    max: Cell<f32>,
    /// Wysokość rozmowy w poprzedniej klatce.
    total: Cell<f32>,
}

/// `typing` – pole ma klawiaturę.
pub fn draw(c: &Canvas, m: &Mouse, r: Rect, typing: bool) -> Result<()> {
    with(|x| x.view.paint(c, m, r, typing, x.backend, x.talk(), &x.draft)).unwrap_or(Ok(()))
}

impl View {
    pub fn scroll(&self, d: f32) {
        self.up.set((self.up.get() + d).clamp(0.0, self.max.get()));
    }

    pub fn to_end(&self) {
        self.up.set(0.0);
    }

    fn paint(&self, c: &Canvas, m: &Mouse, r: Rect, typing: bool, backend: Backend, talk: &Talk, draft: &Field) -> Result<()> {
        let p = &c.pal;
        // Niższe i węższe niż rząd narzędzi nad nimi, żeby dwa rzędy pigułek nie zlewały się w jeden blok.
        let head = Rect { bottom: r.top + 36.0, ..r };
        segments(c, m, Rect { right: r.left + 240.0, ..head }, [
            (Button::Chat(Act::Backend(Backend::Gemma)), icons::NEUROLOGY, "Gemma", backend == Backend::Gemma),
            (Button::Chat(Act::Backend(Backend::Claude)), icons::AUTO_AWESOME, "Claude", backend == Backend::Claude),
        ])?;
        icon_button(c, m, Button::Chat(Act::New), icons::ADD, rect(r.right - 36.0, r.top, 36.0, 36.0), Some(p.surface_container_high), p.on_surface)?;

        // Pole rośnie z tekstem, najwyżej do siedmiu linijek i do połowy czatu na niskim ekranie.
        let field_w = r.right - r.left - 56.0;
        let most = ((r.bottom - r.top) / 2.0 / FIELD_LINE - 2.0).floor().clamp(1.0, FIELD_LINES);
        let lines = c.para(&draft.text, BODY, field_w - 2.0 * FIELD_PAD, 0)?.h.clamp(FIELD_LINE, most * FIELD_LINE);
        let input = Rect { top: r.bottom - lines - 2.0 * FIELD_PAD, right: r.left + field_w, ..r };
        draw_field(c, m, Button::Chat(Act::Input), draft, input, if backend == Backend::Gemma { "Napisz do Gemmy" } else { "Napisz do Claude'a" }, typing)?;
        let button = rect(r.right - 48.0, r.bottom - 48.0, 48.0, 48.0);
        let busy = talk.busy();
        let (act, g, on) = if busy { (Act::Stop, icons::STOP, true) } else { (Act::Send, icons::ARROW_UPWARD, !draft.text.trim().is_empty()) };
        let k = c.motion.flag("wyślij", on).1;
        let (bg, fg) = (mix(p.surface_container_high, p.bright, k), mix(p.on_surface_variant, p.on_bright, k));
        icon_button(c, m, Button::Chat(act), g, button, Some(bg), fg)?;

        let area = Rect { top: head.bottom + 12.0, bottom: input.top - 12.0, ..r };
        // Inny model albo nowa rozmowa: treść przenika.
        let shown = backend as i64 * 2 + talk.msgs.is_empty() as i64;
        c.motion.swap(c, "rozmowa", shown, area, |_| (0.0, 0.0), || {
            if talk.msgs.is_empty() { empty(c, m, area, backend, talk.can_restore()) } else { self.messages(c, m, area, backend, talk) }
        })?;
        let new = m.heat(c, Button::Chat(Act::New)).0;
        if !talk.msgs.is_empty() { tip(c, "Nowa rozmowa", r.right, head.bottom + 6.0, new) } else { Ok(()) }
    }

    fn messages(&self, c: &Canvas, m: &Mouse, r: Rect, backend: Backend, talk: &Talk) -> Result<()> {
        let p = &c.pal;
        let w = r.right - r.left;
        let lay = |msg: &Line| -> Result<Para> {
            let (text, bold) = if msg.who == Who::Model { plain(&msg.text) } else { (msg.text.trim().to_string(), vec![]) };
            let width = match msg.who {
                Who::User => BUBBLE_MAX - 28.0,
                Who::Model => (w - 12.0).min(TEXT_MAX),
                Who::Error => (w - 56.0).min(TEXT_MAX),
            };
            let para = c.para(if text.is_empty() { "Piszę…" } else { &text }, BODY, width, 0)?;
            for (at, len) in bold {
                para.bold(at, len)?;
            }
            let h = match msg.who {
                Who::User => para.h + 20.0,
                Who::Model => para.h + 34.0,
                Who::Error => para.h + 24.0,
            };
            msg.height.set((msg.text.len(), h));
            Ok(para)
        };
        const GAP: f32 = 14.0;
        let mut total = -GAP;
        for msg in &talk.msgs {
            if msg.height.get().0 != msg.text.len() {
                lay(msg)?;
            }
            total += msg.height.get().1 + GAP;
        }
        let view = r.bottom - r.top;
        self.max.set((total - view).max(0.0));
        // Dopisywana odpowiedź nie odjeżdża komuś, kto czyta wyżej.
        let grown = total - self.total.replace(total);
        if self.up.get() > 0.0 {
            self.up.set((self.up.get() + grown).clamp(0.0, self.max.get()));
        }
        let mut y = if total < view { r.top } else { r.bottom - total + self.up.get() };
        let mut content = || {
            for (i, msg) in talk.msgs.iter().enumerate() {
                let (top, bottom) = (y, y + msg.height.get().1);
                y = bottom + GAP;
                if bottom < r.top || top > r.bottom {
                    continue;
                }
                let (para, waiting) = (&lay(msg)?, msg.text.is_empty());
                match msg.who {
                    Who::User => {
                        let b = Rect { left: r.right - para.w.min(BUBBLE_MAX - 28.0) - 28.0, top, right: r.right, bottom };
                        c.fill(b, 20.0, p.card, 1.0)?;
                        c.draw_para(para, b.left + 14.0, top + 10.0, p.on_card, 1.0)?;
                    }
                    Who::Model => {
                        let badge = rect(r.left, top, 26.0, 26.0);
                        c.cookie(badge.left + 13.0, badge.top + 13.0, 13.0, 9, 0.0, p.bright, 1.0)?;
                        let (g, name) = if backend == Backend::Gemma { (icons::NEUROLOGY, "Gemma") } else { (icons::AUTO_AWESOME, "Claude") };
                        c.glyph(g, icon_fill(16.0), badge, p.on_bright, 1.0)?;
                        c.text(name, LABEL, rect(badge.right + 8.0, top, 120.0, 26.0), p.on_surface_variant, 1.0, LEFT)?;
                        if !waiting {
                            let copy = rect(r.right - 33.0, top - 2.0, 30.0, 30.0);
                            let a = Button::Chat(Act::Copy(i as u16));
                            if copy.top >= r.top {
                                m.hits.push(a, copy);
                            }
                            c.state(copy, 15.0, p.on_surface, m.heat(c, a), 1.0)?;
                            c.glyph(icons::CONTENT_COPY, icon(16.0), copy, p.on_surface_variant, 1.0)?;
                        }
                        c.draw_para(para, r.left + 6.0, top + 34.0, if waiting { p.on_surface_variant } else { p.on_surface }, 1.0)?;
                    }
                    Who::Error => {
                        let b = Rect { left: r.left, top, right: r.right, bottom };
                        c.fill(b, 16.0, p.surface_container_high, 1.0)?;
                        c.glyph(icons::ERROR, icon_fill(20.0), rect(b.left + 14.0, top + 12.0, 20.0, 20.0), p.tertiary_surface, 1.0)?;
                        c.draw_para(para, b.left + 44.0, top + 12.0, p.on_surface, 1.0)?;
                    }
                }
            }
            Ok(())
        };
        if total > view { c.mask(r, 16.0, content) } else { content() }
    }
}

fn empty(c: &Canvas, m: &Mouse, r: Rect, backend: Backend, restore: bool) -> Result<()> {
    let p = &c.pal;
    let (g, title, about) = match backend {
        Backend::Gemma => (icons::NEUROLOGY, "Gemma", "Działa na Twoim komputerze, bez internetu i limitów."),
        Backend::Claude => (icons::AUTO_AWESOME, "Claude", "Zużywa limit Twojej subskrypcji Claude Code."),
    };
    let words = if restore { 116.0 } else { 56.0 };
    let badge = if r.bottom - r.top >= words + 102.0 { 102.0 } else { 0.0 }; // na bardzo niskim ekranie same słowa
    let (cx, mut y) = ((r.left + r.right) / 2.0, (r.top + r.bottom - words - badge) / 2.0);
    if badge > 0.0 {
        c.cookie(cx, y + 44.0, 44.0, 9, 0.0, p.card, 1.0)?;
        c.glyph(g, icon_fill(44.0), rect(cx - 30.0, y + 14.0, 60.0, 60.0), p.on_card, 1.0)?;
        y += badge;
    }
    c.text(title, HEAD, Rect { top: y, bottom: y + 30.0, ..r }, p.on_surface, 1.0, MID)?;
    c.text(about, BODY, Rect { top: y + 34.0, bottom: y + 56.0, ..r }, p.on_surface_variant, 1.0, MID)?;
    if restore {
        let b = rect(cx - 122.0, y + 76.0, 244.0, 40.0);
        let act = Button::Chat(Act::Restore);
        m.hits.push(act, b);
        c.fill(b, 20.0, p.surface_container_high, 1.0)?;
        c.state(b, 20.0, p.on_surface, m.heat(c, act), 1.0)?;
        c.text("Przywróć poprzednią rozmowę", STRONG, b, p.on_surface, 1.0, MID)?;
    }
    Ok(())
}

/// Modele mimo prośby używają odrobiny Markdownu: pogrubienia i nagłówki zamienia na zakresy pogrubione
/// (UTF-16), punktory na „•”, resztę zostawia. Kod między „```” przechodzi co do znaku.
pub fn plain(s: &str) -> (String, Vec<(u32, u32)>) {
    let (mut out, mut bold, mut n) = (String::new(), Vec::new(), 0u32);
    let (mut code, mut first) = (false, true);
    let push = |out: &mut String, n: &mut u32, s: &str| {
        out.push_str(s);
        *n += s.encode_utf16().count() as u32;
    };
    for line in s.trim().lines() {
        let text = line.trim_start();
        let fence = text.strip_prefix("```");
        if fence.is_some_and(|rest| !rest.contains("```")) {
            code = !code;
            continue;
        }
        if !std::mem::take(&mut first) {
            push(&mut out, &mut n, "\n");
        }
        if code || fence.is_some() {
            push(&mut out, &mut n, if code { line } else { text.trim_matches('`') });
            continue;
        }
        let start = n;
        let pad = &line[..line.len() - text.len()];
        let title = text.trim_start_matches('#');
        let heading = title.len() < text.len() && title.starts_with(' ');
        let text = if heading {
            title.trim_start()
        } else if let Some(item) = text.strip_prefix("- ").or_else(|| text.strip_prefix("* ")) {
            push(&mut out, &mut n, pad);
            push(&mut out, &mut n, "•  ");
            item
        } else {
            push(&mut out, &mut n, pad);
            text
        };
        // Zostaje niesparowane „**” (np. w trakcie pisania) i potęga: a**2 + b**2.
        let mut rest = text;
        while let Some(at) = rest.find("**") {
            let inner = &rest[at + 2..];
            let opens = !rest[..at].ends_with(char::is_alphanumeric) && !inner.starts_with(char::is_whitespace);
            let end = inner.match_indices("**").map(|x| x.0).find(|&e| {
                e > 0 && !inner[..e].ends_with(char::is_whitespace) && !inner[e + 2..].starts_with(|c: char| c.is_ascii_digit())
            });
            if let Some(e) = end.filter(|_| opens) {
                push(&mut out, &mut n, &rest[..at]);
                let from = n;
                push(&mut out, &mut n, &inner[..e]);
                bold.push((from, n - from));
                rest = &inner[e + 2..];
            } else {
                push(&mut out, &mut n, &rest[..at + 2]);
                rest = inner;
            }
        }
        push(&mut out, &mut n, rest);
        if heading {
            bold.push((start, n - start));
        }
    }
    (out, bold)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_na_zwykly_tekst() {
        let (s, b) = plain("## Wzór\nPole to **πr²**, a obwód **2πr**.\n- raz\n  * dwa\n```rust\nlet x = 1;\n```");
        assert_eq!(s, "Wzór\nPole to πr², a obwód 2πr.\n•  raz\n  •  dwa\nlet x = 1;");
        let units: Vec<u16> = s.encode_utf16().collect();
        let cut: Vec<String> = b.iter().map(|&(at, len)| String::from_utf16(&units[at as usize..(at + len) as usize]).unwrap()).collect();
        assert_eq!(cut, ["Wzór", "πr²", "2πr"]);
        assert_eq!(plain("a **b"), ("a **b".into(), vec![]), "urwane w połowie");
        assert_eq!(plain("#1 na liście").0, "#1 na liście");
        assert_eq!(plain("**Heron**a i **wzór**").0, "Herona i wzór");
    }

    #[test]
    fn kod_i_potegi_bez_zmian() {
        let code = "# usuń stare\nrm -rf build\n\n    # komentarz\n  - a\nreturn a**2 + b**2";
        assert_eq!(plain(&format!("```bash\n{code}\n```")).0, code);
        assert_eq!(plain("Zrób:\n```\n# x\n```\n- raz").0, "Zrób:\n# x\n•  raz");
        assert_eq!(plain("```git status```").0, "git status");
        for s in ["a**2 + b**2 = c**2", "f(**kwargs, **opts)", "2 ** 3 ** 4"] {
            assert_eq!(plain(s), (s.into(), vec![]));
        }
    }
}
