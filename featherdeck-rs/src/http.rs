//! GET po HTTPS i POST z odpowiedzią na bieżąco (czat) przez WinHTTP. WinRT HttpClient nie uzgadnia TLS z częścią serwerów (np. Open-Meteo,
//! błąd 0x80072F8F), a WinHTTP z włączonym TLS 1.3 – tak jak curl i .NET – działa.

use std::{ffi::c_void, io, ops::Range, sync::mpsc::{Receiver, Sender, channel}};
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
        let session = open(local, 0)?;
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
        let status = status(&req)?;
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

unsafe fn open(local: bool, flags: u32) -> Result<Handle> {
    unsafe {
        let proxy = if local { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY };
        let session = Handle(WinHttpOpen(w!("Featherdeck/0.2"), proxy, PCWSTR::null(), PCWSTR::null(), flags));
        session.check()?;
        let protocols = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        WinHttpSetOption(Some(session.0), WINHTTP_OPTION_SECURE_PROTOCOLS, Some(&protocols.to_ne_bytes()))?;
        Ok(session)
    }
}

unsafe fn status(req: &Handle) -> Result<u32> {
    let (mut status, mut len) = (0u32, 4u32);
    unsafe {
        WinHttpQueryHeaders(
            req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _), &mut len, std::ptr::null_mut(),
        )?;
    }
    Ok(status)
}

// ------------------------------------------------------------------ odpowiedź na bieżąco

/// Co zgłosił WinHTTP (z własnego wątku) albo ktoś, kto przerywa zapytanie.
enum Note {
    Ready(usize),
    Failed(u32),
    Closed,
    Abort,
}

/// Przerywa zapytanie z innego wątku.
pub struct Abort(Sender<Note>);

impl Abort {
    pub fn now(&self) {
        let _ = self.0.send(Note::Abort);
    }
}

/// POST, którego odpowiedź czyta się w trakcie przychodzenia (`Read`). Asynchroniczny, bo czekającego zapytania synchronicznego
/// nie wolno zamknąć z innego wątku, a „Stop” ma je przerwać od razu.
pub struct Stream {
    req: Handle,
    _conn: Handle,
    _session: Handle,
    notes: Receiver<Note>,
    // WinHTTP używa obu buforów w tle, więc nie mogą zmienić miejsca ani zniknąć przed zamknięciem zapytania.
    body: Vec<u8>,
    buf: Box<[u8]>,
    have: Range<usize>,
    pub status: u32,
}

unsafe extern "system" fn note(_: *mut c_void, context: usize, status: u32, info: *mut c_void, len: u32) {
    let note = match status {
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE => Note::Ready(0),
        WINHTTP_CALLBACK_STATUS_READ_COMPLETE => Note::Ready(len as usize),
        WINHTTP_CALLBACK_STATUS_REQUEST_ERROR => Note::Failed(unsafe { (*(info as *const WINHTTP_ASYNC_RESULT)).dwError }),
        WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING => Note::Closed,
        _ => return,
    };
    if context == 0 {
        return; // sesja i połączenie
    }
    if matches!(note, Note::Closed) {
        // Ostatnie wywołanie, więc ono zwalnia nadajnik. Zwolniony przez odbiorcę znikał razem z kanałem w połowie `send`,
        // a następne zapytanie w tym samym miejscu pamięci potrafiło czekać bez końca.
        let _ = unsafe { Box::from_raw(context as *mut Sender<Note>) }.send(note);
    } else {
        let _ = unsafe { &*(context as *const Sender<Note>) }.send(note);
    }
}

impl Stream {
    /// `arm` dostaje przerywacz, zanim zacznie się czekanie. Przekierowania są wyłączone: klucz API z nagłówka poszedłby pod inny adres.
    pub fn post(to: &crate::chat::Server, path: &str, headers: &str, body: Vec<u8>, arm: impl FnOnce(Abort)) -> Result<Self> {
        unsafe {
            let session = open(to.near, WINHTTP_FLAG_ASYNC)?;
            WinHttpSetStatusCallback(session.0, Some(note), WINHTTP_CALLBACK_FLAG_ALL_NOTIFICATIONS, 0);
            WinHttpSetTimeouts(session.0, 10_000, 10_000, 60_000, 300_000)?; // model potrafi długo myśleć przed pierwszą literą
            let host = if to.host.contains(':') { format!("[{}]", to.host) } else { to.host.clone() }; // IPv6
            let conn = Handle(WinHttpConnect(session.0, &HSTRING::from(host), to.port, 0));
            conn.check()?;
            let flags = if to.https { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
            let req = Handle(WinHttpOpenRequest(conn.0, w!("POST"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
            req.check()?;
            let (tx, notes) = channel();
            arm(Abort(tx.clone()));
            let sender = Box::into_raw(Box::new(tx));
            let mut s = Self { req, _conn: conn, _session: session, notes, body, buf: vec![0; 8192].into(), have: 0..0, status: 0 };
            // Bez kontekstu nie przyszłoby `Closed`, na które czeka Drop.
            if let Err(e) = WinHttpSetOption(Some(s.req.0), WINHTTP_OPTION_CONTEXT_VALUE, Some(&(sender as usize).to_ne_bytes())) {
                let _ = Box::from_raw(sender).send(Note::Closed);
                return Err(e);
            }
            WinHttpSetOption(Some(s.req.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&(WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES).to_ne_bytes()))?;
            let headers: Vec<u16> = headers.encode_utf16().collect();
            let len = s.body.len() as u32;
            WinHttpSendRequest(s.req.0, Some(&headers), Some(s.body.as_ptr().cast()), len, len, sender as usize)?;
            s.wait()?;
            WinHttpReceiveResponse(s.req.0, std::ptr::null_mut())?;
            s.wait()?;
            s.body = Vec::new(); // obrazy w treści to nawet kilka MB
            s.status = status(&s.req)?;
            Ok(s)
        }
    }

    fn wait(&self) -> Result<usize> {
        match self.notes.recv() {
            Ok(Note::Ready(n)) => Ok(n),
            Ok(Note::Failed(code)) => Err(HRESULT::from_win32(code).into()),
            _ => Err(HRESULT::from_win32(ERROR_WINHTTP_OPERATION_CANCELLED).into()),
        }
    }
}

impl io::Read for Stream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.have.is_empty() {
            let read = unsafe { WinHttpReadData(self.req.0, self.buf.as_mut_ptr().cast(), self.buf.len() as u32, std::ptr::null_mut()) };
            self.have = 0..read.and_then(|_| self.wait()).map_err(io::Error::other)?;
        }
        let n = self.have.len().min(out.len());
        out[..n].copy_from_slice(&self.buf[self.have.start..][..n]);
        self.have.start += n;
        Ok(n)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        drop(std::mem::replace(&mut self.req, Handle(std::ptr::null_mut())));
        while !matches!(self.notes.recv(), Ok(Note::Closed)) {}
    }
}

struct Handle(*mut c_void);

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
