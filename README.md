# AIOScreenLite

AIOScreenLite drives the LCD on a LOVINGCOOL AIO cooler (the 6.67" 2400×1080 panel on the pump) in place of the vendor's LOVINGCOOL MONITOR app (the **Vendor App**). It plays the Themes you already made in the Vendor App, from a copy of its own, draws their Sensor Widgets (CPU and GPU temperature, load, the clock), and decides when the animation plays the way Wallpaper Engine does: pause, stop or turn the **LCD Off** while another app is focused, maximized, fullscreen or playing audio, while the display sleeps, or by per-program **App Rules**.

It is a small native Rust program: a tray icon, a settings window that exists only while it is open, and a player thread. No browser engine.

## What it costs

Measured on a Ryzen 5 5600X3D (12 threads), tray app release build, 60 s per row, on the made-up LCD (`perf.ps1 -TrayApp`); the Vendor App figure is from the same PC playing a static image.

| Scenario | CPU (whole machine) | Memory (working set) |
| --- | --- | --- |
| Playing a static Theme ("Space") | 0.00 % | 28.9 MB |
| Playing a video Theme ("Yamamoto", 30 fps, 3 Sensor Widgets) | 2.02 % | 30.6 MB |
| Paused ("Yamamoto") | 0.01 % | 29.9 MB |
| Vendor App, static image | 6.8 % | 520 MB |

The settings window adds 6.8 MB of private memory while it is open; closing it returns 3.8 MB, and the 3 MB left is a font index kept for the next open (a second open and close adds nothing more). Measured with `perf.ps1 -SettingsWindow`.

## Setup

You need Windows 10 1903 or later, an AMD Ryzen CPU for CPU temperature and power, and Themes: those of the Vendor App and Jungle Leopard Display are imported (below). Neither vendor app needs to be installed. Video Themes need ffmpeg, which the install script puts beside the player: it takes the Vendor App's copy or the one on `PATH` (`winget install Gyan.FFmpeg` if you have neither).

1. **Build** (once per update). Install Rust from <https://rustup.rs>, then in this folder:

   ```powershell
   cargo build --release -p aioscreenlite
   ```

   With the GNU toolchain (`x86_64-pc-windows-gnu`, rustup's default here), the build needs `dlltool.exe` and `as.exe` on `PATH`. Take both, with the DLLs beside them, from the `mingw64\bin` folder of a [WinLibs](https://winlibs.com) MinGW-w64 zip, and put that folder on `PATH`. The MSVC toolchain needs nothing extra.

2. **Quit the Vendor App** from its tray icon. It holds the LCD's serial port.

3. **Install** from an elevated PowerShell (Run as administrator):

   ```powershell
   .\install.ps1 -WhatIf                   # see what it will do; changes nothing
   .\install.ps1 -DisableVendorAutostart   # install, and stop both vendor apps starting at sign-in
   Start-ScheduledTask -TaskName AIOScreenLite
   ```

   The script copies `aioscreenlite.exe` and ffmpeg to `%ProgramFiles%\AIOScreenLite` (a folder only administrators can write: the script checks, because the logon task runs whatever is there with full rights), installs PawnIO and its `AMDFamily17` module (the signed driver CPU temperature and power are read through, see `docs/sensors.md`), and registers the logon task **AIOScreenLite**, which starts the player elevated at sign-in without a UAC prompt. Every step checks first, so running it again is safe; that is also how you update. Leave out `-DisableVendorAutostart` to keep the vendor apps' autostart; the player then offers once to turn each off: the Vendor App's at its first start, JLD's at the first start after you take over a fan.

### Your Themes

AIOScreenLite keeps its own library in `%APPDATA%\AIOScreenLite\library`. At its first start it copies the Themes and media of the Vendor App and of Jungle Leopard Display (JLD) there, while the tray icon says so. It only reads their folders, and it gives no fan LCD any settings, so JLD keeps its fans.

To take over the fans with JLD's Theme, rotation and brightness for each, quit JLD and click **Take over** in the settings window. Or use a terminal, also to copy what is new since:

```powershell
cargo run --release -p aioscreen -- import          # Themes and media that are new
cargo run --release -p aioscreen -- import --fans   # and the fans: quit JLD first
```

It says how much disk the copy needs before it starts. A fan that already has settings keeps them. Once the Themes are copied, both vendor apps' data folders can go.

### Uninstall

```powershell
.\install.ps1 -Uninstall                         # remove the logon task and the installed player
.\install.ps1 -Uninstall -RestoreVendorAutostart # and let both vendor apps start at sign-in again
winget uninstall namazso.PawnIO                  # only if nothing else uses PawnIO
```

Uninstall removes `%ProgramFiles%\AIOScreenLite`. The Frame Caches stay in `%LOCALAPPDATA%\AIOScreenLite\cache`, and your settings in `%APPDATA%\AIOScreenLite`; delete those folders to forget them.

## Using it

AIOScreenLite starts at sign-in and lives in the tray. If the Vendor App is running, it says so and offers to close it; it never runs beside it.

- **Right-click the tray icon** for the menu: the first line says what the LCD is doing and why (`Paused: maximized app · Space`), then **Theme** (pick one; the playing one is checked), **Pause**/**Resume** (holds the LCD Paused until you resume; a stronger Trigger such as the display sleeping still wins), **Settings…** and **Quit** (turns the LCD off).
- **Left-click the tray icon** for the settings window. Changes apply as you make them; there is no Save button.

The icon is solid while the LCD plays and faded while it is Paused, Stopped or off.

### The settings window

| Page | What it sets |
| --- | --- |
| **Theme** | The Theme the LCD plays, from a gallery of the Themes' previews. Only Themes that fit the LCD are listed. With fan LCDs set up the page is called **LCDs**: pick one at the top to set its Theme, rotation and brightness. **Identify** shows each fan its number for five seconds. |
| **Triggers** | The **Trigger Action** for each **Trigger**: another app focused, maximized, fullscreen or playing audio, and the display asleep. Each can Keep running, Pause, Stop or turn the LCD Off; when several fire, the strongest wins (LCD Off, then Stop, then Pause). Also the **Debounce**: how long a change must hold before the LCD follows it. |
| **App Rules** | A Trigger Action for one program, while it runs or while it has the focus. Pick a program that has a window open, or browse to any `.exe`. An App Rule takes precedence over every Trigger. |
| **General** | LCD brightness (with one LCD), the frame rate of video Backgrounds (up to 60), and how much disk the Frame Caches may use. |

The window follows Windows' light or dark mode.

### The Theme Editor

Every Theme card on the Theme page has an **Edit** button (Themes made for the LCD's 2400×1080 canvas), and **New Theme** above the cards makes a blank one, "New Theme" ("New Theme 2", … once taken). Either opens the Theme Editor in a window of its own: a layer list on the left, the canvas in the middle and an inspector column on the right (empty for now).

- The **canvas** is the picture the player's own renderer draws of the Theme, so what you see is what the LCD gets; with **hide camera hole** on, the part the panel does not show (the far edge and two rounded corners) is black there too. While the editor is open the LCD plays your unsaved edits (the **Edit Preview**), ignoring Triggers except the display sleeping, and goes back to the Theme you chose when you close it.
- **Click** an Item, or its row in the layer list, to select it; **drag** it, or press the **arrow keys** (1 px, **Shift** 10 px), to move it. **Ctrl+Z** and **Ctrl+Y** undo and redo; a drag is one step.
- **Save** (Ctrl+S) writes the Theme. The first save of a Vendor App Theme makes an **Edited Copy**, "<name> (edited)", and never writes the original; later saves replace the copy. Save also draws the Theme's card picture, so the gallery shows your edit. **Cancel** goes back to the last save. Closing with unsaved edits asks, and so do the tray's Quit and **Edit** on another card.
- **Rename…** changes the Theme's name; Save then renames its file to match, keeping its number and id. On a Vendor App Theme the Edited Copy takes the new name and the original keeps its own.
- **Delete Theme…** asks, then sends the file to the Recycle Bin, Vendor App Themes included. If the LCD was playing it, the first Theme that fits (and loads) takes its place.
- **Use this Theme** makes it the Theme the LCD plays once the editor closes.
- If something else changes the Theme's file (`aioscreen theme move`, say), the editor reloads by itself when nothing is unsaved, and otherwise offers **Reload** or **Keep mine**. Its own saves are recognised by content, so they never raise the bar.

The window exists only while it is open. It adds about 14 MB of private memory while it is open and closing it returns 11 MB; about 3 MB stays, and a second open and close does not add to it (`perf.ps1 -EditorWindow`, release build). The canvas draws with the player's own readings, so it costs no second set of sensors.

## Settings reference

Everything the window sets lives in `%APPDATA%\AIOScreenLite\settings.toml`, which you can also edit by hand; a save applies within a second. A file with a mistake is reported (in the window, and in `aioscreen diag`) and the last good settings stay in force.

| Key | Default | Meaning |
| --- | --- | --- |
| `theme` | the first Theme that fits | The AIO LCD's Theme: its id, as `aioscreen themes` lists it |
| `debounce_ms` | `500` | How long a change must hold before the LCD follows it |
| `fps` | `30` | Frame rate of video Backgrounds, 1 to 60 |
| `brightness` | `100` | The AIO LCD's backlight, 0 to 100 |
| `cache_limit_mb` | `2048` | Disk the Frame Caches may use; the least recently used go first |
| `[triggers]` `focused`, `maximized`, `fullscreen`, `audio`, `display_asleep` | `keep`, `pause`, `stop`, `keep`, `lcd-off` | Each Trigger's action: `keep`, `pause`, `stop` or `lcd-off` |
| `[[lcd]]` `uid`, `theme`, `rotation`, `brightness` | none | One LCD's own settings, by the uid it reports. A fan LCD plays only when it has this table |
| `[[app_rule]]` `program`, `when`, `action` | none | A program's executable name, `running` or `focused`, and an action |

`docs/settings.md` has a full example file; ADR 0003 explains how the policy decides.

## The `aioscreen` command line

`aioscreen.exe` (`cargo build --release -p aioscreen`) exercises each layer without the tray: `aioscreen themes`, `aioscreen play <theme>`, `aioscreen show <image>`, `aioscreen brightness <0-100>`, `aioscreen off`, `aioscreen info`, `aioscreen lcds`, and `aioscreen diag`, which prints a running player's Playback State, its reason, frames, CPU and memory. `aioscreen --help` lists every option. Quit the tray app first: only one program can hold the LCD.

It also plays on a Jungle Leopard fan LCD. Quit Jungle Leopard Display, find the fan's port with `aioscreen lcds`, then:

```powershell
aioscreen play "<theme>" --port COM5 --rotate 5
```

`--rotate` turns the picture clockwise by whole degrees, and square Themes scale to the fan. When it ends, `play` prints the fps it reached and what limited it. Without `--port`, every command uses the AIO LCD.

The tray app plays fan LCDs beside the AIO LCD. A fan plays once it has an `[[lcd]]` table in `settings.toml`. The settings window offers to write one for each connected fan (**Take over**, or **Add** without JLD); `aioscreen import --fans` writes one for each fan JLD knows. To stop playing a fan, delete its table (`docs/settings.md`).

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| "LOVINGCOOL MONITOR is running and holds the LCD" at start | Let AIOScreenLite close it, or quit it from its tray icon. If closing fails, AIOScreenLite was not started elevated: start it with `Start-ScheduledTask -TaskName AIOScreenLite`. |
| The Vendor App comes back at every sign-in | Its logon task is still on: `.\install.ps1 -DisableVendorAutostart` from an elevated PowerShell. |
| The tray menu says "Waiting for the LCD" | The LCD is unplugged, or another program holds its port (the Vendor App, or `aioscreen play`). The player retries every two seconds. |
| CPU temperature or CPU power shows `--` | PawnIO or its module is missing, or the player is not elevated. Run `.\install.ps1` again and start the player through its logon task. `docs/sensors.md` covers the manual steps. |
| A Theme "would not load" | Its Background file is gone, or ffmpeg is missing for a video Theme (run `install.ps1` again to put it beside the player). The previous Theme keeps playing. |
| The LCD does not pause for a game | The game may be borderless but not covering its whole monitor, so it counts as maximized, not fullscreen. Set the maximized Trigger, or add an App Rule for the game's `.exe`. |
| "AIOScreenLite is already running" | It is in the tray, maybe in the hidden-icons overflow. |
| The settings file has a mistake | The player keeps the last good settings. The window shows the error at the top of the page, and nothing (the window or the tray) saves over the file until it reads again: fix it by hand, or delete it to start from the defaults. |

## How it is verified

The LCD cannot be screenshotted, so the player proves itself:

- **Frame Tap** (`--tap DIR`) writes every frame it sends to the LCD into a folder, stamped with the Playback State. It is the LCD's screenshot.
- **Diag** (`--diag-pipe NAME`, read with `aioscreen diag --pipe NAME`) reports the Playback State, why, the Theme, frames, CPU and memory from inside the player.
- `--dry-run` plays on a made-up LCD (`--dry-run=fan` on a made-up fan LCD), so all of this runs without the cooler and beside the Vendor App.

Tests (`cargo test --workspace`, also run by CI on every PR):

- **Integration:** the player core with a fake LCD, scripted PC signals and a fake clock: Triggers, App Rules, debounce, Stop and resume, reconnect, and the settings window's model saving a file a running player follows (`crates/app/tests/settings_window_model.rs`). Vendor App detection runs against made-up process lists.
- **Regression:** golden byte transcripts of the LCD protocol, golden images of rendered Themes, Theme parsing fixtures, the settings file format, and the install script in `-WhatIf` mode.
- **End to end:** the real `aioscreen` and `aioscreenlite` binaries on the made-up LCD, with real windows and audio changing the PC's state, and the tray menu and settings window driven through UI Automation (`crates/app/tests/e2e.rs`). Scenarios a machine cannot run (no audio device, no interactive desktop) print `SKIPPED`.

The `verify-aioscreenlite` skill (`.claude/skills/verify-aioscreenlite`) does the same by hand for pull requests: it launches the player, drives the tray and window with `ui.ps1`, records the desktop (the cause) next to the LCD mirror rebuilt from Frame Tap (the effect), and measures CPU and memory with `perf.ps1`. Screenshots and GIFs for each PR live on the `pr-screenshots` branch.

## Documentation

- `GLOSSARY.md`: the project's terms (Theme, Trigger, Trigger Action, App Rule, LCD Off, Frame Cache, …).
- `docs/protocol.md`: the LCD's serial protocol. `docs/themes.md`: what is read from the Vendor App's Themes. `docs/sensors.md`: where each reading comes from. `docs/settings.md`: the settings file.
- `docs/adr/`: the decisions behind the design.
