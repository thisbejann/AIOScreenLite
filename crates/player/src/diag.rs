//! Diag: the running player reports its own state over a named pipe, so a
//! check reads ground truth instead of trusting a window. Nothing runs, and
//! nothing is counted, unless the player was started with a [`DiagHub`].

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use aioscreen_lcd::DeviceInfo;

use crate::{PlaybackState, Sample};

/// The pipe `aioscreen play --diag` serves and `aioscreen diag` reads.
pub const DEFAULT_PIPE: &str = "aioscreenlite-diag";

#[derive(Default)]
struct Live {
    theme: String,
    lcd: String,
    state: Option<PlaybackState>,
    reason: String,
    widgets: Vec<String>,
    pc: String,
    settings: String,
    preview: String,
}

/// Shared between the player (writes, once per tick) and the pipe thread
/// (reads, once per request).
pub struct DiagHub {
    started: Instant,
    frames: AtomicU64,
    keep_alives: AtomicU64,
    live: Mutex<Live>,
}

impl DiagHub {
    pub fn new(theme: &str, info: &DeviceInfo) -> Arc<Self> {
        let (w, h) = info.frame_size();
        Arc::new(Self {
            started: Instant::now(),
            frames: AtomicU64::new(0),
            keep_alives: AtomicU64::new(0),
            live: Mutex::new(Live {
                theme: theme.to_owned(),
                lcd: format!(
                    "connected model={} firmware={} frame={w}x{h}",
                    info.model, info.version
                ),
                ..Live::default()
            }),
        })
    }

    pub(crate) fn frame_sent(&self, state: PlaybackState, reason: &str, widgets: &[Sample]) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        let mut live = self.live.lock().unwrap();
        live.state = Some(state);
        reason.clone_into(&mut live.reason);
        live.widgets = widgets.iter().map(Sample::to_string).collect();
    }

    /// The Playback State when nothing was sent (LCD Off, or no LCD).
    pub(crate) fn idle(&self, state: PlaybackState, reason: &str) {
        let mut live = self.live.lock().unwrap();
        live.state = Some(state);
        reason.clone_into(&mut live.reason);
    }

    /// The Theme now playing, after a switch.
    pub fn set_theme(&self, label: &str) {
        label.clone_into(&mut self.live.lock().unwrap().theme);
    }

    pub(crate) fn set_pc(&self, pc: &str) {
        pc.clone_into(&mut self.live.lock().unwrap().pc);
    }

    /// What the Edit Preview is doing, in a line; `off` when there is none.
    pub(crate) fn set_preview(&self, note: &str) {
        note.clone_into(&mut self.live.lock().unwrap().preview);
    }

    pub(crate) fn set_settings(&self, note: &str) {
        note.clone_into(&mut self.live.lock().unwrap().settings);
    }

    pub(crate) fn set_lcd(&self, note: &str) {
        note.clone_into(&mut self.live.lock().unwrap().lcd);
    }

    pub(crate) fn kept_alive(&self, state: PlaybackState, reason: &str) {
        self.keep_alives.fetch_add(1, Ordering::Relaxed);
        let mut live = self.live.lock().unwrap();
        live.state = Some(state);
        reason.clone_into(&mut live.reason);
    }

    /// The report: `key=value` lines. `usage` is the process's CPU and memory
    /// since the previous report.
    pub fn report(&self, usage: &Usage) -> String {
        let live = self.live.lock().unwrap();
        let frames = self.frames.load(Ordering::Relaxed);
        let uptime = self.started.elapsed().as_secs_f64();
        let mut out = String::new();
        let line = |out: &mut String, k: &str, v: &dyn std::fmt::Display| {
            let _ = writeln!(out, "{k}={v}");
        };
        line(
            &mut out,
            "state",
            &live.state.map_or("starting", PlaybackState::name),
        );
        line(&mut out, "reason", &live.reason);
        line(&mut out, "pc", &live.pc);
        line(&mut out, "settings", &live.settings);
        let preview = if live.preview.is_empty() {
            "off"
        } else {
            &live.preview
        };
        line(&mut out, "preview", &preview);
        line(&mut out, "theme", &live.theme);
        line(&mut out, "lcd", &live.lcd);
        line(&mut out, "frames_sent", &frames);
        line(
            &mut out,
            "keep_alives",
            &self.keep_alives.load(Ordering::Relaxed),
        );
        line(&mut out, "fps", &format!("{:.2}", usage.fps(frames)));
        line(&mut out, "uptime_s", &format!("{uptime:.1}"));
        line(
            &mut out,
            "cpu_percent",
            &format!("{:.2}", usage.cpu_percent),
        );
        line(
            &mut out,
            "working_set_mb",
            &format!("{:.1}", usage.working_set_mb),
        );
        for (i, text) in live.widgets.iter().enumerate() {
            line(&mut out, &format!("widget.{i}"), text);
        }
        out
    }
}

/// Process CPU and memory, measured at report time.
pub struct Usage {
    /// Of the whole machine (all logical processors), since the last report.
    pub cpu_percent: f64,
    pub working_set_mb: f64,
    frames_since: f64,
    window_s: f64,
}

impl Usage {
    fn fps(&self, frames: u64) -> f64 {
        if self.window_s <= 0.0 {
            return 0.0;
        }
        (frames as f64 - self.frames_since) / self.window_s
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::Write;
    use std::os::windows::io::FromRawHandle;
    use std::sync::Arc;
    use std::time::Instant;

    use super::{DiagHub, Usage};

    type Handle = *mut c_void;
    const INVALID: Handle = -1isize as Handle;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer: u32,
            in_buffer: u32,
            default_timeout: u32,
            security: *mut c_void,
        ) -> Handle;
        fn ConnectNamedPipe(pipe: Handle, overlapped: *mut c_void) -> i32;
        fn FlushFileBuffers(file: Handle) -> i32;
        fn GetCurrentProcess() -> Handle;
        fn GetProcessTimes(
            process: Handle,
            creation: *mut u64,
            exit: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
        fn K32GetProcessMemoryInfo(process: Handle, counters: *mut MemoryCounters, cb: u32) -> i32;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn CloseHandle(handle: isize) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut isize) -> i32;
        fn GetTokenInformation(
            token: isize,
            class: u32,
            info: *mut c_void,
            length: u32,
            returned: *mut u32,
        ) -> i32;
        fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl: *const u16,
            revision: u32,
            descriptor: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
    }

    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }

    /// Who may open the pipe: this user (the verification tools run as them,
    /// unelevated), SYSTEM and Administrators. Nobody else, so another
    /// account cannot read the report or add a pipe instance of its own.
    fn owner_only() -> std::io::Result<SecurityAttributes> {
        const TOKEN_QUERY: u32 = 0x8;
        const TOKEN_USER: u32 = 1;
        let fail = std::io::Error::last_os_error;
        // SAFETY: each buffer is sized by the call before it; every handle
        // and allocation is released on every path.
        unsafe {
            let mut token = 0isize;
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(fail());
            }
            let mut buf = vec![0u64; 64];
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TOKEN_USER,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut len,
            );
            CloseHandle(token);
            if ok == 0 {
                return Err(fail());
            }
            // TOKEN_USER starts with the SID's pointer.
            let sid = *(buf.as_ptr() as *const *mut c_void);
            let mut text = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut text) == 0 {
                return Err(fail());
            }
            let user_len = (0..).take_while(|&i| *text.add(i) != 0).count();
            let user = String::from_utf16_lossy(std::slice::from_raw_parts(text, user_len));
            LocalFree(text.cast());
            let sddl: Vec<u16> = format!("D:P(A;;GA;;;{user})(A;;GA;;;SY)(A;;GA;;;BA)")
                .encode_utf16()
                .chain([0])
                .collect();
            let mut descriptor = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(fail());
            }
            // Kept for the life of the process: every instance uses it.
            Ok(SecurityAttributes {
                length: std::mem::size_of::<SecurityAttributes>() as u32,
                descriptor,
                inherit: 0,
            })
        }
    }

    #[repr(C)]
    #[derive(Default)]
    struct MemoryCounters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        rest: [usize; 6],
    }

    /// CPU time of this process in 100 ns units.
    fn cpu_time() -> u64 {
        let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: the pointers are to live locals of the FILETIME size.
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
        k + u
    }

    fn working_set() -> usize {
        let mut counters = MemoryCounters {
            cb: std::mem::size_of::<MemoryCounters>() as u32,
            ..Default::default()
        };
        // SAFETY: `counters` is a PROCESS_MEMORY_COUNTERS-sized buffer.
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
        counters.working_set
    }

    /// Serves reports on `\\.\pipe\<name>` from a background thread that
    /// sleeps in `ConnectNamedPipe` until a client asks.
    pub fn serve(hub: Arc<DiagHub>, name: &str) -> std::io::Result<()> {
        let wide: Vec<u16> = format!(r"\\.\pipe\{name}")
            .encode_utf16()
            .chain([0])
            .collect();
        // Create the first instance now, so the pipe exists when we return
        // and a bad name fails here. It must be the first instance of that
        // name: if another program made the pipe first, it would answer for
        // us, so that is an error, not something to join.
        let security = owner_only()?;
        let first = create(&wide, &security, true)? as usize;
        let descriptor = security.descriptor as usize;
        std::thread::Builder::new()
            .name("diag".into())
            .spawn(move || {
                let cpus = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
                let mut last = (Instant::now(), cpu_time(), 0.0f64);
                let security = SecurityAttributes {
                    length: std::mem::size_of::<SecurityAttributes>() as u32,
                    descriptor: descriptor as *mut c_void,
                    inherit: 0,
                };
                let mut next = Some(first as Handle);
                loop {
                    let Some(handle) = next.take() else {
                        return;
                    };
                    // SAFETY: `handle` is a pipe we created.
                    unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
                    let now = Instant::now();
                    let cpu = cpu_time();
                    let window = now.duration_since(last.0).as_secs_f64();
                    let cpu_s = (cpu - last.1) as f64 / 1e7;
                    let frames = hub.frames.load(std::sync::atomic::Ordering::Relaxed);
                    let usage = Usage {
                        cpu_percent: if window > 0.0 {
                            cpu_s / window / cpus * 100.0
                        } else {
                            0.0
                        },
                        working_set_mb: working_set() as f64 / (1024.0 * 1024.0),
                        frames_since: last.2,
                        window_s: window,
                    };
                    last = (now, cpu, frames as f64);
                    let text = hub.report(&usage);
                    // The next instance exists before this one closes, so
                    // the name is never free for another program to take.
                    next = create(&wide, &security, false).ok();
                    // SAFETY: File takes ownership of the handle and closes it.
                    let mut file = unsafe { File::from_raw_handle(handle) };
                    let _ = file.write_all(text.as_bytes());
                    // Flushing a pipe waits until the client has read it all;
                    // closing is what ends the client's read, a disconnect would fail it.
                    unsafe {
                        FlushFileBuffers(file_handle(&file));
                    }
                    drop(file);
                }
            })?;
        Ok(())
    }

    fn file_handle(file: &File) -> Handle {
        use std::os::windows::io::AsRawHandle;
        file.as_raw_handle()
    }

    fn create(wide: &[u16], security: &SecurityAttributes, first: bool) -> std::io::Result<Handle> {
        const OUTBOUND: u32 = 2;
        const FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
        const BYTE_WAIT: u32 = 0;
        // Local clients only: the report names the Theme and widget texts.
        const REJECT_REMOTE_CLIENTS: u32 = 0x8;
        let open_mode = if first {
            OUTBOUND | FIRST_PIPE_INSTANCE
        } else {
            OUTBOUND
        };
        // SAFETY: `wide` is NUL-terminated; `security` outlives the call.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                open_mode,
                BYTE_WAIT | REJECT_REMOTE_CLIENTS,
                // The one being answered and the next, waiting.
                2,
                8192,
                0,
                0,
                (security as *const SecurityAttributes).cast_mut().cast(),
            )
        };
        if handle == INVALID {
            return Err(std::io::Error::last_os_error());
        }
        Ok(handle)
    }

    /// Reads one report from a running player.
    pub fn read(name: &str) -> std::io::Result<String> {
        use std::io::Read;
        let path = format!(r"\\.\pipe\{name}");
        let mut last = None;
        for _ in 0..20 {
            match File::open(&path) {
                Ok(mut file) => {
                    let mut text = String::new();
                    file.read_to_string(&mut text)?;
                    return Ok(text);
                }
                Err(err) => {
                    last = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        Err(last.unwrap())
    }
}

#[cfg(windows)]
pub use windows::{read, serve};

#[cfg(not(windows))]
pub fn serve(_hub: Arc<DiagHub>, _name: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("Diag needs Windows"))
}

#[cfg(not(windows))]
pub fn read(_name: &str) -> std::io::Result<String> {
    Err(std::io::Error::other("Diag needs Windows"))
}
