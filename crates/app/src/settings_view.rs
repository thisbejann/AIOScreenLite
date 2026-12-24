//! What the settings window shows: the [`Status`] of the LCDs and the
//! [`SettingsModel`], put into the window's properties.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use aioscreen_player::PlaybackState;
use slint::{Model, ModelRc, VecModel};

use crate::engine::{FanStatus, Status, ThemeEntry};
use crate::model::{action_index, when_index, SettingsModel, Target, TRIGGERS};
use crate::ui::{LcdEntry, RuleRow, SettingsWindow, ThemeCard, TriggerRow};

fn state_label(state: Option<PlaybackState>) -> &'static str {
    match state {
        None => "Starting",
        Some(PlaybackState::Playing) => "Playing",
        Some(PlaybackState::Paused) => "Paused",
        Some(PlaybackState::Stopped) => "Stopped",
        Some(PlaybackState::LcdOff) => "LCD Off",
    }
}

/// One line on what the player does and why, for the menu and the window.
pub fn status_line(status: &Status) -> String {
    if status.copying {
        return "Copying Themes from the vendor apps".to_owned();
    }
    if let Some(note) = &status.note {
        return note.clone();
    }
    let state = state_label(status.state);
    let cause = status.reason.split(" -> ").next().unwrap_or("");
    if status.held && status.reason.starts_with("tray") {
        format!("{state} from the tray")
    } else if status.state.is_none() || cause.is_empty() || cause == "no Trigger fired" {
        state.to_owned()
    } else {
        format!("{state}: {cause}")
    }
}

/// The LCD at `index` of the picker: the AIO LCD, then the fans in the
/// settings file's order.
pub fn target_at(status: &Status, index: usize) -> Target {
    let fan = index.checked_sub(1).and_then(|i| status.fans.get(i));
    fan.map_or(Target::Aio, |fan| Target::Fan(fan.uid.clone()))
}

fn lcd_entry(name: String, connected: bool, theme: &str) -> LcdEntry {
    let detail = match (connected, theme) {
        (false, _) => "Not connected",
        (true, "") => "Starting",
        (true, theme) => theme,
    };
    LcdEntry {
        name: name.into(),
        detail: detail.into(),
        connected,
        cjk: has_cjk(detail),
    }
}

/// Why a fan shows nothing, or something else than its Theme.
fn fan_note(fan: &FanStatus) -> String {
    if fan.connected {
        return fan.note.clone().unwrap_or_default();
    }
    let why = fan
        .note
        .as_deref()
        .unwrap_or("This fan LCD is not connected");
    format!("{}. Its settings are kept.", why.trim_end_matches('.'))
}

/// Puts what the LCDs are doing into the window. An LCD `picked` that is no
/// longer listed gives way to the AIO LCD.
pub fn show_status(
    ui: &SettingsWindow,
    status: &Status,
    model: &SettingsModel,
    picked: &mut Target,
    gallery: &mut Gallery,
) {
    ui.set_status(status_line(status).into());
    ui.set_copying(status.copying);
    let place = |fan: &FanStatus| matches!(picked, Target::Fan(uid) if *uid == fan.uid);
    let place = status.fans.iter().position(place);
    if place.is_none() && *picked != Target::Aio {
        *picked = Target::Aio;
        fill(ui, model, picked);
    }
    let mut lcds = vec![lcd_entry(
        "AIO LCD".into(),
        status.connected,
        &status.theme_label,
    )];
    lcds.extend(status.fans.iter().enumerate().map(|(i, fan)| {
        let name = format!("Fan {}", i + 1);
        lcd_entry(name, fan.connected, &fan.theme_label)
    }));
    sync(ui.get_lcds(), lcds, |m| ui.set_lcds(m));
    ui.set_picked(place.map_or(0, |i| i as i32 + 1));
    match place.map(|i| &status.fans[i]) {
        None => {
            ui.set_lcd_note(slint::SharedString::new());
            ui.set_theme_id(status.theme_id.clone().into());
            gallery.show(ui, &status.themes, false);
        }
        Some(fan) => {
            ui.set_lcd_note(fan_note(fan).into());
            let chosen = || model.of(picked).and_then(|own| own.theme);
            let playing = fan.connected && !fan.theme_id.is_empty();
            let theme = if playing {
                Some(fan.theme_id.clone())
            } else {
                chosen()
            };
            ui.set_theme_id(theme.unwrap_or_default().into());
            gallery.show(ui, &fan.themes, true);
        }
    }
}

/// The cards in the window, and the pictures decoded for them so far: a
/// change to one Theme, or picking another LCD, does not decode all again.
#[derive(Default)]
pub struct Gallery {
    shown: Option<(Vec<ThemeEntry>, bool)>,
    pictures: HashMap<(PathBuf, Option<SystemTime>, bool), Option<slint::Image>>,
}

impl Gallery {
    fn show(&mut self, ui: &SettingsWindow, themes: &[ThemeEntry], round: bool) {
        let same = |(shown, r): &(Vec<ThemeEntry>, bool)| shown == themes && *r == round;
        if self.shown.as_ref().is_some_and(same) {
            return;
        }
        let cards: Vec<ThemeCard> = themes.iter().map(|t| self.card(t, round)).collect();
        ui.set_themes(ModelRc::new(VecModel::from(cards)));
        self.shown = Some((themes.to_vec(), round));
    }

    fn card(&mut self, t: &ThemeEntry, round: bool) -> ThemeCard {
        let preview = t.preview.as_ref().and_then(|path| {
            self.pictures
                .entry((path.clone(), t.preview_stamp, round))
                .or_insert_with(|| {
                    if round {
                        round_image(path)
                    } else {
                        preview_image(path)
                    }
                })
                .clone()
        });
        ThemeCard {
            id: t.id.clone().into(),
            label: t.label.clone().into(),
            has_preview: preview.is_some(),
            preview: preview.unwrap_or_default(),
            video: t.video,
            editable: t.editable,
            cjk: has_cjk(&t.label),
        }
    }
}

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{2E80}'..='\u{9FFF}').contains(&c) || ('\u{F900}'..='\u{FAFF}').contains(&c))
}

/// A small copy of the Vendor App's preview picture: 400 px wide is sharp in
/// a 240 px tile at 150 % scaling and costs about 170 KB a Theme.
fn preview_image(path: &Path) -> Option<slint::Image> {
    let picture = image::open(path).ok()?.thumbnail(400, 180).to_rgb8();
    let buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
        picture.as_raw(),
        picture.width(),
        picture.height(),
    );
    Some(slint::Image::from_rgb8(buffer))
}

/// The middle of a preview picture, cut round as a fan LCD is. The window's
/// renderer clips to rectangles only, so the corners are cleared here.
fn round_image(path: &Path) -> Option<slint::Image> {
    const SIDE: u32 = 280;
    let picture = image::open(path).ok()?;
    let filter = image::imageops::FilterType::Triangle;
    let picture = picture.resize_to_fill(SIDE, SIDE, filter).to_rgba8();
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        picture.as_raw(),
        SIDE,
        SIDE,
    );
    let middle = SIDE as f32 / 2.0;
    for (i, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % SIDE, i as u32 / SIDE);
        let (dx, dy) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
        let inside = (middle - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
        pixel.a = (f32::from(pixel.a) * inside) as u8;
    }
    Some(slint::Image::from_rgba8(buffer))
}

fn trigger_rows(model: &SettingsModel) -> Vec<TriggerRow> {
    TRIGGERS
        .iter()
        .map(|(trigger, label, detail)| TriggerRow {
            label: (*label).into(),
            detail: (*detail).into(),
            action: action_index(model.trigger(*trigger)) as i32,
        })
        .collect()
}

fn rule_rows(model: &SettingsModel) -> Vec<RuleRow> {
    model
        .settings()
        .app_rules
        .iter()
        .map(|rule| RuleRow {
            program: rule.program.clone().into(),
            when: when_index(rule.when) as i32,
            action: action_index(rule.action) as i32,
        })
        .collect()
}

/// Updates the rows that changed in place, so the controls in the other rows
/// (and the one the user is working, with its keyboard focus) stay as they
/// are; a different row count replaces the model.
pub fn sync<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    replace: impl FnOnce(ModelRc<T>),
) {
    if current.row_count() != rows.len() {
        replace(ModelRc::new(VecModel::from(rows)));
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if current.row_data(i).as_ref() != Some(&row) {
            current.set_row_data(i, row);
        }
    }
}

/// Puts every value of the model into the window, with the Theme page about
/// the LCD `picked`.
pub fn fill(ui: &SettingsWindow, model: &SettingsModel, picked: &Target) {
    let s = model.settings();
    sync(ui.get_triggers(), trigger_rows(model), |m| {
        ui.set_triggers(m)
    });
    sync(ui.get_rules(), rule_rows(model), |m| ui.set_rules(m));
    // A fan whose table is gone is no longer picked at the next Status.
    if let Some(own) = model.of(picked) {
        ui.set_brightness(f32::from(own.brightness));
        ui.set_rotation(own.rotation.degrees() as i32);
    }
    ui.set_hide_camera_hole(s.hide_camera_hole);
    ui.set_fps(s.fps as i32);
    ui.set_debounce_ms(s.debounce_ms.min(10_000) as i32);
    ui.set_cache_mb(s.cache_limit_mb.min(65_536) as i32);
    ui.set_settings_path(model.path().display().to_string().into());
    ui.set_problem(
        model
            .problem()
            .map(|why| format!("The settings file has a mistake, so the defaults are shown: {why}"))
            .unwrap_or_default()
            .into(),
    );
}
