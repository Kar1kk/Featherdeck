//! Logo Featherdeck w dwóch kolorach. Kształt pochodzi z `Assets/logo*.svg` (robi je `Assets/generuj.py`), wspólnych z oknem ustawień.

use crate::{palette::Color, ui};
use windows::{Win32::Graphics::Gdi::*, Win32::UI::WindowsAndMessaging::*, core::*};

const LARGE: &str = include_str!("../../Assets/logo.svg");
const SMALL: &str = include_str!("../../Assets/logo-small.svg");

/// Rysuje logo o boku `size` pikseli od lewego górnego rogu.
fn draw(c: &ui::Canvas, size: i32, back: Color, card: Color) -> Result<()> {
    let k = size as f32 / 512.0;
    let (svg, gap) = if size <= 24 { (SMALL, 26.0) } else { (LARGE, 16.0) };
    let mut paths = svg.split(" d=\"").skip(1).filter_map(|s| s.split('"').next());
    let mut path = |color, line| c.svg_path(paths.next().unwrap_or_default(), k, color, line);
    c.fill(ui::rect(0.0, 0.0, size as f32, size as f32), 124.0 * k, back, 1.0)?;
    path(ui::mix(card, back, 0.42), None)?;
    path(card, Some((back, gap * k)))?;
    path(back, None)?;
    path(ui::mix(back, card, 0.3), None)
}

/// Piksele BGRA ze zwykłą alfą: takich oczekuje ikona, a Direct2D daje kolory już pomnożone przez krycie.
fn pixels(size: i32, back: Color, card: Color) -> Result<Vec<u8>> {
    let mut c = ui::Canvas::new()?;
    c.frame(size as f32, size as f32, 1.0, |c| draw(c, size, back, card))?;
    let mut px = c.pixels().to_vec();
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        for v in &mut p[..3] {
            *v = (*v as u32 * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8;
        }
    }
    Ok(px)
}

/// Ikona do zasobnika; zwalnia ją wywołujący.
pub fn icon(size: i32, back: Color, card: Color) -> Result<HICON> {
    let px = pixels(size, back, card)?;
    let mask = vec![0u8; (size * size) as usize]; // przy 32 bitach kształt daje alfa, maska musi tylko istnieć
    unsafe {
        let info = ICONINFO {
            fIcon: true.into(),
            hbmMask: CreateBitmap(size, size, 1, 1, Some(mask.as_ptr().cast())),
            hbmColor: CreateBitmap(size, size, 1, 32, Some(px.as_ptr().cast())),
            ..Default::default()
        };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(info.hbmMask.into());
        let _ = DeleteObject(info.hbmColor.into());
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACK: Color = [0.0, 40.0 / 255.0, 109.0 / 255.0];
    const CARD: Color = [245.0 / 255.0, 243.0 / 255.0, 247.0 / 255.0];

    #[test]
    fn kolory_i_krawedzie() {
        for size in [16, 20, 24, 32, 256] {
            let px = pixels(size, BACK, CARD).unwrap();
            let at = |x: i32, y: i32| <[u8; 4]>::try_from(&px[((y * size + x) * 4) as usize..][..4]).unwrap();
            assert_eq!(at(0, 0)[3], 0, "{size}: róg przezroczysty");
            assert_eq!(at(size / 2, 0), [109, 40, 0, 255], "{size}: tło");
            assert!(px.chunks_exact(4).any(|p| p == [247, 243, 245, 255]), "{size}: karta");
            // Półprzezroczyste są tylko krawędzie tła, więc mają jego kolor, a nie ciemną obwódkę.
            // Przy małym kryciu z ośmiu bitów nie da się odtworzyć koloru dokładnie.
            let edge: Vec<_> = px.chunks_exact(4).filter(|p| (64..255).contains(&p[3])).collect();
            assert!(!edge.is_empty());
            for p in edge {
                assert!(p.iter().zip([109, 40, 0]).all(|(a, b): (&u8, i32)| (*a as i32 - b).abs() <= 4), "{size}: krawędź {p:?}");
            }
        }
    }

    /// Prawdziwe ikony na ciemnym i jasnym tle; układ odczytuje porównanie z `preview.png`.
    #[test]
    #[ignore = "zrzuty do oceny"]
    fn zrzuty_logo() {
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
        let rgb = |h: u32| [16, 8, 0].map(|s| (h >> s & 255) as f32 / 255.0);
        let themes = [(0x3E4249, 0xF4F3F0), (0x00286D, 0xF5F3F7), (0x314578, 0xEAEDFF), (0x125225, 0xBBFEC0), (0x474747, 0xEEEEEE), (0xE4E2DD, 0x2B2E33)];
        // Płótna mają jeden wspólny cel rysowania, więc ikony powstają przed klatką z arkuszem.
        let icons: Vec<_> = themes.into_iter().enumerate()
            .flat_map(|(row, t)| [(16, 0.0), (20, 20.0), (24, 44.0), (32, 72.0), (256, 110.0)].map(|(size, x)| (ui::rect(x, row as f32 * 260.0, size as f32, size as f32), size, t)))
            .map(|(r, size, (back, card))| (r, icon(size, rgb(back), rgb(card)).unwrap()))
            .collect();
        for (name, on) in [("ciemne", 0x1B1D21), ("jasne", 0xF7F8FA)] {
            let mut c = ui::Canvas::new().unwrap();
            c.frame(400.0, 1560.0, 1.0, |c| {
                c.fill(ui::rect(0.0, 0.0, 400.0, 1560.0), 0.0, rgb(on), 1.0)?;
                icons.iter().try_for_each(|(r, i)| c.image(&c.bitmap_from_icon(*i)?, *r, 0.0, 1.0))
            })
            .unwrap();
            ui::shot::save(&c, &format!("logo-{name}"));
        }
        icons.iter().for_each(|(_, i)| drop(unsafe { DestroyIcon(*i) }));
    }
}
