# The player reads its own library, and takes the fans only when asked

The vendor apps are to be uninstalled (spec #56, Decision 7), so Themes and media live in `%APPDATA%\AIOScreenLite\library`, beside the settings file, laid out as the Vendor App lays its folder out (`themes\`, `media\`). The tray app, `aioscreen` and the Theme Editor read and write only there. Vendor folders are read by the import and by nothing else. This replaces ADR 0005's note that Edited Copies add files to the Vendor App's folder.

## What runs when

| | Themes and media | `[[lcd]]` tables |
| --- | --- | --- |
| First start of the tray app (no `--library`, no `--settings`), until one import has finished | copied | never |
| `aioscreen import` | what is new | never |
| `aioscreen import --fans` | what is new, first | added for fans JLD knows that have none |
| "Take over" in the settings window | what is new, first | the same, and added for the other connected fans |

A table makes the app open that fan's port (ADR 0006), so only an explicit command or click writes one. It never changes a table that is there.

## The first copy and the tray

The first copy runs on a thread of its own, so the tray icon is there at once and says that Themes are being copied. The AIO LCD plays its Theme as soon as it is there. Until the copy ends it shows no other in place of one the settings name. Quit does not wait for the copy: the process ends, whole Themes stay, and the next start goes on.

## How a copy is made

- The import is planned before anything is written, so it can say the space it needs and stop when the disk has no room.
- Every file is written under a temporary name and renamed. A Theme file is written after its media. An interrupted run therefore leaves only whole Themes, and running it again finishes.
- `library\imported.json` notes each source Theme by id and a hash of its content. A later run adds what it does not list, so a Theme the user deleted from the library stays deleted, and a Theme changed in a vendor app comes across beside the old copy.
- A media file is copied once however many Themes name it. Two files of one name and different bytes both stay, the second renamed and its Theme pointed at it.
- A Theme whose id another Theme already has gets the id with `_2` added. The Vendor App's Themes are taken first, so the AIO LCD's chosen id keeps resolving.
- Only picture and video files that are really in the vendor folder are copied, because the tray app runs elevated. One reached through a link to another place is refused and reported.
- A missing or half-written vendor file is reported and the rest is copied. A Theme without its Background is left for a later run.

## The fans' settings

JLD keeps `themeId`, `rotate` and `brightness` per uid in the `deviceConfig` string of its `config.json`. `rotation_from_jld` (`crates/player/src/import.rs`) is the one place that turns JLD's `rotate` into our rotation. It adds 180 degrees: both turn the same way, but ours counts from the 180 degrees a fan reports and JLD's does not. On three fans with 170, 5 and 178 in JLD, the pictures were upside down with those values and upright with 350, 185 and 358 (2026-12-24, by eye). Tables written before this fix keep their values, as every table does: turn those fans in the settings window.

## Considered

- **Read the vendor folders while they exist:** no copy, but uninstalling an app would take the Themes with it.
- **Write the fan tables at the first start:** no command to run, but an update would take the fans from a running JLD.
- **Ask before the first copy:** a dialog at sign-in for 1.2 GB on this PC. The copy changes no original and can be deleted.
