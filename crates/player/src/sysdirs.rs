//! Where Windows keeps its own files, asked of Windows rather than read from
//! environment variables, and whether this process is elevated.
//!
//! The tray app runs elevated from a logon task. Its environment is the
//! user's, and a user variable named `SystemRoot`, `ProgramFiles` or `PATH`
//! would otherwise choose which DLL or program the elevated process loads.

use std::path::PathBuf;

/// `C:\Windows\System32`, from `GetSystemDirectoryW`.
pub fn system32() -> PathBuf {
    imp::system32().unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32"))
}

/// `C:\Program Files`, from the known folder (not `%ProgramFiles%`).
pub fn program_files() -> PathBuf {
    imp::program_files().unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
}

/// The bytes free to us on the disk that holds `path`, which need not exist
/// yet.
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    imp::free_bytes(path.ancestors().find(|dir| dir.is_dir())?)
}

/// The process runs with an elevated (administrator) token.
pub fn is_elevated() -> bool {
    imp::is_elevated()
}

/// Makes `LoadLibrary` look only in System32 and the exe's own folder, never
/// the current directory or `PATH`. Call first thing in `main`.
pub fn restrict_dll_search() {
    imp::restrict_dll_search();
}

#[cfg(windows)]
mod imp {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    /// FOLDERID_ProgramFiles, {905E63B6-C1BF-494E-B29C-65B732D3D21A}.
    const PROGRAM_FILES: Guid = Guid(
        0x905e_63b6,
        0xc1bf,
        0x494e,
        [0xb2, 0x9c, 0x65, 0xb7, 0x32, 0xd3, 0xd2, 0x1a],
    );
    const LOAD_LIBRARY_SEARCH_APPLICATION_DIR: u32 = 0x200;
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
    const TOKEN_QUERY: u32 = 0x8;
    const TOKEN_ELEVATION: u32 = 20;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
        fn SetDefaultDllDirectories(flags: u32) -> i32;
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(handle: isize) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut isize) -> i32;
        fn GetTokenInformation(
            token: isize,
            class: u32,
            info: *mut c_void,
            length: u32,
            returned: *mut u32,
        ) -> i32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(
            id: *const Guid,
            flags: u32,
            token: *mut c_void,
            path: *mut *mut u16,
        ) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(memory: *mut c_void);
    }

    pub fn system32() -> Option<PathBuf> {
        let mut buf = [0u16; 260];
        // SAFETY: the buffer's length is passed; the result is its used part.
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        (n > 0 && n < buf.len()).then(|| PathBuf::from(OsString::from_wide(&buf[..n])))
    }

    pub fn program_files() -> Option<PathBuf> {
        let mut path = std::ptr::null_mut();
        // SAFETY: on success `path` is a NUL-terminated string we free once.
        unsafe {
            let hr = SHGetKnownFolderPath(&PROGRAM_FILES, 0, std::ptr::null_mut(), &mut path);
            let found = (hr == 0 && !path.is_null()).then(|| {
                let len = (0..).take_while(|&i| *path.add(i) != 0).count();
                PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, len)))
            });
            CoTaskMemFree(path.cast());
            found
        }
    }

    pub fn free_bytes(dir: &std::path::Path) -> Option<u64> {
        use std::os::windows::ffi::OsStrExt;
        let dir: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut free = 0u64;
        // SAFETY: the path is NUL-terminated; only the first count is asked.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                dir.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(free)
    }

    pub fn is_elevated() -> bool {
        let mut token = 0isize;
        let mut elevated = 0u32;
        let mut len = 0u32;
        // SAFETY: the pseudo handle needs no closing; the token is closed;
        // TokenElevation fills one u32.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let ok = GetTokenInformation(
                token,
                TOKEN_ELEVATION,
                (&mut elevated as *mut u32).cast(),
                4,
                &mut len,
            );
            CloseHandle(token);
            ok != 0 && elevated != 0
        }
    }

    pub fn restrict_dll_search() {
        // SAFETY: plain flags; it only narrows later LoadLibrary searches.
        unsafe {
            SetDefaultDllDirectories(
                LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
            );
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    pub fn system32() -> Option<PathBuf> {
        None
    }
    pub fn program_files() -> Option<PathBuf> {
        None
    }
    pub fn free_bytes(_: &std::path::Path) -> Option<u64> {
        None
    }
    pub fn is_elevated() -> bool {
        false
    }
    pub fn restrict_dll_search() {}
}
