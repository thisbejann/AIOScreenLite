//! The Theme Editor's side of the tray app: its window, the canvas thread
//! and what it asks of the player. The edits themselves are in
//! [`aioscreenlite::editor`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aioscreen_lcd::DeviceInfo;
use aioscreen_player::{
    panel_marks, Bounds, PreviewPhase, Rotation, Settings, ThemeWatch, VideoOptions, PREVIEW_EVERY,
};
use aioscreen_theme::{EditError, Theme, ThemeDocument, Toward};
use aioscreenlite::canvas::{Canvas, CanvasEnv, Frame};
use aioscreenlite::editor::{DiskChange, ItemBox, Session};
use aioscreenlite::engine::{Status, EDITABLE_SIZE};
use aioscreenlite::model::SettingsModel;
use aioscreenlite::recycle::recycle;
use aioscreenlite::ui::{
    EditorBox, EditorDialog, EditorGuide, EditorLayer, EditorPanel, EditorRect, EditorWindow,
};
use slint::{CloseRequestResponse, ComponentHandle};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use super::background::{self, Import};
use super::inspector::{self, Column};
use super::{message, run_in_app, sync, with_app, App};

const NO_LCD: &str = "The LCD has not answered yet; try again in a moment.";

/// The Theme Editor while its window is open: dropped with it, which ends
/// the canvas thread and the folder watch.
pub(super) struct Editor {
    /// Tells this editor from one opened after it, for work that ends later.
    pub(super) serial: u64,
    /// A new Background being chosen or copied.
    pub(super) import: Import,
    /// What the canvas last said of the Background: the frames a still can be
    /// chosen from, and the Frame Cache build under way.
    frames_of_background: usize,
    building: Option<Option<f64>>,
    pub(super) ui: EditorWindow,
    pub(super) session: Session,
    canvas: Canvas,
    device: DeviceInfo,
    /// The newest frame this editor's canvas drew and the window has not
    /// shown yet. A slot, not a queue: a frame that arrives while the app is
    /// busy is replaced by the next one. Its own, so a closed editor's last
    /// frame cannot land in the next.
    frames: Arc<Mutex<Option<Frame>>>,
    /// The Items' boxes in the newest frame the canvas drew.
    boxes: Vec<ItemBox>,
    /// The inspector column.
    pub(super) column: Column,
    /// What the last action did, shown in the toolbar until the next edit.
    pub(super) note: String,
    pub(super) problem: String,
    /// What the answer to "Save your changes?" leads to.
    after: After,
    /// The settings' `theme`: "In use" when it is this one.
    chosen: Option<String>,
    /// "Use this Theme" was pressed, so a save that makes an Edited Copy
    /// moves the choice to the copy.
    used: bool,
    /// When the player was last sent the document, and the timer that sends
    /// the newest one once the gap has passed.
    sent: Option<Instant>,
    send_later: slint::Timer,
    /// Kept alive: a change in the Themes folder tells the editor to look at
    /// its file.
    _watch: Option<ThemeWatch>,
}

/// What closing the editor is for.
#[derive(Clone)]
enum After {
    Close,
    Quit,
    /// Another Theme's Edit button was pressed.
    Open(String),
    /// The picker's New Theme button was pressed.
    New,
}

fn rect(b: Bounds) -> EditorRect {
    EditorRect {
        x: b.left as f32,
        y: b.top as f32,
        w: b.width as f32,
        h: b.height as f32,
    }
}

/// What the LCD hides of `theme`'s canvas with these settings, in the
/// Theme's own pixels.
fn panel_of(theme: &Theme, device: &DeviceInfo, settings: &Settings) -> EditorPanel {
    let Some(screen) = settings.screen(device) else {
        return EditorPanel::default();
    };
    let marks = panel_marks(device, screen);
    let ratio = f64::from(theme.width) / f64::from(device.canvas_size().0);
    let scaled = |b: Bounds| {
        rect(Bounds {
            left: b.left * ratio,
            top: b.top * ratio,
            width: b.width * ratio,
            height: b.height * ratio,
        })
    };
    EditorPanel {
        shown: true,
        cut: scaled(marks.cut),
        margin: scaled(marks.margin),
        hole_x: (marks.hole.0 * ratio) as f32,
        hole_y: (marks.hole.1 * ratio) as f32,
    }
}

fn box_rows(boxes: &[ItemBox], selected: &[String]) -> Vec<EditorBox> {
    boxes
        .iter()
        .map(|b| EditorBox {
            id: b.id.clone().into(),
            label: b.label.clone().into(),
            x: b.bounds.left as f32,
            y: b.bounds.top as f32,
            w: b.bounds.width as f32,
            h: b.bounds.height as f32,
            selected: selected.contains(&b.id),
            placeholder: b.placeholder,
        })
        .collect()
}

impl Editor {
    /// Puts the session's state into the window.
    pub(super) fn sync(&self, status: &Status) {
        let ui = &self.ui;
        let session = &self.session;
        let theme = session.theme();
        ui.set_theme_label(theme.label.clone().into());
        ui.set_file_label(session.saved_label().into());
        ui.set_in_use(self.chosen.as_deref() == Some(theme.id.as_str()));
        ui.set_dirty(session.unsaved());
        ui.set_can_save(session.can_save());
        ui.set_importing(self.import != Import::Idle);
        ui.set_can_undo(session.can_undo());
        ui.set_can_redo(session.can_redo());
        ui.set_disk_changed(session.conflict());
        ui.set_problem(self.problem.clone().into());
        ui.set_status(self.status_line(status).into());
        let selected = session.selection();
        ui.set_selected_count(selected.len() as i32);
        ui.set_marquee(session.marquee().map(rect).unwrap_or_default());
        let guides = session.guides().iter().map(|g| EditorGuide {
            vertical: g.vertical,
            at: g.at as f32,
        });
        sync(ui.get_guides(), guides.collect(), |m| ui.set_guides(m));
        let layers: Vec<EditorLayer> = session
            .layers()
            .into_iter()
            .map(|l| EditorLayer {
                selected: selected.contains(&l.id),
                id: l.id.into(),
                label: l.label.into(),
                placeholder: l.placeholder,
            })
            .collect();
        sync(ui.get_layers(), layers, |m| ui.set_layers(m));
        sync(ui.get_boxes(), box_rows(&self.boxes, selected), |m| {
            ui.set_boxes(m)
        });
        self.column.sync(ui, session.inspector());
        background::sync(
            ui,
            session.still_frame(),
            self.frames_of_background,
            self.building,
            status.preview.as_ref().map(|p| &p.phase),
        );
    }

    fn status_line(&self, status: &Status) -> String {
        if self.import == Import::Copying {
            return "Copying the Background…".into();
        }
        // What the last action did comes first: a save says what it left out.
        if !self.note.is_empty() {
            return self.note.clone();
        }
        if let Some(preview) = &status.preview {
            if matches!(
                preview.phase,
                PreviewPhase::Building(_) | PreviewPhase::Failed(_)
            ) {
                return format!("LCD: {}", preview.describe());
            }
        }
        if self.session.unsaved() {
            "Unsaved changes".into()
        } else {
            String::new()
        }
    }

    /// Asks the canvas for a frame of the document as it now is.
    pub(super) fn redraw(&self) {
        self.canvas
            .draw(self.session.theme().clone(), self.session.still_frame());
    }

    /// Brings the window back in front of the others.
    fn raise(&self) {
        self.ui.window().set_minimized(false);
        let _ = self.ui.show();
        let title: Vec<u16> = format!(
            "AIOScreenLite Theme Editor · {}",
            self.session.theme().label
        )
        .encode_utf16()
        .chain(Some(0))
        .collect();
        // SAFETY: the title is NUL-terminated; a null handle is ignored.
        unsafe {
            wm::SetForegroundWindow(wm::FindWindowW(std::ptr::null(), title.as_ptr()));
        }
    }
}

impl App {
    /// Shows the canvas thread's newest frame.
    fn show_frame(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let frame = editor.frames.lock().unwrap().take();
        if let Some(frame) = frame {
            editor.ui.set_canvas(slint::Image::from_rgb8(frame.pixels));
            editor.boxes = frame.boxes;
            editor.frames_of_background = frame.frames;
            editor.building = frame.building;
            editor.sync(&self.shown);
        }
    }

    /// The document changed: the LCD and the canvas draw it, and the window
    /// shows what is now selected, saved and undoable.
    pub(super) fn editor_changed(&mut self) {
        self.editor_send_preview();
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.note.clear();
        editor.problem.clear();
        editor.redraw();
        editor.sync(&self.shown);
    }

    /// Sends the player the document, at most every [`PREVIEW_EVERY`]: a
    /// drag changes it far more often than the LCD redraws.
    fn editor_send_preview(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let wait = editor.sent.map_or(Duration::ZERO, |at| {
            PREVIEW_EVERY.saturating_sub(at.elapsed())
        });
        if wait.is_zero() {
            editor.send_later.stop();
            editor.sent = Some(Instant::now());
            self.engine.preview(editor.session.theme().clone());
        } else if !editor.send_later.running() {
            editor
                .send_later
                .start(slint::TimerMode::SingleShot, wait, || {
                    run_in_app(App::editor_send_preview)
                });
        }
    }

    /// The settings changed: the canvas follows "hide camera hole", as the
    /// LCD does.
    pub(super) fn editor_settings_saved(&mut self) {
        if let Some(editor) = &mut self.editor {
            let settings = SettingsModel::load(&self.settings_path);
            editor
                .canvas
                .set_screen(settings.settings().screen(&editor.device));
            editor.chosen = settings.settings().theme.clone();
            editor.ui.set_panel(panel_of(
                editor.session.theme(),
                &editor.device,
                settings.settings(),
            ));
            editor.sync(&self.shown);
        }
    }

    /// Runs an edit on the open session; `f` says whether the document
    /// changed.
    pub(super) fn editor_edit(&mut self, f: impl FnOnce(&mut Session, &[ItemBox]) -> bool) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if f(&mut editor.session, &editor.boxes) {
            self.editor_changed();
        } else {
            editor.sync(&self.shown);
        }
    }

    /// An edit of the selection, which may be refused in part: the toolbar
    /// then says why.
    fn editor_try(&mut self, f: impl FnOnce(&mut Session) -> Result<bool, EditError>) {
        let mut refused = None;
        self.editor_edit(|s, _| match f(s) {
            Ok(changed) => changed,
            Err(why) => {
                refused = Some(why);
                true
            }
        });
        if let (Some(why), Some(editor)) = (refused, &mut self.editor) {
            editor.problem = why.to_string();
            editor.sync(&self.shown);
        }
    }

    fn editor_copy(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.note = match editor.session.copy() {
            0 => return,
            1 => "Copied 1 Item".into(),
            n => format!("Copied {n} Items"),
        };
        editor.sync(&self.shown);
    }

    /// Cancel and Reload: the file as it is on disk replaces the document.
    fn editor_reload(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let failed = editor.session.reload().err();
        self.editor_changed();
        if let (Some(why), Some(editor)) = (failed, &mut self.editor) {
            editor.problem = format!("Cannot read the Theme again: {why}");
            editor.sync(&self.shown);
        }
    }

    /// Saves the document and the picture of it the Theme picker shows.
    /// False when it did not save.
    fn editor_save(&mut self) -> bool {
        let Some(editor) = &mut self.editor else {
            return false;
        };
        // Nothing to save: a Vendor Theme must not grow a copy nobody edited.
        if !editor.session.can_save() {
            return true;
        }
        let picture = editor
            .canvas
            .picture(editor.session.theme().clone(), editor.session.still_frame());
        // Only the card picture was to change, and there is none.
        if let (false, Err(why)) = (editor.session.dirty(), &picture) {
            editor.problem = format!("Not saved: {why}");
            editor.sync(&self.shown);
            return false;
        }
        let before = editor.session.theme().id.clone();
        let result = editor
            .session
            .save(self.library.root(), picture.as_deref().ok());
        let saved = result.is_ok();
        let mut move_choice_to = None;
        match result {
            Ok(done) => {
                if done.copied && editor.used && editor.chosen.as_ref() == Some(&before) {
                    move_choice_to = Some(editor.session.theme().id.clone());
                }
                editor.problem.clear();
                editor.note = if done.copied {
                    format!("Saved as \"{}\"", done.label)
                } else {
                    "Saved".into()
                };
                if let Err(why) = picture {
                    editor.note += &format!("; the card picture was not updated: {why}");
                }
            }
            Err(why) => editor.problem = format!("Not saved: {why}"),
        }
        editor.sync(&self.shown);
        if saved {
            // The copy's name and id are new; the LCD shows the same picture.
            self.editor_send_preview();
        }
        if let Some(id) = move_choice_to {
            self.choose_theme(&id);
        }
        saved
    }

    /// "Use this Theme": the LCD plays it once the editor closes.
    fn editor_use(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.used = true;
        let id = editor.session.theme().id.clone();
        self.choose_theme(&id);
    }

    fn editor_rename(&mut self, name: &str) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match editor.session.rename(name) {
            Ok(()) => {
                editor.ui.set_dialog(EditorDialog::None);
                self.editor_changed();
            }
            Err(why) => editor.ui.set_rename_problem(why.to_string().into()),
        }
    }

    /// The Theme Editor on a new blank Theme, asking about unsaved edits
    /// before it is made.
    fn new_theme(&mut self) -> Result<(), String> {
        if self.editor_asks(After::New) {
            return Ok(());
        }
        // Checked first: a window that will not open leaves no stray Theme.
        if self.engine.status().device.is_none() {
            return Err(NO_LCD.into());
        }
        let (width, height) = EDITABLE_SIZE;
        let path = self
            .library
            .create_theme(width, height)
            .map_err(|e| e.to_string())?;
        let id = ThemeDocument::open(path)
            .map_err(|e| e.to_string())?
            .theme()
            .id
            .clone();
        self.open_editor(Some(&id))
    }

    fn editor_disk_changed(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match editor.session.disk_changed() {
            DiskChange::None => {}
            DiskChange::Reloaded => {
                self.editor_changed();
                if let Some(editor) = &mut self.editor {
                    editor.note = "Reloaded: the file changed on disk".into();
                    editor.sync(&self.shown);
                }
            }
            DiskChange::Conflict => editor.sync(&self.shown),
        }
    }

    /// Shows "Save your changes?" when there is something to lose; `after`
    /// happens once it is answered. False when there is nothing to ask.
    fn editor_asks(&mut self, after: After) -> bool {
        let Some(editor) = &mut self.editor else {
            return false;
        };
        if !editor.session.unsaved() {
            return false;
        }
        editor.after = after;
        editor.raise();
        editor.ui.set_dialog(EditorDialog::Unsaved);
        true
    }

    /// Ends the Edit Preview and drops the editor with its window.
    fn close_editor(&mut self) {
        if let Some(editor) = self.editor.take() {
            let _ = editor.ui.hide();
            self.engine.end_preview();
        }
    }

    fn open_editor(&mut self, theme_id: Option<&str>) -> Result<(), String> {
        if let Some(editor) = &self.editor {
            match theme_id {
                Some(id) if id != editor.session.theme().id => {
                    if self.editor_asks(After::Open(id.to_owned())) {
                        return Ok(());
                    }
                    self.close_editor();
                }
                _ => {
                    editor.raise();
                    return Ok(());
                }
            }
        }
        let status = self.engine.status();
        let device = status.device.clone().ok_or(NO_LCD)?;
        let id = theme_id.unwrap_or(&status.theme_id);
        let path = self.library.theme_file(id).map_err(|e| e.to_string())?;
        let session = Session::open(&path).map_err(|e| e.to_string())?;
        let settings = SettingsModel::load(&self.settings_path);
        let env = CanvasEnv {
            library: self.library.clone(),
            readings: self.engine.readings(),
            screen: settings.settings().screen(&device),
            device: device.clone(),
            video: VideoOptions {
                rotation: Rotation::NONE,
                ffmpeg: self.ffmpeg.clone(),
                cache_root: self.cache_root.clone(),
                cache_limit_bytes: settings.settings().cache_limit_bytes(),
                fps: settings.settings().fps,
            },
        };
        let frames = Arc::new(Mutex::new(None));
        let slot = frames.clone();
        let canvas = Canvas::start(env, move |frame| {
            *slot.lock().unwrap() = Some(frame);
            let _ = slint::invoke_from_event_loop(|| run_in_app(App::show_frame));
        });
        let ui = EditorWindow::new().map_err(|e| e.to_string())?;
        ui.set_scheme(self.scheme);
        let (width, height) = (session.theme().width, session.theme().height);
        ui.set_canvas_w(width as f32);
        ui.set_canvas_h(height as f32);
        wire(&ui);
        ui.set_panel(panel_of(session.theme(), &device, settings.settings()));
        inspector::wire(&ui);
        let watch = ThemeWatch::start(&self.library, || {
            let _ = slint::invoke_from_event_loop(|| run_in_app(App::editor_disk_changed));
        })
        .ok();
        ui.show().map_err(|e| e.to_string())?;
        static OPENED: AtomicU64 = AtomicU64::new(0);
        self.editor = Some(Editor {
            serial: OPENED.fetch_add(1, Ordering::Relaxed),
            import: Import::Idle,
            frames_of_background: 1,
            building: None,
            ui,
            session,
            canvas,
            device,
            frames,
            boxes: Vec::new(),
            column: Column::default(),
            note: String::new(),
            problem: String::new(),
            after: After::Close,
            chosen: settings.settings().theme.clone(),
            used: false,
            sent: None,
            send_later: slint::Timer::default(),
            _watch: watch,
        });
        self.editor_changed();
        Ok(())
    }
}

/// Opens the editor on a Theme, or on the one the LCD is playing.
pub(super) fn open(theme_id: Option<String>) {
    let opened = with_app(|app| app.open_editor(theme_id.as_deref()));
    if let Some(Err(why)) = opened {
        message(&format!("The Theme Editor would not open: {why}"), false);
    }
}

/// The picker's New Theme button.
pub(super) fn new_theme() {
    let made = with_app(App::new_theme);
    if let Some(Err(why)) = made {
        message(&format!("No new Theme: {why}"), false);
    }
}

/// "Delete" was confirmed: the file goes to the Recycle Bin and the editor
/// closes, with nothing to ask about.
fn delete() {
    let Some(path) = with_app(|app| {
        let editor = app.editor.as_ref()?;
        editor.ui.set_dialog(EditorDialog::None);
        Some(editor.session.path().to_owned())
    })
    .flatten() else {
        return;
    };
    // Not inside the app's borrow: Windows may show a box of its own.
    let result = recycle(&path);
    with_app(|app| match result {
        // Windows' box has no owner window, so another Theme may have been
        // opened behind it: that editor stays.
        Ok(()) => {
            if app
                .editor
                .as_ref()
                .is_some_and(|e| e.session.path() == path)
            {
                app.close_editor();
            }
        }
        Err(why) => {
            if let Some(editor) = &mut app.editor {
                editor.problem = format!("Not deleted: {why}");
                editor.sync(&app.shown);
            }
        }
    });
}

/// Quit, from the tray: unsaved edits are asked about first.
pub(super) fn quit() {
    if with_app(|app| app.editor_asks(After::Quit)) != Some(true) {
        let _ = slint::quit_event_loop();
    }
}

/// Closes the editor once the callback that asked has returned: its window
/// is freed while it is closed.
fn close_later() {
    let _ = slint::invoke_from_event_loop(|| {
        with_app(App::close_editor);
    });
}

/// "Save your changes?" was answered with Save (and it saved) or Discard.
fn answered() {
    let _ = slint::invoke_from_event_loop(|| {
        let after = with_app(|app| app.editor.as_ref().map(|e| e.after.clone())).flatten();
        match after {
            Some(After::Close) => {
                with_app(App::close_editor);
            }
            Some(After::Quit) => {
                let _ = slint::quit_event_loop();
            }
            Some(After::Open(id)) => {
                with_app(App::close_editor);
                open(Some(id));
            }
            Some(After::New) => {
                with_app(App::close_editor);
                new_theme();
            }
            None => {}
        }
    });
}

fn wire(ui: &EditorWindow) {
    ui.on_save(|| {
        with_app(App::editor_save);
    });
    ui.on_cancel(|| {
        with_app(App::editor_reload);
    });
    ui.on_reload(|| {
        with_app(App::editor_reload);
    });
    ui.on_undo(|| {
        with_app(|app| app.editor_edit(|s, _| s.undo()));
    });
    ui.on_redo(|| {
        with_app(|app| app.editor_edit(|s, _| s.redo()));
    });
    ui.on_select_layer(|id, ctrl| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                if ctrl {
                    s.toggle(&id);
                } else {
                    s.select(Some(id.to_string()));
                }
                false
            })
        });
    });
    ui.on_deselect(|| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                s.release();
                s.select(None);
                false
            })
        });
    });
    ui.on_canvas_press(|x, y, ctrl, handle| {
        with_app(|app| {
            app.editor_edit(|s, boxes| {
                let at = (f64::from(x), f64::from(y));
                s.press(boxes, at, ctrl, f64::from(handle));
                false
            })
        });
    });
    ui.on_canvas_drag(|x, y, snap| {
        with_app(|app| {
            app.editor_edit(|s, _| s.drag_to(f64::from(x), f64::from(y), f64::from(snap)))
        });
    });
    ui.on_duplicate(|| {
        with_app(|app| app.editor_try(Session::duplicate));
    });
    ui.on_paste(|| {
        with_app(|app| app.editor_try(Session::paste));
    });
    ui.on_remove_items(|| {
        with_app(|app| app.editor_try(Session::delete));
    });
    ui.on_copy(|| {
        with_app(App::editor_copy);
    });
    ui.on_bring_forward(|| {
        with_app(|app| app.editor_edit(|s, _| s.reorder(Toward::Front)));
    });
    ui.on_send_back(|| {
        with_app(|app| app.editor_edit(|s, _| s.reorder(Toward::Back)));
    });
    ui.on_move_layer(|id, row| {
        with_app(|app| app.editor_edit(|s, _| s.move_layer(&id, row.max(0) as usize)));
    });
    ui.on_canvas_release(|| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                s.release();
                false
            })
        });
    });
    ui.on_nudge(|dx, dy| {
        with_app(|app| app.editor_edit(|s, _| s.nudge(dx, dy)));
    });
    ui.on_keep_mine(|| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                s.keep_mine();
                false
            })
        });
    });
    ui.on_choose_background(background::choose);
    ui.on_use_theme(|| {
        with_app(App::editor_use);
    });
    ui.on_rename(|name| {
        with_app(|app| app.editor_rename(&name));
    });
    ui.on_delete_theme(|| {
        // After the callback returns: the window it came from closes.
        let _ = slint::invoke_from_event_loop(delete);
    });
    ui.on_prompt_save(|| {
        if with_app(App::editor_save) == Some(true) {
            answered();
        } else {
            with_app(|app| {
                if let Some(editor) = &app.editor {
                    editor.ui.set_dialog(EditorDialog::None);
                }
            });
        }
    });
    ui.on_prompt_discard(answered);
    ui.window().on_close_requested(|| {
        // Busy counts as "ask": closing must never lose edits.
        if with_app(|app| app.editor_asks(After::Close)).unwrap_or(true) {
            return CloseRequestResponse::KeepWindowShown;
        }
        close_later();
        CloseRequestResponse::HideWindow
    });
}
