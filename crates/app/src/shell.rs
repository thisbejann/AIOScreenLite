//! The tray icon, its menu, and the settings window, all on the main thread
//! inside Slint's event loop. The player runs on its own thread
//! ([`Engine`]); this side only sends it commands and shows its status.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use aioscreen_lcd::{null, Lcd, SerialTransport};
use aioscreen_player::import::{self, VendorFolders};
use aioscreen_player::{default_cache_root, LiveSensors, PlaybackState, Settings};
use aioscreen_theme::Library;
use aioscreenlite::engine::{Command, Engine, Hardware, Options, SerialFans, Status};
use aioscreenlite::model::{action_at, when_at, SettingsModel, Target, TRIGGERS};
use aioscreenlite::programs::{self, Program};
use aioscreenlite::settings_view::{fill, show_status, status_line, sync, target_at, Gallery};
use aioscreenlite::takeover;
use aioscreenlite::ui::{FanOffer, SettingsWindow};
use aioscreenlite::vendor;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use crate::Args;

mod background;
mod editor_window;
mod inspector;

use editor_window::Editor;

/// The title of the hidden window `ui.ps1` posts to (with `--test-ui`).
const TEST_HOOK_TITLE: &str = "AIOScreenLite test hook";
/// How often an open settings window looks for new fans.
const OFFER_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// Opens the tray menu, as a right-click on the icon does.
const WM_SHOW_TRAY_MENU: u32 = wm::WM_APP + 1;
/// Opens the settings window, as a left-click on the icon does (for
/// measuring it without UI Automation loaded into the app).
const WM_OPEN_SETTINGS: u32 = wm::WM_APP + 2;
/// Opens the Theme Editor on the Theme the LCD is playing (for measuring it).
const WM_OPEN_EDITOR: u32 = wm::WM_APP + 3;

struct App {
    engine: Engine,
    tray: TrayIcon,
    menu: TrayMenu,
    settings_path: PathBuf,
    scheme: i32,
    shown: Status,
    window: Option<Window>,
    library: Library,
    cache_root: PathBuf,
    ffmpeg: Option<PathBuf>,
    editor: Option<Editor>,
}

struct TrayMenu {
    state: MenuItem,
    pause: MenuItem,
    themes: Submenu,
    theme_items: Vec<(String, CheckMenuItem)>,
}

struct Window {
    ui: SettingsWindow,
    model: SettingsModel,
    programs: Vec<Program>,
    /// The LCD the page of Themes, rotation and brightness is about.
    picked: Target,
    gallery: Gallery,
    /// Looks for a fan plugged in while the window is open: with every fan of
    /// the settings connected, no status changes then.
    _new_fans: slint::Timer,
}

impl Window {
    fn fill(&self) {
        fill(&self.ui, &self.model, &self.picked);
    }

    fn show(&mut self, status: &Status) {
        show_status(
            &self.ui,
            status,
            &self.model,
            &mut self.picked,
            &mut self.gallery,
        );
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app, unless it is gone or already borrowed (a callback
/// that fires inside another, which then sees the change itself).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Shows the player's latest Status in the tray. The player reports only
/// changes, so a refresh that finds the app busy (a callback further up the
/// stack holds it) tries again shortly instead of being lost.
fn refresh_tray() {
    run_in_app(App::refresh);
}

/// Runs `job` on the app now, or shortly if a callback further up the
/// stack holds it; not at all once the app is gone.
fn run_in_app(job: impl FnOnce(&mut App) + 'static) {
    let mut job = Some(job);
    APP.with(|app| {
        if let Ok(mut app) = app.try_borrow_mut() {
            if let (Some(app), Some(job)) = (app.as_mut(), job.take()) {
                job(app);
            }
        }
    });
    if let Some(job) = job {
        slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
            run_in_app(job)
        });
    }
}

pub fn message(text: &str, yes_no: bool) -> bool {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide("AIOScreenLite"));
    let style = if yes_no {
        wm::MB_YESNO | wm::MB_ICONQUESTION
    } else {
        wm::MB_OK | wm::MB_ICONWARNING
    };
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let answer = unsafe {
        wm::MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            style | wm::MB_SETFOREGROUND,
        )
    };
    answer == wm::IDYES
}

pub fn run(args: Args) -> Result<(), String> {
    let settings_path = args
        .settings
        .clone()
        .or_else(Settings::default_path)
        .ok_or("%APPDATA% is not set; pass --settings FILE")?;
    let library = match &args.library {
        Some(dir) => Library::new(dir.clone()),
        None => import::library_beside(&settings_path),
    };
    let cache_root = args
        .cache
        .clone()
        .or_else(default_cache_root)
        .ok_or("%LOCALAPPDATA% is not set; pass --cache DIR")?;

    // The made-up LCD never opens COM4, so it can run beside the Vendor App.
    let _instance = if args.dry_run {
        None
    } else {
        let guard = single_instance()?;
        check_vendor(&settings_path)?;
        Some(guard)
    };
    set_menu_scheme(args.scheme);
    // A settings file of one's own is a developer's or a test's: copy nothing
    // beside it unasked.
    let to_copy = if args.library.is_none() && args.settings.is_none() {
        not_yet_imported(&library)
    } else {
        None
    };
    if args.library.is_none() {
        let themes = library.root().join("themes");
        std::fs::create_dir_all(&themes)
            .map_err(|e| format!("cannot make {}: {e}", themes.display()))?;
    }

    let (editor_library, editor_cache, editor_ffmpeg) =
        (library.clone(), cache_root.clone(), args.ffmpeg.clone());
    let options = Options {
        library,
        settings_path: settings_path.clone(),
        cache_root,
        ffmpeg: args.ffmpeg.clone(),
        tap: args.tap.clone(),
        diag_pipe: args.diag_pipe.clone(),
        test_signals: args.test_signals,
        preview_file: args.preview_file.clone(),
        copying: to_copy.is_some(),
    };
    let changed = || {
        let _ = slint::invoke_from_event_loop(refresh_tray);
    };
    let engine = if args.dry_run {
        Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, changed)
    } else {
        let port = args.port.clone();
        let hardware = Hardware {
            fans: Some(std::sync::Arc::new(SerialFans {
                taken: port.clone(),
            })),
            aio: Box::new(move || Lcd::connect(SerialTransport::open(port.as_deref())?)),
            sensors: Box::new(LiveSensors::start),
        };
        Engine::start_on(hardware, options, changed)
    };

    let (tray, menu) = build_tray()?;
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(|event: MenuEvent| {
        let id = event.id.0.clone();
        let _ = slint::invoke_from_event_loop(move || on_menu(&id));
    })));
    TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = slint::invoke_from_event_loop(open_settings);
        }
    }));
    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            engine,
            tray,
            menu,
            settings_path,
            scheme: args.scheme,
            shown: Status::default(),
            window: None,
            library: editor_library,
            cache_root: editor_cache,
            ffmpeg: editor_ffmpeg,
            editor: None,
        })
    });
    with_app(App::refresh);
    if let Some(folders) = to_copy {
        with_app(|app| app.first_import(folders));
    }
    if args.test_ui {
        test_hook()?;
    }
    if args.open_settings {
        open_settings();
    }
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())?;
    let app = APP.with(|app| app.borrow_mut().take());
    if let Some(app) = app {
        drop(app.window);
        drop(app.editor);
        app.engine.quit();
    }
    Ok(())
}

/// The vendor apps' folders, until their Themes have been copied into our
/// library once.
fn not_yet_imported(library: &Library) -> Option<VendorFolders> {
    let folders = VendorFolders::installed().filter(VendorFolders::found);
    folders.filter(|_| !library.import_finished())
}

/// Tells which vendor files a copy left out, if any.
fn say_left_out(left_out: &[String]) {
    if !left_out.is_empty() {
        let files = left_out.join("\n");
        message(
            &format!("Some vendor files could not be copied:\n\n{files}"),
            false,
        );
    }
}

/// One player per user session: a second would fight the first for the LCD.
fn single_instance() -> Result<isize, String> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "Local\\AIOScreenLite.player"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: the name is NUL-terminated; the handle lives as long as the process.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err("AIOScreenLite is already running. Find it in the tray.".into());
    }
    Ok(handle as isize)
}

/// Refuses to start beside the Vendor App unless the user lets us close it,
/// and once we drive a fan, offers to close Jungle Leopard Display (JLD) too.
/// Offers once to turn each one's autostart off.
fn check_vendor(settings_path: &Path) -> Result<(), String> {
    let running = vendor::vendor_processes(&vendor::VENDOR_APP, &vendor::processes());
    if !running.is_empty() {
        let close = message(
            "LOVINGCOOL MONITOR is running and holds the LCD, so AIOScreenLite cannot start.\n\n\
             Close LOVINGCOOL MONITOR and start AIOScreenLite?",
            true,
        );
        if !close {
            return Err("AIOScreenLite did not start: LOVINGCOOL MONITOR holds the LCD.".into());
        }
        vendor::close(&vendor::VENDOR_APP, &running)?;
    }
    offer_autostart_off(settings_path, &vendor::VENDOR_APP);

    let settings = std::fs::read_to_string(settings_path).unwrap_or_default();
    if !Settings::parse(&settings).is_ok_and(|s| !s.lcds.is_empty()) {
        return Ok(()); // JLD still drives the fans
    }
    let running = vendor::vendor_processes(&vendor::JLD, &vendor::processes());
    if !running.is_empty()
        && message(
            "Jungle Leopard Display is running and holds the fan LCDs, so AIOScreenLite \
             cannot play on them.\n\nClose Jungle Leopard Display?",
            true,
        )
    {
        // The AIO LCD plays without the fans, so this does not stop the start.
        if let Err(why) = vendor::close(&vendor::JLD, &running) {
            message(&why, false);
        }
    }
    offer_autostart_off(settings_path, &vendor::JLD);
    Ok(())
}

/// Asks once whether to turn `app`'s autostart off.
fn offer_autostart_off(settings_path: &Path, app: &vendor::VendorApp) {
    let dir = settings_path.parent().unwrap_or(Path::new("."));
    let marker = vendor::asked_marker(dir, app);
    if !vendor::offer_autostart_off(vendor::autostart(app), marker.exists()) {
        return;
    }
    let off = message(
        &format!(
            "{} starts when you sign in, and would take {} back.\n\n\
             Turn its autostart off? You will not be asked again; the install script's \
             -RestoreVendorAutostart switch turns it back on.",
            app.name, app.lcds
        ),
        true,
    );
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(&marker, if off { "disabled\n" } else { "kept\n" });
    if off {
        if let Err(why) = vendor::disable_autostart(app) {
            message(&why, false);
        }
    }
}

/// Lets Windows draw this app's popup menus dark when the system (or
/// `--color-scheme`) is dark. `SetPreferredAppMode` is uxtheme's ordinal 135;
/// Windows' own apps use it, and there is no documented equivalent.
fn set_menu_scheme(scheme: i32) {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    let name: Vec<u16> = "uxtheme.dll".encode_utf16().chain(Some(0)).collect();
    // SAFETY: ordinals 135 and 136 are SetPreferredAppMode(int) -> int and
    // FlushMenuThemes() on every Windows 10 1903+ build; both are checked
    // for presence before the call.
    unsafe {
        let lib = LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if lib.is_null() {
            return;
        }
        if let Some(set) = GetProcAddress(lib, 135 as _) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            // 1 follows the system, 2 forces dark, 3 forces light.
            set(match scheme {
                1 => 3,
                2 => 2,
                _ => 1,
            });
        }
        if let Some(flush) = GetProcAddress(lib, 136 as _) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

fn light_taskbar() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let value: Vec<u16> = "SystemUsesLightTheme"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut data: u32 = 0;
    let mut size = 4u32;
    // SAFETY: the strings are NUL-terminated; data and size are valid for a DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut _,
            &mut size,
        )
    };
    status == 0 && data == 1
}

/// The tray glyph: a wide rounded panel, like the LCD, drawn as an outline.
/// It is solid while Playing and faded otherwise.
fn icon(playing: bool) -> Icon {
    const N: u32 = 32;
    let ink: [u8; 3] = if light_taskbar() {
        [0x1a, 0x1a, 0x1a]
    } else {
        [0xff, 0xff, 0xff]
    };
    let alpha = if playing { 255.0 } else { 110.0 };
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    // Signed distance to a rounded rectangle, for an anti-aliased outline.
    let (cx, cy, hw, hh, r) = (16.0f32, 16.0f32, 14.0f32, 8.0f32, 3.0f32);
    for y in 0..N {
        for x in 0..N {
            let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let qx = px.abs() - (hw - r);
            let qy = py.abs() - (hh - r);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let d = outside + qx.max(qy).min(0.0) - r;
            // A 2.5 px stroke on the edge, plus a small stand under the panel.
            let stroke = (1.25 - d.abs() + 0.5).clamp(0.0, 1.0);
            let stand = if (13..19).contains(&x) && (25..27).contains(&y) {
                1.0
            } else {
                0.0
            };
            let a = stroke.max(stand);
            let i = ((y * N + x) * 4) as usize;
            rgba[i..i + 3].copy_from_slice(&ink);
            rgba[i + 3] = (a * alpha) as u8;
        }
    }
    Icon::from_rgba(rgba, N, N).expect("a 32x32 icon")
}

fn build_tray() -> Result<(TrayIcon, TrayMenu), String> {
    let menu = Menu::new();
    let state = MenuItem::with_id("state", "Starting", false, None);
    let themes = Submenu::with_id("themes", "Theme", true);
    let pause = MenuItem::with_id("pause", "Pause", true, None);
    let settings = MenuItem::with_id("settings", "Settings…", true, None);
    let quit = MenuItem::with_id("quit", "Quit", true, None);
    menu.append_items(&[
        &state,
        &PredefinedMenuItem::separator(),
        &themes,
        &pause,
        &settings,
        &PredefinedMenuItem::separator(),
        &quit,
    ])
    .map_err(|e| e.to_string())?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("AIOScreenLite")
        .with_icon(icon(true))
        .with_menu_on_left_click(false)
        .build()
        .map_err(|e| format!("cannot add the tray icon: {e}"))?;
    Ok((
        tray,
        TrayMenu {
            state,
            pause,
            themes,
            theme_items: Vec::new(),
        },
    ))
}

impl App {
    /// Brings the tray (and an open window) up to date with the player.
    fn refresh(&mut self) {
        self.offer_fans();
        let status = self.engine.status();
        if status == self.shown {
            return;
        }
        let line = status_line(&status);
        let theme = if status.theme_label.is_empty() {
            String::new()
        } else {
            format!(" · {}", status.theme_label)
        };
        self.menu.state.set_text(format!("{line}{theme}"));
        self.menu
            .pause
            .set_text(if status.held { "Resume" } else { "Pause" });
        let _ = self
            .tray
            .set_tooltip(Some(format!("AIOScreenLite\n{line}{theme}")));
        let playing = status.state == Some(PlaybackState::Playing);
        if playing != (self.shown.state == Some(PlaybackState::Playing))
            || self.shown.state.is_none()
        {
            let _ = self.tray.set_icon(Some(icon(playing)));
        }
        if status.themes != self.shown.themes {
            for (_, item) in self.menu.theme_items.drain(..) {
                let _ = self.menu.themes.remove(&item);
            }
            for theme in &status.themes {
                let item = CheckMenuItem::with_id(
                    format!("theme:{}", theme.id),
                    &theme.label,
                    true,
                    false,
                    None,
                );
                let _ = self.menu.themes.append(&item);
                self.menu.theme_items.push((theme.id.clone(), item));
            }
        }
        for (id, item) in &self.menu.theme_items {
            item.set_checked(*id == status.theme_id);
        }
        // The LCD was found, or a fan got a table, while the window was open:
        // show the settings as they are now.
        let uids = |status: &Status| -> Vec<String> {
            status.fans.iter().map(|fan| fan.uid.clone()).collect()
        };
        let reread = status.device != self.shown.device || uids(&status) != uids(&self.shown);
        let model = reread.then(|| self.settings_model());
        if let Some(window) = &mut self.window {
            if let Some(model) = model {
                window.model = model;
                window.show(&status);
                window.fill();
            } else {
                window.show(&status);
            }
        }
        self.shown = status;
        if let Some(editor) = &self.editor {
            editor.sync(&self.shown);
        }
    }

    fn saved(&mut self, result: Result<(), String>) {
        if let Some(window) = &self.window {
            window
                .ui
                .set_problem(result.as_ref().err().cloned().unwrap_or_default().into());
        } else if let Err(why) = &result {
            // From the tray, with no window to show it in. Shown once the
            // callback has returned, so the box does not hold the app.
            let why = why.clone();
            let _ = slint::invoke_from_event_loop(move || {
                message(&why, false);
            });
        }
        if result.is_ok() {
            self.engine.send(Command::SettingsSaved);
            self.editor_settings_saved();
        }
    }

    /// Edits the settings through the open window's model, or a fresh one
    /// when the window is closed (the tray's Theme menu).
    fn edit(&mut self, f: impl FnOnce(&mut SettingsModel) -> Result<(), String>) {
        let result = match &mut self.window {
            Some(window) => f(&mut window.model),
            None => f(&mut self.settings_model()),
        };
        self.saved(result);
    }

    /// The settings as they are in the file, of the AIO LCD if it was found.
    fn settings_model(&self) -> SettingsModel {
        let uid = self.engine.status().device.map(|device| device.uid);
        SettingsModel::load(&self.settings_path).for_aio(uid)
    }

    /// Makes `id` the Theme the LCD plays: the tray's Theme menu and the
    /// editor's "Use this Theme".
    fn choose_theme(&mut self, id: &str) {
        self.edit(|m| m.set_theme(&Target::Aio, id));
        if let Some(window) = &self.window {
            if window.picked == Target::Aio {
                window.ui.set_theme_id(id.into());
            }
        }
    }

    /// Copies the vendor apps' Themes, while the tray says so. It never gives
    /// a fan LCD a table, so no fan is taken from JLD. Quit does not wait for
    /// it: whole Themes are kept, and the next start goes on.
    fn first_import(&self, folders: VendorFolders) {
        let library = self.library.clone();
        std::thread::spawn(move || {
            let result = import::run(&folders, &library, None, &mut |_| {});
            let _ = slint::invoke_from_event_loop(move || {
                run_in_app(|app| app.engine.set_copying(false));
                match result {
                    Ok(left_out) => say_left_out(&left_out),
                    Err(why) => {
                        message(&why, false);
                    }
                }
            });
        });
    }

    /// Offers to add fan LCDs that are connected and have no table.
    fn offer_fans(&self) {
        let Some(window) = &self.window else {
            return;
        };
        let jld = || VendorFolders::installed().is_some_and(|f| takeover::from_jld(&f));
        window.ui.set_offer(match self.engine.new_fans() {
            0 => FanOffer::None,
            _ if jld() => FanOffer::TakeOver,
            _ => FanOffer::Add,
        });
    }

    /// The user's click on that offer.
    fn take_fans(&mut self) {
        if self.engine.status().copying {
            return;
        }
        self.engine.set_copying(true);
        if let Some(window) = &self.window {
            window.ui.set_offer_problem(SharedString::new());
        }
        let look = self.engine.look_for_fans();
        let (library, settings) = (self.library.clone(), self.settings_path.clone());
        std::thread::spawn(move || {
            let folders = VendorFolders::installed();
            let result = takeover::run(&look, folders.as_ref(), &library, &settings);
            let _ = slint::invoke_from_event_loop(move || {
                run_in_app(|app| app.took_fans(result));
            });
        });
    }

    fn took_fans(&mut self, result: Result<Vec<String>, String>) {
        self.engine.set_copying(false);
        self.refresh();
        // Boxes are shown once this has returned, so they do not hold the app.
        match (&self.window, result) {
            (_, Ok(left_out)) => {
                let _ = slint::invoke_from_event_loop(move || say_left_out(&left_out));
            }
            (Some(window), Err(why)) => window.ui.set_offer_problem(why.into()),
            (None, Err(why)) => {
                let _ = slint::invoke_from_event_loop(move || {
                    message(&why, false);
                });
            }
        }
    }
}

fn on_menu(id: &str) {
    match id {
        "pause" => {
            with_app(|app| {
                app.engine.toggle_hold();
                app.refresh();
            });
        }
        "settings" => open_settings(),
        "quit" => editor_window::quit(),
        _ => {
            if let Some(theme) = id.strip_prefix("theme:") {
                with_app(|app| app.choose_theme(theme));
            }
        }
    }
}

fn program_names(programs: &[Program]) -> ModelRc<SharedString> {
    let names: Vec<SharedString> = std::iter::once("Choose a running program".into())
        .chain(programs.iter().map(|p| {
            let title: String = p.title.chars().take(32).collect();
            format!("{} · {title}", p.exe).into()
        }))
        .collect();
    ModelRc::new(VecModel::from(names))
}

/// Runs `f` on the open window and its model, then saves and refreshes.
fn edit_window(f: impl FnOnce(&mut Window) -> Result<(), String>) {
    with_app(|app| {
        let Some(window) = app.window.as_mut() else {
            return;
        };
        let result = f(window);
        window.fill();
        app.saved(result);
    });
}

fn open_settings() {
    let opened = with_app(|app| {
        if let Some(window) = &app.window {
            let _ = window.ui.show();
            return Ok(());
        }
        let ui = SettingsWindow::new().map_err(|e| e.to_string())?;
        ui.set_scheme(app.scheme);
        let programs = programs::with_windows();
        ui.set_programs(program_names(&programs));
        wire(&ui);
        let new_fans = slint::Timer::default();
        new_fans.start(slint::TimerMode::Repeated, OFFER_EVERY, || {
            with_app(|app| app.offer_fans());
        });
        let mut window = Window {
            ui,
            model: app.settings_model(),
            programs,
            picked: Target::Aio,
            gallery: Gallery::default(),
            _new_fans: new_fans,
        };
        window.show(&app.engine.status());
        window.fill();
        let ui = &window.ui;
        ui.window().on_close_requested(|| {
            // Dropped after this callback returns: the window and everything
            // it drew are freed while it is closed.
            let _ = slint::invoke_from_event_loop(|| {
                with_app(|app| app.window = None);
            });
            slint::CloseRequestResponse::HideWindow
        });
        ui.show().map_err(|e| e.to_string())?;
        app.window = Some(window);
        app.offer_fans();
        Ok::<(), String>(())
    });
    if let Some(Err(why)) = opened {
        message(&format!("The settings window would not open: {why}"), false);
    }
}

fn wire(ui: &SettingsWindow) {
    ui.on_edit_theme(|id| {
        // After the callback returns: the editor opens its own window.
        let id = id.to_string();
        let _ = slint::invoke_from_event_loop(move || editor_window::open(Some(id)));
    });
    ui.on_new_theme(|| {
        // After the callback returns: the editor opens its own window.
        let _ = slint::invoke_from_event_loop(editor_window::new_theme);
    });
    ui.on_choose_theme(|id| {
        edit_window(|w| {
            w.ui.set_theme_id(id.clone());
            w.model.set_theme(&w.picked, &id)
        })
    });
    ui.on_set_trigger(|index, action| {
        edit_window(|w| {
            let (trigger, _, _) = TRIGGERS[index as usize];
            w.model.set_trigger(trigger, action_at(action as usize))
        })
    });
    ui.on_set_rule(|index, when, action| {
        edit_window(|w| {
            w.model.set_rule(
                index as usize,
                when_at(when as usize),
                action_at(action as usize),
            )
        })
    });
    ui.on_remove_rule(|index| edit_window(|w| w.model.remove_rule(index as usize)));
    ui.on_add_rule(|| {
        edit_window(|w| {
            let program = w.ui.get_new_program().to_string();
            let when = when_at(w.ui.get_new_when() as usize);
            let action = action_at(w.ui.get_new_action() as usize);
            let result = w.model.add_rule(&program, when, action);
            if result.is_ok() {
                w.ui.set_new_program(SharedString::new());
                w.ui.set_program_index(0);
            }
            result
        })
    });
    ui.on_pick_program(|index| {
        with_app(|app| {
            if let Some(window) = &app.window {
                // Entry 0 is the "Choose a running program" prompt.
                let program = (index as usize)
                    .checked_sub(1)
                    .and_then(|i| window.programs.get(i));
                if let Some(program) = program {
                    window.ui.set_new_program(program.exe.clone().into());
                }
            }
        });
    });
    ui.on_refresh_programs(|| {
        with_app(|app| {
            if let Some(window) = &mut app.window {
                window.programs = programs::with_windows();
                window.ui.set_programs(program_names(&window.programs));
                window.ui.set_program_index(0);
            }
        });
    });
    ui.on_browse_program(|| {
        // The dialog runs its own message loop: no borrow is held across it.
        let picked = rfd::FileDialog::new()
            .set_title("Choose a program for the App Rule")
            .add_filter("Programs", &["exe"])
            .pick_file();
        if let Some(path) = picked {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            with_app(|app| {
                if let Some(window) = &app.window {
                    window.ui.set_new_program(name.into());
                    window.ui.set_program_index(0);
                }
            });
        }
    });
    ui.on_set_brightness(|v| {
        edit_window(|w| w.model.set_brightness(&w.picked, v.clamp(0, 100) as u8))
    });
    ui.on_set_rotation(|v| edit_window(|w| w.model.set_rotation(&w.picked, v)));
    ui.on_pick_lcd(|index| {
        with_app(|app| {
            let status = app.engine.status();
            if let Some(window) = &mut app.window {
                window.picked = target_at(&status, index as usize);
                window.show(&status);
                window.fill();
            }
        });
    });
    ui.on_identify(|| {
        with_app(|app| app.engine.identify());
    });
    ui.on_take_fans(|| {
        with_app(App::take_fans);
    });
    ui.on_set_hide_camera_hole(|hide| edit_window(|w| w.model.set_hide_camera_hole(hide)));
    ui.on_set_fps(|v| edit_window(|w| w.model.set_fps(v.max(1) as u32)));
    ui.on_set_debounce(|v| edit_window(|w| w.model.set_debounce_ms(v.max(0) as u64)));
    ui.on_set_cache(|v| edit_window(|w| w.model.set_cache_limit_mb(v.max(0) as u64)));
    ui.on_open_settings_folder(|| {
        with_app(|app| {
            if let Some(dir) = app.settings_path.parent() {
                let _ = std::fs::create_dir_all(dir);
                let windows = aioscreen_player::sysdirs::system32().join("..");
                let _ = std::process::Command::new(windows.join("explorer.exe"))
                    .arg(dir)
                    .spawn();
            }
        });
    });
}

/// With `--test-ui`: a hidden window titled [`TEST_HOOK_TITLE`] that opens
/// the tray menu when sent [`WM_SHOW_TRAY_MENU`] (and the settings window on
/// [`WM_OPEN_SETTINGS`]), so `ui.ps1` can drive the real menu without
/// clicking the taskbar (which belongs to Explorer).
fn test_hook() -> Result<(), String> {
    unsafe extern "system" fn proc(
        hwnd: windows_sys::Win32::Foundation::HWND,
        msg: u32,
        w: usize,
        l: isize,
    ) -> isize {
        if msg == WM_SHOW_TRAY_MENU {
            let _ = slint::invoke_from_event_loop(|| {
                // Take a handle out of the app first: the menu runs a modal
                // loop that dispatches other callbacks.
                refresh_tray();
                let tray = with_app(|app| app.tray.clone());
                if let Some(tray) = tray {
                    tray.show_menu();
                }
            });
            return 0;
        }
        if msg == WM_OPEN_SETTINGS {
            let _ = slint::invoke_from_event_loop(open_settings);
            return 0;
        }
        if msg == WM_OPEN_EDITOR {
            let _ = slint::invoke_from_event_loop(|| editor_window::open(None));
            return 0;
        }
        // SAFETY: the default handling for every other message.
        unsafe { wm::DefWindowProcW(hwnd, msg, w, l) }
    }
    let class: Vec<u16> = "AIOScreenLite.TestHook"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let title: Vec<u16> = TEST_HOOK_TITLE.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the class and title are NUL-terminated and outlive the calls;
    // the window lives as long as the process.
    unsafe {
        let wc = wm::WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        wm::RegisterClassW(&wc);
        let hwnd = wm::CreateWindowExW(
            wm::WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            wm::WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("cannot create the test hook window".into());
        }
    }
    Ok(())
}
