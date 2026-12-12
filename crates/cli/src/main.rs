mod frame;
mod interrupt;
mod null;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use aioscreen_lcd::{Lcd, SerialTransport, Transport};
use aioscreen_player::{load_scene, Clock, FontBook, NoSensors, Player, Renderer, SystemClock};
use aioscreen_theme::Library;
use frame::Rotation;

const USAGE: &str = "\
Usage: aioscreen <command> [--port COMn]

Commands:
  show <image> [--rotate 0|90|180|270] [--once]
                        Show a PNG or JPEG on the LCD, scaled to fill it.
                        Keeps the picture up until Ctrl+C, or sends it once
                        with --once.
  brightness <0-100>    Set the backlight level.
  off                   End Live Mode and turn the LCD off.
  on [--brightness N]   Turn the LCD back on (default level 100).
  info                  Print what the LCD reports about itself.
  themes                List the Vendor App's Themes that fit the LCD.
  play <theme> [--seconds N]
                        Play a Theme (name or id), with its clock widgets,
                        until Ctrl+C, or for N seconds and then LCD Off.

Without --port, the LCD is found by its USB ID. --dry-run talks to a made-up
LCD instead of the real one, for checking a Theme or measuring the player.";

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
    Off,
    Info,
    Themes,
    Play {
        theme: String,
        seconds: Option<u64>,
    },
}

struct Args {
    action: Action,
    port: Option<String>,
    dry_run: bool,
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
    if args.dry_run {
        let (lcd, sent) = null::connect().map_err(|e| e.to_string())?;
        let result = act(lcd, args.action);
        eprintln!("dry run: {} bytes would have been written", sent.get());
        return result;
    }
    let transport = SerialTransport::open(args.port.as_deref()).map_err(|e| e.to_string())?;
    let lcd = Lcd::connect(transport).map_err(|e| e.to_string())?;
    act(lcd, args.action)
}

fn act<T: Transport>(mut lcd: Lcd<T>, action: Action) -> Result<(), String> {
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
        Action::Off => lcd.lcd_off().map_err(lcd_err)?,
        Action::Themes => {
            let (w, h) = lcd.info().content_size();
            let themes = library()?.themes_for(w, h).map_err(|e| e.to_string())?;
            println!("Themes for {w}x{h}:");
            for theme in themes {
                let kind = match theme.background.media.as_ref().map(|m| m.kind) {
                    Some(aioscreen_theme::MediaKind::Video) => "video",
                    Some(_) => "image",
                    None => "none",
                };
                println!(
                    "  {:<28} {kind:<6} {} widgets  ({})",
                    theme.label,
                    theme.widgets.len(),
                    theme.id
                );
            }
        }
        Action::Play { theme, seconds } => play(lcd, &theme, seconds)?,
        Action::Show {
            image,
            rotation,
            once,
        } => {
            let info = lcd.info();
            let (w, h) = info.frame_size();
            let jpeg = frame::jpeg_frame(&image, (w, h), rotation, info.max_frame_bytes())?;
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

fn library() -> Result<Library, String> {
    Library::default_location()
        .filter(|lib| lib.root().is_dir())
        .ok_or(
            "the Vendor App's data folder (%APPDATA%\\LOVINGCOOL_MONITOR_INTERNAL) was not found",
        )
        .map_err(str::to_owned)
}

fn play<T: Transport>(lcd: Lcd<T>, name: &str, seconds: Option<u64>) -> Result<(), String> {
    let err = |e: aioscreen_player::PlayerError| e.to_string();
    let library = library()?;
    let (w, h) = lcd.info().content_size();
    let themes = library.themes_for(w, h).map_err(|e| e.to_string())?;
    let theme = aioscreen_theme::find(&themes, name).map_err(|e| e.to_string())?;
    let frame_size = lcd.info().frame_size();
    let backdrop = load_scene(theme, &library, frame_size).map_err(err)?;
    let renderer = Renderer::new(theme, frame_size.0, &mut FontBook::system());
    println!("playing \"{}\"; press Ctrl+C to stop", theme.label);
    let mut player = Player::new(
        lcd,
        renderer,
        Box::new(backdrop),
        NoSensors,
        SystemClock::new(),
    );
    let limit = seconds.map(Duration::from_secs);
    interrupt::install();
    player
        .run(|clock: &SystemClock| {
            !interrupt::requested() && limit.is_none_or(|limit| clock.monotonic() < limit)
        })
        .map_err(err)?;
    player.lcd_off().map_err(err)
}

fn parse(raw: Vec<String>) -> Result<Args, String> {
    let mut positional = Vec::new();
    let mut port = None;
    let mut rotate = None;
    let mut once = false;
    let mut level = None;
    let mut seconds = None;
    let mut dry_run = false;
    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| iter.next().ok_or(format!("{flag} needs a value"));
        match arg.as_str() {
            "--port" => port = Some(value("--port")?),
            "--rotate" => rotate = Some(number(&value("--rotate")?, "--rotate")?),
            "--brightness" => level = Some(percent(&value("--brightness")?)?),
            "--seconds" => seconds = Some(number(&value("--seconds")?, "--seconds")?),
            "--dry-run" => dry_run = true,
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
    only_for("--rotate", rotate.is_some(), "show")?;
    only_for("--once", once, "show")?;
    only_for("--brightness", level.is_some(), "on")?;
    only_for("--seconds", seconds.is_some(), "play")?;
    let action = match command.as_str() {
        "show" => Action::Show {
            image: operand().ok_or("show needs an image path")?.into(),
            rotation: Rotation::from_degrees(rotate.unwrap_or(0))
                .ok_or("--rotate takes 0, 90, 180 or 270")?,
            once,
        },
        "brightness" => Action::Backlight(percent(&operand().ok_or("brightness needs a level")?)?),
        "off" => Action::Off,
        "on" => Action::Backlight(level.unwrap_or(100)),
        "info" => Action::Info,
        "themes" => Action::Themes,
        "play" => Action::Play {
            theme: operand().ok_or("play needs a Theme name")?,
            seconds: seconds.map(u64::from),
        },
        other => return Err(format!("unknown command {other}")),
    };
    if let Some(extra) = operand() {
        return Err(format!("unexpected argument {extra}"));
    }
    Ok(Args {
        action,
        port,
        dry_run,
    })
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
