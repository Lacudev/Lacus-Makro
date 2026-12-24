// Written for MMacro by Manas; ported to Rust for Lacus Makro.
//! Alt accounts fish too: every window gets a quick look in turn, and the one that bit is reeled.
use super::accounts::{self as ma, Run};
use super::{say, tools};
use crate::fishing::{self, Fisher, Reel, Seen};
use crate::util::{mono, sleep, Af64, Flag};
use crate::win::Win;
use crate::{cfg, game, scope, win};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

const LOOK_S: f64 = 0.05; // one bite look per window per turn
const MIN_H: f64 = 600.0; // smallest Roblox height the screen reads are checked at
const REST_S: f64 = 30.0; // an alt whose step failed waits this long
const AWAY_S: f64 = 2.0; // a window unlooked at longer than this: that time isn't "no bite"
const GATHER_S: f64 = 300.0; // at most this long walking everyone to the spot before all cast
const SWAP_S: f64 = 0.05; // wait after a switch while reels take turns
const SWAP_MAX_S: f64 = 0.12; // slower switches than this: one catch at a time
const BITE_EVERY_S: f64 = 0.1; // bite looks at the other windows while one reels

pub static ON: Flag = Flag::new(false);
/// Alt user ids fishing now: the CPU saver leaves them at full speed.
pub static FISHING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
pub static SAID: Mutex<String> = Mutex::new(String::new());
static COST: Af64 = Af64::new(0.0);
static REELS: AtomicUsize = AtomicUsize::new(0);

/// The window being worked on comes forward (and is drawn) before a key, click or read.
fn front() {
    let Some(w) = game::roblox_window() else { return };
    if win::foreground() == w.hwnd {
        return;
    }
    let t = mono();
    let ok = game::force_foreground(w.hwnd);
    let fps = fishing::FPS.load(Ordering::Relaxed);
    let wait = if REELS.load(Ordering::Relaxed) > 0 {
        SWAP_S
    } else if fps > 0 {
        (2.0 / fps as f64).max(0.1)
    } else {
        0.1
    };
    COST.set(0.8 * COST.get() + 0.2 * if ok { mono() - t + wait } else { 1.0 });
    if ok {
        sleep(wait);
    }
}

/// Called before every key and click. Windows take focus by turns only while alts fish.
pub fn before_input() {
    if ON.on() {
        front();
    }
}

fn covered(spots: &[Option<(i32, i32)>]) -> bool {
    game::roblox_window().map_or(true, |w| spots.iter().flatten().any(|p| game::window_at(p.0, p.1) != w.hwnd))
}

/// Another window over this one's fishing icon or middle: bring this one forward, or its reads see the other.
fn uncover() {
    let Some(w) = game::roblox_window() else { return };
    let (x0, y0, cw, ch) = game::client_rect(&w);
    if covered(&[fishing::fcentre("fishingMinigameIcon"), Some((x0 + cw / 2, y0 + ch / 2))]) {
        front();
    }
}

fn bar_spots() -> Vec<Option<(i32, i32)>> {
    let mut out = vec![fishing::fcentre("fishingMinigameIcon")];
    if let Some(b) = fishing::fbox("fishingMinigameBarOuter") {
        out.extend([Some((b.0 + 2, b.1 + 2)), Some((b.2 - 2, b.3 - 2))]);
    }
    out
}

/// What the fishing and camera code remembers about one window.
#[derive(Default)]
struct Keep {
    seen: Seen,
    fails: u32,
    after: Option<Box<dyn FnOnce() + Send>>,
}

struct Side {
    win: Option<Win>, // None: the main's
    keep: Option<Keep>, // while another window is worked on
    s: Option<Arc<fishing::State>>,
    reel: Option<Reel>,
    look: f64,
    rest: f64,
}
impl Side {
    fn new(win: Option<Win>, s: Option<Arc<fishing::State>>) -> Side {
        Side { win, keep: Some(Keep::default()), s, reel: None, look: 0.0, rest: 0.0 }
    }
}

/// Every window, the main under "". Only the main loop's thread touches it.
struct Table {
    all: BTreeMap<String, Side>,
    cur: String,
}

impl Table {
    /// Work on this window: its spot in the fishing and camera code, its window for reads and input.
    fn switch(&mut self, to: &str) {
        if to == self.cur {
            return;
        }
        let was = Keep {
            seen: *fishing::SEEN.lock(),
            fails: game::ALIGN_FAILS.load(Ordering::Relaxed),
            after: game::AFTER_ALIGN.lock().take(),
        };
        if let Some(a) = self.all.get_mut(&self.cur) {
            a.keep = Some(was);
        }
        if let Some(a) = self.all.get_mut(to) {
            let k = a.keep.take().unwrap_or_default();
            *fishing::SEEN.lock() = k.seen;
            game::ALIGN_FAILS.store(k.fails, Ordering::Relaxed);
            *game::AFTER_ALIGN.lock() = k.after;
            game::pin(a.win.clone());
        }
        self.cur = to.into();
    }

    fn count(&self) -> usize {
        let n = self.all.values().filter(|a| a.reel.is_some()).count();
        REELS.store(n, Ordering::Relaxed);
        n
    }

    /// While one window reels: a turn for every other reel, and a bite look where a line is out.
    /// True while another window still reels.
    fn side(&mut self, halt: &dyn Fn() -> bool, start: bool) -> bool {
        let (back, t) = (self.cur.clone(), mono());
        for uid in self.all.keys().cloned().collect::<Vec<_>>() {
            if uid == back {
                continue;
            }
            let Some(a) = self.all.get_mut(&uid) else { continue };
            let Some(s) = a.s.clone() else { continue };
            if let Some(mut r) = a.reel.take() {
                if t < r.at {
                    a.reel = Some(r);
                    continue;
                }
                self.switch(&uid);
                if covered(&bar_spots()) {
                    front();
                }
                if r.tick(halt) {
                    if let Some(a) = self.all.get_mut(&uid) {
                        a.reel = Some(r);
                    }
                } else {
                    *s.side.lock() = Some(r.result);
                }
            } else if start && COST.get() <= SWAP_MAX_S && s.at_spot.on() && s.line_out.on() && s.side.lock().is_none()
                && !s.pause.on() && t >= a.look && t >= a.rest && (uid.is_empty() || FISHING.lock().contains(&uid))
            {
                a.look = t + BITE_EVERY_S;
                self.switch(&uid);
                if !covered(&bar_spots()) && fishing::bite_look(s.idle.load(Ordering::Relaxed)) {
                    if let Some(a) = self.all.get_mut(&uid) {
                        a.reel = Some(Reel::new(false));
                    }
                }
            }
        }
        self.switch(&back);
        if self.count() > 0 && covered(&bar_spots()) {
            front(); // another window's click came over this one's bar
        }
        REELS.load(Ordering::Relaxed) > 0
    }
}

fn why_not(name: &str, hwnd: Option<win::Hwnd>, inside: bool) -> Option<String> {
    let Some(h) = hwnd else { return Some("no window".into()) };
    if !inside || scope::in_menu(name) {
        return Some("not in a server".into());
    }
    if win::minimised(h) {
        return Some("minimised".into());
    }
    let w = win::window(h);
    let (_, _, cw, ch) = game::client_rect(&w);
    let s = game::window_scale(&w);
    (ch as f64 / s < MIN_H).then(|| {
        format!("window too small ({:.0}x{:.0}, needs {MIN_H:.0} tall)", cw as f64 / s, ch as f64 / s)
    })
}

struct Alt {
    key: (u32, u64),
    name: String,
    f: Option<Fisher>,
    seen: Option<f64>,
}
struct Ready {
    uid: String,
    name: String,
    run: Run,
    hwnd: win::Hwnd,
}

/// Makes the Fisher of an alt (name, user id).
pub type Make = Box<dyn Fn(&str, &str) -> Fisher + Send>;

/// One Fisher per alt window, each with its own spot in the fishing and camera code.
pub struct Pool {
    table: Arc<Mutex<Table>>,
    alts: BTreeMap<String, Alt>,
    make: Make,
    /// This account must not rejoin now (its biome would be lost).
    held: Box<dyn Fn(&str) -> bool + Send>,
    main: Arc<fishing::State>,
    main_seen: Option<f64>,
    gather: f64, // walk everyone to the spot first; 0 once fishing
}

impl Pool {
    pub fn new(make: Make, main: &Fisher, held: Box<dyn Fn(&str) -> bool + Send>) -> Pool {
        let mut all = BTreeMap::new();
        all.insert(String::new(), Side { keep: None, ..Side::new(None, Some(main.s.clone())) });
        let table = Arc::new(Mutex::new(Table { all, cur: String::new() }));
        let t = table.clone();
        *fishing::SIDE.lock() = Some(Arc::new(move |halt, start| t.lock().side(halt, start)));
        REELS.store(0, Ordering::Relaxed);
        main.s.wait_cast.set(true);
        ON.set(true);
        Pool { table, alts: BTreeMap::new(), make, held, main: main.s.clone(), main_seen: None, gather: mono() + GATHER_S }
    }

    /// Every account at the spot (or GATHER_S gone): all of them cast. Words for the page while walking.
    fn gathered(&mut self, ready: &[Ready], coming: usize) -> String {
        if self.gather == 0.0 {
            return String::new();
        }
        let t = mono();
        let st = |r: &Ready| self.alts.get(&r.uid).and_then(|a| a.f.as_ref()).map(|f| f.s.clone());
        let there = ready.iter().filter(|r| st(r).map_or(false, |s| s.at_spot.on())).count();
        let table = self.table.lock();
        let resting = |r: &&Ready| table.all.get(&r.uid).map_or(false, |a| t < a.rest); // doesn't hold all up
        let stuck = ready.iter().filter(|r| !st(r).map_or(false, |s| s.at_spot.on())).filter(resting).count();
        drop(table);
        let main = self.main.at_spot.on() as usize;
        let of = ready.len() + 1;
        if main == 1 && coming == 0 && there + stuck == ready.len() || t > self.gather {
            self.gather = 0.0;
            for s in self.alts.values().filter_map(|a| a.f.as_ref()).map(|f| &f.s).chain([&self.main]) {
                s.wait_cast.set(false);
                if s.at_spot.on() && !s.line_out.on() {
                    s.recast.set(true);
                }
            }
            say(&format!("alts_gathered at_spot={} of={of} then=fish_all", there + main));
            return String::new();
        }
        let more = if coming > 0 { format!(", {coming} alts still joining") } else { String::new() };
        format!("Walking everyone to the spot, {} of {of} there{more}; ", there + main)
    }

    /// Before the main's own step.
    pub fn main_step(&mut self) {
        credit(&self.main, self.main_seen);
        {
            let mut t = self.table.lock();
            if let Some(a) = t.all.get_mut("") {
                a.reel = None; // left over from a stop
            }
            t.count();
        }
        uncover();
    }

    fn ready(&self) -> (Vec<Ready>, Vec<String>, usize) {
        let servers = scope::servers();
        let (mut out, mut words, mut coming) = (vec![], vec![], 0);
        for (uid, run) in ma::runs() {
            let name = ma::name_of(&uid);
            let hwnd = if ma::same(&run) { tools::windows_of(run.pid).first().copied() } else { None };
            match why_not(&name, hwnd, servers.iter().any(|s| s.accounts.contains(&name))) {
                Some(why) => {
                    coming += matches!(why.as_str(), "no window" | "not in a server") as usize;
                    words.push(format!("{name}: {why}"));
                }
                None => out.push(Ready { uid, name, run, hwnd: hwnd.unwrap_or(0) }),
            }
        }
        (out, words, coming)
    }

    /// One look at each alt that can fish, acting on any that needs it; one walk to the spot per turn.
    pub fn turn(&mut self, busy: &dyn Fn() -> bool, catching: &dyn Fn() -> bool) {
        self.main_seen = Some(mono());
        let (ready, mut words, coming) = self.ready();
        *FISHING.lock() = ready.iter().map(|r| r.uid.clone()).collect();
        let live = ma::RUN.lock().keys().cloned().collect::<HashSet<_>>();
        self.alts.retain(|u, _| live.contains(u));
        self.table.lock().all.retain(|u, _| u.is_empty() || live.contains(u));
        let mut walked = false;
        for r in &ready {
            let key = (r.run.pid, r.run.at.to_bits());
            let w = Win { hwnd: r.hwnd, pid: r.run.pid, ..win::window(r.hwnd) };
            if self.alts.get(&r.uid).map_or(true, |a| a.key != key) {
                // a new client: a new start at the spawn
                self.alts.insert(r.uid.clone(), Alt { key, name: r.name.clone(), f: None, seen: None });
                self.table.lock().all.insert(r.uid.clone(), Side::new(Some(w.clone()), None));
            }
            let rest = {
                let mut t = self.table.lock();
                t.all.get_mut(&r.uid).map_or(0.0, |s| {
                    s.win = Some(w);
                    s.rest
                })
            };
            let state = |p: &Pool| p.alts.get(&r.uid).and_then(|a| a.f.as_ref()).map(|f| f.s.clone());
            let walks = !state(self).map_or(false, |s| s.at_spot.on());
            if !game::aborted() && !catching() && mono() >= rest && !(walks && walked) && self.step(&r.uid, busy, catching) {
                walked |= walks;
            }
            words.push(format!("{}: {} caught", r.name, state(self).map_or(0, |s| s.caught())));
        }
        let first = self.gathered(&ready, coming);
        *SAID.lock() = first + &words.join("; ");
        if self.gather > 0.0 {
            sleep(0.5); // nobody is fishing yet: no need to spin
        }
    }

    fn rest(&self, uid: &str) {
        if let Some(a) = self.table.lock().all.get_mut(uid) {
            a.rest = mono() + REST_S;
        }
    }

    /// One step of this alt in its own window. True if it was stepped.
    fn step(&mut self, uid: &str, busy: &dyn Fn() -> bool, catching: &dyn Fn() -> bool) -> bool {
        let back = {
            let mut t = self.table.lock();
            if let Some(a) = t.all.get_mut(uid) {
                a.reel = None;
            }
            t.count();
            let back = t.cur.clone();
            t.switch(uid);
            back
        };
        let out = self.step_here(uid, busy, catching);
        self.table.lock().switch(&back);
        out
    }

    fn step_here(&mut self, uid: &str, busy: &dyn Fn() -> bool, catching: &dyn Fn() -> bool) -> bool {
        let Some(a) = self.alts.get_mut(uid) else { return false };
        if a.f.is_none() {
            let f = (self.make)(&a.name, uid);
            f.s.wait_cast.set(self.gather > 0.0);
            if let Some(s) = self.table.lock().all.get_mut(uid) {
                s.s = Some(f.s.clone());
            }
            a.f = Some(f);
        }
        let Some(f) = a.f.as_mut() else { return false };
        let halt: &dyn Fn() -> bool = if f.s.at_spot.on() && f.s.line_out.on() { catching } else { busy };
        if halt() {
            return false; // the main needs the screen: only a catch is finished
        }
        let why = f.s.rejoin.lock().clone();
        if let Some(why) = why {
            if (self.held)(&a.name) {
                return false; // a rejoin would lose the biome: wait it out
            }
            say(&format!("WARN alt_fish_rejoin why=\"{why}\" alt=\"{}\"", a.name));
            *f.s.rejoin.lock() = None;
            ma::kill(uid); // the alt manager starts it again
            return true;
        }
        credit(&f.s, a.seen);
        uncover();
        match f.step(halt, LOOK_S) {
            Ok(ok) => {
                a.seen = Some(mono());
                if !ok && !halt() {
                    self.rest(uid);
                }
            }
            Err(e) => {
                say(&format!("ERROR alt_fishing_failed msg=\"{e}\" alt=\"{}\"", a.name));
                f.s.lost();
                self.rest(uid);
            }
        }
        true
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.table.lock().switch("");
        game::pin(None);
        *fishing::SIDE.lock() = None;
        REELS.store(0, Ordering::Relaxed);
        FISHING.lock().clear();
        ON.set(false);
        self.main.wait_cast.set(false);
    }
}

/// Time away from this window is added to its cast: not a missed bite.
fn credit(s: &fishing::State, seen: Option<f64>) {
    let Some(gone) = seen.map(|t| mono() - t).filter(|g| *g > AWAY_S) else { return };
    if let Some(at) = s.cast_at.lock().as_mut() {
        *at += gone;
    }
}

/// Alts are set to fish and there are some.
pub fn wanted() -> bool {
    cfg::on("multi_on") && cfg::on("multi_fish") && !ma::RUN.lock().is_empty()
}
pub fn vip(uid: &str) -> bool {
    cfg::list("multi_fish_vip").iter().any(|u| u == uid)
}


/// The biome an account's server is in now.
pub fn biome_of(name: &str) -> String {
    scope::server_of(name).map_or(String::new(), |s| s.biome)
}

