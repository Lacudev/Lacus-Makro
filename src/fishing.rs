//! Auto fishing: cast, wait for the bite, reel by the bar colour, close the catch, repeat.
use crate::game::{self, LIMIT};
use crate::img::{self, max3, min3, Rgb};
use crate::points::{self, Choice, Rect};
use crate::util::{mono, sleep, Flag, Halt, Say, R};
use crate::{difflib, input, labels, log, memmatch, ocr};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};

/// One step of a walk: when, press or let go, which key.
#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    pub t: f64,
    pub down: bool,
    pub key: String,
}
pub type Route = Vec<Move>;

fn route(r: &[(f64, bool, &str)]) -> Route {
    r.iter().map(|(t, down, k)| Move { t: *t, down: *down, key: k.to_string() }).collect()
}

/// Spawn -> Flarg, then shop -> fishing spot. Walking is slower without VIP.
fn walks(vip: bool) -> (Route, Route) {
    if vip {
        (
            route(&[
                (0.0, true, "w"), (0.7, true, "a"), (5.2, false, "w"), (5.2, false, "a"), (5.3, true, "w"), (6.4, false, "w"),
                (6.7, true, "s"), (6.9, false, "s"), (7.1, true, " "), (7.125, true, "w"), (8.325, false, " "),
                (8.525, false, "w"), (8.825, true, "e"), (9.125, false, "e"),
            ]),
            route(&[(0.0, true, "a"), (3.0, false, "a"), (3.0, true, "w"), (5.3, false, "w")]),
        )
    } else {
        (
            route(&[
                (0.0, true, "w"), (0.875, true, "a"), (6.725, false, "w"), (6.725, false, "a"), (6.825, true, "w"),
                (8.2, false, "w"), (8.5, true, "s"), (8.75, false, "s"), (8.95, true, " "), (8.975, true, "w"),
                (10.175, false, " "), (10.725, false, "w"), (11.025, true, "e"), (11.325, false, "e"),
            ]),
            route(&[(0.0, true, "a"), (3.75, false, "a"), (3.75, true, "w"), (6.625, false, "w")]),
        )
    }
}

const ZOOM_OUT_S: f64 = 1.5; // zoomed in, the bobber is lost
const ZOOM_TOPUP_S: f64 = 0.3;
const BITE_WHITE: i32 = 200; // lit ~245 (~230 over RDP), dark under 40
const BITE_CAP: i32 = 244; // so a tinted bite still counts
const BITE_POLL_S: f64 = 0.05; // stays lit all catch
const DRY_CASTS: u32 = 2; // casts doing nothing = full bag
const REEL_S: f64 = 9.0;
const THIN: f64 = 20.0 / 405.0; // 20 px of a 405 px bar
const RUN_TOL: i32 = 20; // zone drifts ~15, fill is ~100 off
const LOST_S: f64 = 1.5; // bar colour gone: click slow
const NEXT_PX: usize = 6;
const FILL_MIN: f64 = 130.0; // fill >= ~166, empty bar <= ~102
const NO_BITE_S: f64 = 30.0;
const FISH_BUTTON_S: f64 = 3.0; // after a catch the Fish button is back by then, else the failsafe
const REEL_MIN_S: f64 = 1.0;
const BAR_SHOWS_S: f64 = 1.5;
const GONE_LOOKS: u32 = 3; // misses in a row = reel over
const CLOSE_WAIT_S: f64 = 0.2;
const X_SHOWS_S: f64 = 2.5; // X shows ~1.9 s after the reel
const SEE_CAST_S: f64 = 2.0;
const LOST_RUN: u32 = 5; // "got away" streak = catch window unseen
const SEE_CATCH_S: f64 = 5.0;
const SEE_SHUT_S: f64 = 1.5;
const TRIES: u32 = 3;
const TALK_WAIT_S: f64 = 2.0;
const SHOP_TRIPS: u32 = 3; // then fish without selling
pub const ALIGN_REJOIN: u32 = 3;
const SELL_CLOSE_S: f64 = 1.0;
const SELL_MAX: u32 = 100; // each Sell All clears one kind of fish
const SHOW_S: f64 = 0.2;
const CONFIRM_S: f64 = 3.0;
const SELL_STALL_S: f64 = 120.0; // a sell step stuck this long: leave the shop, fish on
const BUY_GRID: &str = "fishingShopBuyPageFrame";
const PRODUCT_NAME: &str = "fishingShopBuyProductName"; // the same spot on the Sell page
const SELL_YES: &str = "fishingShopSellConfirmSellButton";
const AMOUNT_BOX: &str = "fishingShopBuyConfirmAmountBox";
const AMOUNT_TEXT: &str = "fishingShopBuyConfirmAmountLabel"; // "250 / 1,000" or "[ Sold Out ]"
const CONFIRM: &str = "fishingShopBuyConfirmButton"; // the price is written on it
const POPUP_X: &str = "fishingShopBuyConfirmCloseButton";
const FISH_POINTS: &str = "fishingShopCurrencyText";
const SLOT: &str = "fishingShopBuyItem[1,1]";
const SELL_SLOT: &str = "fishingShopSellItem[1,1]";
pub const CATCH_X: &str = "fishingMinigameResultCloseButton";
const FISH: &str = "fishingMinigameFishButton";
const ICON: &str = "fishingMinigameIcon";
const ROOT: &str = "fishingMinigamePromptWindowRoot";
const BUY_WAIT_S: f64 = 5.0;
pub const SHOP_ITEMS: [&str; 15] = [
    "Lucky Potion", "Speed Potion", "Wind essence", "Icicle", "Rainy Bottle", "Haste Potion III", "Fortune Potion III",
    "Gladiator Potion", "Eternal Flame", "Curruptaine", "Hour Glass", "NULL?", "Potion of Bound", "Warp Potion", "Heavenly Potion",
];
const MAX_BUY: i64 = 1000; // most of one item in one go: more is bought in batches
pub const MOST_WANTED: i64 = 1_000_000;
/// All a day lets you have, always.
pub const DAILY: [(&str, i64); 3] = [("Potion of Bound", 2), ("Warp Potion", 1), ("Heavenly Potion", 1)];
const SCROLLS: i32 = 4; // wheel steps down the Buy grid looking for an item
const NO_POINTS_S: f64 = 1800.0; // can't afford it: look again this much later
const RETRY_S: f64 = 600.0; // a buy that went wrong
const RESPAWNED_S: f64 = 3.0; // clicks ignored a bit after respawn
const STEADY_S: f64 = 4.0; // points count up for a few seconds after the shop opens and after a sale

/// What the last buy saw.
#[derive(Default, Clone)]
pub struct LastBuy {
    pub why: &'static str, // bought, sold_out, no_points
    pub restock: Option<f64>,
}
pub static LAST_BUY: Mutex<LastBuy> = Mutex::new(LastBuy { why: "", restock: None });

/// Roblox's frame cap from the settings, 0 = none.
pub static FPS: AtomicU32 = AtomicU32::new(0);

fn fps() -> f64 {
    FPS.load(Ordering::Relaxed) as f64
}

/// What the screen reads remember between looks: each window of its own when alts fish too.
#[derive(Clone, Copy, Default)]
pub struct Seen {
    pub peak: i32,
    pub dipped: bool,
    pub bugged: bool, // window sometimes centred, buttons higher
}
pub static SEEN: Mutex<Seen> = Mutex::new(Seen { peak: 0, dipped: false, bugged: false });

type Side = Arc<dyn Fn(Halt, bool) -> bool + Send + Sync>;
/// Called between looks while reeling: other windows' reels take turns.
pub static SIDE: Mutex<Option<Side>> = Mutex::new(None);

fn side(halt: Halt, start: bool) -> bool {
    let f = SIDE.lock().clone();
    f.map_or(false, |f| f(halt, start))
}

// ================================================================ prices seen at Flarg
struct Known {
    points: Option<f64>,
    prices: BTreeMap<String, f64>,
}
/// Fish points and prices as last read: buys that can't be paid are skipped before walking there.
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(|| {
    let prices = std::fs::read(log::APP_DIR.join("shop_prices.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    Mutex::new(Known { points: None, prices })
});

fn squash(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

fn suffixed(n: &str, suffix: &str) -> Option<f64> {
    let k = match suffix {
        "k" => 1e3,
        "m" => 1e6,
        "b" => 1e9,
        _ => 1.0,
    };
    n.replace(',', "").parse::<f64>().ok().map(|v| v * k)
}

type Text = (String, f64, f64);

/// Letters the reader mixes up in the game's font, made one: a/o, i/l/t/1.
fn blur(s: &str) -> String {
    let one = |c: char| match c {
        'a' | '0' => 'o',
        'i' | 'l' | 't' | 'j' | '1' | '/' | '|' => 'l',
        '5' => 's',
        c => c,
    };
    s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || "/|".contains(*c)).map(one).collect()
}

/// The shop item a read name is, or None. The shop cuts long names off ("Heavenly Po") and the reader slips
/// ("worppotlh/l"), so it is the item that fits best, if one clearly does.
fn item_named(seen: &str) -> Option<&'static str> {
    let s = blur(seen);
    let n = s.chars().count();
    if n < 4 || seen.chars().filter(char::is_ascii_alphabetic).count() < 3 {
        return None; // a price
    }
    let mut fit: Vec<(f64, &str)> = SHOP_ITEMS
        .iter()
        .map(|i| {
            let w = blur(i);
            let cut: String = w.chars().take(n).collect();
            let start = if n >= 7 { difflib::ratio(&s, &cut) - 0.02 } else { 0.0 };
            // a word of a name ("potion") is not the name
            let whole = if 10 * n >= 7 * w.chars().count() { difflib::ratio(&s, &w) } else { 0.0 };
            (whole.max(start), *i)
        })
        .collect();
    fit.sort_by(|a, b| b.0.total_cmp(&a.0));
    (fit[0].0 >= 0.72 && fit[0].0 - fit[1].0 >= 0.04).then(|| fit[0].1)
}

/// Is this read text the wanted item (by its squashed name)?
fn is_item(seen: &str, want: &str) -> bool {
    match item_named(seen) {
        Some(i) => squash(i) == want,
        None => like(seen, want),
    }
}

/// Every price on the Buy grid, by the name above it (name at 65% of a slot's height, price at 92%).
fn learn_prices(grid: &[Text]) {
    let Some(b) = points::get(SLOT) else { return };
    let (w, h) = ((b.2 - b.0) as f64, (b.3 - b.1) as f64);
    let mut new = Vec::new();
    for (name, x, y) in grid {
        if !re!(r"[a-z]{3}").is_match(name) || name.contains("soldout") {
            continue;
        }
        for (text, px, py) in grid {
            let Some(m) = re!(r"^(\d[\d,.]*)([km]?)$").captures(text) else { continue };
            if py - y > 0.15 * h && py - y < 0.4 * h && (px - x).abs() < 0.6 * w {
                if let Some(v) = suffixed(&m[1], &m[2]) {
                    new.push((item_named(name).map_or(name.clone(), squash), v));
                }
                break;
            }
        }
    }
    let mut k = KNOWN.lock();
    if new.iter().any(|(n, v)| k.prices.get(n) != Some(v)) {
        k.prices.extend(new);
        if let Ok(j) = serde_json::to_vec(&k.prices) {
            let _ = crate::util::write_swap(&log::APP_DIR.join("shop_prices.json"), &j);
        }
    }
}

fn grid_lines() -> Vec<Text> {
    let Some(b) = points::get(BUY_GRID) else { return Vec::new() };
    let img = game::grab(b);
    // the names are small: read at twice the size
    let k = if img.h < 900 { 2 } else { 1 };
    let g: Vec<Text> = ocr::read(&img.zoom(k))
        .into_iter()
        .map(|l| (shop_text(&l.text), b.0 as f64 + l.cx() / k as f64, b.1 as f64 + l.cy() / k as f64))
        .collect();
    learn_prices(&g);
    g
}

/// The texts that can name the picked item: its name's own spot, else everything left of the Buy grid.
fn picked_names() -> Vec<String> {
    let name = text(PRODUCT_NAME);
    if item_named(&name).is_some() {
        return vec![name];
    }
    let (Some(n), Some(g)) = (points::get(PRODUCT_NAME), points::get(BUY_GRID)) else { return vec![name] };
    let img = game::grab((n.0, g.1, n.2.min(g.0), g.3));
    let k = if img.h < 900 { 2 } else { 1 };
    ocr::read(&img.zoom(k)).into_iter().map(|l| shop_text(&l.text)).filter(|t| !t.is_empty()).collect()
}

fn saw_points(v: Option<f64>) {
    if v.is_some() {
        KNOWN.lock().points = v;
    }
}

/// Can the fish points last read pay for `amount` (None: at least one)? None until points and price are known.
pub fn affords(item: &str, amount: Option<i64>) -> Option<bool> {
    let k = KNOWN.lock();
    let unit = *k.prices.get(&squash(item))?;
    Some(k.points? >= unit * amount.unwrap_or(1).max(1) as f64)
}

// ================================================================ keys and walks
pub fn press(key: &str, hold: f64) -> R<()> {
    input::down(key)?;
    sleep(if fps() > 0.0 { hold.max(2.0 / fps()) } else { hold }); // a tap inside one frame can be missed
    input::up(key)
}

/// Key times on the frame grid, each key held a frame or more: at a capped FPS holds last as planned.
fn on_frames(r: &Route, fps: f64) -> Route {
    if fps <= 0.0 {
        return r.clone();
    }
    let mut down: HashMap<&str, f64> = HashMap::new();
    let mut out: Route = r
        .iter()
        .map(|m| {
            let mut f = (m.t * fps).round();
            if m.down {
                down.insert(&m.key, f);
            } else {
                f = f.max(down.get(m.key.as_str()).copied().unwrap_or(f - 1.0) + 1.0);
            }
            Move { t: f / fps, ..m.clone() }
        })
        .collect();
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    out
}

fn nap(s: f64, halt: Halt) -> bool {
    game::nap(s, halt)
}

pub fn walk(r: &Route, halt: Halt) -> R<bool> {
    let mut held: Vec<String> = Vec::new();
    let got = (|| -> R<bool> {
        let mut last = 0.0;
        for m in on_frames(r, fps()) {
            let end = mono() + m.t - last;
            while mono() < end {
                if halt() {
                    return Ok(false);
                }
                sleep(0.005);
            }
            if m.down {
                input::down(&m.key)?;
                held.push(m.key.clone());
            } else {
                input::up(&m.key)?;
                held.retain(|k| *k != m.key);
            }
            last = m.t;
        }
        Ok(!halt())
    })();
    for k in &held {
        let _ = input::up(k);
    }
    got
}

pub fn respawn(halt: Halt) -> R<bool> {
    if game::take_foreground(5).is_none() {
        return Ok(false);
    }
    for (key, wait) in [("esc", 1.25), ("r", 0.75), ("enter", RESPAWNED_S)] {
        press(key, 0.05)?;
        if !nap(wait, halt) {
            return Ok(false);
        }
    }
    Ok(true)
}

// ================================================================ the bar
fn pixel_in(shot: Option<Rgb>, at: (i32, i32)) -> [u8; 3] {
    shot.filter(|s| !s.is_empty()).unwrap_or_else(|| game::grab((at.0, at.1, at.0 + 1, at.1 + 1))).px(0, 0)
}

/// White bite flash, dark backdrop, or the grey fade-in: not a real bar colour.
fn bad_colour(c: [i32; 3]) -> bool {
    let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    lo >= 245 || hi < 100 || hi - lo < 30
}

/// (width, left x) of the longest run of the bar colour on any row, or None if it's not there.
fn run_span(img: &Rgb, c: [i32; 3]) -> Option<(usize, usize)> {
    let (w, h) = (img.w, img.h);
    if w == 0 || h == 0 {
        return None;
    }
    let near: Vec<u8> = img.pixels().map(|p| (0..3).all(|i| (p[i] as i32 - c[i]).abs() <= RUN_TOL) as u8).collect();
    // 3x3 majority: the see-through bar gets speckled, straight edges survive
    let mut across = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            across[y * w + x] = near[y * w + x.saturating_sub(1)] + near[y * w + x] + near[y * w + (x + 1).min(w - 1)];
        }
    }
    let on = |x: usize, y: usize| {
        across[y.saturating_sub(1) * w + x] + across[y * w + x] + across[(y + 1).min(h - 1) * w + x] >= 5
    };
    let (mut total, mut best) = (0usize, (0usize, 0usize));
    for y in 0..h {
        let (mut x, mut row) = (0, (0usize, 0usize));
        while x < w {
            if !on(x, y) {
                x += 1;
                continue;
            }
            let from = x;
            while x < w && on(x, y) {
                x += 1;
            }
            total += x - from;
            if x - from > row.0 {
                row = (x - from, from);
            }
        }
        if row.0 > best.0 || row.0 == best.0 && row.1 > best.1 {
            best = row;
        }
    }
    (total >= 6).then_some(best)
}

/// Just left of a run: the fill (bright, true) or the empty bar (dark)? None at the bar's left end.
fn left_is_fill(img: &Rgb, x: usize) -> Option<bool> {
    if x < NEXT_PX + 2 {
        return None;
    }
    let g = img.crop((x - NEXT_PX - 2) as i32, 0, x as i32 - 2, img.h as i32).brightest();
    Some(g.mean() >= FILL_MIN)
}

/// The bar between its two light outline lines, looked for a few px around the box; the box itself if unseen.
fn bar_rows(bar: Rect) -> Rect {
    let h = bar.3 - bar.1;
    let pad = (h / 2).max(4);
    let img = game::grab((bar.0, bar.1 - pad, bar.2, bar.3 + pad));
    let rows = img.mask(|p| min3(p) >= 110).row_mean();
    let on: Vec<i32> = rows.iter().enumerate().filter(|(_, v)| **v >= 0.9).map(|(i, _)| i as i32).collect();
    let (Some(a), Some(b)) = (on.first(), on.last()) else { return bar };
    let span = (b - a) as f64;
    if on.len() < 2 || span < 0.6 * h as f64 || span > 1.5 * h as f64 {
        return bar;
    }
    let top = bar.1 - pad;
    (bar.0, top + a + 1, bar.2, top + b)
}

/// One look at the zone colour: the most common colour in a full-height block where the zone starts, or None.
fn sample_look(bar: Rect) -> Option<[i32; 3]> {
    let w = bar.2 - bar.0;
    let img = game::grab((bar.0 + w * 186 / 405, bar.1, bar.0 + w * 206 / 405, bar.3));
    // no text, backdrop or grey fade-in
    let px: Vec<[u8; 3]> = img.pixels().filter(|p| min3(*p) < 200 && max3(*p) >= 100 && max3(*p) - min3(*p) >= 30).collect();
    if px.len() < 20 {
        return None;
    }
    let bucket = |p: &[u8; 3]| p[0] as u32 / 12 * 484 + p[1] as u32 / 12 * 22 + p[2] as u32 / 12;
    let mut count: BTreeMap<u32, (u32, [u32; 3])> = BTreeMap::new();
    for p in &px {
        let e = count.entry(bucket(p)).or_default();
        e.0 += 1;
        (0..3).for_each(|i| e.1[i] += p[i] as u32);
    }
    let mut best = (0, [0u32; 3]);
    for v in count.values() {
        if v.0 > best.0 {
            best = *v;
        }
    }
    Some(best.1.map(|v| (v / best.0) as i32))
}

fn agree(a: Option<[i32; 3]>, b: Option<[i32; 3]>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if (0..3).all(|i| (a[i] - b[i]).abs() <= 8))
}

fn fast_click() {
    input::button(false, true);
    sleep(0.01);
    input::button(false, false);
}

// ================================================================ the Fishing window
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum St {
    Catch,
    Failed,
    Fish,
    Line,
}

/// Vertical offset of the bugged (centred) window, or 0.
fn shift(on: bool) -> i32 {
    if !on {
        return 0;
    }
    match (game::roblox_window(), points::get(ROOT)) {
        (Some(w), Some(r)) => {
            let (_, y0, _, ch) = game::client_rect(&w);
            (y0 as f64 + ch as f64 / 2.0 - (r.1 + r.3) as f64 / 2.0).round() as i32
        }
        _ => 0,
    }
}

fn bugged() -> bool {
    SEEN.lock().bugged
}

fn fbox_at(name: &str, on: bool) -> Option<Rect> {
    let (b, dy) = (points::get(name)?, shift(on));
    Some((b.0, b.1 + dy, b.2, b.3 + dy))
}
pub fn fbox(name: &str) -> Option<Rect> {
    fbox_at(name, bugged())
}

pub fn fcentre(name: &str) -> Option<(i32, i32)> {
    let c = points::centre(name)?;
    let dy = if name.starts_with("fishingMinigameResult") { 0 } else { shift(bugged()) }; // the catch window never moves
    Some((c.0, c.1 + dy))
}

/// Click where the button is now. The catch X also clicks the bugged window's X.
pub fn fclick(name: &str, settle: f64) -> bool {
    if name != CATCH_X {
        let Some(c) = fcentre(name) else { return false };
        if !input::click(c.0, c.1, false) {
            return false;
        }
        game::paced(settle);
        return true;
    }
    if !points::click(name, 0.0) {
        return false;
    }
    if let (Some(root), Some(w)) = (fbox_at(ROOT, true), game::roblox_window()) {
        let k = game::client_rect(&w).3 as f64 / 1080.0;
        let (x, y) = (root.2 as f64 - 8.0 * k, root.1 as f64 + 9.0 * k);
        input::click_for(x.round() as i32, y.round() as i32, false, 0.0, input::GLIDE_S);
    }
    game::paced(settle);
    true
}

fn is_blue([r, g, b]: [u8; 3]) -> bool {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    b >= 140 && b > r + 30 && b > g + 30
}
fn is_red([r, g, b]: [u8; 3]) -> bool {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    r >= 140 && r > g + 50 && r > b + 20
}

fn button_state(on: bool) -> Option<St> {
    let rgb = game::grab(fbox_at(FISH, on)?);
    let (blue, red) = (rgb.share(is_blue), rgb.share(is_red));
    if blue >= 0.02 && red < 0.005 {
        return Some(St::Fish);
    }
    (red >= 0.02 && blue < 0.005).then_some(St::Line)
}

/// The centred window has a white top edge over a dark body; a blue aura or sea has neither.
fn centred_edge() -> bool {
    let Some(root) = fbox_at(ROOT, true) else { return false };
    let cut = (root.2 - root.0) / 10;
    let light = game::grab((root.0 + cut, root.1 - 4, root.2 - cut, root.1 + 8)).mask(|p| min3(p) >= 120).row_mean();
    let most = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    light.len() == 12 && most(&light[..7]) >= 0.9 && most(&light[7..]) <= 0.3
}

/// Catch or Failed while the catch window is up, else None.
fn result_state() -> Option<St> {
    let (head, x) = (points::get("fishingMinigameResultHeaderLabel")?, points::get("fishingMinigameResultCloseIcon")?);
    let shot = game::grab(x); // X on the dark body, not a white sky
    if shot.share(|p| min3(p) >= 225) >= 0.03 && shot.share(|p| max3(p) <= 120) >= 0.5 {
        let top = game::grab(head);
        if top.share(is_red) >= 0.05 {
            return Some(St::Failed);
        }
        // white or any bright colour: the title's differs by fish
        if top.share(|p| min3(p) >= 225 || max3(p) >= 180 && max3(p) - min3(p) >= 90) >= 0.03 {
            return Some(St::Catch);
        }
    }
    None
}

/// What the window shows, None if unsure; the button seen in the centred spot sets `bugged`.
pub fn window_state() -> Option<St> {
    if let Some(st) = result_state() {
        return Some(st);
    }
    for on in [false, true] {
        // normal spot first, odd reads don't stick
        if let Some(st) = button_state(on) {
            if !on || centred_edge() {
                if std::mem::replace(&mut SEEN.lock().bugged, on) != on {
                    note!("fishing", "window_moved centred={on}");
                }
                return Some(st);
            }
        }
    }
    None
}

/// Wait for a state; returns the last seen. None counts only after 3 looks in a row.
fn wait_state(test: &dyn Fn(Option<St>) -> bool, seconds: f64, halt: Halt) -> Option<St> {
    let end = mono() + seconds * LIMIT.get();
    let (mut st, mut blank) = (None, 0);
    while mono() < end && !halt() {
        st = window_state();
        blank = if st.is_none() { blank + 1 } else { 0 };
        if test(st) && (st.is_some() || blank >= 3) {
            return st;
        }
        sleep(0.1);
    }
    st
}

fn done(st: Option<St>) -> bool {
    matches!(st, Some(St::Catch | St::Failed))
}

/// Catch bar showing (a long light outline line)? None if unknown. `new` also wants it still empty inside.
/// `also`: a box grabbed in the same screen copy (one is slow enough), handed back.
fn catch_look(new: bool, also: Option<Rect>) -> (Option<bool>, Option<Rgb>) {
    let Some(b) = fbox("fishingMinigameCatchBarOuter") else { return (None, None) };
    let pad = (b.3 - b.1).max(3); // windowed Roblox draws it a few px off
    let bx = (b.0, b.1 - pad, b.2, b.3 + pad);
    let (v, shot) = match also {
        None => (game::grab(bx), None),
        Some(a) => {
            let u = (bx.0.min(a.0), bx.1.min(a.1), bx.2.max(a.2), bx.3.max(a.3));
            let img = game::grab(u);
            let cut = |k: Rect| img.crop(k.0 - u.0, k.1 - u.1, k.2 - u.0, k.3 - u.1);
            (cut(bx), Some(cut(a)))
        }
    };
    let rows = v.mask(|p| min3(p) >= 120).row_mean();
    let first = rows.iter().position(|r| *r >= 0.9);
    let last = rows.iter().rposition(|r| *r >= 0.9);
    let (Some(first), Some(last)) = (first, last) else { return (Some(false), shot) };
    let up = !new || {
        // darker inside than its lines
        let g = v.plane(|p| min3(p) as f32);
        let m: Vec<f64> = (first..=last).map(|y| (0..g.w).map(|x| g.at(x, y) as f64).sum::<f64>() / g.w as f64).collect();
        m.iter().copied().fold(f64::MAX, f64::min) < m.iter().copied().fold(0.0, f64::max) - 40.0
    };
    (Some(up), shot)
}

fn icon_level() -> i32 {
    fcentre(ICON).map_or(0, |i| min3(pixel_in(None, i)) as i32)
}

fn cutoff(idle: i32) -> i32 {
    BITE_CAP.min(BITE_WHITE.max(idle + 30))
}

/// One look: the icon lit after being dark since the cast, or the catch bar up.
pub fn bite_look(idle: i32) -> bool {
    fcentre(ICON).map_or(false, |i| bite_look_at(idle, i))
}
fn bite_look_at(idle: i32, icon: (i32, i32)) -> bool {
    let (up, shot) = catch_look(true, Some((icon.0, icon.1, icon.0 + 1, icon.1 + 1)));
    let level = min3(pixel_in(shot, icon)) as i32;
    let mut s = SEEN.lock();
    s.peak = s.peak.max(level);
    if level < cutoff(idle) {
        s.dipped = true;
    } else if s.dipped {
        return true;
    }
    up == Some(true) // some sizes only flash the icon
}

/// True once a bite shows within `within` s.
fn bitten(within: f64, halt: Halt, idle: i32) -> bool {
    let Some(icon) = fcentre(ICON) else { return false };
    let end = mono() + within;
    while mono() < end && !halt() {
        if bite_look_at(idle, icon) {
            return true;
        }
        sleep(BITE_POLL_S);
    }
    false
}

/// The red 'Cannot Fish / not enough inventory space' note, bottom right.
fn bag_full() -> bool {
    let Some(w) = game::roblox_window() else { return false };
    let (x0, y0, cw, ch) = game::client_rect(&w);
    let img = game::grab((x0 + cw / 2, y0 + ch / 2, x0 + cw, y0 + ch));
    let red = img.mask(|[r, g, b]| r >= 200 && r as i32 > g as i32 + 90 && r as i32 > b as i32 + 90);
    if red.count() < 40 {
        return false;
    }
    let (ys, xs) = (red.row_any(), red.col_any());
    let crop = img.crop(
        (xs[0] as i32 - 10).max(0),
        (ys[0] as i32 - 10).max(0),
        (xs[xs.len() - 1] as i32 + 10).min(img.w as i32),
        (ys[ys.len() - 1] as i32 + 10).min(img.h as i32),
    );
    // cheap no; a yes is read, other red notes look alike
    if labels::cannot_fish(&crop, cw as f64, ch as f64) == Some(false) {
        return false;
    }
    let text = ocr::lines(&crop).concat();
    game::fuzzy_has(&text, "cannot fish") || game::fuzzy_has(&text, "inventory space")
}

#[derive(PartialEq)]
enum Cast {
    Out,
    Full,
    No,
}

fn cast(halt: Halt, zoom: f64, full_check: bool) -> R<Cast> {
    let ended = || if halt() { Cast::No } else { Cast::Out };
    if game::take_foreground(5).is_none() {
        return Ok(Cast::No);
    }
    input::down("o")?;
    let ok = nap(zoom, halt);
    input::up("o")?;
    if !ok {
        return Ok(Cast::No);
    }
    points::leave_dialogue_for(2, 0.3, true); // a leftover dialogue covers Fish
    for go in 1..=TRIES {
        if done(window_state()) {
            fclick(CATCH_X, 0.3); // a late catch window covers Fish
        }
        if !fclick(FISH, 0.1) {
            return Ok(Cast::No);
        }
        let st = wait_state(&|st| st != Some(St::Fish) && !done(st), SEE_CAST_S, halt);
        if st != Some(St::Fish) && !done(st) {
            return Ok(ended());
        }
        if go == 1 && st == Some(St::Fish) && full_check && bag_full() {
            return Ok(Cast::Full);
        }
        note!("fishing", "WARN cast_not_taken attempt={go}/{TRIES}");
        fclick(CATCH_X, 0.3); // a centred window can leave Fish dead unseen
    }
    Ok(ended())
}

// ================================================================ reeling
const STALE_S: f64 = 1.0; // a reel not looked at this long is given up

#[derive(PartialEq, Clone, Copy)]
enum Phase {
    Bar,
    Sample,
    Reel,
    Over,
}

/// One catch, a look at a time: tick() until false, then `result` = clicks (None: no bar came).
pub struct Reel {
    pub at: f64,
    pub result: Option<u32>,
    glide: bool,
    bar: Rect,
    park: (i32, i32),
    phase: Phase,
    end: f64,
    colour: Option<[i32; 3]>,
    last: Option<[i32; 3]>,
    looks: u32,
    clicks: u32,
    thin: usize,
    start: f64,
    seen: bool,
    gone: u32,
    missing: Option<f64>,
    plain: bool,
}

impl Reel {
    pub fn new(glide: bool) -> Reel {
        let (bar, park) = (fbox("fishingMinigameBarOuter"), fcentre(FISH));
        let phase = if bar.is_none() || park.is_none() { Phase::Over } else { Phase::Bar };
        let (bar, park) = (bar.unwrap_or_default(), park.unwrap_or_default());
        if phase == Phase::Bar && glide {
            input::glide(park.0, park.1);
        }
        Reel {
            at: 0.0, result: Some(0), glide, bar, park, phase, end: mono() + BAR_SHOWS_S, colour: None, last: None, looks: 0,
            clicks: 0, thin: 3, start: 0.0, seen: false, gone: 0, missing: None, plain: false,
        }
    }

    fn click(&mut self) {
        let (x, y) = input::cursor();
        if (x - self.park.0).abs() + (y - self.park.1).abs() > 30 {
            input::move_to(self.park.0, self.park.1, 0.0); // another window's reel moved it
        }
        fast_click();
        self.clicks += 1;
    }

    pub fn tick(&mut self, halt: Halt) -> bool {
        let now = mono();
        if self.phase == Phase::Over || halt() || !self.glide && self.at > 0.0 && now - self.at > STALE_S {
            if matches!(self.phase, Phase::Reel | Phase::Sample) {
                self.result = Some(self.clicks); // left by a stop
            }
            return false;
        }
        if self.phase == Phase::Bar {
            if catch_look(true, None).0 == Some(true) {
                self.phase = Phase::Sample;
                self.bar = bar_rows(self.bar);
            } else if now < self.end {
                self.at = mono() + 0.02;
                return true;
            } else if !self.glide
                || matches!(wait_state(&|st| st.is_some(), 1.0, halt), Some(St::Line | St::Fish))
            {
                self.phase = Phase::Over; // no bar: a click would hit Exit
                self.result = None;
                return false;
            } else {
                self.phase = Phase::Sample;
                self.bar = bar_rows(self.bar);
            }
        }
        if self.phase == Phase::Sample {
            let c = sample_look(self.bar);
            self.looks += 1;
            if !agree(c, self.last) && self.looks < 60 {
                self.last = c;
                self.at = mono() + 0.02;
                return true;
            }
            self.colour = c;
            self.bar = bar_rows(self.bar);
            self.thin = ((THIN * (self.bar.2 - self.bar.0) as f64).round() as usize).max(3);
            self.start = mono();
            self.end = self.start + REEL_S;
            self.phase = Phase::Reel;
        }
        self.look()
    }

    fn over(&mut self) -> bool {
        self.result = Some(self.clicks);
        self.phase = Phase::Over;
        false
    }

    fn look(&mut self) -> bool {
        let now = mono();
        if now >= self.end {
            return self.over();
        }
        let good = self.colour.filter(|c| !bad_colour(*c));
        let (up, shot) = catch_look(false, good.map(|_| self.bar));
        self.seen |= up == Some(true);
        self.gone = if self.seen && up == Some(false) { self.gone + 1 } else { 0 };
        if self.gone >= GONE_LOOKS && now - self.start >= REEL_MIN_S {
            return self.over(); // don't click the catch window
        }
        let slow = |s: &mut Reel| {
            s.click();
            s.at = mono() + 0.15;
            true
        };
        let Some(colour) = good else { return slow(self) };
        let img = shot.unwrap_or_else(|| game::grab(self.bar));
        let span = run_span(&img, colour);
        self.missing = if span.is_some() { None } else { self.missing.or(Some(mono())) };
        if self.missing.map_or(false, |m| mono() - m >= LOST_S) {
            return slow(self);
        }
        // a stray few px: clicked anyway
        let wide = span.filter(|s| s.0 >= self.thin);
        let fill = wide.and_then(|s| left_is_fill(&img, s.1));
        match (fill, wide) {
            (Some(false), _) => self.plain = true, // a late look took the zone without the fill under it
            (Some(true), Some(s)) if self.plain => {
                let part = img.crop((s.1 - NEXT_PX - 2) as i32, 0, s.1 as i32 - 2, img.h as i32);
                let mid = |i: usize| img::median(&mut part.pixels().map(|p| p[i] as f64).collect::<Vec<_>>()) as i32;
                let c = [mid(0), mid(1), mid(2)];
                if !bad_colour(c) {
                    self.colour = Some(c); // the fill is in the zone now
                    self.plain = false;
                }
            }
            _ => {}
        }
        if wide.is_none() || fill == Some(false) {
            self.click();
        }
        self.at = mono() + 0.01;
        true
    }
}

/// Click while the bar colour is thin or gone, until the catch bar goes. Returns the click count.
fn reel(halt: Halt) -> Option<u32> {
    let mut r = Reel::new(true);
    while r.tick(halt) {
        side(halt, true);
        sleep(r.at - mono());
    }
    while side(halt, false) && !halt() {
        sleep(0.005); // finish the other windows' reels, start no new ones
    }
    r.result
}

#[derive(PartialEq, Clone, Copy)]
pub enum Landed {
    Caught,
    Lost,
    Failed,
    Stopped,
}

/// Shut the catch window once its X shows.
pub fn close_catch(halt: Halt) -> Landed {
    if !nap(CLOSE_WAIT_S, halt) {
        return Landed::Stopped;
    }
    let or_stopped = |l: Landed| if halt() { Landed::Stopped } else { l };
    let x = points::centre(CATCH_X);
    if let Some(x) = x {
        input::glide(x.0, x.1); // hover the X, click as it shows
    }
    let (start, mut st) = (mono(), None);
    while !halt() {
        st = window_state(); // only Catch once the X is drawn
        let waited = mono() - start;
        if done(st) || waited > SEE_CATCH_S * LIMIT.get() || st.is_none() && waited > X_SHOWS_S * LIMIT.get() {
            break; // slow PCs draw it late; unreadable: assume the X is up
        }
        sleep(0.05);
    }
    if halt() {
        return Landed::Stopped;
    }
    if matches!(st, Some(St::Fish | St::Line)) {
        return Landed::Lost;
    }
    let seen = done(st) && x.is_some();
    if let (true, Some(x)) = (seen, x) {
        if !input::click_for(x.0, x.1, false, 0.05, 0.0) {
            return Landed::Stopped;
        }
    }
    if st == Some(St::Failed) {
        return if seen || fclick(CATCH_X, 0.1) { or_stopped(Landed::Failed) } else { Landed::Stopped };
    }
    if seen {
        return or_stopped(Landed::Caught); // still up: the cast shuts it
    }
    for go in 1..=TRIES {
        if !fclick(CATCH_X, 0.1) {
            return Landed::Stopped;
        }
        if wait_state(&|st| st != Some(St::Catch), SEE_SHUT_S, halt) != Some(St::Catch) {
            return or_stopped(Landed::Caught);
        }
        note!("fishing", "WARN catch_window_still_up attempt={go}/{TRIES}");
    }
    or_stopped(Landed::Caught)
}

// ================================================================ Captain Flarg
/// Wait for Flarg's choices to show, pressing E once more if not. False if he never answers.
fn talked(halt: Halt) -> R<bool> {
    for go in 0..2 {
        if go > 0 {
            press("e", 0.05)?;
        }
        for _ in 0..2 {
            if halt() {
                return Ok(false);
            }
            points::click("dialogueSkipDialogue", 0.05);
        }
        let end = mono() + TALK_WAIT_S * LIMIT.get();
        while mono() < end {
            if halt() {
                return Ok(false);
            }
            if points::choice(Choice::Green).is_some() || points::choice(Choice::Red).is_some() {
                return Ok(true);
            }
            sleep(0.1);
        }
    }
    Ok(false)
}

/// The fish points box is up: near-black with cyan digits (only the shop draws it).
fn shop_open() -> bool {
    points::grab(FISH_POINTS).filter(|i| !i.is_empty()).map_or(false, |img| {
        let cyan = img.share(|[r, g, b]| b as i32 - r as i32 > 60 && g as i32 - r as i32 > 40 && b > 110);
        cyan >= 0.03 && img.share(|p| max3(p) < 60) >= 0.6 // dimmed under Sell Confirm too
    })
}

/// The Sell page's first slot holds a fish (an empty bag draws no slot there: flat dark).
fn slot_has_fish() -> bool {
    points::grab(SELL_SLOT).filter(|i| !i.is_empty()).map_or(false, |img| {
        let n = img.data.len() as f64;
        let m = img.data.iter().map(|v| *v as f64).sum::<f64>() / n;
        (img.data.iter().map(|v| (*v as f64 - m).powi(2)).sum::<f64>() / n).sqrt() > 12.0
    })
}

/// Click the first slot: Some(true) if a fish is there. None on Stop or a failed click.
fn to_sell(halt: Halt) -> Option<bool> {
    let (end, mut go) = (mono() + SHOW_S * LIMIT.get(), 0);
    while go < 3 || mono() < end {
        catch_shut();
        if halt() || !points::click(SELL_SLOT, 0.1) {
            return None;
        }
        if slot_has_fish() {
            return Some(true);
        }
        go += 1;
        if !nap(0.2, halt) {
            return None;
        }
    }
    Some(false)
}

/// Sell Confirm's green Sell button on screen: enough green, next to nothing else bright.
fn confirm_shown() -> bool {
    let Some(img) = points::grab(SELL_YES).filter(|i| !i.is_empty()) else { return false };
    let green = |[r, g, b]: [u8; 3]| g >= 140 && g as i32 > r as i32 + 50 && g as i32 > b as i32 + 50;
    if img.share(green) < 0.02 {
        return false;
    }
    let other = img.share(|p| max3(p) >= 140 && !green(p));
    other < 0.04 || other < 0.25 && result_state().is_some() // a catch window's frame over it
}

/// A catch window left up sits over the shop and Sell Confirm: shut it. True if one was up.
fn catch_shut() -> bool {
    if result_state().is_none() {
        return false;
    }
    note!("fishing", "WARN catch_window_over_shop then=close");
    points::click(CATCH_X, 0.3);
    true
}

fn shown() -> bool {
    catch_shut();
    confirm_shown()
}

/// Sell Confirm's X (top right) and Cancel, placed from its Sell button: the window scales as one.
fn confirm_spots() -> Vec<(i32, i32)> {
    let Some(b) = points::get(SELL_YES) else { return Vec::new() };
    let b = (b.0 as f64, b.1 as f64, b.2 as f64, b.3 as f64);
    let bw = b.2 - b.0;
    let w = bw / 0.47 / 0.95;
    let h = w / 2.423;
    let top = b.1 - 0.7 * h;
    let r = |v: f64| v.round() as i32;
    vec![
        (r(b.0 + 0.895 * w + 0.075 * h), r(top + 0.075 * h)),
        (r((b.0 + b.2) / 2.0 + 0.53 / 0.47 * bw), r((b.1 + b.3) / 2.0)),
    ]
}

fn until(seen: &dyn Fn() -> bool, seconds: f64, halt: Halt) -> Option<bool> {
    let end = mono() + seconds * LIMIT.get();
    while mono() < end {
        if seen() {
            return Some(true);
        }
        if !nap(0.2, halt) {
            return None;
        }
    }
    Some(seen())
}

/// Shut Sell Confirm without selling: X, then Cancel. Some(true) once gone, None on Stop.
fn confirm_off(halt: Halt) -> Option<bool> {
    for (x, y) in confirm_spots() {
        catch_shut();
        if halt() || !input::click(x, y, false) {
            return None;
        }
        game::paced(0.1);
        if until(&|| !shown(), SELL_CLOSE_S, halt)? {
            return Some(true);
        }
    }
    Some(!shown())
}

#[derive(PartialEq, Clone, Copy)]
enum Sold {
    Yes,
    CantBe, // stop selling
    Stopped,
}

/// Press Sell till Sell Confirm shuts, 3 presses at most. CantBe if still up.
fn answer(halt: Halt, say: Say) -> Sold {
    for go in 0..3 {
        if go > 0 {
            say("WARN sell_confirm_again");
        }
        catch_shut();
        if halt() || !points::click(SELL_YES, 0.1) {
            return Sold::Stopped;
        }
        match until(&|| !shown(), SELL_CLOSE_S, halt) {
            None => return Sold::Stopped,
            Some(true) => return Sold::Yes,
            _ => {}
        }
    }
    Sold::CantBe
}

fn sell_all(halt: Halt, say: Say) -> Sold {
    for go in 0..2 {
        // no Sell Confirm, or it won't take Sell: retry from the fish
        let names: &[&str] = if go > 0 { &[SELL_SLOT, "fishingShopSellAllButton"] } else { &["fishingShopSellAllButton"] };
        for name in names {
            catch_shut();
            if halt() || !points::click(name, 0.1) {
                return Sold::Stopped;
            }
        }
        match until(&shown, CONFIRM_S, halt) {
            None => return Sold::Stopped,
            Some(false) => continue,
            _ => {}
        }
        let sold = answer(halt, say);
        if sold != Sold::CantBe {
            return sold;
        }
        say(&format!("WARN sell_confirm_stuck presses=3 then=close next={}", if go > 0 { "stop_selling" } else { "sell_again" }));
        if confirm_off(halt).is_none() {
            return Sold::Stopped;
        }
        if go > 0 {
            return Sold::CantBe;
        }
    }
    say("WARN sell_confirm_missing tries=2 next=stop_selling");
    Sold::CantBe
}

/// Sell Confirm off, Close till the shop is gone, then Flarg's dialogue. False if the shop stays up.
fn leave_shop(halt: Halt, say: Say) -> bool {
    let mut gone = false;
    for go in 0..3 {
        // a lost Close leaves the shop over Fish; an unseen Sell Confirm blocks Close too
        if (go == 1 || shown()) && confirm_off(halt).is_none() {
            return false;
        }
        if halt() || !points::click("fishingShopCloseButton", 0.2) || !nap(0.4, halt) {
            return false;
        }
        gone = until(&|| !shop_open(), 1.0, halt) == Some(true);
        if gone {
            break;
        }
        say("WARN shop_close_again");
    }
    points::leave_dialogue(true); // dialogue outlives the shop
    gone
}

fn yes_or(v: Option<f64>) -> String {
    v.map_or("None".into(), |v| format!("{v:.0}"))
}

/// Sells the fish at Captain Flarg, a Sell All per kind till the bag is empty (`every` off: `times` at most).
/// Returns the Sell Alls done, or None. A step stuck for SELL_STALL_S leaves the shop, the fishing goes on.
fn sell(halt: Halt, times: u32, say: Say, every: bool, alive: &dyn Fn()) -> Option<u32> {
    let end = std::cell::Cell::new(0.0);
    let fresh = || end.set(mono() + SELL_STALL_S * LIMIT.get());
    let stop = || halt() || mono() > end.get();
    let (mut step, mut n_done) = ("sell_choice", 0u32);
    fresh();
    let ok = (|| {
        if !points::click("dialogueChoice[1 of 1]", 0.4) {
            return false; // middle choice is Sell Fish
        }
        if points::leave_dialogue(false) && !nap(0.3, &stop) {
            return false; // dialogue covers the shop until Leave
        }
        step = "shop_open";
        if until(&shop_open, 3.0, &stop).is_none() {
            return false; // still drawing: an empty-looking bag
        }
        let before = steady_points(&stop);
        step = "sell_tab";
        if stop() || !points::click("fishingShopSellTab", 0.1) {
            return false;
        }
        for go in 0..2 {
            // Sell Alls but no points: once more
            let mut n = 0;
            while n < if every { SELL_MAX } else { times.max(1) } {
                step = "pick_fish";
                match to_sell(&stop) {
                    None => return false,
                    Some(false) => break,
                    _ => {}
                }
                fresh();
                step = "sell_all";
                match sell_all(&stop, say) {
                    Sold::CantBe => break,
                    Sold::Stopped => return false,
                    Sold::Yes => {}
                }
                n += 1;
                n_done += 1;
                fresh();
                alive();
            }
            if n == 0 {
                break;
            }
            let after = steady_points(&stop);
            saw_points(after);
            say(&format!("sell_points before={} after={} sell_alls={n}", yes_or(before), yes_or(after)));
            // a big total shows rounded (12.3k), so a small sale can read +0; costs one empty look
            if before.is_none() || after.is_none() || after > before {
                break;
            }
            say(&format!("WARN sell_no_points sell_alls={n} next={}", if go > 0 { "carry_on" } else { "sell_again" }));
        }
        true
    })();
    if halt() {
        return None;
    }
    if !ok {
        say(&format!("WARN sell_step_failed step={step} why={} then=leave_shop", if stop() { "timeout" } else { "no_click" }));
    }
    if !leave_shop(halt, say) && halt() {
        return None;
    }
    (ok || n_done > 0).then_some(n_done)
}

fn shop_text(t: &str) -> String {
    t.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || "/.,".contains(*c)).collect()
}

/// OCR of part of the shop as (squashed text, x, y) on screen.
fn lines(area: &str) -> Vec<Text> {
    let Some(b) = points::get(area) else { return Vec::new() };
    ocr::read(&game::grab(b))
        .into_iter()
        .map(|l| (shop_text(&l.text), b.0 as f64 + l.cx(), b.1 as f64 + l.cy()))
        .collect()
}

fn text(area: &str) -> String {
    lines(area).into_iter().map(|l| l.0).collect()
}

fn like(seen: &str, want: &str) -> bool {
    seen.contains(want) || difflib::ratio(seen, want) >= 0.8
}

/// Fish points from the shop's top bar (or a price), or None. Only a number written the way the shop writes it
/// counts: while the points count up the digits roll over each other ("342,4433", "3433,282").
fn read_points(area: &str) -> Option<f64> {
    let shape = points::get(area).and_then(|b| crate::digits::read(&game::grab(b)));
    // the whole text or nothing: "B,609" is 13,609 and "17b" was 178
    let t = shape.unwrap_or_else(|| text(area));
    let m = re!(r"^(\d{1,3}(?:,\d{3})*|\d{1,3}\.\d+)([km]?)$").captures(&t)?;
    suffixed(&m[1], &m[2])
}

/// Fish points read the same twice in a row once they stop counting up, or None.
fn steady_points(halt: Halt) -> Option<f64> {
    let (mut last, end) = (None, mono() + STEADY_S * LIMIT.get());
    while mono() < end {
        let p = read_points(FISH_POINTS);
        if p.is_some() && p == last {
            return p;
        }
        last = p;
        if !nap(0.25, halt) {
            return None;
        }
    }
    None
}

/// (typed, most) from the "250 / 1,000" line. Only the line with the slash: prices behind show through.
fn read_amount() -> (i64, Option<i64>) {
    let shape = points::get(AMOUNT_TEXT).and_then(|b| crate::digits::read(&game::grab(b))).filter(|t| t.contains('/'));
    let got: Vec<String> = shape.map_or_else(|| lines(AMOUNT_TEXT), |t| vec![(t, 0.0, 0.0)]).into_iter().map(|l| l.0).collect();
    let mut slashed: Vec<String> = got.iter().filter(|t| t.contains('/')).cloned().collect();
    if slashed.is_empty() {
        slashed.push(got.concat());
    }
    let n = |s: &str| s.replace(',', "").parse::<i64>().ok();
    for t in slashed {
        if let Some(m) = re!(r"^(\d[\d,]*)/(\d[\d,]*)?").captures(&t) {
            return (n(&m[1]).unwrap_or(0), m.get(2).and_then(|g| n(g.as_str())));
        }
    }
    (0, None)
}

/// Is the Confirm Purchase window up?
fn popup() -> bool {
    text("fishingShopBuyConfirmHeader").contains("confirm")
}

/// Shut the Confirm Purchase window (if asked or seen), the shop, then Flarg's dialogue.
fn shut(halt: Halt, sure: bool) -> bool {
    if sure || popup() {
        points::click(POPUP_X, 0.3);
    }
    let closed = points::click("fishingShopCloseButton", 0.2);
    if nap(0.4, halt) {
        points::leave_dialogue(true);
    }
    closed
}

/// The saved auto-buy list as (item, amount or None = all), empty when it is off.
pub fn shop_wanted() -> Vec<(String, Option<i64>)> {
    let cfg = crate::cfg::load();
    let items = cfg.get("fish_shop").and_then(|v| v.as_object());
    match (cfg.get("fish_shop_on").and_then(|v| v.as_bool()), items) {
        (Some(true), Some(items)) => items
            .iter()
            .map(|(n, q)| {
                let daily = DAILY.iter().find(|d| d.0 == n).map(|d| d.1);
                (n.clone(), daily.or(q.as_i64().filter(|q| *q > 0).map(|q| q.min(MOST_WANTED))))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Seconds until the shop restocks, from the timer left of the fish points, or None.
fn restock_left() -> Option<f64> {
    let b = points::get(FISH_POINTS)?;
    let (x, w) = (b.0 as f64, (b.2 - b.0) as f64);
    let img = game::grab(((x - 2.6 * w).round() as i32, b.1, (x - 1.1 * w).round() as i32, b.3));
    let t: String =
        ocr::lines(&img).concat().to_lowercase().replace('o', "0").chars().filter(|c| c.is_ascii_digit() || "hms".contains(*c)).collect();
    let m = re!(r"(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)$|(?:(\d+)h)?(?:(\d+)m)$|(?:(\d+)h)$").captures(&t)?;
    let n = |of: &[usize]| of.iter().find_map(|i| m.get(*i)).and_then(|g| g.as_str().parse::<f64>().ok()).unwrap_or(0.0);
    Some(n(&[1, 4, 6]) * 3600.0 + n(&[2, 5]) * 60.0 + n(&[3]))
}

/// Scroll the Buy grid; down for a positive count.
fn wheel(notches: i32) -> bool {
    let Some(at) = points::centre(BUY_GRID) else { return false };
    let go = || false;
    input::glide(at.0, at.1); // Roblox scrolls only what it has seen the mouse over
    input::move_to(at.0 + 3, at.1 + 3, input::MOVE_DELAY_S);
    nap(0.3, &go);
    for _ in 0..notches.abs() {
        input::wheel(-notches.signum());
        game::paced(0.08);
    }
    nap(0.4, &go)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Got {
    /// How many; 0 if sold out or unaffordable.
    N(i64),
    /// Pressed, but the fish points didn't go down.
    Unsure,
    No,
}

/// Buy `amount` of `item` (None: all there are, as many as the points pay for) at Flarg, his choices showing.
/// However it ends, the shop is shut after it: left open, the mouse hangs in it and the walk back goes nowhere.
pub fn buy(halt: Halt, item: &str, amount: Option<i64>, say: Say) -> R<Got> {
    let got = buy_steps(halt, item, amount, say);
    for _ in 0..3 {
        if halt() || !shop_open() {
            break;
        }
        say("shop_still_open next=shut");
        shut(halt, false);
    }
    got
}

fn buy_steps(halt: Halt, item: &str, amount: Option<i64>, say: Say) -> R<Got> {
    let want = squash(item);
    *LAST_BUY.lock() = LastBuy::default();
    let zero = |why: &'static str, sure: bool| {
        LAST_BUY.lock().why = why;
        Ok(if shut(halt, sure) { Got::N(0) } else { Got::No })
    };
    if !points::click("dialogueChoice[1 of 1]", 0.4) || points::leave_dialogue(false) && !nap(0.3, halt) {
        return Ok(Got::No);
    }
    if until(&shop_open, 3.0, halt).is_none() {
        return Ok(Got::No); // shop drawn, or the Buy click is lost
    }
    LAST_BUY.lock().restock = restock_left();
    let (mut grid, mut hit) = (Vec::new(), None);
    let find = |g: &[Text]| g.iter().find(|q| is_item(&q.0, &want)).cloned();
    for go in 0..3 {
        // retry a Buy click that came too early
        if halt() || !points::click("fishingShopBuyTab", 0.5) {
            return Ok(Got::No);
        }
        if popup() {
            points::click(POPUP_X, 0.3); // left up earlier, covers the grid
        }
        // the page takes a moment to draw
        let drawn = mono() + 3.0 * LIMIT.get();
        loop {
            grid = grid_lines();
            hit = find(&grid);
            if hit.is_some() || grid.len() > 3 || mono() > drawn {
                break;
            }
            if !nap(0.3, halt) {
                return Ok(Got::No);
            }
        }
        if !grid.is_empty() && hit.is_none() {
            for step in std::iter::once(-4 * SCROLLS).chain((0..SCROLLS).map(|_| 3)) {
                if halt() || !wheel(step) {
                    return Ok(Got::No);
                }
                grid = grid_lines();
                hit = find(&grid);
                if hit.is_some() {
                    break;
                }
            }
        }
        if hit.is_some() {
            break;
        }
        say(&format!("buy_tab_retry go={}", go + 1));
        if go > 0 && !grid.is_empty() {
            break; // looked through all of it twice: it isn't there
        }
    }
    let Some((_, x, y)) = hit else {
        let read: Vec<&str> = grid.iter().map(|q| q.0.as_str()).collect();
        say(&format!("WARN buy_item_missing item=\"{item}\" read=[{}]", read.join(",")));
        shut(halt, false);
        return Ok(Got::No);
    };
    let (w, h) = points::get(SLOT).map_or((0.0, 0.0), |b| ((b.2 - b.0) as f64, (b.3 - b.1) as f64));
    if grid.iter().any(|q| q.0.contains("soldout") && (q.1 - x).abs() < w / 2.0 && q.2 - y > -h / 2.0 && q.2 - y < h / 4.0) {
        say(&format!("buy_sold_out item=\"{item}\" at=grid"));
        return zero("sold_out", false);
    }
    let (mut picked, mut seen) = (false, String::new());
    // the name, then the picture above it: a click can get lost, or the name may not take one
    for up in [0.0, 0.2, 0.4] {
        if halt() || !input::click(x as i32, (y - up * h) as i32, false) {
            return Ok(Got::No);
        }
        let named = || picked_names().iter().any(|n| is_item(n, &want));
        match until(&named, 1.5, halt) {
            None => return Ok(Got::No),
            Some(p) => picked = p,
        }
        if picked {
            break;
        }
        seen = picked_names().join(",");
    }
    if !picked {
        say(&format!("WARN buy_pick_failed item=\"{item}\" read=\"{seen}\" at={x:.0},{y:.0}"));
        game::screenshot("fishing_shop_missed.png");
        shut(halt, false);
        return Ok(Got::No);
    }
    let mut opened = false;
    for _ in 0..2 {
        // retry a lost click
        if halt() || !points::click("fishingShopBuyPurchaseButton", 0.5) {
            return Ok(Got::No);
        }
        match until(&popup, 1.5, halt) {
            None => return Ok(Got::No),
            Some(o) => opened = o,
        }
        if opened {
            break;
        }
    }
    if !opened {
        say(&format!("WARN buy_no_confirm item=\"{item}\" maybe=sold_out"));
        return zero("sold_out", false);
    }
    if text(AMOUNT_TEXT).contains("soldout") {
        say(&format!("buy_sold_out item=\"{item}\" at=confirm"));
        return zero("sold_out", true);
    }
    let (mut shown_n, most) = read_amount(); // "1 / 1,000": the box starts at 1, so the price is for one
    let unit = if shown_n == 1 { read_points(CONFIRM) } else { None }.filter(|u| *u > 0.0);
    let before = steady_points(halt);
    saw_points(before);
    if let Some(u) = unit {
        KNOWN.lock().prices.insert(want.clone(), u);
    }
    let mut n = amount.unwrap_or_else(|| {
        // all: the stock, as many as the points pay for
        let a = most.unwrap_or(1).min(MAX_BUY);
        match (unit, before) {
            (Some(u), Some(b)) => a.min((b / u).floor() as i64),
            _ => a,
        }
    });
    if let Some(most) = most.filter(|m| n > *m) {
        say(&format!("WARN buy_amount_capped allowed={most} want={n}"));
        n = most;
    }
    let need = unit.unwrap_or(1.0) * n as f64; // every item costs 1+ points each
    if n < 1 || before.map_or(false, |b| need > b) {
        say(&format!("WARN buy_no_points n={n} item=\"{item}\" cost={need:.0} points={:.0}", before.unwrap_or(0.0)));
        return zero("no_points", true); // pressing it now leaves the button dead
    }
    if n != 1 {
        // only another amount is typed; then the price buys
        for _ in 0..2 {
            // retry a lost click or key
            if halt() || !points::click(AMOUNT_BOX, 0.2) {
                return Ok(Got::No);
            }
            input::type_term(&n.to_string(), true)?;
            press("enter", 0.05)?; // the box takes the amount on Enter
            nap(0.3, halt);
            shown_n = read_amount().0;
            if most.map_or(false, |m| shown_n > m) {
                shown_n /= 10; // "2501/1,000": the last digit is the misread /
            }
            if shown_n != n {
                // the line lags: the box itself shows what was typed
                let typed: String = text(AMOUNT_BOX).chars().filter(char::is_ascii_digit).collect();
                shown_n = typed.parse().unwrap_or(shown_n);
            }
            if shown_n == n {
                break;
            }
        }
        if shown_n != n {
            // never a buy of the wrong amount
            say(&format!("WARN buy_amount_wrong shown={shown_n} want={n}"));
            shut(halt, true);
            return Ok(Got::No);
        }
    }
    if halt() || !points::click(CONFIRM, 0.3) {
        return Ok(Got::No);
    }
    let stop = game::aborted; // pressed: wait for the answer, or the buy repeats
    // half the price: the points bar rounds big numbers (12.3k)
    let paid = || before.map_or(false, |b| b - read_points(FISH_POINTS).filter(|p| *p > 0.0).unwrap_or(b) >= need / 2.0);
    if until(&|| paid() || !popup(), BUY_WAIT_S, &stop).is_none() {
        return Ok(Got::No);
    }
    let took = if before.is_some() { until(&paid, 1.5, &stop) } else { Some(!popup()) }; // points redraw a bit after
    let Some(mut took) = took.filter(|_| !stop()) else { return Ok(Got::No) };
    let after = if took { read_points(FISH_POINTS) } else { steady_points(&stop) };
    let show = |v: Option<f64>| v.map_or("?".to_string(), |v| format!("{v:.0}"));
    if let (false, Some(b)) = (took, before) {
        if after.map_or(true, |a| a > b + need / 2.0) {
            // can't go up: misread
            say(&format!("WARN buy_points_unsure item=\"{item}\" points_before={b:.0} points_after={}", show(after)));
            took = true;
        }
    }
    if !took {
        say(&format!("WARN buy_unconfirmed item=\"{item}\" points_before={} points_after={}", show(before), show(after)));
        shut(halt, false);
        return Ok(Got::Unsure);
    }
    LAST_BUY.lock().why = "bought";
    saw_points(match (after, before) {
        (Some(a), Some(b)) if a <= b => Some(a),
        (_, b) => b.map(|b| b - need),
    });
    say(&format!("bought n={n} item=\"{item}\" points_before={} points_after={}", show(before), show(after)));
    shut(halt, false);
    Ok(Got::N(n))
}

// ================================================================ the session
/// The part of a session other windows and the app look at.
#[derive(Default)]
pub struct State {
    pub at_spot: Flag,
    pub line_out: Flag,
    pub zoomed: Flag,
    pub hold: Flag,      // merchant: land the fish, then stop casting
    pub pause: Flag,     // SC/BR: land the fish, then wait uncast
    pub recast: Flag,    // screen used elsewhere: recast
    pub wait_cast: Flag, // at the spot, but no cast till every account is there
    pub caught: AtomicU32,
    pub idle: AtomicI32,
    pub cast_at: Mutex<Option<f64>>,
    /// Clicks of a catch reeled while another window reeled.
    pub side: Mutex<Option<Option<u32>>>,
    pub rejoin: Mutex<Option<String>>,
}

impl State {
    /// We got moved (rejoin, merchant teleport): walk back before casting.
    pub fn lost(&self) {
        for f in [&self.at_spot, &self.line_out, &self.zoomed, &self.hold] {
            f.set(false);
        }
    }
    pub fn caught(&self) -> u32 {
        self.caught.load(Ordering::Relaxed)
    }
    fn waits(&self) -> bool {
        self.pause.on() || self.hold.on()
    }
}

type Wants = Box<dyn Fn() -> Vec<(String, Option<i64>)> + Send>;

pub struct Options {
    pub vip: bool,
    pub sell_every: u32,
    pub sell_amount: u32,
    pub sell_all: bool,
    pub full_check: bool,
    /// Walk the imported AHK routes (fishing_paths.json).
    pub paths: bool,
}

/// One fishing session: get to the spot, catch, and step through a failsafe when nothing bites.
pub struct Fisher {
    pub s: Arc<State>,
    vip: bool,
    pub shop_route: Route,
    pub spot_route: Route,
    sell_every: u32,
    sell_amount: u32,
    sell_all: bool,
    full_check: bool,
    say: Arc<dyn Fn(&str) + Send + Sync>,
    pub report: Option<Arc<dyn Fn(&str) + Send + Sync>>, // failsafe steps go to the webhook
    stage: u32,
    pub since_sell: u32,
    lost_run: u32,
    dry: u32,
    pub after_sell: bool,
    pub to_buy: Option<(String, Option<i64>)>,
    pub bought: Option<Got>,
    pub shop_list: Wants, // auto-buy at Flarg, once per restock
    shop_next: HashMap<String, f64>,
    shop_trip_at: f64,
    pub cut: Box<dyn Fn() -> String + Send>, // why to stop the walk ("" = keep walking)
    pub alive: Box<dyn Fn() + Send>,         // each Sell All: a long sell trip is not a stall
    /// With alts: seconds until this account may cast (true claims the turn).
    pub cast_turn: Option<Box<dyn Fn(bool) -> f64 + Send>>,
    unbarred: Option<f64>, // cast already logged as lit with no bar
    pub nudged: bool,
    lost_walks: u32,
    // imported routes
    pub paths: bool,
    pub no_cast: bool,
    pub full: bool,
    pub walked_at: f64,
    pub at_spawn: bool,
    pub joined: Box<dyn Fn() -> f64 + Send>, // when the last server join was
}

impl Fisher {
    pub fn new(o: Options, say: Arc<dyn Fn(&str) + Send + Sync>) -> Fisher {
        let (shop_route, spot_route) = walks(o.vip);
        SEEN.lock().bugged = false;
        Fisher {
            s: Arc::new(State::default()), vip: o.vip, shop_route, spot_route, sell_every: o.sell_every,
            sell_amount: o.sell_amount.max(1), sell_all: o.sell_all, full_check: o.full_check, say, report: None, stage: 0,
            since_sell: 0, lost_run: 0, dry: 0, after_sell: false, to_buy: None, bought: None,
            shop_list: Box::new(Vec::new), shop_next: HashMap::new(), shop_trip_at: 0.0, cut: Box::new(String::new),
            alive: Box::new(|| {}), cast_turn: None, unbarred: None, nudged: false, lost_walks: 0, paths: o.paths,
            no_cast: false, full: false, walked_at: 0.0, at_spawn: false, joined: Box::new(|| 0.0),
        }
    }

    pub fn say(&self, m: &str) {
        (self.say)(m)
    }

    fn turn(&self, claim: bool) -> f64 {
        self.cast_turn.as_ref().map_or(0.0, |f| f(claim))
    }

    fn idle(&self) -> i32 {
        self.s.idle.load(Ordering::Relaxed)
    }

    pub fn cast(&mut self, halt: Halt, zoom: Option<f64>) -> R<bool> {
        if self.no_cast {
            return Ok(!halt()); // shop leg of a reset-and-walk-again route: cast after the fish walk
        }
        self.s.recast.set(false); // a second cast would hit Exit and cancel this one
        if self.turn(true) > 0.0 {
            self.s.recast.set(true); // another account just cast: this one waits its turn
            self.s.line_out.set(false);
            return Ok(!halt());
        }
        let zoom = zoom.unwrap_or(if self.s.zoomed.on() { ZOOM_TOPUP_S } else { ZOOM_OUT_S });
        let got = cast(halt, zoom, self.full_check)?;
        if got == Cast::Full {
            return Ok(self.full_bag(None));
        }
        self.after_sell = false;
        let ok = got == Cast::Out && nap(0.5, halt);
        if ok {
            self.s.zoomed.set(true);
            self.lost_walks = 0;
        }
        self.s.line_out.set(ok);
        *self.s.cast_at.lock() = Some(mono());
        self.s.idle.store(icon_level(), Ordering::Relaxed);
        let mut s = SEEN.lock();
        s.peak = 0;
        s.dipped = false;
        Ok(ok)
    }

    /// Sell, or rejoin if it's still full on the first cast after selling. `why`: not seen as full, just stuck.
    fn full_bag(&mut self, why: Option<String>) -> bool {
        self.full = true;
        self.s.line_out.set(false);
        self.s.at_spot.set(false);
        if self.after_sell {
            self.ask_rejoin(format!("{} right after selling", why.as_deref().unwrap_or("inventory still full")));
        } else {
            self.failsafe(&format!("{}: selling", why.as_deref().unwrap_or("inventory full")), true);
        }
        self.since_sell = 0;
        true
    }

    pub fn ask_rejoin(&mut self, why: String) {
        self.failsafe(&format!("{why}: rejoining"), true);
        *self.s.rejoin.lock() = Some(why);
    }

    pub fn failsafe(&mut self, what: &str, send: bool) {
        self.say(&format!("WARN failsafe msg=\"{what}\""));
        if let (Some(r), true) = (&self.report, send) {
            let mut c = what.chars();
            r(&c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str()));
        }
        catch_shut(); // a catch window over the shop hides its buttons
        let closed = |what: &str| self.say(&format!("WARN left_open_closed what=\"{what}\""));
        if confirm_shown() && confirm_off(&game::aborted) == Some(true) {
            closed("Sell Confirm"); // it blocks Close
        }
        points::click("fishingShopCloseButton", 0.2); // a leftover shop covers all, so do these
        if memmatch::shut_board() {
            closed("Memory Match");
        }
        if game::shut_daily() {
            closed("Daily Rewards");
        }
        if points::leave_dialogue(true) {
            closed("NPC dialogue");
        }
        let say = |m: &str| self.say(m);
        if points::skip_talk(&say) {
            closed("NPC talk");
        }
    }

    /// Press Exit, only if it's showing (the same spot is Fish otherwise).
    pub fn reel_in(&mut self, halt: Halt) -> bool {
        if window_state() == Some(St::Line) {
            fclick(FISH, 0.2);
        }
        self.s.line_out.set(false);
        !halt()
    }

    /// The camera could not be squared: after a few times in a row the app rejoins.
    pub fn align_failed(&mut self, halt: Halt) {
        let n = game::ALIGN_FAILS.load(Ordering::Relaxed);
        if n >= ALIGN_REJOIN && !halt() {
            self.ask_rejoin(format!("Collection would not open or shut {n} times in a row"));
        }
    }

    pub fn to_spot(&mut self, halt: Halt, selling: bool) -> R<bool> {
        if self.paths {
            return crate::fishing_paths::to_spot(self, halt, selling);
        }
        self.plain_to_spot(halt, selling)
    }

    /// Spawn -> Flarg (buy what's asked for, then sell unless `selling` is false) -> fishing spot, then cast.
    pub fn plain_to_spot(&mut self, halt: Halt, mut selling: bool) -> R<bool> {
        self.say(&format!("walk_to_spot flarg={}", if selling { "sell" } else { "buy" }));
        self.s.zoomed.set(false); // respawn resets the camera
        fclick(CATCH_X, 0.2); // a catch left for the next cast would cover the shop
        for trip in 1..=SHOP_TRIPS {
            if !respawn(halt)? || !game::align_camera(halt) {
                self.align_failed(halt);
                return Ok(false);
            }
            let walked = walk(&self.shop_route, &|| halt() || !(self.cut)().is_empty())?;
            if !walked || !nap(0.3, halt) {
                let why = (self.cut)();
                if !why.is_empty() && !halt() {
                    self.say(&format!("walk_cut why=\"{why}\""));
                }
                return Ok(false);
            }
            if talked(halt)? {
                let mut again = false; // his choices are gone after a buy: talk again
                if self.to_buy.is_some() {
                    if !self.buy_now(halt)? {
                        return Ok(false);
                    }
                    again = true;
                }
                for item in self.shop_due() {
                    if again && !self.talk_again(halt, "buy")? {
                        break;
                    }
                    if !self.shop_buy(halt, &item)? {
                        return Ok(false);
                    }
                    again = true;
                }
                if selling && again && !self.talk_again(halt, "sell")? {
                    selling = false;
                }
                if selling {
                    let say = self.say.clone();
                    let sold = sell(halt, self.sell_amount, &|m| say(m), self.sell_all, &*self.alive);
                    match sold {
                        // 0 = bag was already empty
                        Some(n) => self.say(&format!("sell_done sell_alls={n} caught_since={}", self.since_sell)),
                        None if halt() => return Ok(false),
                        None if self.sell_every > 0 => self.say(&format!("WARN sell_failed retry_after={}", self.sell_every)),
                        None => self.say("WARN sell_failed"),
                    }
                    self.since_sell = 0;
                }
                break;
            }
            if halt() {
                return Ok(false);
            }
            let next = if trip < SHOP_TRIPS { "walk_again" } else { "fish_without_selling" };
            self.say(&format!("WARN flarg_no_dialogue attempt={trip}/{SHOP_TRIPS} next={next}"));
            points::skip_talk(&|m| self.say(m)); // a talk left up eats E
            if trip == SHOP_TRIPS && selling {
                self.since_sell = 0; // retry after the next batch, not every fish
            }
        }
        if !nap(0.2, halt) || !walk(&self.spot_route, halt)? {
            return Ok(false);
        }
        self.s.at_spot.set(true);
        self.after_sell = true;
        self.nudged = false;
        if self.s.wait_cast.on() {
            return Ok(true); // the other accounts are still walking
        }
        if !self.cast(halt, None)? {
            self.s.at_spot.set(false);
            return Ok(false);
        }
        Ok(true)
    }

    /// Buy what's asked for, his choices showing. False only on Stop.
    fn buy_now(&mut self, halt: Halt) -> R<bool> {
        let Some((item, amount)) = self.to_buy.clone() else { return Ok(true) };
        let say = self.say.clone();
        let mut got = buy(halt, &item, amount, &|m| say(m))?;
        if got == Got::Unsure && !halt() {
            // points didn't go down: once more
            press("e", 0.05)?;
            if nap(0.3, halt) && talked(halt)? {
                got = buy(halt, &item, amount, &|m| say(m))?;
            }
        }
        if halt() {
            return Ok(false);
        }
        self.to_buy = None; // one go per ask, bought or not
        let mut ok = true;
        if got == Got::Unsure {
            got = Got::No;
            ok = false;
            self.ask_rejoin(format!("fish points did not go down after buying {item} twice"));
        }
        self.bought = Some(got);
        if got == Got::No {
            self.say(&format!("ERROR buy_failed item=\"{item}\""));
        }
        Ok(ok)
    }

    fn talk_again(&self, halt: Halt, why: &str) -> R<bool> {
        press("e", 0.05)?;
        if nap(0.3, halt) && talked(halt)? {
            return Ok(true);
        }
        if !halt() {
            self.say(&format!("WARN flarg_no_choices for={why} retry=next_trip"));
        }
        Ok(false)
    }

    /// An auto-buy item is due: off to Flarg after this catch (at most once per RETRY_S).
    fn shop_trip(&mut self) -> bool {
        if self.shop_due().is_empty() || mono() - self.shop_trip_at < RETRY_S {
            return false;
        }
        self.shop_trip_at = mono();
        true
    }

    /// Auto-buy items whose restock (or retry) time has come.
    fn shop_due(&self) -> Vec<String> {
        let now = mono();
        (self.shop_list)()
            .into_iter()
            .filter(|(n, q)| self.shop_next.get(n).map_or(true, |t| *t <= now) && affords(n, *q) != Some(false))
            .map(|(n, _)| n)
            .collect()
    }

    /// One auto-buy item, his choices showing; it waits for the next restock once bought or sold out.
    fn shop_buy(&mut self, halt: Halt, item: &str) -> R<bool> {
        let want = (self.shop_list)().into_iter().find(|x| x.0 == item).and_then(|x| x.1); // None: all there are
        let say = self.say.clone();
        let mut total = 0;
        let mut got;
        loop {
            // over MAX_BUY: one batch per shop visit, talking again between
            got = buy(halt, item, want.map(|w| (w - total).min(MAX_BUY)), &|m| say(m))?;
            if halt() {
                return Ok(false);
            }
            let Got::N(n) = got else { break };
            if n < 1 {
                break;
            }
            total += n;
            if want.map_or(true, |w| total >= w) || !self.talk_again(halt, "buy")? {
                break;
            }
        }
        if let Some(w) = want.filter(|w| total > 0 && total < *w) {
            self.say(&format!("shop_auto_short item=\"{item}\" bought={total} wanted={w}"));
        }
        if total > 0 {
            got = Got::N(total);
        }
        let last = LAST_BUY.lock().clone();
        let wait = match last.why {
            "bought" | "sold_out" => last.restock.filter(|l| *l > 0.0).map_or(3600.0, |l| l + 60.0),
            "no_points" => NO_POINTS_S,
            _ if got == Got::Unsure => NO_POINTS_S, // pressed, the shop said no
            _ => RETRY_S,
        };
        self.shop_next.insert(item.to_string(), mono() + wait);
        let why = if last.why.is_empty() { "failed" } else { last.why };
        self.say(&format!("shop_auto item=\"{item}\" got={got:?} why={why} next_s={wait:.0}"));
        Ok(true)
    }

    /// Reset, walk to Flarg, buy (no selling, the fish count carries on), back to the spot and cast.
    pub fn buy_trip(&mut self, halt: Halt, item: &str, amount: i64) -> R<bool> {
        self.to_buy = Some((item.to_string(), Some(amount)));
        self.s.at_spot.set(false);
        self.s.line_out.set(false);
        let r = self.to_spot(halt, false);
        self.to_buy = None;
        r
    }

    fn recast_unless_waiting(&mut self, halt: Halt) -> R<bool> {
        self.s.line_out.set(false);
        if self.s.waits() {
            return Ok(true);
        }
        self.cast(halt, None)
    }

    fn foiled(&mut self, halt: Halt, how: &str) -> R<bool> {
        self.say(&format!("WARN catch_failed {how}"));
        self.recast_unless_waiting(halt)
    }

    fn no_bite_for(&self) -> bool {
        self.s.cast_at.lock().map_or(true, |t| mono() - t >= NO_BITE_S)
    }

    /// Wait up to `wait` s for a bite and land it. False if stopped.
    pub fn step(&mut self, halt: Halt, wait: f64) -> R<bool> {
        let s = self.s.clone();
        if s.rejoin.lock().is_some() {
            return Ok(!halt()); // the app rejoins first
        }
        if !s.at_spot.on() {
            return self.to_spot(halt, true);
        }
        if (s.waits() || s.wait_cast.on()) && !s.line_out.on() {
            return Ok(!halt());
        }
        if s.recast.on() {
            if self.turn(false) > 0.0 {
                return Ok(!halt());
            }
            s.recast.set(false);
            fclick(CATCH_X, 0.1);
            return self.cast(halt, None);
        }
        let mut from_side = s.side.lock().take();
        if from_side.is_some() || bitten(wait, halt, self.idle()) {
            let clicks = from_side.take().unwrap_or_else(|| reel(halt));
            return self.landed(halt, clicks);
        }
        if halt() {
            return Ok(false);
        }
        let st = window_state();
        if st == Some(St::Failed) {
            fclick(CATCH_X, 0.1);
            return self.foiled(halt, "when=before_reel");
        }
        if st == Some(St::Catch) {
            // catch window came late
            fclick(CATCH_X, 0.1);
            self.since_sell += 1;
            let n = s.caught.fetch_add(1, Ordering::Relaxed) + 1;
            self.say(&format!("catch n={n} late=true"));
            return self.recast_unless_waiting(halt);
        }
        if points::dialogue_up() {
            // Mari, Jake... talked over the Fishing window
            self.say("WARN dialogue_over_fishing then=leave");
            points::leave_dialogue(true);
            return if s.line_out.on() || s.waits() { Ok(!halt()) } else { self.cast(halt, None) };
        }
        if st == Some(St::Fish) && nap(0.3, halt) && window_state() == Some(St::Fish) {
            if s.waits() {
                s.line_out.set(false);
                return Ok(true);
            }
            self.dry += 1;
            if self.dry > DRY_CASTS {
                self.dry = 0;
                let why = (!bag_full()).then(|| format!("the line would not go out {} times", DRY_CASTS + 1));
                return Ok(self.full_bag(why));
            }
            self.say(&format!("WARN line_not_out dry={}/{DRY_CASTS}", self.dry));
            return self.cast(halt, None);
        }
        if st.is_none() && !s.line_out.on() && self.no_menu(halt) {
            // line out: wait for the fish, no step or reset
            if self.nudged {
                // once per walk: the second time, walk again
                self.say("WARN fish_menu_missing then=walk_to_spot");
                self.lost_walks += 1;
                if self.lost_walks >= 2 {
                    // twice off the spot: walking at the other speed
                    self.lost_walks = 0;
                    self.vip = !self.vip;
                    (self.shop_route, self.spot_route) = walks(self.vip);
                    let then = if self.vip { "vip" } else { "no_vip" };
                    self.say(&format!("WARN spot_missed_twice then={then}_walks hint=\"check the VIP setting\""));
                }
                s.at_spot.set(false);
                return Ok(!halt());
            }
            self.nudged = true;
            self.say("WARN fish_menu_missing then=w_200ms");
            press("w", 0.2)?; // nudged off the pad: a step brings the menu back
            if !nap(0.5, halt) {
                return Ok(false);
            }
            return if window_state() == Some(St::Fish) { self.cast(halt, None) } else { Ok(!halt()) };
        }
        if !self.no_bite_for() {
            return Ok(!halt());
        }
        self.no_bite(halt, None)
    }

    fn landed(&mut self, halt: Halt, clicks: Option<u32>) -> R<bool> {
        let s = self.s.clone();
        let Some(clicks) = clicks else {
            if !self.no_bite_for() {
                let at = *s.cast_at.lock();
                if at != self.unbarred {
                    // once per cast, not every look
                    self.unbarred = at;
                    self.say(&format!("WARN bite_no_bar peak={} needs={}", SEEN.lock().peak, cutoff(self.idle())));
                }
                return Ok(!halt());
            }
            self.say(&format!("WARN bite_no_bar_timeout wait_s={NO_BITE_S:.0}"));
            return self.no_bite(halt, None);
        };
        let mut landed = close_catch(halt);
        if halt() || landed == Landed::Stopped {
            return Ok(false);
        }
        self.stage = 0;
        self.dry = 0;
        if landed == Landed::Failed {
            return self.foiled(halt, &format!("reel_clicks={clicks}"));
        }
        self.lost_run = if landed == Landed::Lost { self.lost_run + 1 } else { 0 };
        if self.lost_run >= LOST_RUN {
            if self.lost_run == LOST_RUN {
                self.say(&format!("WARN catch_window_unseen lost_run={LOST_RUN} reels_count_as_catch=true"));
            }
            fclick(CATCH_X, 0.1);
            landed = Landed::Caught;
        }
        if landed == Landed::Lost {
            if window_state() == Some(St::Line) {
                self.say(&format!("WARN catch_window_missing reel_clicks={clicks} line_out=true"));
                return Ok(true); // casting now would press Exit
            }
            self.say(&format!("WARN catch_lost reel_clicks={clicks}"));
            return self.recast_unless_waiting(halt);
        }
        let n = s.caught.fetch_add(1, Ordering::Relaxed) + 1;
        self.since_sell += 1;
        let bag = if self.sell_every > 0 { format!(" bag={}/{}", self.since_sell, self.sell_every) } else { String::new() };
        self.say(&format!("catch n={n} reel_clicks={clicks}{bag}"));
        if s.hold.on() || self.sell_every > 0 && self.since_sell >= self.sell_every || self.shop_trip() {
            s.at_spot.set(false);
            s.line_out.set(false);
            return Ok(true);
        }
        if s.pause.on() {
            s.line_out.set(false);
            self.say("cast_paused until=sc_br");
            return Ok(true);
        }
        if !self.fish_button(halt) {
            return self.no_bite(halt, Some(format!("no Fish button {FISH_BUTTON_S:.0} s after the catch")));
        }
        self.cast(halt, None)
    }

    /// No fishing window at all on three looks in a row (a moment's blank is just a redraw).
    fn no_menu(&self, halt: Halt) -> bool {
        (0..3).all(|_| window_state().is_none() && nap(0.15, halt))
    }

    /// The Fish button back within FISH_BUTTON_S of shutting the catch window (its X pressed again if still up).
    fn fish_button(&self, halt: Halt) -> bool {
        let fish = |st: Option<St>| st == Some(St::Fish);
        let mut st = wait_state(&fish, FISH_BUTTON_S / 2.0, halt);
        if done(st) {
            fclick(CATCH_X, 0.1);
        }
        if !fish(st) {
            st = wait_state(&fish, FISH_BUTTON_S / 2.0, halt);
        }
        fish(st) || halt()
    }

    /// Nothing bit for NO_BITE_S (or `why`): recast, walk back to the spot or sell, in turn.
    fn no_bite(&mut self, halt: Halt, why: Option<String>) -> R<bool> {
        if self.s.waits() {
            let what = if self.s.pause.on() { "sc_br" } else { "merchant" };
            self.say(&format!("WARN no_bite wait_s={NO_BITE_S:.0} waiting_for={what} then=reel_in"));
            return Ok(self.reel_in(halt));
        }
        self.stage = (self.stage + 1) % 4;
        let (idle, peak) = (self.idle(), SEEN.lock().peak);
        self.say(&format!("no_bite_icon stage={} idle={idle} peak={peak} needs={}", self.stage, cutoff(idle)));
        let (first, again) = match &why {
            Some(w) => (w.clone(), format!("{w} again")),
            None => (format!("no bite in {NO_BITE_S:.0} s"), "still no bite".to_string()),
        };
        let recast = self.stage == 1 || self.stage == 3;
        let what = match self.stage {
            1 | 3 => format!("{first}: casting again"),
            2 => format!("{again}: walking back to the spot"),
            _ => format!("{again}: a full bag looks like this - selling"),
        };
        self.failsafe(&what, !(why.is_some() && recast)); // a missed Fish button only recasts: log only
        fclick(CATCH_X, 0.1);
        if recast {
            if !nap(1.0, halt) {
                return Ok(false);
            }
            let zoom = self.s.zoomed.on().then_some(0.0);
            return self.cast(halt, zoom);
        }
        self.s.at_spot.set(false);
        Ok(true)
    }
}

#[cfg(test)]
mod shop_tests {
    use super::*;

    /// Names as the reader really gave them, from logs.
    #[test]
    fn misread_names() {
        for (seen, item) in [
            ("eternnlflame", "Eternal Flame"),
            ("eternalflame", "Eternal Flame"),
            ("potionofho", "Potion of Bound"),
            ("potionofbou", "Potion of Bound"),
            ("curruptaine", "Curruptaine"),
            ("curruptnine", "Curruptaine"),
            ("worppotlh/l", "Warp Potion"),
            ("worppotion", "Warp Potion"),
            ("heavenlypo", "Heavenly Potion"),
            ("heuvenlypoti", "Heavenly Potion"),
            ("null", "NULL?"),
            ("hourglass", "Hour Glass"),
            ("hourgloss", "Hour Glass"),
            ("roinvbottle", "Rainy Bottle"),
            ("windessence", "Wind essence"),
            ("windessenc", "Wind essence"),
            ("icicle", "Icicle"),
            ("luciypotion", "Lucky Potion"),
            ("lucivpotion", "Lucky Potion"),
            ("speedpotion", "Speed Potion"),
            ("hostepotion111", "Haste Potion III"),
            ("fortunepotio", "Fortune Potion III"),
            ("glndintorpoti", "Gladiator Potion"),
        ] {
            assert_eq!(item_named(seen), Some(item), "{seen}");
        }
        for seen in ["comingsoon", "1,500", "s,sno", "010", "soldout", "potion", ""] {
            assert_eq!(item_named(seen), None, "{seen}");
        }
    }
}
