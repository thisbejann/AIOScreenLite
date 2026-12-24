# Vendor App Themes

What the player reads from its library, `%APPDATA%\AIOScreenLite\library\`, and how it draws it. The library holds copies of the Vendor App's and JLD's Themes and media (ADR 0007), laid out as theirs. Written from the Vendor App's `themes\*.json` files and its UI bundle (`app.asar`, `ui/.../8085.async.js` for data sources and time formats).

## Files

- `themes\<n>_<w>_<h>_<label>_<id>.json`: one Theme. The number orders the list. `deviceWidth` × `deviceHeight` is the canvas it was designed for; the picker shows only Themes equal to the LCD's content size (2400×1080 here), and on a square LCD every square Theme, scaled.
- `media\image\*`, `media\video\*`: Backgrounds and picture widgets, referenced by relative path.

## Background

`bgConfig` has `src`, and `x`, `y`, `width`, `height`, a crop window on the picture in percent of the picture: `width` × `height` is the window's size and `x`, `y` its offset. The player scales the window to fill the LCD (compared with the Vendor App's preview of "Space", issue #16), holding `width` and `height` to at most 100, their product to at least 625 (a sixteenth of the picture, growing both sides alike) and the window inside the picture; a window of another shape than the LCD's is covered and cropped around the centre. Parsing also clamps the numbers to ±400%, so a Theme cannot ask for a picture larger than memory. Video Themes may leave `bgConfig` empty and list the file in `bgMedia`, which shows the whole picture. Video and GIF Backgrounds play through a Frame Cache (below); a GIF with one frame stays still. JPEGs are decoded at a reduced size straight from the file: one real Background is 15000×6428, which would take 290 MB decoded in full.

The Theme Editor's **Background…** copies the chosen file into `media\image` or `media\video` as `<name>_<unix ms>_<4 letters>.<ext>` and writes a centred window of the LCD's shape. Zoom is `100 / max(width, height)` (100% to 400%; a picture of another shape than the LCD's stops sooner, a 16:9 one at 358%). The still frame the card picture was drawn with is kept as `aioscreenlite.stillFrame`.

## Widgets

`children[]` holds widgets with `type`:

| `type` | Drawn |
| --- | --- |
| `data` | Text of a reading: `time_current` (day.js `format`, default `YYYY/MM/DD HH:mm:ss`), `time_current_12h`, or a sensor such as `cpuLayout_temperature` |
| `text` | The fixed `text`. The editor also stores a default `dataSource` on these; it is ignored |
| `progress` | A bar filled by the share of a reading (below) |
| `arc` | A ring filled by the share of a reading (below) |
| `block` | A coloured box (below) |
| `lineChart`, `media`, `image`, `group`, … | Parsed, not drawn yet |

Position is `children.x`/`y` plus the element's `tx`/`ty`. `scale` scales the whole element about its centre, so it scales the font. `align` anchors the text at `x` (left edge, centre or right edge). That holds for readings; a fixed text of a Vendor Theme starts at `x` whatever its `align` (below). `fontFamily` is a CSS list; the first family installed in the Windows font folders (system and per-user) wins, found by its family name ignoring case, spaces and punctuation, whatever its file is called; else a plain system font stands in. Bold (`fontStyle` holding `bold`) takes the family's face nearest weight 700, or sets a variable font's weight axis to 700; a family with no bold face draws in its regular one. `textShadow` is drawn at its offset without the blur.

### Fixed texts

Written from the Vendor App's Item component (`6857.async.js`; Jungle Leopard Display's `1138.async.js` is the same):

- An Item is moved by `left: -50%` for `center` and `-100%` for `right`, a share of its parent's width. Only `data` Items give that parent a width, by a hidden copy of themselves. A `text` Item's parent is 0 px wide, so the text starts at `x` and `align` does nothing. A Vendor Theme's texts are read as aligned `left`, and its Edited Copy says so. In a Theme this app has written, `align` works on texts too.
- Its `font` shorthand resets the line height to `normal`, which includes the font's line gap, half of it above the letters. Fixed texts are drawn that much lower. Readings are not.
- A family that is not installed is not in the Theme's files either: the label is then drawn in the stand-in font, with that font's width. "DejaVu Math TeX Gyre", which several square Themes name, is one that Windows does not have.

### Progress bars

Written from the Vendor App's progress component (`6857.async.js`). A `progress` widget is a `width` × `height` box with its top-left corner at `x`/`y` (plus `tx`/`ty`), scaled about its centre by `scale` like the other widgets:

- The box is painted in `trailColor`, with corners rounded by `borderRadius`.
- The fill covers the reading's share of `dataRange` (default `[0, 100]`), clamped to 0..1, from the left edge. It is a window onto a left-to-right gradient that spans the whole bar, so a half-full bar shows the first half of the gradient.
- `borderBgColor` holds the colours. `borderBgType` `normal` is a gradient from the first to the second; `single` (the default when the field is missing) paints the first only.
- `cut` is antd's bar of 10 steps instead: cells `(width - 20) / 10` wide and 2 px apart, the first `round(10 × share)` lit and the rest in `trailColor`, with no trail behind them. Lit cell `i` is the first colour at alpha `1 - 0.1i` for the first five, then the second colour at alpha `0.1i`; the colours' own alpha is dropped.
- With `borderWidth` above 0, a border in `borderColor` is drawn inside the box, and the fill sits inside the border. `borderStyle` `dashed` is drawn solid.
- With no reading the bar shows its trail alone, as the Vendor App does (it reads a missing value as 0).
- A bar with `rotate` other than 0 is not drawn yet. `keepRatio` is an editor setting (it locks the aspect while resizing) and changes nothing on screen.

### Arcs

Written from the Vendor App's arc component, antd's dashboard Progress. The ring sits in a `width` × `height` box (100 × 100 by default). Its measures are percentages of the box:

- `strokeWidth` (default 6) is the ring's thickness. Its outer edge touches the box.
- `gapDegree` (default 75) is the opening, centred at the bottom. The ring starts at its left end and runs clockwise. With no gap it starts at the top. `rotate` turns the whole ring about its centre.
- The track is drawn in `trailColor` over the whole ring, and the fill covers the reading's share of `dataRange`. With no reading, or a share of 0, only the track shows.
- `borderBgType` `normal` is a gradient that follows the ring from the first colour of `borderBgColor` to the second, with flat ends. `single` (the default) is the first colour with round ends; the end's cap finishes at the share.
- `cut` is 10 steps, each ending 2 % of the box short of the next. Lit steps take the first colour, the rest `trailColor`, and there is no track behind them.
- `strokeLinecap`, which only the Jungle Leopard app writes, overrides the ends: `butt` makes `single` flat; `round` makes `normal` round, with its gradient running left to right across the ring.

### Blocks

A `block` is a `width` × `height` box with corners rounded by `borderRadius`, and a border of `borderWidth` in `borderColor` inside the box. `backgroundColor` holds two colours; `linearGradient` says how they are used: missing paints the first only, `to right` and `to bottom` run from the first to the second, `circle` runs from the centre to the corners. `borderStyle` `dashed` is drawn solid. `rotate` turns it about its centre.

### What covers what

The Vendor App stacks Items that share a parent by `index`, the **lowest on top**. The player draws `children[]` in order, the last on top. So a Vendor Theme that holds an `arc` or a `block` is put into the Vendor App's order as it is read, and its Edited Copy lists its Items in that order. Themes with neither keep the order of the file, and so do Themes this app has written.

`aioscreen diag` reports the widget line of a bar or an arc as `bar 42%`, or `bar --` with no reading.

A reading with no reader yet shows `--`. Units follow the source name: `_temperature` `°C`, `_utilization` `%`, `_powerDraw` `W`, `_fanSpeed` `RPM`, none for `hideUnit`.

## Video Frame Cache

Selecting a video Theme runs ffmpeg once over its video: the picture is scaled to cover the Background's box, cropped, padded to the LCD frame size, sampled at the playback rate (default 30 fps, up to 60) and written as JPEGs under the LCD's size budget. Playback then reads those frames, decodes one JPEG per frame, draws the widgets on it and sends it; the video is never decoded again. Widgets are sampled about once a second, not per frame.

- Cache folder: `%LOCALAPPDATA%\AIOScreenLite\cache\<theme>-<media hash>-<frame size>-<box>-<fps>-<budget>-v<format>\` holding `frames.bin` and `index.bin`. It is built in a `.tmp` folder and renamed whole.
- The least recently used caches are deleted past 2 GB (`--cache-limit-mb`); the one in use is kept. Use time is the modified time of `index.bin`.
- ffmpeg is looked for at `--ffmpeg`, then on `PATH` (never when elevated), then beside the player's exe, where `install.ps1` puts it, then in the Vendor App (`...\LOVINGCOOL MONITOR\resources\app.asar.unpacked\node_modules\@ffmpeg-installer\win32-x64\ffmpeg.exe`). With none, `play` stops with a message saying so. Only a first-time build needs ffmpeg.
