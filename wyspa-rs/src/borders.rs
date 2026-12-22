//! Ramki okien jak w Hyprlandzie: aktywne okno w kolorze wyróżnień palety, poprzednie przygaszone.
//! DWMWA_BORDER_COLOR (Windows 11) – działa w każdej aplikacji bez wstrzykiwania kodu; po wyłączeniu
//! albo zamknięciu Featherdecka ramki wracają do koloru systemowego.

use std::cell::{Cell, RefCell};
use windows::{Win32::Foundation::*, Win32::Graphics::Dwm::*, Win32::UI::WindowsAndMessaging::*, core::h};

const DEFAULT: u32 = 0xFFFF_FFFF; // DWMWA_COLOR_DEFAULT

thread_local! {
    /// Okna, którym zmieniliśmy ramkę (do przywrócenia), i bieżące aktywne.
    static STATE: RefCell<(Vec<HWND>, HWND)> = const { RefCell::new((Vec::new(), HWND(std::ptr::null_mut()))) };
    /// Stan przełącznika z ustawień, czytany przy refresh() – nie przy każdej zmianie fokusu.
    static ON: Cell<bool> = const { Cell::new(false) };
}

/// `Palette.WindowBorders` z ustawień (domyślnie wyłączone).
fn enabled() -> bool {
    crate::settings()
        .and_then(|o| o.GetNamedObject(h!("Palette")).ok())
        .and_then(|p| p.GetNamedBoolean(h!("WindowBorders")).ok())
        .unwrap_or(false)
}

fn colorref(c: crate::palette::Color) -> u32 {
    let b = |v: f32| (v * 255.0).round() as u32;
    b(c[0]) | b(c[1]) << 8 | b(c[2]) << 16
}

fn set(h: HWND, color: u32) {
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, (&color as *const u32).cast(), 4);
    }
}

/// Nowe aktywne okno (albo odświeżenie po zmianie palety).
pub fn focus(fg: HWND) {
    if !ON.get() {
        return;
    }
    let Some(p) = *crate::palette::STATE.lock().unwrap() else { return };
    // Własne okna Featherdecka (wyspa, paski) i pulpit nie mają ramek.
    if fg.is_invalid() || unsafe { GetWindowLongW(fg, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 != 0 {
        return;
    }
    STATE.with_borrow_mut(|(touched, active)| {
        if !active.is_invalid() && *active != fg {
            set(*active, colorref(p.surface_container_highest));
        }
        set(fg, colorref(p.fill));
        *active = fg;
        touched.retain(|h| unsafe { IsWindow(Some(*h)).as_bool() });
        if !touched.contains(&fg) {
            touched.push(fg);
        }
    });
}

/// Przywraca systemowe ramki wszystkim zmienionym oknom.
pub fn reset() {
    STATE.with_borrow_mut(|(touched, active)| {
        for h in touched.drain(..) {
            if unsafe { IsWindow(Some(h)).as_bool() } {
                set(h, DEFAULT);
            }
        }
        *active = HWND::default();
    });
}

/// Ustawienia lub paleta się zmieniły: ramki w nowych kolorach albo z powrotem systemowe.
pub fn refresh() {
    ON.set(enabled());
    if ON.get() {
        let touched = STATE.with_borrow(|(t, a)| (t.clone(), *a));
        if let Some(p) = *crate::palette::STATE.lock().unwrap() {
            for h in touched.0.iter().filter(|h| **h != touched.1) {
                set(*h, colorref(p.surface_container_highest));
            }
        }
        focus(unsafe { GetForegroundWindow() });
    } else {
        reset();
    }
}
