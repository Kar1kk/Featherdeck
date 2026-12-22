//! Kalendarz miesiąca: obliczenia i siatka wspólna dla pulpitu i prawego panelu.

use crate::lang::tr;
use crate::{palette::Color, ui::*};
use windows::core::Result;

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

/// Miesiąc przesunięty o `by` (najwyżej o rok).
pub fn shift((y, m): (i32, u32), by: i32) -> (i32, u32) {
    let n = y * 12 + m as i32 - 1 + by;
    (n.div_euclid(12), n.rem_euclid(12) as u32 + 1)
}

/// Siatka: nagłówek dni i sześć tygodni równo rozłożonych w prostokącie. `today` w jasnym kółku; `dim` to nagłówek i weekendy.
pub fn grid(c: &Canvas, r: Rect, (y, m): (i32, u32), today: (i32, u32, u32), a: f32, (text, dim): (Color, Color)) -> Result<()> {
    let p = &c.pal;
    let (cw, rh) = ((r.right - r.left) / 7.0, (r.bottom - r.top) / 7.0);
    let cell = |col: u32, row: u32| rect(r.left + col as f32 * cw, r.top + row as f32 * rh, cw, rh);
    for (i, d) in [tr("pn", "Mo"), tr("wt", "Tu"), tr("śr", "We"), tr("cz", "Th"), tr("pt", "Fr"), tr("so", "Sa"), tr("nd", "Su")].iter().enumerate() {
        c.text(d, LABEL, cell(i as u32, 0), dim, a, MID)?;
    }
    let first = weekday(y, m, 1);
    for d in 1..=days_in(y, m) {
        let i = first + d - 1;
        let cell = cell(i % 7, 1 + i / 7);
        let (font, color) = if today == (y, m, d) {
            c.fill(center(cell, rh.min(cw).min(32.0)), 99.0, p.bright, a)?;
            (STRONG, p.on_bright)
        } else {
            (BODY, if i % 7 >= 5 { dim } else { text })
        };
        c.text(&d.to_string(), font, cell, color, a, MID)?;
    }
    Ok(())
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
}
