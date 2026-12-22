//! Przyciemnianie programowe dla monitorów, które potwierdzają zmianę jasności po DDC/CI, ale jej nie wykonują:
//! czarne, półprzezroczyste okno na wierzchu tego jednego monitora. Przy pełnej jasności okna nie ma.
//!
//! Poziom zostaje między uruchomieniami, bo zwykły monitor też pamięta swoją jasność, a bez tego ekran raziłby po
//! każdym starcie komputera. Nie utrwala się nic w systemie: okno znika razem z procesem, także po awarii.

use crate::{quick, tools};
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{Mutex, atomic::{AtomicIsize, Ordering::Relaxed}},
};
use windows::{
    Win32::Foundation::*, Win32::Graphics::Gdi::*, Win32::System::LibraryLoader::GetModuleHandleW, Win32::UI::WindowsAndMessaging::*, core::*,
};

/// Wątek roboczy zmienił poziom; okna należą do wątku wyspy.
pub const WM_DIM: u32 = WM_APP + 40;
const TIMER_SAVE: usize = 0xD1; // własna procedura, więc nie przechodzi przez wndproc wyspy
/// Krycie przy suwaku na zerze: ekran ma zostać czytelny, jak przy najniższej jasności prawdziwego monitora.
const DARKEST: f32 = 0.7;

/// (stały identyfikator monitora, światło 0–1); bez wpisu = pełne.
static LIGHT: Mutex<Vec<(String, f32)>> = Mutex::new(Vec::new());
static ISLAND: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static WINDOWS: RefCell<Vec<(String, HWND)>> = const { RefCell::new(Vec::new()) };
}

pub fn light(id: &str) -> f32 {
    LIGHT.lock().unwrap().iter().find(|l| l.0 == id).map_or(1.0, |l| l.1)
}

/// Z dowolnego wątku.
pub fn set(id: &str, v: f32) {
    if v == light(id) {
        return;
    }
    let mut all = LIGHT.lock().unwrap();
    all.retain(|l| l.0 != id);
    if v < 1.0 {
        all.push((id.into(), v.max(0.0)));
    }
    drop(all);
    unsafe {
        let _ = PostMessageW(Some(HWND(ISLAND.load(Relaxed) as *mut _)), WM_DIM, WPARAM(0), LPARAM(0));
    }
}

pub fn start(island: HWND) {
    ISLAND.store(island.0 as isize, Relaxed);
    *LIGHT.lock().unwrap() = path().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| parse(&s)).unwrap_or_default();
    sync(true);
}

/// Po WM_DIM.
pub fn changed(island: HWND) {
    sync(false);
    unsafe { SetTimer(Some(island), TIMER_SAVE, 1000, Some(save_later)) }; // raz po ruchu suwaka, nie przy każdym jego kroku
}

extern "system" fn save_later(island: HWND, _: u32, _: usize, _: u32) {
    let _ = unsafe { KillTimer(Some(island), TIMER_SAVE) };
    save();
}

pub fn stop(island: HWND) {
    if unsafe { KillTimer(Some(island), TIMER_SAVE) }.is_ok() {
        save();
    }
    for (_, h) in WINDOWS.take() {
        let _ = unsafe { DestroyWindow(h) };
    }
}

/// Okna na wierzch: inne „zawsze na wierzchu” (pasek Windows, odtwarzacz) mogły wejść nad nie.
/// shortcut: menu i dymki otwarte po zmianie fokusu są nad przyciemnieniem, czyli jaśniejsze; gdy to przeszkadza,
/// podnosić także przy EVENT_SYSTEM_MENUPOPUPSTART.
pub fn raise() {
    for (_, h) in WINDOWS.with_borrow(|w| w.clone()) {
        let _ = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

/// Dopasowuje okna do poziomów; `layout` – także do układu ekranów.
pub fn sync(layout: bool) {
    let wanted = LIGHT.lock().unwrap().clone();
    let mut kept = Vec::new();
    let mut old = WINDOWS.take();
    for (id, light) in wanted {
        let have = old.iter().position(|w| w.0 == id).map(|i| old.swap_remove(i).1);
        let place = if layout || have.is_none() { area(&id) } else { None };
        if place.is_none() && (layout || have.is_none()) {
            old.extend(have.map(|h| (id, h))); // monitor odłączony: okno znika, poziom czeka na jego powrót
            continue;
        }
        let h = match have.map_or_else(|| unsafe { create() }, Ok) {
            Ok(h) => h,
            Err(e) => {
                crate::log(&format!("Przyciemnianie: {e}"));
                continue;
            }
        };
        let _ = unsafe { SetLayeredWindowAttributes(h, COLORREF(0), alpha(light), LWA_ALPHA) }; // przed pokazaniem, żeby nie mignęła czerń
        if let Some(r) = place {
            let _ = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
        }
        kept.push((id, h));
    }
    for (_, h) in old {
        let _ = unsafe { DestroyWindow(h) };
    }
    WINDOWS.set(kept);
}

fn alpha(light: f32) -> u8 {
    ((1.0 - light.clamp(0.0, 1.0)) * DARKEST * 255.0).round() as u8
}

/// Prostokąt monitora na pulpicie; None, gdy odłączony.
fn area(id: &str) -> Option<RECT> {
    let hmon = quick::attached().into_iter().find(|m| m.id == id)?.hmon;
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(HMONITOR(hmon as *mut _), &mut mi) }.as_bool().then_some(mi.rcMonitor)
}

unsafe fn create() -> Result<HWND> {
    unsafe {
        let inst = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("Featherdeck.Dim"),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default()
        });
        // LAYERED + TRANSPARENT: mysz przechodzi do okien pod spodem, także z innych programów.
        let h = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("Featherdeck.Dim"), w!("Featherdeck.Dim"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None,
        )?;
        // Bez tego powłoka może uznać okno na cały ekran za aplikację pełnoekranową (chowa pasek, wycisza powiadomienia).
        let _ = SetPropW(h, w!("NonRudeHWND"), Some(HANDLE(1 as *mut _)));
        let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE); // zrzuty ekranu i nagrania w normalnej jasności
        Ok(h)
    }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// ------------------------------------------------------------------ plik

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Featherdeck\jasnosc.txt"))
}

fn save() {
    let text = format(&LIGHT.lock().unwrap());
    if let Some(Err(e)) = path().map(|p| tools::write_atomic(&p, &text)) {
        crate::log(&format!("Zapis jasności: {e}"));
    }
}

/// Wiersz na monitor: poziom, tabulator, identyfikator.
fn format(all: &[(String, f32)]) -> String {
    all.iter().map(|(id, v)| format!("{v:.3}\t{id}\n")).collect()
}

fn parse(text: &str) -> Vec<(String, f32)> {
    text.lines().filter_map(|l| {
        let (v, id) = l.split_once('\t')?;
        let v = v.parse().ok().filter(|v| (0.0..1.0).contains(v))?;
        (!id.is_empty()).then(|| (id.to_string(), v))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nigdy_calkiem_czarno() {
        assert_eq!(alpha(1.0), 0);
        assert_eq!(alpha(0.0), 179);
        assert_eq!(alpha(-5.0), 179);
    }

    #[test]
    fn plik_jasnosci() {
        let all = vec![(r"\\?\DISPLAY#ABC#5".to_string(), 0.4), ("b".to_string(), 0.0)];
        assert_eq!(parse(&format(&all)), all);
        assert_eq!(parse("NaN\ta\n1.0\tb\n-1\tc\n0.5\n0.5\t\nx\ty\n"), []);
    }

    /// Okno na każdym monitorze naraz, prawie niewidoczne i na ułamek sekundy.
    #[test]
    #[ignore = "na chwilę tworzy okna na prawdziwych ekranach"]
    fn okno_nie_przeszkadza() {
        use windows::Win32::UI::Shell::SHQueryUserNotificationState;
        unsafe {
            let screens = quick::attached();
            let quiet = SHQueryUserNotificationState();
            *LIGHT.lock().unwrap() = screens.iter().map(|s| (s.id.clone(), 0.97)).collect();
            sync(true);
            let wins = WINDOWS.with_borrow(|w| w.clone());
            assert_eq!(wins.len(), screens.len());
            for _ in 0..5 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                assert_eq!(SHQueryUserNotificationState(), quiet, "powłoka widzi pełny ekran");
            }
            for (id, h) in &wins {
                let (mut r, mut on) = (RECT::default(), 0);
                GetWindowRect(*h, &mut r).unwrap();
                assert_eq!(Some(r), area(id));
                assert!(IsWindowVisible(*h).as_bool());
                GetWindowDisplayAffinity(*h, &mut on).unwrap();
                assert_eq!(on, WDA_EXCLUDEFROMCAPTURE.0);
                assert_ne!(GetForegroundWindow(), *h);
                for (x, y) in [(1, 1), (1, 2), (3, 2)] {
                    let p = POINT { x: r.left + (r.right - r.left) * x / 4, y: r.top + (r.bottom - r.top) * y / 4 };
                    assert_ne!(WindowFromPoint(p), *h, "okno łapie mysz");
                }
            }
            LIGHT.lock().unwrap().clear();
            sync(false);
            assert!(wins.iter().all(|w| !IsWindow(Some(w.1)).as_bool()), "przy 100% nie ma okien");
        }
    }
}
