mod frame;
mod interrupt;
mod theme_cmd;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use aioscreen_lcd::{lcd_ports, null, DeviceInfo, Lcd, LcdKind, SerialTransport, Transport};
use aioscreen_player::diag::{self, DEFAULT_PIPE};
use aioscreen_player::import::{self, VendorFolders};
use aioscreen_player::{
    default_cache_root, DiagHub, FontBook, FrameTap, LiveSensors, NoSignals, Player, Preparing,
    PreviewHost, Reconnect, Rotation, Scene, Settings, SettingsFile, SystemClock, ThemeWatch,
    VideoOptions, MAX_FPS,
};
use aioscreen_theme::Library;
use theme_cmd::ThemeCommand;

const USAGE: &str = "\
Usage: aioscreen <command> [--port COMn]

Commands:
  show <image> [--rotate DEGREES] [--once]
                        Show a PNG or JPEG on the LCD, scaled to fill it.
                        Keeps the picture up until Ctrl+C, or sends it once
                        with --once. --rotate turns it clockwise by any whole
                        number of degrees; what turns out of view is cut off.
  brightness <0-100>    Set the backlight level.
  off                   End Live Mode and turn the LCD off.
  on [--brightness N]   Turn the LCD back on (default level 100).
  info                  Print what the LCD reports about itself.
  lcds                  List every connected LCD: port, kind, size, uid, model.
  themes                List the library's Themes that fit the LCD. A square
                        Theme fits every square LCD, scaled.
  import [--fans] [--from-vendor DIR] [--from-jld DIR] [--library DIR]
         [--settings FILE]
                        Copy the Themes and media of the Vendor App and Jungle
                        Leopard Display (JLD) into our library, which is
                        `library` beside the settings file. The vendor folders
                        are only read, and a second run copies only what is new.
                        --fans also gives each fan LCD JLD knows a [[lcd]] table
                        with its Theme, rotation and brightness, unless it has
                        one. AIOScreenLite then drives those fans, so close JLD.
                        --from-vendor and --from-jld name other vendor folders.
  play <theme> [--rotate DEGREES] [--seconds N] [--tap DIR] [--tap-keep N]
               [--diag] [--library DIR] [--fps N] [--ffmpeg PATH] [--cache DIR] [--cache-limit-mb N]
               [--settings FILE] [--no-signals] [--test-signals]
               [--preview-file FILE]
                        Play a Theme (name or id), with its clock widgets,
                        until Ctrl+C, or for N seconds and then LCD Off. Ends
                        by printing the fps it reached and what limited it.
                        --rotate turns the picture as for show.
                        --tap writes every frame sent to DIR (Frame Tap),
                        --diag serves the player's state to `aioscreen diag`,
                        --library reads Themes from DIR, not our library.
                        A video Theme plays from a Frame Cache built once with
                        ffmpeg (--ffmpeg, else PATH, else the Vendor App's copy)
                        at --fps (default: the settings' fps, 30), kept in --cache
                        (default %LOCALAPPDATA%\\AIOScreenLite\\cache) up to
                        --cache-limit-mb (default: the settings', 2048), oldest-used
                        evicted.
                        The player follows the PC (another app focused,
                        maximized, fullscreen or playing audio, display
                        asleep, App Rules) as --settings says (default
                        %APPDATA%\\AIOScreenLite\\settings.toml, applied live
                        when saved); --no-signals ignores the PC.
                        --test-signals lets `testwin --post-display` fake a
                        display sleeping, for verification.
                        --preview-file plays the Theme document in FILE as an
                        Edit Preview while the file exists, and again each time
                        it is saved (Triggers and App Rules are ignored, except
                        display asleep); deleting FILE ends it. `aioscreen diag`
                        shows the preview line.
  theme show <theme> [--library DIR]
                        List a Theme's Items: id, type, what it shows, canvas
                        position and scale. Needs no LCD.
  theme move <theme> <item> <x> <y> [--library DIR]
                        Move an Item (its id, or the end of it, such as st02)
                        to canvas position x,y. A Vendor Theme is copied to an
                        Edited Copy first; the original is never written.
  theme set <theme> <item> <property>=<value>... [--library DIR]
                        Change an Item: source, text, format, decimals (0-3),
                        hideunit, font, size, color (#rrggbb[aa] or r,g,b[,a]),
                        bold, align (left|center|right), shadow (none or
                        <dx>,<dy>,<colour>) and scale. A source must be one the
                        player reads (docs/sensors.md).
  theme add <theme> reading <source> [<x> <y>] [--library DIR]
  theme add <theme> text <text> [<x> <y>] [--library DIR]
                        Add a reading or a fixed text Item at x,y (default:
                        the canvas centre), styled as the Vendor App adds one.
  theme remove <theme> <item> [--library DIR]
                        Delete one Item.
  diag                  Print the running player's state: Playback State,
                        frames, fps, widget texts, CPU and memory.

Both --tap and --diag cost nothing when left off. --diag-pipe NAME picks the
pipe (implies --diag); `diag --pipe NAME` reads it.

Without --port, the AIO LCD is found by its USB ID; a fan LCD is used only when
--port names it. --dry-run talks to a made-up AIO LCD instead of the real one,
and --dry-run=fan to a made-up fan LCD, for checking a Theme or measuring the
player.";

/// The Vendor App resends Live Mode every 1.5 s; stay under that.
const REFRESH: Duration = Duration::from_secs(1);

enum Action {
    Show {
        image: PathBuf,
        rotation: Rotation,
        once: bool,
    },
    /// `brightness <level>` and `on`, which both set the backlight level.
    Backlight(u8),
    /// `region <name>`: the display region (mask), such as `lm_v1`.
    Region(String),
    Off,
    Info,
    Lcds,
    Themes,
    /// Copy the vendor apps' Themes; with `fans`, give JLD's fans tables.
    Import {
        fans: bool,
    },
    Play {
        theme: String,
        seconds: Option<u64>,
        rotation: Rotation,
    },
    Diag,
    /// `theme show|move|set|add|remove`: edits a Theme file, so it never talks to the LCD.
    Theme(ThemeCommand),
}

#[derive(Default)]
struct PlayOptions {
    tap: Option<PathBuf>,
    tap_keep: Option<usize>,
    diag_pipe: Option<String>,
    library: Option<PathBuf>,
    fps: Option<u32>,
    ffmpeg: Option<PathBuf>,
    cache: Option<PathBuf>,
    cache_limit_mb: Option<u64>,
    settings: Option<PathBuf>,
    no_signals: bool,
    test_signals: bool,
    preview_file: Option<PathBuf>,
    from_vendor: Option<PathBuf>,
    from_jld: Option<PathBuf>,
}

struct Args {
    action: Action,
    port: Option<String>,
    /// The made-up LCD to use instead of a real one.
    dry_run: Option<LcdKind>,
    options: PlayOptions,
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1).collect()) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("aioscreen: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    if matches!(args.action, Action::Diag) {
        let pipe = args.options.diag_pipe.as_deref().unwrap_or(DEFAULT_PIPE);
        let report = diag::read(pipe).map_err(|e| {
            format!("no player answers on pipe {pipe} (start one with --diag): {e}")
        })?;
        print!("{report}");
        return Ok(());
    }
    if let Action::Theme(command) = args.action {
        let library = library(args.options.library.as_ref())?;
        return theme_cmd::run(command, &library);
    }
    if let Action::Import { fans } = args.action {
        return import_vendor(fans, args.options);
    }
    if matches!(args.action, Action::Lcds) {
        return list_lcds(args.dry_run.is_some());
    }
    let options = args.options;
    if let Some(kind) = args.dry_run {
        let (lcd, sent) = null::connect_kind(kind).map_err(|e| e.to_string())?;
        let reconnect: Reconnect<_> =
            Box::new(move || null::connect_kind(kind).map(|(lcd, _)| lcd));
        let result = act(lcd, args.action, &options, Some(reconnect));
        eprintln!(
            "dry run: {} bytes would have been written",
            sent.load(std::sync::atomic::Ordering::Relaxed)
        );
        return result;
    }
    let port = args.port.clone();
    let transport = SerialTransport::open(args.port.as_deref()).map_err(|e| e.to_string())?;
    let lcd = Lcd::connect(transport).map_err(|e| e.to_string())?;
    // After an unplug the same port comes back: find it again by USB ID.
    let reconnect: Reconnect<SerialTransport> =
        Box::new(move || Lcd::connect(SerialTransport::open(port.as_deref())?));
    act(lcd, args.action, &options, Some(reconnect))
}

/// Prints a line for every connected LCD. One that cannot be asked, such as
/// one another program holds, is listed with the reason.
fn list_lcds(dry_run: bool) -> Result<(), String> {
    type Asked = Result<DeviceInfo, aioscreen_lcd::LcdError>;
    let found: Vec<(String, LcdKind, Asked)> = if dry_run {
        [("DRY1", LcdKind::Aio), ("DRY2", LcdKind::Fan)]
            .map(|(name, kind)| {
                let info = null::connect_kind(kind).map(|(lcd, _)| lcd.info().clone());
                (name.to_owned(), kind, info)
            })
            .into()
    } else {
        lcd_ports()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|port| {
                let info = SerialTransport::open(Some(&port.name))
                    .and_then(Lcd::connect)
                    .map(|lcd| lcd.info().clone());
                (port.name, port.kind, info)
            })
            .collect()
    };
    if found.is_empty() {
        return Err("no LCD is connected".into());
    }
    println!(
        "{:<7} {:<5} {:<10} {:<33} MODEL",
        "PORT", "KIND", "SIZE", "UID"
    );
    for (port, kind, info) in found {
        let kind = kind.name();
        match info {
            Ok(info) => {
                let (w, h) = info.content_size();
                let size = format!("{w}x{h}");
                println!(
                    "{port:<7} {kind:<5} {size:<10} {:<33} {}",
                    info.uid, info.model
                );
            }
            Err(why) => println!("{port:<7} {kind:<5} {why}"),
        }
    }
    Ok(())
}

fn act<T: Transport + 'static>(
    mut lcd: Lcd<T>,
    action: Action,
    options: &PlayOptions,
    reconnect: Option<Reconnect<T>>,
) -> Result<(), String> {
    let lcd_err = |e: aioscreen_lcd::LcdError| e.to_string();
    match action {
        Action::Info => {
            let info = lcd.info();
            let (fw, fh) = info.frame_size();
            println!("model:    {}", info.model);
            println!("uid:      {}", info.uid);
            println!("firmware: {}", info.version);
            println!(
                "panel:    {}x{} mounted at {} degrees",
                info.width, info.height, info.angle
            );
            println!(
                "frames:   {fw}x{fh} JPEG, at most {} KB",
                info.max_frame_bytes() / 1024
            );
        }
        Action::Backlight(level) => lcd.set_backlight(level).map_err(lcd_err)?,
        Action::Region(region) => lcd.set_region(&region).map_err(lcd_err)?,
        Action::Off => lcd.lcd_off().map_err(lcd_err)?,
        Action::Themes => {
            let (w, h) = lcd.info().content_size();
            let themes = library(options.library.as_ref())?
                .themes_for(w, h)
                .map_err(|e| e.to_string())?;
            println!("Themes for {w}x{h}:");
            for theme in themes {
                let kind = match theme.background.media.as_ref().map(|m| m.kind) {
                    Some(aioscreen_theme::MediaKind::Video) => "video",
                    Some(aioscreen_theme::MediaKind::Animation) => "gif",
                    Some(aioscreen_theme::MediaKind::Image) => "image",
                    None => "none",
                };
                let scaled = if (theme.width, theme.height) == (w, h) {
                    String::new()
                } else {
                    format!(", scaled from {}x{}", theme.width, theme.height)
                };
                println!(
                    "  {:<28} {kind:<6} {} widgets  ({}{scaled})",
                    theme.label,
                    theme.widgets.len(),
                    theme.id
                );
            }
        }
        Action::Play {
            theme,
            seconds,
            rotation,
        } => play(lcd, &theme, seconds, rotation, options, reconnect)?,
        Action::Diag | Action::Lcds | Action::Theme(_) | Action::Import { .. } => {
            unreachable!("handled before connecting")
        }
        Action::Show {
            image,
            rotation,
            once,
        } => {
            let info = lcd.info();
            // The saved settings' brightness and layout, as the player
            // would show them.
            let saved = Settings::default_path()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|text| Settings::parse(&text).ok())
                .unwrap_or_default();
            let jpeg =
                frame::jpeg_frame(&image, info, saved.screen(info), rotation, saved.brightness)?;
            let (w, h) = info.frame_size();
            println!("sending {w}x{h} JPEG, {} KB", jpeg.len().div_ceil(1024));
            lcd.send_frame(&jpeg).map_err(lcd_err)?;
            if !once {
                println!("showing; press Ctrl+C to stop");
                loop {
                    std::thread::sleep(REFRESH);
                    lcd.keep_alive().map_err(lcd_err)?;
                    lcd.send_frame(&jpeg).map_err(lcd_err)?;
                }
            }
        }
    }
    Ok(())
}

fn library(custom: Option<&PathBuf>) -> Result<Library, String> {
    if let Some(dir) = custom {
        return Ok(Library::new(dir.clone()));
    }
    import::default_library()
        .filter(|lib| lib.root().is_dir())
        .ok_or("there is no Theme library yet: run `aioscreen import` first".to_owned())
}

fn import_vendor(fans: bool, options: PlayOptions) -> Result<(), String> {
    let settings = options
        .settings
        .or_else(Settings::default_path)
        .ok_or("%APPDATA% is not set; pass --settings FILE")?;
    let library = match options.library {
        Some(dir) => Library::new(dir),
        None => import::library_beside(&settings),
    };
    let installed = VendorFolders::installed();
    let folder = |named: Option<PathBuf>, default: Option<&PathBuf>, flag: &str| {
        named
            .or_else(|| default.cloned())
            .ok_or_else(|| format!("%APPDATA% is not set; pass {flag} DIR"))
    };
    let folders = VendorFolders {
        vendor_app: folder(
            options.from_vendor,
            installed.as_ref().map(|f| &f.vendor_app),
            "--from-vendor",
        )?,
        jld: folder(
            options.from_jld,
            installed.as_ref().map(|f| &f.jld),
            "--from-jld",
        )?,
    };
    let fans = fans.then_some(settings.as_path());
    import::run(&folders, &library, fans, &mut |line| println!("{line}")).map(drop)
}

fn play<T: Transport + 'static>(
    lcd: Lcd<T>,
    name: &str,
    seconds: Option<u64>,
    rotation: Rotation,
    options: &PlayOptions,
    reconnect: Option<Reconnect<T>>,
) -> Result<(), String> {
    let err = |e: aioscreen_player::PlayerError| e.to_string();
    let library = library(options.library.as_ref())?;
    // Watched before the Theme is read, so no save is missed; the player's
    // wake is filled in once it exists.
    let wake: Arc<OnceLock<Wake>> = Arc::new(OnceLock::new());
    let woken = Arc::clone(&wake);
    let watch = match ThemeWatch::start(&library, move || {
        if let Some(wake) = woken.get() {
            wake();
        }
    }) {
        Ok(watch) => Some(watch),
        Err(why) => {
            eprintln!("aioscreen: Themes saved on disk need a restart: {why}");
            None
        }
    };
    let (w, h) = lcd.info().content_size();
    let themes = library.themes_for(w, h).map_err(|e| e.to_string())?;
    let theme = aioscreen_theme::find(&themes, name).map_err(|e| e.to_string())?;
    // The settings file gives the defaults the flags override.
    let saved = options
        .settings
        .clone()
        .or_else(Settings::default_path)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| Settings::parse(&text).ok())
        .unwrap_or_default();
    let cache_root = options
        .cache
        .clone()
        .or_else(default_cache_root)
        .ok_or("no cache folder: %LOCALAPPDATA% is not set; pass --cache DIR")?;
    let video = VideoOptions {
        ffmpeg: options.ffmpeg.clone(),
        cache_root,
        cache_limit_bytes: options
            .cache_limit_mb
            .map_or(saved.cache_limit_bytes(), |mb| mb * 1024 * 1024),
        fps: options.fps.unwrap_or(saved.fps),
        rotation,
    };
    preparing(theme);
    let preview_host = options.preview_file.as_ref().map(|_| PreviewHost {
        library: library.clone(),
        ffmpeg: video.ffmpeg.clone(),
        cache_root: video.cache_root.clone(),
        rotation,
        font_dirs: None,
    });
    let mut fonts = FontBook::system();
    let info = lcd.info().clone();
    let scene = Scene::open(theme, &library, &info, &video, &mut fonts).map_err(err)?;
    let hub = options
        .diag_pipe
        .as_deref()
        .map(|pipe| {
            let hub = DiagHub::new(&theme.label, lcd.info());
            diag::serve(Arc::clone(&hub), pipe)
                .map_err(|e| format!("cannot serve Diag on pipe {pipe}: {e}"))?;
            Ok::<_, String>(hub)
        })
        .transpose()?;
    let mut player = Player::new(
        lcd,
        scene.renderer,
        scene.backdrop,
        LiveSensors::start(),
        SystemClock::new(),
    )
    .with_loader(scene.loader);
    if let Some(reconnect) = reconnect {
        player = player.with_reconnect(reconnect);
    }
    let (mut player, player_wake) = follow_the_pc(player, options)?;
    let _ = wake.set(player_wake);
    if let (Some(host), Some(file)) = (preview_host, &options.preview_file) {
        player = player.with_preview_host(host).with_preview_file(file);
    }
    if let Some(dir) = &options.tap {
        let keep = options.tap_keep.unwrap_or(FrameTap::DEFAULT_KEEP);
        let tap = FrameTap::create(dir, keep)
            .map_err(|e| format!("cannot write Frame Tap to {}: {e}", dir.display()))?;
        player = player.with_tap(tap);
    }
    if let Some(hub) = &hub {
        player = player.with_diag(Arc::clone(hub));
    }
    println!("playing \"{}\"; press Ctrl+C to stop", theme.label);
    // The Theme last saved, and its Frame Cache while that builds: the old
    // Scene plays on meanwhile.
    let mut playing = theme.clone();
    let mut pending: Option<Preparing> = None;
    let limit = seconds.map(Duration::from_secs);
    let started = std::time::Instant::now();
    interrupt::install();
    while !interrupt::requested() && limit.is_none_or(|limit| started.elapsed() < limit) {
        if watch.as_ref().is_some_and(ThemeWatch::take) {
            // A save that does not parse (or a deleted file) keeps the Theme
            // playing; a failed load too, until the next save.
            let saved = library
                .themes_for(w, h)
                .ok()
                .and_then(|themes| themes.into_iter().find(|t| t.id == playing.id));
            if let Some(saved) = saved.filter(|saved| *saved != playing) {
                preparing(&saved);
                let woken = Arc::clone(&wake);
                pending = Some(Scene::prepare_off_thread(
                    &saved,
                    &library,
                    &info,
                    video.clone(),
                    move || {
                        if let Some(wake) = woken.get() {
                            wake();
                        }
                    },
                ));
                playing = saved;
            }
        }
        if let Some(built) = pending.as_ref().and_then(Preparing::result) {
            pending = None;
            let opened = built.and_then(|()| {
                Scene::open(&playing, &library, &info, &video, &mut fonts).map_err(err)
            });
            match opened {
                Ok(scene) => {
                    player.set_scene(scene.renderer, scene.backdrop, Some(scene.loader));
                    if let Some(hub) = &hub {
                        hub.set_theme(&playing.label);
                    }
                    println!("reloaded \"{}\"", playing.label);
                }
                Err(why) => eprintln!("aioscreen: \"{}\" would not load: {why}", playing.label),
            }
        }
        player.step().map_err(err)?;
    }
    println!("{}", player.report());
    player.lcd_off().map_err(err)
}

/// The player with the settings file (the default one unless `--settings`)
/// and the PC's signals (unless `--no-signals`), and what wakes it from its
/// wait: nothing when it does not wait on signals, so a reload waits for the
/// next tick, at most a second.
fn follow_the_pc<T: Transport, S: aioscreen_player::SensorSource>(
    player: Player<T, S, SystemClock>,
    options: &PlayOptions,
) -> Result<(Player<T, S, SystemClock>, Wake), String> {
    let player = match options.settings.clone().or_else(Settings::default_path) {
        Some(path) => player.with_settings_file(SettingsFile::new(path)),
        None => player,
    };
    let no_wake: Wake = Box::new(|| {});
    if options.no_signals {
        return Ok((player.with_signals(NoSignals), no_wake));
    }
    #[cfg(windows)]
    {
        match aioscreen_player::WatchedSignals::start(options.test_signals) {
            Ok(signals) => {
                let waker = signals.waker();
                return Ok((player.with_signals(signals), Box::new(move || waker.wake())));
            }
            Err(why) => eprintln!("aioscreen: cannot watch the PC, staying Playing: {why}"),
        }
    }
    Ok((player, no_wake))
}

type Wake = Box<dyn Fn() + Send + Sync>;

/// Says a video Background's Frame Cache is being built, which can take a
/// while the first time.
fn preparing(theme: &aioscreen_theme::Theme) {
    if theme
        .background
        .media
        .as_ref()
        .is_some_and(|m| m.kind.moves())
    {
        println!(
            "preparing the Frame Cache for \"{}\" (built once per Background)",
            theme.label
        );
    }
}

fn parse(raw: Vec<String>) -> Result<Args, String> {
    let mut positional = Vec::new();
    let mut port = None;
    let mut rotate = None;
    let mut once = false;
    let mut level = None;
    let mut seconds = None;
    let mut dry_run = None;
    let mut options = PlayOptions::default();
    let mut pipe_flag = None;
    let mut fans = false;
    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| iter.next().ok_or(format!("{flag} needs a value"));
        match arg.as_str() {
            "--port" => port = Some(value("--port")?),
            "--rotate" => rotate = Some(degrees(&value("--rotate")?)?),
            "--brightness" => level = Some(percent(&value("--brightness")?)?),
            "--seconds" => seconds = Some(number(&value("--seconds")?, "--seconds")?),
            "--dry-run" => dry_run = Some(LcdKind::Aio),
            "--dry-run=fan" => dry_run = Some(LcdKind::Fan),
            "--tap" => options.tap = Some(value("--tap")?.into()),
            "--tap-keep" => {
                options.tap_keep = Some(number(&value("--tap-keep")?, "--tap-keep")? as usize)
            }
            "--fps" => {
                let fps = number(&value("--fps")?, "--fps")?;
                if !(1..=MAX_FPS).contains(&fps) {
                    return Err(format!("--fps is 1 to {MAX_FPS}, not {fps}"));
                }
                options.fps = Some(fps);
            }
            "--ffmpeg" => options.ffmpeg = Some(value("--ffmpeg")?.into()),
            "--cache" => options.cache = Some(value("--cache")?.into()),
            "--cache-limit-mb" => {
                options.cache_limit_mb = Some(u64::from(number(
                    &value("--cache-limit-mb")?,
                    "--cache-limit-mb",
                )?))
            }
            "--settings" => options.settings = Some(value("--settings")?.into()),
            "--no-signals" => options.no_signals = true,
            "--test-signals" => options.test_signals = true,
            "--preview-file" => options.preview_file = Some(value("--preview-file")?.into()),
            "--library" => options.library = Some(value("--library")?.into()),
            "--fans" => fans = true,
            "--from-vendor" => options.from_vendor = Some(value("--from-vendor")?.into()),
            "--from-jld" => options.from_jld = Some(value("--from-jld")?.into()),
            "--diag" => pipe_flag = pipe_flag.or(Some(DEFAULT_PIPE.to_owned())),
            "--diag-pipe" => pipe_flag = Some(value("--diag-pipe")?),
            "--pipe" => pipe_flag = Some(value("--pipe")?),
            "--once" => once = true,
            "-h" | "--help" => return Err(String::new()),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            _ => positional.push(arg),
        }
    }
    let mut positional = positional.into_iter();
    let command = positional.next().ok_or("missing command")?;
    let mut operand = || positional.next();
    let only_for = |flag: &str, set: bool, owner: &str| {
        if set && command != owner {
            Err(format!("{flag} only applies to {owner}"))
        } else {
            Ok(())
        }
    };
    if rotate.is_some() && !["show", "play"].contains(&command.as_str()) {
        return Err("--rotate only applies to show and play".into());
    }
    only_for("--once", once, "show")?;
    only_for("--brightness", level.is_some(), "on")?;
    only_for("--seconds", seconds.is_some(), "play")?;
    only_for("--tap", options.tap.is_some(), "play")?;
    only_for("--tap-keep", options.tap_keep.is_some(), "play")?;
    only_for("--fps", options.fps.is_some(), "play")?;
    only_for("--ffmpeg", options.ffmpeg.is_some(), "play")?;
    only_for("--cache", options.cache.is_some(), "play")?;
    only_for("--cache-limit-mb", options.cache_limit_mb.is_some(), "play")?;
    if options.settings.is_some() && !["play", "import"].contains(&command.as_str()) {
        return Err("--settings only applies to play and import".into());
    }
    only_for("--fans", fans, "import")?;
    only_for("--from-vendor", options.from_vendor.is_some(), "import")?;
    only_for("--from-jld", options.from_jld.is_some(), "import")?;
    only_for("--no-signals", options.no_signals, "play")?;
    only_for("--test-signals", options.test_signals, "play")?;
    only_for("--preview-file", options.preview_file.is_some(), "play")?;
    if options.library.is_some()
        && !["play", "themes", "theme", "import"].contains(&command.as_str())
    {
        return Err("--library only applies to play, themes, theme and import".into());
    }
    if command == "import" && (dry_run.is_some() || port.is_some()) {
        return Err(
            "import copies files and never talks to an LCD: drop --dry-run and --port".into(),
        );
    }
    if options.tap_keep.is_some() && options.tap.is_none() {
        return Err("--tap-keep needs --tap".into());
    }
    if pipe_flag.is_some() && command != "play" && command != "diag" {
        return Err("--diag only applies to play and diag".into());
    }
    if command == "theme" && (dry_run.is_some() || port.is_some()) {
        return Err(
            "theme edits files and never talks to the LCD: drop --dry-run and --port".into(),
        );
    }
    if command == "lcds" && port.is_some() {
        return Err("lcds lists every LCD: drop --port".into());
    }
    options.diag_pipe = pipe_flag;
    let rotation = rotate.unwrap_or(Rotation::NONE);
    let action = match command.as_str() {
        "show" => Action::Show {
            image: operand().ok_or("show needs an image path")?.into(),
            rotation,
            once,
        },
        "region" => Action::Region(
            operand()
                .ok_or("region needs a name, such as lm_v1")?
                .to_string(),
        ),
        "brightness" => Action::Backlight(percent(&operand().ok_or("brightness needs a level")?)?),
        "off" => Action::Off,
        "on" => Action::Backlight(level.unwrap_or(100)),
        "info" => Action::Info,
        "lcds" => Action::Lcds,
        "themes" => Action::Themes,
        "import" => Action::Import { fans },
        "play" => Action::Play {
            theme: operand().ok_or("play needs a Theme name")?,
            seconds: seconds.map(u64::from),
            rotation,
        },
        "diag" => Action::Diag,
        "theme" => Action::Theme(theme_cmd::parse(&mut std::iter::from_fn(&mut operand))?),
        other => return Err(format!("unknown command {other}")),
    };
    if let Some(extra) = operand() {
        return Err(format!("unexpected argument {extra}"));
    }
    Ok(Args {
        action,
        port,
        dry_run,
        options,
    })
}

fn degrees(text: &str) -> Result<Rotation, String> {
    text.parse()
        .map(Rotation::from_degrees)
        .map_err(|_| format!("--rotate takes whole degrees, not {text}"))
}

fn number(text: &str, what: &str) -> Result<u32, String> {
    text.parse()
        .map_err(|_| format!("{what} takes a number, not {text}"))
}

fn percent(text: &str) -> Result<u8, String> {
    match text.parse::<u8>() {
        Ok(level) if level <= 100 => Ok(level),
        _ => Err(format!("brightness is 0 to 100, not {text}")),
    }
}
