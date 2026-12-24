//! The real [`Signals`] on Windows.
//!
//! - **Windows** (focused, maximized, fullscreen): WinEvent hooks on a thread
//!   that sleeps in `GetMessageW`. An event only arms a 100 ms timer; one
//!   pass over the top-level windows runs when it fires, so a window being
//!   dragged costs ten passes a second, and an idle desktop costs none.
//! - **Display asleep**: `GUID_CONSOLE_DISPLAY_STATE` power-setting
//!   notifications to a hidden window.
//! - **Audio**: Windows has no event for "a signal is playing" (a session can
//!   be active and silent), so while the audio Trigger can matter a thread
//!   reads the default output's peak meter five times a second.
//! - **Running programs**: a process snapshot every 2 s, only while an App
//!   Rule asks "when running".

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::{AudioGate, Needs, PcState, Signals};

type Hwnd = isize;

/// The class of the hidden window; `testwin --post-display` finds it.
pub const WINDOW_CLASS: &str = "AIOScreenLiteSignals";
/// The hidden window's title, so a tool can address one player by its pid.
pub fn window_title(pid: u32) -> String {
    format!("{WINDOW_CLASS} {pid}")
}

/// A developer message (only with `simulate`): wParam 1 = display asleep.
pub const WM_SIMULATE_DISPLAY: u32 = 0x8000 + 0x41;
const WM_NEEDS: u32 = 0x8000 + 0x42;
const WM_POWERBROADCAST: u32 = 0x218;
const WM_TIMER: u32 = 0x113;
const PBT_POWERSETTINGCHANGE: usize = 0x8013;
const TIMER_WINDOWS: usize = 1;
const TIMER_PROCESSES: usize = 2;
const SETTLE: u32 = 100;
const PROCESS_POLL: u32 = 2000;

const EVENT_SYSTEM_FOREGROUND: u32 = 0x3;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x16;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x17;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const OBJID_WINDOW: i32 = 0;

const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const DWMWA_CLOAKED: u32 = 14;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const TH32CS_SNAPPROCESS: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
}

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct WndClass {
    style: u32,
    proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

/// GUID_CONSOLE_DISPLAY_STATE.
const DISPLAY_STATE: Guid = Guid(
    0x6fe6_9556,
    0x704a,
    0x47a0,
    [0x8f, 0x24, 0xc2, 0x8d, 0x93, 0x6f, 0xda, 0x47],
);

#[repr(C)]
struct PowerBroadcastSetting {
    power_setting: Guid,
    data_length: u32,
    data: [u8; 1],
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    exe: [u16; 260],
}

type WinEventProc = unsafe extern "system" fn(isize, u32, Hwnd, i32, i32, u32, u32);
type EnumProc = unsafe extern "system" fn(Hwnd, isize) -> i32;

#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(
        min: u32,
        max: u32,
        module: isize,
        proc: WinEventProc,
        pid: u32,
        thread: u32,
        flags: u32,
    ) -> isize;
    fn UnhookWinEvent(hook: isize) -> i32;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: isize,
        instance: isize,
        param: *const c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostMessageW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> i32;
    fn SetTimer(hwnd: Hwnd, id: usize, ms: u32, proc: *const c_void) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
    fn RegisterPowerSettingNotification(recipient: isize, guid: *const Guid, flags: u32) -> isize;
    fn EnumWindows(proc: EnumProc, param: isize) -> i32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn IsZoomed(hwnd: Hwnd) -> i32;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
    fn GetClassNameW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn GetForegroundWindow() -> Hwnd;
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(handle: isize) -> i32;
    fn QueryFullProcessImageNameW(
        process: isize,
        flags: u32,
        name: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    fn Process32FirstW(snapshot: isize, entry: *mut ProcessEntry) -> i32;
    fn Process32NextW(snapshot: isize, entry: *mut ProcessEntry) -> i32;
}

/// `DwmGetWindowAttribute`, found at run time: the GNU toolchain ships no
/// import library for dwmapi.
fn cloaked(hwnd: Hwnd) -> bool {
    use std::cell::OnceCell;

    use crate::sensors::dll::Dll;
    type Get = unsafe extern "system" fn(Hwnd, u32, *mut c_void, u32) -> i32;
    // Only the signal thread asks, so the library lives in a thread local.
    thread_local! {
        static GET: OnceCell<Option<(Dll, Get)>> = const { OnceCell::new() };
    }
    GET.with(|cell| {
        let found = cell.get_or_init(|| {
            let dll = Dll::load("dwmapi.dll")?;
            let proc = dll.symbol("DwmGetWindowAttribute")?;
            // SAFETY: the export has this signature.
            Some((dll, unsafe {
                std::mem::transmute::<*const c_void, Get>(proc)
            }))
        });
        let mut value = 0u32;
        // SAFETY: writes one u32 for the cloaked attribute.
        found.as_ref().is_some_and(|(_, get)| unsafe {
            get(hwnd, DWMWA_CLOAKED, (&mut value as *mut u32).cast(), 4) == 0 && value != 0
        })
    })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// State shared by the player and the signal threads.
struct Shared {
    state: Mutex<(PcState, u64)>,
    changed: Condvar,
    watched: Mutex<Needs>,
    audio_wanted: AtomicBool,
    window: Mutex<Hwnd>,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut PcState)) {
        let mut guard = self.state.lock().unwrap();
        let before = guard.0.clone();
        change(&mut guard.0);
        if guard.0 != before {
            guard.1 += 1;
            self.changed.notify_all();
        }
    }
}

pub struct WatchedSignals {
    shared: Arc<Shared>,
    seen: u64,
    audio: thread::Thread,
}

impl WatchedSignals {
    /// Starts the watchers. With `simulate`, the hidden window also takes the
    /// developer message that fakes a display sleeping (the real monitors are
    /// never touched).
    pub fn start(simulate: bool) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new((PcState::default(), 0)),
            changed: Condvar::new(),
            watched: Mutex::new(Needs::default()),
            audio_wanted: AtomicBool::new(false),
            window: Mutex::new(0),
        });
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let for_thread = Arc::clone(&shared);
        thread::Builder::new()
            .name("signals".into())
            .spawn(move || message_loop(for_thread, simulate, ready_tx))?;
        ready_rx
            .recv()
            .map_err(|_| std::io::Error::other("the signal thread died"))??;
        let for_audio = Arc::clone(&shared);
        let audio = thread::Builder::new()
            .name("audio-meter".into())
            .spawn(move || audio_loop(for_audio))?
            .thread()
            .clone();
        Ok(Self {
            shared,
            seen: 0,
            audio,
        })
    }
}

/// Ends a [`WatchedSignals::wait`] early from another thread, as a change on
/// the PC does: the tray uses it so a click is followed at once.
#[derive(Clone)]
pub struct Waker(Arc<Shared>);

impl Waker {
    pub fn wake(&self) {
        let mut guard = self.0.state.lock().unwrap();
        guard.1 += 1;
        self.0.changed.notify_all();
    }
}

impl WatchedSignals {
    /// The same watchers for another player: each follows every change.
    pub fn share(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            seen: 0,
            audio: self.audio.clone(),
        }
    }

    pub fn waker(&self) -> Waker {
        Waker(Arc::clone(&self.shared))
    }
}

impl Signals for WatchedSignals {
    fn state(&mut self) -> PcState {
        let guard = self.shared.state.lock().unwrap();
        self.seen = guard.1;
        guard.0.clone()
    }

    fn configure(&mut self, needs: &Needs) {
        *self.shared.watched.lock().unwrap() = needs.clone();
        self.shared
            .audio_wanted
            .store(needs.audio, Ordering::Relaxed);
        self.audio.unpark();
        // Answer "is it running?" before the first decision, not a message later.
        scan_processes(&self.shared);
        let window = *self.shared.window.lock().unwrap();
        if window != 0 {
            // SAFETY: posting to a window of this process; failure is harmless.
            unsafe { PostMessageW(window, WM_NEEDS, 0, 0) };
        }
    }

    fn wait(&mut self, max: Duration) -> bool {
        let guard = self.shared.state.lock().unwrap();
        if guard.1 == self.seen {
            let _ = self.shared.changed.wait_timeout(guard, max).unwrap();
        }
        true
    }
}

struct Context {
    shared: Arc<Shared>,
    window: Hwnd,
    timer_armed: bool,
    simulate: bool,
}

thread_local! {
    static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
}

fn message_loop(
    shared: Arc<Shared>,
    simulate: bool,
    ready: std::sync::mpsc::Sender<std::io::Result<()>>,
) {
    let class = wide(WINDOW_CLASS);
    // SAFETY: plain Win32 calls with live, NUL-terminated buffers; the window
    // procedure and hook callback are `extern "system"` with the right shapes.
    unsafe {
        let class_def = WndClass {
            style: 0,
            proc: window_proc,
            class_extra: 0,
            window_extra: 0,
            instance: GetModuleHandleW(null()),
            icon: 0,
            cursor: 0,
            background: 0,
            menu: null(),
            class_name: class.as_ptr(),
        };
        RegisterClassW(&class_def);
        let title = wide(&window_title(GetCurrentProcessId()));
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            class_def.instance,
            null(),
        );
        if window == 0 {
            let _ = ready.send(Err(std::io::Error::last_os_error()));
            return;
        }
        *shared.window.lock().unwrap() = window;
        RegisterPowerSettingNotification(window, &DISPLAY_STATE, 0);
        let hooks = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        ]
        .map(|(lo, hi)| SetWinEventHook(lo, hi, 0, on_event, 0, 0, 0));
        CONTEXT.with(|c| {
            *c.borrow_mut() = Some(Context {
                shared: Arc::clone(&shared),
                window,
                timer_armed: false,
                simulate,
            });
        });
        scan_windows(&shared);
        let _ = ready.send(Ok(()));
        let mut msg = Msg::default();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for hook in hooks {
            UnhookWinEvent(hook);
        }
    }
}

unsafe extern "system" fn on_event(
    _hook: isize,
    event: u32,
    hwnd: Hwnd,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // A window-level event only; cursor and caret moves are not ours. A
    // foreground change has no object id worth checking.
    if hwnd == 0 || (event != EVENT_SYSTEM_FOREGROUND && object != OBJID_WINDOW) {
        return;
    }
    CONTEXT.with(|c| {
        if let Some(ctx) = c.borrow_mut().as_mut() {
            if !ctx.timer_armed {
                ctx.timer_armed = true;
                // SAFETY: arms a timer on this thread's own window.
                unsafe { SetTimer(ctx.window, TIMER_WINDOWS, SETTLE, null()) };
            }
        }
    });
}

unsafe extern "system" fn window_proc(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_TIMER if w == TIMER_WINDOWS => {
            // SAFETY: killing this window's own timer.
            unsafe { KillTimer(hwnd, TIMER_WINDOWS) };
            let shared = CONTEXT.with(|c| {
                c.borrow_mut().as_mut().map(|ctx| {
                    ctx.timer_armed = false;
                    Arc::clone(&ctx.shared)
                })
            });
            if let Some(shared) = shared {
                scan_windows(&shared);
            }
            0
        }
        WM_TIMER if w == TIMER_PROCESSES => {
            let shared = CONTEXT.with(|c| c.borrow().as_ref().map(|ctx| Arc::clone(&ctx.shared)));
            if let Some(shared) = shared {
                scan_processes(&shared);
            }
            0
        }
        WM_NEEDS => {
            let shared = CONTEXT.with(|c| c.borrow().as_ref().map(|ctx| Arc::clone(&ctx.shared)));
            if let Some(shared) = shared {
                let any = !shared.watched.lock().unwrap().programs.is_empty();
                // SAFETY: arming or killing this window's own timer.
                unsafe {
                    if any {
                        SetTimer(hwnd, TIMER_PROCESSES, PROCESS_POLL, null());
                    } else {
                        KillTimer(hwnd, TIMER_PROCESSES);
                    }
                }
                scan_processes(&shared);
                scan_windows(&shared);
            }
            0
        }
        WM_POWERBROADCAST if w == PBT_POWERSETTINGCHANGE && l != 0 => {
            // SAFETY: for this notification lParam points to a
            // POWERBROADCAST_SETTING that lives for the call.
            let setting = unsafe { &*(l as *const PowerBroadcastSetting) };
            if setting.power_setting.0 == DISPLAY_STATE.0 && setting.data_length >= 4 {
                // SAFETY: `data_length` bytes follow the header.
                let state =
                    unsafe { std::ptr::read_unaligned(setting.data.as_ptr().cast::<u32>()) };
                set_display(state == 0);
            }
            1
        }
        WM_SIMULATE_DISPLAY => {
            let allowed = CONTEXT.with(|c| c.borrow().as_ref().is_some_and(|ctx| ctx.simulate));
            if allowed {
                set_display(w != 0);
            }
            0
        }
        // SAFETY: the default handler for messages we do not take.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn set_display(asleep: bool) {
    let shared = CONTEXT.with(|c| c.borrow_mut().as_mut().map(|ctx| Arc::clone(&ctx.shared)));
    if let Some(shared) = shared {
        shared.update(|pc| pc.display_asleep = asleep);
    }
}

fn process_image(pid: u32) -> Option<String> {
    // SAFETY: opens, queries and closes a process handle; the buffer is sized.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process == 0 {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn exe_key(pid: u32) -> String {
    process_image(pid)
        .map(|path| {
            Path::new(&path)
                .file_name()
                .map_or(String::new(), |n| n.to_string_lossy().to_lowercase())
        })
        .unwrap_or_default()
}

fn class_name(hwnd: Hwnd) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: the buffer length is passed.
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_shell(hwnd: Hwnd) -> bool {
    matches!(
        class_name(hwnd).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

fn pid_of(hwnd: Hwnd) -> u32 {
    let mut pid = 0;
    // SAFETY: writes one u32.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

struct Scan {
    own: u32,
    maximized: bool,
    fullscreen: bool,
    maximized_by: Vec<String>,
    fullscreen_by: Vec<String>,
}

unsafe extern "system" fn visit(hwnd: Hwnd, param: isize) -> i32 {
    // SAFETY: `param` is the `Scan` that `scan_windows` passed and outlives
    // the synchronous EnumWindows call.
    let scan = unsafe { &mut *(param as *mut Scan) };
    // SAFETY: Win32 queries about a window handle that may die underneath us,
    // which they report as failure.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 || pid_of(hwnd) == scan.own || is_shell(hwnd) {
            return 1;
        }
        if cloaked(hwnd) {
            return 1;
        }
        let mut rect = Rect::default();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return 1;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let zoomed = IsZoomed(hwnd) != 0;
        let mut info = MonitorInfo {
            size: std::mem::size_of::<MonitorInfo>() as u32,
            monitor: Rect::default(),
            work: Rect::default(),
            flags: 0,
        };
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let covers = GetMonitorInfoW(monitor, &mut info) != 0
            && rect.left <= info.monitor.left
            && rect.top <= info.monitor.top
            && rect.right >= info.monitor.right
            && rect.bottom >= info.monitor.bottom;
        // A maximized window with a title bar is "maximized"; a window that
        // covers the whole monitor without one is "fullscreen".
        let captioned = style & WS_CAPTION == WS_CAPTION;
        if covers && !captioned {
            scan.fullscreen = true;
            push_program(&mut scan.fullscreen_by, hwnd);
        } else if zoomed {
            scan.maximized = true;
            push_program(&mut scan.maximized_by, hwnd);
        }
    }
    1
}

fn push_program(list: &mut Vec<String>, hwnd: Hwnd) {
    let program = exe_key(pid_of(hwnd));
    // An elevated app's name cannot be read; it still counts, unnamed.
    if !program.is_empty() && !list.contains(&program) {
        list.push(program);
    }
}

fn scan_windows(shared: &Shared) {
    let mut scan = Scan {
        // SAFETY: no arguments.
        own: unsafe { GetCurrentProcessId() },
        maximized: false,
        fullscreen: false,
        maximized_by: Vec::new(),
        fullscreen_by: Vec::new(),
    };
    // SAFETY: `scan` outlives the synchronous call.
    unsafe { EnumWindows(visit, (&mut scan as *mut Scan) as isize) };
    // SAFETY: no arguments.
    let foreground = unsafe { GetForegroundWindow() };
    let focused = (foreground != 0 && pid_of(foreground) != scan.own && !is_shell(foreground))
        .then(|| exe_key(pid_of(foreground)));
    shared.update(|pc| {
        pc.maximized = scan.maximized;
        pc.fullscreen = scan.fullscreen;
        pc.maximized_by = scan.maximized_by;
        pc.fullscreen_by = scan.fullscreen_by;
        pc.focused = focused;
    });
}

fn scan_processes(shared: &Shared) {
    let wanted = shared.watched.lock().unwrap().programs.clone();
    let mut running = Vec::new();
    if !wanted.is_empty() {
        // SAFETY: a toolhelp snapshot walked with correctly sized entries.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot != -1 {
                let mut entry: ProcessEntry = std::mem::zeroed();
                entry.size = std::mem::size_of::<ProcessEntry>() as u32;
                let mut more = Process32FirstW(snapshot, &mut entry) != 0;
                while more {
                    let len = entry.exe.iter().position(|&c| c == 0).unwrap_or(260);
                    let name = String::from_utf16_lossy(&entry.exe[..len]).to_lowercase();
                    if wanted.contains(&name) && !running.contains(&name) {
                        running.push(name);
                    }
                    more = Process32NextW(snapshot, &mut entry) != 0;
                }
                CloseHandle(snapshot);
            }
        }
        running.sort();
    }
    shared.update(|pc| pc.running = running);
}

/// The default output's peak meter, through the three COM calls it takes
/// (no `windows` crate: it needs a MinGW toolchain to link on GNU hosts).
mod meter {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    use super::Guid;

    const CLSID_ENUMERATOR: Guid = Guid(
        0xBCDE_0395,
        0xE52F,
        0x467C,
        [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    );
    const IID_ENUMERATOR: Guid = Guid(
        0xA956_64D2,
        0x9614,
        0x4F35,
        [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    );
    const IID_METER: Guid = Guid(
        0xC022_16F6,
        0x8C67,
        0x4B5B,
        [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64],
    );
    const CLSCTX_ALL: u32 = 0x17;
    const COINIT_MULTITHREADED: u32 = 0;
    const E_RENDER: u32 = 0;
    const E_CONSOLE: u32 = 0;

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *const c_void, flags: u32) -> i32;
        fn CoCreateInstance(
            class: *const Guid,
            outer: *mut c_void,
            context: u32,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> i32;
    }

    /// A COM object is a pointer to a pointer to its method table.
    type Vtable = *const *const c_void;

    unsafe fn method(object: *mut c_void, index: usize) -> *const c_void {
        // SAFETY: the caller passes a live COM object and an index inside its table.
        unsafe { *(*(object as *const Vtable)).add(index) }
    }

    unsafe fn release(object: *mut c_void) {
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        // SAFETY: IUnknown::Release is slot 2 of every COM table.
        unsafe { std::mem::transmute::<*const c_void, Release>(method(object, 2))(object) };
    }

    pub fn init_thread() {
        // SAFETY: COM for a thread of its own.
        unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED) };
    }

    /// A peak meter on the current default output; released on drop.
    pub struct Meter(*mut c_void);

    impl Meter {
        pub fn open() -> Option<Self> {
            type Default =
                unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32;
            type Activate = unsafe extern "system" fn(
                *mut c_void,
                *const Guid,
                u32,
                *const c_void,
                *mut *mut c_void,
            ) -> i32;
            // SAFETY: standard COM calls; every interface obtained is released
            // and each HRESULT is checked before its out pointer is used.
            unsafe {
                let mut enumerator = null_mut();
                if CoCreateInstance(
                    &CLSID_ENUMERATOR,
                    null_mut(),
                    CLSCTX_ALL,
                    &IID_ENUMERATOR,
                    &mut enumerator,
                ) < 0
                {
                    return None;
                }
                let mut device = null_mut();
                let get_default: Default = std::mem::transmute(method(enumerator, 4));
                let hr = get_default(enumerator, E_RENDER, E_CONSOLE, &mut device);
                release(enumerator);
                if hr < 0 {
                    return None;
                }
                let mut meter = null_mut();
                let activate: Activate = std::mem::transmute(method(device, 3));
                let hr = activate(device, &IID_METER, CLSCTX_ALL, null(), &mut meter);
                release(device);
                (hr >= 0 && !meter.is_null()).then_some(Self(meter))
            }
        }

        /// The loudest sample lately, 0.0 to 1.0.
        pub fn peak(&self) -> f32 {
            type Peak = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
            let mut peak = 0.0;
            // SAFETY: GetPeakValue is slot 3 of IAudioMeterInformation.
            let hr = unsafe {
                std::mem::transmute::<*const c_void, Peak>(method(self.0, 3))(self.0, &mut peak)
            };
            if hr < 0 {
                0.0
            } else {
                peak
            }
        }
    }

    impl Drop for Meter {
        fn drop(&mut self) {
            // SAFETY: releases the one reference this value owns.
            unsafe { release(self.0) };
        }
    }
}

/// Real signal on the default output for about a second turns `audio` on;
/// about two seconds of quiet turns it off.
fn audio_loop(shared: Arc<Shared>) {
    const POLL: Duration = Duration::from_millis(200);
    const LOUD: f32 = 0.002;
    const REOPEN: Duration = Duration::from_secs(5);

    meter::init_thread();
    let mut open: Option<meter::Meter> = None;
    let mut opened = Instant::now();
    let mut gate = AudioGate::default();
    let mut on = false;
    loop {
        if !shared.audio_wanted.load(Ordering::Relaxed) {
            if on {
                on = false;
                shared.update(|pc| pc.audio = false);
            }
            gate.reset();
            open = None;
            thread::park();
            continue;
        }
        // The default output can change; look again now and then.
        if open.is_none() || opened.elapsed() > REOPEN {
            open = meter::Meter::open();
            opened = Instant::now();
        }
        let peak = open.as_ref().map_or(0.0, meter::Meter::peak);
        let next = gate.push(peak > LOUD);
        if next != on {
            on = next;
            shared.update(|pc| pc.audio = on);
        }
        thread::park_timeout(POLL);
    }
}
