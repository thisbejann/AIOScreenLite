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
use crate::model::SettingsModel;

/// A fan answers in about a second, and gives up on its own after three.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

/// Whether JLD has settings and Themes to bring along.
pub fn from_jld(folders: &VendorFolders) -> bool {
    folders.jld.join("config.json").is_file() && folders.jld.join("themes").is_dir()
}

/// Copies JLD's Themes and writes the tables. `look` is the answer of
/// [`Engine::look_for_fans`](crate::engine::Engine::look_for_fans): while
/// another program holds a fan, nothing is copied or written. Returns the vendor
/// files that could not be copied. This takes a while, so not on the UI thread.
pub fn run(
    look: &Receiver<NewFans>,
    folders: Option<&VendorFolders>,
    library: &Library,
    settings: &Path,
) -> Result<Vec<String>, String> {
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
    let left_out = match folders.filter(|folders| from_jld(folders)) {
        Some(folders) => import::run(folders, library, Some(settings), &mut |_| {})?,
        None => Vec::new(),
    };
    SettingsModel::load(settings).add_fans(&found.uids)?;
    Ok(left_out)
}
