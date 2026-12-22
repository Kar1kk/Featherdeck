//! Agenci czatu z ustawień (`Chat.Agents`) i ich klucze API z Menedżera poświadczeń Windows.
//! Te same zasady i wartości domyślne ma okno ustawień: Core/ChatAgents.cs.

use crate::lang::{tr, trf};
use super::text;
use std::net::IpAddr;
use windows::{Data::Json::*, Foundation::Uri, Win32::Security::Credentials::*, core::*};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Model w Ollamie na tym komputerze.
    Ollama,
    /// Zainstalowane Claude Code (subskrypcja, bez klucza).
    Claude,
    /// Dowolny serwer z API zgodnym z OpenAI (`/chat/completions`).
    OpenAi,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Agent {
    /// Stały: po nim rozmowa i klucz API trafiają do właściwego agenta także po zmianie nazwy i kolejności.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub model: String,
    pub url: String,
    /// Dodatkowe polecenia dopisane do `SYSTEM`.
    pub prompt: String,
}

const MAX_NAME: usize = 40;
const MAX_MODEL: usize = 200;
const MAX_PROMPT: usize = 2000;

pub fn defaults() -> Vec<Agent> {
    let agent = |id: &str, name: &str, kind, model: &str| Agent { id: id.into(), name: name.into(), kind, model: model.into(), url: "".into(), prompt: "".into() };
    vec![agent("gemma", "Gemma", Kind::Ollama, "gemma4:12b"), agent("claude", "Claude", Kind::Claude, "haiku")]
}

pub fn read() -> Vec<Agent> {
    parse(crate::settings().and_then(|o| o.GetNamedObject(h!("Chat")).ok()))
}

/// Brak klucza i pusta lista dają dwóch domyślnych agentów; zła wartość wypada sama, a wpis o nieznanym rodzaju cały.
fn parse(chat: Option<JsonObject>) -> Vec<Agent> {
    let mut out: Vec<Agent> = Vec::new();
    let list = chat.and_then(|c| c.GetNamedArray(h!("Agents")).ok());
    for o in list.into_iter().flatten().filter_map(|v| v.GetObject().ok()) {
        let get = |key: &str, max: usize| text(&o, key).unwrap_or_default().trim().chars().take(max).collect::<String>();
        let (kind, label) = match get("Kind", 20).as_str() {
            "ollama" => (Kind::Ollama, "Ollama"),
            "claude" => (Kind::Claude, "Claude"),
            "openai" => (Kind::OpenAi, "OpenAI"),
            _ => continue,
        };
        let used = |id: &str| out.iter().any(|a| a.id == id);
        let mut id = text(&o, "Id").unwrap_or_default();
        if id.is_empty() || id.len() > 40 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || used(&id) {
            id = (out.len() + 1..).map(|n| format!("agent-{n}")).find(|n| !used(n)).unwrap();
        }
        let model = get("Model", MAX_MODEL);
        let name = [get("Name", MAX_NAME), model.chars().take(MAX_NAME).collect(), label.into()].into_iter().find(|n| !n.is_empty()).unwrap();
        out.push(Agent { id, name, kind, model, url: base(&get("Url", 500)).into(), prompt: get("Prompt", MAX_PROMPT) });
    }
    if out.is_empty() { defaults() } else { out }
}

/// Adres bazowy także wtedy, gdy ktoś wkleił pełny adres zapytania.
fn base(url: &str) -> &str {
    let url = url.trim_end_matches('/');
    url.strip_suffix("/chat/completions").unwrap_or(url).trim_end_matches('/')
}

impl Agent {
    /// Gdzie trafiają wiadomości, jednym zdaniem.
    pub fn about(&self) -> String {
        match self.kind {
            Kind::Ollama if self.model.ends_with("cloud") => tr("Działa na serwerach Ollamy, nie na Twoim komputerze.", "Runs on Ollama’s servers, not on your computer.").into(),
            Kind::Ollama => tr("Działa na Twoim komputerze, bez internetu i limitów.", "Runs on your computer, with no internet or limits.").into(),
            Kind::Claude => tr("Zużywa limit Twojej subskrypcji Claude Code.", "Uses your Claude Code subscription limit.").into(),
            Kind::OpenAi => match Server::parse(&self.url) {
                Err(e) => e.into(),
                Ok(s) if s.here => trf!("Działa na Twoim komputerze ({}:{}).", "Runs on your computer ({}:{}).", s.host, s.port),
                Ok(s) if s.near => trf!("Wiadomości idą do {} w Twojej sieci.", "Messages go to {} on your network.", s.host),
                Ok(s) => trf!("Wiadomości idą do {}.", "Messages go to {}.", s.host),
            },
        }
    }

    /// Do kogo trafia rozmowa, dokładniej niż `about`: dla serwera razem z portem i szyfrowaniem, tak jak przy kluczu API.
    pub fn recipient(&self) -> String {
        match self.kind {
            Kind::OpenAi => Server::parse(&self.url).map(|s| s.origin()).unwrap_or_default(),
            _ => self.about(),
        }
    }
}

/// Serwer z adresu bazowego agenta.
#[derive(PartialEq, Debug)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub https: bool,
    /// Ścieżka bazowa bez końcowego ukośnika, np. „/v1”.
    pub path: String,
    /// Ten komputer.
    pub here: bool,
    /// Ten komputer albo sieć domowa: bez serwera proxy, wolno też http.
    pub near: bool,
}

impl Server {
    fn origin(&self) -> String {
        format!("{}://{}:{}", if self.https { "https" } else { "http" }, self.host, self.port)
    }

    /// Bez szyfrowania tylko do tego komputera i sieci domowej, i to po adresie IP: nazwa mogłaby prowadzić gdziekolwiek.
    pub fn parse(url: &str) -> std::result::Result<Self, &'static str> {
        let bad = tr("Agent nie ma poprawnego adresu serwera. Wpisz go w ustawieniach na stronie „Czat”.", "The agent has no valid server address. Enter it on the Chat page in settings.");
        let u = Uri::CreateUri(&HSTRING::from(base(url.trim()))).map_err(|_| bad)?;
        let s = |r: Result<HSTRING>| r.map(|s| s.to_string()).unwrap_or_default();
        let (scheme, host) = (s(u.SchemeName()), s(u.Host()).trim_matches(['[', ']']).to_lowercase());
        if !matches!(scheme.as_str(), "http" | "https") || host.is_empty() {
            return Err(bad);
        }
        // Klucz w adresie trafiłby do settings.json.
        if [s(u.UserName()), s(u.Password()), s(u.Query()), s(u.Fragment())].iter().any(|p| !p.is_empty()) {
            return Err(tr("Adres serwera nie może zawierać hasła, „?” ani „#”. Klucz API ma osobne pole w ustawieniach.", "The server address can’t contain a password, “?” or “#”. The API key has its own field in settings."));
        }
        let ip = host.parse::<IpAddr>().ok();
        let (here, near) = match ip.map(|ip| ip.to_canonical()).ok_or(()) {
            Ok(IpAddr::V4(ip)) => (ip.is_loopback(), ip.is_private() || ip.is_link_local()),
            Ok(IpAddr::V6(ip)) => (ip.is_loopback(), ip.is_unique_local() || ip.is_unicast_link_local()),
            Err(_) => (host == "localhost", false),
        };
        let https = scheme == "https";
        if !https && !here && !near {
            return Err(tr("Do serwera w internecie potrzebny jest adres https://. Zwykłe http:// działa tylko na tym komputerze i w sieci domowej (adres IP).", "A server on the internet needs an https:// address. Plain http:// works only on this computer and your home network (IP address)."));
        }
        let host = ip.map(|ip| ip.to_string()).unwrap_or(host); // jeden zapis IPv6 po obu stronach
        Ok(Self { host, port: u.Port().map_err(|_| bad)? as u16, https, path: s(u.Path()).trim_end_matches('/').into(), here, near: here || near })
    }
}

fn target(id: &str) -> HSTRING {
    // FEATHERDECK_DIR = kopia testowa okna ustawień; ma osobne klucze.
    let test = if cfg!(test) || std::env::var_os("FEATHERDECK_DIR").is_some_and(|d| !d.is_empty()) { ".Test" } else { "" };
    format!("Featherdeck.Chat{test}:{id}").into()
}

/// Klucz API zapisany przez okno ustawień. Tylko dla serwera, dla którego go podano: po zmianie adresu agenta nie może pójść gdzie indziej.
pub fn key(id: &str, to: &Server) -> Option<String> {
    unsafe {
        let mut c: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(&target(id), CRED_TYPE_GENERIC, None, &mut c).ok()?;
        let owner = if (*c).UserName.is_null() { String::new() } else { (*c).UserName.to_string().unwrap_or_default() };
        let (bytes, len) = ((*c).CredentialBlob, (*c).CredentialBlobSize as usize);
        let text = if bytes.is_null() { String::new() } else {
            String::from_utf16_lossy(&std::slice::from_raw_parts(bytes, len).chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>())
        };
        CredFree(c.cast());
        Some(text).filter(|t| !t.is_empty() && owner == to.origin())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents(json: &str) -> Vec<Agent> {
        parse(JsonObject::Parse(&HSTRING::from(json)).ok())
    }

    /// Prawdziwy Menedżer poświadczeń: wpis tylko na czas logowania, usuwany na końcu.
    #[test]
    fn klucz_tylko_dla_swojego_serwera() {
        let (id, server) = (format!("test-{}", std::process::id()), |url| Server::parse(url).unwrap());
        let (mut name, mut user) = (target(&id).to_vec(), HSTRING::from("https://api.example.com:443").to_vec());
        name.push(0);
        user.push(0);
        let mut blob: Vec<u8> = "tajny-ą".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC, Persist: CRED_PERSIST_SESSION, TargetName: PWSTR(name.as_mut_ptr()), UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlob: blob.as_mut_ptr(), CredentialBlobSize: blob.len() as u32, ..Default::default()
        };
        unsafe { CredWriteW(&c, 0) }.unwrap();
        let got = ["https://api.example.com/v1", "https://api.example.com:8443/v1", "https://example.net/v1"].map(|u| key(&id, &server(u)));
        unsafe { CredDeleteW(&target(&id), CRED_TYPE_GENERIC, None) }.unwrap();
        assert_eq!(got, [Some("tajny-ą".to_string()), None, None]);
        assert_eq!(key(&id, &server("https://api.example.com/v1")), None);
    }

    #[test]
    fn brak_ustawien_daje_dwoch_agentow() {
        for json in ["{}", r#"{"Agents":[]}"#, r#"{"Agents":"x"}"#, r#"{"Agents":[1,null,"a",{},{"Kind":"inny"}]}"#] {
            assert_eq!(agents(json), defaults(), "{json}");
        }
        assert_eq!(parse(None), defaults());
    }

    /// Te same dane i wynik co w SelfCheck.cs.
    #[test]
    fn zle_wartosci_nie_psuja_reszty() {
        let a = agents(r#"{"Agents":[
            {"Id":"a b","Kind":"openai","Name":"  ","Model":" m1 ","Url":" https://api.example.com/v1/chat/completions/ ","Prompt":7},
            {"Id":"x","Kind":"ollama","Name":5},
            {"Id":"x","Kind":"claude","Name":"Ąę","Model":null,"Extra":1},
            {"Id":"y","Kind":"OLLAMA"}
        ]}"#);
        let got: Vec<_> = a.iter().map(|a| (a.id.as_str(), a.name.as_str(), a.kind, a.model.as_str(), a.url.as_str())).collect();
        assert_eq!(got, [
            ("agent-1", "m1", Kind::OpenAi, "m1", "https://api.example.com/v1"),
            ("x", "Ollama", Kind::Ollama, "", ""),
            ("agent-3", "Ąę", Kind::Claude, "", ""),
        ]);
        let long = agents(&format!(r#"{{"Agents":[{{"Kind":"ollama","Name":"{0}","Prompt":"{0}"}}]}}"#, "ż".repeat(3000)));
        assert_eq!((long[0].name.chars().count(), long[0].prompt.chars().count()), (MAX_NAME, MAX_PROMPT));
    }

    /// Ta sama tabela co w SelfCheck.cs.
    #[test]
    fn adresy_serwerow() {
        for (url, here, near) in [
            ("https://api.openai.com/v1", false, false), ("https://openrouter.ai/api/v1/", false, false), ("http://127.0.0.1:1234/v1", true, true),
            ("http://localhost:8080", true, true), ("http://192.168.1.5:11434/v1", false, true), ("http://10.0.0.2/v1", false, true),
            ("http://[::1]:8080/v1", true, true), ("http://[fd00::5]/v1", false, true), ("https://192.168.1.5/v1", false, true),
        ] {
            let s = Server::parse(url).unwrap_or_else(|e| panic!("{url}: {e}"));
            assert_eq!((s.here, s.near), (here, near), "{url}");
        }
        for url in [
            "", "x", "ftp://127.0.0.1/", "file:///c:/x", "http://example.com/v1", "http://8.8.8.8/v1", "http://127.0.0.1.example.com/v1", "http://192.168.1.5.example.com",
            "http://172.32.0.1/v1", "http://[2001:db8::1]/v1", "https://user:pass@example.com/v1", "https://example.com/v1?key=x", "https://example.com/v1#x", "http://nas/v1",
        ] {
            assert!(Server::parse(url).is_err(), "{url}");
        }
        let s = Server::parse("https://api.example.com/v1/chat/completions").unwrap();
        assert_eq!((s.host.as_str(), s.port, s.https, s.path.as_str()), ("api.example.com", 443, true, "/v1"));
        assert_eq!(Server::parse("http://localhost:8080").unwrap().path, "");
    }
}
