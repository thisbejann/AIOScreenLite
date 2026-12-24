//! What the import does for the fan LCDs, over made-up vendor folders: each
//! fan's Theme, rotation and brightness in JLD become its `[[lcd]]` table
//! (issue #60).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use aioscreen_player::import::{self, VendorFolders};
use aioscreen_player::{LcdSettings, Settings};
use serde_json::{json, Value};

const FAN_1: &str = "FA0000000001";
const FAN_2: &str = "FA0000000002";

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "aioscreen-fans-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn folders(&self) -> VendorFolders {
        VendorFolders {
            vendor_app: self.0.join("vendor"),
            jld: self.0.join("jld"),
        }
    }

    fn settings(&self) -> PathBuf {
        self.0.join("app/settings.toml")
    }

    fn theme(&self, folder: &str, id: &str, label: &str) {
        let dir = self.0.join(folder).join("themes");
        fs::create_dir_all(&dir).unwrap();
        let theme = json!({
            "id": id, "label": label, "deviceWidth": 480, "deviceHeight": 480,
            "children": [],
        });
        fs::write(dir.join(format!("1_{id}.json")), theme.to_string()).unwrap();
    }

    /// JLD's `config.json`, which keeps the devices as JSON in a string.
    fn jld_devices(&self, devices: &[(&str, Value)]) {
        let devices: serde_json::Map<String, Value> = devices
            .iter()
            .map(|(uid, device)| {
                let mut device = device.clone();
                device["uid"] = json!(uid);
                device["deviceId"] = json!("USB\\VID_33C3&PID_7792\\1");
                (uid.to_string(), device)
            })
            .collect();
        let config = json!({ "deviceConfig": Value::Object(devices).to_string() });
        fs::create_dir_all(self.0.join("jld")).unwrap();
        fs::write(self.0.join("jld/config.json"), config.to_string()).unwrap();
    }

    fn run(&self, fans: bool) -> (Result<Vec<String>, String>, String) {
        let mut said = Vec::new();
        let library = import::library_beside(&self.settings());
        let settings = self.settings();
        let done = import::run(
            &self.folders(),
            &library,
            fans.then_some(settings.as_path()),
            &mut |line| said.push(line),
        );
        (done, said.join("\n"))
    }

    fn saved(&self) -> Settings {
        Settings::parse(&fs::read_to_string(self.settings()).unwrap()).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn device(theme: &str, rotate: i64, brightness: i64) -> Value {
    json!({ "themeId": theme, "rotate": rotate, "brightness": brightness })
}

fn table(uid: &str, theme: &str, rotation: i32, brightness: u8) -> LcdSettings {
    LcdSettings {
        uid: uid.to_owned(),
        theme: Some(theme.to_owned()),
        rotation,
        brightness: Some(brightness),
    }
}

#[test]
fn themes_alone_never_give_a_fan_a_table() {
    let sandbox = Sandbox::new();
    sandbox.theme("jld", "100_aaaa", "One");
    sandbox.jld_devices(&[(FAN_1, device("100_aaaa", 178, 95))]);

    let (done, _) = sandbox.run(false);

    done.unwrap();
    assert!(!sandbox.settings().exists());
    assert_eq!(
        import::library_beside(&sandbox.settings())
            .themes()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn each_fans_theme_rotation_and_brightness_carry_over_by_uid() {
    let sandbox = Sandbox::new();
    sandbox.theme("jld", "100_aaaa", "One");
    sandbox.theme("jld", "200_bbbb", "Two");
    sandbox.jld_devices(&[
        (FAN_1, device("100_aaaa", 170, 95)),
        (FAN_2, device("200_bbbb", 5, 40)),
    ]);
    fs::create_dir_all(sandbox.settings().parent().unwrap()).unwrap();
    fs::write(
        sandbox.settings(),
        "theme = \"aio_theme\"\nbrightness = 70\n",
    )
    .unwrap();

    let (done, _) = sandbox.run(true);

    done.unwrap();
    let saved = sandbox.saved();
    assert_eq!(
        saved.lcds,
        [
            table(FAN_1, "100_aaaa", 350, 95),
            table(FAN_2, "200_bbbb", 185, 40)
        ]
    );
    // The AIO LCD's choices stay.
    assert_eq!(saved.theme.as_deref(), Some("aio_theme"));
    assert_eq!(saved.brightness, 70);
}

#[test]
fn a_table_the_user_has_is_not_overwritten_and_a_second_run_changes_nothing() {
    let sandbox = Sandbox::new();
    sandbox.theme("jld", "100_aaaa", "One");
    sandbox.jld_devices(&[
        (FAN_1, device("100_aaaa", 178, 95)),
        (FAN_2, device("100_aaaa", 0, 50)),
    ]);
    fs::create_dir_all(sandbox.settings().parent().unwrap()).unwrap();
    let mine = format!("[[lcd]]\nuid = \"{FAN_1}\"\nrotation = 3\n");
    fs::write(sandbox.settings(), mine).unwrap();

    sandbox.run(true).0.unwrap();
    let once = fs::read_to_string(sandbox.settings()).unwrap();
    sandbox.run(true).0.unwrap();

    assert_eq!(fs::read_to_string(sandbox.settings()).unwrap(), once);
    let lcds = sandbox.saved().lcds;
    assert_eq!(lcds.len(), 2);
    assert_eq!((lcds[0].rotation, lcds[0].theme.clone()), (3, None));
    // Turned once, by the first run.
    assert_eq!(lcds[1], table(FAN_2, "100_aaaa", 180, 50));
}

/// The first three are what JLD had for three fans, and what showed their
/// pictures upright.
#[test]
fn a_fan_is_turned_half_a_turn_further_than_in_jld() {
    let ours = [170.0, 5.0, 178.0, 0.0, 180.0, 359.6, -5.0].map(import::rotation_from_jld);

    assert_eq!(ours, [350, 185, 358, 180, 0, 180, 175]);
}

#[test]
fn a_fans_theme_is_the_one_from_jld_when_both_folders_use_its_id() {
    let sandbox = Sandbox::new();
    sandbox.theme("vendor", "100_aaaa", "The AIO's");
    sandbox.theme("jld", "100_aaaa", "The fan's");
    sandbox.jld_devices(&[(FAN_1, device("100_aaaa", 0, 100))]);

    sandbox.run(true).0.unwrap();

    let chosen = sandbox.saved().lcds[0].theme.clone().unwrap();
    let library = import::library_beside(&sandbox.settings());
    let themes = library.themes().unwrap();
    let theme = themes.iter().find(|t| t.id == chosen).unwrap();
    assert_eq!(theme.label, "The fan's");
}

#[test]
fn a_fan_whose_theme_did_not_come_across_gets_no_table() {
    let sandbox = Sandbox::new();
    sandbox.theme("jld", "100_aaaa", "One");
    sandbox.jld_devices(&[(FAN_1, device("999_zzzz", 0, 100))]);

    let (done, said) = sandbox.run(true);

    done.unwrap();
    assert!(!sandbox.settings().exists());
    assert!(said.contains(FAN_1) && said.contains("999_zzzz"), "{said}");
}

#[test]
fn a_half_written_jld_config_still_leaves_the_themes() {
    let sandbox = Sandbox::new();
    sandbox.theme("jld", "100_aaaa", "One");
    fs::write(sandbox.0.join("jld/config.json"), "{\"deviceConfig\": \"{").unwrap();

    let (done, _) = sandbox.run(true);

    let why = done.unwrap_err();
    assert!(why.contains("config.json"), "{why}");
    assert!(!sandbox.settings().exists());
    let library = import::library_beside(&sandbox.settings());
    assert_eq!(library.themes().unwrap().len(), 1);
}

#[test]
fn an_unreadable_settings_file_is_left_as_it_is() {
    let sandbox = Sandbox::new();
    sandbox.theme("jld", "100_aaaa", "One");
    sandbox.jld_devices(&[(FAN_1, device("100_aaaa", 0, 100))]);
    fs::create_dir_all(sandbox.settings().parent().unwrap()).unwrap();
    fs::write(sandbox.settings(), "theme = ").unwrap();

    assert!(sandbox.run(true).0.is_err());

    assert_eq!(fs::read_to_string(sandbox.settings()).unwrap(), "theme = ");
}

#[test]
fn the_space_needed_is_said_before_copying_and_too_little_stops_it() {
    let sandbox = Sandbox::new();
    sandbox.theme("jld", "100_aaaa", "One");

    let (done, said) = sandbox.run(false);

    done.unwrap();
    assert!(said.lines().next().unwrap().contains("needs"), "{said}");
    let why = import::enough_space(5_000_000_000, 1_000_000_000).unwrap_err();
    assert!(why.contains("5000 MB") && why.contains("1000 MB"), "{why}");
    import::enough_space(1_000_000, 13_000_000_000).unwrap();
    // Nothing to copy needs no room.
    import::enough_space(0, 1_000).unwrap();
}

#[test]
fn no_vendor_folder_is_an_error_that_names_them() {
    let sandbox = Sandbox::new();

    let why = sandbox.run(false).0.unwrap_err();

    assert!(why.contains("vendor") && why.contains("jld"), "{why}");
    assert!(!import::library_beside(&sandbox.settings()).import_finished());
}
