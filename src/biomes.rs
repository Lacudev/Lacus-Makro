//! Biome names, colours and rules, the biome watcher, internet time and the daily reset.
use crate::util::{civil, now, timegm, Af64};
use crate::{cfg, net};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// name as the logs have it, colour
pub const COLOURS: [(&str, u32); 24] = [
    ("NORMAL", 0xB5BAC1), ("WINDY", 0x9ED9FF), ("RAINY", 0x4A7BD0), ("SNOWY", 0xDCEBFF), ("SAND STORM", 0xE0A85A),
    ("HELL", 0xC0392B), ("STARFALL", 0x6C7BFF), ("CORRUPTION", 0x8E44AD), ("NULL", 0x6B6B6B), ("HEAVEN", 0xFFE89A),
    ("LOST FOREST", 0x2E8B57), ("GLITCHED", 0x3BE37A), ("DREAMSPACE", 0xE86AF0), ("CYBERSPACE", 0x2FD3FF),
    ("SINGULARITY", 0x4B1E8C), ("THE RADIANT FOREST", 0xFFF1A8), ("GRAVEYARD", 0x5E6B5A), ("PUMPKIN MOON", 0xFF7A1A),
    ("BLOOD RAIN", 0x8B0A1A), ("うっせぇわ", 0xFF2336), ("唱", 0xFFB226), ("踊", 0x2DD5FF), ("ビバリウム", 0x99D2EB),
    ("モンストロ", 0xD742FF),
];
/// Event over: not offered in biome pickers.
pub const HALLOWEEN: [&str; 3] = ["GRAVEYARD", "PUMPKIN MOON", "BLOOD RAIN"];
/// Ado's Concert songs: seconds.
pub const CONCERTS: [(&str, u32); 5] = [("うっせぇわ", 191), ("唱", 189), ("踊", 208), ("ビバリウム", 271), ("モンストロ", 193)];
/// "Doesn't use in" picks for SC + BR.
pub const HOLD: [&str; 10] = [
    "GLITCHED", "DREAMSPACE", "CYBERSPACE", "THE RADIANT FOREST", "SINGULARITY", "うっせぇわ", "唱", "踊", "ビバリウム", "モンストロ",
];
const RARE: [&str; 3] = ["GLITCHED", "DREAMSPACE", "CYBERSPACE"];
pub const FALLBACK: u32 = 0x58B9FF;
pub const GREY: u32 = 0x5B5B60;

/// Event biomes may come as "(Event) Graveyard".
pub fn base(name: &str) -> String {
    re!(r"^\W*EVENT\W*").replace(&name.to_uppercase(), "").trim().to_string()
}

pub fn find(name: &str) -> Option<u32> {
    let b = base(name);
    COLOURS.iter().find(|c| c.0 == b).map(|c| c.1)
}
pub fn colour(name: &str) -> u32 {
    find(name).unwrap_or(FALLBACK)
}
pub fn hex(c: u32) -> String {
    format!("#{c:06x}")
}
/// The page's colour for a biome, grey if it isn't known.
pub fn page_colour(name: &str) -> String {
    hex(find(name).unwrap_or(GREY))
}

pub fn concert(name: &str) -> Option<u32> {
    let b = base(name);
    CONCERTS.iter().find(|c| c.0 == b).map(|c| c.1)
}

/// "SAND STORM" as "Sand Storm".
pub fn pretty(name: &str) -> String {
    if concert(name).is_some() {
        return format!("Ado's Concert ({})", base(name));
    }
    name.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect())
        })
        .collect::<Vec<String>>()
        .join(" ")
}

/// The biomes pickers and the stats list, pretty.
pub fn shown() -> Vec<String> {
    COLOURS.iter().filter(|c| !HALLOWEEN.contains(&c.0)).map(|c| pretty(c.0)).collect()
}
pub fn known() -> &'static HashSet<String> {
    static K: LazyLock<HashSet<String>> = LazyLock::new(|| COLOURS.iter().map(|c| pretty(c.0)).collect());
    &K
}

fn squash(s: &str) -> String {
    s.replace(' ', "")
}

/// The picked biome `name` is, or None.
pub fn one_of<'a, S: AsRef<str>>(name: &str, picked: impl IntoIterator<Item = &'a S>) -> Option<String>
where
    S: 'a,
{
    let b = squash(&base(name));
    picked.into_iter().map(|p| p.as_ref()).find(|p| squash(p) == b).map(String::from)
}

pub fn is_rare(name: &str) -> bool {
    let s = squash(&name.to_uppercase());
    RARE.iter().any(|p| s.contains(p))
}
/// A rejoin now would lose this biome.
pub fn stays(name: &str) -> bool {
    is_rare(name) || concert(name).is_some()
}

/// Tracks biome changes; rare ones alert once per cooldown, even at start.
pub struct Watcher {
    cooldown: f64,
    current: String,
    alerted: HashMap<String, f64>,
}

impl Watcher {
    pub fn new(cooldown: f64) -> Watcher {
        Watcher { cooldown, current: String::new(), alerted: HashMap::new() }
    }
    /// (biome, alert) on a change.
    pub fn feed(&mut self, name: Option<&str>) -> Option<(String, bool)> {
        let name = name.filter(|n| !n.is_empty())?.to_uppercase();
        if name == self.current {
            return None;
        }
        self.current = name.clone();
        let alert = is_rare(&name) && self.alerted.get(&name).map_or(true, |t| now() - t >= self.cooldown);
        if alert {
            self.alerted.insert(name.clone(), now());
        }
        Some((name, alert))
    }
}

// ---------------------------------------------------------------- history.jsonl
/// Never fails: a locked folder mustn't stop biome watching.
pub fn append_history(biome: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(&*crate::log::APP_DIR);
    let row = json!({"ts": now(), "time": crate::util::stamp(now()), "biome": biome});
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&*cfg::HISTORY) {
        let _ = f.write_all(format!("{row}\n").as_bytes());
    }
}

/// Biomes logged so far, oldest first. Unknown names are left out.
pub fn history() -> Vec<(f64, String)> {
    let text = std::fs::read(&*cfg::HISTORY).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            let name = base(v["biome"].as_str()?);
            find(&name)?;
            Some((v["ts"].as_f64().unwrap_or(0.0), name))
        })
        .collect()
}

// ---------------------------------------------------------------- internet time, daily rewards
const CLOCK_URLS: [&str; 3] = ["https://www.google.com", "https://www.cloudflare.com", "https://github.com"];
const DAILY_UTC_S: i64 = 60; // daily reset: midnight UK time, pressed a minute after
const DAILY_AGAIN_S: [i64; 3] = [5 * 60, 10 * 60, 60 * 60];
static CLOCK_OFF: Af64 = Af64::new(0.0); // internet time minus the PC clock

/// Seconds the PC clock is off internet time (web servers' Date header).
pub fn sync_clock() -> Result<f64, String> {
    let mut why = String::new();
    for url in CLOCK_URLS {
        let t0 = now();
        match net::head_date(url) {
            Ok(date) => {
                let off = date + 0.5 - (t0 + now()) / 2.0;
                CLOCK_OFF.set(off);
                return Ok(off);
            }
            Err(e) => why = e,
        }
    }
    Err(format!("no time server answered: {why}"))
}

pub fn utc_now() -> f64 {
    now() + CLOCK_OFF.get()
}

/// Seconds UK time is ahead of GMT: 1 h from the last Sunday of March to the last of October.
fn uk_ahead_s(t: i64) -> i64 {
    let y = civil(t).0;
    let last_sunday = |m: u32| {
        let d = timegm(y, m, 31, 1, 0, 0);
        d - ((civil(d).6 as i64 + 1) % 7) * 86400
    };
    if last_sunday(3) <= t && t < last_sunday(10) { 3600 } else { 0 }
}

/// Next press by internet time: just after midnight UK time, then some minutes after it again.
pub fn next_daily() -> f64 {
    let t = utc_now();
    let day = (t / 86400.0).floor() as i64 * 86400;
    (-1..=2)
        .flat_map(|k| {
            let d = day + k * 86400;
            let b = d - uk_ahead_s(d) + DAILY_UTC_S;
            std::iter::once(b).chain(DAILY_AGAIN_S.iter().map(move |a| b + a))
        })
        .map(|x| x as f64)
        .filter(|x| *x > t)
        .fold(f64::INFINITY, f64::min)
}
