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
    assert!(written.contains("rotation = 5"), "{written}");
    let _ = fs::remove_dir_all(&dir);
}
