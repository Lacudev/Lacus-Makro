//! The old account manager of MMacro, called "Legacy" here: it starts alts with saved .ROBLOSECURITY sign-ins. Off by
//! default; the Accounts page needs none of this.
pub mod accounts;
pub mod actions;
pub mod admin;
pub mod fish;
pub mod launch;
pub mod limit;
pub mod sol;
pub mod tools;
pub mod web;
pub mod windows;

use crate::util::{mono, sleep, Flag};
use crate::win::{self, Hwnd};
use std::sync::Arc;

/// Set when the alts' threads should end.
pub type Stop = Arc<Flag>;

pub fn say(m: &str) {
    crate::log::note("multi", m);
}

/// Wait, cut short by `stop`. True if it is set.
pub fn wait(stop: &Flag, s: f64) -> bool {
    let end = mono() + s;
    while !stop.on() {
        let left = end - mono();
        if left <= 0.0 {
            return false;
        }
        sleep(left.min(0.1));
    }
    true
}

/// Run `f` with this window as "the Roblox window" for the calling thread.
pub fn in_window<T>(hwnd: Hwnd, pid: u32, f: impl FnOnce() -> T) -> T {
    let was = crate::game::pin(Some(win::Win { hwnd, pid, ..win::window(hwnd) }));
    let _g = crate::util::Defer(move || {
        crate::game::pin(was.clone());
    });
    f()
}
