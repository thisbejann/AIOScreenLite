//! PawnIO through its user-mode library (`PawnIOLib.dll`) and the
//! `AMDFamily17` module: the driver runs the module's
//! `ioctl_read_smn` and `ioctl_read_msr`.
//!
//! The driver must be installed and the process elevated. The module blob
//! (`AMDFamily17.bin`, from the PawnIO.Modules release) is looked for in
//! `AIOSCREEN_PAWNIO_MODULES`, a `modules` folder beside the exe, and
//! `%ProgramFiles%\PawnIO\modules`.

use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::rc::Rc;

use super::cpu_power::MsrPort;
use super::cpu_temp::SmnPort;
use super::dll::Dll;

const E_ACCESSDENIED: i32 = 0x8007_0005_u32 as i32;
const MODULE: &str = "AMDFamily17.bin";

type Open = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type Load = unsafe extern "system" fn(*mut c_void, *const u8, usize) -> i32;
type Execute = unsafe extern "system" fn(
    *mut c_void,
    *const u8,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> i32;
type Close = unsafe extern "system" fn(*mut c_void) -> i32;

pub struct PawnIo {
    _dll: Dll,
    handle: *mut c_void,
    execute: Execute,
    close: Close,
}

pub fn open_amd17() -> Result<PawnIo, String> {
    let program_files = crate::sysdirs::program_files();
    let lib = program_files.join("PawnIO").join("PawnIOLib.dll");
    let dll = Dll::load(&lib.to_string_lossy())
        .ok_or("PawnIO is not installed (see docs/sensors.md for the install steps)")?;
    let blob = find_module(&program_files).ok_or_else(|| {
        format!("PawnIO module {MODULE} not found (see docs/sensors.md for where it goes)")
    })?;
    let blob = std::fs::read(&blob).map_err(|e| format!("cannot read {}: {e}", blob.display()))?;
    let symbol = |name: &str| {
        dll.symbol(name)
            .ok_or(format!("PawnIOLib.dll lacks {name}"))
    };
    // SAFETY: the signatures are those of PawnIOLib.h; the handle comes from
    // pawnio_open and is closed by Drop.
    unsafe {
        let open: Open = std::mem::transmute(symbol("pawnio_open")?);
        let load: Load = std::mem::transmute(symbol("pawnio_load")?);
        let execute: Execute = std::mem::transmute(symbol("pawnio_execute")?);
        let close: Close = std::mem::transmute(symbol("pawnio_close")?);
        let mut handle = std::ptr::null_mut();
        match open(&mut handle) {
            0 => {}
            E_ACCESSDENIED => return Err("PawnIO needs the player to run elevated".into()),
            code => return Err(format!("PawnIO would not open (HRESULT {code:#010x})")),
        }
        let loaded = load(handle, blob.as_ptr(), blob.len());
        if loaded != 0 {
            close(handle);
            return Err(format!("PawnIO rejected {MODULE} (HRESULT {loaded:#010x})"));
        }
        Ok(PawnIo {
            _dll: dll,
            handle,
            execute,
            close,
        })
    }
}

fn find_module(program_files: &std::path::Path) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("AIOSCREEN_PAWNIO_MODULES") {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("modules")))
    {
        dirs.push(exe);
    }
    dirs.push(program_files.join("PawnIO").join("modules"));
    dirs.into_iter()
        .map(|d| d.join(MODULE))
        .find(|p| p.is_file())
}

impl PawnIo {
    /// Runs a module function that takes one register and returns its value.
    fn read(&self, function: &CStr, register: u32) -> Option<u64> {
        let input = [u64::from(register)];
        let mut output = [0u64; 1];
        let mut returned = 0usize;
        // SAFETY: buffers are valid for the sizes given; the name is NUL-terminated.
        let hr = unsafe {
            (self.execute)(
                self.handle,
                function.as_ptr().cast(),
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
                &mut returned,
            )
        };
        (hr == 0 && returned >= 1).then_some(output[0])
    }
}

impl SmnPort for Rc<PawnIo> {
    fn read_smn(&mut self, address: u32) -> Option<u32> {
        self.read(c"ioctl_read_smn", address).map(|v| v as u32)
    }
}

impl MsrPort for Rc<PawnIo> {
    fn read_msr(&mut self, register: u32) -> Option<u64> {
        self.read(c"ioctl_read_msr", register)
    }
}

impl Drop for PawnIo {
    fn drop(&mut self) {
        // SAFETY: the handle came from pawnio_open.
        unsafe { (self.close)(self.handle) };
    }
}
