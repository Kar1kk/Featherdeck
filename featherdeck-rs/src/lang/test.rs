use super::*;
use std::cell::Cell;

thread_local! {
    pub static EN: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Język dla tego wątku, na czas `f`.
pub fn with<T>(en: bool, f: impl FnOnce() -> T) -> T {
    let old = EN.replace(Some(en));
    let out = f();
    EN.set(old);
    out
}

#[test]
fn ustawienie_i_jezyk_windows() {
    const PL: u16 = 0x0415;
    const GB: u16 = 0x0809;
    for (setting, ui, en) in [
        ("pl", GB, false), ("en", PL, true), ("auto", PL, false), ("auto", GB, true), ("", PL, false), ("", GB, true),
        ("EN", PL, false), ("deutsch", PL, false), ("deutsch", GB, true), ("zła wartość", 0x0407, true),
    ] {
        assert_eq!(english(setting, ui), en, "{setting:?} {ui:#x}");
    }
}

#[test]
fn daty_po_polsku_i_angielsku() {
    use windows::Win32::Foundation::SYSTEMTIME;
    let t = SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: 21, wDayOfWeek: 1, ..Default::default() };
    let both = |en| with(en, || (crate::dates(&t), crate::calendar::month_name(12)));
    assert_eq!(both(false), (("pon., 21 gru".into(), "poniedziałek, 21 grudnia".into()), "grudzień"));
    assert_eq!(both(true), (("Mon, 21 Dec".into(), "Monday, 21 December".into()), "December"));
}

#[test]
fn wstawki_i_nazwy() {
    let count = |n: u32| trf!("Urządzenia: {}", "Devices: {}", n);
    assert_eq!((with(false, || count(2)), with(true, || count(2))), ("Urządzenia: 2".into(), "Devices: 2".into()));
    with(true, || {
        assert_eq!(crate::system::plan_label("Balans"), "Balanced");
        assert_eq!(crate::system::plan_label("Mój plan"), "Mój plan");
        assert_eq!(crate::weather::describe(3), "cloudy");
    });
    assert_eq!(with(false, || crate::system::plan_label("Balans")), "Balans");
}

/// Napis po polsku poza `tr`/`trf!` nie przetłumaczy się. Łapiemy polskie litery i tekst wpisany wprost w rysowanie.
#[test]
fn bez_polskich_napisow_poza_tr() {
    // Identyfikatory i teksty, których nie widać: nazwy planów (etykieta: `plan_label`), nazwa planu Windows, błędy tylko do dziennika, dane do testów.
    const HIDDEN: [&str; 9] = ["Oszczędny", "Cichy (Wyspa)", "Najwyższa wydajność", "Nie udało się włączyć planu zasilania", "brak tapety", "to nie jest adres lokalny", "odpowiedź nie jest UTF-8", "Treść przykładowa w jednej linijce", "{}-{:02}-{:02} {:02}:{:02}:{:02} PANIKA: {info}"];
    // Po tych wywołaniach stoją klucze ruchu i wiersze dziennika.
    const SKIP: [&str; 10] = ["log(", ".to(", ".flag(", ".from(", ".near(", ".swap(", ".list(", ".glide(", ".ghosts(", "glide("];
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("test.rs") && !p.ends_with("pomiar.rs") {
                out.push(p);
            }
        }
    }
    let mut all = Vec::new();
    files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
    assert!(all.len() > 30, "{}", all.len());
    let mut bad = Vec::new();
    for path in all {
        let src = std::fs::read_to_string(&path).unwrap().replace('\r', "");
        // Testy stoją na końcu pliku; samo `mod x;` pod `cfg(test)` (main.rs) to jeszcze nie one.
        let inline = |i: usize| src[i..].lines().nth(1).is_some_and(|l| (l.starts_with("mod ") || l.starts_with("pub mod ")) && l.ends_with('{'));
        let code = &src[..src.match_indices("#[cfg(test)]\n").map(|(i, _)| i).find(|&i| inline(i)).unwrap_or(src.len())];
        assert!(!path.ends_with("main.rs") || code.contains("fn show_menu"), "main.rs sprawdzony tylko częściowo");
        for (at, s) in literals(code) {
            let before = &code[..at];
            let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
            let polish = s.chars().any(|c| "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".contains(c));
            let drawn = [".text(", "tip(c, ", "empty(", ".title(c, r, "].iter().any(|d| before.ends_with(d)) && s.chars().any(char::is_alphabetic);
            if (polish || drawn) && !translated(before) && !SKIP.iter().any(|k| line.contains(k)) && !HIDDEN.contains(&s) {
                bad.push(format!("{}:{}: {s}", path.display(), before.matches('\n').count() + 1));
            }
        }
    }
    assert!(bad.is_empty(), "poza tr():\n{}", bad.join("\n"));
}

/// Czy napis w tym miejscu jest pierwszym albo drugim argumentem `tr(` / `trf!(`.
fn translated(before: &str) -> bool {
    let b = before.trim_end();
    if b.ends_with("tr(") || b.ends_with("trf!(") {
        return true;
    }
    // drugi argument: przed przecinkiem stoi pierwszy napis, a przed nim `tr(`
    let Some(b) = b.strip_suffix(',').and_then(|b| b.trim_end().strip_suffix('"')) else { return false };
    literals_start(b).is_some_and(|i| { let head = b[..i].trim_end(); head.ends_with("tr(") || head.ends_with("trf!(") })
}

/// Miejsce cudzysłowu otwierającego napis, który kończy się na końcu `b`.
fn literals_start(b: &str) -> Option<usize> {
    b.rmatch_indices('"').map(|(i, _)| i).find(|&i| b[..i].bytes().rev().take_while(|&c| c == b'\\').count() % 2 == 0)
}

/// Napisy z kodu: (miejsce otwierającego cudzysłowu, treść). Pomija komentarze i znaki w apostrofach.
fn literals(code: &str) -> Vec<(usize, &str)> {
    let (b, mut i, mut out) = (code.as_bytes(), 0, Vec::new());
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => i += code[i..].find('\n').unwrap_or(b.len() - i),
            b'\'' if b.get(i + 1) == Some(&b'"') => i += 2,
            b'r' if code[i + 1..].starts_with('"') || code[i + 1..].starts_with("#\"") => {
                let end = if b[i + 1] == b'#' { "\"#" } else { "\"" };
                let from = i + 1 + end.len();
                i = from + code[from..].find(end).unwrap_or(0) + end.len() - 1;
            }
            b'"' => {
                let mut j = i + 1;
                while j < b.len() && b[j] != b'"' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                out.push((i, &code[i + 1..j.min(b.len())]));
                i = j;
            }
            _ => {}
        }
        i += 1;
    }
    out
}
