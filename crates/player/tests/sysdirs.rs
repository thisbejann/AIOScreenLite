//! Regression: the elevated player finds Windows' folders and ffmpeg without
//! trusting the user's environment, which could point it at files any
//! unelevated program can plant.
#![cfg(windows)]

use aioscreen_player::frame_cache::ffmpeg_places;
use aioscreen_player::sysdirs::{program_files, system32};

#[test]
fn windows_folders_ignore_spoofed_environment_variables() {
    let planted = std::env::temp_dir().join("aioscreen-planted");
    // One test binary per file: changing this process's environment is safe.
    std::env::set_var("SystemRoot", &planted);
    std::env::set_var("ProgramFiles", &planted);
    let (sys, pf) = (system32(), program_files());
    assert!(!sys.starts_with(&planted), "{}", sys.display());
    assert!(!pf.starts_with(&planted), "{}", pf.display());
    assert!(sys.join("kernel32.dll").is_file(), "{}", sys.display());
    assert!(pf.is_dir(), "{}", pf.display());

    let (_, installed) = ffmpeg_places(true);
    let beside_us = std::env::current_exe().unwrap();
    assert_eq!(installed[0].parent(), beside_us.parent());
    assert!(
        installed[1..]
            .iter()
            .all(|p| p.starts_with(program_files())),
        "the Vendor App's ffmpeg is looked for under the real Program Files: {installed:?}"
    );
}

#[test]
fn an_elevated_player_never_searches_path_for_ffmpeg() {
    let (path, _) = ffmpeg_places(true);
    assert!(path.is_none(), "PATH holds user-writable folders");
    let (path, _) = ffmpeg_places(false);
    assert_eq!(path, std::env::var_os("PATH"));
}
