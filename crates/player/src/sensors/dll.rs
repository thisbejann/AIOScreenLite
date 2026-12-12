use std::ffi::{c_void, CString};
use std::os::windows::ffi::OsStrExt;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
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
        // SAFETY: `wide` is NUL-terminated.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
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
