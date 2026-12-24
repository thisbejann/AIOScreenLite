//! `aioscreen import`, over made-up vendor folders (issue #60).

use std::fs;
use std::path::Path;
use std::process::Command;

fn put(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn import_copies_the_themes_and_only_fans_gives_the_fans_tables() {
    let dir = std::env::temp_dir().join(format!("aioscreen-import-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    put(
        &dir,
        "jld/themes/1_a.json",
        r#"{"id":"100_aaaa","label":"Round","deviceWidth":480,"deviceHeight":480,"children":[]}"#,
    );
    put(
        &dir,
        "jld/config.json",
        r#"{"deviceConfig":"{\"FA0000000001\":{\"themeId\":\"100_aaaa\",\"rotate\":5,\"brightness\":95,\"deviceId\":\"USB\\\\VID_33C3&PID_7792\\\\1\"}}"}"#,
    );
    let settings = dir.join("app/settings.toml");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_aioscreen"))
            .args(args)
            .arg("--from-vendor")
            .arg(dir.join("vendor"))
            .arg("--from-jld")
            .arg(dir.join("jld"))
            .arg("--settings")
            .arg(&settings)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{said}{:?}", out.stderr);
        said
    };

    let said = run(&["import"]);
    assert!(said.contains("needs"), "{said}");
    assert!(said.contains("copied 1 Themes"), "{said}");
    assert!(dir.join("app/library/themes/1_a.json").is_file());
    assert!(!settings.exists());

    let said = run(&["import", "--fans"]);
    assert!(said.contains("copied 0 Themes"), "{said}");
    let written = fs::read_to_string(&settings).unwrap();
    assert!(written.contains("uid = \"FA0000000001\""), "{written}");
    assert!(written.contains("rotation = 185"), "{written}");
    let _ = fs::remove_dir_all(&dir);
}

/// Issue #61: Quit during the first copy ends the process where it is. What is
/// in the library then is whole, and the next run finishes.
#[test]
fn an_import_killed_while_it_copies_leaves_whole_themes_and_can_run_again() {
    const THEMES: usize = 40;
    const BYTES: u64 = 3_000_000;
    let dir = std::env::temp_dir().join(format!("aioscreen-import-kill-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for n in 0..THEMES {
        let theme = format!(
            r#"{{"id":"{n}_kill","label":"{n}","deviceWidth":480,"deviceHeight":480,"bgMedia":["media/{n}.png"],"children":[]}}"#
        );
        put(&dir, &format!("jld/themes/{n}_a.json"), &theme);
        put(&dir, &format!("jld/media/{n}.png"), &format!("picture {n}"));
        let media = fs::OpenOptions::new()
            .write(true)
            .open(dir.join(format!("jld/media/{n}.png")));
        media.unwrap().set_len(BYTES).unwrap();
    }
    let import = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aioscreen"));
        command
            .args(["import", "--from-vendor"])
            .arg(dir.join("vendor"))
            .arg("--from-jld")
            .arg(dir.join("jld"))
            .arg("--settings")
            .arg(dir.join("app/settings.toml"))
            .stdout(std::process::Stdio::null());
        command
    };
    let library = dir.join("app/library");
    let whole_themes = || {
        let files = fs::read_dir(library.join("themes")).into_iter().flatten();
        let files = files.map(|file| file.unwrap().path());
        let themes: Vec<_> = files
            .filter(|f| f.extension().is_some_and(|e| e == "json"))
            .collect();
        for theme in &themes {
            let name = theme.file_stem().unwrap().to_string_lossy();
            let n = name.split('_').next().unwrap();
            let media = library.join(format!("media/{n}.png"));
            assert_eq!(fs::metadata(&media).unwrap().len(), BYTES, "{name}");
        }
        themes.len()
    };

    let mut first = import().spawn().unwrap();
    while !library.join("media").is_dir() && first.try_wait().unwrap().is_none() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    first.kill().unwrap();
    first.wait().unwrap();
    let before = whole_themes();
    println!("{before} of {THEMES} Themes at the kill");
    assert!(before < THEMES, "killed while it copied");

    assert!(import().status().unwrap().success());
    assert_eq!(whole_themes(), THEMES);
    let media = fs::read_dir(library.join("media")).unwrap().count();
    assert_eq!(media, THEMES, "nothing half-copied is left");
    let _ = fs::remove_dir_all(&dir);
}
