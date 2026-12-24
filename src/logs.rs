//! Roblox's client logs: finding, following and reading them.
use crate::log::local_dir;
use crate::util::{epoch, mono, now, sleep};
use crate::{accounts, win};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const RPC_MARKER: &str = "[BloxstrapRPC]";
pub const LOST: [&str; 5] = [
    "Lost connection with reason", "Client has been disconnected with reason", "Disconnection Notification",
    "ID_CONNECTION_LOST", "leaveUGCGameInternal",
];
pub const JOINED: [&str; 2] = ["Connection accepted from", "Replicator created for player"];
pub const GAME_OUTPUT: &str = "[FLog::Creator";

/// The `data` of a SetRichPresence RPC line.
fn presence(line: &str) -> Option<Value> {
    let at = line.find(RPC_MARKER)?;
    let v: Value = serde_json::Deserializer::from_str(line[at + RPC_MARKER.len()..].trim()).into_iter().next()?.ok()?;
    if v.get("command")?.as_str()? != "SetRichPresence" {
        return None;
    }
    Some(v.get("data").cloned().unwrap_or(Value::Null))
}

pub fn biome_from_line(line: &str) -> Option<String> {
    let d = presence(line)?;
    let n = d.get("largeImage")?.get("hoverText")?.as_str()?.trim().to_string();
    if n.is_empty() { None } else { Some(n) }
}

/// The equipped aura (`Equipped "X"` or bare `Equipped _None_`).
pub fn aura_from_line(line: &str) -> Option<String> {
    let d = presence(line)?;
    let m = re!(r#"^\s*Equipped\s+(?:"(.*)"|(\S+))\s*$"#).captures(d.get("state")?.as_str()?)?;
    m.get(1).or(m.get(2)).map(|g| g.as_str().to_string())
}

/// Epoch seconds from the line's leading timestamp (2026-01-02T03:04:05.678Z).
pub fn time_from_line(line: &str) -> Option<f64> {
    let m = re!(r"^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)\.(\d{1,6})Z").captures(line)?;
    let n = |i: usize| m[i].parse::<u32>().unwrap_or(0);
    let t = crate::util::timegm(n(1) as i64, n(2), n(3), n(4), n(5), n(6));
    Some(t as f64 + format!("0.{}", &m[7]).parse::<f64>().unwrap_or(0.0))
}

pub fn lost_reason(line: &str) -> String {
    let line = line.trim();
    let s = re!(r"(?i)reason\s*:?\s*(.+)$").captures(line).map_or(line.to_string(), |m| m[1].to_string());
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(120)).collect()
}

pub fn has(line: &str, any: &[&str]) -> bool {
    any.iter().any(|k| line.contains(k))
}

fn find(data: &[u8], mark: &[u8]) -> bool {
    data.len() >= mark.len() && data.windows(mark.len()).any(|w| w == mark)
}

/// Everything after byte `from`, and where it ended.
pub fn read_from(path: &Path, from: u64) -> std::io::Result<(Vec<u8>, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(7).open(path)?;
    f.seek(SeekFrom::Start(from))?;
    let mut out = Vec::new();
    f.read_to_end(&mut out)?;
    let end = from + out.len() as u64;
    Ok((out, end))
}

const TRAY_MARK: &[u8] = b"AppState/TrayMode"; // the tray icon's own player log
const GAME_MARK: &[u8] = b"! Joining game"; // tray games keep using it

/// path -> None: a game's log; Some(n): bytes read of a tray-only one
static TRAY: LazyLock<Mutex<HashMap<PathBuf, Option<u64>>>> = LazyLock::new(Default::default);

/// Tray-only log with no game in it yet?
pub fn tray_log(path: &Path) -> bool {
    let seen = TRAY.lock().get(path).copied();
    let from = match seen {
        Some(None) => return false,
        Some(Some(n)) => n,
        None => {
            let mut head = vec![0u8; 8192];
            let n = match File::open(path).and_then(|mut f| f.read(&mut head)) {
                Ok(n) => n,
                Err(_) => return false,
            };
            if !find(&head[..n], TRAY_MARK) {
                if n == 8192 {
                    TRAY.lock().insert(path.into(), None);
                }
                return false; // or too short to tell yet
            }
            0
        }
    };
    match read_from(path, from.saturating_sub(GAME_MARK.len() as u64)) {
        Ok((data, end)) => {
            let game = find(&data, GAME_MARK);
            TRAY.lock().insert(path.into(), if game { None } else { Some(end) });
            !game
        }
        Err(_) => false,
    }
}

/// Log folders, the Microsoft Store Roblox's too.
pub fn log_dirs() -> Vec<PathBuf> {
    let base = local_dir();
    let mut out = vec![base.join("Roblox").join("logs")];
    if let Ok(d) = std::fs::read_dir(base.join("Packages")) {
        for e in d.flatten() {
            if e.file_name().to_string_lossy().to_uppercase().starts_with("ROBLOXCORPORATION.ROBLOX_") {
                out.push(e.path().join("LocalState").join("logs"));
            }
        }
    }
    out
}

pub fn mtime(path: &Path) -> f64 {
    std::fs::metadata(path).and_then(|m| m.modified()).map(epoch).unwrap_or(0.0)
}
pub fn ctime(path: &Path) -> f64 {
    std::fs::metadata(path).and_then(|m| m.created()).map(epoch).unwrap_or(0.0)
}
pub fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Every game client's log, newest first, alts' too. A log stamped ahead of the clock goes last.
pub fn all_logs() -> Vec<PathBuf> {
    let ahead = now() + 60.0;
    let mut found: Vec<(f64, PathBuf)> = Vec::new();
    for d in log_dirs() {
        let Ok(rows) = std::fs::read_dir(d) else { continue };
        for e in rows.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.ends_with(".log") && n.contains("_Player_") && !n.contains("CrashHandler") {
                let t = e.metadata().and_then(|m| m.modified()).map(epoch).unwrap_or(0.0);
                found.push((if t < ahead { t } else { 0.0 }, e.path()));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.into_iter().map(|f| f.1).collect()
}

/// The main game's client logs, newest first.
pub fn player_logs() -> Vec<PathBuf> {
    let all = all_logs();
    let mut skip = accounts::alt_logs();
    skip.extend(elsewhere(&all));
    all.into_iter().filter(|p| !skip.contains(p) && !tray_log(p)).collect()
}

/// The log born nearest after `t0` (a client's start), within two minutes.
pub fn born_after(paths: &[PathBuf], t0: f64) -> Option<PathBuf> {
    paths
        .iter()
        .map(|p| (ctime(p) - t0, p))
        .filter(|n| (0.0..=120.0).contains(&n.0))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|n| n.1.clone())
}

/// Logs of Roblox clients in another Windows session of this user: same folder, not ours.
fn elsewhere(paths: &[PathBuf]) -> HashSet<PathBuf> {
    let mut out = HashSet::new();
    let mut me = None;
    for p in win::processes() {
        if p.name != "robloxplayerbeta.exe" || win::mine(p.pid) {
            continue;
        }
        let me = me.get_or_insert_with(|| win::proc_user(std::process::id()));
        if win::proc_user(p.pid) != *me {
            continue;
        }
        if let Some(f) = win::proc_started(p.pid).and_then(|t| born_after(paths, t)) {
            out.insert(f);
        }
    }
    out
}

pub fn newest_log() -> Option<PathBuf> {
    player_logs().into_iter().next()
}

const STUB_QUIET_S: f64 = 10.0; // quiet this long = dead launch stub
/// path -> None: joined; Some(n): bytes read
static JOINED_LOGS: LazyLock<Mutex<HashMap<PathBuf, Option<u64>>>> = LazyLock::new(Default::default);

/// Has this log joined a game?
pub fn joined_log(path: &Path) -> bool {
    let from = match JOINED_LOGS.lock().get(path) {
        Some(None) => return true,
        Some(Some(n)) => *n,
        None => 0,
    };
    match read_from(path, from.saturating_sub(64)) {
        Ok((data, end)) => {
            let yes = JOINED.iter().any(|k| find(&data, k.as_bytes()));
            JOINED_LOGS.lock().insert(path.into(), if yes { None } else { Some(end) });
            yes
        }
        Err(_) => false,
    }
}

/// Switch to a later-created `latest` (once joined, if `path` is), or once an unjoined `path` has gone quiet.
pub fn moved_on(latest: Option<&Path>, path: Option<&Path>, joined: bool) -> bool {
    let Some(latest) = latest else { return false };
    let Some(path) = path else { return true };
    if latest == path {
        return false;
    }
    if !path.exists() {
        return true;
    }
    let joined = joined || joined_log(path);
    if ctime(latest) > ctime(path) {
        return !joined || joined_log(latest);
    }
    !joined && now() - mtime(path) > STUB_QUIET_S
}

/// Calls `line` with each new line of the newest client log, None on an idle poll. Old content is skipped.
pub fn follow(stop: &dyn Fn() -> bool, poll: f64, line: &mut dyn FnMut(Option<&str>)) {
    let mut path: Option<PathBuf> = None;
    let (mut pos, mut looked, began) = (0u64, 0.0, now());
    let mut tail: Vec<u8> = Vec::new();
    let mut sizes: HashMap<PathBuf, u64> = HashMap::new();
    while !stop() {
        if path.is_none() || mono() - looked > 2.0 {
            looked = mono();
            let logs = player_logs();
            let latest = logs.first();
            if moved_on(latest.map(|p| p.as_path()), path.as_deref(), false) {
                let new = latest.cloned().unwrap_or_default();
                pos = match sizes.get(&new) {
                    Some(n) => (*n).min(size(&new)),          // seen: resume
                    None if ctime(&new) < began => size(&new), // new to us but old: skip what is there
                    None => 0,                                // new: read all (a merchant on join)
                };
                tail.clear();
                path = Some(new);
            }
            sizes = logs.iter().map(|p| (p.clone(), size(p))).collect();
        }
        let mut any = false;
        if let Some(p) = &path {
            if size(p) < pos {
                pos = 0;
                tail.clear();
            }
            if size(p) > pos {
                if let Ok((data, end)) = read_from(p, pos) {
                    pos = end;
                    tail.extend(data);
                    if let Some(at) = tail.iter().rposition(|b| *b == b'\n') {
                        let rest = tail.split_off(at + 1);
                        let whole = std::mem::replace(&mut tail, rest);
                        for l in String::from_utf8_lossy(&whole).lines() {
                            any = true;
                            line(Some(l));
                            if stop() {
                                return;
                            }
                        }
                    }
                }
            }
        }
        if !any {
            line(None);
            sleep(poll);
        }
    }
}

// ---------------------------------------------------------------- the watch over the main client
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Joined,
    Lost,
}

static TOLD_LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Follows the newest client log.
pub struct Watch {
    pub path: Option<PathBuf>,
    pos: u64,
    tail: Vec<u8>,
    pub state: Option<State>,
    pub why: String,
    joined: bool,
    pub aura: Option<String>,
    /// title screen
    pub in_menu: bool,
    pub menu_at: f64,
    fresh: f64,
    grew: bool, // written to while watched: only then can quiet mean frozen
    told_idle: bool,
    pub dropped: Option<String>, // sticky until trouble() asks
}

impl Default for Watch {
    fn default() -> Self {
        Self::new()
    }
}

fn log_age(p: &Path) -> i64 {
    (now() - mtime(p)).round() as i64
}
fn base(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

impl Watch {
    pub fn new() -> Self {
        Watch {
            path: None, pos: 0, tail: Vec::new(), state: None, why: String::new(), joined: false, aura: None, in_menu: false,
            menu_at: 0.0, fresh: mono(), grew: false, told_idle: false, dropped: None,
        }
    }

    pub fn poll(&mut self) -> Option<State> {
        let Some(newest) = newest_log() else { return self.state };
        let mut old = false;
        if moved_on(Some(&newest), self.path.as_deref(), self.joined) {
            if self.path.is_some() {
                self.dropped = Some("the client started again".into());
            }
            old = self.path.is_none(); // first log: old drops are history
            self.path = Some(newest.clone());
            self.pos = 0;
            self.tail.clear();
            self.joined = false;
            self.state = None;
            self.why.clear();
            self.aura = None;
            self.in_menu = false;
            self.fresh = mono();
            self.grew = false;
            self.told_idle = false;
            let mut told = TOLD_LOG.lock();
            if told.as_ref() != Some(&newest) {
                note!("game", "roblox_log file=\"{}\" last_write_s={}", base(&newest), log_age(&newest));
                *told = Some(newest);
            }
        }
        let Some(path) = self.path.clone() else { return self.state };
        let n = size(&path);
        if n < self.pos {
            self.pos = 0;
            self.tail.clear();
        }
        if n > self.pos {
            if let Ok((data, end)) = read_from(&path, self.pos) {
                self.grew |= self.pos > 0;
                self.pos = end;
                self.fresh = mono();
                self.tail.extend(data);
                let at = self.tail.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                let rest = self.tail.split_off(at);
                let whole = std::mem::replace(&mut self.tail, rest);
                for line in String::from_utf8_lossy(&whole).lines() {
                    self.line(line, old);
                }
            }
        }
        self.state
    }

    fn line(&mut self, line: &str, old: bool) {
        if line.contains(RPC_MARKER) {
            if let Some(a) = aura_from_line(line) {
                self.in_menu = false; // _None_ = nothing equipped
                self.aura = Some(a);
            } else if line.contains("In Main Menu") {
                self.in_menu = true;
                self.menu_at = time_from_line(line).unwrap_or_else(now);
            }
        }
        if line.contains(GAME_OUTPUT) {
            return; // the game's own lines
        }
        if has(line, &LOST) {
            if self.state != Some(State::Lost) {
                self.state = Some(State::Lost);
                self.why = lost_reason(line);
            }
            if !old {
                self.dropped = Some(self.why.clone());
            }
        } else if has(line, &JOINED) {
            self.state = Some(State::Joined);
            self.why.clear();
            self.joined = true;
        }
    }

    pub fn quiet_for(&self) -> f64 {
        mono() - self.fresh
    }

    /// Forget what was read so far, keeping the place in the log.
    pub fn forget(&mut self) {
        self.state = None;
        self.why.clear();
        self.aura = None;
        self.in_menu = false;
    }

    /// Why the client needs rejoining, or None.
    pub fn trouble(&mut self, quiet_s: f64) -> Option<String> {
        use crate::game;
        if game::roblox_gone() {
            return Some("Roblox is not running".into());
        }
        if game::roblox_hung() {
            return Some(format!("{}: Roblox not responding for {} s", game::FROZEN, game::HUNG_S));
        }
        if self.poll() == Some(State::Lost) {
            self.dropped = None;
            return Some(format!("disconnected ({})", self.why));
        }
        if let Some(why) = self.dropped.take() {
            return Some(format!("disconnected ({why}) and came back by itself")); // a blip still counts
        }
        if let Some(p) = &self.path {
            if self.quiet_for() > quiet_s {
                if self.grew && newest_log().as_ref() == Some(p) {
                    // another log written since: another Roblox
                    return Some(format!("{}: no new Roblox log lines for {} minutes", game::FROZEN, (quiet_s / 60.0) as i64));
                }
                if !self.told_idle {
                    self.told_idle = true; // a log this client never writes, not a frozen game
                    note!("game", "WARN roblox_log_not_written file=\"{}\" last_write_s={} action=not_frozen", base(p), log_age(p));
                }
            }
        }
        None
    }
}
