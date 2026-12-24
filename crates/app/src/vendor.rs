//! The Vendor App (LOVINGCOOL MONITOR): finding it, closing it, and its
//! autostart. It holds the LCD's serial port while it runs, so the player
//! refuses to start beside it.
//!
//! The decisions are pure functions over a process list and the autostart
//! task's state, so tests feed them made-up lists.

use std::path::{Path, PathBuf};

/// The Vendor App's executable name.
pub const VENDOR_EXE: &str = "LOVINGCOOL MONITOR.exe";

/// Where the Vendor App installs itself.
pub const VENDOR_DIR: &str = r"C:\Program Files\LOVINGCOOL MONITOR";

/// The scheduled task that starts the Vendor App at logon.
pub const VENDOR_TASK: &str = "LOVINGCOOL_MONITOR_INTERNAL";

/// The scheduled task that starts Jungle Leopard Display (JLD) at logon.
pub const JLD_TASK: &str = "Jungle_Leopard_Display";

/// One running process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// The executable's file name, as the process list gives it.
    pub name: String,
    /// The full path, when Windows lets us read it.
    pub path: Option<PathBuf>,
}

/// The processes that belong to the Vendor App: its executable by name, or
/// anything running from its install folder (its Electron helpers share the
/// name; its updater does not).
pub fn vendor_processes(processes: &[Process]) -> Vec<u32> {
    let dir = Path::new(VENDOR_DIR);
    processes
        .iter()
        .filter(|p| {
            p.name.eq_ignore_ascii_case(VENDOR_EXE)
                || p.path
                    .as_deref()
                    .is_some_and(|path| starts_with_ci(path, dir))
        })
        .map(|p| p.pid)
        .collect()
}

fn starts_with_ci(path: &Path, dir: &Path) -> bool {
    let (path, dir) = (path.to_string_lossy(), dir.to_string_lossy());
    // Bytes, not str slices: a multibyte character may straddle dir.len().
    let (path, dir) = (path.as_bytes(), dir.as_bytes());
    path.len() > dir.len()
        && path[..dir.len()].eq_ignore_ascii_case(dir)
        && matches!(path[dir.len()], b'\\' | b'/')
}

/// A vendor app's logon task, as `schtasks` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autostart {
    Enabled,
    Disabled,
    /// No such task: the app is not set to start, or not installed.
    Missing,
}

/// Whether to offer to turn a vendor app's autostart off: only while it
/// is on, and only once (`asked` is whether the user has already answered).
pub fn offer_autostart_off(autostart: Autostart, asked: bool) -> bool {
    autostart == Autostart::Enabled && !asked
}

/// Reads the task's state from `schtasks /Query /TN <task> /FO CSV /NH`
/// output: `"\TASK","next run","Ready"` (or `"Disabled"`).
pub fn parse_task_status(csv: &str) -> Autostart {
    let Some(line) = csv.lines().find(|l| !l.trim().is_empty()) else {
        return Autostart::Missing;
    };
    let status = line
        .rsplit(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('"');
    if status.eq_ignore_ascii_case("Disabled") {
        Autostart::Disabled
    } else {
        Autostart::Enabled
    }
}

/// The marker that records the question about `task` was answered.
pub fn asked_marker(settings_dir: &Path, task: &str) -> PathBuf {
    settings_dir.join(if task == JLD_TASK {
        "jld-autostart-asked"
    } else {
        "vendor-autostart-asked"
    })
}

#[cfg(windows)]
pub use real::*;

#[cfg(windows)]
mod real {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };

    use super::{parse_task_status, Autostart, Process};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Every process on the PC, with its path where it can be read.
    pub fn processes() -> Vec<Process> {
        let mut out = Vec::new();
        // SAFETY: a snapshot handle is closed below; the entry's size is set
        // before the first call as the API requires.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                out.push(Process {
                    pid: entry.th32ProcessID,
                    name,
                    path: image_path(entry.th32ProcessID),
                });
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
        }
        out
    }

    pub fn image_path(pid: u32) -> Option<PathBuf> {
        // SAFETY: the handle is checked and closed; the buffer outlives the call.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(process);
            (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
        }
    }

    /// Ends each process and waits up to 5 s for it. The Vendor App runs
    /// elevated, so this works only from an elevated player (the logon task
    /// starts it so).
    pub fn close(pids: &[u32]) -> Result<(), String> {
        for &pid in pids {
            // SAFETY: the handle is checked and closed.
            unsafe {
                let process = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
                if process.is_null() {
                    // Already gone is fine; refused is not.
                    if super::vendor_processes(&processes()).contains(&pid) {
                        return Err(format!(
                            "Windows refused to close process {pid}. The Vendor App runs as \
                             administrator: quit it from its tray icon, or start AIOScreenLite \
                             with its logon task (it runs elevated)."
                        ));
                    }
                    continue;
                }
                TerminateProcess(process, 0);
                WaitForSingleObject(process, 5000);
                CloseHandle(process);
            }
        }
        Ok(())
    }

    pub fn autostart(task: &str) -> Autostart {
        let out = Command::new(aioscreen_player::sysdirs::system32().join("schtasks.exe"))
            .args(["/Query", "/TN", task, "/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match out {
            Ok(out) if out.status.success() => {
                parse_task_status(&String::from_utf8_lossy(&out.stdout))
            }
            _ => Autostart::Missing,
        }
    }

    pub fn disable_autostart(task: &str) -> Result<(), String> {
        let out = Command::new(aioscreen_player::sysdirs::system32().join("schtasks.exe"))
            .args(["/Change", "/TN", task, "/DISABLE"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "schtasks could not disable {task} (it needs administrator rights): {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }
}
