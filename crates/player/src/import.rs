//! Bringing over what the two vendor apps have (ADR 0007): their Themes into
//! our library, and, only when asked, each fan LCD's choices in JLD into an
//! `[[lcd]]` table. A table makes the player open that fan's port, so writing
//! one is never done on its own.

use std::fs;
use std::path::{Path, PathBuf};

use aioscreen_lcd::FAN_USB_PID;
use aioscreen_theme::{ImportPlan, Library};
use serde_json::Value;

use crate::{LcdSettings, Settings};

/// Left free beyond what the copy needs.
const SPARE_BYTES: u64 = 200_000_000;

/// The index of JLD in [`VendorFolders::list`].
const JLD: usize = 1;

/// The vendor apps' data folders, which are only read.
#[derive(Clone, Debug)]
pub struct VendorFolders {
    /// The Vendor App's.
    pub vendor_app: PathBuf,
    pub jld: PathBuf,
}

impl VendorFolders {
    /// Where the two apps keep their data, under `%APPDATA%`.
    pub fn installed() -> Option<Self> {
        let appdata = PathBuf::from(std::env::var_os("APPDATA")?);
        Some(Self {
            vendor_app: appdata.join("LOVINGCOOL_MONITOR_INTERNAL"),
            jld: appdata.join("Jungle_Leopard_Display"),
        })
    }

    /// Whether either has Themes to take.
    pub fn found(&self) -> bool {
        self.list().iter().any(|dir| dir.join("themes").is_dir())
    }

    fn list(&self) -> [PathBuf; 2] {
        [self.vendor_app.clone(), self.jld.clone()]
    }
}

/// Our library: `library` beside the settings file.
pub fn library_beside(settings: &Path) -> Library {
    let dir = settings.parent().unwrap_or(Path::new("."));
    Library::new(dir.join("library"))
}

/// `%APPDATA%\AIOScreenLite\library`.
pub fn default_library() -> Option<Library> {
    Settings::default_path().map(|settings| library_beside(&settings))
}

/// How far we turn a fan's picture for the `rotate` JLD saved. Both are
/// degrees clockwise, applied on top of the 180 degrees a fan reports. That
/// JLD counts from there too is not yet checked on a fan (#62); this is the
/// only place to change if it does not.
pub fn rotation_from_jld(rotate: f64) -> i32 {
    (rotate.round() as i64).rem_euclid(360) as i32
}

/// Fails unless `needed` bytes fit in `free`, with some to spare.
pub fn enough_space(needed: u64, free: u64) -> Result<(), String> {
    if needed == 0 || needed.saturating_add(SPARE_BYTES) <= free {
        return Ok(());
    }
    Err(format!(
        "not enough disk space: the copy needs {} and {} is free. Free some space and \
         run the import again",
        megabytes(needed),
        megabytes(free)
    ))
}

fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1_000_000))
}

/// Copies the Themes of `folders` into `library`, then, with `fans`, adds a
/// table to that settings file for each fan JLD knows that has none. `say`
/// takes one line of progress or one problem at a time, the first of them
/// before anything is copied. Returns the vendor files it had to leave out.
pub fn run(
    folders: &VendorFolders,
    library: &Library,
    fans: Option<&Path>,
    say: &mut dyn FnMut(String),
) -> Result<Vec<String>, String> {
    if !folders.found() {
        return Err(format!(
            "no vendor Themes to import: neither {} nor {} has a themes folder",
            folders.vendor_app.display(),
            folders.jld.display()
        ));
    }
    let plan = library
        .plan_import(&folders.list())
        .map_err(|e| e.to_string())?;
    let needed = plan.bytes_needed();
    let free = crate::sysdirs::free_bytes(library.root());
    say(format!(
        "the import needs {} ({} new Themes) in {}{}",
        megabytes(needed),
        plan.themes(),
        library.root().display(),
        free.map_or_else(String::new, |free| format!(", {} free", megabytes(free)))
    ));
    if let Some(free) = free {
        enough_space(needed, free)?;
    }
    let tables = fans.map(|settings| (settings, FanTables::read(folders, &plan)));
    let done = library.import(plan).map_err(|e| e.to_string())?;
    done.problems.iter().cloned().for_each(&mut *say);
    say(format!(
        "copied {} Themes and {} media files ({})",
        done.themes,
        done.files,
        megabytes(done.bytes)
    ));
    // Themes first: a table names a Theme the library must already have.
    if let Some((settings, tables)) = tables {
        tables?.add_to(settings, library, say)?;
    }
    Ok(done.problems)
}

/// What JLD last did with one fan.
struct JldFan {
    uid: String,
    /// The Theme it plays in JLD, and its id in our library if it has one.
    theme: Option<(String, Option<String>)>,
    rotation: i32,
    brightness: u8,
}

struct FanTables(Vec<JldFan>);

impl FanTables {
    /// JLD keeps its devices as JSON inside a string of its `config.json`.
    fn read(folders: &VendorFolders, plan: &ImportPlan) -> Result<Self, String> {
        let path = folders.jld.join("config.json");
        let bad = |why: String| {
            format!(
                "cannot read the fans from {}: {why}. Close Jungle Leopard Display \
                 and run the import again",
                path.display()
            )
        };
        let text = fs::read_to_string(&path).map_err(|e| bad(e.to_string()))?;
        let config: Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        let devices = config["deviceConfig"]
            .as_str()
            .ok_or_else(|| bad("it has no deviceConfig".into()))?;
        let devices: Value = serde_json::from_str(devices).map_err(|e| bad(e.to_string()))?;
        let fan_id = format!("PID_{FAN_USB_PID:04X}");
        let fans = devices
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, device)| {
                device["deviceId"]
                    .as_str()
                    .is_some_and(|id| id.to_ascii_uppercase().contains(&fan_id))
            })
            .filter_map(|(key, device)| {
                let uid = device["uid"].as_str().unwrap_or(key);
                let theme = device["themeId"].as_str().filter(|id| !id.is_empty());
                (!uid.is_empty()).then(|| JldFan {
                    uid: uid.to_owned(),
                    theme: theme.map(|id| (id.to_owned(), plan.id_of(JLD, id).map(str::to_owned))),
                    rotation: rotation_from_jld(device["rotate"].as_f64().unwrap_or(0.0)),
                    brightness: device["brightness"]
                        .as_f64()
                        .map_or(100, |b| b.round().clamp(0.0, 100.0) as u8),
                })
            })
            .collect();
        Ok(Self(fans))
    }

    fn add_to(
        self,
        path: &Path,
        library: &Library,
        say: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        let unchanged = |why: String| format!("{} is left as it is: {why}", path.display());
        let mut settings = match fs::read_to_string(path) {
            Ok(text) => Settings::parse(&text).map_err(unchanged)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(err) => return Err(unchanged(err.to_string())),
        };
        let themes = library.themes().map_err(|e| e.to_string())?;
        let mut added = 0;
        if self.0.is_empty() {
            say("Jungle Leopard Display has no fan LCD to carry over".to_owned());
        }
        for fan in self.0 {
            let uid = fan.uid;
            if settings.lcds.iter().any(|lcd| lcd.uid == uid) {
                say(format!("fan {uid} keeps the settings it has"));
                continue;
            }
            let theme = match fan.theme {
                None => None,
                Some((_, Some(id))) if themes.iter().any(|theme| theme.id == id) => Some(id),
                Some((jld, _)) => {
                    say(format!(
                        "fan {uid} is not added: its Theme {jld} is not in the library"
                    ));
                    continue;
                }
            };
            say(format!(
                "fan {uid}: Theme {}, rotation {}, brightness {}",
                theme.as_deref().unwrap_or("(the first that fits)"),
                fan.rotation,
                fan.brightness
            ));
            settings.lcds.push(LcdSettings {
                uid,
                theme,
                rotation: fan.rotation,
                brightness: Some(fan.brightness),
            });
            added += 1;
        }
        if added > 0 {
            settings
                .save(path)
                .map_err(|e| format!("cannot save {}: {e}", path.display()))?;
        }
        Ok(())
    }
}
