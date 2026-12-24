//! What the user sees outside the window: a click-through notice over Roblox that never takes focus, the notices the page
//! shows, and the calibrator that records where you click.
use crate::util::{mono, sleep, Defer, Flag};
use crate::{eden, game, input, points, win};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Good,
    Bad,
    Dim,
    /// The calibrator's "click this now".
    Ask,
}
pub const GOOD: Kind = Kind::Good;
pub const BAD: Kind = Kind::Bad;
pub const DIM: Kind = Kind::Dim;

/// On the page and over Roblox.
pub fn notice(text: &str, kind: Kind, ms: u64) {
    page(text, kind, ms);
    over(text, kind, ms);
}

// ================================================================ on the page
static NOTES: Mutex<VecDeque<Value>> = Mutex::new(VecDeque::new());
static IDS: AtomicU64 = AtomicU64::new(1);

pub fn page(text: &str, kind: Kind, ms: u64) {
    let kind = match kind {
        Kind::Good => "good",
        Kind::Bad => "bad",
        _ => "",
    };
    let mut n = NOTES.lock();
    if n.len() >= 8 {
        n.pop_front();
    }
    n.push_back(json!({"id": IDS.fetch_add(1, Ordering::Relaxed), "text": text, "kind": kind, "ms": ms}));
}
pub fn notes() -> Vec<Value> {
    NOTES.lock().iter().cloned().collect()
}

// ================================================================ over Roblox
struct Shown {
    text: Vec<u16>,
    kind: Kind,
}
static SHOWN: Mutex<Shown> = Mutex::new(Shown { text: vec![], kind: Kind::Dim });
static OVERLAY: AtomicIsize = AtomicIsize::new(0);
static STARTED: Flag = Flag::new(false);
const SHOW: u32 = WM_APP + 1;
const HIDE: u32 = WM_APP + 2;
const PAD: (i32, i32) = (22, 10);
const WRAP: i32 = 720;

/// 0xRRGGBB as Windows wants it.
const fn bgr(c: u32) -> u32 {
    (c & 0xFF) << 16 | c & 0xFF00 | c >> 16
}

pub fn over(text: &str, kind: Kind, ms: u64) {
    {
        let mut s = SHOWN.lock();
        s.text = text.encode_utf16().collect();
        s.kind = kind;
    }
    if !STARTED.swap(true) {
        std::thread::spawn(run);
    }
    let end = mono() + 1.0;
    while OVERLAY.load(Ordering::Relaxed) == 0 && mono() < end {
        sleep(0.01);
    }
    let w = OVERLAY.load(Ordering::Relaxed);
    if w != 0 {
        unsafe { PostMessageW(win::h(w), SHOW, ms as WPARAM, 0) };
    }
}
fn hide() {
    let w = OVERLAY.load(Ordering::Relaxed);
    if w != 0 {
        unsafe { PostMessageW(win::h(w), HIDE, 0, 0) };
    }
}

unsafe fn font() -> HFONT {
    let k = win::metric(1) as f64 / 1080.0;
    CreateFontW(-(16.0 * k.max(0.8)).round() as i32, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0,
        win::wide("Segoe UI").as_ptr())
}

unsafe fn show(w: HWND, ms: usize) {
    let (text, kind) = {
        let s = SHOWN.lock();
        (s.text.clone(), s.kind)
    };
    let dc = GetDC(w);
    let f = font();
    let old = SelectObject(dc, f as _);
    let mut r = RECT { left: 0, top: 0, right: WRAP, bottom: 0 };
    DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_CENTER | DT_NOPREFIX);
    SelectObject(dc, old);
    DeleteObject(f as _);
    ReleaseDC(w, dc);
    let (cw, ch) = (r.right + 2 * PAD.0, r.bottom + 2 * PAD.1);
    let (mut x, mut y, mut wide) = (0, 0, win::metric(0));
    if kind != Kind::Ask {
        if let Some(g) = game::find_roblox_window() {
            (x, y, wide, _) = game::client_rect(&g);
        }
    }
    SetWindowPos(w, HWND_TOPMOST, x + (wide - cw) / 2, y + 40, cw, ch, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(w, std::ptr::null(), 1);
    SetTimer(w, 1, ms.clamp(100, 600_000) as u32, None);
}

unsafe fn paint(w: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(w, &mut ps);
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(w, &mut r);
    let s = SHOWN.lock();
    let (back, ink, edge) = match s.kind {
        Kind::Good => (0x101011, 0x57F287, 0x2A2A2D),
        Kind::Bad => (0x101011, 0xED6A6A, 0x2A2A2D),
        Kind::Dim => (0x101011, 0xE8E8EA, 0x2A2A2D),
        Kind::Ask => (0xF2A7C3, 0x141415, 0xF2A7C3),
    };
    for (c, r) in [(edge, r), (back, RECT { left: 1, top: 1, right: r.right - 1, bottom: r.bottom - 1 })] {
        let b = CreateSolidBrush(bgr(c));
        FillRect(dc, &r, b);
        DeleteObject(b as _);
    }
    let f = font();
    let old = SelectObject(dc, f as _);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, bgr(ink));
    let mut t = RECT { left: PAD.0, top: PAD.1, right: r.right - PAD.0, bottom: r.bottom - PAD.1 };
    DrawTextW(dc, s.text.as_ptr(), s.text.len() as i32, &mut t, DT_WORDBREAK | DT_CENTER | DT_NOPREFIX);
    SelectObject(dc, old);
    DeleteObject(f as _);
    EndPaint(w, &ps);
}

unsafe extern "system" fn proc(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match m {
        SHOW => show(w, a),
        HIDE | WM_TIMER => {
            KillTimer(w, 1);
            ShowWindow(w, SW_HIDE);
        }
        WM_PAINT => paint(w),
        _ => return DefWindowProcW(w, m, a, b),
    }
    0
}

fn run() {
    unsafe {
        let (name, me) = (win::wide("LacusMakroNotice"), GetModuleHandleW(std::ptr::null()));
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: me, lpszClassName: name.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&class);
        // never active, no taskbar button, clicks go through
        let ex = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOPMOST;
        let none = std::ptr::null_mut();
        let w = CreateWindowExW(ex, name.as_ptr(), name.as_ptr(), WS_POPUP, 0, 0, 10, 10, none, none, me, std::ptr::null());
        if w.is_null() {
            return;
        }
        SetLayeredWindowAttributes(w, 0, 240, LWA_ALPHA);
        OVERLAY.store(w as isize, Ordering::Relaxed);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, none, 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

// ================================================================ the calibrator
static ASKING: Mutex<Option<String>> = Mutex::new(None);
const CLICK_WAIT_S: f64 = 60.0;

type Group = (&'static str, Vec<(&'static str, &'static str)>);

/// The buttons to set, in groups. `only`: just Play or just the Eden contract.
fn groups(only: &str) -> Vec<Group> {
    match only {
        "play" => vec![("", game::PLAY_POINT.to_vec())],
        "contract" => vec![("", eden::EDEN_POINTS.to_vec())],
        _ => vec![
            ("Items (Auto SC + BR)", game::POINTS.to_vec()),
            ("Fishing", game::FISH_POINTS.to_vec()),
            ("Merchant collection", game::MERCHANT_POINTS.to_vec()),
            ("Daily rewards", game::DAILY_POINTS.to_vec()),
        ],
    }
}
fn title_of(name: &str) -> Option<&'static str> {
    let all = groups("").into_iter().chain(groups("play")).chain(groups("contract"));
    all.flat_map(|g| g.1).find(|p| p.0 == name).map(|p| p.1)
}

pub fn calibration(only: &str) -> Value {
    let set = game::load_points();
    let row = |(n, t): &(&str, &str)| json!({"name": n, "title": t, "set": set.contains_key(*n), "auto": game::built_in(n).is_some()});
    let g: Vec<Value> = groups(only).iter().map(|g| json!({"title": g.0, "points": g.1.iter().map(row).collect::<Vec<_>>()})).collect();
    json!({"groups": g, "asking": *ASKING.lock()})
}

/// Records the next left click on Roblox as this button's place. The click still reaches Roblox.
pub fn calibrate(name: &str) -> Result<(), String> {
    let title = title_of(name).ok_or("no such button")?;
    if game::find_roblox_window().is_none() {
        return Err("Open Roblox first".into());
    }
    {
        let mut a = ASKING.lock();
        if a.is_some() {
            return Err("Already waiting for a click (Esc cancels)".into());
        }
        *a = Some(name.into());
    }
    let name = name.to_string();
    std::thread::spawn(move || {
        let _done = Defer(|| {
            *ASKING.lock() = None;
            hide();
        });
        game::take_foreground(2);
        over(&format!("Click {title}      (Esc to cancel)"), Kind::Ask, (CLICK_WAIT_S * 1000.0) as u64);
        let (end, mut was) = (mono() + CLICK_WAIT_S, true); // the click on Set may still be down
        while mono() < end && !input::key_held(0x1B) {
            let held = input::key_held(1);
            if held && !was {
                let (x, y) = input::cursor();
                let there = game::find_roblox_window().map_or(false, |w| game::window_at(x, y) == w.hwnd);
                if there {
                    game::save_point(&name, game::to_fraction(x, y));
                    note!("points", "point_saved name=\"{name}\"");
                    return page(&format!("{title} saved"), Kind::Good, 2500);
                }
            }
            was = held;
            sleep(0.005);
        }
    });
    Ok(())
}

/// Moves the pointer to the click spot without clicking.
pub fn show_point(name: &str) -> Result<(), String> {
    title_of(name).ok_or("no such button")?;
    let (x, y) = game::point_at(name).ok_or("Roblox is not open, or this button is not set yet")?;
    input::glide(x, y);
    Ok(())
}
/// Back to finding it by itself.
pub fn reset_point(name: &str) -> Result<(), String> {
    title_of(name).ok_or("no such button")?;
    game::forget_point(name);
    points::forget(Some(game::built_in(name).unwrap_or(name)));
    Ok(())
}

// ================================================================ the window
pub static WINDOW: Mutex<Option<std::process::Child>> = Mutex::new(None);

/// Closes the settings window.
pub fn shut() {
    if let Some(mut c) = WINDOW.lock().take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}
