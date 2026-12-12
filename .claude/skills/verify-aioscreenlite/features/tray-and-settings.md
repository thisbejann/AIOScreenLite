# Tray and settings

The tray icon (Theme switcher, pause/resume, quit) and the settings window. They land with #7; fill this file in then.

## Sub-features

- `tray-menu`, `settings-window`: to be defined by #7.

## How to get to it (user POV)

Right-click the tray icon; open Settings.

## Driving it

`ui.ps1 windows`, `ui.ps1 dump <title>`, `ui.ps1 invoke <title> <name>` exist; #7 extends `ui.ps1` with tray and control commands and writes the recipes here. Until then every check is BLOCKED — nothing to drive.

## Gotchas

- Find controls by name, never by coordinates.
