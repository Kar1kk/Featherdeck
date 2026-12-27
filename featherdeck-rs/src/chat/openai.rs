//! Agent z serwera zgodnego z OpenAI (OpenAI, OpenRouter, Gemini, LM Studio, llama.cpp): `POST …/chat/completions`, odpowiedź jako SSE.

use crate::lang::{tr, trf};
use super::{Event, Msg, Outcome, Stop, Turn, agent::{Agent, Server, key}, image, js, object, system, text, without_images};
use crate::http::Stream;
use std::io::{BufRead, BufReader, Read};
use windows::{Data::Json::*, Win32::Networking::WinHttp::*, core::*};

pub(super) fn body(agent: &Agent, history: &[Msg]) -> String {
    let mut body = format!(r#"{{"model":{},"stream":true,"messages":[{{"role":"system","content":{}}}"#, js(&agent.model), js(&system(agent)));
    for m in history {
        let content = if m.images.is_empty() { js(&m.text) } else {
            // Tekst tylko wtedy, gdy jest: część serwerów odrzuca pusty.
            let text = (!m.text.is_empty()).then(|| format!(r#"{{"type":"text","text":{}}}"#, js(&m.text)));
            let images = m.images.iter().map(|i| format!(r#"{{"type":"image_url","image_url":{{"url":"data:image/jpeg;base64,{}"}}}}"#, image::base64(i)));
            format!("[{}]", text.into_iter().chain(images).collect::<Vec<_>>().join(","))
        };
        body += &format!(r#",{{"role":"{}","content":{content}}}"#, if m.user { "user" } else { "assistant" });
    }
    body + "]}"
}

/// `new_image`: obraz jest w samym nowym pytaniu, więc da się go usunąć ze szkicu.
pub(super) fn ask(agent: &Agent, history: &[Msg], new_image: bool, turn: &Turn) -> Outcome {
    let to = Server::parse(&agent.url)?;
    ask_with(agent, history, new_image, turn, &to, key(&agent.id, &to))
}

fn ask_with(agent: &Agent, history: &[Msg], new_image: bool, turn: &Turn, to: &Server, key: Option<String>) -> Outcome {
    let mut headers = String::from("Content-Type: application/json\r\nAccept: text/event-stream\r\n");
    if let Some(k) = &key {
        // Znak nowej linii dopisałby własne nagłówki.
        if !k.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(tr("Zapisany klucz API ma niedozwolone znaki. Wklej go jeszcze raz w ustawieniach na stronie „Czat”.", "The saved API key has invalid characters. Paste it again on the Chat page in settings.").into());
        }
        headers += &format!("Authorization: Bearer {k}\r\n");
    }
    let s = Stream::post(to, &format!("{}/chat/completions", to.path), &headers, body(agent, history).into_bytes(), |a| turn.arm(Stop::Http(a)))
        .map_err(|e| network(&e, &to.host))?;
    let code = s.status;
    let mut r = BufReader::new(s);
    if code != 200 {
        let mut text = Vec::new();
        let _ = r.take(64 * 1024).read_to_end(&mut text);
        let images = history.iter().any(|m| !m.images.is_empty());
        // Starych obrazów nie da się usunąć z rozmowy, a powodu odmowy nie da się pewnie rozpoznać, więc druga próba idzie bez nich.
        // Nie po przeciążeniu serwera: wtedy model straciłby obraz, który widzi.
        if images && !matches!(code, 401 | 408 | 429 | 501..) && !new_image {
            return ask_with(agent, &without_images(history), false, turn, to, key);
        }
        return Err(refusal(code, &String::from_utf8_lossy(&text), agent, &to.host, key.as_deref(), images));
    }
    let mut ended = false; // część serwerów kończy samym zamknięciem połączenia, bez „[DONE]”
    let mut line = Vec::new();
    loop {
        line.clear();
        match r.read_until(b'\n', &mut line) {
            Ok(0) if ended => return Ok(()),
            Ok(0) | Err(_) => return Err(trf!("{} przerwał odpowiedź.", "{} stopped mid-answer.", to.host)),
            Ok(_) => {}
        }
        match parse(&String::from_utf8_lossy(&line)) {
            Some(Part::Text(t, end)) => {
                ended |= end;
                if !t.is_empty() && !turn.emit(Event::Delta(t)) {
                    return Ok(());
                }
            }
            Some(Part::Done) => return Ok(()),
            Some(Part::Error(e)) => return Err(format!("{}: {}", to.host, hide(e, key.as_deref()))),
            None => {}
        }
    }
}

#[derive(PartialEq, Debug)]
enum Part {
    /// Kawałek odpowiedzi i czy model na nim skończył.
    Text(String, bool),
    Done,
    Error(String),
}

/// Linijka SSE → kawałek; None = pusta linijka, komentarz podtrzymujący połączenie albo coś, czego nie znamy.
fn parse(line: &str) -> Option<Part> {
    let data = line.trim_end().strip_prefix("data:")?.trim_start();
    if data == "[DONE]" {
        return Some(Part::Done);
    }
    let o = JsonObject::Parse(&HSTRING::from(data)).ok()?;
    if let Some(e) = message(&o) {
        return Some(Part::Error(e));
    }
    let choice = o.GetNamedArray(h!("choices")).ok()?.GetObjectAt(0).ok()?;
    let part = object(&choice, "delta").and_then(|d| text(&d, "content")).unwrap_or_default();
    Some(Part::Text(part, text(&choice, "finish_reason").is_some()))
}

/// `{"error":{"message":…}}` albo `{"error":"…"}`.
fn message(o: &JsonObject) -> Option<String> {
    object(o, "error").and_then(|e| text(&e, "message")).or_else(|| text(o, "error"))
}

/// Serwer może powtórzyć w błędzie to, co dostał; klucz nie ma prawa trafić na ekran.
fn hide(said: String, key: Option<&str>) -> String {
    match key { Some(k) => said.replace(k, "•••"), None => said }
}

fn refusal(code: u32, body: &str, agent: &Agent, host: &str, key: Option<&str>, images: bool) -> String {
    // Gemini zwraca błąd w jednoelementowej tablicy.
    let o = JsonObject::Parse(&HSTRING::from(body)).or_else(|_| JsonArray::Parse(&HSTRING::from(body)).and_then(|a| a.GetObjectAt(0))).ok();
    // Klucz znika przed ucięciem, bo uciętego nie dałoby się rozpoznać.
    let said = o.as_ref().and_then(message).map(|m| hide(m, key).chars().take(300).collect::<String>()).unwrap_or_default();
    match code {
        // Bez słów serwera: bywa w nich kawałek klucza.
        401 | 403 if key.is_none() => trf!("{host} wymaga klucza API. Wpisz go w ustawieniach na stronie „Czat”.", "{host} requires an API key. Enter it on the Chat page in settings."),
        401 => trf!("{host} odrzucił klucz API. Sprawdź go w ustawieniach na stronie „Czat”.", "{host} rejected the API key. Check it on the Chat page in settings."),
        _ if images && (code == 415 || said.to_lowercase().contains("image")) => trf!("Model {} nie przyjął obrazu. {said}", "The model {} didn’t accept the image. {said}", agent.model).trim_end().into(),
        404 if said.is_empty() => trf!("{host} nie zna tego adresu albo modelu {}.", "{host} doesn’t know this address or the model {}.", agent.model),
        429 => trf!("{host}: limit zapytań albo środków. {said}", "{host}: out of requests or credit. {said}").trim_end().into(),
        _ if said.is_empty() => trf!("{host} odpowiedział błędem {code}.", "{host} returned error {code}."),
        _ => format!("{host}: {said}"),
    }
}

fn network(e: &Error, host: &str) -> String {
    match (e.code().0 & 0xFFFF) as u32 {
        ERROR_WINHTTP_NAME_NOT_RESOLVED => trf!("Nie znaleziono serwera {host}. Sprawdź adres i internet.", "Server {host} was not found. Check the address and your internet."),
        ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_CONNECTION_ERROR => trf!("Nie można połączyć się z {host}. Sprawdź, czy serwer działa.", "Can’t connect to {host}. Check that the server is running."),
        ERROR_WINHTTP_TIMEOUT => trf!("{host} nie odpowiada.", "{host} isn’t responding."),
        ERROR_WINHTTP_SECURE_FAILURE => trf!("{host} ma certyfikat, któremu Windows nie ufa.", "{host} has a certificate Windows doesn’t trust."),
        code => trf!("Połączenie z {host} nie udało się (błąd {code}).", "Connecting to {host} failed (error {code})."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{agent::Kind, alternating, halt, tests::{serve, turn}};
    use std::{sync::Arc, time::{Duration, Instant}};

    const KEY: &str = "tajny-klucz-123";

    fn agent(url: &str) -> Agent {
        Agent { id: "x".into(), name: "X".into(), kind: Kind::OpenAi, model: "m1".into(), url: url.into(), prompt: "".into() }
    }

    fn ask_to(agent: &Agent, history: &[Msg], turn: &Turn, key: Option<String>) -> Outcome {
        ask_with(agent, history, history.last().is_some_and(|m| !m.images.is_empty()), turn, &Server::parse(&agent.url)?, key)
    }

    fn msg(text: &str, image: bool) -> Msg {
        Msg { user: true, text: text.into(), images: if image { vec![Arc::new(b"Featherdeck".to_vec())] } else { vec![] } }
    }

    fn answer(code: &str, parts: &[&str]) -> Vec<String> {
        std::iter::once(format!("HTTP/1.1 {code}\r\nConnection: close\r\n\r\n")).chain(parts.iter().map(|p| p.to_string())).collect()
    }

    #[test]
    fn tresc_z_obrazem_i_bez() {
        let o = JsonObject::Parse(&HSTRING::from(body(&agent(""), &[msg("a\"b", true), msg("samo", false), msg("", true)]))).unwrap();
        let m = o.GetNamedArray(h!("messages")).unwrap();
        assert_eq!((text(&o, "model").unwrap().as_str(), o.GetNamedBoolean(h!("stream")).unwrap(), m.Size().unwrap()), ("m1", true, 4));
        let parts = m.GetObjectAt(1).unwrap().GetNamedArray(h!("content")).unwrap();
        assert_eq!(text(&parts.GetObjectAt(0).unwrap(), "text").unwrap(), "a\"b");
        assert_eq!(text(&object(&parts.GetObjectAt(1).unwrap(), "image_url").unwrap(), "url").unwrap(), "data:image/jpeg;base64,RmVhdGhlcmRlY2s=");
        assert_eq!(text(&m.GetObjectAt(2).unwrap(), "content").unwrap(), "samo", "bez obrazu zwykły napis: starsze serwery nie znają tablicy");
        assert_eq!(m.GetObjectAt(3).unwrap().GetNamedArray(h!("content")).unwrap().Size().unwrap(), 1);
    }

    #[test]
    fn linijki_strumienia() {
        assert_eq!(parse(r#"data: {"choices":[{"delta":{"content":"Żół"},"finish_reason":null}]}"#), Some(Part::Text("Żół".into(), false)));
        assert_eq!(parse(r#"data:{"choices":[{"delta":{},"finish_reason":"stop"}]}"#), Some(Part::Text("".into(), true)));
        assert_eq!(parse("data: [DONE]\r\n"), Some(Part::Done));
        assert_eq!(parse(r#"data: {"error":{"message":"przeciążony","code":502}}"#), Some(Part::Error("przeciążony".into())));
        for s in ["", ": OPENROUTER PROCESSING", "event: x", "data: {", r#"data: {"choices":[]}"#, r#"data: {"usage":{}}"#] {
            assert_eq!(parse(s), None, "{s}");
        }
    }

    #[test]
    fn odpowiedz_z_serwera_i_klucz_w_naglowku() {
        // Znak wielobajtowy rozcięty między pakietami, komentarz i koniec bez „[DONE]”.
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"Cześć\"}}]}\n\n";
        let (addr, asked) = serve("127.0.0.1:0", vec![
            answer("200 OK", &[": czekaj\n\n", &stream[..40], &stream[40..], "data: [DONE]\n\n"]),
            answer("200 OK", &["data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"stop\"}]}\n"]),
            answer("200 OK", &["data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n"]),
        ]);
        let a = agent(&format!("http://{addr}/v1"));
        let (t, seen) = turn();
        ask_to(&a, &[msg("hej", false)], &t, Some(KEY.into())).unwrap();
        assert_eq!(*seen.lock().unwrap(), [Event::Delta("Cześć".into())]);
        let r = asked.recv().unwrap();
        assert!(r.starts_with("POST /v1/chat/completions HTTP/1.1\r\n") && r.contains(&format!("\r\nAuthorization: Bearer {KEY}\r\n")), "{r}");
        ask_to(&a, &[msg("hej", false)], &t, None).unwrap();
        assert!(!asked.recv().unwrap().contains("Authorization"));
        assert!(ask_to(&a, &[msg("hej", false)], &t, None).unwrap_err().contains("przerwał"), "urwana odpowiedź to błąd");
    }

    #[test]
    fn bledy_sa_zdaniami_bez_klucza() {
        let said = format!(r#"{{"error":{{"message":"Zły klucz {KEY}"}}}}"#);
        let cut = format!(r#"{{"error":{{"message":"{}{KEY}"}}}}"#, "x".repeat(290));
        let (addr, _asked) = serve("127.0.0.1:0", vec![
            answer("400 Bad", &[&cut]), answer("401 Unauthorized", &[&said]), answer("401 Unauthorized", &["{}"]), answer("500 Error", &[&said]), answer("400 Bad", &[r#"[{"error":{"message":"image_url is not supported"}}]"#]),
            answer("302 Found\r\nLocation: http://127.0.0.1:1/", &[]), answer("404 Not Found", &["<html>"]), answer("200 OK", &[&format!("data: {said}\n")]),
        ]);
        let a = agent(&format!("http://{addr}/v1"));
        let err = |image: bool, key: Option<&str>| {
            let e = ask_to(&a, &[msg("hej", image)], &turn().0, key.map(Into::into)).unwrap_err();
            assert!(!e.contains(KEY), "{e}");
            e
        };
        assert!(err(false, Some(KEY)).ends_with("x•••"), "klucz na granicy ucięcia");
        assert!(err(false, Some(KEY)).contains("odrzucił klucz API"));
        assert!(err(false, None).contains("wymaga klucza API"));
        assert_eq!(err(false, Some(KEY)), "127.0.0.1: Zły klucz •••");
        assert_eq!(err(true, None), "Model m1 nie przyjął obrazu. image_url is not supported");
        assert!(err(false, Some(KEY)).contains("302"), "przekierowanie zabrałoby klucz pod inny adres");
        assert!(err(false, None).contains("nie zna tego adresu albo modelu m1"));
        assert!(err(false, Some(KEY)).contains("Zły klucz •••"));

        let e = |url: &str, key: &str| ask_to(&agent(url), &[msg("hej", false)], &turn().0, Some(key.into())).unwrap_err();
        assert!(e("http://example.com/v1", KEY).contains("https://"), "bez szyfrowania nic nie wychodzi");
        assert!(e("http://127.0.0.1:1/v1", KEY).contains("Nie można połączyć się z 127.0.0.1"));
        assert!(e("http://127.0.0.1:1/v1", "a\r\nX: y").contains("niedozwolone znaki"));
    }

    #[test]
    fn stary_obraz_nie_blokuje_rozmowy() {
        let ok = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"stop\"}]}\n";
        let refused = || answer("400 Bad", &[r#"{"error":"content must be a string"}"#]);
        let (addr, asked) = serve("127.0.0.1:0", vec![refused(), answer("200 OK", &[ok]), refused(), answer("200 OK", &[ok])]);
        let (a, (t, seen)) = (agent(&format!("http://{addr}/v1")), turn());
        let old = [msg("co to?", true), msg("a tekstem?", false)];
        // Drugi raz: pytanie z obrazem nie doczekało się odpowiedzi, więc jest złączone z nowym.
        for history in [old.to_vec(), alternating(old.into_iter())] {
            ask_with(&a, &history, false, &t, &Server::parse(&a.url).unwrap(), Some(KEY.into())).unwrap();
            assert!(asked.recv().unwrap().contains("image_url"));
            let second = asked.recv().unwrap();
            assert!(second.contains("już niedostępny") && !second.contains("image_url") && second.contains(KEY), "{second}");
        }
        assert_eq!(*seen.lock().unwrap(), vec![Event::Delta("a".into()); 2]);
    }

    #[test]
    fn stop_przerywa_czekanie_i_ipv6_dziala() {
        let (addr, asked) = serve("[::1]:0", vec![vec![String::new(); 60]]); // przyjmuje i milczy 3 s
        let a = agent(&format!("http://{addr}/v1"));
        let (t, seen) = turn();
        let state = t.state.clone();
        let stop = std::thread::spawn(move || {
            asked.recv_timeout(Duration::from_secs(5)).expect("zapytanie nie dotarło");
            let mut s = state.lock().unwrap();
            s.cancelled = true;
            halt(s.stop.take());
            Instant::now()
        });
        let e = ask_to(&a, &[msg("hej", false)], &t, None).unwrap_err();
        assert!(e.contains("12017"), "przerwane, a nie nieudane: {e}");
        assert!(stop.join().unwrap().elapsed() < Duration::from_millis(500), "nie czeka na serwer");
        assert!(seen.lock().unwrap().is_empty());
    }
}
