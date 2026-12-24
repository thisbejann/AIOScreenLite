//! What `aioscreen play` says about the frame rate it reached (issue #57),
//! from a player whose LCD takes a set time for each write.

mod common;

use std::cell::Cell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use aioscreen_lcd::protocol::{encode_command, Command};
use aioscreen_lcd::{Lcd, Transport};
use aioscreen_player::{
    encode_jpeg, Backdrop, Clock, FrameCache, FrameCacheWriter, Limit, LocalTime, NoSensors,
    PlayReport, Player, PlayerError, StaticBackdrop, TriggerAction, VideoBackdrop,
};
use common::{renderer, theme};
use image::{Rgb, RgbImage};

/// Time shared by the player's clock and the LCD, which spends it.
#[derive(Clone, Default)]
struct Shared(Rc<Cell<Duration>>);

impl Shared {
    fn spend(&self, time: Duration) {
        self.0.set(self.0.get() + time);
    }
}

impl Clock for Shared {
    fn monotonic(&self) -> Duration {
        self.0.get()
    }
    fn local_time(&self) -> LocalTime {
        LocalTime::new(2026, 12, 24, 10, 0, 0)
    }
    fn sleep(&mut self, duration: Duration) {
        self.spend(duration);
    }
}

struct SlowLcd {
    reply: Option<Vec<u8>>,
    time: Shared,
    per_frame: Duration,
}

impl Transport for SlowLcd {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > 64 {
            self.time.spend(self.per_frame);
        }
        Ok(())
    }
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let reply = self.reply.take().ok_or(io::ErrorKind::TimedOut)?;
        buf[..reply.len()].copy_from_slice(&reply);
        Ok(reply.len())
    }
    fn pause(&mut self, _duration: Duration) {}
}

/// Ten seconds of `backdrop` on an LCD that takes `ms` for each frame.
fn play(backdrop: Box<dyn Backdrop>, ms: u64) -> PlayReport {
    played(backdrop, ms).report()
}

fn played(backdrop: Box<dyn Backdrop>, ms: u64) -> Player<SlowLcd, NoSensors, Shared> {
    let time = Shared::default();
    let json = r#"{"data":{"uid":"X","width":360,"height":360,"angle":180,"model":"TXW818","version":"3.2"}}"#;
    let lcd = Lcd::connect(SlowLcd {
        reply: Some(encode_command(Command::GetDeviceInfo, json.as_bytes())),
        time: time.clone(),
        per_frame: Duration::from_millis(ms),
    })
    .unwrap();
    // The video-only fixture: no widgets, so only the Background moves.
    let renderer = renderer(&theme("太空"));
    let mut player = Player::new(lcd, renderer, backdrop, NoSensors, time);
    player
        .run(|clock| clock.monotonic() < Duration::from_secs(10))
        .unwrap();
    player
}

/// A looping 10 fps video of frames in these shades.
fn video(name: &str, shades: &[u8]) -> Box<dyn Backdrop> {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("aioscreen-report-{name}-{}", std::process::id()));
    let mut writer = FrameCacheWriter::create(&dir, 10).unwrap();
    for &shade in shades {
        let picture = RgbImage::from_pixel(360, 360, Rgb([shade; 3]));
        writer
            .push(&encode_jpeg(&picture, 80 * 1024).unwrap())
            .unwrap();
    }
    writer.finish().unwrap();
    let backdrop = VideoBackdrop::new(FrameCache::open(&dir).unwrap()).unwrap();
    Box::new(Kept(backdrop, dir))
}

/// A backdrop and its cache folder, deleted when dropped.
struct Kept(VideoBackdrop, PathBuf);

impl Backdrop for Kept {
    fn frame(&mut self, elapsed: Duration) -> (&RgbImage, u64) {
        self.0.frame(elapsed)
    }
    fn next_change(&self, elapsed: Duration) -> Option<Duration> {
        self.0.next_change(elapsed)
    }
    fn rate(&self) -> Option<u32> {
        self.0.rate()
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

#[test]
fn a_fast_lcd_reaches_the_rate_asked_for() {
    let report = play(video("fast", &[0, 80, 160, 240]), 5);
    assert_eq!(report.frames, 100);
    assert!((report.fps() - 10.0).abs() < 0.2, "{report}");
    assert_eq!(report.limit(), Limit::Rate);
    assert!(report
        .to_string()
        .contains("limited by the 10 fps asked for"));
}

#[test]
fn a_slow_lcd_is_named_as_the_limit() {
    // 250 ms a frame: at most 4 a second of the 10 asked for.
    let report = play(video("slow", &[0, 80, 160, 240]), 250);
    assert!((3.0..=4.1).contains(&report.fps()), "{report}");
    assert_eq!(report.limit(), Limit::Sending);
    assert!(report.to_string().contains("limited by the LCD"));
}

#[test]
fn a_video_with_fewer_frames_than_the_rate_is_named_as_the_limit() {
    // Each picture twice: a 5 fps video cached at 10.
    let report = play(video("repeats", &[0, 0, 120, 120, 240, 240]), 5);
    assert!((report.fps() - 5.0).abs() < 0.2, "{report}");
    assert_eq!(report.limit(), Limit::Video);
}

#[test]
fn a_still_background_is_named_as_the_limit() {
    let picture = StaticBackdrop(RgbImage::new(360, 360));
    let report = play(Box::new(picture), 5);
    assert_eq!(report.frames, 1);
    assert_eq!(report.limit(), Limit::StillBackground);
}

#[test]
fn time_spent_stopped_does_not_count() {
    let player = played(video("stopped", &[0, 80, 160, 240]), 5);
    let playing = player.report();
    let mut player = player.with_loader(Box::new(|| {
        Err(PlayerError::Media("not loaded again".to_owned()))
    }));
    player.set_hold(Some(TriggerAction::Stop));
    player
        .run(|clock| clock.monotonic() < Duration::from_secs(60))
        .unwrap();
    let stopped = player.report();
    assert_eq!(stopped.limit(), Limit::Rate, "{stopped}");
    assert_eq!(stopped.frames, playing.frames);
    assert_eq!(stopped.played, playing.played);
}
