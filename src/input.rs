//! Keys, mouse and clipboard. Keys only go out while Roblox is in front.
use crate::game::{click_to_front, focus_roblox, in_front, paced, PACE, STEP_DELAY, LIMIT};
use crate::util::{mono, sleep, uniform, Af64, Defer, R};
use crate::win::{self, wide};
use parking_lot::{Mutex, ReentrantMutex};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, POINT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId};

/// Raised when a key could not be sent because another window is in front.
#[derive(Debug)]
pub struct NotFocused;
impl std::fmt::Display for NotFocused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Roblox is not the window in front; key not sent")
    }
}
impl std::error::Error for NotFocused {}

/// name, virtual key, scan code (0 = ask the layout)
const KEYS: [(&str, u16, u16); 17] = [
    ("w", 0x57, 0x11), ("a", 0x41, 0x1E), ("s", 0x53, 0x1F), ("d", 0x44, 0x20), ("q", 0x51, 0x10), ("e", 0x45, 0x12),
    ("f", 0x46, 0x21), (" ", 0x20, 0x39), ("shift", 0xA0, 0x2A), ("ctrl", 0xA2, 0x1D), ("r", 0x52, 0x13),
    ("enter", 0x0D, 0x1C), ("esc", 0x1B, 0x01), ("\\", 0xDC, 0), ("oem5", 0xDC, 0), ("o", 0x4F, 0x18), ("i", 0x49, 0x17),
];

pub fn known_key(k: &str) -> bool {
    KEYS.iter().any(|x| x.0 == k)
}

/// Keeps the clip key combo whole.
pub static INPUT_LOCK: ReentrantMutex<()> = ReentrantMutex::new(());
static DOWN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

const FRONT_EVERY: f64 = 2.0;
static TOOK_FRONT: Af64 = Af64::new(0.0);

/// Make sure Roblox is in front before a key goes out, pulling it forward if needed.
pub fn wait_for_front(grace: f64) -> R<()> {
    let end = mono() + grace;
    while !in_front() {
        if mono() > end {
            // don't fight the user for focus
            if mono() - TOOK_FRONT.get() > FRONT_EVERY {
                TOOK_FRONT.set(mono());
                let _ = focus_roblox(false);
                if in_front() || click_to_front() {
                    return Ok(());
                }
            }
            return Err(NotFocused.into());
        }
        sleep(0.05);
    }
    Ok(())
}

fn layout() -> HKL {
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut())) }
}

fn send(inp: INPUT) -> bool {
    let _g = INPUT_LOCK.lock();
    unsafe { SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32) != 0 }
}

fn ki(vk: u16, sc: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: sc, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn send_vk(vk: u16, up: bool, sc: u16) -> R<()> {
    if !up {
        crate::legacy::fish::before_input();
        wait_for_front(3.0)?;
    }
    let sc = if sc != 0 { sc } else { unsafe { MapVirtualKeyExW(vk as u32, 0, layout()) as u16 } };
    let mut flags = KEYEVENTF_SCANCODE | if up { KEYEVENTF_KEYUP } else { 0 };
    if matches!(vk, 0x2E | 0x21..=0x28) {
        flags |= KEYEVENTF_EXTENDEDKEY; // Delete and arrows, not the number pad's
    }
    if send(ki(0, sc, flags)) {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().into())
    }
}

/// The Left arrow, held or let go: swings the camera.
pub fn arrow_left(up: bool) -> R<()> {
    send_vk(0x25, up, 0x4B)
}
/// A key by its virtual code, sent to Roblox as a scan code.
pub fn press_vk(vk: u16, up: bool) -> R<()> {
    send_vk(vk, up, 0)
}

fn find_key(key: &str) -> R<(&'static str, u16, u16)> {
    KEYS.iter().find(|k| k.0 == key).copied().ok_or_else(|| anyhow::anyhow!("unknown key {key}"))
}

pub fn down(key: &str) -> R<()> {
    let (n, vk, sc) = find_key(key)?;
    send_vk(vk, false, sc)?;
    DOWN.lock().insert(n);
    Ok(())
}

pub fn up(key: &str) -> R<()> {
    let (n, vk, sc) = find_key(key)?;
    send_vk(vk, true, sc)?;
    DOWN.lock().remove(n);
    Ok(())
}

/// Never sent, lifted if stuck (a stuck Win key opens Start).
const STUCK_VK: [u16; 15] = [0x5B, 0x5C, 0x12, 0xA4, 0xA5, 0x79, 0x09, 0x25, 0x26, 0x27, 0x28, 0xA0, 0xA1, 0xA2, 0xA3];
const MASK_VK: u16 = 0xE8; // a dead key before Win up keeps Start shut

/// Is a key held down by us right now?
pub fn holding() -> bool {
    !DOWN.lock().is_empty()
}

/// A scan-code key press to whatever window is in front (alts, which are checked to be in front first).
pub fn scan_key(vk: u16, up: bool) {
    let sc = unsafe { MapVirtualKeyExW(vk as u32, 0, layout()) as u16 };
    let ext = if (0x25..=0x28).contains(&vk) { KEYEVENTF_EXTENDEDKEY } else { 0 };
    send(ki(0, sc, KEYEVENTF_SCANCODE | ext | if up { KEYEVENTF_KEYUP } else { 0 }));
}

/// One character as text, to whatever window is in front.
pub fn text_char(c: char) {
    let mut b = [0u16; 2];
    for u in c.encode_utf16(&mut b) {
        send(ki(0, *u, KEYEVENTF_UNICODE));
        send(ki(0, *u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
}

/// A plain virtual key event, to whatever window is in front.
pub fn raw_key(vk: u16, up: bool) {
    send(ki(vk, 0, if up { KEYEVENTF_KEYUP } else { 0 }));
}

pub fn mask_win() {
    raw_key(MASK_VK, false);
    raw_key(MASK_VK, true);
}

pub fn key_held(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

fn lift_stuck() {
    for vk in STUCK_VK {
        if key_held(vk) {
            if vk == 0x5B || vk == 0x5C {
                note!("game", "WARN win_key_stuck released=true masked=true");
                mask_win();
            }
            raw_key(vk, true);
        }
    }
}

/// All keys up, focusing Roblox first if any are held.
pub fn release_all(focus: bool) {
    if focus && !DOWN.lock().is_empty() {
        let _ = focus_roblox(false);
        sleep(0.15);
    }
    for (_, vk, sc) in KEYS {
        let _ = send_vk(vk, true, sc);
        sleep(0.005);
    }
    DOWN.lock().clear();
    lift_stuck();
}

fn tap_vk(key: &str) -> R<u16> {
    Ok(match key {
        "backspace" => 0x08,
        "delete" => 0x2E,
        "tab" => 0x09,
        "/" => 0xBF,
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => k.as_bytes()[0].to_ascii_uppercase() as u16,
        k => find_key(k)?.1,
    })
}

/// Press and let go of a key. Letters go by key, whatever keyboard layout is on. Sent as a scan code: the game's own
/// "E" prompts never see a key that comes without one. Held two frames or more, a tap inside one frame can be missed.
pub fn tap_for(key: &str, hold: f64, gap: f64) -> R<()> {
    let vk = tap_vk(key)?;
    let sc = KEYS.iter().find(|k| k.0 == key).map_or(0, |k| k.2);
    wait_for_front(3.0)?;
    {
        let _g = INPUT_LOCK.lock();
        send_vk(vk, false, sc)?;
        paced(hold);
        send_vk(vk, true, sc)?;
    }
    paced(gap);
    Ok(())
}

pub fn tap(key: &str) -> R<()> {
    tap_for(key, 0.03, STEP_DELAY)
}

/// E at a prompt in the world, held long enough for a slow PC to notice.
pub fn interact() -> R<()> {
    tap_for("e", 0.12, STEP_DELAY)
}

/// ctrl + key
fn with_ctrl(key: &str) -> R<()> {
    down("ctrl")?;
    let r = tap_for(key, 0.01, 0.01);
    up("ctrl")?;
    r
}

/// Type one character via Roblox's layout, or as a unicode event when no key makes it.
pub fn type_char(ch: char, hold: f64) -> R<()> {
    wait_for_front(3.0)?;
    let mut b = [0u16; 2];
    let units = ch.encode_utf16(&mut b);
    let r = if units.len() == 1 { unsafe { VkKeyScanExW(units[0], layout()) } } else { -1 };
    let (vk, mods) = (r as u16 & 0xFF, (r as u16 >> 8) & 0xFF);
    if r == -1 || mods & !1 != 0 {
        for u in units {
            for f in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
                if !send(ki(0, *u, f)) {
                    return Err(std::io::Error::last_os_error().into());
                }
                paced(hold);
            }
        }
        return Ok(());
    }
    let shift = mods & 1 != 0;
    if shift {
        send_vk(0x10, false, 0x2A)?;
    }
    let _up = Defer(|| {
        if shift {
            let _ = send_vk(0x10, true, 0x2A);
        }
    });
    send_vk(vk, false, 0)?;
    paced(hold);
    send_vk(vk, true, 0)
}

const CLEAR_TAPS: usize = 40; // aura names run to 31 characters
const PASTE_READ_S: f64 = 0.5;
const PASTE_CLEAR: usize = 10; // about 0.25 s

/// Put `term` in the focused box key by key.
pub fn type_keys(term: &str, clear: bool) -> R<()> {
    if clear {
        // leftover text can outlast the taps, and the caret may be mid-text
        with_ctrl("a")?;
        tap_for("backspace", 0.01, 0.01)?;
        for k in ["backspace", "delete"] {
            for _ in 0..CLEAR_TAPS {
                tap_for(k, 0.01, 0.01)?;
            }
        }
    }
    for c in term.chars() {
        type_char(c, 0.03)?;
        paced(STEP_DELAY);
    }
    Ok(())
}

/// Put `term` in the focused box: pasted (the user's clipboard put back), typed if the clipboard can't be had.
pub fn type_term(term: &str, clear: bool) -> R<()> {
    let Some(saved) = clip_try(clip_save) else { return type_keys(term, clear) };
    let text: Vec<u8> = wide(term).iter().flat_map(|u| u.to_le_bytes()).collect();
    if clip_try(move || clip_set(vec![(13, text), (*PRIVATE, vec![0])])).is_none() {
        return type_keys(term, clear);
    }
    let r = (|| {
        if clear {
            with_ctrl("a")?;
            for _ in 0..=PASTE_CLEAR {
                tap_for("backspace", 0.005, 0.005)?; // if Ctrl+A isn't taken
            }
            for _ in 0..PASTE_CLEAR {
                tap_for("delete", 0.005, 0.005)?;
            }
        }
        with_ctrl("v")?;
        crate::game::held(PASTE_READ_S); // a lagging game takes Ctrl+V late, then pastes whatever is there
        Ok(())
    })();
    clip_try(move || clip_set(saved));
    r
}

// ---------------------------------------------------------------- clipboard
/// Keeps our text out of Win+V.
static PRIVATE: LazyLock<u32> = LazyLock::new(|| unsafe {
    windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW(
        wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr(),
    )
});

fn clip_open() -> Option<Defer<fn()>> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
    for _ in 0..10 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return Some(Defer(|| unsafe {
                CloseClipboard();
            }));
        }
        sleep(0.01); // may be held briefly
    }
    None
}

fn clip_save() -> Option<Vec<(u32, Vec<u8>)>> {
    use windows_sys::Win32::System::DataExchange::{EnumClipboardFormats, GetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    let _c = clip_open()?;
    let (mut out, mut f) = (Vec::new(), 0);
    unsafe {
        loop {
            f = EnumClipboardFormats(f);
            if f == 0 {
                return Some(out);
            }
            if matches!(f, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E | 0x300..=0x3FF) {
                continue; // GDI handles
            }
            let h = GetClipboardData(f);
            if h.is_null() {
                continue;
            }
            let p = GlobalLock(h);
            if !p.is_null() {
                out.push((f, std::slice::from_raw_parts(p as *const u8, GlobalSize(h)).to_vec()));
                GlobalUnlock(h);
            }
        }
    }
}

pub fn clip_set(items: Vec<(u32, Vec<u8>)>) -> Option<()> {
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let _c = clip_open()?;
    unsafe {
        EmptyClipboard();
        for (f, data) in items {
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
            if h.is_null() {
                continue;
            }
            let p = GlobalLock(h);
            std::ptr::copy_nonoverlapping(data.as_ptr(), p as *mut u8, data.len());
            GlobalUnlock(h);
            if SetClipboardData(f, h).is_null() {
                GlobalFree(h);
            }
        }
    }
    Some(())
}

/// f() on a side thread; None if it fails or hangs: a busy program that owns the clipboard can block it for minutes.
fn clip_try<T: Send + 'static>(f: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(1)).ok().flatten()
}

// ---------------------------------------------------------------- mouse
const MOVE_ABS: u32 = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
pub static SAID_REFUSED: AtomicBool = AtomicBool::new(false);
static SAID_LOCKED: AtomicBool = AtomicBool::new(false);

/// One mouse event. False if Windows refused it.
fn mouse(flags: u32, data: i32, dx: i32, dy: i32) -> bool {
    let ok = send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    });
    if ok {
        SAID_LOCKED.store(false, Ordering::Relaxed);
        return true;
    }
    let err = unsafe { GetLastError() };
    if win::foreground() == 0 {
        if !SAID_LOCKED.swap(true, Ordering::Relaxed) {
            note!("game", "WARN mouse_refused reason=\"screen locked or asleep\"");
        }
        return false;
    }
    if !SAID_REFUSED.swap(true, Ordering::Relaxed) {
        note!("game", "WARN mouse_refused error={}{}", err, if err == 5 { " roblox_admin=true" } else { "" });
    }
    false
}

/// Relative move (camera drags).
pub fn nudge(dx: i32, dy: i32) -> bool {
    mouse(MOUSEEVENTF_MOVE, 0, dx, dy)
}

pub fn wheel(notch: i32) -> bool {
    mouse(MOUSEEVENTF_WHEEL, notch * 120, 0, 0)
}

fn to_abs(x: i32, y: i32) -> (i32, i32) {
    let (vx, vy, vw, vh) = win::in_dpi(win::REAL, || (win::metric(76), win::metric(77), win::metric(78), win::metric(79)));
    (
        ((x - vx) as f64 * 65535.0 / (vw - 1).max(1) as f64).round() as i32,
        ((y - vy) as f64 * 65535.0 / (vh - 1).max(1) as f64).round() as i32,
    )
}

pub fn cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    win::in_dpi(win::REAL, || unsafe { GetCursorPos(&mut p) });
    (p.x, p.y)
}

pub const MOVE_DELAY_S: f64 = 0.15;
pub const GLIDE_S: f64 = 0.3;

/// Move the pointer, then wait `settle` so Roblox notices.
pub fn move_to(x: i32, y: i32, settle: f64) -> bool {
    let (dx, dy) = to_abs(x, y);
    let ok = mouse(MOVE_ABS, 0, dx, dy);
    sleep(settle);
    ok
}

/// Press or release a mouse button; presses carry the position, releases don't (camera drags).
pub fn button(right: bool, press: bool) -> bool {
    let right = right != (win::metric(23) != 0); // left-handed mouse
    if !press {
        return mouse(if right { MOUSEEVENTF_RIGHTUP } else { MOUSEEVENTF_LEFTUP }, 0, 0, 0);
    }
    crate::legacy::fish::before_input();
    let (x, y) = cursor();
    let (dx, dy) = to_abs(x, y);
    mouse(MOVE_ABS | if right { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_LEFTDOWN }, 0, dx, dy)
}

/// Slightly bowed pointer path to near the target.
fn move_path(start: (i32, i32), end: (i32, i32), most: usize) -> Vec<(f64, f64)> {
    let (sx, sy) = (start.0 as f64, start.1 as f64);
    let (tx, ty) = (end.0 as f64 + uniform(-3.0, 3.0), end.1 as f64 + uniform(-3.0, 3.0));
    let dist = (tx - sx).hypot(ty - sy);
    let steps = most.min((dist / 18.0) as usize).max(most.min(8));
    let bow = uniform(-1.0, 1.0) * dist * 0.06;
    let (nx, ny) = if dist > 0.0 { (-(ty - sy) / dist, (tx - sx) / dist) } else { (0.0, 0.0) };
    let mut out: Vec<(f64, f64)> = (1..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let e = 1.0 - (1.0 - t).powi(4) * (1.0 + 4.0 * t); // fast start, long slow finish
            let k = (std::f64::consts::PI * e).sin() * bow;
            (sx + (tx - sx) * e + nx * k + uniform(-0.6, 0.6), sy + (ty - sy) * e + ny * k + uniform(-0.6, 0.6))
        })
        .collect();
    if let Some(l) = out.last_mut() {
        *l = (tx, ty);
    }
    out
}

pub fn glide_for(x: i32, y: i32, settle: f64, travel: f64) {
    let path = move_path(cursor(), (x, y), 12);
    let step = travel * PACE.get().min(crate::game::MOUSE_PACE.get()) / path.len() as f64;
    let last = path.len() - 1;
    for (i, (px, py)) in path.into_iter().enumerate() {
        move_to(px.round() as i32, py.round() as i32, if i == last { settle } else { step * uniform(0.8, 1.2) });
    }
}

pub fn glide(x: i32, y: i32) {
    glide_for(x, y, MOVE_DELAY_S, GLIDE_S)
}

/// Focus Roblox, glide there, click. Nothing is sent if Roblox won't come forward.
pub fn click_for(x: i32, y: i32, park: bool, settle: f64, travel: f64) -> bool {
    if crate::game::take_foreground(5).is_none() {
        return false;
    }
    glide_for(x, y, settle, travel); // the button needs the hover
    if !button(false, true) {
        return false;
    }
    sleep(0.03 * LIMIT.get());
    button(false, false);
    if park {
        sleep(0.1 * LIMIT.get());
        glide((x as f64 + uniform(-40.0, 40.0)) as i32, (y as f64 + uniform(140.0, 200.0)) as i32);
    }
    true
}

pub fn click(x: i32, y: i32, park: bool) -> bool {
    click_for(x, y, park, MOVE_DELAY_S, GLIDE_S)
}

/// Seconds since the last key or mouse input on this PC.
pub fn user_idle_s() -> f64 {
    let mut li = LASTINPUTINFO { cbSize: 8, dwTime: 0 };
    unsafe {
        if GetLastInputInfo(&mut li) == 0 {
            return 0.0;
        }
        windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime) as f64 / 1000.0
    }
}
