//! Keep one aura equipped through Aura Storage; the Equip/Unequip button wins over the log.
use crate::clipper::{self, norm};
use crate::game::{self, nap, LIMIT};
use crate::img::Rgb;
use crate::labels::{equip_button, Button};
use crate::util::{mono, now, sleep, Halt, Say, R};
use crate::{difflib, input, ocr, points};

const TRIES: usize = 3;
const EQUIP_WAIT_S: f64 = 10.0; // after Equip; never press twice
const SEARCH: &str = "auraStorageAuraSearchContent";
const BUTTON: &str = "auraStorageAuraEquipButton";

fn cell(i: usize) -> String {
    format!("auraStorageAuraCell[{},{}]", i / 8 + 1, i % 8 + 1)
}

/// The aura `text` means: exact, only one containing it, else closest. None if nothing is close.
pub fn resolve(text: &str) -> Option<String> {
    let want = norm(text);
    if want.is_empty() {
        return None;
    }
    let names = clipper::names();
    if let Some(n) = names.iter().find(|n| norm(n) == want) {
        return Some(n.clone());
    }
    let inside: Vec<&String> = names.iter().filter(|n| norm(n).contains(&want)).collect();
    if inside.len() == 1 && want.len() >= 3 {
        return Some(inside[0].clone());
    }
    let keys: Vec<String> = names.iter().map(|n| norm(n)).collect();
    let close = difflib::closest(&want, &keys, 0.8)?;
    names.iter().find(|n| norm(n) == close).cloned()
}

fn plain(c: char) -> bool {
    (' '..='~').contains(&c)
}

/// `p` with every run of characters the labels don't show as one space.
fn ascii(p: &str) -> String {
    let s: String = p.chars().map(|c| if plain(c) { c } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Exact search (symbols the labels don't show left out), then the loose one for labels with extra letters.
fn search_terms(name: &str) -> Vec<String> {
    let raw: Vec<&str> = name.split('_').collect();
    let parts: Vec<String> = raw.iter().map(|p| ascii(p)).collect();
    let kept: Vec<&str> = parts.iter().filter(|p| !p.is_empty()).map(String::as_str).collect();
    // a part of only symbols: no " : " and no end anchor there, the label still has it
    let joined = if kept.is_empty() { name.to_string() } else { kept.join(" : ") };
    let inner: Vec<String> = raw
        .iter()
        .zip(&parts)
        .filter(|(_, a)| !a.is_empty())
        .map(|(p, _)| {
            let p = p.trim_matches(|c| c == ' ' || !plain(c));
            re!(r"\s*[^\x20-\x7e]+\s*").replace_all(p, "\0").to_string() // a symbol inside the name: anything there
        })
        .collect();
    let inner = if inner.is_empty() { joined.clone() } else { inner.join(" : ") };
    let mut term = game::exact(&inner).replace('\0', ".*");
    let (first, last) = (parts.first().map_or(false, |p| !p.is_empty()), parts.last().map_or(false, |p| !p.is_empty()));
    if !kept.is_empty() {
        if !first {
            term.remove(0);
        }
        if !last {
            term.pop();
        }
    }
    let loose = loose_term(&if first && last { name.replace('_', " : ") } else { joined });
    let mut out = vec![term, loose];
    out.retain(|t| !t.is_empty());
    out.dedup();
    out
}

/// The name without symbols if that still matches, else its longest word.
fn loose_term(name: &str) -> String {
    for keep in [plain as fn(char) -> bool, |c: char| c.is_ascii_alphanumeric() || c == ' '] {
        let s: String = name.chars().map(|c| if keep(c) { c } else { ' ' }).collect();
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if s.len() >= 3 && name.to_lowercase().contains(&s.to_lowercase()) {
            return re!(r"[\^$()%.\[\]*+?-]").replace_all(&s, ".").to_string();
        }
    }
    let mut best = "";
    for w in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if w.len() > best.len() {
            best = w;
        }
    }
    best.to_string()
}

/// What the button says, or None if unsure; never press on None.
fn button() -> Option<Button> {
    let rgb = points::grab(BUTTON)?;
    let ink = lettering(&rgb);
    if let Some(seen) = equip_button(&rgb) {
        if ink.is_none() || ink == Some(seen) {
            return Some(seen); // by look first, OCR only if unsure
        }
    }
    let words = norm(&ocr::text(&if rgb.h < 40 { rgb.zoom(3) } else { rgb }));
    if words.contains("nequip") || words.contains("unequ") {
        return Some(Button::Unequip);
    }
    if words == "equip" {
        return if ink == Some(Button::Unequip) { None } else { Some(Button::Equip) }; // red "Equip" is a misread Unequip
    }
    ink
}

/// Green text is Equip, red Unequip.
fn lettering(rgb: &Rgb) -> Option<Button> {
    let lit = |p: [u8; 3]| crate::img::max3(p) as f64;
    let mid = crate::img::median(&mut rgb.pixels().map(lit).collect::<Vec<_>>());
    let text: Vec<[u8; 3]> = rgb.pixels().filter(|p| lit(*p) > mid + 40.0).collect(); // brighter than the fill
    if text.is_empty() || (text.len() as f64) < 0.02 * (rgb.w * rgb.h) as f64 {
        return None;
    }
    let [r, g, b] = [0, 1, 2].map(|i| text.iter().map(|p| p[i] as f64).sum::<f64>() / text.len() as f64);
    if g > r + 40.0 {
        Some(Button::Equip)
    } else {
        (r > g + 40.0 && r > b + 20.0).then_some(Button::Unequip)
    }
}

/// norm with o and a merged: OCR reads a as o.
fn fold(text: &str) -> String {
    norm(text).replace('o', "a")
}

/// The aura the left panel names, or None.
fn shown() -> Option<String> {
    let (p, info) = (points::get("auraStorageAuraSelectedPreview")?, points::get("auraStorageAuraInfoPanel")?);
    let area = (p.0.min(info.0), p.1.min(info.1), p.2.max(info.2), p.3.max(info.3));
    let img = game::grab(area);
    let k = if img.h < 200 { 3 } else { 1 };
    let all: Vec<(String, f64, f64)> =
        ocr::read(&img.zoom(k)).into_iter().map(|l| (l.text, l.y0 / k as f64, l.y1 / k as f64)).collect();
    let lines: Vec<&str> = all.iter().map(|r| r.0.as_str()).collect();
    let names = clipper::names();
    let keys: Vec<String> = names.iter().map(|n| fold(n)).collect();
    let name_of = |k: &str| keys.iter().rposition(|x| x == k).map(|i| names[i].clone());
    let mid = (p.1 - area.1) as f64 + 0.4 * (p.3 - p.1) as f64; // centre of a one-line name
    let rows: Vec<&(String, f64, f64)> =
        all.iter().filter(|r| (r.1 + r.2) / 2.0 < (p.3 - area.1) as f64 && odds_of(&r.0).is_none()).collect();
    let high = |top: f64, bot: f64, n: f64| mid - (top + bot) / 2.0 > 0.25 * (bot - top) / n;
    // long names wrap: try line pairs, near misses too
    let mut pairs = Vec::new();
    for (i, a) in rows.iter().enumerate() {
        for b in &rows[i + 1..] {
            pairs.push((fold(&format!("{}{}", a.0, b.0)), high(a.1, b.2, 2.0)));
        }
    }
    let single: Vec<(String, bool)> = rows.iter().map(|r| (fold(&r.0), high(r.1, r.2, 1.0))).collect();
    for mut tries in [pairs, single] {
        tries.retain(|t| !t.0.is_empty());
        for (line, high) in &tries {
            if let Some(n) = name_of(line) {
                return odds_check(&n, &lines, *high);
            }
        }
        for (line, high) in &tries {
            if let Some(n) = difflib::closest(line, &keys, 0.8).and_then(name_of) {
                return odds_check(&n, &lines, *high);
            }
        }
    }
    for r in &rows {
        // world text can join in; may be a misread longer name: odds decide
        let f = fold(&r.0);
        if let Some(k) = keys.iter().filter(|k| k.len() >= 4 && f.contains(k.as_str())).max_by_key(|k| k.len()) {
            return odds_check(&name_of(k)?, &lines, true);
        }
    }
    None
}

/// `name`, unless it may be the start of a longer name; the "1 in N" line decides.
fn odds_check(name: &str, lines: &[&str], high: bool) -> Option<String> {
    let (table, key) = (clipper::table(), norm(name));
    let longer: Vec<&String> = table.keys().filter(|k| **k != key && k.starts_with(&key)).collect();
    if longer.is_empty() {
        return Some(name.into());
    }
    let Some(odds) = lines.iter().find_map(|t| odds_of(t)) else { return if high { None } else { Some(name.into()) } };
    if table.get(&key).map(|t| t.0) == Some(odds) {
        return Some(name.into());
    }
    let hit: Vec<&&String> = longer.iter().filter(|k| table[**k].0 == odds).collect();
    match hit.len() {
        0 => Some(name.into()), // odd number fitting no longer name: misread
        1 => clipper::names().into_iter().find(|n| norm(n) == **hit[0]),
        _ => None,
    }
}

/// N from a "1 in N" line, else None.
fn odds_of(line: &str) -> Option<u64> {
    let s: String = line.to_lowercase().split_whitespace().collect();
    let m = re!(r"^[1il|t]?(?:[il1|]n|m)([0-9o][0-9o,.]*)$").captures(&s)?;
    m[1].replace('o', "0").replace([',', '.'], "").parse().ok()
}

/// Click searched cells (minus `skip`) until the panel names `aura`; the cell or None.
fn find(aura: &str, halt: Halt, skip: &[usize]) -> R<Option<usize>> {
    if halt() || !points::click("auraStorageAuraRegularTab", 0.2) {
        return Ok(None);
    }
    for term in search_terms(aura) {
        if !points::click(SEARCH, 0.15) {
            return Ok(None);
        }
        input::type_term(&term, true)?;
        if !nap(0.5, halt) {
            return Ok(None);
        }
        let mut last = String::new();
        for i in (0..16).filter(|i| !skip.contains(i)) {
            // copies and variants share a name
            if halt() || !points::click(&cell(i), 0.2) {
                return Ok(None);
            }
            match shown().map(|n| norm(&n)) {
                Some(n) if n == norm(aura) => return Ok(Some(i)),
                Some(n) if n != last => last = n,
                _ => break, // nothing new named: past the last result
            }
        }
    }
    Ok(None)
}

/// Close Aura Storage, or click its X anyway.
fn shut() {
    if !game::close_inventory(true) {
        points::click("auraStorageAuraCloseButton", 0.2);
        game::rest();
    }
}

/// Equip `aura` through Aura Storage; True once it is on. `logged(since)`: the log says it is on; `other(since)`: it names
/// another one.
pub fn equip(aura: &str, halt: Halt, say: Say, logged: &dyn Fn(f64) -> bool, other: &dyn Fn(f64) -> Option<String>) -> R<bool> {
    if game::take_foreground(5).is_none() {
        return Ok(false);
    }
    let mut wrong = Vec::new();
    for go in 1..=TRIES {
        if halt() {
            return Ok(false);
        }
        if !game::open_by_click("aura_storage", halt) {
            if halt() {
                return Ok(false);
            }
            shut(); // side button toggles: may be open anyway
            say(&format!("WARN aura_storage_open_failed attempt={go}/{TRIES}"));
            continue;
        }
        let Some(at) = find(aura, halt, &wrong)? else {
            shut();
            if halt() {
                return Ok(false);
            }
            say(&format!("WARN aura_not_found aura=\"{aura}\" attempt={go}/{TRIES}"));
            continue;
        };
        let mut state = button();
        for _ in 0..2 {
            // right after joining the button can draw late
            if state.is_some() || !nap(1.0, halt) {
                break;
            }
            state = button();
        }
        let differs = |seen: &Option<String>| seen.as_ref().map_or(false, |n| norm(n) != norm(aura));
        let seen = shown(); // a cell click can land late
        if differs(&seen) {
            wrong.push(at);
            shut();
            say(&format!(
                "WARN aura_cell_mismatch cell={} aura=\"{aura}\" seen=\"{}\" reason=late_click attempt={go}/{TRIES}",
                cell(at),
                seen.unwrap_or_default()
            ));
            continue;
        }
        if state == Some(Button::Unequip) {
            say(&format!("equip_already aura=\"{aura}\" via=button"));
            shut();
            return Ok(true);
        }
        if state.is_none() && game::shut_daily() {
            say("WARN left_open_closed what=\"Daily Rewards\""); // it can pop over it after joining
            state = button();
        }
        if state.is_none() {
            let on = logged(0.0);
            say(&format!(
                "WARN equip_button_unreadable aura=\"{aura}\" log_equipped={on} pressed=false hint=\"odd window shape, press F11\""
            ));
            shut();
            return Ok(on);
        }
        let since = now();
        if !points::click(BUTTON, 0.1) {
            shut();
            return Ok(false);
        }
        let (end, mut how) = (mono() + EQUIP_WAIT_S * LIMIT.get(), None);
        while mono() < end && !halt() {
            if button() == Some(Button::Unequip) {
                how = Some("button");
            } else if logged(since) {
                how = Some("log");
            }
            if how.is_some() {
                break;
            }
            sleep(0.2);
        }
        if how.is_some() && nap(1.0, halt) {
            if let Some(o) = other(since) {
                say(&format!("WARN equip_wrong_aura aura=\"{aura}\" seen=\"{o}\" via=log attempt={go}/{TRIES}"));
                wrong.push(at);
                shut();
                continue;
            }
        }
        let seen = how.and_then(|_| shown()); // panel names what really went on
        if differs(&seen) {
            say(&format!(
                "WARN equip_wrong_aura aura=\"{aura}\" seen=\"{}\" via=panel reason=late_click attempt={go}/{TRIES}",
                seen.unwrap_or_default()
            ));
            wrong.push(at);
            shut();
            continue;
        }
        if let Some(how) = how {
            say(&format!("equip_done aura=\"{aura}\" via={how}"));
            shut();
            return Ok(true);
        }
        if halt() {
            return Ok(false);
        }
        // never press again: the same button takes it off
        say(&format!("WARN equip_pending aura=\"{aura}\" recheck=later"));
        shut();
        return Ok(false);
    }
    if !halt() {
        say(&format!("ERROR equip_failed aura=\"{aura}\" attempts={TRIES}"));
    }
    Ok(false)
}

/// Take `aura` off through Aura Storage (its button reads Unequip while worn); True once it is off.
pub fn unequip(aura: &str, halt: Halt, say: Say) -> R<bool> {
    if game::take_foreground(5).is_none() || !game::open_by_click("aura_storage", halt) {
        return Ok(false);
    }
    let state = find(aura, halt, &[])?.and_then(|_| button());
    if state != Some(Button::Unequip) {
        shut();
        return Ok(state == Some(Button::Equip)); // found and not worn: already off
    }
    let ok = points::click(BUTTON, 0.1);
    let end = mono() + EQUIP_WAIT_S * LIMIT.get();
    while ok && mono() < end && !halt() && button() != Some(Button::Equip) {
        sleep(0.2);
    }
    let off = button() == Some(Button::Equip);
    say(&format!("unequip_{} aura=\"{aura}\"", if off { "done" } else { "unsure" }));
    shut();
    Ok(off)
}
