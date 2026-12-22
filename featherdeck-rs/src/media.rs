//! Multimedia z systemowego sterowania odtwarzaniem (GSMTC). Działa w osobnym wątku: zdarzenia Windows
//! (zmiana utworu, pauza, pozycja) aktualizują stan i wysyłają oknu WM_MEDIA – nic nie jest odpytywane.

use std::sync::{Arc, LazyLock, Mutex, atomic::{AtomicIsize, Ordering}, mpsc};
use std::time::{Duration, Instant};
use windows::{
    Foundation::TypedEventHandler,
    Media::Control::*,
    Win32::Foundation::*, Win32::Graphics::Imaging::*, Win32::System::Com::*, Win32::System::WinRT::*,
    Win32::UI::WindowsAndMessaging::PostMessageW, core::*,
};

pub const WM_MEDIA: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 10;
const COVER_PX: u32 = 128;

pub struct Cover {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>, // BGRA, premultiplied
}

#[derive(Clone, Default)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub lyrics: Option<Arc<crate::lyrics::Lyrics>>,
    pub playing: bool,
    pub position: i64, // jednostki 100 ns
    pub end: i64,
    pub updated: i64, // UTC w jednostkach FILETIME, kiedy `position` była aktualna
    pub cover: Option<Arc<Cover>>,
    pub cover_id: u64,
    pub accent: Option<[f32; 3]>,
    /// Tempo odtwarzania, np. 1.5 przy przyspieszonym filmie; None = zwykłe.
    pub rate: Option<f64>,
}

impl Media {
    /// Bieżąca pozycja: przy odtwarzaniu dolicza czas od ostatniej aktualizacji.
    pub fn position_at(&self, now: i64) -> i64 {
        let p = if self.playing && self.updated > 0 { self.position + ((now - self.updated).max(0) as f64 * self.speed()) as i64 } else { self.position };
        p.clamp(0, self.end.max(0))
    }

    pub fn speed(&self) -> f64 {
        self.rate.filter(|r| r.is_finite() && *r > 0.0).unwrap_or(1.0)
    }
}

pub enum Cmd {
    Toggle,
    Next,
    Prev,
}

pub static STATE: LazyLock<Mutex<Media>> = LazyLock::new(Default::default);
static HWND_VAL: AtomicIsize = AtomicIsize::new(0);
// Bieżąca sesja i tokeny jej zdarzeń (do odpięcia przy zmianie sesji).
static SESSION: Mutex<Option<(GlobalSystemMediaTransportControlsSession, [i64; 3])>> = Mutex::new(None);

pub fn start(hwnd: HWND) -> mpsc::Sender<Cmd> {
    HWND_VAL.store(hwnd.0 as isize, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Err(e) = worker(rx) {
            crate::log(&format!("Multimedia: {e}"));
        }
    });
    tx
}

fn worker(rx: mpsc::Receiver<Cmd>) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
    let m = mgr.clone();
    mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        attach(&m);
        Ok(())
    }))?;
    attach(&mgr);
    for cmd in rx {
        let Some(s) = SESSION.lock().unwrap().as_ref().map(|(s, _)| s.clone()) else { continue };
        let op = match cmd {
            Cmd::Toggle => s.TryTogglePlayPauseAsync(),
            Cmd::Next => s.TrySkipNextAsync(),
            Cmd::Prev => s.TrySkipPreviousAsync(),
        };
        let _ = op.and_then(|op| op.join());
    }
    Ok(())
}

fn attach(mgr: &GlobalSystemMediaTransportControlsSessionManager) {
    static ATTACH: Mutex<()> = Mutex::new(());
    let _one = ATTACH.lock().unwrap();
    let old = SESSION.lock().unwrap().take();
    if let Some((old, [a, b, c])) = old {
        let _ = old.RemoveMediaPropertiesChanged(a);
        let _ = old.RemovePlaybackInfoChanged(b);
        let _ = old.RemoveTimelinePropertiesChanged(c);
    }
    if let Ok(s) = mgr.GetCurrentSession() {
        let tokens = [
            s.MediaPropertiesChanged(&TypedEventHandler::new(|_, _| { refresh(true); Ok(()) })),
            s.PlaybackInfoChanged(&TypedEventHandler::new(|_, _| { refresh(false); Ok(()) })),
            s.TimelinePropertiesChanged(&TypedEventHandler::new(|_, _| { refresh(false); Ok(()) })),
        ];
        *SESSION.lock().unwrap() = Some((s, tokens.map(|t| t.unwrap_or(0))));
    }
    refresh(true);
}

/// Zdarzenia przychodzą równolegle: odczyt i zapis idą po kolei, żeby starszy odczyt nie nadpisał nowszego.
/// `cover`: okładka mogła się zmienić także przy tym samym tytule, bo przeglądarki podają ją chwilę po nim.
fn refresh(cover: bool) {
    static REFRESH: Mutex<()> = Mutex::new(());
    let _one = REFRESH.lock().unwrap();
    let session = SESSION.lock().unwrap().as_ref().map(|(s, _)| s.clone());
    let prev = STATE.lock().unwrap().clone();
    // Numer rośnie przez cały czas działania: wyspa po nim poznaje, czy ma już tę okładkę.
    let mut next = Media { cover_id: prev.cover_id, ..Default::default() };
    if let Some(s) = &session {
        if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|op| op.join()) {
            next.title = p.Title().map(|t| t.to_string()).unwrap_or_default();
            next.artist = p.Artist().map(|t| t.to_string()).unwrap_or_default();
            next.album = p.AlbumTitle().map(|t| t.to_string()).unwrap_or_default();
            let same = prev.title == next.title && prev.artist == next.artist && prev.cover.is_some();
            let new = if same && !cover { None } else { p.Thumbnail().ok().and_then(|t| decode_cover(&t).ok()) };
            match new {
                Some(c) if !prev.cover.as_ref().is_some_and(|old| old.pixels == c.pixels) => {
                    next.accent = accent(&c.pixels);
                    next.cover = Some(Arc::new(c));
                    next.cover_id += 1;
                }
                None if !same => {}
                _ => (next.cover, next.accent) = (prev.cover, prev.accent),
            }
        }
        if let Ok(i) = s.GetPlaybackInfo() {
            next.playing = i.PlaybackStatus() == Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
            next.rate = i.PlaybackRate().and_then(|r| r.Value()).ok();
        }
        if let Ok(t) = s.GetTimelineProperties() {
            let start = t.StartTime().map(|x| x.Duration).unwrap_or(0);
            next.position = t.Position().map(|x| x.Duration).unwrap_or(0) - start;
            next.end = t.EndTime().map(|x| x.Duration).unwrap_or(0) - start;
            next.updated = t.LastUpdatedTime().map(|x| x.UniversalTime).unwrap_or(0);
        }
    }
    {
        let mut s = STATE.lock().unwrap();
        // Tekst mógł dojść z wątku pobierania już po odczycie powyżej, więc bierzemy go dopiero przy zapisie.
        if s.title == next.title && s.artist == next.artist {
            next.lyrics = s.lyrics.clone();
        }
        *s = next.clone();
    }
    notify();
    // Po zapisie: wątek pobierania sprawdza, czy w STATE jest jeszcze ten sam utwór.
    if next.title.is_empty() {
        *REQUESTED.lock().unwrap() = Default::default();
    } else if next.lyrics.is_none() && next.end > 0 {
        request_lyrics(&next);
    }
}

fn notify() {
    let hwnd = HWND(HWND_VAL.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_MEDIA, WPARAM(0), LPARAM(0));
    }
}

const LYRICS_RETRY: Duration = Duration::from_secs(60);
/// Utwór, o którego tekst już prosiliśmy; po błędzie sieci także czas, od którego wolno spróbować ponownie.
static REQUESTED: Mutex<(String, Option<Instant>)> = Mutex::new((String::new(), None));

/// Pobiera tekst w osobnym wątku – raz na utwór, choć zdarzenia przychodzą seriami.
fn request_lyrics(m: &Media) {
    let key = format!("{}\n{}", m.artist, m.title);
    {
        let mut last = REQUESTED.lock().unwrap();
        if last.0 == key && last.1.is_none_or(|t| Instant::now() < t) {
            return;
        }
        *last = (key.clone(), None);
    }
    let (title, artist, album, secs) = (m.title.clone(), m.artist.clone(), m.album.clone(), m.end / 10_000_000);
    std::thread::spawn(move || {
        let l = match crate::lyrics::fetch(&title, &artist, &album, secs) {
            Ok(Some(l)) => l,
            Ok(None) => return,
            Err(e) => {
                crate::log(&format!("LRCLIB: {e}"));
                let mut last = REQUESTED.lock().unwrap();
                if last.0 == key {
                    last.1 = Some(Instant::now() + LYRICS_RETRY);
                }
                return;
            }
        };
        let mut s = STATE.lock().unwrap();
        if s.title == title && s.artist == artist {
            s.lyrics = Some(Arc::new(l));
            drop(s);
            notify();
        }
    });
}

/// Okładka z WinRT → WIC → BGRA (premultiplied), krótszy bok 128 px. Proporcje zostają, bo miniatury filmów nie są kwadratowe.
fn decode_cover(thumb: &windows::Storage::Streams::IRandomAccessStreamReference) -> Result<Cover> {
    let stream = thumb.OpenReadAsync()?.join()?;
    unsafe {
        let istream: IStream = CreateStreamOverRandomAccessStream(&stream)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let frame = wic.CreateDecoderFromStream(&istream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let k = COVER_PX as f32 / w.min(h).max(1) as f32;
        let [w, h] = [w, h].map(|x| ((x as f32 * k).round() as u32).clamp(COVER_PX, 4 * COVER_PX));
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok(Cover { w, h, pixels })
    }
}

/// Kolor akcentu z okładki: dominujący nasycony odcień (12 przedziałów barwy), rozjaśniony tak,
/// żeby był czytelny na czarnym tle. Szara okładka → None (wtedy akcent biały).
pub fn accent(bgra: &[u8]) -> Option<[f32; 3]> {
    let mut buckets = [(0f32, [0f32; 3]); 12];
    let mut count = 0;
    for px in bgra.chunks_exact(4) {
        if px[3] < 128 {
            continue;
        }
        count += 1;
        let (r, g, b) = (px[2] as f32 / 255.0, px[1] as f32 / 255.0, px[0] as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        if sat < 0.25 || max < 0.2 {
            continue;
        }
        let d = max - min;
        let hue = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        let i = ((hue * 2.0) as usize).min(11);
        let w = sat * max;
        buckets[i].0 += w;
        for (acc, c) in buckets[i].1.iter_mut().zip([r, g, b]) {
            *acc += c * w;
        }
    }
    let (w, sum) = buckets.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    if count == 0 || w < count as f32 * 0.03 {
        return None;
    }
    let mut c = sum.map(|x| x / w);
    let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    const MIN_Y: f32 = 0.35;
    if y < MIN_Y {
        let k = (MIN_Y - y) / (1.0 - y);
        c = c.map(|x| x + (1.0 - x) * k);
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(b: u8, g: u8, r: u8) -> Vec<u8> {
        [b, g, r, 255].repeat(64)
    }

    #[test]
    fn akcent_z_okladki() {
        let red = accent(&fill(10, 10, 200)).unwrap();
        assert!(red[0] > red[1] && red[0] > red[2], "czerwony: {red:?}");
        let dark_blue = accent(&fill(90, 10, 10)).unwrap();
        assert!(0.2126 * dark_blue[0] + 0.7152 * dark_blue[1] + 0.0722 * dark_blue[2] >= 0.34, "rozjaśniony: {dark_blue:?}");
        assert!(accent(&fill(128, 128, 128)).is_none(), "szary bez akcentu");
    }

    #[test]
    fn pozycja_dolicza_czas() {
        let m = Media { playing: true, position: 10, end: 100, updated: 1000, ..Default::default() };
        assert_eq!(m.position_at(1050), 60);
        assert_eq!(m.position_at(5000), 100);
        assert_eq!(Media { rate: Some(1.5), ..m.clone() }.position_at(1050), 85);
        assert_eq!(Media { rate: Some(0.0), ..m.clone() }.position_at(1050), 60);
        assert_eq!(Media { playing: false, ..m }.position_at(5000), 10);
    }
}
