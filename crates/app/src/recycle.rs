//! Deleting a file the way Explorer does: to the Recycle Bin, so it can be
//! restored.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::UI::Shell::{
    SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
    FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW,
};

/// Sends `path` to the Recycle Bin. Where it could only be deleted for good
/// (a drive with no Recycle Bin), Windows asks first.
pub fn recycle(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    // A list of paths: each ends in NUL, and another NUL ends the list.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let flags =
        FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING;
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        fFlags: flags as u16,
        ..Default::default()
    };
    // SAFETY: `op` is zeroed but for the fields set, and `from` is a
    // double-NUL-terminated list that outlives the call.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        // Not a Win32 error code: the function has its own.
        return Err(io::Error::other(format!(
            "Windows could not move {} to the Recycle Bin (error 0x{code:X})",
            path.display()
        )));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err(io::Error::other(format!(
            "{} was not moved to the Recycle Bin",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recycled_file_is_gone_from_its_folder() {
        // Only on CI: it would leave a file in a developer's Recycle Bin.
        if std::env::var_os("CI").is_none() {
            eprintln!("SKIPPED: recycling a real file runs only on CI");
            return;
        }
        let file =
            std::env::temp_dir().join(format!("aioscreenlite-recycle-{}.json", std::process::id()));
        std::fs::write(&file, b"{}").unwrap();
        recycle(&file).unwrap();
        assert!(!file.exists());
        assert!(recycle(&file).is_err(), "there is nothing left to recycle");
    }
}
