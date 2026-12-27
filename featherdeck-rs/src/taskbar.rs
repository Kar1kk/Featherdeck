//! Pasek zadań Windows: tryb z ustawień, chowanie (z przywróceniem po awarii) i lista aplikacji
//! (przypięte skróty + otwarte okna pogrupowane po pliku exe) dla doku lub górnego paska wyspy.

use std::{collections::{HashMap, HashSet}, path::PathBuf, time::SystemTime};
use windows::{
    Data::Json::JsonObject, Win32::Foundation::*, Win32::Graphics::Dwm::*, Win32::Storage::FileSystem::*, Win32::System::Com::*,
    Win32::System::Threading::*, Win32::UI::Shell::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Pasek Windows zostaje, wyspa nic nie zmienia.
    Windows,
    /// Pasek ukryty: aplikacje w doku na dole, zasobnik w prawym górnym rogu.
    Dock,
    /// Pasek ukryty: aplikacje w lewym górnym rogu, zasobnik w prawym.
    Top,
}

/// Krawędź ekranu, przy której stoi dok albo czeka schowany panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Floating,
    /// Przyklejony do krawędzi ekranu.
    Attached,
    /// Każdy program w doku i każda grupa na górze na osobnym tle.
    Islands,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Small,
    Medium,
    Large,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Desktops {
    Dots,
    Numbers,
    None,
}

/// Miejsce doku na jego krawędzi: od lewej albo od góry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Start,
    Middle,
    End,
}

/// Znak uruchomionej aplikacji.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Line,
    Dot,
    Highlight,
}

/// Co widać na górze ekranu, dopóki nie dotknie jej kursor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rest {
    /// Cienka kreska, która przepuszcza kliknięcia.
    Line,
    Hide,
    Show,
}

/// Sekcja `Layout` z ustawień. Pola wyłączone razem z całym górnym rogiem (`TopCorners`) są tu po prostu wyłączone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Options {
    pub mode: Mode,
    pub side: Side,
    pub shape: Shape,
    pub size: Size,
    pub auto_hide: bool,
    pub chat: bool,
    pub desktops: Desktops,
    pub tray: bool,
    pub status: bool,
    pub only_running: bool,
    pub mark: Mark,
    /// Zasobnik i wskaźniki na końcu doku, a nie w prawym górnym rogu.
    pub in_dock: bool,
    pub align: Align,
    /// Dodatkowy odstęp między programami (DIP).
    pub spacing: u8,
    /// Krycie tła pasków i doku w %.
    pub back: u8,
    /// Wyspa, lewy i prawy górny róg w spoczynku; działa w każdym trybie.
    pub rest: [Rest; 3],
}

impl Options {
    pub fn read() -> Self {
        Self::parse(crate::settings().and_then(|o| o.GetNamedObject(h!("Layout")).ok()).as_ref())
    }

    /// Brak klucza, zła wartość albo zły typ = domyślna.
    pub fn parse(o: Option<&JsonObject>) -> Self {
        let text = |k: &HSTRING| o.and_then(|o| o.GetNamedString(k).ok()).unwrap_or_default().to_string();
        let flag = |k: &HSTRING, or: bool| o.and_then(|o| o.GetNamedBoolean(k).ok()).unwrap_or(or);
        let number = |k: &HSTRING, or: f64, max: f64| o.and_then(|o| o.GetNamedNumber(k).ok()).unwrap_or(or).clamp(0.0, max) as u8;
        let mode = match text(h!("Taskbar")).as_str() { "dock" => Mode::Dock, "top" => Mode::Top, _ => Mode::Windows };
        // Na górnym pasku rogi są zawsze, bo w lewym stoją programy.
        let corners = if mode == Mode::Dock { text(h!("TopCorners")) } else { String::new() };
        let (left, right) = (!matches!(corners.as_str(), "right" | "none"), !matches!(corners.as_str(), "left" | "none"));
        let in_dock = mode == Mode::Dock && flag(h!("TrayInDock"), false);
        Self {
            mode,
            side: match text(h!("DockSide")).as_str() { "left" => Side::Left, "right" => Side::Right, _ => Side::Bottom },
            shape: match text(h!("Shape")).as_str() { "attached" => Shape::Attached, "islands" => Shape::Islands, _ => Shape::Floating },
            size: match text(h!("DockSize")).as_str() { "small" => Size::Small, "large" => Size::Large, _ => Size::Medium },
            auto_hide: flag(h!("DockAutoHide"), true),
            chat: left && flag(h!("ShowChat"), true),
            desktops: match text(h!("Desktops")).as_str() { _ if !left => Desktops::None, "numbers" => Desktops::Numbers, "none" => Desktops::None, _ => Desktops::Dots },
            tray: (right || in_dock) && flag(h!("ShowTray"), true),
            status: (right || in_dock) && flag(h!("ShowStatus"), true),
            only_running: flag(h!("OnlyRunning"), false),
            mark: match text(h!("RunningMark")).as_str() { "dot" => Mark::Dot, "highlight" => Mark::Highlight, _ => Mark::Line },
            in_dock,
            align: match text(h!("DockAlign")).as_str() { "start" => Align::Start, "end" => Align::End, _ => Align::Middle },
            spacing: number(h!("IconSpacing"), 0.0, 24.0),
            back: number(h!("BarOpacity"), 100.0, 100.0),
            rest: [(text(h!("IslandRest")), Rest::Line), (text(h!("LeftRest")), Rest::Hide), (text(h!("RightRest")), Rest::Hide)]
                .map(|(v, or)| match v.as_str() { "line" => Rest::Line, "hide" => Rest::Hide, "show" => Rest::Show, _ => or }),
        }
    }
}

pub fn mode() -> Mode {
    Options::read().mode
}

// ------------------------------------------------------------------ chowanie paska

/// Znacznik ukrycia z dawnym stanem paska: jeśli wyspa padnie, następne uruchomienie przywróci pasek.
fn mark() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Featherdeck\pasek-ukryty.txt"))
}

/// Okna paska na wszystkich monitorach (główny i dodatkowe), bez naszego zastępczego zasobnika.
fn taskbars() -> Vec<HWND> {
    let mut out = Vec::new();
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut after = None;
        while let Ok(h) = unsafe { FindWindowExW(None, after, class, None) } {
            if !crate::tray::is_ours(h) {
                out.push(h);
            }
            after = Some(h);
        }
    }
    out
}

fn appbar_state(set: Option<u32>) -> u32 {
    let Some(&tray) = taskbars().first() else { return 0 };
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: tray, ..Default::default() };
    unsafe {
        match set {
            Some(s) => {
                d.lParam = LPARAM(s as isize);
                SHAppBarMessage(ABM_SETSTATE, &mut d) as u32
            }
            None => SHAppBarMessage(ABM_GETSTATE, &mut d) as u32,
        }
    }
}

/// Autoukrywanie zwalnia miejsce na ekranie, a ukrycie okna nie pozwala paskowi wysunąć się przy krawędzi.
pub fn hide() {
    let Some(mark) = mark() else { return };
    if !mark.exists() {
        if let Err(e) = std::fs::write(&mark, appbar_state(None).to_string()) {
            // Bez znacznika `restore` nie oddałby paska.
            return crate::log(&format!("Pasek Windows zostaje, bo nie da się zapisać jego stanu: {e}"));
        }
    }
    appbar_state(Some(ABS_AUTOHIDE));
    for h in taskbars() {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

/// Pasek jest widoczny tylko przy otwartym Starcie albo wyszukiwaniu. Ukrytego okna Windows sam nie wysunie,
/// a pokazanego sam nie schowa: wysuwałoby się potem przy krawędzi. Zwraca, czy właśnie go schowało.
pub fn only_with_start() -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let bars = taskbars();
        if !is_cloaked(front) && window_exe(front).is_some_and(|exe| is_start(&exe)) {
            for h in bars {
                let _ = ShowWindowAsync(h, SW_SHOWNA);
            }
            return false;
        }
        // Pasek z fokusem jest właśnie klikany; schowa go następna zmiana okna.
        if !bars.iter().any(|&h| IsWindowVisible(h).as_bool()) || bars.contains(&front) {
            return false;
        }
    }
    hide();
    true
}

/// Start albo wyszukiwanie Windows.
fn is_start(exe: &str) -> bool {
    ["\\startmenuexperiencehost.exe", "\\searchhost.exe"].iter().any(|n| exe.ends_with(n))
}

/// Przywraca pasek, jeśli wyspa go ukryła (także w poprzednim, przerwanym uruchomieniu).
pub fn restore() {
    let Some(mark) = mark() else { return };
    let Ok(prev) = std::fs::read_to_string(&mark) else { return };
    appbar_state(Some(prev.trim().parse().unwrap_or(ABS_ALWAYSONTOP)));
    for h in taskbars() {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNA);
        }
    }
    let _ = std::fs::remove_file(mark);
}

// ------------------------------------------------------------------ aplikacje

#[derive(Clone)]
pub struct App {
    /// Ścieżka exe małymi literami – po niej łączą się skrót i okna.
    pub key: String,
    pub link: Option<PathBuf>,
    /// Okna w kolejności z-order (pierwsze = ostatnio używane).
    pub windows: Vec<HWND>,
    pub active: bool,
}

#[derive(Default)]
pub struct Apps {
    pub list: Vec<App>,
    /// Kolejność nieprzypiętych w kolejności pojawienia się, żeby ikony nie skakały przy zmianie fokusu.
    order: Vec<String>,
    /// Ikona i data pliku, z którego pochodzi.
    icons: HashMap<String, (Option<SystemTime>, HICON)>,
    /// Zastąpione ikony. Zwalniane dopiero z resztą, bo dok rozpoznaje obrazki po uchwycie, a Windows mógłby dać go nowej ikonie.
    old_icons: Vec<HICON>,
    /// Data skrótu i program, na który wskazuje.
    targets: HashMap<PathBuf, (Option<SystemTime>, String)>,
}

fn pinned_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"))
}

/// Cel skrótu (pusty dla skrótów do aplikacji ze Sklepu).
fn link_target(link: &std::path::Path) -> String {
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return String::new() };
        let Ok(pf) = sl.cast::<IPersistFile>() else { return String::new() };
        if pf.Load(&HSTRING::from(link.as_os_str()), STGM_READ).is_err() {
            return String::new();
        }
        let mut buf = [0u16; 260];
        let _ = sl.GetPath(&mut buf, std::ptr::null_mut(), 0);
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&buf[..n]).to_lowercase()
    }
}

fn changed(file: &str) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

thread_local! {
    /// Programy, których plik się zmienił: powłoka do końca naszego procesu oddaje ich starą ikonę, więc lista przeżywa też zmianę trybu paska.
    static REPLACED: std::cell::RefCell<HashSet<String>> = std::cell::RefCell::default();
}

/// `direct`: prosto z pliku, z pominięciem pamięci ikon powłoki.
fn load_icon(src: &str, px: i32, direct: bool) -> HICON {
    unsafe {
        let (mut path, mut big) = ([0u16; 260], [HICON::default()]);
        let usual = GetSystemMetrics(SM_CXICON);
        let px = px.max(usual);
        if (direct || px > usual) && src.encode_utf16().count() < path.len() {
            path.iter_mut().zip(src.encode_utf16()).for_each(|(to, c)| *to = c);
            PrivateExtractIconsW(&path, 0, px, px, Some(&mut big), None, 0);
            if !big[0].is_invalid() {
                return big[0];
            }
        }
        let mut fi = SHFILEINFOW::default();
        SHGetFileInfoW(&HSTRING::from(src), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut fi), size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        fi.hIcon
    }
}

/// Pełna ścieżka małymi literami; None dla procesów chronionych i zakończonych.
pub fn exe_of(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]).to_lowercase())
    }
}

/// Exe w podfolderze katalogu launchera ze skrótu (Discord\Update.exe → Discord\app-1.0\Discord.exe).
/// Poza katalogiem Windows, gdzie wspólny folder nic nie znaczy.
fn launched_by(target: &str, exe: &str) -> bool {
    if target == exe || target.ends_with(".lnk") || !target.ends_with(".exe") {
        return false;
    }
    let windir = std::env::var("WINDIR").unwrap_or_default().to_lowercase();
    let Some(dir) = std::path::Path::new(target).parent().map(|d| d.to_string_lossy().into_owned()) else { return false };
    // Najwyżej jeden poziom niżej: gry Steama (steamapps\common\…) nie są oknami Steama.
    let deeper = exe.strip_prefix(&format!("{dir}\\")).is_some_and(|rest| rest.matches('\\').count() <= 1);
    deeper && !(!windir.is_empty() && dir.starts_with(&windir))
}

/// Okno, które Windows pokazałby na pasku zadań.
unsafe fn is_task_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        if ex & WS_EX_TOOLWINDOW.0 != 0 || (!owner.is_invalid() && ex & WS_EX_APPWINDOW.0 == 0) {
            return false;
        }
        !is_cloaked(h)
    }
}

/// Okno, którego Windows nie pokazuje, choć liczy się jako widoczne: zamknięte menu Start, inny pulpit wirtualny.
pub fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4) };
    cloaked != 0
}

/// Pierwsze z wierzchu niezminimalizowane okno z paska zadań.
pub fn front() -> Option<HWND> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let hit = unsafe { is_task_window(h) && !IsIconic(h).as_bool() };
        if hit {
            unsafe { *(lp.0 as *mut Option<HWND>) = Some(h) };
        }
        (!hit).into()
    }
    let mut found = None;
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    found
}

/// Exe okna; dla aplikacji ze Sklepu (ApplicationFrameHost) exe okna potomnego z treścią.
pub unsafe fn window_exe(h: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let exe = exe_of(pid)?;
        if !exe.ends_with("applicationframehost.exe") {
            return Some(exe);
        }
        let mut found = (pid, None::<String>);
        unsafe extern "system" fn child(c: HWND, lp: LPARAM) -> BOOL {
            let found = unsafe { &mut *(lp.0 as *mut (u32, Option<String>)) };
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(c, Some(&mut pid)) };
            if pid != found.0 {
                found.1 = exe_of(pid);
                return false.into();
            }
            true.into()
        }
        let _ = EnumChildWindows(Some(h), Some(child), LPARAM(&mut found as *mut _ as isize));
        Some(found.1.unwrap_or(exe))
    }
}

/// Tytuł okna procesu; None, gdy nie ma go teraz na pasku zadań.
pub fn title_of(pid: u32) -> Option<String> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let found = unsafe { &mut *(lp.0 as *mut (u32, Option<String>)) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid == found.0 && unsafe { is_task_window(h) } {
            found.1 = Some(unsafe { crate::window_text(h) });
        }
        found.1.is_none().into()
    }
    let mut found = (pid, None::<String>);
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    found.1.filter(|t| !t.is_empty())
}

impl Apps {
    /// Program ze skrótu, czytany od nowa, gdy instalator albo ponowne przypięcie zmieni plik skrótu.
    fn target(&mut self, link: &std::path::Path, date: Option<SystemTime>) -> String {
        if self.targets.get(link).is_none_or(|t| t.0 != date) {
            self.targets.insert(link.to_owned(), (date, link_target(link)));
        }
        self.targets[link].1.clone()
    }

    /// Przypięte skróty (kolejność alfabetyczna folderu) + otwarte okna.
    // shortcut: kolejność przypięć z Windows 11 siedzi w binarnym Taskband\Favorites – żeby ją zachować, trzeba go odczytać.
    pub fn refresh(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        let mut pinned: Vec<(String, PathBuf)> = pinned_dir()
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| (e.path(), e.metadata().and_then(|m| m.modified()).ok()))
            .filter(|(p, _)| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
            .map(|(p, date)| (self.target(&p, date), p))
            .collect();
        pinned.sort_by(|a, b| a.1.cmp(&b.1));

        let mut wins: Vec<(String, HWND)> = Vec::new();
        unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
            let wins = unsafe { &mut *(lp.0 as *mut Vec<(String, HWND)>) };
            if unsafe { is_task_window(h) } && !crate::tray::is_ours(h) {
                if let Some(exe) = unsafe { window_exe(h) } {
                    wins.push((exe, h));
                }
            }
            true.into()
        }
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut wins as *mut _ as isize));
        }
        let own = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
        wins.retain(|w| w.0 != own);

        let mut list: Vec<App> = pinned
            .into_iter()
            .map(|(key, link)| App { key: if key.is_empty() { link.to_string_lossy().to_lowercase() } else { key }, link: Some(link), windows: vec![], active: false })
            .collect();
        // Okna programów uruchamianych przez launcher (Discord: Update.exe, Opera: launcher.exe) idą do przypiętego skrótu.
        wins.iter_mut().for_each(|w| {
            if let Some(a) = list.iter().find(|a| launched_by(&a.key, &w.0)) {
                w.0 = a.key.clone();
            }
        });
        for (exe, _) in &wins {
            if !self.order.contains(exe) {
                self.order.push(exe.clone());
            }
        }
        self.order.retain(|k| wins.iter().any(|w| &w.0 == k));
        for k in &self.order {
            if !list.iter().any(|a| &a.key == k) {
                list.push(App { key: k.clone(), link: None, windows: vec![], active: false });
            }
        }
        for (exe, h) in wins {
            if let Some(a) = list.iter_mut().find(|a| a.key == exe) {
                a.active |= h == fg;
                a.windows.push(h);
            }
        }
        // Aktualizacja mogła zmienić ikonę, a to widać dopiero po uruchomieniu programu od nowa.
        let ran = |k: &str| self.list.iter().any(|a| a.key == k && !a.windows.is_empty());
        let started: Vec<String> = list.iter().filter(|a| !a.windows.is_empty() && !ran(&a.key)).map(|a| a.key.clone()).collect();
        started.iter().for_each(|k| self.recheck_icon(k));
        self.list = list;
    }

    /// Zapomina ikonę, jeśli plik programu jest już inny niż wtedy, gdy ją wczytano.
    fn recheck_icon(&mut self, key: &str) {
        if self.icons.get(key).is_some_and(|i| i.0 != changed(key)) {
            self.old_icons.extend(self.icons.remove(key).map(|i| i.1));
            REPLACED.with_borrow_mut(|r| r.insert(key.to_owned()));
        }
    }

    /// Ikona aplikacji z pliku exe lub skrótu, pamiętana, dopóki program nie ruszy ze zmienionego pliku. `px` to bok, na jaki
    /// będzie narysowana: większa od systemowych 32 px (przy skali 100%) powstaje osobno, żeby nie była rozmyta.
    pub fn icon(&mut self, i: usize, px: i32) -> HICON {
        let a = &self.list[i];
        // Ikona z exe, bo ze skrótu Windows dokleja strzałkę; skróty do aplikacji ze Sklepu nie mają exe.
        let src = a.key.clone();
        let direct = REPLACED.with_borrow(|r| r.contains(&src));
        self.icons.entry(src.clone()).or_insert_with(|| (changed(&src), load_icon(&src, px, direct))).1
    }

    /// Zwalnia ikony: dok zmienił rozmiar albo znika.
    pub fn forget_icons(&mut self) {
        let keys: Vec<String> = self.icons.keys().cloned().collect();
        keys.iter().for_each(|k| self.recheck_icon(k)); // później nie byłoby już widać, że plik się zmienił
        for i in self.icons.drain().map(|(_, (_, i))| i).chain(self.old_icons.drain(..)) {
            let _ = unsafe { DestroyIcon(i) };
        }
    }
}

impl Drop for Apps {
    fn drop(&mut self) {
        self.forget_icons();
    }
}

impl App {
    /// Klik: uruchom, przywróć ostatnie okno albo zminimalizuj aktywne.
    pub fn click(&self) {
        let a = self;
        unsafe {
            match a.windows.first() {
                None => {
                    if let Some(l) = &a.link {
                        ShellExecuteW(None, w!("open"), &HSTRING::from(l.as_os_str()), None, None, SW_SHOWNORMAL);
                    }
                }
                Some(&h) if a.active && a.windows.len() == 1 => {
                    let _ = ShowWindowAsync(h, SW_MINIMIZE); // zawieszony program nie może zatrzymać wyspy
                }
                Some(_) => {
                    // Przy kilku oknach kolejne kliknięcia przechodzą po nich, zaczynając od ostatnio używanego.
                    let h = if a.active { *a.windows.last().unwrap() } else { a.windows[0] };
                    if IsIconic(h).as_bool() {
                        let _ = ShowWindowAsync(h, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(h);
                }
            }
        }
    }

    /// Nowe okno aplikacji (środkowy przycisk).
    pub fn launch(&self) {
        let a = self;
        let target = a.link.as_ref().map(|l| l.as_os_str().to_owned()).unwrap_or_else(|| a.key.clone().into());
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Options {
        Options::parse(Some(&JsonObject::Parse(&HSTRING::from(json)).unwrap()))
    }

    #[test]
    fn zmieniony_skrot_czytany_od_nowa() {
        let (link, mut a) = (PathBuf::from(r"C:\nie-ma\a.lnk"), Apps::default());
        a.targets.insert(link.clone(), (None, r"c:\stary.exe".into()));
        assert_eq!(a.target(&link, None), r"c:\stary.exe");
        assert_eq!(a.target(&link, Some(SystemTime::UNIX_EPOCH)), "", "nowa data: stary program nie zostaje");
    }

    #[test]
    fn nowa_ikona_po_zmianie_pliku() {
        let file = std::env::temp_dir().join(format!("ikona-{}.exe", std::process::id()));
        std::fs::write(&file, "stary").unwrap();
        let (key, mut a) = (file.to_string_lossy().into_owned(), Apps::default());
        a.icons.insert(key.clone(), (changed(&key), HICON::default()));
        a.recheck_icon(&key);
        assert!(a.icons.contains_key(&key), "ten sam plik: ikona zostaje");
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
        a.recheck_icon(&key);
        assert_eq!((a.icons.len(), a.old_icons.len()), (0, 1));
        assert!(REPLACED.take().contains(&key), "następna ikona prosto z pliku");
        a.icons.insert(key.clone(), (None, HICON::default()));
        a.forget_icons();
        assert!(REPLACED.with_borrow(|r| r.contains(&key)), "także po zmianie rozmiaru albo trybu");
        std::fs::remove_file(file).unwrap();
    }

    /// Powłoka oddaje starą ikonę podmienionego pliku, więc przy zwykłym rozmiarze dok też musi czytać z pliku.
    #[test]
    fn ikona_podmienionego_pliku_w_zwyklym_rozmiarze() {
        use windows::Win32::Graphics::Gdi::{DeleteObject, GetBitmapBits};
        let pixels = |icon: HICON| unsafe {
            let (mut info, mut bits) = (ICONINFO::default(), vec![0u8; 256 * 256 * 4]);
            GetIconInfo(icon, &mut info).unwrap();
            let n = GetBitmapBits(info.hbmColor, bits.len() as i32, bits.as_mut_ptr().cast());
            let _ = (DeleteObject(info.hbmColor.into()), DeleteObject(info.hbmMask.into()), DestroyIcon(icon));
            bits.truncate(n as usize);
            bits
        };
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let file = std::env::temp_dir().join(format!("podmieniony-{}.exe", std::process::id()));
        let path = file.to_string_lossy().into_owned();
        std::fs::copy(windows.join("regedit.exe"), &file).unwrap();
        let old = pixels(load_icon(&path, 20, false));
        std::fs::copy(windows.join("explorer.exe"), &file).unwrap();
        let new = pixels(load_icon(&path, 20, true));
        std::fs::remove_file(&file).unwrap();
        assert!(!new.is_empty() && new != old);
        assert_eq!(new, pixels(load_icon(&windows.join("explorer.exe").to_string_lossy(), 20, true)));
    }

    #[test]
    fn braki_i_zle_wartosci_to_dawny_wyglad() {
        let usual = Options {
            mode: Mode::Windows, side: Side::Bottom, shape: Shape::Floating, size: Size::Medium, auto_hide: true,
            chat: true, desktops: Desktops::Dots, tray: true, status: true, only_running: false, mark: Mark::Line,
            in_dock: false, align: Align::Middle, spacing: 0, back: 100, rest: [Rest::Line, Rest::Hide, Rest::Hide],
        };
        assert_eq!((Options::parse(None), parse("{}")), (usual, usual));
        assert_eq!(parse(r#"{"Taskbar":"dock"}"#), Options { mode: Mode::Dock, ..usual }, "plik sprzed tych ustawień");
        assert_eq!(parse(r#"{"Taskbar":"boczny","DockSide":"top","Shape":"","DockSize":"XL","Desktops":"Dots","RunningMark":"ą","TopCorners":"x","DockAlign":"left","IconSpacing":-5,"BarOpacity":900}"#), usual, "złe wartości");
        assert_eq!(parse(r#"{"Taskbar":1,"DockSide":true,"Shape":null,"DockSize":[],"DockAutoHide":"true","ShowChat":0,"Desktops":{},"ShowTray":"nie","ShowStatus":null,"OnlyRunning":1,"RunningMark":2,"TopCorners":0,"TrayInDock":"tak","DockAlign":[],"IconSpacing":"4","BarOpacity":null,"IslandRest":1,"LeftRest":"x","RightRest":null}"#), usual, "złe typy");
        let all = r#"{"Taskbar":"top","DockSide":"right","Shape":"islands","DockSize":"large","DockAutoHide":false,"ShowChat":false,"Desktops":"numbers","ShowTray":false,"ShowStatus":false,"OnlyRunning":true,"RunningMark":"highlight","TopCorners":"none","TrayInDock":true,"DockAlign":"end","IconSpacing":8,"BarOpacity":40,"IslandRest":"show","LeftRest":"line","RightRest":"show"}"#;
        assert_eq!(parse(all), Options {
            mode: Mode::Top, side: Side::Right, shape: Shape::Islands, size: Size::Large, auto_hide: false,
            chat: false, desktops: Desktops::Numbers, tray: false, status: false, only_running: true, mark: Mark::Highlight,
            in_dock: false, align: Align::End, spacing: 8, back: 40, rest: [Rest::Show, Rest::Line, Rest::Show],
        });
    }

    #[test]
    fn gorne_rogi_mozna_wylaczyc() {
        // (rogi, zasobnik w doku) -> czat, pulpity, zasobnik i wskaźniki
        let seen = |json: &str| {
            let o = parse(json);
            assert_eq!(o.tray, o.status);
            (o.chat, o.desktops != Desktops::None, o.tray)
        };
        let dock = |corners: &str, tray: bool| seen(&format!(r#"{{"Taskbar":"dock","TopCorners":"{corners}","TrayInDock":{tray}}}"#));
        assert_eq!(dock("both", false), (true, true, true));
        assert_eq!(dock("left", false), (true, true, false));
        assert_eq!(dock("right", false), (false, false, true));
        assert_eq!(dock("none", false), (false, false, false));
        assert_eq!(dock("none", true), (false, false, true), "zasobnik przeniesiony do doku zostaje");
        assert_eq!(seen(r#"{"Taskbar":"dock","TrayInDock":true,"ShowTray":false,"ShowStatus":false}"#), (true, true, false));
        assert_eq!(seen(r#"{"Taskbar":"top","TopCorners":"none","TrayInDock":true}"#), (true, true, true), "górny pasek nie traci programów ani zasobnika");
    }

    /// Okno ustawień musi znać te same klucze.
    #[test]
    fn te_same_klucze_w_ustawieniach() {
        let (cs, rs) = (include_str!("../../Core/Settings.cs"), include_str!("taskbar.rs"));
        let layout = cs.split("class LayoutSettings").nth(1).unwrap().split("\n}").next().unwrap();
        let keys: Vec<&str> = layout.lines().filter_map(|l| l.split_once(" { get; set; }")?.0.rsplit(' ').next()).collect();
        assert_eq!(keys.len(), 19, "{keys:?}");
        for k in keys {
            assert!(rs.contains(&format!("h!(\"{k}\")")), "wyspa nie czyta {k}");
        }
    }

    #[test]
    fn pasek_zostaje_tylko_przy_starcie_i_wyszukiwaniu() {
        assert!(is_start(r"c:\windows\systemapps\microsoft.windows.startmenuexperiencehost_cw5n1h2txyewy\startmenuexperiencehost.exe"));
        assert!(is_start(r"c:\windows\systemapps\microsoftwindows.client.cbs_cw5n1h2txyewy\searchhost.exe"));
        assert!(!is_start(r"c:\windows\explorer.exe"));
    }

    #[test]
    fn launchery() {
        let la = r"c:\users\x\appdata\local\discord\update.exe";
        assert!(launched_by(la, r"c:\users\x\appdata\local\discord\app-1.0.9\discord.exe"));
        assert!(!launched_by(la, la), "ten sam exe łączy się wprost");
        let steam = r"c:\program files (x86)\steam\steam.exe";
        assert!(!launched_by(steam, r"c:\program files (x86)\steam\steamapps\common\gra\gra.exe"), "gra to nie Steam");
        assert!(!launched_by(r"c:\windows\explorer.exe", r"c:\windows\system32\notepad.exe"));
    }
}
