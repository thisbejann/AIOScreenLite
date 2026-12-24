# Theme Editor

The Edit button on a Theme card in the settings window opens the Theme Editor: layer list, canvas drawn by the player's own renderer with selection boxes on top, and an inspector for the selected Item. Items are selected by click or by layer, moved by drag or arrow keys, undone, and saved (an Edited Copy on the first save, with a new card picture). While it is open the LCD plays the unsaved document (Edit Preview); closing returns the chosen Theme. **New Theme** on the picker makes a blank one; the toolbar's **Use this Theme**, **Rename…** and **Delete Theme…** manage the open one.

## Sub-features

- `editor-open` Edit shows only on 2400x1080 Themes; the window is titled `AIOScreenLite Theme Editor · <label>`.
- `editor-canvas` the canvas is the Frame Tap frame for the same document (same Background, fonts, readings).
- `editor-move` click or layer selects; drag, arrow keys (1 px, Shift 10 px), Ctrl+Z / Ctrl+Y.
- `editor-inspector` Position, Content and Style fields for the selected Item, or those the selected Items share, blank where they differ; source, time format, font and colour pickers take the column over (Back or Escape returns). Fields apply as typed; arrow keys in a field do not move the Item.
- `editor-add` Add reading / Add text put a new Item at the middle of the canvas, selected.
- `editor-background` a click on empty canvas selects the Background (file, `X %`, `Y %`, `Zoom %`, `Still frame` for a video or moving GIF); **Background…** copies a picture or video into `media/image` or `media/video` and sets it; a video shows a progress bar while its Frame Cache builds, and the LCD switches when it is built.
- `editor-scale` dragging a corner handle of the one selected Item scales it about its centre.
- `editor-snap` a dragged Item snaps to canvas edges, centre and other Items, with guide lines; Alt turns it off.
- `editor-select` Ctrl+click (canvas or layer) and a box dragged from empty canvas select several Items, which move together.
- `editor-arrange` Ctrl+D, Ctrl+C / Ctrl+V, Delete (or the buttons beside "Layers"), Bring forward / Send back, and a dragged layer row.
- `editor-view` Ctrl+wheel zooms at the pointer, a middle drag pans, Ctrl+0 fits again.
- `editor-panel` with Hide the camera hole on, the margin and hole sit left of the canvas and the hidden strip is shaded on its right.
- `editor-save` Save (Ctrl+S) makes or updates the Edited Copy and `media/image/<id>.jpg`; the gallery card shows it.
- `editor-cancel-close` Cancel reverts to the last save; closing with unsaved edits asks (Save / Discard / Keep editing), and so do tray Quit and Edit on another card.
- `editor-disk` a change on disk reloads a clean editor, or shows "Changed on disk" with Reload / Keep mine; our own saves do not.
- `editor-preview` Diag says `preview=showing "<label>"` while it is open and `preview=off` after.
- `theme-new` the picker's New Theme writes `New Theme[ n]` with the marker and opens it; with unsaved edits it asks first.
- `theme-rename` Rename… then Save renames the file (number and id kept); picker, tray submenu and settings `theme` follow.
- `theme-use` Use this Theme writes the settings at once and shows "In use"; the LCD plays it after close.
- `theme-delete` Delete Theme… asks, sends the file to the Recycle Bin and closes; a playing Theme falls back to the first that fits.
- `editor-memory` the window adds no measurable memory after it closes.

## How to get to it (user POV)

Left-click the tray icon, open the Theme page, press **Edit** on a card.

## Driving it

Start the app on a scratch copy of the library (the editor writes Edited Copies):

```powershell
$app = 'target\release\aioscreenlite.exe'
& $app --dry-run --test-ui --diag-pipe aioscreenlite-verify --tap $env:TEMP\aioscreenlite-verify\tap --library <scratch library> --settings <settings.toml> --cache <cache> --open-settings
```

All by name, never by coordinates:

- Open: `ui.ps1 invoke "AIOScreenLite settings" "Edit <Theme label>"`; the window is `"AIOScreenLite Theme Editor"`.
- Select: `ui.ps1 invoke "AIOScreenLite Theme Editor" "cpuLayout_temperature (st02)"` (layers are named `<source or text> (<short id>)`; a row scrolled out of view is not in the tree).
- Move: `ui.ps1 key "AIOScreenLite Theme Editor" "Right Right Shift+Down"`, `ui.ps1 key ... "Ctrl+Z"`, or with the mouse `ui.ps1 drag "AIOScreenLite Theme Editor" Canvas <x1> <y1> <x2> <y2>` (fractions of the canvas, 0 to 1, so they are Theme pixels over 2400 and 1080).
- Inspector: controls are `X`, `Y`, `Scale`, `Text`, `Size`, `Shadow offset X|Y` (`ui.ps1 set` types into them); `Source: <name>`, `Time format: <format>`, `Font: <family>`, `Text colour`, `Shadow colour` open pickers; `Decimals 0`-`3`, `Hide unit`, `Bold`, `Align Left|Centre|Right`, `Shadow`. In a picker: the source or format by name, `Search fonts` then the family name, `Hex colour` or a swatch (`Red`, `Blue`, …), and `Back`. The toolbar has `Add reading` and `Add text`.
- Background: click empty canvas with `ui.ps1 drag "AIOScreenLite Theme Editor" Canvas 0.97 0.05 0.97 0.05` (any spot with no Item), then `ui.ps1 set … "Background zoom" 200` (under 100 is ignored), `"Background X"`, `"Background Y"`, and `ui.ps1 set … "Still frame" 9` (counted from 0; the text reads `Frame 10 of N`). `ui.ps1 invoke … "Background…"` opens the Windows file dialog titled `Choose a Background` (a standard Windows dialog with a `File name` box and `Open`; no test drives it yet). The progress bar is named `Preparing video… NN%`; wait for it to go before Save, or the card picture is skipped. Proof: `bgConfig` in the Theme file, the copy under `media/`, `preview=building …` then `showing …` in diag, the Frame Tap, and the card JPEG.
- Save, close: `ui.ps1 key ... "Ctrl+S"`, `ui.ps1 close "AIOScreenLite Theme Editor"`; the prompt's buttons are `Save`, `Discard` and `Keep editing`; the bar's are `Reload` and `Keep mine`.
- Manage: `ui.ps1 invoke "AIOScreenLite settings" "New Theme"`; in the editor `invoke … "Rename…"`, `ui.ps1 set … "Theme name" "Night Clock"`, `invoke … "Rename"`, `invoke … "Save"`; `invoke … "Use this Theme"`; `invoke … "Delete Theme…"` then `"Delete"`. Delete really moves the scratch file to the Recycle Bin.
- Outside change: `aioscreen theme move <theme> <item> <x> <y> --library <scratch>` (on the Edited Copy).
- Proof: `aioscreen diag --pipe aioscreenlite-verify` (`preview=`), the Theme files, the Frame Tap for the LCD, `capture.py window "AIOScreenLite Theme Editor" w.png` and `window-gif` for the desktop.
- RAM: `perf.ps1 -EditorWindow -Library <scratch>`.

`cargo test -p aioscreenlite --test e2e` repeats open, move (keys and mouse), the inspector (source, font, colour, add text), save, close, the close prompt, the disk-change bar, New Theme, Rename and Use this Theme (Delete only with `CI` set), and the Background (click, zoom, still frame, save; not the file dialog).

## Gotchas

- Keys go to the foreground window: `ui.ps1 key` refuses unless the editor is in front. Arrow keys are sent as extended keys; without that Windows drops a held Shift.
- The editor writes: never point it at the real library (`%APPDATA%\AIOScreenLite\library`) for a check. `--library` takes the scratch copy.
- The first save of a Vendor Theme adds a card named `<label> (edited)`; the picker shows it within a second.
- With the real LCD, the Vendor App must be closed (it holds COM4); `--dry-run` never touches it.
