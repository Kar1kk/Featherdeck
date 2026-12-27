# Featherdeck

![The island grows out of a thin line at the top edge, shows music and clipboard history, changes color with the wallpaper, then the side panel slides in](Assets/demo.gif)

A dynamic island, a side panel, a dock and desktop widgets for Windows 11, in the style of Hyprland rices and Material 3
Expressive. Colors come from your wallpaper or from a color you pick.

The idea: a desktop that looks like the Linux setups people post online, without a browser engine running in the background.
The part that runs all day is written in **Rust** and draws everything itself. The settings window is **C# (WPF)** and only
runs while you have it open.

| What is running | Language | Memory | CPU |
|---|---|---|---|
| Featherdeck, just started | Rust | **about 20–25 MB** | 0% at rest |
| Featherdeck, after opening the panel many times | Rust | **about 40 MB** | 0% at rest |
| Featherdeck, after an hour or more of everyday use | Rust | **about 45–50 MB** | about 0.1% on average |
| Settings window, only while it is open | C# | about 170 MB | about 0.1% on average |

<sub>Private memory, measured in December 2026 on one desktop PC (8 cores, Windows 11). CPU is the share of the whole processor;
the averages are from an hour and a half of normal use. Things that move cost CPU: clicking through
everything non-stop took about 5% with full animations and under 1% with animations off. The share of
the Windows compositor and the graphics card is not included. The film at the top is drawn by Featherdeck's own code, on a made-up
desktop with made-up data.</sub>

## Download

1. Get the zip from [Releases](https://github.com/Kar1kk/Featherdeck/releases/latest) and unpack it to a folder where it can stay.
2. Run `Featherdeck.exe`. There is no installer, and .NET is already inside.

**Windows may say "Windows protected your PC".** The files are not signed, because a certificate costs money every year, so SmartScreen
doesn't know them. Click **More info**, then **Run anyway**. To check that your download is the original file, compare the output of
`Get-FileHash` in PowerShell with the SHA-256 on the release page. If you'd rather not trust a stranger's exe, build it yourself; it
takes two commands, see below.

To remove Featherdeck, put back what you changed on the Windows pages (Backup and restore), turn off Start with Windows, close it from the
tray icon and delete the folder. Its settings are in `%APPDATA%\Featherdeck`.

The interface is in English and Polish. It follows the language of Windows; you can change it in the lower left corner of the
settings window.

- `featherdeck-rs/`: Featherdeck itself, in Rust. It draws with Direct2D in software, so it does not load a GPU driver.
- everything else: the settings window and the Windows appearance tweaks, in C# (WPF).

## Features

| Where | What |
|---|---|
| Push the mouse against the middle of the top screen edge: the thin line opens into the whole island. If you set it to hidden, it slides in first; then rest the mouse on it | music with synced lyrics, or the clock and weather; CPU, RAM, GPU and network; clipboard history; a shelf for files; Claude Code sessions |
| **Win+Alt+N**, a click on the date, or the top of the right screen edge | right panel: Wi-Fi and Bluetooth (the arrow on each opens a list of networks or devices, where you connect and disconnect), night light, do not disturb, dark mode, the glass (transparency) effect of Windows; volume, also per app; monitor brightness; night light strength; power plans; notifications; calendar (click a day to see and add its tasks; days with tasks have a dot for each; the arrow in its header expands it over the notifications to show the tasks inside the days), tasks and a focus timer |
| **Win+Alt+A**, or "Chat" on the island | chat in the island with AI agents: a local model in Ollama, Claude (the installed Claude Code CLI), or any service with an OpenAI-compatible API. Paste, drop or pick images to send them too. The shortcut puts the cursor in the text box; after opening with the mouse, click the box |
| Desktop | a large clock, calendar, weather, system stats, tasks and the current song behind all windows; pick what you want or hide it all |
| Instead of the taskbar (optional) | a dock (bottom, left or right) or a top bar with virtual desktops, apps and tray icons, in three shapes and sizes |

When you don't use it, the island shrinks to a thin line that lets clicks through, and the top corners hide, so they don't cover
browser tabs. On the Island page you choose for each of them: thin line, hidden or always visible. After a start they show for three seconds.

While you drag a file, a small bar waits at the top, even when the island is hidden. Move the file onto it and the shelf opens by
itself, without the rest of the island.

Featherdeck hides itself in games, in full-screen apps and in any app you add to the list.

## Requirements

- Windows 11, 64-bit. Developed and tested on one machine only.
- To build: [Rust](https://rustup.rs) (stable, MSVC toolchain, with the Visual Studio C++ build tools) and the
  [.NET 10 SDK](https://dotnet.microsoft.com/download). Tested with Rust 1.100 and .NET SDK 10.0.404.
- Optional: [Ollama](https://ollama.com) with `ollama pull gemma4:12b` for the local chat. Other models and services: Settings → Chat.
- Optional: [Claude Code](https://claude.com/claude-code), signed in, for the Claude chat. It uses your plan's limits.
- Optional: SteelSeries GG. If Sonar is on, the volume slider controls the real output behind its virtual devices.

Without the optional programs everything else works; the chat tells you what is missing.

## Build and run

```powershell
cd featherdeck-rs
cargo build --release
cd ..
dotnet publish -c Release -r win-x64 --self-contained false -p:PublishReadyToRun=true -o dist
dist\Featherdeck.exe
```

Close Featherdeck before you build again, because Windows locks a running exe. Keep the folder layout: `dist\Featherdeck.exe` (settings) and
`featherdeck-rs\target\release\featherdeck.exe` (the island) find each other by relative path.

Tests: `cargo test` in `featherdeck-rs`. `cargo test -- --ignored zrzuty` saves pictures of every view to `%TEMP%\featherdeck-zrzuty`.

### If you share the binaries

A normal build stores the paths of your user folder in the files. Build without them:

```powershell
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=home --remap-path-prefix=$PWD=featherdeck"
cargo build --release --manifest-path featherdeck-rs\Cargo.toml
$env:RUSTFLAGS = $null
dotnet publish -c Release -r win-x64 --self-contained false -p:PublishReadyToRun=true -p:DebugType=none -o dist
```

Include `LICENSE`, and `FONTS.txt` with both licence files from `featherdeck-rs/fonts`, because the fonts are inside the exe.

## Settings

Right-click the tray icon, or run `dist\Featherdeck.exe --settings`. **Ctrl+F** finds a setting by name.

- **Weather is off until you choose a place**: Widgets → Weather → Place.
- **Colors**: wallpaper or your own color, ready-made sets, and separate colors for cards, highlight, background, second
  accent, clock and logo (tray and settings window; the icon of the .exe stays neutral). Featherdeck does not change the colors of
  Windows unless you ask: the switches for the **Windows accent color** and the **border of the active window** are at the bottom of
  this page and start turned off. The accent from before the first change is saved in
  `%APPDATA%\Featherdeck\akcent-przed-featherdeck.txt` and comes back when you turn the switch off. The outline of the selected card in
  Alt+Tab is one of the accent shades, so it has one color together with the Windows accent.
- **Start with Windows**: the switch at the bottom of the left column.
- **Panels**: shortcuts for the right panel and the chat, and the active part of the screen edge.
- **Chat**: add, edit, reorder and remove agents. A new one can be an Ollama model, Claude Code, or a server with an OpenAI-compatible API
  (OpenAI, OpenRouter, Gemini, LM Studio, llama.cpp). Each agent has its own conversation, and the page says where its messages go.
- **Island**: thin line, hidden or always visible, separately for the island and both top corners; five looks of the song
  progress bar and four shapes of the play button.
- **Dock & tray**: Windows taskbar, dock or top bar. The dock hides by default, so maximized windows use the whole screen; you can keep it
  always visible instead. With the dock you can turn off one or both top corners, or move the tray
  and status icons into the dock. Also: place, position, shape, size, spacing, background opacity, auto-hide, and which icons to show.
- **Widgets**: what shows on the wallpaper, on which side and screen, size, card background, clock style; one switch hides everything.
- **Hide in apps**: hide in games and full-screen apps, plus your own lists of apps where Featherdeck always or never hides.
- **Effects and animations**: Full, Reduced (only fades) or Off; four styles (Standard, Snappy, Bouncy, Calm), speed, and how things open.
- The remaining pages change Windows itself (taskbar, Explorer, effects, wallpaper). The original value of each setting
  is saved first, and the last page restores it.

`dist\Featherdeck.exe --cmd quit` closes Featherdeck. So does the tray menu.

### Claude Code sessions on the island

Featherdeck shows whether each session is working, waiting for you or done, if Claude Code reports to it. Add a hook to
`~/.claude/settings.json`, with your own path:

```json
{
  "hooks": {
    "SessionStart": [{ "hooks": [{ "type": "command", "command": "C:/path/to/featherdeck-rs/target/release/featherdeck.exe", "args": ["--claude-hook"], "timeout": 5 }] }]
  }
}
```

Repeat the same entry for `UserPromptSubmit`, `PermissionRequest`, `PermissionDenied`, `PostToolUse`, `PostToolUseFailure`,
`Notification`, `Stop`, `StopFailure`, `Interrupt`, `SessionEnd`, and for `PreToolUse` with
`"matcher": "AskUserQuestion|ExitPlanMode"`.

## Your data

Everything stays in `%APPDATA%\Featherdeck`: settings, names and icons of the apps on your hide lists, tasks, the shelf, lyrics, logs, and for each running Claude Code session the
beginning of its last prompt. Clipboard history, notifications and chats are kept only in memory. API keys for the chat are kept only in Windows Credential Manager. Featherdeck has no telemetry and
needs no administrator rights. It connects to:

- [Open-Meteo](https://open-meteo.com): the coordinates of the place you chose, and the name you type in the search;
- [LRCLIB](https://lrclib.net): artist, title, album and length of the song that is playing;
- Anthropic, through the Claude Code CLI: only the text and images you send in the Claude chat;
- the servers of the chat agents you add yourself: only the conversation with that agent, its instructions and its API key. Servers on
  the internet need `https://`. Ollama models whose names end with `cloud` run on Ollama's servers.

## Known limits

- These parts use undocumented Windows behavior and may stop working after an update: night light and its strength, do not
  disturb, instant notification updates, the list of virtual desktops, and tray icons in the dock and top bar modes.
- The Sonar support uses a local SteelSeries interface that is also undocumented.
- Brightness needs a monitor with DDC/CI. If a monitor accepts the command but ignores it, Featherdeck dims that screen with a
  dark overlay.
- Windows gives the list of Wi-Fi networks only to apps that may use your location. Without that permission the list explains
  where to turn it on.
- Pinned apps in the dock are in alphabetical order, not in the order of the Windows taskbar.
- Featherdeck cannot change the Start menu or the inside of the Windows taskbar, because it does not inject code into other programs.
- Code comments, names and the log are in Polish.
- The Ok and Cancel buttons of dialogs and the file picker follow the language of Windows.

## Credits

- Fonts: Google Sans Flex (SIL Open Font License 1.1) and Material Symbols (Apache License 2.0), both modified; see
  [`featherdeck-rs/fonts`](featherdeck-rs/fonts). Featherdeck is not affiliated with Google.
- Weather data by [Open-Meteo.com](https://open-meteo.com) (CC BY 4.0). Its free API is for non-commercial use.
- Lyrics from [LRCLIB](https://lrclib.net).
- Inspiration: [Hyprland](https://hypr.land), [end-4's dots-hyprland](https://github.com/end-4/dots-hyprland),
  [matugen](https://github.com/InioX/matugen), Material 3 Expressive, the [Island](https://islandapp.pro) app, and
  [YASB](https://github.com/amnweb/yasb) for the idea of the tray.
- Main libraries: [windows-rs](https://github.com/microsoft/windows-rs) and
  [material-colors](https://crates.io/crates/material-colors).

## License

[MIT](LICENSE). The two modified fonts keep their own licenses, see Credits.
