//! Język interfejsu: polski albo angielski (`Language` w settings.json). Ta sama zasada co `Loc.Set` w oknie ustawień.
//! Teksty stoją w miejscu użycia: `tr("polski", "english")`, a z wstawkami `trf!("{n} dni", "{n} days")`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::{Win32::Globalization::GetUserDefaultUILanguage, core::h};

static EN: AtomicBool = AtomicBool::new(false);

pub fn en() -> bool {
    // Testy są po polsku, chyba że `JEZYK=en` (zrzuty po angielsku) albo test sam wybierze język dla swojego wątku.
    #[cfg(test)]
    return test::EN.get().unwrap_or_else(|| std::env::var("JEZYK").is_ok_and(|v| v == "en"));
    #[cfg(not(test))]
    EN.load(Relaxed)
}

pub fn tr(pl: &'static str, en_text: &'static str) -> &'static str {
    if en() { en_text } else { pl }
}

/// `format!` z osobnym wzorcem dla każdego języka.
macro_rules! trf {
    ($pl:literal, $en:literal $(, $a:expr)*) => {
        if $crate::lang::en() { format!($en $(, $a)*) } else { format!($pl $(, $a)*) }
    };
}
pub(crate) use trf;

/// „pl” i „en” wprost; reszta (auto, brak, zła wartość): polski przy polskim języku wyświetlania Windows, inaczej angielski.
fn english(setting: &str, ui_language: u16) -> bool {
    match setting {
        "pl" => false,
        "en" => true,
        _ => ui_language & 0x3ff != 0x15, // LANG_POLISH
    }
}

/// Start i zmiana ustawień.
pub fn reload() {
    let setting = crate::settings().and_then(|o| o.GetNamedString(h!("Language")).ok()).map(|s| s.to_string());
    EN.store(english(setting.as_deref().unwrap_or(""), unsafe { GetUserDefaultUILanguage() }), Relaxed);
}

#[cfg(test)]
pub mod test;
