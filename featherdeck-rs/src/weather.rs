//! Pogoda z Open-Meteo (bez klucza) dla współrzędnych z ustawień wyspy C# (`%APPDATA%\Featherdeck\settings.json`).
//! Pobierana w tle przy rozwijaniu karty, najwyżej raz na 30 minut.

use crate::lang::tr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::{
    Data::Json::*, Win32::Foundation::*, Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const WM_WEATHER: u32 = WM_APP + 11;
const EVERY: Duration = Duration::from_secs(30 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Default, PartialEq)]
pub struct Weather {
    pub temp: f64,
    pub code: i32,
    pub day: bool, // słońce nad horyzontem
    pub hours: Vec<Hour>,
}

#[derive(Clone, PartialEq)]
pub struct Hour {
    pub hour: String, // „20:00”
    pub temp: f64,
    pub code: i32,
    pub day: bool,
}

pub static STATE: Mutex<Option<Weather>> = Mutex::new(None);
pub static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
/// Miejsce z ostatniego odczytu ustawień.
static PLACE: Mutex<Option<(f64, f64)>> = Mutex::new(None);

/// Ustawienia się zmieniły: nowe miejsce unieważnia pogodę i czekanie na następne pobranie.
pub fn reload(hwnd: HWND) {
    let place = location();
    if std::mem::replace(&mut *PLACE.lock().unwrap(), place) == place {
        return;
    }
    *STATE.lock().unwrap() = None;
    *NEXT.lock().unwrap() = None;
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_WEATHER, WPARAM(0), LPARAM(0));
    }
    refresh(hwnd);
}

pub fn refresh(hwnd: HWND) {
    {
        let mut next = NEXT.lock().unwrap();
        if next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        *next = Some(Instant::now() + EVERY);
    }
    let place = location();
    *PLACE.lock().unwrap() = place;
    let Some((lat, lon)) = place else { return };
    let hwnd = hwnd.0 as usize; // HWND nie jest Send
    std::thread::spawn(move || match download(lat, lon) {
        _ if *PLACE.lock().unwrap() != place => {} // w trakcie pobierania zmieniono miejsce
        Ok(w) => {
            *STATE.lock().unwrap() = Some(w);
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_WEATHER, WPARAM(0), LPARAM(0));
            }
        }
        Err(e) => {
            crate::log(&format!("Open-Meteo: {e}"));
            *NEXT.lock().unwrap() = Some(Instant::now() + RETRY);
        }
    });
}

fn location() -> Option<(f64, f64)> {
    let path = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join(r"Featherdeck\settings.json");
    let text = std::fs::read_to_string(path).ok()?;
    let o = JsonObject::Parse(&HSTRING::from(text.trim_start_matches('\u{feff}'))).ok()?;
    let w = o.GetNamedObject(h!("Widgets")).ok()?;
    let (lat, lon) = (w.GetNamedNumber(h!("WeatherLat")).ok()?, w.GetNamedNumber(h!("WeatherLon")).ok()?);
    (lat != 0.0 || lon != 0.0).then_some((lat, lon))
}

fn download(lat: f64, lon: f64) -> Result<Weather> {
    let path = format!(
        "/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code,is_day\
         &hourly=temperature_2m,weather_code,is_day&forecast_hours=7&timezone=auto"
    );
    parse(&crate::http::get("api.open-meteo.com", &path)?)
}

fn parse(body: &str) -> Result<Weather> {
    let o = JsonObject::Parse(&HSTRING::from(body))?;
    let cur = o.GetNamedObject(h!("current"))?;
    let hourly = o.GetNamedObject(h!("hourly"))?;
    let (times, temps, codes, days) = (
        hourly.GetNamedArray(h!("time"))?,
        hourly.GetNamedArray(h!("temperature_2m"))?,
        hourly.GetNamedArray(h!("weather_code"))?,
        hourly.GetNamedArray(h!("is_day"))?,
    );
    let mut hours = Vec::new();
    // Pierwsza godzina prognozy to bieżąca – tę pokazuje już „teraz”.
    for i in 1..times.Size()?.min(temps.Size()?).min(codes.Size()?).min(days.Size()?) {
        let t = times.GetStringAt(i)?.to_string(); // „2026-12-21T20:00”
        hours.push(Hour {
            hour: t.get(11..16).unwrap_or("").to_string(), temp: temps.GetNumberAt(i)?, code: codes.GetNumberAt(i)? as i32, day: days.GetNumberAt(i)? != 0.0,
        });
    }
    Ok(Weather { temp: cur.GetNamedNumber(h!("temperature_2m"))?, code: cur.GetNamedNumber(h!("weather_code"))? as i32, day: cur.GetNamedNumber(h!("is_day"))? != 0.0, hours })
}

/// Kody WMO z Open-Meteo.
pub fn describe(code: i32) -> &'static str {
    match code {
        0 => tr("bezchmurnie", "clear sky"),
        1 => tr("przeważnie słonecznie", "mostly sunny"),
        2 => tr("częściowe zachmurzenie", "partly cloudy"),
        3 => tr("pochmurno", "cloudy"),
        45 | 48 => tr("mgła", "fog"),
        51..=57 => tr("mżawka", "drizzle"),
        61 | 63 | 80 | 81 => tr("deszcz", "rain"),
        65 | 82 => tr("ulewa", "heavy rain"),
        66 | 67 => tr("marznący deszcz", "freezing rain"),
        71..=77 | 85 | 86 => tr("śnieg", "snow"),
        95..=99 => tr("burza", "storm"),
        _ => "",
    }
}

pub fn icon(code: i32, day: bool) -> &'static str {
    use crate::icons::*;
    match code {
        0 | 1 if day => CLEAR_DAY,
        0 | 1 => BEDTIME,
        2 if day => PARTLY_CLOUDY_DAY,
        2 => PARTLY_CLOUDY_NIGHT,
        45 | 48 => FOGGY,
        51..=64 | 66 | 67 | 80 | 81 => RAINY,
        65 | 82 => RAINY_HEAVY,
        71..=77 | 85 | 86 => WEATHER_SNOWY,
        95..=99 => THUNDERSTORM,
        _ => CLOUD,
    }
}

pub fn deg(t: f64) -> String {
    let t = t.round();
    format!("{}°", if t == 0.0 { 0.0 } else { t }) // bez „-0°”
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odczyt_odpowiedzi() {
        let body = r#"{"current":{"temperature_2m":-0.4,"weather_code":3,"is_day":0},
            "hourly":{"time":["2026-12-21T19:00","2026-12-21T20:00","2026-12-21T21:00"],
            "temperature_2m":[-0.4,-1.2,-2.0],"weather_code":[3,71,0],"is_day":[0,0,1]}}"#;
        let w = parse(body).unwrap();
        assert_eq!((deg(w.temp), describe(w.code)), ("0°".to_string(), "pochmurno"));
        assert_eq!(w.hours.len(), 2);
        assert_eq!((w.hours[0].hour.as_str(), deg(w.hours[0].temp), w.hours[0].code), ("20:00", "-1°".to_string(), 71));
        assert!(!w.day && !w.hours[0].day && w.hours[1].day);
        assert_eq!((icon(0, true), icon(0, false)), (crate::icons::CLEAR_DAY, crate::icons::BEDTIME));
    }
}

#[cfg(test)]
mod siec {
    #[test]
    #[ignore = "wymaga sieci"]
    fn pobranie() {
        let w = super::download(52.2297, 21.0122).unwrap();
        assert!(!w.hours.is_empty());
    }
}

