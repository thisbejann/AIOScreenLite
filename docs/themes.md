# Vendor App Themes

What the player reads from `%APPDATA%\LOVINGCOOL_MONITOR_INTERNAL\` and how it draws it. Written from the Vendor App's `themes\*.json` files and its UI bundle (`app.asar`, `ui/.../8085.async.js` for data sources and time formats).

## Files

- `themes\<n>_<w>_<h>_<label>_<id>.json`: one Theme. The number orders the list. `deviceWidth` × `deviceHeight` is the canvas it was designed for; the picker shows only Themes equal to the LCD's content size (2400×1080 here).
- `media\image\*`, `media\video\*`: Backgrounds and picture widgets, referenced by relative path.

## Background

`bgConfig` has `src`, and `x`, `y`, `width`, `height` in percent of the canvas. They are clamped to 400% (and offsets to -400%), so a Theme cannot ask for a picture larger than memory. Video Themes leave `bgConfig` empty and list the file in `bgMedia`. The player scales the picture to cover that box, crops the overflow around the centre, and leaves the rest black. GIFs show their first frame. Video Backgrounds play through a Frame Cache (below). JPEGs are decoded at a reduced size straight from the file: one real Background is 15000×6428, which would take 290 MB decoded in full.

## Widgets

`children[]` holds widgets with `type`:

| `type` | Drawn |
| --- | --- |
| `data` | Text of a reading: `time_current` (day.js `format`, default `YYYY/MM/DD HH:mm:ss`), `time_current_12h`, or a sensor such as `cpuLayout_temperature` |
| `text` | The fixed `text`. The editor also stores a default `dataSource` on these; it is ignored |
| `progress`, `arc`, `block`, `media`, `group`, … | Parsed, not drawn yet |

Position is `children.x`/`y` plus the element's `tx`/`ty`. `scale` scales the whole element about its centre, so it scales the font. `align` anchors the text at `x` (left edge, centre or right edge). `fontFamily` is a CSS list; fonts are looked up as `<family>.ttf` in the Windows font folders, then a plain system font stands in. `textShadow` is drawn at its offset without the blur.

A reading with no reader yet shows `--`. Units follow the source name: `_temperature` `°C`, `_utilization` `%`, `_powerDraw` `W`, `_fanSpeed` `RPM`, none for `hideUnit`.

## Video Frame Cache

Selecting a video Theme runs ffmpeg once over its video: the picture is scaled to cover the Background's box, cropped, padded to the LCD frame size, sampled at the playback rate (default 30 fps, up to 60) and written as JPEGs under the LCD's size budget. Playback then reads those frames, decodes one JPEG per frame, draws the widgets on it and sends it; the video is never decoded again. Widgets are sampled about once a second, not per frame.

- Cache folder: `%LOCALAPPDATA%\AIOScreenLite\cache\<theme>-<media hash>-<frame size>-<box>-<fps>-<budget>-v<format>\` holding `frames.bin` and `index.bin`. It is built in a `.tmp` folder and renamed whole.
- The least recently used caches are deleted past 2 GB (`--cache-limit-mb`); the one in use is kept. Use time is the modified time of `index.bin`.
- ffmpeg is looked for at `--ffmpeg`, then on `PATH`, then in the Vendor App (`...\LOVINGCOOL MONITOResourcespp.asar.unpacked
ode_modules\@ffmpeg-installer\win32-x64fmpeg.exe`). With none, `play` stops with a message saying so. Only a first-time build needs ffmpeg.
