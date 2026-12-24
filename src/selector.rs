//! Biome Selector: use it from the Inventory, click the picked biome's Drive, then Confirm.
use crate::game::{self, nap, Rect, LIMIT, PACE};
use crate::img::{Gray, Rgb};
use crate::points;
use crate::util::{sleep, title_case, Halt, Say, R};
use crate::{difflib, input, labels, merchant, ocr};
use parking_lot::Mutex;

const TERM: &str = "biome selector";
/// (biome, its Drive, the Drive's row border), in list order.
pub const DRIVES: [(&str, &str, [u8; 3]); 9] = [
    ("STARFALL", "Radiant Star Drive", [28, 115, 255]),
    ("HELL", "Infernal Flame Drive", [255, 55, 55]),
    ("NULL", "Unknown Void Drive", [255, 255, 255]),
    ("CORRUPTION", "Corrupt Ruin Drive", [151, 46, 255]),
    ("SAND STORM", "Golden Dune Drive", [255, 188, 134]),
    ("SNOWY", "Chilling Frost Drive", [158, 236, 255]),
    ("RAINY", "Abyss Curse Drive", [88, 155, 255]),
    ("WINDY", "Raging Gale Drive", [138, 255, 189]),
    ("HEAVEN", "Angelic Hymn Drive", [255, 206, 128]),
];
const COLOUR_TOL: i32 = 12; // Golden Dune and Angelic Hymn are only 18 apart
pub const EVERY_S: f64 = 3600.0;
const RECHARGE_S: f64 = 3600.0; // counts down from an hour
const AREA: (f64, f64, f64, f64) = (0.27, 0.26, 0.73, 0.74);
const OPEN_S: f64 = 3.5; // title types in, Drives one by one
const CONFIRM_S: f64 = 1.5; // prompt types in, then Confirm grows in
const APPLY_S: [f64; 4] = [9.0, 4.0, 4.0, 4.0]; // animation, then it closes; lag delays it, a refusal keeps it up
const SCROLLS: i32 = 3; // last Drives sit below the list
const OCR_ROWS: f64 = 700.0;
const REACH: f64 = 0.025; // max bob + shake, share of screen height

/// A text row and its middle on screen.
pub type Row = (String, i32, i32);

/// The title as last read: its box, its edges, how far it can bob.
static REF: Mutex<Option<(Rect, Gray, i32)>> = Mutex::new(None);

pub fn squash(t: &str) -> String {
    t.to_lowercase().chars().filter(char::is_ascii_lowercase).collect()
}

/// Row-to-row change of the brightest channel.
fn edges(img: &Rgb) -> Gray {
    let g = img.brightest();
    let mut out = Gray::new(g.w, g.h);
    for y in 1..g.h {
        for x in 0..g.w {
            out.data[y * g.w + x] = (g.at(x, y) - g.at(x, y - 1)).abs();
        }
    }
    out
}

/// Text rows in the window area; keeps the title to follow the bob.
pub fn read(want: Option<&str>, picked: Option<&str>) -> Vec<Row> {
    let (l, t, r, b) = game::client_box(AREA);
    let img = game::grab((l, t, r, b));
    if img.is_empty() {
        return Vec::new();
    }
    let lines = seen(&img, l, t, want, picked).unwrap_or_else(|| {
        let k = (OCR_ROWS / img.h as f64).max(1.0);
        let big = if k == 1.0 { img.clone() } else { img.lanczos((img.w as f64 * k) as usize, (img.h as f64 * k) as usize) };
        rows(ocr::read(&big), k, l, t)
    });
    *REF.lock() = lines.iter().find(|q| game::fuzzy_same(&q.0, "biome selector")).and_then(|q| {
        let (x, y) = (q.1 - l, q.2 - t);
        let (w, h) = ((r - l) as f64 / 0.46, (b - t) as f64 / 0.48);
        let hy = (0.02 * h) as i32 + 2;
        let hx = ((0.45 * 1.75 * (0.38 * h).min(0.38 * w / 1.75)) as i32).min(x).min(img.w as i32 - x);
        (hy <= y && y < img.h as i32 - hy && hx > 20).then(|| {
            (
                (l + x - hx, t + y - hy, l + x + hx, t + y + hy),
                edges(&img.crop(x - hx, y - hy, x + hx, y + hy)),
                (REACH * h) as i32 + 1,
            )
        })
    });
    lines
}

/// Fixed words by look, RECHARGING's number by OCR. None if unsure.
fn seen(img: &Rgb, left: i32, top: i32, want: Option<&str>, picked: Option<&str>) -> Option<Vec<Row>> {
    let c = game::client_box(game::ALL);
    let mut out = Vec::new();
    for (text, (x0, y0, x1, y1)) in labels::selector(img, (c.2 - c.0) as f64, (c.3 - c.1) as f64, want, picked)? {
        let text = if text == "RECHARGING..." { percent(img, x0, y0, x1, y1)? } else { text };
        out.push((text, left + ((x0 + x1) / 2.0) as i32, top + ((y0 + y1) / 2.0) as i32));
    }
    Some(out)
}

fn percent(img: &Rgb, x0: f64, y0: f64, x1: f64, y1: f64) -> Option<String> {
    let (adv, h) = ((x1 - x0) / 13.5, y1 - y0);
    let crop = img.crop(
        (x1 - 0.5 * adv).max(0.0) as i32,
        (y0 - 0.3 * h).max(0.0) as i32,
        (x1 + 5.5 * adv) as i32,
        (y1 + 0.3 * h) as i32,
    );
    if crop.is_empty() {
        return None;
    }
    let k = 48.0 / crop.h as f64;
    let text = ocr::text(&crop.lanczos(((crop.w as f64 * k) as usize).max(1), 48).pad_edge(10));
    re!(r"^\D*(\d{1,3})\s*%").captures(&text).map(|m| format!("RECHARGING... {}%", &m[1]))
}

/// Pixels the window has moved since the last read.
fn drift() -> i32 {
    let r = REF.lock();
    let Some(((l, t, rr, b), want, reach)) = r.as_ref() else { return 0 };
    let img = game::grab((*l, t - reach, *rr, b + reach));
    if img.h as i32 != b - t + 2 * reach || img.w != want.w {
        return 0;
    }
    let now = edges(&img);
    let (mut best, mut score) = (0, -2.0);
    for s in 0..=2 * reach {
        let v = crate::img::same_score(want, &now.crop(0, s, want.w as i32, s + want.h as i32));
        if v > score {
            (best, score) = (s - reach, v);
        }
    }
    if score > 0.4 { best } else { 0 }
}

/// The Drive list's screen box at rest (x, y, w, h), and how far the window can bob.
fn list_box() -> ((f64, f64, f64, f64), f64) {
    let (l, t, r, b) = game::client_box(game::ALL);
    let (cw, ch) = ((r - l) as f64, (b - t) as f64);
    let h = (0.38 * ch).min(0.38 * cw / 1.75);
    let w = 1.75 * h;
    let (x0, y0) = (l as f64 + (cw - w) / 2.0, t as f64 + (ch - h) / 2.0 + 0.087 * h + 0.02 * 0.913 * h);
    ((x0 + 0.01 * w, y0, 0.72 * w, 0.86 * 0.913 * h), (REACH * ch).floor() + 1.0)
}

/// Screen y of the middle of the box bordered in `colour`, from a fresh grab. None if not seen.
fn locate(colour: [u8; 3], near: Option<f64>, cols: Option<(f64, f64)>) -> Option<i32> {
    let ((lx, ly, lw, lh), reach) = list_box();
    let (x0, x1) = cols.unwrap_or((lx, lx + lw));
    let top = (ly - reach) as i32;
    let img = game::grab((x0 as i32, top, x1 as i32, (ly + lh + reach) as i32));
    let share = img.mask(|p| (0..3).all(|i| (p[i] as i32 - colour[i] as i32).abs() < COLOUR_TOL)).row_mean();
    let full: Vec<usize> = (0..share.len()).filter(|y| share[*y] > 0.6).collect();
    let lines: Vec<f64> =
        full.iter().enumerate().filter(|(i, y)| *i == 0 || **y - full[i - 1] > 1).map(|(_, y)| *y as f64).collect();
    let mut mids = Vec::new();
    for a in &lines {
        for c in &lines {
            if c - a >= 0.06 * lh && c - a <= 0.16 * lh {
                mids.push((a + c) / 2.0);
            }
        }
    }
    let want = near.map_or(*mids.first()?, |n| n - top as f64);
    mids.into_iter().min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs())).map(|m| (top as f64 + m) as i32)
}

fn tap_at(at: &dyn Fn() -> (i32, i32)) -> bool {
    if game::take_foreground(5).is_none() {
        return false;
    }
    let p = at();
    input::glide_for(p.0, p.1, 0.05, input::GLIDE_S);
    let p = at();
    input::move_to(p.0, p.1, 0.02);
    if !input::button(false, true) {
        return false;
    }
    sleep(0.03);
    input::button(false, false)
}

/// Click the `colour`-bordered box nearest y, else follow the title.
fn press(x: i32, y: i32, colour: [u8; 3], cols: Option<(f64, f64)>) -> bool {
    let find = || locate(colour, Some(y as f64), cols);
    if find().is_none() {
        return aim(x, y);
    }
    tap_at(&|| (x, find().unwrap_or(y)))
}

/// Click what was at (x, y) in the last read, corrected for the bob.
fn aim(x: i32, y: i32) -> bool {
    tap_at(&|| (x, y + drift()))
}

/// OCR pieces (read at k times the size) joined into rows.
pub fn rows(mut pieces: Vec<ocr::Line>, k: f64, left: i32, top: i32) -> Vec<Row> {
    pieces.sort_by(|a, b| a.cy().total_cmp(&b.cy()));
    let mut out: Vec<(f64, f64, f64, f64, Vec<(f64, String)>)> = Vec::new();
    for p in pieces {
        let h = p.y1 - p.y0;
        match out.last_mut() {
            // Confirm and Cancel stay apart
            Some(r) if (p.cy() - (r.2 + r.3) / 2.0).abs() < h / 2.0 && (p.x0 - r.1).abs().min((r.0 - p.x1).abs()) < h => {
                r.0 = r.0.min(p.x0);
                r.1 = r.1.max(p.x1);
                r.4.push((p.x0, p.text));
            }
            _ => out.push((p.x0, p.x1, p.y0, p.y1, vec![(p.x0, p.text)])),
        }
    }
    out.into_iter()
        .map(|mut r| {
            r.4.sort_by(|a, b| a.0.total_cmp(&b.0));
            let text = r.4.into_iter().map(|t| t.1).collect::<Vec<_>>().join(" ");
            (text, left + ((r.0 + r.1) / 2.0 / k) as i32, top + ((r.2 + r.3) / 2.0 / k) as i32)
        })
        .collect()
}

/// The row that reads as `words` (hover adds [ ]), or None.
fn find(lines: &[Row], words: &str) -> Option<Row> {
    let want = squash(words);
    let (mut best, mut score) = (None, 0.0);
    for l in lines {
        let r = difflib::ratio(&want, &squash(&l.0));
        if r > score {
            (best, score) = (Some(l), r);
        }
    }
    best.filter(|_| score >= 0.8).cloned()
}

#[derive(PartialEq, Clone, Copy)]
enum Up {
    Recharging(f64),
    Unstable,
    Ready,
}

/// What the window says; None if it isn't up.
fn status(lines: &[Row]) -> Option<Up> {
    let text = lines.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(" ").to_uppercase();
    if let Some(m) = re!(r"RECHARG\w*\W*(\d{1,3})\s*%").captures(&text) {
        let p = m[1].parse::<f64>().unwrap_or(0.0).min(100.0);
        return Some(Up::Recharging(((1.0 - p / 100.0) * RECHARGE_S).max(60.0)));
    }
    if game::fuzzy_has(&text, "unstable") {
        return Some(Up::Unstable);
    }
    ["ready", "selector", "drive"].iter().any(|w| game::fuzzy_has(&text, w)).then_some(Up::Ready)
}

/// Click its X, following the title's bob. Repeat while it is up: it must not sit over fishing.
fn close(mut lines: Vec<Row>) {
    let Some(b) = points::get("biomeSelectorCloseButton") else { return };
    let (x, y) = ((b.0 + b.2) / 2, (b.1 + b.3) / 2);
    for _ in 0..3 {
        let title = lines.iter().find(|l| game::fuzzy_same(&l.0, "biome selector"));
        let at = title.map(|t| t.2).filter(|t| ((t - y).abs() as f64) < (b.3 - b.1) as f64 * 1.5).unwrap_or(y);
        aim(x, at);
        game::held(0.6);
        lines = read(None, None);
        if status(&lines).is_none() {
            return;
        }
    }
}

/// Close the window if it is up (true); left up it covers the Inventory.
pub fn shut() -> bool {
    let lines = read(None, None);
    let up = status(&lines).is_some();
    if up {
        close(lines);
    }
    up
}

/// Click where Cancel sits under "Are you sure?".
fn cancel() {
    let ((lx, ly, lw, lh), _) = list_box();
    aim((lx + 0.73 * lw) as i32, (ly + 0.7 * lh) as i32);
}

fn drives_in(lines: &[Row]) -> Vec<&'static str> {
    DRIVES.iter().filter(|d| find(lines, d.1).is_some()).map(|d| d.1).collect()
}

/// Confirm under "Are you sure?". That hides the Drive list: with Drives in view it is a misread.
fn asking(lines: &[Row]) -> Option<Row> {
    if drives_in(lines).len() > 1 { None } else { find(lines, "Confirm") }
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Outcome {
    Used,
    Stopped,
    NoSelector,
    NoDrive,
    Refused,
    Recharging(f64),
    Unstable,
}

/// Select `biome` (a DRIVES key).
pub fn use_it(biome: &str, halt: Halt, say: Say) -> R<Outcome> {
    let Some(&(_, drive, colour)) = DRIVES.iter().find(|d| d.0 == biome) else { return Ok(Outcome::NoDrive) };
    let stopped = || {
        shut();
        Ok(Outcome::Stopped)
    };
    if shut() {
        say("WARN selector_left_open action=close"); // it covers the Inventory's results
    }
    if !merchant::use_item(TERM, halt, say)? {
        return Ok(if halt() { Outcome::Stopped } else { Outcome::NoSelector });
    }
    let (mut lines, mut state) = (Vec::new(), None);
    for _ in 0..3 {
        if !nap(OPEN_S, halt) {
            return stopped();
        }
        lines = read(Some(drive), None);
        state = status(&lines);
        if state.is_some() {
            break;
        }
    }
    if let Some(Up::Recharging(first)) = state {
        // one misread digit can be off by most of an hour: the middle of up to three reads
        let mut waits = vec![first];
        while waits.len() < 3 && !(waits.len() == 2 && (waits[0] - waits[1]).abs() <= 72.0) {
            if !nap(1.0, halt) {
                return stopped();
            }
            let Some(Up::Recharging(w)) = status(&read(Some(drive), None)) else { break };
            waits.push(w);
        }
        waits.sort_by(f64::total_cmp);
        state = Some(Up::Recharging(waits[waits.len() / 2]));
    }
    match state {
        None => {
            let read = lines.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(" | ");
            say(&format!("WARN selector_window_missing read=\"{}\"", crate::util::head(&read, 200)));
            return Ok(Outcome::NoSelector);
        }
        Some(Up::Recharging(w)) => {
            say(&format!("selector_not_ready state=recharging wait_s={w:.0}"));
            close(lines);
            return Ok(Outcome::Recharging(w));
        }
        Some(Up::Unstable) => {
            say("selector_not_ready state=unstable wait_s=0");
            close(lines);
            return Ok(Outcome::Unstable);
        }
        Some(Up::Ready) => {}
    }
    let ((lx, ly, lw, lh), _) = list_box();
    if asking(&lines).is_none() && drives_in(&lines).is_empty() {
        // opened late: Drives not in yet
        if !nap(OPEN_S, halt) {
            return stopped();
        }
        lines = read(Some(drive), None);
    }
    if asking(&lines).is_some() || drives_in(&lines).is_empty() {
        say("WARN selector_confirm_pending action=cancel"); // old "Are you sure?" hides the Drives
        cancel();
        if !nap(CONFIRM_S, halt) {
            return stopped();
        }
        lines = read(Some(drive), None);
    }
    // OCR missed it, colour in view
    let hit_in = |lines: &[Row]| {
        find(lines, drive).or_else(|| locate(colour, None, None).map(|y| (drive.to_string(), (lx + lw / 2.0) as i32, y)))
    };
    let drivey = |l: &&Row| game::fuzzy_has(&l.0, "drive");
    let mut hit = hit_in(&lines);
    let mut at = None;
    let mut known: Vec<String> = lines.iter().filter(drivey).map(|l| l.0.clone()).collect();
    for step in std::iter::repeat(1).take(SCROLLS as usize).chain([-3 * SCROLLS]) {
        // down, then back to the top
        if hit.is_some() {
            break;
        }
        let named: Vec<&Row> = lines.iter().filter(drivey).filter(|q| !game::fold(&q.0).starts_with("sys")).collect();
        if let Some(m) = named.get(named.len() / 2) {
            at = Some((m.1, m.2));
        }
        let Some(p) = at else { break };
        input::move_to(p.0, p.1, input::MOVE_DELAY_S);
        for _ in 0..step.abs() {
            input::wheel(-i32::signum(step));
            game::paced(0.05);
        }
        if !nap(0.6, halt) {
            return stopped();
        }
        lines = read(Some(drive), None);
        for l in lines.iter().filter(drivey) {
            if !known.contains(&l.0) {
                known.push(l.0.clone());
            }
        }
        hit = hit_in(&lines);
    }
    let Some(hit) = hit else {
        say(&format!("WARN selector_drive_missing drive=\"{drive}\" seen=[{}]", known.join(",")));
        close(lines);
        return Ok(Outcome::NoDrive);
    };
    if halt() || !press(hit.1, hit.2, colour, None) {
        return stopped();
    }
    let left = (lx + lw * 0.15, lx + lw * 0.49);
    let (mut ok, mut named) = (None, Vec::new());
    for _ in 0..3 {
        // slower when Roblox lags
        if !nap(CONFIRM_S, halt) {
            return stopped();
        }
        lines = read(Some("Confirm"), Some(drive));
        named = drives_in(&lines);
        ok = asking(&lines);
        if ok.is_none() && named.len() < 2 && locate(colour, Some(ly + 0.7 * lh), Some(left)).is_some() {
            ok = Some(("Confirm".into(), (lx + lw * 0.32) as i32, (ly + 0.7 * lh) as i32)); // Drive rows share it
        }
        if ok.is_some() {
            break;
        }
        if let (Some(a), true) = (find(&lines, drive), named.len() > 1) {
            press(a.1, a.2, colour, None); // still the list: clicked before the Drives took clicks
        }
    }
    let wrong = named.iter().any(|d| *d != drive);
    let Some(ok) = ok.clone().filter(|_| !wrong) else {
        let action = if ok.is_none() { "close" } else { "cancel" };
        say(&format!("WARN selector_confirm_missing drive=\"{drive}\" read=[{}] action={action}", named.join(",")));
        if ok.is_some() {
            cancel(); // "Are you sure?" names another Drive
            nap(CONFIRM_S, halt);
        }
        close(lines);
        return Ok(Outcome::Refused);
    };
    press(ok.1, ok.2, colour, Some(left));
    for s in APPLY_S {
        if !nap(s, halt) {
            return stopped();
        }
        lines = read(None, Some(drive));
        if status(&lines).is_none() {
            say(&format!("selector_used biome=\"{}\" drive=\"{drive}\"", title_case(biome)));
            return Ok(Outcome::Used);
        }
    }
    // a rejected use leaves the window up
    say(&format!("WARN selector_use_refused drive=\"{drive}\""));
    if asking(&lines).is_some() {
        cancel(); // Confirm didn't take: answer it, or it is back next time
        nap(CONFIRM_S, halt);
    }
    close(lines);
    Ok(Outcome::Refused)
}

/// check() until it gives something, about every 0.3 s for `seconds`. None if it never does or on halt.
pub fn wait_for<T>(mut check: impl FnMut() -> Option<T>, seconds: f64, halt: Halt) -> Option<T> {
    use crate::util::mono;
    let end = mono() + seconds * LIMIT.get(); // real seconds: slow reads don't stretch it
    loop {
        let t0 = mono();
        if let Some(v) = check() {
            return Some(v);
        }
        if halt() || t0 >= end {
            return None;
        }
        game::paced((0.3 - (mono() - t0) / PACE.get().max(0.1)).max(0.1)); // a slow read was wait enough
    }
}
