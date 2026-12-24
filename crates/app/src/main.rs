//! `aioscreenlite`: the tray app that replaces the Vendor App day to day.

#![windows_subsystem = "windows"]

mod shell;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
Usage: aioscreenlite [options]

Plays the chosen Themes on the LCDs from the tray. Right-click the tray icon for
the Theme, Pause and Settings.

  --port COMn        the AIO LCD's port (default: found by its USB ID)
  --settings FILE    settings file (default %APPDATA%\\AIOScreenLite\\settings.toml)
  --library DIR      read Themes from DIR, not the folder `library` beside
                     the settings file. Only a start with neither
                     this nor --settings imports the vendor apps' Themes
  --cache DIR        Frame Cache folder (default %LOCALAPPDATA%\\AIOScreenLite\\cache)
  --ffmpeg PATH      ffmpeg for building Frame Caches

Developer options, for verification:
  --dry-run          play on a made-up LCD; skips the Vendor App checks
  --tap DIR          Frame Tap: write every frame sent to DIR, a fan LCD's to
                     a subfolder named by its uid
  --diag-pipe NAME   serve Diag on NAME (--diag: the default pipe)
  --test-signals     let `testwin --post-display` fake a sleeping display
  --preview-file FILE
                     Edit Preview the Theme in FILE while it exists, and again
                     each time it is saved (no Theme Editor window needed)
  --test-ui          let ui.ps1 open the tray menu (a message to this app's
                     hidden window)
  --open-settings    open the settings window at start
  --color-scheme light|dark
                     draw the window and menu in this scheme, not the system's";

pub struct Args {
    pub port: Option<String>,
    pub settings: Option<PathBuf>,
    pub library: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    pub dry_run: bool,
    pub tap: Option<PathBuf>,
    pub diag_pipe: Option<String>,
    pub test_signals: bool,
    pub preview_file: Option<PathBuf>,
    pub test_ui: bool,
    pub open_settings: bool,
    /// 0 follows the system, 1 light, 2 dark.
    pub scheme: i32,
}

fn parse(raw: Vec<String>) -> Result<Args, String> {
    let mut args = Args {
        port: None,
        settings: None,
        library: None,
        cache: None,
        ffmpeg: None,
        dry_run: false,
        tap: None,
        diag_pipe: None,
        test_signals: false,
        preview_file: None,
        test_ui: false,
        open_settings: false,
        scheme: 0,
    };
    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| iter.next().ok_or(format!("{flag} needs a value"));
        match arg.as_str() {
            "--port" => args.port = Some(value("--port")?),
            "--settings" => args.settings = Some(value("--settings")?.into()),
            "--library" => args.library = Some(value("--library")?.into()),
            "--cache" => args.cache = Some(value("--cache")?.into()),
            "--ffmpeg" => args.ffmpeg = Some(value("--ffmpeg")?.into()),
            "--dry-run" => args.dry_run = true,
            "--tap" => args.tap = Some(value("--tap")?.into()),
            "--diag" => {
                args.diag_pipe = args
                    .diag_pipe
                    .or(Some(aioscreen_player::diag::DEFAULT_PIPE.to_owned()))
            }
            "--diag-pipe" => args.diag_pipe = Some(value("--diag-pipe")?),
            "--test-signals" => args.test_signals = true,
            "--preview-file" => args.preview_file = Some(value("--preview-file")?.into()),
            "--test-ui" => args.test_ui = true,
            "--open-settings" => args.open_settings = true,
            "--color-scheme" => {
                args.scheme = match value("--color-scheme")?.as_str() {
                    "light" => 1,
                    "dark" => 2,
                    other => return Err(format!("--color-scheme is light or dark, not {other}")),
                }
            }
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    // Elevated from a logon task: load DLLs only from System32 and our own
    // (admin-only) folder.
    aioscreen_player::sysdirs::restrict_dll_search();
    let args = match parse(std::env::args().skip(1).collect()) {
        Ok(args) => args,
        Err(message) => {
            shell::message(format!("{message}\n\n{USAGE}").trim(), false);
            return ExitCode::from(2);
        }
    };
    match shell::run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            shell::message(&message, false);
            ExitCode::FAILURE
        }
    }
}
