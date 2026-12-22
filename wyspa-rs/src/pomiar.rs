//! Porównanie zużycia zasobów z animacjami i bez, na prawdziwych oknach wyspy i prawego panelu:
//! `cargo test --release -- --ignored pomiar_animacji --nocapture` (ok. 10 minut, `POWTORZENIA=1` skraca).
//! Każdy przebieg to osobny proces na niewidocznym pulpicie, z własnym profilem: 30 s spoczynku i 30 s intensywnego użycia.
//! Dane są przykładowe, a scenariusz klika tylko w to, co niczego nie zmienia w systemie. Powiadomień ani schowka nie czyta.

use crate::{island::{Button, Panel}, motion::{self, test::{CLOCK, DRAWN, SHOWN}}, notes, side, *};
use std::time::Duration;

// Wprost, żeby sam pomiar nie dokładał modułów do programu.
windows_core::link!("kernel32.dll" "system" fn QueryProcessCycleTime(process: HANDLE, cycles: *mut u64) -> BOOL);
windows_core::link!("kernel32.dll" "system" fn K32GetProcessMemoryInfo(process: HANDLE, counters: *mut usize, size: u32) -> BOOL);

const PHASE: Duration = Duration::from_secs(30);
const STEP: u32 = 50; // ms
const LOOP: u32 = 10_000; // ms, tyle trwa jeden obrót scenariusza

#[test]
#[ignore = "pomiar, ok. 10 minut"]
fn pomiar_animacji() {
    let runs = std::env::var("POWTORZENIA").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
    let dir = std::env::temp_dir().join("featherdeck-pomiar");
    std::fs::create_dir_all(dir.join("Featherdeck")).unwrap();
    // `TRYBY=full,snappy,bouncy,calm,slide,fade` porównuje style i wejścia. Słowo trafia do wszystkich trzech kluczy, a nieznane nic nie znaczy.
    let modes = std::env::var("TRYBY").unwrap_or("full,off,reduced".into());
    let modes: Vec<&str> = modes.split(',').collect();
    println!("{HEAD}");
    let mut all: Vec<(&str, Vec<f64>)> = Vec::new();
    for _ in 0..runs {
        // Na przemian, żeby zmiana obciążenia komputera nie trafiła w jeden tryb.
        for &mode in &modes {
            std::fs::write(dir.join(r"Featherdeck\settings.json"), format!(r#"{{"Animations":"{mode}","AnimationStyle":"{mode}","AnimationEntrance":"{mode}"}}"#)).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "pomiar::jeden_przebieg", "--nocapture"])
                .env("APPDATA", &dir).env("FEATHERDECK_POMIAR", mode).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let row = text.split("WYNIK ").nth(1).unwrap_or_else(|| panic!("{text}{}", String::from_utf8_lossy(&out.stderr)));
            let row: Vec<f64> = row.lines().next().unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
            println!("{}", line(mode, &row));
            all.push((mode, row));
        }
    }
    println!("Średnie:");
    for mode in modes.iter().copied() {
        let of: Vec<_> = all.iter().filter(|r| r.0 == mode).map(|r| &r.1).collect();
        println!("{}", line(mode, &(0..of[0].len()).map(|i| of.iter().map(|r| r[i]).sum::<f64>() / of.len() as f64).collect::<Vec<_>>()));
    }
}

const HEAD: &str = "| tryb | spoczynek: CPU ms | klatek | MB | użycie: CPU ms | śr. % komputera | szczyt 1 s % | MB na końcu | MB szczyt | klatek | w tym narysowanych | rysowanie śr. ms | p95 ms | odstęp klatek śr. ms | p95 ms | rytm ekranu ms |";

fn line(mode: &str, v: &[f64]) -> String {
    format!("| {mode} | {:.1} | {:.0} | {:.1} | {:.0} | {:.2} | {:.2} | {:.1} | {:.1} | {:.0} | {:.0} | {:.2} | {:.2} | {:.1} | {:.1} | {:.1} |",
        v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12], v[13], v[14])
}

/// Czas procesora w cyklach: GetProcessTimes liczy tylko co 15,6 ms.
fn cpu() -> f64 {
    let mut n = 0u64;
    unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut n) }.unwrap();
    n as f64
}

fn private_mb() -> f64 {
    let mut m = [0usize; 10]; // PROCESS_MEMORY_COUNTERS_EX: rozmiar i licznik błędów w pierwszym polu, PrivateUsage w ostatnim
    m[0] = size_of_val(&m);
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), m.as_mut_ptr(), size_of_val(&m) as u32) }.unwrap();
    m[9] as f64 / 1048576.0
}

#[test]
#[ignore = "uruchamia go pomiar_animacji"]
fn jeden_przebieg() {
    if std::env::var_os("FEATHERDECK_POMIAR").is_none() {
        return;
    }
    let _one = unsafe { crate::tests::test_desktop() };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
    }
    CLOCK.set(None);
    motion::reload();
    *weather::NEXT.lock().unwrap() = Some(Instant::now() + Duration::from_secs(3600)); // bez sieci
    let hwnd = unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: w!("Featherdeck.PillTest"), ..Default::default() });
        CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Featherdeck.PillTest"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap()
    };
    let mut app = App::new(hwnd, std::sync::mpsc::channel().0).unwrap();
    app.hidden = false;
    app.tracking = true; // kursora tu nie ma, więc Windows od razu zgłosiłby odjechanie
    app.media = media::Media { title: "Jak powstają zorze polarne".into(), artist: "Przykładowy kanał".into(), playing: true, end: 18_000_000_000, ..Default::default() };
    app.tools.clips = (0..12).map(|i| format!("Skopiowany tekst numer {i}")).collect();
    app.tools.todo = (0..5).map(|i| tools::Todo { text: format!("Zadanie numer {i}"), done: i == 1 }).collect();
    APP.set(Some(app));
    chat::sample(chat::Backend::Gemma, &[(chat::Who::User, "Jak policzyć pole trójkąta?"), (chat::Who::Model, "Użyj **wzoru Herona**.\n- policz p = (a + b + c) / 2\n- pole to √(p(p − a)(p − b)(p − c))")], false, false, "");
    notes::set_for_tests(&[(1, "Spotkanie"), (2, "Urodziny"), (3, "Przypomnienie")]);
    redraw();
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    // Rozgrzewka: obie rzeczy raz otwarte, żeby pamięć i czcionki liczyły się tak samo w obu trybach.
    for t in (0..LOOP).step_by(STEP as usize) {
        step(hwnd, t);
        pump(Duration::from_millis(STEP as u64));
    }

    let hz = {
        let (t, a) = (Instant::now(), unsafe { std::arch::x86_64::_rdtsc() });
        std::thread::sleep(Duration::from_millis(500));
        (unsafe { std::arch::x86_64::_rdtsc() } - a) as f64 / t.elapsed().as_secs_f64()
    };
    let cores = std::thread::available_parallelism().unwrap().get() as f64;
    let clear = || {
        DRAWN.lock().unwrap().clear();
        SHOWN.lock().unwrap().clear();
    };

    pump(Duration::from_secs(1)); // końcówka rozgrzewki dojeżdża do celu
    clear();
    let start = cpu();
    pump(PHASE);
    let (idle, idle_frames, idle_mb) = ((cpu() - start) / hz * 1000.0, SHOWN.lock().unwrap().len(), private_mb());

    let beat = rhythm();
    clear();
    let (start, begin, mut top, mut mb, mut mark, mut second) = (cpu(), Instant::now(), 0f64, 0f64, cpu(), 1u64);
    let mut t = 0;
    while begin.elapsed() < PHASE {
        step(hwnd, t % LOOP);
        t += STEP;
        let next = Duration::from_millis(t as u64);
        pump(next.saturating_sub(begin.elapsed()));
        if begin.elapsed().as_secs() >= second {
            second += 1;
            let now = cpu();
            top = top.max((now - std::mem::replace(&mut mark, now)) / hz / cores * 100.0);
            mb = mb.max(private_mb());
        }
    }
    let used = (cpu() - start) / hz;
    let mut drawn = DRAWN.lock().unwrap().clone();
    drawn.sort_by(f32::total_cmp);
    let shown = SHOWN.lock().unwrap().clone();
    // Przerwy dłuższe niż 40 ms to spoczynek między przejściami, nie wolna klatka.
    let mut gaps: Vec<f32> = shown.windows(2).map(|w| ((w[1] - w[0]) * 1000.0) as f32).filter(|g| (2.0..40.0).contains(g)).collect();
    gaps.sort_by(f32::total_cmp);
    let mean = |v: &[f32]| v.iter().sum::<f32>() as f64 / v.len().max(1) as f64;
    let p95 = |v: &[f32]| v.get(v.len() * 95 / 100).copied().unwrap_or(0.0) as f64;
    // Przy uśpionym ekranie kompozytor zwalnia i klatek jest mniej, więc takiego przebiegu nie wolno porównywać z innymi.
    let beat = beat.max(rhythm());
    pump(Duration::from_secs(1)); // pamięć po zamknięciu panelu, a nie w jego trakcie
    let row = [
        idle, idle_frames as f64, idle_mb, used * 1000.0, used / PHASE.as_secs_f64() / cores * 100.0, top, private_mb(), mb,
        shown.len() as f64, drawn.len() as f64, mean(&drawn), p95(&drawn), mean(&gaps), p95(&gaps), beat,
    ];
    println!("WYNIK {}", row.map(|v| format!("{v:.3}")).join(" "));
    APP.set(None);
}

/// Średni odstęp odświeżeń kompozytora w ms.
fn rhythm() -> f64 {
    let t = Instant::now();
    for _ in 0..50 {
        let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
    }
    t.elapsed().as_secs_f64() * 1000.0 / 50.0
}

/// Zwykła pętla komunikatów przez `time`; śpi tak samo jak w programie.
fn pump(time: Duration) {
    let end = Instant::now() + time;
    let mut m = MSG::default();
    loop {
        while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&m) };
        }
        let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
        if left == 0 {
            return;
        }
        unsafe { MsgWaitForMultipleObjects(None, false, left, QS_ALLINPUT) };
    }
}

/// Jeden krok scenariusza, co 50 ms: te same ruchy w każdym trybie.
fn step(hwnd: HWND, t: u32) {
    let send = |h: HWND, msg: u32, wp: usize, x: i32, y: i32| unsafe {
        SendMessageW(h, msg, Some(WPARAM(wp)), Some(LPARAM(((y as isize) << 16) | (x as u16 as isize))));
    };
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let on = |b: Button| {
        let r = with_app(|a| a.island.hits.rect(b)).flatten().unwrap_or_else(|| panic!("{t} ms: brak {b:?}"));
        (hwnd, ((r.left + r.right) / 2.0 * scale) as i32, ((r.top + r.bottom) / 2.0 * scale) as i32)
    };
    let panel = |name: &str| side::test::spot(name).unwrap_or_else(|| panic!("{t} ms: brak {name}"));
    let hover = |(h, x, y): (HWND, i32, i32)| send(h, WM_MOUSEMOVE, 0, x, y);
    let click = |(h, x, y): (HWND, i32, i32)| {
        send(h, WM_LBUTTONDOWN, 1, x, y);
        send(h, WM_LBUTTONUP, 0, x, y);
    };
    let wheel = |(h, x, y): (HWND, i32, i32), up: i16| {
        hover((h, x, y));
        let mut p = POINT { x, y };
        let _ = unsafe { ClientToScreen(h, &mut p) }; // kółko podaje punkt ekranu
        send(h, WM_MOUSEWHEEL, ((up as u16 as usize) * 120) << 16, p.x, p.y);
    };
    match t {
        0 => set_open(true),
        400..1500 if t % 100 == 0 => hover(on([Button::Prev, Button::Toggle, Button::Next, Button::Tool(Panel::Shelf), Button::Tool(Panel::Chat), Button::Settings][(t / 100 % 6) as usize])),
        1500 => click(on(Button::Tool(Panel::Clipboard))),
        1900..2500 if t % 150 == 100 => wheel(on(Button::Clip((t / 150 % 3) as u16 + 5)), -1),
        2600 => click(on(Button::Tool(Panel::Shelf))),
        3000 => click(on(Button::Tool(Panel::Claude))),
        3400 => click(on(Button::Tool(Panel::Chat))),
        4000 | 4150 | 4300 => wheel(on(Button::Chat(chat::Act::Input)), 1),
        4600 => click(on(Button::Tool(Panel::Chat))),
        5000 => set_open(false),
        5200 => side::test::open(),
        5700..6500 if t % 100 == 0 => hover(panel(["wifi", "bluetooth", "dnd", "dark"][(t / 100 % 4) as usize])),
        6500 | 6900 => click(panel("power")),
        7100 | 7400 | 7700 => {
            notes::set_for_tests(match t {
                7100 => &[(4, "Nowa wiadomość"), (1, "Spotkanie"), (2, "Urodziny"), (3, "Przypomnienie")],
                7400 => &[(5, "Paczka"), (4, "Nowa wiadomość"), (1, "Spotkanie"), (2, "Urodziny"), (3, "Przypomnienie")],
                _ => &[(5, "Paczka"), (1, "Spotkanie"), (3, "Przypomnienie")],
            });
            side::notes_changed();
        }
        7900 | 8050 | 8200 => wheel(panel("note"), if t == 8200 { 1 } else { -1 }),
        8300 => click(panel("todo")),
        8700 => click(panel("timer")),
        9100 => click(panel("calendar")),
        9400 => click(panel("month")),
        9700 => side::test::close(),
        9950 => notes::set_for_tests(&[(1, "Spotkanie"), (2, "Urodziny"), (3, "Przypomnienie")]),
        _ => {}
    }
}
