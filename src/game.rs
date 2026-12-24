//! Everything that touches Roblox: its window, the screen, rejoining and the item menus.
use crate::img::{group, hsv, max3, median, min3, percentile, runs, Mask, Rgb};
use crate::input::{self, click, click_for, glide, move_to, tap_for, type_char, GLIDE_S, MOVE_DELAY_S};
use crate::logs::{State, Watch};
use crate::util::{mono, now, sleep, Af64, Halt, Say, R};
use crate::win::{self, Hwnd, Win, REAL};
use crate::{accounts, cfg, difflib, ocr, points};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub static ABORT: AtomicBool = AtomicBool::new(false); // set by Stop
/// A merchant or pop stops a turn.
pub static INTERRUPT: Mutex<Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>> = Mutex::new(None);

pub fn interrupted() -> bool {
    let f = INTERRUPT.lock().clone();
    f.map_or(false, |f| f())
}
pub fn aborted() -> bool {
    ABORT.load(Ordering::Relaxed)
}
pub fn stopped() -> bool {
    aborted() || interrupted()
}

// ================================================================ pace
pub const STEP_DELAY: f64 = 0.06;
const SETTLE_S: f64 = 0.3;
pub static PACE: Af64 = Af64::new(1.0); // PC speed: 0.6 fast to 2 potato
pub static MOUSE_PACE: Af64 = Af64::new(1.0);
pub static LIMIT: Af64 = Af64::new(1.0); // show-wait scale, never under 1
const WAIT_FLOOR: f64 = 0.6; // shorter waits miss late drawing

pub fn paced(s: f64) {
    sleep(s * PACE.get())
}
/// For the game's own animations: never shorter than Normal.
pub fn held(s: f64) {
    sleep(s * LIMIT.get())
}
pub fn set_pace(base: f64) {
    PACE.set(base.max(WAIT_FLOOR));
    MOUSE_PACE.set(base);
    LIMIT.set(PACE.get().max(1.0));
}
/// Reset per-run state on Start.
pub fn fresh_session() {
    *WINDOW.lock() = (0.0, None);
    input::SAID_REFUSED.store(false, Ordering::Relaxed);
}
/// Wait, checking `halt`; false once halted.
pub fn nap(seconds: f64, halt: Halt) -> bool {
    let end = mono() + seconds * PACE.get();
    while mono() < end {
        if halt() {
            return false;
        }
        sleep(0.02);
    }
    !halt()
}

// ================================================================ the window
pub const CLIENT_EXES: [&str; 4] =
    ["robloxplayerbeta.exe", "robloxplayerlauncher.exe", "robloxplayerinstaller.exe", "robloxcrashhandler.exe"];
pub const PLAYER: &str = "robloxplayerbeta.exe";

static WINDOW: Mutex<(f64, Option<Win>)> = Mutex::new((0.0, None));

pub fn in_front() -> bool {
    roblox_window().map_or(false, |w| win::foreground() == w.hwnd)
}

/// (left, top, w, h) of the client in screen pixels, and screen pixels per Roblox pixel.
fn client(w: Hwnd) -> ((i32, i32, i32, i32), f64) {
    let view = || {
        let mut p = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(win::h(w), &mut p) };
        let (r, c) = (win::rect(w), win::client_size(w));
        (p.x, p.y, c.0, c.1, r.left, r.top, r.right - r.left)
    };
    let own = win::in_dpi(win::window_context(w), view);
    let real = win::in_dpi(REAL, view);
    let s = if own.6 > 0 && real.6 > 0 { real.6 as f64 / own.6 as f64 } else { 1.0 };
    let f = |v: f64| v.round() as i32;
    let r = (
        f(real.4 as f64 + (own.0 - own.4) as f64 * s),
        f(real.5 as f64 + (own.1 - own.5) as f64 * s),
        f(own.2 as f64 * s),
        f(own.3 as f64 * s),
    );
    (r, s * win::dpi(w))
}

pub fn client_rect(w: &Win) -> (i32, i32, i32, i32) {
    client(w.hwnd).0
}
/// Screen pixels per Roblox pixel.
pub fn window_scale(w: &Win) -> f64 {
    client(w.hwnd).1
}

/// Every Roblox game window on this desktop, alts' too.
pub fn roblox_windows() -> Vec<Win> {
    let pids: HashSet<u32> =
        win::processes().into_iter().filter(|p| p.name == PLAYER && win::mine(p.pid)).map(|p| p.pid).collect();
    if pids.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Win> = win::windows()
        .into_iter()
        .filter(|w| pids.contains(&w.pid) && w.visible && (w.w.min(w.h) >= 200 || win::minimised(w.hwnd)))
        .collect();
    if out.iter().any(|w| w.class == "WINDOWSCLIENT") {
        let exact: HashSet<u32> = out.iter().filter(|w| w.class == "WINDOWSCLIENT").map(|w| w.pid).collect();
        out.retain(|w| w.class == "WINDOWSCLIENT" || !exact.contains(&w.pid));
    }
    out
}

thread_local! {
    static PIN: std::cell::RefCell<Option<Win>> = const { std::cell::RefCell::new(None) };
}
/// Make `w` "the Roblox window" for this thread only (an alt being worked on). Returns the one before.
pub fn pin(w: Option<Win>) -> Option<Win> {
    PIN.with(|p| p.replace(w))
}
fn pinned() -> Option<Win> {
    PIN.with(|p| p.borrow().clone())
}

pub fn find_roblox_window() -> Option<Win> {
    if let Some(w) = pinned() {
        return Some(w);
    }
    let alts = accounts::alt_pids();
    let pids: HashSet<u32> = win::processes()
        .into_iter()
        .filter(|p| CLIENT_EXES.contains(&p.name.as_str()) && !alts.contains(&p.pid) && win::mine(p.pid))
        .map(|p| p.pid)
        .collect();
    let all = win::windows();
    let big = |w: &&Win| w.visible && (w.w.min(w.h) >= 200 || win::minimised(w.hwnd));
    let mut found: Vec<&Win> = all.iter().filter(|w| pids.contains(&w.pid)).filter(big).collect();
    if found.is_empty() {
        // Store Roblox: match the window text
        found = all.iter().filter(|w| w.title.trim() == "Roblox" && !alts.contains(&w.pid)).filter(big).collect();
    }
    if found.is_empty() {
        why_no_window(&pids, &all);
        return None;
    }
    let exact: Vec<&Win> = found.iter().filter(|w| w.class == "WINDOWSCLIENT").copied().collect();
    let from = if exact.is_empty() { found } else { exact };
    from.into_iter().max_by_key(|w| w.w as i64 * w.h as i64).cloned()
}

static TOLD_NO_WINDOW: Af64 = Af64::new(0.0);

fn why_no_window(pids: &HashSet<u32>, all: &[Win]) {
    if mono() - TOLD_NO_WINDOW.get() < 60.0 {
        return;
    }
    TOLD_NO_WINDOW.set(mono());
    let others: Vec<String> = win::processes()
        .iter()
        .filter(|p| p.name.contains("roblox") && !pids.contains(&p.pid))
        .map(|p| format!("{} {}", p.name, p.pid))
        .collect();
    let seen: Vec<String> = all
        .iter()
        .filter(|w| pids.contains(&w.pid))
        .map(|w| format!("{} {:?} visible={} {}x{}", w.class, w.title, w.visible, w.w, w.h))
        .collect();
    note!("game", "WARN window_missing client_pids={:?} client_windows={:?} other_roblox={:?}", pids, seen, others);
}

/// Cached Roblox window, looked up at most once a second (the search is slow).
pub fn roblox_window() -> Option<Win> {
    if let Some(w) = pinned() {
        return Some(w);
    }
    let mut c = WINDOW.lock();
    if mono() - c.0 > 1.0 || c.1.is_none() {
        *c = (mono(), find_roblox_window());
    }
    c.1.clone()
}

/// Bring a window to the front. Never AttachThreadInput: it can freeze both programs.
pub fn force_foreground(w: Hwnd) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SwitchToThisWindow};
    unsafe {
        if win::minimised(w) {
            ShowWindow(win::h(w), 9);
        }
        SetForegroundWindow(win::h(w));
        if win::foreground() == w {
            return true;
        }
        SwitchToThisWindow(win::h(w), 1); // what alt-tab uses
    }
    win::foreground() == w
}

pub fn focus_roblox(verify: bool) -> Result<Win, String> {
    let w = find_roblox_window().ok_or("No Roblox game window. Is it running and not minimised?")?;
    if pinned().is_none() {
        *WINDOW.lock() = (mono(), Some(w.clone()));
    }
    if win::foreground() == w.hwnd {
        return Ok(w);
    }
    force_foreground(w.hwnd);
    paced(SETTLE_S);
    if verify && win::foreground() != w.hwnd {
        return Err(format!("Roblox would not come forward (foreground is {}, wanted {})", win::foreground(), w.hwnd));
    }
    Ok(w)
}

/// Get Roblox in front, retrying.
pub fn take_foreground(tries: usize) -> Option<Win> {
    let mut last = String::new();
    for _ in 0..tries.max(1) {
        match focus_roblox(true) {
            Ok(w) => return Some(w),
            Err(e) => last = e,
        }
        paced(0.35);
    }
    if click_to_front() {
        return roblox_window();
    }
    note!("game", "WARN focus_failed tries={} error=\"{}\"", tries.max(1), last);
    None
}

const FRONT_CLICK: &str = "merchantShopCloseButton"; // dead spot, top right
static CLICKED_FRONT: Af64 = Af64::new(0.0);

/// The top-level window under a screen pixel (0 if none).
pub fn window_at(x: i32, y: i32) -> Hwnd {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};
    win::in_dpi(REAL, || unsafe {
        let w = WindowFromPoint(windows_sys::Win32::Foundation::POINT { x, y });
        if w.is_null() { 0 } else { GetAncestor(w, GA_ROOT) as Hwnd }
    })
}

/// Click a dead spot on Roblox to bring it forward, if nothing covers it.
pub fn click_to_front() -> bool {
    if mono() - CLICKED_FRONT.get() < 5.0 {
        return false;
    }
    CLICKED_FRONT.set(mono());
    let Some(w) = find_roblox_window() else { return false };
    let Some((x, y)) = points::centre(FRONT_CLICK) else { return false };
    if window_at(x, y) != w.hwnd {
        note!("game", "WARN front_click_skipped reason=\"spot covered\"");
        return false;
    }
    note!("game", "front_click spot=\"merchant shop X\" x={x} y={y} n=2");
    glide(x, y);
    for _ in 0..2 {
        input::button(false, true);
        sleep(0.05);
        input::button(false, false);
        sleep(0.2);
    }
    let _ = focus_roblox(false);
    in_front()
}

/// Roblox in front and staying there.
pub fn steady_front() -> bool {
    for _ in 0..5 {
        if take_foreground(2).is_none() {
            continue;
        }
        let end = mono() + 0.6 * LIMIT.get();
        while in_front() {
            if mono() > end {
                return true;
            }
            sleep(0.05);
        }
    }
    false
}

// ================================================================ the screen
pub type Rect = (i32, i32, i32, i32);
pub const ALL: (f64, f64, f64, f64) = (0.0, 0.0, 1.0, 1.0);

/// A rectangle given as fractions of the Roblox client, in screen pixels.
pub fn client_box(f: (f64, f64, f64, f64)) -> Rect {
    let (x0, y0, cw, ch) = roblox_window().map_or((0, 0, 2560, 1440), |w| client_rect(&w));
    let at = |o: i32, f: f64, n: i32| (o as f64 + f * n as f64) as i32;
    let (l, t) = (at(x0, f.0, cw), at(y0, f.1, ch));
    (l, t, at(x0, f.2, cw).max(l + 1), at(y0, f.3, ch).max(t + 1))
}

fn area_scale() -> f64 {
    let b = client_box(ALL);
    ((b.2 - b.0) as f64 * (b.3 - b.1) as f64 / (2560.0 * 1440.0)).max(0.05)
}

/// Grab just this rectangle; dark if the grab fails.
pub fn grab(b: Rect) -> Rgb {
    let (w, h) = ((b.2 - b.0).max(1), (b.3 - b.1).max(1));
    win::in_dpi(REAL, || grab_rect(b.0, b.1, w, h)).unwrap_or_else(|| Rgb::new(w as usize, h as usize))
}

fn grab_rect(x: i32, y: i32, w: i32, h: i32) -> Option<Rgb> {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        let mut out = None;
        if BitBlt(mem, 0, 0, w, h, screen, x, y, SRCCOPY) != 0 {
            SelectObject(mem, old);
            out = bitmap_rgb(mem, bmp, w, h);
        }
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        out
    }
}

/// Grab a rectangle shrunk to w x h by Windows itself (fewer pixels to copy).
pub fn grab_small(b: Rect, w: i32, h: i32) -> Option<Rgb> {
    use windows_sys::Win32::Graphics::Gdi::*;
    win::in_dpi(REAL, || unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        SetStretchBltMode(mem, HALFTONE);
        SetBrushOrgEx(mem, 0, 0, std::ptr::null_mut());
        let ok = StretchBlt(mem, 0, 0, w, h, screen, b.0, b.1, b.2 - b.0, b.3 - b.1, SRCCOPY) != 0;
        SelectObject(mem, old);
        let out = if ok { bitmap_rgb(mem, bmp, w, h) } else { None };
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        out
    })
}

/// A bitmap's pixels as RGB.
pub unsafe fn bitmap_rgb(
    dc: windows_sys::Win32::Graphics::Gdi::HDC, bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP, w: i32, h: i32,
) -> Option<Rgb> {
    use windows_sys::Win32::Graphics::Gdi::*;
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    if GetDIBits(dc, bmp, 0, h as u32, buf.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS) != h {
        return None;
    }
    let mut data = Vec::with_capacity(w as usize * h as usize * 3);
    for p in buf.chunks_exact(4) {
        data.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    Some(Rgb { w: w as usize, h: h as usize, data })
}

pub fn grab_window() -> Rgb {
    grab(client_box(ALL))
}

/// Save the Roblox client to the app folder.
pub fn screenshot(name: &str) {
    if let Some(png) = shot_png() {
        let _ = std::fs::write(crate::log::APP_DIR.join(name), png);
    }
}

/// The Roblox client as PNG bytes for a webhook, never a picture of the desktop.
pub fn shot_png() -> Option<Vec<u8>> {
    roblox_window()?;
    grab_window().png()
}

const INVENTORY_TITLE: (f64, f64, f64, f64) = (0.46, 0.262, 0.54, 0.29);
const INVENTORY_X: (f64, f64, f64, f64) = (0.7285, 0.2639, 0.7426, 0.2889);
const WINDOW_TOP: f64 = 0.2556; // top edge on a 16:9 client

/// Inventory window part (16:9 fractions) in w x h client pixels; the window is centred, half the width.
fn window_part(b: (f64, f64, f64, f64), w: usize, h: usize) -> Rect {
    let (w, h) = (w as f64, h as f64);
    let y = |f: f64| (h / 2.0 + (f - 0.5) * w * 9.0 / 16.0).round() as i32;
    ((b.0 * w).round() as i32, y(b.1), (b.2 * w).round() as i32, y(b.3))
}

pub fn inventory_open() -> bool {
    inventory_in(&grab_window())
}

/// Is the Inventory / Aura Storage up? White title and X on darker, plus the window's top edge.
pub fn inventory_in(rgb: &Rgb) -> bool {
    let (w, h) = (rgb.w, rgb.h);
    let lettering = |b| {
        let (x0, y0, x1, y1) = window_part(b, w, h);
        let c = rgb.crop(x0, y0.max(0), x1, y1);
        if c.is_empty() {
            return (0.0, 255.0);
        }
        let (mut white, mut rest, mut sum) = (0usize, 0usize, 0.0);
        for p in c.pixels() {
            if min3(p) > 185 && max3(p) - min3(p) < 40 {
                white += 1;
            } else {
                rest += 1;
                sum += (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0;
            }
        }
        (white as f64 / (c.w * c.h) as f64, if rest > 0 { sum / rest as f64 } else { 255.0 })
    };
    let (title, behind) = lettering(INVENTORY_TITLE);
    let (cross, _) = lettering(INVENTORY_X);
    if !((0.06..=0.5).contains(&title) && behind < 120.0 && (0.02..=0.5).contains(&cross)) {
        return false;
    }
    let top = window_part((0.0, WINDOW_TOP, 0.0, WINDOW_TOP), w, h).1;
    let d = ((w as f64 / 512.0).round() as i32).max(2);
    let (x0, x1) = ((0.27 * w as f64) as usize, (0.73 * w as f64) as usize);
    let m = |x: usize, y: i32| rgb.px(x, y as usize).iter().map(|v| *v as i32).sum::<i32>();
    (top - 3 * d..=top + 3 * d).filter(|&y| y >= 0 && y < h as i32 - 3 * d).any(|y| {
        let n = (x0..x1).filter(|&x| m(x, y) - m(x, y + 3 * d) >= 60).count();
        n as f64 >= 0.7 * (x1 - x0) as f64
    })
}

/// Shut the Inventory if it was left open.
pub fn close_guis() -> bool {
    if aborted() || !steady_front() {
        return false;
    }
    close_inventory(true);
    true
}

/// Leave the pointer on a dead spot, off the side buttons and windows.
pub fn rest() {
    if let Some((x, y)) = points::centre(FRONT_CLICK) {
        glide(x, y);
    }
}

static SIDE_OPEN: Mutex<Option<String>> = Mutex::new(None);

/// Close the Inventory by its X if it's up, then rest the pointer. True if it was up.
pub fn close_inventory(park: bool) -> bool {
    *SIDE_OPEN.lock() = None;
    if take_foreground(5).is_none() {
        return false;
    }
    // Aura Storage's X is under it too
    let at = if inventory_open() { points::centre("inventoryInvClose") } else { None };
    if let Some((x, y)) = at {
        note!("game", "inventory_close");
        let mut shut = false;
        for _ in 0..3 {
            click(x, y, true);
            sleep(0.5);
            if !inventory_open() {
                shut = true;
                break;
            }
        }
        if !shut {
            note!("game", "WARN inventory_close_failed tries=3");
        }
    }
    if park {
        rest(); // a toggle-shut leaves it on the side button
    }
    at.is_some()
}

// ================================================================ staying connected
pub const QUIET_S: f64 = 300.0; // no log line this long: frozen
pub const JOIN_S: f64 = 150.0;
pub const JOIN_SLOW_S: f64 = 300.0; // some clients take minutes to join
const START_S: f64 = 60.0; // no Roblox this long: retry
const READY_S: f64 = 90.0;
const LOAD_S: f64 = 300.0; // from launch: slow PCs show Play 2-3 min after the join
const JOIN_SETTLE_S: f64 = 8.0;
const PLAY_PRESSES: u32 = 2;
const SKIP_S: f64 = 90.0; // a client that never logs its aura is in game by then
const SKIP_EVERY_S: f64 = 0.5;
const PLAY_RETRY_S: f64 = 8.0;
const PLAY_SETTLE_S: f64 = 5.0;
const PLAY_AFTER_S: f64 = 45.0; // after opening the server
const CLOSED_SETTLE_S: f64 = 2.0;
pub const PLAY_BOX: (f64, f64, f64, f64) = (0.0, 0.72, 0.4, 1.0);
pub const FROZEN: &str = "frozen";
const REJOIN_GRACE_S: f64 = 30.0; // let the game rejoin first

/// Cut a pasted link's code where it stops ("...136155Roblox" has a word stuck on).
pub fn tidy_link(text: &str) -> String {
    let t = re!(r"(?i)(privateServerLinkCode=\d+)[^\d&#\s]+").replace_all(text.trim(), "$1").to_string();
    re!(r"(?i)(code=[a-f0-9]{32})[^&#\s]+").replace_all(&t, "$1").to_string()
}

/// roblox:// link for a game or private server URL. A private link never falls back to public.
pub fn deeplink(text: &str) -> Option<String> {
    let url = re!(r"https?://\S+").find(text)?.as_str();
    let rest = url.split_once("://")?.1;
    let rest = rest.split('#').next().unwrap_or("");
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut parts = path.split('/');
    let host = parts.next()?.rsplit('@').next()?.split(':').next()?.to_lowercase();
    if host != "roblox.com" && !host.ends_with(".roblox.com") {
        return None;
    }
    let mut q: HashMap<String, String> = HashMap::new();
    for kv in query.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            q.entry(k.to_lowercase()).or_insert_with(|| crate::net::unquote(v));
        }
    }
    let path: Vec<&str> = parts.filter(|s| !s.is_empty()).collect();
    if path.first().map_or(false, |p| ["share", "share-links", "share_links"].contains(&p.to_lowercase().as_str())) {
        let code = q.get("code").cloned().unwrap_or_default();
        let ok = re!(r"^[a-fA-F0-9]{32}$").is_match(&code) && q.get("type").map_or(false, |t| t.to_lowercase() == "server");
        return ok.then(|| format!("roblox://navigation/share_links?code={code}&type=Server"));
    }
    for i in 0..path.len().min(2) {
        if ["games", "game-places"].contains(&path[i].to_lowercase().as_str()) {
            let Some(id) = path.get(i + 1).filter(|p| p.chars().all(|c| c.is_ascii_digit())) else { continue };
            return match q.get("privateserverlinkcode") {
                None => Some(format!("roblox://placeId={id}")),
                Some(c) if re!(r"^[A-Za-z0-9]+$").is_match(c) => Some(format!("roblox://placeId={id}&linkCode={c}")),
                Some(_) => None,
            };
        }
    }
    None
}

static WINDOW_SEEN: Af64 = Af64::new(0.0);

/// Is a game window up? (The tray icon is the same exe.)
pub fn roblox_running() -> bool {
    let up = roblox_window().map_or(false, |w| win::is_window(w.hwnd)) || {
        WINDOW.lock().1 = None;
        roblox_window().is_some()
    };
    if up {
        WINDOW_SEEN.set(mono());
    }
    up
}

pub const HUNG_S: f64 = 300.0;
static HUNG_SINCE: Af64 = Af64::new(0.0);

/// Not responding for HUNG_S in a row?
pub fn roblox_hung() -> bool {
    let hung = roblox_window()
        .map_or(false, |w| unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsHungAppWindow(win::h(w.hwnd)) != 0 });
    if !hung {
        HUNG_SINCE.set(0.0);
        return false;
    }
    if HUNG_SINCE.get() == 0.0 {
        HUNG_SINCE.set(mono());
    }
    mono() - HUNG_SINCE.get() >= HUNG_S
}

/// Closed for sure. One look can miss the window while a rejoin redraws it.
pub fn roblox_gone() -> bool {
    !roblox_running() && mono() - WINDOW_SEEN.get() > 15.0
}

/// Play-green (#7eff91) pixels, down to about 60% brightness.
fn play_mask(rgb: &Rgb) -> Mask {
    rgb.mask(|[r, g, b]| {
        let k = g as f64 / 255.0;
        g >= 150 && (r as f64 - 126.0 * k).abs() <= 30.0 && (b as f64 - 145.0 * k).abs() <= 30.0
    })
}

/// Play button centre on the title screen; on Play's box with little green above (grass is green too).
pub fn find_play() -> Option<(i32, i32)> {
    let (l, t, r, b) = points::get("loadingPlayButton")?;
    let bx = client_box(PLAY_BOX);
    let mask = play_mask(&grab(bx));
    let (x, y, area) = *group(&mask, (bx.0, bx.1), 8, 40, (150.0 * area_scale()).max(20.0)).first()?;
    let h = b - t;
    let hf = h as f64;
    if !(l as f64 - hf <= x && x <= r as f64 + hf && t as f64 - hf / 2.0 <= y && y <= b as f64 + hf / 2.0)
        || area as f64 > 1.3 * (r - l) as f64 * hf
    {
        return None;
    }
    let part = |y0: i32, y1: i32| mask.crop(l - bx.0, (y0 - bx.1).max(0), r - bx.0, (y1 - bx.1).max(0));
    let (inside, above) = (part(t, b), part(t - 3 * h, t - h / 2));
    if inside.data.is_empty() || (!above.data.is_empty() && above.mean() * 3.0 > inside.mean()) {
        return None;
    }
    Some((x as i32, y as i32))
}

pub const MENU_S: f64 = 90.0; // some clients never log the aura after Play

/// In game with a real aura? (_None_ shows on the title screen too.)
pub fn in_game(w: &Watch) -> bool {
    let on_menu = w.in_menu && now() - w.menu_at < MENU_S;
    w.aura.as_deref().map_or(false, |a| a != "_None_") && !on_menu
}

/// Press Play once `due` passes, unless already in game. Returns (next due, pressed).
fn calibrated_play(w: &Watch, due: Option<f64>, say: Say) -> (Option<f64>, u32) {
    match due {
        Some(d) if mono() >= d => {
            if in_game(w) {
                return (None, 0);
            }
            say(&format!("play_press spot={}", if load_points().contains_key("play") { "\"Set Play\"" } else { "built_in" }));
            (None, press_point("play", 1.0) as u32)
        }
        d => (d, 0),
    }
}

static SKIPPED: Af64 = Af64::new(0.0);
static PLAY_TRIED: Af64 = Af64::new(0.0);

/// Click the middle of the Roblox window while it loads. On the title screen with Play not seen, press the Play spot
/// now and then. Only before an aura is logged, and for SKIP_S after `since`.
pub fn skip_loading(w: &Watch, since: f64) -> bool {
    let t = mono();
    if in_game(w) || t - since > SKIP_S || t - SKIPPED.get() < SKIP_EVERY_S {
        return false;
    }
    if w.in_menu {
        if t - PLAY_TRIED.get() < PLAY_RETRY_S || find_play().is_some() {
            return false; // a seen Play is pressed by press_play itself
        }
        PLAY_TRIED.set(t);
        SKIPPED.set(t);
        return press_point("play", 0.2);
    }
    if find_roblox_window().is_none() {
        return false; // client_box would guess a screen size: clicks the desktop
    }
    let b = client_box(ALL);
    SKIPPED.set(t);
    click_for((b.0 + b.2) / 2, (b.1 + b.3) / 2, false, 0.0, 0.0);
    true
}

/// Click Play while it's up, at most PLAY_PRESSES times. True once the game started.
pub fn press_play(watch: &Mutex<Watch>, stop: Halt, say: Say, timeout: f64, mut due: Option<f64>, mut presses: u32) -> bool {
    let start = mono();
    let end = start + timeout;
    let (mut gone, mut saved) = (0, false);
    while mono() < end && !stop() {
        watch.lock().poll();
        let got = calibrated_play(&watch.lock(), due, say);
        due = got.0;
        presses += got.1;
        if let Some((x, y)) = if presses < PLAY_PRESSES { find_play() } else { None } {
            gone = 0;
            say(&format!("play_press spot=seen x={x} y={y} attempt={}/{PLAY_PRESSES}", presses + 1));
            click(x, y, true);
            presses += 1;
            sleep(PLAY_SETTLE_S);
            if find_play().is_none() {
                return true;
            }
            continue;
        }
        gone += 1;
        {
            let w = watch.lock();
            if in_game(&w) || (w.aura.is_some() && !w.in_menu && gone >= 3) {
                return true;
            }
            if w.in_menu && !saved {
                saved = true;
                screenshot("title_screen.png");
            }
        }
        let wait = mono() + 3.0;
        while mono() < wait && !stop() {
            skip_loading(&watch.lock(), start);
            sleep(0.1);
        }
    }
    let w = watch.lock();
    in_game(&w)
}

/// Roblox client processes in this session, alts left out.
pub fn roblox_processes() -> Vec<win::Proc> {
    let alts = accounts::alt_pids();
    win::processes()
        .into_iter()
        .filter(|p| CLIENT_EXES.contains(&p.name.as_str()) && !alts.contains(&p.pid) && win::mine(p.pid))
        .collect()
}

/// Any Roblox exe of ours running: client, launcher or installer.
fn roblox_starting() -> bool {
    let alts = accounts::alt_pids();
    win::processes().iter().any(|p| p.name.starts_with("roblox") && !alts.contains(&p.pid) && win::mine(p.pid))
}

/// Is Roblox running as admin while we aren't (Windows then drops our input)?
pub fn roblox_elevated() -> bool {
    !win::is_admin() && roblox_processes().iter().any(|p| win::elevated(p.pid) == Some(true))
}

/// End Roblox clients until the game window is gone (the tray icon can respawn). True once it is.
pub fn close_roblox(wait: f64) -> bool {
    let end = mono() + wait;
    loop {
        let left = roblox_processes();
        if left.is_empty() {
            return true;
        }
        for p in left {
            win::kill(p.pid);
        }
        sleep(0.5);
        WINDOW.lock().1 = None;
        if !roblox_running() {
            return true;
        }
        if mono() >= end {
            return false;
        }
    }
}

const BROWSERS: [&str; 14] = [
    "chrome.exe", "msedge.exe", "brave.exe", "opera.exe", "firefox.exe", "vivaldi.exe", "arc.exe", "chromium.exe",
    "librewolf.exe", "waterfox.exe", "floorp.exe", "zen.exe", "thorium.exe", "browser.exe",
];

fn browser_windows() -> HashMap<Hwnd, String> {
    let pids: HashSet<u32> =
        win::processes().into_iter().filter(|p| BROWSERS.contains(&p.name.as_str())).map(|p| p.pid).collect();
    win::windows().into_iter().filter(|w| w.visible && pids.contains(&w.pid)).map(|w| (w.hwnd, w.title)).collect()
}

/// The browser window showing our page. Tabs share a title, so the front window goes first.
fn opened_tab(before: &HashMap<Hwnd, String>) -> Option<Hwnd> {
    let end = mono() + 6.0;
    while mono() < end {
        let front = win::foreground();
        if browser_windows().get(&front).map_or(false, |t| t.to_lowercase().contains("roblox")) {
            return Some(front);
        }
        sleep(0.25);
    }
    browser_windows().into_iter().find(|(w, t)| t.to_lowercase().contains("roblox") && before.get(w) != Some(t)).map(|x| x.0)
}

/// Ctrl+W our page and any copies of it behind it.
fn close_opened_tab(w: Option<Hwnd>, say: Say) {
    let Some(w) = w else { return };
    if !browser_windows().contains_key(&w) || !force_foreground(w) {
        return;
    }
    sleep(0.3);
    let (mut closed, mut page): (u32, Option<String>) = (0, None);
    for _ in 0..11 {
        let t = win::title(w);
        if win::foreground() != w || !t.to_lowercase().contains("roblox") || page.as_ref().map_or(false, |p| *p != t) {
            break;
        }
        page = Some(t);
        input::raw_key(0x11, false);
        input::raw_key(0x57, false);
        input::raw_key(0x57, true);
        input::raw_key(0x11, true);
        closed += 1;
        sleep(0.4);
        if !win::is_window(w) {
            break; // last tab, window gone
        }
    }
    if closed > 0 {
        say(&format!("tabs_closed n={closed}"));
        take_foreground(2);
    }
}

/// True once the game rejoined by itself.
fn came_back(stop: Halt, wait: f64) -> bool {
    let end = mono() + wait;
    while mono() < end && !stop() {
        let mut w = Watch::new();
        w.poll();
        if w.state == Some(State::Joined) && in_game(&w) {
            return true;
        }
        sleep(3.0);
    }
    false
}

fn exe_of(command: &str) -> String {
    if command.starts_with('"') {
        command.split('"').nth(1).unwrap_or("").to_string()
    } else {
        command.split(' ').next().unwrap_or("").to_string()
    }
}

/// Desktop Roblox's command for this scheme, else the newest RobloxPlayerBeta.exe; None if only the Store one.
pub fn player_command(scheme: &str) -> Option<String> {
    for hive in [win::reg::USER, win::reg::MACHINE] {
        if let Some(c) = win::reg::text(hive, &format!(r"Software\Classes\{scheme}\shell\open\command"), "") {
            if c.contains("%1") && PathBuf::from(exe_of(&c)).is_file() {
                return Some(c);
            }
        }
    }
    let mut dirs = vec![crate::log::local_dir()];
    dirs.extend(["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(std::env::var_os).map(PathBuf::from));
    let mut found = Vec::new();
    for d in dirs {
        if let Ok(rows) = std::fs::read_dir(d.join("Roblox").join("Versions")) {
            found.extend(rows.flatten().map(|e| e.path().join("RobloxPlayerBeta.exe")).filter(|p| p.is_file()));
        }
    }
    let best = found.into_iter().max_by(|a, b| crate::logs::mtime(a).total_cmp(&crate::logs::mtime(b)))?;
    Some(format!("\"{}\" %1", best.display()))
}

/// Open roblox:// links with desktop Roblox, anything else the normal Windows way.
pub fn open_link(target: &str, say: Say) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let scheme = target.split(':').next().unwrap_or("").to_lowercase();
    if scheme == "roblox" || scheme == "roblox-player" {
        if let Some(c) = player_command(&scheme) {
            let exe = exe_of(&c);
            let args = c.trim_start_matches('"').get(exe.len()..).unwrap_or("").trim_start_matches('"').replace("%1", target);
            match std::process::Command::new(&exe).raw_arg(args.trim()).spawn() {
                Ok(_) => {
                    say(&format!("link_opened exe={}", exe.rsplit('\\').next().unwrap_or("")));
                    return Ok(());
                }
                Err(e) => say(&format!("WARN desktop_start_failed fallback=windows error=\"{e}\"")),
            }
        }
    }
    win::shell_open(target)
}

pub struct Rejoin<'a> {
    pub link: &'a str,
    pub browser: bool,
    /// Why Roblox must be closed first.
    pub frozen: Option<String>,
    pub join_s: f64,
}

/// Reopen the private server and wait till in game; a running Roblox is closed first unless it rejoins itself.
pub fn rejoin(a: Rejoin, say: Say, stop: Halt) -> bool {
    let Some(mut target) = deeplink(a.link) else {
        say("ERROR bad_link reason=\"not a Roblox link\"");
        return false;
    };
    if a.browser {
        target = a.link.trim().to_string();
    }
    let shut = |why: &str| {
        say(&format!("close_roblox reason=\"{why}\""));
        if !close_roblox(15.0) {
            say("ERROR close_roblox_failed wait_s=15");
            return false;
        }
        sleep(CLOSED_SETTLE_S);
        true
    };
    if let Some(why) = &a.frozen {
        if !shut(why) {
            return false;
        }
    } else if roblox_running() {
        say(&format!("self_rejoin_wait wait_s={REJOIN_GRACE_S}"));
        if came_back(stop, REJOIN_GRACE_S) {
            say("self_rejoined");
            return true;
        }
        if stop() {
            return false; // Stop pressed while waiting: leave their Roblox open
        }
    }
    if roblox_running() && !shut("before reopen") {
        return false; // a second client won't join beside a stuck one
    }
    let watch = Mutex::new(Watch::new());
    watch.lock().poll(); // skip history
    watch.lock().forget();
    if stop() {
        return false;
    }
    let web = target.starts_with("http");
    let tabs = if a.browser && web { Some(browser_windows()) } else { None };
    say(&format!("rejoin_start browser={web} join_wait_s={}", a.join_s));
    if let Err(e) = open_link(&target, say) {
        say(&format!("ERROR link_open_failed error=\"{e}\""));
        return false;
    }
    let mut tab = tabs.and_then(|t| opened_tab(&t));
    let ok = join(&watch, stop, say, &mut tab, a.join_s);
    close_opened_tab(tab, say); // even if it never joined
    ok
}

/// After launch: wait for the join, close the tab, press Play if needed.
fn join(watch: &Mutex<Watch>, stop: Halt, say: Say, tab: &mut Option<Hwnd>, join_s: f64) -> bool {
    let t0 = mono();
    let (mut joined, mut started) = (None, false);
    let (mut due, mut presses) = (Some(t0 + PLAY_AFTER_S), 0);
    while !stop() {
        let (state, why, menu, has_aura, ingame) = {
            let mut w = watch.lock();
            w.poll();
            let got = calibrated_play(&w, due, say);
            due = got.0;
            presses += got.1;
            (w.state, w.why.clone(), w.in_menu, w.aura.is_some(), in_game(&w))
        };
        let t = mono();
        // Roblox logs a leave before the join
        if state == Some(State::Lost) && (joined.is_some() || !why.contains("leaveUGCGameInternal")) {
            say(&format!("ERROR join_dropped reason=\"{why}\""));
            return false;
        }
        if joined.is_none() && state == Some(State::Joined) {
            joined = Some(t);
            say(&format!("joined took_s={:.1} next=load_wait", t - t0));
            close_opened_tab(tab.take(), say);
        }
        if joined.is_none() && t - t0 > join_s {
            say(&format!("ERROR join_timeout wait_s={join_s}"));
            return false;
        }
        if joined.is_none() && !started && t - t0 > START_S {
            started = roblox_starting();
            if !started {
                say(&format!("ERROR roblox_not_started wait_s={START_S}"));
                return false;
            }
        }
        let left = (t0 + LOAD_S - mono()).max(90.0);
        if find_play().is_some() {
            if !press_play(watch, stop, say, left, due, presses) {
                say("ERROR game_not_started after=play_seen");
                return false;
            }
            return !stop();
        }
        if let Some(j) = joined {
            if menu || has_aura || t - j > READY_S {
                if !ingame {
                    if !press_play(watch, stop, say, left, due, presses) {
                        say("ERROR game_not_started after=joined");
                        return false;
                    }
                    return !stop();
                }
                let end = mono() + JOIN_SETTLE_S;
                while mono() < end && !stop() {
                    sleep(0.2);
                }
                return !stop();
            }
        }
        let wait = mono() + 1.0;
        while mono() < wait && !stop() {
            if joined.map_or(true, |j| !skip_loading(&watch.lock(), j)) {
                sleep(0.1);
            }
        }
    }
    false
}

// ================================================================ reading names
/// Search text that finds only `name`: ^ and $ pin both ends, symbols typed as themselves ([ ] as any).
pub fn exact(name: &str) -> String {
    let s = re!(r"[()%.+*?^$-]").replace_all(&name.to_lowercase(), "%$0").to_string();
    format!("^{}$", s.replace(['[', ']'], "."))
}

/// Screen-read text with the font's look-alikes made one: lower case, no spaces or marks, a/q/0 as o, l/1/|/! as i,
/// 5 as s, rn as m, vv as w.
pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .replace("rn", "m")
        .replace("vv", "w")
        .chars()
        .map(|c| match c {
            'a' | 'q' | '0' => 'o',
            'l' | '1' | '|' | '!' => 'i',
            '5' => 's',
            c => c,
        })
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// Does `word` show in screen-read `text`: exactly once folded, or (5+ letters) as a close stretch of it?
pub fn fuzzy_has(text: &str, word: &str) -> bool {
    let (t, w) = (fold(text), fold(word));
    if w.is_empty() || t.contains(&w) {
        return !w.is_empty();
    }
    let (t, w): (Vec<char>, Vec<char>) = (t.chars().collect(), w.chars().collect());
    if w.len() < 5 {
        return false; // one letter off a short word is another word
    }
    (w.len() - 1..=w.len() + 1).any(|n| {
        (0..(t.len() + 1).saturating_sub(n).max(1)).any(|i| difflib::ratio_c(&t[i..(i + n).min(t.len())], &w) >= 0.8)
    })
}

/// Two screen reads of the same words?
pub fn fuzzy_same(a: &str, b: &str) -> bool {
    let (a, b) = (fold(a), fold(b));
    !a.is_empty() && difflib::ratio(&a, &b) >= 0.8
}

/// Does the search box show `term`? A cut-off read ("strong" for strange controller) counts too.
fn landed(read: Option<&str>, term: &str) -> bool {
    read.map_or(false, |r| fuzzy_has(r, term) || (fold(r).len() >= 5 && fuzzy_has(term, r)))
}

/// Is a screen-read item name `term`, whole? A longer or shorter name (II for I, One-time ...) never passes.
pub fn name_is(read: &str, term: &str) -> bool {
    let (a, b) = (fold(read), fold(term));
    !b.is_empty() && a.len() == b.len() && a.bytes().zip(b.bytes()).filter(|(x, y)| x != y).count() <= (b.len() >= 8) as usize
}

// ================================================================ points
pub const SC: &str = "strange controller";
pub const BR: &str = "biome randomizer";

/// Names the program uses -> stored button. A calibrated spot wins.
pub fn built_in(name: &str) -> Option<&str> {
    Some(match name {
        "play" => "loadingPlayButton",
        "collection" => "mainInterfaceCollection",
        "exit_collection" => "collectionLeftExitButton",
        "inventory" => "mainInterfaceInventory",
        "items" => "inventoryItemsTab",
        "search" => "inventorySearchContent",
        "slot1" => "inventoryInvItem[1,1]",
        "slot2" => "inventoryInvItem[1,2]",
        "use" => "inventoryUseButton",
        "aura_storage" => "mainInterfaceAuraStorage",
        "daily_claim" => "dailyRewardsClaimButton",
        "daily_close" => "dailyRewardsCloseButton",
        "contract" => "dialogueChoice[1 of 3]", // Eden's Contract sits where Jake's Open does
        n if FISH_POINTS.iter().chain(&MERCHANT_POINTS).any(|p| p.0 == n) => n,
        _ => return None,
    })
}
/// Every calibrated name that stands for a stored button.
pub fn aliases(button: &str) -> Vec<&'static str> {
    let short = ["play", "collection", "exit_collection", "inventory", "items", "search", "slot1", "slot2", "use",
                 "aura_storage", "daily_claim", "daily_close", "contract"];
    short
        .into_iter()
        .filter(|n| built_in(n) == Some(button))
        .chain(FISH_POINTS.iter().chain(&MERCHANT_POINTS).map(|p| p.0).filter(|n| *n == button))
        .collect()
}

pub const PLAY_POINT: [(&str, &str); 1] = [("play", "Play button on the title screen")];
pub const POINTS: [(&str, &str); 8] = [
    ("collection", "Collection button"), ("exit_collection", "Close Collections button"), ("inventory", "Inventory button"),
    ("items", "Items tab"), ("search", "Search box"), ("slot1", "First item slot"), ("slot2", "Second item slot"),
    ("use", "Use button"),
];
pub const DAILY_POINTS: [(&str, &str); 2] =
    [("daily_claim", "Daily rewards: Claim button"), ("daily_close", "Daily rewards: Close button")];
pub const FISH_POINTS: [(&str, &str); 9] = [
    ("fishingMinigameFishButton", "Fish button"),
    ("fishingMinigameResultCloseButton", "Close the catch (X)"),
    ("dialogueSkipDialogue", "Skip dialogue"),
    ("dialogueChoice[1 of 1]", "Captain Flarg's choice"),
    ("fishingShopSellTab", "Fish shop: Sell tab"),
    ("fishingShopSellItem[1,1]", "Fish shop: first fish"),
    ("fishingShopSellAllButton", "Fish shop: Sell All"),
    ("fishingShopSellConfirmSellButton", "Fish shop: Confirm"),
    ("fishingShopCloseButton", "Fish shop: close (X)"),
];
pub const MERCHANT_POINTS: [(&str, &str); 5] = [
    ("inventoryInvClose", "Inventory: close (X)"),
    ("merchantShopSetToMaxButton", "Merchant shop: Set to Max"),
    ("merchantShopPurchaseAmountBox", "Merchant shop: amount box"),
    ("merchantShopPurchaseButton", "Merchant shop: Purchase"),
    ("merchantShopCloseButton", "Merchant shop: close (X)"),
];

/// Saved clicks: {name: [fx, fy, width, height]}.
pub fn raw_points() -> Map<String, Value> {
    cfg::get("clicks").as_object().cloned().unwrap_or_default()
}

/// Client size in Roblox's own pixels (what its buttons are laid out at).
pub fn window_size() -> Option<(i32, i32)> {
    let w = find_roblox_window()?;
    Some(win::in_dpi(win::window_context(w.hwnd), || win::client_size(w.hwnd)))
}

/// Calibrated points as fractions. A built-in button's only counts at the size it was set at.
pub fn load_points() -> HashMap<String, (f64, f64)> {
    let raw = raw_points();
    let mut out = HashMap::new();
    if raw.is_empty() {
        return out;
    }
    let size = window_size();
    for (name, v) in raw {
        let n = |i: usize| v.get(i).and_then(Value::as_f64);
        if built_in(&name).is_some() {
            match (size, n(2), n(3)) {
                (Some(s), Some(w), Some(h)) if (w as i32, h as i32) == s => {}
                _ => continue,
            }
        }
        if let (Some(x), Some(y)) = (n(0), n(1)) {
            out.insert(name, (x, y));
        }
    }
    out
}

pub fn save_point(name: &str, p: (f64, f64)) {
    let mut m = raw_points();
    let r = |v: f64| (v * 1e5).round() / 1e5;
    let mut v = vec![json!(r(p.0)), json!(r(p.1))];
    if let Some((w, h)) = window_size() {
        v.extend([json!(w), json!(h)]);
    }
    m.insert(name.into(), Value::Array(v));
    let _ = cfg::set("clicks", Value::Object(m));
}

/// Back to the built-in spot.
pub fn forget_point(name: &str) {
    let mut m = raw_points();
    m.remove(name);
    let _ = cfg::set("clicks", Value::Object(m));
}

fn window_rect() -> (i32, i32, i32, i32) {
    let b = client_box(ALL);
    (b.0, b.1, (b.2 - b.0).max(1), (b.3 - b.1).max(1))
}
pub fn to_fraction(x: i32, y: i32) -> (f64, f64) {
    let (l, t, w, h) = window_rect();
    ((x - l) as f64 / w as f64, (y - t) as f64 / h as f64)
}
pub fn to_screen(p: (f64, f64)) -> (i32, i32) {
    let (l, t, w, h) = window_rect();
    ((l as f64 + p.0 * w as f64).round() as i32, (t as f64 + p.1 * h as f64).round() as i32)
}

pub fn press_point(name: &str, settle: f64) -> bool {
    press_point_for(name, settle, GLIDE_S)
}

/// Click a button. False if it has no spot, there is no Roblox window or it won't come forward.
pub fn press_point_for(name: &str, settle: f64, travel: f64) -> bool {
    if find_roblox_window().is_none() {
        note!("game", "WARN click_skipped point={name} reason=\"no Roblox window\"");
        return false;
    }
    if ["collection", "inventory", "aura_storage"].contains(&name) {
        hide_chat(); // left side buttons sit under the open chat window
    }
    let Some((x, y)) = point_at(name) else { return false };
    if !click_for(x, y, false, MOVE_DELAY_S, travel) {
        return false;
    }
    paced(settle);
    true
}

/// Screen spot of a button: calibrated, else built in.
pub fn point_at(name: &str) -> Option<(i32, i32)> {
    if let Some(p) = load_points().get(name) {
        return Some(to_screen(*p));
    }
    points::centre(built_in(name)?)
}

// ================================================================ daily rewards
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Daily {
    Claim,
    Claimed,
}

pub fn daily_state() -> Option<Daily> {
    let rgb = points::grab("dailyRewardsClaimButton")?;
    if rgb.is_empty() || rgb.share(|p| max3(p) < 45) < 0.5 {
        return None; // Claim's dark cover leaves ~7% visible
    }
    let greenish = |p: [u8; 3]| {
        let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
        g - r > 40 && g - b > 30 && b >= r - 5 // grass has less blue than red
    };
    if rgb.share(|p| greenish(p) && p[1] > 200) > 0.03 {
        return Some(Daily::Claim);
    }
    if rgb.share(|p| greenish(p) && p[1] > 90 && p[1] < 160) > 0.03 {
        return Some(Daily::Claimed);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DailyDone {
    NoWindow,
    StayedUp,
    Closed(Daily),
}

/// Claim if the window shows a live Claim, then close it.
pub fn daily_by_clicks(halt: Halt) -> DailyDone {
    const SHOW_S: f64 = 10.0;
    let end = mono() + SHOW_S;
    let mut state = daily_state();
    while state.is_none() && mono() < end && !halt() {
        paced(0.5);
        state = daily_state();
    }
    let Some(state) = state else { return DailyDone::NoWindow };
    if state == Daily::Claim {
        press_point("daily_claim", 1.5);
    }
    press_point("daily_close", 0.6);
    let (end, mut gone) = (mono() + SHOW_S, mono());
    while mono() - gone < 3.0 && mono() < end && !halt() {
        if daily_state().is_none() {
            paced(0.3);
        } else {
            press_point("daily_close", 0.6); // a slow claim answer shows the window again
            gone = mono();
        }
    }
    if daily_state().is_none() { DailyDone::Closed(state) } else { DailyDone::StayedUp }
}

/// Daily Rewards left up: claim if Claim is lit, then close it. True if it was up.
pub fn shut_daily() -> bool {
    daily_state().is_some() && matches!(daily_by_clicks(&stopped), DailyDone::Closed(_))
}

// ================================================================ window size
const FIT_SIZES: [(i32, i32); 4] = [(1920, 1080), (1920, 1009), (1366, 768), (1366, 697)];

/// Client size for an odd-sized window: the first FIT_SIZES that fits, else the biggest known one.
fn fit_size(known: &[(i32, i32)], room: (f64, f64), extra: (f64, f64)) -> Option<(i32, i32)> {
    let mut rest: Vec<_> = known.iter().filter(|s| !FIT_SIZES.contains(s)).copied().collect();
    rest.sort_by_key(|s| -(s.0 as i64 * s.1 as i64));
    FIT_SIZES.into_iter().chain(rest).find(|s| s.0 as f64 + extra.0 <= room.0 && s.1 as f64 + extra.1 <= room.1)
}

/// Resize an odd-sized Roblox window to the biggest known size that fits. True if at a known size.
pub fn fit_window(say: Say) -> bool {
    find_roblox_window().map_or(false, |w| win::in_dpi(win::window_context(w.hwnd), || fit(w.hwnd, say)))
}

fn fit(w: Hwnd, say: Say) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let k = win::dpi(w); // sizes below in Roblox's layout pixels
    let known = points::sizes();
    let own = |v: i32| (v as f64 / k).round() as i32;
    let (mut cw, mut ch) = win::client_size(w);
    if known.contains(&(own(cw), own(ch))) {
        return true;
    }
    if cw <= 0 || ch <= 0 {
        return false; // minimised
    }
    let pct = (client(w).1 * 100.0).round() as i32;
    unsafe {
        if GetWindowLongW(win::h(w), GWL_STYLE) & 0x00C00000 == 0 {
            say(&format!(
                "Roblox is fullscreen (or borderless) at {cw}x{ch}, a size the buttons are not made for: press F11 in Roblox \
                 for a normal window and Lacus Makro sizes it to 1080p{}",
                if pct == 100 { String::new() } else { format!(" (display scale {pct}%)") }
            ));
            return false;
        }
        if IsZoomed(win::h(w)) != 0 {
            ShowWindowAsync(win::h(w), SW_RESTORE); // maximised can't be sized
            sleep(0.6);
        }
        (cw, ch) = win::client_size(w);
        let r = win::rect(w);
        let (ew, eh) = (r.right - r.left - cw, r.bottom - r.top - ch);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(win::h(w), MONITOR_DEFAULTTONEAREST), &mut mi);
        let a = mi.rcWork;
        let (rw, rh) = (a.right - a.left, a.bottom - a.top);
        let Some(to) = fit_size(&known, (rw as f64 / k, rh as f64 / k), (ew as f64 / k, eh as f64 / k)) else {
            say(&format!("WARN window_no_fit room={rw}x{rh} size={cw}x{ch} scale_pct={pct} fallback=scaled"));
            return false;
        };
        let (tw, th) = ((to.0 as f64 * k).round() as i32, (to.1 as f64 * k).round() as i32);
        let (ow, oh) = (tw + ew, th + eh);
        SetWindowPos(win::h(w), std::ptr::null_mut(), a.left + (rw - ow) / 2, a.top + (rh - oh) / 2, ow, oh,
                     SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        for _ in 0..20 {
            sleep(0.1);
            if win::client_size(w) == (tw, th) {
                say(&format!("window_resized from={cw}x{ch} to={tw}x{th} scale_pct={pct}"));
                return true;
            }
        }
        say(&format!("ERROR window_resize_failed from={cw}x{ch} to={tw}x{th} wait_s=2"));
    }
    false
}

// ================================================================ camera and chat
/// Is Collection up? Looks for the thin bright lines around its list buttons. None if its box is unknown.
pub fn collection_open() -> Option<bool> {
    let (l, t, r, b) = points::get("collectionLeftScroll")?;
    let (w, h) = (r - l, b - t);
    let v = grab((l + w / 20, t + h * 2 / 5, r - w / 20, b)).plane(|p| min3(p) as f32);
    let n = (2..v.h.saturating_sub(2))
        .filter(|&y| {
            let lit = (0..v.w).filter(|&x| v.at(x, y) >= v.at(x, y - 2) + 30.0 && v.at(x, y) >= v.at(x, y + 2) + 30.0).count();
            lit as f64 >= 0.8 * v.w as f64
        })
        .count();
    Some(n >= 3)
}

type Once = Box<dyn FnOnce() + Send>;
/// Once after the next camera squaring (daily rewards).
pub static AFTER_ALIGN: Mutex<Option<Once>> = Mutex::new(None);
pub static ALIGN_FAILS: AtomicU32 = AtomicU32::new(0);

fn seen_within(look: impl Fn() -> Option<bool>, s: f64) -> bool {
    let end = mono() + s * LIMIT.get();
    while look() == Some(false) {
        if mono() >= end {
            return false;
        }
        sleep(0.1);
    }
    true
}

/// Open and close Collection to square the camera. False if it never opened or shut.
pub fn align_camera(stop: Halt) -> bool {
    if stop() || take_foreground(5).is_none() {
        return false;
    }
    let mut open = false;
    for go in 1..=3 {
        // slow: a fast glide may only hover. A slow PC draws it late: clicking again would shut it.
        if press_point_for("collection", 1.0, 0.6) && seen_within(collection_open, 2.0) {
            open = true;
            break;
        }
        if stop() {
            return false;
        }
        note!("game", "WARN collection_open_failed attempt={go}/3");
        let (x, y) = input::cursor();
        glide(x + 60, y + 120); // off it to hover fresh
    }
    if !open {
        ALIGN_FAILS.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    press_point("exit_collection", 0.5);
    for go in 0..3 {
        if stop() || collection_open() != Some(true) {
            break;
        }
        // below 1440p chat covers Exit; hide it (last go shows it again)
        note!("game", "WARN collection_still_open attempt={}/3 chat={}", go + 1, go > 0);
        if !hide_chat() && go > 0 {
            press_chat(); // chat not seen: press its button anyway
        }
        press_point("exit_collection", 0.5);
    }
    if !stop() && collection_open() == Some(true) {
        note!("game", "ERROR collection_close_failed tries=3");
        ALIGN_FAILS.fetch_add(1, Ordering::Relaxed); // else it retries for ever
        return false;
    }
    ALIGN_FAILS.store(0, Ordering::Relaxed);
    if !stop() {
        let go = AFTER_ALIGN.lock().take();
        if let Some(go) = go {
            go();
        }
    }
    !stop()
}

/// Hold right click and drag down so the camera looks down from above.
pub fn tilt_up(stop: Halt) -> bool {
    let Some(w) = take_foreground(5) else { return false };
    if stop() {
        return false;
    }
    let (x0, y0, cw, ch) = client_rect(&w);
    move_to(x0 + cw / 2, y0 + ch / 2, 0.2);
    input::button(true, true);
    paced(0.2);
    for _ in 0..20 {
        input::nudge(0, 10); // camera stops at straight down
        sleep(0.03);
    }
    paced(0.2);
    input::button(true, false);
    paced(0.3);
    !stop()
}

const CHAT_BUTTON: (f64, f64) = (138.0, 34.0); // from client top left at 100% display scale

fn chat_spot() -> Option<(i32, i32, f64)> {
    let w = find_roblox_window()?;
    let (x, y, ..) = client_rect(&w);
    let s = window_scale(&w);
    Some(((x as f64 + CHAT_BUTTON.0 * s) as i32, (y as f64 + CHAT_BUTTON.1 * s) as i32, s))
}

/// Roblox's chat window is up: its top bar button is drawn lit (~0.5 bright), an outline when shut (~0.13).
fn chat_open() -> bool {
    chat_spot().map_or(false, |(x, y, s)| {
        let r = ((12.0 * s) as i32).max(4);
        grab((x - r, y - r, x + r, y + r)).share(|p| min3(p) > 200) >= 0.3
    })
}

/// Shut the chat window if it is up. True if it was.
pub fn hide_chat() -> bool {
    if chat_open() {
        note!("game", "chat_open action=close");
        press_chat();
        return true;
    }
    false
}

pub fn press_chat() {
    if let Some((x, y, _)) = chat_spot() {
        click(x, y, false);
        paced(0.3);
    }
}

// ================================================================ the Inventory
/// Window sizes at which the Inventory has been recognised: only there do misses count.
static SEES: Mutex<Option<BTreeSet<String>>> = Mutex::new(None);

fn size_key() -> String {
    window_size().map_or(String::new(), |(w, h)| format!("{w}x{h}"))
}
pub fn sees_windows() -> bool {
    let k = size_key();
    SEES.lock().get_or_insert_with(|| cfg::list("sees_windows").into_iter().collect()).contains(&k)
}
fn window_seen() -> bool {
    if !inventory_open() {
        return false;
    }
    let k = size_key();
    if !k.is_empty() && !sees_windows() {
        let mut s = SEES.lock();
        let set = s.get_or_insert_with(BTreeSet::new);
        set.insert(k);
        let _ = cfg::set("sees_windows", json!(set));
    }
    true
}

/// False only when the Inventory is known to be off screen (a cutscene or another window shut it).
pub fn inventory_shown() -> bool {
    !sees_windows() || inventory_open()
}

/// Click a side button until its window shows; one click is trusted where windows aren't recognised.
pub fn open_by_click(name: &str, halted: Halt) -> bool {
    if SIDE_OPEN.lock().as_deref() == Some(name) && inventory_open() {
        return true;
    }
    close_inventory(false);
    for _ in 0..4 {
        // cutscenes eat clicks up to 6 s
        if halted() || !press_point(name, 0.4) {
            break;
        }
        if !window_seen() {
            shut_daily(); // Daily Rewards pops up over it
            paced(1.5);
            if !window_seen() && sees_windows() {
                continue;
            }
        }
        *SIDE_OPEN.lock() = Some(name.into());
        return true;
    }
    rest();
    false
}

/// Bring the Inventory back after a cutscene or window shut it. Its search and pick survive.
pub fn reopened(halt: Halt) -> bool {
    if !inventory_shown() {
        shut_daily();
    }
    let end = mono() + 2.0 * LIMIT.get();
    while !inventory_shown() && mono() < end {
        if halt() {
            return false;
        }
        paced(0.3); // cutscenes give it back
    }
    inventory_shown() || open_by_click("inventory", halt)
}

/// Does the Use amount box read 1? A 1 is one narrow upright stroke; a caret is too thin to count.
fn amount_one() -> bool {
    let Some(rgb) = points::grab("inventoryUseAmount") else { return false };
    let (w, h) = (rgb.w as i32, rgb.h as i32);
    let ink = rgb.crop(w / 10, h / 6, w * 9 / 10, h * 5 / 6).mask(|p| min3(p) > 150);
    let rows = ink.row_any();
    let (Some(a), Some(b)) = (rows.first(), rows.last()) else { return false };
    let tall = (b - a + 1) as f64;
    let strokes: Vec<f64> = runs(&ink.col_any(), 1)
        .iter()
        .map(|(s, e)| (e - s + 1) as f64)
        .filter(|n| *n > (0.12 * tall).max(2.0))
        .collect();
    strokes.len() == 1 && strokes[0] < 0.45 * tall
}

/// Set the Use amount to n (a 1 is checked by sight). False if a 1 doesn't read 1, or the Inventory went away.
pub fn use_one(n: u32) -> R<bool> {
    if !inventory_shown() {
        return Ok(false);
    }
    if n == 1 && amount_one() {
        return Ok(true);
    }
    if !points::click("inventoryUseAmount", 0.1) {
        return Ok(false);
    }
    for k in ["backspace", "delete"] {
        for _ in 0..8 {
            tap_for(k, 0.01, 0.01)?;
        }
    }
    for c in n.to_string().chars() {
        type_char(c, 0.03)?;
    }
    if n > 1 {
        paced(0.1);
        return Ok(inventory_shown());
    }
    Ok(until(&amount_one, 0.1, 2.0) && inventory_shown())
}

/// Wait `first`, then keep looking until check() holds or `most` seconds have gone.
pub fn until(check: &dyn Fn() -> bool, first: f64, most: f64) -> bool {
    paced(first);
    let end = mono() + (most - first) * LIMIT.get();
    while !check() {
        if mono() >= end {
            return false;
        }
        paced(0.3);
    }
    true
}

struct Grid {
    spots: [(f64, f64); 3],
    pitch: f64,
    rgb: Rgb,
}

/// The first three result slots on a fresh look; None if their spots are unknown.
fn grid() -> Option<Grid> {
    let (a, b) = (point_at("slot1")?, point_at("slot2")?);
    let (left, top, ..) = window_rect();
    let s = |x: i32, y: i32| ((x - left) as f64, (y - top) as f64);
    Some(Grid {
        spots: [s(a.0, a.1), s(b.0, b.1), s(2 * b.0 - a.0, 2 * b.1 - a.1)],
        pitch: ((b.0 - a.0) as f64).hypot((b.1 - a.1) as f64),
        rgb: grab_window(),
    })
}

/// What a slot shows: its 'xN' count and name colour (change when one is used).
pub type Look = (Vec<u8>, String);

/// None if off screen or slots unknown.
pub fn slot_look(slot: usize) -> Option<Look> {
    let g = grid()?;
    if sees_windows() && !inventory_in(&g.rgb) {
        return None;
    }
    let h = (g.pitch / 2.0) as i32;
    let (cx, cy) = (g.spots[slot].0 as i32, g.spots[slot].1 as i32);
    let c = g.rgb.crop((cx - h).max(0), (cy - h).max(0), cx + h, cy + h);
    let levels = c.pixels().map(|p| { let v = min3(p); (v > 130) as u8 + (v > 170) as u8 + (v > 215) as u8 }).collect();
    Some((levels, name_colour(g.spots[slot], &g.rgb, g.pitch)))
}

/// look() once it has held for 1.5 s, so a late frame can't fake a use; None if the Inventory went away.
fn steady(look: &dyn Fn() -> Option<Look>) -> Option<Look> {
    const S: f64 = 1.5;
    let end = mono() + 3.0 * S * LIMIT.get();
    let (mut last, mut since) = (look(), mono());
    while last.is_some() && mono() - since < S * LIMIT.get() && mono() < end {
        paced(0.3);
        let n = look();
        if n != last {
            last = n;
            since = mono();
        }
    }
    last
}

#[derive(PartialEq, Clone, Copy)]
enum Taken {
    Used,
    Gone,
    Same,
}

fn use_taken(look: &dyn Fn() -> Option<Look>, before: &Look) -> Taken {
    let end = mono() + 5.0 * LIMIT.get();
    loop {
        match look() {
            None => return Taken::Gone,
            Some(n) if n != *before => return Taken::Used,
            _ if mono() >= end => return Taken::Same,
            _ => paced(0.3),
        }
    }
}

/// The Inventory went away after Use: open it again and see if the slot changed. None if it can't be seen.
fn looks_used(look: &dyn Fn() -> Option<Look>, before: &Look, halt: Halt) -> Option<bool> {
    if !reopened(halt) {
        return None;
    }
    paced(1.0); // reply still coming
    let a = look()?;
    paced(0.3);
    let b = look()?;
    if a == b { Some(a != *before) } else { None }
}

/// Is Use live (an item picked)? Unpicked, its word is dimmed but its white corner marks stay bright.
pub fn use_lit() -> bool {
    points::grab("inventoryUseButton").map_or(false, |r| {
        let (w, h) = (r.w as i32, r.h as i32);
        r.crop(w / 5, h / 5, w * 4 / 5, h * 4 / 5).count(|p| min3(p) > 215) > 4
    })
}

fn use_lit_after(want: bool, wait: f64) -> bool {
    let end = mono() + wait * LIMIT.get();
    while use_lit() != want && mono() < end {
        paced(0.25);
    }
    use_lit() == want
}

/// Pick a slot so Use is live, never leaving an older pick for Use to spend.
fn picked(pick: &dyn Fn(f64) -> bool, say: Say, settle: f64) -> bool {
    let mut old = use_lit(); // old pick (lost Items click): Use would spend it
    if old {
        for _ in 0..2 {
            press_point("items", 0.3);
            if use_lit_after(false, 2.0) {
                old = false;
                break;
            }
        }
    }
    if old {
        say("WARN use_skipped reason=\"old pick still up\"");
        return false;
    }
    for _ in 0..3 {
        if !pick(settle) {
            return false;
        }
        if use_lit_after(true, 3.0) {
            return true;
        }
    }
    say("WARN use_skipped reason=\"slot not picked\" tries=3");
    false
}

/// These need Use twice so it lands.
const DOUBLE_USE: [&str; 4] = [SC, BR, "biome selector", "merchant teleporter"];
static SEARCHED: Mutex<Option<String>> = Mutex::new(None);

pub fn searched() -> Option<String> {
    SEARCHED.lock().clone()
}
fn slot_name(slot: usize) -> &'static str {
    if slot == 0 { "slot1" } else { "slot2" }
}

/// Pick search result `slot`, set the amount to 1, press Use. No waiting to see it taken.
pub fn press_use(slot: usize, settle: f64, halt: Halt) -> R<bool> {
    if halt() || !press_point(slot_name(slot), settle) {
        return Ok(false);
    }
    use_one(1)?;
    let double = searched().map_or(false, |s| DOUBLE_USE.contains(&s.as_str()));
    if halt() || !press_point("use", if double { 0.08 } else { 0.4 }) {
        return Ok(false);
    }
    if double {
        press_point_for("use", 0.4, 0.0);
    }
    Ok(!halt())
}

/// Pick search result `slot`, set the amount to n, press Use. True only once the slot changes.
pub fn use_slot(slot: usize, say: Say, settle: f64, halt: Halt, ours: bool, n: u32) -> R<bool> {
    use_picked(&|s| press_point(slot_name(slot), s), &|| slot_look(slot), say, settle, halt, ours, n)
}

/// Pick a slot, set the amount to n, press Use; true once look() changes. ours: reuse our last pick.
/// An amount Use can't take (more than owned, or more than one Use takes): false at once.
pub fn use_picked(
    pick: &dyn Fn(f64) -> bool, look: &dyn Fn() -> Option<Look>, say: Say, settle: f64, halt: Halt, ours: bool, n: u32,
) -> R<bool> {
    const TRIES: u32 = 4; // counts presses a cutscene ate
    for go in 0..TRIES {
        let at = format!("attempt={}/{TRIES}", go + 1);
        if halt() || !reopened(halt) {
            return Ok(false);
        }
        let lit = use_lit() || (ours && use_lit_after(true, 3.0));
        if ours && !lit {
            if inventory_shown() {
                say(&format!("WARN use_stopped reason=\"nothing picked, none left?\" {at}"));
                return Ok(false);
            }
            continue;
        }
        // later, a lit Use is ours
        if ((go == 0 && !ours) || !lit) && !picked(pick, say, settle) {
            if inventory_shown() {
                return Ok(false);
            }
            continue;
        }
        if !use_one(n)? {
            continue;
        }
        let Some(before) = steady(look) else { continue };
        if !use_lit() {
            continue;
        }
        if halt() || !press_point("use", 0.4) {
            return Ok(false); // looked again right before Use
        }
        let mut taken = use_taken(look, &before);
        if taken == Taken::Gone {
            let seen = looks_used(look, &before, halt).or_else(|| looks_used(look, &before, halt)); // cutscene, then closing window
            taken = match seen {
                Some(true) => Taken::Used,
                Some(false) => {
                    say(&format!("WARN use_retry reason=\"Inventory shut before Use took\" {at}"));
                    continue;
                }
                None => Taken::Gone,
            };
        }
        match taken {
            Taken::Used => return Ok(true),
            Taken::Gone => {
                say(&format!("ERROR use_failed reason=\"Inventory shut after Use, would not reopen\" {at}"));
                return Ok(false);
            }
            Taken::Same if n > 1 => {
                say(&format!("WARN use_refused amount={n}"));
                return Ok(false);
            }
            Taken::Same => say(&format!("WARN use_retry reason=\"Use did nothing\" {at}")),
        }
    }
    say(&format!("ERROR use_failed tries={TRIES}"));
    Ok(false)
}

const SEARCH_S: f64 = 40.0; // one item's search, all tries

/// Type `term` in the Inventory search and return the slot to use (read the same twice), or None.
pub fn search_item(term: &str, say: Say, halt: Halt) -> R<Option<usize>> {
    const TRIES: u32 = 3;
    *SEARCHED.lock() = None;
    let mut keys = false; // paste first; typed once a paste didn't show in the box
    let mut loose = false; // the exact name found nothing: whole-name reads pick the slot
    let end_all = mono() + SEARCH_S * LIMIT.get();
    let wait = |s: f64| { nap(s, halt); };
    for go in 0..TRIES {
        if halt() {
            return Ok(None);
        }
        if go > 0 && shut_daily() {
            say("WARN left_open_closed what=\"Daily Rewards\""); // it can pop over the Inventory after joining
        }
        if mono() > end_all {
            say(&format!("WARN item_search_timeout term=\"{term}\" s={}", SEARCH_S * LIMIT.get()));
            return Ok(None);
        }
        if !inventory_shown() && !reopened(halt) {
            say(&format!("ERROR item_search_failed term=\"{term}\" reason=\"Inventory gone, would not reopen\""));
            return Ok(None);
        }
        if go > 0 && !press_point("items", 0.3) {
            return Ok(None); // a lost Items click leaves Gears up
        }
        if !press_point("search", 0.08) || !press_point_for("search", 0.2, 0.0) {
            return Ok(None);
        }
        if !inventory_shown() {
            continue;
        }
        let x = exact(term);
        let text = if loose { &x[1..x.len() - 1] } else { &x[..] };
        if keys { input::type_keys(text, true)? } else { input::type_term(text, true)? }
        wait(0.6);
        let end = mono() + 2.0 * LIMIT.get();
        let pick = || if loose { named_pick(term) } else { find_item(term) };
        let mut colours;
        loop {
            let (slot, c) = pick();
            colours = c;
            if halt() {
                return Ok(None);
            }
            if let Some(slot) = slot {
                wait(0.3);
                // the grid may still redraw or show the last search
                if pick().0 == Some(slot) && !other_item(slot, term) {
                    *SEARCHED.lock() = Some(term.into());
                    if loose {
                        say(&format!("item_search_loose term=\"{term}\" slot={}", slot + 1));
                    }
                    return Ok(Some(slot));
                }
            }
            if mono() >= end || colours == ["no Inventory"] {
                break;
            }
            wait(0.4);
        }
        if halt() {
            return Ok(None);
        }
        let seen = search_text(); // no focus or a lost paste leaves the box without it
        let there = landed(seen.as_deref(), term);
        keys |= !there;
        say(&format!(
            "WARN item_search term=\"{term}\" results=[{}]{} box=\"{}\" attempt={}/{TRIES} next={}{}{}",
            colours.join(","), if colours.is_empty() { " slot_spots=false" } else { "" }, seen.as_deref().unwrap_or("?"), go + 1,
            if go < TRIES - 1 { "retry" } else { "give_up" }, if keys { " typed" } else { "" }, if loose { " loose" } else { "" }
        ));
        loose |= there; // the name was in the box and still nothing usable
    }
    Ok(None)
}

/// Screen-read name in search result `slot`; '' if there's no item box there.
fn read_slot_name(slot: usize) -> String {
    let Some(g) = grid() else { return String::new() };
    if !has_box(g.spots[slot], &g.rgb, g.pitch) {
        return String::new();
    }
    let (x, y, p) = (g.spots[slot].0 as i32, g.spots[slot].1 as i32, g.pitch);
    // name only: the xN count sits lower
    ocr::text(&g.rgb.crop((x - (0.45 * p) as i32).max(0), (y - (0.25 * p) as i32).max(0), x + (0.45 * p) as i32, y + (0.2 * p) as i32))
}

/// Does result `slot` clearly read as another item's name? An unread or near name doesn't count.
fn other_item(slot: usize, term: &str) -> bool {
    let s = read_slot_name(slot);
    fold(&s).len() >= 5 && !name_is(&s, term) && !fuzzy_has(&s, term)
}

/// find_item for a loose search: the slot whose whole name reads `term`, and (SC/BR...) whose colour fits.
fn named_pick(term: &str) -> (Option<usize>, Vec<String>) {
    let (slot, colours) = find_item(term);
    let named = [0, 1].into_iter().find(|s| name_is(&read_slot_name(*s), term));
    (if name_looks(term).is_none() || slot == named { named } else { None }, colours)
}

/// What the Inventory search box reads.
fn search_text() -> Option<String> {
    points::grab("inventorySearchContent").map(|r| ocr::text(&r))
}

/// Name colours an item may show. gold = One-time BR, never a BR.
fn name_looks(term: &str) -> Option<&'static [&'static str]> {
    match term {
        SC | BR => Some(&["grey", "white"]),
        "merchant teleporter" | "portable crack" => Some(&["gold"]),
        _ => None,
    }
}

/// Colour of the item name in a slot: 'grey', 'white', 'gold', 'hue N' or 'empty'.
pub fn name_colour(c: (f64, f64), rgb: &Rgb, pitch: f64) -> String {
    let crop = name_crop(c, rgb, pitch);
    let n = crop.w * crop.h;
    if n == 0 {
        return "empty".into();
    }
    let spread = |p: [u8; 3]| max3(p) - min3(p);
    let tinted = |p: [u8; 3]| spread(p) >= 60 && max3(p) >= 110;
    let grey = crop.count(|p| spread(p) <= 20 && (120..=215).contains(&max3(p)));
    let white = crop.count(|p| spread(p) <= 20 && max3(p) > 215);
    let tint = crop.count(tinted);
    let most = grey.max(white).max(tint);
    if (most as f64) < 0.02 * n as f64 {
        return "empty".into();
    }
    if grey == most {
        return "grey".into();
    }
    if white == most {
        return "white".into();
    }
    let mut hues: Vec<f64> = crop.pixels().filter(|p| tinted(*p)).map(|p| hsv(p).0).collect();
    let h = median(&mut hues) as i32 * 2;
    if (30..=60).contains(&h) { "gold".into() } else { format!("hue {h}") } // Teleporter and Crack read 44-46
}

fn name_crop(c: (f64, f64), rgb: &Rgb, pitch: f64) -> Rgb {
    let (x, y) = (c.0 as i32, c.1 as i32);
    let (hx, hy) = (((pitch * 0.36) as i32).max(2), ((pitch * 0.2) as i32).max(2));
    rgb.crop((x - hx).max(0), (y - hy).max(0), x + hx + 1, y + hy + 1)
}

/// Is there an item in the slot? Its 'xN' count is white, bottom right; an empty slot shows the dimmed world.
fn has_count(c: (f64, f64), rgb: &Rgb, pitch: f64) -> bool {
    let (x, y) = (c.0 as i32, c.1 as i32);
    rgb.crop(x.max(0), (y + (0.12 * pitch) as i32).max(0), x + (0.42 * pitch) as i32, y + (0.42 * pitch) as i32)
        .count(|p| min3(p) > 215) >= 4
}

/// Colour of the name in search result `slot` (its brightest tinted ink).
pub fn name_rgb(slot: usize) -> Option<[f64; 3]> {
    let g = grid()?;
    if sees_windows() && !inventory_in(&g.rgb) {
        return None;
    }
    let c: Vec<[u8; 3]> = name_crop(g.spots[slot], &g.rgb, g.pitch).pixels().filter(|p| max3(*p) - min3(*p) >= 40).collect();
    if c.len() < 5 {
        return None;
    }
    let cut = percentile(&mut c.iter().map(|p| max3(*p) as f64).collect::<Vec<_>>(), 80.0);
    let ch = |i: usize| median(&mut c.iter().filter(|p| max3(**p) as f64 >= cut).map(|p| p[i] as f64).collect::<Vec<_>>());
    Some([ch(0), ch(1), ch(2)])
}

/// Which search result is `term`, and what the first three slots read as.
pub fn find_item(term: &str) -> (Option<usize>, Vec<String>) {
    let Some(g) = grid() else { return (None, Vec::new()) };
    if sees_windows() && !inventory_in(&g.rgb) {
        return (None, vec!["no Inventory".into()]); // a cutscene's backdrop can read as a name
    }
    let colour = |i: usize| name_colour(g.spots[i], &g.rgb, g.pitch);
    let Some(looks) = name_looks(term) else {
        // colour unknown: lone result by its 'xN'
        let mut colours: Vec<String> = (0..3).map(colour).collect();
        let filled: Vec<bool> = g.spots.iter().map(|s| has_count(*s, &g.rgb, g.pitch)).collect();
        if filled != [true, false, false] {
            return (None, colours);
        }
        if let Some(l) = cfg::get("item_looks").get(term).and_then(Value::as_str) {
            // its name colour, learned at its first use: nothing else passes
            return (same_look(&colours[0], l).then_some(0), colours);
        }
        // first use: a grid half under another window shows one item too
        let typed = landed(search_text().as_deref(), term);
        if typed && colours[0] != "empty" {
            let mut m = cfg::get("item_looks").as_object().cloned().unwrap_or_default();
            m.insert(term.into(), json!(colours[0]));
            let _ = cfg::set("item_looks", Value::Object(m));
        }
        if !typed {
            colours.push("not searched".into());
        }
        return (typed.then_some(0), colours);
    };
    let boxes: Vec<bool> = g.spots.iter().map(|s| has_box(*s, &g.rgb, g.pitch)).collect();
    let names = [colour(0), colour(1), String::new()];
    let colours = boxes.iter().zip(&names).map(|(b, n)| format!("{} {n}", if *b { "box" } else { "no box" })).collect();
    if !boxes[0] || boxes[2] {
        return (None, colours); // none, or search too broad
    }
    let mut found = [0, 1].into_iter().find(|&i| boxes[i] && looks.contains(&names[i].as_str()));
    if found.is_none() && !boxes[1] && names[0] == "empty" {
        found = Some(0); // lone unread name; wrong colour never passes
    }
    (found, colours)
}

/// Two name colours alike: the same, grey and white (lighting), or hues within 15 degrees.
fn same_look(a: &str, b: &str) -> bool {
    let g = |s: &str| s == "grey" || s == "white";
    if a == b || (g(a) && g(b)) {
        return true;
    }
    match (a.strip_prefix("hue ").and_then(|v| v.parse::<i32>().ok()), b.strip_prefix("hue ").and_then(|v| v.parse::<i32>().ok())) {
        (Some(x), Some(y)) => {
            let d = (x - y).abs() % 360;
            d.min(360 - d) <= 15
        }
        _ => false,
    }
}

/// Is there an item box in this slot? At least three of its four corner marks are bright.
pub fn has_box(c: (f64, f64), rgb: &Rgb, pitch: f64) -> bool {
    let (x, y) = (c.0 as i32, c.1 as i32);
    let (a, b) = ((0.30 * pitch) as i32, (0.47 * pitch) as i32);
    let sq = rgb.crop((x - b).max(0), (y - b).max(0), x + b, y + b);
    if b <= a || (sq.w as i32) < 2 * b || (sq.h as i32) < 2 * b {
        return false;
    }
    let (n, s) = (b - a, 2 * b);
    let lit = |x0: i32, y0: i32| sq.crop(x0, y0, x0 + n, y0 + n).share(|p| max3(p) > 90) >= 0.04;
    [lit(0, 0), lit(s - n, 0), lit(0, s - n), lit(s - n, s - n)].iter().filter(|v| **v).count() >= 3
}

const ITEM_PASS_S: f64 = 90.0; // a whole SC + BR visit, then Inventory shut

/// Use one of each item in `terms` in one Inventory visit; None if the Inventory couldn't be seen.
/// held() names a biome that must not be rerolled: checked before each Use (a BR can roll one).
pub fn item_pass(say: Say, terms: &[&str], held: &dyn Fn() -> Option<String>) -> R<Option<Vec<String>>> {
    if stopped() || held().is_some() {
        return Ok(Some(Vec::new()));
    }
    if !steady_front() {
        say("WARN item_pass_skipped reason=\"Roblox not staying in front\" used=[]");
        return Ok(None);
    }
    paced(SETTLE_S);
    let (mut used, mut unseen) = (Vec::new(), true);
    let limit = ITEM_PASS_S * LIMIT.get();
    let end = mono() + limit;
    let late = move || stopped() || mono() > end;
    if open_by_click("inventory", &stopped) && !stopped() && press_point("items", 0.3) {
        unseen = false;
        for term in terms {
            if late() {
                if !stopped() {
                    say(&format!("WARN item_pass_timeout s={limit} then=close"));
                }
                break;
            }
            // reopens the Inventory if Use shut it
            let slot = if held().is_some() { None } else { search_item(term, say, &late)? };
            if let Some(b) = held() {
                say(&format!("item_held term=\"{term}\" biome=\"{b}\""));
                break;
            }
            let ok = match slot {
                Some(s) if !stopped() => press_use(s, 0.25, &stopped)?,
                _ => false,
            };
            if ok {
                say(&format!("item_used term=\"{term}\" slot={}", slot.unwrap_or(0) + 1));
                used.push(term.to_string());
            } else if !stopped() {
                unseen |= !inventory_shown();
                say(&format!("WARN item_not_used term=\"{term}\""));
            }
        }
    }
    if unseen && used.is_empty() && !stopped() {
        say("WARN item_pass_unseen reason=\"Inventory not on screen\"");
        if !interrupted() {
            finish_pass();
        }
        return Ok(None);
    }
    if !interrupted() {
        finish_pass(); // else left open for merchant or pop
    }
    Ok(Some(used))
}

fn finish_pass() {
    if !stopped() && (window_seen() || !sees_windows()) {
        press_point("inventory", 0.6);
    }
    close_inventory(true);
}
