//! Lista rozwijana pod kafelkiem Wi-Fi albo Bluetooth.

use crate::lang::tr;
use super::*;
use crate::links::{List, Row, Session, Tap, Trouble};

const ROW_H: f32 = 52.0;
const TIE_H: f32 = 40.0; // karta pod siecią, z którą łączy się ich kilka
const FOOT_H: f32 = 40.0;
const PAD: f32 = 8.0;
/// Szerokość „Rozłącz”; angielskie „Disconnect” jest dłuższe.
fn drop_w() -> f32 { if crate::lang::en() { 92.0 } else { 76.0 } }

fn height(r: &Row) -> f32 {
    ROW_H + if r.ties.len() > 1 { r.ties.len() as f32 * TIE_H } else { 0.0 }
}

impl Right {
    /// Włącza albo wyłącza czytanie listy tak, jak wymaga tego to, co widać: panel otwarty, lista rozwinięta, radio włączone.
    pub fn sync(&mut self, hwnd: windows::Win32::Foundation::HWND, open: bool) {
        let on = self.drawer.map(|d| quick::update(|q| q.on(d)));
        if on == Some(None) {
            self.drawer = None; // karta odpięta razem z kafelkiem
        }
        let want = self.drawer.filter(|_| open && on == Some(Some(true)));
        if self.links.as_ref().map(|l| l.kind) != want {
            self.links = want.map(|kind| Session::start(kind, hwnd));
        }
    }

    /// Kliknięcie w liście. Zwraca adres, gdy resztę robi Windows.
    pub fn link(&self, a: Act) -> Option<&'static str> {
        let wifi = self.drawer == Some(Switch::Wifi);
        match a {
            Act::LinkAllow => return Some("ms-settings:privacy-location"),
            Act::LinkAdd => return Some("ms-settings:connecteddevices"),
            Act::LinkMore => return Some(if wifi { "ms-settings:network-wifi" } else { "ms-settings:bluetooth" }),
            _ => {}
        }
        let links = self.links.as_ref()?;
        match a {
            Act::Link(id) => match links.list().rows?.iter().find(|r| r.id == id)?.tap {
                Tap::Join => links.set(id, true),
                Tap::Windows => return Some("ms-availablenetworks:"),
                Tap::None => {}
            },
            Act::LinkDrop(id) => links.set(id, false),
            _ => {}
        }
        None
    }

    /// Lista pod rzędem kafelków `row`, rozwinięta dla `open`. Zwraca zajęte miejsce razem z odstępem.
    pub(super) fn links(&self, c: &Canvas, m: &Mouse, r: Rect, (row, open): (usize, Option<Switch>), d: &Data) -> Result<f32> {
        // Na niskim ekranie lista zostawia miejsce reszcie panelu; ucięty w połowie wiersz pokazuje, że jest co przewijać.
        let most = (((r.bottom - r.top) * 0.4 / ROW_H).floor() + 0.5).clamp(2.5, 6.5) * ROW_H;
        let rows = d.links.and_then(|l| l.rows.as_deref()).filter(|l| !l.is_empty());
        let body = rows.map_or(if d.links.is_some_and(|l| l.trouble == Some(Trouble::Denied)) { 138.0 } else { 84.0 }, |l| l.iter().map(height).sum::<f32>().min(most));
        let area = Rect { bottom: r.top + PAD + body + PAD + FOOT_H + PAD, ..r };
        let shown: Vec<_> = open.iter().map(|k| (*k as u64, area)).collect();
        let whole = if open.is_some() { area.bottom - area.top + GAP } else { 0.0 };
        // Lista odsłania się dokładnie o tyle, o ile zjechało to, co pod nią; gasnąca nie prześwituje między wracającymi kafelkami.
        let h = c.motion.to(("wysokość listy", row), whole, DEFAULT).max(0.0);
        c.clip(Rect { bottom: r.top + h, ..r }, || {
            for (dy, a) in c.motion.list(c, ("lista", row), Rect { bottom: r.top + 2000.0, ..r }, &shown, 0.0)? {
                let kind = open.unwrap_or(Switch::Wifi);
                self.links_span.set((area.top, area.bottom));
                let now = Rect { bottom: area.top + (h - GAP).max(0.0), ..area };
                c.moved(area, 0.0, dy, a, || {
                    c.fill(now, R, c.pal.surface_container, 1.0)?;
                    c.mask(now, R, || {
                        let inner = inset(area, PAD);
                        let view = Rect { bottom: inner.top + body, ..inner };
                        match rows {
                            Some(l) => self.link_rows(c, m, view, kind, l, d.links.unwrap_or(&List::default()))?,
                            None => empty(c, m, view, kind, d.links)?,
                        }
                        foot(c, m, Rect { top: view.bottom + PAD, ..inner }, kind)
                    })
                })?;
            }
            Ok(())
        })?;
        Ok(whole)
    }

    fn link_rows(&self, c: &Canvas, m: &Mouse, view: Rect, kind: Switch, rows: &[Row], l: &List) -> Result<()> {
        let at = self.links_at.fit(rows.iter().map(height).sum(), view.bottom - view.top);
        let mut y = view.top - at;
        let places: Vec<_> = rows.iter().map(|r| {
            y += height(r);
            (r.id, rect(view.left, y - height(r), view.right - view.left, height(r)))
        }).collect();
        c.mask(view, 14.0, || {
            let shown = c.motion.list(c, ("wiersze", kind), view, &places, at)?;
            for ((r, (_, line)), (dy, a)) in rows.iter().zip(places).zip(shown) {
                if line.bottom + dy.max(0.0) < view.top || line.top + dy.min(0.0) > view.bottom {
                    continue;
                }
                c.moved(line, 0.0, dy, a, || link_row(c, m, line, view, r, l))?;
            }
            Ok(())
        })?;
        self.links_at.bar(c, Rect { right: view.right + 5.0, ..view })
    }
}

fn link_row(c: &Canvas, m: &Mouse, r: Rect, view: Rect, row: &Row, l: &List) -> Result<()> {
    let (p, a) = (&c.pal, Act::Link(row.id));
    let line = Rect { bottom: r.top + ROW_H, ..r };
    let mine = |id: u64| id == row.id || row.ties.iter().any(|t| t.0 == id);
    let busy = l.busy.filter(|b| mine(b.0));
    let error = l.error.filter(|e| busy.is_none() && mine(e.0));
    let many = row.ties.len() > 1;
    if let [(id, _)] = row.ties[..] {
        drop_button(c, m, line, view, id, l.busy.is_some())?;
    }
    if row.tap != Tap::None {
        if l.busy.is_none() {
            push_visible(m, a, line, view);
        }
        c.state(line, 14.0, p.on_surface, m.heat(c, a), 1.0)?;
    }
    let badge = rect(line.left + 6.0, line.top + 7.0, 38.0, 38.0);
    let (shape, k) = c.motion.flag((a, "połączony"), row.on);
    c.fill(badge, lerp(19.0, 13.0, shape), mix(p.surface_container_highest, p.bright, k), 1.0)?;
    let fg = mix(p.on_surface_variant, p.on_bright, k);
    // Brakujące kreski zasięgu są przygaszone, jak w Windows.
    if row.icon != icons::WIFI && [icons::SIGNAL_WIFI_0_BAR, icons::WIFI_1_BAR, icons::WIFI_2_BAR].contains(&row.icon) {
        c.glyph(icons::WIFI, icon(22.0), badge, fg, 0.3)?;
    }
    if row.icon != icons::SIGNAL_WIFI_0_BAR {
        c.glyph(row.icon, icon(22.0), badge, fg, 1.0)?;
    }
    let end = line.right - if row.ties.len() == 1 { drop_w() + 4.0 } else { 0.0 }; // kłódka i tekst kończą się przed przyciskiem
    let right = end - if row.lock || row.ties.len() != 1 { 34.0 } else { 8.0 };
    let text = Rect { left: badge.right + 12.0, right, ..line };
    c.text(&row.name, STRONG, Rect { top: line.top + 7.0, bottom: line.top + 26.0, ..text }, p.on_surface, 1.0, LEFT)?;
    let (note, color) = match (busy, error) {
        (Some((_, true)), _) => (tr("Łączenie…", "Connecting…"), p.bright_surface),
        (Some(_), _) => (tr("Rozłączanie…", "Disconnecting…"), p.bright_surface),
        (_, Some((_, why))) => (why, p.tertiary_surface),
        _ => (row.note.as_str(), p.on_surface_variant),
    };
    c.text(note, SMALL, Rect { top: line.top + 26.0, bottom: line.top + 44.0, ..text }, color, 1.0, LEFT)?;
    if row.lock {
        c.glyph(icons::LOCK, icon_fill(16.0), Rect { left: end - 30.0, right: end - 10.0, ..line }, p.on_surface_variant, 0.8)?;
    }
    for (i, (id, name)) in row.ties.iter().enumerate().filter(|_| many) {
        let tie = rect(r.left, line.bottom + i as f32 * TIE_H, r.right - r.left, TIE_H);
        c.text(name, SMALL, Rect { left: text.left, right: tie.right - drop_w() - 12.0, ..tie }, p.on_surface_variant, 1.0, LEFT)?;
        drop_button(c, m, tie, view, *id, l.busy.is_some())?;
    }
    Ok(())
}

fn drop_button(c: &Canvas, m: &Mouse, line: Rect, view: Rect, id: u64, busy: bool) -> Result<()> {
    let (a, p) = (Act::LinkDrop(id), &c.pal);
    let mid = (line.top + line.bottom) / 2.0;
    let b = rect(line.right - drop_w() - 4.0, mid - 16.0, drop_w(), 32.0);
    if !busy {
        push_visible(m, a, b, view);
    }
    let heat = m.heat(c, a);
    let (rad, dim) = (lerp(16.0, 10.0, heat.1), c.motion.to((a, "zajęty"), if busy { 0.45 } else { 1.0 }, FX));
    c.fill(b, rad, p.surface_container_highest, dim)?;
    c.state(b, rad, p.on_surface, heat, dim)?;
    c.text(tr("Rozłącz", "Disconnect"), LABEL, b, p.on_surface, dim, MID)
}

/// Zamiast wierszy: radio wyłączone, wczytywanie, pusto, brak zgody albo błąd.
fn empty(c: &Canvas, m: &Mouse, r: Rect, kind: Switch, l: Option<&List>) -> Result<()> {
    let (p, wifi) = (&c.pal, kind == Switch::Wifi);
    let pick = |a, b| if wifi { a } else { b };
    let (g, s) = match l.map(|l| (l.trouble, &l.rows)) {
        None => (pick(icons::WIFI_OFF, icons::BLUETOOTH_DISABLED), pick(tr("Włącz Wi-Fi, żeby zobaczyć sieci", "Turn on Wi-Fi to see networks"), tr("Włącz Bluetooth, żeby zobaczyć urządzenia", "Turn on Bluetooth to see devices"))),
        Some((Some(Trouble::Denied), _)) => (icons::VISIBILITY_OFF, tr("Windows pokazuje sieci tylko za zgodą na lokalizację", "Windows needs location access to list networks")),
        Some((Some(Trouble::Failed), _)) => (icons::ERROR, pick(tr("Nie udało się odczytać sieci", "Couldn’t read networks"), tr("Nie udało się odczytać urządzeń", "Couldn’t read devices"))),
        Some((_, None)) => (pick(icons::WIFI, icons::BLUETOOTH), pick(tr("Szukam sieci…", "Looking for networks…"), tr("Szukam urządzeń…", "Looking for devices…"))),
        Some(_) => (pick(icons::WIFI_OFF, icons::BLUETOOTH), pick(tr("Nie widać żadnej sieci", "No networks in range"), tr("Brak sparowanych urządzeń", "No paired devices"))),
    };
    let top = r.top + 10.0;
    c.glyph(g, icon(26.0), Rect { top, bottom: top + 32.0, ..r }, p.on_surface_variant, 1.0)?;
    c.text(s, SMALL, Rect { top: top + 38.0, bottom: top + 58.0, ..r }, p.on_surface_variant, 1.0, MID)?;
    if l.is_some_and(|l| l.trouble == Some(Trouble::Denied)) {
        let w = c.width(tr("Zmień w ustawieniach", "Open settings"), LABEL)? + 32.0;
        let b = rect((r.left + r.right - w) / 2.0, top + 72.0, w, 36.0);
        m.hits.push(Act::LinkAllow, b);
        let heat = m.heat(c, Act::LinkAllow);
        let rad = lerp(18.0, 12.0, heat.1);
        c.fill(b, rad, p.bright, 1.0)?;
        c.state(b, rad, p.on_bright, heat, 1.0)?;
        c.text(tr("Zmień w ustawieniach", "Open settings"), LABEL, b, p.on_bright, 1.0, MID)?;
    }
    Ok(())
}

/// Odnośniki do Windows na dole listy.
fn foot(c: &Canvas, m: &Mouse, r: Rect, kind: Switch) -> Result<()> {
    let all: &[_] = if kind == Switch::Wifi {
        &[(Act::LinkMore, icons::OPEN_IN_NEW, tr("Ustawienia Wi-Fi w Windows", "Windows Wi-Fi settings"))]
    } else {
        &[(Act::LinkAdd, icons::ADD, tr("Dodaj urządzenie", "Add device")), (Act::LinkMore, icons::OPEN_IN_NEW, tr("Ustawienia Windows", "Windows settings"))]
    };
    let p = &c.pal;
    for (b, &(a, g, name)) in cells(Rect { bottom: r.top + FOOT_H, ..r }, all.len()).zip(all) {
        m.hits.push(a, b);
        let heat = m.heat(c, a);
        let rad = lerp(14.0, 10.0, heat.1);
        c.fill(b, rad, p.surface_container_high, 1.0)?;
        c.state(b, rad, p.on_surface, heat, 1.0)?;
        let x = (b.left + b.right - 24.0 - c.width(name, LABEL)?) / 2.0;
        c.glyph(g, icon(18.0), Rect { left: x, right: x + 18.0, ..b }, p.on_surface_variant, 1.0)?;
        c.text(name, LABEL, Rect { left: x + 24.0, ..b }, p.on_surface, 1.0, LEFT)?;
    }
    Ok(())
}
