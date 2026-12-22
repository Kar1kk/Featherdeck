//! GET po HTTPS przez WinHTTP. WinRT HttpClient nie uzgadnia TLS z częścią serwerów (np. Open-Meteo,
//! błąd 0x80072F8F), a WinHTTP z włączonym TLS 1.3 – tak jak curl i .NET – działa.

use windows::{Win32::Foundation::E_FAIL, Win32::Networking::WinHttp::*, core::*};

pub fn get(host: &str, path: &str) -> Result<String> {
    fetch(host, INTERNET_DEFAULT_HTTPS_PORT, path, true, false)
}

/// Program na tym komputerze: `addr` to „127.0.0.1:port”. Jego certyfikat jest samopodpisany, więc nie jest sprawdzany,
/// i tylko dlatego adres spoza komputera jest odrzucany.
pub fn local(addr: &str, path: &str, https: bool) -> Result<String> {
    let port = addr.strip_prefix("127.0.0.1:").and_then(|p| p.parse().ok()).ok_or_else(|| Error::new(E_FAIL, "to nie jest adres lokalny"))?;
    fetch("127.0.0.1", port, path, https, true)
}

fn fetch(host: &str, port: u16, path: &str, https: bool, local: bool) -> Result<String> {
    unsafe {
        let proxy = if local { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY };
        let session = Handle(WinHttpOpen(w!("Featherdeck/0.2"), proxy, PCWSTR::null(), PCWSTR::null(), 0));
        session.check()?;
        let protocols = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        WinHttpSetOption(Some(session.0), WINHTTP_OPTION_SECURE_PROTOCOLS, Some(&protocols.to_ne_bytes()))?;
        let wait = if local { 2_000 } else { 10_000 };
        WinHttpSetTimeouts(session.0, wait, wait, wait, wait * 3 / 2)?;
        let conn = Handle(WinHttpConnect(session.0, &HSTRING::from(host), port, 0));
        conn.check()?;
        let flags = if https { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let req = Handle(WinHttpOpenRequest(conn.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        req.check()?;
        if local && https {
            let any = SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_CN_INVALID | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE;
            WinHttpSetOption(Some(req.0), WINHTTP_OPTION_SECURITY_FLAGS, Some(&any.to_ne_bytes()))?;
        }
        WinHttpSendRequest(req.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())?;
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _), &mut len, std::ptr::null_mut(),
        )?;
        if status != 200 {
            return Err(Error::new(E_FAIL, format!("HTTP {status}")));
        }
        let mut body = Vec::new();
        loop {
            let mut buf = [0u8; 8192];
            let mut read = 0;
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read)?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
        }
        String::from_utf8(body).map_err(|_| Error::new(E_FAIL, "odpowiedź nie jest UTF-8"))
    }
}

struct Handle(*mut std::ffi::c_void);

impl Handle {
    fn check(&self) -> Result<()> {
        if self.0.is_null() { Err(Error::from_thread()) } else { Ok(()) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}
