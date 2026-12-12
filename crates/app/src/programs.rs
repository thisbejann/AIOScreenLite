//! The programs with a window open, for the App Rules picker.

/// A program the user can see: its executable name and one window title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub exe: String,
    pub title: String,
}

/// Programs with a visible, titled top-level window, one entry per
/// executable, sorted by name. This process is left out.
#[cfg(windows)]
pub fn with_windows() -> Vec<Program> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };

    unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the Vec passed to EnumWindows below, alive for
        // the whole enumeration.
        let found = unsafe { &mut *(list as *mut Vec<(u32, String)>) };
        unsafe {
            if IsWindowVisible(hwnd) == 0
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
            {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            found.push((pid, String::from_utf16_lossy(&buf[..len as usize])));
        }
        1
    }

    let mut found: Vec<(u32, String)> = Vec::new();
    // SAFETY: the callback only reads windows and writes to `found`.
    unsafe { EnumWindows(Some(each), &mut found as *mut _ as LPARAM) };
    let me = std::process::id();
    let mut programs: Vec<Program> = Vec::new();
    for (pid, title) in found {
        if pid == me {
            continue;
        }
        let Some(path) = crate::vendor::image_path(pid) else {
            continue;
        };
        let Some(exe) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let lower = exe.to_lowercase();
        if [
            "explorer.exe",
            "applicationframehost.exe",
            "textinputhost.exe",
            "shellexperiencehost.exe",
        ]
        .contains(&lower.as_str())
            || programs.iter().any(|p| p.exe.eq_ignore_ascii_case(&exe))
        {
            continue;
        }
        programs.push(Program { exe, title });
    }
    programs.sort_by_key(|p| p.exe.to_lowercase());
    programs
}

#[cfg(not(windows))]
pub fn with_windows() -> Vec<Program> {
    Vec::new()
}
