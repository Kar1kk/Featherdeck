//! Listy rozwijane pod kafelkami prawego panelu: widoczne sieci Wi-Fi i sparowane urządzenia Bluetooth.
//!
//! Czyta je osobny wątek, który żyje tylko razem z `Session`, czyli z rozwiniętą listą. Koniec sesji kończy wątek
//! i zamyka uchwyty Windows. Nazwy sieci i urządzeń są tylko na ekranie, nigdy w dzienniku.

use crate::lang::{tr, trf};
use crate::{icons, motion::key, quick::{self, Switch}};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc::*},
    time::{Duration, Instant},
};
use windows::{
    Devices::Bluetooth::*, Devices::Enumeration::*, Foundation::IPropertyValue, Networking::Connectivity::NetworkInformation,
    Win32::Foundation::*, Win32::Media::Audio::*, Win32::Media::KernelStreaming::*, Win32::NetworkManagement::IpHelper::*,
    Win32::NetworkManagement::WiFi::*, Win32::System::Com::{StructuredStorage::PropVariantToGUID, *}, core::*,
};

/// Co robi klik w wiersz.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tap {
    /// Nic: już połączone albo z programu nie da się tego połączyć.
    None,
    Join,
    /// Sieć wymaga hasła, a wpisuje się je tylko w Windows.
    Windows,
}

#[derive(Clone, Debug)]
pub struct Row {
    /// Ten sam przy każdym odczycie, więc klik nie trafi w inny wiersz, gdy lista się przestawi.
    pub id: u64,
    pub icon: &'static str,
    pub name: String,
    pub note: String,
    pub on: bool,
    pub lock: bool,
    pub tap: Tap,
    /// Połączenia, które można zerwać: numer i nazwa karty. Dwie karty w jednej sieci to dwa osobne.
    pub ties: Vec<(u64, String)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trouble {
    /// Windows bez zgody na lokalizację nie oddaje listy sieci.
    Denied,
    Failed,
}

#[derive(Clone, Default)]
pub struct List {
    /// None = jeszcze nie wiadomo.
    pub rows: Option<Vec<Row>>,
    pub trouble: Option<Trouble>,
    /// Wiersz albo połączenie w trakcie zmiany i czy się łączy.
    pub busy: Option<(u64, bool)>,
    pub error: Option<(u64, &'static str)>,
}

fn failed() -> &'static str {
    tr("Nie udało się, spróbuj ponownie", "That didn’t work, try again")
}
fn silent() -> &'static str {
    tr("Brak odpowiedzi, spróbuj ponownie", "No response, try again")
}
/// Tyle czekamy na skutek kliknięcia.
const LIMIT: Duration = Duration::from_secs(20);
/// Radio po włączeniu wstaje kilka sekund; do tego czasu nieudany odczyt to jeszcze nie błąd.
const START: Duration = Duration::from_secs(8);

enum Msg {
    Stop,
    Set(u64, bool),
    /// Windows zgłosił zmianę.
    Changed,
    /// Karta `u64` nie połączyła się.
    Failed(u64, &'static str),
}

/// Prawdziwe Wi-Fi i Bluetooth albo podstawione w testach.
trait Source {
    fn read(&mut self) -> std::result::Result<Vec<Row>, Trouble>;
    /// Zaczyna łączyć wiersz `id` albo zrywa połączenie `id`; zwraca numer karty, której dotyczą dalsze zgłoszenia.
    fn set(&mut self, id: u64, on: bool) -> std::result::Result<u64, &'static str>;
    /// Co ile czytać bez zgłoszenia zmiany.
    fn every(&self) -> Duration;
}

// ------------------------------------------------------------------ sesja

pub struct Session {
    pub kind: Switch,
    list: Arc<Mutex<List>>,
    tx: Sender<Msg>,
}

impl Session {
    /// `hwnd` dostaje WM_QUICK po każdym odczycie.
    pub fn start(kind: Switch, hwnd: HWND) -> Self {
        #[cfg(test)]
        return test::start(kind, hwnd);
        #[cfg(not(test))]
        Self::with(kind, hwnd, move |tx| if kind == Switch::Wifi { Box::new(Wifi::new(tx)) } else { Box::new(Bluetooth::default()) })
    }

    fn with(kind: Switch, hwnd: HWND, source: impl FnOnce(Sender<Msg>) -> Box<dyn Source> + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let list = Arc::new(Mutex::new(List::default()));
        let (own, to, hwnd) = (tx.clone(), list.clone(), hwnd.0 as isize);
        std::thread::spawn(move || run(source(own).as_mut(), &rx, &to, || quick::poke(hwnd)));
        Self { kind, list, tx }
    }

    pub fn list(&self) -> List {
        self.list.lock().unwrap().clone()
    }

    /// Klik: łączy wiersz albo zrywa połączenie. W trakcie poprzedniej zmiany nic nie robi.
    pub fn set(&self, id: u64, on: bool) {
        let mut l = self.list.lock().unwrap();
        if l.busy.is_none() {
            (l.busy, l.error) = (Some((id, on)), None);
            let _ = self.tx.send(Msg::Set(id, on));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

fn joined(rows: &[Row], id: u64) -> bool {
    rows.iter().any(|r| r.on && r.id == id || r.ties.iter().any(|t| t.0 == id))
}

fn run(src: &mut dyn Source, rx: &Receiver<Msg>, list: &Mutex<List>, poke: impl Fn()) {
    let start = Instant::now();
    let mut doing: Option<(u64, Instant)> = None;
    let mut wanted = true; // ostatni klik łączył czy rozłączał
    let fail = |id, why| {
        let mut l = list.lock().unwrap();
        (l.busy, l.error) = (None, Some((id, why)));
    };
    loop {
        let read = src.read();
        let wait = {
            let mut l = list.lock().unwrap();
            l.trouble = read.as_ref().err().copied().filter(|&t| t == Trouble::Denied || start.elapsed() > START);
            l.rows = read.ok();
            let rows = l.rows.as_deref().unwrap_or_default();
            let (busy, error) = (l.busy.zip(doing), l.error.filter(|e| joined(rows, e.0) != wanted));
            if let Some(((id, on), (_, since))) = busy {
                let done = joined(rows, id) == on;
                if done || since.elapsed() > LIMIT {
                    (l.busy, l.error, doing) = (None, (!done).then_some((id, silent())), None);
                }
            } else {
                l.error = error;
            }
            match () {
                _ if doing.is_some() => Duration::from_secs(1),
                _ if l.rows.is_none() && l.trouble != Some(Trouble::Denied) => Duration::from_secs(2),
                _ => src.every(),
            }
        };
        poke();
        match rx.recv_timeout(wait) {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Msg::Set(id, on)) => {
                wanted = on;
                match src.set(id, on) {
                    Ok(card) => doing = Some((card, Instant::now())),
                    Err(why) => fail(id, why),
                }
            }
            Ok(Msg::Failed(card, why)) if doing.is_some_and(|d| d.0 == card) => {
                doing = None;
                let busy = list.lock().unwrap().busy;
                if let Some((id, _)) = busy {
                    fail(id, why);
                }
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

// ------------------------------------------------------------------ Wi-Fi

/// Sieć widziana przez jedną kartę.
struct Seen {
    ssid: Vec<u8>,
    secured: bool,
    quality: u32,
    on: bool,
    can: bool,
    /// Zapisana w Windows na tej karcie.
    profile: Option<HSTRING>,
}

struct Card {
    id: GUID,
    /// Nazwa połączenia z Windows, np. „Wi-Fi 2”.
    name: String,
    /// Niepołączona i nic teraz nie robi.
    idle: bool,
    /// Idzie przez nią internet.
    online: bool,
    nets: Vec<Seen>,
}

impl Card {
    fn key(&self) -> u64 {
        key(self.id.to_u128())
    }

    fn tie(&self, net: u64) -> u64 {
        key((self.key(), net))
    }
}

impl Seen {
    /// Sieć otwarta o nazwie takiej jak zabezpieczona to inna sieć (może być podstawiona).
    fn id(&self) -> u64 {
        key((&self.ssid, self.secured))
    }

    fn bars(&self) -> usize {
        match self.quality {
            75.. => 3,
            50.. => 2,
            25.. => 1,
            _ => 0,
        }
    }
}

/// Sieci ze wszystkich kart, każda raz: połączone, potem zapisane, potem reszta od najmocniejszej.
fn networks(cards: &[Card]) -> Vec<Row> {
    let mut found: Vec<(u64, Vec<(&Card, &Seen)>)> = Vec::new();
    for (c, s) in cards.iter().flat_map(|c| c.nets.iter().map(move |s| (c, s))).filter(|(_, s)| !s.ssid.is_empty()) {
        match found.iter_mut().find(|f| f.0 == s.id()) {
            Some(f) => f.1.push((c, s)),
            None => found.push((s.id(), vec![(c, s)])),
        }
    }
    let mut out: Vec<_> = found.into_iter().map(|(id, spots)| {
        // Windows wymienia sieć zapisaną dwa razy, z profilem i bez, dlatego karta liczy się raz.
        let mut on: Vec<&Card> = spots.iter().filter(|(_, s)| s.on).map(|x| x.0).collect();
        on.dedup_by_key(|c| c.id);
        let (secured, saved) = (spots[0].1.secured, spots.iter().any(|(_, s)| s.profile.is_some()));
        let bars = spots.iter().map(|(_, s)| s.bars()).max().unwrap_or(0);
        let note = match on[..] {
            [] if saved => tr("Zapisana", "Saved").into(),
            [] if secured => tr("Wymaga hasła", "Password needed").into(),
            [] => tr("Otwarta", "Open").into(),
            // Nazwa karty tylko wtedy, gdy jest z czym ją pomylić.
            [c] if cards.iter().filter(|c| !c.idle).count() > 1 => trf!("Połączono · {}", "Connected · {}", label(c)),
            [_] => tr("Połączono", "Connected").into(),
            _ => trf!("Połączono na {} kartach", "Connected on {} adapters", on.len()),
        };
        let row = Row {
            id, note, lock: secured, on: !on.is_empty(),
            icon: [icons::SIGNAL_WIFI_0_BAR, icons::WIFI_1_BAR, icons::WIFI_2_BAR, icons::WIFI][bars],
            name: String::from_utf8_lossy(&spots[0].1.ssid).into_owned(),
            tap: match () {
                _ if !on.is_empty() => Tap::None,
                _ if pick(cards, id).is_some() => Tap::Join,
                _ => Tap::Windows,
            },
            ties: on.iter().map(|c| (c.tie(id), label(c))).collect(),
        };
        ((!row.on, !saved, std::cmp::Reverse(bars), row.name.to_lowercase()), row)
    }).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|x| x.1).collect()
}

fn label(c: &Card) -> String {
    if c.online { format!("{} (internet)", c.name) } else { c.name.clone() }
}

/// Karta, która połączy się z siecią `id`. Najpierw wolna, a gdy żadna nie jest wolna, to ta bez internetu, żeby klik nie zrywał
/// połączenia, z którego ktoś korzysta; dopiero potem liczy się zasięg.
/// shortcut: przy VPN internet ma karta VPN, więc żadna Wi-Fi nie jest „online” i decyduje zasięg; sprawdzać trasę, gdy to komuś zerwie łącze
fn pick(cards: &[Card], id: u64) -> Option<(&Card, &Seen)> {
    cards.iter().flat_map(|c| c.nets.iter().map(move |s| (c, s)))
        .filter(|(_, s)| s.id() == id && s.can && (s.profile.is_some() || !s.secured))
        .max_by_key(|(c, s)| (c.idle, !c.online, s.profile.is_some(), s.quality))
}

/// Uchwyt usługi Wi-Fi i zgłoszenia zmian z niej; zamknięty razem z wartością.
struct Wifi {
    handle: HANDLE,
    /// Wskaźnik na to dostaje `changed`, dlatego osobno na stercie.
    tx: Box<Sender<Msg>>,
    cards: Vec<Card>,
    scanned: Option<Instant>,
}

/// Lista otwarta dłużej: tak często szuka nowych sieci. Częściej nie, bo skan na chwilę zajmuje kartę.
const SCAN: Duration = Duration::from_secs(30);

impl Wifi {
    fn new(tx: Sender<Msg>) -> Self {
        Self { handle: HANDLE::default(), tx: Box::new(tx), cards: Vec::new(), scanned: None }
    }

    fn open(&mut self) -> std::result::Result<(), Trouble> {
        if self.handle.is_invalid() {
            let mut version = 0;
            check(unsafe { WlanOpenHandle(2, None, &mut version, &mut self.handle) })?;
            // Bez zgłoszeń lista i tak odświeża się co `every`.
            unsafe { WlanRegisterNotification(self.handle, WLAN_NOTIFICATION_SOURCE_ACM, true, Some(changed), Some((&raw const *self.tx).cast()), None, None) };
        }
        Ok(())
    }

    fn close(&mut self) {
        if !self.handle.is_invalid() {
            // Czeka na trwające zgłoszenie, więc `tx` znika dopiero, gdy nikt już go nie używa.
            unsafe { WlanCloseHandle(std::mem::take(&mut self.handle), None) };
        }
    }

    fn networks(&self, card: &GUID) -> std::result::Result<Vec<Seen>, Trouble> {
        let mut list = std::ptr::null_mut();
        unsafe {
            check(WlanGetAvailableNetworkList(self.handle, card, 0, None, &mut list))?;
            let all = std::slice::from_raw_parts((&raw const (*list).Network).cast::<WLAN_AVAILABLE_NETWORK>(), (*list).dwNumberOfItems as usize);
            let out = all.iter().filter(|n| n.dot11BssType == dot11_BSS_type_infrastructure).map(|n| {
                let len = n.strProfileName.iter().position(|&c| c == 0).unwrap_or(0);
                Seen {
                    ssid: n.dot11Ssid.ucSSID[..(n.dot11Ssid.uSSIDLength as usize).min(32)].to_vec(),
                    secured: n.bSecurityEnabled.as_bool(),
                    quality: n.wlanSignalQuality,
                    on: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    can: n.bNetworkConnectable.as_bool(),
                    profile: (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 && len > 0).then(|| HSTRING::from_wide(&n.strProfileName[..len])),
                }
            }).collect();
            WlanFreeMemory(list.cast());
            Ok(out)
        }
    }
}

impl Drop for Wifi {
    fn drop(&mut self) {
        self.close();
    }
}

fn check(code: u32) -> std::result::Result<(), Trouble> {
    match WIN32_ERROR(code) {
        ERROR_SUCCESS => Ok(()),
        ERROR_ACCESS_DENIED => Err(Trouble::Denied),
        _ => Err(Trouble::Failed),
    }
}

/// Wywołuje to Windows ze swojego wątku.
unsafe extern "system" fn changed(data: *mut L2_NOTIFICATION_DATA, tx: *mut core::ffi::c_void) {
    let (d, tx) = unsafe { (&*data, &*tx.cast::<Sender<Msg>>()) };
    let code = WLAN_NOTIFICATION_ACM(d.NotificationCode as i32);
    if code == wlan_notification_acm_connection_complete || code == wlan_notification_acm_connection_attempt_fail {
        let reason = if d.pData.is_null() || (d.dwDataSize as usize) < std::mem::offset_of!(WLAN_CONNECTION_NOTIFICATION_DATA, strProfileXml) {
            WLAN_REASON_CODE_SUCCESS
        } else {
            unsafe { (&raw const (*d.pData.cast::<WLAN_CONNECTION_NOTIFICATION_DATA>()).wlanReasonCode).read_unaligned() }
        };
        let _ = tx.send(why(reason).map_or(Msg::Changed, |w| Msg::Failed(key(d.InterfaceGuid.to_u128()), w)));
    } else if code == wlan_notification_acm_scan_complete || code == wlan_notification_acm_disconnected {
        let _ = tx.send(Msg::Changed);
    }
}

/// Powód nieudanego połączenia jednym zdaniem; None = udane.
fn why(reason: u32) -> Option<&'static str> {
    match reason {
        WLAN_REASON_CODE_SUCCESS => None,
        WLAN_REASON_CODE_MSMSEC_PSK_MISMATCH_SUSPECTED | WLAN_REASON_CODE_KEY_MISMATCH => Some(tr("Zapisane hasło nie pasuje", "Saved password doesn’t match")),
        WLAN_REASON_CODE_NETWORK_NOT_AVAILABLE | WLAN_REASON_CODE_NO_VISIBLE_AP => Some(tr("Sieć jest poza zasięgiem", "Network is out of range")),
        _ => Some(failed()),
    }
}

fn alias(id: &GUID) -> String {
    let (mut luid, mut buf) = (Default::default(), [0u16; 257]);
    let ok = unsafe { ConvertInterfaceGuidToLuid(id, &mut luid) == NO_ERROR && ConvertInterfaceLuidToAlias(&luid, &mut buf) == NO_ERROR };
    if ok { quick::wide(&buf) } else { "Wi-Fi".into() }
}

impl Source for Wifi {
    fn read(&mut self) -> std::result::Result<Vec<Row>, Trouble> {
        self.open()?;
        let mut list = std::ptr::null_mut();
        let found: Vec<_> = unsafe {
            if let Err(t) = check(WlanEnumInterfaces(self.handle, None, &mut list)) {
                self.close(); // usługa Wi-Fi mogła się uruchomić ponownie, a wtedy stary uchwyt już nie ożyje
                return Err(t);
            }
            let all = std::slice::from_raw_parts((&raw const (*list).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(), (*list).dwNumberOfItems as usize);
            let out = all.iter().map(|i| (i.InterfaceGuid, i.isState == wlan_interface_state_disconnected)).collect();
            WlanFreeMemory(list.cast());
            out
        };
        if self.scanned.is_none_or(|t| t.elapsed() >= SCAN) {
            self.scanned = Some(Instant::now());
            for (id, _) in &found {
                unsafe { WlanScan(self.handle, id, None, None, None) }; // wynik przyjdzie jako zgłoszenie
            }
        }
        let internet = NetworkInformation::GetInternetConnectionProfile().and_then(|p| p.NetworkAdapter()?.NetworkAdapterId()).ok();
        let (mut cards, mut trouble) = (Vec::new(), None);
        for (id, idle) in found {
            // Jedna karta wyłączona albo właśnie odpięta nie zabiera listy z drugiej.
            match self.networks(&id) {
                Ok(nets) => cards.push(Card { id, name: alias(&id), idle, online: internet == Some(id), nets }),
                Err(t) => trouble = Some(t),
            }
        }
        self.cards = cards;
        match trouble {
            Some(t) if self.cards.is_empty() => Err(t),
            _ => Ok(networks(&self.cards)),
        }
    }

    fn set(&mut self, id: u64, on: bool) -> std::result::Result<u64, &'static str> {
        let (card, code) = if on {
            let (card, net) = pick(&self.cards, id).ok_or(failed())?;
            let mut ssid = DOT11_SSID { uSSIDLength: net.ssid.len() as u32, ..Default::default() };
            ssid.ucSSID[..net.ssid.len()].copy_from_slice(&net.ssid);
            let mut how = WLAN_CONNECTION_PARAMETERS { dot11BssType: dot11_BSS_type_infrastructure, ..Default::default() };
            match &net.profile {
                Some(p) => (how.wlanConnectionMode, how.strProfile) = (wlan_connection_mode_profile, PCWSTR(p.as_ptr())),
                None => (how.wlanConnectionMode, how.pDot11Ssid) = (wlan_connection_mode_discovery_unsecure, &mut ssid),
            }
            (card, unsafe { WlanConnect(self.handle, &card.id, &how, None) })
        } else {
            let card = self.cards.iter().find(|c| c.nets.iter().any(|s| s.on && c.tie(s.id()) == id)).ok_or(failed())?;
            (card, unsafe { WlanDisconnect(self.handle, &card.id, None) })
        };
        check(code).map(|_| card.key()).map_err(|_| failed())
    }

    fn every(&self) -> Duration {
        SCAN
    }
}

// ------------------------------------------------------------------ Bluetooth

/// Sparowane urządzenie; klasyczna i oszczędna (LE) połowa tego samego mają wspólny kontener.
struct Device {
    container: GUID,
    name: String,
    icon: &'static str,
    on: bool,
}

#[derive(Default)]
struct Bluetooth {
    /// Urządzenia, które umie połączyć sterownik dźwięku, i liczba sparowanych, przy której je sprawdzono.
    audio: (usize, Vec<GUID>),
    /// Ostatni odczyt baterii.
    battery: HashMap<u128, (Instant, Option<u8>)>,
}

const CONTAINER: &HSTRING = h!("System.Devices.Aep.ContainerId");
const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const MAJOR: &HSTRING = h!("System.Devices.Aep.Bluetooth.Cod.Major");
const MINOR: &HSTRING = h!("System.Devices.Aep.Bluetooth.Cod.Minor");
const CATEGORY: &HSTRING = h!("System.Devices.Aep.Bluetooth.Le.Appearance.Category");
const SUBCATEGORY: &HSTRING = h!("System.Devices.Aep.Bluetooth.Le.Appearance.Subcategory");
/// DEVPKEY_Bluetooth_Battery: to samo pokazują Ustawienia Windows.
const BATTERY: &HSTRING = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");

fn find(aqs: &HSTRING, keys: &[&HSTRING], kind: DeviceInformationKind) -> Result<Vec<DeviceInformation>> {
    let keys: Vec<HSTRING> = keys.iter().map(|k| (*k).clone()).collect();
    let keys = windows_collections::IIterable::<HSTRING>::from(keys);
    Ok(DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(aqs, &keys, kind)?.join()?.into_iter().collect())
}

fn value(d: &DeviceInformation, key: &HSTRING) -> Option<IPropertyValue> {
    d.Properties().ok()?.Lookup(key).ok()?.cast().ok()
}

fn number(d: &DeviceInformation, key: &HSTRING) -> u32 {
    let Some(v) = value(d, key) else { return 0 };
    v.GetUInt32().or_else(|_| v.GetUInt16().map(u32::from)).or_else(|_| v.GetUInt8().map(u32::from)).unwrap_or(0)
}

/// Rodzaj z klasy urządzenia (Bluetooth Assigned Numbers, Class of Device).
fn classic_icon(major: u32, minor: u32) -> &'static str {
    match (major, minor) {
        (1, _) => icons::COMPUTER,
        (2, _) => icons::SMARTPHONE,
        (4, _) => icons::HEADPHONES,
        (5, 1 | 2) => icons::SPORTS_ESPORTS,
        (5, m) if m & 0x10 != 0 => icons::KEYBOARD,
        (5, m) if m & 0x20 != 0 => icons::MOUSE,
        (6, _) => icons::PRINT,
        (7, _) => icons::WATCH,
        _ => icons::BLUETOOTH,
    }
}

/// Rodzaj z wyglądu urządzenia LE (Assigned Numbers, Appearance).
fn le_icon(category: u32, sub: u32) -> &'static str {
    match (category, sub) {
        (1, _) => icons::SMARTPHONE,
        (2, _) => icons::COMPUTER,
        (3, _) => icons::WATCH,
        (15, 1) => icons::KEYBOARD,
        (15, 2) => icons::MOUSE,
        (15, 3 | 4) => icons::SPORTS_ESPORTS,
        (0x21 | 0x25, _) => icons::HEADPHONES,
        _ => icons::BLUETOOTH,
    }
}

fn paired() -> Result<Vec<Device>> {
    let read = |aqs: Result<HSTRING>, keys: [&HSTRING; 2], icon: fn(u32, u32) -> &'static str| -> Result<Vec<Device>> {
        let list = find(&aqs?, &[CONTAINER, CONNECTED, keys[0], keys[1]], DeviceInformationKind::AssociationEndpoint)?;
        Ok(list.iter().filter_map(|d| Some(Device {
            container: value(d, CONTAINER)?.GetGuid().ok()?,
            name: d.Name().ok()?.to_string(),
            icon: icon(number(d, keys[0]), number(d, keys[1])),
            on: value(d, CONNECTED).is_some_and(|v| v.GetBoolean() == Ok(true)),
        })).collect())
    };
    let classic = read(BluetoothDevice::GetDeviceSelectorFromPairingState(true), [MAJOR, MINOR], classic_icon);
    let le = read(BluetoothLEDevice::GetDeviceSelectorFromPairingState(true), [CATEGORY, SUBCATEGORY], le_icon);
    match (classic, le) {
        (Err(e), Err(_)) => Err(e),
        (a, b) => Ok(whole(a.into_iter().chain(b).flatten().collect())),
    }
}

/// Łączy obie połowy urządzenia dwutrybowego w jeden wpis.
fn whole(list: Vec<Device>) -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    for d in list {
        match out.iter_mut().find(|o| o.container == d.container) {
            Some(o) => {
                o.on |= d.on;
                if o.icon == icons::BLUETOOTH {
                    o.icon = d.icon;
                }
                if o.name.is_empty() {
                    o.name = d.name;
                }
            }
            None => out.push(d),
        }
    }
    out.retain(|d| !d.name.is_empty());
    out
}

fn devices(list: Vec<Device>, audio: &[GUID], battery: impl Fn(&GUID) -> Option<u8>) -> Vec<Row> {
    let mut out: Vec<Row> = list.into_iter().map(|d| {
        let (id, can) = (key(d.container.to_u128()), audio.contains(&d.container));
        let note = match (d.on, battery(&d.container)) {
            (true, Some(b)) => trf!("Połączono · bateria {b}%", "Connected · battery {b}%"),
            (true, None) => tr("Połączono", "Connected").into(),
            (false, _) if can => tr("Kliknij, żeby połączyć", "Click to connect").into(),
            (false, _) => tr("Niepołączone", "Not connected").into(),
        };
        Row {
            id, note, icon: d.icon, name: d.name, on: d.on, lock: false,
            tap: if can && !d.on { Tap::Join } else { Tap::None },
            ties: if can && d.on { vec![(id, String::new())] } else { vec![] },
        }
    }).collect();
    out.sort_by_key(|r| (!r.on, r.name.to_lowercase()));
    out
}

/// Bateria urządzenia; Windows trzyma ją przy jednym z jego sterowników, więc szukamy we wszystkich.
fn battery(container: &GUID) -> Option<u8> {
    let aqs = HSTRING::from(format!("System.Devices.ContainerId:=\"{{{container:?}}}\""));
    find(&aqs, &[BATTERY], DeviceInformationKind::Device).ok()?.iter().find_map(|d| value(d, BATTERY)?.GetUInt8().ok()).filter(|b| *b <= 100)
}

/// Sterowniki dźwięku Bluetooth z kontenerem urządzenia. Ta sama droga co w ToothTray: wyjście albo mikrofon → jego
/// topologia → filtr sterownika „bth…” → IKsControl.
fn audio_controls(only: Option<u64>) -> Result<Vec<(GUID, IKsControl)>> {
    const KEY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 }; // PKEY_Device_ContainerId
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        // Niepołączone słuchawki mają stan „odłączone”.
        let list = all.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0))?;
        let one = |i| -> Result<Option<(GUID, IKsControl)>> {
            let dev = list.Item(i)?;
            let container = PropVariantToGUID(&dev.OpenPropertyStore(STGM_READ)?.GetValue(&KEY)?)?;
            if only.is_some_and(|id| id != key(container.to_u128())) {
                return Ok(None);
            }
            let part: IPart = dev.Activate::<IDeviceTopology>(CLSCTX_ALL, None)?.GetConnector(0)?.GetConnectedTo()?.cast()?;
            let id = part.GetTopologyObject()?.GetDeviceId()?;
            let bth = id.to_string().is_ok_and(|s| s.to_lowercase().starts_with(r"{2}.\\?\bth"));
            let filter = if bth { all.GetDevice(id).and_then(|f| f.Activate(CLSCTX_ALL, None)).map(Some) } else { Ok(None) };
            CoTaskMemFree(Some(id.0.cast()));
            Ok(filter?.map(|f| (container, f)))
        };
        Ok((0..list.GetCount()?).filter_map(|i| one(i).ok().flatten()).collect())
    }
}

impl Source for Bluetooth {
    fn read(&mut self) -> std::result::Result<Vec<Row>, Trouble> {
        let list = paired().map_err(|_| Trouble::Failed)?;
        if self.audio.0 != list.len() {
            let mut audio: Vec<GUID> = audio_controls(None).unwrap_or_default().into_iter().map(|a| a.0).collect();
            audio.dedup();
            self.audio = (list.len(), audio);
        }
        for d in &list {
            let id = d.container.to_u128();
            if !d.on {
                self.battery.remove(&id); // po ponownym połączeniu od razu świeża
            } else if self.battery.get(&id).is_none_or(|b| b.0.elapsed() > Duration::from_secs(60)) {
                self.battery.insert(id, (Instant::now(), battery(&d.container)));
            }
        }
        Ok(devices(list, &self.audio.1, |c| self.battery.get(&c.to_u128())?.1))
    }

    fn set(&mut self, id: u64, on: bool) -> std::result::Result<u64, &'static str> {
        let what = if on { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
        let ask = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: KSPROPSETID_BtAudio, Id: what.0 as u32, Flags: KSPROPERTY_TYPE_GET } } };
        // Muzyka i rozmowy to osobne sterowniki tego samego urządzenia; wystarczy, że jeden przyjmie prośbę.
        let done = audio_controls(Some(id)).unwrap_or_default().iter().filter(|(_, c)| {
            let mut n = 0;
            unsafe { c.KsProperty(&ask, size_of_val(&ask) as u32, std::ptr::null_mut(), 0, &mut n) }.is_ok()
        }).count();
        if done > 0 { Ok(id) } else { Err(failed()) }
    }

    fn every(&self) -> Duration {
        Duration::from_secs(3)
    }
}

// ------------------------------------------------------------------ testy

#[cfg(test)]
pub mod test {
    use super::*;
    use std::{cell::RefCell, sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}};

    /// Podstawiona karta: pamięta, o co ją proszono, i niczego nie rusza w Windows.
    #[derive(Clone, Default)]
    pub struct Fake(Arc<FakeState>);

    #[derive(Default)]
    pub struct FakeState {
        pub rows: Mutex<Vec<Row>>,
        pub reads: AtomicUsize,
        pub alive: AtomicUsize,
        pub asked: Mutex<Vec<(u64, bool)>>,
        /// Czy prośba od razu się spełnia.
        pub obeys: AtomicBool,
        tx: Mutex<Option<Sender<Msg>>>,
    }

    impl std::ops::Deref for Fake {
        type Target = FakeState;
        fn deref(&self) -> &FakeState {
            &self.0
        }
    }

    impl Drop for Alive {
        fn drop(&mut self) {
            self.0.alive.fetch_sub(1, SeqCst);
        }
    }

    struct Alive(Fake);

    impl Source for Alive {
        fn read(&mut self) -> std::result::Result<Vec<Row>, Trouble> {
            self.0.reads.fetch_add(1, SeqCst);
            Ok(self.0.rows.lock().unwrap().clone())
        }

        fn set(&mut self, id: u64, on: bool) -> std::result::Result<u64, &'static str> {
            self.0.asked.lock().unwrap().push((id, on));
            if self.0.obeys.load(SeqCst) {
                self.0.rows.lock().unwrap().iter_mut().filter(|r| r.id == id).for_each(|r| r.on = on);
            }
            Ok(7)
        }

        fn every(&self) -> Duration {
            Duration::from_millis(20)
        }
    }

    thread_local! {
        /// Źródło list dla okna testu. Bez niego sesja nie rusza, żeby żaden test nie dotknął prawdziwych kart.
        pub static FAKE: RefCell<Option<Fake>> = const { RefCell::new(None) };
    }

    pub fn start(kind: Switch, hwnd: HWND) -> Session {
        let fake = FAKE.with_borrow(|f| f.clone()).expect("lista bez podstawionego źródła");
        fake.alive.fetch_add(1, SeqCst);
        Session::with(kind, hwnd, move |tx| {
            *fake.tx.lock().unwrap() = Some(tx);
            Box::new(Alive(fake))
        })
    }

    pub fn row(name: &str, icon: &'static str, note: &str, on: bool, lock: bool, tap: Tap) -> Row {
        let id = key(name);
        Row { id, icon, name: name.into(), note: note.into(), on, lock, tap, ties: if on { vec![(id, "Wi-Fi".into())] } else { vec![] } }
    }

    fn until(what: &str, ok: impl Fn() -> bool) {
        let t = Instant::now();
        while !ok() {
            assert!(t.elapsed() < Duration::from_secs(5), "nie doczekałem się: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn seen(ssid: &str, secured: bool, quality: u32, on: bool, saved: bool) -> Seen {
        Seen { ssid: ssid.into(), secured, quality, on, can: true, profile: saved.then(|| HSTRING::from(ssid)) }
    }

    fn card(n: u128, idle: bool, online: bool, nets: Vec<Seen>) -> Card {
        Card { id: GUID::from_u128(n), name: format!("Wi-Fi {n}"), idle, online, nets }
    }

    #[test]
    fn dwie_karty_jedna_lista() {
        // Windows oddaje sieć zapisaną dwa razy: z profilem i bez.
        let cards = [
            card(1, false, true, vec![
                seen("Dom", true, 80, true, true), seen("Dom", true, 80, false, false), seen("Kawiarnia", false, 90, false, false),
                seen("Sąsiad", true, 95, false, false), seen("", true, 99, false, false), seen("Biuro", true, 30, false, true),
            ]),
            card(2, true, false, vec![seen("Dom", true, 40, false, true), seen("Biuro", true, 55, false, false), seen("Dom", false, 99, false, false)]),
        ];
        let rows = networks(&cards);
        let names: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.lock, r.on, r.tap)).collect();
        assert_eq!(names, [
            ("Dom", true, true, Tap::None), ("Biuro", true, false, Tap::Join), ("Dom", false, false, Tap::Join),
            ("Kawiarnia", false, false, Tap::Join), ("Sąsiad", true, false, Tap::Windows),
        ], "połączona, zapisana, reszta od najmocniejszej; ukryta pominięta, otwarta o tej samej nazwie osobno");
        assert_eq!((rows[0].ties.len(), rows[0].note.as_str(), rows[0].icon), (1, "Połączono", icons::WIFI));
        assert_eq!(rows[1].icon, icons::WIFI_2_BAR, "zasięg lepszej karty");
        assert_eq!(rows[4].note, "Wymaga hasła");
    }

    #[test]
    fn ktorej_karty_dotyczy_klik() {
        let id = seen("Biuro", true, 0, false, false).id();
        let chosen = |cards: &[Card]| pick(cards, id).map(|(c, _)| c.id.to_u128());
        let with = |idle: [bool; 2], online: [bool; 2], saved: [bool; 2]| {
            [0, 1].map(|i| card(i as u128 + 1, idle[i], online[i], vec![seen("Biuro", true, [90, 40][i], false, saved[i])]))
        };
        assert_eq!(chosen(&with([false, true], [true, false], [true, true])), Some(2), "wolna, choć słabszy zasięg");
        assert_eq!(chosen(&with([false, false], [true, false], [true, true])), Some(2), "obie zajęte: ta bez internetu");
        assert_eq!(chosen(&with([true, true], [false, false], [true, true])), Some(1), "obie wolne: lepszy zasięg");
        assert_eq!(chosen(&with([false, true], [true, false], [true, false])), Some(1), "hasło zna tylko pierwsza");
        assert_eq!(chosen(&with([true, true], [false, false], [false, false])), None, "bez hasła tylko przez Windows");
    }

    #[test]
    fn dwie_karty_w_jednej_sieci() {
        let cards = [1, 2].map(|n| card(n, false, n == 1, vec![seen("Dom", true, 80, true, true)]));
        let rows = networks(&cards);
        assert_eq!((rows.len(), rows[0].note.as_str()), (1, "Połączono na 2 kartach"));
        assert_eq!(rows[0].ties.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), ["Wi-Fi 1 (internet)", "Wi-Fi 2"]);
        assert_ne!(rows[0].ties[0].0, rows[0].ties[1].0, "każdą rozłącza się osobno");
        // Dwie różne sieci: przy każdej widać kartę.
        let two = [card(1, false, true, vec![seen("A", true, 80, true, true)]), card(2, false, false, vec![seen("B", true, 80, true, true)])];
        assert_eq!(networks(&two).iter().map(|r| r.note.clone()).collect::<Vec<_>>(), ["Połączono · Wi-Fi 1 (internet)", "Połączono · Wi-Fi 2"]);
    }

    #[test]
    fn urzadzenia_bluetooth() {
        let dev = |n: u128, name: &str, icon, on| Device { container: GUID::from_u128(n), name: name.into(), icon, on };
        let list = whole(vec![
            dev(1, "Myszka", icons::BLUETOOTH, false), dev(2, "Słuchawki", icons::HEADPHONES, true), dev(3, "Głośnik", icons::HEADPHONES, false),
            dev(1, "Myszka LE", icons::MOUSE, true), dev(4, "", icons::BLUETOOTH, true),
        ]);
        let rows = devices(list, &[GUID::from_u128(2), GUID::from_u128(3)], |c| (c.to_u128() == 2).then_some(80));
        let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.icon, r.note.as_str(), r.tap, r.ties.len())).collect();
        assert_eq!(got, [
            ("Myszka", icons::MOUSE, "Połączono", Tap::None, 0),
            ("Słuchawki", icons::HEADPHONES, "Połączono · bateria 80%", Tap::None, 1),
            ("Głośnik", icons::HEADPHONES, "Kliknij, żeby połączyć", Tap::Join, 0),
        ]);
        assert_eq!([classic_icon(5, 16), classic_icon(5, 32), classic_icon(5, 2), classic_icon(9, 9)], [icons::KEYBOARD, icons::MOUSE, icons::SPORTS_ESPORTS, icons::BLUETOOTH]);
    }

    fn session(fake: &Fake) -> Session {
        FAKE.set(Some(fake.clone()));
        start(Switch::Wifi, HWND::default())
    }

    #[test]
    fn laczenie_i_bledy() {
        let fake = Fake::default();
        *fake.rows.lock().unwrap() = vec![row("Biuro", icons::WIFI, "Zapisana", false, true, Tap::Join)];
        let (s, id) = (session(&fake), key("Biuro"));
        until("pierwszy odczyt", || s.list().rows.is_some());
        s.set(id, true);
        s.set(id, false); // drugi klik w trakcie nic nie robi
        assert_eq!(s.list().busy, Some((id, true)));
        until("prośba", || !fake.asked.lock().unwrap().is_empty());
        let tell = |m| fake.tx.lock().unwrap().as_ref().unwrap().send(m).unwrap();
        tell(Msg::Failed(8, "inna karta"));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(s.list().busy, Some((id, true)), "błąd innej karty jej nie dotyczy");
        tell(Msg::Failed(7, why(WLAN_REASON_CODE_NO_VISIBLE_AP).unwrap()));
        until("błąd", || s.list().error == Some((id, "Sieć jest poza zasięgiem")));
        assert_eq!((s.list().busy, fake.asked.lock().unwrap().as_slice()), (None, &[(id, true)][..]));
        fake.obeys.store(true, SeqCst);
        s.set(id, true);
        until("połączenie", || s.list().busy.is_none());
        let l = s.list();
        assert!(l.error.is_none() && l.rows.unwrap()[0].on);
        // Nieudane rozłączenie też zostaje na ekranie, choć wiersz dalej jest połączony.
        fake.obeys.store(false, SeqCst);
        s.set(id, false);
        until("prośba o rozłączenie", || fake.asked.lock().unwrap().len() == 3);
        std::thread::sleep(Duration::from_millis(50));
        tell(Msg::Failed(7, failed()));
        until("błąd rozłączenia", || s.list().busy.is_none());
        let reads = fake.reads.load(SeqCst);
        until("następne odczyty", || fake.reads.load(SeqCst) > reads + 2);
        assert_eq!(s.list().error, Some((id, failed())));
    }

    #[test]
    fn koniec_sesji_zatrzymuje_czytanie() {
        let fake = Fake::default();
        let s = session(&fake);
        until("kilka odczytów", || fake.reads.load(SeqCst) > 3);
        drop(s);
        until("koniec wątku", || fake.alive.load(SeqCst) == 0);
        let reads = fake.reads.load(SeqCst);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(fake.reads.load(SeqCst), reads);
    }

    /// Prawdziwy odczyt list, bez zmiany czegokolwiek: wypisuje tylko liczby. Skanuje sieci jak rozwinięta lista.
    #[test]
    #[ignore = "czyta prawdziwe karty Wi-Fi i Bluetooth"]
    fn odczyt_na_zywo() {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
        unsafe { CoIncrementMTAUsage().unwrap() };
        let handles = || {
            let mut n = 0;
            unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n).unwrap() };
            n
        };
        let wifi = || {
            let (tx, rx) = channel();
            let mut w = Wifi::new(tx);
            let t = Instant::now();
            let r = w.read();
            (r.map(|r| r.len()), t.elapsed(), w, rx)
        };
        let (first, took, mut w, rx) = wifi();
        println!("Wi-Fi: {first:?} sieci w {took:?}, kart: {}, połączonych: {}", w.cards.len(), w.cards.iter().filter(|c| !c.idle).count());
        let told = rx.recv_timeout(Duration::from_secs(6)).is_ok();
        println!("zgłoszenie po skanie: {told}, potem sieci: {:?}", w.read().map(|r| r.len()));
        drop(w);
        let before = handles();
        for _ in 0..30 {
            let mut w = Wifi::new(channel().0);
            w.scanned = Some(Instant::now()); // bez kolejnych skanów
            let _ = w.read();
        }
        println!("uchwyty po 30 otwarciach Wi-Fi: {before} -> {}", handles());
        assert!(handles() < before + 15);

        let mut b = Bluetooth::default();
        for _ in 0..3 {
            let t = Instant::now();
            let r = b.read().map(|r| (r.len(), r.iter().filter(|r| r.on).count(), r.iter().filter(|r| r.icon != icons::BLUETOOTH).count()));
            println!("Bluetooth (wszystkie, połączone, z rozpoznanym rodzajem): {r:?} w {:?}", t.elapsed());
        }
        println!("ze sterownikiem dźwięku: {}, z baterią: {}", b.audio.1.len(), b.battery.values().filter(|b| b.1.is_some()).count());
        let before = handles();
        for _ in 0..10 {
            let _ = Bluetooth::default().read();
        }
        println!("uchwyty po 10 odczytach Bluetooth: {before} -> {}", handles());
    }
}
