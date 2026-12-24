// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Tracks several accounts' Roblox logs at once, grouped by the server each one is in.
use crate::log::APP_DIR;
use crate::logs::{self, has};
use crate::util::{mono, now, write_swap};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::LazyLock;

const KEEP_S: f64 = 31.0 * 86400.0; // finds kept for "last 7 days" and the like
const MERCHANTS: [(&str, &str); 3] = [("18247420806", "Jester"), ("18247165978", "Mari"), ("97148159887178", "Rin")];
const MERCHANT_S: f64 = 300.0; // one visit per server

#[derive(Default)]
struct Account {
    path: Option<PathBuf>,
    pos: u64,
    tail: Vec<u8>,
    quiet: bool, // old lines: nothing is told
    job: Option<String>,
    pending: Option<String>,
    menu: bool,
}

/// A server with one of the accounts in it.
#[derive(Clone, Default)]
pub struct Server {
    pub server: String,
    pub accounts: Vec<String>,
    pub biome: String,
    pub merchants: BTreeMap<String, f64>, // name -> last seen
}

#[derive(Default)]
struct Place {
    biome: String,
    since: f64,
    merchants: BTreeMap<String, f64>,
    players: HashSet<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Joined,
    Left,
    Biome,
    Merchant,
    Player,
}

pub struct Event {
    pub kind: Kind,
    pub account: String,
    pub server: String,
    /// Biome, merchant or player name, or why it left.
    pub data: String,
}

#[derive(Default)]
struct Scope {
    accounts: BTreeMap<String, Account>,
    servers: HashMap<String, Place>, // never dropped: a rejoin keeps its biome; a few bytes each
    sent: HashMap<(String, String, String), f64>,
    counts: Option<BTreeMap<String, BTreeMap<String, u64>>>,
    found: Option<Vec<(f64, String, String)>>,
    times: HashMap<&'static str, VecDeque<f64>>,
}
static S: LazyLock<Mutex<Scope>> = LazyLock::new(Default::default);

fn counts_file() -> PathBuf {
    APP_DIR.join("scope_counts.json")
}
fn found_file() -> PathBuf {
    APP_DIR.join("scope_found.jsonl")
}

pub type Counts = BTreeMap<String, BTreeMap<String, u64>>;

impl Scope {
    fn counts(&mut self) -> &mut Counts {
        self.counts.get_or_insert_with(|| {
            std::fs::read(counts_file()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map_or(Counts::new(), |v| {
                let inner = |x: &Value| {
                    x.as_object().into_iter().flatten().filter_map(|(k, n)| Some((k.clone(), n.as_u64()?))).collect()
                };
                v.as_object().into_iter().flatten().map(|(k, x)| (k.clone(), inner(x))).collect()
            })
        })
    }

    /// Loaded once; old finds are dropped from the file too.
    fn found(&mut self) -> &mut Vec<(f64, String, String)> {
        self.found.get_or_insert_with(|| {
            let text = std::fs::read_to_string(found_file()).unwrap_or_default();
            let cut = now() - KEEP_S;
            let rows: Vec<(f64, String, String)> = text
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter_map(|v| Some((v[0].as_f64()?, v[1].as_str()?.into(), v[2].as_str()?.into())))
                .filter(|r: &(f64, String, String)| r.0 >= cut)
                .collect();
            if rows.len() < text.lines().count() {
                let body: String = rows.iter().map(|r| format!("{}\n", json!([r.0, r.1, r.2]))).collect();
                let _ = write_swap(&found_file(), body.as_bytes());
            }
            rows
        })
    }

    fn bump(&mut self, kind: &str, name: &str) {
        use std::io::Write;
        *self.counts().entry(kind.into()).or_default().entry(name.into()).or_default() += 1;
        let t = now();
        self.found().push((t, kind.into(), name.into()));
        let _ = write_swap(&counts_file(), json!(self.counts).to_string().as_bytes());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(found_file()) {
            let _ = f.write_all(format!("{}\n", json!([t.round(), kind, name])).as_bytes());
        }
    }

    fn sample(&mut self, stage: &'static str, ms: f64) {
        let q = self.times.entry(stage).or_default();
        if q.len() >= 200 {
            q.pop_front();
        }
        q.push_back(ms);
    }

    fn leave(&mut self, name: &str, why: &str, out: &mut Vec<Event>) {
        if let Some(a) = self.accounts.get_mut(name) {
            if let Some(job) = a.job.take() {
                a.menu = false;
                if !a.quiet {
                    out.push(Event { kind: Kind::Left, account: name.into(), server: job, data: why.into() });
                }
            }
        }
    }

    fn line(&mut self, name: &str, line: &str, out: &mut Vec<Event>) {
        let stamp = logs::time_from_line(line);
        let t = stamp.unwrap_or_else(now);
        let Some(a) = self.accounts.get(name) else { return };
        let (job, quiet) = (a.job.clone(), a.quiet);
        let mut told: Vec<(Kind, String)> = Vec::new();
        if let Some(s) = job.as_ref().and_then(|j| self.servers.get_mut(j)) {
            if line.contains("Humanoid.Clothes:") {
                for m in re!(r"load failed in Workspace\.([0-9A-Za-z]+(?:_[0-9A-Za-z]+)?)\.Humanoid\.Clothes:").captures_iter(line) {
                    if s.players.insert(m[1].to_string()) {
                        told.push((Kind::Player, m[1].to_string()));
                    }
                }
            }
            if line.contains("rbxassetid://") {
                let id = re!(r"rbxassetid://(\d+)").captures(line).map(|m| m[1].to_string());
                if let Some((_, who)) = MERCHANTS.iter().find(|m| Some(m.0) == id.as_deref()) {
                    if s.merchants.get(*who).map_or(true, |at| t - at >= MERCHANT_S) {
                        s.merchants.insert(who.to_string(), t);
                        told.push((Kind::Merchant, who.to_string()));
                    }
                }
            }
        }
        if line.contains(logs::RPC_MARKER) {
            let menu = if logs::aura_from_line(line).is_some() { Some(false) } else { line.contains("In Main Menu").then_some(true) };
            if let (Some(m), Some(a)) = (menu, self.accounts.get_mut(name)) {
                a.menu = m;
            }
            if let (Some(b), Some(s)) = (logs::biome_from_line(line), job.as_ref().and_then(|j| self.servers.get_mut(j))) {
                let b = b.to_uppercase();
                if b != s.biome {
                    s.biome = b.clone();
                    s.since = t;
                    told.push((Kind::Biome, b));
                }
            }
        } else if let Some(m) = re!(r"Joining game '([0-9a-fA-F-]+)'").captures(line) {
            if let Some(a) = self.accounts.get_mut(name) {
                a.pending = Some(m[1].to_lowercase());
            }
        } else if line.contains(logs::GAME_OUTPUT) {
        } else if has(line, &logs::LOST) {
            self.leave(name, &logs::lost_reason(line), out);
        } else if has(line, &logs::JOINED) {
            let new = self.accounts.get(name).and_then(|a| a.pending.clone()).filter(|p| Some(p) != job.as_ref());
            if let Some(p) = new {
                self.leave(name, "moved server", out);
                self.servers.entry(p.clone()).or_insert_with(|| Place { since: t, ..Default::default() });
                if let Some(a) = self.accounts.get_mut(name) {
                    a.job = Some(p.clone());
                }
                if !quiet {
                    out.push(Event { kind: Kind::Joined, account: name.into(), server: p, data: String::new() });
                }
            }
        }
        if quiet {
            return;
        }
        for (kind, data) in told {
            if matches!(kind, Kind::Biome | Kind::Merchant) {
                self.bump(if kind == Kind::Biome { "biome" } else { "merchant" }, &data);
                if let Some(s) = stamp {
                    self.sample("detect", (now() - s).max(0.0) * 1000.0);
                }
            }
            out.push(Event { kind, account: name.into(), server: job.clone().unwrap_or_default(), data });
        }
    }
}

/// Finds of the last `seconds`; 0 = all time.
pub fn found(seconds: f64) -> Counts {
    let mut s = S.lock();
    if seconds <= 0.0 {
        return s.counts().clone();
    }
    let cut = now() - seconds;
    let mut out = Counts::new();
    for (_, kind, name) in s.found().iter().filter(|r| r.0 >= cut) {
        *out.entry(kind.clone()).or_default().entry(name.clone()).or_default() += 1;
    }
    out
}

pub fn sample(stage: &'static str, ms: f64) {
    S.lock().sample(stage, ms);
}

/// {stage: {last, p50, p95, max, n}} in ms.
pub fn timings() -> Value {
    let got: Vec<(&str, Vec<f64>)> = S.lock().times.iter().map(|(k, v)| (*k, v.iter().copied().collect())).collect();
    let mut out = serde_json::Map::new();
    for (k, v) in got.into_iter().filter(|x| !x.1.is_empty()) {
        let mut s = v.clone();
        s.sort_by(f64::total_cmp);
        let at = |q: f64| s[((s.len() as f64 * q) as usize).min(s.len() - 1)].round();
        out.insert(k.into(), json!({"last": v[v.len() - 1].round(), "p50": at(0.5), "p95": at(0.95), "max": at(1.0), "n": s.len()}));
    }
    out.into()
}

/// True at most once per five minutes for this event on this server; ask before posting.
pub fn allow(kind: &str, name: &str, server: &str) -> bool {
    let mut s = S.lock();
    let key = (kind.to_string(), name.to_string(), server.to_string());
    if s.sent.get(&key).map_or(false, |t| now() - t < 300.0) {
        return false;
    }
    s.sent.insert(key, now());
    true
}

/// The servers with an account in them.
pub fn servers() -> Vec<Server> {
    let s = S.lock();
    let mut out: BTreeMap<&str, Server> = BTreeMap::new();
    for (name, a) in &s.accounts {
        let Some(job) = a.job.as_deref() else { continue };
        let Some(p) = s.servers.get(job) else { continue };
        out.entry(job)
            .or_insert_with(|| Server {
                server: job.into(),
                accounts: vec![],
                biome: p.biome.clone(),
                merchants: p.merchants.clone(),
            })
            .accounts
            .push(name.clone());
    }
    out.into_values().collect()
}

/// The server this account is in.
pub fn server_of(name: &str) -> Option<Server> {
    servers().into_iter().find(|s| s.accounts.iter().any(|a| a == name))
}

/// Alone in the main menu, by its log.
pub fn in_menu(name: &str) -> bool {
    S.lock().accounts.get(name).map_or(false, |a| a.menu)
}

/// One pass over every account's log. Logs made before `began` are read silently.
pub fn poll(logs: &BTreeMap<String, PathBuf>, began: f64, on_event: &mut dyn FnMut(&Event)) {
    let t0 = mono();
    let mut out = Vec::new();
    {
        let mut s = S.lock();
        let gone: Vec<String> = s.accounts.keys().filter(|n| !logs.contains_key(*n)).cloned().collect();
        for n in gone {
            s.leave(&n, "no longer watched", &mut out);
            s.accounts.remove(&n);
        }
        for (name, path) in logs {
            s.accounts.entry(name.clone()).or_default();
            if !path.exists() {
                continue;
            }
            if s.accounts[name].path.as_ref() != Some(path) {
                s.leave(name, "the client started again", &mut out);
                let quiet = logs::ctime(path) < began;
                s.accounts.insert(name.clone(), Account { path: Some(path.clone()), quiet, ..Default::default() });
            }
            let size = logs::size(path);
            let a = s.accounts.get_mut(name).unwrap();
            if size < a.pos {
                a.pos = 0;
                a.tail.clear();
            }
            if size == a.pos {
                a.quiet = false;
                continue;
            }
            let Ok((data, pos)) = logs::read_from(path, a.pos) else { continue };
            a.pos = pos;
            // bytes: a character cut between reads stays whole
            let mut buf = std::mem::take(&mut a.tail);
            buf.extend(data);
            let end = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            a.tail = buf.split_off(end);
            for line in buf.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                s.line(name, &String::from_utf8_lossy(line), &mut out);
            }
            if let Some(a) = s.accounts.get_mut(name) {
                a.quiet = false;
            }
        }
        if !logs.is_empty() {
            s.sample("cycle", (mono() - t0) * 1000.0);
        }
    }
    for e in &out {
        on_event(e);
    }
}
