// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Per-alt rows of clicks, keys, text and waits on a timer.
use super::accounts as ma;
use super::{fish, say, tools, wait, Stop};
use crate::util::{hhmm, mono, now, sleep, Flag};
use crate::win::{self, Hwnd};
use crate::{app, cfg, game, input};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

const ROWS_MAX: usize = 20;
const STEPS_MAX: usize = 30;
const ROW_MS_MAX: i64 = 20000; // max time a row holds an alt in front
const RETRY_S: f64 = 30.0; // pixel miss or no window: retry soon
/// F1/F2 are Start/Stop.
pub const HOTKEYS: [(&str, &str, u16); 4] =
    [("F6", "F6", 0x75), ("F7", "F7", 0x76), ("PAUSE", "Pause", 0x13), ("SCROLL", "Scroll Lock", 0x91)];
const KEYS: [(&str, u16); 13] = [
    ("space", 0x20), ("enter", 0x0D), ("esc", 0x1B), ("tab", 0x09), ("backspace", 0x08), ("shift", 0xA0), ("ctrl", 0xA2),
    ("/", 0xBF), ("up", 0x26), ("down", 0x28), ("left", 0x25), ("right", 0x27), ("", 0),
];

pub static PAUSED: Flag = Flag::new(false);
pub static LAST: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
pub static PICK: Mutex<Value> = Mutex::new(Value::Null);

fn vk(key: &str) -> Option<u16> {
    let mut c = key.chars();
    match (c.next(), c.next()) {
        (Some(k), None) if k.is_ascii_lowercase() || k.is_ascii_digit() => Some(k.to_ascii_uppercase() as u16),
        _ => KEYS.iter().find(|k| k.0 == key && k.1 != 0).map(|k| k.1),
    }
}

type Q<T> = Result<T, String>;

fn whole(v: &Value, lo: i64, hi: i64, what: &str) -> Q<i64> {
    v.as_i64().filter(|n| (lo..=hi).contains(n)).ok_or(format!("{what} must be a whole number from {lo} to {hi}"))
}
fn part(v: &Value, what: &str) -> Q<f64> {
    v.as_f64().filter(|n| (0.0..=1.0).contains(n)).ok_or(format!("{what} must be a number from 0 to 1"))
}
pub fn text(v: &Value, what: &str, most: usize) -> Q<String> {
    let bad = |s: &str| s.trim().is_empty() || s.chars().count() > most || s.chars().any(char::is_control);
    v.as_str().filter(|s| !bad(s)).map(|s| s.trim().to_string()).ok_or(format!("{what}: up to {most} plain characters"))
}
fn names(v: &Value, what: &str) -> Q<Vec<String>> {
    match v {
        Value::Null => Ok(vec![]),
        Value::Array(a) if a.len() <= 50 => a.iter().map(|x| text(x, what, 40)).collect(),
        _ => Err(format!("{what}: a list of up to 50 names")),
    }
}

fn step(s: &Value) -> Q<Value> {
    Ok(match s["do"].as_str() {
        Some("click") => json!({"do": "click", "x": part(&s["x"], "Click x")?, "y": part(&s["y"], "Click y")?}),
        Some("key") => {
            let k = s["key"].as_str().filter(|k| vk(k).is_some());
            let k = k.ok_or("Key must be a letter, a digit, space enter esc tab backspace shift ctrl / up down left or right")?;
            let ms = if s["ms"].is_null() { 50 } else { whole(&s["ms"], 0, 5000, "Key hold ms")? };
            json!({"do": "key", "key": k, "ms": ms})
        }
        Some("type") => json!({"do": "type", "text": text(&s["text"], "Text", 200)?}),
        Some("wait") => json!({"do": "wait", "ms": whole(&s["ms"], 0, 10000, "Wait ms")?}),
        _ => return Err("A step is click, key, type or wait".into()),
    })
}

/// Rows from the page or the settings file, checked; Err says what is wrong.
pub fn clean(rows: &Value) -> Q<Vec<Value>> {
    let rows = rows.as_array().filter(|r| r.len() <= ROWS_MAX).ok_or(format!("Up to {ROWS_MAX} rows"))?;
    let (mut out, mut seen) = (vec![], vec![]);
    for r in rows {
        let name = text(&r["name"], "Row name", 40)?;
        if seen.contains(&name.to_lowercase()) {
            return Err(format!("Two rows are called {name}"));
        }
        seen.push(name.to_lowercase());
        let steps = r["steps"].as_array().filter(|s| (1..=STEPS_MAX).contains(&s.len()));
        let steps = steps.ok_or(format!("{name}: 1 to {STEPS_MAX} steps"))?.iter().map(step).collect::<Q<Vec<_>>>()?;
        let ms = |s: &Value| s["ms"].as_i64().unwrap_or(0) + 20 * s["text"].as_str().map_or(0, |t| t.chars().count() as i64);
        if steps.iter().map(ms).sum::<i64>() > ROW_MS_MAX {
            return Err(format!("{name}: waits, holds and text add up to over {} s", ROW_MS_MAX / 1000));
        }
        let px = &r["pixel"];
        let pixel = if px.is_null() {
            Value::Null
        } else {
            let c = px["colour"].as_str().filter(|c| re!(r"^#[0-9a-fA-F]{6}$").is_match(c));
            let c = c.ok_or(format!("{name}: colour like #12ab9f"))?.to_lowercase();
            let tol = if px["tol"].is_null() { 20 } else { whole(&px["tol"], 0, 255, "Tolerance")? };
            json!({"x": part(&px["x"], "Pixel x")?, "y": part(&px["y"], "Pixel y")?, "colour": c, "tol": tol})
        };
        let all = r["accounts"].is_null() || r["accounts"] == "all";
        let upper = |k: &str, what: &str| Ok::<_, String>(names(&r[k], what)?.iter().map(|b| b.to_uppercase()).collect::<Vec<_>>());
        out.push(json!({
            "name": name, "on": r["on"].as_bool().unwrap_or(false), "steps": steps, "pixel": pixel,
            "accounts": if all { "all".into() } else { json!(names(&r["accounts"], "Accounts")?) },
            "every": if r["every"].is_null() { 10 } else { whole(&r["every"], 1, 1440, "Every (minutes)")? },
            "biomes": upper("biomes", "Only in biomes")?, "not_biomes": upper("not_biomes", "Not in biomes")?,
        }));
    }
    Ok(out)
}

pub fn rows() -> Vec<Value> {
    clean(&cfg::get("multi_actions")).unwrap_or_default()
}
pub fn presets() -> Map<String, Value> {
    cfg::get("multi_actions_presets").as_object().cloned().unwrap_or_default()
}

fn has(list: &Value, x: &str) -> bool {
    list.as_array().map_or(false, |l| l.iter().any(|v| v == x))
}

/// An unknown biome never passes a biome condition.
fn biome_ok(row: &Value, biome: &str) -> bool {
    let empty = |k: &str| row[k].as_array().map_or(true, Vec::is_empty);
    if empty("biomes") && empty("not_biomes") {
        return true;
    }
    !biome.is_empty() && (empty("biomes") || has(&row["biomes"], biome)) && !has(&row["not_biomes"], biome)
}

/// [(alt name, pid)] running now, only the row's accounts.
fn targets(row: &Value) -> Vec<(String, u32)> {
    let ok = tools::alts();
    ma::runs()
        .into_iter()
        .map(|(u, r)| (ma::name_of(&u), r.pid))
        .filter(|(n, p)| ok.contains(p) && (row["accounts"] == "all" || has(&row["accounts"], n)))
        .collect()
}

fn colour_at(x: i32, y: i32) -> [u8; 3] {
    let p = game::grab((x, y, x + 1, y + 1)).data;
    [p[0], p[1], p[2]]
}

/// Do the row in this alt's window. "ran", or why not.
fn run(row: &Value, hwnd: Hwnd, busy: &dyn Fn() -> bool, stop: &dyn Fn() -> bool) -> &'static str {
    let mouse = input::cursor();
    let out = tools::fronted(hwnd, busy, || {
        sleep(0.15);
        let (x0, y0, w, h) = game::client_rect(&win::window(hwnd));
        let at = |v: &Value| {
            let f = |k: &str, side: i32| (v[k].as_f64().unwrap_or(0.0) * (side - 1).max(0) as f64) as i32;
            (x0 + f("x", w), y0 + f("y", h))
        };
        let px = &row["pixel"];
        if !px.is_null() {
            let (x, y) = at(px);
            let want = u32::from_str_radix(&px["colour"].as_str().unwrap_or("#0")[1..], 16).unwrap_or(0).to_be_bytes();
            let tol = px["tol"].as_i64().unwrap_or(20);
            if colour_at(x, y).iter().zip(&want[1..]).any(|(a, b)| (*a as i64 - *b as i64).abs() > tol) {
                return "pixel";
            }
        }
        for s in row["steps"].as_array().into_iter().flatten() {
            if stop() || PAUSED.on() {
                return "stopped";
            }
            if win::foreground() != hwnd {
                return "focus";
            }
            let ms = s["ms"].as_f64().unwrap_or(0.0) / 1000.0;
            match s["do"].as_str() {
                Some("click") => {
                    let (x, y) = at(s);
                    input::move_to(x, y, 0.05);
                    input::button(false, true);
                    sleep(0.03);
                    input::button(false, false);
                }
                Some("key") => {
                    let k = vk(s["key"].as_str().unwrap_or("")).unwrap_or(0);
                    input::scan_key(k, false);
                    sleep(ms);
                    input::scan_key(k, true);
                }
                Some("type") => {
                    for c in s["text"].as_str().unwrap_or("").chars() {
                        input::text_char(c);
                        sleep(0.01);
                    }
                }
                _ => sleep(ms),
            }
            sleep(0.05);
        }
        "ran"
    });
    if out.is_some() {
        input::move_to(mouse.0, mouse.1, 0.0);
    }
    out.unwrap_or("busy")
}

fn once(row: &Value, name: &str, pid: u32, busy: &dyn Fn() -> bool, stop: &dyn Fn() -> bool) -> &'static str {
    let Some(h) = tools::windows_of(pid).first().copied() else { return "window" };
    let why = run(row, h, busy, stop);
    let what = row["name"].as_str().unwrap_or("");
    let said = if why == "ran" { "ran".into() } else { format!("skipped: {why}") };
    LAST.lock().insert(what.into(), format!("{} {name} {said}", hhmm(now())));
    say(&format!("Actions: {what} on {name} {why}"));
    why
}

/// Thread body: each row on each of its alts every so many minutes, while the main rests.
pub fn run_rows(stop: Stop) {
    let mut due: HashMap<(String, String), f64> = HashMap::new();
    while !wait(&stop, 2.0) {
        if PAUSED.on() || !cfg::on("multi_actions_on") {
            continue;
        }
        for row in rows().iter().filter(|r| r["on"] == true) {
            for (name, pid) in targets(row) {
                let key = (row["name"].to_string(), name.clone());
                if stop.on() || PAUSED.on() || app::busy() || mono() < due.get(&key).copied().unwrap_or(0.0) {
                    continue;
                }
                if !biome_ok(row, &fish::biome_of(&name)) {
                    continue;
                }
                match once(row, &name, pid, &app::busy, &|| stop.on()) {
                    "ran" => due.insert(key, mono() + 60.0 * row["every"].as_f64().unwrap_or(10.0)),
                    "busy" => None,
                    _ => due.insert(key, mono() + RETRY_S),
                };
            }
        }
    }
}

/// Run one saved row now on its alts, timer and biome ignored. Waits up to 2 min for the main to rest.
pub fn test(name: &str) -> Q<usize> {
    let row = rows().into_iter().find(|r| r["name"] == name).ok_or("Save the row first")?;
    let alts = targets(&row);
    if alts.is_empty() {
        return Err("None of its alts is running".into());
    }
    let n = alts.len();
    std::thread::spawn(move || {
        let end = mono() + 120.0;
        for (name, pid) in alts {
            while app::busy() && mono() < end {
                sleep(0.5);
            }
            once(&row, &name, pid, &app::busy, &|| false);
        }
    });
    Ok(n)
}

/// In 3 s: the pointer's spot as fractions of the window under it, and its colour.
pub fn pick() {
    std::thread::spawn(|| {
        sleep(3.0);
        let (x, y) = input::cursor();
        let h = game::window_at(x, y);
        let (rx, ry, w, hh) = game::client_rect(&win::window(h));
        let inside = w > 1 && hh > 1 && (rx..rx + w).contains(&x) && (ry..ry + hh).contains(&y);
        let f = |v: i32, side: i32| (v as f64 / (side - 1) as f64 * 1e4).round() / 1e4;
        *PICK.lock() = if inside {
            let c = colour_at(x, y);
            json!({"x": f(x - rx, w), "y": f(y - ry, hh), "colour": format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]), "at": now()})
        } else {
            json!({"x": null, "y": null, "colour": null, "at": now()})
        };
    });
}

/// Thread body: the pause key flips PAUSED. Polled like F1/F2: a keyboard hook can freeze Alt+Tab.
pub fn hotkey(stop: Stop) {
    let mut was = false;
    while !wait(&stop, 0.05) {
        let key = cfg::text("multi_actions_key");
        let vk = HOTKEYS.iter().find(|h| h.0 == key).map_or(0x75, |h| h.2);
        let held = input::key_held(vk);
        if held && !was {
            PAUSED.set(!PAUSED.on());
            say(&format!("Actions {} (hotkey)", if PAUSED.on() { "paused" } else { "resumed" }));
        }
        was = held;
    }
}
