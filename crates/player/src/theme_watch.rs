//! Watches the Vendor App's `themes` folder, so a Theme saved, added or
//! removed while the player runs is picked up without a restart.
//!
//! The folder is watched by file-change events (`ReadDirectoryChangesW` on
//! Windows), so a quiet folder costs nothing. A burst of events (a save is a
//! write, a rename and a delete) settles into one change before anyone is
//! told. Temporary files, such as our own atomic saves'
//! `.<file>.<pid>-<n>.tmp`, are never Themes and never count.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use aioscreen_theme::Library;
use notify::{EventKind, RecursiveMode, Watcher};

/// A temporary file this old belongs to a save that died.
const STALE_TEMP: Duration = Duration::from_secs(10 * 60);

pub struct ThemeWatch {
    changed: Arc<AtomicBool>,
    _watcher: notify::RecommendedWatcher,
}

impl ThemeWatch {
    /// How long the folder must stay quiet before a change counts: a file
    /// still being written keeps resetting it.
    pub const SETTLE: Duration = Duration::from_millis(250);

    /// Starts watching `library`'s `themes` folder. `on_change` is called
    /// (on the watch thread) once per settled change, after [`take`] would
    /// return true: use it to wake the player.
    ///
    /// [`take`]: ThemeWatch::take
    pub fn start(library: &Library, on_change: impl Fn() + Send + 'static) -> io::Result<Self> {
        let dir = library.root().join("themes");
        clear_stale_temp_files(&dir);
        let (tx, rx) = mpsc::channel::<()>();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let counts = match event {
                    Ok(event) => {
                        !matches!(event.kind, EventKind::Access(_))
                            && event.paths.iter().any(|p| is_theme_file(p))
                    }
                    // Lost events (a full buffer): read the folder again.
                    Err(_) => true,
                };
                if counts {
                    let _ = tx.send(());
                }
            })
            .map_err(io::Error::other)?;
        watcher
            .watch(&dir, RecursiveMode::NonRecursive)
            .map_err(io::Error::other)?;
        let changed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&changed);
        // Ends when the watcher, which holds the sender, is dropped.
        std::thread::Builder::new()
            .name("theme-watch".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    loop {
                        match rx.recv_timeout(Self::SETTLE) {
                            Ok(()) => continue,
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    flag.store(true, Ordering::Release);
                    on_change();
                }
            })?;
        Ok(Self {
            changed,
            _watcher: watcher,
        })
    }

    /// True once after each settled change to the folder's Themes.
    pub fn take(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

/// A file [`Library`] reads as a Theme: any `.json`, hidden ones included.
fn is_theme_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "json")
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

/// Deletes the `.<file>.<pid>-<n>.tmp` files a killed save left behind.
fn clear_stale_temp_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        let temp = is_hidden(&path) && path.extension().is_some_and(|ext| ext == "tmp");
        let stale = || {
            std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|at| now.duration_since(at).ok())
                .is_some_and(|age| age >= STALE_TEMP)
        };
        if temp && stale() {
            let _ = std::fs::remove_file(&path);
        }
    }
}
