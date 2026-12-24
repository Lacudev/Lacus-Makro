//! Fishing walks taken from AutoHotkey scripts (FishSol or a plain .ahk), kept in fishing_paths.json and walked by the
//! Fisher. The file is read again on every walk.
use crate::fishing::{self, Fisher, Move, Route};
use crate::log::SETTINGS_DIR;
use crate::util::{mono, write_swap, Halt, R};
use crate::{game, input};
use anyhow::{anyhow, bail};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn file() -> PathBuf {
    SETTINGS_DIR.join("fishing_paths.json")
}

/// Has the player imported a walk?
pub fn imported() -> bool {
    file().exists()
}

fn load() -> Map<String, Value> {
    std::fs::read(file())
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn store(d: &Map<String, Value>) -> std::io::Result<()> {
    write_swap(&file(), &serde_json::to_vec_pretty(d)?)
}

// ================================================================ the saved walks
/// Hand-written `<walk>_steps`: [{"key", "hold", "gap"=0.075}] as raw events, one key at a time.
fn steps(v: Option<&Value>) -> Vec<Value> {
    let (mut out, mut t) = (Vec::new(), 0.0);
    for s in v.and_then(Value::as_array).into_iter().flatten() {
        let key = s.get("key").and_then(Value::as_str).unwrap_or("").trim().to_lowercase();
        let hold = crate::cfg::num_of(s.get("hold")).unwrap_or(0.0).max(0.0);
        let gap = crate::cfg::num_of(s.get("gap")).unwrap_or(0.075).clamp(0.0, 10.0);
        if !key.is_empty() {
            out.push(json!({"t": t, "type": "key_down", "key": key}));
            out.push(json!({"t": t + hold, "type": "key_up", "key": key}));
            t += hold + gap;
        }
    }
    out
}

/// `<base>_steps` (expanded) wins over the raw `<base>` events.
fn raw(d: &Map<String, Value>, base: &str) -> Option<Vec<Value>> {
    let s = steps(d.get(&format!("{base}_steps")));
    if !s.is_empty() {
        return Some(s);
    }
    d.get(base)?.as_array().cloned()
}

/// Raw events as a route starting at its first key. Mouse moves and unknown keys are dropped.
fn route(events: Option<Vec<Value>>) -> Option<Route> {
    let mut out: Route = events?
        .iter()
        .filter_map(|e| {
            let key = match e.get("key")?.as_str()?.to_lowercase() {
                k if k == "space" => " ".to_string(),
                k => k,
            };
            let down = match e.get("type")?.as_str()? {
                "key_down" => true,
                "key_up" => false,
                _ => return None,
            };
            input::known_key(&key).then_some(Move { t: crate::cfg::num_of(e.get("t")).unwrap_or(0.0), down, key })
        })
        .collect();
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    let first = out.first()?.t;
    out.iter_mut().for_each(|m| m.t -= first);
    Some(out)
}

struct Plan {
    continuous: bool,
    fish: Option<Route>,
    sell: Option<Route>,
    back: Option<Route>,
    from_spot: bool,
}

/// fishing_paths.json as routes, or None (no import).
fn walks() -> Option<Plan> {
    let d = load();
    let (fish, sell) = (route(raw(&d, "walk_to_fish")), route(raw(&d, "walk_to_sell_fish")));
    let first = d.get("sell_paths").and_then(Value::as_array).and_then(|a| a.iter().find(|x| x.is_object()));
    let back = route(first.and_then(|p| p.get("walk_to_fish")).and_then(Value::as_array).cloned());
    if fish.is_none() && sell.is_none() {
        return None;
    }
    let from_spot = d.get("sell_from_spot").and_then(Value::as_bool).unwrap_or(false);
    // older files: infer from shape (FishSol has no sell_paths)
    let whole = d.get("continuous_path").map_or(!d.contains_key("sell_paths") && !from_spot, |v| v.as_bool().unwrap_or(false));
    Some(Plan { continuous: whole && fish.is_some() && sell.is_some(), fish, sell, back, from_spot })
}

/// continuous: spawn -> shop -> spot. from_spot: fish walk, spot -> shop, sell, back. from_spawn: spawn -> shop, sell,
/// back. fish_only: no selling.
fn shape(p: &Plan) -> Option<&'static str> {
    p.fish.as_ref()?;
    Some(match (&p.sell, p.continuous, p.from_spot) {
        (_, true, _) => "continuous",
        (Some(_), _, true) => "from_spot",
        (Some(_), ..) => "from_spawn",
        _ => "fish_only",
    })
}

fn splice(a: &Route, b: &Route) -> Route {
    let end = a.last().map_or(0.0, |m| m.t);
    a.iter().cloned().chain(b.iter().map(|m| Move { t: m.t + end, ..m.clone() })).collect()
}

/// The Fisher's walk to the spot on the imported routes; its own walks when there are none.
pub fn to_spot(f: &mut Fisher, halt: Halt, selling: bool) -> R<bool> {
    let full = std::mem::take(&mut f.full);
    f.at_spawn = (f.joined)() > f.walked_at; // just joined: no reset before the fish walk
    f.walked_at = mono();
    let mut plan = walks();
    if let Some(p) = plan.as_mut() {
        if p.fish.is_none() && p.sell.is_some() {
            // sell path only: its walk back, else the built-in Flarg -> spot
            p.fish = Some(p.back.clone().unwrap_or_else(|| f.spot_route.clone()));
            p.continuous = true;
        }
    }
    let Some((p, kind)) = plan.and_then(|p| shape(&p).map(|k| (p, k))) else {
        return f.plain_to_spot(halt, selling);
    };
    let fish = p.fish.unwrap_or_default();
    let (shop, spot, then) = match (p.sell, kind) {
        (Some(sell), "continuous") => (sell, fish, None),
        (Some(sell), _) => {
            let shop = if kind == "from_spot" { splice(&fish, &sell) } else { sell };
            let then = if p.back.is_some() { None } else { Some(fish) };
            (shop, p.back.unwrap_or_default(), then)
        }
        (None, _) if f.to_buy.is_some() => (f.shop_route.clone(), Route::new(), Some(fish)),
        (None, _) if full => {
            // full bag, no shop walk imported: the built-in walk sells it
            f.say("walk_to_spot path=builtin why=full_bag_fish_only_import");
            let ok = f.plain_to_spot(halt, selling)?;
            f.full = f.full || !ok; // not sold yet: the next walk tries again
            return Ok(ok);
        }
        _ => {
            f.say("walk_to_spot path=imported shape=fish_only flarg=none");
            crate::points::click("fishingMinigameResultCloseButton", 0.2);
            f.since_sell = 0;
            f.after_sell = false;
            return walk_cast(f, halt, &fish);
        }
    };
    f.say(&format!("walk_to_spot path=imported shape={kind} back={}", if then.is_none() { "walk" } else { "reset" }));
    let own = (std::mem::replace(&mut f.shop_route, shop), std::mem::replace(&mut f.spot_route, spot));
    f.no_cast = then.is_some();
    let ok = f.plain_to_spot(halt, selling);
    (f.shop_route, f.spot_route) = own;
    f.no_cast = false;
    f.at_spawn = false; // it walked (and sold): back to spawn before the fish walk
    match (ok?, then) {
        (true, Some(r)) => walk_cast(f, halt, &r),
        (ok, _) => Ok(ok),
    }
}

/// Reset at spawn (not when just joined), walk to the spot and cast.
fn walk_cast(f: &mut Fisher, halt: Halt, r: &Route) -> R<bool> {
    f.s.at_spot.set(false);
    f.s.zoomed.set(false); // respawn resets the camera
    let fresh = std::mem::take(&mut f.at_spawn);
    if fresh {
        f.say("walk_to_spot reset=skipped why=just_joined");
    }
    if !(fresh || fishing::respawn(halt)?) || !game::align_camera(halt) {
        f.align_failed(halt);
        return Ok(false);
    }
    if !fishing::walk(r, halt)? {
        return Ok(false);
    }
    f.s.at_spot.set(true);
    f.nudged = false;
    if !f.cast(halt, None)? {
        f.s.at_spot.set(false);
        return Ok(false);
    }
    Ok(true)
}

// ================================================================ reading AutoHotkey
/// %keyA% -> a, keySpace/spc -> space.
fn norm_key(raw: &str) -> String {
    let k = raw.trim().to_lowercase();
    let k = if k.starts_with("key") && k.len() > 3 { k[3..].to_string() } else { k };
    if k == "spc" || k == "spacebar" { "space".into() } else { k }
}

/// Send down/up + Sleep as raw timed events, keys held together kept. The clock starts at the first key press.
fn events(lines: &[&str], stop: Option<&Regex>) -> Vec<Value> {
    let (mut out, mut t, mut started) = (Vec::new(), 0.0f64, false);
    let mut held = BTreeSet::new();
    let at = |t: f64| (t * 1000.0).round() / 1000.0;
    for line in lines {
        let s = line.trim();
        if started && stop.map_or(false, |r| r.is_match(s)) {
            break;
        }
        if let Some(m) = re!(r"(?i)Send\s*,?\s*\{\s*%?(\w+)%?\s+down\s*\}").captures(s) {
            let key = norm_key(&m[1]);
            out.push(json!({"t": at(t), "type": "key_down", "key": key}));
            held.insert(key);
            started = true;
        } else if let Some(m) = re!(r"(?i)Send\s*,?\s*\{\s*%?(\w+)%?\s+up\s*\}").captures(s) {
            if started {
                let key = norm_key(&m[1]);
                out.push(json!({"t": at(t), "type": "key_up", "key": key}));
                held.remove(&key);
            }
        } else if let Some(m) = re!(r"(?i)^\s*Sleep\s*,?\s*(\d+)").captures(s) {
            if started {
                t += m[1].parse::<f64>().unwrap_or(0.0) / 1000.0;
            }
        }
    }
    for key in held {
        out.push(json!({"t": at(t), "type": "key_up", "key": key}));
    }
    out
}

// Markers are the word alone on the line, so "; shop to fish location" is not one.
fn sell_mark(l: &str) -> bool {
    re!(r"(?i)^\s*;+\s*=*\s*sell\s*=*\s*$").is_match(l)
}
fn fish_mark(l: &str) -> bool {
    re!(r"(?i)^\s*;+\s*=*\s*fish\s*=*\s*$").is_match(l)
}
fn shop_mark(l: &str) -> bool {
    re!(r"(?i)^\s*;+\s*=*\s*shop\s*=*\s*$").is_match(l)
}
fn path_mark(l: &str) -> Option<String> {
    re!(r"(?i)^\s*;+\s*=*\s*path\b[:\s=]*(.*?)\s*=*\s*$").captures(l).map(|m| m[1].trim().to_string())
}

struct Parsed {
    fish: Option<Vec<Value>>,
    sell_paths: Vec<Value>,
    notes: Vec<String>,
}

fn split_at<'a, 'b>(l: &'b [&'a str], mark: fn(&str) -> bool) -> Option<(&'b [&'a str], &'b [&'a str])> {
    let i = l.iter().position(|x| mark(x))?;
    Some((&l[..i], &l[i + 1..]))
}

/// A plain .ahk: `; PATH Fish` / `; PATH Shop` sections, `; SELL`, `; SHOP`, `; FISH` markers, else one fish walk.
fn parse(text: &str) -> Parsed {
    let mut sections: Vec<(String, Vec<&str>)> = vec![(String::new(), Vec::new())];
    for line in text.lines() {
        if let Some(name) = path_mark(line) {
            sections.push((name, Vec::new()));
        } else if !line.trim().starts_with(';') || sell_mark(line) || fish_mark(line) || shop_mark(line) {
            if let Some(s) = sections.last_mut() {
                s.1.push(line);
            }
        }
    }
    sections.retain(|s| s.1.iter().any(|l| !l.trim().is_empty()));
    let mut p = Parsed { fish: None, sell_paths: Vec::new(), notes: Vec::new() };
    let some = |v: Vec<Value>| (!v.is_empty()).then_some(v);
    for (i, (name, lines)) in sections.iter().enumerate() {
        let label = if name.is_empty() { format!("path {}", i + 1) } else { name.clone() };
        let kind = name.to_lowercase();
        let shop = |p: &Parsed, to: Vec<Value>, back: Vec<Value>, from_spot: bool| {
            let n = if name.is_empty() { format!("Shop {}", p.sell_paths.len() + 1) } else { name.clone() };
            let mut v = json!({"name": n, "walk_to_sell": to, "walk_to_fish": some(back)});
            if from_spot {
                v["from_spot"] = json!(true);
            }
            v
        };
        let nothing = format!("'{label}': no Send/Sleep movement found - skipped.");
        if let Some((pre, rest)) = split_at(lines, shop_mark) {
            // sell first, then walk to the spot; moves before the marker are a separate fish walk
            let (to, back) = split_at(rest, fish_mark).unwrap_or((rest, &[]));
            p.fish = p.fish.take().or_else(|| some(events(pre, None)));
            match some(events(to, None)) {
                Some(to) => p.sell_paths.push(shop(&p, to, events(back, None), false)),
                None => p.notes.push(format!("'{label}': no movement after its ; SHOP marker - skipped.")),
            }
            continue;
        }
        if let Some((pre, post)) = split_at(lines, fish_mark) {
            // spawn -> spot, then spot -> shop
            let walk = some(events(pre, None));
            let had = walk.is_some();
            if p.fish.is_some() && had {
                p.notes.push(format!("'{label}': a Fish walk was already found - its spawn walk is skipped."));
            }
            p.fish = p.fish.take().or(walk);
            let (to, back) = split_at(post, sell_mark).unwrap_or((post, &[]));
            match some(events(to, None)) {
                Some(to) => p.sell_paths.push(shop(&p, to, events(back, None), true)),
                None if !had => p.notes.push(nothing),
                _ => {}
            }
            continue;
        }
        let split = split_at(lines, sell_mark);
        let is_fish = kind.starts_with("fish");
        if is_fish || split.is_none() && !kind.starts_with("shop") && !kind.starts_with("sell") {
            match some(events(lines, None)) {
                None => p.notes.push(nothing),
                Some(e) if p.fish.is_none() => p.fish = Some(e),
                _ => p.notes.push(format!("'{label}': a Fish walk was already found - section skipped.")),
            }
            continue;
        }
        let (to, back) = split.unwrap_or((lines, &[]));
        match some(events(to, None)) {
            Some(to) => p.sell_paths.push(shop(&p, to, events(back, None), false)),
            None => p.notes.push(format!("'{label}': no movement to walk to the shop - skipped.")),
        }
    }
    p
}

fn presses(v: Option<&Value>) -> usize {
    v.and_then(Value::as_array).map_or(0, |a| a.iter().filter(|e| e["type"] == "key_down").count())
}

const PATH_KEYS: [&str; 7] = [
    "walk_to_fish", "walk_to_fish_steps", "walk_to_sell_fish", "walk_to_sell_fish_steps", "sell_paths", "sell_from_spot",
    "continuous_path",
];

type Import = (Map<String, Value>, Vec<String>);

fn import_plain(text: &str, name: &str) -> R<Import> {
    let mut p = parse(text);
    let first = p.sell_paths.first().cloned();
    if p.fish.is_none() {
        if let Some(back) = first.as_ref().and_then(|f| f["walk_to_fish"].as_array()) {
            p.fish = Some(back.clone());
            p.notes.push("No fish-walk section; using the first sell route's return leg as the walk to the fishing spot.".into());
        }
    }
    if p.fish.is_none() && first.is_none() {
        bail!("No walkable movement found (no Send {{key Down}}/Sleep lines).");
    }
    let mut d = Map::new();
    if let Some(f) = p.fish {
        d.insert("walk_to_fish".into(), json!(f));
    }
    if let Some(f) = first {
        d.insert("walk_to_sell_fish".into(), f["walk_to_sell"].clone());
        d.insert("sell_from_spot".into(), json!(f["from_spot"] == json!(true)));
        d.insert("sell_paths".into(), json!(p.sell_paths));
    }
    d.insert("_comment".into(), json!(format!("Imported from {name} (plain AHK). Raw timed key events; mouse/camera not replayed.")));
    Ok((d, p.notes))
}

// ---------------------------------------------------------------- FishSol
fn mode_of(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if n.contains("non") && n.contains("vip") {
        "nonvip"
    } else if n.contains("abyssal") {
        "abyssal"
    } else {
        "vip"
    }
}

/// FishSol has one Auto-Sell block per resolution, in a DoMouseMove* subroutine: the one for this monitor.
fn res() -> (&'static str, &'static str) {
    let (w, h) = crate::win::in_dpi(crate::win::REAL, || (crate::win::metric(0), crate::win::metric(1)));
    if (w, h) == (1366, 768) {
        ("1366x768", "DoMouseMove3:")
    } else if h >= 1080 && h < 1440 {
        ("1080p", "DoMouseMove:")
    } else {
        ("1440p", "DoMouseMove2:")
    }
}

/// Lines inside `name() { ... }`, matched by brace counting.
fn func_body<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let Some(m) = Regex::new(&format!(r"{}\s*\(\)\s*\{{", regex::escape(name))).ok().and_then(|r| r.find(text)) else {
        return Vec::new();
    };
    let mut depth = 1;
    let mut end = text.len();
    for (i, c) in text[m.end()..].char_indices() {
        depth += match c {
            '{' => 1,
            '}' => -1,
            _ => 0,
        };
        if depth == 0 {
            end = m.end() + i;
            break;
        }
    }
    text[m.end()..end].lines().collect()
}

/// (walk to the shop, walk back to the spot) of the Auto-Sell block for this pathing mode.
fn autosell(lines: &[&str], mode: &str, start: usize) -> Option<(Vec<Value>, Vec<Value>)> {
    let marker = (start..lines.len()).find(|i| lines[*i].contains("Auto-Sell Pathing"))?;
    let branch = (marker..lines.len().min(marker + 300)).find(|i| {
        re!(r#"(?i)if\s*\(\s*pathingMode\s*=\s*"([^"]+)""#).captures(lines[*i]).map_or(false, |m| mode_of(&m[1]) == mode)
    })? + 1;
    let selling = re!(r"(?i)while\s*\(\s*loopCount");
    let next = re!(r"(?i)else\s+if\s*\(\s*pathingMode");
    let end = lines.len().min(branch + 140);
    let to = events(&lines[branch..end], Some(selling));
    let back = (branch..end).find(|i| selling.is_match(lines[*i])).map_or(Vec::new(), |w| {
        // past the sell loop's body; its brace may sit on the next line
        let count = |l: &str| l.matches('{').count() as i32 - l.matches('}').count() as i32;
        let mut j = w + 1;
        if let Some(open) = (w..lines.len().min(w + 4)).find(|i| lines[*i].contains('{')) {
            let mut depth = count(lines[open]);
            j = open + 1;
            while j < lines.len() && depth > 0 {
                depth += count(lines[j]);
                j += 1;
            }
        }
        events(&lines[j.min(lines.len())..lines.len().min(j + 40)], Some(next))
    });
    Some((to, back))
}

fn import_fishsol(text: &str, name: &str) -> R<Import> {
    let mode = re!(r#"pathingMode\s*:=\s*"([^"]+)""#).captures(text).map_or("vip", |m| mode_of(&m[1]));
    let (res, label) = res();
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.trim() == label).unwrap_or(0);
    let (sell, mut fish) = autosell(&lines, mode, start).unwrap_or_default();
    if sell.is_empty() {
        bail!("No Auto-Sell Pathing walk found. Is this a FishSol 1.9.5 .ahk?");
    }
    if fish.is_empty() {
        let own = match mode {
            "nonvip" => "RunSnowmanPathingNonVip",
            "abyssal" => "RunSnowmanPathingAbyssal",
            _ => "RunSnowmanPathingVip",
        };
        let mut body = func_body(text, own);
        if body.is_empty() {
            body = func_body(text, "RunSnowmanPathingVip");
        }
        fish = events(&body, None);
    }
    let mut d = Map::new();
    let note = format!("Imported from {name} (mode={mode}, res={res}). Raw timed key events; mouse/camera not replayed.");
    let notes = vec![format!("Pathing mode: {mode} (res {res}).")];
    d.insert("_comment".into(), json!(note));
    d.insert("walk_to_fish".into(), json!(fish));
    d.insert("walk_to_sell_fish".into(), json!(sell));
    d.insert("continuous_path".into(), json!(true));
    Ok((d, notes))
}

/// FishSol scripts set pathingMode, anything else is plain AHK. `; PATH` routes after FishSol's code are its sell paths.
fn import_text(text: &str, name: &str) -> R<Import> {
    if !text.contains("pathingMode") {
        return import_plain(text, name);
    }
    let (mut d, notes) = import_fishsol(text, name)?;
    let lines: Vec<&str> = text.lines().collect();
    if let Some(i) = lines.iter().position(|l| path_mark(l).is_some()) {
        let more = parse(&lines[i..].join("\n")).sell_paths;
        if let Some(f) = more.first() {
            d.insert("walk_to_sell_fish".into(), f["walk_to_sell"].clone());
            d.insert("sell_from_spot".into(), json!(f["from_spot"] == json!(true)));
            d.insert("continuous_path".into(), json!(false));
            d.insert("sell_paths".into(), json!(more));
        }
    }
    Ok((d, notes))
}

// ================================================================ the page's two slots
fn part_keys(part: &str) -> R<(&'static [&'static str], &'static str)> {
    match part {
        "fish" => Ok((&PATH_KEYS[..2], "fish_from")),
        "sell" => Ok((&PATH_KEYS[2..], "sell_from")),
        _ => Err(anyhow!("unknown path part")),
    }
}

/// Write the walks, or remove the file once neither is left (the built-in walks again).
fn save(mut d: Map<String, Value>) -> R<()> {
    let some = |v: &Value| v.as_array().map_or(false, |a| !a.is_empty());
    if PATH_KEYS[..5].iter().any(|k| d.get(*k).map_or(false, some)) {
        d.insert("continuous_path".into(), json!(false)); // two separate walks, never spliced as one take
        store(&d)?;
    } else if file().exists() {
        std::fs::remove_file(file())?;
    }
    Ok(())
}

/// One walk from its own .ahk, the other one kept. 'fish' = spawn -> spot; 'sell' = spawn -> shop (-> spot).
pub fn import_part(src: &Path, part: &str) -> R<Value> {
    let (keys, tag) = part_keys(part)?;
    let name = src.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string());
    let mut text = String::from_utf8_lossy(&std::fs::read(src)?).to_string();
    let fishsol = text.contains("pathingMode");
    if fishsol && part == "fish" {
        bail!("A FishSol script walks spawn -> shop -> spot: import it as the sell path");
    }
    if part == "sell" && !fishsol && !text.lines().any(|l| path_mark(l).is_some() || shop_mark(l) || fish_mark(l)) {
        text = format!("; PATH Shop\n{text}"); // a bare walk is the walk to the shop
    }
    let (mut new, notes) = import_text(&text, &name)?;
    if fishsol {
        // its fish walk is the shop -> spot leg of the sell path
        let (to, back) = (new.get("walk_to_sell_fish").cloned(), new.get("walk_to_fish").cloned());
        new.insert("sell_paths".into(), json!([{"name": "FishSol", "walk_to_sell": to, "walk_to_fish": back}]));
        new.insert("sell_from_spot".into(), json!(false));
    }
    let n = presses(new.get(keys[0]));
    if n == 0 {
        bail!("No {part} walk in {name} (no Send {{key Down}} / Sleep lines)");
    }
    let mut d = load();
    d.retain(|k, _| !keys.contains(&k.as_str()) && k != "_comment");
    for k in keys {
        if let Some(v) = new.get(*k) {
            d.insert(k.to_string(), v.clone());
        }
    }
    d.insert(tag.into(), json!(name));
    save(d)?;
    let msg = format!("{} path: {name}, {n} key press{}", crate::util::title_case(part), if n == 1 { "" } else { "es" });
    Ok(json!({"ok": true, "msg": msg, "notes": notes, "status": status()}))
}

pub fn clear_part(part: &str) -> R<Value> {
    let (keys, tag) = part_keys(part)?;
    let mut d = load();
    d.retain(|k, _| !keys.contains(&k.as_str()) && k != tag);
    save(d)?;
    Ok(json!({"ok": true, "status": status()}))
}

pub fn status() -> Value {
    let path = file().display().to_string();
    if !file().exists() {
        return json!({"loaded": false, "path": path});
    }
    let d = load();
    let of = |k: &str| {
        let ev = raw(&d, k).unwrap_or_default();
        let dur = ev.iter().filter_map(|e| e["t"].as_f64()).fold(0.0, f64::max);
        (presses(Some(&json!(ev))), (dur * 10.0).round() / 10.0, !ev.is_empty())
    };
    let (f, s) = (of("walk_to_fish"), of("walk_to_sell_fish"));
    let from = |k: &str, has: bool| {
        d.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).unwrap_or(if has { "imported" } else { "" }).to_string()
    };
    let names: Vec<Value> =
        d.get("sell_paths").and_then(Value::as_array).into_iter().flatten().map(|p| p["name"].clone()).collect();
    json!({"loaded": true, "path": path, "shape": walks().as_ref().and_then(shape), "fish_steps": f.0, "fish_dur": f.1,
           "sell_steps": s.0, "sell_dur": s.1, "paths": names, "fish_from": from("fish_from", f.2),
           "sell_from": from("sell_from", s.2), "comment": d.get("_comment").cloned().unwrap_or(json!(""))})
}
