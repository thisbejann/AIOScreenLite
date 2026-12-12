# Static Theme

A Theme with a still Background is encoded once; afterwards the player only sends the Live Mode keep-alive, plus a new frame when a widget's text changes. Idle cost is near zero.

## Sub-features

- `static-one-frame` after startup `frames_sent` stays 1 while `keep_alives` climbs about once a second.
- `static-clock` a clock widget sends a new frame only when its text changes (once a minute for `h:mm`).
- `static-cost` CPU is about 0 % and working set is well under 50 MB (`perf.ps1`).

## How to get to it (user POV)

`aioscreen play <theme>` for an image Theme; later the tray's Theme switcher.

## Driving it

- `session.ps1 launch -Fake` picks the first image Theme. Take Diag twice 10 s apart: `frames_sent` equal, `keep_alives` higher.
- `capture.py lcd-png` and `lcd-gif` of the tap: one frame.
- `perf.ps1`: the "Playing static" row; paste it into the PR.

## Gotchas

- A Theme with a seconds clock sends a frame per second; pick another for `static-one-frame`.
