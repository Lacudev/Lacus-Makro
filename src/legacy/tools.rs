// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Alt helpers: anti-AFK, RAM trim, low CPU priority, small windows, low graphics, the merchant fix.
use super::accounts::{self as ma};
use super::{fish, say, wait, Stop};
use crate::util::{mono, now, sleep, Af64, Defer, Flag};
use crate::win::{self, Hwnd};
use crate::{cfg, game, input, log};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;
use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, ShowWindow};

const ACTIONS: [(&str, &[u16]); 3] = [("jump", &[0x20]), ("ws", &[0x57, 0x53]), ("zoom", &[0x49, 0x4F])];
const HOLD_S: f64 = 0.4;
const SETTLE_S: f64 = 0.03;

pub fn main_pid() -> Option<u32> {
    game::roblox_window().map(|w| w.pid)
}
pub fn windows_of(pid: u32) -> Vec<Hwnd> {
    win::windows().into_iter().filter(|w| w.pid == pid && w.class == "WINDOWSCLIENT").map(|w| w.hwnd).collect()
}
/// Pids of the running alts, never the main's.
pub fn alts() -> Vec<u32> {
    let main = main_pid();
    ma::runs().into_iter().map(|r| r.1.pid).filter(|p| Some(*p) != main).collect()
}

/// Front `hwnd`, do `f`, put the window that was in front back. None if skipped.
pub fn fronted<T>(hwnd: Hwnd, busy: &dyn Fn() -> bool, f: impl FnOnce() -> T) -> Option<T> {
    // INPUT_LOCK keeps the macro's own keys and clicks back while the alt has focus
    let _g = input::INPUT_LOCK.lock();
    if busy() || input::holding() {
        return None;
    }
    let (old, was_min) = (win::foreground(), win::minimised(hwnd));
    let _back = Defer(|| {
        if was_min {
            unsafe { ShowWindow(win::h(hwnd), 6) };
        }
        if old != 0 && old != hwnd && win::is_window(old) {
            game::force_foreground(old);
        }
    });
    if !game::force_foreground(hwnd) {
        return None;
    }
    Some(f())
}

fn poke(hwnd: Hwnd, keys: &[u16], busy: &dyn Fn() -> bool, hold: f64) -> bool {
    fronted(hwnd, busy, || {
        sleep(SETTLE_S);
        for (i, vk) in keys.iter().enumerate() {
            if i > 0 {
                sleep(hold);
            }
            if win::foreground() != hwnd {
                return false;
            }
            input::scan_key(*vk, false);
            sleep(hold);
            input::scan_key(*vk, true);
        }
        sleep(SETTLE_S);
        true
    })
    .unwrap_or(false)
}

/// One jump in this window, giving focus back.
pub fn jump(hwnd: Hwnd) -> bool {
    poke(hwnd, &[0x20], &|| false, HOLD_S)
}

// ---------------------------------------------------------------- anti-AFK
static AFK_ON: Flag = Flag::new(false);
static AFK_SINCE: Af64 = Af64::new(0.0);
static AFK_N: AtomicUsize = AtomicUsize::new(0);
/// pid -> when it was last kept active.
pub static AFK_LAST: LazyLock<Mutex<HashMap<u32, f64>>> = LazyLock::new(Default::default);
static RETRY: LazyLock<Mutex<HashMap<u32, f64>>> = LazyLock::new(Default::default);

fn afk_every() -> f64 {
    60.0 * cfg::num("multi_afk_min", 10.0).max(1.0)
}
fn afk_last(pid: u32) -> f64 {
    AFK_LAST.lock().get(&pid).copied().unwrap_or(AFK_SINCE.get())
}
fn fishing(pid: u32) -> bool {
    ma::account_of(pid).map_or(false, |u| fish::FISHING.lock().contains(&u)) // its own clicks keep it active
}

/// Wait for a typing pause, unless a Roblox window is in front: the focus swap never lands mid-word.
fn quiet(stop: &dyn Fn() -> bool) {
    let end = mono() + 120.0;
    while mono() < end && !stop() && win::class(win::foreground()) != "WINDOWSCLIENT" && input::user_idle_s() < 1.5 {
        sleep(0.3);
    }
}

/// Alts whose turn has come. Auto fishing asks this between fish.
pub fn afk_due() -> Vec<u32> {
    if !AFK_ON.on() {
        return vec![];
    }
    let t = now();
    let ready = |p: &u32| t - afk_last(*p) >= afk_every() && t >= RETRY.lock().get(p).copied().unwrap_or(0.0) && !fishing(*p);
    alts().into_iter().filter(ready).collect()
}

/// The alts that are due, one after another, from the main loop between fish.
pub fn afk_now(busy: &dyn Fn() -> bool) -> Vec<(u32, bool)> {
    let mut out = vec![];
    for pid in afk_due() {
        quiet(busy);
        if busy() {
            break;
        }
        let ok = afk_one(pid, busy);
        if ok == Some(false) {
            RETRY.lock().insert(pid, now() + 60.0); // no window or no focus: try again later
        }
        if let Some(ok) = ok {
            out.push((pid, ok));
        }
    }
    out
}

/// One action in this alt's window with its own settings. None when it is set to do nothing.
pub fn afk_one(pid: u32, busy: &dyn Fn() -> bool) -> Option<bool> {
    let done = || {
        AFK_LAST.lock().insert(pid, now());
    };
    if fishing(pid) {
        done();
        return None;
    }
    let uid = ma::account_of(pid).unwrap_or_default();
    let own = cfg::get("multi_afk_accounts")[&uid].clone();
    let text = |k: &str| own[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    let inside = ma::RUN.lock().get(&uid).map_or(true, |r| r.inside);
    let mut act = text("action").unwrap_or_else(|| cfg::text("multi_afk_action"));
    if !inside {
        act = text("menu").unwrap_or(act);
    }
    if act.is_empty() {
        act = "jump".into();
    }
    let mut keys = ACTIONS.iter().find(|a| a.0 == act).map(|a| a.1);
    if keys.is_some() && own["alternate"].as_bool() == Some(true) {
        keys = Some(ACTIONS[AFK_N.load(Ordering::Relaxed) % ACTIONS.len()].1);
    }
    let Some(keys) = keys else {
        done(); // 'off' or 'skip'
        return None;
    };
    let hold = (own["hold_ms"].as_f64().unwrap_or(HOLD_S * 1000.0) / 1000.0).clamp(0.05, 5.0);
    let ok = windows_of(pid).first().map_or(false, |h| poke(*h, keys, busy, hold));
    if ok {
        done();
    }
    Some(ok)
}

/// [(pid, minutes since the last action)] for alts not reached in time.
pub fn afk_late() -> Vec<(u32, i64)> {
    if !AFK_ON.on() {
        return vec![];
    }
    let (t, late) = (now(), afk_every() * 1.5 + 60.0);
    let ago = ma::runs().into_iter().map(|r| (r.1.pid, t - afk_last(r.1.pid)));
    ago.filter(|x| x.1 > late).map(|x| (x.0, (x.1 / 60.0) as i64)).collect()
}

/// Thread body: every few minutes a short action in each alt window, while the main loop rests.
pub fn anti_afk(stop: Stop) {
    AFK_SINCE.set(now());
    AFK_ON.set(true);
    let _off = Defer(|| AFK_ON.set(false));
    while !stop.on() {
        for pid in alts() {
            while crate::app::busy() && !stop.on() {
                wait(&stop, 0.5);
            }
            if stop.on() {
                return;
            }
            // the wait can last hours: alt gone, or the main loop did it between fish
            if !alts().contains(&pid) || now() - afk_last(pid) < afk_every() / 2.0 && AFK_LAST.lock().contains_key(&pid) {
                continue;
            }
            quiet(&|| stop.on());
            if let Some(ok) = afk_one(pid, &crate::app::busy) {
                say(&format!("Anti-AFK: alt {pid} {}", if ok { "kept active" } else { "skipped" }));
            }
        }
        AFK_N.fetch_add(1, Ordering::Relaxed);
        wait(&stop, afk_every());
    }
}

// ---------------------------------------------------------------- RAM and CPU
/// Thread body: empties the working set of alts over the limit.
pub fn trim_loop(stop: Stop) {
    while !stop.on() {
        let most = cfg::int("multi_trim_mb", 1024).max(0) as u64;
        for (_, r) in ma::runs() {
            let before = win::memory(r.pid) >> 20;
            if before >= most && ma::same(&r) && win::trim(r.pid) {
                say(&format!("RAM: {} {before} -> {} MB", r.pid, win::memory(r.pid) >> 20));
            }
        }
        wait(&stop, cfg::num("multi_trim_s", 15.0).max(5.0));
    }
}

/// Hard RAM cap for one process until it closes. Past it, Windows pages out instead of growing.
pub fn ram_cap(pid: u32, mb: usize) -> bool {
    use windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx;
    // 0x4|0x2 = hard max on, hard min off
    win::with_process(pid, 0x0100 | 0x0400, |h| unsafe { SetProcessWorkingSetSizeEx(h, 16 << 20, mb << 20, 0x4 | 0x2) != 0 })
        .unwrap_or(false)
}

/// Thread body: alt clients to below-normal CPU priority, so the main gets the CPU first.
pub fn low_cpu_loop(stop: Stop) {
    use windows_sys::Win32::System::Threading::{GetPriorityClass, SetPriorityClass};
    const BELOW: u32 = 0x4000;
    while !stop.on() {
        for (_, r) in ma::runs().iter().filter(|r| ma::same(&r.1)) {
            win::with_process(r.pid, 0x0200 | 0x1000, |h| unsafe {
                if GetPriorityClass(h) != BELOW {
                    SetPriorityClass(h, BELOW);
                }
            });
        }
        wait(&stop, 15.0);
    }
}

// ---------------------------------------------------------------- windows
/// Alt windows to 800x600, in a grid from the top left. Never activates them. How many.
pub fn tile() -> usize {
    let all: Vec<Hwnd> = alts().into_iter().filter_map(|p| windows_of(p).first().copied()).collect();
    let (w, h, gap) = (800, 600, 4);
    let cols = (win::metric(0) / (w + gap)).max(1);
    for (i, hwnd) in all.iter().enumerate() {
        let i = i as i32;
        place(*hwnd, (i % cols) * (w + gap), (i / cols) * (h + gap), w, h);
    }
    all.len()
}

/// Move a window and give its client area this size, without Roblox's minimum size or taking focus.
pub fn place(hwnd: Hwnd, x: i32, y: i32, w: i32, h: i32) {
    if win::minimised(hwnd) {
        unsafe { ShowWindow(win::h(hwnd), 4) };
    }
    let (dw, dh) = frame(hwnd);
    unsafe { SetWindowPos(win::h(hwnd), std::ptr::null_mut(), x, y, w + dw, h + dh, 0x0414) };
}
/// How much wider and taller the window is than its client area.
pub fn frame(hwnd: Hwnd) -> (i32, i32) {
    let (o, c) = (win::rect(hwnd), win::client_size(hwnd));
    (o.right - o.left - c.0, o.bottom - o.top - c.1)
}

// ---------------------------------------------------------------- Roblox's settings file
pub fn settings_file() -> PathBuf {
    log::local_dir().join("Roblox").join("GlobalBasicSettings_13.xml")
}
pub fn locked() -> bool {
    std::fs::metadata(settings_file()).map_or(false, |m| m.permissions().readonly())
}
/// Read-only, so Roblox can't write its settings back over yours.
#[allow(clippy::permissions_set_readonly_false)]
pub fn lock(on: bool) -> std::io::Result<()> {
    let mut p = std::fs::metadata(settings_file())?.permissions();
    p.set_readonly(on);
    std::fs::set_permissions(settings_file(), p)
}
/// Do `f` with the file unlocked, then lock it again if it was.
pub fn unlocked<T>(f: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    let was = locked();
    if was {
        lock(false)?;
    }
    let r = f();
    if was && settings_file().exists() {
        lock(true)?;
    }
    r
}

/// Low FPS cap and graphics in Roblox's settings file (backup kept); off puts the backup back.
/// For Roblox started after this; one file for every account on this Windows user.
pub fn low_graphics(on: bool) -> std::io::Result<()> {
    let path = settings_file();
    let bak = path.with_extension("xml.lacus.bak");
    unlocked(|| {
        if !on {
            return if bak.exists() { std::fs::rename(&bak, &path) } else { Ok(()) };
        }
        if !path.exists() {
            return Ok(());
        }
        if !bak.exists() {
            std::fs::copy(&path, &bak)?;
        }
        let mut text = std::fs::read_to_string(&path)?;
        for (name, v) in [("FramerateCap", 30), ("GraphicsQualityLevel", 1), ("SavedQualityLevel", 1)] {
            let r = regex::Regex::new(&format!(r#"(<\w+ name="{name}">)[^<]*(</)"#)).map_err(std::io::Error::other)?;
            text = r.replace_all(&text, |m: &regex::Captures| format!("{}{v}{}", &m[1], &m[2])).into_owned();
        }
        std::fs::write(&path, text)
    })
}

// ---------------------------------------------------------------- merchant fix (hosts file)
const FIX_HOST: &str = "assetdelivery.roblox.com";
const FIX_LINE: &str = "255.255.255.0 assetdelivery.roblox.com  # Lacus Makro merchant fix\r\n";

pub fn win_dir() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}
fn hosts() -> PathBuf {
    win_dir().join("System32").join("drivers").join("etc").join("hosts")
}
fn is_fix(line: &str) -> bool {
    line.split('#').next().unwrap_or("").to_lowercase().split_whitespace().skip(1).any(|w| w == FIX_HOST)
}

/// True while the fix line is in the hosts file, so a merchant visit shows in every account's log.
pub fn merchant_fix_on() -> bool {
    std::fs::read(hosts()).map_or(false, |b| String::from_utf8_lossy(&b).lines().any(is_fix))
}

/// Windows asks the player for admin when it needs to.
pub fn merchant_fix(on: bool) -> std::io::Result<()> {
    if merchant_fix_on() == on {
        return Ok(());
    }
    let old = std::fs::read(hosts())?;
    let mut body: Vec<u8> = old.split_inclusive(|b| *b == b'\n').filter(|l| !is_fix(&String::from_utf8_lossy(l))).flatten().copied().collect();
    if on {
        if body.last().map_or(false, |b| *b != b'\n') {
            body.extend(b"\r\n");
        }
        body.extend(FIX_LINE.as_bytes());
    }
    // in place, so the file keeps its permissions
    match std::fs::OpenOptions::new().write(true).truncate(true).open(hosts()) {
        Ok(mut f) => std::io::Write::write_all(&mut f, &body),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let new = log::APP_DIR.join("hosts.new");
            std::fs::create_dir_all(&*log::APP_DIR)?;
            std::fs::write(&new, &body)?;
            let sys = win_dir().join("System32");
            let args = format!(
                "/c type \"{}\" > \"{}\" & \"{}\" /flushdns",
                new.display(), hosts().display(), sys.join("ipconfig.exe").display()
            );
            win::shell_run("runas", &sys.join("cmd.exe").to_string_lossy(), &args, 0)
        }
        Err(e) => Err(e),
    }
}

