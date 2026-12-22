//! Dźwięk spoza domyślnego urządzenia: fizyczne wyjście za wirtualnym (SteelSeries Sonar) i programy, które mają teraz
//! sesje audio. Pytanie Sonara i przegląd sesji trwają, więc robią je wątki w tle, a okno bierze ostatni znany wynik.

use crate::{claude, http, notes, quick, taskbar};
use std::{
    cell::LazyCell,
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed}, mpsc::*},
    time::{Duration, Instant},
};
use windows::{
    Data::Json::*, Win32::Foundation::*, Win32::Media::Audio::*, Win32::Storage::Packaging::Appx::GetApplicationUserModelId,
    Win32::System::Com::*, Win32::System::Threading::*, Win32::UI::Shell::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

/// Znane jest już inne fizyczne wyjście: otwarte `system::Volume` trzeba wziąć od nowa.
pub const WM_OUTPUT: u32 = WM_APP + 28;

// ------------------------------------------------------------------ fizyczne wyjście

static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Ostatnia odpowiedź Sonara: wyjście wirtualne i fizyczne za nim. Zostaje, gdy GG właśnie się uruchamia ponownie.
static OUTPUT: Mutex<Option<(String, String)>> = Mutex::new(None);
static ASKED: Mutex<Option<(String, Instant)>> = Mutex::new(None);
const ASK_EVERY: Duration = Duration::from_secs(10);

/// `hwnd` dostaje WM_OUTPUT.
pub fn start(hwnd: HWND) {
    WINDOW.store(hwnd.0 as isize, Relaxed);
}

/// Identyfikator urządzenia, na które Sonar przekazuje dźwięk z `dev`. None, gdy `dev` nie jest wirtualne albo jeszcze
/// tego nie wiadomo; wtedy odpowiedź przyjdzie jako WM_OUTPUT.
pub fn real_output(dev: &IMMDevice) -> Option<String> {
    const INTERFACE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822), pid: 2 }; // PKEY_DeviceInterface_FriendlyName
    let id = unsafe {
        if !dev.OpenPropertyStore(STGM_READ).ok()?.GetValue(&INTERFACE).ok()?.to_string().contains("Sonar") {
            return None;
        }
        take(dev.GetId().ok()?)
    };
    let mut asked = ASKED.lock().unwrap();
    if asked.as_ref().is_none_or(|(a, t)| *a != id || t.elapsed() > ASK_EVERY) {
        *asked = Some((id.clone(), Instant::now()));
        let id = id.clone();
        std::thread::spawn(move || {
            let Some(real) = ask_sonar(&id) else { return }; // GG nie działa albo jeszcze wstaje; następna próba przy kolejnym pytaniu
            let new = Some((id, real));
            if std::mem::replace(&mut *OUTPUT.lock().unwrap(), new.clone()) != new {
                poke(WINDOW.load(Relaxed), WM_OUTPUT);
            }
        });
    }
    OUTPUT.lock().unwrap().as_ref().filter(|o| o.0 == id).map(|o| o.1.clone())
}

fn poke(hwnd: isize, msg: u32) {
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

/// Tekst zwrócony przez COM.
fn take(s: PWSTR) -> String {
    unsafe {
        let out = s.to_string().unwrap_or_default();
        CoTaskMemFree(Some(s.0.cast()));
        out
    }
}

/// Lokalne API SteelSeries GG, tylko odczyt. Porty zmieniają się przy każdym starcie GG, więc zawsze od początku.
fn ask_sonar(id: &str) -> Option<String> {
    let props = std::path::PathBuf::from(std::env::var_os("ProgramData")?).join(r"SteelSeries\GG\coreProps.json");
    let props = JsonObject::Parse(&HSTRING::from(std::fs::read_to_string(props).ok()?)).ok()?;
    let gg = props.GetNamedString(h!("ggEncryptedAddress")).ok()?.to_string();
    let mut o = JsonObject::Parse(&HSTRING::from(http::local(&gg, "/subApps", true).ok()?)).ok()?;
    for name in [h!("subApps"), h!("sonar"), h!("metadata")] {
        o = o.GetNamedObject(name).ok()?;
    }
    let web = o.GetNamedString(h!("webServerAddress")).ok()?.to_string();
    let get = |path| http::local(web.strip_prefix("http://")?, path, false).ok();
    let stream = get("/mode")?.contains("stream");
    redirected(id, &get("/AudioDevices")?, stream, &get(if stream { "/streamRedirections" } else { "/classicRedirections" })?)
}

/// Dokąd Sonar kieruje wirtualne wyjście `id`: w trybie zwykłym każde osobno, w trybie Streamer słychać „monitoring”.
fn redirected(id: &str, devices: &str, stream: bool, redirections: &str) -> Option<String> {
    let find = |json: &str, key: &HSTRING, value: &str| {
        let list = JsonArray::Parse(&HSTRING::from(json)).ok()?;
        (0..list.Size().ok()?).filter_map(|i| list.GetObjectAt(i).ok()).find(|o| o.GetNamedString(key).is_ok_and(|v| v == value))
    };
    let role = find(devices, h!("id"), id)?.GetNamedString(h!("role")).ok()?.to_string();
    let to = match role.as_str() {
        _ if stream => find(redirections, h!("streamRedirectionId"), "monitoring"),
        "chatRender" => find(redirections, h!("id"), "chat"),
        role => find(redirections, h!("id"), role),
    };
    let to = to?.GetNamedString(h!("deviceId")).ok()?.to_string();
    (!to.is_empty()).then_some(to)
}

// ------------------------------------------------------------------ programy

/// Program z sesją audio; wiele procesów, sesji i wyjść to nadal jeden wpis.
#[derive(Clone)]
pub struct App {
    /// Ten sam przez cały czas działania Featherdecka, więc suwak nie przeskoczy na inny program, gdy lista się zmieni.
    pub id: u32,
    /// Ścieżka .exe albo `shell:AppsFolder\…` dla programów ze Sklepu.
    pub key: String,
    pub name: String,
    pub icon: Option<Arc<notes::Image>>,
    pub v: f32,
    pub muted: bool,
}

enum Job {
    Read(isize),
    Set(u32, f32),
    Mute(u32, bool),
}

/// Zmiany czekające na wykonanie: odczyt w tym czasie cofnąłby suwak na chwilę na ekranie.
static PENDING: AtomicUsize = AtomicUsize::new(0);

fn worker() -> &'static Sender<Job> {
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    JOBS.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut mixer = Mixer::default();
            for job in rx {
                match job {
                    Job::Read(hwnd) => {
                        let apps = mixer.read();
                        quick::update(|s| {
                            if PENDING.load(Relaxed) == 0 {
                                s.apps = in_order(apps, &s.apps);
                            }
                        });
                        poke(hwnd, quick::WM_QUICK);
                    }
                    Job::Set(id, v) => mixer.each(id, |s| unsafe {
                        let _ = s.SetMasterVolume(v, std::ptr::null());
                        let _ = s.SetMute(false, std::ptr::null()); // jak główny suwak
                    }),
                    Job::Mute(id, on) => mixer.each(id, |s| unsafe {
                        let _ = s.SetMute(on, std::ptr::null());
                    }),
                }
            }
        });
        tx
    })
}

/// Świeża lista programów w `quick::State`; `hwnd` dostanie WM_QUICK.
pub fn read(hwnd: HWND) {
    let _ = worker().send(Job::Read(hwnd.0 as isize));
}

/// Zmienia stan od razu, a sesje w tle. Program, który już się zamknął, jest pomijany.
fn change(id: u32, f: impl FnOnce(&mut App) -> Job) {
    let job = quick::update(|s| {
        let job = s.apps.iter_mut().find(|a| a.id == id).map(f)?;
        PENDING.fetch_add(1, Relaxed); // pod blokadą stanu, żeby trwający odczyt już tego nie nadpisał
        Some(job)
    });
    if let Some(j) = job {
        let _ = worker().send(j);
    }
}

pub fn set(id: u32, v: f32) {
    change(id, |a| {
        (a.v, a.muted) = (v, false);
        Job::Set(id, v)
    });
}

pub fn toggle_mute(id: u32) {
    change(id, |a| {
        a.muted = !a.muted;
        Job::Mute(id, a.muted)
    });
}

struct Session {
    pid: u32,
    volume: ISimpleAudioVolume,
    active: bool,
}

#[derive(Default)]
struct Mixer {
    /// Programy spotkane do tej pory; numer w tej liście to `App::id`.
    known: Vec<App>,
    open: Vec<(u32, ISimpleAudioVolume)>,
}

impl Mixer {
    fn each(&self, id: u32, f: impl Fn(&ISimpleAudioVolume)) {
        self.open.iter().filter(|s| s.0 == id).for_each(|s| f(&s.1));
        PENDING.fetch_sub(1, Relaxed);
    }

    /// Najpierw grające, potem według nazwy.
    fn read(&mut self) -> Vec<App> {
        let procs = LazyCell::new(claude::processes); // cała migawka procesów, a zwykle niepotrzebna
        self.open.clear();
        let mut found: HashMap<u32, (bool, bool, f32)> = HashMap::new();
        for s in sessions().unwrap_or_default() {
            let Some(key) = app_key(s.pid, &procs) else { continue };
            // Minecraft to dla Windows „Zulu Platform x64 Architecture”: programy w Javie nazywa dopiero ich okno.
            let title = [r"\java.exe", r"\javaw.exe"].iter().any(|j| key.ends_with(j)).then(|| taskbar::title_of(s.pid)).flatten();
            let id = self.id(key);
            if let Some(t) = title {
                self.known[id as usize].name = t;
            }
            let (v, muted) = unsafe { (s.volume.GetMasterVolume().unwrap_or(1.0), s.volume.GetMute().is_ok_and(|m| m.as_bool())) };
            let now = (s.active, !muted, v);
            let best = found.entry(id).or_insert(now);
            *best = louder(*best, now);
            self.open.push((id, s.volume));
        }
        let mut out: Vec<(bool, App)> = found.into_iter().map(|(id, (active, on, v))| (active, App { v, muted: !on, ..self.known[id as usize].clone() })).collect();
        out.sort_by_cached_key(|(active, a)| (!active, a.name.to_lowercase(), a.id));
        out.into_iter().map(|x| x.1).collect()
    }

    fn id(&mut self, key: String) -> u32 {
        if let Some(a) = self.known.iter().find(|a| a.key == key) {
            return a.id;
        }
        let id = self.known.len() as u32;
        self.known.push(App { id, name: name_of(&key), icon: notes::load_image(&key).ok().map(Arc::new), v: 0.0, muted: false, key });
        id
    }
}

/// Sesje jednego programu mogą się różnić; suwak pokazuje tę, którą najbardziej słychać: (gra, niewyciszona, poziom).
fn louder(a: (bool, bool, f32), b: (bool, bool, f32)) -> (bool, bool, f32) {
    if b > a { b } else { a }
}

/// Ikony nie zmieniają miejsc przy otwartym panelu: znane zostają po kolei, nowe dochodzą na końcu.
fn in_order(mut new: Vec<App>, old: &[App]) -> Vec<App> {
    new.sort_by_key(|a| old.iter().position(|o| o.id == a.id).unwrap_or(usize::MAX));
    new
}

/// Sesje na wszystkich czynnych wyjściach, bez dźwięków systemowych i zakończonych.
fn sessions() -> Result<Vec<Session>> {
    let mut out = Vec::new();
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let devices = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devices.GetCount()? {
            // Urządzenie odłączone w trakcie nie może schować programów z pozostałych.
            let list = || devices.Item(i)?.Activate::<IAudioSessionManager2>(CLSCTX_INPROC_SERVER, None)?.GetSessionEnumerator();
            let Ok(list) = list() else { continue };
            for j in 0..list.GetCount().unwrap_or(0) {
                let one = || -> Result<Option<Session>> {
                    let s: IAudioSessionControl2 = list.GetSession(j)?.cast()?;
                    let state = s.GetState()?;
                    if s.IsSystemSoundsSession() == S_OK || state == AudioSessionStateExpired {
                        return Ok(None);
                    }
                    Ok(Some(Session { pid: s.GetProcessId()?, volume: s.cast()?, active: state == AudioSessionStateActive }))
                };
                out.extend(one().ok().flatten());
            }
        }
    }
    Ok(out)
}

/// Do którego programu należy proces; None dla części systemu i samego SteelSeries.
fn app_key(pid: u32, procs: &HashMap<u32, (u32, String)>) -> Option<String> {
    app_of(pid, |p| taskbar::exe_of(p).or_else(|| Some(procs.get(&p)?.1.clone())), |p| Some(procs.get(&p)?.0), aumid)
}

fn app_of(pid: u32, exe: impl Fn(u32) -> Option<String>, parent: impl Fn(u32) -> Option<u32>, aumid: impl Fn(u32) -> Option<String>) -> Option<String> {
    let mut at = pid;
    // Okna WebView2 grają z procesów Edge'a (a Steama ze steamwebhelper), a programem jest ten, kto je uruchomił. Limit, bo numery procesów się powtarzają.
    for _ in 0..8 {
        let Some(path) = exe(at) else { break };
        if path.contains(r"\windows\systemapps\") || path.ends_with("audiodg.exe") || path.contains("steelseries") {
            return None;
        }
        if let Some(a) = aumid(at) {
            return Some(format!(r"shell:AppsFolder\{a}"));
        }
        if !path.ends_with("msedgewebview2.exe") && !path.ends_with("steamwebhelper.exe") {
            return Some(path);
        }
        let Some(p) = parent(at) else { break };
        at = p;
    }
    exe(pid)
}

/// Identyfikator programu ze Sklepu; zwykłe programy go nie mają.
fn aumid(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        let ok = GetApplicationUserModelId(p, &mut n, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(p);
        (ok == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]))
    }
}

/// Opis z pliku programu („Microsoft Edge”) albo nazwa z menu Start; bez nich nazwa pliku.
fn name_of(key: &str) -> String {
    const ITEM_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac), pid: 10 }; // PKEY_ItemNameDisplay
    const DESCRIPTION: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x0cef7d53_fa64_11d1_a203_0000f81fedee), pid: 3 }; // PKEY_FileDescription
    let what = if key.starts_with("shell:") { ITEM_NAME } else { DESCRIPTION };
    let name = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(key), None).and_then(|i| i.GetString(&what)) }.map(take);
    name.ok().map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
        .unwrap_or_else(|| std::path::Path::new(key).file_stem().map_or_else(|| key.into(), |s| s.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wyjscie_za_sonarem() {
        let devices = r#"[{"id":"v-game","role":"game"},{"id":"v-chat","role":"chatRender"},{"id":"v-aux","role":"aux"},{"id":"glosniki","role":"none"}]"#;
        let classic = r#"[{"id":"aux","deviceId":""},{"id":"chat","deviceId":"b"},{"id":"game","deviceId":"a"}]"#;
        let stream = r#"[{"streamRedirectionId":"streaming","deviceId":"x"},{"streamRedirectionId":"monitoring","deviceId":"m"}]"#;
        let real = |id| redirected(id, devices, false, classic);
        assert_eq!((real("v-game").as_deref(), real("v-chat").as_deref()), (Some("a"), Some("b")));
        assert_eq!((real("v-aux"), real("glosniki"), real("nieznane")), (None, None, None));
        assert_eq!(redirected("v-game", devices, true, stream).as_deref(), Some("m"));
        assert_eq!(redirected("v-game", "", false, "{}"), None, "zepsuta odpowiedź");
    }

    #[test]
    fn program_z_procesu() {
        let exe = |p| Some(match p {
            1 => r"c:\p\discord.exe",
            2 | 3 | 7 => r"c:\e\msedgewebview2.exe",
            4 => r"c:\p\czat.exe",
            5 => r"c:\windows\systemapps\x\textinputhost.exe",
            6 => r"c:\program files\steelseries\gg\sonar.exe",
            8 => r"c:\program files\windowsapps\y\y.exe",
            9 => r"c:\steam\steam.exe",
            10 => r"c:\steam\bin\cef\cef.win64\steamwebhelper.exe",
            _ => return None,
        }.to_string());
        let parent = |p| match p { 2 => Some(3), 3 => Some(4), 7 => Some(99), 10 => Some(9), _ => None };
        let key = |p| app_of(p, exe, parent, |p| (p == 8).then(|| "Y!App".into()));
        assert_eq!(key(1).as_deref(), Some(r"c:\p\discord.exe"));
        assert_eq!(key(2).as_deref(), Some(r"c:\p\czat.exe"), "WebView2 należy do swojego programu");
        assert_eq!(key(7).as_deref(), Some(r"c:\e\msedgewebview2.exe"), "rodzic już nie działa");
        assert_eq!(key(8).as_deref(), Some(r"shell:AppsFolder\Y!App"));
        assert_eq!(key(10), key(9), "Steam to jedna ikona");
        assert_eq!((key(5), key(6), key(99)), (None, None, None));
    }

    #[test]
    fn kolejnosc_i_poziom() {
        let app = |id| App { id, key: String::new(), name: String::new(), icon: None, v: 0.0, muted: false };
        let ids = in_order(vec![app(3), app(1), app(2)], &[app(2), app(9), app(1)]).iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(ids, [2, 1, 3], "znane na swoich miejscach, nowe na końcu");
        assert_eq!(louder((false, true, 1.0), (true, true, 0.3)), (true, true, 0.3), "liczy się sesja, która gra");
        assert_eq!(louder((true, false, 1.0), (true, true, 0.3)), (true, true, 0.3), "wyciszonej nie słychać");
    }

    /// Proces potomny dla `na_zywo`: cicha sesja na wyjściu domyślnym i na fizycznym za nim, aż do zabicia.
    #[test]
    #[ignore = "uruchamia go na_zywo"]
    fn cicha_sesja() {
        unsafe {
            CoIncrementMTAUsage().unwrap();
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).unwrap();
            let default = e.GetDefaultAudioEndpoint(eRender, eMultimedia).unwrap();
            let real = ask_sonar(&take(default.GetId().unwrap())).map(|id| e.GetDevice(&HSTRING::from(id)).unwrap());
            let _clients: Vec<IAudioClient> = [Some(default), real].into_iter().flatten().map(|d| {
                let c: IAudioClient = d.Activate(CLSCTX_INPROC_SERVER, None).unwrap();
                let f = c.GetMixFormat().unwrap();
                c.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, f, None).unwrap();
                CoTaskMemFree(Some(f.cast()));
                c.Start().unwrap();
                c
            }).collect();
            std::thread::sleep(Duration::from_secs(20));
        }
    }

    /// Prawdziwe urządzenia i sesje. Zmienia tylko cichą sesję własnego procesu potomnego.
    #[test]
    #[ignore = "dźwięk na żywo"]
    fn na_zywo() {
        use crate::system::Volume;
        unsafe {
            CoIncrementMTAUsage().unwrap();
            let timed = |what: &str, f: &mut dyn FnMut()| {
                let t = Instant::now();
                f();
                eprintln!("{what}: {:.1} ms", t.elapsed().as_secs_f32() * 1000.0);
            };
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).unwrap();
            let default = e.GetDefaultAudioEndpoint(eRender, eMultimedia).unwrap();
            timed("Volume::open bez odpowiedzi", &mut || drop(Volume::open()));
            let id = take(default.GetId().unwrap());
            timed("pytanie Sonara", &mut || eprintln!("domyślne {id} -> {:?}", ask_sonar(&id)));
            std::thread::sleep(Duration::from_millis(500));
            timed("Volume::open", &mut || eprintln!("głośność {:?}", Volume::open().unwrap().get()));
            timed("mikrofon", &mut || drop(Volume::microphone()));

            let mut mixer = Mixer::default();
            let own = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
            assert!(mixer.read().iter().all(|a| a.key != own));
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["sound::tests::cicha_sesja", "--exact", "--ignored"]).stdout(std::process::Stdio::null()).spawn().unwrap();
            std::thread::sleep(Duration::from_secs(1));
            let mut first = Vec::new();
            timed("kolejny odczyt", &mut || first = mixer.read());
            let me = first.iter().find(|a| a.key == own).expect("własna sesja").id;
            assert_eq!(mixer.open.iter().filter(|s| s.0 == me).count(), 1 + usize::from(real_output(&default).is_some()), "sesja na każdym wyjściu");
            assert_eq!(first.iter().filter(|a| a.key == own).count(), 1, "jeden program, jedna ikona");
            for a in &first {
                eprintln!("  {} | {} | ikona {} | {:.2} {}", a.name, a.key.replace(&std::env::var("USERNAME").unwrap().to_lowercase(), "…"), a.icon.is_some(), a.v, a.muted);
            }

            PENDING.store(2, Relaxed);
            timed("ustawienie", &mut || mixer.each(me, |s| s.SetMasterVolume(0.4, std::ptr::null()).unwrap()));
            mixer.each(me, |s| s.SetMute(true, std::ptr::null()).unwrap());
            let after = mixer.read();
            for a in &after {
                let was = first.iter().find(|b| b.id == a.id);
                if a.id == me {
                    assert!((a.v - 0.4).abs() < 0.001 && a.muted);
                } else if let Some(b) = was {
                    assert_eq!((a.v, a.muted), (b.v, b.muted), "cudza sesja {} bez zmian", a.name);
                }
            }
            PENDING.store(2, Relaxed);
            mixer.each(me, |s| s.SetMasterVolume(1.0, std::ptr::null()).unwrap()); // Windows zapamiętuje głośność programu
            mixer.each(me, |s| s.SetMute(false, std::ptr::null()).unwrap());

            assert!(claude::processes().into_keys().any(|p| taskbar::title_of(p).is_some()), "tytuł któregoś z otwartych okien");
            assert_eq!(taskbar::title_of(std::process::id()), None, "test nie ma okna");

            // Program się zamknął, a suwak jest jeszcze trzymany.
            child.kill().unwrap();
            child.wait().unwrap();
            std::thread::sleep(Duration::from_millis(300));
            PENDING.store(1, Relaxed);
            mixer.each(me, |s| eprintln!("zmiana po zamknięciu: {:?}", s.SetMasterVolume(1.0, std::ptr::null())));
            assert!(mixer.read().iter().all(|a| a.id != me), "zamknięty znika z listy");

            // Fizyczne wyjście odłączone: suwak wraca do domyślnego.
            let plain: Endpoints::IAudioEndpointVolume = default.Activate(CLSCTX_INPROC_SERVER, None).unwrap();
            let gone = e.EnumAudioEndpoints(eRender, DEVICE_STATE(DEVICE_STATE_DISABLED.0 | DEVICE_STATE_NOTPRESENT.0 | DEVICE_STATE_UNPLUGGED.0)).unwrap();
            if gone.GetCount().unwrap() > 0 && real_output(&default).is_some() {
                *OUTPUT.lock().unwrap() = Some((id, take(gone.Item(0).unwrap().GetId().unwrap())));
                assert_eq!(Volume::open().unwrap().get().0, plain.GetMasterVolumeLevelScalar().unwrap());
            }
            eprintln!("nieczynnych wyjść: {}", gone.GetCount().unwrap());
        }
    }
}
