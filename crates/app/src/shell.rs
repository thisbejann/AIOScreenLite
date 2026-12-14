//! The tray icon, its menu, and the settings window, all on the main thread
//! inside Slint's event loop. The player runs on its own thread
//! ([`Engine`]); this side only sends it commands and shows its status.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use std::sync::Mutex;

use aioscreen_lcd::{null, Lcd, SerialTransport};
use aioscreen_player::{
    default_cache_root, PlaybackState, PreviewPhase, Settings, ThemeWatch, VideoOptions,
};
use aioscreen_theme::Library;
use aioscreenlite::canvas::{Canvas, CanvasEnv, Frame};
use aioscreenlite::editor::{DiskChange, ItemBox, Session};
use aioscreenlite::engine::{Command, Engine, Options, Status, ThemeEntry};
use aioscreenlite::model::{action_at, action_index, when_at, when_index, SettingsModel, TRIGGERS};
use aioscreenlite::programs::{self, Program};
use aioscreenlite::ui::{
    EditorBox, EditorLayer, EditorWindow, RuleRow, SettingsWindow, ThemeCard, TriggerRow,
};
use aioscreenlite::vendor;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use crate::Args;

/// The title of the hidden window `ui.ps1` posts to (with `--test-ui`).
const TEST_HOOK_TITLE: &str = "AIOScreenLite test hook";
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

/// The Theme Editor while its window is open: dropped with it, which ends
/// the canvas thread and the folder watch.
struct Editor {
    ui: EditorWindow,
    session: Session,
    canvas: Canvas,
    /// The Items' boxes in the newest frame the canvas drew.
    boxes: Vec<ItemBox>,
    /// What the last action did, shown in the toolbar until the next edit.
    note: String,
    problem: String,
    /// Kept alive: a change in the Themes folder tells the editor to look at
    /// its file.
    _watch: Option<ThemeWatch>,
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
fn run_in_app(job: fn(&mut App)) {
    let busy = APP.with(|app| app.try_borrow().map_or(true, |app| app.is_some()))
        && with_app(job).is_none();
    if busy {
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
        None => Library::default_location()
            .filter(|lib| lib.root().is_dir())
            .ok_or("The Vendor App's Themes were not found (%APPDATA%\\LOVINGCOOL_MONITOR_INTERNAL). Install LOVINGCOOL MONITOR and save a Theme in it first.")?,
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
    };
    let changed = || {
        let _ = slint::invoke_from_event_loop(refresh_tray);
    };
    let engine = if args.dry_run {
        Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, changed)
    } else {
        let port = args.port.clone();
        Engine::start(
            move || Lcd::connect(SerialTransport::open(port.as_deref())?),
            options,
            changed,
        )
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
/// then offers once to turn its autostart off.
fn check_vendor(settings_path: &Path) -> Result<(), String> {
    let running = vendor::vendor_processes(&vendor::processes());
    if !running.is_empty() {
        let close = message(
            "LOVINGCOOL MONITOR is running and holds the LCD, so AIOScreenLite cannot start.\n\n\
             Close LOVINGCOOL MONITOR and start AIOScreenLite?",
            true,
        );
        if !close {
            return Err("AIOScreenLite did not start: LOVINGCOOL MONITOR holds the LCD.".into());
        }
        vendor::close(&running)?;
    }
    let dir = settings_path.parent().unwrap_or(Path::new("."));
    let marker = vendor::asked_marker(dir);
    if vendor::offer_autostart_off(vendor::autostart(), marker.exists()) {
        let off = message(
            "LOVINGCOOL MONITOR starts when you sign in, and would take the LCD back.\n\n\
             Turn its autostart off? You will not be asked again; the install script's \
             -RestoreVendorAutostart switch turns it back on.",
            true,
        );
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(&marker, if off { "disabled\n" } else { "kept\n" });
        if off {
            if let Err(why) = vendor::disable_autostart() {
                message(&why, false);
            }
        }
    }
    Ok(())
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

fn state_label(state: Option<PlaybackState>) -> &'static str {
    match state {
        None => "Starting",
        Some(PlaybackState::Playing) => "Playing",
        Some(PlaybackState::Paused) => "Paused",
        Some(PlaybackState::Stopped) => "Stopped",
        Some(PlaybackState::LcdOff) => "LCD Off",
    }
}

/// One line on what the player does and why, for the menu and the window.
fn status_line(status: &Status) -> String {
    if let Some(note) = &status.note {
        return note.clone();
    }
    let state = state_label(status.state);
    let cause = status.reason.split(" -> ").next().unwrap_or("");
    if status.held && status.reason.starts_with("tray") {
        format!("{state} from the tray")
    } else if status.state.is_none() || cause.is_empty() || cause == "no Trigger fired" {
        state.to_owned()
    } else {
        format!("{state}: {cause}")
    }
}

impl App {
    /// Brings the tray (and an open window) up to date with the player.
    fn refresh(&mut self) {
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
        if let Some(window) = &self.window {
            window.ui.set_status(line.into());
            window.ui.set_theme_id(status.theme_id.clone().into());
            if status.themes != self.shown.themes {
                window.ui.set_themes(theme_cards(&status.themes));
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
        }
    }

    /// Edits the settings through the open window's model, or a fresh one
    /// when the window is closed (the tray's Theme menu).
    fn edit(&mut self, f: impl FnOnce(&mut SettingsModel) -> Result<(), String>) {
        let result = match &mut self.window {
            Some(window) => f(&mut window.model),
            None => f(&mut SettingsModel::load(&self.settings_path)),
        };
        self.saved(result);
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
        "quit" => {
            let _ = slint::quit_event_loop();
        }
        _ => {
            if let Some(theme) = id.strip_prefix("theme:") {
                let theme = theme.to_owned();
                with_app(|app| {
                    app.edit(|m| m.set_theme(&theme));
                    if let Some(window) = &app.window {
                        window.ui.set_theme_id(theme.into());
                    }
                });
            }
        }
    }
}

fn theme_cards(themes: &[ThemeEntry]) -> ModelRc<ThemeCard> {
    let cards: Vec<ThemeCard> = themes
        .iter()
        .map(|t| {
            let preview = t.preview.as_deref().and_then(preview_image);
            ThemeCard {
                id: t.id.clone().into(),
                label: t.label.clone().into(),
                has_preview: preview.is_some(),
                preview: preview.unwrap_or_default(),
                video: t.video,
                editable: t.editable,
                cjk: t.label.chars().any(|c| {
                    ('\u{2E80}'..='\u{9FFF}').contains(&c) || ('\u{F900}'..='\u{FAFF}').contains(&c)
                }),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(cards))
}

/// A small copy of the Vendor App's preview picture: 400 px wide is sharp in
/// a 240 px tile at 150 % scaling and costs about 170 KB a Theme.
fn preview_image(path: &Path) -> Option<slint::Image> {
    let picture = image::open(path).ok()?.thumbnail(400, 180).to_rgb8();
    let buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
        picture.as_raw(),
        picture.width(),
        picture.height(),
    );
    Some(slint::Image::from_rgb8(buffer))
}

fn trigger_rows(model: &SettingsModel) -> Vec<TriggerRow> {
    TRIGGERS
        .iter()
        .map(|(trigger, label, detail)| TriggerRow {
            label: (*label).into(),
            detail: (*detail).into(),
            action: action_index(model.trigger(*trigger)) as i32,
        })
        .collect()
}

fn rule_rows(model: &SettingsModel) -> Vec<RuleRow> {
    model
        .settings()
        .app_rules
        .iter()
        .map(|rule| RuleRow {
            program: rule.program.clone().into(),
            when: when_index(rule.when) as i32,
            action: action_index(rule.action) as i32,
        })
        .collect()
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

/// Updates the rows that changed in place, so the controls in the other rows
/// (and the one the user is working, with its keyboard focus) stay as they
/// are; a different row count replaces the model.
fn sync<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    replace: impl FnOnce(ModelRc<T>),
) {
    if current.row_count() != rows.len() {
        replace(ModelRc::new(VecModel::from(rows)));
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if current.row_data(i).as_ref() != Some(&row) {
            current.set_row_data(i, row);
        }
    }
}

/// Puts every value of the model into the window.
fn fill(ui: &SettingsWindow, model: &SettingsModel) {
    let s = model.settings();
    sync(ui.get_triggers(), trigger_rows(model), |m| {
        ui.set_triggers(m)
    });
    sync(ui.get_rules(), rule_rows(model), |m| ui.set_rules(m));
    ui.set_brightness(i32::from(s.brightness));
    ui.set_hide_camera_hole(s.hide_camera_hole);
    ui.set_fps(s.fps as i32);
    ui.set_debounce_ms(s.debounce_ms.min(10_000) as i32);
    ui.set_cache_mb(s.cache_limit_mb.min(65_536) as i32);
    ui.set_settings_path(model.path().display().to_string().into());
    ui.set_problem(
        model
            .problem()
            .map(|why| format!("The settings file has a mistake, so the defaults are shown: {why}"))
            .unwrap_or_default()
            .into(),
    );
}

/// Runs `f` on the open window and its model, then saves and refreshes.
fn edit_window(f: impl FnOnce(&mut Window) -> Result<(), String>) {
    with_app(|app| {
        let Some(window) = app.window.as_mut() else {
            return;
        };
        let result = f(window);
        fill(&window.ui, &window.model);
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
        let model = SettingsModel::load(&app.settings_path);
        fill(&ui, &model);
        let status = app.engine.status();
        ui.set_themes(theme_cards(&status.themes));
        ui.set_theme_id(status.theme_id.clone().into());
        ui.set_status(status_line(&status).into());
        let programs = programs::with_windows();
        ui.set_programs(program_names(&programs));
        wire(&ui);
        ui.window().on_close_requested(|| {
            // Dropped after this callback returns: the window and everything
            // it drew are freed while it is closed.
            let _ = slint::invoke_from_event_loop(|| {
                with_app(|app| app.window = None);
            });
            slint::CloseRequestResponse::HideWindow
        });
        ui.show().map_err(|e| e.to_string())?;
        app.window = Some(Window {
            ui,
            model,
            programs,
        });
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
        let _ = slint::invoke_from_event_loop(move || open_editor(Some(id)));
    });
    ui.on_choose_theme(|id| {
        edit_window(|w| {
            w.ui.set_theme_id(id.clone());
            w.model.set_theme(&id)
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
    ui.on_set_brightness(|v| edit_window(|w| w.model.set_brightness(v.clamp(0, 100) as u8)));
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
            let _ = slint::invoke_from_event_loop(|| open_editor(None));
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

// ---- The Theme Editor ----------------------------------------------------

/// The newest frame the canvas thread drew and the app has not shown yet.
/// A slot, not a queue: a frame that arrives while the app is busy is
/// replaced by the next one.
static FRAME: Mutex<Option<Frame>> = Mutex::new(None);

fn on_frame(frame: Frame) {
    *FRAME.lock().unwrap() = Some(frame);
    let _ = slint::invoke_from_event_loop(|| run_in_app(App::show_frame));
}

fn box_rows(boxes: &[ItemBox], selected: Option<&str>) -> Vec<EditorBox> {
    boxes
        .iter()
        .map(|b| EditorBox {
            id: b.id.clone().into(),
            label: b.label.clone().into(),
            x: b.left as f32,
            y: b.top as f32,
            w: b.width as f32,
            h: b.height as f32,
            selected: selected == Some(b.id.as_str()),
            placeholder: b.placeholder,
        })
        .collect()
}

impl Editor {
    /// Puts the session's state into the window.
    fn sync(&self, status: &Status) {
        let ui = &self.ui;
        let session = &self.session;
        let theme = session.theme();
        ui.set_theme_label(theme.label.clone().into());
        ui.set_dirty(session.dirty());
        ui.set_can_undo(session.can_undo());
        ui.set_can_redo(session.can_redo());
        ui.set_disk_changed(session.conflict());
        ui.set_problem(self.problem.clone().into());
        ui.set_status(self.status_line(status).into());
        let selected = session.selected();
        let layers: Vec<EditorLayer> = session
            .layers()
            .into_iter()
            .map(|l| EditorLayer {
                selected: selected == Some(l.id.as_str()),
                id: l.id.into(),
                label: l.label.into(),
                placeholder: l.placeholder,
            })
            .collect();
        sync(ui.get_layers(), layers, |m| ui.set_layers(m));
        sync(ui.get_boxes(), box_rows(&self.boxes, selected), |m| {
            ui.set_boxes(m)
        });
    }

    fn status_line(&self, status: &Status) -> String {
        if let Some(preview) = &status.preview {
            if matches!(
                preview.phase,
                PreviewPhase::Building(_) | PreviewPhase::Failed(_)
            ) {
                return format!("LCD: {}", preview.describe());
            }
        }
        if !self.note.is_empty() {
            self.note.clone()
        } else if self.session.dirty() {
            "Unsaved changes".into()
        } else {
            String::new()
        }
    }
}

impl App {
    /// Shows the canvas thread's newest frame.
    fn show_frame(&mut self) {
        let Some(frame) = FRAME.lock().unwrap().take() else {
            return;
        };
        if let Some(editor) = &mut self.editor {
            editor.ui.set_canvas(slint::Image::from_rgb8(frame.pixels));
            editor.boxes = frame.boxes;
            editor.sync(&self.shown);
        }
    }

    /// The document changed: the LCD and the canvas draw it, and the window
    /// shows what is now selected, saved and undoable.
    fn editor_changed(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.note.clear();
        editor.problem.clear();
        let theme = editor.session.theme().clone();
        self.engine.preview(theme.clone());
        editor.canvas.draw(theme);
        editor.sync(&self.shown);
    }

    /// Runs an edit on the open session; `f` says whether the document
    /// changed.
    fn editor_edit(&mut self, f: impl FnOnce(&mut Session, &[ItemBox]) -> bool) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if f(&mut editor.session, &editor.boxes) {
            self.editor_changed();
        } else {
            editor.sync(&self.shown);
        }
    }

    /// Saves the document and the picture of it the Theme picker shows.
    /// False when it did not save.
    fn editor_save(&mut self) -> bool {
        let Some(editor) = &mut self.editor else {
            return false;
        };
        // Nothing to save: a Vendor Theme must not grow a copy nobody edited.
        if !editor.session.dirty() {
            return true;
        }
        let picture = editor.canvas.picture(editor.session.theme().clone());
        let jpeg = picture.unwrap_or_default();
        let result = editor.session.save(self.library.root(), &jpeg);
        let saved = result.is_ok();
        match result {
            Ok(done) => {
                editor.problem.clear();
                editor.note = if done.copied {
                    format!("Saved as \"{}\"", done.label)
                } else {
                    "Saved".into()
                };
            }
            Err(why) => editor.problem = format!("Not saved: {why}"),
        }
        if saved {
            // The copy's name and id are new; the LCD shows the same picture.
            self.engine.preview(editor.session.theme().clone());
        }
        editor.sync(&self.shown);
        saved
    }

    fn editor_disk_changed(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match editor.session.disk_changed() {
            DiskChange::None => {}
            DiskChange::Reloaded => {
                self.editor_changed();
                if let Some(editor) = &mut self.editor {
                    editor.note = "Reloaded: the file changed on disk".into();
                    editor.sync(&self.shown);
                }
            }
            DiskChange::Conflict => editor.sync(&self.shown),
        }
    }

    /// Ends the Edit Preview and drops the editor with its window.
    fn close_editor(&mut self) {
        if let Some(editor) = self.editor.take() {
            let _ = editor.ui.hide();
            self.engine.end_preview();
        }
    }

    fn open_editor(&mut self, theme_id: Option<&str>) -> Result<(), String> {
        if let Some(editor) = &self.editor {
            let _ = editor.ui.show();
            return Ok(());
        }
        let status = self.engine.status();
        let device = status
            .device
            .clone()
            .ok_or("The LCD has not answered yet; try again in a moment.")?;
        let id = theme_id.unwrap_or(&status.theme_id);
        let path = self.library.theme_file(id).map_err(|e| e.to_string())?;
        let session = Session::open(&path).map_err(|e| e.to_string())?;
        let settings = SettingsModel::load(&self.settings_path);
        let env = CanvasEnv {
            library: self.library.clone(),
            readings: self.engine.readings(),
            device,
            video: VideoOptions {
                ffmpeg: self.ffmpeg.clone(),
                cache_root: self.cache_root.clone(),
                cache_limit_bytes: settings.settings().cache_limit_bytes(),
                fps: settings.settings().fps,
            },
        };
        let canvas = Canvas::start(env, on_frame);
        let ui = EditorWindow::new().map_err(|e| e.to_string())?;
        ui.set_scheme(self.scheme);
        let (width, height) = (session.theme().width, session.theme().height);
        ui.set_canvas_w(width as f32);
        ui.set_canvas_h(height as f32);
        wire_editor(&ui);
        let watch = ThemeWatch::start(&self.library, || {
            let _ = slint::invoke_from_event_loop(|| run_in_app(App::editor_disk_changed));
        })
        .ok();
        let theme = session.theme().clone();
        ui.show().map_err(|e| e.to_string())?;
        self.editor = Some(Editor {
            ui,
            session,
            canvas,
            boxes: Vec::new(),
            note: String::new(),
            problem: String::new(),
            _watch: watch,
        });
        self.engine.preview(theme.clone());
        if let Some(editor) = &self.editor {
            editor.canvas.draw(theme);
            editor.sync(&self.shown);
        }
        Ok(())
    }
}

fn open_editor(theme_id: Option<String>) {
    let opened = with_app(|app| app.open_editor(theme_id.as_deref()));
    if let Some(Err(why)) = opened {
        message(&format!("The Theme Editor would not open: {why}"), false);
    }
}

/// Closes the editor once the callback that asked has returned: its window
/// is freed while it is closed.
fn close_editor_later() {
    let _ = slint::invoke_from_event_loop(|| {
        with_app(App::close_editor);
    });
}

fn wire_editor(ui: &EditorWindow) {
    ui.on_save(|| {
        with_app(App::editor_save);
    });
    ui.on_cancel(|| {
        with_app(|app| {
            if let Some(editor) = &mut app.editor {
                if let Err(why) = editor.session.cancel() {
                    editor.problem = format!("Cannot read the Theme again: {why}");
                }
            }
            app.editor_changed();
        });
    });
    ui.on_undo(|| {
        with_app(|app| app.editor_edit(|s, _| s.undo()));
    });
    ui.on_redo(|| {
        with_app(|app| app.editor_edit(|s, _| s.redo()));
    });
    ui.on_select_layer(|id| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                s.select(Some(id.to_string()));
                false
            })
        });
    });
    ui.on_canvas_press(|x, y| {
        with_app(|app| {
            app.editor_edit(|s, boxes| {
                s.press(boxes, f64::from(x), f64::from(y));
                false
            })
        });
    });
    ui.on_canvas_drag(|x, y| {
        with_app(|app| app.editor_edit(|s, _| s.drag_to(f64::from(x), f64::from(y))));
    });
    ui.on_canvas_release(|| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                s.release();
                false
            })
        });
    });
    ui.on_nudge(|dx, dy| {
        with_app(|app| app.editor_edit(|s, _| s.nudge(dx, dy)));
    });
    ui.on_reload(|| {
        with_app(|app| {
            if let Some(editor) = &mut app.editor {
                if let Err(why) = editor.session.reload() {
                    editor.problem = format!("Cannot read the Theme again: {why}");
                }
            }
            app.editor_changed();
        });
    });
    ui.on_keep_mine(|| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                s.keep_mine();
                false
            })
        });
    });
    ui.on_prompt_save(|| {
        let saved = with_app(App::editor_save).unwrap_or(false);
        if saved {
            close_editor_later();
        } else {
            with_app(|app| {
                if let Some(editor) = &app.editor {
                    editor.ui.set_prompt(false);
                }
            });
        }
    });
    ui.on_prompt_discard(close_editor_later);
    ui.window().on_close_requested(|| {
        let dirty = with_app(|app| {
            let dirty = app.editor.as_ref().is_some_and(|e| e.session.dirty());
            if dirty {
                if let Some(editor) = &app.editor {
                    editor.ui.set_prompt(true);
                }
            }
            dirty
        })
        .unwrap_or(false);
        if dirty {
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        close_editor_later();
        slint::CloseRequestResponse::HideWindow
    });
}
