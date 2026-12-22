//! Obrazy do wysłania: wczytanie z pliku albo schowka, pomniejszenie i JPEG (WIC). Pełny obraz znika zaraz po przerobieniu.

use crate::lang::tr;
use std::sync::Arc;
use windows::{
    Security::Cryptography::CryptographicBuffer, Win32::Foundation::*, Win32::Graphics::Gdi::{HBITMAP, HPALETTE}, Win32::Graphics::Imaging::*,
    Win32::System::Com::{StructuredStorage::*, *}, Win32::System::DataExchange::*, Win32::System::Memory::*, Win32::System::Ole::*,
    Win32::UI::Shell::{Common::COMDLG_FILTERSPEC, *}, core::*,
};

/// Dłuższy bok wysyłanego obrazu; większe modele i tak pomniejszają u siebie.
const MAX_SIDE: u32 = 1568;
/// Krótszy bok miniatury: 96 punktów przy skali 200%.
const THUMB: u32 = 192;
const KINDS: [&str; 11] = ["png", "jpg", "jpeg", "jfif", "webp", "bmp", "gif", "tif", "tiff", "heic", "avif"];

#[derive(Clone)]
pub struct Image {
    /// Pusty, gdy obraz jest za daleko w rozmowie (`Talk::forget`): zostaje wtedy sama miniatura.
    pub jpeg: Arc<Vec<u8>>,
    /// Szerokość, wysokość i piksele BGRA.
    pub thumb: Arc<(u32, u32, Vec<u8>)>,
}

pub fn is_image(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| KINDS.iter().any(|k| e.eq_ignore_ascii_case(k)))
}

pub fn base64(bytes: &[u8]) -> String {
    CryptographicBuffer::CreateFromByteArray(bytes).and_then(|b| CryptographicBuffer::EncodeToBase64String(&b)).map(|s| s.to_string()).unwrap_or_default()
}

fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

pub fn from_file(path: &str) -> Result<Image> {
    unsafe { decoded(wic()?.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?) }
}

fn decoded(dec: IWICBitmapDecoder) -> Result<Image> {
    unsafe {
        let frame = dec.GetFrame(0)?;
        // Zdjęcia z telefonu leżą w pliku bokiem, a obrót jest tylko w opisie.
        let turn = frame.GetMetadataQueryReader().ok().and_then(|q| {
            let mut v = PROPVARIANT::default();
            q.GetMetadataByName(w!("System.Photo.Orientation"), &mut v).ok()?;
            u16::try_from(&v).ok()
        });
        let turn = match turn {
            Some(3) => WICBitmapTransformRotate180,
            Some(6) => WICBitmapTransformRotate90,
            Some(8) => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        encode(&frame.cast()?, turn)
    }
}

unsafe fn scaled(wic: &IWICImagingFactory, src: &IWICBitmapSource, k: impl Fn(f32, f32) -> f32) -> Result<IWICBitmapScaler> {
    unsafe {
        let (mut w, mut h) = (0, 0);
        src.GetSize(&mut w, &mut h)?;
        let k = k(w as f32, h as f32).min(1.0);
        let s = wic.CreateBitmapScaler()?;
        s.Initialize(src, ((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1), WICBitmapInterpolationModeFant)?;
        Ok(s)
    }
}

/// Rozmiar i piksele BGRA pomnożone przez krycie.
unsafe fn pixels(wic: &IWICImagingFactory, src: &IWICBitmapSource) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0, 0);
        conv.GetSize(&mut w, &mut h)?;
        let mut px = vec![0; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        Ok((w, h, px))
    }
}

fn encode(src: &IWICBitmapSource, turn: WICBitmapTransformOptions) -> Result<Image> {
    unsafe {
        let wic = wic()?;
        // Najpierw pomniejszenie, bo obracanie trzyma w pamięci cały obraz.
        let small = scaled(&wic, src, |w, h| MAX_SIDE as f32 / w.max(h))?;
        let turned = wic.CreateBitmapFlipRotator()?;
        turned.Initialize(&small, turn)?;
        let (w, h, mut px) = pixels(&wic, &turned.cast()?)?;
        // JPEG nie zna przezroczystości: pod spodem biel, jak na kartce.
        for p in px.chunks_exact_mut(4) {
            let rest = 255 - p[3];
            p.iter_mut().for_each(|v| *v = v.saturating_add(rest));
        }
        let flat = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGR, w * 4, &px)?;
        drop(px);
        let thumb = pixels(&wic, &scaled(&wic, &flat.cast()?, |w, h| THUMB as f32 / w.min(h))?.cast()?)?;

        let out = SHCreateMemStream(None).ok_or(E_OUTOFMEMORY)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        enc.Initialize(&out, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        enc.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or(E_FAIL)?;
        frame.Initialize(options.as_ref())?; // domyślna jakość WIC to 0,9
        frame.SetSize(w, h)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&flat, &format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        frame.WriteSource(&conv, std::ptr::null())?;
        frame.Commit()?;
        enc.Commit()?;

        let mut len = 0;
        out.Seek(0, STREAM_SEEK_CUR, Some(&mut len))?;
        out.Seek(0, STREAM_SEEK_SET, None)?;
        let mut jpeg = vec![0u8; len as usize];
        let mut read = 0;
        out.Read(jpeg.as_mut_ptr().cast(), jpeg.len() as u32, Some(&mut read)).ok()?;
        if read as usize != jpeg.len() || jpeg.is_empty() {
            return Err(E_FAIL.into());
        }
        Ok(Image { jpeg: Arc::new(jpeg), thumb: Arc::new(thumb) })
    }
}

pub enum Pasted {
    /// Pliki skopiowane w Eksploratorze.
    Files(Vec<String>),
    Image(Result<Image>),
}

/// Obraz albo pliki ze schowka. Schowek jest zamykany przed przerabianiem, żeby nie blokować innych programów.
pub fn from_clipboard(hwnd: HWND) -> Option<Pasted> {
    unsafe {
        let png = RegisterClipboardFormatW(w!("PNG")); // przeglądarki; zachowuje przezroczystość
        let has = |f: u32| f != 0 && IsClipboardFormatAvailable(f).is_ok();
        let kind = [CF_HDROP.0 as u32, png, CF_BITMAP.0 as u32].into_iter().find(|&f| has(f))?;
        crate::tools::open_clipboard(hwnd).ok()?;
        let got = GetClipboardData(kind).ok().and_then(|data| -> Option<Box<dyn FnOnce() -> Pasted>> {
            if kind == CF_HDROP.0 as u32 {
                let files = crate::tools::files_in(HDROP(data.0));
                return Some(Box::new(|| Pasted::Files(files)));
            }
            if kind == CF_BITMAP.0 as u32 {
                let copy = wic().and_then(|w| w.CreateBitmapFromHBITMAP(HBITMAP(data.0), HPALETTE::default(), WICBitmapIgnoreAlpha));
                return Some(Box::new(|| Pasted::Image(copy.and_then(|c| encode(&c.cast()?, WICBitmapTransformRotate0)))));
            }
            let mem = HGLOBAL(data.0);
            let p = GlobalLock(mem) as *const u8;
            let copy = if p.is_null() { None } else { SHCreateMemStream(Some(std::slice::from_raw_parts(p, GlobalSize(mem)))) };
            let _ = GlobalUnlock(mem);
            let copy = copy?;
            Some(Box::new(move || Pasted::Image(wic().and_then(|w| w.CreateDecoderFromStream(&copy, std::ptr::null(), WICDecodeMetadataCacheOnDemand)).and_then(decoded))))
        });
        let _ = CloseClipboard();
        got.map(|make| make())
    }
}

pub const PICK_ARG: &str = "--pick-images";

/// Systemowe okno wyboru plików w osobnym, krótkim procesie (`PICK_ARG`): ładuje rozszerzenia Eksploratora, które zostałyby
/// w pamięci wyspy na zawsze. Wybrane ścieżki wypisuje na wyjście.
pub fn pick() {
    use std::io::Write;
    crate::lang::reload(); // osobny proces
    unsafe {
        let _ = OleInitialize(None);
        let files = (|| -> Result<Vec<String>> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
            let spec = HSTRING::from(KINDS.map(|k| format!("*.{k}")).join(";"));
            let kind = HSTRING::from(tr("Obrazy", "Images"));
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(kind.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }])?;
            d.SetTitle(&HSTRING::from(tr("Wybierz obrazy", "Choose images")))?;
            d.Show(None)?;
            let list = d.GetResults()?;
            (0..list.GetCount()?).map(|i| {
                let name = list.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = name.to_string().unwrap_or_default();
                CoTaskMemFree(Some(name.0.cast()));
                Ok(path)
            }).collect()
        })();
        // Ostatni klik był w tym oknie, więc tylko ten proces może oddać wyspie prawo do klawiatury.
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY);
        let _ = std::io::stdout().write_all(files.unwrap_or_default().join("\n").as_bytes());
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// 24-bitowy BMP: lewa połowa czerwona, prawa niebieska.
    pub fn bmp(w: u32, h: u32) -> Vec<u8> {
        let row = (w * 3).next_multiple_of(4) as usize;
        let mut out = b"BM".to_vec();
        for v in [54 + (row * h as usize) as u32, 0, 54, 40, w, h, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
            out.extend(v.to_le_bytes());
        }
        let mut line = vec![0; row];
        for x in 0..w as usize {
            line[x * 3..x * 3 + 3].copy_from_slice(if x < w as usize / 2 { &[0, 0, 255] } else { &[255, 0, 0] });
        }
        for _ in 0..h {
            out.extend(&line);
        }
        out
    }

    pub fn sample(w: u32, h: u32) -> Image {
        unsafe {
            let _ = CoIncrementMTAUsage();
            decoded(wic().unwrap().CreateDecoderFromStream(&SHCreateMemStream(Some(&bmp(w, h))).unwrap(), std::ptr::null(), WICDecodeMetadataCacheOnDemand).unwrap()).unwrap()
        }
    }

    fn back(jpeg: &[u8]) -> (u32, u32, Vec<u8>) {
        unsafe {
            let wic = wic().unwrap();
            let dec = wic.CreateDecoderFromStream(&SHCreateMemStream(Some(jpeg)).unwrap(), std::ptr::null(), WICDecodeMetadataCacheOnDemand).unwrap();
            pixels(&wic, &dec.GetFrame(0).unwrap().cast().unwrap()).unwrap()
        }
    }

    #[test]
    fn pomniejsza_i_koduje() {
        let i = sample(4000, 1000);
        assert_eq!(&i.jpeg[..3], [0xFF, 0xD8, 0xFF]);
        let (w, h, px) = back(&i.jpeg);
        assert_eq!((w, h), (1568, 392));
        let at = |x: usize| &px[(200 * w as usize + x) * 4..][..3];
        assert!(at(100)[2] > 200 && at(100)[0] < 60 && at(1400)[0] > 200 && at(1400)[2] < 60, "kolory i strony bez zmian");
        assert_eq!((i.thumb.0, i.thumb.1, i.thumb.2.len()), (768, 192, 768 * 192 * 4));
        assert_eq!(back(&sample(30, 7).jpeg).0, 30, "małego nie powiększa");
    }

    #[test]
    fn zdjecie_z_telefonu_stoi_a_tlo_pod_przezroczystym_jest_biale() {
        unsafe {
            let _ = CoIncrementMTAUsage();
            // Ten sam JPEG z dopisanym EXIF „obrót 6”: góra zdjęcia jest po lewej stronie pliku.
            let flat = sample(80, 40).jpeg;
            let exif = b"\xFF\xE1\x00\x22Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
            let photo = [&flat[..2], exif, &flat[2..]].concat();
            let dec = wic().unwrap().CreateDecoderFromStream(&SHCreateMemStream(Some(&photo)).unwrap(), std::ptr::null(), WICDecodeMetadataCacheOnDemand).unwrap();
            let (w, h, px) = back(&decoded(dec).unwrap().jpeg);
            assert_eq!((w, h), (40, 80));
            assert!(px[(5 * 40 + 20) * 4 + 2] > 200 && px[(75 * 40 + 20) * 4] > 200, "czerwona połowa u góry");

            let clear = wic().unwrap().CreateBitmapFromMemory(8, 8, &GUID_WICPixelFormat32bppBGRA, 32, &[0; 256]).unwrap();
            assert!(back(&encode(&clear.cast().unwrap(), WICBitmapTransformRotate0).unwrap().jpeg).2.iter().all(|&v| v > 250));
        }
    }

    #[test]
    fn rozpoznaje_obrazy_i_koduje_base64() {
        assert!(is_image(r"C:\a b\Zdjęcie.JPG") && is_image("x.webp") && !is_image("x.txt") && !is_image("png") && !is_image(""));
        assert_eq!(base64(b"Featherdeck"), "RmVhdGhlcmRlY2s=");
        assert!(from_file(r"C:\Windows\win.ini").is_err() && from_file(r"C:\nie ma\x.png").is_err());
    }
}
