//! Auto merchant: teleport to it when it arrives, read its shop off the screen, buy what's on the list.
use crate::img::{Mask, Rgb};
use crate::points::{self, Choice};
use crate::util::{mono, sleep, title_case, Halt, Say, R};
use crate::{difflib, game, input, ocr};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const KNOWN_ITEMS: [&str; 31] = [
    "Void Coin", "Lucky Penny", "Gear A", "Gear B", "Mixed Potion", "Lucky Potion", "Lucky Potion L", "Lucky Potion XL",
    "Speed Potion", "Speed Potion L", "Speed Potion XL", "Fortune Spoid I", "Fortune Spoid II", "Fortune Spoid III",
    "Random Potion Sack", "Stella's Star", "Stella's Candle", "Rune of Wind", "Rune of Frost", "Rune of Rainstorm",
    "Rune of Hell", "Rune of Galaxy", "Rune of Corruption", "Rune of Nothing", "Rune of Everything", "Strange Potion I",
    "Strange Potion II", "Oblivion Potion", "Potion of Bound", "Merchant Tracker", "Heavenly Potion",
];
/// Every item a merchant can sell.
pub fn known() -> impl Iterator<Item = &'static str> {
    KNOWN_ITEMS.iter().copied()
}

const MARI: [&str; 14] = [
    "Void Coin", "Lucky Penny", "Mixed Potion", "Lucky Potion", "Lucky Potion L", "Lucky Potion XL", "Speed Potion",
    "Speed Potion L", "Speed Potion XL", "Fortune Spoid I", "Fortune Spoid II", "Fortune Spoid III", "Gear A", "Gear B",
];

/// merchant: {preset: items}; a preset replaces the list.
pub fn presets() -> Value {
    let runes: Vec<&str> = known().filter(|n| n.starts_with("Rune of")).collect();
    let mut jester: Vec<&str> = known().filter(|n| !MARI.contains(n)).collect();
    jester.extend(["Lucky Potion", "Speed Potion"]);
    json!({
        "Mari": {
            "Rare": ["Void Coin", "Lucky Penny"],
            "Luck": ["Void Coin", "Lucky Penny", "Lucky Potion L", "Lucky Potion XL", "Fortune Spoid I", "Fortune Spoid II",
                     "Fortune Spoid III", "Mixed Potion"],
            "Everything": MARI,
        },
        "Jester": {
            "Rare": ["Oblivion Potion", "Heavenly Potion", "Potion of Bound", "Rune of Everything", "Rune of Nothing",
                     "Merchant Tracker"],
            "Runes": runes,
            "Everything": jester,
        },
    })
}

const SLOTS: usize = 5;
const TELEPORT_S: f64 = 3.0; // after Use, until in talk range
const SHOP_WAIT_S: f64 = 8.0; // dialogue slides off, fade out and back
const MESSAGE: (f64, f64, f64, f64) = (0.275, 0.835, 0.725, 0.865); // answer line: green bought, red errors

/// What a merchant is to sell us: name -> amount, None means all of them.
pub type Wanted = Vec<(String, Option<u32>)>;

/// "Void Coin x5" per line.
pub fn wanted_from_text(text: &str) -> Wanted {
    let mut out: Wanted = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some(m) = re!(r"(?i)^(.*?)\s*(?:[x×]\s*(\d+)|\s(\d+))?$").captures(line) else { continue };
        let name = m[1].trim();
        if name.is_empty() {
            continue;
        }
        let n = m.get(2).or(m.get(3)).and_then(|n| n.as_str().parse().ok());
        match out.iter_mut().find(|w| w.0 == name) {
            Some(w) => w.1 = n,
            None => out.push((name.into(), n)),
        }
    }
    out
}

fn clean(text: &str) -> String {
    let mut t = text.to_lowercase().replace('1', "i").replace('a', "o"); // shop font: I reads as 1, a as o
    for r in ["common", "uncommon", "rore", "epic", "legendory", "mythicol"] {
        t = t.replace(r, "");
    }
    let t = re!(r"[^a-z ]").replace_all(&t, "");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How many I's follow `base` (OCR reads II as 11, ll or Il), or None.
fn numeral(raw: &str, base: &str) -> Option<usize> {
    let t = raw.to_lowercase();
    let i = t.rfind(base)?;
    // 'lle' is II + junk
    let m = crate::fre!(r"^[\s.:-]*([1il|]{1,3})(?![a-z]{2})").captures(&t[i + base.len()..]).ok()??;
    Some(m[1].len())
}

/// The item a slot's text names, or the closest one (0.8+). I, II and III get counted separately.
pub fn identify<'a>(raw: &str, names: &[&'a str]) -> Option<&'a str> {
    let text = clean(raw);
    if text.is_empty() {
        return None;
    }
    let name = closest(&text, names)?;
    if let Some(m) = re!(r"^(.*\S)\s+(I{1,3})$").captures(name) {
        let base = m[1].split_whitespace().last().unwrap_or("").to_lowercase();
        let n = numeral(raw, &base);
        if n.is_none() && raw.to_lowercase().contains(&base) {
            return None; // numeral lost: I, II, III look alike
        }
        let n = n.unwrap_or(0);
        for k in [n, n.saturating_sub(1)] {
            // title's | read as one more I
            if k > 0 {
                let want = format!("{} {}", &m[1], "I".repeat(k));
                if let Some(x) = names.iter().find(|x| **x == want) {
                    return Some(x);
                }
            }
        }
    }
    Some(name)
}

/// A buy-list entry as the shop names it: 'strange potion 2' -> 'Strange Potion II'.
pub fn list_name(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = re!(r"\s([123])$")
        .replace(&name, |m: &regex::Captures| format!(" {}", "I".repeat(m[1].parse().unwrap_or(1))))
        .to_string();
    let all: Vec<&str> = known().collect();
    identify(&name, &all).map(String::from).unwrap_or(name)
}

fn closest<'a>(text: &str, names: &[&'a str]) -> Option<&'a str> {
    let mut sorted: Vec<&str> = names.iter().copied().filter(|n| !n.is_empty()).collect();
    sorted.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let t = text.replace(' ', "");
    let (mut best, mut score) = (None, 0.0);
    for name in sorted {
        let c = clean(name).replace(' ', "");
        if !c.is_empty() && t.contains(&c) {
            return Some(name);
        }
        // title may run into a misread rarity: match the start too
        let r = difflib::ratio(&c, &t).max(difflib::ratio(&c, &t[..c.len().min(t.len())]));
        if r > score {
            (best, score) = (Some(name), r);
        }
    }
    best.filter(|_| score >= 0.8)
}

/// Each line on its own first, then all together.
fn identify_lines<'a>(lines: &[String], names: &[&'a str]) -> Option<&'a str> {
    lines.iter().find_map(|l| identify(l, names)).or_else(|| if lines.len() > 1 { identify(&lines.join(" "), names) } else { None })
}

/// Twice the size by default: numerals are lost far less often then.
fn read_slot(i: usize, scale: usize) -> Vec<String> {
    points::grab(&format!("merchantShopItem[{i}]")).map_or(Vec::new(), |r| ocr::lines(&if scale > 1 { r.zoom(scale) } else { r }))
}

/// Read a slot's name whole, at 2x then 1x.
fn slot_item<'a>(i: usize, names: &[&'a str]) -> Option<&'a str> {
    for scale in [2, 1] {
        let lines = read_slot(i, scale);
        let item = identify(&lines.join(" "), names).or_else(|| identify_lines(&lines, names));
        if item.is_some() || lines.is_empty() {
            return item;
        }
    }
    None
}

/// Why the last visit failed.
pub static WHY: Mutex<String> = Mutex::new(String::new());

fn failed(reason: &str, say: Say) -> bool {
    *WHY.lock() = reason.into();
    say(&format!("WARN step_failed reason=\"{reason}\""));
    false
}

pub fn shut_inventory() {
    if !game::close_inventory(true) && !game::sees_windows() {
        points::click("inventoryInvClose", 0.2); // unrecognised size: click its X anyway
        game::rest();
    }
}

/// Search the Inventory for `term` and Use it, only if a result has the item's name colour.
pub fn use_item(term: &str, halt: Halt, say: Say) -> R<bool> {
    let what = title_case(term);
    let fail = |why: &str| Ok(!halt() && failed(why, say));
    if game::take_foreground(5).is_none() {
        return Ok(failed("Roblox would not come to the front", say));
    }
    if !game::open_by_click("inventory", halt) {
        return fail("The Inventory did not open");
    }
    if halt() || !points::click("inventoryItemsTab", 0.4) {
        return fail("The Items tab could not be clicked");
    }
    let Some(slot) = game::search_item(term, say, halt)? else {
        let seen = game::inventory_shown();
        shut_inventory();
        return if seen {
            fail(&format!("No {what} found in the Inventory (none left, or the search failed)"))
        } else {
            fail("The Inventory went off screen (a cutscene?)")
        };
    };
    if halt() || !game::press_use(slot, 0.4, halt)? {
        shut_inventory();
        return fail(&format!("The {what} was found but Use did not take"));
    }
    shut_inventory();
    Ok(true)
}

/// Use a Merchant Teleporter, then close the Inventory again (it can pop back up at the merchant).
pub fn teleport(halt: Halt, say: Say) -> R<bool> {
    if !(use_item("merchant teleporter", halt, say)? && game::nap(TELEPORT_S, halt)) {
        return Ok(false);
    }
    points::click("inventoryInvClose", 0.3);
    game::rest();
    Ok(!halt())
}

fn an_item_reads() -> bool {
    let all: Vec<&str> = known().collect();
    [1, SLOTS].iter().any(|i| slot_item(*i, &all).is_some())
}

/// Purchase showing and no choices left (or an item reads): the shop is open.
fn shop_up() -> bool {
    lit("merchantShopPurchaseButton") && (!points::dialogue_up() || an_item_reads())
}

/// Where the choice saying Shop is, read off the choices row. `at` if nothing reads, None if no Shop.
fn shop_spot(at: (i32, i32)) -> Option<(i32, i32)> {
    let Some(b) = points::get("dialogueChoicesFrame") else { return Some(at) };
    let got = ocr::read(&game::grab(b));
    for l in &got {
        if re!(r"(?i)s[hn][o0a]p|open").is_match(&l.text) {
            return Some((b.0 + l.cx() as i32, b.1 + l.cy() as i32));
        }
    }
    got.is_empty().then_some(at)
}

/// Hover, then a held click: a busy PC drops quick ones.
pub fn press(at: (i32, i32), slow: f64) -> bool {
    if game::take_foreground(5).is_none() {
        return false;
    }
    input::glide_for(at.0, at.1, 0.15 * slow, input::GLIDE_S);
    if !input::button(false, true) {
        return false;
    }
    sleep(0.05 * slow);
    input::button(false, false);
    true
}

/// True once the choices leave (a taken click clears them at once; a busy PC draws it late).
fn gone(seconds: f64, halt: Halt) -> bool {
    let end = mono() + seconds * game::LIMIT.get();
    while points::dialogue_up() {
        if mono() > end || !game::nap(0.1, halt) {
            return false;
        }
    }
    true
}

/// Talk, skip the text, click the green Open Shop choice. Each try slower than the last, four tries.
pub fn open_shop(halt: Halt, say: Say) -> R<bool> {
    let mut lost = 0;
    for go in 1..5 {
        let slow = go as f64;
        if halt() {
            return Ok(false);
        }
        if go > 1 && shop_up() {
            return Ok(true); // a late click opened it after all
        }
        if go == 1 || !points::dialogue_up() {
            // first E always: scenery can look like the choices
            input::down("e")?;
            sleep(0.1);
            input::up("e")?;
            if !game::nap(slow, halt) {
                return Ok(false);
            }
        }
        for _ in 0..3 {
            if points::dialogue_up() {
                break; // choices up: a click could pick one
            }
            points::click("dialogueSkipDialogue", 0.3);
        }
        if !game::nap(0.8 * slow, halt) {
            return Ok(false);
        }
        let mut at = if points::dialogue_up() { points::choice(Choice::Green) } else { None };
        if let (Some(a), true) = (at, lost > 0) {
            // a lost click: was it really Shop?
            at = shop_spot(a);
            if at.is_none() {
                say(&format!("WARN open_shop_wrong_choice attempt={go}/4"));
                points::leave_dialogue(false);
                continue;
            }
        }
        let Some(at) = at else {
            say(&format!("WARN open_shop_choice_missing attempt={go}/4"));
            continue;
        };
        press(at, game::LIMIT.get() * slow);
        if !gone(1.5 * slow, halt) {
            if halt() {
                return Ok(false);
            }
            if shop_up() {
                return Ok(true); // opened under something that looks like choices
            }
            lost += 1;
            say(&format!("WARN open_shop_click_lost attempt={go}/4"));
            continue;
        }
        points::leave_dialogue(false);
        return Ok(game::nap(0.5, halt));
    }
    Ok(if lost > 0 {
        failed(&format!("Open Shop was clicked {lost} times but the shop never opened"), say)
    } else {
        failed(
            "Pressed E 4 times but the Open Shop choice never came up (the teleport missed, the merchant left, or it was \
             too far away)",
            say,
        )
    })
}

/// slot -> item once the shop has faded in, with a second look at the rest.
fn read_shop(names: &[&str], halt: Halt) -> BTreeMap<usize, String> {
    let end = mono() + SHOP_WAIT_S * game::LIMIT.get();
    let mut k = 0;
    while slot_item(k % SLOTS + 1, names).is_none() {
        // shows 1-3 s after Shop
        k += 1;
        if mono() > end || !game::nap(0.1, halt) {
            break;
        }
    }
    let mut found = BTreeMap::new();
    if !game::nap(0.6, halt) {
        return found; // rest of the fade from black
    }
    for _ in 0..2 {
        for i in 1..=SLOTS {
            if found.contains_key(&i) || halt() {
                continue;
            }
            if let Some(item) = slot_item(i, names) {
                found.insert(i, item.to_string());
            }
        }
        if found.len() == SLOTS || !game::nap(0.3, halt) {
            break;
        }
    }
    found
}

/// The name in the panel's 'Name | Tier'. The | can be glued onto the name as I, l, 1 or T.
fn title(lines: &[String]) -> String {
    let text = lines.join(" ");
    let Some(m) = re!(r"(?i)(?:un)?c[o0]mm[o0]n|r[ao]re|ep[il1]c|legend[ao]ry|myth[il1]c[ao]l").find(&text) else { return text };
    let name = re!(r"[^\w\s|]").replace_all(&text[..m.start()], "").trim_end().to_string(); // - and . get added too
    match name.chars().last() {
        Some('|' | 'I' | '1' | 'T') => name[..name.len() - 1].to_string(),
        _ => name,
    }
}

/// What the detail panel says is picked (what Purchase would buy), and what was read.
fn selected<'a>(names: &[&'a str], scale: usize) -> (Option<&'a str>, String) {
    let Some(img) = points::grab("merchantShopproductDetailPanel").filter(|i| !i.is_empty()) else { return (None, String::new()) };
    let img = img.crop(0, 0, img.w as i32, (img.h as i32 * 3 / 10).max(1));
    let lines = ocr::lines(&if scale > 1 { img.zoom(scale) } else { img });
    (identify(&title(&lines), names).or_else(|| identify_lines(&lines, names)), lines.join(" / "))
}

/// A shop button's white text is showing, with no dark veil over it.
fn lit(name: &str) -> bool {
    points::grab(name).map_or(false, |r| !r.is_empty() && r.share(|p| crate::img::min3(p) > 200) >= 0.01)
}

/// The answer line's green and red text pixels. The newest line sits mid-band.
fn answer_band() -> (Rgb, Mask, Mask) {
    let rgb = game::grab(game::client_box(MESSAGE));
    let g = rgb.mask(|[r, g, b]| g > 200 && r < 120 && b < 120);
    let r = rgb.mask(|[r, g, b]| r > 200 && g < 120 && b < 120);
    (rgb, g, r)
}

fn wait(test: &dyn Fn() -> bool, seconds: f64, halt: Halt) -> bool {
    let end = mono() + seconds * game::LIMIT.get();
    while !test() {
        if halt() || mono() > end {
            return false;
        }
        sleep(0.1);
    }
    true
}

/// Pixels of `a` that were not in `b`, in rows y0..y1.
fn fresh(a: &Mask, b: &Mask, y0: usize, y1: usize) -> usize {
    if (a.w, a.h) != (b.w, b.h) {
        return a.count();
    }
    (y0 * a.w..y1 * a.w).filter(|&i| a.data[i] && !b.data[i]).count()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    Good,
    Sold,
    Poor,
    Limit,
    Error,
}

/// Wait for a new answer line.
fn answer(before: &(Rgb, Mask, Mask), halt: Halt) -> Option<Answer> {
    let (_, g0, r0) = before;
    let (start, mut idle) = (mono(), 0);
    let base = 20.0 + 0.05 * (g0.count() + r0.count()) as f64;
    loop {
        let (_, g, r) = answer_band();
        if (fresh(&g, g0, 0, g.h) + fresh(&r, r0, 0, r.h)) as f64 > base {
            break;
        }
        let (late, k) = (mono() - start, game::LIMIT.get());
        idle = if late > k && lit("merchantShopPurchaseButton") { idle + 1 } else { 0 };
        if idle >= 2 || late > 6.0 * k || halt() {
            return None; // no veil either: click lost
        }
        sleep(0.1);
    }
    if !game::nap(0.35, halt) {
        return None;
    }
    let (rgb, g, r) = answer_band();
    let (a, b) = (rgb.h / 10, rgb.h * 9 / 10);
    let read = ocr::lines(&rgb.crop(0, a as i32, rgb.w as i32, b as i32)).concat().to_lowercase();
    let text = re!(r"[^a-z]").replace_all(&read, "").replace('a', "o");
    use Answer::*;
    for (word, kind) in [("error", Error), ("internol", Error), ("ldout", Sold), ("enou", Poor), ("dont", Poor), ("lreody", Limit), ("purch", Good)] {
        if text.contains(word) {
            return Some(kind);
        }
    }
    Some(if fresh(&g, g0, a, b) > fresh(&r, r0, a, b) { Good } else { Error })
}

/// Set the amount (None = Set to Max), Purchase, read the answer.
fn purchase(amount: Option<u32>, halt: Halt) -> R<Option<Answer>> {
    if !wait(&|| lit("merchantShopPurchaseButton"), 8.0, halt) {
        return Ok(None); // still loading, or buying the last one
    }
    match amount {
        None => {
            points::click("merchantShopSetToMaxButton", 0.15);
        }
        Some(n) => {
            points::click("merchantShopPurchaseAmountBox", 0.15);
            for key in ["backspace", "delete"] {
                for _ in 0..4 {
                    input::tap_for(key, 0.01, 0.01)?; // clears on focus; few digits at most
                }
            }
            input::type_term(&n.to_string(), false)?;
        }
    }
    let before = answer_band();
    if halt() || !points::click("merchantShopPurchaseButton", 0.3) {
        return Ok(None);
    }
    Ok(answer(&before, halt))
}

/// The amount box after Set to Max: the stock left. Its 1 can read as 7: the smaller wins.
fn box_number() -> u32 {
    let Some(img) = points::grab("merchantShopPurchaseAmountBox").filter(|i| !i.is_empty()) else { return 0 };
    let num = |i: &Rgb| -> Option<u32> { re!(r"\D").replace_all(&ocr::lines(i).concat().replace('O', "0"), "").parse().ok() };
    [num(&img), num(&img.zoom(2))].into_iter().flatten().min().unwrap_or(0)
}

/// Pick the slot, set the amount, Purchase. Checks the panel first: a lost click would buy the last pick.
fn buy(slot: usize, item: &str, amount: Option<u32>, names: &[&str], halt: Halt, say: Say) -> R<bool> {
    if halt() {
        return Ok(false);
    }
    let button = format!("merchantShopItem[{slot}]");
    if !points::click(&button, 0.2) {
        say(&format!("WARN buy_skipped item=\"{item}\" slot={slot} reason=slot_click_failed"));
        return Ok(false);
    }
    let mut shown = (None, String::new());
    for k in 0..3 {
        shown = selected(names, 1 + k % 2); // 1x and 2x misread different numerals
        if shown.0 == Some(item) || halt() {
            break;
        }
        points::click(&button, 0.3);
    }
    if shown.0 != Some(item) {
        game::screenshot("shop_pick.png");
        let read: String = shown.1.replace('"', "'").chars().take(120).collect();
        say(&format!("WARN buy_skipped item=\"{item}\" slot={slot} reason=wrong_pick shown=\"{}\" read=\"{read}\" shot=shop_pick.png",
                     shown.0.unwrap_or("unreadable")));
        return Ok(false);
    }
    const MANY: u32 = 1_000_000;
    let (mut n, mut left, mut retries, mut bought) = (amount, amount, 1, false); // left: to buy, None = all
    while !halt() {
        let got = purchase(n, halt)?;
        let word = got.map_or("none".into(), |g| format!("{g:?}").to_lowercase());
        say(&format!("purchase_result item=\"{item}\" amount={} result={word}", n.map_or("max".into(), |n| n.to_string())));
        match got {
            Some(Answer::Good) => {
                bought = true;
                if n == left {
                    break;
                }
                let k = n.unwrap_or(0);
                left = left.map(|l| l.saturating_sub(k));
                n = Some((k / 2).min(left.unwrap_or(MANY))); // too dear: keep halving
            }
            Some(Answer::Poor) => n = Some(box_number().min(n.unwrap_or(MANY)) / 2), // count must drop, whatever the box reads
            Some(Answer::Sold | Answer::Limit) => break,
            _ if retries < 1 => break, // one retry for a lost click or error
            _ => retries -= 1,
        }
        if n == Some(0) {
            break;
        }
    }
    if !bought {
        say(&format!("WARN buy_failed item=\"{item}\""));
    }
    Ok(bought)
}

pub enum Visit {
    NoTeleport,
    NoShop,
    /// What each slot had, and what was bought.
    Done(BTreeMap<usize, String>, Vec<String>),
}

/// Teleport, read the shop, buy.
pub fn collect(merchant: &str, wanted: &Wanted, halt: Halt, say: Say) -> R<Visit> {
    WHY.lock().clear();
    say(&format!("merchant_arrived merchant=\"{merchant}\" action=teleport"));
    if !teleport(halt, say)? {
        return Ok(Visit::NoTeleport);
    }
    if !open_shop(halt, say)? {
        say(&format!("WARN shop_open_failed merchant=\"{merchant}\""));
        return Ok(Visit::NoShop);
    }
    let wanted: Wanted = wanted.iter().map(|(n, a)| (list_name(n), *a)).collect();
    let mut names: Vec<&str> = known().collect();
    for (n, _) in &wanted {
        if !names.contains(&n.as_str()) {
            names.push(n);
        }
    }
    let found = read_shop(&names, halt);
    let items: Vec<String> = found.iter().map(|(i, n)| format!("{i}=\"{n}\"")).collect();
    say(&format!("shop_read merchant=\"{merchant}\" n={} items=[{}]", found.len(), items.join(",")));
    for i in 1..=SLOTS {
        if found.contains_key(&i) || halt() {
            continue;
        }
        let text = read_slot(i, 2).join(" ");
        if !text.is_empty() {
            say(&format!("WARN shop_unknown merchant=\"{merchant}\" slot={i} read=\"{}\"", text.replace('"', "'")));
        }
    }
    if !found.values().any(|f| wanted.iter().any(|w| w.0 == *f)) {
        say(&format!("buy_list_absent wanted=[{}]", wanted.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(",")));
    }
    let mut bought = Vec::new();
    for (slot, item) in &found {
        if let Some((_, amount)) = wanted.iter().find(|w| w.0 == *item) {
            // all names: slots can be misread
            if buy(*slot, item, *amount, &names, halt, say)? {
                bought.push(amount.map_or(item.clone(), |a| format!("{item} x{a}")));
            }
        }
    }
    Ok(Visit::Done(found, bought))
}

pub fn close_shop() {
    for _ in 0..3 {
        // a missed click on the X leaves the shop up
        points::click("merchantShopCloseButton", 0.2);
        sleep(0.6);
        if !lit("merchantShopPurchaseButton") && !an_item_reads() {
            break;
        }
    }
    points::leave_dialogue(true); // the dialogue can outlive the shop
}
