//! Zsynchronizowane teksty piosenek z LRCLIB (lrclib.net, darmowe, bez klucza).
//! Wynik – także „brak tekstu” – trafia do pamięci podręcznej na dysku, więc każdy utwór pobiera się raz.

use std::path::PathBuf;
use windows::{Data::Json::*, Foundation::Uri, Web::Http::{HttpClient, HttpStatusCode}, core::*};

/// Linijki: (czas początku w jednostkach 100 ns, tekst), posortowane po czasie.
pub type Lyrics = Vec<(i64, String)>;

const NOT_FOUND_RETRY_DAYS: u64 = 7;

/// Ok(None) = tekstu nie ma; Err = błąd sieci, warto spróbować później.
pub fn fetch(title: &str, artist: &str, album: &str, duration_s: i64) -> Result<Option<Lyrics>> {
    let Some(dir) = cache_dir() else { return Ok(None) };
    let file = dir.join(format!("{:016x}.lrc", fnv(&format!("{artist}\n{title}").to_lowercase())));
    if let Ok(meta) = std::fs::metadata(&file) {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let fresh = meta.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age.as_secs() < NOT_FOUND_RETRY_DAYS * 86400);
        if !text.is_empty() || fresh {
            return Ok(Some(parse(&text)).filter(|l| !l.is_empty()));
        }
    }
    let found = download(title, artist, album, duration_s)?; // błąd sieci nie zapisuje „braku tekstu”
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&file, &found);
    Ok(Some(parse(&found)).filter(|l| !l.is_empty()))
}

/// Zwraca tekst LRC albo pusty napis, gdy LRCLIB go nie ma.
fn download(title: &str, artist: &str, album: &str, duration_s: i64) -> Result<String> {
    let http = HttpClient::new()?;
    http.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&HSTRING::from("Featherdeck/0.2"))?;
    let esc = |s: &str| Uri::EscapeComponent(&HSTRING::from(s)).map(|h| h.to_string());
    let get = |url: String| -> Result<Option<String>> {
        let resp = http.GetAsync(&Uri::CreateUri(&HSTRING::from(url))?)?.join()?;
        // „Nie ma” zapamiętujemy na tydzień, więc przeciążony serwer (429, 5xx) musi być błędem, a nie brakiem tekstu.
        if matches!(resp.StatusCode()?, HttpStatusCode::NotFound | HttpStatusCode::BadRequest) {
            return Ok(None);
        }
        resp.EnsureSuccessStatusCode()?;
        Ok(Some(resp.Content()?.ReadAsStringAsync()?.join()?.to_string()))
    };

    let url = format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}&album_name={}&duration={}",
        esc(artist)?, esc(title)?, esc(album)?, duration_s
    );
    if let Some(body) = get(url)? {
        if let Some(l) = JsonObject::Parse(&HSTRING::from(body)).ok().as_ref().and_then(synced) {
            return Ok(l);
        }
    }
    // Wyszukiwanie z oczyszczonym tytułem („… - Remastered 2011”, „(feat. …)”).
    let url = format!("https://lrclib.net/api/search?artist_name={}&track_name={}", esc(artist)?, esc(clean_title(title))?);
    if let Some(body) = get(url)? {
        if let Ok(list) = JsonArray::Parse(&HSTRING::from(body)) {
            if let Some(l) = closest(&list, duration_s) {
                return Ok(l);
            }
        }
    }
    Ok(String::new())
}

fn synced(o: &JsonObject) -> Option<String> {
    let v = o.GetNamedValue(h!("syncedLyrics")).ok()?;
    (v.ValueType().ok()? == JsonValueType::String).then(|| v.GetString().ok().map(|s| s.to_string())).flatten()
}

/// Tekst nagrania o najbliższej długości: wersja koncertowa albo remiks rozjeżdża się z muzyką.
fn closest(list: &JsonArray, duration_s: i64) -> Option<String> {
    (0..list.Size().ok()?)
        .filter_map(|i| list.GetObjectAt(i).ok())
        .filter_map(|o| Some((o.GetNamedNumber(h!("duration")).map_or(i64::MAX, |d| (d as i64).abs_diff(duration_s) as i64), synced(&o)?)))
        .min_by_key(|(off, _)| *off)
        .map(|(_, text)| text)
}

pub fn clean_title(t: &str) -> &str {
    let cut = [" - ", " (", " ["].iter().filter_map(|s| t.find(s)).min().unwrap_or(t.len());
    t[..cut].trim()
}

/// Format LRC: „[mm:ss.xx]tekst”, czasem kilka znaczników na linijkę.
pub fn parse(lrc: &str) -> Lyrics {
    let mut out = Vec::new();
    for line in lrc.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let tag = &stripped[..end];
            rest = &stripped[end + 1..];
            if let Some((m, s)) = tag.split_once(':') {
                if let (Ok(m), Ok(s)) = (m.parse::<i64>(), s.parse::<f64>()) {
                    times.push(m * 600_000_000 + (s * 10_000_000.0) as i64);
                }
            }
        }
        for t in times {
            out.push((t, rest.trim().to_string()));
        }
    }
    out.sort_by_key(|l| l.0);
    out
}

/// Indeks linijki śpiewanej w chwili `pos` (ostatnia, która już się zaczęła).
pub fn line_at(l: &Lyrics, pos: i64) -> Option<usize> {
    l.partition_point(|(t, _)| *t <= pos).checked_sub(1)
}

fn cache_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var("APPDATA").ok()?).join("Featherdeck").join("teksty"))
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nagranie_o_najblizszej_dlugosci() {
        let list = JsonArray::Parse(h!(r#"[{"duration":300,"syncedLyrics":"koncert"},{"duration":201.4,"syncedLyrics":null},{"syncedLyrics":"bez"},{"duration":203,"syncedLyrics":"album"}]"#)).unwrap();
        assert_eq!(closest(&list, 201).as_deref(), Some("album"));
        assert_eq!(closest(&JsonArray::new().unwrap(), 201), None);
    }

    #[test]
    fn parsuje_lrc() {
        let l = parse("[ar:X]\n[00:01.50]Pierwsza\n[00:10.00][01:00.00]Refren\n[00:05.00]\n");
        assert_eq!(l.len(), 4);
        assert_eq!(l[0], (15_000_000, "Pierwsza".into()));
        assert_eq!(l[1], (50_000_000, String::new()));
        assert_eq!(l[3], (600_000_000, "Refren".into()));
    }

    #[test]
    fn linijka_w_czasie() {
        let l = parse("[00:01.00]a\n[00:03.00]b");
        assert_eq!(line_at(&l, 0), None);
        assert_eq!(line_at(&l, 10_000_000), Some(0));
        assert_eq!(line_at(&l, 29_999_999), Some(0));
        assert_eq!(line_at(&l, 99_000_000), Some(1));
    }

    #[test]
    fn czysci_tytul() {
        assert_eq!(clean_title("Song Title - Remastered"), "Song Title");
        assert_eq!(clean_title("Song (feat. Someone) [Live]"), "Song");
        assert_eq!(clean_title("title"), "title");
    }
}
