//! Small helpers: time, sleeping, random numbers, regex shorthand, files.
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub type R<T> = anyhow::Result<T>;
/// "Should this stop?"
pub type Halt<'a> = &'a dyn Fn() -> bool;
/// Where a step writes its log lines.
pub type Say<'a> = &'a dyn Fn(&str);

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Seconds since the program started (never jumps). Starts at 1000 so "0" always reads as long ago.
pub fn mono() -> f64 {
    START.elapsed().as_secs_f64() + 1000.0
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub fn epoch(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub fn sleep(s: f64) {
    if s > 0.0 && s.is_finite() {
        std::thread::sleep(Duration::from_secs_f64(s));
    }
}

/// An f64 that threads can share without a lock.
pub struct Af64(AtomicU64);

impl Af64 {
    pub const fn new(v: f64) -> Self {
        Self(AtomicU64::new(v.to_bits()))
    }
    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn set(&self, v: f64) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
}

static SEED: LazyLock<Mutex<u64>> = LazyLock::new(|| Mutex::new((now() * 1e6) as u64 | 1));

/// xorshift: pointer jitter only, never for secrets.
pub fn rand01() -> f64 {
    let mut s = SEED.lock();
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    (*s >> 11) as f64 / (1u64 << 53) as f64
}

pub fn uniform(a: f64, b: f64) -> f64 {
    a + (b - a) * rand01()
}

/// A compiled-once regex: `re!(r"...")`.
#[macro_export]
macro_rules! re {
    ($p:expr) => {{
        static R: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($p).unwrap());
        &*R
    }};
}

/// Same with look-around.
#[macro_export]
macro_rules! fre {
    ($p:expr) => {{
        static R: std::sync::LazyLock<fancy_regex::Regex> =
            std::sync::LazyLock::new(|| fancy_regex::Regex::new($p).unwrap());
        &*R
    }};
}

/// Write a file by swapping a finished copy in; retried since antivirus can lock it.
pub fn write_swap(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)?;
    for attempt in 0..10 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if attempt == 9 => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
            Err(_) => sleep(0.1),
        }
    }
    Ok(())
}

pub fn title_case(s: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for c in s.chars() {
        if c.is_alphabetic() {
            if start { out.extend(c.to_uppercase()) } else { out.extend(c.to_lowercase()) }
            start = false;
        } else {
            out.push(c);
            start = true;
        }
    }
    out
}

/// The first `n` characters.
pub fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Runs its closure however the scope ends.
pub struct Defer<F: FnMut()>(pub F);

impl<F: FnMut()> Drop for Defer<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

/// Civil date of an epoch time already moved to the wanted zone: (year, month, day, hour, minute, second, weekday 0=Mon).
pub fn civil(t: i64) -> (i64, u32, u32, u32, u32, u32, u32) {
    let days = t.div_euclid(86400);
    let s = t.rem_euclid(86400) as u32;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d, s / 3600, s / 60 % 60, s % 60, (days + 3).rem_euclid(7) as u32)
}

/// Epoch seconds of a UTC date.
pub fn timegm(y: i64, m: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146097 + doe - 719468) * 86400 + h as i64 * 3600 + mi as i64 * 60 + s as i64
}

/// Seconds local time is ahead of UTC at epoch t.
pub fn local_offset(t: f64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    unsafe {
        let ticks = ((t + 11644473600.0) * 1e7) as u64;
        let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let (mut utc, mut loc): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        let mut out: FILETIME = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut loc) == 0
            || SystemTimeToFileTime(&loc, &mut out) == 0
        {
            return 0;
        }
        let l = ((out.dwHighDateTime as u64) << 32 | out.dwLowDateTime as u64) as i64;
        ((l - ticks as i64) as f64 / 1e7).round() as i64
    }
}

/// Local time as (year, month, day, hour, minute, second, weekday 0=Mon).
pub fn local(t: f64) -> (i64, u32, u32, u32, u32, u32, u32) {
    civil(t.floor() as i64 + local_offset(t))
}

pub fn hhmm(t: f64) -> String {
    let c = local(t);
    format!("{:02}:{:02}", c.3, c.4)
}

/// '2026-11-22 10:00:00' in local time.
pub fn stamp(t: f64) -> String {
    let c = local(t);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", c.0, c.1, c.2, c.3, c.4, c.5)
}

/// A switch that threads can share.
#[derive(Default)]
pub struct Flag(std::sync::atomic::AtomicBool);

impl Flag {
    pub const fn new(v: bool) -> Self {
        Self(std::sync::atomic::AtomicBool::new(v))
    }
    pub fn on(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    pub fn set(&self, v: bool) {
        self.0.store(v, Ordering::SeqCst)
    }
    /// Set it and say what it was.
    pub fn swap(&self, v: bool) -> bool {
        self.0.swap(v, Ordering::SeqCst)
    }
}
