//! Fixed on-screen labels found by their look; None (unsure) means the caller uses the text reader.
use crate::img::{match_template, Gray, Rgb, Sums};
use crate::sight::SIGHT;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

const YES: f64 = 0.6; // at least this: present
const NO: f64 = 0.4; // below this everywhere: absent
const MARGIN: f64 = 0.1; // and this much above rival words
const BIG: f64 = 32.0;
const LOW: f64 = 0.62; // font size / box height range
const HIGH: f64 = 1.45;
const STEP: f64 = 1.1; // coarse sizes, then 2% steps
const SHARP: f32 = 1.0;
const ROUGH: f64 = 14.0;
const COVER: f64 = 0.5; // full credit: this share of outline colour, or letter contrast
const NEAR: f32 = 40.0; // this far from a fill/outline blend: not text

pub type Box4 = (f64, f64, f64, f64);
type Key = (String, i64, i64, u8);
type Spot = (usize, usize, usize, usize);

static CACHE: Mutex<Option<HashMap<Key, Arc<Gray>>>> = Mutex::new(None);
const CACHE_MOST: usize = 1500;

fn cached(key: Key, make: impl FnOnce() -> Gray) -> Arc<Gray> {
    if let Some(g) = CACHE.lock().get_or_insert_with(HashMap::new).get(&key) {
        return g.clone();
    }
    let g = Arc::new(make());
    let mut c = CACHE.lock();
    let c = c.get_or_insert_with(HashMap::new);
    if c.len() >= CACHE_MOST {
        c.clear();
    }
    c.insert(key, g.clone());
    g
}

fn key(name: &str, px: f64, f: f64, kind: u8) -> Key {
    (name.into(), (px * 8.0).round() as i64, (f * 200.0).round() as i64, kind)
}

fn resize(g: &Gray, f: f64) -> Gray {
    if f == 1.0 {
        return g.clone();
    }
    g.resize(((g.w as f64 * f).round() as usize).max(2), ((g.h as f64 * f).round() as usize).max(2))
}

fn letters(name: &str, px: f64) -> Gray {
    resize(&SIGHT.labels[name].mask, px / SIGHT.reference).pad(3)
}
fn rim(name: &str, px: f64) -> Gray {
    let m = letters(name, px);
    m.dilate(3, 3).zip(&m, |a, b| a - b)
}

/// Edges of `name` at font size px, scaled by f. ring: only its 1 px outline.
fn template(name: &str, px: f64, f: f64, blur: f32, ring: bool) -> Arc<Gray> {
    let kind = (blur * 10.0) as u8 * 2 + ring as u8;
    cached(key(name, px, f, kind), || {
        let m = if ring { rim(name, px) } else { letters(name, px) };
        resize(&m, f).edges(blur)
    })
}

/// g without straight runs longer than a letter stroke (frame lines, plain areas).
fn unlined(g: &Gray, wide: f64, tall: f64) -> Gray {
    let a = g.open((wide as usize).max(3), 1);
    let b = g.open(1, (tall as usize).max(3));
    let lines = a.zip(&b, f32::max);
    g.zip(&lines, |v, l| (v - l).max(0.0))
}

type Colour = [f32; 3];
fn rgbf(c: [u8; 3]) -> Colour {
    c.map(|v| v as f32)
}

/// How much of `colour` each pixel holds (255 = all) for several (colour, base) pairs, each pixel counted only for its
/// nearest line from base to colour.
fn lines(img: &Rgb, pairs: &[(Colour, Colour)]) -> Vec<Gray> {
    let mut out: Vec<Gray> = pairs.iter().map(|_| Gray::new(img.w, img.h)).collect();
    let pre: Vec<(Colour, Colour, f32)> = pairs
        .iter()
        .map(|(c, o)| {
            let v = [c[0] - o[0], c[1] - o[1], c[2] - o[2]];
            (v, *o, 1.0 / (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]))
        })
        .collect();
    for (i, p) in img.pixels().enumerate() {
        let p = rgbf(p);
        let (mut near, mut off0, mut val) = (0, f32::MAX, 0.0);
        for (k, (v, o, n)) in pre.iter().enumerate() {
            let e = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
            let t = ((e[0] * v[0] + e[1] * v[1] + e[2] * v[2]) * n).clamp(0.0, 1.0);
            let off = (e[0] - t * v[0]).abs().max((e[1] - t * v[1]).abs()).max((e[2] - t * v[2]).abs());
            if off < off0 {
                (near, off0, val) = (k, off, 255.0 * t * (1.0 - off / NEAR).clamp(0.0, 1.0));
            }
        }
        out[near].data[i] = val;
    }
    out
}

/// (width, height) of `name`'s template at font size px.
fn size(name: &str, px: f64) -> (f64, f64) {
    let m = &SIGHT.labels[name].mask;
    (m.w as f64 * px / SIGHT.reference, m.h as f64 * px / SIGHT.reference)
}
fn adv(name: &str) -> f64 {
    SIGHT.labels[name].adv
}

/// Font sizes `name` can show at in a box, never wider than the box.
fn sizes(name: &str, box_w: f64, box_h: f64, lo: f64, hi: f64) -> Vec<f64> {
    let (mut out, mut r) = (Vec::new(), lo);
    while r <= hi * 1.001 {
        out.push(((r * box_h).min(box_w / adv(name)) * 10.0).round() / 10.0);
        r *= STEP;
    }
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

/// Match scores with spots where the edges hardly vary (a plain fill) at 0.
fn scores(e: &Gray, t: &Gray) -> Gray {
    let sums = Sums::new(e);
    let mut r = crate::img::match_with(e, t, &sums);
    for y in 0..r.h {
        for x in 0..r.w {
            if sums.var(x, y, t.w, t.h) < 4.0 {
                r.data[y * r.w + x] = 0.0;
            }
        }
    }
    r
}

/// Best score of template t anywhere in e, and where.
fn scan(e: &Gray, t: &Gray) -> Option<(f64, usize, usize)> {
    if t.is_empty() || t.w > e.w || t.h > e.h {
        return None;
    }
    let (v, x, y) = scores(e, t).peak();
    Some((v as f64, x, y))
}

/// Each word cut into even runs of at most 4 letters, as (first, end) indexes.
fn chunks(name: &str) -> Vec<(usize, usize)> {
    let (mut out, mut i) = (Vec::new(), 0);
    for w in name.split(' ') {
        let (n, k) = (w.len(), w.len().div_ceil(4).max(1));
        let cut: Vec<usize> = (0..=k).map(|j| i + (j as f64 * n as f64 / k as f64).round_ties_even() as usize).collect();
        out.extend(cut.windows(2).map(|c| (c[0], c[1])));
        i += n + 1;
    }
    out
}

/// Mean score of the word's letter runs, each looked for within a few px of where `at` puts it.
fn pieces(e: &Gray, name: &str, px: f64, f: f64, at: Spot, ring: bool) -> f64 {
    let t = template(name, px, f, SHARP, ring);
    let k = px / SIGHT.reference;
    let xs: Vec<f64> = SIGHT.labels[name].chars.iter().map(|x| (x * k + 3.0) * f).collect();
    let slack = 2 + (0.02 * t.w as f64) as i32;
    let (mut total, mut weight) = (0.0, 0.0);
    for (a, b) in chunks(name) {
        let x0 = (xs[a] as i32 - 1).max(0);
        let x1 = (xs[b].ceil() as i32 + 1).min(t.w as i32);
        if x1 <= x0 {
            continue;
        }
        let part = t.crop(x0, 0, x1, t.h as i32);
        let (l, top) = ((at.0 as i32 + x0 - slack).max(0), (at.1 as i32 - slack).max(0));
        let area = e.crop(l, top, at.0 as i32 + x1 + slack, at.1 as i32 + t.h as i32 + slack);
        let v = scan(&area, &part).map_or(0.0, |s| s.0.max(0.0));
        total += v * (x1 - x0) as f64;
        weight += (x1 - x0) as f64;
    }
    if weight > 0.0 { total / weight } else { -1.0 }
}

/// The 3 best spots for `name` over all sizes, at least half a word apart.
fn peaks(e: &Gray, name: &str, pxs: &[f64], f: f64, ring: bool) -> Vec<(f64, Spot, f64)> {
    let mut out = Vec::new();
    for &px in pxs {
        let t = template(name, px, f, 1.5, ring);
        if t.h > e.h || t.w > e.w {
            continue;
        }
        let mut r = scores(e, &t);
        for _ in 0..3 {
            let (v, x, y) = r.peak();
            if v <= 0.0 {
                break;
            }
            out.push((v as f64, (x, y, x + t.w, y + t.h), px));
            for yy in y.saturating_sub(t.h / 2)..(y + t.h / 2 + 1).min(r.h) {
                for xx in x.saturating_sub(t.w / 2)..(x + t.w / 2 + 1).min(r.w) {
                    r.data[yy * r.w + xx] = 0.0;
                }
            }
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<(f64, Spot, f64)> = Vec::new();
    for q in out {
        if kept.iter().all(|k| {
            q.1 .1.abs_diff(k.1 .1) as f64 > (k.1 .3 - k.1 .1) as f64 / 2.0 || q.1 .0.abs_diff(k.1 .0) as f64 > (k.1 .2 - k.1 .0) as f64 / 2.0
        }) {
            kept.push(q);
        }
    }
    kept.truncate(3);
    kept
}

/// What find() looks at: a colour plane of the picture, or one already worked out for its box.
enum Plane<'a> {
    Of(&'a dyn Fn(&Rgb) -> Gray),
    Ready(&'a Gray),
}

/// (score, box in img pixels, font size) of the best spot for `name` inside box.
fn find(img: &Rgb, name: &str, pxs: &[f64], area: Option<Box4>, plane: Plane, ring: bool) -> (f64, Option<Box4>, f64) {
    let none = (-1.0, None, 0.0);
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, img.w as i32, img.h as i32);
    if let Some(b) = area {
        (x0, y0) = ((b.0 as i32).max(0), (b.1 as i32).max(0));
        (x1, y1) = ((b.2.ceil() as i32).max(x0), (b.3.ceil() as i32).max(y0));
    }
    let lo = pxs.iter().copied().fold(f64::MAX, f64::min);
    let hi = pxs.iter().copied().fold(0.0, f64::max);
    let g = match plane {
        Plane::Of(p) => p(&img.crop(x0, y0, x1, y1)),
        Plane::Ready(g) => g.clone(),
    };
    if g.is_empty() || lo <= 0.0 {
        return none;
    }
    let f = (BIG / lo).min(1.0);
    let g = unlined(&resize(&g, f), 0.8 * hi * f + 4.0, 0.9 * hi * f + 4.0); // letters: 0.6 em wide, 0.75 em tall
    if g.var().sqrt() < 1.0 {
        return none;
    }
    if ring && (g.data.iter().filter(|v| **v > 64.0).count() as f64) < 0.2 * outline(name, lo) * f {
        return none; // hardly any of its colour
    }
    let fr = (ROUGH / (lo * f)).min(1.0);
    let mut top = none;
    for (_, at, px) in peaks(&resize(&g, fr).edges(1.5), name, pxs, f * fr, ring) {
        let at = [at.0, at.1, at.2, at.3].map(|v| (v as f64 / fr) as i32);
        let s = (0.05 * (at[2] - at[0]) as f64) as i32 + (2.0 / fr) as i32 + 6;
        let (l, t) = ((at[0] - s).max(0), (at[1] - s).max(0));
        let part = g.crop(l, t, at[2] + s, at[3] + s);
        let soft = part.edges(2.0);
        let mut best: Option<(f64, Spot, f64)> = None;
        for k in -4..=4 {
            let px = px * (1.0 + 0.02 * k as f64);
            let tpl = template(name, px, f, 2.0, ring);
            if let Some((v, x, y)) = scan(&soft, &tpl) {
                if best.map_or(true, |b| v > b.0) {
                    best = Some((v, (x, y, x + tpl.w, y + tpl.h), px));
                }
            }
        }
        let Some((_, at2, px)) = best else { continue };
        let seen = if ring { lit(&part, name, px, f, at2) } else { contrast(&part, name, px, f, at2) };
        let v = pieces(&part.edges(SHARP), name, px, f, at2, ring) * (seen / COVER).min(1.0);
        if v > top.0 {
            let b = |o: i32, p: i32, q: usize| o as f64 + (p as f64 + q as f64) / f;
            top = (v, Some((b(x0, l, at2.0), b(y0, t, at2.1), b(x0, l, at2.2), b(y0, t, at2.3))), px);
        }
    }
    top
}

/// The 1 px outline of `name` at font size px, scaled by f (over 0.4 = on it).
fn picture(name: &str, px: f64, f: f64) -> Arc<Gray> {
    cached(key(name, px, f, 200), || resize(&rim(name, px), f))
}
fn outline(name: &str, px: f64) -> f64 {
    picture(name, px, 1.0).data.iter().filter(|v| **v > 0.4).count() as f64
}

/// Share of the outline's pixels that hold the colour where `at` puts the word.
fn lit(g: &Gray, name: &str, px: f64, f: f64, at: Spot) -> f64 {
    let m = picture(name, px, f);
    let win = g.crop(at.0 as i32, at.1 as i32, (at.0 + m.w) as i32, (at.1 + m.h) as i32);
    if (win.w, win.h) != (m.w, m.h) {
        return 0.0;
    }
    let d = win.dilate(3, 3);
    let (mut n, mut on) = (0, 0);
    for (a, b) in m.data.iter().zip(&d.data) {
        if *a > 0.4 {
            n += 1;
            on += (*b > 64.0) as usize;
        }
    }
    on as f64 / n.max(1) as f64
}

/// How much brighter the letters are than the gaps between them (0 to 1).
fn contrast(g: &Gray, name: &str, px: f64, f: f64, at: Spot) -> f64 {
    let ink = cached(key(name, px, f, 201), || resize(&letters(name, px), f));
    let wide = cached(key(name, px, f, 202), || ink.dilate(5, 5));
    let win = g.crop(at.0 as i32, at.1 as i32, (at.0 + ink.w) as i32, (at.1 + ink.h) as i32);
    if (win.w, win.h) != (ink.w, ink.h) {
        return 0.0;
    }
    let (mut a, mut b) = ((0.0, 0), (0.0, 0));
    for ((v, i), w) in win.data.iter().zip(&ink.data).zip(&wide.data) {
        if *i > 0.5 {
            a = (a.0 + *v as f64, a.1 + 1);
        }
        if *w < 0.1 {
            b = (b.0 + *v as f64, b.1 + 1);
        }
    }
    if a.1 == 0 || b.1 == 0 {
        return 0.0;
    }
    let (on, off) = (a.0 / a.1 as f64, b.0 / b.1 as f64);
    (on - off).max(0.0) / on.max(20.0)
}

/// The box the whole word lies in when centred within (dx, dy) of (cx, cy).
fn around(name: &str, pxs: &[f64], cx: f64, cy: f64, dx: f64, dy: f64) -> Box4 {
    let (w, h) = size(name, pxs.iter().copied().fold(0.0, f64::max));
    (cx - w / 2.0 - dx, cy - h / 2.0 - dy, cx + w / 2.0 + dx, cy + h / 2.0 + dy)
}

/// A score as sure yes, sure no or unsure.
fn call(v: f64) -> Option<bool> {
    if v >= YES { Some(true) } else if v < NO { Some(false) } else { None }
}

// ---------------------------------------------------------------- Aura Storage: Equip / Unequip
/// How green and bright: Equip's text.
fn green(img: &Rgb) -> Gray {
    img.plane(|p| {
        let c = rgbf(p);
        (c[1] - c[0].max(c[2])).max(0.0) * (c[1] / 255.0)
    })
}
/// How red and bright: Unequip's text.
fn red(img: &Rgb) -> Gray {
    img.plane(|p| {
        let c = rgbf(p);
        (c[0] - c[1]).max(0.0) * (c[0] / 255.0)
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Equip,
    Unequip,
}

/// What a grab of the Equip button shows, or None if unsure.
pub fn equip_button(rgb: &Rgb) -> Option<Button> {
    if rgb.w.min(rgb.h) < 6 {
        return None;
    }
    let (w, h) = (rgb.w as f64, rgb.h as f64);
    let pic = rgb.pad_edge((rgb.h / 3).max(3));
    let q = find(&pic, "Equip", &sizes("Equip", w, h, 0.45, 1.3), None, Plane::Of(&green), false).0;
    let u = find(&pic, "Unequip", &sizes("Unequip", w, h, 0.45, 1.3), None, Plane::Of(&red), false).0;
    if u >= YES && q < NO {
        return Some(Button::Unequip);
    }
    (q >= YES && u < NO).then_some(Button::Equip)
}

// ---------------------------------------------------------------- fishing: the red "Cannot Fish" note
const BODY: &str = "You do not have enough inventory space.";

/// Does the crop show the red "Cannot Fish" note? None if unsure.
pub fn cannot_fish(crop: &Rgb, w: f64, h: f64) -> Option<bool> {
    if crop.is_empty() {
        return None;
    }
    let (bw, bh) = (0.9 * 0.199 * w, 0.03 * h);
    let pic = crop.pad_edge(bh as usize);
    let title = find(&pic, "Cannot Fish", &sizes("Cannot Fish", bw, bh, LOW, HIGH), None, Plane::Of(&red), false).0;
    if call(title) != Some(true) {
        return call(title);
    }
    let body = find(&pic, BODY, &sizes(BODY, bw, 14.0, 0.5, 1.2), None, Plane::Of(&red), false).0;
    (body >= YES).then_some(true)
}

// ---------------------------------------------------------------- Biome Selector
pub const DRIVES: [(&str, [u8; 3]); 9] = [
    ("Radiant Star Drive", [28, 115, 255]), // each row's text outline
    ("Infernal Flame Drive", [255, 55, 55]),
    ("Unknown Void Drive", [255, 255, 255]),
    ("Corrupt Ruin Drive", [151, 46, 255]),
    ("Golden Dune Drive", [255, 188, 134]),
    ("Chilling Frost Drive", [158, 236, 255]),
    ("Abyss Curse Drive", [88, 155, 255]),
    ("Raging Gale Drive", [138, 255, 189]),
    ("Angelic Hymn Drive", [255, 206, 128]),
];
const PRIMARY: Colour = [13.0, 36.0, 89.0]; // text fill
const SECONDARY: Colour = [134.0, 188.0, 255.0]; // outline
const WARN: Colour = [255.0, 131.0, 131.0]; // warning outline

/// A Drive's fill colour: a quarter of its colour.
fn fill(c: Colour) -> Colour {
    c.map(|v| v * 0.25)
}

/// Biome Selector fixed text in `img` as (text, box); empty if surely not up, None if unsure.
pub fn selector(img: &Rgb, cw: f64, ch: f64, want: Option<&str>, picked: Option<&str>) -> Option<Vec<(String, Box4)>> {
    if img.is_empty() {
        return None;
    }
    let tint = |c: Colour, b: Colour| move |i: &Rgb| lines(i, &[(c, b)]).remove(0);
    let h = (0.38 * ch).min(0.38 * cw / 1.75);
    let w = 1.75 * h;
    let (cx, cy) = (img.w as f64 / 2.0, img.h as f64 / 2.0);
    let title = "BIOME SELECTOR";
    let pxs = sizes(title, 0.95 * w, 0.075 * h, LOW, HIGH);
    let area = around(title, &pxs, cx - 0.025 * w, cy - 0.4625 * h, 0.012 * cw + 3.0, 0.025 * ch + 3.0);
    // a picked Drive recolours the window
    let mut tries: Vec<Option<usize>> = Vec::new();
    let pick = picked.and_then(|p| DRIVES.iter().position(|d| d.0 == p));
    tries.extend(pick.map(Some));
    tries.push(None);
    tries.extend((0..DRIVES.len()).filter(|d| Some(*d) != pick).map(Some));
    let (mut seen, mut got) = (-1.0f64, None);
    for d in tries {
        let c = d.map_or((SECONDARY, PRIMARY), |d| (rgbf(DRIVES[d].1), fill(rgbf(DRIVES[d].1))));
        let (v, at, px) = find(img, title, &pxs, Some(area), Plane::Of(&tint(c.0, c.1)), true);
        seen = seen.max(v);
        if let (true, Some(at)) = (v >= YES, at) {
            got = Some((at, px, c));
            break;
        }
    }
    let Some((at, px, colour)) = got else {
        return if seen < 0.0 { Some(Vec::new()) } else { None }; // down only if none of its colours show
    };
    let r = px / (0.075 * h);
    let near = |name: &str, bw: f64, bh: f64, extra: f64| -> Vec<f64> {
        [0.92, 1.0, 1.08].iter().map(|k| (k * r * bh).min(bw / (adv(name) + extra))).collect()
    };
    let mut found = vec![(title.to_string(), at)];
    let (mx, my) = ((at.0 + at.2) / 2.0 + 0.025 * w, (at.1 + at.3) / 2.0 + 0.4625 * h);
    let body = 0.913 * h;
    let (lx, ly, lw, lh) = (mx - 0.49 * w, my - 0.5 * h + 0.087 * h + 0.02 * body, 0.72 * w, 0.86 * body);
    let s = 0.01 * h + 3.0;
    let status_y = my + 0.5 * h - 0.02 * body - 0.0375 * body;
    let status = |name: &str, extra: f64, c: Colour| {
        let p = near(name, lw, 0.075 * body, extra);
        let most = p.iter().copied().fold(0.0, f64::max);
        let x = lx + lw / 2.0 - extra * most / 2.0; // centred line: RECHARGING... sits left
        let dx = s + if extra > 0.0 { 0.3 * most } else { 0.0 };
        find(img, name, &p, Some(around(name, &p, x, status_y, dx, s)), Plane::Of(&tint(c, colour.1)), true)
    };
    let w1 = status("RECHARGING...", 2.4, WARN); // 2.4 em: ' 75%'
    let w2 = status("CONNECTION UNSTABLE", 0.0, WARN);
    let other = ["BIOME SELECTOR IS READY TO BE USED", "SENDING REQUEST...", "REQUEST SENT"]
        .iter()
        .map(|n| status(n, 0.0, colour.0).0)
        .fold(-1.0, f64::max);
    let warn = w1.0.max(w2.0);
    if warn >= YES && warn - other >= MARGIN && (w1.0 - w2.0).abs() >= MARGIN {
        let (n, at) = if w1.0 > w2.0 { ("RECHARGING...", w1.1) } else { ("CONNECTION UNSTABLE", w2.1) };
        found.push((n.into(), at?));
    } else if warn >= NO && !(other >= YES && other - warn >= MARGIN) {
        return None;
    }
    let pxs: Vec<Vec<f64>> = DRIVES
        .iter()
        .map(|(n, _)| {
            let mut p = near(n, 0.98 * lw, 0.1 * lh, 0.0);
            p.push((r * 0.13 * lh).min(0.98 * lw / (adv(n) + 1.2)));
            p
        })
        .collect();
    let mut b = (f64::MAX, f64::MAX, 0.0f64, 0.0f64);
    for ((n, _), p) in DRIVES.iter().zip(&pxs) {
        let a = around(n, p, lx + lw / 2.0, ly + lh / 2.0, s, lh / 2.0 + s);
        b = (b.0.min(a.0), b.1.min(a.1), b.2.max(a.2), b.3.max(a.3));
    }
    let b = (b.0.trunc().max(0.0), b.1.trunc().max(0.0), b.2.trunc(), b.3.trunc());
    let part = img.crop(b.0 as i32, b.1 as i32, b.2 as i32, b.3 as i32);
    let maps = lines(&part, &DRIVES.map(|(_, c)| (rgbf(c), fill(rgbf(c)))));
    let mut hits: Vec<(f64, &str, Option<f64>, Option<Box4>)> = Vec::new();
    for (i, (name, _)) in DRIVES.iter().enumerate() {
        let (v, at, _) = find(img, name, &pxs[i], Some(b), Plane::Ready(&maps[i]), true);
        if Some(*name) == want && call(v).is_none() {
            return None;
        }
        hits.push((v, name, at.map(|a| (a.1 + a.3) / 2.0), at));
    }
    let mut order: Vec<usize> = (0..hits.len()).collect();
    order.sort_by(|a, b| hits[*b].0.total_cmp(&hits[*a].0));
    let mut rows: Vec<f64> = Vec::new();
    for i in order {
        let (v, name, y, at) = hits[i];
        let (Some(y), Some(at)) = (y, at) else { continue };
        if v < YES || rows.iter().any(|y2| (y - y2).abs() < 0.06 * lh) {
            continue;
        }
        rows.push(y);
        let close: Vec<&str> = hits
            .iter()
            .filter(|h| h.1 != name && h.2.map_or(false, |y2| (y2 - y).abs() < 0.06 * lh) && v - h.0 < MARGIN)
            .map(|h| h.1)
            .collect();
        if close.is_empty() {
            found.push((name.into(), at));
        } else if want.map_or(false, |w| w == name || close.contains(&w)) {
            return None;
        }
    }
    let rw = 0.7 * lw; // Confirm: left of a 0.7 x 0.1 pair, 0.7 down
    let p = near("Confirm", 0.48 * rw, 0.1 * lh, 0.0);
    let area = around("Confirm", &p, lx + lw / 2.0 - 0.26 * rw, ly + 0.7 * lh, s, s);
    let (v, at, _) = find(img, "Confirm", &p, Some(area), Plane::Of(&tint(colour.0, [0.0; 3])), true);
    if let (true, Some(at)) = (v >= YES, at) {
        found.push(("Confirm".into(), at));
    } else if want == Some("Confirm") && call(v).is_none() {
        return None;
    }
    Some(found)
}

/// Best place of a small template in a picture (used by the button search).
pub fn score_at(grey: &Gray, small: &Gray, x: usize, y: usize) -> f64 {
    let win = grey.crop(x as i32, y as i32, (x + small.w) as i32, (y + small.h) as i32);
    match_template(&win, small).data.first().map_or(-1.0, |v| *v as f64)
}

