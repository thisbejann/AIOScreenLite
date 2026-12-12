//! Regression: the Diag pipe is the player's own. A program that creates the
//! pipe's name first cannot answer for the player, and the pipe stays
//! readable across many reads.
#![cfg(windows)]

use std::ffi::c_void;

use aioscreen_lcd::null;
use aioscreen_player::{diag, DiagHub};

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer: u32,
        in_buffer: u32,
        default_timeout: u32,
        security: *mut c_void,
    ) -> *mut c_void;
}

fn hub() -> std::sync::Arc<DiagHub> {
    let (lcd, _) = null::connect().unwrap();
    DiagHub::new("Space", lcd.info())
}

fn name(what: &str) -> String {
    format!("aioscreen-test-{what}-{}", std::process::id())
}

#[test]
fn a_pipe_another_program_made_first_is_an_error_not_shared() {
    let pipe = name("squatted");
    let wide: Vec<u16> = format!(r"\\.\pipe\{pipe}")
        .encode_utf16()
        .chain([0])
        .collect();
    // The squatter: any number of instances, default security.
    // SAFETY: `wide` is NUL-terminated; the handle lives to the test's end.
    let squatter =
        unsafe { CreateNamedPipeW(wide.as_ptr(), 2, 0, 255, 8192, 0, 0, std::ptr::null_mut()) };
    assert_ne!(
        squatter as isize,
        -1,
        "the squatter's pipe: {}",
        std::io::Error::last_os_error()
    );
    assert!(
        diag::serve(hub(), &pipe).is_err(),
        "serving on a pipe someone else made must fail"
    );
}

#[test]
fn the_pipe_answers_read_after_read() {
    let pipe = name("reads");
    diag::serve(hub(), &pipe).unwrap();
    for _ in 0..5 {
        let report = diag::read(&pipe).unwrap();
        assert!(report.contains("theme=Space"), "{report}");
    }
    assert!(
        diag::serve(hub(), &pipe).is_err(),
        "a second player cannot take the same name"
    );
}
