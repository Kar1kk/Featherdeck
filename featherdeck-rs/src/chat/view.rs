//! Wygląd czatu w rozwiniętej wyspie: agenci, rozmowa, dołączone obrazy i pole.

use crate::lang::tr;
use super::{Act, Chat, Line, Talk, Who, agent::{Agent, Kind}, image::Image, with};
use crate::{
    controls::{self, FIELD_LINE, FIELD_PAD, draw_field, icon_button, segment, tip},
    icons,
    island::Button,
    ui::*,
};
use std::cell::Cell;
use windows::core::Result;

type Mouse = controls::Mouse<Button>;

const BUBBLE_MAX: f32 = 440.0;
const TEXT_MAX: f32 = 540.0; // dłuższe linijki źle się czyta
const FIELD_LINES: f32 = 7.0;
const TILE: f32 = 64.0; // obraz dołączony do szkicu
const PHOTO: f32 = 96.0; // obraz w wysłanej wiadomości

#[derive(Default)]
pub struct View {
    /// Odległość od końca rozmowy: 0 trzyma się najnowszej wiadomości.
    up: Cell<f32>,
    max: Cell<f32>,
    /// Wysokość rozmowy w poprzedniej klatce.
    total: Cell<f32>,
    /// Przewinięcie rzędu agentów i agent (z ich liczbą), do którego je ostatnio dopasowano.
    left: Cell<f32>,
    fitted: Cell<(usize, usize)>,
}

/// `typing` – pole ma klawiaturę.
pub fn draw(c: &Canvas, m: &Mouse, r: Rect, typing: bool) -> Result<()> {
    with(|x| x.view.paint(c, m, r, typing, x)).unwrap_or(Ok(()))
}

impl View {
    pub fn scroll(&self, d: f32) {
        self.up.set((self.up.get() + d).clamp(0.0, self.max.get()));
    }

    pub fn to_end(&self) {
        self.up.set(0.0);
    }

    pub fn scroll_agents(&self, d: f32) {
        self.left.set(self.left.get() + d); // granice zna dopiero rysowanie
    }

    fn paint(&self, c: &Canvas, m: &Mouse, r: Rect, typing: bool, x: &Chat) -> Result<()> {
        let (p, agent, talk) = (&c.pal, x.agent(), &x.talks[x.at]);
        // Niższe i węższe niż rząd narzędzi nad nimi, żeby dwa rzędy pigułek nie zlewały się w jeden blok.
        let head = Rect { bottom: r.top + 36.0, ..r };
        self.agents(c, m, Rect { right: r.right - 48.0, ..head }, &x.agents, x.at)?;
        icon_button(c, m, Button::Chat(Act::New), icons::ADD, rect(r.right - 36.0, r.top, 36.0, 36.0), Some(p.surface_container_high), p.on_surface)?;

        // Pole rośnie z tekstem, najwyżej do siedmiu linijek i do połowy czatu na niskim ekranie.
        let field = Rect { left: r.left + 44.0, right: r.right - 56.0, ..r };
        let most = ((r.bottom - r.top) / 2.0 / FIELD_LINE - 2.0).floor().clamp(1.0, FIELD_LINES);
        let lines = c.para(&x.draft.text, BODY, field.right - field.left - 2.0 * FIELD_PAD, 0)?.h.clamp(FIELD_LINE, most * FIELD_LINE);
        let input = Rect { top: r.bottom - lines - 2.0 * FIELD_PAD, ..field };
        draw_field(c, m, Button::Chat(Act::Input), &x.draft, input, tr("Napisz wiadomość", "Write a message"), typing)?;
        let attach = rect(r.left - 2.0, r.bottom - 44.0, 40.0, 40.0);
        icon_button(c, m, Button::Chat(Act::Attach), icons::IMAGE, attach, None, p.on_surface_variant)?;
        let button = rect(r.right - 48.0, r.bottom - 48.0, 48.0, 48.0);
        let busy = talk.busy();
        let ready = x.loading == 0 && x.drafting();
        let (act, g, on) = if busy { (Act::Stop, icons::STOP, true) } else { (Act::Send, icons::ARROW_UPWARD, ready) };
        let k = c.motion.flag("wyślij", on).1;
        let (bg, fg) = (mix(p.surface_container_high, p.bright, k), mix(p.on_surface_variant, p.on_bright, k));
        icon_button(c, m, Button::Chat(act), g, button, Some(bg), fg)?;

        let mut bottom = input.top;
        if !x.note.is_empty() {
            c.text(&x.note, SMALL, rect(field.left + 6.0, bottom - 24.0, r.right - field.left - 6.0, 20.0), p.on_surface, 1.0, LEFT)?;
            bottom -= 24.0;
        }
        if !x.images.is_empty() || x.loading > 0 {
            bottom -= TILE + 8.0;
            self.tiles(c, m, field.left, bottom, &x.images, x.loading)?;
        }
        let area = Rect { top: head.bottom + 12.0, bottom: bottom - 12.0, ..r };
        // Inny agent albo nowa rozmowa: treść przenika.
        let shown = x.at as i64 * 2 + talk.msgs.is_empty() as i64;
        c.motion.swap(c, "rozmowa", shown, area, |_| (0.0, 0.0), || {
            if talk.msgs.is_empty() { empty(c, m, area, agent, talk.can_restore()) } else { self.messages(c, m, area, agent, talk) }
        })?;
        tip(c, tr("Dodaj obraz", "Add image"), attach.left + c.width(tr("Dodaj obraz", "Add image"), SMALL)? + 24.0, attach.top - 32.0, m.heat(c, Button::Chat(Act::Attach)).0)?;
        let new = m.heat(c, Button::Chat(Act::New)).0;
        if !talk.msgs.is_empty() { tip(c, tr("Nowa rozmowa", "New chat"), r.right, head.bottom + 6.0, new) } else { Ok(()) }
    }

    /// Dwóch agentów to dwie równe pigułki; większa liczba dostaje szerokości z nazw, a gdy się nie mieści, przewija się kółkiem.
    fn agents(&self, c: &Canvas, m: &Mouse, r: Rect, agents: &[Agent], at: usize) -> Result<()> {
        const GAP: f32 = 4.0;
        const PEEK: f32 = 28.0; // tyle widać sąsiada, żeby było wiadomo, że rząd idzie dalej
        let least = if agents.len() <= 2 { 118.0 } else { 0.0 };
        let mut spots = Vec::with_capacity(agents.len());
        let mut total = 0.0;
        for a in agents {
            let w = (c.width(&a.name, STRONG)? + 54.0).clamp(least, 180.0);
            spots.push((total, w));
            total += w + GAP;
        }
        let view = r.right - r.left;
        let (x, w) = spots[at];
        if self.fitted.replace((at, agents.len())) != (at, agents.len()) {
            self.left.set(self.left.get().max(x + w + PEEK - view).min(x - PEEK));
        }
        self.left.set(self.left.get().min(total - GAP - view).max(0.0));
        let content = || {
            for (i, (a, (x, w))) in agents.iter().zip(spots).enumerate() {
                let b = rect(r.left + x - self.left.get(), r.top, w, r.bottom - r.top);
                let act = Button::Chat(Act::Agent(i as u16));
                let seen = Rect { left: b.left.max(r.left), right: b.right.min(r.right), ..b };
                if seen.right - seen.left > 4.0 {
                    m.hits.push(act, seen);
                    segment(c, m, b, act, glyph(a.kind), &a.name, i == at)?;
                }
            }
            Ok(())
        };
        if total - GAP > view { c.mask(r, 12.0, content) } else { content() }
    }

    /// Obrazy czekające na wysłanie, każdy z krzyżykiem; puste kafle to pliki, które się wczytują.
    fn tiles(&self, c: &Canvas, m: &Mouse, left: f32, top: f32, images: &[Image], loading: usize) -> Result<()> {
        let p = &c.pal;
        for i in 0..images.len() + loading {
            let b = rect(left + i as f32 * (TILE + 8.0), top, TILE, TILE);
            let Some(image) = images.get(i) else {
                c.fill(b, 14.0, p.surface_container_high, 1.0)?;
                c.glyph(icons::IMAGE, icon(20.0), b, p.on_surface_variant, 1.0)?;
                continue;
            };
            photo(c, image, b)?;
            let act = Button::Chat(Act::Detach(i as u16));
            let x = rect(b.right - 26.0, b.top + 2.0, 24.0, 24.0);
            m.hits.push(act, x);
            c.fill(x, 12.0, p.surface_container_highest, 1.0)?;
            c.state(x, 12.0, p.on_surface, m.heat(c, act), 1.0)?;
            c.glyph(icons::CLOSE, icon(16.0), x, p.on_surface, 1.0)?;
        }
        Ok(())
    }

    fn messages(&self, c: &Canvas, m: &Mouse, r: Rect, agent: &Agent, talk: &Talk) -> Result<()> {
        let p = &c.pal;
        let w = r.right - r.left;
        let lay = |msg: &Line| -> Result<Para> {
            let (text, bold) = if msg.who == Who::Model { plain(&msg.text) } else { (msg.text.trim().to_string(), vec![]) };
            let width = match msg.who {
                Who::User => BUBBLE_MAX - 28.0,
                Who::Model => (w - 12.0).min(TEXT_MAX),
                Who::Error => (w - 56.0).min(TEXT_MAX),
            };
            let para = c.para(if text.is_empty() { tr("Piszę…", "Typing…") } else { &text }, BODY, width, 0)?;
            for (at, len) in bold {
                para.bold(at, len)?;
            }
            let h = match msg.who {
                Who::User => bubble(msg, para.h) + if msg.images.is_empty() { 0.0 } else { PHOTO + 6.0 },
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
                        for (i, image) in msg.images.iter().rev().enumerate() {
                            photo(c, image, rect(r.right - PHOTO - i as f32 * (PHOTO + 6.0), top, PHOTO, PHOTO))?;
                        }
                        if !msg.text.is_empty() {
                            let b = Rect { left: r.right - para.w.min(BUBBLE_MAX - 28.0) - 28.0, top: bottom - bubble(msg, para.h), right: r.right, bottom };
                            c.fill(b, 20.0, p.card, 1.0)?;
                            c.draw_para(para, b.left + 14.0, b.top + 10.0, p.on_card, 1.0)?;
                        }
                    }
                    Who::Model => {
                        let badge = rect(r.left, top, 26.0, 26.0);
                        c.cookie(badge.left + 13.0, badge.top + 13.0, 13.0, 9, 0.0, p.bright, 1.0)?;
                        c.glyph(glyph(agent.kind), icon_fill(16.0), badge, p.on_bright, 1.0)?;
                        c.text(&agent.name, LABEL, rect(badge.right + 8.0, top, 320.0, 26.0), p.on_surface_variant, 1.0, LEFT)?;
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

fn glyph(kind: Kind) -> &'static str {
    match kind {
        Kind::Ollama => icons::NEUROLOGY,
        Kind::Claude => icons::AUTO_AWESOME,
        Kind::OpenAi => icons::ROBOT_2,
    }
}

/// Wysokość dymku z tekstem; wiadomość z samym obrazem go nie ma.
fn bubble(msg: &Line, text: f32) -> f32 {
    if msg.text.is_empty() { -6.0 } else { text + 20.0 }
}

// shortcut: bitmapa powstaje w każdej klatce (do 150 KB na obraz); gdyby obrazów było więcej niż kilka, trzymać ID2D1Bitmap
fn photo(c: &Canvas, i: &Image, r: Rect) -> Result<()> {
    let (w, h, px) = &*i.thumb;
    c.image(&c.bitmap(*w, *h, px)?, r, 14.0, 1.0)
}

fn empty(c: &Canvas, m: &Mouse, r: Rect, agent: &Agent, restore: bool) -> Result<()> {
    let p = &c.pal;
    if r.bottom - r.top < 56.0 {
        return Ok(()); // na najniższym ekranie dołączone obrazy zajmują to miejsce
    }
    let restore = restore && r.bottom - r.top >= 116.0;
    let words = if restore { 116.0 } else { 56.0 };
    let badge = if r.bottom - r.top >= words + 102.0 { 102.0 } else { 0.0 }; // na bardzo niskim ekranie same słowa
    let (cx, mut y) = ((r.left + r.right) / 2.0, (r.top + r.bottom - words - badge) / 2.0);
    if badge > 0.0 {
        c.cookie(cx, y + 44.0, 44.0, 9, 0.0, p.card, 1.0)?;
        c.glyph(glyph(agent.kind), icon_fill(44.0), rect(cx - 30.0, y + 14.0, 60.0, 60.0), p.on_card, 1.0)?;
        y += badge;
    }
    c.text(&agent.name, HEAD, Rect { top: y, bottom: y + 30.0, ..r }, p.on_surface, 1.0, MID)?;
    c.text(&agent.about(), BODY, Rect { top: y + 34.0, bottom: y + 56.0, ..r }, p.on_surface_variant, 1.0, MID)?;
    if restore {
        let b = rect(cx - 122.0, y + 76.0, 244.0, 40.0);
        let act = Button::Chat(Act::Restore);
        m.hits.push(act, b);
        c.fill(b, 20.0, p.surface_container_high, 1.0)?;
        c.state(b, 20.0, p.on_surface, m.heat(c, act), 1.0)?;
        c.text(tr("Przywróć poprzednią rozmowę", "Restore previous chat"), STRONG, b, p.on_surface, 1.0, MID)?;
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
