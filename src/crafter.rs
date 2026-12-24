//! Stella's cauldron: find a recipe, add ingredients, Craft, and read the result, each step checked by sight.
use crate::game::{self, Rect, LIMIT};
use crate::img::{median, percentile, Rgb};
use crate::selector::{rows, squash, wait_for, Row};
use crate::util::{head, mono, sleep, Halt, Say, R};
use crate::{difflib, input, ocr, potions};
use parking_lot::Mutex;

const OPEN_S: f64 = 3.0; // screen to show after E
const STEP_S: f64 = 2.0; // click result to show
const SAY_S: f64 = 3.0; // message under the window
const COUNTDOWN_S: f64 = 8.0; // warning counts down 5 s first
const TRIES: usize = 3;
const CLICK_TRAVEL_S: f64 = 0.1;
const HOVER_S: f64 = 0.08; // so Roblox sees the hover
const TWICE_GAP_S: f64 = 0.06;
const AUTO_TINT: f64 = 22.0; // Auto's tint lifts green over red by ~45
const FILL_STEP: f64 = 15.0; // green -> blue moves Auto's fill blue by ~37
const STEADY_N: usize = 3;
const STEADY_S: f64 = 10.0; // 3 agreeing reads ~0.3 s apart, up to 10 s
const STILL: f64 = 20.0; // most a fill may move between those reads (flashes move it 30-60)
const TOAST_S: f64 = 1.5;
const WARNINGS: usize = 4; // Add Everything's, then one per item
const LATE_WARN_S: f64 = 1.0; // a warning can show just after "completed"
const TICK_DIFF: f64 = 12.0; // the tick changes the box this much
/// PNG of the last crafted notification.
pub static LAST_SHOT: Mutex<Option<Vec<u8>>> = Mutex::new(None);
/// Blue notification that isn't a crafted one.
pub static LAST_WORDS: Mutex<String> = Mutex::new(String::new());
const BADGE: [i32; 3] = [111, 181, 255]; // notification text blue
const BADGE_TOL: i32 = 14;
const BADGE_INK: f64 = 0.0005; // share of that blue before reading
const OCR_EVERY_S: f64 = 0.5; // rate limit; else the last answer stands
pub const CRAFTABLE: [&str; 21] = [
    "Heavenly Potion", "Godlike Potion", "Potion of Bound", "Warp Potion", "Godly Potion (Zeus)", "Godly Potion (Poseidon)",
    "Godly Potion (Hades)", "Fortune Potion I", "Fortune Potion II", "Fortune Potion III", "Haste Potion I", "Haste Potion II",
    "Haste Potion III", "Jewelry Potion", "Zombie Potion", "Diver Potion", "Rage Potion", "Forbidden Potion I",
    "Forbidden Potion II", "Forbidden Potion III", "Void Heart",
];
/// Same name: told apart by colour.
const GODLY: [(&str, [i32; 3]); 3] =
    [("Godly Potion (Zeus)", [251, 249, 6]), ("Godly Potion (Poseidon)", [2, 239, 251]), ("Godly Potion (Hades)", [187, 12, 15])];
const COLOUR_TOL: i32 = 70;

static SEEN: Mutex<(f64, bool)> = Mutex::new((0.0, false));

/// OCR of a crafted notification: crofted, trafted, cfaft.
fn crafted(t: &str) -> bool {
    re!(r"[ct][rf]?[aof]{1,2}ft").is_match(t)
}

/// The biggest box of width/height `ratio` inside w x h.
pub fn fit(w: f64, h: f64, ratio: f64) -> (f64, f64) {
    (w.min(h * ratio), h.min(w / ratio))
}

type P = (i32, i32);
/// Screen boxes and click points of the crafting screen, from the client's size.
struct Layout {
    close: P,
    search: P,
    list: Rect,
    left: Rect,
    open: P,
    auto: Rect,
    bar: Rect,
    window: Rect,
    title: Rect,
    shut: P,
    everything: P,
    craft: P,
    confirm: P,
    confirm_box: Rect,
    dont_show: P,
    dont_show_box: Rect,
    lines: Rect,
    messages: Rect,
    toasts: Rect,
}

fn layout() -> Layout {
    let (l, t, r, b) = game::client_box(game::ALL);
    let (l, t, w, h) = (l as f64, t as f64, (r - l) as f64, (b - t) as f64);
    let bx = |a: f64, b: f64, c: f64, d: f64| (a as i32, b as i32, c as i32, d as i32);
    let pt = |a: f64, b: f64| (a as i32, b as i32);
    // recipe list, right
    let (fw, fh) = fit(0.25 * w, 0.7 * h, 0.635);
    let (px, py) = (l + 0.975 * w - fw, t + 0.5 * h - fh / 2.0);
    let th = 0.05 * fh;
    let (lw, lh) = (0.98 * fw, 0.885 * fh);
    let (lx, ly) = (px + (fw - lw) / 2.0, py + 0.995 * fh - lh);
    let (sw, sh) = (0.95 * lw, 0.04 * lh);
    let (sx, sy) = (lx + (lw - sw) / 2.0, ly + 0.01 * lh);
    let (hw, hh) = (0.98 * lw, 0.947 * lh);
    // picked recipe, left
    let (gw, gh) = fit(0.25 * w, 0.6 * h, 0.726);
    let (gx, gy) = (l + 0.025 * w, t + 0.5 * h - gh / 2.0);
    let (cw, ch) = (0.96 * gw, 0.46 * gh);
    let (cx, cy) = (gx + (gw - cw) / 2.0, gy + 0.985 * gh - ch);
    let bh = 0.125 * ch;
    let by = cy + 0.95 * ch - bh / 2.0;
    // Add Ingredients window, middle
    let (iw, ih) = fit(0.3 * w, 0.3 * h, 1.5);
    let (ix, iy) = (l + (w - iw) / 2.0, t + (h - ih) / 2.0);
    let mx = ix + iw / 2.0;
    let tb = 0.075 * ih;
    let (bw, bb) = (0.99 * iw, 0.085 * ih);
    let y = iy + 0.99 * ih - bb / 2.0;
    let (pt0, ph, pw) = (iy + 0.09 * ih, 0.9 * ih, 0.99 * iw);
    let (cfy, qw, qh) = (pt0 + 0.8375 * ph, 0.9 * pw, 0.125 * ph);
    let kh = 0.075 * ih;
    let (dx, dy) = (mx - 0.3625 * iw + kh / 2.0, iy + 0.7 * ih);
    Layout {
        close: pt(px + 0.994 * fw - th / 2.0, py + th / 2.0),
        search: pt(sx + 0.535 * sw, sy + sh / 2.0),
        list: bx(lx + (lw - hw) / 2.0, ly + lh - hh, lx + (lw + hw) / 2.0, ly + lh),
        left: bx(gx, gy, gx + gw, gy + 0.415 * gh),
        open: pt(cx + 0.345 * cw, by),
        auto: bx(cx + 0.69 * cw, by - bh / 2.0, cx + 0.97 * cw, by + bh / 2.0),
        bar: bx(cx, by - 0.75 * bh, cx + cw, by + 0.75 * bh),
        window: bx(ix, iy, ix + iw, iy + ih),
        title: bx(ix, iy, ix + iw, iy + tb),
        shut: pt(ix + 0.994 * iw - tb / 2.0, iy + tb / 2.0),
        everything: pt(mx - 0.25 * bw, y),
        craft: pt(mx + 0.25 * bw, y),
        confirm: pt(mx + 0.2675 * qw, cfy),
        confirm_box: bx(mx + 0.0425 * qw, cfy - qh / 2.0, mx + 0.4925 * qw, cfy + qh / 2.0),
        dont_show: pt(dx, dy),
        dont_show_box: bx(dx - 0.3 * kh, dy - 0.3 * kh, dx + 0.3 * kh, dy + 0.3 * kh),
        lines: bx(cx, cy, cx + cw, by - 0.75 * bh), // the Recipe panel's lines, above Open Recipe
        messages: bx(l + 0.275 * w, t + 0.7 * h, l + 0.725 * w, t + 0.87 * h),
        toasts: bx(l + 0.795 * w, t + 0.399 * h, l + 0.994 * w, t + 0.899 * h),
    }
}

/// Text rows (text, x, y) on screen inside a box.
pub fn read_box(b: Rect) -> Vec<Row> {
    let img = game::grab(b);
    if img.is_empty() {
        return Vec::new();
    }
    let c = game::client_box(game::ALL);
    let k = (1440.0 / (c.3 - c.1).max(1) as f64).clamp(1.0, 2.0); // small windows: upscale first
    let big = if k > 1.0 { img.lanczos((img.w as f64 * k) as usize, (img.h as f64 * k) as usize) } else { img };
    rows(ocr::read(&big), k, b.0, b.1)
}

/// The words in a box, as one text.
pub fn text_in(b: Rect) -> String {
    read_box(b).into_iter().map(|r| r.0).collect::<Vec<_>>().join(" ")
}

/// The row that reads as `name` (a tier mark may lead it), or None. A longer name (... II) doesn't count.
fn named(lines: &[Row], name: &str) -> Option<Row> {
    let want = squash(name);
    if let Some(l) = lines.iter().find(|l| squash(&l.0).ends_with(&want)) {
        return Some(l.clone());
    }
    lines
        .iter()
        .find(|l| {
            let s = squash(&l.0);
            s.len() <= want.len() + 1 && difflib::ratio(&want, &s) >= 0.88
        })
        .cloned()
}

fn yes(b: bool) -> Option<()> {
    b.then_some(())
}

fn click(at: P, twice: bool) -> bool {
    let mut ok = input::click_for(at.0, at.1, false, HOVER_S, CLICK_TRAVEL_S);
    if ok && twice {
        // a lone click is often missed
        sleep(TWICE_GAP_S);
        ok = input::click_for(at.0, at.1, false, 0.0, 0.0);
    }
    sleep(0.05);
    ok
}

pub fn screen_up() -> bool {
    game::fuzzy_has(&text_in(layout().bar), "recipe")
}
fn window_up() -> bool {
    game::fuzzy_has(&text_in(layout().title), "ingredient")
}
fn messages() -> Vec<String> {
    read_box(layout().messages).into_iter().map(|r| r.0).collect()
}

/// Press E at the cauldron until its crafting screen shows.
pub fn open_cauldron(halt: Halt) -> R<bool> {
    if screen_up() {
        return Ok(true);
    }
    for _ in 0..TRIES {
        if halt() || game::take_foreground(5).is_none() {
            return Ok(false);
        }
        input::down("e")?;
        game::paced(0.1);
        input::up("e")?;
        if wait_for(|| yes(screen_up()), OPEN_S, halt).is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn godly(name: &str) -> Option<[i32; 3]> {
    GODLY.iter().find(|g| g.0 == name).map(|g| g.1)
}

/// The name the list shows: the three Godly Potions all read "Godly Potion".
pub fn base(name: &str) -> &str {
    if godly(name).is_some() { "Godly Potion" } else { name }
}

fn off(p: [u8; 3], c: [i32; 3]) -> i32 {
    (0..3).map(|i| (p[i] as i32 - c[i]).abs()).max().unwrap_or(0)
}

/// Is this box the godly potion `name`: more of its colour than of either brother's?
fn ours(b: Rect, name: &str) -> bool {
    let img = game::grab(b);
    let share = |c: [i32; 3]| if img.is_empty() { 0.0 } else { img.share(|p| off(p, c) <= COLOUR_TOL) };
    let mine = godly(name).map_or(0.0, share);
    mine > 0.002 && GODLY.iter().filter(|g| g.0 != name).all(|g| mine > share(g.1))
}

/// The first n recipe boxes in the list, top down: full width, each 0.195 of the list's height, 0.02 apart.
fn boxes(n: usize) -> Vec<Rect> {
    let (l, t, r, b) = layout().list;
    let (w, h) = ((r - l) as f64, (b - t) as f64);
    let y = |k: usize| t as f64 + k as f64 * 0.215 * h;
    (0..n).map(|k| ((l as f64 + 0.015 * w) as i32, y(k) as i32, (r as f64 - 0.015 * w) as i32, (y(k) + 0.195 * h) as i32)).collect()
}

fn god_of(name: &str) -> String {
    squash(name.split('(').nth(1).unwrap_or(""))
}

/// A Godly Potion's box: by its god's name if read, else by its colour; None if unclear.
fn godly_row(lines: &[Row], name: &str) -> Option<Row> {
    let god = god_of(name);
    if let Some(l) = lines.iter().find(|l| game::fuzzy_has(&l.0, "godly potion") && game::fuzzy_has(&l.0, &god)) {
        return Some(l.clone());
    }
    boxes(3).into_iter().find(|b| ours(*b, name)).map(|b| (name.to_string(), (b.0 + b.2) / 2, (b.1 + b.3) / 2))
}

/// Is the picked recipe on the left this Godly Potion (its god's name read, or its colour)?
fn godly_left(name: &str) -> bool {
    let left = layout().left;
    let text = text_in(left);
    game::fuzzy_has(&text, "godly potion") && (game::fuzzy_has(&text, &god_of(name)) || ours(left, name))
}

/// Search `name`, click it in the list, and wait for it to show on the left. True once picked.
fn find_recipe(name: &str, halt: Halt, say: Say) -> R<bool> {
    let (is_godly, shown) = (godly(name).is_some(), base(name));
    let b = boxes(2); // exact search: top rows only
    let top = (b[0].0, b[0].1, b[1].2, b[1].3);
    let mut term = game::exact(shown);
    if is_godly {
        term.pop(); // brothers may carry the god's name
    }
    for go in 1..=TRIES {
        if halt() || !click(layout().search, true) {
            return Ok(false);
        }
        input::type_term(&term, true)?;
        input::tap("enter")?;
        game::paced(0.4);
        let row = wait_for(
            || if is_godly { godly_row(&read_box(layout().list), name) } else { named(&read_box(top), shown) },
            STEP_S,
            halt,
        );
        let Some(row) = row else {
            say(&format!("WARN recipe_missing item=\"{name}\" attempt={go}/{TRIES}"));
            continue;
        };
        click((row.1, row.2), true);
        let picked = || yes(if is_godly { godly_left(name) } else { named(&read_box(layout().left), shown).is_some() });
        if wait_for(picked, STEP_S, halt).is_some() {
            return Ok(true);
        }
        say(&format!("WARN recipe_not_opened item=\"{name}\" attempt={go}/{TRIES}"));
    }
    Ok(false)
}

type C3 = [f64; 3];

/// Middle colour of a button's see-through fill, its white words and border left out.
fn fill(b: Rect) -> Option<C3> {
    let img = game::grab(b);
    let px: Vec<[u8; 3]> = img.pixels().filter(|p| crate::img::min3(*p) < 215).collect();
    (px.len() > 20).then(|| [0, 1, 2].map(|i| median(&mut px.iter().map(|p| p[i] as f64).collect::<Vec<_>>())))
}

#[derive(Clone, Copy, PartialEq)]
enum Auto {
    Off,
    Add,   // green: auto add only
    Craft, // teal-blue: auto add + auto craft
}

/// (state, tint, both fills): Auto's fill minus Open Recipe's, so the backdrop cancels.
fn read_auto() -> Option<(Auto, C3, [f64; 6])> {
    let o = layout();
    let (a, half) = (o.auto, (o.auto.2 - o.auto.0) / 2);
    let (auto, by) = (fill(a)?, fill((o.open.0 - half, a.1, o.open.0 + half, a.3))?);
    let t = [auto[0] - by[0], auto[1] - by[1], auto[2] - by[2]];
    let state = if t[1] - t[0] < AUTO_TINT {
        Auto::Off
    } else if t[2] - t[0] > 0.4 * (t[1] - t[0]) {
        Auto::Craft
    } else {
        Auto::Add
    };
    Some((state, t, [auto[0], auto[1], auto[2], by[0], by[1], by[2]]))
}

/// Once STEADY_N reads in a row agree and neither fill moved. Flashes behind the see-through buttons misread blue as
/// green or off, so only a still screen counts.
fn steady(halt: Halt) -> Option<(Auto, C3)> {
    let (mut seen, end) = (Vec::new(), mono() + STEADY_S * LIMIT.get());
    while !halt() && mono() < end {
        seen.push(read_auto());
        if seen.len() > STEADY_N {
            seen.remove(0);
        }
        let got: Vec<_> = seen.iter().flatten().collect();
        if got.len() == STEADY_N && got.iter().all(|g| g.0 == got[0].0) {
            let still = (0..6).all(|i| {
                let v = got.iter().map(|g| g.2[i]);
                v.clone().fold(f64::MIN, f64::max) - v.fold(f64::MAX, f64::min) <= STILL
            });
            if still {
                return got.last().map(|g| (g.0, g.1));
            }
        }
        game::paced(0.3);
    }
    None
}

/// Press Auto until blue (off -> green -> blue); never pressed when already blue or when the reads disagree. Green that
/// moves but still reads green counts as blue: pressing again would turn it off.
fn turn_auto_on(halt: Halt) -> bool {
    let a = layout().auto;
    let at = ((a.0 + a.2) / 2, (a.1 + a.3) / 2);
    game::paced(0.5); // Auto may briefly show the last recipe's colour
    for _ in 0..=TRIES {
        let Some((mut s, mut tint)) = steady(halt) else { return false }; // can't tell: left as it is
        if s == Auto::Off {
            // first press is auto add
            if halt() || !click(at, false) {
                return false;
            }
            if wait_for(|| yes(warning_up()), 1.0, halt).is_some() {
                warned(halt); // "add everything with Auto?" prompt
            }
            let Some(next) = steady(halt) else { continue };
            (s, tint) = next;
            if s == Auto::Off {
                continue; // the click was lost
            }
        }
        if s == Auto::Craft {
            return true;
        }
        if halt() || !click(at, false) {
            return false; // green: once more for auto craft
        }
        let Some((now, after)) = steady(halt) else { return false };
        let moved = (0..3).map(|i| (after[i] - tint[i]).abs()).fold(0.0, f64::max) > FILL_STEP;
        if now == Auto::Craft || now == Auto::Add && moved {
            return true; // moved but still reads green: blue on this screen
        }
        // off: blue read as green, the press turned it off; round again. Unmoved: click lost
    }
    false
}

fn warning_up() -> bool {
    game::fuzzy_has(&text_in(layout().window), "warning")
}

/// Open Recipe until the Add Ingredients window shows.
fn open_recipe(halt: Halt) -> bool {
    for _ in 0..TRIES {
        if window_up() {
            return true;
        }
        if halt() || !click(layout().open, false) {
            return false;
        }
        if wait_for(|| yes(window_up()), STEP_S, halt).is_some() {
            return true;
        }
    }
    false
}

/// Answer the warning's countdown: wait for its right button to stop counting, then press it.
fn warned(halt: Halt) -> bool {
    let counted = || yes(text_in(layout().confirm_box).to_lowercase().contains("add"));
    wait_for(counted, COUNTDOWN_S, halt).is_some() && click(layout().confirm, false)
}

/// Press Craft: did it craft? None if nothing was said; the notification picture goes in LAST_SHOT.
fn craft(name: &str, halt: Halt) -> Option<bool> {
    *LAST_SHOT.lock() = None;
    if halt() || !click(layout().craft, false) {
        return None;
    }
    let answer = || {
        if crafted_seen(name) {
            return Some(true);
        }
        let said: Vec<String> = messages().into_iter().filter(|t| !game::fuzzy_has(t, "everything")).collect(); // older
        (!said.is_empty()).then(|| said.iter().any(|t| game::fuzzy_has(t, "crafted")))
    };
    let got = wait_for(answer, SAY_S, halt);
    if got == Some(true) {
        wait_for(|| yes(crafted_seen(name)), TOAST_S, halt);
        *LAST_SHOT.lock() = toast_png();
    }
    got
}

/// PNG of the bottom-right notifications, or None.
pub fn toast_png() -> Option<Vec<u8>> {
    let img = game::grab(layout().toasts);
    if img.is_empty() { None } else { img.png() }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Started {
    Crafted,
    Added, // not done yet
    Failed,
}

/// Pick `item`, turn its Auto on, Add Everything and Craft.
pub fn auto_start(halt: Halt, item: &str, say: Say) -> R<Started> {
    let (mut took, mut t0) = (String::new(), mono());
    let mut step = |name: &str, took: &mut String| {
        took.push_str(&format!(" {name}_s={:.1}", mono() - t0));
        t0 = mono();
    };
    if !find_recipe(item, halt, say)? {
        say(&format!("ERROR recipe_not_found item=\"{item}\""));
        return Ok(Started::Failed);
    }
    step("recipe", &mut took);
    if !turn_auto_on(halt) {
        say(&format!("ERROR auto_not_blue item=\"{item}\"{took}"));
        return Ok(Started::Failed);
    }
    step("auto", &mut took);
    if !open_recipe(halt) {
        let o = layout();
        let (middle, buttons) = (head(&text_in(o.window), 80), head(&text_in(o.bar), 40));
        say(&format!("ERROR recipe_open_failed item=\"{item}\" middle=\"{middle}\" buttons=\"{buttons}\"{took}"));
        return Ok(Started::Failed);
    }
    step("open", &mut took);
    if !everything(halt, say) {
        say(&format!("WARN add_all_unconfirmed item=\"{item}\""));
    }
    step("add_all", &mut took);
    let mut short = short_lines();
    if !short.is_empty() {
        // Add Everything by hand fills them: pressed again
        say(&format!("WARN recipe_short item=\"{item}\" lines=\"{short}\" retry=add_all"));
        everything(halt, say);
        short = short_lines();
        if !short.is_empty() {
            say(&format!("recipe_short item=\"{item}\" lines=\"{short}\""));
        }
    }
    let got = craft(item, halt);
    step("craft", &mut took);
    if got == Some(true) {
        say(&format!("auto_start_crafted item=\"{item}\"{took}"));
        return Ok(Started::Crafted);
    }
    say(&format!("auto_start_added item=\"{item}\" crafted=false{took}"));
    Ok(if halt() { Started::Failed } else { Started::Added })
}

/// The cauldron keeps one recipe's Auto at a time: pick `item` again and turn its Auto back on.
pub fn auto_back(halt: Halt, item: &str, say: Say) -> R<bool> {
    if window_up() {
        click(layout().shut, false);
    }
    if find_recipe(item, halt, say)? && turn_auto_on(halt) {
        say(&format!("auto_back_on item=\"{item}\""));
        return Ok(true);
    }
    if !halt() {
        say(&format!("ERROR auto_back_failed item=\"{item}\""));
    }
    Ok(false)
}

/// Tick Don't show again, checked by sight: a click the game missed leaves the box as it was.
fn tick(halt: Halt) -> bool {
    let grab = || game::grab(layout().dont_show_box);
    let before = grab();
    let changed = || {
        let now = grab();
        let d: i64 = now.data.iter().zip(&before.data).map(|(a, b)| (*a as i64 - *b as i64).abs()).sum();
        yes(now.data.len() == before.data.len() && d as f64 / now.data.len().max(1) as f64 > TICK_DIFF)
    };
    for _ in 0..2 {
        if halt() || !click(layout().dont_show, false) {
            return false;
        }
        if before.is_empty() || wait_for(changed, 0.6, halt).is_some() {
            return true; // can't see it: trust the click
        }
    }
    false
}

/// Add Everything, answering each warning (its own with Don't show again ticked; any "will be consumed" one too).
/// True once done, no warning left up.
fn everything(halt: Halt, say: Say) -> bool {
    if halt() || !click(layout().everything, false) {
        return false;
    }
    let done = || messages().iter().any(|t| game::fuzzy_has(t, "completed"));
    for _ in 0..WARNINGS {
        let warn = match wait_for(|| yes(warning_up()).map(|_| true).or_else(|| yes(done()).map(|_| false)), SAY_S, halt) {
            None => return false,
            Some(false) if wait_for(|| yes(warning_up()), LATE_WARN_S, halt).is_none() => return true,
            Some(w) => w, // a warning can follow the message
        };
        if warn {
            let words = text_in(layout().window).to_lowercase();
            say(&format!("add_all_warning text=\"{}\"", head(&words, 100)));
            if game::fuzzy_has(&words, "again") && !tick(halt) {
                say("WARN dont_show_again_not_ticked");
            }
            if !warned(halt) {
                return false;
            }
        }
    }
    false
}

/// Recipe panel lines still short, as "Speed Potion 423/1000"; "" when all are full or none were read. OCR gives the name
/// and its ( have / need ) as rows at one height.
fn short_lines() -> String {
    let (mut counts, mut names) = (Vec::new(), Vec::new());
    for (text, _, y) in read_box(layout().lines) {
        match re!(r"\(?\s*(\d+)\s*/\s*(\d+)\s*\)?").captures(&text.replace([',', '.'], "")) {
            Some(m) => counts.push((m[1].parse::<u64>().unwrap_or(0), m[2].parse::<u64>().unwrap_or(0), y)),
            None => names.push((text, y)),
        }
    }
    let short = counts.into_iter().filter(|c| c.0 < c.1).map(|(have, need, y)| {
        let name = names.iter().min_by_key(|n| (n.1 - y).abs()).filter(|n| (n.1 - y).abs() < 15);
        format!("{} {have}/{need}", name.map_or("?", |n| &n.0))
    });
    short.collect::<Vec<_>>().join(", ")
}

/// The notifications' text (squashed) when their blue shows; the first and last rows around it are read.
fn toast_text(img: &Rgb) -> Option<String> {
    let blue = |x: usize, y: usize| off(img.px(x, y), BADGE) <= BADGE_TOL;
    let (mut n, mut first, mut last) = (0, None, 0);
    for y in (0..img.h).step_by(2) {
        let hit = (0..img.w).step_by(2).filter(|x| blue(*x, y)).count();
        if hit > 0 {
            n += hit;
            first = first.or(Some(y));
            last = y;
        }
    }
    let first = first.filter(|_| n as f64 >= BADGE_INK * (img.w.div_ceil(2) * img.h.div_ceil(2)) as f64)?;
    let crop = img.crop(0, first.saturating_sub(20) as i32, img.w as i32, (last + 20).min(img.h) as i32);
    let crop = if crop.h < 400 { crop.lanczos(crop.w * 2, crop.h * 2) } else { crop };
    Some(squash(&ocr::text(&crop)))
}

/// Potion named by a "crafted" notification, "" if unreadable, None if none (other blue words go in LAST_WORDS).
pub fn crafted_name() -> Option<String> {
    LAST_WORDS.lock().clear();
    let img = game::grab(layout().toasts);
    let text = toast_text(&img)?;
    if !crafted(&text) {
        *LAST_WORDS.lock() = text;
        return None;
    }
    let mut names: Vec<&str> = CRAFTABLE.iter().map(|p| base(p)).chain(potions::POTIONS).collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    Some(names.into_iter().find(|p| text.contains(&squash(p))).unwrap_or("").to_string())
}

/// Is a bottom-right "Potion Crafted" for `name` up? Cheap: OCR only when its blue shows, at most twice a second.
pub fn crafted_seen(name: &str) -> bool {
    let now = mono();
    let (at, was) = *SEEN.lock();
    if now - at < OCR_EVERY_S {
        return was;
    }
    let Some(text) = toast_text(&game::grab(layout().toasts)) else {
        *SEEN.lock() = (0.0, false);
        return false;
    };
    let want = squash(base(name));
    // lower line unreadable: a "crafted" naming no other potion is ours
    let others = potions::POTIONS.iter().map(|p| squash(p)).any(|p| p != want && text.contains(&p));
    let hit = crafted(&text) && (text.contains(&want) || !others);
    *SEEN.lock() = (now, hit);
    hit
}

/// Shut the Add Ingredients window and the screen with their X; True once the screen's gone.
pub fn close(halt: Halt) -> bool {
    for _ in 0..TRIES {
        if halt() {
            return false;
        }
        if window_up() {
            click(layout().shut, false);
        }
        if !screen_up() {
            return true;
        }
        click(layout().close, false);
        if wait_for(|| yes(!screen_up()), STEP_S, halt).is_some() {
            return true;
        }
    }
    false
}

/// Brightest quarter threshold, shared with Memory Match.
pub fn upper_quarter(v: &mut [f64]) -> f64 {
    percentile(v, 75.0)
}
