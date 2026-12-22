//! Wskaźniki prawej strony paska: dźwięk, sieć, Bluetooth, bateria. Głośność i sieć zgłaszają zmiany same,
//! reszta odświeża się raz na minutę razem z paskiem.

use crate::{icons::*, system::Volume};
use windows::{
    Networking::Connectivity::*, Win32::Devices::Bluetooth::*, Win32::Foundation::*, Win32::Media::Audio::AUDIO_VOLUME_NOTIFICATION_DATA,
    Win32::Media::Audio::Endpoints::*, Win32::System::Power::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const WM_STATUS: u32 = WM_APP + 23;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Net {
    Offline,
    Wired,
    Wifi(u8), // 0–5 kresek
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Status {
    pub volume: Option<(f32, bool)>,
    pub net: Net,
    pub bluetooth: bool,
    /// Procent i czy podłączony do prądu; None na komputerze bez baterii.
    pub battery: Option<(u8, bool)>,
}

fn net() -> Net {
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return Net::Offline };
    match p.NetworkAdapter().and_then(|a| a.IanaInterfaceType()) {
        Ok(71) => Net::Wifi(p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(5)), // IEEE 802.11
        _ => Net::Wired,
    }
}

fn bluetooth() -> bool {
    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio = HANDLE::default();
        let Ok(find) = BluetoothFindFirstRadio(&params, &mut radio) else { return false };
        let _ = CloseHandle(radio);
        let _ = BluetoothFindRadioClose(find);
        true
    }
}

fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128 = brak baterii, 255 = stan nieznany
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

impl Status {
    pub fn glyphs(&self) -> Vec<(Kind, &'static str)> {
        let mut out = Vec::new();
        if let Some((v, muted)) = self.volume {
            out.push((Kind::Volume, volume_icon(v, muted)));
        }
        out.push((Kind::Network, self.net.icon()));
        if self.bluetooth {
            out.push((Kind::Bluetooth, BLUETOOTH));
        }
        if let Some((pct, ac)) = self.battery {
            out.push((Kind::Battery, match pct {
                _ if ac => BATTERY_CHARGING_FULL,
                0..=10 => BATTERY_ALERT,
                11..=35 => BATTERY_1_BAR,
                36..=65 => BATTERY_3_BAR,
                66..=90 => BATTERY_5_BAR,
                _ => BATTERY_FULL,
            }));
        }
        out.push((Kind::Notifications, NOTIFICATIONS));
        out
    }
}

pub fn volume_icon(v: f32, muted: bool) -> &'static str {
    match v {
        _ if muted => VOLUME_OFF,
        v if v <= 0.0 => VOLUME_MUTE,
        v if v < 0.5 => VOLUME_DOWN,
        _ => VOLUME_UP,
    }
}

impl Net {
    pub fn icon(self) -> &'static str {
        match self {
            Net::Offline => WIFI_OFF,
            Net::Wired => LAN,
            Net::Wifi(0) => SIGNAL_WIFI_0_BAR,
            Net::Wifi(1..=2) => WIFI_1_BAR,
            Net::Wifi(3) => WIFI_2_BAR,
            Net::Wifi(_) => WIFI,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Volume,
    Network,
    Bluetooth,
    Battery,
    Notifications,
}

#[implement(IAudioEndpointVolumeCallback)]
struct OnVolume(isize);

impl IAudioEndpointVolumeCallback_Impl for OnVolume_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        poke(self.0);
        Ok(())
    }
}

fn poke(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_STATUS, WPARAM(0), LPARAM(0));
    }
}

/// Źródła stanu; przy zniszczeniu wyrejestrowuje powiadomienia.
pub struct Watcher {
    pub volume: Option<Volume>,
    callback: IAudioEndpointVolumeCallback,
    net_token: Option<i64>,
}

impl Watcher {
    pub fn new(hwnd: HWND) -> Self {
        let hwnd = hwnd.0 as isize;
        let net_token = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
            poke(hwnd);
            Ok(())
        }))
        .ok();
        let mut w = Self { volume: None, callback: OnVolume(hwnd).into(), net_token };
        w.reopen();
        w
    }

    /// Domyślne urządzenie mogło się zmienić: głośność i jej powiadomienia od nowa.
    pub fn reopen(&mut self) {
        self.close();
        self.volume = Volume::open().filter(|v| v.watch(&self.callback));
    }

    fn close(&mut self) {
        if let Some(v) = self.volume.take() {
            v.unwatch(&self.callback); // wymagane przed zwolnieniem interfejsu
        }
    }

    pub fn read(&self) -> Status {
        Status { volume: self.volume.as_ref().map(|v| v.get()), net: net(), bluetooth: bluetooth(), battery: battery() }
    }

}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.close();
        if let Some(t) = self.net_token {
            let _ = NetworkInformation::RemoveNetworkStatusChanged(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ikony_stanu() {
        let s = Status { volume: Some((0.5, false)), net: Net::Wifi(2), bluetooth: false, battery: None };
        let kinds: Vec<Kind> = s.glyphs().iter().map(|g| g.0).collect();
        assert_eq!(kinds, [Kind::Volume, Kind::Network, Kind::Notifications], "bez Bluetootha i baterii nie ma ich ikon");
        assert_eq!(Status { volume: Some((0.5, true)), ..s }.glyphs()[0].1, VOLUME_OFF);
        for pct in [0, 55, 100] {
            assert_eq!(Status { battery: Some((pct, true)), ..s }.glyphs().len(), 4);
        }
    }

    #[test]
    fn odczyt_na_zywo() {
        unsafe { windows::Win32::System::Com::CoIncrementMTAUsage().unwrap() };
        eprintln!("{:?} bt {} bateria {:?}", net(), bluetooth(), battery());
    }
}
