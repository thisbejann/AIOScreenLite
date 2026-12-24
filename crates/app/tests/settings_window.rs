//! Integration (issue #61): the settings window with one LCD and with
//! several, drawn off-screen, so no window opens. The LCDs and Themes are made
//! up. `RENDERS=<folder> cargo test -p aioscreenlite --test settings_window`
//! also writes each window as a PNG, for looking at.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use aioscreen_player::{PlaybackState, Settings};
use aioscreenlite::engine::{FanStatus, Status, ThemeEntry};
use aioscreenlite::model::{SettingsModel, Target};
use aioscreenlite::settings_view::{fill, show_status, target_at, Gallery};
use aioscreenlite::ui::{FanOffer, SettingsWindow};
use i_slint_backend_testing::ElementHandle;
use image::{Rgb, RgbImage};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, PlatformError};

mod common;
use common::Scratch;

const SCALE: f32 = 1.5;
const FANS: [&str; 3] = ["FA0000000001", "FA0000000002", "FA0000000003"];

struct OffScreen(Rc<MinimalSoftwareWindow>);

impl Platform for OffScreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

/// The window as the tray app keeps it, on made-up LCDs.
struct Shown {
    dir: Scratch,
    window: Rc<MinimalSoftwareWindow>,
    ui: SettingsWindow,
    model: SettingsModel,
    status: Status,
    picked: Target,
    gallery: Gallery,
}

/// A made-up card picture: rings or bands, in greys.
fn picture(path: &Path, (w, h): (u32, u32), n: u32) {
    let image = RgbImage::from_fn(w, h, |x, y| {
        let (dx, dy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
        let wave = match n % 3 {
            0 => (dx.hypot(dy) / h as f32 * 22.0).sin(),
            1 => ((dx + dy) / h as f32 * 9.0).sin(),
            _ => (dy.atan2(dx) * 6.0).sin() * (dx.hypot(dy) / h as f32 * 3.0).min(1.0),
        };
        let level = 70.0 + 38.0 * wave + 12.0 * (n % 4) as f32;
        Rgb([level as u8, (level * 1.04) as u8, (level * 1.12) as u8])
    });
    image.save(path).unwrap();
}

fn themes(dir: &Path, names: &[&str], size: (u32, u32)) -> Vec<ThemeEntry> {
    let entry = |(n, name): (usize, &&str)| {
        let preview = dir.join(format!("{name}.png"));
        picture(&preview, size, n as u32);
        ThemeEntry {
            id: name.to_uppercase(),
            label: (*name).to_owned(),
            preview: Some(preview),
            video: n % 2 == 0,
            preview_stamp: None,
            editable: size.0 != size.1,
        }
    };
    names.iter().enumerate().map(entry).collect()
}

impl Shown {
    fn new(name: &str, fans: &[&str], scheme: i32) -> Self {
        let dir = Scratch::new(&format!("aioscreenlite-window-{name}"));
        let path = dir.join("settings.toml");
        let mut settings = "theme = \"DRIFT\"\nbrightness = 80\n".to_owned();
        for (uid, theme) in fans.iter().zip(["ORBIT", "PULSE", "ORBIT"]) {
            settings += &format!(
                "[[lcd]]\nuid = \"{uid}\"\ntheme = \"{theme}\"\nrotation = 178\nbrightness = 60\n"
            );
        }
        std::fs::write(&path, settings).unwrap();

        let round = themes(
            &dir,
            &["Orbit", "Pulse", "Grain", "Clock face", "Contour", "Quiet"],
            (480, 480),
        );
        let fan = |(n, uid): (usize, &&str)| FanStatus {
            uid: (*uid).to_owned(),
            connected: true,
            state: Some(PlaybackState::Playing),
            reason: String::new(),
            theme_id: ["ORBIT", "PULSE", "ORBIT"][n].to_owned(),
            theme_label: ["Orbit", "Pulse", "Orbit"][n].to_owned(),
            themes: round.clone(),
            note: None,
            device: None,
        };
        let status = Status {
            connected: true,
            state: Some(PlaybackState::Playing),
            theme_id: "DRIFT".into(),
            theme_label: "Drift".into(),
            themes: themes(
                &dir,
                &["Drift", "Harbour", "Slate", "Night train"],
                (800, 360),
            ),
            fans: fans.iter().enumerate().map(fan).collect(),
            ..Status::default()
        };

        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(OffScreen(window.clone()))).unwrap();
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: SCALE,
        });
        let ui = SettingsWindow::new().unwrap();
        ui.set_scheme(scheme);
        let mut shown = Self {
            model: SettingsModel::load(&path).for_aio(Some("A1".into())),
            dir,
            window,
            ui,
            status,
            picked: Target::Aio,
            gallery: Gallery::default(),
        };
        shown.ui.show().unwrap();
        shown.resize(920.0, 640.0);
        shown.refresh();
        shown
    }

    fn resize(&self, width: f32, height: f32) {
        let size = PhysicalSize::new((width * SCALE) as u32, (height * SCALE) as u32);
        self.window.set_size(size);
        self.settle();
    }

    /// Lets the window react, as its event loop would.
    fn settle(&self) {
        for _ in 0..3 {
            slint::platform::update_timers_and_animations();
            self.draw();
        }
    }

    fn refresh(&mut self) {
        show_status(
            &self.ui,
            &self.status,
            &self.model,
            &mut self.picked,
            &mut self.gallery,
        );
        fill(&self.ui, &self.model, &self.picked);
        // The pictures show no folder of this PC.
        self.ui
            .set_settings_path(r"%APPDATA%\AIOScreenLite\settings.toml".into());
        self.settle();
    }

    fn pick(&mut self, index: usize) {
        self.picked = target_at(&self.status, index);
        self.refresh();
    }

    fn page(&self, index: i32) {
        self.ui.set_page(index);
        self.settle();
    }

    fn draw(&self) -> Option<RgbImage> {
        let size = self.window.size();
        let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(size.width, size.height);
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(buffer.make_mut_slice(), size.width as usize);
        });
        RgbImage::from_raw(size.width, size.height, buffer.as_bytes().to_vec())
    }

    /// Writes the window to `$RENDERS/<name>.png`, when that is set.
    fn render(&self, name: &str) {
        if let Some(dir) = std::env::var_os("RENDERS").map(PathBuf::from) {
            std::fs::create_dir_all(&dir).unwrap();
            self.settle();
            // Colours fade into a change for 150 ms.
            std::thread::sleep(std::time::Duration::from_millis(200));
            self.settle();
            let image = self.draw().unwrap();
            image.save(dir.join(format!("{name}.png"))).unwrap();
        }
    }

    fn find(&self, label: &str) -> Option<ElementHandle> {
        ElementHandle::find_by_accessible_label(&self.ui, label).next()
    }

    /// The slider or number of that name, not the text beside it.
    fn control(&self, label: &str) -> ElementHandle {
        let mut found = ElementHandle::find_by_accessible_label(&self.ui, label);
        let control = found.find(|element| element.accessible_value_maximum().is_some());
        control.unwrap_or_else(|| panic!("no control {label}"))
    }

    fn has(&self, label: &str) -> bool {
        self.find(label).is_some()
    }

    /// Clicks the middle of an element with the mouse.
    fn click(&self, label: &str) {
        let element = self.find(label).unwrap_or_else(|| panic!("no {label}"));
        let (at, size) = (element.absolute_position(), element.size());
        self.click_at(at.x + size.width / 2.0, at.y + size.height / 2.0);
    }

    fn click_at(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            self.window.dispatch_event(event);
        }
        self.settle();
    }

    fn cards(&self) -> Vec<String> {
        self.ui.get_themes().iter().map(|c| c.id.into()).collect()
    }
}

#[test]
fn with_one_lcd_nothing_is_added() {
    let shown = Shown::new("one", &[], 1);
    shown.render("one-lcd-light");
    shown.ui.set_scheme(2);
    shown.render("one-lcd-dark");
    shown.ui.set_scheme(1);
    for absent in ["Identify", "AIO LCD", "Rotation", "Take over", "Add"] {
        assert!(!shown.has(absent), "{absent}");
    }
    assert!(shown.has("Theme") && shown.has("New Theme"));
    assert_eq!(shown.cards(), ["DRIFT", "HARBOUR", "SLATE", "NIGHT TRAIN"]);
    shown.page(3);
    shown.render("one-lcd-general-light");
    assert!(shown.has("Brightness"));
    assert_eq!(shown.ui.get_brightness(), 80.0);
}

#[test]
fn the_picker_decides_what_the_page_is_about() {
    let mut shown = Shown::new("four", &FANS, 2);
    shown.render("four-lcds-aio-dark");
    let picks = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&picks);
    shown.ui.on_pick_lcd(move |i| sink.borrow_mut().push(i));
    for name in ["AIO LCD", "Fan 1", "Fan 2", "Fan 3"] {
        shown.click(name);
    }
    assert_eq!(*picks.borrow(), [0, 1, 2, 3]);

    shown.pick(2);
    shown.render("four-lcds-fan-dark");
    assert_eq!(shown.picked, Target::Fan(FANS[1].into()));
    assert_eq!((shown.ui.get_picked(), shown.ui.get_rotation()), (2, 178));
    assert_eq!(shown.ui.get_brightness(), 60.0);
    assert_eq!(shown.ui.get_theme_id(), "PULSE");
    assert_eq!(shown.cards()[..2], ["ORBIT", "PULSE"]);
    assert!(!shown.has("New Theme"), "the editor makes no fan Theme");
    for uid in FANS {
        assert!(!shown.has(uid), "a raw uid is no name");
    }

    // What every LCD shares is said to be, and holds nothing of the fan's.
    shown.page(3);
    shown.render("four-lcds-general-dark");
    assert!(!shown.has("Brightness") && shown.has("Frame rate"));
    shown.page(1);
    shown.render("four-lcds-triggers-dark");

    shown.page(0);
    shown.pick(0);
    assert_eq!(shown.ui.get_brightness(), 80.0);
    assert_eq!(shown.cards()[0], "DRIFT");
    shown.resize(720.0, 480.0);
    shown.pick(1);
    shown.render("four-lcds-smallest-dark");
}

#[test]
fn rotation_and_brightness_follow_the_picked_fan_after_they_were_used() {
    let mut shown = Shown::new("nudge", &FANS, 1);
    shown.pick(1);
    shown.render("four-lcds-fan-light");
    let set = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&set);
    shown.ui.on_set_rotation(move |v| sink.borrow_mut().push(v));
    let number = |shown: &Shown| shown.find("Rotation in degrees").unwrap();
    number(&shown).invoke_accessible_increment_action();
    assert_eq!(*set.borrow(), [179]);

    // Round the top, and back.
    shown.ui.set_rotation(359);
    shown.settle();
    number(&shown).invoke_accessible_increment_action();
    shown.settle();
    assert_eq!(shown.ui.get_rotation(), 0);
    number(&shown).invoke_accessible_decrement_action();
    shown.settle();
    assert_eq!(shown.ui.get_rotation(), 359);
    assert_eq!(*set.borrow(), [179, 0, 359]);
    let value = |shown: &Shown, name: &str| {
        let value = shown.control(name).accessible_value().unwrap();
        value.parse::<f32>().unwrap()
    };
    assert_eq!(value(&shown, "Rotation"), 359.0, "the slider moved too");

    // Used, both still show the next LCD's own values.
    shown.control("Brightness").set_accessible_value("35");
    shown.control("Rotation").set_accessible_value("90");
    shown.settle();
    assert_eq!(value(&shown, "Rotation in degrees"), 90.0);
    shown.pick(0);
    assert_eq!(value(&shown, "Brightness"), 80.0);
    assert_eq!(value(&shown, "Rotation"), 0.0);
    assert_eq!(value(&shown, "Rotation in degrees"), 0.0);
}

#[test]
fn a_disconnected_fan_stays_listed_with_its_settings() {
    let mut shown = Shown::new("gone", &FANS, 2);
    shown.status.fans[1].connected = false;
    shown.status.fans[1].note = Some("This fan LCD is not connected".into());
    shown.pick(2);
    shown.render("disconnected-fan-dark");
    shown.ui.set_scheme(1);
    shown.render("disconnected-fan-light");
    let lcds: Vec<_> = shown.ui.get_lcds().iter().collect();
    assert_eq!((lcds.len(), lcds[2].detail.as_str()), (4, "Not connected"));
    let note = shown.ui.get_lcd_note();
    assert!(note.contains("Its settings are kept"), "{note}");
    assert_eq!(shown.ui.get_theme_id(), "PULSE", "from the settings");
    assert_eq!(shown.ui.get_rotation(), 178);

    // Its table can still be edited, and goes when the user removes it.
    shown.model.set_theme(&shown.picked, "GRAIN").unwrap();
    shown.refresh();
    assert_eq!(shown.ui.get_theme_id(), "GRAIN");
    let path = shown.dir.join("settings.toml");
    let mut settings = Settings::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    settings.lcds.remove(1);
    settings.save(&path).unwrap();
    shown.model = SettingsModel::load(&path);
    shown.status.fans.remove(1);
    shown.refresh();
    assert_eq!((&shown.picked, shown.ui.get_picked()), (&Target::Aio, 0));
}

#[test]
fn new_fans_are_offered_with_one_click() {
    offer(1, "light");
}

#[test]
fn new_fans_are_offered_with_one_click_in_the_dark() {
    offer(2, "dark");
}

fn offer(scheme: i32, name: &str) {
    let shown = Shown::new(&format!("offer-{name}"), &[], scheme);
    shown.ui.set_offer(FanOffer::TakeOver);
    shown.settle();
    shown.render(&format!("take-over-{name}"));
    let clicks = Rc::new(RefCell::new(0));
    let sink = Rc::clone(&clicks);
    shown.ui.on_take_fans(move || *sink.borrow_mut() += 1);
    shown.click("Take over");
    assert_eq!(*clicks.borrow(), 1);

    let why = "Another program still uses 3 fans. Close Jungle Leopard Display from its tray icon, then try again.";
    shown.ui.set_offer_problem(why.into());
    shown.settle();
    shown.render(&format!("take-over-refused-{name}"));
    shown.resize(720.0, 480.0);
    shown.render(&format!("take-over-refused-smallest-{name}"));
    shown.ui.set_copying(true);
    shown.click("Take over");
    assert_eq!(*clicks.borrow(), 1, "once at a time");
    shown.ui.set_copying(false);
    shown.ui.set_offer(FanOffer::Add);
    shown.ui.set_offer_problem("".into());
    shown.settle();
    assert!(shown.has("Add"));
}
