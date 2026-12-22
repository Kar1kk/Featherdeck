//! Workspace'y paska: pulpity wirtualne Windows. Lista z rejestru, przełączanie skrótem Ctrl+Win+strzałka,
//! bo publicznego API do tego nie ma, a wewnętrzne interfejsy zmieniają GUID-y między wydaniami Windows.

use std::sync::Once;
use windows::{
    Win32::Foundation::*, Win32::System::Registry::*, Win32::UI::Input::KeyboardAndMouse::*,
    Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const WM_DESKTOPS: u32 = WM_APP + 22;
const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");

fn read(name: PCWSTR) -> Vec<u8> {
    let mut buf = vec![0u8; 16 * 64];
    let mut len = buf.len() as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    buf.truncate(if r.is_ok() { len as usize } else { 0 });
    buf
}

/// (liczba pulpitów, numer bieżącego od zera)
pub fn state() -> (usize, usize) {
    parse(&read(w!("VirtualDesktopIDs")), &read(w!("CurrentVirtualDesktop")))
}

/// Lista to sklejone GUID-y po 16 bajtów; dopóki nikt nie dodał pulpitu, wartości może nie być.
fn parse(ids: &[u8], current: &[u8]) -> (usize, usize) {
    let (ids, _) = ids.as_chunks::<16>();
    (ids.len().max(1), ids.iter().position(|id| id == current).unwrap_or(0))
}

pub fn switch_to(target: usize) {
    let (count, current) = state();
    if target >= count || target == current {
        return;
    }
    let arrow = if target > current { VK_RIGHT } else { VK_LEFT };
    let key = |vk, up: bool| {
        let mut f = if up { KEYEVENTF_KEYUP } else { Default::default() };
        if vk == arrow {
            f |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: f, ..Default::default() } } }
    };
    let mut keys = vec![key(VK_LCONTROL, false), key(VK_LWIN, false)];
    for _ in 0..target.abs_diff(current) {
        keys.extend([key(arrow, false), key(arrow, true)]);
    }
    keys.extend([key(VK_LWIN, true), key(VK_LCONTROL, true)]);
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}

/// Wątek śpiący na zmianie klucza w rejestrze; budzi dowolne okno paska (o ile jakieś jest).
pub fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, KEY_NOTIFY, &mut key).is_err() {
                return crate::log("Pulpity: brak klucza VirtualDesktops");
            }
            while RegNotifyChangeKeyValue(key, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, None, false).is_ok() {
                if let Ok(h) = FindWindowW(w!("Featherdeck.Strip"), None) {
                    let _ = PostMessageW(Some(h), WM_DESKTOPS, WPARAM(0), LPARAM(0));
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lista_pulpitow() {
        let ids: Vec<u8> = (0..48).collect();
        assert_eq!(parse(&ids, &ids[16..32]), (3, 1));
        assert_eq!(parse(&ids, &[0; 16]), (3, 0), "nieznany bieżący");
        assert_eq!(parse(&[], &[]), (1, 0), "jeden pulpit bez wpisu w rejestrze");
        let (n, i) = state();
        assert!(i < n);
    }
}
