//! Integration tests of Playback States, Triggers and App Rules through the
//! player core seam: scripted PC state, a fake clock, scripted sensors and a
//! fake LCD in; the states the player reached and what reached the LCD out.

mod common;

use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::time::Duration;

use aioscreen_lcd::fake::Event;
use aioscreen_lcd::protocol::{encode_command, Command, MAGIC};
use aioscreen_lcd::{Lcd, LcdError, Transport};
use aioscreen_player::fake::{FakeClock, FakeSignals};
use aioscreen_player::{
    AppRule, Backdrop, Clock, LocalTime, PlaybackState, Player, RuleWhen, SensorSource, Settings,
    TriggerAction,
};
use common::{renderer, theme};
use image::RgbImage;

const WARM: &str = "cpuLayout_temperature";

/// What the fake LCD was sent, handshakes left out.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sent {
    /// Entering Live Mode, or a keep-alive.
    Live,
    Backlight(u8),
    LcdOff,
    EndOfStream,
    /// A frame, by its bytes.
    Frame(Vec<u8>),
}

/// The bytes written to the LCD, shared so a test reads them mid-run and
/// across reconnects.
type Log = Rc<RefCell<Vec<Event>>>;

struct LogTransport {
    log: Log,
    broken: Rc<Cell<bool>>,
    reply: Option<Vec<u8>>,
}

impl LogTransport {
    fn new(log: &Log, broken: &Rc<Cell<bool>>) -> Self {
        let json = r#"{"data":{"uid":"876E00780422C204000B33020000B004","width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0"}}"#;
        Self {
            log: Rc::clone(log),
            broken: Rc::clone(broken),
            reply: Some(encode_command(Command::GetDeviceInfo, json.as_bytes())),
        }
    }
}

impl Transport for LogTransport {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.broken.get() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.log.borrow_mut().push(Event::Write(bytes.to_vec()));
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(reply) = self.reply.take() else {
            return Err(io::ErrorKind::TimedOut.into());
        };
        buf[..reply.len()].copy_from_slice(&reply);
        Ok(reply.len())
    }

    fn pause(&mut self, _: Duration) {}
}

fn classify(log: &Log) -> Vec<Sent> {
    let writes: Vec<Vec<u8>> = log
        .borrow()
        .iter()
        .filter_map(|e| match e {
            Event::Write(b) => Some(b.clone()),
            Event::Pause(_) => None,
        })
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < writes.len() {
        let bytes = &writes[i];
        let next_is_clear = writes.get(i + 1).is_some_and(|b| b == &[0, 0, 0, 0]);
        i += 1;
        if bytes.as_slice() == [0xFF, 0xD9, 0xFF, 0xD9] {
            if next_is_clear {
                i += 2; // the handshake: end of stream, clear word, get-info
                continue;
            }
            out.push(Sent::EndOfStream);
        } else if bytes.starts_with(&MAGIC) {
            out.push(match bytes[4] {
                0x11 => Sent::Live,
                0x03 => Sent::Backlight(bytes[5]),
                0x14 => Sent::LcdOff,
                other => panic!("unexpected command {other:#x}"),
            });
        } else {
            out.push(Sent::Frame(bytes.clone()));
        }
    }
    out
}

/// How many times the picture changed; the held frame sent again each
/// second to keep the LCD lit does not count.
fn distinct_frames(sent: &[Sent]) -> usize {
    let frames = sent.iter().filter_map(|s| match s {
        Sent::Frame(jpeg) => Some(jpeg),
        _ => None,
    });
    let mut last = None;
    frames
        .filter(|jpeg| last.replace(*jpeg) != Some(*jpeg))
        .count()
}

fn count(sent: &[Sent], what: &Sent) -> usize {
    sent.iter().filter(|s| *s == what).count()
}

/// A Background that changes four times a second, counts how many of it are
/// alive, and notes the time it was last asked for.
struct Ticker {
    image: RgbImage,
    alive: Rc<Cell<u32>>,
    last_media: Rc<Cell<Duration>>,
}

impl Ticker {
    fn boxed(alive: &Rc<Cell<u32>>, last_media: &Rc<Cell<Duration>>) -> Box<dyn Backdrop> {
        alive.set(alive.get() + 1);
        Box::new(Self {
            image: RgbImage::new(1200, 540),
            alive: Rc::clone(alive),
            last_media: Rc::clone(last_media),
        })
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.alive.set(self.alive.get() - 1);
    }
}

impl Backdrop for Ticker {
    fn frame(&mut self, elapsed: Duration) -> (&RgbImage, u64) {
        self.last_media.set(elapsed);
        let beat = (elapsed.as_millis() / 250) as u64;
        // Each beat is a different picture, so a frame sent again unchanged
        // can be told from a new one.
        let shade = (beat * 37 % 256) as u8;
        for (x, y, pixel) in self.image.enumerate_pixels_mut() {
            if x < 64 && y < 64 {
                *pixel = image::Rgb([shade; 3]);
            }
        }
        (&self.image, beat)
    }

    fn next_change(&self, elapsed: Duration) -> Option<Duration> {
        Some(Duration::from_millis(
            250 - (elapsed.as_millis() % 250) as u64,
        ))
    }
}

/// Reads a temperature the test sets, and counts how often it is sampled.
#[derive(Clone)]
struct Sensors {
    refreshes: Rc<Cell<u32>>,
    celsius: Rc<Cell<f64>>,
}

impl SensorSource for Sensors {
    fn refresh(&mut self) {
        self.refreshes.set(self.refreshes.get() + 1);
    }

    fn read(&mut self, source: &str) -> Option<f64> {
        (source == WARM).then(|| self.celsius.get())
    }
}

struct Rig {
    player: Player<LogTransport, Sensors, FakeClock>,
    signals: FakeSignals,
    log: Log,
    broken: Rc<Cell<bool>>,
    plugged: Rc<Cell<bool>>,
    alive: Rc<Cell<u32>>,
    media: Rc<Cell<Duration>>,
    sensors: Sensors,
    fail_reload: Rc<Cell<bool>>,
}

impl Rig {
    fn new(change: impl FnOnce(&mut Settings)) -> Self {
        Self::with_theme("Space", change)
    }

    fn with_theme(label: &str, change: impl FnOnce(&mut Settings)) -> Self {
        let mut settings = Settings::default();
        change(&mut settings);
        let log: Log = Rc::default();
        let broken = Rc::new(Cell::new(false));
        let plugged = Rc::new(Cell::new(true));
        let alive = Rc::new(Cell::new(0));
        let media = Rc::new(Cell::new(Duration::ZERO));
        let signals = FakeSignals::default();
        let sensors = Sensors {
            refreshes: Rc::default(),
            celsius: Rc::new(Cell::new(40.0)),
        };
        let theme = theme(label);
        let lcd = Lcd::connect(LogTransport::new(&log, &broken)).unwrap();
        let fail_reload = Rc::new(Cell::new(false));
        let loader = {
            let (alive, media, fail) = (
                Rc::clone(&alive),
                Rc::clone(&media),
                Rc::clone(&fail_reload),
            );
            Box::new(move || {
                if fail.get() {
                    return Err(aioscreen_player::PlayerError::Media("gone".into()));
                }
                Ok(Ticker::boxed(&alive, &media))
            })
        };
        let reconnect = {
            let (log, broken, plugged) = (Rc::clone(&log), Rc::clone(&broken), Rc::clone(&plugged));
            Box::new(move || {
                if !plugged.get() {
                    return Err(LcdError::NotFound);
                }
                Lcd::connect(LogTransport::new(&log, &broken))
            })
        };
        let clock = FakeClock::starting_at(LocalTime::new(2026, 12, 11, 10, 0, 0));
        let player = Player::new(
            lcd,
            renderer(&theme),
            Ticker::boxed(&alive, &media),
            sensors.clone(),
            clock,
        )
        .with_settings(settings)
        .with_signals(signals.clone())
        .with_loader(loader)
        .with_reconnect(reconnect);
        Self {
            player,
            signals,
            log,
            broken,
            plugged,
            alive,
            media,
            sensors,
            fail_reload,
        }
    }

    /// Runs until the fake clock reaches `seconds`.
    fn run_to(&mut self, seconds: f64) {
        let until = Duration::from_secs_f64(seconds);
        self.player.run(|clock| clock.monotonic() < until).unwrap();
    }

    fn pc(&self, change: impl FnOnce(&mut aioscreen_player::PcState)) {
        self.signals.set(change);
    }

    fn state(&self) -> PlaybackState {
        self.player.playback_state()
    }

    fn sent(&self) -> Vec<Sent> {
        classify(&self.log)
    }

    /// Runs 2 s calm, applies `change`, runs 2 s more (past the debounce).
    fn after(&mut self, change: impl FnOnce(&mut aioscreen_player::PcState)) -> PlaybackState {
        self.run_to(2.0);
        assert_eq!(self.state(), PlaybackState::Playing, "calm PC is Playing");
        self.pc(change);
        self.run_to(4.0);
        self.state()
    }
}

fn rule(program: &str, when: RuleWhen, action: TriggerAction) -> AppRule {
    AppRule {
        program: program.to_owned(),
        when,
        action,
    }
}

// ---- each Trigger, with its default action ------------------------------

#[test]
fn another_app_focused_keeps_running_by_default_and_pauses_when_set_to() {
    let mut rig = Rig::new(|_| {});
    assert_eq!(
        rig.after(|pc| pc.focused = Some("notepad.exe".into())),
        PlaybackState::Playing
    );
    let mut rig = Rig::new(|s| s.triggers.focused = TriggerAction::Pause);
    assert_eq!(
        rig.after(|pc| pc.focused = Some("notepad.exe".into())),
        PlaybackState::Paused
    );
}

#[test]
fn a_maximized_app_pauses_by_default() {
    let mut rig = Rig::new(|_| {});
    assert_eq!(rig.after(|pc| pc.maximized = true), PlaybackState::Paused);
}

#[test]
fn a_fullscreen_app_stops_by_default() {
    let mut rig = Rig::new(|_| {});
    assert_eq!(rig.after(|pc| pc.fullscreen = true), PlaybackState::Stopped);
}

#[test]
fn playing_audio_keeps_running_by_default_and_follows_its_setting() {
    let mut rig = Rig::new(|_| {});
    assert_eq!(rig.after(|pc| pc.audio = true), PlaybackState::Playing);
    let mut rig = Rig::new(|s| s.triggers.audio = TriggerAction::Pause);
    assert_eq!(rig.after(|pc| pc.audio = true), PlaybackState::Paused);
    assert!(
        rig.signals.needs().audio,
        "the audio meter is only watched when the Trigger can matter"
    );
}

#[test]
fn the_audio_meter_is_not_watched_while_the_audio_trigger_keeps_running() {
    let rig = Rig::new(|_| {});
    assert!(!rig.signals.needs().audio);
}

#[test]
fn a_display_asleep_turns_the_lcd_off_by_default() {
    let mut rig = Rig::new(|_| {});
    assert_eq!(
        rig.after(|pc| pc.display_asleep = true),
        PlaybackState::LcdOff
    );
}

#[test]
fn each_trigger_can_be_set_to_each_action() {
    for (action, state) in [
        (TriggerAction::Keep, PlaybackState::Playing),
        (TriggerAction::Pause, PlaybackState::Paused),
        (TriggerAction::Stop, PlaybackState::Stopped),
        (TriggerAction::LcdOff, PlaybackState::LcdOff),
    ] {
        let mut rig = Rig::new(|s| s.triggers.maximized = action);
        assert_eq!(rig.after(|pc| pc.maximized = true), state, "{action:?}");
    }
}

// ---- App Rules, precedence and strongest-wins ---------------------------

#[test]
fn a_running_app_rule_applies_while_its_program_runs() {
    let mut rig = Rig::new(|s| {
        s.app_rules = vec![rule("Game.exe", RuleWhen::Running, TriggerAction::Stop)];
    });
    assert_eq!(rig.signals.needs().programs, ["game.exe"]);
    assert_eq!(
        rig.after(|pc| pc.running = vec!["game.exe".into()]),
        PlaybackState::Stopped
    );
    rig.pc(|pc| pc.running.clear());
    rig.run_to(6.0);
    assert_eq!(
        rig.state(),
        PlaybackState::Playing,
        "closing it ends the rule"
    );
}

#[test]
fn a_focused_app_rule_applies_only_while_its_program_has_focus() {
    let mut rig = Rig::new(|s| {
        s.app_rules = vec![rule("vlc.exe", RuleWhen::Focused, TriggerAction::Pause)];
    });
    assert_eq!(
        rig.after(|pc| pc.focused = Some("notepad.exe".into())),
        PlaybackState::Playing,
        "another program's focus is not this rule"
    );
    rig.pc(|pc| pc.focused = Some("vlc.exe".into()));
    rig.run_to(6.0);
    assert_eq!(rig.state(), PlaybackState::Paused);
}

#[test]
fn an_app_rule_takes_precedence_over_the_general_triggers() {
    // Fullscreen would Stop; the rule for the running game says keep running.
    let mut rig = Rig::new(|s| {
        s.app_rules = vec![rule("game.exe", RuleWhen::Running, TriggerAction::Keep)];
    });
    assert_eq!(
        rig.after(|pc| {
            pc.running = vec!["game.exe".into()];
            pc.fullscreen = true;
        }),
        PlaybackState::Playing
    );
    // And the other way: a rule can be stricter than the defaults.
    let mut rig = Rig::new(|s| {
        s.app_rules = vec![rule("game.exe", RuleWhen::Running, TriggerAction::LcdOff)];
    });
    assert_eq!(
        rig.after(|pc| pc.running = vec!["game.exe".into()]),
        PlaybackState::LcdOff
    );
}

#[test]
fn the_strongest_action_wins_when_several_triggers_fire() {
    let mut rig = Rig::new(|_| {});
    // Maximized pauses, fullscreen stops, display asleep turns the LCD off.
    assert_eq!(
        rig.after(|pc| {
            pc.maximized = true;
            pc.fullscreen = true;
        }),
        PlaybackState::Stopped
    );
    rig.pc(|pc| pc.display_asleep = true);
    rig.run_to(6.0);
    assert_eq!(rig.state(), PlaybackState::LcdOff);
    rig.pc(|pc| pc.display_asleep = false);
    rig.run_to(8.0);
    assert_eq!(
        rig.state(),
        PlaybackState::Stopped,
        "back to the next strongest"
    );
}

// ---- debounce -----------------------------------------------------------

#[test]
fn a_flicker_shorter_than_the_debounce_changes_nothing() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(2.0);
    // Alt-tab: another app maximized for 0.25 s, then gone.
    rig.pc(|pc| pc.maximized = true);
    rig.run_to(2.25);
    rig.pc(|pc| pc.maximized = false);
    rig.run_to(5.0);
    assert_eq!(rig.state(), PlaybackState::Playing);
    let sent = rig.sent();
    assert_eq!(count(&sent, &Sent::EndOfStream), 0, "the LCD saw nothing");
    assert_eq!(count(&sent, &Sent::LcdOff), 0);
}

#[test]
fn a_change_that_holds_for_the_debounce_is_applied_once_it_has() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(2.0);
    rig.pc(|pc| pc.maximized = true);
    rig.run_to(2.4);
    assert_eq!(
        rig.state(),
        PlaybackState::Playing,
        "not yet: 400 ms of 500"
    );
    rig.run_to(2.6);
    assert_eq!(rig.state(), PlaybackState::Paused);
}

#[test]
fn the_debounce_time_is_a_setting() {
    let mut rig = Rig::new(|s| s.debounce_ms = 2000);
    rig.run_to(2.0);
    rig.pc(|pc| pc.maximized = true);
    rig.run_to(3.5);
    assert_eq!(rig.state(), PlaybackState::Playing);
    rig.run_to(4.5);
    assert_eq!(rig.state(), PlaybackState::Paused);
}

#[test]
fn a_flicker_between_two_different_changes_restarts_the_wait() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(2.0);
    rig.pc(|pc| pc.maximized = true);
    rig.run_to(2.4);
    // It turns fullscreen before the pause was applied: the wait starts over.
    rig.pc(|pc| pc.fullscreen = true);
    rig.run_to(2.8);
    assert_eq!(rig.state(), PlaybackState::Playing);
    rig.run_to(3.2);
    assert_eq!(rig.state(), PlaybackState::Stopped);
}

// ---- Paused, Stopped, LCD Off -------------------------------------------

#[test]
fn paused_holds_the_last_frame_and_resumes_instantly_where_it_left_off() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(2.0);
    rig.pc(|pc| pc.maximized = true);
    rig.run_to(3.0);
    assert_eq!(rig.state(), PlaybackState::Paused);
    let frozen = distinct_frames(&rig.sent());
    let media_at_pause = rig.media.get();
    assert!(
        frozen >= 8,
        "it played four frames a second before: {frozen}"
    );

    rig.run_to(12.0);
    let sent = rig.sent();
    assert_eq!(
        distinct_frames(&sent),
        frozen,
        "no new picture for nine seconds"
    );
    // The held frame goes out again each second behind a Live: the LCD
    // blanks on keep-alives alone (issue #16).
    assert!(
        sent.iter()
            .rev()
            .take(18)
            .collect::<Vec<_>>()
            .chunks(2)
            .all(|pair| matches!(pair, [Sent::Frame(_), Sent::Live])),
        "but the LCD is still told Live Mode goes on, with the held frame"
    );
    assert_eq!(count(&sent, &Sent::EndOfStream), 0, "the picture stays up");

    rig.pc(|pc| pc.maximized = false);
    // A scripted source cannot wake the player, so it notices at its next
    // one-second tick (13.0) and follows after the debounce.
    rig.run_to(13.6);
    assert_eq!(rig.state(), PlaybackState::Playing);
    rig.run_to(14.5);
    assert!(distinct_frames(&rig.sent()) > frozen, "frames flow at once");
    let drift = rig.media.get().saturating_sub(media_at_pause);
    assert!(
        drift < Duration::from_secs(2),
        "the video went on from {media_at_pause:?}, not from the {drift:?} spent paused"
    );
}

#[test]
fn stopped_frees_the_background_and_a_resume_loads_it_again() {
    let mut rig = Rig::new(|_| {});
    assert_eq!(rig.alive.get(), 1);
    rig.run_to(2.0);
    rig.pc(|pc| pc.fullscreen = true);
    rig.run_to(4.0);
    assert_eq!(rig.state(), PlaybackState::Stopped);
    assert_eq!(rig.alive.get(), 0, "the Background is gone");
    let frames = distinct_frames(&rig.sent());
    rig.run_to(10.0);
    let sent = rig.sent();
    assert_eq!(
        distinct_frames(&sent),
        frames,
        "the snapshot stays the picture"
    );
    assert_eq!(count(&sent, &Sent::EndOfStream), 0);

    rig.pc(|pc| pc.fullscreen = false);
    rig.run_to(12.0);
    assert_eq!(rig.state(), PlaybackState::Playing);
    assert_eq!(rig.alive.get(), 1, "loaded again");
    assert!(distinct_frames(&rig.sent()) > frames);
}

#[test]
fn sensors_still_tick_about_once_a_second_while_paused_and_stopped() {
    for trigger in ["maximized", "fullscreen"] {
        let mut rig = Rig::with_theme("WatchingUniverse", |_| {});
        rig.run_to(2.0);
        rig.pc(|pc| match trigger {
            "maximized" => pc.maximized = true,
            _ => pc.fullscreen = true,
        });
        rig.run_to(4.0);
        assert_ne!(rig.state(), PlaybackState::Playing);
        let (frames, samples) = (distinct_frames(&rig.sent()), rig.sensors.refreshes.get());
        rig.sensors.celsius.set(77.0);
        rig.run_to(14.0);
        let ticks = rig.sensors.refreshes.get() - samples;
        assert!(
            (9..=11).contains(&ticks),
            "{trigger}: {ticks} samples in 10 s"
        );
        assert_eq!(
            distinct_frames(&rig.sent()),
            frames + 1,
            "{trigger}: the new temperature is drawn once"
        );
    }
}

#[test]
fn lcd_off_sends_nothing_until_the_display_wakes() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(2.0);
    rig.pc(|pc| pc.display_asleep = true);
    rig.run_to(4.0);
    assert_eq!(rig.state(), PlaybackState::LcdOff);
    let sent = rig.sent();
    assert_eq!(
        &sent[sent.len() - 2..],
        [Sent::EndOfStream, Sent::LcdOff],
        "Live Mode ends, then the backlight goes off"
    );
    let before = sent.len();
    rig.run_to(30.0);
    assert_eq!(rig.sent().len(), before, "nothing drawn, nothing streamed");

    rig.pc(|pc| pc.display_asleep = false);
    rig.run_to(32.0);
    let sent = rig.sent();
    assert_eq!(rig.state(), PlaybackState::Playing);
    let after = &sent[before..];
    assert_eq!(after.first(), Some(&Sent::Backlight(100)), "{after:?}");
    assert!(
        after.iter().any(|s| matches!(s, Sent::Frame(_))),
        "a frame follows: {after:?}"
    );
}

#[test]
fn quitting_turns_the_lcd_off_from_any_state() {
    for pause in [false, true] {
        let mut rig = Rig::new(|_| {});
        if pause {
            rig.pc(|pc| pc.maximized = true);
        }
        rig.run_to(3.0);
        rig.player.lcd_off().unwrap();
        let sent = rig.sent();
        assert_eq!(&sent[sent.len() - 2..], [Sent::EndOfStream, Sent::LcdOff]);
    }
}

// ---- losing and getting the LCD back ------------------------------------

#[test]
fn the_lcd_is_reacquired_after_an_unplug_and_replug() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(3.0);
    let before = rig.sent().len();
    // Unplugged: writes fail and the port is gone.
    rig.broken.set(true);
    rig.plugged.set(false);
    rig.run_to(8.0);
    assert_eq!(rig.sent().len(), before, "nothing reaches a missing LCD");
    // Replugged: the same port answers again.
    rig.broken.set(false);
    rig.plugged.set(true);
    rig.run_to(11.0);
    let sent = rig.sent();
    let after = &sent[before..];
    assert!(after.contains(&Sent::Backlight(100)), "{after:?}");
    assert!(
        after.iter().any(|s| matches!(s, Sent::Frame(_))),
        "the picture is back: {after:?}"
    );
    assert_eq!(rig.state(), PlaybackState::Playing);
}

#[test]
fn an_lcd_that_was_off_stays_off_after_it_is_reacquired() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(2.0);
    rig.pc(|pc| pc.display_asleep = true);
    rig.run_to(4.0);
    rig.broken.set(true);
    rig.plugged.set(false);
    rig.run_to(6.0);
    rig.broken.set(false);
    rig.plugged.set(true);
    rig.run_to(9.0);
    let sent = rig.sent();
    assert_eq!(sent.last(), Some(&Sent::LcdOff), "{sent:?}");
    assert_eq!(rig.state(), PlaybackState::LcdOff);
}

// ---- the audio Trigger's "real signal for about a second" ----------------

#[test]
fn audio_counts_after_about_a_second_of_signal_and_ignores_clicks_and_silence() {
    use aioscreen_player::AudioGate;
    let feed = |loud: &[bool]| {
        let mut gate = AudioGate::default();
        loud.iter().map(|l| gate.push(*l)).last().unwrap()
    };
    // Five polls a second. 1.2 s of signal: on. 0.3 s (a click): not.
    assert!(feed(&[true; 6]));
    assert!(!feed(&[true; 2]));
    assert!(!feed(&[false; 50]), "a silent session never fires");
    // Music with gaps still counts; two quiet seconds end it.
    assert!(feed(&[true, true, false, true, false, true, true]));
    let mut gate = AudioGate::default();
    (0..6).for_each(|_| {
        gate.push(true);
    });
    assert!(
        (0..9).all(|_| gate.push(false)),
        "a short quiet spell holds"
    );
    assert!(!gate.push(false), "ten quiet polls end it");
}

#[test]
fn a_background_that_fails_to_reload_leaves_the_snapshot_up_and_the_player_running() {
    let mut rig = Rig::new(|_| {});
    rig.run_to(2.0);
    rig.pc(|pc| pc.fullscreen = true);
    rig.run_to(4.0);
    assert_eq!(rig.state(), PlaybackState::Stopped);
    rig.pc(|pc| pc.fullscreen = false);
    rig.fail_reload.set(true);
    rig.run_to(8.0);
    assert_eq!(
        rig.state(),
        PlaybackState::Playing,
        "still running, on the snapshot"
    );
    assert_eq!(rig.alive.get(), 0);
    rig.fail_reload.set(false);
    rig.run_to(11.0);
    assert_eq!(rig.alive.get(), 1, "loaded once it can");
}
