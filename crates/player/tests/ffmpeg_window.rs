//! Regression: no ffmpeg run opens a console window. The tray app has no
//! console of its own, so Windows gives each console program it starts a new
//! one, on screen, unless told not to.
#![cfg(windows)]

use std::fs;

use aioscreen_player::{media_size, BuildProgress, CacheRequest, FrameCacheStore, Rotation};

#[link(name = "kernel32")]
extern "system" {
    fn FreeConsole() -> i32;
}

/// Stands in for ffmpeg: notes the window of the console it runs in, then
/// fails.
const FAKE_FFMPEG: &str = r#"@echo off
powershell -NoProfile -Command "(Add-Type -PassThru -Name W -Namespace N -MemberDefinition '[DllImport(\"kernel32.dll\")] public static extern System.IntPtr GetConsoleWindow();')::GetConsoleWindow().ToInt64()" >> "%~dp0windows.txt"
exit /b 1
"#;

#[test]
fn ffmpeg_runs_without_a_console_window() {
    let dir = std::env::temp_dir().join(format!("aioscreen-window-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ffmpeg = dir.join("ffmpeg.cmd");
    fs::write(&ffmpeg, FAKE_FFMPEG).unwrap();
    let video = dir.join("clip.mp4");
    fs::write(&video, "not a video").unwrap();

    // Like the tray app, this process has no console to share. It is the only
    // test in this binary, so no other one loses its output.
    // SAFETY: no arguments; it fails harmlessly when there is no console.
    unsafe { FreeConsole() };

    // A video's size is one run; a build that reports progress is two, one
    // for the length and one for the frames.
    let size = media_size(&video, Some(&ffmpeg));
    let request = CacheRequest {
        rotation: Rotation::NONE,
        theme_id: "window",
        video: &video,
        frame_size: (1200, 540),
        area: (0, 0, 1200, 540),
        fps: 10,
        max_frame_bytes: 150 * 1024,
    };
    let built = FrameCacheStore::new(dir.join("cache"), 1 << 30).ensure_reporting(
        || Ok(ffmpeg.clone()),
        &request,
        Some(&BuildProgress::new()),
    );
    let windows = fs::read_to_string(dir.join("windows.txt")).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);

    assert!(size.is_err() && built.is_err(), "the fake always fails");
    let windows: Vec<_> = windows.lines().map(str::trim).collect();
    assert_eq!(windows, ["0", "0", "0"], "console window of each run");
}
