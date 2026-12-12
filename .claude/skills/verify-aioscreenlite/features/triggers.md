# Triggers

The player moves between Playing, Paused, Stopped and LCD Off when another app is focused, maximized, fullscreen or playing audio, or the display sleeps. Reacting arrives with #6; this file is the recipe the harness already supports.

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
- Until #6: Diag keeps `state=playing`, and that is the expected result. After #6: read `state` and `reason` for the Trigger or App Rule, and check the LCD GIF shows the matching change (frozen, snapshot, or nothing).
- `trig-display-off`: `scenario.ps1 display-off` only with nobody at the PC. Real display sleep (idle timeout) is BLOCKED — needs human.
- Repeat per monitor with `-Monitor N`.

## Gotchas

- Windows can refuse foreground to a background process; the window reports `foreground=false`. Report the check as unproven, not passed.
- With no audio device `scenario.ps1 tone` prints `tone=unavailable`: BLOCKED for that machine.
- `scenario.ps1 clear` before the next scenario; windows stack.
