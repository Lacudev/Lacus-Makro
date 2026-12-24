//! logs.txt: one line per event, `date LEVEL tag event key=value`.
use crate::util::{now, stamp};
use parking_lot::Mutex;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{LazyLock, OnceLock};

const MAX: u64 = 4 << 20;
pub const LEVELS: [&str; 4] = ["DEBUG", "INFO", "WARN", "ERROR"];

/// Where logs, stats and clips live. Its own folder, so MMacro next to it is left alone.
pub static APP_DIR: LazyLock<PathBuf> = LazyLock::new(|| local_dir().join("LacusMakro"));

/// Where the settings live, apart from the rest: %APPDATA%\LacusMakro\Settings.
pub static SETTINGS_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    std::env::var_os("APPDATA").map(PathBuf::from).map_or_else(|| APP_DIR.join("Settings"), |p| p.join("LacusMakro").join("Settings"))
});

pub fn local_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Local")))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub type Hook = Box<dyn Fn(&str, &str) + Send + Sync>;
/// The running App's stats counter.
pub static HOOK: OnceLock<Hook> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

pub fn line(tag: &str, msg: &str, t: f64) -> String {
    let (first, rest) = msg.split_once(' ').unwrap_or((msg, ""));
    let (level, rest) = if LEVELS.contains(&first) { (first, rest) } else { ("INFO", msg) };
    format!("{}.{:03} {:<5} {:<10} {}", stamp(t), (t.fract() * 1000.0) as u32, level, tag, rest.trim())
}

/// Append a line; never fails. A message may start with its level ("WARN ...").
pub fn note(tag: &str, msg: &str) {
    {
        let _g = LOCK.lock();
        let _ = write(tag, msg);
    }
    if let Some(h) = HOOK.get() {
        h(tag, msg);
    }
}

fn write(tag: &str, msg: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(&*APP_DIR)?;
    let path = APP_DIR.join("logs.txt");
    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > MAX {
        let mut f = std::fs::File::open(&path)?;
        f.seek(SeekFrom::End(-(MAX as i64) / 2))?;
        let mut tail = Vec::new();
        f.read_to_end(&mut tail)?;
        let at = tail.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        std::fs::write(&path, &tail[at..])?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    f.write_all(format!("{}\n", line(tag, msg, now())).as_bytes())
}

/// `note!("game", "event key={}", v)`
#[macro_export]
macro_rules! note {
    ($tag:expr, $($a:tt)*) => { $crate::log::note($tag, &format!($($a)*)) };
}
