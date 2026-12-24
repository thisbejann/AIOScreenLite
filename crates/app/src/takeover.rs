//! Giving the fan LCDs their `[[lcd]]` tables, when the user asks for it in
//! the settings window: from what Jungle Leopard Display (JLD) has for them,
//! and with the defaults for the rest. A table makes the player open that
//! fan's port, so nothing here runs without the click.

use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use aioscreen_player::import::{self, VendorFolders};
use aioscreen_theme::Library;

use crate::engine::NewFans;
use crate::model::{SettingsModel, Target};

/// A fan answers in about a second, and gives up on its own after three.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

/// Whether JLD has settings and Themes to bring along.
pub fn from_jld(folders: &VendorFolders) -> bool {
    folders.jld.join("config.json").is_file() && folders.jld.join("themes").is_dir()
}

/// Copies JLD's Themes and writes the tables. `look` is the answer of
/// [`Engine::look_for_fans`](crate::engine::Engine::look_for_fans): while
/// another program holds a fan, nothing is copied or written. Returns what the
/// user should know about the fans added, if anything. The copy takes a while, so not on the UI thread.
pub fn run(
    look: &Receiver<NewFans>,
    folders: Option<&VendorFolders>,
    library: &Library,
    settings: &Path,
) -> Result<Option<String>, String> {
    let found = look
        .recv_timeout(ANSWER_WITHIN)
        .map_err(|_| "A fan did not answer. Unplug it, plug it back in and try again.")?;
    if !found.held.is_empty() {
        return Err(format!(
            "Another program still uses {}. Close Jungle Leopard Display from its tray icon, \
             then try again.",
            match found.held.len() {
                1 => "a fan".to_owned(),
                n => format!("{n} fans"),
            }
        ));
    }
    if found.uids.is_empty() {
        return Err(match found.failed.first() {
            Some(why) => format!("No fan answered ({why}). Try again."),
            None => "No new fan was found.".to_owned(),
        });
    }
    let folders = folders.filter(|folders| from_jld(folders));
    if let Some(folders) = folders {
        import::run(folders, library, Some(settings), &mut |_| {})?;
    }
    let mut model = SettingsModel::load(settings);
    let bare = |uid: &&String| model.of(&Target::Fan((*uid).clone())).is_none();
    let bare = found.uids.iter().filter(bare).count();
    model.add_fans(&found.uids)?;
    Ok(folders.filter(|_| bare > 0).map(|_| {
        let (fans, play) = match bare {
            1 => ("1 fan".to_owned(), "It plays"),
            n => (format!("{n} fans"), "They play"),
        };
        format!(
            "{fans} had no Theme to bring along from Jungle Leopard Display. \
             {play} the first Theme that fits."
        )
    }))
}
