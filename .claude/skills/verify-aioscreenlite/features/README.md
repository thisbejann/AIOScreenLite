# AIOScreenLite verification map

Read this before driving the player, then use the feature file as the recipe.

## Baseline preconditions

- `session.ps1 launch` has printed `ready:` and `session.ps1 doctor` prints `OK`.
- Real LCD checks need the Vendor App closed (it holds COM4 and runs elevated). With it open, only `-Fake` runs; real-LCD checks are BLOCKED — needs human.
- `baseline-diag.txt` is saved.

## Feature entry contract

Each feature file starts with an H1 and one paragraph of user-visible behaviour, then exactly four H2 sections: `Sub-features`, `How to get to it (user POV)`, `Driving it`, `Gotchas`. Keep implementation out; name user paths, stable handles, commands and observable proof.

## Features

- [Frame Tap and Diag](./frame-tap-and-diag.md): the LCD mirror and the player's own report, the base of every other check.
- [Static Theme](./static-theme.md): one frame, then keep-alives; the cost floor.
- [Triggers](./triggers.md): focused, maximized, fullscreen, audio and display-off states with real windows. Reacting arrives with #6.
- [Tray and settings](./tray-and-settings.md): the tray app's menu and settings window, through `ui.ps1`; install script with `-WhatIf`.
- [Edit Preview](./edit-preview.md): the LCD plays an unsaved Theme document while the Theme Editor is open; driven without the window through a preview file.
- [Theme Editor](./theme-editor.md): the editor window from the Theme picker's Edit button: select, drag, nudge, undo, save, close, and the file changing under it; driven through `ui.ps1`.
