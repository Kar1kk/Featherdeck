//! Powiadomienia Windows w prawym panelu: lista jak w Centrum powiadomień, kliknięcie robi to samo co na dymku.
//! Treść jest tylko w pamięci. Wszystkie odczyty czekają na inny proces, więc robi je wątek w tle.

use std::{
    collections::HashMap,
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, mpsc::*},
    time::Duration,
};
use windows::{
    Data::Xml::Dom::XmlDocument, UI::Notifications::Management::*, UI::Notifications::*, Win32::Foundation::*, Win32::Graphics::Gdi::*,
    Win32::System::Com::StructuredStorage::*, Win32::System::Com::*, Win32::System::Registry::*,
    Win32::UI::Notifications::INotificationActivationCallback, Win32::UI::Shell::PropertiesSystem::*, Win32::UI::Shell::*,
    Win32::UI::WindowsAndMessaging::*, core::*,
};

/// Lista się zmieniła.
pub const WM_NOTES: u32 = WM_APP + 27;
const IMAGE_PX: i32 = 72;

#[derive(Clone, Default)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Sekundy uniksowe.
    pub time: i64,
    /// Nazwa ikony programu dla `image`.
    pub icon: String,
    /// Obrazek z powiadomienia (awatar, okładka), też dla `image`.
    pub picture: Option<String>,
    aumid: String,
    /// Czy kliknięcie otwiera adres (inaczej: przekazuje argument programowi) i ten adres albo argument.
    launch: (bool, String),
}

/// BGRA (premultiplied) od góry.
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

#[derive(Default)]
struct Shared {
    notes: Vec<Note>,
    readable: bool,
    images: HashMap<String, Option<Arc<Image>>>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

fn shared<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    f(SHARED.lock().unwrap().get_or_insert_default())
}

/// Od najnowszych; drugi wynik mówi, czy Windows pozwala je czytać.
pub fn snapshot() -> (Vec<Note>, bool) {
    shared(|s| (s.notes.clone(), s.readable))
}

/// Przykładowe powiadomienia do pomiarów: (numer, tytuł). Prawdziwych nikt wtedy nie czyta.
#[cfg(test)]
pub fn set_for_tests(list: &[(u32, &str)]) {
    let note = |&(id, title): &(u32, &str)| Note { id, app: "Kalendarz".into(), title: title.into(), body: "Treść przykładowa w jednej linijce".into(), ..Default::default() };
    shared(|s| (s.notes, s.readable) = (list.iter().map(note).collect(), true));
}

pub fn image(name: &str) -> Option<Arc<Image>> {
    shared(|s| s.images.get(name).cloned().flatten())
}

// ------------------------------------------------------------------ nasłuch

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn RtlSubscribeWnfStateChangeNotification(
        sub: *mut *mut c_void, name: u64, stamp: u32, cb: unsafe extern "system" fn(u64, u32, *const c_void, *mut c_void, *const c_void, u32) -> i32,
        ctx: *mut c_void, type_id: *const c_void, group: u32, flags: u32,
    ) -> i32;
}

/// WNF_SHEL_NOTIFICATIONS (dodane i usunięte) i WNF_SHEL_TOAST_PUBLISHED. Zdarzenie z API działa tylko w programach z MSIX.
const SIGNALS: [u64; 2] = [0x0D83_063E_A3BC_1035, 0x0D83_063E_A3BD_0035];
static KICK: OnceLock<SyncSender<()>> = OnceLock::new();

unsafe extern "system" fn on_wnf(_: u64, _: u32, _: *const c_void, _: *mut c_void, _: *const c_void, _: u32) -> i32 {
    kick();
    0
}

/// Prośba o ponowny odczyt listy.
pub fn kick() {
    if let Some(k) = KICK.get() {
        let _ = k.try_send(());
    }
}

/// Wołać raz; `hwnd` dostaje WM_NOTES po każdej zmianie listy.
pub fn start(hwnd: HWND) {
    let hwnd = hwnd.0 as isize;
    let (tx, rx) = sync_channel(1); // jedno miejsce łączy serię sygnałów w jedno odświeżenie
    if KICK.set(tx).is_err() {
        return;
    }
    std::thread::spawn(move || {
        let mut sub = std::ptr::null_mut(); // subskrypcja żyje tak długo jak proces
        let live = SIGNALS.iter().all(|&s| unsafe {
            RtlSubscribeWnfStateChangeNotification(&mut sub, s, 0, on_wnf, std::ptr::null_mut(), std::ptr::null(), 0, 0) == 0
        });
        loop {
            refresh(hwnd);
            // WNF jest nieudokumentowane; gdyby Windows kiedyś odmówił, zostaje rzadkie sprawdzanie.
            if live { let _ = rx.recv(); } else { let _ = rx.recv_timeout(Duration::from_secs(5)); }
        }
    });
}

fn refresh(hwnd: isize) {
    let post = || unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_NOTES, WPARAM(0), LPARAM(0));
    };
    let status = UserNotificationListener::Current().and_then(|l| l.GetAccessStatus());
    let readable = status == Ok(UserNotificationListenerAccessStatus::Allowed);
    let Ok(notes) = list() else {
        // Przy zwykłym błędzie zostaje poprzednia lista; po odebraniu dostępu znika, żeby było widać dlaczego.
        if status.is_ok() {
            shared(|s| {
                s.readable = readable;
                if !readable {
                    s.notes.clear();
                }
            });
            post();
        }
        return;
    };
    let names: Vec<String> = notes.iter().flat_map(|n| [Some(n.icon.clone()), n.picture.clone()]).flatten().collect();
    let missing = shared(|s| {
        (s.notes, s.readable) = (notes, readable);
        s.images.retain(|k, _| names.contains(k));
        let mut missing: Vec<String> = names.into_iter().filter(|n| !s.images.contains_key(n)).collect();
        missing.sort();
        missing.dedup();
        missing
    });
    post();
    if missing.is_empty() {
        return;
    }
    for name in missing {
        let image = load_image(&name).ok().map(Arc::new);
        shared(|s| s.images.insert(name, image));
    }
    post();
}

// ------------------------------------------------------------------ odczyt

/// XPath zamiast chodzenia po drzewie: przejście po pustej XmlNodeList wywraca program (pusty IIterator).
fn xml(x: &XmlDocument, path: &str) -> Option<String> {
    Some(x.SelectSingleNode(&HSTRING::from(path)).ok()?.InnerText().ok()?.to_string())
}

fn reg(aumid: &str, name: PCWSTR) -> Option<String> {
    let sub = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{aumid}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| {
        let mut b = [0u16; 1024];
        let mut n = size_of_val(&b) as u32;
        unsafe { RegGetValueW(root, &sub, name, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
        Some(String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or_default()))
    })
}

/// „file:///C:/a%20b.png” albo „C:\a b.png” → ścieżka. Tylko dysk lokalny: ścieżka sieciowa z cudzego powiadomienia
/// kazałaby Windows logować się na obcy serwer.
fn local_path(src: String) -> Option<String> {
    let path = if src.starts_with("file:") {
        let (mut b, mut n) = ([0u16; 1024], 1024);
        unsafe { PathCreateFromUrlW(&HSTRING::from(src), PWSTR(b.as_mut_ptr()), &mut n, 0) }.ok()?;
        String::from_utf16_lossy(&b[..n as usize])
    } else {
        src.replace('/', "\\")
    };
    path.get(1..3).is_some_and(|s| s == ":\\").then_some(path)
}

fn list() -> Result<Vec<Note>> {
    let all = UserNotificationListener::Current()?.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    let history = ToastNotificationManager::History()?;
    let mut sent: HashMap<String, Vec<XmlDocument>> = HashMap::new();
    // Jedno zepsute powiadomienie nie może schować pozostałych.
    let mut out: Vec<Note> = all.into_iter().filter_map(|n| {
        let info = n.AppInfo().ok()?;
        let aumid = info.AppUserModelId().ok()?.to_string();
        let texts: Vec<String> = n
            .Notification()
            .and_then(|n| n.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?.GetTextElements())
            .map(|v| v.into_iter().filter_map(|t| Some(t.Text().ok()?.to_string())).collect())
            .unwrap_or_default();
        // Nasłuch nie podaje argumentów kliknięcia ani obrazków. Ma je historia programu, ale bez numeru, więc
        // dopasowanie jest po tytule i treści.
        let docs = sent.entry(aumid.clone()).or_insert_with(|| {
            let all = history.GetHistoryWithId(&HSTRING::from(&aumid));
            all.map(|v| v.into_iter().filter_map(|t| t.Content().ok()).collect()).unwrap_or_default()
        });
        let same = |x: &XmlDocument| {
            (0..2).all(|i| xml(x, &format!("(//binding/text)[{}]", i + 1)).unwrap_or_default() == texts.get(i).cloned().unwrap_or_default())
        };
        let doc = docs.iter().position(same).map(|i| docs.remove(i));
        let get = |path| doc.as_ref().and_then(|x| xml(x, path));
        Some(Note {
            id: n.Id().ok()?,
            app: info.DisplayInfo().and_then(|d| d.DisplayName()).map_or_else(|_| aumid.clone(), |s| s.to_string()),
            title: texts.first().cloned().unwrap_or_default(),
            body: texts.get(1..).unwrap_or_default().join("\n"),
            time: (n.CreationTime().ok()?.UniversalTime - 116_444_736_000_000_000) / 10_000_000,
            icon: reg(&aumid, w!("IconUri")).and_then(local_path).filter(|p| Path::new(p).exists()).unwrap_or_else(|| format!(r"shell:AppsFolder\{aumid}")),
            picture: get("//image[@placement='appLogoOverride']/@src").and_then(local_path),
            launch: (get("/toast/@activationType").as_deref() == Some("protocol"), get("/toast/@launch").unwrap_or_default()),
            aumid,
        })
    }).collect();
    out.sort_by_key(|n| std::cmp::Reverse((n.time, n.id)));
    Ok(out)
}

/// `name`: plik obrazka, program (.exe) albo `shell:AppsFolder\…`.
pub fn load_image(name: &str) -> Result<Image> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None)?;
        let app = name.starts_with("shell:") || name.ends_with(".exe");
        let bmp = item.GetImage(SIZE { cx: IMAGE_PX, cy: IMAGE_PX }, if app { SIIGBF_ICONONLY } else { SIIGBF_THUMBNAILONLY })?;
        let mut b = BITMAP::default();
        GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some((&raw mut b).cast()));
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: b.bmWidth, biHeight: -b.bmHeight, biPlanes: 1, biBitCount: 32, ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (b.bmWidth * b.bmHeight * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, bmp, 0, b.bmHeight as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(bmp.into());
        if lines == 0 {
            return Err(E_FAIL.into());
        }
        // Powłoka oddaje zwykłą przezroczystość (sprawdzone z plikami źródłowymi), a Direct2D chce przemnożonej.
        for p in pixels.chunks_exact_mut(4) {
            for i in 0..3 {
                p[i] = (p[i] as u16 * p[3] as u16 / 255) as u8;
            }
        }
        Ok(Image { w: b.bmWidth as u32, h: b.bmHeight as u32, pixels })
    }
}

// ------------------------------------------------------------------ usuwanie i otwieranie

/// Usuwa także z Centrum powiadomień Windows.
pub fn dismiss(ids: Vec<u32>) {
    shared(|s| s.notes.retain(|n| !ids.contains(&n.id))); // od razu, Windows potwierdzi za chwilę
    std::thread::spawn(move || {
        if let Ok(l) = UserNotificationListener::Current() {
            for id in ids {
                let _ = l.RemoveNotification(id);
            }
        }
        kick();
    });
}

/// To samo co kliknięcie dymka; powiadomienie znika z listy.
pub fn open(id: u32) {
    let Some(n) = shared(|s| s.notes.iter().find(|n| n.id == id).cloned()) else { return };
    std::thread::spawn(move || {
        match activate(&n) {
            Ok(()) => dismiss(vec![id]),
            Err(e) => crate::log(&format!("Otwieranie powiadomienia: {e}")),
        }
    });
}

fn activate(n: &Note) -> Result<()> {
    let run = |what: &str| unsafe {
        let r = ShellExecuteW(None, w!("open"), &HSTRING::from(what), None, None, SW_SHOWNORMAL);
        if r.0 as usize > 32 { Ok(()) } else { Err(Error::from_thread()) }
    };
    let (protocol, args) = &n.launch;
    if *protocol && is_link(args) {
        return run(args);
    }
    if !protocol && let Some(clsid) = activator(&n.aumid) {
        let done = (|| unsafe {
            let cb: INotificationActivationCallback = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)?;
            let _ = CoAllowSetForegroundWindow(&cb, None);
            cb.Activate(&HSTRING::from(&n.aumid), &HSTRING::from(args), &[])
        })();
        if done.is_ok() {
            return done;
        }
    }
    run(&format!(r"shell:AppsFolder\{}", n.aumid))
}

/// Tekst pochodzi od innego programu: do ShellExecute może trafić tylko adres, nigdy ścieżka do pliku.
fn is_link(s: &str) -> bool {
    s.split_once(':').is_some_and(|(s, _)| {
        s.len() > 1 && !s.eq_ignore_ascii_case("file") && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    })
}

/// Serwer COM programu, który odbiera kliknięcia: z rejestru albo – jak u większości programów – ze skrótu w menu Start.
/// Przegląd skrótów jest wolny, więc tylko po kliknięciu.
fn activator(aumid: &str) -> Option<GUID> {
    if let Some(s) = reg(aumid, w!("CustomActivator")) {
        return unsafe { CLSIDFromString(&HSTRING::from(s)) }.ok();
    }
    const APP: GUID = GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3); // PKEY_AppUserModel_*
    let programs = |v| Some(PathBuf::from(std::env::var_os(v)?).join(r"Microsoft\Windows\Start Menu\Programs"));
    let mut dirs: Vec<PathBuf> = ["APPDATA", "ProgramData"].into_iter().filter_map(programs).collect();
    while let Some(dir) = dirs.pop() {
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if f.is_dir() {
                dirs.push(f);
                continue;
            }
            if f.extension().is_none_or(|e| !e.eq_ignore_ascii_case("lnk")) {
                continue;
            }
            let found = || unsafe {
                let props: IPropertyStore = SHGetPropertyStoreFromParsingName(&HSTRING::from(f.as_path()), None, GPS_DEFAULT)?;
                if props.GetValue(&PROPERTYKEY { fmtid: APP, pid: 5 })?.to_string() != aumid {
                    return Err(Error::empty());
                }
                PropVariantToGUID(&props.GetValue(&PROPERTYKEY { fmtid: APP, pid: 26 })?)
            };
            // Skrót bez aktywatora daje same zera, a nie błąd.
            if let Ok(g) = found() {
                return Some(g).filter(|g| *g != GUID::zeroed());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cudze_dane() {
        assert_eq!(local_path("file:///C:/a%20b.png".into()).as_deref(), Some(r"C:\a b.png"));
        assert_eq!(local_path("C:/x/y.png".into()).as_deref(), Some(r"C:\x\y.png"));
        for bad in ["https://x/y.png", "ą", r"\\serwer\x.png", "file://serwer/x.png", "ms-appx:///a.png"] {
            assert_eq!(local_path(bad.into()), None, "{bad}");
        }
        assert!(is_link("ms-screenclip://x?y=1") && is_link("https://a"));
        for bad in [r"C:\Windows\System32\cmd.exe", "file:///C:/x.exe", r"\\srv\a:b", "cmd"] {
            assert!(!is_link(bad), "{bad}");
        }
    }

    /// Prawdziwa lista z tego komputera; wypisuje tylko liczby, bo treść jest prywatna.
    #[test]
    fn odczyt_listy() {
        unsafe { CoIncrementMTAUsage().unwrap() };
        let n = list().unwrap();
        assert!(n.windows(2).all(|w| w[0].time >= w[1].time), "od najnowszych");
        let images = n.iter().filter(|n| load_image(&n.icon).is_ok()).count();
        eprintln!("powiadomień: {}, z ikoną programu: {images}", n.len());
    }
}
