//! Czat na wyspie (wygląd w `chat/view.rs`) z agentami z ustawień (`chat/agent.rs`): model z lokalnej Ollamy, Claude przez
//! zainstalowane CLI (subskrypcja, bez klucza API) albo serwer z API zgodnym z OpenAI (`chat/openai.rs`). Obrazy: `chat/image.rs`.
//! Rozmowy są tylko w pamięci: przeżywają zwinięcie wyspy, ale nie zamknięcie Featherdecka.
//!
//! Każda odpowiedź ma własny wątek. Zdarzenia trafiają do `INBOX`, a okno wyspy odbiera je po WM_CHAT.

mod agent;
pub mod image;
mod openai;
mod view;

pub use agent::Server;
pub use view::draw;

use crate::lang::{tr, trf};
use agent::{Agent, Kind};
use image::Image;

use crate::input::Field;
use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::Duration,
};
use windows::{Data::Json::*, Win32::Foundation::*, Win32::System::JobObjects::*, Win32::System::Threading::CREATE_NO_WINDOW,
    Win32::UI::WindowsAndMessaging::*, core::*};

const OLLAMA: &str = "127.0.0.1:11434";
/// Tyle obrazów mieści jedna wiadomość i tyle najnowszych pamięta rozmowa.
const MAX_IMAGES: usize = 4;
/// Ile znaków rozmowy wysyłać (najnowsze wiadomości), ok. 4 tys. tokenów: mieści się w każdym kontekście i oszczędza limit Claude'a.
const MAX_HISTORY: usize = 12_000;
fn system_prompt() -> &'static str {
    tr("Jesteś asystentem w małym oknie czatu na pulpicie. Odpowiadaj w języku pytania, domyślnie po polsku. \
Pisz krótko: zwykle 1–4 zdania albo lista do 5 punktów zaczynających się od „- ”; dłużej tylko na wyraźną prośbę. \
Pisz zwykłym tekstem, bez Markdownu, tabel, nagłówków i LaTeX-a; wzory zapisuj znakami Unicode, np. x² + √2 ≤ 5. \
Gdy czegoś nie wiesz, powiedz to. Nie masz dostępu do internetu, plików ani narzędzi.",
    "You are an assistant in a small chat window on the desktop. Answer in the language of the question, English by default. \
Keep it short: usually 1–4 sentences or a list of up to 5 points starting with \"- \"; go longer only when clearly asked. \
Write plain text, without Markdown, tables, headings or LaTeX; write formulas with Unicode characters, e.g. x² + √2 ≤ 5. \
If you don't know something, say so. You have no access to the internet, files or tools.")
}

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
    pub images: Vec<Image>,
    /// Wysokość na ekranie razem z długością tekstu, dla której ją policzono: poza ekranem nie trzeba układać tekstu.
    pub height: Cell<(usize, f32)>,
}

impl Line {
    pub fn new(who: Who, text: impl Into<String>) -> Self {
        Self { who, text: text.into(), images: Vec::new(), height: Cell::new((usize::MAX, 0.0)) }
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
    fn take(&mut self, turn: u32, e: Event, free: bool) -> Option<Line> {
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
                if self.msgs.last().is_some_and(|m| m.who == Who::Model && m.text.is_empty()) {
                    return self.take(turn, Event::Error(tr("Model zwrócił pustą odpowiedź.", "The model returned an empty answer.").into()), free);
                }
                self.cancel();
            }
            Event::Error(e) => {
                self.cancel();
                let question = self.msgs.pop_if(|m| free && m.who == Who::User);
                self.msgs.push(Line::new(Who::Error, e));
                return question;
            }
        }
        None
    }

    /// Pełne obrazy zostają tylko w najnowszych wiadomościach, starsze mają już samą miniaturę.
    fn forget(&mut self) {
        for i in self.msgs.iter_mut().rev().flat_map(|m| m.images.iter_mut().rev()).skip(MAX_IMAGES) {
            i.jpeg = Arc::default();
        }
    }
}

pub struct Chat {
    agents: Vec<Agent>,
    /// Rozmowa każdego agenta, w tej samej kolejności.
    talks: Vec<Talk>,
    /// Wybrany agent.
    at: usize,
    pub draft: Field,
    /// Obrazy dołączone do szkicu i te, które wątek jeszcze wczytuje.
    images: Vec<Image>,
    loading: usize,
    /// Krótki powód, dla którego obrazu nie ma; znika przy następnym ruchu.
    note: String,
    view: view::View,
}

/// Wszystko, co da się kliknąć w czacie.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Act {
    Agent(u16),
    New,
    Restore,
    Stop,
    Copy(u16),
    /// Systemowe okno wyboru obrazów; otwiera je `pick`.
    Attach,
    Detach(u16),
    Input,
    Send,
}

thread_local! {
    static CHAT: RefCell<Chat> = RefCell::new(Chat {
        agents: agent::defaults(), talks: vec![Talk::default(), Talk::default()], at: 0, draft: Field::new(MAX_DRAFT, true), images: Vec::new(), loading: 0,
        note: String::new(), view: Default::default(),
    });
}

/// Zdarzenia odpowiedzi: identyfikator agenta, numer pytania i co przyszło.
static INBOX: Mutex<Vec<(String, u32, Event)>> = Mutex::new(Vec::new());
static LOADED: Mutex<Vec<Loaded>> = Mutex::new(Vec::new());

enum Loaded {
    /// Obraz albo nazwa pliku, którego nie da się otworzyć.
    Image(std::result::Result<Image, String>),
    /// Zamknięte okno wyboru plików.
    Picked(Vec<String>),
}

/// None, gdy stan jest właśnie używany wyżej na stosie.
pub fn with<R>(f: impl FnOnce(&mut Chat) -> R) -> Option<R> {
    CHAT.with(|c| c.try_borrow_mut().ok().map(|mut c| f(&mut c)))
}

/// Agenci z ustawień od nowa.
pub fn reload() {
    let agents = agent::read();
    with(|c| c.set_agents(agents));
}

pub fn click(a: Act, island: HWND) {
    let copy = with(|c| {
        match a {
            Act::Agent(i) if (i as usize) < c.agents.len() => c.at = i as usize,
            Act::New => c.clear(),
            Act::Restore => c.restore(),
            Act::Send => c.submit(island),
            Act::Stop => c.talks[c.at].cancel(),
            Act::Detach(i) if (i as usize) < c.images.len() => _ = c.images.remove(i as usize),
            Act::Copy(i) => return c.talks[c.at].msgs.get(i as usize).map(|m| view::plain(&m.text).0),
            _ => {}
        }
        c.note.clear();
        if matches!(a, Act::Agent(_) | Act::New | Act::Send) {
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

/// Kółko nad agentami, gdy nie mieszczą się w rzędzie.
pub fn scroll_agents(d: f32) {
    with(|c| c.view.scroll_agents(d));
}

/// Przykładowa rozmowa z agentem `at` do zrzutów i testów; `busy` = odpowiedź jeszcze przychodzi.
#[cfg(test)]
pub fn sample(at: usize, msgs: &[(Who, &str)], busy: bool, old: bool, draft: &str) {
    with(|c| {
        let line = |&(who, text): &(Who, &str)| Line::new(who, text);
        c.at = at;
        c.view = Default::default();
        c.draft.take();
        c.draft.insert(draft);
        (c.images, c.loading, c.note) = Default::default();
        c.talks[at] = Talk {
            msgs: msgs.iter().map(line).collect(), answer: busy.then(|| Handle(Arc::default())),
            old: if old { vec![Line::new(Who::User, "?")] } else { vec![] }, ..Default::default()
        };
    });
}

/// Czat właśnie się otwiera: widać najnowszą wiadomość.
pub fn to_end() {
    with(|c| c.view.to_end());
}

// ---------- obrazy szkicu ----------

/// Ctrl+V bez tekstu w schowku: skopiowany obraz albo pliki. false = nie ma tam nic dla czatu.
pub fn paste(island: HWND) -> bool {
    match image::from_clipboard(island) {
        None => return false,
        Some(image::Pasted::Files(files)) => {
            let files: Vec<_> = files.into_iter().filter(|f| image::is_image(f)).collect();
            if files.is_empty() {
                return false;
            }
            attach(files, island);
        }
        Some(image::Pasted::Image(i)) => _ = with(|c| c.add(i.map_err(|_| tr("obraz ze schowka", "clipboard image").into()))),
    }
    true
}

/// Wczytuje pliki w tle, bo zdjęcie z telefonu albo dysku sieciowego zatrzymałoby całą wyspę.
pub fn attach(mut files: Vec<String>, island: HWND) {
    with(|c| {
        let free = MAX_IMAGES.saturating_sub(c.images.len() + c.loading);
        c.note = if files.len() > free { trf!("Jedna wiadomość mieści {MAX_IMAGES} obrazy.", "A message can hold {MAX_IMAGES} images.") } else { String::new() };
        files.truncate(free);
        c.loading += files.len();
    });
    let island = island.0 as isize;
    std::thread::spawn(move || {
        for f in files {
            let name = || std::path::Path::new(&f).file_name().unwrap_or_default().to_string_lossy().into_owned();
            loaded(Loaded::Image(image::from_file(&f).map_err(|_| name())), island);
        }
    });
}

fn loaded(l: Loaded, island: isize) {
    LOADED.lock().unwrap().push(l);
    unsafe {
        let _ = PostMessageW(Some(HWND(island as *mut _)), WM_CHAT, WPARAM(0), LPARAM(0));
    }
}

/// Okno wyboru obrazów; wynik wraca przez WM_CHAT.
pub fn pick(island: HWND) {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, Ordering::Relaxed) {
        return; // jedno okno wystarczy
    }
    let island = island.0 as isize;
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY); // klik dostała wyspa, a na wierzch ma wyjść okno nowego procesu
    }
    std::thread::spawn(move || {
        let out = std::env::current_exe().and_then(|exe| Command::new(exe).arg(image::PICK_ARG).output());
        let files = out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect()).unwrap_or_default();
        OPEN.store(false, Ordering::Relaxed);
        loaded(Loaded::Picked(files), island);
    });
}

impl Chat {
    fn agent(&self) -> &Agent {
        &self.agents[self.at]
    }

    /// Nowa lista; rozmowy i wybór idą za identyfikatorem. Rozmowa znika razem z agentem i wtedy, gdy zmienił się jej odbiorca:
    /// następne pytanie wysłałoby ją całą do nowego.
    fn set_agents(&mut self, agents: Vec<Agent>) {
        let chosen = self.agent().id.clone();
        let mut old: Vec<_> = std::mem::take(&mut self.agents).into_iter().zip(std::mem::take(&mut self.talks)).collect();
        self.talks = agents.iter().map(|a| old.iter().position(|(o, _)| o.id == a.id && o.recipient() == a.recipient()).map(|i| old.swap_remove(i).1).unwrap_or_default()).collect();
        self.at = agents.iter().position(|a| a.id == chosen).unwrap_or(0);
        self.agents = agents;
    }

    /// Niewysłana wiadomość: trzyma czat otwarty po kliknięciu obok.
    pub fn drafting(&self) -> bool {
        !self.draft.text.trim().is_empty() || !self.images.is_empty() || self.loading > 0
    }

    pub fn typed(&mut self) {
        self.note.clear();
    }

    fn add(&mut self, i: std::result::Result<Image, String>) {
        match i {
            Ok(i) if self.images.len() < MAX_IMAGES => self.images.push(i),
            Ok(_) => self.note = trf!("Jedna wiadomość mieści {MAX_IMAGES} obrazy.", "A message can hold {MAX_IMAGES} images."),
            Err(name) => self.note = trf!("Nie udało się otworzyć: {name}", "Couldn’t open: {name}"),
        }
    }

    /// Wysyła szkic; w trakcie odpowiedzi i wczytywania obrazu nic nie robi, żeby Enter jej nie przerwał ani nie zgubił obrazu.
    fn submit(&mut self, island: HWND) {
        let talk = &mut self.talks[self.at];
        if talk.busy() || self.loading > 0 || self.draft.text.trim().is_empty() && self.images.is_empty() {
            return;
        }
        // Zapamiętane przed złączeniem: pytanie bez odpowiedzi wnosi do ostatniej wiadomości także swoje stare obrazy.
        let new_image = !self.images.is_empty();
        talk.msgs.push(Line { images: std::mem::take(&mut self.images), ..Line::new(Who::User, self.draft.take().trim()) });
        talk.forget();
        let history = alternating(talk.msgs.iter().filter(|m| m.who != Who::Error).map(Msg::from));
        talk.msgs.push(Line::new(Who::Model, ""));
        talk.turn += 1;
        let (turn, island, agent) = (talk.turn, island.0 as isize, self.agents[self.at].clone());
        let id = agent.id.clone();
        talk.answer = Some(send(agent, history, new_image, move |e| {
            let mut inbox = INBOX.lock().unwrap();
            inbox.push((id.clone(), turn, e));
            if inbox.len() == 1 {
                unsafe {
                    let _ = PostMessageW(Some(HWND(island as *mut _)), WM_CHAT, WPARAM(0), LPARAM(0));
                }
            }
        }));
    }

    /// Nowa rozmowa z wybranym agentem.
    fn clear(&mut self) {
        let talk = &mut self.talks[self.at];
        talk.cancel();
        if !talk.msgs.is_empty() {
            talk.old = std::mem::take(&mut talk.msgs);
        }
    }

    fn restore(&mut self) {
        let talk = &mut self.talks[self.at];
        if talk.can_restore() {
            talk.msgs = std::mem::take(&mut talk.old);
        }
    }
}

/// Dopisuje do rozmów i szkicu to, co przyszło od ostatniego razu. true = zamknęło się okno wyboru plików i czat ma wrócić.
pub fn pump(island: HWND) -> bool {
    let events = std::mem::take(&mut *INBOX.lock().unwrap());
    let loaded = std::mem::take(&mut *LOADED.lock().unwrap());
    let mut picked = None;
    with(|c| {
        for (id, turn, e) in events {
            let Some(i) = c.agents.iter().position(|a| a.id == id) else { continue };
            // Tylko do wybranego agenta: szkic jest wspólny, więc Enter wysłałby pytanie komuś innemu.
            let free = i == c.at && c.draft.text.is_empty() && c.images.is_empty() && c.loading == 0;
            if let Some(question) = c.talks[i].take(turn, e, free) {
                c.draft.insert(&question.text);
                c.images = question.images;
            }
        }
        for l in loaded {
            match l {
                Loaded::Image(i) => {
                    c.loading -= 1;
                    c.add(i);
                }
                Loaded::Picked(files) => picked = Some(files),
            }
        }
    });
    let back = picked.is_some();
    if let Some(files) = picked.filter(|f| !f.is_empty()) {
        attach(files, island);
    }
    back
}

/// Koniec programu: żadna odpowiedź nie zostaje w tle.
pub fn stop() {
    with(|c| c.talks.iter_mut().for_each(Talk::cancel));
}

// ---------- odpowiedź ----------

#[derive(Clone, Debug)]
struct Msg {
    user: bool,
    text: String,
    /// JPEG-i.
    images: Vec<Arc<Vec<u8>>>,
}

fn gone_mark() -> &'static str {
    tr("\n[wcześniejszy obraz, już niedostępny]", "\n[earlier image, no longer available]")
}

impl From<&Line> for Msg {
    fn from(m: &Line) -> Self {
        let images: Vec<_> = m.images.iter().map(|i| i.jpeg.clone()).filter(|j| !j.is_empty()).collect();
        let gone = if images.len() < m.images.len() { gone_mark() } else { "" };
        Self { user: m.who == Who::User, text: format!("{}{gone}", m.text), images }
    }
}

/// Pytania bez odpowiedzi (przerwane, zakończone błędem) łączy z następnym: część modeli odrzuca dwie wiadomości użytkownika pod rząd.
fn alternating(msgs: impl Iterator<Item = Msg>) -> Vec<Msg> {
    let mut out: Vec<Msg> = Vec::new();
    for m in msgs {
        match out.last_mut().filter(|l| l.user && m.user) {
            Some(l) => {
                l.text = [&l.text, &m.text].into_iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join("\n\n");
                l.images.extend(m.images);
            }
            None => out.push(m),
        }
    }
    out
}

/// Rozmowa dla modelu bez wzroku: stare obrazy nie mogą blokować każdego następnego pytania.
fn without_images(history: &[Msg]) -> Vec<Msg> {
    history.iter().map(|m| Msg { user: m.user, text: format!("{}{}", m.text, if m.images.is_empty() { "" } else { gone_mark() }), images: vec![] }).collect()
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
    Http(crate::http::Abort),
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
        Some(Stop::Http(a)) => a.now(),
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
fn send(agent: Agent, history: Vec<Msg>, new_image: bool, on_event: impl Fn(Event) + Send + 'static) -> Handle {
    let turn = Turn { state: Arc::default(), on_event: Box::new(on_event) };
    let handle = Handle(turn.state.clone());
    std::thread::spawn(move || {
        let history = recent(&history);
        let r = match agent.kind {
            _ if agent.kind != Kind::Claude && agent.model.is_empty() => Err(tr("Ten agent nie ma jeszcze modelu. Wybierz go w ustawieniach na stronie „Czat”.", "This agent has no model yet. Choose one on the Chat page in settings.").into()),
            Kind::Ollama => ollama(&agent, history, new_image, &turn).map(|_| None),
            Kind::Claude => claude(&agent, history, &turn),
            Kind::OpenAi => openai::ask(&agent, history, new_image, &turn).map(|_| None),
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

fn system(agent: &Agent) -> String {
    if agent.prompt.is_empty() { system_prompt().into() } else { format!("{}\n\n{}", system_prompt(), agent.prompt) }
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
    let server = tests::OLLAMA_HERE.get().or(tests::FAKE_OLLAMA.get().copied()).unwrap_or(server);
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

fn no_server() -> &'static str {
    tr("Ollama nie działa. Uruchom ją z menu Start i wyślij wiadomość jeszcze raz.", "Ollama isn’t running. Start it from the Start menu and send the message again.")
}

fn ollama_body(agent: &Agent, history: &[Msg]) -> String {
    // num_ctx i keep_alive celowo pominięte: obowiązują ustawienia serwera, a inny num_ctx
    // niż w pozostałych programach przeładowywałby model przy każdej zmianie programu.
    let mut body = format!(r#"{{"model":{},"stream":true,"think":false,"messages":[{{"role":"system","content":{}}}"#, js(&agent.model), js(&system(agent)));
    for m in history {
        body += &format!(r#",{{"role":"{}","content":{}"#, if m.user { "user" } else { "assistant" }, js(&m.text));
        if !m.images.is_empty() {
            let all: Vec<_> = m.images.iter().map(|i| format!("\"{}\"", image::base64(i))).collect();
            body += &format!(r#","images":[{}]"#, all.join(","));
        }
        body += "}";
    }
    body + "]}"
}

/// Czy model przyjmuje obrazy. Bez tego pytania Ollama potrafi obraz po cichu pominąć.
fn sees_images(agent: &Agent) -> Option<bool> {
    let mut r = BufReader::new(http("POST /api/show", &format!(r#"{{"model":{}}}"#, js(&agent.model))).ok()?);
    if status(&mut r)? != 200 {
        return None;
    }
    let mut text = String::new();
    r.read_to_string(&mut text).ok()?;
    let can = JsonObject::Parse(&HSTRING::from(text)).ok()?.GetNamedArray(h!("capabilities")).ok()?; // brak w starszej Ollamie
    Some(can.into_iter().any(|c| c.GetString().is_ok_and(|c| c == "vision")))
}

/// `new_image`: obraz jest w samym nowym pytaniu, więc da się go usunąć ze szkicu.
fn ollama(agent: &Agent, history: &[Msg], new_image: bool, turn: &Turn) -> Outcome {
    let model = &agent.model;
    let blind = history.iter().any(|m| !m.images.is_empty()) && sees_images(agent) == Some(false);
    if blind && new_image {
        return Err(trf!("Model {model} nie widzi obrazów. Usuń obraz albo wybierz innego agenta.", "The model {model} can’t see images. Remove the image or choose another agent."));
    }
    let body = if blind { ollama_body(agent, &without_images(history)) } else { ollama_body(agent, history) };
    let s = http("POST /api/chat", &body).map_err(|_| no_server())?;
    turn.arm(Stop::Socket(s.try_clone().map_err(|e| e.to_string())?));
    let mut r = BufReader::new(s);
    let code = status(&mut r).ok_or(tr("Ollama przerwała połączenie.", "Ollama closed the connection."))?;
    if code == 404 {
        return Err(trf!("Brak modelu {model}. Pobierz go: ollama pull {model}", "The model {model} is missing. Download it: ollama pull {model}"));
    }
    for line in r.lines() {
        let line = line.map_err(|_| tr("Ollama przerwała połączenie.", "Ollama closed the connection."))?;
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
    Err(tr("Ollama przerwała odpowiedź.", "Ollama stopped mid-answer.").into())
}

// ---------- Claude ----------

/// Obrazy idą w treści wiadomości, więc Claude dalej nie potrzebuje żadnych narzędzi ani dostępu do plików.
fn claude_line(history: &[Msg]) -> String {
    let mut parts: Vec<_> = history.iter().flat_map(|m| &m.images)
        .map(|i| format!(r#"{{"type":"image","source":{{"type":"base64","media_type":"image/jpeg","data":"{}"}}}}"#, image::base64(i)))
        .collect();
    let text = transcript(history);
    if !text.is_empty() {
        parts.push(format!(r#"{{"type":"text","text":{}}}"#, js(&text)));
    }
    // client_composed: tekst idzie dosłownie, bez poleceń „/…” i wczytywania plików po „@ścieżka”.
    format!(r#"{{"type":"user","parent_tool_use_id":null,"client_composed":true,"message":{{"role":"user","content":[{}]}}}}"#, parts.join(","))
}

fn claude(agent: &Agent, history: &[Msg], turn: &Turn) -> Outcome<Option<String>> {
    let model = if agent.model.is_empty() { "haiku" } else { &agent.model };
    if model.starts_with('-') {
        return Err(trf!("Zła nazwa modelu: {model}", "Invalid model name: {model}")); // CLI wzięłoby ją za opcję
    }
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let exe = home.join(r".local\bin\claude.exe");
    let mut cmd = Command::new(if exe.exists() { exe } else { "claude.exe".into() });
    // ANTHROPIC_API_KEY przełączyłby płatność z subskrypcji na API; CLAUDE* to znaczniki sesji, gdy wyspę uruchomił Claude Code.
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy().to_uppercase();
        // Token z `claude setup-token` też jest z subskrypcji, a bez ścieżki do Git Bash CLI może nie ruszyć.
        if matches!(k.as_str(), "CLAUDE_CODE_OAUTH_TOKEN" | "CLAUDE_CODE_GIT_BASH_PATH") {
            continue;
        }
        if k.starts_with("ANTHROPIC_") || k.starts_with("CLAUDECODE") || k.starts_with("CLAUDE_CODE_") {
            cmd.env_remove(key);
        }
    }
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        // Bez hooków, wtyczek, CLAUDE.md, pamięci, serwerów MCP, narzędzi i skilli; logowanie z subskrypcji działa dalej.
        .args(["--safe-mode", "--setting-sources", "", "--strict-mcp-config", "--tools", "", "--disable-slash-commands"])
        .args(["--no-session-persistence", "--model", model, "--effort", "low", "--system-prompt", &system(agent)])
        .env("CLAUDE_CODE_MAX_RETRIES", "2") // domyślne 10 ponowień to minuty ciszy bez sieci
        .env("DISABLE_AUTOUPDATER", "1")
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => tr("Nie znaleziono claude.exe.", "claude.exe was not found.").to_string(),
        _ => trf!("Claude nie wystartował: {e}", "Claude didn’t start: {e}"),
    })?;
    let job = Job::new().and_then(|j| j.add(HANDLE(child.as_raw_handle())).map(|_| j));
    match job {
        Ok(j) => turn.arm(Stop::Job(j)),
        Err(e) => {
            let _ = child.kill();
            return Err(format!("Claude: {}", e.message()));
        }
    }
    // Błąd zapisu = proces już padł; powód jest na wyjściu.
    let _ = child.stdin.take().unwrap().write_all((claude_line(history) + "\n").as_bytes());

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
    Err(trf!("Claude przerwał odpowiedź. {}", "Claude stopped mid-answer. {}", err.lines().next().unwrap_or("")).trim_end().into())
}

/// CLI przyjmuje tylko wiadomości użytkownika, więc wcześniejsza rozmowa idzie jako tekst w ostatniej z nich.
fn transcript(history: &[Msg]) -> String {
    let Some((last, before)) = history.split_last() else { return String::new() };
    if before.is_empty() {
        return last.text.clone();
    }
    let (mut s, mut n) = (String::from(tr("Dotychczasowa rozmowa:\n", "Conversation so far:\n")), 0);
    for m in before {
        // Same obrazy stoją przed tekstem, kolejno; tu widać, do której wiadomości należą.
        let images: String = m.images.iter().map(|_| { n += 1; trf!("\n[obraz {n}]", "\n[image {n}]") }).collect();
        s += &format!("<{0}>\n{1}{images}\n</{0}>\n", if m.user { tr("użytkownik", "user") } else { tr("asystent", "assistant") }, m.text);
    }
    s + tr("\nOdpowiedz na nową wiadomość użytkownika:\n", "\nReply to the user's new message:\n") + &last.text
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
                _ if code == 401 || msg.contains("/login") => tr("Claude nie jest zalogowany. W terminalu: claude auth login", "Claude isn’t signed in. In a terminal: claude auth login").into(),
                429 => trf!("Limit Claude'a: {msg}", "Claude limit: {msg}"),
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

    /// Wątek udający Ollamę: na każde pytanie odpowiada `parts`, po kawałku co `every`. Po pierwszym czeka na znak od testu,
    /// żeby odpowiedź nie skończyła się przed sprawdzeniem, że trwa.
    pub fn fake_ollama(parts: &'static [&'static str], every: Duration) -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel();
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
                for (i, p) in parts.iter().enumerate() {
                    std::thread::sleep(every);
                    if writeln!(s, r#"{{"message":{{"content":{}}},"done":false}}"#, js(p)).is_err() {
                        break; // użytkownik przerwał odpowiedź
                    }
                    if i == 0 {
                        let _ = wait.recv();
                    }
                }
                let _ = writeln!(s, r#"{{"done":true}}"#);
            }
        });
        go
    }

    thread_local! {
        /// Jak wyżej, ale tylko dla wątku jednego testu.
        pub static OLLAMA_HERE: Cell<Option<std::net::SocketAddr>> = const { Cell::new(None) };
    }

    /// Serwer, który na kolejne zapytania odsyła `answers` (każda od razu, kawałkami co 50 ms), a zapytania oddaje do sprawdzenia.
    pub fn serve(at: &str, answers: Vec<Vec<String>>) -> (std::net::SocketAddr, std::sync::mpsc::Receiver<String>) {
        let server = std::net::TcpListener::bind(at).unwrap();
        let addr = server.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for parts in answers {
                let mut s = server.accept().unwrap().0;
                let (mut r, mut head) = (BufReader::new(s.try_clone().unwrap()), String::new());
                while !head.ends_with("\r\n\r\n") {
                    r.read_line(&mut head).unwrap();
                }
                let n = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
                let mut body = vec![0; n];
                r.read_exact(&mut body).unwrap();
                tx.send(head + &String::from_utf8(body).unwrap()).unwrap();
                for p in parts {
                    if s.write_all(p.as_bytes()).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        });
        (addr, rx)
    }

    /// Tura, której zdarzenia trafiają do listy.
    pub(super) fn turn() -> (Turn, Arc<Mutex<Vec<Event>>>) {
        let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
        let to = seen.clone();
        (Turn { state: Arc::default(), on_event: Box::new(move |e| to.lock().unwrap().push(e)) }, seen)
    }

    /// Ostatnia wiadomość rozmowy z pierwszym agentem i czy odpowiedź jeszcze trwa.
    pub fn last() -> (String, bool) {
        with(|c| (c.talks[0].msgs.last().map(|m| m.text.clone()).unwrap_or_default(), c.talks[0].busy())).unwrap()
    }

    /// Obrazy szkicu: gotowe i jeszcze wczytywane.
    pub fn draft_images() -> (usize, usize) {
        with(|c| (c.images.len(), c.loading)).unwrap()
    }

    /// Do zrzutów: lista agentów, obrazy szkicu i ostatniego pytania.
    pub fn dress(agents: Vec<Agent>, draft: Vec<Image>, sent: Vec<Image>, loading: usize, note: &str) {
        with(|c| {
            c.set_agents(agents);
            (c.images, c.loading, c.note) = (draft, loading, note.into());
            if let Some(m) = c.talks[c.at].msgs.iter_mut().rev().find(|m| m.who == Who::User) {
                m.images = sent;
            }
        });
    }

    pub fn six() -> Vec<Agent> {
        let one = |id: &str, name: &str, kind, url: &str| Agent { id: id.into(), name: name.into(), kind, model: "m".into(), url: url.into(), prompt: "".into() };
        vec![
            one("gemma", "Gemma", Kind::Ollama, ""), one("claude", "Claude", Kind::Claude, ""), one("c", "Tłumacz techniczny do dokumentacji", Kind::OpenAi, "https://openrouter.ai/api/v1"),
            one("d", "Korektor", Kind::Ollama, ""), one("e", "Serwer w piwnicy", Kind::OpenAi, "http://192.168.1.5:8080/v1"), one("f", "Bardzo długa nazwa agenta", Kind::OpenAi, "https://api.openai.com/v1"),
        ]
    }

    fn msg(user: bool, text: &str) -> Msg {
        Msg { user, text: text.into(), images: vec![] }
    }

    fn seen(text: &str) -> Msg {
        Msg { images: vec![Arc::new(b"Featherdeck".to_vec())], ..msg(true, text) }
    }

    #[test]
    fn tresc_zapytan_z_obrazem() {
        let agent = Agent { model: "m\"1".into(), prompt: "Pisz wierszem.".into(), ..agent::defaults().remove(0) };
        let talk = [seen("co tu jest?"), msg(false, "pióro"), msg(true, "a kolor?"), seen("")];
        let o = JsonObject::Parse(&HSTRING::from(ollama_body(&agent, &talk))).unwrap();
        let m = o.GetNamedArray(h!("messages")).unwrap();
        let at = |i| m.GetObjectAt(i).unwrap();
        assert_eq!((text(&o, "model").unwrap().as_str(), m.Size().unwrap(), o.GetNamedBoolean(h!("think")).unwrap()), ("m\"1", 5, false));
        assert!(text(&at(0), "content").unwrap().ends_with("Pisz wierszem."));
        assert_eq!(at(1).GetNamedArray(h!("images")).unwrap().GetStringAt(0).unwrap(), "RmVhdGhlcmRlY2s=");
        assert!(at(2).GetNamedArray(h!("images")).is_err() && text(&at(2), "role").unwrap() == "assistant");

        let line = claude_line(&talk);
        assert!(!line.contains('\n'), "stream-json to jedna linijka");
        let content = object(&JsonObject::Parse(&HSTRING::from(line)).unwrap(), "message").unwrap().GetNamedArray(h!("content")).unwrap();
        assert_eq!(content.Size().unwrap(), 3);
        let source = object(&content.GetObjectAt(1).unwrap(), "source").unwrap();
        assert_eq!((text(&source, "media_type").unwrap().as_str(), text(&source, "data").unwrap().as_str()), ("image/jpeg", "RmVhdGhlcmRlY2s="));
        assert!(text(&content.GetObjectAt(2).unwrap(), "text").unwrap().contains("co tu jest?\n[obraz 1]\n</użytkownik>"));
        assert!(claude_line(&[seen("")]).contains(r#""content":[{"type":"image""#) && !claude_line(&[seen("")]).contains(r#""type":"text""#), "pustego tekstu API nie przyjmuje");
    }

    #[test]
    fn ollama_mowi_ze_model_nie_widzi_obrazow() {
        let answer = |json: &str| vec!["HTTP/1.0 200 OK\r\n\r\n".to_string(), json.to_string()];
        let ok = r#"{"message":{"content":"kot"},"done":true}"#;
        let (addr, asked) = serve("127.0.0.1:0", vec![
            answer(r#"{"capabilities":["completion"]}"#), answer(r#"{"capabilities":["completion","vision"]}"#), answer(ok), answer("{}"), answer(ok), answer(ok),
            answer(r#"{"capabilities":["completion"]}"#), answer(ok), answer(r#"{"capabilities":["completion"]}"#), answer(ok),
        ]);
        OLLAMA_HERE.set(Some(addr));
        let agent = agent::defaults().remove(0);
        let (t, seen_events) = turn();
        let e = ollama(&agent, &[seen("co to?")], true, &t).unwrap_err();
        assert!(e.contains("gemma4:12b nie widzi obrazów"), "{e}");
        assert!(asked.recv().unwrap().starts_with("POST /api/show"));
        for shows in [true, true, false] {
            // Drugi raz: starsza Ollama nie podaje możliwości, więc decyduje model. Trzeci: bez obrazu nie ma o co pytać.
            ollama(&agent, &[if shows { seen("co to?") } else { msg(true, "cześć") }], shows, &t).unwrap();
            let all: Vec<_> = (0..1 + shows as usize).map(|_| asked.recv().unwrap()).collect();
            assert!(all.last().unwrap().starts_with("POST /api/chat"));
        }
        // Obraz z wcześniejszego pytania nie blokuje rozmowy, także z pytania bez odpowiedzi, złączonego z nowym.
        let old = [seen("co to?"), msg(true, "a tekstem?")];
        for history in [old.to_vec(), alternating(old.into_iter())] {
            ollama(&agent, &history, false, &t).unwrap();
            asked.recv().unwrap();
            let sent = asked.recv().unwrap();
            assert!(sent.contains("już niedostępny") && !sent.contains("\"images\""), "{sent}");
        }
        assert_eq!(*seen_events.lock().unwrap(), vec![Event::Delta("kot".into()); 5]);
    }

    #[test]
    fn rozmowy_ida_za_agentem() {
        let ids = |s: &[&str]| s.iter().map(|id| Agent { id: id.to_string(), ..agent::defaults().remove(0) }).collect::<Vec<_>>();
        with(|c| c.set_agents(ids(&["gemma", "claude"]))); // wszyscy tego samego rodzaju
        sample(1, &[(Who::User, "do Claude'a")], true, false, "");
        with(|c| {
            c.set_agents(ids(&["x", "claude", "gemma"]));
            assert_eq!((c.at, c.talks[1].msgs.len(), c.talks[1].busy(), c.talks[0].msgs.len()), (1, 1, true, 0));
            c.set_agents(ids(&["gemma", "x", "claude"]));
            assert_eq!((c.at, c.talks[2].msgs.len()), (2, 1), "zmieniona kolejność");
            let state = c.talks[2].answer.as_ref().unwrap().0.clone();
            c.set_agents(ids(&["x"]));
            assert_eq!((c.at, c.talks.len()), (0, 1));
            assert!(state.lock().unwrap().cancelled, "usunięty agent nie odpowiada dalej");
        });
        INBOX.lock().unwrap().push(("claude".into(), 0, Event::Delta("spóźnione".into())));
        pump(HWND::default()); // agenta już nie ma

        // Ten sam agent z innym odbiorcą zaczyna od nowa: stara rozmowa nie może pójść na obcy serwer.
        let to = |kind, model: &str, url: &str| vec![Agent { kind, model: model.into(), url: url.into(), ..ids(&["x"]).remove(0) }];
        let local = to(Kind::OpenAi, "m", "http://127.0.0.1:1234/v1");
        for (from, new, kept) in [
            (local.clone(), to(Kind::OpenAi, "m2", "http://127.0.0.1:1234/v2"), 1), (local.clone(), to(Kind::OpenAi, "m", "http://127.0.0.1:8080/v1"), 0),
            (local.clone(), to(Kind::OpenAi, "m", "https://openrouter.ai/api/v1"), 0), (local, to(Kind::Claude, "haiku", ""), 0),
            (to(Kind::Ollama, "a", ""), to(Kind::Ollama, "b", ""), 1), (to(Kind::Ollama, "a", ""), to(Kind::Ollama, "a:cloud", ""), 0),
        ] {
            with(|c| c.set_agents(from));
            sample(0, &[(Who::User, "prywatne")], false, true, "");
            with(|c| {
                c.set_agents(new);
                assert_eq!((c.talks[0].msgs.len(), c.talks[0].old.len()), (kept, kept), "{:?}", c.agents[0]);
            });
        }
    }

    #[test]
    fn obrazy_szkicu() {
        let photo = image::tests::sample(20, 10);
        sample(0, &[], false, false, "");
        with(|c| {
            for _ in 0..MAX_IMAGES + 1 {
                c.add(Ok(photo.clone()));
            }
            assert_eq!((c.images.len(), c.note.is_empty()), (MAX_IMAGES, false));
            c.loading = 1;
            c.submit(HWND::default());
            assert_eq!(c.images.len(), MAX_IMAGES, "czeka na wczytywany obraz");
            c.loading = 0;
        });
        click(Act::Detach(1), HWND::default());
        click(Act::Detach(9), HWND::default()); // przycisk z poprzedniej klatki
        assert_eq!(draft_images(), (MAX_IMAGES - 1, 0));
        // Błąd oddaje pytanie razem z obrazami; w starszych wiadomościach zostają same miniatury.
        with(|c| {
            let images = std::mem::take(&mut c.images);
            c.talks[0].msgs = vec![Line { images: vec![photo.clone(); 2], ..Line::new(Who::User, "a") }, Line::new(Who::Model, "b"), Line { images, ..Line::new(Who::User, "") }];
            c.talks[0].forget();
            let kept: Vec<_> = c.talks[0].msgs.iter().map(|m| Msg::from(m).images.len()).collect();
            assert_eq!((kept, c.talks[0].msgs[0].images.len()), (vec![1, 0, 3], 2));
            assert!(Msg::from(&c.talks[0].msgs[0]).text.contains("niedostępny"));
            c.talks[0].msgs.push(Line::new(Who::Model, ""));
        });
        let turn = with(|c| c.talks[0].turn).unwrap();
        // Wybrany jest już inny agent: pytanie zostaje w swojej rozmowie, bo Enter wysłałby je do niego.
        click(Act::Agent(1), HWND::default());
        INBOX.lock().unwrap().push(("gemma".into(), turn, Event::Error("Ollama nie działa".into())));
        pump(HWND::default());
        with(|c| {
            assert_eq!((c.images.len(), c.talks[0].msgs.len(), c.talks[0].msgs[2].images.len(), c.talks[0].msgs[3].who), (0, 4, 3, Who::Error));
            *c.talks[0].msgs.last_mut().unwrap() = Line::new(Who::Model, "");
        });
        click(Act::Agent(0), HWND::default());
        let turn = with(|c| c.talks[0].turn).unwrap();
        INBOX.lock().unwrap().push(("gemma".into(), turn, Event::Error("Model nie widzi obrazów".into())));
        pump(HWND::default());
        with(|c| assert_eq!((c.images.len(), c.talks[0].msgs.len(), c.talks[0].msgs[2].who), (3, 3, Who::Error)));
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
    #[ignore = "wymaga Ollamy z domyślnym modelem"]
    fn prawdziwa_odpowiedz_ollamy() {
        live(agent::defaults().remove(0));
    }

    #[test]
    #[ignore = "zużywa odrobinę limitu Claude'a"]
    fn prawdziwa_odpowiedz_claude() {
        live(agent::defaults().remove(1));
    }

    fn live(agent: Agent) {
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
        let (tx, rx) = std::sync::mpsc::channel();
        let claude = agent.kind == Kind::Claude;
        let ask = Msg { images: vec![image::tests::sample(200, 100).jpeg], ..msg(true, "Ile to 9 razy 6 i jaki kolor ma lewa połowa obrazu? Odpowiedz jednym zdaniem.") };
        let _handle = send(agent, vec![ask], true, move |e| _ = tx.send(e));
        let mut parts = String::new();
        let full = loop {
            match rx.recv_timeout(Duration::from_secs(60)).expect("koniec odpowiedzi") {
                Event::Delta(t) => parts += &t,
                Event::Done(full) => break full,
                e => panic!("{e:?}"),
            }
        };
        println!("{parts}");
        assert!(parts.contains("54") && parts.to_lowercase().contains("czerwon"), "{parts}");
        assert_eq!(full.is_some(), claude);
        assert_eq!(full.as_deref().unwrap_or(&parts).trim(), parts.trim());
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
    fn pytania_bez_odpowiedzi_ida_razem() {
        let jpeg = |n| vec![Arc::new(vec![n])];
        let msg = |user, text: &str, images| Msg { user, text: text.into(), images };
        let all = alternating([msg(true, "a", jpeg(1)), msg(true, "", jpeg(2)), msg(true, "b", vec![]), msg(false, "c", vec![]), msg(true, "d", vec![])].into_iter());
        assert_eq!(all.iter().map(|m| (m.user, m.text.as_str(), m.images.len())).collect::<Vec<_>>(), [(true, "a\n\nb", 2), (false, "c", 0), (true, "d", 0)]);
    }

    #[test]
    fn pusta_odpowiedz_to_blad() {
        let mut t = Talk { msgs: vec![Line::new(Who::User, "pytanie"), Line::new(Who::Model, "")], ..Default::default() };
        assert_eq!(t.take(0, Event::Done(None), true).unwrap().text, "pytanie");
        assert!(t.msgs.len() == 1 && t.msgs[0].who == Who::Error);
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
        assert!(t.take(4, Event::Error("brak sieci".into()), true).is_none(), "ostatnia jest odpowiedź, nie pytanie");
        assert_eq!(t.msgs.len(), 3, "pusta odpowiedź ustępuje błędowi");
        assert!(t.msgs[2].who == Who::Error);
    }

    #[test]
    fn pytanie_wraca_po_bledzie_a_wynik_poprawia_kawalki() {
        let ask = || Talk { msgs: vec![Line::new(Who::User, "pytanie"), Line::new(Who::Model, "")], ..Default::default() };
        let mut t = ask();
        assert_eq!(t.take(0, Event::Error("e".into()), true).unwrap().text, "pytanie");
        assert_eq!(t.msgs.len(), 1, "zostaje sam błąd");
        let mut t = ask();
        assert!(t.take(0, Event::Error("e".into()), false).is_none(), "w polu jest już nowy tekst");
        assert_eq!(t.msgs.len(), 2);
        let mut t = ask();
        t.take(0, Event::Delta("raz raz ".into()), true);
        t.take(0, Event::Done(Some("raz dwa".into())), true);
        assert_eq!(t.msgs[1].text, "raz dwa");
    }
}
