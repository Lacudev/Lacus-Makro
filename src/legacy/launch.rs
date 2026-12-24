// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Close timer, close all Roblox, orphan cleanup, and the news posts about alts.
use super::accounts as ma;
use super::{say, wait, Stop};
use crate::discord::{self, Post, BAD, GOOD};
use crate::util::{mono, now, sleep, Af64};
use crate::{cfg, game, win};
use parking_lot::Mutex;
use std::collections::HashMap;

/// When this run's alts started: the close timer counts from it.
pub static STARTED: Af64 = Af64::new(0.0);
const BURST_S: f64 = 20.0; // lines this close together go in one post
const REPEAT_S: f64 = 600.0; // the same line again only after this

static NEWS: Mutex<Option<(Vec<String>, HashMap<String, f64>)>> = Mutex::new(None);

/// Alt starts, restarts, kicks and limits: one post per BURST_S.
pub fn news(line: &str) {
    let mut g = NEWS.lock();
    let (lines, seen) = g.get_or_insert_with(Default::default);
    if mono() - seen.get(line).copied().unwrap_or(-1e9) < REPEAT_S {
        return;
    }
    seen.insert(line.into(), mono());
    lines.push(line.into());
    if lines.len() > 1 {
        return;
    }
    std::thread::spawn(|| {
        sleep(BURST_S);
        let got = NEWS.lock().as_mut().map(|n| std::mem::take(&mut n.0)).unwrap_or_default();
        let ok = got.iter().all(|m| m.starts_with("Starting "));
        let (title, colour) = if ok { ("Alts started", GOOD) } else { ("Alt accounts", BAD) };
        Post::new(title, got.join("\n"), colour, "Accounts").send();
    });
}

/// Seconds until the alts close, or None when off or not running.
pub fn close_in() -> Option<f64> {
    let h = cfg::num("multi_close_h", 0.0);
    (h > 0.0 && STARTED.get() > 0.0).then(|| STARTED.get() + h * 3600.0 - now())
}

fn post(title: &str, text: String) {
    Post::new(title, text, BAD, "Accounts").ping(discord::mention(&cfg::text("multi_close_ping"))).send();
}

/// Thread body: closes every alt after multi_close_h hours and pauses them, with a warning before.
pub fn closer(stop: Stop) {
    let mut warned = false;
    while !wait(&stop, 10.0) {
        let Some(left) = close_in() else {
            warned = false;
            continue;
        };
        let warn = cfg::num("multi_close_warn_min", 5.0) * 60.0;
        if !warned && left > 0.0 && left <= warn {
            warned = true;
            say(&format!("alts_close_warning in_s={left:.0}"));
            post("Alts close soon", format!("Every alt closes in {:.0} min", (left / 60.0).max(1.0)));
        }
        if left <= 0.0 {
            ma::set_paused(true);
            let n = close_alts();
            let h = cfg::num("multi_close_h", 0.0);
            say(&format!("alts_closed n={n} after_h={h}"));
            post("Alts closed", format!("{n} alts closed after {h} h. Press Resume on the Legacy page to start them again"));
            return;
        }
    }
}

pub fn close_alts() -> usize {
    let all = ma::runs();
    for (uid, _) in &all {
        ma::kill(uid);
    }
    all.len()
}

/// Every Roblox client in this Windows session (only Roblox exes, never this app).
pub fn clients() -> Vec<win::Proc> {
    win::processes()
        .into_iter()
        .filter(|p| game::CLIENT_EXES.contains(&p.name.as_str()) && p.pid != std::process::id() && win::mine(p.pid))
        .collect()
}

/// Main too. Alts pause.
pub fn close_all() -> usize {
    ma::set_paused(true);
    ma::forget_runs();
    clients().iter().filter(|p| win::kill(p.pid)).count()
}

/// Alt clients this macro opened that it no longer tracks (left by a crash or a failed close).
pub fn kill_orphans() -> usize {
    let Some(_g) = ma::LAUNCHING.try_lock() else { return 0 }; // one being launched is not in RUN yet
    let live = ma::pids();
    clients()
        .iter()
        .filter(|p| p.name == game::PLAYER && !live.contains(&p.pid) && ma::marked(p.pid) && win::kill(p.pid))
        .count()
}
