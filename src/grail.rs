//! Grail of Resonance: the timed walk from spawn (after the Collection camera squaring), look up, offer.
use crate::fishing::{self, Move, Route};
use crate::util::{mono, sleep, Halt, Say, R};
use crate::{crafter, game, input, logs};

// ends pressed into the Grail's base, so a short or long walk stops in the same spot; the step before the river is
// walked into first, then hopped, so a slow or fast walk can't jump early. `heading seconds jumps`
const ROUTE: &str = "\
    h45 3.00; h0 2.65; s 0.05; h270 0.80; s 0.05; h90 0.60; s 0.05; h180 0.07; s 0.05; h0 6.95 0.0; s 0.05; h90 1.60; \
    s 0.05; h0 1.40; h45 0.08; h0 2.60; h45 0.64 0.0,0.1,0.2,0.3,0.4,0.5; s 0.05; \
    h0 2.25 0.0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1.0,1.1,1.2,1.3,1.4,1.5,1.6,1.7,1.8,1.9,2.0,2.1; s 0.05; \
    h270 0.50; s 0.05; h0 1.65 0.0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1.0,1.1,1.2,1.3,1.4,1.5; s 0.15; h90 0.43 0.0; \
    h45 2.00; h135 1.31; s 0.29 0.16; h270 0.25; h180 0.31; s 0.25 0.19; s 0.24 0.0; h135 0.20; s 0.40; s 0.24 0.0; \
    h90 0.50; s 0.40; s 0.11 0.03; h180 0.47; s 0.61; \
    h90 2.80 0.0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1.0,1.1,1.2,1.3,1.4; h0 0.35; s 0.30; h270 0.50; h0 0.30; \
    s 0.18 0.0; h45 0.30; s 0.40; s 0.20 0.0; h45 0.29; s 0.41; s 0.13 0.0; h90 0.60; s 0.40; s 0.22 0.0; h90 0.16; \
    h0 0.40; s 0.24; s 0.19 0.0,0.08; h45 0.45; s 0.40; s 0.18 0.0; h0 0.30; s 0.40; s 0.20 0.0; h45 0.25; s 0.40; \
    h0 0.32 0.0; s 0.47; h0 0.79 0.0; s 0.30; h90 0.64; s 0.12; h270 0.35; h180 0.21; h180 0.19; s 0.60; s 0.22 0.1; \
    h180 0.15 0.07; s 0.38; s 0.22; h45 0.54 0.13,0.43,0.51,0.48; h90 0.34 0.14; h90 0.27; s 0.02; \
    h135 0.21 0.16,0.19; h45 0.54 0.0,0.12; s 0.92; h0 0.87 0.0,0.1,0.2,0.3,0.4,0.5; s 0.30; \
    h270 1.03 0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9; h315 0.62; s 0.30; h180 0.14; h270 0.26; h0 0.20; s 0.15; \
    h270 0.42; h0 0.89; h90 2.20; h0 0.14; h90 0.10; h90 0.60 0.0";

const KEYS: [&str; 8] = ["s", "sa", "a", "wa", "w", "wd", "d", "sd"]; // every 45 degrees
const FLICK: f64 = 0.067; // in-between headings: the two neighbour key sets, half each
const TAP: f64 = 0.05;

/// The walk as key events. k = time scale (no VIP walks slower, 1.25).
fn events(k: f64) -> Route {
    let (mut sets, mut jumps, mut t): (Vec<(f64, &str)>, Vec<(f64, f64)>, f64) = (Vec::new(), Vec::new(), 0.0);
    for leg in ROUTE.split(';') {
        let mut p = leg.split_whitespace();
        let (Some(head), Some(secs)) = (p.next(), p.next()) else { continue };
        let secs = secs.parse::<f64>().unwrap_or(0.0) * k;
        match head.strip_prefix('h').and_then(|h| h.parse::<usize>().ok()) {
            None => sets.push((t, "")),
            Some(h) if h % 45 == 0 => sets.push((t, KEYS[h / 45 % 8])),
            Some(h) => {
                let mut s = t;
                while s < t + secs - 1e-9 {
                    for key in [KEYS[h / 45 % 8], KEYS[(h / 45 + 1) % 8]] {
                        let e = (s + FLICK / 2.0).min(t + secs);
                        if e > s {
                            sets.push((s, key));
                        }
                        s = e;
                    }
                }
            }
        }
        for d in p.next().unwrap_or("").split(',').filter_map(|d| d.parse::<f64>().ok()) {
            jumps.push((t + d * k, t + d * k + TAP));
        }
        t += secs;
    }
    sets.push((t, ""));
    // taps under 0.25 s apart are one held press: held Space jumps again on each landing
    jumps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut merged, mut last): (Vec<(f64, f64)>, f64) = (Vec::new(), -1.0);
    for (s, e) in jumps {
        match merged.last_mut() {
            Some(m) if s - last < 0.25 => m.1 = m.1.max(e),
            _ => merged.push((s, e)),
        }
        last = s;
    }
    let mut out: Route = Vec::new();
    let mut held = "";
    for (tm, want) in sets {
        // keys that stay held across a joint are not pressed again
        for c in held.chars().filter(|c| !want.contains(*c)) {
            out.push(Move { t: tm, down: false, key: c.to_string() });
        }
        for c in want.chars().filter(|c| !held.contains(*c)) {
            out.push(Move { t: tm, down: true, key: c.to_string() });
        }
        held = want;
    }
    for (s, e) in merged {
        out.push(Move { t: s, down: true, key: " ".into() });
        out.push(Move { t: e, down: false, key: " ".into() });
    }
    out.sort_by(|a, b| a.t.total_cmp(&b.t).then(a.down.cmp(&b.down)));
    out
}

/// Squashed item name ('a' reads as 'o') and the biome it can be offered in.
const BIOME_OF: [(&str, &str); 9] = [
    ("windessence", "windy"), ("icicle", "snowy"), ("roinybottle", "rainy"), ("hourgloss", "sandstorm"),
    ("eternolflome", "hell"), ("pieceofstor", "starfall"), ("curruptoine", "corruption"), ("feotherviol", "heaven"), ("null", "null"),
];
/// "Resonance of <word>"; the title alone is enough.
const TITLE_BIOME: [(&str, &str); 8] = [
    ("wind", "windy"), ("frost", "snowy"), ("sea", "rainy"), ("sand", "sandstorm"), ("flame", "hell"), ("star", "starfall"),
    ("corruption", "corruption"), ("darkness", "null"),
];

pub fn squash(s: &str) -> String {
    s.to_lowercase().replace(' ', "").replace('a', "o")
}

/// The (squashed) item a Resonance task line asks for, or None.
pub fn item_for(task: &str) -> Option<&'static str> {
    BIOME_OF.iter().map(|b| b.0).find(|i| game::fuzzy_has(task, i))
}

/// The biome a Resonance quest can be done in: from its title, else its task line. None if unread.
pub fn biome_for(title: &str, task: &str) -> Option<&'static str> {
    let t = game::fold(title);
    let word = t.rsplit("of").next().unwrap_or("");
    if let Some(b) = TITLE_BIOME.iter().find(|b| word.starts_with(&game::fold(b.0))) {
        return Some(b.1);
    }
    let item = item_for(task)?;
    BIOME_OF.iter().find(|b| b.0 == item).map(|b| b.1)
}

/// Is the biome the logs report (e.g. "SAND STORM") the one wanted?
pub fn biome_is(now: &str, biome: &str) -> bool {
    !biome.is_empty() && squash(now) == squash(biome)
}

/// The last biome named in Roblox's newest log: a run started mid-biome hasn't seen it start.
pub fn current_biome() -> String {
    let Some(p) = logs::newest_log() else { return String::new() };
    let from = logs::size(&p).saturating_sub(4 << 20);
    let Ok((data, _)) = logs::read_from(&p, from) else { return String::new() };
    String::from_utf8_lossy(&data).lines().rev().take(4000).find_map(logs::biome_from_line).unwrap_or_default()
}

/// Every key against one start time (no drift), 1 ms timer while walking.
fn play(ev: &Route, halt: Halt) -> R<bool> {
    use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    unsafe { timeBeginPeriod(1) };
    let _end = crate::util::Defer(|| {
        input::release_all(false);
        unsafe { timeEndPeriod(1) };
    });
    let start = mono();
    for m in ev {
        loop {
            let left = start + m.t - mono();
            if left <= 0.0 {
                break;
            }
            if halt() {
                return Ok(false);
            }
            if left > 0.003 {
                sleep((left - 0.002).min(0.05));
            }
        }
        if m.down { input::down(&m.key)? } else { input::up(&m.key)? }
    }
    Ok(true)
}

/// Camera straight up when the walk ends, so a small miss still shows the Offer prompt. The prompt text, or "".
fn look_up() -> String {
    let b = game::client_box(game::ALL);
    input::glide((b.0 + b.2) / 2, (b.1 + b.3) / 2);
    input::button(true, true);
    for _ in 0..30 {
        input::nudge(0, 50);
        sleep(0.02);
    }
    input::button(true, false);
    game::paced(0.6);
    for _ in 0..4 {
        let seen = prompt();
        if !seen.is_empty() {
            return seen;
        }
        game::paced(0.5);
    }
    String::new()
}

/// The Offer prompt's text (e.g. "x1 Hour Glass required Offer"), "" if not in sight.
fn prompt() -> String {
    let text = crafter::read_box(game::client_box((0.15, 0.15, 0.85, 0.85))).into_iter().map(|r| r.0).collect::<Vec<_>>().join(" ");
    if game::fuzzy_has(&text, "required") { text } else { String::new() }
}

/// The prompt names `item`, or another item of the same biome (screen reads mangle names).
fn same_biome(seen: &str, item: &str) -> bool {
    let s = squash(seen);
    if game::fuzzy_has(seen, item) || game::fuzzy_has(&s, item) {
        return true;
    }
    let of = |k: &str| BIOME_OF.iter().find(|b| b.0 == k).map(|b| b.1);
    BIOME_OF.iter().find(|b| game::fuzzy_has(&s, b.0)).map_or(false, |b| Some(b.1) == of(item))
}

/// Walk to the Grail and offer. True once the prompt (naming `item`, if given) was seen and E pressed.
pub fn offer(halt: Halt, say: Say, item: &str, tries: u32, vip: bool) -> R<bool> {
    let ev = events(if vip { 1.0 } else { 1.25 });
    for go in 1..=tries {
        if halt() || !(fishing::respawn(halt)? && game::align_camera(halt)) {
            return Ok(false);
        }
        game::paced(0.5);
        if !play(&ev, halt)? {
            return Ok(false);
        }
        game::paced(0.8);
        let seen = look_up();
        if halt() {
            return Ok(false); // e.g. the biome ended while looking
        }
        if !seen.is_empty() && (item.is_empty() || same_biome(&seen, item)) {
            input::interact()?;
            game::paced(2.0);
            say(&format!("grail_offered prompt=\"{seen}\""));
            return Ok(true);
        }
        say(&format!("WARN grail_no_prompt seen=\"{seen}\" want=\"{item}\" attempt={go}/{tries}"));
    }
    Ok(false)
}
