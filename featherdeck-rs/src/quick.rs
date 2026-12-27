//! Szybkie ustawienia prawego panelu: Wi-Fi, Bluetooth, światło nocne, Nie przeszkadzać, motyw, dźwięk, jasność
//! monitorów, plan zasilania i konto. Bez uprawnień administratora.
//!
//! Odczyty i zmiany bywają wolne (jasność to 60 ms na monitor), więc robi je jeden wątek roboczy po kolei, a panel
//! rysuje ostatni znany stan. Kliknięcie zmienia go od razu; ponowny odczyt poprawia, gdy Windows odmówił.

#![allow(non_snake_case)] // nazwy metod COM

use crate::{access, dim, sound, system::{self, Plan, Toggle, Volume}, taskbar};
use std::{
    cell::RefCell,
    io::{Read, Write},
    sync::{Mutex, OnceLock, atomic::{AtomicUsize, Ordering::Relaxed}, mpsc::*},
    time::Duration,
};
use windows::{
    Devices::Bluetooth::*, Devices::Enumeration::*, Devices::Radios::*, Networking::Connectivity::*, Win32::Devices::Display::*,
    Win32::Foundation::*, Win32::Graphics::Gdi::*, Win32::Security::Authentication::Identity::*, Win32::Security::Authorization::*,
    Win32::Security::*, Win32::System::Com::*, Win32::System::Registry::*, Win32::System::SystemInformation::*,
    Win32::System::Threading::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

/// Stan odczytany w tle; panel ma się przerysować.
pub const WM_QUICK: u32 = WM_APP + 25;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Switch {
    Wifi,
    Bluetooth,
    Dnd,
    Night,
    Dark,
    Awake,
    Icons,
    AutoHide,
    Glass,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Level {
    Volume,
    Mic,
    /// Program, który ma teraz sesję audio (`sound::App::id`).
    App(u32),
    Screen(u8),
    Night,
}

#[derive(Clone, Default)]
pub struct Screen {
    pub name: String,
    pub level: f32,
}

/// None przy przełączniku = brak takiego sprzętu albo nieznany stan; panel nie pokazuje wtedy kafelka.
#[derive(Clone, Default)]
pub struct State {
    pub name: String,
    pub picture: Option<String>,
    pub wifi: Option<bool>,
    pub ssid: Option<String>,
    pub bluetooth: Option<bool>,
    pub devices: Vec<String>,
    pub dnd: Option<bool>,
    pub night: Option<bool>,
    /// Siła światła nocnego 0–1; None = nieznany układ wpisu Windows.
    pub warmth: Option<f32>,
    pub dark: bool,
    pub glass: bool,
    /// None, gdy pasek Windows schował Featherdeck: autoukrywanie jest wtedy częścią tego schowania.
    pub autohide: Option<bool>,
    pub icons: bool,
    pub awake: bool,
    pub volume: Option<(f32, bool)>,
    pub mic: Option<(f32, bool)>,
    pub apps: Vec<sound::App>,
    pub screens: Vec<Screen>,
    pub plans: Vec<Plan>,
    pub active: GUID,
}

impl State {
    pub fn on(&self, s: Switch) -> Option<bool> {
        match s {
            Switch::Wifi => self.wifi,
            Switch::Bluetooth => self.bluetooth,
            Switch::Dnd => self.dnd,
            Switch::Night => self.night,
            Switch::Dark => Some(self.dark),
            Switch::Awake => Some(self.awake),
            Switch::Icons => Some(self.icons),
            Switch::AutoHide => self.autohide,
            Switch::Glass => Some(self.glass),
        }
    }

    fn set(&mut self, s: Switch, on: bool) {
        match s {
            Switch::Wifi => self.wifi = Some(on),
            Switch::Bluetooth => self.bluetooth = Some(on),
            Switch::Dnd => self.dnd = Some(on),
            Switch::Night => self.night = Some(on),
            Switch::Dark => self.dark = on,
            Switch::Awake => self.awake = on,
            Switch::Icons => self.icons = on,
            Switch::AutoHide => self.autohide = Some(on),
            Switch::Glass => self.glass = on,
        }
    }

    fn read_switches(&mut self) {
        self.wifi = radio(RadioKind::WiFi);
        self.ssid = ssid();
        self.bluetooth = radio(RadioKind::Bluetooth);
        self.devices = bluetooth_devices();
        self.dnd = dnd_selected().ok();
        self.night = Night::read().map(|n| n.on);
        self.warmth = Warmth::read().map(|w| w.strength());
        self.dark = system::is_on(Toggle::Dark);
        self.glass = system::is_on(Toggle::Transparency);
        self.autohide = (taskbar::mode() == taskbar::Mode::Windows).then(|| system::is_on(Toggle::AutoHide));
        self.icons = system::is_on(Toggle::DesktopIcons);
        (self.plans, self.active) = system::plans();
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

pub fn update<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(STATE.lock().unwrap().get_or_insert_default())
}

pub fn state() -> State {
    update(|s| s.clone())
}

// ------------------------------------------------------------------ wątek roboczy

enum Job {
    /// Pełny odczyt przy otwarciu panelu, razem z jasnością monitorów.
    Read(isize),
    /// Same przełączniki (ok. 50 ms), co kilka sekund przy otwartym panelu.
    Switches(isize),
    Flip(Switch, bool, isize),
    Screen(usize),
    Night,
}

/// Kliknięte przełączniki i ruchy suwaków ekranu czekające na wykonanie: odczyt w tym czasie cofnąłby je na ekranie, a suwak jasności na dobre.
static PENDING: AtomicUsize = AtomicUsize::new(0);

fn worker() -> &'static Sender<Job> {
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    JOBS.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut screens: Vec<Monitor> = Vec::new();
            let mut preview = false; // podgląd siły światła nocnego, który trzeba jeszcze zdjąć
            loop {
                let job = if preview { rx.recv_timeout(PREVIEW_LEFT) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
                let job = match job {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {
                        preview = dragging();
                        if !preview {
                            end_preview();
                        }
                        continue;
                    }
                };
                match job {
                    Job::Read(hwnd) => {
                        read_switches();
                        poke(hwnd);
                        screens = monitors().into_iter().filter(|m| m.brightness.is_some() || dim::light(&m.id) < 1.0).collect();
                        let list = screens.iter().map(|m| Screen { name: m.name.clone(), level: m.level() }).collect();
                        update(|s| s.screens = keep_moved(list, &s.screens, PENDING.load(Relaxed)));
                        poke(hwnd);
                    }
                    Job::Switches(hwnd) => {
                        read_switches();
                        poke(hwnd);
                    }
                    Job::Flip(s, on, hwnd) => {
                        if let Err(e) = apply(s, on) {
                            crate::log(&format!("Przełącznik {s:?}: {e}"));
                        }
                        std::thread::sleep(Duration::from_millis(400)); // Eksplorator i radia zmieniają stan z opóźnieniem
                        PENDING.fetch_sub(1, Relaxed);
                        read_switches();
                        poke(hwnd);
                    }
                    // Suwak wysyła zlecenie przy każdym ruchu, a liczy się ostatnie położenie: kolejne trafiają na tę samą wartość.
                    Job::Screen(i) => {
                        PENDING.fetch_sub(1, Relaxed);
                        if let (Some(m), Some(v)) = (screens.get_mut(i), update(|s| s.screens.get(i).map(|x| x.level))) {
                            let _ = m.set(v) || m.set(v);
                            let real = m.level(); // monitor odmówił dwa razy albo zaokrąglił: suwak wraca do prawdy
                            if (real - v).abs() > 0.01 {
                                update(|s| if let Some(x) = s.screens.get_mut(i).filter(|x| x.level == v) { x.level = real });
                            }
                        }
                    }
                    Job::Night => {
                        match update(|s| s.warmth).map(set_warmth) {
                            Some(Err(e)) => crate::log(&format!("Siła światła nocnego: {e}")),
                            done => preview |= done.is_some(),
                        }
                        PENDING.fetch_sub(1, Relaxed);
                    }
                }
            }
        });
        tx
    })
}

/// Odczyt poza blokadą, bo trwa; zmiany z suwaków i „Nie usypiaj” w tym czasie nie giną.
fn read_switches() {
    let mut new = state();
    new.read_switches();
    update(|s| {
        if PENDING.load(Relaxed) > 0 {
            return;
        }
        *s = State { volume: s.volume, mic: s.mic, apps: std::mem::take(&mut s.apps), screens: std::mem::take(&mut s.screens), awake: s.awake, ..new };
    });
}

/// Odczyt monitorów trwa ułamek sekundy, a suwak można ruszyć już wtedy: przy czekających zmianach zostaje to, co widać.
fn keep_moved(mut new: Vec<Screen>, old: &[Screen], pending: usize) -> Vec<Screen> {
    if pending > 0 && new.len() == old.len() {
        new.iter_mut().zip(old).filter(|(n, o)| n.name == o.name).for_each(|(n, o)| n.level = o.level);
    }
    new
}

pub fn poke(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_QUICK, WPARAM(0), LPARAM(0));
    }
}

fn apply(s: Switch, on: bool) -> Result<()> {
    let toggle = |t: Toggle| {
        if system::is_on(t) != on {
            system::flip(t);
        }
        Ok(())
    };
    match s {
        Switch::Wifi => set_radio(RadioKind::WiFi, on),
        Switch::Bluetooth => set_radio(RadioKind::Bluetooth, on),
        Switch::Dnd => set_dnd(on),
        Switch::Night => set_night_light(on),
        Switch::Dark => toggle(Toggle::Dark),
        Switch::Glass => toggle(Toggle::Transparency),
        Switch::AutoHide => toggle(Toggle::AutoHide),
        Switch::Icons => toggle(Toggle::DesktopIcons),
        Switch::Awake => Ok(()), // w `flip`, bo blokada usypiania należy do wątku okna
    }
}

/// To, co mogło się zmienić przy otwartym panelu: sieć po włączeniu Wi-Fi, słuchawki, domyślne urządzenie dźwięku.
pub fn poll(hwnd: HWND) {
    open_audio();
    sound::read(hwnd);
    let _ = worker().send(Job::Switches(hwnd.0 as isize));
}

/// Świeży odczyt w tle; `hwnd` dostanie WM_QUICK, gdy będzie co pokazać.
pub fn refresh(hwnd: HWND) {
    open_audio();
    sound::read(hwnd);
    if update(|s| s.name.is_empty()) {
        let (name, picture) = user();
        update(|s| (s.name, s.picture) = (name, picture));
    }
    let _ = worker().send(Job::Read(hwnd.0 as isize));
}

pub fn flip(s: Switch, hwnd: HWND) {
    let Some(on) = update(|x| x.on(s)) else { return };
    if s == Switch::Awake {
        update(|x| x.set(s, !on));
        system::keep_awake(!on);
    } else {
        PENDING.fetch_add(1, Relaxed); // przed zmianą stanu, żeby trwający odczyt już jej nie nadpisał
        update(|x| x.set(s, !on));
        let _ = worker().send(Job::Flip(s, !on, hwnd.0 as isize));
    }
}

pub fn set_plan(i: usize) {
    if let Some(id) = update(|s| s.plans.get(i).map(|p| p.id)) {
        system::set_plan(&id);
        update(|s| s.active = system::plans().1);
    }
}

// ------------------------------------------------------------------ suwaki

thread_local! {
    /// Wyjście i mikrofon wątku okna.
    static AUDIO: RefCell<(Option<Volume>, Option<Volume>)> = const { RefCell::new((None, None)) };
}

/// Od nowa, bo domyślne urządzenie mogło się zmienić.
pub fn open_audio() {
    AUDIO.set((Volume::open(), Volume::microphone()));
    read_audio();
}

pub fn read_audio() {
    let (v, m) = AUDIO.with_borrow(|a| (a.0.as_ref().map(|v| v.get()), a.1.as_ref().map(|v| v.get())));
    update(|s| (s.volume, s.mic) = (v, m));
}

pub fn set_level(l: Level, v: f32) {
    let v = v.clamp(0.0, 1.0);
    match l {
        Level::Volume => AUDIO.with_borrow(|a| if let Some(x) = &a.0 { x.set(v) }),
        Level::Mic => AUDIO.with_borrow(|a| if let Some(x) = &a.1 { x.set_level(v) }),
        Level::App(id) => return sound::set(id, v),
        Level::Screen(i) => {
            let known = update(|s| {
                s.screens.get_mut(i as usize)?.level = v;
                Some(PENDING.fetch_add(1, Relaxed)) // pod blokadą stanu, żeby trwający odczyt już tego nie nadpisał
            }).is_some();
            if known {
                let _ = worker().send(Job::Screen(i as usize));
            }
            return;
        }
        Level::Night => {
            PENDING.fetch_add(1, Relaxed);
            update(|s| s.warmth = s.warmth.and(Some(v)));
            let _ = worker().send(Job::Night);
            return;
        }
    }
    read_audio();
}

pub fn nudge(l: Level, by: f32) {
    let now = update(|s| match l {
        Level::Volume => s.volume.map(|v| v.0),
        Level::Mic => s.mic.map(|v| v.0),
        Level::App(id) => s.apps.iter().find(|a| a.id == id).map(|a| a.v),
        Level::Screen(i) => s.screens.get(i as usize).map(|x| x.level),
        Level::Night => s.warmth,
    });
    if let Some(v) = now {
        set_level(l, v + by);
    }
}

pub fn toggle_mute(l: Level) {
    if let Level::App(id) = l {
        return sound::toggle_mute(id);
    }
    AUDIO.with_borrow(|a| {
        if let Some(v) = if l == Level::Mic { &a.1 } else { &a.0 } {
            v.toggle_mute();
        }
    });
    read_audio();
}

pub fn wide(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
}

// ------------------------------------------------------------------ Wi-Fi i Bluetooth

fn radios(kind: RadioKind) -> Result<Vec<Radio>> {
    Ok(Radio::GetRadiosAsync()?.join()?.into_iter().filter(|r| r.Kind() == Ok(kind)).collect())
}

/// Stan radia; każda karta ma własny wpis, więc „włączone” znaczy: którakolwiek. None – brak takiego radia.
fn radio(kind: RadioKind) -> Option<bool> {
    let r = radios(kind).ok()?;
    (!r.is_empty()).then(|| r.iter().any(|r| r.State() == Ok(RadioState::On)))
}

/// Przełącza wszystkie radia danego rodzaju: wyłączenie samej głównej karty Wi-Fi zostawiłoby połączenie przez zapasową.
fn set_radio(kind: RadioKind, on: bool) -> Result<()> {
    if Radio::RequestAccessAsync()?.join()? != RadioAccessStatus::Allowed {
        return Err(E_ACCESSDENIED.into());
    }
    let state = if on { RadioState::On } else { RadioState::Off };
    for r in radios(kind)? {
        // Disabled = wyłączone w BIOS-ie albo przełącznikiem sprzętowym; SetStateAsync i tak by odmówiło
        if r.State()? != RadioState::Disabled && r.SetStateAsync(state)?.join()? != RadioAccessStatus::Allowed {
            return Err(E_ACCESSDENIED.into());
        }
    }
    Ok(())
}

/// Nazwa sieci Wi-Fi. GetConnectedSsid nie wymaga zgody na lokalizację (w odróżnieniu od WlanQueryInterface).
/// Najpierw profil z internetem, potem dowolna połączona karta – przy kablu Wi-Fi nie jest profilem internetowym.
fn ssid() -> Option<String> {
    let of = |p: &ConnectionProfile| -> Option<String> {
        (p.IsWlanConnectionProfile().ok()? && p.GetNetworkConnectivityLevel().ok()? != NetworkConnectivityLevel::None).then_some(())?;
        let s = p.WlanConnectionProfileDetails().ok()?.GetConnectedSsid().ok()?.to_string();
        (!s.is_empty()).then_some(s)
    };
    NetworkInformation::GetInternetConnectionProfile().ok().as_ref().and_then(of).or_else(|| {
        NetworkInformation::GetConnectionProfiles().ok()?.into_iter().find_map(|p| of(&p))
    })
}

/// Nazwy połączonych urządzeń Bluetooth: klasycznych i LE (urządzenie dwutrybowe jest na liście raz).
fn bluetooth_devices() -> Vec<String> {
    let find = |aqs: Result<HSTRING>| -> Result<Vec<String>> {
        let list = DeviceInformation::FindAllAsyncAqsFilter(&aqs?)?.join()?;
        list.into_iter().map(|d| d.Name().map(|n| n.to_string())).collect()
    };
    let mut out = find(BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)).unwrap_or_default();
    out.extend(find(BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)).unwrap_or_default());
    out.retain(|n| !n.is_empty());
    out.sort();
    out.dedup();
    out
}

// ------------------------------------------------------------------ nocne światło

const NIGHT: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate"
);

/// Zawartość wpisu CloudStore: Bond CompactBinary v1 z drugim takim samym w środku.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Night {
    /// Czas zapisu, sekundy uniksowe.
    saved: u64,
    on: bool,
    /// Czas przełączenia, FILETIME.
    changed: u64,
    /// Przełączone ręcznie; harmonogram Windows zapisuje wpis bez tego znacznika.
    manual: bool,
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v > 0x7f {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Wartość i liczba zajętych bajtów.
fn varint(b: &[u8]) -> Option<(u64, usize)> {
    let n = b.iter().take(10).position(|x| x & 0x80 == 0)? + 1;
    Some((b[..n].iter().rev().fold(0, |v, x| v << 7 | (x & 0x7f) as u64), n))
}

fn read_blob(key: PCWSTR) -> Option<Vec<u8>> {
    let mut buf = [0u8; 128];
    let mut len = buf.len() as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("Data"), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)).ok().ok()? };
    Some(buf[..len as usize].to_vec())
}

fn write_blob(key: PCWSTR, data: &[u8]) -> Result<()> {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, w!("Data"), REG_BINARY.0, Some(data.as_ptr().cast()), data.len() as u32).ok() }
}

fn filetime() -> u64 {
    let ft = unsafe { GetSystemTimeAsFileTime() };
    (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64
}

fn unix(filetime: u64) -> u64 {
    filetime / 10_000_000 - 11_644_473_600
}

/// Teraz jako FILETIME i znacznik zapisu w sekundach uniksowych. Zapis ze znacznikiem nie nowszym niż `old` Windows pomija,
/// więc przy kilku na sekundę sam też wyprzedza zegar (CloudStoreCoreImpl::GetNextVersion).
fn stamps(old: u64) -> (u64, u64) {
    let now = filetime();
    (now, unix(now).max(old + 1))
}

impl Night {
    fn encode(&self) -> Vec<u8> {
        let mut inner = b"CB\x01\0".to_vec();
        if self.on {
            inner.extend([0x10, 0]); // pole 0 (int32) = 0: włączone; brak pola = wartość domyślna, wyłączone
        }
        if self.manual {
            inner.extend([0xd0, 10, 2]); // pole 10 (int32, zigzag) = 1
        }
        inner.extend([0xc6, 20]); // pole 20 (uint64)
        put_varint(&mut inner, self.changed);
        inner.push(0);
        let mut out = b"CB\x01\0\x0a\x02\x01\0\x2a\x06".to_vec();
        put_varint(&mut out, self.saved);
        out.extend([0x2a, 0x2b, 0x0e, inner.len() as u8]);
        out.extend(inner);
        out.extend([0, 0, 0]);
        out
    }

    /// Rozpoznaje tylko układ, który sami umiemy zapisać bajt w bajt; inny (nowsza wersja Windows) daje None.
    fn decode(b: &[u8]) -> Option<Self> {
        let (saved, n) = varint(b.get(10..)?)?;
        let inner = b.get(18 + n..)?; // 2a 2b 0e len "CB" 01 00
        let on = inner.starts_with(&[0x10, 0]);
        let inner = &inner[if on { 2 } else { 0 }..];
        let manual = inner.starts_with(&[0xd0, 10, 2]);
        let (changed, _) = varint(inner.get(if manual { 5 } else { 2 }..)?)?;
        let n = Self { saved, on, changed, manual };
        (n.encode() == b).then_some(n)
    }

    fn read() -> Option<Self> {
        Self::decode(&read_blob(NIGHT)?)
    }
}

/// Zapisuje to samo co przycisk w Ustawieniach; Explorer obserwuje ten wpis i sam zmienia kolory.
fn set_night_light(on: bool) -> Result<()> {
    let old = Night::read().ok_or_else(|| Error::from(ERROR_INVALID_DATA))?;
    let (changed, saved) = stamps(old.saved);
    write_blob(NIGHT, &Night { saved, on, changed, manual: true }.encode())
}

const NIGHT_SETTINGS: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.settings\windows.data.bluelightreduction.settings"
);
// Numery i typy pól ze schematu Settings w symbolach SettingsHandlers_Display.dll (10.0.26300).
const KELVIN: (u16, u8) = (40, 15); // targetColorTemperature, int16
const PREVIEW: (u16, u8) = (70, 2); // previewColorTemperatureChanges, bool
/// 4000 K. Bond nie zapisuje wartości domyślnych, więc dopóki nikt nie ruszył siły, tego pola we wpisie nie ma.
const DEFAULT_KELVIN: [u8; 4] = [0xcf, KELVIN.0 as u8, 0xc0, 0x3e];
/// Tyle po ostatnim ruchu kółka albo puszczeniu suwaka znika podgląd.
const PREVIEW_LEFT: Duration = Duration::from_millis(400);

/// Wpis z ustawieniami światła nocnego. Harmonogram i pola, których nie znamy, zostają bajt w bajt.
struct Warmth {
    data: Vec<u8>,
    saved: u64,
    /// Pierwszy bajt za znacznikiem zapisu.
    body: usize,
    /// Miejsce temperatury: dwubajtowy varint w zapisie zygzakowym.
    at: usize,
    /// Podgląd: Windows pokazuje siłę także przy wyłączonym świetle. W `data` go nie ma, `slot` to jego miejsce.
    preview: bool,
    slot: usize,
}

impl Warmth {
    fn decode(mut data: Vec<u8>) -> Option<Self> {
        let (saved, n) = varint(data.strip_prefix(b"CB\x01\0\x0a\x02\x01\0\x2a\x06")?)?;
        let body = 10 + n;
        let len = *data[body..].strip_prefix(&[0x2a, 0x2b, 0x0e])?.first()? as usize;
        data[body + 4..].starts_with(b"CB\x01\0").then_some(())?;
        let (end, fields) = walk(&data, body + 8)?;
        (end == body + 4 + len && data[end..] == [0, 0, 0] && len < 0x79 && fields.is_sorted()).then_some(())?;
        // Pole albo miejsce, w którym powinno stać; to samo pole innego rodzaju = nieznany układ.
        let find = |f: (u16, u8)| match fields.iter().find(|x| x.0.0 >= f.0) {
            Some(&(g, i)) if g.0 == f.0 => (g == f).then_some((true, i)),
            next => Some((false, next.map_or(end - 1, |x| x.1))),
        };
        let ((has, at), (shown, mut slot)) = (find(KELVIN)?, find(PREVIEW)?);
        let preview = shown && data[slot + 2] != 0;
        if shown {
            data.drain(slot..slot + 3);
            data[body + 3] -= 3;
        }
        if !has {
            data.splice(at..at, DEFAULT_KELVIN);
            data[body + 3] += 4;
            slot += 4;
        }
        let at = at + 2;
        // Każda temperatura z suwaka zajmuje dwa bajty, tak jak obecna, a długość środka jeden także z podglądem.
        (varint(&data[at..])?.1 == 2).then_some(())?;
        Some(Self { data, saved, body, at, preview, slot })
    }

    fn read() -> Option<Self> {
        Self::decode(read_blob(NIGHT_SETTINGS)?)
    }

    fn kelvin(&self) -> u32 {
        (self.data[self.at] as u32 & 0x7f | (self.data[self.at + 1] as u32) << 7) / 2
    }

    /// Jak suwak w Ustawieniach Windows: 6500 K to 0%, 1200 K to 100%.
    fn strength(&self) -> f32 {
        ((6500.0 - self.kelvin() as f32) / 5300.0).clamp(0.0, 1.0)
    }

    fn with(&self, kelvin: u32, preview: bool, saved: u64) -> Vec<u8> {
        let mut out = self.data[..10].to_vec();
        put_varint(&mut out, saved);
        let len = out.len() + 3;
        out.extend(&self.data[self.body..self.at]);
        put_varint(&mut out, kelvin as u64 * 2);
        out.extend(&self.data[self.at + 2..self.slot]);
        if preview {
            out.extend([0xc2, PREVIEW.0 as u8, 1]);
            out[len] += 3;
        }
        out.extend(&self.data[self.slot..]);
        out
    }
}

/// Numer i rodzaj pola oraz miejsce jego nagłówka.
type Fields = Vec<((u16, u8), usize)>;

/// Przechodzi strukturę Bond od `i`; zwraca pozycję za nią i jej pola. Nieznany rodzaj pola = None.
fn walk(b: &[u8], mut i: usize) -> Option<(usize, Fields)> {
    let mut fields = Fields::new();
    loop {
        let start = i;
        let head = *b.get(i)?;
        i += 1;
        let field = match head >> 5 {
            6 => { i += 1; *b.get(i - 1)? as u16 }
            7 => return None,
            n => n as u16,
        };
        match head & 31 {
            0 => return Some((i, fields)),
            2 | 3 | 14 => i += 1, // bool i liczby jednobajtowe
            4..=6 | 15..=17 => i += varint(b.get(i..)?)?.1,
            10 => i = walk(b, i)?.0,
            _ => return None,
        }
        fields.push(((field, head & 31), start));
    }
}

/// Jak suwak w Ustawieniach Windows: nowa siła z włączonym podglądem, który potem zdejmuje `end_preview`.
fn set_warmth(strength: f32) -> Result<()> {
    let old = Warmth::read().ok_or_else(|| Error::from(ERROR_INVALID_DATA))?;
    let kelvin = 6500 - 53 * (strength.clamp(0.0, 1.0) * 100.0).round() as u32;
    if old.preview && kelvin == old.kelvin() {
        return Ok(()); // kolejny ruch suwaka w obrębie tego samego procentu
    }
    let (now, saved) = stamps(old.saved);
    write_blob(NIGHT_SETTINGS, &old.with(kelvin, true, saved))?;
    std::thread::sleep(pace(saved, unix(now)));
    Ok(())
}

/// Przerwa po zapisie. Każdy przesuwa znacznik czasu o co najmniej sekundę, więc bez niej długi ruch suwaka zapędziłby go
/// daleko w przyszłość i Windows pomijałby potem własne zmiany. Powyżej pół minuty wyprzedzenia już nie rośnie.
fn pace(saved: u64, now: u64) -> Duration {
    Duration::from_millis(if saved > now + 30 { 1000 } else { 200 })
}

/// Suwak może być trzymany bez ruchu. Koniec zamiast z komunikatów myszy bierzemy ze stanu przycisku i istnienia panelu,
/// bo puszczenie na innym pulpicie (Win+L, UAC) ani zamknięcie panelu komunikatu nie daje.
fn dragging() -> bool {
    #[cfg(test)]
    if tests::HOLD.load(Relaxed) {
        return true;
    }
    access::mouse_down() && unsafe { FindWindowW(w!("Featherdeck.Side"), None) }.is_ok()
}

/// Zdejmuje podgląd, jeśli jest: wyłączone światło wraca do zwykłych barw. Także przy starcie, gdyby został po awarii.
pub fn end_preview() {
    if let Some(old) = Warmth::read().filter(|w| w.preview)
        && let Err(e) = write_blob(NIGHT_SETTINGS, &old.with(old.kelvin(), false, stamps(old.saved).1))
    {
        crate::log(&format!("Podgląd światła nocnego: {e}"));
    }
}

// ------------------------------------------------------------------ Nie przeszkadzać

/// Nieudokumentowane (QuietHours.dll); kolejność metod sprawdzona symbolami na 10.0.26300.
#[interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
unsafe trait IQuietHoursSettings: IUnknown {
    fn get_UserSelectedProfile(&self, id: *mut PWSTR) -> HRESULT;
    fn put_UserSelectedProfile(&self, id: PCWSTR) -> HRESULT;
}

fn quiet_hours() -> Result<IQuietHoursSettings> {
    unsafe { CoCreateInstance(&GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf), None, CLSCTX_LOCAL_SERVER) }
}

/// Czy użytkownik sam włączył Nie przeszkadzać (to przełącza `set_dnd`).
fn dnd_selected() -> Result<bool> {
    let mut id = PWSTR::null();
    unsafe {
        quiet_hours()?.get_UserSelectedProfile(&mut id).ok()?;
        let on = !id.is_null() && !id.to_string().unwrap_or_default().ends_with(".Unrestricted");
        CoTaskMemFree(Some(id.0.cast()));
        Ok(on)
    }
}

fn set_dnd(on: bool) -> Result<()> {
    let id = if on { w!("Microsoft.QuietHoursProfile.PriorityOnly") } else { w!("Microsoft.QuietHoursProfile.Unrestricted") };
    unsafe { quiet_hours()?.put_UserSelectedProfile(id).ok() }
}

/// Pytanie wtyczki z Opery (`opera-messenger`): przeglądarka uruchamia program na jedną odpowiedź i podaje adres wtyczki.
pub fn answer_browser() {
    let _ = std::io::stdin().read_exact(&mut [0; 4]); // bez czekania na pytanie przeglądarka mogłaby trafić na zamknięty potok
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _ = std::io::stdout().write_all(&browser_message(dnd_selected().unwrap_or(false)));
}

/// Długość w 4 bajtach, potem JSON.
fn browser_message(dnd: bool) -> Vec<u8> {
    let json = format!(r#"{{"dnd":{dnd}}}"#);
    [&(json.len() as u32).to_ne_bytes(), json.as_bytes()].concat()
}

// ------------------------------------------------------------------ jasność monitorów (DDC/CI)

struct Monitor {
    name: String,
    /// Stały między uruchomieniami (ścieżka urządzenia).
    id: String,
    /// None – monitor nie odpowiada po DDC/CI (wyłączony w menu, telewizor, stacja dokująca).
    brightness: Option<(u32, u32)>, // bieżąca, największa
    /// Czy zapis naprawdę zmienia jasność; None – jeszcze nie sprawdzone po otwarciu panelu.
    obeys: Option<bool>,
    hmon: isize,
}

/// Podłączony monitor.
pub struct Attached {
    pub hmon: isize,
    pub name: String,
    pub id: String,
}

/// Same nazwy i uchwyty, bez pytania monitorów po DDC/CI.
pub fn attached() -> Vec<Attached> {
    unsafe extern "system" fn add(h: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        unsafe { (*(out.0 as *mut Vec<isize>)).push(h.0 as isize) };
        TRUE
    }
    let mut list: Vec<isize> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize)) };
    let names = monitor_names();
    let or = |s: Option<&String>, gdi: &String| s.filter(|s| !s.is_empty()).unwrap_or(gdi).clone();
    list.into_iter().map(|hmon| {
        let gdi = gdi_name(hmon);
        let known = names.iter().find(|n| n.0 == gdi);
        Attached { hmon, name: or(known.map(|n| &n.1), &gdi), id: or(known.map(|n| &n.2), &gdi) }
    }).collect()
}

/// Ok. 62 ms na monitor; sterownik wykonuje polecenia DDC/CI po kolei, więc osobne wątki nic nie dają.
fn monitors() -> Vec<Monitor> {
    attached().into_iter().map(|a| Monitor { name: a.name, id: a.id, brightness: brightness(a.hmon), obeys: None, hmon: a.hmon }).collect()
}

fn brightness(hmon: isize) -> Option<(u32, u32)> {
    ddc(hmon, |m| unsafe {
        let (mut min, mut cur, mut max) = (0, 0, 0);
        (GetMonitorBrightness(m, &mut min, &mut cur, &mut max) != 0).then_some((cur, max))
    })
}

/// Zapis jasności potwierdzony odczytem, bo niektóre monitory przyjmują polecenie i nic nie robią.
/// Zwraca wartość po zapisie (`old` = nic się nie zmieniło); None = monitor nie przyjął.
fn write_checked(old: u32, want: u32, mut write: impl FnMut() -> bool, mut read: impl FnMut() -> Option<u32>) -> Option<u32> {
    let mut same = false;
    // Dwa razy, bo pojedynczy zapis mógł zgubić inny program na tej samej szynie (np. od podświetlenia).
    for _ in 0..2 {
        if !write() {
            return None;
        }
        for _ in 0..2 {
            match read() {
                Some(v) if v != old => return Some(v),
                v => same |= v.is_some(),
            }
        }
    }
    Some(if same { old } else { want })
}

impl Monitor {
    fn level(&self) -> f32 {
        self.backlight() * dim::light(&self.id)
    }

    fn backlight(&self) -> f32 {
        self.brightness.map_or(1.0, |(v, max)| v as f32 / max.max(1) as f32)
    }

    /// `v` w zakresie 0–1; ta sama wartość drugi raz nie idzie do monitora. false = monitor nie przyjął.
    /// Gdy monitor potwierdza zapis, ale jasności nie zmienia, resztę robi okno przyciemniające.
    fn set(&mut self, v: f32) -> bool {
        let Some((now, max)) = self.brightness else {
            dim::set(&self.id, v);
            return true;
        };
        let want = (v * max as f32).round() as u32;
        if want != now && self.obeys != Some(false) {
            if dim::light(&self.id) < 1.0 {
                dim::set(&self.id, v / self.backlight()); // suwak działa od razu, a próba niżej sprawdza, czy monitor nie zaczął słuchać
            }
            let hmon = self.hmon;
            let write = || ddc(hmon, |m| unsafe { (SetMonitorBrightness(m, want) != 0).then_some(()) }).is_some();
            let got = if self.obeys.is_some() {
                write().then_some(want)
            } else {
                write_checked(now, want, write, || {
                    std::thread::sleep(Duration::from_millis(60));
                    brightness(hmon).map(|b| b.0)
                })
            };
            let Some(got) = got else { return false };
            self.obeys = Some(got != now);
            self.brightness = Some((got, max));
        }
        dim::set(&self.id, if self.obeys == Some(false) && want < now { v / self.backlight() } else { 1.0 });
        true
    }
}

/// Otwiera fizyczny monitor na czas jednego polecenia (uchwyt trzeba zniszczyć, a po zmianie układu ekranów jest nieważny).
fn ddc<T>(hmon: isize, f: impl Fn(HANDLE) -> Option<T>) -> Option<T> {
    unsafe {
        let h = HMONITOR(hmon as *mut _);
        let mut n = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n).ok()?;
        let mut list = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(h, &mut list).ok()?;
        let out = list.iter().find_map(|m| f(m.hPhysicalMonitor));
        let _ = DestroyPhysicalMonitors(&list);
        out
    }
}

fn gdi_name(hmon: isize) -> String {
    let mut i = MONITORINFOEXW::default();
    i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let _ = unsafe { GetMonitorInfoW(HMONITOR(hmon as *mut _), (&raw mut i).cast()) };
    wide(&i.szDevice)
}

/// Nazwa GDI „\\.\DISPLAY1”, nazwa z EDID (model monitora) i ścieżka urządzenia; opis z dxva2 to zawsze „Generic PnP Monitor”.
fn monitor_names() -> Vec<(String, String, String)> {
    unsafe {
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return Vec::new();
        }
        paths[..np as usize].iter().map(|p| {
            let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            s.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of_val(&s) as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            DisplayConfigGetDeviceInfo(&mut s.header);
            let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            t.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of_val(&t) as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            DisplayConfigGetDeviceInfo(&mut t.header);
            (wide(&s.viewGdiDeviceName), wide(&t.monitorFriendlyDeviceName), wide(&t.monitorDevicePath))
        }).collect()
    }
}

// ------------------------------------------------------------------ konto

/// Nazwa konta i plik ze zdjęciem (albo domyślna sylwetka Windows).
fn user() -> (String, Option<String>) {
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    // Nazwa wyświetlana („Jan Kowalski”); konto lokalne bez niej daje błąd – wtedy login.
    let name = if unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut n) } && buf[0] != 0 {
        wide(&buf)
    } else {
        std::env::var("USERNAME").unwrap_or_default()
    };
    let default = format!(r"{}\Microsoft\User Account Pictures\user-192.png", std::env::var("ProgramData").unwrap_or_default());
    let picture = [account_picture().unwrap_or_default(), default].into_iter().find(|p| std::path::Path::new(p).is_file());
    (name, picture)
}

fn account_picture() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut buf = [0u64; 16]; // TOKEN_USER + SID (najwyżej 68 bajtów), wyrównane
        let mut n = 0;
        let ok = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), size_of_val(&buf) as u32, &mut n);
        let _ = CloseHandle(token);
        ok.ok()?;
        let mut sid = PWSTR::null();
        ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut sid).ok()?;
        let key = HSTRING::from(format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{}", sid.to_string().unwrap_or_default()));
        let _ = LocalFree(Some(HLOCAL(sid.0.cast())));
        let mut path = [0u16; 512];
        let mut len = size_of_val(&path) as u32;
        RegGetValueW(HKEY_LOCAL_MACHINE, &key, w!("Image192"), RRF_RT_REG_SZ, None, Some(path.as_mut_ptr().cast()), Some(&mut len)).ok().ok()?;
        Some(wide(&path))
    }
}

// ------------------------------------------------------------------ testy

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::{System::LibraryLoader::*, UI::Input::KeyboardAndMouse::*};

    /// Udaje przytrzymany przycisk: podgląd trwa, aż test go zobaczy, a nie 0,6 s.
    pub static HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Wpisy światła nocnego w rejestrze; woła to tylko test, który najpierw podmienił HKCU.
    pub fn put_night() {
        write_blob(NIGHT, OFF).unwrap();
        write_blob(NIGHT_SETTINGS, WARM).unwrap();
    }

    /// Temperatura i podgląd zapisane teraz w rejestrze.
    pub fn night() -> (u32, bool) {
        Warmth::read().map(|w| (w.kelvin(), w.preview)).unwrap()
    }

    const OFF: &[u8] = b"CB\x01\0\x0a\x02\x01\0\x2a\x06\x80\xe2\xcf\xaa\x06\x2a\x2b\x0e\x13CB\x01\0\xd0\x0a\x02\xc6\x14\x80\x80\xb4\xb3\xfc\xe8\x85\xed\x01\0\0\0\0";

    #[test]
    fn odpowiedz_dla_przegladarki() {
        assert_eq!(browser_message(true), b"\x0c\0\0\0{\"dnd\":true}");
        assert_eq!(browser_message(false), b"\x0d\0\0\0{\"dnd\":false}");
    }

    #[test]
    fn nocne_swiatlo_zapis_i_odczyt() {
        let off = Night::decode(OFF).expect("przykładowy wpis");
        assert!(!off.on);
        assert_eq!(off.changed / 10_000_000 - 11_644_473_600, off.saved, "oba czasy z tej samej chwili");
        let on = Night { on: true, ..off }.encode();
        assert_eq!(on.len(), OFF.len() + 2);
        assert_eq!(on[18], 0x15, "długość środka");
        assert_eq!(on[23..25], [0x10, 0]);
        assert_eq!(Night::decode(&on), Some(Night { on: true, ..off }));
        for on in [false, true] {
            let schedule = Night { on, manual: false, ..off };
            assert_eq!(Night::decode(&schedule.encode()), Some(schedule), "wpis harmonogramu");
        }
        assert_eq!(Night::decode(&OFF[..30]), None);
        assert_eq!(Night::decode(&[OFF, &[0]].concat()), None, "nieznany układ odrzucony");
        assert_eq!(Night::decode(&[]), None);
    }

    const WARM: &[u8] = b"CB\x01\0\x0a\x02\x01\0\x2a\x06\x80\xe2\xcf\xaa\x06\x2a\x2b\x0e\x19CB\x01\0\xca\x14\x0e\x15\0\xca\x1e\x0e\x07\0\xcf\x28\xdc\x4c\xca\x32\0\xca\x3c\0\0\0\0\0";

    #[test]
    fn sila_swiatla_nocnego() {
        let decode = |b: &[u8]| Warmth::decode(b.to_vec());
        let w = decode(WARM).expect("przykładowy wpis");
        assert_eq!((w.kelvin(), w.saved, (w.strength() * 100.0).round()), (4910, 1_700_000_000, 30.0));
        assert_eq!(w.with(4910, false, w.saved), WARM, "ta sama wartość daje ten sam wpis");
        for (v, kelvin) in [(0.0, 6500), (0.5, 3850), (1.0, 1200)] {
            let new = w.with(kelvin, false, w.saved + 9);
            let r = decode(&new).unwrap();
            assert_eq!((r.kelvin(), r.strength(), r.saved, r.preview), (kelvin, v, w.saved + 9, false));
            // Poza znacznikiem czasu i temperaturą wszystko zostaje.
            assert!((0..WARM.len()).all(|i| new[i] == WARM[i] || (10..15).contains(&i) || i == w.at || i == w.at + 1));
        }
        // Ten sam wzór bajtów wewnątrz innego pola to nie temperatura, a nieznany rodzaj pola przekreśla wpis.
        let with_field = |field: &[u8]| {
            let mut b = WARM.to_vec();
            b[18] += field.len() as u8;
            b.splice(23..23, field.iter().copied());
            decode(&b)
        };
        assert_eq!(with_field(&[0x0a, 0xcf, 0x28, 0x80, 0x20, 0]).unwrap().kelvin(), 4910);
        assert!(with_field(&[0x02, 1]).is_some(), "włączony harmonogram");
        assert!(with_field(&[0x09, 1, 0x41]).is_none());
        for n in 0..WARM.len() {
            assert!(decode(&WARM[..n]).is_none(), "ucięty na {n}");
        }
        assert!(decode(&[WARM, &[0]].concat()).is_none());
    }

    #[test]
    fn podglad_swiatla_nocnego() {
        // Pole 80 (tryb ciemny razem ze światłem) stoi za podglądem, a Windows wymaga rosnących numerów.
        let mut dark = WARM.to_vec();
        dark[18] += 3;
        dark.splice(43..43, [0xc2, 80, 1]);
        for plain in [WARM, &dark] {
            let w = Warmth::decode(plain.to_vec()).unwrap();
            let on = w.with(4910, true, w.saved);
            assert_eq!(on[43..46], [0xc2, 0x46, 1]);
            assert_eq!((on.len(), on[18]), (plain.len() + 3, plain[18] + 3));
            let r = Warmth::decode(on.clone()).unwrap();
            assert!(r.preview && !w.preview);
            assert_eq!(r.with(r.kelvin(), true, r.saved), on, "podgląd się nie dubluje");
            assert_eq!(r.with(r.kelvin(), false, r.saved), plain, "zdjęty podgląd nie zostawia śladu");
        }
        assert_eq!((pace(1000, 1000), pace(1030, 1000)), (Duration::from_millis(200), Duration::from_millis(200)));
        assert_eq!(pace(1031, 1000), Duration::from_secs(1), "wyprzedzenie zegara już nie rośnie");
    }

    #[test]
    fn sila_domyslna_i_zla_kolejnosc() {
        // Bond pomija wartości domyślne: na komputerze z nieruszaną siłą pola temperatury we wpisie nie ma.
        let mut fresh = WARM.to_vec();
        fresh.drain(33..37);
        fresh[18] -= 4;
        let w = Warmth::decode(fresh.clone()).expect("suwak także przy domyślnej sile");
        assert_eq!((w.kelvin(), w.preview), (4000, false));
        let on = w.with(4910, true, w.saved);
        assert_eq!(on[..18], WARM[..18]);
        let r = Warmth::decode(on).unwrap();
        assert_eq!((r.kelvin(), r.preview, r.with(4910, false, r.saved)), (4910, true, WARM.to_vec()));
        // Podgląd bez temperatury, inny rodzaj pola 40 i pola nie po kolei.
        fresh.splice(39..39, [0xc2, 70, 1]);
        fresh[18] += 3;
        let r = Warmth::decode(fresh).unwrap();
        assert_eq!((r.kelvin(), r.preview, r.with(4910, false, r.saved)), (4000, true, WARM.to_vec()));
        let mut kind = WARM.to_vec();
        kind[33] = 0xd0; // int32
        assert!(Warmth::decode(kind).is_none());
        let mut order = WARM.to_vec();
        order.splice(33..33, [0xc2, 70, 1]);
        order[18] += 3;
        assert!(Warmth::decode(order).map(|w| w.with(3000, true, 1)).is_none());
    }

    /// Najsłabszy niebieski kanał, jaki światło nocne nakłada teraz na któryś z monitorów (1 = bez zmian). Ta funkcja mscms
    /// czyta dokładnie to, co ustawia InternalSetDeviceTemperature; zwykłe GetDeviceGammaRamp tego nie widzi.
    fn blue() -> f32 {
        type Ramp = unsafe extern "system" fn(HDC, *mut [[u16; 256]; 3]) -> BOOL;
        unsafe {
            let lib = LoadLibraryW(w!("mscms.dll")).unwrap();
            let get: Ramp = std::mem::transmute(GetProcAddress(lib, s!("InternalGetAppliedGammaRamp")).unwrap());
            attached().iter().map(|m| {
                let dc = CreateDCW(None, &HSTRING::from(gdi_name(m.hmon)), None, None);
                let mut ramp = [[0; 256]; 3];
                let ok = get(dc, &mut ramp);
                let _ = DeleteDC(dc);
                assert!(ok.as_bool());
                ramp[2][255] as f32 / 65535.0
            }).fold(1.0, f32::min)
        }
    }

    fn idle() -> Duration {
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
        unsafe {
            assert!(GetLastInputInfo(&mut i).as_bool());
            Duration::from_millis(GetTickCount().wrapping_sub(i.dwTime) as u64)
        }
    }

    /// Stare wartości ze świeżym znacznikiem czasu, bo z dawnym Windows by je pominął.
    struct Restore(Warmth, Night);

    impl Drop for Restore {
        fn drop(&mut self) {
            let (w, n) = (&self.0, self.1);
            let fresh = |now: Option<u64>| stamps(now.unwrap_or_default()).1;
            let _ = write_blob(NIGHT_SETTINGS, &w.with(w.kelvin(), false, fresh(Warmth::read().map(|x| x.saved))));
            let _ = write_blob(NIGHT, &Night { saved: fresh(Night::read().map(|x| x.saved)), ..n }.encode());
        }
    }

    #[test]
    #[ignore = "na kilka sekund zmienia barwy ekranu; czeka na minutę bez ruchu myszy i klawiatury"]
    fn swiatlo_nocne_na_zywo() {
        while idle() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_secs(1));
        }
        let old = Restore(Warmth::read().unwrap(), Night::read().unwrap());
        assert!(!old.1.on, "test zaczyna od wyłączonego światła");
        let after = |ms| {
            std::thread::sleep(Duration::from_millis(ms));
            assert!(idle() > Duration::from_secs(5), "ktoś wrócił do komputera");
            let (b, preview) = (blue(), Warmth::read().unwrap().preview);
            println!("niebieski {b:.2}, podgląd {preview}");
            (b, preview)
        };
        let clean = after(0).0;
        update(|s| s.warmth = Some(old.0.strength()));
        for v in [0.5, 0.6, 0.7] {
            set_level(Level::Night, v);
        }
        let (b, preview) = after(300);
        assert!(b < 0.5 && preview, "wyłączone światło: suwak pokazuje siłę");
        assert_eq!(after(900), (clean, false), "i wraca do zwykłych barw");
        write_blob(NIGHT_SETTINGS, &{ let w = Warmth::read().unwrap(); w.with(2000, true, stamps(w.saved).1) }).unwrap();
        assert!(after(300).0 < 0.2);
        end_preview();
        assert_eq!(after(300), (clean, false), "podgląd po awarii zdjęty przy starcie");
        set_night_light(true).unwrap();
        after(2300);
        set_level(Level::Night, 0.3);
        let weak = after(1000).0;
        set_level(Level::Night, 0.8);
        let (strong, preview) = after(1000);
        assert!(weak < clean && strong < weak && !preview, "włączone światło trzyma nową siłę");
        drop(old);
        assert_eq!(after(600), (clean, false), "stan sprzed testu");
    }

    #[test]
    fn monitor_ktory_udaje() {
        let writes = Cell::new(0);
        let write = |ok: bool| { let w = &writes; move || { w.set(w.get() + 1); ok } };
        assert_eq!(write_checked(100, 40, write(true), || Some(100)), Some(100), "potwierdza i nic nie robi");
        assert_eq!(writes.take(), 2);
        assert_eq!(write_checked(100, 40, write(true), || Some(40)), Some(40));
        let mut late = [Some(100), None, Some(100), Some(41)].into_iter();
        assert_eq!(write_checked(100, 40, write(true), || late.next().unwrap()), Some(41), "spóźniony i zaokrąglony");
        assert_eq!(write_checked(100, 40, write(true), || None), Some(40), "bez odczytu wierzymy zapisowi");
        assert_eq!(write_checked(100, 40, write(false), || Some(100)), None);
    }

    #[test]
    fn suwak_ruszony_przy_odczycie() {
        let s = |name: &str, level| Screen { name: name.into(), level };
        let levels = |v: Vec<Screen>| v.iter().map(|x| x.level).collect::<Vec<_>>();
        let old = [s("a", 0.3), s("b", 0.9)];
        assert_eq!(levels(keep_moved(vec![s("a", 0.7), s("b", 0.9)], &old, 1)), [0.3, 0.9]);
        assert_eq!(levels(keep_moved(vec![s("a", 0.7), s("b", 0.9)], &old, 0)), [0.7, 0.9], "nikt nie ruszał: liczy się odczyt");
        assert_eq!(levels(keep_moved(vec![s("c", 0.7)], &old, 1)), [0.7], "inny układ monitorów");
    }

    /// Tylko odczyt: niczego nie przełącza.
    #[test]
    fn odczyt_przelacznikow() {
        unsafe { CoIncrementMTAUsage().unwrap() };
        let mut s = State::default();
        s.read_switches();
        assert!(s.plans.iter().any(|p| p.id == s.active), "aktywny plan na liście");
        assert_eq!(s.on(Switch::Dark), Some(s.dark));
        s.set(Switch::Night, true);
        assert_eq!(s.on(Switch::Night), Some(true));
        assert!(!user().0.is_empty());
        for m in monitors() {
            assert!((0.0..=1.0).contains(&m.level()));
        }
    }
}
