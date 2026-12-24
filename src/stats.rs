//! Stats for everything the macro does, counted from its log events and kept in stats.jsonl for the views.
use crate::log::APP_DIR;
use crate::util::{mono, now, sleep, title_case};
use crate::{game, ocr};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

pub const VIEWS: [&str; 7] = ["Last run", "Last hour", "Today", "Last 7 days", "Last 30 days", "All time", "Custom"];
pub const MERCHANTS: [&str; 3] = ["Mari", "Jester", "Rin"];
pub const ITEMS: [&str; 2] = ["Biome Randomizer", "Strange Controller"];

pub type Counts = BTreeMap<String, f64>;

pub fn history() -> PathBuf {
    APP_DIR.join("stats.jsonl")
}

/// The fish points counter (blue, bottom left), or None. Its size follows the window's height.
pub fn read_points() -> Option<i64> {
    let (x, y, _, b) = game::client_box(game::ALL);
    game::roblox_window()?;
    let h = (b - y) as f64;
    let img = game::grab((x, (y as f64 + h * 0.88) as i32, (x as f64 + h * 0.21) as i32, (y as f64 + h * 0.935) as i32));
    if img.is_empty() { None } else { corner(&img).or_else(|| parse(&ocr::text(&img.zoom(2)))) }
}

/// The number between the badge on the left and the frame on the right, by the shape of its digits.
fn corner(img: &crate::img::Rgb) -> Option<i64> {
    let (w, h) = (img.w as f64, img.h as f64);
    let inner = img.crop((0.2 * w) as i32, (0.2 * h) as i32, (0.93 * w) as i32, (0.88 * h) as i32);
    crate::digits::read(&inner)?.replace(',', "").parse().ok()
}

fn parse(text: &str) -> Option<i64> {
    let mut best = "";
    for m in re!(r"\d{1,3}(?:[,.]\d{3})+|\d+").find_iter(text) {
        if m.as_str().len() > best.len() {
            best = m.as_str();
        }
    }
    best.replace([',', '.'], "").parse().ok()
}

/// Two reads that agree, or None.
pub fn read_points_sure() -> Option<i64> {
    let a = read_points()?;
    sleep(0.5);
    (read_points() == Some(a)).then_some(a)
}

/// The key=value fields of a log line.
pub fn fields(rest: &str) -> HashMap<String, String> {
    re!(r#"(\w+)=(?:"([^"]*)"|(\S+))"#)
        .captures_iter(rest)
        .map(|m| (m[1].to_string(), m.get(2).or(m.get(3)).map_or(String::new(), |v| v.as_str().to_string())))
        .collect()
}

/// (event, its fields), the level left out.
pub fn event_of(msg: &str) -> (&str, HashMap<String, String>) {
    let (mut event, mut rest) = msg.split_once(' ').unwrap_or((msg, ""));
    if matches!(event, "WARN" | "ERROR" | "DEBUG") {
        (event, rest) = rest.split_once(' ').unwrap_or((rest, ""));
    }
    (event, fields(rest))
}

/// Fish points readings a log line carries (the sell step reads them before and after selling).
pub fn readings_for(msg: &str) -> Vec<i64> {
    let (event, f) = event_of(msg);
    if event != "sell_points" || !msg.starts_with("sell_points") {
        return Vec::new();
    }
    ["before", "after"].iter().filter_map(|k| f.get(*k)?.parse::<f64>().ok()).map(|v| v as i64).collect()
}

/// What a log line adds.
fn counts_for(tag: &str, msg: &str) -> Vec<(String, f64)> {
    let (event, f) = event_of(msg);
    let get = |k: &str| f.get(k).filter(|v| !v.is_empty()).cloned();
    let num = |k: &str, d: f64| f.get(k).and_then(|v| v.parse::<i64>().ok()).map_or(d, |v| v as f64);
    let one = |k: &str| vec![(k.to_string(), 1.0)];
    let with = |p: &str, name: Option<String>, n: f64| name.map_or(Vec::new(), |v| vec![(format!("{p}: {v}"), n)]);
    match event {
        "catch" => one("Fish caught"),
        "catch_lost" => one("Fish lost"),
        "sell_done" => one("Sells"),
        "biome_start" => with("Biome", get("biome"), 1.0),
        "merchant_arrived" if tag == "merchant" => {
            with("Seen", get("name").map(|n| if n == "Boss" { "Sinister S.".into() } else { n }), 1.0)
        }
        "purchase_result" if get("result").as_deref() == Some("good") => {
            with("Bought", get("item").or(Some("?".into())), num("amount", 1.0))
        }
        "bought" => with("Bought", get("item").or(Some("Lucky Potion".into())), num("n", 1.0)),
        "crafted_notification" => with("Crafted", get("item").or(Some("a potion".into())), 1.0),
        "craft_result" if get("result").as_deref() == Some("crafted") => {
            with("Crafted", get("item").or(Some("a potion".into())), 1.0)
        }
        "memory_done" => {
            let pairs = get("pairs").and_then(|p| p.split('/').next().and_then(|n| n.parse().ok())).unwrap_or(0.0);
            vec![("Memory Match games".into(), 1.0), ("Memory Match pairs".into(), pairs)]
        }
        "eden_seen" => one("Eden found"),
        "clip_start" => one("Clips"),
        "item_used" => with("Used", get("term").map(|t| title_case(&t)), 1.0),
        "potion_used" => with("Potion", get("potion"), num("n", 1.0)),
        "chalice_boost" => one("Chalice offers"),
        "selector_used" => one("Biome Selector uses"),
        "reconnect_start" => one("Reconnects"),
        "daily_claimed" => one("Daily rewards claimed"),
        "run_start" => one("Runs"),
        _ => Vec::new(),
    }
}

/// One run. Points spent between two reads (Lucky Potions) don't lower the rate.
pub struct Stats {
    start: f64,
    pub counts: Counts,
    run: i64, // names the run in the history
    pub end: Option<f64>,
    last: Option<i64>,
    held: Option<i64>,
    pub reads: u32,
    saved: (f64, Counts), // time and counts already in the history
}

impl Stats {
    pub fn new() -> Stats {
        let t = mono();
        Stats {
            start: t,
            counts: Counts::new(),
            run: now().round() as i64,
            end: None,
            last: None,
            held: None,
            reads: 0,
            saved: (t, Counts::new()),
        }
    }

    pub fn event(&mut self, tag: &str, msg: &str) {
        for (k, n) in counts_for(tag, msg) {
            *self.counts.entry(k).or_default() += n;
        }
    }

    /// A new fish points reading; returns its change since the last one.
    pub fn points(&mut self, value: i64) -> i64 {
        self.reads += 1;
        let far = |old: Option<i64>| {
            old.map_or(false, |o| o != 0 && !(o as f64 / 3.0 <= value as f64 && value as f64 <= o as f64 * 3.0))
        };
        if far(self.last) && (self.held.is_none() || far(self.held)) {
            self.held = Some(value); // a digit misread or a big buy: counted only if the next reading agrees
            return 0;
        }
        self.held = None;
        let change = self.last.map_or(0, |l| value - l);
        if change != 0 {
            let k = if change > 0 { "Fish points gained" } else { "Fish points spent" };
            *self.counts.entry(k.into()).or_default() += change.abs() as f64;
        }
        self.last = Some(value);
        change
    }

    /// What isn't in the history yet, as a history record.
    pub fn pending(&self) -> Value {
        let c: Map<String, Value> = self
            .counts
            .iter()
            .map(|(k, v)| (k.clone(), v - self.saved.1.get(k).unwrap_or(&0.0)))
            .filter(|(_, v)| *v > 0.0)
            .map(|(k, v)| (k, json!(v)))
            .collect();
        json!({"t": now().round() as i64, "s": (mono() - self.saved.0).round() as i64, "c": c, "run": self.run})
    }

    pub fn save(&mut self) -> Option<Value> {
        use std::io::Write;
        let rec = self.pending();
        if rec["s"].as_i64().unwrap_or(0) <= 0 {
            return None;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(history()).ok()?;
        writeln!(f, "{rec}").ok()?;
        self.saved = (mono(), self.counts.clone());
        Some(rec)
    }

    pub fn summary(&self) -> Total {
        Total { s: (self.end.unwrap_or_else(mono) - self.start).floor(), c: self.counts.clone(), reading: self.reads < 2 }
    }
}

pub fn load() -> Vec<Value> {
    let text = std::fs::read_to_string(history()).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The records of the newest run in the history.
pub fn last_run(records: &[Value]) -> Vec<Value> {
    let newest = records.iter().filter_map(|r| r["run"].as_f64()).fold(f64::MIN, f64::max);
    records.iter().filter(|r| r["run"].as_f64() == Some(newest)).cloned().collect()
}

fn midnight(t: f64) -> f64 {
    let (_, _, _, h, m, s, _) = crate::util::local(t);
    t.floor() - (h * 3600 + m * 60 + s) as f64
}

/// (from, to) epoch seconds for a view; None for "Last run".
pub fn span(view: &str, custom: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let t = now();
    match view {
        "Last hour" => Some((t - 3600.0, t)),
        "Today" => Some((midnight(t), t)),
        "Last 7 days" => Some((t - 7.0 * 86400.0, t)),
        "Last 30 days" => Some((t - 30.0 * 86400.0, t)),
        "All time" => Some((0.0, t)),
        "Custom" => custom,
        _ => None,
    }
}

#[derive(Clone, Default)]
pub struct Total {
    pub s: f64,
    pub c: Counts,
    pub reading: bool,
}

/// Counts and running time inside [since, until]: a record reaching over an edge counts for its part inside.
pub fn total(records: &[Value], since: f64, until: f64) -> Total {
    let (mut c, mut secs) = (Counts::new(), 0.0);
    for r in records {
        let (t, s) = (r["t"].as_f64().unwrap_or(0.0), r["s"].as_f64().unwrap_or(0.0).max(0.0));
        let inside = t.min(until) - (t - s).max(since);
        if if s > 0.0 { inside <= 0.0 } else { !(since <= t && t <= until) } {
            continue;
        }
        let part = if s > 0.0 { inside / s } else { 1.0 };
        secs += s * part;
        for (k, v) in r["c"].as_object().into_iter().flatten() {
            *c.entry(k.clone()).or_default() += v.as_f64().unwrap_or(0.0) * part;
        }
    }
    c.values_mut().for_each(|v| *v = v.round());
    c.retain(|_, v| *v != 0.0);
    Total { s: secs.round(), c, reading: false }
}

/// "YYYY-MM-DD" to "YYYY-MM-DD" (both days whole) as epoch seconds, or None.
pub fn custom_span(a: &str, b: &str) -> Option<(f64, f64)> {
    let day = |s: &str| {
        let m = re!(r"^(\d{4})-(\d{1,2})-(\d{1,2})$").captures(s.trim())?;
        let (y, mo, d) = (m[1].parse().ok()?, m[2].parse().ok()?, m[3].parse().ok()?);
        ((1..=12).contains(&mo) && (1..=31).contains(&d)).then(|| {
            let t = crate::util::timegm(y, mo, d, 0, 0, 0) as f64;
            t - crate::util::local_offset(t) as f64
        })
    };
    let (start, end) = (day(a)?, midnight(day(b)? + 36.0 * 3600.0));
    (end > start).then_some((start, end))
}

impl Total {
    pub fn get(&self, k: &str) -> f64 {
        self.c.get(k).copied().unwrap_or(0.0)
    }

    /// The stats as one log line.
    pub fn line(&self) -> String {
        let hours = self.s.max(1.0) / 3600.0;
        let keys: Vec<String> = self
            .c
            .iter()
            .map(|(k, v)| format!("{}={}", re!(r"\W+").replace_all(k, "_").trim_matches('_').to_lowercase(), *v as i64))
            .collect();
        format!(
            "run_s={} fish_per_h={:.1} points_per_h={} {}",
            self.s as i64,
            self.get("Fish caught") / hours,
            (self.get("Fish points gained") / hours) as i64,
            keys.join(" ")
        )
    }

    /// (name, count) for every fixed name (0 if none yet), then any other name seen, most first.
    fn rows(&self, prefix: &str, fixed: &[&str]) -> Vec<(String, f64)> {
        let mut out: Vec<(String, f64)> = fixed.iter().map(|k| (k.to_string(), self.get(&format!("{prefix}{k}")))).collect();
        let mut extra: Vec<(String, f64)> = self
            .c
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(prefix)?.to_string(), *v)))
            .filter(|(k, _)| !fixed.contains(&k.as_str()))
            .collect();
        extra.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.extend(extra);
        out
    }

    /// (tiles, sections) for the window: big numbers on top, then [title, rows, wide]. Every biome, merchant and item is
    /// listed, at 0 until it happens; lists that depend on the run say None.
    pub fn layout(&self) -> (Value, Value) {
        let hours = self.s.max(1.0) / 3600.0;
        let gained = self.get("Fish points gained");
        let points = if self.reading && gained == 0.0 { "reading...".into() } else { grouped(gained / hours) };
        let (h, m) = (self.s as i64 / 3600, self.s as i64 % 3600 / 60);
        let tiles = json!([
            ["Fish caught", grouped(self.get("Fish caught"))],
            ["Fish / hour", format!("{:.1}", self.get("Fish caught") / hours)],
            ["Fish points / hour", points],
            ["Running", format!("{h}h {m:02}m")],
        ]);
        let shown = |rows: Vec<(String, f64)>| {
            if rows.is_empty() {
                json!([["None", ""]])
            } else {
                Value::from(rows.into_iter().map(|(k, v)| json!([k, grouped(v)])).collect::<Vec<_>>())
            }
        };
        let of = |keys: &[(&str, &str)]| shown(keys.iter().map(|(l, k)| (l.to_string(), self.get(k))).collect());
        let mut items = self.rows("Used: ", &ITEMS);
        items.push(("Biome Selector".into(), self.get("Biome Selector uses")));
        let (names, known) = (crate::biomes::shown(), crate::biomes::known());
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut biomes = self.rows("Biome: ", &names);
        biomes.retain(|b| known.contains(&b.0)); // others are bad log reads
        let sections = json!([
            ["Fishing", of(&[("Fish lost", "Fish lost"), ("Sells", "Sells"), ("Fish points gained", "Fish points gained"),
                             ("Fish points spent", "Fish points spent")]), false],
            ["Merchants", shown(self.rows("Seen: ", &MERCHANTS)), false],
            ["Biomes", shown(biomes), true],
            ["Items used", shown(items), false],
            ["Potions used", shown(self.rows("Potion: ", &[])), false],
            ["Bought", shown(self.rows("Bought: ", &[])), false],
            ["Crafted", shown(self.rows("Crafted: ", &[])), false],
            ["Memory Match", of(&[("Played", "Memory Match games"), ("Pairs", "Memory Match pairs")]), false],
            ["Other", of(&[("Eden found", "Eden found"), ("Clips", "Clips"), ("Chalice offers", "Chalice offers"),
                           ("Daily rewards", "Daily rewards claimed"), ("Reconnects", "Reconnects"), ("Runs", "Runs")]), false],
        ]);
        (tiles, sections)
    }
}

/// 1234567 as "1,234,567".
pub fn grouped(v: f64) -> String {
    let s = format!("{}", v.round().abs() as u64);
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if v.round() < 0.0 { format!("-{out}") } else { out }
}
