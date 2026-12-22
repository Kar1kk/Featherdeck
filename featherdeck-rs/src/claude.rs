//! Stan sesji Claude Code. Hooki z `~/.claude/settings.json` uruchamiają `featherdeck.exe --claude-hook` ze zdarzeniem
//! w JSON na wejściu; każda sesja ma własny plik w `%APPDATA%\Featherdeck\claude`, więc równoległe sesje się nie
//! nadpisują. Hook nic nie wypisuje, bo stdout części zdarzeń trafia do kontekstu Claude'a.

use std::{collections::HashMap, io::Read, path::PathBuf, time::{Duration, SystemTime}};
use windows::{
    Data::Json::JsonObject, Win32::Foundation::*, Win32::System::Console::*, Win32::System::Diagnostics::ToolHelp::*,
    Win32::System::Threading::*,
    Win32::UI::WindowsAndMessaging::*, core::*,
};

pub const WM_CLAUDE: u32 = WM_APP + 14;
pub const HOOK_ARG: &str = "--claude-hook";
const MAX_LABEL: usize = 80;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Working,
    /// Claude czeka na zgodę albo odpowiedź.
    Waiting,
    Done,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Session {
    pub state: State,
    /// Proces claude.exe: po jego śmierci plik jest nieaktualny, a po nim znajdujemy okno terminala.
    pid: u32,
    /// Podagent, który czeka na zgodę (pusty = główna rozmowa) – praca innych agentów nie gasi czekania.
    agent: String,
    /// Początek ostatniego polecenia, a przed pierwszym nazwa folderu.
    pub label: String,
}

#[derive(PartialEq, Debug)]
enum Change {
    Set(State),
    /// Narzędzie skończyło pracę: zgoda lub odpowiedź już padła.
    Resume,
    End,
    Ignore,
}

fn change(event: &str, detail: &str) -> Change {
    match (event, detail) {
        ("SessionStart", "compact") => Change::Ignore, // kompaktowanie w środku pracy
        ("SessionStart", _) | ("Stop" | "StopFailure" | "Interrupt", _) | ("Notification", "idle_prompt") => Change::Set(State::Done),
        ("UserPromptSubmit", _) => Change::Set(State::Working),
        ("PermissionRequest", _) | ("PreToolUse", "AskUserQuestion" | "ExitPlanMode") => Change::Set(State::Waiting),
        ("Notification", "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog") => Change::Set(State::Waiting),
        ("PostToolUse" | "PostToolUseFailure" | "PermissionDenied", _) => Change::Resume,
        ("SessionEnd", _) => Change::End,
        _ => Change::Ignore,
    }
}

impl Session {
    pub fn parse(text: &str) -> Option<Self> {
        let mut l = text.lines();
        let state = match l.next()? {
            "working" => State::Working,
            "waiting" => State::Waiting,
            "done" => State::Done,
            _ => return None,
        };
        Some(Self { state, pid: l.next()?.parse().ok()?, agent: l.next()?.into(), label: l.next()?.into() })
    }

    fn text(&self) -> String {
        let state = match self.state {
            State::Working => "working",
            State::Waiting => "waiting",
            State::Done => "done",
        };
        format!("{state}\n{}\n{}\n{}\n", self.pid, self.agent, self.label)
    }

    /// Terminal sesji na wierzch. Windows Terminal podpina swoje okno jako właściciela okna konsoli,
    /// więc działa to i dla niego, i dla zwykłej konsoli. Karty terminala nie da się wybrać z zewnątrz.
    pub fn focus(&self) {
        unsafe {
            if AttachConsole(self.pid).is_err() {
                return;
            }
            let h = GetAncestor(GetConsoleWindow(), GA_ROOTOWNER);
            let _ = FreeConsole();
            if h.is_invalid() || !IsWindowVisible(h).as_bool() {
                return;
            }
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE); // zawieszony terminal nie może zatrzymać wyspy
            }
            let _ = SetForegroundWindow(h);
        }
    }
}

fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Featherdeck\claude"))
}

/// pid → (pid rodzica, nazwa exe małymi literami)
pub fn processes() -> HashMap<u32, (u32, String)> {
    let mut out = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.insert(e.th32ProcessID, (e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase()));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn is_claude(exe: &str) -> bool {
    matches!(exe, "claude.exe" | "node.exe")
}

/// Kiedy wystartował proces; None, gdy nie da się tego odczytać.
fn started(pid: u32) -> Option<SystemTime> {
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000; // 1970 w jednostkach FILETIME (100 ns od 1601)
    let (mut start, mut a, mut b, mut c) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let r = GetProcessTimes(h, &mut start, &mut a, &mut b, &mut c);
        let _ = CloseHandle(h);
        r.ok()?;
    }
    let ticks = (start.dwHighDateTime as u64) << 32 | start.dwLowDateTime as u64;
    Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(ticks.checked_sub(UNIX_EPOCH_TICKS)? * 100))
}

/// Najbliższy przodek hooka, który jest procesem Claude Code.
fn claude_pid() -> Option<u32> {
    let all = processes();
    let mut pid = std::process::id();
    for _ in 0..16 {
        pid = all.get(&pid)?.0;
        if is_claude(&all.get(&pid)?.1) {
            return Some(pid);
        }
    }
    None
}

/// Działające sesje, od najstarszej. Pliki po zabitych procesach (bez SessionEnd) są usuwane.
pub fn sessions() -> Vec<Session> {
    let Some(files) = dir().and_then(|d| std::fs::read_dir(d).ok()) else { return vec![] };
    let mut files: Vec<_> = files.flatten().filter_map(|f| {
        let m = f.metadata().ok()?;
        Some((m.created().ok()?, f.path(), m.modified().ok()?))
    }).collect();
    if files.is_empty() {
        return vec![];
    }
    files.sort();
    let all = processes();
    files
        .into_iter()
        .filter_map(|(_, path, saved)| {
            let s = Session::parse(&std::fs::read_to_string(&path).ok()?)?;
            // Proces młodszy niż zapis sesji to obcy program, który dostał po niej ten sam PID.
            if all.get(&s.pid).is_some_and(|p| is_claude(&p.1)) && started(s.pid).is_none_or(|t| t <= saved) {
                return Some(s);
            }
            let _ = std::fs::remove_file(path);
            None
        })
        .collect()
}

/// `featherdeck.exe --claude-hook`: zapisuje zdarzenie i budzi działającą wyspę.
pub fn hook() {
    let mut raw = Vec::new();
    if std::io::stdin().read_to_end(&mut raw).is_ok() && record(&String::from_utf8_lossy(&raw)).is_some() {
        unsafe {
            if let Ok(h) = FindWindowW(w!("Featherdeck.Pill"), None) {
                let _ = PostMessageW(Some(h), WM_CLAUDE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Czy skończone narzędzie działało już, zanim Claude zapytał o zgodę – wtedy to nie na nie czekał.
/// `duration_ms` nie obejmuje czekania na zgodę, a zapas pokrywa start narzędzi z tej samej serii i opóźnienie hooków.
fn ran_before(tool: &str, ran_ms: Option<f64>, waited: Duration) -> bool {
    const SLACK_MS: f64 = 500.0;
    // Te dwa same są pytaniem: ich koniec zawsze oznacza odpowiedź.
    !matches!(tool, "AskUserQuestion" | "ExitPlanMode") && ran_ms.is_some_and(|ms| ms + SLACK_MS > waited.as_millis() as f64)
}

/// None = nic się nie zmieniło.
fn record(json: &str) -> Option<()> {
    let o = JsonObject::Parse(&HSTRING::from(json)).ok()?;
    let get = |k: &str| o.GetNamedString(&HSTRING::from(k)).map(|s| s.to_string()).unwrap_or_default();
    // Nazwa pliku pochodzi z zewnątrz: tylko znaki UUID.
    let id = get("session_id");
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let (event, agent) = (get("hook_event_name"), get("agent_id"));
    let detail = match event.as_str() {
        "SessionStart" => get("source"),
        "Notification" => get("notification_type"),
        _ => get("tool_name"),
    };
    let dir = dir()?;
    let path = dir.join(&id);
    let old = std::fs::read_to_string(&path).ok().and_then(|t| Session::parse(&t));
    let state = match change(&event, &detail) {
        Change::Ignore => return None,
        Change::End => return std::fs::remove_file(path).ok(),
        // Najczęstsze zdarzenie (każde narzędzie): zapis tylko, gdy ta sama rozmowa rzeczywiście czekała.
        Change::Resume => match &old {
            Some(s) if s.state != State::Waiting || s.agent != agent => return None,
            // Plik jest zapisywany tylko przy zmianie, więc jego wiek to czas czekania.
            Some(_) if std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok())
                .is_some_and(|waited| ran_before(&detail, o.GetNamedNumber(h!("duration_ms")).ok(), waited)) => return None,
            _ => State::Working,
        },
        Change::Set(s) => s,
    };
    let prompt = label(&get("prompt"));
    let folder = || PathBuf::from(get("cwd")).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let new = Session {
        state,
        pid: claude_pid()?,
        agent: if state == State::Waiting { label(&agent) } else { String::new() },
        label: if !prompt.is_empty() { prompt } else { old.as_ref().map(|s| s.label.clone()).unwrap_or_else(folder) },
    };
    if old.as_ref() == Some(&new) {
        return None;
    }
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::write(path, new.text()).ok()
}

/// Jedna linijka bez nadmiarowych odstępów, najwyżej MAX_LABEL znaków.
fn label(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        if out.chars().count() >= MAX_LABEL {
            break;
        }
    }
    out.chars().take(MAX_LABEL).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zdarzenia_na_stany() {
        assert_eq!(change("UserPromptSubmit", ""), Change::Set(State::Working));
        assert_eq!(change("PreToolUse", "AskUserQuestion"), Change::Set(State::Waiting));
        assert_eq!(change("PreToolUse", "Bash"), Change::Ignore);
        assert_eq!(change("PostToolUse", "Bash"), Change::Resume);
        assert_eq!(change("Interrupt", ""), Change::Set(State::Done));
        assert_eq!(change("SessionStart", "compact"), Change::Ignore);
        assert_eq!(change("Notification", "auth_success"), Change::Ignore);
    }

    #[test]
    fn rownolegle_narzedzie_nie_gasi_czekania() {
        let waited = Duration::from_secs(10);
        assert!(ran_before("Bash", Some(10_100.0), waited), "działało już przed pytaniem");
        assert!(!ran_before("Bash", Some(2_000.0), waited), "ruszyło po zgodzie");
        assert!(!ran_before("Bash", None, waited), "starszy Claude Code bez duration_ms");
        assert!(!ran_before("AskUserQuestion", Some(10_100.0), waited));
    }

    #[test]
    fn start_procesu_z_przeszlosci() {
        let age = started(std::process::id()).unwrap().elapsed().unwrap();
        assert!(age < Duration::from_secs(600), "{age:?}");
    }

    #[test]
    fn plik_sesji_tam_i_z_powrotem() {
        let s = Session { state: State::Waiting, pid: 42, agent: String::new(), label: label("napraw\n  błąd ") };
        assert_eq!(s.label, "napraw błąd");
        assert_eq!(Session::parse(&s.text()), Some(s));
        assert_eq!(Session::parse("working\n"), None, "plik w trakcie zapisu");
        assert_eq!(label(&"ż".repeat(200)).chars().count(), MAX_LABEL);
    }
}
