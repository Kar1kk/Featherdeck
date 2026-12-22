//! Przy jakich oknach wyspa ze wszystkim znika: pełny ekran, gry i programy z listy w ustawieniach (`Hide`).

use std::cell::RefCell;
use windows::{Data::Json::JsonObject, core::*};

/// Ustawienia z ostatniego odczytu; plik czyta się tylko po zmianie, nie przy każdej zmianie fokusu.
#[derive(Debug, PartialEq)]
struct Rules {
    fullscreen: bool,
    games: bool,
    /// Nazwy plików exe małymi literami.
    apps: Vec<String>,
    /// Programy, przy których wyspa zostaje mimo gry i pełnego ekranu. Wygrywa z `apps`.
    keep: Vec<String>,
}

thread_local! {
    static RULES: RefCell<Rules> = RefCell::new(rules(None));
}

/// Start i zmiana ustawień.
pub fn reload() {
    RULES.set(rules(crate::settings().and_then(|o| o.GetNamedObject(h!("Hide")).ok()).as_ref()));
}

/// Brak klucza albo zła wartość = domyślna; na listach liczy się sama nazwa pliku.
fn rules(o: Option<&JsonObject>) -> Rules {
    let flag = |k: &HSTRING| o.and_then(|o| o.GetNamedBoolean(k).ok()).unwrap_or(true);
    let list = |k: &HSTRING| -> Vec<String> {
        let Some(a) = o.and_then(|o| o.GetNamedArray(k).ok()) else { return vec![] };
        let names = (0..a.Size().unwrap_or(0)).filter_map(|i| Some(a.GetStringAt(i).ok()?.to_string().trim().rsplit(['\\', '/']).next()?.to_lowercase()));
        names.filter(|n| !n.is_empty() && n != OURS).collect()
    };
    Rules { fullscreen: flag(h!("Fullscreen")), games: flag(h!("Games")), apps: list(h!("Apps")), keep: list(h!("Keep")) }
}

/// Wyspa i okno ustawień mają tę samą nazwę pliku. Przy nich nic się nie chowa, bo nie byłoby jak cofnąć złego wyboru.
const OURS: &str = "featherdeck.exe";

/// Okno na pierwszym planie. `exe` to nazwa pliku procesu, `path` pełna ścieżka (bywa pusta), `class` klasa okna.
pub struct Window<'a> {
    pub exe: &'a str,
    pub path: &'a str,
    pub title: &'a str,
    pub class: &'a str,
}

pub fn hides(w: &Window, fullscreen: impl FnOnce() -> bool) -> bool {
    RULES.with_borrow(|r| r.hides(w, fullscreen))
}

impl Rules {
    fn hides(&self, w: &Window, fullscreen: impl FnOnce() -> bool) -> bool {
        let exe = w.exe.to_lowercase();
        // Eksplorator to także pulpit, pasek i menu; chowanie dotyczy samych okien z folderami.
        let listed = |l: &[String]| l.contains(&exe) && (exe != "explorer.exe" || w.class == "CabinetWClass");
        !listed(&self.keep) && (listed(&self.apps) || self.games && is_game(w.exe, w.path, w.title) || self.fullscreen && fullscreen())
    }
}

const BY_NAME: [&str; 3] = ["valorant-win64-shipping.exe", "robloxplayerbeta.exe", "osu!.exe"];

/// `exe` – nazwa pliku procesu, `path` – pełna ścieżka (Vanguard ukrywa ją u Valoranta, wtedy pusta), `title` – tytuł okna.
fn is_game(exe: &str, path: &str, title: &str) -> bool {
    let exe = exe.to_ascii_lowercase();
    if BY_NAME.contains(&exe.as_str()) {
        return true;
    }
    if (exe == "javaw.exe" || exe == "java.exe") && title.starts_with("Minecraft") {
        return true;
    }
    let path = path.to_ascii_lowercase();
    path.contains(r"\steamapps\common\") && !path.contains(r"\steamapps\common\wallpaper_engine\")
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn from_json(json: &str) -> Rules {
        rules(Some(&JsonObject::Parse(&HSTRING::from(json)).unwrap()))
    }

    pub fn set(json: &str) {
        RULES.set(from_json(json));
    }

    const OSU: Window = Window { exe: "osu!.exe", path: "", title: "osu!", class: "x" };
    const EDITOR: Window = Window { exe: "Edytor.EXE", path: "", title: "Obraz", class: "x" };

    #[test]
    fn domyslnie_gry_i_pelny_ekran() {
        for r in [rules(None), from_json("{}"), from_json(r#"{"Fullscreen": "nie", "Games": 0, "Apps": "edytor.exe", "Keep": {"a": 1}}"#)] {
            assert!(r.hides(&OSU, || false) && r.hides(&EDITOR, || true) && !r.hides(&EDITOR, || false), "{r:?}");
        }
        let off = from_json(r#"{"Fullscreen": false, "Games": false}"#);
        assert!(!off.hides(&OSU, || true) && !off.hides(&EDITOR, || true));
        let games = from_json(r#"{"Fullscreen": false}"#);
        assert!(games.hides(&OSU, || false) && !games.hides(&EDITOR, || true), "przełączniki są niezależne");
        let full = from_json(r#"{"Games": false}"#);
        assert!(!full.hides(&OSU, || false) && full.hides(&OSU, || true));
    }

    #[test]
    fn lista_i_wyjatki() {
        // Obcy typ na liście wypada sam; ścieżka wpisana ręcznie liczy się jako nazwa pliku.
        let r = from_json(r#"{"Games": false, "Fullscreen": false, "Apps": [5, null, "", " EDYTOR.exe ", "D:\\programy\\Ż.exe"]}"#);
        assert_eq!(r.apps, ["edytor.exe", "ż.exe"]);
        assert!(r.hides(&EDITOR, || false), "wielkość liter i pusta ścieżka nie przeszkadzają");
        assert!(r.hides(&Window { exe: "ż.EXE", ..EDITOR }, || false));
        assert!(!r.hides(&Window { exe: "edytor2.exe", ..EDITOR }, || false));
        let keep = from_json(r#"{"Apps": ["edytor.exe"], "Keep": ["OSU!.exe", "Edytor.exe"]}"#);
        assert!(!keep.hides(&OSU, || true), "wyjątek zostawia wyspę także na pełnym ekranie");
        assert!(!keep.hides(&EDITOR, || false), "wyjątek wygrywa z listą");
        assert!(keep.hides(&Window { exe: "inny.exe", ..EDITOR }, || true));
    }

    /// Dodanie Eksploratora albo samego Featherdecka nie zamyka nikogo w schowanym programie.
    #[test]
    fn zostaje_wyjscie() {
        let r = from_json(r#"{"Apps": ["explorer.exe", "Featherdeck.exe"], "Keep": ["featherdeck.exe"]}"#);
        let explorer = |class| r.hides(&Window { exe: "explorer.exe", path: "", title: "", class }, || false);
        assert!(explorer("CabinetWClass"), "okno z folderem");
        for class in ["Progman", "WorkerW", "Shell_TrayWnd", "XamlExplorerHostIslandWindow"] {
            assert!(!explorer(class), "{class}");
        }
        assert!(!r.hides(&Window { exe: "Featherdeck.exe", ..EDITOR }, || false), "okno ustawień");
    }

    #[test]
    fn rozpoznaje_gry() {
        assert!(is_game("VALORANT-Win64-Shipping.exe", "", "VALORANT  "));
        assert!(is_game("RobloxPlayerBeta.exe", r"C:\Users\x\AppData\Local\Roblox\Versions\v\RobloxPlayerBeta.exe", "Roblox"));
        assert!(is_game("osu!.exe", "", "osu!"));
        assert!(is_game("javaw.exe", "", "Minecraft* 1.21.1"));
        assert!(is_game("Cyberpunk2077.exe", r"D:\Games\SteamLibrary\steamapps\common\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe", ""));
    }

    #[test]
    fn pomija_inne() {
        assert!(!is_game("javaw.exe", "", "IntelliJ IDEA"));
        assert!(!is_game("wallpaper32.exe", r"C:\Program Files (x86)\Steam\steamapps\common\wallpaper_engine\wallpaper32.exe", ""));
        assert!(!is_game("Riot Client.exe", r"C:\Riot Games\Riot Client\RiotClientElectron\Riot Client.exe", "Riot Client"));
        assert!(!is_game("steam.exe", r"C:\Program Files (x86)\Steam\steam.exe", "Steam"));
    }
}
