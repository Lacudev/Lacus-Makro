//! Button boxes from gui_points.json, scaled to the Roblox window, then found by sight once per window size.
use crate::img::{group, Gray, Rgb, Sums};
use crate::sight::{Pic, SIGHT};
use crate::util::{mono, sleep, Say};
use crate::win::Win;
use crate::{cfg, game, input, labels, ocr};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

type Size = (i32, i32);
type Stored = HashMap<String, [i32; 4]>;
pub type Rect = (i32, i32, i32, i32);
type F4 = (f64, f64, f64, f64);

static SIZES: LazyLock<Vec<(Size, Stored)>> = LazyLock::new(|| {
    let v: Value = serde_json::from_slice(include_bytes!(concat!(env!("OUT_DIR"), "/gui_points.json"))).unwrap_or_default();
    let mut out = Vec::new();
    for (k, boxes) in v["sizes"].as_object().into_iter().flatten() {
        let Some((w, h)) = k.split_once('x') else { continue };
        let boxes = boxes
            .as_object()
            .into_iter()
            .flatten()
            .map(|(n, b)| (n.clone(), [0, 1, 2, 3].map(|i| b[i].as_f64().unwrap_or(0.0) as i32)))
            .collect();
        out.push(((w.parse().unwrap_or(0), h.parse().unwrap_or(0)), boxes));
    }
    out
});


const WINDOWS: [&str; 3] = ["auraStorage", "inventory", "dailyRewards"]; // buttons in a centred, width-scaled window
const TOPBAR: f64 = 58.0; // Roblox top bar at 100% display scale

/// Fixed-shape windows: (left, top, width) on a w x h client.
fn frame(name: &str, w: f64, h: f64) -> Option<(f64, f64, f64)> {
    if name.starts_with("merchantShop") {
        let n = (w / 2.0).min(h * 1.15);
        return Some((0.95 * w - n, h / 2.0 - n / 4.6, n));
    }
    if name.starts_with("dialogue") {
        let n = (w / 2.0).min(h * 0.27 * 3.031);
        return Some((w / 2.0 - n / 2.0, 0.625 * h, n));
    }
    if name.starts_with("dailyShop") {
        let n = (0.4 * w).min(0.4 * h * 1.823);
        return Some((w / 2.0 - n / 2.0, h / 2.0 - n / 3.646, n));
    }
    None
}

pub fn sizes() -> Vec<Size> {
    SIZES.iter().map(|s| s.0).collect()
}
fn stored(s: Size) -> Option<&'static Stored> {
    SIZES.iter().find(|x| x.0 == s).map(|x| &x.1)
}
fn get4(s: Size, name: &str) -> Option<F4> {
    let b = stored(s)?.get(name)?;
    Some((b[0] as f64, b[1] as f64, b[2] as f64, b[3] as f64))
}

/// Closest stored size that has `name`: same shape first, then nearest height.
fn nearest(cw: i32, ch: i32, name: &str) -> Option<Size> {
    let shape = |s: &Size| ((s.0 as f64 / s.1 as f64 - cw as f64 / ch as f64).abs() * 100.0).round() as i64;
    SIZES.iter().filter(|s| s.1.contains_key(name)).map(|s| s.0).min_by_key(|s| (shape(s), (s.1 - ch).abs()))
}

fn lerp(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    let i = xs.iter().position(|v| *v >= x).unwrap_or(xs.len());
    if i == 0 || i >= xs.len() {
        // past the stored sizes: the line through all of them
        let n = xs.len() as f64;
        let (mx, my) = (xs.iter().sum::<f64>() / n, ys.iter().sum::<f64>() / n);
        let den: f64 = xs.iter().map(|v| (v - mx).powi(2)).sum();
        let k = if den > 0.0 { xs.iter().zip(ys).map(|(a, b)| (a - mx) * (b - my)).sum::<f64>() / den } else { 0.0 };
        return my + k * (x - mx);
    }
    ys[i - 1] + (ys[i] - ys[i - 1]) * (x - xs[i - 1]) / (xs[i] - xs[i - 1])
}

/// Fishing bar box at an unstored size; it is placed by width.
fn bar_box(name: &str, ow: f64, oh: f64) -> Option<F4> {
    let mut rows: Vec<(f64, f64, F4)> = SIZES
        .iter()
        .filter(|s| (s.0 .0 as f64 / s.0 .1 as f64 - 16.0 / 9.0).abs() < 0.01)
        .filter_map(|s| Some((s.0 .0 as f64, s.0 .1 as f64, get4(s.0, name)?)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    if rows.is_empty() {
        return None;
    }
    let ws: Vec<f64> = rows.iter().map(|r| r.0).collect();
    let at = |f: &dyn Fn(&(f64, f64, F4)) -> f64| lerp(&ws, &rows.iter().map(f).collect::<Vec<_>>(), ow);
    let (bw, bh) = (at(&|r| r.2 .2), at(&|r| r.2 .3));
    let cx = ow / 2.0 + at(&|r| r.2 .0 + r.2 .2 / 2.0 - r.0 / 2.0);
    let cy = 0.797 * oh - at(&|r| 0.797 * r.1 - r.2 .1 - r.2 .3 / 2.0); // bottom at 0.797 of height
    Some((cx - bw / 2.0, cy - bh / 2.0, bw, bh))
}

/// The catch window at an unstored size: centred and not a plain stretch.
fn result_box(name: &str, ow: f64, oh: f64, size: Size) -> Option<F4> {
    let width = |w: f64, h: f64| (0.185 * w + 250.0).min(0.8 * (0.185 * h + 250.0));
    let (l, t, bw, bh) = get4(size, name)?;
    let (sw, sh) = (size.0 as f64, size.1 as f64);
    let k = width(ow, oh) / width(sw, sh);
    Some((ow / 2.0 + (l - sw / 2.0) * k, oh / 2.0 + (t - sh / 2.0) * k, bw * k, bh * k))
}

fn rd(v: f64) -> i32 {
    v.round_ties_even() as i32
}

/// (left, top, right, bottom) on screen from the stored boxes and scaling rules, or None with no Roblox window.
pub fn rule_box(name: &str) -> Option<Rect> {
    let w = game::roblox_window()?;
    let (x0, y0, cw, ch) = game::client_rect(&w);
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let s = game::window_scale(&w);
    let (x0, y0, cw, ch) = (x0 as f64, y0 as f64, cw as f64, ch as f64);
    let own = (rd(cw / s), rd(ch / s)); // Roblox layout size, before DPI stretch
    let exact = stored(own).map_or(false, |b| b.contains_key(name)); // a size stored before this box was added scales from another
    let mut size = if exact { own } else { nearest(own.0, own.1, name)? };
    let (mut l, mut t, mut bw, mut bh) = get4(size, name)?;
    let (sw, sh) = (size.0 as f64, size.1 as f64);
    if !exact && WINDOWS.iter().any(|p| name.starts_with(p)) {
        let s = cw / sw; // half the client wide, fixed shape: width sets the scale
        let y = |v: f64| rd(y0 + ch / 2.0 + (v - sh / 2.0) * s);
        return Some((rd(x0 + l * s), y(t), rd(x0 + (l + bw) * s), y(t + bh)));
    }
    if !exact {
        if let (Some((fl, ft, fw)), Some((ol, ot, ow))) = (frame(name, sw, sh), frame(name, cw, ch)) {
            let k = ow / fw;
            return Some((
                rd(x0 + ol + (l - fl) * k), rd(y0 + ot + (t - ft) * k),
                rd(x0 + ol + (l + bw - fl) * k), rd(y0 + ot + (t + bh - ft) * k),
            ));
        }
        if name.starts_with("fishingMinigame") {
            let (ow, oh) = (own.0 as f64, own.1 as f64);
            (l, t, bw, bh) = if name.contains("Result") { result_box(name, ow, oh, size)? } else { bar_box(name, ow, oh)? };
            size = own;
        }
    }
    let (sx, sy) = (cw / size.0 as f64, ch / size.1 as f64);
    if !exact && name.starts_with("collection") {
        // Collection sits below the fixed-height top bar
        let bar = TOPBAR * s;
        let y = |v: f64| rd(y0 + bar + (v - TOPBAR) * (ch - bar) / (size.1 as f64 - TOPBAR));
        return Some((rd(x0 + l * sx), y(t), rd(x0 + (l + bw) * sx), y(t + bh)));
    }
    Some((rd(x0 + l * sx), rd(y0 + t * sy), rd(x0 + (l + bw) * sx), rd(y0 + (t + bh) * sy)))
}

const SURE: f64 = 0.7; // sight score (lower of edges and brightness) that counts as found
const REACH: f64 = 0.03; // how far from the rule spot to look, share of client height
const REACH_EXACT: f64 = 0.01; // same at a size with exact stored boxes
const SCALE_LO: f64 = 0.8; // size against the rule box, 0.03 steps, then 0.25% steps around the best
const SCALE_HI: f64 = 1.25;
const BUSY: f64 = 0.3; // a spot needs this share of the picture's edge detail (plain areas match anything)
const RETRY_S: f64 = 30.0; // a window that was not up is looked for again after this
const AGREE: f64 = 2.0; // px two looks may differ by (a window still sliding in moves more)
const SAME_PX: f64 = 3.0; // sight this close to the rule spot just confirms it
/// window: the part sight finds; its other buttons keep their place in it
const SEEN_BY: [(&str, &str); 6] = [
    ("mainInterface", "mainInterfaceInventory"),
    ("inventory", "inventoryItemsTab"),
    ("auraStorage", "auraStorageAuraRegularTab"),
    ("fishingShop", "fishingShopSellTab"),
    ("fishingMinigameResult", "fishingMinigameResultHeaderLabel"),
    ("fishingMinigame", "fishingMinigamePromptWindowRoot"),
];
const KEEP_SHAPE: &str = "mainInterface"; // the left buttons stay square when the rules stretch their boxes

static TRIED: Mutex<Option<HashMap<(String, String), f64>>> = Mutex::new(None);

/// The button whose look finds `name` (itself if it has a picture), or None.
fn seen_by(name: &str) -> Option<&str> {
    if SIGHT.buttons.contains_key(name) {
        return Some(name);
    }
    SEEN_BY.iter().find(|p| name.starts_with(p.0)).map(|p| p.1)
}

fn key(w: &Win) -> String {
    let s = game::window_scale(w); // spots found at one display scale don't hold at another
    let (_, _, cw, ch) = game::client_rect(w);
    let at = if (s - 1.0).abs() < 0.01 { String::new() } else { format!("@{}", (s * 100.0).round()) };
    format!("{cw}x{ch}{at}")
}

/// Find a button's window (every one with None) by sight again.
pub fn forget(name: Option<&str>) {
    let mut spots = cfg::get("seen").as_object().cloned().unwrap_or_default();
    let by = name.and_then(seen_by);
    for (_, m) in spots.iter_mut() {
        if let Some(m) = m.as_object_mut() {
            m.retain(|k, _| name.is_some() && Some(k.as_str()) != by);
        }
    }
    *TRIED.lock() = None;
    let _ = cfg::set("seen", Value::Object(spots));
}

/// Where sight found `by` at this window size: x, y (shares of the client) and size. A spot found against other
/// stored boxes is stale.
fn spot(by: &str, w: &Win, rule: Rect) -> Option<(f64, f64, f64)> {
    let conf = cfg::load();
    let at = conf.get("seen")?.get(key(w))?.get(by)?;
    let n = |i: usize| at.get(i).and_then(Value::as_f64);
    (n(3)? as i32 == rule.2 - rule.0).then_some((n(0)?, n(1)?, n(2)?))
}

/// (left, top, right, bottom) on screen, where sight found its window; None with no Roblox window.
pub fn get(name: &str) -> Option<Rect> {
    let b = rule_box(name)?;
    let found = seen_by(name).and_then(|by| {
        let a = rule_box(by)?;
        let w = game::roblox_window()?;
        Some((a, spot(by, &w, a)?, game::client_rect(&w)))
    });
    let Some((a, (fx, fy, k), (x0, y0, cw, ch))) = found else { return Some(b) };
    let mid = |p: i32, q: i32, r: i32, s: i32| ((p + q) - (r + s)) as f64 / 2.0 * k;
    let cx = x0 as f64 + fx * cw as f64 + mid(b.0, b.2, a.0, a.2);
    let cy = y0 as f64 + fy * ch as f64 + mid(b.1, b.3, a.1, a.3);
    let (hw, hh) = ((b.2 - b.0) as f64 / 2.0 * k, (b.3 - b.1) as f64 / 2.0 * k);
    Some((rd(cx - hw), rd(cy - hh), rd(cx + hw), rd(cy + hh)))
}

/// Best (score, x, y) of one picture scaled by kx, ky, scored by edges and brightness.
fn try_pic(e: &Gray, grey: &Gray, sums: &Sums, pic: &Pic, kx: f64, ky: f64) -> Option<(f64, f64, f64)> {
    let (tw, th) = (rd(pic.grey.w as f64 * kx) as usize, rd(pic.grey.h as f64 * ky) as usize);
    if tw.min(th) < 6 || tw > e.w || th > e.h {
        return None;
    }
    let small = pic.grey.resize(tw, th);
    let tpl = small.edges(1.0);
    let mut r = crate::img::match_with(e, &tpl, sums);
    let least = BUSY * tpl.var();
    for y in 0..r.h {
        for x in 0..r.w {
            if sums.var(x, y, tw, th) < least {
                r.data[y * r.w + x] = -1.0;
            }
        }
    }
    let (v, x, y) = r.peak();
    let mut v = v as f64;
    if v > -1.0 {
        v = v.min(labels::score_at(grey, &small, x, y));
    }
    Some((v, x as f64 + (pic.l + pic.w / 2.0) * kx, y as f64 + (pic.t + pic.h / 2.0) * ky))
}

/// Picture scale (x, y) that matches rule box b.
fn scale_of(name: &str, pic: &Pic, b: Rect, exact: bool) -> (f64, f64) {
    let (w, h) = ((b.2 - b.0) as f64, (b.3 - b.1) as f64);
    if exact || !name.starts_with(KEEP_SHAPE) {
        return (w / pic.w, h / pic.h);
    }
    let k = (w + h) / (pic.w + pic.h);
    (k, k)
}

struct Found {
    x: f64,
    y: f64,
    score: f64,
    size: f64,
}

/// `name`'s middle in rgb near rule box b, or None if not sure.
fn find(name: &str, rgb: &Rgb, b: Rect, exact: bool) -> Option<Found> {
    let grey = rgb.gray();
    let e = grey.edges(1.0);
    let sums = Sums::new(&e);
    let mut best: Option<Found> = None;
    for pic in SIGHT.buttons.get(name)? {
        let (kx, ky) = scale_of(name, pic, b, exact);
        let mut mine: Option<Found> = None;
        let mut look = |m: f64| {
            if let Some((v, x, y)) = try_pic(&e, &grey, &sums, pic, kx * m, ky * m) {
                if mine.as_ref().map_or(true, |f| v > f.score) {
                    mine = Some(Found { x, y, score: v, size: m });
                }
            }
        };
        if exact {
            look(1.0);
        } else {
            (0..16).for_each(|i| look(SCALE_LO + 0.03 * i as f64));
        }
        if !exact {
            if let Some(mid) = mine.as_ref().map(|f| f.size) {
                for i in -8..=8 {
                    let m = (mid + 0.0025 * i as f64).clamp(SCALE_LO, SCALE_HI);
                    if let Some((v, x, y)) = try_pic(&e, &grey, &sums, pic, kx * m, ky * m) {
                        if mine.as_ref().map_or(true, |f| v > f.score) {
                            mine = Some(Found { x, y, score: v, size: m });
                        }
                    }
                }
            }
        }
        if let Some(f) = mine {
            if best.as_ref().map_or(true, |b| f.score > b.score) {
                best = Some(f);
            }
        }
    }
    best.filter(|f| f.score >= SURE)
}

/// Screen box sight searches for `name`'s pictures when its rule box is b.
fn area(name: &str, b: Rect, ch: i32, exact: bool) -> Rect {
    let r = if exact { REACH_EXACT } else { REACH } * ch as f64 + 0.5 * (b.2 - b.0).min(b.3 - b.1) as f64;
    let grow = if exact { 1.0 } else { SCALE_HI + 0.03 }; // room for the biggest size tried
    let f = (b.0 as f64, b.1 as f64, b.2 as f64, b.3 as f64);
    let mut out = (f.0 - r, f.1 - r, f.2 + r, f.3 + r);
    for p in SIGHT.buttons.get(name).into_iter().flatten() {
        let (kx, ky) = scale_of(name, p, b, exact);
        let (kx, ky) = (kx * grow, ky * grow);
        out = (
            out.0.min(f.0 - p.l * kx - r),
            out.1.min(f.1 - p.t * ky - r),
            out.2.max(f.2 + (p.grey.w as f64 - p.l - p.w) * kx + r),
            out.3.max(f.3 + (p.grey.h as f64 - p.t - p.h) * ky + r),
        );
    }
    (rd(out.0), rd(out.1), rd(out.2), rd(out.3))
}

/// Find `name`'s window by sight, once per window size, and keep the spot. True when its spot is known.
pub fn look(name: &str) -> bool {
    let (Some(by), Some(w)) = (seen_by(name), game::roblox_window()) else { return false };
    let Some(b) = rule_box(by) else { return false };
    if spot(by, &w, b).is_some() {
        return true;
    }
    let key = key(&w);
    {
        let mut t = TRIED.lock();
        let t = t.get_or_insert_with(HashMap::new);
        let id = (key.clone(), by.to_string());
        if t.get(&id).map_or(false, |at| mono() - at < RETRY_S) {
            return false;
        }
        t.insert(id, mono());
    }
    let (x0, y0, cw, ch) = game::client_rect(&w);
    let s = game::window_scale(&w);
    let exact = stored((rd(cw as f64 / s), rd(ch as f64 / s))).is_some();
    let a = area(by, b, ch, exact);
    let a = (a.0.max(x0), a.1.max(y0), a.2.min(x0 + cw), a.3.min(y0 + ch));
    if a.2 <= a.0 || a.3 <= a.1 {
        return false;
    }
    let rb = (b.0 - a.0, b.1 - a.1, b.2 - a.0, b.3 - a.1);
    let Some(first) = find(by, &game::grab(a), rb, exact) else { return false };
    sleep(0.1);
    let Some(again) = find(by, &game::grab(a), rb, exact) else { return false };
    if (first.x - again.x).abs().max((first.y - again.y).abs()) > AGREE {
        return false;
    }
    let (mx, my) = ((b.0 + b.2) as f64 / 2.0, (b.1 + b.3) as f64 / 2.0);
    let (mut x, mut y, mut m) = (a.0 as f64 + again.x, a.1 as f64 + again.y, again.size);
    if (x - mx).abs().max((y - my).abs()) <= SAME_PX && (m - 1.0).abs() <= 0.02 {
        (x, y, m) = (mx, my, 1.0); // sight agrees: keep the exact rule spot
    }
    let r = |v: f64, k: f64| (v * k).round() / k;
    let mut all = cfg::get("seen").as_object().cloned().unwrap_or_default();
    let here = all.entry(key.clone()).or_insert_with(|| Value::Object(Map::new()));
    here[by] = json!([r((x - x0 as f64) / cw as f64, 1e5), r((y - y0 as f64) / ch as f64, 1e5), r(m, 1e3), b.2 - b.0]);
    let _ = cfg::set("seen", Value::Object(all));
    note!("points", "button_seen name={by} size={key} moved={},{} scale={m:.2} score={:.2}", rd(x - mx), rd(y - my), again.score);
    true
}

/// Middle of a button. A Calibrator point wins, then where sight found it, then the stored box.
pub fn centre(name: &str) -> Option<(i32, i32)> {
    let points = game::load_points();
    if !points.is_empty() {
        if let Some(p) = game::aliases(name).iter().find_map(|k| points.get(*k)) {
            return Some(game::to_screen(*p));
        }
    }
    look(name);
    let b = get(name)?;
    Some(((b.0 + b.2).div_euclid(2), (b.1 + b.3).div_euclid(2)))
}

/// Click a button's middle. False if there's no window or Roblox won't come forward.
pub fn click(name: &str, settle: f64) -> bool {
    match centre(name) {
        Some((x, y)) if input::click(x, y, false) => {
            game::paced(settle);
            true
        }
        _ => false,
    }
}

pub fn grab(name: &str) -> Option<Rgb> {
    get(name).map(game::grab)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Choice {
    Green,
    Red,
}

/// Where the green or red dialogue choice is, or None.
pub fn choice(c: Choice) -> Option<(i32, i32)> {
    let b = get("dialogueChoicesFrame")?;
    let mask = game::grab(b).mask(|[r, g, bl]| {
        let (r, g, bl) = (r as i32, g as i32, bl as i32);
        let (main, a) = if c == Choice::Green { (g, r) } else { (r, g) };
        main >= 120 && main > a + 40 && main > bl + 40
    });
    if mask.count() < 30 {
        return None;
    }
    // biggest patch only: an aura glow can't drag it
    let p = *group(&mask, (b.0, b.1), 6, 12, 30.0).first()?;
    // buttons are outlines + text (~5% of the row); grass or bricks fill far more
    (p.2 as f64 <= 0.1 * mask.data.len() as f64).then_some((p.0 as i32, p.1 as i32))
}

/// Both choices showing, green left of red.
pub fn dialogue_up() -> bool {
    matches!((choice(Choice::Green), choice(Choice::Red)), (Some(g), Some(r)) if g.0 < r.0)
}

/// Press Leave until the dialogue is gone; `skip` clicks "Click to skip" first (no shop open).
pub fn leave_dialogue(skip: bool) -> bool {
    leave_dialogue_for(3, 0.3, skip)
}
pub fn leave_dialogue_for(tries: usize, gap: f64, skip: bool) -> bool {
    // red alone is an aura or biome, not Leave
    let leave = || if dialogue_up() { choice(Choice::Red) } else { None };
    let mut pressed = false;
    for n in 0..tries {
        let Some(mut at) = leave() else {
            if pressed {
                note!("points", "dialogue_gone presses={n}");
            }
            return pressed;
        };
        if skip {
            click("dialogueSkipDialogue", 0.2);
            match leave() {
                Some(a) => at = a,
                None => {
                    note!("points", "dialogue_gone via=skip");
                    return true;
                }
            }
        }
        note!("points", "dialogue_leave_press x={} y={} attempt={}/{tries}", at.0, at.1, n + 1);
        input::click(at.0, at.1, false);
        pressed = true;
        sleep(gap);
    }
    if pressed && dialogue_up() {
        note!("points", "WARN dialogue_leave_stuck n={tries}");
        game::screenshot("dialogue_stuck.png"); // newest only: shows what looked like a dialogue
    }
    pressed
}

const BEHIND: [&str; 6] = ["fishing", "location", "sols", "world", "main", "island"]; // the Fishing window shows these there

/// Screen boxes of a talk box's name line and its "Click to skip." line, from its text box; None if unknown.
pub fn talk_parts() -> Option<(Rect, Rect)> {
    let (l, t, r, bottom) = get("dialogueSkipDialogue")?;
    let h = (bottom - t) as f64 / 0.52; // the text box is 0.33-0.85 of the talk box's height
    let top = t as f64 - 0.33 * h;
    Some((
        (l, rd(top + 0.074 * h), r, rd(top + 0.274 * h)),
        (l, rd(top + 0.85 * h), rd(l as f64 + (r - l) as f64 * 0.2 / 0.7), rd(top + 0.925 * h)),
    ))
}

/// The speaker's name if a talk box is up (read, not by colour: choiceless ones too), else ''.
pub fn talk_up() -> String {
    let Some((name, hold)) = talk_parts() else { return String::new() };
    let (name, hold) = (game::grab(name), game::grab(hold));
    let read = ocr::text(&name);
    let words: Vec<&str> = re!(r"[A-Za-z']{3,}")
        .find_iter(&read)
        .map(|m| m.as_str())
        .filter(|w| !BEHIND.iter().any(|b| game::fold(b) == game::fold(w)))
        .collect();
    let hold = ocr::text(&hold.zoom(2));
    if !words.is_empty() || game::fuzzy_has(&hold, "skip") || game::fuzzy_has(&hold, "click") {
        return if words.is_empty() { "?".into() } else { words.join(" ") };
    }
    String::new()
}

/// Click through a talk box left up (one with no choices covers Fish and stops talking to Flarg). True if one was.
pub fn skip_talk(say: Say) -> bool {
    const TRIES: usize = 8;
    let name = talk_up();
    if name.is_empty() {
        return false;
    }
    let Some((l, t, r, bottom)) = get("dialogueSkipDialogue") else { return false };
    let at = (rd(l as f64 + 0.85 * (r - l) as f64), (t + bottom) / 2); // its right side, off our Fish button
    for n in 0..TRIES {
        if dialogue_up() {
            leave_dialogue(true);
        } else {
            input::click(at.0, at.1, false);
        }
        sleep(0.7);
        if talk_up().is_empty() {
            say(&format!("talk_skipped name=\"{name}\" clicks={}", n + 1));
            return true;
        }
    }
    say(&format!("WARN talk_stuck name=\"{name}\" clicks={TRIES}"));
    true
}
