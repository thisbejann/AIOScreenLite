use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::PlaybackState;

/// Frame Tap: writes every frame sent to the LCD into a folder, the
/// "screenshot of the LCD". Files are named
/// `<sequence>_<unix ms>_<playback state>.jpg`, written under a temporary name
/// and renamed so a reader never sees half a frame. Only the newest `keep`
/// frames stay on disk.
pub struct FrameTap {
    dir: PathBuf,
    keep: usize,
    seq: u64,
    kept: VecDeque<PathBuf>,
}

impl FrameTap {
    pub const DEFAULT_KEEP: usize = 1000;

    pub fn create(dir: impl Into<PathBuf>, keep: usize) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            keep: keep.max(1),
            seq: 0,
            kept: VecDeque::new(),
        })
    }

    pub fn record(&mut self, jpeg: &[u8], state: PlaybackState) -> io::Result<()> {
        self.seq += 1;
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let name = format!("{:06}_{ms}_{}.jpg", self.seq, state.name());
        let tmp = self.dir.join(format!("{name}.tmp"));
        let path = self.dir.join(name);
        fs::write(&tmp, jpeg)?;
        fs::rename(&tmp, &path)?;
        self.kept.push_back(path);
        while self.kept.len() > self.keep {
            if let Some(old) = self.kept.pop_front() {
                let _ = fs::remove_file(old);
            }
        }
        Ok(())
    }
}
