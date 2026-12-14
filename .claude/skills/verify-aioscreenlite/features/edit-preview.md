# Edit Preview

While the Theme Editor is open, the LCD plays the Theme document being edited, saved or not, updating a few times a second, ignoring Triggers and App Rules except display asleep. Closing the editor puts the settings' Theme and the normal policy back. This file is the recipe for checking it without the editor window.

## Sub-features

- `preview-play` a document nobody saved reaches the LCD.
- `preview-rate` a burst of edits is applied at most four times a second, the newest winning.
- `preview-ignores` maximized, fullscreen, focused, audio and App Rules do not change the Playback State while previewing.
- `preview-display` the display sleeping still turns the LCD off, and the preview returns when it wakes.
- `preview-end` ending restores the settings' Theme and the policy's current answer.
- `preview-build` a previewed video Background builds its Frame Cache aside; the previous frame keeps going, then the preview switches.
- `preview-diag` `aioscreen diag` prints a `preview=` line (`off` when none).

## How to get to it (user POV)

Open a Theme in the Theme Editor (the Edit button on the Theme picker; [Theme Editor](./theme-editor.md)). Without the window, the developer file below does the same.

## Driving it

- `session.ps1 launch -Fake -PreviewFile <dir>\preview.json`, with no `preview.json` yet. Copy or write a Theme JSON (the Vendor App's format, as `aioscreen theme move` leaves it) to that path: the player previews it within a second. Overwrite the file to update the preview; delete it to end the preview. The tray app takes the same flag: `aioscreenlite --preview-file <path>`.
- `aioscreen diag --pipe aioscreenlite-verify` before, during and after: `preview=` and `reason=Edit Preview` while it runs, `preview=off` after. A video Background shows `preview=building "<label>" NN%` until its Frame Cache is ready.
- Frame Tap: the newest tap frame while previewing is the document, and the frame after the file is deleted is the settings' Theme again.
- `preview-ignores`: with the preview on, `scenario.ps1 maximized` and `scenario.ps1 fullscreen`; `state` stays `playing` and `reason` stays `Edit Preview`. Then delete the file: the state follows the window (`paused`, `stopped`).
- `preview-display`: `scenario.ps1 display-sim -State off`, then `on` (launch with `-Fake`, which passes `--test-signals`).

## Gotchas

- The preview file is read about four times a second; a half-written file is skipped and read again on its next change.
- A document for another canvas size, or with a missing Background, shows as `preview=failed "<label>": <why>` and the previous frame stays.
- The real LCD needs the Vendor App closed; with it running only `-Fake` works, so a hardware check through the Frame Tap is BLOCKED — needs human.
