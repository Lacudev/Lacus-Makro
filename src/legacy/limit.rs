// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Alt clients paused for part of every cycle to save CPU, left free during biomes and merchants, and the Edge WebView2
//! helpers they start closed.
use super::accounts::{self as ma, Run};
use super::{fish, tools, wait, Stop};
use crate::scope::{self, Server};
use crate::util::{mono, now, Defer};
use crate::{cfg, logs, win};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const CYCLE_S: f64 = 0.1; // one pause + run cycle
const MERCHANT_HOLD_S: f64 = 180.0;
pub static STATUS: Mutex<String> = Mutex::new(String::new());
static FROZEN: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
/// (pid, start) whose log has shown the account's name.
static NAMED: LazyLock<Mutex<HashSet<(u32, u64)>>> = LazyLock::new(Default::default);

fn suspend(pid: u32) -> bool {
    win::with_process(pid, 0x0800, |h| unsafe { win::NtSuspendProcess(h) == 0 }).unwrap_or(false)
}
fn resume(pid: u32) -> bool {
    win::with_process(pid, 0x0800, |h| unsafe { win::NtResumeProcess(h) == 0 }).unwrap_or(false)
}

/// Every client left running. Also called when the program ends.
pub fn resume_all() {
    for pid in FROZEN.lock().drain() {
        resume(pid);
    }
}

/// One cycle: every target paused, each let go after its percent of it.
fn cycle(targets: &HashMap<u32, i64>, stop: &Stop) {
    let _g = Defer(resume_all);
    {
        let mut f = FROZEN.lock();
        for pid in targets.keys() {
            if !f.contains(pid) && suspend(*pid) {
                f.insert(*pid);
            }
        }
    }
    let t0 = mono();
    let mut by: Vec<(u32, i64)> = targets.iter().map(|x| (*x.0, *x.1)).collect();
    by.sort_by_key(|x| x.1);
    for (pid, pct) in by {
        wait(stop, t0 + CYCLE_S * pct as f64 / 100.0 - mono());
        if FROZEN.lock().remove(&pid) {
            resume(pid);
        }
    }
    wait(stop, t0 + CYCLE_S - mono());
}

/// A 60 FPS window keeps at least multi_cpu_min_fps.
fn pct(key: &str, default: i64) -> i64 {
    let p = cfg::int(key, default).clamp(0, 95);
    let fps = cfg::int("multi_cpu_min_fps", 10).clamp(0, 60);
    if fps > 0 { p.min(100 - fps * 100 / 60) } else { p }
}

fn has_name(r: &Run, name: &str) -> bool {
    let key = (r.pid, r.at.to_bits());
    if NAMED.lock().contains(&key) {
        return true;
    }
    let Some(Ok((mut data, _))) = r.log.as_ref().map(|p| logs::read_from(p, 0)) else { return false };
    data.truncate(8 << 20);
    data.make_ascii_lowercase();
    let want = name.to_ascii_lowercase().into_bytes();
    let yes = !want.is_empty() && data.windows(want.len()).any(|w| w == want);
    if yes {
        NAMED.lock().insert(key);
    }
    yes
}

fn event(s: &Server) -> bool {
    cfg::on_or("multi_cpu_hold_biome", true) && !matches!(s.biome.as_str(), "" | "NORMAL")
        || cfg::on_or("multi_cpu_hold_merchant", true) && s.merchants.values().any(|t| now() - t < MERCHANT_HOLD_S)
}

/// ({pid: percent paused}, {pid: start} of alts in a server, words for the page).
fn plan() -> (HashMap<u32, i64>, HashMap<u32, f64>, String) {
    let servers = scope::servers();
    let mut exempt: HashSet<String> = cfg::list("multi_cpu_exempt").into_iter().collect();
    exempt.extend(fish::FISHING.lock().iter().cloned()); // a paused alt misses its reel
    let main = tools::main_pid();
    let (mut out, mut inside, mut waiting, mut held) = (HashMap::new(), HashMap::new(), 0, 0);
    let runs: Vec<(String, Run)> = ma::runs().into_iter().filter(|r| Some(r.1.pid) != main && ma::same(&r.1)).collect();
    for (uid, r) in &runs {
        let name = ma::name_of(uid);
        let row = servers.iter().find(|s| s.accounts.contains(&name));
        let menu = row.is_none() || scope::in_menu(&name);
        if !menu {
            inside.insert(r.pid, r.at);
        }
        if exempt.contains(uid) {
            continue;
        }
        if cfg::on_or("multi_cpu_wait_name", true) && !has_name(r, &name) {
            waiting += 1;
        } else if row.map_or(false, event) {
            held += 1;
        } else {
            let p = if menu { pct("multi_cpu_menu_pct", 80) } else { pct("multi_cpu_game_pct", 50) };
            if p > 0 {
                out.insert(r.pid, p);
            }
        }
    }
    let mut words = format!("Limiting {} of {} alts", out.len(), runs.len());
    if waiting > 0 {
        words += &format!(", {waiting} waiting for their name in the log");
    }
    if held > 0 {
        words += &format!(", {held} at full speed for a biome or merchant");
    }
    (out, inside, words)
}

/// WebView2 helpers started under these clients closed. Never this program's or any other app's.
fn close_edge(clients: &HashMap<u32, f64>) -> usize {
    let all = win::processes();
    let parent: HashMap<u32, u32> = all.iter().map(|p| (p.pid, p.parent)).collect();
    let me = std::process::id();
    let mut n = 0;
    for p in all.iter().filter(|p| p.name == "msedgewebview2.exe") {
        let (mut chain, mut at) = (vec![], p.pid);
        while let Some(up) = parent.get(&at).filter(|u| **u != 0 && !chain.contains(*u)) {
            chain.push(*up);
            at = *up;
        }
        let born = win::proc_started(p.pid).unwrap_or(0.0);
        if !chain.contains(&me) && chain.iter().any(|c| clients.get(c).map_or(false, |t| born >= t - 1.0)) && win::kill(p.pid) {
            n += 1;
        }
    }
    n
}

/// Thread body until the run ends. Reads the settings every second, so they change live.
pub fn run(stop: Stop) {
    for (_, r) in ma::runs().iter().filter(|r| ma::same(&r.1)) {
        resume(r.pid); // a client left paused when the program was killed mid-cycle
    }
    let _g = Defer(|| {
        resume_all();
        STATUS.lock().clear();
    });
    let (mut targets, mut next, mut edge, mut closed) = (HashMap::new(), 0.0, 0.0, 0);
    while !stop.on() {
        if mono() >= next {
            next = mono() + 1.0;
            let (on, helpers) = (cfg::on("multi_cpu_on"), cfg::on("multi_cpu_edge"));
            let mut words = "Off".to_string();
            targets.clear();
            if on || helpers {
                let (t, inside, w) = plan();
                if on {
                    targets = t;
                    words = w;
                }
                if helpers && mono() >= edge {
                    edge = mono() + 5.0;
                    closed += close_edge(&inside);
                }
            }
            if closed > 0 {
                words += &format!(", {closed} web helpers closed");
            }
            *STATUS.lock() = words;
        }
        if targets.is_empty() {
            wait(&stop, 0.5);
        } else {
            cycle(&targets, &stop);
        }
    }
}
