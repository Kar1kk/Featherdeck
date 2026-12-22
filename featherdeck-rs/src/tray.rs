//! Zastępczy zasobnik (jak w YASB): niewidoczne okno klasy Shell_TrayWnd postawione przed oknem Explorera.
//! Shell_NotifyIcon wysyła ikony do pierwszego takiego okna, więc dostajemy je razem z uchwytami do klikania,
//! a wszystko przekazujemy dalej do Explorera – zwykły pasek i jego zasobnik działają jak dotąd.

use std::cell::{Cell, RefCell};
use windows::{
    Win32::Foundation::*, Win32::System::DataExchange::COPYDATASTRUCT, Win32::System::LibraryLoader::GetModuleHandleW,
    Win32::UI::Shell::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const WM_TRAY_CHANGED: u32 = WM_APP + 20;
const SIGNATURE: u32 = 0x3475_3423;
const NIN_SELECT: u32 = WM_USER;

/// NOTIFYICONDATAW w układzie 32-bitowym, w jakim powłoka przesyła go przez WM_COPYDATA (uchwyty po 32 bity).
#[repr(C)]
#[derive(Clone, Copy)]
struct Nid32 {
    cb: u32,
    hwnd: u32,
    uid: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TrayData {
    sig: u32,
    msg: u32,
    nid: Nid32,
}

pub struct Icon {
    pub hwnd: HWND,
    pub uid: u32,
    pub guid: Option<GUID>,
    pub callback: u32,
    /// Własna kopia – program może zniszczyć swoją zaraz po wysłaniu.
    pub icon: HICON,
    pub tip: String,
    pub version: u32,
    pub hidden: bool,
}

thread_local! {
    static OURS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static REAL: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static NOTIFY: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    pub static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
}

pub fn is_ours(h: HWND) -> bool {
    OURS.get() == h && !h.is_invalid()
}

fn find_real() -> HWND {
    let mut after = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("Shell_TrayWnd"), None) } {
        if !is_ours(h) {
            return h;
        }
        after = Some(h);
    }
    HWND::default()
}

fn taskbar_created() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Tworzy zastępczy zasobnik i prosi programy o ponowne zgłoszenie ikon; zmiany zgłasza `notify` (WM_TRAY_CHANGED).
pub fn start(notify: HWND) {
    if !OURS.get().is_invalid() {
        return;
    }
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() });
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("Shell_TrayWnd"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None) else {
            crate::log("Zasobnik: nie powstało okno");
            return;
        };
        OURS.set(h);
        NOTIFY.set(notify);
        REAL.set(find_real());
        raise();
        let _ = PostMessageW(Some(HWND_BROADCAST), taskbar_created(), WPARAM(0), LPARAM(0));
    }
}

pub fn stop() {
    let h = OURS.replace(HWND::default());
    if !h.is_invalid() {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    ICONS.with_borrow_mut(|v| v.drain(..).for_each(|i| unsafe {
        let _ = DestroyIcon(i.icon);
    }));
}

/// Nasze okno musi być pierwsze w kolejności z (przed Explorerem) i mieć prostokąt prawdziwego paska,
/// bo programy pytają go o położenie zasobnika.
pub fn raise() {
    let (ours, real) = (OURS.get(), REAL.get());
    if ours.is_invalid() {
        return;
    }
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(real, &mut r);
        let _ = SetWindowPos(ours, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE);
    }
}

/// Po restarcie Explorera: nowy pasek stanął przed naszym, więc wracamy na przód i znów prosimy o ikony.
/// Nasze własne rozgłoszenie też tu trafia – wtedy pasek się nie zmienił i nic nie robimy.
pub fn explorer_restarted() -> bool {
    let real = find_real();
    if OURS.get().is_invalid() || real == REAL.get() {
        return false;
    }
    REAL.set(real);
    raise();
    unsafe {
        let _ = PostMessageW(Some(HWND_BROADCAST), taskbar_created(), WPARAM(0), LPARAM(0));
    }
    true
}

/// Usuwa ikony programów, które zniknęły bez NIM_DELETE (np. po awarii).
pub fn prune() {
    ICONS.with_borrow_mut(|v| {
        v.retain(|i| {
            let alive = unsafe { IsWindow(Some(i.hwnd)).as_bool() };
            if !alive {
                unsafe {
                    let _ = DestroyIcon(i.icon);
                }
            }
            alive
        })
    });
}

fn handle(sig_ok: bool, d: &TrayData) -> bool {
    if !sig_ok {
        return false;
    }
    let n = &d.nid;
    let hwnd = HWND(n.hwnd as i32 as isize as *mut _);
    let guid = (n.flags & NIF_GUID.0 != 0 && n.guid != GUID::zeroed()).then_some(n.guid);
    ICONS.with_borrow_mut(|v| {
        let pos = v.iter().position(|i| match guid {
            Some(g) => i.guid == Some(g),
            None => i.hwnd == hwnd && i.uid == n.uid,
        });
        match (d.msg, pos) {
            (m, Some(p)) if m == NIM_DELETE.0 => unsafe {
                let _ = DestroyIcon(v.remove(p).icon);
            },
            (m, Some(p)) if m == NIM_SETVERSION.0 => v[p].version = n.version,
            (m, pos) if m == NIM_ADD.0 || m == NIM_MODIFY.0 => {
                let p = match pos {
                    Some(p) => p,
                    None if m == NIM_ADD.0 => {
                        v.push(Icon { hwnd, uid: n.uid, guid, callback: 0, icon: HICON::default(), tip: String::new(), version: 0, hidden: false });
                        v.len() - 1
                    }
                    None => return,
                };
                let i = &mut v[p];
                i.hwnd = hwnd;
                if n.flags & NIF_MESSAGE.0 != 0 {
                    i.callback = n.callback;
                }
                if n.flags & NIF_ICON.0 != 0 {
                    let copy = unsafe { CopyIcon(HICON(n.icon as i32 as isize as *mut _)) }.unwrap_or_default();
                    let old = std::mem::replace(&mut i.icon, copy);
                    if !old.is_invalid() {
                        unsafe {
                            let _ = DestroyIcon(old);
                        }
                    }
                }
                if n.flags & NIF_TIP.0 != 0 {
                    let len = n.tip.iter().position(|&c| c == 0).unwrap_or(n.tip.len());
                    i.tip = String::from_utf16_lossy(&n.tip[..len]);
                }
                if n.flags & NIF_STATE.0 != 0 && n.state_mask & NIS_HIDDEN.0 != 0 {
                    i.hidden = n.state & NIS_HIDDEN.0 != 0;
                }
            }
            _ => {}
        }
    });
    true
}

/// Odczyt WM_COPYDATA z polami poza zadeklarowanym `cb` wyzerowanymi (stare programy wysyłają krótszą strukturę).
fn parse(cds: &COPYDATASTRUCT) -> Option<TrayData> {
    if cds.dwData != 1 || cds.lpData.is_null() || (cds.cbData as usize) < 8 + 24 {
        return None;
    }
    let mut d: TrayData = unsafe { std::mem::zeroed() };
    let size = size_of::<TrayData>().min(cds.cbData as usize);
    let bytes = unsafe { std::slice::from_raw_parts_mut((&mut d as *mut TrayData).cast::<u8>(), size_of::<TrayData>()) };
    bytes[..size].copy_from_slice(unsafe { std::slice::from_raw_parts(cds.lpData.cast::<u8>(), size) });
    let valid = (8 + d.nid.cb as usize).min(bytes.len());
    bytes[valid..].fill(0);
    Some(d)
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_COPYDATA {
            if let Some(d) = parse(&*(lp.0 as *const COPYDATASTRUCT)) {
                if handle(d.sig == SIGNATURE, &d) {
                    let _ = PostMessageW(Some(NOTIFY.get()), WM_TRAY_CHANGED, WPARAM(0), LPARAM(0));
                }
            }
        }
        if msg == WM_COPYDATA || msg >= WM_USER {
            let real = REAL.get();
            if !IsWindow(Some(real)).as_bool() {
                return LRESULT(1);
            }
            let mut res = 0usize;
            SendMessageTimeoutW(real, msg, wp, lp, SMTO_ABORTIFHUNG, 3000, Some(&mut res));
            return LRESULT(res as isize);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// Kliknięcie ikony tak, jak robi to Explorer: przy wersji 4 współrzędne kotwicy w wParam,
/// zdarzenie i identyfikator w lParam; starsze programy dostają sam identyfikator i zdarzenie.
/// `button` to komunikat myszy: puszczenie przycisku albo dwuklik.
pub fn click(i: usize, button: u32, anchor: POINT) {
    ICONS.with_borrow(|v| {
        let Some(icon) = v.get(i) else { return };
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(icon.hwnd, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let msgs: &[u32] = match (button == WM_RBUTTONUP, icon.version >= 4) {
                _ if button == WM_LBUTTONDBLCLK => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
                (false, true) => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
                (true, true) => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
                (false, false) => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
                (true, false) => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
            };
            for &m in msgs {
                let (wp, lp) = if icon.version >= 4 {
                    ((anchor.x as u16 as usize) | (anchor.y as u16 as usize) << 16, (m | icon.uid << 16) as isize)
                } else {
                    (icon.uid as usize, m as isize)
                };
                let _ = PostMessageW(Some(icon.hwnd), icon.callback, WPARAM(wp), LPARAM(lp));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uklad_struktury_jak_w_powloce() {
        assert_eq!(size_of::<Nid32>(), 956, "NOTIFYICONDATAW32 ma 956 bajtów");
    }

    #[test]
    fn krotka_struktura_bez_smieci() {
        // Program ze strukturą w wersji 1 (152 bajty): wszystko za `tip[64]` ma zostać zerem.
        let mut raw = vec![0xAAu8; 8 + 956];
        raw[..4].copy_from_slice(&SIGNATURE.to_le_bytes());
        raw[4..8].copy_from_slice(&NIM_ADD.0.to_le_bytes());
        raw[8..12].copy_from_slice(&152u32.to_le_bytes());
        let cds = COPYDATASTRUCT { dwData: 1, cbData: raw.len() as u32, lpData: raw.as_mut_ptr().cast() };
        let d = parse(&cds).unwrap();
        assert_eq!(d.nid.version, 0);
        assert_eq!(d.nid.guid, GUID::zeroed());
        assert_eq!(d.nid.tip[63], 0xAAAA, "pole w zakresie cb zostaje");
    }
}
