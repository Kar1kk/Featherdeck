//! Narzędzia z panelu: timer (skupienie/przerwa), zadania, historia schowka i półka plików.
//! Zadania i półka są w `%APPDATA%\Featherdeck\state.json` w formacie wersji C# (`Shelf`, `Todo`, `Tab`).

use std::path::PathBuf;
use std::time::{Duration, Instant};
use crate::{calendar::{self, Day, Mark}, palette::{self, Color}};
use windows::{
    Data::Json::*, Win32::Foundation::*, Win32::System::DataExchange::*, Win32::System::Memory::*,
    Win32::System::Ole::*, Win32::UI::Shell::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const MAX_TODO_LEN: usize = 120;
const CLIP_MAX: usize = 12;
const CLIP_BYTES: usize = 200_000; // dłuższy tekst nie trafia do historii; ucięty wróciłby do schowka niepełny

#[derive(Clone)]
pub struct Todo {
    pub text: String,
    pub done: bool,
    /// Dzień w kalendarzu.
    pub day: Option<Day>,
}

impl Todo {
    /// Treść z terminem na początku.
    pub fn dated(&self, today: Day) -> String {
        self.day.map_or_else(|| self.text.clone(), |d| format!("{} · {}", calendar::label(d, today), self.text))
    }
}

#[derive(Default)]
pub struct Tools {
    pub timer: Timer,
    pub todo: Vec<Todo>,
    pub clips: Vec<String>,
    pub shelf: Vec<String>,
    /// Początek treści zadania i jego kolor w kalendarzu (`Colors` w pliku).
    pub colors: Vec<(String, Color)>,
    /// Kalendarz w prawym panelu rozwinięty do góry.
    pub tall: bool,
}

impl Tools {
    pub fn load() -> Self {
        let mut t = Self { timer: Timer::from_settings(), ..Default::default() };
        let Some(path) = state_path() else { return t };
        let Some(o) = std::fs::read_to_string(&path).ok().and_then(|s| parse_json(&s)) else {
            // Pierwszy zapis nadpisałby nieczytelny plik, więc zostaje kopia do odzyskania (przy braku pliku nic nie robi).
            if std::fs::copy(&path, path.with_extension("uszkodzony.json")).is_ok() {
                crate::log("Nieczytelny state.json – kopia w state.uszkodzony.json");
            }
            return t;
        };
        if let Ok(a) = o.GetNamedArray(h!("Shelf")) {
            t.shelf = (0..a.Size().unwrap_or(0)).filter_map(|i| a.GetStringAt(i).ok().map(|s| s.to_string())).collect();
        }
        if let Ok(a) = o.GetNamedArray(h!("Todo")) {
            for i in 0..a.Size().unwrap_or(0) {
                if let Ok(item) = a.GetObjectAt(i) {
                    let text = item.GetNamedString(h!("Text")).map(|s| s.to_string()).unwrap_or_default();
                    let day = item.GetNamedString(h!("Day")).ok().and_then(|s| calendar::parse(&s.to_string()));
                    t.todo.push(Todo { text, done: item.GetNamedBoolean(h!("Done")).unwrap_or(false), day });
                }
            }
            t.sort_todo();
        }
        t.tall = o.GetNamedBoolean(h!("CalendarTall")).unwrap_or(false);
        if let Ok(a) = o.GetNamedObject(h!("Colors")) {
            t.colors = a.into_iter().filter_map(|kv| Some((kv.Key().ok()?.to_string(), palette::from_hex(&kv.Value().ok()?.GetString().ok()?.to_string())?))).collect();
        }
        t
    }

    pub fn save(&self) {
        let Some(path) = state_path() else { return };
        let r = (|| -> Result<()> {
            let o = JsonObject::new()?;
            let shelf = JsonArray::new()?;
            for s in &self.shelf {
                shelf.Append(&JsonValue::CreateStringValue(&HSTRING::from(s))?)?;
            }
            let todo = JsonArray::new()?;
            for t in &self.todo {
                let item = JsonObject::new()?;
                item.SetNamedValue(h!("Text"), &JsonValue::CreateStringValue(&HSTRING::from(&t.text))?)?;
                item.SetNamedValue(h!("Done"), &JsonValue::CreateBooleanValue(t.done)?)?;
                if let Some(d) = t.day {
                    item.SetNamedValue(h!("Day"), &JsonValue::CreateStringValue(&HSTRING::from(calendar::iso(d)))?)?;
                }
                todo.Append(&item)?;
            }
            o.SetNamedValue(h!("Shelf"), &shelf)?;
            o.SetNamedValue(h!("Todo"), &todo)?;
            self.save_colors(&o, std::fs::read_to_string(&path).ok().as_deref())?;
            o.SetNamedValue(h!("CalendarTall"), &JsonValue::CreateBooleanValue(self.tall)?)?;
            o.SetNamedValue(h!("Tab"), &JsonValue::CreateStringValue(h!(""))?)?;
            write_atomic(&path, &o.Stringify()?.to_string()).map_err(|e| Error::new(E_FAIL, e.to_string()))
        })();
        if let Err(e) = r {
            crate::log(&format!("Zapis stanu: {e}"));
        }
    }

    /// Kolory wpisuje się tylko ręcznie w pliku (`old`), więc zostaje dokładnie to, co w nim jest, także wpis z literówką.
    /// Te z pamięci ratują je, gdy pliku nie ma albo jest nieczytelny.
    fn save_colors(&self, o: &JsonObject, old: Option<&str>) -> Result<()> {
        if let Some(old) = old.and_then(parse_json) {
            return old.GetNamedValue(h!("Colors")).map_or(Ok(()), |v| o.SetNamedValue(h!("Colors"), &v));
        }
        let colors = JsonObject::new()?;
        for (name, color) in &self.colors {
            colors.SetNamedValue(&HSTRING::from(name), &JsonValue::CreateStringValue(&HSTRING::from(palette::hex(*color)))?)?;
        }
        o.SetNamedValue(h!("Colors"), &colors)
    }

    /// Kolor zadania według początku jego treści, bez względu na wielkość liter.
    pub fn color(&self, text: &str) -> Option<Color> {
        let text = text.to_lowercase();
        self.colors.iter().find(|(name, _)| text.starts_with(&name.to_lowercase())).map(|x| x.1)
    }

    /// Kropki w kalendarzu: po jednej na niezrobione zadanie z datą.
    pub fn marks(&self) -> Vec<Mark> {
        self.todo.iter().filter(|t| !t.done).filter_map(|t| Some((t.day?, self.color(&t.text)))).collect()
    }

    /// Najpierw zadania z terminem, od najbliższego; reszta w kolejności dodania.
    fn sort_todo(&mut self) {
        self.todo.sort_by_key(|t| (t.day.is_none(), t.day));
    }

    pub fn add_todo(&mut self, text: &str, day: Option<Day>) {
        let text = text.trim();
        if !text.is_empty() {
            self.todo.push(Todo { text: text.chars().take(MAX_TODO_LEN).collect(), done: false, day });
            self.sort_todo();
            self.save();
        }
    }

    /// Nowy tekst ze schowka na początek; powtórzony tylko przesuwa się na górę.
    pub fn add_clip(&mut self, text: String) {
        self.clips.retain(|c| *c != text);
        self.clips.insert(0, text);
        self.clips.truncate(CLIP_MAX);
    }

    pub fn add_files(&mut self, paths: Vec<String>) {
        for p in paths {
            if !self.shelf.contains(&p) {
                self.shelf.push(p);
            }
        }
        self.save();
    }

    /// Pliki usunięte lub przeniesione poza wyspą znikają z półki. Te z odłączonego dysku i z sieci zostają.
    pub fn prune_shelf(&mut self) {
        let before = self.shelf.len();
        self.shelf.retain(|p| {
            if remote(p) {
                return true;
            }
            let p = std::path::Path::new(p);
            p.exists() || p.ancestors().last().is_some_and(|root| !root.exists())
        });
        if self.shelf.len() != before {
            self.save();
        }
    }
}

/// Plik z sieci: niedostępny serwer potrafi trzymać pytanie o plik przez wiele sekund, a pyta wątek okna.
pub fn remote(path: &str) -> bool {
    const DRIVE_REMOTE: u32 = 4; // w windows-rs siedzi w module, którego nie potrzebujemy
    match path.get(..3) {
        Some(root) if root.ends_with(r":\") => unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(&HSTRING::from(root)) == DRIVE_REMOTE },
        _ => path.starts_with(r"\\") && !path.starts_with(r"\\?\") || path.starts_with(r"\\?\UNC\"),
    }
}

fn state_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None; // test nie może nadpisać prawdziwej półki i listy zadań
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Featherdeck\state.json"))
}

/// Przez plik obok i zamianę: przerwany zapis nie zostawia uciętego pliku. Folderu przy pierwszym uruchomieniu może nie być.
pub fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

fn parse_json(s: &str) -> Option<JsonObject> {
    JsonObject::Parse(&HSTRING::from(s.trim_start_matches('\u{feff}'))).ok()
}

// ------------------------------------------------------------------ timer

pub struct Timer {
    pub focus: Duration,
    pub pause: Duration,
    pub on_break: bool,
    pub ends: Option<Instant>, // Some = odlicza
    left: Duration,            // pozostało w czasie pauzy
    pub sound: bool,
}

impl Default for Timer {
    fn default() -> Self {
        Self::with(25, 5, true)
    }
}

impl Timer {
    fn with(focus: u32, pause: u32, sound: bool) -> Self {
        let focus = Duration::from_secs(focus.clamp(1, 180) as u64 * 60);
        Self { focus, pause: Duration::from_secs(pause.clamp(1, 60) as u64 * 60), on_break: false, ends: None, left: focus, sound }
    }

    /// Długości z ustawień wyspy C# (FocusMinutes, BreakMinutes, TimerSound).
    fn from_settings() -> Self {
        let w = std::env::var_os("APPDATA")
            .map(|a| PathBuf::from(a).join(r"Featherdeck\settings.json"))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| parse_json(&s))
            .and_then(|o| o.GetNamedObject(h!("Widgets")).ok());
        let num = |k: &HSTRING, d: f64| w.as_ref().and_then(|w| w.GetNamedNumber(k).ok()).unwrap_or(d) as u32;
        let sound = w.as_ref().and_then(|w| w.GetNamedBoolean(h!("TimerSound")).ok()).unwrap_or(true);
        Self::with(num(h!("FocusMinutes"), 25.0), num(h!("BreakMinutes"), 5.0), sound)
    }

    /// Nowe długości z ustawień. Rozpoczęte odliczanie (także wstrzymane) kończy się po staremu.
    pub fn reload(&mut self) {
        self.apply(Self::from_settings());
    }

    fn apply(&mut self, new: Self) {
        let untouched = self.ends.is_none() && self.left == if self.on_break { self.pause } else { self.focus };
        (self.focus, self.pause, self.sound) = (new.focus, new.pause, new.sound);
        if untouched {
            self.reset();
        }
    }

    pub fn remaining(&self) -> Duration {
        self.ends.map_or(self.left, |e| e.saturating_duration_since(Instant::now()))
    }

    pub fn toggle(&mut self) {
        match self.ends.take() {
            Some(e) => self.left = e.saturating_duration_since(Instant::now()),
            None => self.ends = Some(Instant::now() + self.left),
        }
    }

    pub fn reset(&mut self) {
        self.ends = None;
        self.left = if self.on_break { self.pause } else { self.focus };
    }

    pub fn set_break(&mut self, on_break: bool) {
        self.on_break = on_break;
        self.reset();
    }

    /// Po upływie czasu przełącza na drugi tryb (zatrzymany) i zwraca true – raz.
    pub fn finished(&mut self) -> bool {
        if self.ends.is_some_and(|e| Instant::now() >= e) {
            self.set_break(!self.on_break);
            return true;
        }
        false
    }

    pub fn label(&self) -> String {
        let s = self.remaining().as_secs_f32().ceil() as u64;
        format!("{}:{:02}", s / 60, s % 60)
    }
}

// ------------------------------------------------------------------ schowek

/// Po każdej zmianie schowek czyta naraz kilka programów, więc pierwsza próba bywa odrzucona.
pub fn open_clipboard(hwnd: HWND) -> Result<()> {
    for _ in 0..4 {
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe { OpenClipboard(Some(hwnd)) }
}

/// Tekst ze schowka. Do historii (`history`) nie trafia to, co program oznaczył jako poufne (menedżery haseł);
/// wklejanie na polecenie użytkownika działa zawsze.
pub fn read_clipboard(hwnd: HWND, history: bool) -> Option<String> {
    unsafe {
        let has = |f: u32| f != 0 && IsClipboardFormatAvailable(f).is_ok();
        if history && has(RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"))) {
            return None;
        }
        let allow = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_err() {
            return None;
        }
        open_clipboard(hwnd).ok()?;
        let text = (|| {
            // Ten format to DWORD: 0 zabrania zapisu w historii, 1 pozwala. Nieczytelny traktujemy jak zakaz.
            if history && has(allow) {
                let h = HGLOBAL(GetClipboardData(allow).ok()?.0);
                let p = GlobalLock(h) as *const u32;
                let allowed = !p.is_null() && GlobalSize(h) >= 4 && p.read_unaligned() != 0;
                let _ = GlobalUnlock(h);
                if !allowed {
                    return None;
                }
            }
            let h = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0);
            let p = GlobalLock(h) as *const u16;
            if p.is_null() {
                return None;
            }
            let n = (0..GlobalSize(h) / 2).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(h);
            Some(s)
        })();
        let _ = CloseClipboard();
        text.filter(|t| !t.trim().is_empty() && (!history || t.len() <= CLIP_BYTES))
    }
}

pub fn write_clipboard(hwnd: HWND, text: &str) {
    let utf16: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if let Err(e) = open_clipboard(hwnd) {
            crate::log(&format!("Schowek zajęty: {e}"));
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, utf16.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(utf16.as_ptr(), p, utf16.len());
                let _ = GlobalUnlock(mem);
                if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0))).is_err() {
                    let _ = GlobalFree(Some(mem));
                }
            }
        }
        let _ = CloseClipboard();
    }
}

/// Początek tekstu jako jedna linijka listy: bez złamań i wielokrotnych spacji.
pub fn one_line(s: &str) -> String {
    let head: String = s.trim_start().chars().take(400).collect();
    head.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ------------------------------------------------------------------ półka

pub fn files_in(list: HDROP) -> Vec<String> {
    unsafe {
        let n = DragQueryFileW(list, u32::MAX, None);
        (0..n)
            .filter_map(|i| {
                let mut buf = vec![0u16; DragQueryFileW(list, i, None) as usize + 1];
                let len = DragQueryFileW(list, i, Some(&mut buf)) as usize;
                (len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
            })
            .collect()
    }
}

pub fn open(path: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
}

/// Przeciąganie pliku z półki do innej aplikacji; zwraca true, gdy plik został przeniesiony.
pub fn drag_out(hwnd: HWND, path: &str) -> bool {
    unsafe {
        let r = (|| -> Result<DROPEFFECT> {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let data: windows::Win32::System::Com::IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
            crate::drop::OWN.set(true);
            SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)
        })();
        crate::drop::OWN.set(false);
        match r {
            Ok(effect) => effect == DROPEFFECT_MOVE || !std::path::Path::new(path).exists(),
            Err(e) => {
                crate::log(&format!("Przeciąganie z półki: {e}"));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_odlicza_i_przelacza() {
        let mut t = Timer::with(25, 5, false);
        assert_eq!(t.label(), "25:00");
        t.toggle();
        assert!(t.ends.is_some());
        t.toggle();
        assert!(t.ends.is_none() && t.remaining() <= Duration::from_secs(25 * 60));
        t.ends = Some(Instant::now());
        assert!(t.finished() && t.on_break && t.label() == "5:00");
        assert!(!t.finished());
    }

    #[test]
    fn nowe_dlugosci_nie_ruszaja_odliczania() {
        let mut t = Timer::with(25, 5, true);
        t.apply(Timer::with(50, 10, false));
        assert_eq!((t.label().as_str(), t.sound), ("50:00", false));
        t.toggle();
        t.apply(Timer::with(30, 10, false));
        assert!(t.remaining() > Duration::from_secs(49 * 60));
        t.reset();
        assert_eq!(t.label(), "30:00");
    }

    #[test]
    fn zapis_zastepuje_plik() {
        let dir = std::env::temp_dir().join(format!("featherdeck-test-{}", std::process::id())); // jeszcze nie istnieje
        let path = dir.join("a.json");
        write_atomic(&path, "stary").unwrap();
        write_atomic(&path, "nowy").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "nowy");
        assert!(!path.with_extension("json.tmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn polka_pamieta_odlaczony_dysk() {
        let free = (b'A'..=b'Z').map(|c| format!("{}:\\", c as char)).find(|d| !std::path::Path::new(d).exists()).unwrap();
        let away = format!("{free}plik.txt");
        let mut t = Tools { shelf: vec![away.clone(), r"C:\Windows".into()], ..Default::default() };
        t.prune_shelf(); // nic nie ubywa, więc nie zapisuje prawdziwego state.json
        assert_eq!(t.shelf, [away.as_str(), r"C:\Windows"]);
    }

    #[test]
    fn zadania_z_terminem_najpierw() {
        let mut t = Tools::default();
        for (text, day) in [("a", None), ("b", Some((2027, 1, 12))), ("c", None), ("d", Some((2026, 12, 30))), ("e", Some((2027, 1, 12)))] {
            t.add_todo(text, day);
        }
        assert_eq!(t.todo.iter().map(|t| t.text.as_str()).collect::<String>(), "dbeac");
        let dated = |i: usize| crate::lang::test::with(false, || t.todo[i].dated((2026, 12, 29)));
        assert_eq!((dated(0), dated(1), dated(3)), ("jutro · d".into(), "wt., 12 sty · b".into(), "a".into()));
        t.colors = vec![("Ogród".into(), [1.0, 0.0, 1.0])];
        t.todo.clear();
        for text in ["ogród · nasiona", "Rower"] {
            t.add_todo(text, Some((2027, 1, 8)));
        }
        assert_eq!(t.marks(), [((2027, 1, 8), Some([1.0, 0.0, 1.0])), ((2027, 1, 8), None)]);
    }

    #[test]
    fn zapis_nie_kasuje_kolorow_z_pliku() {
        let t = Tools { colors: vec![("Ogród".into(), [1.0, 0.0, 1.0])], ..Default::default() };
        let memory = r##"{"Colors":{"Ogród":"#FF00FF"}}"##;
        for (old, want) in [
            (Some(r##"{"Todo":[],"Colors":{"Rower":"#00897B"}}"##), r##"{"Colors":{"Rower":"#00897B"}}"##), // dopisany przy działającej wyspie
            (Some(r##"{"Colors":{"Rower":"#00897"}}"##), r##"{"Colors":{"Rower":"#00897"}}"##),            // literówka do poprawienia
            (Some(r#"{"Todo":[]}"#), "{}"),                                                                  // usunięte ręcznie nie wracają
            (Some(r#"{"Colors":"#), memory),
            (None, memory),
        ] {
            let o = JsonObject::new().unwrap();
            t.save_colors(&o, old).unwrap();
            assert_eq!(o.Stringify().unwrap().to_string(), want, "{old:?}");
        }
    }

    #[test]
    fn plik_z_sieci() {
        for (path, want) in [(r"\\nas\dane\a.txt", true), (r"\\?\UNC\nas\a", true), (r"\\?\C:\a", false), (r"C:\Windows", false), ("ąę", false), ("", false)] {
            assert_eq!(remote(path), want, "{path}");
        }
    }

    #[test]
    fn schowek_bez_powtorzen() {
        let mut t = Tools::default();
        for s in ["a", "b", "a"] {
            t.add_clip(s.into());
        }
        assert_eq!(t.clips, ["a", "b"]);
        assert_eq!(one_line("x\r\n  y\tz"), "x y z");
    }
}
