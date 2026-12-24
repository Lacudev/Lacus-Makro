//! The account manager: finds the Roblox windows that are open and which account plays in each. No cookies, no
//! sign-ins, no tokens: the user id is in Roblox's own log file, its name comes from Roblox's public user page.
use crate::legacy;
use crate::util::{mono, now};
use crate::win::{self, Hwnd};
use crate::{cfg, game, logs, net};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const MAIN_NAME: &str = "Main account";
const LOOK_S: f64 = 1.0;
const ASK_AGAIN_S: f64 = 300.0; // a name Roblox didn't answer for

/// One open Roblox window.
#[derive(Clone, Default)]
pub struct Window {
    pub pid: u32,
    pub hwnd: Hwnd,
    pub started: f64,
    pub log: Option<PathBuf>,
    /// Roblox user id, "" until the log has it (it shows once the game is joined).
    pub uid: String,
    pub name: String,
    /// The one the macro plays on; the others are only watched.
    pub main: bool,
    /// Started by the Legacy manager.
    pub legacy: bool,
}

#[derive(Default)]
struct State {
    at: f64,
    windows: Vec<Window>,
    logs: HashMap<(u32, u64), PathBuf>,     // (pid, start) -> its log
    looked: HashMap<(u32, u64), f64>,       // when its log was last looked for
    users: HashMap<PathBuf, (u64, String)>, // log -> bytes read, user id
    main: Option<String>,                   // the main's user id, kept while it rejoins
    names: HashMap<String, String>,         // user id -> Roblox name
    asked: HashMap<String, f64>,
    numbers: HashMap<u32, usize>,           // pid -> number for windows without a name yet
    marked: HashMap<(u32, u64), bool>,      // opened by the Legacy manager, also before a restart of this program
}
static S: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

/// Window detection is on (it is unless switched off).
pub fn on() -> bool {
    cfg::on_or("accounts_on", true)
}

fn text_of(key: &str, uid: &str) -> String {
    cfg::load().get(key).and_then(|m| m.get(uid)).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Which process has this file open, asked from Windows' Restart Manager. Exact, however long the window is open.
fn holders(path: &Path) -> Vec<u32> {
    use windows_sys::Win32::System::RestartManager::*;
    let file = win::wide(&path.to_string_lossy());
    let mut key = [0u16; 33];
    let mut s = 0;
    unsafe {
        if RmStartSession(&mut s, 0, key.as_mut_ptr()) != 0 {
            return vec![];
        }
        let names = [file.as_ptr()];
        let mut out = vec![];
        if RmRegisterResources(s, 1, names.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) == 0 {
            let (mut need, mut n, mut why) = (0u32, 8u32, 0u32);
            let mut got: [RM_PROCESS_INFO; 8] = std::mem::zeroed();
            if RmGetList(s, &mut need, &mut n, got.as_mut_ptr(), &mut why) == 0 {
                out = got[..n as usize].iter().map(|p| p.Process.dwProcessId).collect();
            }
        }
        RmEndSession(s);
        out
    }
}

/// This client's own log: the one it holds open, else the one born right after it started.
fn find_log(pid: u32, started: f64, all: &[PathBuf], taken: &HashSet<PathBuf>) -> Option<PathBuf> {
    let free: Vec<PathBuf> = all
        .iter()
        .filter(|p| !taken.contains(*p) && logs::ctime(p) >= started - 2.0 && logs::ctime(p) <= started + 600.0)
        .cloned()
        .collect();
    free.iter().take(12).find(|p| holders(p).contains(&pid)).cloned().or_else(|| logs::born_after(&free, started))
}

impl State {
    /// The account a client log last joined a game as. Reads only what was added since the last call.
    fn user(&mut self, path: &Path) -> String {
        let (pos, uid) = self.users.entry(path.into()).or_default();
        if logs::size(path) > *pos {
            // 300 back: a join line cut by the last read
            if let Ok((data, end)) = logs::read_from(path, pos.saturating_sub(300)) {
                *pos = end;
                let text = String::from_utf8_lossy(&data);
                if let Some(m) = re!(r"game_join_loadtime.*?userid:(\d+)").captures_iter(&text).last() {
                    *uid = m[1].to_string();
                }
            }
        }
        uid.clone()
    }

    fn name(&mut self, w: &Window) -> String {
        let own = text_of("accounts_names", &w.uid);
        if !own.is_empty() {
            return own;
        }
        if let Some(n) = legacy::accounts::name_of_pid(w.pid) {
            return n;
        }
        if !w.uid.is_empty() {
            if let Some(n) = self.names.get(&w.uid) {
                return n.clone();
            }
            let known = text_of("accounts_known", &w.uid);
            if !known.is_empty() {
                self.names.insert(w.uid.clone(), known.clone());
                return known;
            }
            if mono() - self.asked.get(&w.uid).copied().unwrap_or(-1e9) > ASK_AGAIN_S {
                self.asked.insert(w.uid.clone(), mono());
                let uid = w.uid.clone();
                std::thread::spawn(move || ask_name(&uid));
            }
            return w.uid.clone();
        }
        let title = win::title(w.hwnd);
        if !title.trim().is_empty() && !title.trim().eq_ignore_ascii_case("roblox") {
            return title.trim().to_string();
        }
        let next = (1..).find(|n| !self.numbers.values().any(|v| v == n)).unwrap_or(1);
        format!("Window {}", self.numbers.entry(w.pid).or_insert(next))
    }

    fn look(&mut self) {
        self.at = mono();
        let ours = legacy::accounts::pids();
        let mut rows: Vec<Window> = Vec::new();
        for w in game::roblox_windows() {
            if rows.iter().any(|r| r.pid == w.pid) {
                continue;
            }
            let Some(started) = win::proc_started(w.pid) else { continue };
            let marked = *self.marked.entry((w.pid, started.to_bits())).or_insert_with(|| legacy::accounts::marked(w.pid));
            let legacy = marked || ours.contains(&w.pid);
            rows.push(Window { pid: w.pid, hwnd: w.hwnd, started, legacy, ..Default::default() });
        }
        rows.sort_by(|a, b| a.started.total_cmp(&b.started));
        let id = |r: &Window| (r.pid, r.started.to_bits());
        let live: HashSet<(u32, u64)> = rows.iter().map(id).collect();
        self.logs.retain(|k, _| live.contains(k));
        self.looked.retain(|k, _| live.contains(k));
        self.marked.retain(|k, _| live.contains(k));
        self.numbers.retain(|p, _| live.iter().any(|k| k.0 == *p));
        let mut all: Option<Vec<PathBuf>> = None;
        for r in &mut rows {
            let k = id(r);
            if !self.logs.contains_key(&k) && mono() - self.looked.get(&k).copied().unwrap_or(-1e9) > 5.0 {
                self.looked.insert(k, mono());
                let taken: HashSet<PathBuf> = self.logs.values().cloned().collect();
                if let Some(p) = find_log(r.pid, r.started, all.get_or_insert_with(logs::all_logs), &taken) {
                    self.logs.insert(k, p);
                }
            }
            r.log = self.logs.get(&k).cloned();
            r.uid = r.log.clone().map_or(String::new(), |p| self.user(&p));
        }
        self.pick_main(&mut rows);
        let mut used: HashSet<String> = HashSet::new();
        for r in &mut rows {
            let name = self.name(r);
            let mut n = name.clone();
            let mut k = 2;
            while !used.insert(n.clone()) {
                n = format!("{name} ({k})");
                k += 1;
            }
            r.name = n;
        }
        self.windows = rows;
    }

    /// The account picked on the page, else the one that was the main before, else the window open the longest.
    fn pick_main(&mut self, rows: &mut [Window]) {
        let picked = cfg::text("accounts_main");
        let want = if picked.is_empty() { self.main.clone().unwrap_or_default() } else { picked };
        let can: Vec<usize> = (0..rows.len()).filter(|i| !rows[*i].legacy).collect();
        let at = if want.is_empty() {
            can.first().copied()
        } else {
            // the newest: the same account can't play twice. Not there: a window not in a game yet may be it, rejoining
            let named = can.iter().rev().find(|i| rows[**i].uid == want);
            named.or_else(|| can.iter().rev().find(|i| rows[**i].uid.is_empty())).copied()
        };
        if let Some(i) = at {
            rows[i].main = true;
            if !rows[i].uid.is_empty() {
                self.main = Some(rows[i].uid.clone());
            }
        }
    }
}

fn ask_name(uid: &str) {
    let got = net::AGENT.get(&format!("https://users.roblox.com/v1/users/{uid}")).call();
    let name = match got {
        Ok(r) => r.into_json::<Value>().ok().and_then(|v| v["name"].as_str().map(String::from)),
        Err(e) => {
            note!("accounts", "WARN name_unknown user_id={uid} msg=\"{}\"", net::why(&e));
            None
        }
    };
    let Some(name) = name else { return };
    note!("accounts", "account_found name=\"{name}\"");
    S.lock().names.insert(uid.into(), name.clone());
    put("accounts_known", uid, &name);
}

/// Set (or with "" take out) one entry of a {user id: text} setting.
fn put(key: &str, uid: &str, text: &str) {
    let mut m = cfg::load().get(key).and_then(Value::as_object).cloned().unwrap_or_default();
    if text.is_empty() { m.remove(uid) } else { m.insert(uid.into(), text.into()) };
    let _ = cfg::set(key, m.into());
}

/// The open windows, oldest first. Looked up at most once a second.
pub fn windows() -> Vec<Window> {
    if !on() {
        return vec![];
    }
    let mut s = S.lock();
    if mono() - s.at > LOOK_S {
        s.look();
    }
    s.windows.clone()
}

/// The windows the macro doesn't play on. None while the main one isn't known, so nothing is mistaken for an alt.
pub fn others() -> Vec<Window> {
    let all = windows();
    if all.iter().any(|w| w.main) {
        return all.into_iter().filter(|w| !w.main).collect();
    }
    let known = !cfg::text("accounts_main").is_empty() || S.lock().main.is_some();
    all.into_iter().filter(|w| w.legacy || known && !w.uid.is_empty()).collect()
}

/// Clients the main macro must leave alone: other windows, and the ones the Legacy manager started.
pub fn alt_pids() -> HashSet<u32> {
    let mut out = legacy::accounts::pids();
    out.extend(others().into_iter().map(|w| w.pid));
    out
}

/// Their logs, never read as the main's.
pub fn alt_logs() -> HashSet<PathBuf> {
    let mut out = legacy::accounts::logs();
    out.extend(others().into_iter().filter_map(|w| w.log));
    out
}

/// The name of the account the macro plays on.
pub fn main_name() -> String {
    windows().into_iter().find(|w| w.main).map_or(MAIN_NAME.into(), |w| w.name)
}
pub fn main_uid() -> Option<String> {
    windows().into_iter().find(|w| w.main).map(|w| w.uid).filter(|u| !u.is_empty())
}

/// {account: its log} to follow for biomes and merchants, the main's first of all.
pub fn followed() -> BTreeMap<String, PathBuf> {
    let mut out = legacy::accounts::named_logs();
    for w in others() {
        if let (Some(l), false) = (w.log, w.legacy) {
            out.insert(w.name, l);
        }
    }
    if let Some(l) = windows().into_iter().find(|w| w.main).and_then(|w| w.log).or_else(logs::newest_log) {
        out.insert(main_name(), l);
    }
    out
}

/// The server link for a post about these accounts: one's own link, else the main's.
pub fn link_for(who: &[String], main: &str) -> String {
    let own = windows()
        .into_iter()
        .filter(|w| who.contains(&w.name))
        .map(|w| text_of("accounts_links", &w.uid))
        .chain(legacy::accounts::links_of(who))
        .find(|l| !l.is_empty());
    own.unwrap_or_else(|| main.to_string())
}

pub fn set_main(uid: &str) -> Result<(), String> {
    if !uid.is_empty() && !windows().iter().any(|w| w.uid == uid) {
        return Err("that window is gone, or not in a game yet".into());
    }
    cfg::set("accounts_main", uid.into()).map_err(|e| e.to_string())?;
    let mut s = S.lock();
    s.main = None;
    s.at = 0.0;
    Ok(())
}

pub fn rename(uid: &str, name: &str) {
    put("accounts_names", uid, name.trim());
    S.lock().at = 0.0;
}
pub fn set_link(uid: &str, link: &str) {
    put("accounts_links", uid, link);
}

/// For the page: every window with what is known about it.
pub fn live() -> Value {
    let servers = crate::scope::servers();
    let known = |name: &str| servers.iter().find(|s| s.accounts.iter().any(|a| a == name));
    windows()
        .iter()
        .map(|w| {
            let s = known(&w.name);
            let biome = s.map_or("", |s| s.biome.as_str());
            json!({
                "pid": w.pid, "id": w.uid, "name": w.name, "main": w.main, "legacy": w.legacy,
                "found": !w.uid.is_empty(), "log": w.log.is_some(),
                "up": (now() - w.started).max(0.0) as i64,
                "link": !text_of("accounts_links", &w.uid).is_empty(),
                "server": s.map_or(String::new(), |s| crate::util::head(&s.server, 8)),
                "biome": if biome.is_empty() { String::new() } else { crate::biomes::pretty(biome) },
                "colour": if biome.is_empty() { String::new() } else { crate::biomes::page_colour(biome) },
            })
        })
        .collect::<Vec<_>>()
        .into()
}
