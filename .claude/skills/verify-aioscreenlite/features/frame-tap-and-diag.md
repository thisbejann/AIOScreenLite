# Frame Tap and Diag

The player can write every frame it sends to the LCD into a folder (Frame Tap) and report its own state over a named pipe (Diag). Both cost nothing when off.

## Sub-features

- `tap-frames` each sent frame lands as `<seq>_<unix ms>_<playback state>.jpg`, written whole; only the newest `--tap-keep` (default 1000) stay.
- `tap-mirror` `capture.py lcd-png` and `lcd-gif` turn tapped frames into a captioned PNG and a GIF timed by the frame timestamps.
- `diag-report` `aioscreen diag` prints `state`, `reason`, `pc`, `settings`, `preview` (`off`, or `pending|showing|building|failed` with the document's label), `theme`, `lcd`, `frames_sent`, `keep_alives`, `fps`, `uptime_s`, `cpu_percent`, `working_set_mb`, `widget.N`.
- `diag-off` without `--diag` there is no pipe and no thread; `aioscreen diag` says no player answers.

## How to get to it (user POV)

`aioscreen play <theme> --tap <dir> --diag`, then `aioscreen diag` in another shell. A developer feature; the user never opens it.

## Driving it

- `session.ps1 launch -Fake`, then `doctor`: its `diag:` and `tap:` lines are the check for `diag-report` and `tap-frames`.
- `aioscreen diag --pipe aioscreenlite-verify` before and after a scenario; save both as `diag-<what>.txt`.
- `capture.py lcd-png <tap dir> lcd-mirror.png` then open the PNG: it shows the Theme at the LCD's frame size (1200x540 plus a caption bar).
- `diag-off`: `aioscreen play <theme> --dry-run --seconds 3` alone, then `aioscreen diag`; expect the "no player answers" error.

## Gotchas

- `fps` and `cpu_percent` are since the previous report. Ask twice, a few seconds apart, for a steady reading.
- Tapped files are written under a `.tmp` name and renamed; ignore `.tmp` if a reader catches one.
