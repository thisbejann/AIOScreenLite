//! A window (and optionally a tone) that puts the PC into a real Trigger
//! state for verification: focused, maximized, fullscreen, playing audio.
//! Run by the E2E tests and by the verify skill's `scenario.ps1`; not part of
//! the player.
//!
//!   testwin [--mode normal|maximized|fullscreen] [--monitor N]
//!           [--title TEXT] [--tone] [--seconds N]
//!   testwin --post-display on|off --player PID
//!
//! It prints one `ready ...` line once the window is up, then stays until
//! killed or `--seconds` pass.
//!
//! `--post-display off|on --player PID` instead tells the player with that
//! pid, started with `--test-signals` that the display went to sleep or woke, and exits. It
//! posts the player's own developer message, so no monitor is touched; the
//! real power broadcast is not exercised.

#[cfg(not(windows))]
fn main() {
    eprintln!("testwin needs Windows");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    type Hwnd = isize;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct WndClass {
        size: u32,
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
        small_icon: isize,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
    }

    #[repr(C)]
    struct Paint {
        hdc: isize,
        erase: i32,
        rect: Rect,
        restore: i32,
        update: i32,
        reserved: [u8; 32],
    }

    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDPIAware() -> i32;
        fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
        fn PostMessageW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> i32;
        fn RegisterClassExW(class: *const WndClass) -> u16;
        fn CreateWindowExW(
            ex: u32,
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
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn GetForegroundWindow() -> Hwnd;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn AttachThreadInput(from: u32, to: u32, attach: i32) -> i32;
        fn IsZoomed(hwnd: Hwnd) -> i32;
        fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
        fn PostQuitMessage(code: i32);
        fn SetTimer(hwnd: Hwnd, id: usize, ms: u32, proc: *const c_void) -> usize;
        fn BeginPaint(hwnd: Hwnd, paint: *mut Paint) -> isize;
        fn EndPaint(hwnd: Hwnd, paint: *const Paint) -> i32;
        fn DrawTextW(hdc: isize, text: *const u16, len: i32, rect: *mut Rect, format: u32) -> i32;
        fn EnumDisplayMonitors(
            hdc: isize,
            clip: *const Rect,
            proc: unsafe extern "system" fn(isize, isize, *mut Rect, isize) -> i32,
            data: isize,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateSolidBrush(color: u32) -> isize;
        fn SetBkMode(hdc: isize, mode: i32) -> i32;
        fn SetTextColor(hdc: isize, color: u32) -> u32;
    }

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u8, module: isize, flags: u32) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    const WM_DESTROY: u32 = 0x0002;
    const WM_PAINT: u32 = 0x000F;
    const WM_TIMER: u32 = 0x0113;
    const READY_TIMER: usize = 1;
    const EXIT_TIMER: usize = 2;

    static mut LABEL: Vec<u16> = Vec::new();

    unsafe extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize {
        match msg {
            WM_PAINT => {
                let mut paint: Paint = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut paint);
                SetBkMode(hdc, 1);
                SetTextColor(hdc, 0x00FF_FFFF);
                let mut rect = Rect::default();
                GetClientRect(hwnd, &mut rect);
                let label = &*std::ptr::addr_of!(LABEL);
                // DT_CENTER | DT_VCENTER | DT_SINGLELINE
                DrawTextW(hdc, label.as_ptr(), label.len() as i32, &mut rect, 0x25);
                EndPaint(hwnd, &paint);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }

    unsafe extern "system" fn collect(_m: isize, _dc: isize, rect: *mut Rect, data: isize) -> i32 {
        (*(data as *mut Vec<Rect>)).push(*rect);
        1
    }

    fn monitors() -> Vec<Rect> {
        let mut found: Vec<Rect> = Vec::new();
        // SAFETY: the callback only pushes into the Vec we pass.
        unsafe { EnumDisplayMonitors(0, null(), collect, &mut found as *mut _ as isize) };
        found
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// 16-bit mono 440 Hz, quiet but audible to a session meter.
    fn tone() -> Vec<u8> {
        let rate = 22_050u32;
        let samples: Vec<i16> = (0..rate)
            .map(|i| {
                let t = f64::from(i) / f64::from(rate);
                ((t * 440.0 * std::f64::consts::TAU).sin() * 3000.0) as i16
            })
            .collect();
        let data = samples.len() as u32 * 2;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + data).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 2).to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data.to_le_bytes());
        for s in samples {
            wav.extend(s.to_le_bytes());
        }
        wav
    }

    struct Options {
        mode: String,
        monitor: usize,
        title: String,
        tone: bool,
        seconds: Option<u32>,
    }

    fn options() -> Options {
        let mut o = Options {
            mode: "normal".into(),
            monitor: 0,
            title: "AIOScreenLite testwin".into(),
            tone: false,
            seconds: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().expect("a flag is missing its value");
            match arg.as_str() {
                "--post-display" => {
                    let state = value();
                    let flag = args.next().filter(|f| f == "--player");
                    let pid = args.next().and_then(|p| p.parse().ok());
                    match (flag, pid) {
                        (Some(_), Some(pid)) => post_display(&state, pid),
                        _ => panic!("--post-display needs --player PID"),
                    }
                }
                "--mode" => o.mode = value(),
                "--monitor" => o.monitor = value().parse().expect("--monitor takes a number"),
                "--title" => o.title = value(),
                "--seconds" => o.seconds = Some(value().parse().expect("--seconds takes a number")),
                "--tone" => o.tone = true,
                other => panic!("unknown option {other}"),
            }
        }
        o
    }

    /// Tells a `--test-signals` player the display slept (`off`) or woke
    /// (`on`), then exits: 0 delivered, 3 no such player.
    fn post_display(state: &str, pid: u32) -> ! {
        use aioscreen_player::{window_title, WINDOW_CLASS, WM_SIMULATE_DISPLAY};
        let class = wide(WINDOW_CLASS);
        let title = wide(&window_title(pid));
        // SAFETY: finds a window by class and posts it one message.
        let posted = unsafe {
            let window = FindWindowW(class.as_ptr(), title.as_ptr());
            window != 0
                && PostMessageW(window, WM_SIMULATE_DISPLAY, usize::from(state == "off"), 0) != 0
        };
        println!("display={state} delivered={posted}");
        std::process::exit(if posted { 0 } else { 3 });
    }

    pub fn run() {
        let o = options();
        // SAFETY: plain Win32 calls with values this function owns.
        unsafe {
            SetProcessDPIAware();
            let screens = monitors();
            let screen = *screens.get(o.monitor).unwrap_or_else(|| {
                eprintln!("no monitor {} (there are {})", o.monitor, screens.len());
                std::process::exit(2);
            });
            let label = format!("{} [{}]", o.title, o.mode);
            *std::ptr::addr_of_mut!(LABEL) = label.encode_utf16().collect();
            let class = wide("AioScreenLiteTestWin");
            let class_def = WndClass {
                size: std::mem::size_of::<WndClass>() as u32,
                style: 0,
                proc: wnd_proc,
                class_extra: 0,
                window_extra: 0,
                instance: 0,
                icon: 0,
                cursor: 0,
                background: CreateSolidBrush(0x0060_2A10),
                menu: null(),
                class_name: class.as_ptr(),
                small_icon: 0,
            };
            RegisterClassExW(&class_def);
            let (style, x, y, w, h) = match o.mode.as_str() {
                // WS_POPUP | WS_VISIBLE: no frame, covers the monitor.
                "fullscreen" => (
                    0x9000_0000u32,
                    screen.left,
                    screen.top,
                    screen.right - screen.left,
                    screen.bottom - screen.top,
                ),
                // WS_OVERLAPPEDWINDOW | WS_VISIBLE
                _ => (
                    0x10CF_0000u32,
                    screen.left + 120,
                    screen.top + 120,
                    900,
                    600,
                ),
            };
            let title = wide(&o.title);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                style,
                x,
                y,
                w,
                h,
                0,
                0,
                0,
                null(),
            );
            if hwnd == 0 {
                eprintln!("CreateWindowEx failed");
                std::process::exit(1);
            }
            if o.mode == "maximized" {
                ShowWindow(hwnd, 3);
            }
            take_foreground(hwnd);
            let wav = tone();
            let tone_state = if o.tone {
                // SND_ASYNC | SND_LOOP | SND_MEMORY | SND_NODEFAULT
                if PlaySoundW(wav.as_ptr(), 0, 0x1 | 0x8 | 0x4 | 0x2) != 0 {
                    "playing"
                } else {
                    "unavailable"
                }
            } else {
                "off"
            };
            SetTimer(hwnd, READY_TIMER, 400, null());
            if let Some(s) = o.seconds {
                SetTimer(hwnd, EXIT_TIMER, s * 1000, null());
            }
            let mut msg = Msg::default();
            while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                if msg.message == WM_TIMER && msg.hwnd == hwnd {
                    if msg.wparam == EXIT_TIMER {
                        break;
                    }
                    if msg.wparam == READY_TIMER {
                        status(hwnd, &o, screen, tone_state);
                        // One more poke in case the first was refused.
                        take_foreground(hwnd);
                        SetTimer(hwnd, READY_TIMER, 3_600_000, null());
                    }
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// Foreground rules block a plain SetForegroundWindow from a background
    /// process; sharing input state with the current foreground thread lets
    /// it through without synthesising any input.
    unsafe fn take_foreground(hwnd: Hwnd) {
        let current = GetForegroundWindow();
        let theirs = GetWindowThreadProcessId(current, null_mut());
        let ours = GetCurrentThreadId();
        if theirs != 0 && theirs != ours {
            AttachThreadInput(ours, theirs, 1);
            SetForegroundWindow(hwnd);
            AttachThreadInput(ours, theirs, 0);
        } else {
            SetForegroundWindow(hwnd);
        }
    }

    unsafe fn status(hwnd: Hwnd, o: &Options, screen: Rect, tone: &str) {
        let mut r = Rect::default();
        GetWindowRect(hwnd, &mut r);
        let covers = r.left <= screen.left
            && r.top <= screen.top
            && r.right >= screen.right
            && r.bottom >= screen.bottom;
        println!(
            "ready mode={} monitor={} rect={},{},{},{} zoomed={} covers_monitor={} foreground={} tone={}",
            o.mode,
            o.monitor,
            r.left,
            r.top,
            r.right,
            r.bottom,
            IsZoomed(hwnd) != 0,
            covers,
            GetForegroundWindow() == hwnd,
            tone
        );
    }
}
