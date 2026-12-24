//! Regression: `install.ps1` in `-WhatIf` mode says what it would do and
//! changes nothing, and a step already done is reported as done instead of
//! being redone (the script is idempotent). The real install needs an
//! elevated shell and is checked by a person; see the README.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

const APP: &str = env!("CARGO_BIN_EXE_aioscreenlite");

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install.ps1")
}

fn run(args: &[&str]) -> String {
    let out = Command::new("powershell")
        // Started from PowerShell 7 (as CI does), Windows PowerShell would
        // inherit 7's module path and miss its own cmdlets (Get-Acl).
        .env_remove("PSModulePath")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script())
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "install.ps1 failed:\n{text}");
    text
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aioscreenlite-install-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn task_exists(name: &str) -> bool {
    Command::new("schtasks")
        .args(["/Query", "/TN", name])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn what_if_lists_every_step_and_changes_nothing() {
    let dir = scratch("whatif");
    let task = format!("AIOScreenLite-test-{}", std::process::id());
    let dir_arg = dir.to_string_lossy().into_owned();
    let out = run(&[
        "-WhatIf",
        "-Exe",
        APP,
        "-InstallDir",
        &dir_arg,
        "-TaskName",
        &task,
        "-SkipPawnIO",
    ]);
    assert!(out.contains("What if") && out.contains("Copy"), "{out}");
    assert!(out.contains(&format!("scheduled task {task}")), "{out}");
    assert!(out.contains("elevated"), "{out}");
    assert!(out.contains("PawnIO skipped"), "{out}");
    assert!(!dir.exists(), "nothing was copied");
    assert!(!task_exists(&task), "no task was registered");
}

#[test]
fn a_player_already_in_place_is_left_alone() {
    let dir = scratch("again");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(APP, dir.join("aioscreenlite.exe")).unwrap();
    std::fs::write(dir.join("ffmpeg.exe"), b"placeholder").unwrap();
    let dir_arg = dir.to_string_lossy().into_owned();
    let out = run(&[
        "-WhatIf",
        "-Exe",
        APP,
        "-InstallDir",
        &dir_arg,
        "-TaskName",
        "AIOScreenLite-test-again",
        "-SkipPawnIO",
    ]);
    assert!(out.contains("is up to date"), "{out}");
    assert!(!out.contains("\"Copy "), "no second copy: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uninstall_what_if_keeps_everything() {
    let dir = scratch("uninstall");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("aioscreenlite.exe"), b"placeholder").unwrap();
    let dir_arg = dir.to_string_lossy().into_owned();
    let out = run(&[
        "-WhatIf",
        "-Uninstall",
        "-InstallDir",
        &dir_arg,
        "-TaskName",
        "AIOScreenLite-test-none",
    ]);
    assert!(out.contains("Remove folder"), "{out}");
    assert!(out.contains("no logon task"), "{out}");
    assert!(
        dir.join("aioscreenlite.exe").exists(),
        "the folder is still there"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_default_install_folder_is_under_program_files() {
    let out = run(&[
        "-WhatIf",
        "-Exe",
        APP,
        "-TaskName",
        "AIOScreenLite-test-default",
        "-SkipPawnIO",
        // Not the one on this PC's PATH, which winget keeps under AppData.
        "-Ffmpeg",
        APP,
    ]);
    let program_files = std::env::var("ProgramFiles").unwrap();
    assert!(
        out.contains(&format!(r"{program_files}\AIOScreenLite\aioscreenlite.exe")),
        "{out}"
    );
    assert!(!out.contains("AppData"), "nothing user-writable: {out}");
}

#[test]
fn a_folder_the_user_can_write_is_refused_for_the_elevated_task() {
    // The elevated task must not run an exe any unelevated program could
    // replace: a temp folder is the user's own.
    let dir = scratch("writable");
    std::fs::create_dir_all(&dir).unwrap();
    let dir_arg = dir.to_string_lossy().into_owned();
    let out = run(&[
        "-WhatIf",
        "-Exe",
        APP,
        "-InstallDir",
        &dir_arg,
        "-TaskName",
        "AIOScreenLite-test-writable",
        "-SkipPawnIO",
    ]);
    // The console wraps long warnings; compare with the line breaks gone.
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("the install would stop here") && flat.contains("can be written by"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ffmpeg_is_installed_beside_the_player_once() {
    let dir = scratch("ffmpeg");
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("given-ffmpeg.exe");
    std::fs::write(&source, b"placeholder").unwrap();
    let (dir_arg, source_arg) = (
        dir.to_string_lossy().into_owned(),
        source.to_string_lossy().into_owned(),
    );
    let base = [
        "-WhatIf",
        "-Exe",
        APP,
        "-InstallDir",
        &dir_arg,
        "-TaskName",
        "AIOScreenLite-test-ffmpeg",
        "-SkipPawnIO",
    ];
    let given = run(&[&base[..], &["-Ffmpeg", &source_arg]].concat());
    assert!(given.contains("given-ffmpeg.exe"), "{given}");
    let installed = dir.join("ffmpeg.exe");
    assert!(!installed.exists(), "-WhatIf copies nothing");

    std::fs::write(&installed, b"placeholder").unwrap();
    let again = run(&base);
    assert!(again.contains("ffmpeg is installed"), "{again}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn both_vendor_apps_logon_tasks_are_handled() {
    let out = run(&[
        "-WhatIf",
        "-Exe",
        APP,
        "-TaskName",
        "AIOScreenLite-test-vendors",
        "-SkipPawnIO",
        "-DisableVendorAutostart",
    ]);
    // Each is off, missing, or would be turned off, whatever this PC has.
    assert!(out.contains("LOVINGCOOL"), "{out}");
    assert!(
        out.contains("Jungle_Leopard_Display") || out.contains("Jungle Leopard Display"),
        "{out}"
    );
}
