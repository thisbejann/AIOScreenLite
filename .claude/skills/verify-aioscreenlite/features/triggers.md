# Triggers

The player moves between Playing, Paused, Stopped and LCD Off when another app is focused, maximized, fullscreen or playing audio, or the display sleeps. The player follows the PC as `settings.toml` says (#6); this file is the recipe.

## Sub-features

- `trig-focus` a window takes the foreground.
- `trig-maximized` a window is maximized on each monitor.
- `trig-fullscreen` a borderless window covers each monitor.
- `trig-audio` a process plays a tone (a real audio session).
- `trig-display-off` the monitors sleep.

## How to get to it (user POV)

Use the PC normally: alt-tab, maximize, launch a game, play a video, walk away.

## Driving it

- `scenario.ps1 focus|maximized|fullscreen [-Monitor N]` and `scenario.ps1 tone`; each prints the window's own report (`zoomed`, `covers_monitor`, `foreground`, `tone`). Check the report says the state is real before reading Diag.
- Record the desktop and the tap in the same command, run the scenario, `scenario.ps1 clear`, then compare Diag before and after.
- Defaults: maximized pauses, fullscreen stops, display asleep turns the LCD off, focused and audio keep running. Pin what a run reacts to with `session.ps1 launch -Fake -Settings <file>` (`[triggers]` and `[[app_rule]]`, see `docs/adr/0003`), or save the file while running: it applies live.
- Read `state`, `reason` and `pc` (who holds the maximized and fullscreen windows) from Diag, and check the LCD GIF shows the matching change (frozen, snapshot, or nothing). The user's own windows also count: a maximized app of theirs keeps the player Paused, so `pc=` naming `testwin.exe` is the proof the scenario's window was seen.
- `trig-display-off`: `scenario.ps1 display-sim -State off|on` fakes the signal through the player's own developer message (launch with `-Fake`); no monitor is touched. `scenario.ps1 display-off` blanks the real monitors: only with nobody at the PC. The real power broadcast (idle timeout, lid) is BLOCKED — needs human.
- App Rules: a `[[app_rule]]` with `program = "testwin.exe"` and `when = "running"` or `"focused"`, then `scenario.ps1 focus`.
- Debounce: set `debounce_ms = 2500`, run a fullscreen window for under a second, and expect `frames_sent` and `state` unchanged.
- Repeat per monitor with `-Monitor N`.

## Gotchas

- Windows can refuse foreground to a background process; the window reports `foreground=false`. Report the check as unproven, not passed.
- With no audio device `scenario.ps1 tone` prints `tone=unavailable`: BLOCKED for that machine.
- `scenario.ps1 clear` before the next scenario; windows stack.
