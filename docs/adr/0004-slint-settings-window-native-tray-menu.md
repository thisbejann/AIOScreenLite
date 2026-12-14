# The settings window is Slint (Fluent style, software renderer); the tray menu is a native Win32 menu

The tray app (`aioscreenlite.exe`) needs a small window that feels like part of Windows 11, follows the system's light or dark mode, and costs nothing while it is closed. We build it with **Slint** 1.x using its **Fluent** style, the **winit** backend and the **software renderer**, and we build the tray icon and its menu with **tray-icon** (muda), which makes a real Win32 popup menu. The window is created when the user opens it and dropped when they close it; the player runs on its own thread and takes its settings only from the settings file, so the window can come and go without touching playback. The tray talks to that thread over a small command channel: a Pause hold (held until Resume, which a stronger Trigger still overrides), a nudge to re-read the settings file now instead of at the next poll, and Quit.

## Why Slint

- **Looks native without a web view.** The Fluent style matches Windows 11's controls (ComboBox, Slider, SpinBox, buttons) and switches with the system colour scheme. A web view (WebView2, Tauri) would bring back the Chromium process the project exists to remove (ADR 0001).
- **Small and released when closed.** With the software renderer there is no GPU context, so no driver allocations stay behind after the window closes. The window adds a few MB while it is open and gives them back on close (measured by `perf.ps1 -SettingsWindow`, numbers in the README).
- **Declarative layout with one type scale.** `crates/app/ui/*.slint` hold the whole look (the shared type scale and palette in `look.slint`): spacing on a 4 px grid, one set of font sizes, grouped settings cards. That is the part most likely to change, and it changes without touching Rust.
- **Accessible.** Slint exposes its widgets to UI Automation (AccessKit), which is how `ui.ps1` drives the window in verification and E2E tests.

## Considered

- **Plain Win32 dialogs:** the most native, but a dialog-resource UI with owner-drawn dark mode is a lot of code for a calm, modern look, and Windows' classic controls do not follow dark mode.
- **egui / iced:** pleasant to write, but they look like themselves, not like Windows, and egui redraws continuously while visible.
- **WinUI 3 / XAML islands:** the most Windows-11 look, but needs the Windows App SDK runtime and the MSVC toolchain, and is heavy for one window.

## Consequences

- **Building on the GNU toolchain needs `dlltool`.** Slint's Windows dependencies link through `raw-dylib`, which the `x86_64-pc-windows-gnu` toolchain turns into import libraries with `dlltool.exe` (and `as.exe`). CI uses the MSVC toolchain and needs nothing. The README says where to get the two tools.
- **Slint's ComboBox takes no UI Automation selection.** The tests focus it and step it with the arrow keys, checking its value after each step, and only while the app's own window has the foreground.
- **Win32 popup menus show UI Automation no items.** `ui.ps1` reads the menu's items from the menu itself and clicks the item it finds by name.
- **The popup menu is drawn dark** by `SetPreferredAppMode` (uxtheme ordinal 135), which Windows' own apps use and which has no documented equivalent. On a Windows without it the menu stays light.
- **The tray's Theme submenu is text only.** A Win32 menu item cannot show a 2400x1080 preview legibly, so the submenu lists Theme names with a check on the one in use, and the previews live in the settings window's Theme gallery, one click away.
