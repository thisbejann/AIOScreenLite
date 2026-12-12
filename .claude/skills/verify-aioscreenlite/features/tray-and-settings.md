# Tray and settings

The tray app (`aioscreenlite.exe`) plays the chosen Theme from the tray. Its menu shows the Playback State and why, switches the Theme, pauses and resumes, opens the settings window and quits. The settings window (Theme gallery with previews, Trigger Actions, App Rules, brightness, frame rate, debounce, Frame Cache size) saves the settings file on every change, and the player follows within a second. The window exists only while it is open.

## Sub-features

- `tray-menu`: state line (`Paused: maximized app · Space`), Theme submenu (the playing Theme checked), Pause/Resume, Settings…, Quit.
- `settings-window`: pages Theme, Triggers, App Rules, General; follows the system's light or dark mode (`--color-scheme light|dark` forces one, for screenshots).
- `vendor-check`: refuses to start beside the Vendor App and offers to close it; offers once to turn its autostart off. Not with `--dry-run`.
- `install`: `install.ps1`, checked with `-WhatIf` (the real run needs elevation and a person).

## How to get to it (user POV)

Start AIOScreenLite (the logon task starts it at sign-in). Right-click the tray icon for the menu; left-click it, or choose Settings…, for the window.

## Driving it

Start the app yourself; `session.ps1` starts the CLI player, not the tray app:

```powershell
$app = 'target\release\aioscreenlite.exe'
& $app --dry-run --test-ui --diag-pipe aioscreenlite-verify --tap $env:TEMP\aioscreenlite-verify\tap --settings $env:TEMP\aioscreenlite-verify\settings.toml
```

`--test-ui` adds a hidden window `ui.ps1 tray-menu` posts to, which opens the real tray menu (clicking the taskbar would mean driving Explorer). Then, all by name:

- Menu: `ui.ps1 tray-menu`, `ui.ps1 menu` (items, enabled, checked), `ui.ps1 menu-invoke Pause|Resume|Settings|Quit`, `ui.ps1 menu-invoke Theme` then `ui.ps1 menu-invoke <Theme label>`, `ui.ps1 menu-close`. Capture it with `capture.py menu <pid> menu.png`.
- Window: `ui.ps1 invoke "AIOScreenLite settings" Triggers` (pages are tabs), `ui.ps1 select "AIOScreenLite settings" "Another app is maximized" Stop` (ComboBoxes are named after their row), `ui.ps1 set ... Brightness 60`, `ui.ps1 invoke ... <Theme label>` (a gallery tile), `ui.ps1 close "AIOScreenLite settings"`. Capture it with `capture.py window "AIOScreenLite settings" w.png` (its own pixels, nothing behind it) or `capture.py window-gif ...`.
- Proof: `aioscreen diag --pipe aioscreenlite-verify` (`state`, `reason`, `theme`; the tray's Pause reads `reason=tray -> pause`), the settings file, and Frame Tap for the LCD mirror.
- RAM: `perf.ps1 -SettingsWindow` (before, open, after close); the final table: `perf.ps1 -TrayApp -StaticTheme Space -VideoTheme Yamamoto`.

`cargo test -p aioscreenlite --test e2e` is the repeatable form: Pause/Resume, Theme from the tray, a Trigger Action from the window, close, Quit.

## Gotchas

- Find controls by name, never by coordinates. The menu click goes to the rectangle the menu reports for the named item.
- Slint's ComboBox ignores UI Automation selection: `select` focuses it and uses the arrow keys, and refuses unless the app's window is in the foreground. Each step is a real change, so walking past an action saves it for a moment.
- Win32 popup menus show UI Automation no items; `ui.ps1` reads them from the menu (`MN_GETHMENU`).
- With `--color-scheme light` on a dark system, the window's title bar stays dark: Windows draws it from the system setting.
- The Vendor App checks and the single-instance lock are skipped with `--dry-run`, so verification never touches COM4 or the Vendor App.
