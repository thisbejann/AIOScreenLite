use std::ffi::{c_void, CString};
use std::os::windows::ffi::OsStrExt;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const i8) -> *const c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

/// A DLL loaded by full path, so a sensor's absence is an error, not a
/// link failure.
pub struct Dll(*mut c_void);

impl Dll {
    pub fn load(path: &str) -> Option<Self> {
        let wide: Vec<u16> = std::ffi::OsStr::new(path)
            .encode_wide()
            .chain(Some(0))
            .collect();
        // System32 only, or the DLL's own folder plus System32 for a full
        // path: never the current directory, the exe's folder or PATH.
        const SEARCH_DLL_LOAD_DIR: u32 = 0x100;
        const SEARCH_SYSTEM32: u32 = 0x800;
        let flags = if std::path::Path::new(path).is_absolute() {
            SEARCH_DLL_LOAD_DIR | SEARCH_SYSTEM32
        } else {
            SEARCH_SYSTEM32
        };
        // SAFETY: `wide` is NUL-terminated.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), flags) };
        (!module.is_null()).then_some(Self(module))
    }

    pub fn symbol(&self, name: &str) -> Option<*const c_void> {
        let name = CString::new(name).ok()?;
        // SAFETY: the module is loaded and `name` is NUL-terminated.
        let found = unsafe { GetProcAddress(self.0, name.as_ptr()) };
        (!found.is_null()).then_some(found)
    }
}

impl Drop for Dll {
    fn drop(&mut self) {
        // SAFETY: the module was loaded by `load`.
        unsafe { FreeLibrary(self.0) };
    }
}
