//! Kalendarz miesiąca: obliczenia i siatka wspólna dla pulpitu i prawego panelu.

use crate::lang::tr;
use crate::{palette::{Color, contrast}, tools::Tools, ui::*};
use windows::{Win32::Foundation::SYSTEMTIME, core::Result};

/// Rok, miesiąc i dzień (oba od 1).
pub type Day = (i32, u32, u32);

/// Nazwa miesiąca do tytułu („grudzień”, „December”); `m` od 1.
pub fn month_name(m: u32) -> &'static str {
    [
        tr("styczeń", "January"), tr("luty", "February"), tr("marzec", "March"), tr("kwiecień", "April"), tr("maj", "May"), tr("czerwiec", "June"),
        tr("lipiec", "July"), tr("sierpień", "August"), tr("wrzesień", "September"), tr("październik", "October"), tr("listopad", "November"),
        tr("grudzień", "December"),
    ][m as usize - 1]
}

/// Dzień tygodnia (0 = poniedziałek) – algorytm Sakamoto.
fn weekday(y: i32, m: u32, d: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    let sunday0 = (y + y / 4 - y / 100 + y / 400 + T[m as usize - 1] + d as i32).rem_euclid(7);
    ((sunday0 + 6) % 7) as u32
}

fn days_in(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Dzień z pliku („2027-01-12”); zły zapis i nieistniejąca data to `None`.
pub fn parse(s: &str) -> Option<Day> {
    let mut p = s.split('-');
    let (y, m, d) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    (p.next().is_none() && (2000..=9999).contains(&y) && (1..=12).contains(&m) && (1..=days_in(y, m)).contains(&d)).then_some((y, m, d))
}

pub fn iso((y, m, d): Day) -> String {
    format!("{y}-{m:02}-{d:02}")
}

/// Data krótka („wt., 12 sty”) i pełna („wtorek, 12 stycznia”).
pub fn names((y, m, d): Day) -> (String, String) {
    crate::dates(&SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wDayOfWeek: (weekday(y, m, d) as u16 + 1) % 7, ..Default::default() })
}

/// Podpis przy zadaniu: „dziś”, „jutro” albo krótka data.
pub fn label(day: Day, today: Day) -> String {
    let (y, m, d) = today;
    let tomorrow = if d < days_in(y, m) { (y, m, d + 1) } else { let (y, m) = shift((y, m), 1); (y, m, 1) };
    if day == today { tr("dziś", "today").into() } else if day == tomorrow { tr("jutro", "tomorrow").into() } else { names(day).0 }
}

/// Miesiąc przesunięty o `by` (najwyżej o rok).
pub fn shift((y, m): (i32, u32), by: i32) -> (i32, u32) {
    let n = y * 12 + m as i32 - 1 + by;
    (n.div_euclid(12), n.rem_euclid(12) as u32 + 1)
}

/// Kółko na dzień w jego polu.
pub fn round(cell: Rect) -> Rect {
    center(cell, (cell.bottom - cell.top).min(cell.right - cell.left).min(32.0))
}

fn cell(r: Rect, col: u32, row: u32) -> Rect {
    let (cw, rh) = ((r.right - r.left) / 7.0, (r.bottom - r.top) / 7.0);
    rect(r.left + col as f32 * cw, r.top + row as f32 * rh, cw, rh)
}

/// Dni miesiąca i ich pola w siatce `grid` narysowanej w `r`.
pub fn days(r: Rect, (y, m): (i32, u32)) -> impl Iterator<Item = (Day, Rect)> {
    let first = weekday(y, m, 1);
    (1..=days_in(y, m)).map(move |d| ((y, m, d), cell(r, (first + d - 1) % 7, 1 + (first + d - 1) / 7)))
}

/// Dzień i kolor niezrobionego zadania; bez koloru kropka jest w kolorze tekstu.
pub type Mark = (Day, Option<Color>);

fn weekdays() -> [&'static str; 7] {
    [tr("pn", "Mo"), tr("wt", "Tu"), tr("śr", "We"), tr("cz", "Th"), tr("pt", "Fr"), tr("so", "Sa"), tr("nd", "Su")]
}

/// Siatka: nagłówek dni i sześć tygodni równo rozłożonych w prostokącie. `today` w jasnym kółku, dni z `marks` mają po kropce na zadanie;
/// `dim` to nagłówek i weekendy.
pub fn grid(c: &Canvas, r: Rect, month: (i32, u32), today: Day, marks: &[Mark], (text, dim): (Color, Color)) -> Result<()> {
    let p = &c.pal;
    for (i, d) in weekdays().iter().enumerate() {
        c.text(d, LABEL, cell(r, i as u32, 0), dim, 1.0, MID)?;
    }
    for (day, cell) in days(r, month) {
        let (font, color) = if today == day {
            c.fill(round(cell), 99.0, p.bright, 1.0)?;
            (STRONG, p.on_bright)
        } else {
            (BODY, if weekday(day.0, day.1, day.2) >= 5 { dim } else { text })
        };
        c.text(&day.2.to_string(), font, cell, color, 1.0, MID)?;
        let dots: Vec<_> = marks.iter().filter(|x| x.0 == day).take(DOTS).collect();
        let x = (cell.left + cell.right) / 2.0 - (dots.len() as f32 * DOT_STEP - (DOT_STEP - DOT)) / 2.0;
        for (i, dot) in dots.iter().enumerate() {
            let at = rect(x + i as f32 * DOT_STEP, (cell.top + cell.bottom) / 2.0 + 8.0, DOT, DOT);
            c.fill(at, DOT / 2.0, dot.1.unwrap_or(if today == day { p.on_bright } else { text }), 1.0)?;
        }
    }
    Ok(())
}

const DOT: f32 = 5.0;
const DOT_STEP: f32 = 7.0;
const DOTS: usize = 4;
const HEAD_H: f32 = 22.0; // nagłówek wysokiej siatki
const NUMBER_H: f32 = 24.0;

/// Dni i pola wysokiej siatki: tylko tyle tygodni, ile ma miesiąc.
pub fn tall_days(r: Rect, (y, m): (i32, u32)) -> impl Iterator<Item = (Day, Rect)> {
    let first = weekday(y, m, 1);
    let (w, h) = ((r.right - r.left) / 7.0, (r.bottom - r.top - HEAD_H) / (first + days_in(y, m)).div_ceil(7) as f32);
    (1..=days_in(y, m)).map(move |d| {
        let i = first + d - 1;
        ((y, m, d), rect(r.left + (i % 7) as f32 * w + 1.0, r.top + HEAD_H + (i / 7) as f32 * h, w - 2.0, h - 3.0))
    })
}

/// Rozwinięty kalendarz: pod numerem dnia skróty zadań na tle ich koloru, zrobione wyblakłe.
pub fn tall(c: &Canvas, r: Rect, month: (i32, u32), today: Day, tools: &Tools) -> Result<()> {
    let p = &c.pal;
    let w = (r.right - r.left) / 7.0;
    for (i, d) in weekdays().iter().enumerate() {
        c.text(d, LABEL, rect(r.left + i as f32 * w, r.top, w, HEAD_H - 4.0), p.on_surface_variant, 1.0, MID)?;
    }
    for (day, cell) in tall_days(r, month) {
        c.fill(cell, 8.0, p.surface_container_high, 0.6)?;
        let number = Rect { bottom: cell.top + NUMBER_H, ..cell };
        let weekend = weekday(day.0, day.1, day.2) >= 5;
        if today == day {
            c.fill(center(number, 20.0), 10.0, p.bright, 1.0)?;
        }
        c.text(&day.2.to_string(), LABEL, number, if today == day { p.on_bright } else if weekend { p.on_surface_variant } else { p.on_surface }, 1.0, MID)?;
        let list: Vec<_> = tools.todo.iter().filter(|t| t.day == Some(day)).collect();
        let (lines, shown) = fit(list.len(), cell.bottom - number.bottom - 2.0);
        let h = lines as f32 * LINE_H + 2.0;
        for (i, t) in list.iter().take(shown).enumerate() {
            let chip = rect(cell.left + 2.0, number.bottom + i as f32 * (h + 2.0), cell.right - cell.left - 4.0, h);
            let bg = tools.color(&t.text).unwrap_or(p.card);
            let (white, black) = ([1.0; 3], [0.0; 3]);
            let ink = if contrast(white, bg) >= contrast(black, bg) { white } else { black };
            let a = if t.done { 0.35 } else { 1.0 };
            c.fill(chip, 4.0, bg, a)?;
            let (name, more) = t.text.split_once(" · ").unwrap_or((&t.text, ""));
            // Ucięte równo z brzegiem: wielokropek zabrałby w tak wąskim polu dwie litery.
            c.clip(chip, || {
                for (n, s) in [name, more].into_iter().take(lines).enumerate() {
                    c.text(s, TINY, rect(chip.left + 3.0, chip.top + 1.0 + n as f32 * LINE_H, 400.0, LINE_H), ink, a, LEFT)?;
                }
                Ok(())
            })?;
        }
        if list.len() > shown {
            let more = Rect { left: number.right - 18.0, ..number };
            c.text(&format!("+{}", list.len() - shown), TINY, more, p.on_surface_variant, 1.0, MID)?;
        }
    }
    Ok(())
}

const LINE_H: f32 = 13.0;

/// Ile linijek ma skrót zadania i ile skrótów mieści się w wysokości `room`.
fn fit(n: usize, room: f32) -> (usize, usize) {
    let most = |lines: usize| ((room + 2.0) / (lines as f32 * LINE_H + 4.0)).max(0.0) as usize;
    if n <= most(2) { (2, n) } else { (1, n.min(most(1))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kalendarz() {
        assert_eq!(weekday(2026, 12, 21), 0); // poniedziałek
        assert_eq!(weekday(2027, 1, 1), 4); // piątek
        assert_eq!((days_in(2028, 2), days_in(2100, 2), days_in(2026, 4)), (29, 28, 30));
        assert_eq!((shift((2026, 12), 1), shift((2026, 1), -1), shift((2026, 5), 0)), ((2027, 1), (2025, 12), (2026, 5)));
    }

    #[test]
    fn rozwiniety_miesiac() {
        assert_eq!((fit(2, 60.0), fit(3, 60.0), fit(9, 60.0), fit(1, 5.0)), ((2, 2), (1, 3), (1, 3), (1, 0)));
        let r = rect(0.0, 0.0, 350.0, 522.0);
        for (month, weeks) in [((2027, 2), 4), ((2027, 1), 5), ((2027, 5), 6)] {
            let all: Vec<_> = tall_days(r, month).collect();
            assert!((all.last().unwrap().1.bottom - 519.0).abs() < 0.1, "{month:?}");
            assert!((all[0].1.bottom - all[0].1.top + 3.0 - 500.0 / weeks as f32).abs() < 0.1, "{month:?}");
        }
    }

    #[test]
    fn daty_zadan() {
        assert_eq!(parse("2027-01-12").map(iso), Some("2027-01-12".into()));
        for zly in ["", "2027-01", "2027-02-29", "2027-13-01", "2027-00-10", "2027-01-00", "2027-01-12-1", "ąę-01-01", "99999-01-01", "-1-01-01"] {
            assert_eq!(parse(zly), None, "{zly:?}");
        }
        let at = |day, today| crate::lang::test::with(false, || label(day, today));
        assert_eq!((at((2026, 12, 31), (2026, 12, 31)), at((2027, 1, 1), (2026, 12, 31))), ("dziś".into(), "jutro".into()));
        assert_eq!((at((2027, 1, 12), (2026, 12, 23)), at((2027, 1, 31), (2026, 12, 23))), ("wt., 12 sty".into(), "niedz., 31 sty".into()));
        let days: Vec<_> = days(rect(0.0, 0.0, 70.0, 70.0), (2027, 1)).collect();
        assert_eq!((days.len(), days[0].1, days[30].1), (31, rect(40.0, 10.0, 10.0, 10.0), rect(60.0, 50.0, 10.0, 10.0)));
    }
}
