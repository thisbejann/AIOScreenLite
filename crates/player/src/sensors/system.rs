use super::{Reader, Readings};

/// Cumulative CPU time since boot, in 100 ns ticks. `kernel` includes `idle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemoryStatus {
    /// Percent of physical memory in use.
    pub load: f64,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// What the PC itself says about its CPU time and memory.
pub trait SystemPort {
    fn cpu_times(&mut self) -> Option<CpuTimes>;
    fn memory(&mut self) -> Option<MemoryStatus>;
}

/// CPU load: the share of non-idle time since the previous sample, the same
/// counters Windows' "% Processor Time" is built from.
pub struct CpuLoad<P: SystemPort> {
    port: P,
    last: Option<CpuTimes>,
}

impl<P: SystemPort> CpuLoad<P> {
    pub fn new(mut port: P) -> Self {
        let last = port.cpu_times();
        Self { port, last }
    }
}

impl<P: SystemPort> Reader for CpuLoad<P> {
    fn sample(&mut self, out: &mut Readings) {
        let Some(now) = self.port.cpu_times() else {
            return;
        };
        if let Some(before) = self.last.replace(now) {
            let total = (now.kernel + now.user).saturating_sub(before.kernel + before.user);
            let idle = now.idle.saturating_sub(before.idle);
            if total > 0 {
                let busy = total.saturating_sub(idle) as f64;
                out.insert("cpuLayout_utilization", busy / total as f64 * 100.0);
            }
        }
    }
}

/// Memory use: `memLayout_utilization` in percent, `used` and `total` in GB.
pub struct Memory<P: SystemPort> {
    port: P,
}

impl<P: SystemPort> Memory<P> {
    pub fn new(port: P) -> Self {
        Self { port }
    }
}

impl<P: SystemPort> Reader for Memory<P> {
    fn sample(&mut self, out: &mut Readings) {
        let Some(m) = self.port.memory() else { return };
        const GB: f64 = 1024.0 * 1024.0 * 1024.0;
        out.insert("memLayout_utilization", m.load);
        out.insert("memLayout_total", m.total_bytes as f64 / GB);
        out.insert(
            "memLayout_used",
            m.total_bytes.saturating_sub(m.available_bytes) as f64 / GB,
        );
    }
}

#[cfg(windows)]
pub struct WindowsSystem;

#[cfg(windows)]
impl SystemPort for WindowsSystem {
    fn cpu_times(&mut self) -> Option<CpuTimes> {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        }
        let (mut idle, mut kernel, mut user) = (0u64, 0u64, 0u64);
        // SAFETY: FILETIME is two u32s, laid out as one u64; the three
        // pointers are valid for writes.
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        (ok != 0).then_some(CpuTimes { idle, kernel, user })
    }

    fn memory(&mut self) -> Option<MemoryStatus> {
        #[repr(C)]
        struct MemoryStatusEx {
            length: u32,
            load: u32,
            total_phys: u64,
            avail_phys: u64,
            total_page_file: u64,
            avail_page_file: u64,
            total_virtual: u64,
            avail_virtual: u64,
            avail_extended_virtual: u64,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
        }
        let mut s = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        // SAFETY: `s` has the layout of MEMORYSTATUSEX with its length set.
        (unsafe { GlobalMemoryStatusEx(&mut s) } != 0).then_some(MemoryStatus {
            load: f64::from(s.load),
            total_bytes: s.total_phys,
            available_bytes: s.avail_phys,
        })
    }
}
