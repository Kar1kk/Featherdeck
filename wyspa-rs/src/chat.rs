//! Czat na wyspie (wygląd w `chat/view.rs`): Gemma z lokalnej Ollamy albo Claude przez zainstalowane CLI (subskrypcja, bez klucza API).
//! Rozmowy są tylko w pamięci: przeżywają zwinięcie wyspy, ale nie zamknięcie Featherdecka.
//!
//! Każda odpowiedź ma własny wątek. Zdarzenia trafiają do `INBOX`, a okno wyspy odbiera je po WM_CHAT.

mod view;

pub use view::draw;

use crate::input::Field;
use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use windows::{Data::Json::*, Win32::Foundation::*, Win32::System::JobObjects::*, Win32::System::Threading::CREATE_NO_WINDOW,
    Win32::UI::WindowsAndMessaging::*, core::*};

const OLLAMA: &str = "127.0.0.1:11434";
const GEMMA: &str = "gemma4:12b";
const CLAUDE_MODEL: &str = "haiku";
/// Ile znaków rozmowy wysyłać (najnowsze wiadomości), ok. 4 tys. tokenów: mieści się w każdym kontekście i oszczędza limit Claude'a.
const MAX_HISTORY: usize = 12_000;
const SYSTEM: &str = "Jesteś asystentem w małym oknie czatu na pulpicie. Odpowiadaj w języku pytania, domyślnie po polsku. \
Pisz krótko: zwykle 1–4 zdania albo lista do 5 punktów zaczynających się od „- ”; dłużej tylko na wyraźną prośbę. \
Pisz zwykłym tekstem, bez Markdownu, tabel, nagłówków i LaTeX-a; wzory zapisuj znakami Unicode, np. x² + √2 ≤ 5. \
Gdy czegoś nie wiesz, powiedz to. Nie masz dostępu do internetu, plików ani narzędzi.";

// ---------- rozmowy ----------

/// Przyszło coś od modelu (wysyłane raz na opróżnienie `INBOX`).
pub const WM_CHAT: u32 = WM_APP + 26;
const MAX_DRAFT: usize = 8000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who {
    User,
    Model,
    Error,
}

pub struct Line {
    pub who: Who,
    pub text: String,
    /// Wysokość na ekranie razem z długością tekstu, dla której ją policzono: poza ekranem nie trzeba układać tekstu.
    pub height: Cell<(usize, f32)>,
}

impl Line {
    pub fn new(who: Who, text: impl Into<String>) -> Self {
        Self { who, text: text.into(), height: Cell::new((usize::MAX, 0.0)) }
    }
}

#[derive(Default)]
pub struct Talk {
    pub msgs: Vec<Line>,
    /// Numer ostatniego pytania: zdarzenia przerwanej odpowiedzi mogą przyjść już po nim.
    turn: u32,
    answer: Option<Handle>,
    /// Rozmowa sprzed „Nowej rozmowy”, do przywrócenia.
    old: Vec<Line>,
}

impl Talk {
    pub fn busy(&self) -> bool {
        self.answer.is_some()
    }

    pub fn can_restore(&self) -> bool {
        self.msgs.is_empty() && !self.old.is_empty()
    }

    /// Przerywa odpowiedź; to, co już przyszło, zostaje, a pusta znika.
    fn cancel(&mut self) {
        self.answer = None; // upuszczenie uchwytu zatrzymuje model
        self.turn += 1;
        self.msgs.pop_if(|m| m.who == Who::Model && m.text.is_empty());
    }

    /// Po błędzie bez odpowiedzi oddaje pytanie, żeby wróciło do pustego pola (`free`) i dało się je wysłać jeszcze raz.
    fn take(&mut self, turn: u32, e: Event, free: bool) -> Option<String> {
        if turn != self.turn {
            return None;
        }
        match e {
            Event::Delta(t) => {
                if let Some(m) = self.msgs.last_mut() {
                    m.text += &t;
                }
            }
            Event::Whole(_) => {}
            Event::Done(full) => {
                if let (Some(t), Some(m)) = (full, self.msgs.last_mut()) {
                    *m = Line::new(Who::Model, t);
                }
                self.cancel();
            }
            Event::Error(e) => {
                self.cancel();
                let question = self.msgs.pop_if(|m| free && m.who == Who::User).map(|m| m.text);
                self.msgs.push(Line::new(Who::Error, e));
                return question;
            }
        }
        None
    }
}

pub struct Chat {
    backend: Backend,
    pub draft: Field,
    talks: [Talk; 2],
    view: view::View,
}

/// Wszystko, co da się kliknąć w czacie.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Act {
    Backend(Backend),
    New,
    Restore,
    Stop,
    Copy(u16),
    Input,
    Send,
}

thread_local! {
    static CHAT: RefCell<Chat> = RefCell::new(Chat { backend: Backend::Gemma, draft: Field::new(MAX_DRAFT, true), talks: Default::default(), view: Default::default() });
}

static INBOX: Mutex<Vec<(Backend, u32, Event)>> = Mutex::new(Vec::new());

/// None, gdy stan jest właśnie używany wyżej na stosie.
pub fn with<R>(f: impl FnOnce(&mut Chat) -> R) -> Option<R> {
    CHAT.with(|c| c.try_borrow_mut().ok().map(|mut c| f(&mut c)))
}

pub fn click(a: Act, island: HWND) {
    let copy = with(|c| {
        match a {
            Act::Backend(b) => c.backend = b,
            Act::New => c.clear(),
            Act::Restore => c.restore(),
            Act::Send => c.submit(island),
            Act::Stop => c.cancel(),
            Act::Copy(i) => return c.talk().msgs.get(i as usize).map(|m| view::plain(&m.text).0),
            Act::Input => {}
        }
        if matches!(a, Act::Backend(_) | Act::New | Act::Send) {
            c.view.to_end();
        }
        None
    });
    if let Some(Some(t)) = copy {
        crate::tools::write_clipboard(island, &t);
    }
}

pub fn scroll(d: f32) {
    with(|c| c.view.scroll(d));
}

/// Przykładowa rozmowa do zrzutów i testów; `busy` = odpowiedź jeszcze przychodzi.
#[cfg(test)]
pub fn sample(backend: Backend, msgs: &[(Who, &str)], busy: bool, old: bool, draft: &str) {
    with(|c| {
        let line = |&(who, text): &(Who, &str)| Line::new(who, text);
        c.backend = backend;
        c.view = Default::default();
        c.draft.take();
        c.draft.insert(draft);
        c.talks[backend as usize] = Talk {
            msgs: msgs.iter().map(line).collect(), answer: busy.then(|| Handle(Arc::default())),
            old: if old { vec![Line::new(Who::User, "?")] } else { vec![] }, ..Default::default()
        };
    });
}

/// Czat właśnie się otwiera: widać najnowszą wiadomość.
pub fn to_end() {
    with(|c| c.view.to_end());
}

impl Chat {
    fn talk(&self) -> &Talk {
        &self.talks[self.backend as usize]
    }

    /// Wysyła szkic; w trakcie odpowiedzi nic nie robi, żeby Enter jej nie przerwał.
    fn submit(&mut self, island: HWND) {
        let (backend, talk) = (self.backend, &mut self.talks[self.backend as usize]);
        if talk.busy() || self.draft.text.trim().is_empty() {
            return;
        }
        talk.msgs.push(Line::new(Who::User, self.draft.take().trim()));
        let history = talk.msgs.iter().filter(|m| m.who != Who::Error).map(|m| Msg { user: m.who == Who::User, text: m.text.clone() }).collect();
        talk.msgs.push(Line::new(Who::Model, ""));
        talk.turn += 1;
        let (turn, island) = (talk.turn, island.0 as isize);
        talk.answer = Some(send(backend, history, move |e| {
            let mut inbox = INBOX.lock().unwrap();
            inbox.push((backend, turn, e));
            if inbox.len() == 1 {
                unsafe {
                    let _ = PostMessageW(Some(HWND(island as *mut _)), WM_CHAT, WPARAM(0), LPARAM(0));
                }
            }
        }));
    }

    fn cancel(&mut self) {
        self.talks[self.backend as usize].cancel();
    }

    /// Nowa rozmowa z wybranym modelem.
    fn clear(&mut self) {
        self.cancel();
        let talk = &mut self.talks[self.backend as usize];
        if !talk.msgs.is_empty() {
            talk.old = std::mem::take(&mut talk.msgs);
        }
    }

    fn restore(&mut self) {
        let talk = &mut self.talks[self.backend as usize];
        if talk.can_restore() {
            talk.msgs = std::mem::take(&mut talk.old);
        }
    }
}

/// Dopisuje do rozmów to, co przyszło od ostatniego razu.
pub fn pump() {
    let events = std::mem::take(&mut *INBOX.lock().unwrap());
    with(|c| {
        for (backend, turn, e) in events {
            let free = c.draft.text.is_empty();
            if let Some(question) = c.talks[backend as usize].take(turn, e, free) {
                c.draft.insert(&question);
            }
        }
    });
}

/// Koniec programu: żadna odpowiedź nie zostaje w tle.
pub fn stop() {
    with(|c| c.talks.iter_mut().for_each(Talk::cancel));
}

// ---------- odpowiedź ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Backend {
    Gemma,
    Claude,
}

#[derive(Clone, Debug)]
struct Msg {
    user: bool,
    text: String,
}

/// Po dowolnej liczbie `Delta` przychodzi dokładnie jedno `Done` albo `Error`; po anulowaniu nic więcej.
/// `Done` może nieść całą odpowiedź: gdy Claude ponawia zapytanie, kawałki bywają powtórzone albo urwane.
/// `Whole` to jej gotowa część od Claude'a (długa odpowiedź ma ich kilka); do rozmowy nie trafia.
#[derive(Clone, PartialEq, Debug)]
enum Event {
    Delta(String),
    Whole(String),
    Done(Option<String>),
    Error(String),
}

/// Co trzeba zamknąć, żeby przerwać blokujący odczyt.
enum Stop {
    Socket(TcpStream),
    Job(Job),
}

#[derive(Default)]
struct State {
    cancelled: bool,
    stop: Option<Stop>,
}

/// Upuszczenie uchwytu też przerywa odpowiedź.
#[must_use]
struct Handle(Arc<Mutex<State>>);

impl Handle {
    fn cancel(&self) {
        let mut s = self.0.lock().unwrap();
        s.cancelled = true;
        halt(s.stop.take());
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn halt(stop: Option<Stop>) {
    match stop {
        Some(Stop::Socket(s)) => _ = s.shutdown(Shutdown::Both),
        Some(Stop::Job(j)) => drop(j), // KILL_ON_JOB_CLOSE
        None => {}
    }
}

/// Jedna odpowiedź widziana z jej wątku.
struct Turn {
    state: Arc<Mutex<State>>,
    on_event: Box<dyn Fn(Event) + Send>,
}

impl Turn {
    /// false = anulowano, zdarzenie przepadło.
    fn emit(&self, e: Event) -> bool {
        let live = !self.state.lock().unwrap().cancelled;
        if live {
            (self.on_event)(e);
        }
        live
    }

    /// Anulowanie mogło przyjść, zanim było co zamykać.
    fn arm(&self, stop: Stop) {
        let mut s = self.state.lock().unwrap();
        if s.cancelled { halt(Some(stop)) } else { s.stop = Some(stop) }
    }

    fn disarm(&self) -> Option<Stop> {
        self.state.lock().unwrap().stop.take()
    }
}

/// `history` kończy się wiadomością użytkownika.
fn send(backend: Backend, history: Vec<Msg>, on_event: impl Fn(Event) + Send + 'static) -> Handle {
    let turn = Turn { state: Arc::default(), on_event: Box::new(on_event) };
    let handle = Handle(turn.state.clone());
    std::thread::spawn(move || {
        let history = recent(&history);
        let r = match backend {
            Backend::Gemma => gemma(history, &turn).map(|_| None),
            Backend::Claude => claude(history, &turn),
        };
        // Zwalnia gniazdo albo proces także wtedy, gdy rozmowa trzyma uchwyt dalej.
        halt(turn.disarm());
        turn.emit(match r {
            Ok(full) => Event::Done(full),
            Err(e) => Event::Error(e),
        });
    });
    handle
}

type Outcome<T = ()> = std::result::Result<T, String>;

/// Najnowsze wiadomości mieszczące się w limicie, od wiadomości użytkownika. Ostatnia i poprzednia wymiana zostają
/// zawsze, bo po długiej odpowiedzi „skróć to” musi mieć do czego się odnieść.
fn recent(history: &[Msg]) -> &[Msg] {
    let last = history.len().saturating_sub(1);
    let (mut left, mut start) = (MAX_HISTORY, last);
    for (i, m) in history.iter().enumerate().rev() {
        let n = m.text.chars().count();
        if n > left && start < last {
            break;
        }
        left = left.saturating_sub(n);
        if m.user {
            start = i;
        }
    }
    &history[start..]
}

// ---------- Ollama ----------

/// HTTP/1.0 celowo: serwer nie może wtedy użyć „chunked”, więc ciało to czysty NDJSON aż do zamknięcia gniazda.
fn http(request: &str, body: &str) -> std::io::Result<TcpStream> {
    let server = OLLAMA.parse().unwrap();
    #[cfg(test)]
    let server = tests::FAKE_OLLAMA.get().copied().unwrap_or(server);
    // Windows ponawia SYN na zamknięty port ok. 2 s; żywy serwer na tym samym komputerze odpowiada w < 1 ms.
    let mut s = TcpStream::connect_timeout(&server, Duration::from_millis(400))?;
    write!(s, "{request} HTTP/1.0\r\nHost: {OLLAMA}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())?;
    Ok(s)
}

/// Czyta nagłówki; zwraca kod odpowiedzi.
fn status(r: &mut impl BufRead) -> Option<u16> {
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let code = line.split(' ').nth(1)?.parse().ok()?;
    while line.trim_end() != "" {
        line.clear();
        r.read_line(&mut line).ok()?;
    }
    Some(code)
}

const NO_SERVER: &str = "Ollama nie działa. Uruchom ją z menu Start i wyślij wiadomość jeszcze raz.";

fn gemma(history: &[Msg], turn: &Turn) -> Outcome {
    // num_ctx i keep_alive celowo pominięte: obowiązują ustawienia serwera, a inny num_ctx
    // niż w pozostałych programach przeładowywałby model przy każdej zmianie programu.
    let mut body = format!(r#"{{"model":"{GEMMA}","stream":true,"think":false,"messages":[{{"role":"system","content":{}}}"#, js(SYSTEM));
    for m in history {
        body += &format!(r#",{{"role":"{}","content":{}}}"#, if m.user { "user" } else { "assistant" }, js(&m.text));
    }
    body += "]}";
    let s = http("POST /api/chat", &body).map_err(|_| NO_SERVER)?;
    turn.arm(Stop::Socket(s.try_clone().map_err(|e| e.to_string())?));
    let mut r = BufReader::new(s);
    let code = status(&mut r).ok_or("Ollama przerwała połączenie.")?;
    if code == 404 {
        return Err(format!("Brak modelu {GEMMA}. Pobierz go: ollama pull {GEMMA}"));
    }
    for line in r.lines() {
        let line = line.map_err(|_| "Ollama przerwała połączenie.")?;
        let Ok(o) = JsonObject::Parse(&HSTRING::from(line)) else { continue };
        if let Some(e) = text(&o, "error") {
            return Err(format!("Ollama: {e}"));
        }
        if let Some(t) = object(&o, "message").and_then(|m| text(&m, "content")).filter(|t| !t.is_empty()) {
            if !turn.emit(Event::Delta(t)) {
                return Ok(());
            }
        }
        if o.GetNamedBoolean(h!("done")).unwrap_or(false) {
            return Ok(());
        }
    }
    Err("Ollama przerwała odpowiedź.".into())
}

// ---------- Claude ----------

fn claude(history: &[Msg], turn: &Turn) -> Outcome<Option<String>> {
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let exe = home.join(r".local\bin\claude.exe");
    let mut cmd = Command::new(if exe.exists() { exe } else { "claude.exe".into() });
    // ANTHROPIC_API_KEY przełączyłby płatność z subskrypcji na API; CLAUDE* to znaczniki sesji, gdy wyspę uruchomił Claude Code.
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy().to_uppercase();
        if k.starts_with("ANTHROPIC_") || k.starts_with("CLAUDECODE") || k.starts_with("CLAUDE_CODE_") {
            cmd.env_remove(key);
        }
    }
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        // Bez hooków, wtyczek, CLAUDE.md, pamięci, serwerów MCP, narzędzi i skilli; logowanie z subskrypcji działa dalej.
        .args(["--safe-mode", "--setting-sources", "", "--strict-mcp-config", "--tools", "", "--disable-slash-commands"])
        .args(["--no-session-persistence", "--model", CLAUDE_MODEL, "--effort", "low", "--system-prompt", SYSTEM])
        .env("CLAUDE_CODE_MAX_RETRIES", "2") // domyślne 10 ponowień to minuty ciszy bez sieci
        .env("DISABLE_AUTOUPDATER", "1")
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "Nie znaleziono claude.exe.".to_string(),
        _ => format!("Claude nie wystartował: {e}"),
    })?;
    let job = Job::new().and_then(|j| j.add(HANDLE(child.as_raw_handle())).map(|_| j));
    match job {
        Ok(j) => turn.arm(Stop::Job(j)),
        Err(e) => {
            let _ = child.kill();
            return Err(format!("Claude: {}", e.message()));
        }
    }
    // client_composed: tekst idzie dosłownie, bez poleceń „/…” i wczytywania plików po „@ścieżka”.
    let line = format!(
        r#"{{"type":"user","parent_tool_use_id":null,"client_composed":true,"message":{{"role":"user","content":{}}}}}"#,
        js(&transcript(history))
    );
    // Błąd zapisu = proces już padł; powód jest na wyjściu.
    let _ = child.stdin.take().unwrap().write_all((line + "\n").as_bytes());

    let mut full = String::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(|l| l.ok()) {
        let outcome = match parse(&line) {
            Some(Event::Delta(t)) if turn.emit(Event::Delta(t.clone())) => None,
            Some(Event::Delta(_)) => break,
            Some(Event::Whole(t)) => {
                full += &t;
                None
            }
            Some(Event::Done(_)) => Some(Ok(Some(std::mem::take(&mut full)).filter(|t| !t.is_empty()))),
            Some(Event::Error(e)) => Some(Err(e)),
            None => None,
        };
        if let Some(outcome) = outcome {
            // Po wyniku CLI sprząta jeszcze ok. 0,7 s (może zapisywać ~/.claude.json) – czat nie czeka, a proces kończy się sam.
            let job = turn.disarm();
            std::thread::spawn(move || {
                for _ in 0..50 {
                    if !matches!(child.try_wait(), Ok(None)) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                halt(job);
            });
            return outcome;
        }
    }
    if turn.state.lock().unwrap().cancelled {
        let _ = child.wait();
        return Ok(None);
    }
    // Bez „result”: np. nieznana flaga w innej wersji CLI – powód jest na stderr.
    let mut err = String::new();
    let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    Err(format!("Claude przerwał odpowiedź. {}", err.lines().next().unwrap_or("")).trim_end().into())
}

/// CLI przyjmuje tylko wiadomości użytkownika, więc wcześniejsza rozmowa idzie jako tekst w ostatniej z nich.
fn transcript(history: &[Msg]) -> String {
    let Some((last, before)) = history.split_last() else { return String::new() };
    if before.is_empty() {
        return last.text.clone();
    }
    let mut s = String::from("Dotychczasowa rozmowa:\n");
    for m in before {
        s += &format!("<{0}>\n{1}\n</{0}>\n", if m.user { "użytkownik" } else { "asystent" }, m.text);
    }
    s + "\nOdpowiedz na nową wiadomość użytkownika:\n" + &last.text
}

/// Linijka `stream-json` → zdarzenie; None = nic dla nas (init, status, limity, myślenie).
fn parse(line: &str) -> Option<Event> {
    let o = JsonObject::Parse(&HSTRING::from(line)).ok()?;
    match text(&o, "type")?.as_str() {
        "stream_event" => {
            let delta = object(&object(&o, "event")?, "delta")?;
            (text(&delta, "type")? == "text_delta").then_some(Event::Delta(text(&delta, "text")?))
        }
        // Nieudane próby nie dają takiej linijki, więc złożone razem są tym, co model naprawdę odpowiedział.
        "assistant" => {
            let parts = object(&o, "message")?.GetNamedArray(h!("content")).ok()?;
            Some(Event::Whole(parts.into_iter().filter_map(|p| text(&p.GetObject().ok()?, "text")).collect()))
        }
        "result" => {
            // Błędy API mają subtype „success” i is_error = true.
            if !o.GetNamedBoolean(h!("is_error")).unwrap_or(false) {
                return Some(Event::Done(None)); // „result” ma tylko ostatnią część długiej odpowiedzi
            }
            let msg = text(&o, "result").unwrap_or_else(|| text(&o, "subtype").unwrap_or_default());
            let code = o.GetNamedNumber(h!("api_error_status")).unwrap_or(0.0) as u16;
            Some(Event::Error(match code {
                _ if code == 401 || msg.contains("/login") => "Claude nie jest zalogowany. W terminalu: claude auth login".into(),
                429 => format!("Limit Claude'a: {msg}"),
                _ => format!("Claude: {msg}"),
            }))
        }
        _ => None,
    }
}

/// Zadanie, które przy zamknięciu uchwytu (także gdy wyspa padnie) zabija proces razem z potomnymi.
struct Job(HANDLE);
unsafe impl Send for Job {}

impl Job {
    fn new() -> Result<Self> {
        unsafe {
            let job = Job(CreateJobObjectW(None, None)?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &info as *const _ as _, size_of_val(&info) as u32)?;
            Ok(job)
        }
    }

    // shortcut: śmierć wyspy w środku CreateProcess (ok. 30 ms) zostawia wstrzymany claude.exe; gdyby to przeszkadzało: PROC_THREAD_ATTRIBUTE_JOB_LIST
    fn add(&self, process: HANDLE) -> Result<()> {
        unsafe { AssignProcessToJobObject(self.0, process) }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// ---------- JSON ----------

/// Napis jako literał JSON razem z cudzysłowami.
fn js(s: &str) -> String {
    JsonValue::CreateStringValue(&HSTRING::from(s)).and_then(|v| v.Stringify()).map(|s| s.to_string()).unwrap_or_else(|_| "\"\"".into())
}

fn text(o: &JsonObject, key: &str) -> Option<String> {
    o.GetNamedString(&HSTRING::from(key)).ok().map(|s| s.to_string())
}

fn object(o: &JsonObject, key: &str) -> Option<JsonObject> {
    o.GetNamedObject(&HSTRING::from(key)).ok()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Podstawiony serwer zamiast Ollamy.
    pub static FAKE_OLLAMA: std::sync::OnceLock<std::net::SocketAddr> = std::sync::OnceLock::new();

    /// Wątek udający Ollamę: na każde pytanie odpowiada `parts`, po kawałku co `every`.
    pub fn fake_ollama(parts: &'static [&'static str], every: Duration) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        FAKE_OLLAMA.set(server.local_addr().unwrap()).unwrap();
        std::thread::spawn(move || {
            for s in server.incoming() {
                let (mut s, mut head) = (s.unwrap(), String::new());
                let mut r = BufReader::new(s.try_clone().unwrap());
                while !head.ends_with("\r\n\r\n") {
                    r.read_line(&mut head).unwrap();
                }
                let n = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
                r.read_exact(&mut vec![0; n]).unwrap();
                let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\n");
                for p in parts {
                    std::thread::sleep(every);
                    if writeln!(s, r#"{{"message":{{"content":{}}},"done":false}}"#, js(p)).is_err() {
                        break; // użytkownik przerwał odpowiedź
                    }
                }
                let _ = writeln!(s, r#"{{"done":true}}"#);
            }
        });
    }

    /// Ostatnia wiadomość rozmowy z Gemmą i czy odpowiedź jeszcze trwa.
    pub fn last() -> (String, bool) {
        with(|c| (c.talks[0].msgs.last().map(|m| m.text.clone()).unwrap_or_default(), c.talks[0].busy())).unwrap()
    }

    fn msg(user: bool, text: &str) -> Msg {
        Msg { user, text: text.into() }
    }

    #[test]
    fn zdarzenia_claude() {
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Żół\nw"}}}"#;
        assert_eq!(parse(delta), Some(Event::Delta("Żół\nw".into())));
        assert_eq!(parse(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"x"}}}"#), None);
        assert_eq!(parse(r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"}}}"#), None);
        assert_eq!(parse(r#"{"type":"system","subtype":"init"}"#), None);
        assert_eq!(parse("Error: unknown option"), None);
        assert_eq!(parse(r#"{"type":"result","subtype":"success","is_error":false,"result":"x"}"#), Some(Event::Done(None)));
        let whole = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"y"},{"type":"text","text":"Żół"},{"type":"text","text":"w"}]}}"#;
        assert_eq!(parse(whole), Some(Event::Whole("Żółw".into())));
    }

    #[test]
    fn bledy_claude() {
        let err = |code: &str, text: &str| match parse(&format!(r#"{{"type":"result","subtype":"success","is_error":true,"api_error_status":{code},"result":"{text}"}}"#)) {
            Some(Event::Error(e)) => e,
            e => panic!("{e:?}"),
        };
        assert!(err("null", "Not logged in · Please run /login").contains("claude auth login"));
        assert!(err("401", "Failed to authenticate. API Error: 401 OAuth token has expired.").contains("claude auth login"));
        assert_eq!(err("429", "You've hit your 5-hour limit · resets 3:00pm"), "Limit Claude'a: You've hit your 5-hour limit · resets 3:00pm");
        assert_eq!(err("529", "Overloaded"), "Claude: Overloaded");
    }

    /// Po aktualizacji Claude Code albo Ollamy: `cargo test -- --ignored prawdziwa`.
    #[test]
    #[ignore = "pyta oba modele: wymaga Ollamy i odrobiny limitu Claude'a"]
    fn prawdziwa_odpowiedz() {
        for backend in [Backend::Gemma, Backend::Claude] {
            let (tx, rx) = std::sync::mpsc::channel();
            let _handle = send(backend, vec![msg(true, "Ile to 9 razy 6? Odpowiedz jednym zdaniem.")], move |e| _ = tx.send(e));
            let mut parts = String::new();
            let full = loop {
                match rx.recv_timeout(Duration::from_secs(60)).expect("koniec odpowiedzi") {
                    Event::Delta(t) => parts += &t,
                    Event::Done(full) => break full,
                    e => panic!("{backend:?}: {e:?}"),
                }
            };
            assert!(parts.contains("54"), "{backend:?}: {parts}");
            assert_eq!(full.is_some(), backend == Backend::Claude);
            assert_eq!(full.as_deref().unwrap_or(&parts).trim(), parts.trim());
        }
    }

    #[test]
    fn przycina_historie() {
        let long = "x".repeat(MAX_HISTORY - 10);
        let h = [msg(true, "najstarsze"), msg(false, "ok"), msg(true, "stare"), msg(false, &long), msg(true, "ok"), msg(false, "ok"), msg(true, "nowe pytanie")];
        assert_eq!(recent(&h).len(), 3, "najstarsze wypadają");
        let h = [msg(true, "napisz"), msg(false, &long.repeat(2)), msg(true, "skróć to")];
        assert_eq!(recent(&h).len(), 3, "poprzednia wymiana zostaje zawsze");
        assert_eq!(recent(&h[..2]).len(), 2);
        assert_eq!(recent(&[msg(false, "ok"), msg(true, "a")]).len(), 1, "nie zaczyna się od asystenta");
        let h = [msg(true, "a"), msg(true, &"x".repeat(MAX_HISTORY * 2))];
        assert_eq!(recent(&h).last().unwrap().text.len(), MAX_HISTORY * 2, "ostatnia zostaje cała");
        assert!(recent(&[]).is_empty());
    }

    #[test]
    fn rozmowa_jako_tekst() {
        assert_eq!(transcript(&[msg(true, "/usage")]), "/usage");
        let t = transcript(&[msg(true, "a"), msg(false, "b"), msg(true, "c")]);
        assert_eq!(t, "Dotychczasowa rozmowa:\n<użytkownik>\na\n</użytkownik>\n<asystent>\nb\n</asystent>\n\nOdpowiedz na nową wiadomość użytkownika:\nc");
    }

    #[test]
    fn json_i_naglowki() {
        assert_eq!(js("a\"b\\\n„ż”"), r#""a\"b\\\n„ż”""#);
        let mut r = std::io::Cursor::new("HTTP/1.0 404 Not Found\r\nA: b\r\n\r\n{\"error\":\"x\"}");
        assert_eq!(status(&mut r), Some(404));
        let mut rest = String::new();
        r.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, r#"{"error":"x"}"#);
    }

    #[test]
    fn rozmowa_z_przerwaniem() {
        let mut t = Talk { msgs: vec![Line::new(Who::User, "a"), Line::new(Who::Model, "")], turn: 3, ..Default::default() };
        t.take(3, Event::Delta("Cz".into()), true);
        t.take(3, Event::Delta("eść".into()), true);
        t.take(2, Event::Delta("spóźnione".into()), true);
        assert_eq!(t.msgs[1].text, "Cześć");
        t.cancel();
        t.take(3, Event::Delta("!".into()), true);
        assert_eq!((t.msgs.len(), t.msgs[1].text.as_str()), (2, "Cześć"), "po przerwaniu nic nie dochodzi");
        t.msgs.push(Line::new(Who::Model, ""));
        assert_eq!(t.take(4, Event::Error("brak sieci".into()), true), None, "ostatnia jest odpowiedź, nie pytanie");
        assert_eq!(t.msgs.len(), 3, "pusta odpowiedź ustępuje błędowi");
        assert!(t.msgs[2].who == Who::Error);
    }

    #[test]
    fn pytanie_wraca_po_bledzie_a_wynik_poprawia_kawalki() {
        let ask = || Talk { msgs: vec![Line::new(Who::User, "pytanie"), Line::new(Who::Model, "")], ..Default::default() };
        let mut t = ask();
        assert_eq!(t.take(0, Event::Error("e".into()), true).as_deref(), Some("pytanie"));
        assert_eq!(t.msgs.len(), 1, "zostaje sam błąd");
        let mut t = ask();
        assert_eq!(t.take(0, Event::Error("e".into()), false), None, "w polu jest już nowy tekst");
        assert_eq!(t.msgs.len(), 2);
        let mut t = ask();
        t.take(0, Event::Delta("raz raz ".into()), true);
        t.take(0, Event::Done(Some("raz dwa".into())), true);
        assert_eq!(t.msgs[1].text, "raz dwa");
    }
}
