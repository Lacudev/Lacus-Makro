//! Quest Board: claim finished papers, accept the picked kinds, dismiss the rest.
use crate::crafter::{read_box, text_in};
use crate::fishing::{self, Move, Route};
use crate::game::{self, fold, fuzzy_has, fuzzy_same, Rect, LIMIT};
use crate::log::APP_DIR;
use crate::selector::{wait_for, Row};
use crate::util::{head, mono, sleep, Flag, Halt, Say, R};
use crate::{cfg, difflib, equip, grail, input, points};
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// Walk events for legs (keys, seconds, jump), 0.1 s apart; k scales the time. Assumes the camera is squared (S east,
/// W west, A south, D north).
type Leg = (&'static str, f64, bool);
fn legs(k: f64, steps: &[Leg]) -> Route {
    let (mut ev, mut t) = (Vec::new(), 0.0);
    let mut put = |t: f64, down: bool, key: &str| ev.push(Move { t, down, key: key.into() });
    for (key, secs, jump) in steps {
        put(t, true, key);
        if *jump {
            put(t, true, " ");
            put(t + 0.15, false, " ");
        }
        t += secs * k;
        put(t, false, key);
        t += 0.1;
    }
    ev.sort_by(|a, b| a.t.total_cmp(&b.t));
    ev
}

// Each walk leans into a wall to fix its spot (the spawn pad is narrow), backs off, then jumps the step.
/// Line up north, into the step's face, over it, on until the board itself stops it.
const BOARD: [Leg; 4] = [("d", 1.1, false), ("s", 4.4, false), ("w", 0.15, false), ("s", 2.4, true)];
/// West into the beach fence, step off it, south down the beach, west to Lime's bench.
const LIME: [Leg; 4] = [("w", 5.5, false), ("s", 0.1, false), ("d", 3.55, false), ("w", 1.7, false)];
/// From the board, north onto the block's north face, then north and east into Jake's shop's west wall.
const JAKE: [Leg; 9] = [
    BOARD[0], BOARD[1], BOARD[2], BOARD[3], ("a", 1.45, false), ("s", 0.45, false), ("d", 0.7, false), ("a", 1.45, false),
    ("s", 0.7, false),
];

pub const KINDS: [(&str, &str); 7] = [
    ("aura", "Aura Hunt"), ("biome", "Biome Breakthrough"), ("meditation", "Meditation"), ("fishing", "Fishing"),
    ("delivery", "Delivery (Lime, Stella, Jake)"), ("resonance", "Resonance (Grail)"), ("player", "Player Hunt"),
];
/// For the Quests to dismiss box: board titles, then their tasks.
pub const QUESTS: [&str; 45] = [
    "Player Hunt", "Basic Hunt", "Epic Hunt", "Unique Hunt", "Legendary Hunt", "Mythic Hunt", "Windy Breakthrough",
    "Snowy Breakthrough", "Rainy Breakthrough", "Sandstorm Breakthrough", "Hell Breakthrough", "Starfall Breakthrough",
    "Corruption Breakthrough", "Null Breakthrough", "Heaven Breakthrough", "Finding a person", "A symbol of luck",
    "Resonance of Wind", "Resonance of Frost", "Resonance of Sea", "Resonance of Sand", "Resonance of Flame",
    "Resonance of Star", "Resonance of Darkness", "Resonance of Corruption", "Meditation I", "Meditation II", "Delivery I",
    "Delivery II", "Delivery III", "Delivery IV", "Delivery V", "River Angler", "Minnow Rookie", "Deep-Sea Hunter",
    "Legendary Fisher", "Kill Players", "Find and talk to Jester", "Collect clovers",
    "Give Lucky Potions and Speed Potions to Lime", "Give Eternal Flame to Stella", "Give Strange Potion I to Mari",
    "Give Potion of Bound to Lime", "Give Warp Potion to Jake", "Catch common fish",
];
pub const MORE_QUESTS: [&str; 3] = ["Fish up pieces of trash", "Catch uncommon fish", "Catch rare fish"];
const OPEN_S: f64 = 4.0;
pub const MAX_ACTIVE: i32 = 3; // most board quests taken at once
pub const BREAK_BIOMES: [&str; 9] =
    ["WINDY", "RAINY", "SNOWY", "SAND STORM", "HELL", "STARFALL", "CORRUPTION", "NULL", "HEAVEN"];
type F4 = (f64, f64, f64, f64);
const TITLE: F4 = (0.02, 0.04, 0.98, 0.15);
const TASK_WORDS: [&str; 10] =
    ["give", "roll", "catch", "kill", "offer", "collect", "play the game", "find and", "fish", "talk"];
pub const NPCS: [(&str, &str); 4] = [("lime", "Lime"), ("stella", "Stella"), ("jake", "Jake"), ("mari", "Mari")];
const ROMAN: [&str; 5] = ["I", "II", "III", "IV", "V"];

/// Titles from the last visit, for the webhook.
#[derive(Default, Clone)]
pub struct Done {
    pub claim: Vec<String>,
    pub accept: Vec<String>,
    pub dismiss: Vec<String>,
}
#[derive(Clone)]
pub struct Hunt {
    pub servers: u32,
    /// (kills, goal)
    pub progress: Option<(u64, u64)>,
    /// Home again.
    pub back: bool,
}
pub static LAST_DONE: LazyLock<Mutex<Done>> = LazyLock::new(Default::default);
pub static LAST_HUNT: Mutex<Hunt> = Mutex::new(Hunt { servers: 0, progress: None, back: true });
/// PNG: the board after a claim, or the end of a Player Hunt.
pub static LAST_SHOT: Mutex<Option<Vec<u8>>> = Mutex::new(None);
/// In a public server for a hunt: no biome webhooks.
pub static IN_PUBLIC: Flag = Flag::new(false);
/// A board look still owed: the board didn't open, or waited for a Grail offer.
pub static OWED: Flag = Flag::new(false);
/// Biomes the open Resonance quests can be offered in.
static WAITING: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| fuzzy_has(text, w))
}
fn upto(s: &str, n: usize) -> &str {
    &s[..s.len().min(n)] // folded text is plain ASCII
}

/// A quest's task line (it starts with a doing word), not its title.
fn task_line(s: &str) -> bool {
    let f = fold(s);
    s.trim_start().starts_with('-') || TASK_WORDS.iter().any(|w| fuzzy_has(upto(&f, fold(w).len() + 1), w))
}

/// Who a delivery goes to, from its task line.
pub fn npc(objects: &str) -> Option<&'static str> {
    NPCS.iter().find(|n| fuzzy_has(objects, n.0)).map(|n| n.1)
}

/// Which kind a paper is. "other" = one the macro can't do; None = unread (left alone). "mari" and "jester" need a merchant
/// visit; "player" and "resonance" have their own runs. The title decides before the task or reward line.
pub fn kind(t: &str, o: &str) -> Option<&'static str> {
    Some(if has(t, &["breakthrough"]) {
        "biome"
    } else if has(t, &["player"]) || has(o, &["kill"]) {
        "player"
    } else if has(t, &["delivery"]) {
        if npc(o) == Some("Mari") { "mari" } else { "delivery" }
    } else if has(t, &["finding"]) || has(o, &["jester"]) {
        "jester"
    } else if has(t, &["resonance"]) || has(o, &["offer"]) {
        "resonance"
    } else if has(&format!("{t} {o}"), &["symbol", "clover"]) {
        "other"
    } else if has(t, &["angler", "rookie", "hunter", "fisher"]) || has(o, &["fish", "trash"]) {
        "fishing"
    } else if has(t, &["meditation"]) || has(o, &["play the game"]) {
        "meditation"
    } else if has(o, &["biome"]) {
        "biome"
    } else if has(t, &["hunt"]) {
        "aura"
    } else {
        return None;
    })
}

/// The user's "Quests to dismiss" box: comma-separated phrases.
pub fn skip_list(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|p| !p.is_empty()).map(String::from).collect()
}

/// A paper on the user's dismiss list: every word of one phrase is a whole word on it (e.g. "Jake Warp Potion"). Words
/// under 3 letters are left out, except numerals (Delivery V is not Delivery IV); 5+ letters may be a near read.
pub fn listed(title: &str, objects: &str, skip: &[String]) -> bool {
    let toks = |t: &str| -> Vec<String> { re!(r"[^A-Za-z0-9|!]+").split(t).filter(|t| !t.is_empty()).map(fold).collect() };
    let lines = [toks(title), toks(objects)];
    let on = |w: &str| {
        let w = fold(w);
        let seen = || lines.iter().flatten();
        seen().any(|t| *t == w) || w.len() >= 5 && seen().any(|t| difflib::ratio(&w, t) >= 0.85)
    };
    skip.iter().any(|p| {
        if p.split_whitespace().any(|w| ROMAN.contains(&w.to_uppercase().as_str())) {
            let ws = toks(p); // with a numeral: word for word in the title or the task
            return !ws.is_empty() && lines.iter().any(|l| l.windows(ws.len()).any(|x| x == ws.as_slice()));
        }
        let mut words = p.split_whitespace().filter(|w| fold(w).len() >= 3).peekable();
        words.peek().is_some() && words.all(on)
    })
}

// ================================================================ the board's panel
/// Screen box inside the board's right-hand panel, in panel fractions (it keeps a 0.623 shape).
fn panel(f: F4) -> Rect {
    let (x0, y0, x1, y1) = game::client_box(game::ALL);
    let (cw, ch) = ((x1 - x0) as f64, (y1 - y0) as f64);
    let w = (0.2 * cw).min(0.623 * 0.6 * ch);
    let h = w / 0.623;
    let (left, top) = (x0 as f64 + 0.98 * cw - w, y0 as f64 + 0.5 * ch - h / 2.0);
    ((left + f.0 * w) as i32, (top + f.1 * h) as i32, (left + f.2 * w) as i32, (top + f.3 * h) as i32)
}
fn mid(b: Rect) -> (i32, i32) {
    ((b.0 + b.2) / 2, (b.1 + b.3) / 2)
}
fn click(at: (i32, i32)) -> bool {
    input::click(at.0, at.1, false)
}

const ACCEPT: F4 = (0.06, 0.915, 0.47, 0.975); // Claim Rewards sits here too once accepted
const DISMISS: F4 = (0.53, 0.915, 0.94, 0.975);

/// The paper's title: it starts at the left edge; on small windows the player list's rows reach into the right of the band
/// and are left out.
fn title_text() -> String {
    let b = panel(TITLE);
    let rows = read_box(b);
    let mid_x = b.0 as f64 + 0.56 * (b.2 - b.0) as f64;
    let join = |it: Vec<&Row>| it.iter().map(|r| r.0.as_str()).collect::<Vec<_>>().join(" ");
    let left = join(rows.iter().filter(|r| (r.1 as f64) < mid_x).collect());
    if left.is_empty() { join(rows.iter().collect()) } else { left }
}

/// (title, objects, buttons) of the shown paper; tries again while it's still sliding in.
fn paper() -> (String, String, String) {
    let mut got = Default::default();
    for _ in 0..3 {
        got = (title_text(), text_in(panel((0.05, 0.31, 0.95, 0.6))), text_in(panel((0.04, 0.9, 0.96, 0.99))));
        if !got.0.is_empty() && has(&got.2, &["dismiss"]) {
            return got; // Dismiss is always there
        }
        game::paced(0.5);
    }
    got
}

pub const NAME_WORDS: [&str; 41] = [
    "Player", "Hunt", "Hunter", "Legendary", "Fisher", "Deep-Sea", "River", "Angler", "Rookie", "Unique", "Resonance", "of",
    "Flame", "Wind", "Frost", "Sea", "Sand", "Star", "Darkness", "Corruption", "Breakthrough", "Meditation", "Delivery",
    "Finding", "a", "person", "symbol", "luck", "I", "II", "III", "Hell", "Starfall", "Windy", "Snowy", "Rainy", "Sandstorm",
    "Null", "Basic", "Epic", "Mythic",
];

/// One read word put right: a known word's look-alike, or two run together ("RoinyBreokthrough").
fn word(w: &str) -> String {
    if w.chars().any(|c| c.is_ascii_digit()) {
        return w.into();
    }
    let f = fold(w);
    let known = |f: &str| NAME_WORDS.iter().chain(&["Minnow"]).rev().find(|k| fold(k) == f).copied();
    if let Some(k) = known(&f) {
        return k.into();
    }
    for i in 2..f.len().saturating_sub(1) {
        if let (Some(a), Some(b)) = (known(&f[..i]), known(&f[i..])) {
            if a.len() > 1 && b.len() > 1 {
                return format!("{a} {b}");
            }
        }
    }
    w.into()
}

/// Put right the read words that look like known quest words ("Ployer Hunt #1" as "Player Hunt #1").
pub fn clean(title: &str) -> String {
    let one = |w: &str| {
        let s = word(w.trim_end_matches(|c| ".,!?:;\"".contains(c)));
        if s.is_empty() { w.to_string() } else { s }
    };
    title.split_whitespace().map(one).collect::<Vec<_>>().join(" ")
}

fn is_open() -> bool {
    has(&text_in(panel((0.05, 0.2, 0.95, 0.33))), &["bject"])
}

// ================================================================ the Quests menu
fn sides() -> Option<(Rect, Rect)> {
    Some((points::get("mainInterfaceCollection")?, points::get("mainInterfaceInventory")?))
}
/// The side Quests button: one step below Inventory.
fn quests_box() -> Option<Rect> {
    let (c, i) = sides()?;
    let d = i.1 - c.1;
    Some((i.0, i.1 + d, i.2, i.3 + d))
}

/// Is the red count dot on the Quests button? (a quest finished, or one was just accepted)
pub fn badge() -> bool {
    let Some(b) = quests_box() else { return false };
    let s = b.2 - b.0;
    let img = game::grab((b.2 - s * 3 / 10, b.1 - s / 8, b.2 + s / 8, b.1 + s * 3 / 10));
    let red = |p: [u8; 3]| p[0] > 200 && p[1] < 140 && p[2] < 150 && p[0] as i32 - p[1] as i32 > 90;
    img.count(red) as i32 >= (s * s / 600).max(6)
}

fn white(b: Rect) -> bool {
    let img = game::grab(b);
    !img.is_empty() && img.share(|p| crate::img::min3(p) > 200) > 0.08
}

/// Is the tick box at the right end of a Quests menu row ticked? An empty one is just its frame.
fn ticked(y: i32) -> bool {
    let (x0, _, x1, _) = game::client_box(game::ALL);
    let w = (x1 - x0) as f64;
    let (cx, r, y) = (x0 as f64 + 0.7355 * w, 0.006 * w, y as f64);
    white(((cx - r) as i32, (y - r) as i32, (cx + r) as i32, (y + r) as i32))
}

/// A menu row: text and whether its box is ticked.
type MRow = (String, bool);

/// The Quests menu's right-hand rows, top to bottom (opening it clears the dot too). None if it never read.
fn menu_rows(halt: Halt) -> Option<Vec<MRow>> {
    let b = quests_box().filter(|_| !halt())?;
    let (x0, _, x1, _) = game::client_box(game::ALL);
    let look = || {
        let mut r = read_box(game::client_box((0.25, 0.25, 0.75, 0.75)));
        r.retain(|r| r.1 as f64 > x0 as f64 + 0.42 * (x1 - x0) as f64);
        r.sort_by_key(|r| r.2);
        r
    };
    let up = |rows: &[Row]| rows.iter().any(|r| has(&r.0, &["quest"]));
    let mut rows = Vec::new();
    for _ in 0..2 {
        // a click lost to lag: the menu isn't up, click once more
        click(mid(b));
        game::paced(1.5);
        rows = look();
        if up(&rows) || halt() {
            break;
        }
    }
    if !up(&rows) {
        return None;
    }
    let out: Vec<MRow> = rows.iter().map(|r| (r.0.clone(), ticked(r.2))).collect();
    // still open = its own rows still read (the board shows "quest" too); else a second click reopens it
    let still = || look().iter().filter(|r| rows.iter().any(|q| q.0 == r.0)).count() >= (rows.len() / 2).max(1);
    for _ in 0..2 {
        // shut it, and make sure it is (a late open shows here too)
        if halt() {
            break;
        }
        click(mid(b));
        game::paced(0.8);
        if !still() {
            break;
        }
    }
    Some(out)
}

/// Board quests off the Quests menu.
struct Menu {
    taken: i32,
    done: Vec<String>,
    open: Vec<(String, String)>, // (title, task line)
    rows: Vec<MRow>,
}

fn menu(halt: Halt) -> Option<Menu> {
    let rows = menu_rows(halt)?;
    let mut m = Menu { taken: 0, done: Vec::new(), open: Vec::new(), rows: rows.clone() };
    for (t, kids) in quests(&rows) {
        if kind(&t.0, "").is_none() {
            continue; // the tutorial's own read None
        }
        m.taken += 1;
        if t.1 || full(&kids) {
            m.done.push(t.0.clone());
        } else {
            m.open.push((t.0.clone(), kids.iter().find(|k| task_line(&k.0)).map_or(String::new(), |k| k.0.clone())));
        }
    }
    Some(m)
}

/// (have, goal) from a progress read like "2 / 5", "0-/-5", "O / 5" or "3 I 5", else None.
fn fraction(text: &str) -> Option<(u64, u64)> {
    let t = fre!(r"(?<![A-Za-z])[oOQD](?![A-Za-z])").replace_all(text, "0").to_string(); // a lone 0 reads as a letter
    let m = re!(r"(\d+)\D{0,3}[/|\\]\D{0,3}(\d+)").captures(&t).or_else(|| re!(r"(\d+) [lIi1] (\d+)").captures(&t))?;
    let (a, b) = (m[1].parse().ok()?, m[2].parse().ok()?);
    (a <= b).then_some((a, b))
}

/// The menu split into quests: (title row, the rows under it). Task lines (and their wrapped ends and bars) go under the
/// title above them. Names the macro doesn't know split the same way.
fn quests(rows: &[MRow]) -> Vec<(&MRow, Vec<&MRow>)> {
    let mut out: Vec<(&MRow, Vec<&MRow>)> = Vec::new();
    let mut in_task = false;
    for r in rows {
        if fraction(&r.0).is_some() {
            in_task = false;
        } else if task_line(&r.0) {
            in_task = true;
        } else if !in_task && !out.last().map_or(false, |q| q.1.is_empty() && kind(&q.0 .0, "").is_some()) {
            out.push((r, Vec::new()));
            continue;
        }
        if let Some(q) = out.last_mut() {
            q.1.push(r);
        }
    }
    out
}

/// Every progress bar under the title reads full ("5 / 5").
fn full(kids: &[&MRow]) -> bool {
    let got: Vec<(u64, u64)> = kids.iter().filter_map(|r| fraction(&r.0)).collect();
    !got.is_empty() && got.iter().all(|f| f.0 >= f.1)
}

/// Player Hunt's (kills, goal) off the Quests menu. Its tick counts as all kills done ((0, 0) if no count read).
fn hunt_progress(halt: Halt) -> Option<(u64, u64)> {
    let rows = menu_rows(halt)?;
    let all = quests(&rows);
    let (top, kids) = all.iter().find(|q| kind(&q.0 .0, "") == Some("player"))?;
    let f = kids.iter().find_map(|r| fraction(&r.0));
    if top.1 { Some(f.map_or((0, 0), |f| (f.1, f.1))) } else { f }
}
fn done_by(p: Option<(u64, u64)>) -> bool {
    p.map_or(false, |p| p.0 >= p.1)
}


// ================================================================ working the board
fn next_paper() {
    let (x0, y0, x1, y1) = game::client_box(game::ALL);
    click(((x0 as f64 + 0.709 * (x1 - x0) as f64) as i32, (y0 + y1) / 2)); // >
    game::paced(1.0);
}

/// Is the Claim button lit? A greyed one still reads, but its text is dim; lit button text is bright colour.
fn claim_lit() -> bool {
    let img = game::grab(panel(ACCEPT));
    let lit = |p: [u8; 3]| crate::img::max3(p) > 200 && crate::img::max3(p) - crate::img::min3(p) > 100;
    !img.is_empty() && img.share(lit) > 0.02
}

/// Click Accept/Claim or Dismiss; True once it took: an accepted paper shows Claim, claimed or dismissed papers leave.
fn press(b: F4, title: &str, say: Say, what: &str) -> bool {
    click(mid(panel(b)));
    game::paced(2.0); // its notice covers the buttons for a moment
    let (t, _, buttons) = paper();
    let same = fuzzy_same(&t, title);
    let ok = if what == "accept" { same && has(&buttons, &["claim"]) } else { !t.is_empty() && !same };
    let clean = title.replace('"', "'");
    say(&if ok { format!("quest_{what} title=\"{clean}\"") } else { format!("WARN quest_{what}_no_change title=\"{clean}\"") });
    if !ok && what == "claim" && !APP_DIR.join("claim_missed.png").exists() {
        game::screenshot("claim_missed.png"); // first miss only: a picture to tune the lit check
    }
    ok
}

fn key(biome: &str) -> String {
    grail::squash(&biome.to_uppercase().replace("(EVENT)", ""))
}
/// Is this Breakthrough paper for one of the picked biomes? None picked = any.
fn breaks_in(title: &str, biomes: &[String]) -> bool {
    let t = grail::squash(&clean(title));
    biomes.is_empty() || biomes.iter().map(|b| key(b)).any(|k| !k.is_empty() && t.contains(&k))
}
/// A Resonance quest for a picked biome (quest_res_biomes; none picked = any).
pub fn res_wanted(title: &str, task: &str) -> bool {
    let picks = cfg::list("quest_res_biomes");
    let b = grail::biome_for(title, task).unwrap_or("");
    picks.is_empty() || picks.iter().any(|p| grail::biome_is(p, b))
}

/// What a visit is to do.
#[derive(Default, Clone)]
pub struct Plan {
    pub picked: Vec<String>,
    pub vip: bool,
    /// Taken papers to dismiss (deliveries that didn't go through).
    pub drop: Vec<String>,
    /// Page round once for lit Claims even with every slot taken.
    pub look: bool,
    /// Dismiss unpicked papers; off: page past them.
    pub dismiss: bool,
    pub skip: Vec<String>,
    /// The Breakthrough papers taken (none = any).
    pub biomes: Vec<String>,
    /// On the spawn pad, so the first walk skips its reset.
    pub fresh: bool,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Tally {
    pub claimed: i32,
    pub accepted: i32,
    pub dismissed: i32,
    pub active: i32,
}

/// Page the open board only as far as needed.
fn board(halt: Halt, p: &Plan, say: Say, taken: i32, mut finished: Vec<String>, look: bool) -> Tally {
    let mut n = Tally { active: taken, ..Default::default() };
    let (mut drop, mut missed) = (p.drop.clone(), Vec::<String>::new());
    let mut first: Option<String> = None; // first paper seen since the last change: back to it = done
    for _ in 0..12 {
        if halt() || finished.is_empty() && drop.is_empty() && !look && n.active >= MAX_ACTIVE {
            break;
        }
        let (title, objects, buttons) = paper();
        if title.is_empty() {
            break;
        }
        let mine = finished.iter().position(|f| fuzzy_same(f, &title));
        let gone = drop.iter().position(|f| fuzzy_same(f, &title));
        let k = kind(&title, &objects);
        let new = has(&buttons, &["accept"]);
        let lit = has(&buttons, &["claim"]) && !missed.contains(&title) && claim_lit();
        let mut left = false; // the paper went: start the round again
        if !lit && mine.is_none() && listed(&title, &objects, &p.skip) {
            if press(DISMISS, &title, say, "dismiss_listed") {
                n.dismissed += 1;
                n.active -= !new as i32; // a taken one frees its slot
                if let Some(i) = gone {
                    drop.remove(i);
                }
                LAST_DONE.lock().dismiss.push(clean(&title));
                left = true;
            }
        } else if let (Some(i), false, false) = (gone, new, lit) {
            drop.remove(i); // a lit Claim = it went through after all
            if press(DISMISS, &title, say, "dismiss_failed_delivery") {
                n.dismissed += 1;
                n.active -= 1;
                LAST_DONE.lock().dismiss.push(clean(&title));
                left = true;
            }
        } else if mine.is_some() || lit {
            if let Some(i) = mine {
                finished.remove(i); // Claim didn't take: don't loop on it
            }
            if let Some(i) = gone {
                drop.remove(i);
            }
            if press(ACCEPT, &title, say, "claim") {
                n.claimed += 1;
                n.active -= 1;
                LAST_DONE.lock().claim.push(clean(&title));
                left = true;
            } else {
                missed.push(title.clone()); // not again this visit
            }
        } else if new && n.active < MAX_ACTIVE && !missed.contains(&title) {
            let wanted = k.map_or(false, |k| {
                p.picked.iter().any(|x| x == k)
                    && (k != "biome" || breaks_in(&title, &p.biomes))
                    && (k != "resonance" || res_wanted(&title, &objects))
            });
            if wanted {
                // only if the read paper is still the one shown: a late slide-in would take the Accept meant for the last
                if fuzzy_same(&title_text(), &title) {
                    if press(ACCEPT, &title, say, "accept") {
                        n.accepted += 1;
                        n.active += 1;
                        LAST_DONE.lock().accept.push(clean(&title));
                    } else {
                        missed.push(title.clone()); // the board refused it
                    }
                }
            } else if k.is_some() && p.dismiss && press(DISMISS, &title, say, "dismiss") {
                n.dismissed += 1;
                LAST_DONE.lock().dismiss.push(clean(&title));
                left = true;
            }
        }
        if left {
            first = None;
            continue;
        }
        match &first {
            None => first = Some(title),
            Some(f) if fuzzy_same(f, &title) => break, // been all the way round
            _ => {}
        }
        next_paper();
    }
    n
}

const TURN_S: f64 = 1.5; // Left arrow held this long ~ half a turn

/// Swing the camera with the Left arrow (mouse sensitivity can't change it).
fn turn_round(secs: f64) {
    let _ = input::arrow_left(false);
    sleep(secs);
    let _ = input::arrow_left(true);
}

/// One camera turn that really happens: Roblox drops an arrow press now and then, so if the view barely changed the turn is
/// pressed again (at most twice more).
fn turn_once(secs: f64, say: Say) -> bool {
    let view = || {
        let g = game::grab(game::client_box((0.1, 0.15, 0.9, 0.85)));
        let at = |x: usize, y: usize| g.px(x, y).iter().map(|v| *v as f64).sum::<f64>() / 3.0;
        (0..g.h).step_by(16).flat_map(|y| (0..g.w).step_by(16).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect::<Vec<_>>()
    };
    let before = view();
    for go in 1..=3 {
        turn_round(secs);
        game::paced(0.5);
        let now = view();
        let moved = now.iter().zip(&before).map(|(a, b)| (a - b).abs()).sum::<f64>() / now.len().max(1) as f64;
        say(&format!("turn_view_change={moved:.1} attempt={go}"));
        if moved > 5.0 {
            return true; // still ~2, a half turn ~7.6
        }
        say(&format!("WARN turn_dropped attempt={go}/3"));
    }
    false
}

/// Reset + Collection camera squaring, without the daily-rewards check (that waits for the next normal squaring).
fn squared(halt: Halt, fresh: bool) -> R<bool> {
    let later = game::AFTER_ALIGN.lock().take();
    let ok = if fresh { Ok(true) } else { fishing::respawn(halt) };
    let ok = ok.map(|o| o && game::align_camera(halt));
    let mut a = game::AFTER_ALIGN.lock();
    if a.is_none() {
        *a = later;
    }
    ok
}

// ================================================================ deliveries
const TALK_MAX_S: f64 = 20.0; // the whole talk, choices included
const GIVE_WORDS: [&str; 4] = ["give", "deliver", "brought", "hand"];
const BYE_WORDS: [&str; 5] = ["bye", "leave", "nevermind", "later", "shop"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gave {
    /// Ticked in the Quests menu.
    Done,
    /// May have gone through: the NPC talked on past the hand-over.
    Given,
    /// Clearly not: no talk, or the hand-over choice kept coming back.
    Failed,
    /// The walk is unknown or was cut.
    No,
}

/// (what the open talk box says, its choice rows); ("", []) with none open.
fn dialogue() -> (String, Vec<Row>) {
    let Some(cb) = points::get("dialogueChoicesFrame") else { return Default::default() };
    let h = (cb.2 - cb.0) as f64 / 3.031; // the box keeps this shape; choices are its bottom strip
    let said = text_in((cb.0, (cb.1 as f64 - 0.83 * h) as i32, cb.2, (cb.1 as f64 - 0.08 * h) as i32));
    let rows = if said.is_empty() { Vec::new() } else { read_box(cb) };
    (said, rows)
}

/// The choice that hands the item over: one that says so, else a lone choice that isn't a goodbye.
fn pick(rows: &[Row]) -> Option<Row> {
    let rows: Vec<&Row> = rows.iter().filter(|r| fold(&r.0).len() >= 3).collect();
    let lone = || (rows.len() == 1 && !has(&rows[0].0, &BYE_WORDS)).then(|| rows[0]);
    rows.iter().find(|r| has(&r.0, &GIVE_WORDS)).copied().or_else(lone).cloned()
}

fn failed(who: &str, step: &str, seen: &str, say: Say, how: Gave) -> Gave {
    game::screenshot("delivery_fail.png"); // newest only
    let word = if how == Gave::Failed { "failed" } else { "unsure" };
    say(&format!("WARN delivery_{word} npc={who} step={step} seen=\"{}\"", head(seen, 160).replace('"', "'")));
    how
}

/// E, then play the talk out: skip its lines, pick the hand-over choice. The delivery only counts once the talk has ended.
fn talk(who: &str, halt: Halt, say: Say) -> R<Gave> {
    let up = |s: &str| has(s, &["skip"]); // "Click to skip." shows the whole time the box is up
    let mut said = None;
    for _ in 0..2 {
        // E once more if no talk opened
        input::interact()?;
        said = wait_for(|| Some(dialogue().0).filter(|s| up(s)), 3.0, halt);
        if said.is_some() || halt() {
            break;
        }
    }
    say(&format!("delivery_tried npc={who}"));
    let Some(mut seen) = said else {
        // walked off the spot, or no E prompt there
        return Ok(if halt() { Gave::No } else { failed(who, "prompt", &dialogue().0, say, Gave::Failed) });
    };
    let (mut last, mut tried, mut gone) = (None, Vec::<String>::new(), 0);
    let end = mono() + TALK_MAX_S * LIMIT.get();
    let list = |rows: &[Row]| rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>().join(" / ");
    while !halt() {
        let (said, rows) = dialogue();
        if !up(&said) {
            gone += 1;
            if gone >= 2 {
                break; // talk over (twice: one bad read isn't the end)
            }
            game::paced(0.3);
            continue;
        }
        gone = 0;
        seen = said.clone();
        if mono() > end {
            return Ok(failed(who, "dialogue", &format!("never ended: {seen}"), say, Gave::Given));
        }
        let steady = last.as_deref() == Some(said.as_str());
        last = Some(said);
        if rows.is_empty() || !steady {
            points::click("dialogueSkipDialogue", 0.3); // choices show once the last line stops typing
            continue;
        }
        let at = pick(&rows);
        let twice = at.as_ref().map_or(true, |a| tried.iter().filter(|t| **t == a.0).count() >= 2);
        if twice {
            // the hand-over picked twice and back again = item missing; anything else (a thank-you) may be done
            let how = if at.is_some() { Gave::Failed } else { Gave::Given };
            failed(who, "dialogue", &format!("{seen} | choices: {}", list(&rows)), say, how);
            if let Some(bye) = rows.iter().find(|r| has(&r.0, &BYE_WORDS)) {
                click((bye.1, bye.2));
            }
            return Ok(how);
        }
        if let Some(a) = at {
            say(&format!("delivery_choice npc={who} picked=\"{}\" of=\"{}\"", a.0, list(&rows)));
            click((a.1, a.2));
            tried.push(a.0);
            game::paced(1.0);
        }
    }
    if halt() {
        return Ok(Gave::No);
    }
    game::paced(1.0);
    let Some(m) = menu(halt) else {
        say(&format!("WARN delivery_unchecked npc={who}"));
        return Ok(Gave::Given);
    };
    if m.done.iter().any(|t| kind(t, "") == Some("delivery")) {
        say(&format!("delivery_done npc={who}"));
        return Ok(Gave::Done);
    }
    Ok(failed(who, "give", &seen, say, Gave::Given)) // talk ended, not ticked: the menu's tick can be missed
}

/// Walk to `who`, talk and hand the item over. Leaves by resetting. `abyssal`: Abyssal Hunter is on, 1.5x as fast.
pub fn deliver(who: &str, halt: Halt, vip: bool, say: Say, abyssal: bool) -> R<Gave> {
    let k = if abyssal { 2.0 / 3.0 } else if vip { 1.0 } else { 1.25 };
    let (route, turn) = match who {
        "Jake" => (legs(k, &JAKE), 1.5),
        "Lime" => (legs(k, &LIME), 0.0),
        "Stella" => (crate::craftpath::walk("stella", vip).clone(), 0.0),
        _ => {
            say(&format!("WARN delivery_skipped npc={who} reason=no_walk"));
            return Ok(Gave::No);
        }
    };
    if !squared(halt, false)? {
        return Ok(Gave::No);
    }
    game::paced(0.5);
    if !fishing::walk(&route, halt)? {
        return Ok(Gave::No);
    }
    game::paced(0.5);
    if turn > 0.0 {
        turn_once(turn, say);
    }
    let how = talk(who, halt, say)?;
    if halt() {
        return Ok(Gave::No);
    }
    fishing::respawn(halt)?;
    Ok(if how == Gave::No { Gave::Failed } else { how })
}

// ================================================================ Player Hunt
const PUBLIC: &str = "https://www.roblox.com/games/15532962292";
const SKILL_VK: [u16; 8] = [0x51, 0x45, 0x46, 0x56, 0x52, 0x54, 0x5A, 0x58]; // Q E F V R T Z X
const HUNT_MIN: f64 = 30.0; // in all, then back to the private server
const SERVER_MIN: f64 = 5.0; // per public server: no kill in that time = hop to another
const HUNT_LOOK_S: f64 = 30.0;

fn row(rows: &[Row], words: &[&str]) -> Option<Row> {
    rows.iter().find(|r| has(&r.0, words)).cloned()
}

/// Menu, Settings, Miscellaneous: tick PVP Mode if it's empty, then shut Settings. True once it's ticked.
fn pvp_on(halt: Halt, say: Say) -> bool {
    let Some((c, i)) = sides().filter(|_| !halt()) else { return false };
    let d = i.1 - c.1;
    let (x0, y0, x1, y1) = game::client_box(game::ALL);
    let (w, h) = ((x1 - x0) as f64, (y1 - y0) as f64);
    let centre = || read_box(game::client_box((0.25, 0.2, 0.75, 0.75)));
    click(((i.0 + i.2) / 2, (i.1 + i.3) / 2 + 3 * d)); // Menu: 3 below Inventory
    game::paced(1.2);
    let Some(r) = row(&centre(), &["settings"]) else {
        say("WARN pvp_no_settings");
        return false;
    };
    click((r.1, r.2));
    game::paced(1.2);
    let rows = centre();
    let title = row(&rows, &["settings"]);
    if let Some(t) = row(&rows, &["miscellaneous", "miscel"]) {
        click((t.1, t.2));
        game::paced(1.0);
    }
    let pvp = row(&centre(), &["pvp mode", "pvp"]);
    let at = |f: f64| (x0 as f64 + w / 2.0 + f * h) as i32;
    let mut ok = false;
    if let Some(p) = &pvp {
        // tick box spot measured at 2560x1440 (panel scales with height)
        let (bx, by, r) = (at(-0.0278), p.2, (0.0105 * h) as i32);
        let tick = || white((bx - r, by - r, bx + r, by + r));
        ok = tick();
        if !ok && !halt() {
            click((bx, by));
            game::paced(0.8);
            ok = tick();
            say(&format!("pvp_turned_on ok={ok}"));
        }
    }
    say(&format!("pvp_check pvp={} on={ok}", pvp.is_some()));
    if let Some(t) = title {
        click((at(0.335), t.2)); // Settings' X: right end of its title bar
        game::paced(0.6);
    }
    ok
}

pub fn kills(p: Option<(u64, u64)>) -> String {
    p.filter(|p| p.1 > 0).map_or(String::new(), |p| format!(" ({} of {} kills)", p.0, p.1))
}
fn shown(p: Option<(u64, u64)>) -> String {
    p.map_or("None".into(), |p| format!("{}/{}", p.0, p.1))
}

/// Player Hunt: a public server, the aura on, skill keys pressed over and over while the camera sweeps round. Stops when the
/// Quests menu shows it done, or on a quest dot the menu can't explain ("dot": the board is checked). Every SERVER_MIN with
/// no kill it hops to another public server. Then back to the private server, unless stopped. `news` gets the start and
/// every stay or hop. Returns done, dot, timeout, stopped or join_failed.
pub fn hunt_players(halt: Halt, aura: &str, private: &str, say: Say, news: &dyn Fn(&str, &str)) -> &'static str {
    *LAST_HUNT.lock() = Hunt { servers: 0, progress: None, back: private.is_empty() };
    IN_PUBLIC.set(true);
    let why = hunt(halt, aura, say, news).unwrap_or_else(|e| {
        say(&format!("WARN hunt_error msg=\"{e}\""));
        "stopped"
    });
    input::release_all(true);
    say(&format!("hunt_end reason={why}"));
    *LAST_SHOT.lock() = game::shot_png(); // before leaving the public server
    if !private.is_empty() {
        for go in 1..=3 {
            if halt() {
                break; // Stop: no more server switches
            }
            let a = game::Rejoin {
                link: private,
                browser: cfg::on("rejoin_browser"),
                frozen: Some("back to the private server".into()),
                join_s: game::JOIN_S,
            };
            if game::rejoin(a, say, halt) {
                LAST_HUNT.lock().back = true;
                break;
            }
            say(&format!("WARN hunt_private_rejoin_failed attempt={go}/3"));
        }
    }
    IN_PUBLIC.set(false); // only once back in the private server
    why
}

fn hunt(halt: Halt, aura: &str, say: Say, news: &dyn Fn(&str, &str)) -> R<&'static str> {
    let (end, mut worn) = (mono() + HUNT_MIN * 60.0, false);
    while !halt() {
        if mono() >= end {
            return Ok("timeout");
        }
        let a = game::Rejoin { link: PUBLIC, browser: false, frozen: Some("server switch".into()), join_s: game::JOIN_S };
        if !game::rejoin(a, say, halt) {
            say("WARN hunt_join_failed");
            return Ok(if halt() { "stopped" } else { "join_failed" });
        }
        game::paced(3.0);
        if !aura.is_empty() && !worn {
            worn = equip::equip(aura, halt, say, &|_| false, &|_| None)?;
            if !worn {
                say(&format!("WARN hunt_aura_not_equipped aura=\"{aura}\""));
            }
        }
        pvp_on(halt, say);
        let mut had = hunt_progress(halt);
        let servers = {
            let mut l = LAST_HUNT.lock();
            l.servers += 1;
            l.progress = had.or(l.progress);
            l.servers
        };
        say(&format!("hunt_server progress={}", shown(had)));
        if servers == 1 {
            let wearing = match (aura.is_empty(), worn) {
                (true, _) => String::new(),
                (_, true) => format!(", wearing {aura}"),
                _ => format!(", {aura} could not be put on"),
            };
            news("Player Hunt started", &format!("Joined a public server{wearing}{}", kills(had)));
        }
        if done_by(had) {
            return Ok("done");
        }
        let (mut hop, mut look) = (mono() + SERVER_MIN * 60.0, mono() + HUNT_LOOK_S);
        while !halt() && mono() < end {
            for vk in SKILL_VK {
                input::press_vk(vk, false)?;
                sleep(0.03);
                input::press_vk(vk, true)?;
                sleep(0.05);
            }
            turn_round(0.15); // aim sweeps all the way round every few seconds
            if mono() >= look {
                look = mono() + HUNT_LOOK_S;
                if let Some(m) = if badge() { menu(halt) } else { None } {
                    if m.done.iter().any(|t| kind(t, "") == Some("player")) {
                        return Ok("done");
                    }
                    if m.done.is_empty() {
                        return Ok("dot"); // nothing on the menu explains it = most likely this hunt; the board tells
                    }
                }
            }
            if mono() >= hop {
                // every SERVER_MIN, dot or not: done? then stay or hop
                let now = hunt_progress(halt);
                {
                    let mut l = LAST_HUNT.lock();
                    l.progress = now.or(l.progress);
                }
                if done_by(now) {
                    return Ok("done");
                }
                if matches!((now, had), (Some(n), Some(h)) if n.0 > h.0) {
                    say(&format!("hunt_stays progress={}", shown(now)));
                    news("Player Hunt: staying", &format!("Got kills in this server{}", kills(now)));
                    had = now;
                    hop = mono() + SERVER_MIN * 60.0;
                    continue;
                }
                say(&format!("hunt_hops progress={}", shown(now)));
                let text = format!("No kills here in {SERVER_MIN} minutes{}, trying another public server", kills(now));
                news("Player Hunt: new server", &text);
                break;
            }
        }
    }
    Ok("stopped")
}

// ================================================================ a visit
/// Is `now` (the biome the log names) one an open Resonance quest can be offered in?
pub fn waits_for(now: &str) -> bool {
    WAITING.lock().iter().any(|b| grail::biome_is(now, b))
}

fn waiting(open: &[(String, String)], picked: &[String]) {
    let mut w = WAITING.lock();
    w.clear();
    if picked.iter().any(|p| p == "resonance") {
        w.extend(
            open.iter()
                .filter(|(t, task)| kind(t, task) == Some("resonance") && res_wanted(t, task))
                .filter_map(|(t, task)| grail::biome_for(t, task)),
        );
    }
}

/// Walk to the board and work it. The counts (None if it never opened) and the open quests [(title, task line)] read after.
/// Stays put when nothing is finished or to drop and every slot is taken, unless told to look.
pub fn visit(halt: Halt, p: &Plan, say: Say) -> R<(Option<Tally>, Vec<(String, String)>)> {
    *LAST_SHOT.lock() = None;
    *LAST_DONE.lock() = Done::default();
    let look = p.look || OWED.on() || badge(); // the menu read below clears the dot
    let read = menu(halt);
    let known = read.is_some();
    let m = read.unwrap_or(Menu { taken: 0, done: vec![], open: vec![], rows: vec![] });
    if known {
        waiting(&m.open, &p.picked);
    }
    say(&format!("quest_menu active={} finished=\"{}\" look={look}", m.taken, m.done.join(", ")));
    if known && m.taken == 0 {
        // what it saw, for reports of quests never done
        let rows = m.rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>().join(" | ");
        say(&format!("DEBUG quest_menu_rows rows=\"{}\"", head(&rows, 400)));
    }
    if m.done.is_empty() && p.drop.is_empty() && !look && m.taken >= MAX_ACTIVE {
        return Ok((Some(Tally { active: m.taken, ..Default::default() }), m.open));
    }
    OWED.set(true);
    if !WAITING.lock().is_empty() && waits_for(&grail::current_biome()) {
        say("quest_board_later reason=resonance_biome"); // the Grail first: a short biome ends during a board visit
        return Ok((None, m.open));
    }
    let route = legs(if p.vip { 1.0 } else { 1.25 }, &BOARD);
    let mut got = None;
    for go in 1..=2 {
        // a walk that went off course is walked once more
        let fresh = p.fresh && go == 1;
        if fresh {
            say("quest_walk reset=skipped why=just_joined");
        }
        if halt() || !squared(halt, fresh)? {
            return Ok((None, m.open));
        }
        game::paced(0.5); // straight after Collection shuts the first key is lost
        if !fishing::walk(&route, halt)? {
            return Ok((None, m.open));
        }
        game::paced(0.5);
        turn_once(TURN_S, say); // walked in backwards: the board is behind the camera
        for press in 1..=3 {
            input::interact()?;
            say(&format!("quest_board_e press={press}/3"));
            if wait_for(|| is_open().then_some(()), OPEN_S, halt).is_some() {
                got = Some(board(halt, p, say, m.taken, m.done.clone(), look));
                break;
            }
        }
        if got.is_some() {
            break;
        }
        game::screenshot("quest_board_missed.png");
        say(&format!("WARN quest_board_missed attempt={go}/2"));
    }
    OWED.set(got.is_none());
    if got.is_some() || is_open() {
        if got.map_or(false, |g| g.claimed > 0) {
            *LAST_SHOT.lock() = game::shot_png();
        }
        let (x0, y0, x1, y1) = game::client_box(game::ALL);
        click(((x0 + x1) / 2, (y0 as f64 + 0.87 * (y1 - y0) as f64) as i32));
        game::paced(1.0);
    }
    let after = menu(halt); // also clears the dot an accept leaves
    if let Some(a) = &after {
        waiting(&a.open, &p.picked);
    }
    if let Some(g) = got.as_mut() {
        g.active = after.as_ref().map_or(g.active.max(0), |a| a.taken); // the menu's own count, not a sum on a misread start
    }
    Ok((got, after.map_or(m.open, |a| a.open)))
}
