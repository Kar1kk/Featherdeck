//! Ustawienia systemu dostępne z prawego panelu: plany zasilania, przełączniki (przeniesione z TogglesWidget w C#) i głośność.

use crate::lang::tr;
use crate::sound;
use windows::{
    Win32::Foundation::*, Win32::Media::Audio::Endpoints::*, Win32::Media::Audio::*, Win32::System::Com::*,
    Win32::System::Power::*, Win32::System::Registry::*, Win32::UI::Shell::*,
    Win32::UI::WindowsAndMessaging::*, core::*,
};

// ------------------------------------------------------------------ plany zasilania

#[derive(Clone)]
pub struct Plan {
    pub id: GUID,
    pub name: String,
}

pub fn plans() -> (Vec<Plan>, GUID) {
    let mut out = Vec::new();
    unsafe {
        for i in 0.. {
            let mut id = GUID::zeroed();
            let mut size = size_of::<GUID>() as u32;
            if PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some(&mut id as *mut GUID as *mut u8), &mut size) != ERROR_SUCCESS {
                break;
            }
            let mut buf = [0u16; 128];
            let mut len = size_of_val(&buf) as u32;
            if PowerReadFriendlyName(None, Some(&id), None, None, Some(buf.as_mut_ptr().cast()), &mut len) == ERROR_SUCCESS {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                out.push(Plan { id, name: short_name(&id, &String::from_utf16_lossy(&buf[..n])).to_string() });
            }
        }
        out.sort_by_key(|p| rank(&p.name));
        let mut active: *mut GUID = std::ptr::null_mut();
        let id = if PowerGetActiveScheme(None, &mut active) == ERROR_SUCCESS && !active.is_null() {
            let id = *active;
            let _ = LocalFree(Some(HLOCAL(active.cast())));
            id
        } else {
            GUID::zeroed()
        };
        (out, id)
    }
}

/// Krótkie nazwy jak w wersji C# (PowerPlans.ShortName); Ultimate rozpoznawany też po nazwie, bo jego kopie mają nowe GUID-y.
fn short_name<'a>(id: &GUID, name: &'a str) -> &'a str {
    match id.to_u128() {
        0x381b4222_f694_41f0_9685_ff5bb260df2e => "Balans",
        0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c => "Wydajny",
        0xa1841308_3541_4fab_bc81_f71556f20b4a => "Oszczędny",
        0xe9a42b02_d5df_448d_aa00_03f14749eb61 => "Maksymalny",
        _ if name == "Cichy (Wyspa)" => "Cichy",
        _ if name.contains("Ultimate") || name.contains("Najwyższa wydajność") => "Maksymalny",
        _ => name,
    }
}

/// Nazwa na przycisku. Krótkie nazwy wyżej to identyfikatory (kolejność i ikona), a plan użytkownika zostaje, jak go nazwał.
pub fn plan_label(short: &str) -> &str {
    match short {
        "Cichy" => tr("Cichy", "Quiet"),
        "Oszczędny" => tr("Oszczędny", "Saver"),
        "Balans" => tr("Balans", "Balanced"),
        "Wydajny" => tr("Wydajny", "Fast"),
        "Maksymalny" => tr("Maksymalny", "Max"),
        _ => short,
    }
}

/// Od najcichszego do najszybszego, plany użytkownika na końcu.
fn rank(short: &str) -> u8 {
    ["Cichy", "Oszczędny", "Balans", "Wydajny", "Maksymalny"].iter().position(|n| *n == short).unwrap_or(5) as u8
}

pub fn set_plan(id: &GUID) {
    unsafe {
        if PowerSetActiveScheme(None, Some(id)) != ERROR_SUCCESS {
            crate::log("Nie udało się włączyć planu zasilania");
        }
    }
}

// ------------------------------------------------------------------ przełączniki

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Toggle {
    Dark,
    Transparency,
    AutoHide,
    DesktopIcons,
}

const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

fn reg_dword(name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PERSONALIZE, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut len))
            .ok()
            .ok()?;
    }
    Some(v)
}

fn set_reg_dword(name: PCWSTR, v: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, name, REG_DWORD.0, Some(&v as *const u32 as *const _), 4);
    }
}

pub fn is_on(t: Toggle) -> bool {
    match t {
        Toggle::Dark => reg_dword(w!("AppsUseLightTheme")) == Some(0),
        Toggle::Transparency => reg_dword(w!("EnableTransparency")) != Some(0),
        Toggle::AutoHide => unsafe {
            let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
            SHAppBarMessage(ABM_GETSTATE, &mut d) as u32 & ABS_AUTOHIDE != 0
        },
        Toggle::DesktopIcons => desktop_view().is_some_and(|v| unsafe {
            FindWindowExW(Some(v), None, w!("SysListView32"), None).is_ok_and(|l| IsWindowVisible(l).as_bool())
        }),
    }
}

pub fn flip(t: Toggle) {
    unsafe {
        match t {
            Toggle::Dark => {
                let light = u32::from(is_on(t));
                set_reg_dword(w!("AppsUseLightTheme"), light);
                set_reg_dword(w!("SystemUsesLightTheme"), light);
                broadcast_theme();
            }
            Toggle::Transparency => {
                set_reg_dword(w!("EnableTransparency"), u32::from(!is_on(t)));
                broadcast_theme();
            }
            Toggle::AutoHide => {
                let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
                d.lParam = LPARAM(if is_on(t) { 0 } else { ABS_AUTOHIDE as isize });
                SHAppBarMessage(ABM_SETSTATE, &mut d);
            }
            Toggle::DesktopIcons => {
                if let Some(v) = desktop_view() {
                    let _ = SendMessageW(v, WM_COMMAND, Some(WPARAM(0x7402)), None); // „Pokaż ikony pulpitu”
                }
            }
        }
    }
}

/// Blokada usypiania i wygaszania należy do wątku, który ją założył, więc wołać tylko z wątku okna.
pub fn keep_awake(on: bool) {
    let flags = if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS };
    unsafe { SetThreadExecutionState(flags) };
}

fn broadcast_theme() {
    broadcast("ImmersiveColorSet");
}

/// Rozgłoszenie zmiany ustawień bywa wolne (zawieszone okna), więc idzie w osobnym wątku.
pub fn broadcast(area: &'static str) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || unsafe {
        let area = HSTRING::from(area);
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, 1000, None,
        );
    })
}

/// Okno z ikonami pulpitu: pod Progman albo – po zmianie tapety – pod jednym z WorkerW.
fn desktop_view() -> Option<HWND> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        if let Ok(v) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) {
            return Some(v);
        }
        let mut worker = None;
        while let Ok(w) = FindWindowExW(None, worker, w!("WorkerW"), None) {
            if let Ok(v) = FindWindowExW(Some(w), None, w!("SHELLDLL_DefView"), None) {
                return Some(v);
            }
            worker = Some(w);
        }
        None
    }
}

// ------------------------------------------------------------------ głośność

pub struct Volume(IAudioEndpointVolume);

impl Volume {
    /// Wyjście, którym naprawdę idzie dźwięk; tworzone przy każdym rozwinięciu, bo urządzenie mogło się zmienić.
    pub fn open() -> Option<Self> {
        unsafe {
            let (e, dev) = Self::default(eRender)?;
            let real = sound::real_output(&dev).and_then(|id| e.GetDevice(&HSTRING::from(id)).ok());
            // Odłączone urządzenie też daje się otworzyć, tylko nic nie zmienia; wtedy zostaje domyślne.
            let real = real.filter(|d| d.GetState() == Ok(DEVICE_STATE_ACTIVE));
            real.and_then(Self::activate).or_else(|| Self::activate(dev))
        }
    }

    /// Domyślny mikrofon.
    pub fn microphone() -> Option<Self> {
        Self::activate(Self::default(eCapture)?.1)
    }

    fn default(flow: EDataFlow) -> Option<(IMMDeviceEnumerator, IMMDevice)> {
        unsafe {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok()?;
            let dev = e.GetDefaultAudioEndpoint(flow, eMultimedia).ok()?;
            Some((e, dev))
        }
    }

    fn activate(dev: IMMDevice) -> Option<Self> {
        unsafe { dev.Activate(CLSCTX_INPROC_SERVER, None).ok().map(Self) }
    }

    /// Zgłaszanie zmian głośności (także spoza Featherdecka).
    pub fn watch(&self, cb: &IAudioEndpointVolumeCallback) -> bool {
        unsafe { self.0.RegisterControlChangeNotify(cb).is_ok() }
    }

    pub fn unwatch(&self, cb: &IAudioEndpointVolumeCallback) {
        unsafe {
            let _ = self.0.UnregisterControlChangeNotify(cb);
        }
    }

    pub fn get(&self) -> (f32, bool) {
        unsafe { (self.0.GetMasterVolumeLevelScalar().unwrap_or(0.0), self.0.GetMute().is_ok_and(|m| m.as_bool())) }
    }

    /// Głośność; zmiana wyłącza wyciszenie, jak w Windows.
    pub fn set(&self, v: f32) {
        self.set_level(v);
        unsafe {
            let _ = self.0.SetMute(false, std::ptr::null());
        }
    }

    /// Sam poziom. Do mikrofonu: ruch suwaka nie może po cichu włączyć wyciszonego.
    pub fn set_level(&self, v: f32) {
        unsafe {
            let _ = self.0.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
        }
    }

    pub fn toggle_mute(&self) {
        unsafe {
            let _ = self.0.SetMute(!self.get().1, std::ptr::null());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odczyt_stanu_systemu() {
        let (plans, active) = plans();
        assert!(plans.iter().any(|p| p.id == active), "aktywny plan na liście");
        assert!(plans.windows(2).all(|w| rank(&w[0].name) <= rank(&w[1].name)));
        for t in [Toggle::Dark, Toggle::Transparency, Toggle::AutoHide, Toggle::DesktopIcons] {
            let _ = is_on(t);
        }
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let (v, _) = Volume::open().expect("urządzenie audio").get();
        assert!((0.0..=1.0).contains(&v));
    }
}
