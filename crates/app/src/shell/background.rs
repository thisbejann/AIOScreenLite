//! The Background's side of the Theme Editor window: the file dialog behind
//! **Background…**, the still frame slider and the Frame Cache progress bar.

use aioscreen_player::PreviewPhase;
use aioscreen_theme::{PICTURE_EXTENSIONS, VIDEO_EXTENSIONS};
use aioscreenlite::editor::{import_background, Imported};
use aioscreenlite::ui::{EditorWindow, InspectorState};
use slint::ComponentHandle;

use super::with_app;

/// Where a new Background is on its way into the Theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Import {
    Idle,
    /// The file dialog is open.
    Choosing,
    Copying,
}

/// Asks for a picture or video and makes it the open Theme's Background. The
/// dialog, the copy and the check run on a thread of their own.
pub(super) fn choose() {
    let Some((serial, library, ffmpeg)) = with_app(|app| {
        let editor = app.editor.as_mut().filter(|e| e.import == Import::Idle)?;
        editor.import = Import::Choosing;
        editor.sync(&app.shown);
        Some((editor.serial, app.library.clone(), app.ffmpeg.clone()))
    })
    .flatten() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("background-import".into())
        .spawn(move || {
            let all = [PICTURE_EXTENSIONS, VIDEO_EXTENSIONS].concat();
            let picked = rfd::FileDialog::new()
                .set_title("Choose a Background")
                .add_filter("Pictures and videos", &all)
                .pick_file();
            let imported = picked.map(|source| {
                let _ = slint::invoke_from_event_loop(move || copying(serial));
                import_background(&library, &source, ffmpeg.as_deref())
            });
            let _ = slint::invoke_from_event_loop(move || apply(serial, imported));
        });
    if let Err(why) = spawned {
        apply(serial, Some(Err(why.to_string())));
    }
}

fn copying(serial: u64) {
    with_app(|app| {
        if let Some(editor) = app.editor.as_mut().filter(|e| e.serial == serial) {
            editor.import = Import::Copying;
            editor.problem.clear();
            editor.sync(&app.shown);
        }
    });
}

/// Puts what was imported into the editor that asked for it; `None` when the
/// dialog was cancelled.
fn apply(serial: u64, imported: Option<Imported>) {
    with_app(|app| {
        let Some(editor) = app.editor.as_mut().filter(|e| e.serial == serial) else {
            // It closed meanwhile: nothing will refer to the copy.
            if let Some(Ok((relative, _))) = imported {
                let _ = std::fs::remove_file(app.library.media_path(&relative));
            }
            return;
        };
        editor.import = Import::Idle;
        match imported {
            Some(Ok((relative, size))) => {
                if editor.session.set_background(&relative, size) {
                    return app.editor_changed();
                }
            }
            Some(Err(why)) => editor.problem = format!("The Background was not changed: {why}"),
            None => {}
        }
        editor.sync(&app.shown);
    });
}

/// The still frame slider moved: only the canvas changes, not the document.
pub(super) fn choose_still(frame: usize) {
    with_app(|app| {
        if let Some(editor) = &mut app.editor {
            if editor.session.set_still_frame(frame) {
                // "Saved" no longer holds.
                editor.note.clear();
                editor.redraw();
            }
            editor.sync(&app.shown);
        }
    });
}

/// The still frame slider and the progress bar. The canvas and the LCD's
/// player share one build of a Frame Cache, and only the one building it
/// knows how far it is.
pub(super) fn sync(
    ui: &EditorWindow,
    still: usize,
    frames: usize,
    canvas: Option<Option<f64>>,
    player: Option<&PreviewPhase>,
) {
    let state = ui.global::<InspectorState>();
    let last = frames.saturating_sub(1);
    state.set_still_frames(i32::try_from(frames).unwrap_or(i32::MAX));
    state.set_still_frame(i32::try_from(still.min(last)).unwrap_or(i32::MAX));
    let player = match player {
        Some(PreviewPhase::Building(share)) => Some(*share),
        _ => None,
    };
    ui.set_building(canvas.is_some() || player.is_some());
    let share = canvas.flatten().or(player.flatten());
    ui.set_build_fraction(share.map_or(-1.0, |share| share as f32));
    ui.set_build_label(match share {
        Some(share) => format!("Preparing video… {:.0}%", share * 100.0).into(),
        None => "Preparing video…".into(),
    });
}
