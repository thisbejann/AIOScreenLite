use std::time::{Duration, Instant};

/// Wall-clock time as the Theme's clock widgets show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 is Sunday.
    pub weekday: u32,
}

impl LocalTime {
    pub fn new(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Self {
        let days = days_from_civil(year, month, day);
        Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            weekday: (days + 4).rem_euclid(7) as u32,
        }
    }

    pub fn plus_seconds(&self, seconds: u64) -> Self {
        let days = days_from_civil(self.year, self.month, self.day);
        let total = i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
            + seconds as i64;
        let (year, month, day) = civil_from_days(days + total.div_euclid(86_400));
        let secs = total.rem_euclid(86_400) as u32;
        Self::new(year, month, day, secs / 3600, secs / 60 % 60, secs % 60)
    }
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400) as i32 + i32::from(month <= 2);
    (year, month, day)
}

/// Time for the player: a monotonic reading for scheduling, the wall clock
/// for clock widgets, and a way to wait. A fake advances itself on `sleep`.
pub trait Clock {
    /// Time since an arbitrary start; never goes backwards.
    fn monotonic(&self) -> Duration;
    fn local_time(&self) -> LocalTime;
    fn sleep(&mut self, duration: Duration);
}

pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn monotonic(&self) -> Duration {
        self.start.elapsed()
    }

    #[cfg(windows)]
    fn local_time(&self) -> LocalTime {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTime {
            year: u16,
            month: u16,
            weekday: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLocalTime(time: *mut SystemTime);
        }
        let mut t = SystemTime::default();
        // SAFETY: GetLocalTime only writes the struct it is given, which has
        // the layout of the Win32 SYSTEMTIME.
        unsafe { GetLocalTime(&mut t) };
        LocalTime {
            year: i32::from(t.year),
            month: u32::from(t.month),
            day: u32::from(t.day),
            hour: u32::from(t.hour),
            minute: u32::from(t.minute),
            second: u32::from(t.second),
            weekday: u32::from(t.weekday),
        }
    }

    /// Windows is the only target; elsewhere the clock reads UTC so the
    /// workspace still builds.
    #[cfg(not(windows))]
    fn local_time(&self) -> LocalTime {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        LocalTime::new(1970, 1, 1, 0, 0, 0).plus_seconds(secs)
    }

    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}
