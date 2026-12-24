//! Memory Match at its stand: open it with E, play every pair from memory, or read how long until it's back.
use crate::crafter::{self, fit};
use crate::game::{self, Rect, LIMIT};
use crate::img::{median, Rgb};
use crate::log::APP_DIR;
use crate::selector::{squash, wait_for};
use crate::util::{local, mono, now, Halt, Say, R};
use crate::{difflib, input, ocr};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

const OPEN_S: f64 = 4.0;
const START_WAIT_S: f64 = 2.0; // Start is dead for 1 s; 1 s spare
const START_S: f64 = 10.0;
const STILL_S: f64 = 1.0; // backs still = curtain gone
const FLIP_S: f64 = 3.0; // else the click was lost
const SETTLE_S: f64 = 2.5;
const SHOWN_S: f64 = 0.6;
const FADE_S: f64 = 0.65; // the white flash fades with it
const READ_S: f64 = 1.0; // flash can still fade at 0.75 s, gone by ~0.8 s
const BLANK_S: f64 = 4.0; // picture not loaded yet (new account)
const TURN_S: f64 = 8.0;
const END_S: f64 = 10.0;
const GAME_S: f64 = 300.0; // a good game takes ~90 s
const TRIES: usize = 3;
const FLIPS: usize = 5;
const STEP: f64 = 0.15;
const CARDS: usize = 20;
const CHANCES: usize = 10; // every pair turned costs one, matched or not
const SIZE: usize = 64;
const INK: i32 = 40;
const BACK: f64 = 0.03; // changed share: still its back
const SAME: f64 = 0.015; // same item and amount
const HELD: f64 = 0.01; // card held still
const PICTURE: f64 = 0.1; // same picture at another size (~0.05)
const TINT: f64 = 10.0; // middle colour: same item within 6, others 16+
const GREEN: f64 = 50.0; // green over red and blue = matched
const CUT: usize = 50; // the amount sits below this row (0.79 of the card)
const TOP: usize = SIZE / 10;

#[derive(Default, Clone)]
pub struct Last {
    /// End screen PNG.
    pub shot: Option<Vec<u8>>,
    /// "Item xN" per matched pair.
    pub won: Vec<String>,
    /// Why it stopped: all, halt, time, chances, turns or turn_failed.
    pub why: &'static str,
    /// Cards seen that are on the skip list.
    pub skipped: usize,
}
pub static LAST: LazyLock<Mutex<Last>> = LazyLock::new(Default::default);

include!("memory_items.rs"); // ITEMS: [(name, png bytes)]

pub fn rewards() -> impl Iterator<Item = &'static str> {
    ITEMS.iter().map(|i| i.0)
}
pub fn picture(name: &str) -> Option<&'static [u8]> {
    ITEMS.iter().find(|i| i.0 == name).map(|i| i.1)
}

/// The cards, Close, Start and the warning's X, from the client size.
struct Layout {
    cards: Vec<Rect>,
    close: Rect,
    start: Rect,
    shut: (i32, i32),
}

fn layout() -> Layout {
    let (l, t, r, b) = game::client_box(game::ALL);
    let (l, t, w, h) = (l as f64, t as f64, (r - l) as f64, (b - t) as f64);
    let n = |v: f64| v.round() as i32;
    let (mw, mh) = fit(0.5 * w, 0.5 * h, 1.4);
    let (mx, my) = (l + (w - mw) / 2.0, t + (h - mh) / 2.0);
    let (gx, gy, gw, gh) = (mx + 0.245 * mw, my + 0.09 * mh, 0.75 * mw, 0.9 * mh); // 5 x 4 cards
    let (cw, ch) = (0.199 * gw, 0.25 * gh);
    let (iw, ih) = (n(0.76 * cw), n(0.76 * ch)); // inside the edge, amount included
    let cards = (0..CARDS)
        .map(|i| {
            let (x, y) = (n(gx + ((i / 4) as f64 + 0.12) * cw), n(gy + ((i % 4) as f64 + 0.12) * ch));
            (x, y, x + iw, y + ih)
        })
        .collect();
    let (ww, wh) = fit(0.3 * w, 0.3 * h, 3.0); // the "Start Memory Match?" window
    let (wx, wy) = (l + (w - ww) / 2.0, t + (h - wh) / 2.0);
    Layout {
        cards,
        close: (n(mx + 0.35 * mw), n(my + 1.02 * mh), n(mx + 0.65 * mw), n(my + 1.09 * mh)),
        start: (n(wx + 0.02 * ww), n(wy + 0.8 * wh), n(wx + 0.98 * ww), n(wy + 0.95 * wh)),
        shut: (n(wx + 0.994 * ww - 0.06 * wh), n(wy + 0.06 * wh)),
    }
}

fn mid(b: Rect) -> (i32, i32) {
    ((b.0 + b.2) / 2, (b.1 + b.3) / 2)
}
fn click(at: (i32, i32)) -> bool {
    input::click(at.0, at.1, false)
}

/// Seconds in "Available after 05h 12m Left", or None. OCR reads 0 as O in this font.
fn wait_left(text: &str) -> Option<f64> {
    let t = crate::fre!(r"(?<=\d)o|o(?=\d)").replace_all(text, "0").to_string();
    let unit = |u: &str| if u == "h" { 3600.0 } else if u == "m" { 60.0 } else { 1.0 };
    let s: f64 = re!(r"(\d+)\s*([hms])").captures_iter(&t).map(|m| m[1].parse::<f64>().unwrap_or(0.0) * unit(&m[2])).sum();
    (s > 0.0).then_some(s)
}

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Ready,
    Wait(Option<f64>), // time unread: None
}

fn screen() -> Option<Screen> {
    let text = crafter::text_in(layout().start).to_lowercase();
    let s = squash(&text);
    let like = |a: &str, b: &str| difflib::ratio(a, b) >= 0.7;
    let (first, last) = (&s[..s.len().min(14)], &s[s.len().saturating_sub(5)..]);
    if like(&s, "startmemorymatch") || like(first, "availableafter") && like(last, "ready") {
        return Some(Screen::Ready); // timer ran out: still playable
    }
    (like(first, "availableafter") || s.ends_with("left")).then(|| Screen::Wait(wait_left(&text)))
}

// ================================================================ comparing cards
type Tint = Vec<[f64; 3]>;

fn small(img: &Rgb) -> Rgb {
    if img.is_empty() {
        return Rgb::new(SIZE, SIZE);
    }
    img.area(SIZE, SIZE).blur5() // cards sit at fractions of a pixel
}

fn apart(p: [u8; 3], q: [u8; 3]) -> i32 {
    (0..3).map(|i| (p[i] as i32 - q[i] as i32).abs()).max().unwrap_or(0)
}

/// Share of pixels (rows y0..y1) where some colour moved more than INK, `b` slid by (dx, dy).
fn moved_at(a: &Rgb, b: &Rgb, (y0, y1): (usize, usize), dx: i32, dy: i32) -> f64 {
    let (h, w) = ((y1 - y0) as i32, a.w as i32);
    let mut n = 0;
    for y in dy.max(0)..h + dy.min(0) {
        for x in dx.max(0)..w + dx.min(0) {
            let (p, q) = (a.px(x as usize, y0 + y as usize), b.px((x - dx) as usize, y0 + (y - dy) as usize));
            n += (apart(p, q) > INK) as i32;
        }
    }
    n as f64 / ((h - dy.abs()) * (w - dx.abs())) as f64
}
fn moved(a: &Rgb, b: &Rgb) -> f64 {
    moved_at(a, b, (0, SIZE), 0, 0)
}
/// The best of a pixel's slide either way (cards sit at fractions of a pixel).
fn off(a: &Rgb, b: &Rgb, rows: (usize, usize)) -> f64 {
    (-1..=1).flat_map(|y| (-1..=1).map(move |x| (x, y))).map(|(x, y)| moved_at(a, b, rows, x, y)).fold(1.0, f64::min)
}
fn near(a: &Rgb, b: &Rgb, limit: f64) -> bool {
    let rough = moved(a, b);
    rough < limit || rough < 5.0 * limit && off(a, b, (0, SIZE)) < limit
}
/// Mean difference on a sparse grid: a quick no.
fn sparse(a: &Rgb, b: &Rgb, (y0, y1): (usize, usize)) -> f64 {
    let (mut sum, mut n) = (0, 0);
    for y in (y0 + 4..y1).step_by(8) {
        for x in (4..a.w).step_by(8) {
            let (p, q) = (a.px(x, y), b.px(x, y));
            sum += (0..3).map(|i| (p[i] as i32 - q[i] as i32).abs()).sum::<i32>();
            n += 3;
        }
    }
    sum as f64 / n.max(1) as f64
}
fn same_look(a: &Rgb, b: &Rgb) -> bool {
    sparse(a, b, (0, SIZE)) <= 20.0 && off(a, b, (0, CUT)) < SAME && off(a, b, (CUT, SIZE)) < SAME
}
/// Same reward picture, whatever the amount; the top band is left out (the matched cover's corners).
fn same_picture(a: &Rgb, b: &Rgb) -> bool {
    sparse(a, b, (TOP, CUT)) <= 40.0 && off(a, b, (TOP, CUT)) < PICTURE
}

/// Middle colour of a card, unblurred: tells apart potions that only differ in tint.
fn tint(raw: &Rgb) -> Tint {
    let s = raw.area(50, 50).crop(19, 21, 31, 31);
    let px: Vec<[f64; 3]> = s.pixels().map(|p| p.map(|v| v as f64)).collect();
    if px.is_empty() {
        return vec![[0.0; 3]];
    }
    let mid = [0, 1, 2].map(|i| median(&mut px.iter().map(|p| p[i]).collect::<Vec<_>>()));
    let far = px.iter().filter(|p| (0..3).any(|i| (p[i] - mid[i]).abs() > 30.0)).count();
    if (far as f64) < 0.1 * px.len() as f64 {
        return vec![mid]; // potions: one even colour
    }
    // edges move with the card, so also the brightest quarter
    let sum = |p: &[f64; 3]| p.iter().sum::<f64>();
    let cut = crafter::upper_quarter(&mut px.iter().map(sum).collect::<Vec<_>>());
    let top: Vec<&[f64; 3]> = px.iter().filter(|p| sum(p) >= cut).collect();
    vec![mid, [0, 1, 2].map(|i| top.iter().map(|p| p[i]).sum::<f64>() / top.len() as f64)]
}
fn same_tint(a: &Tint, b: &Tint, most: f64) -> bool {
    a.iter().zip(b).any(|(p, q)| (0..3).all(|i| (p[i] - q[i]).abs() <= most))
}

/// The "x200" under a card, read; None if unreadable. Small cards need the black edge and the blow-up.
fn amount(raw: &Rgb) -> Option<u64> {
    for (tall, top) in [(40, 0.74), (72, 0.76)] {
        let s = raw.crop(0, (top * raw.h as f64) as i32, raw.w as i32, raw.h as i32);
        let mut p = Rgb::new(s.w + 16, s.h + 16);
        for y in 0..s.h {
            let i = ((y + 8) * p.w + 8) * 3;
            p.data[i..i + s.w * 3].copy_from_slice(&s.data[y * s.w * 3..(y + 1) * s.w * 3]);
        }
        let img = p.lanczos((p.w * tall / p.h).max(1), tall);
        let text = ocr::text(&img).replace(['o', 'O'], "0").replace(['l', 'I'], "1");
        if let Some(m) = re!(r"\d[\d,]*").find(&text) {
            return m.as_str().replace(',', "").parse().ok();
        }
    }
    None
}

/// Look and tint of every known reward picture.
static LOOKS: LazyLock<Vec<(&'static str, Rgb, Tint)>> = LazyLock::new(|| {
    ITEMS.iter().filter_map(|(n, b)| Rgb::from_png(b).map(|r| (*n, small(&r), tint(&r)))).collect()
});

/// The known reward whose picture (colour left out) a card is closest to, or None if none is close.
fn kind(look: &Rgb) -> Option<&'static Rgb> {
    let best = LOOKS.iter().map(|k| (off(look, &k.1, (TOP, CUT)), &k.1)).min_by(|a, b| a.0.total_cmp(&b.0))?;
    (best.0 < PICTURE).then_some(best.1)
}
/// Their closest known rewards are clearly different pictures.
fn unlike(a: &Rgb, b: &Rgb) -> bool {
    match (kind(a), kind(b)) {
        (Some(x), Some(y)) if !std::ptr::eq(x, y) => off(x, y, (TOP, CUT)) > PICTURE / 2.0,
        _ => false,
    }
}
/// The one known reward whose picture and colour this card matches, or None.
fn name_of(look: &Rgb, t: &Tint) -> Option<&'static str> {
    let mut hits = LOOKS.iter().filter(|k| same_picture(&k.1, look) && same_tint(&k.2, t, TINT));
    let one = hits.next()?;
    if hits.next().is_some() { None } else { Some(one.0) }
}

/// Save a picture to the mismatch folder, keeping only the newest 30.
fn keep(name: &str, img: &Rgb) {
    let dir = APP_DIR.join("memory mismatches");
    let _ = std::fs::create_dir_all(&dir);
    let c = local(now());
    let stamp = format!("{:04}{:02}{:02}_{:02}{:02}{:02}_", c.0, c.1, c.2, c.3, c.4, c.5);
    if let Some(png) = img.png() {
        let _ = std::fs::write(dir.join(stamp + name), png);
    }
    let mut all: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.retain(|p| p.extension().map_or(false, |e| e == "png"));
    all.sort();
    for old in all.iter().rev().skip(30) {
        let _ = std::fs::remove_file(old);
    }
}

/// (look, tint) of a face up card just grabbed, or None if it's mid-turn, green or changed since `face`.
fn face_of(raw: &Rgb, face: &Rgb) -> Option<(Rgb, Tint)> {
    let look = small(raw);
    if green(&look) || !same_picture(&look, face) || look.share(|p| crate::img::min3(p) > 230) > 0.5 {
        return None; // the last one is the white flash of a turn
    }
    Some((look, tint(raw)))
}

/// Only the amount shows: the picture hasn't loaded yet (new account). Real pictures ink 2.5%+ of the card.
fn blank(look: &Rgb) -> bool {
    let pic = look.crop(0, TOP as i32, look.w as i32, CUT as i32);
    let m = [0, 1, 2].map(|i| median(&mut pic.pixels().map(|p| p[i] as f64).collect::<Vec<_>>()) as u8);
    pic.share(|p| apart(p, m) > INK) < 0.01
}

/// The matched cover: green over the card's top corners, where no picture reaches.
fn green(look: &Rgb) -> bool {
    let (mut c, mut n) = ([0.0; 3], 0.0);
    for y in 0..TOP {
        for x in (0..TOP).chain(look.w - TOP..look.w) {
            let p = look.px(x, y);
            (0..3).for_each(|i| c[i] += p[i] as f64);
            n += 1.0;
        }
    }
    (c[1] - f64::max(c[0], c[2])) / n > GREEN
}

fn red(b: Rect) -> bool {
    let img = game::grab(b);
    !img.is_empty() && img.share(|p| p[0] > 180 && p[1] < 120 && p[2] < 120) > 0.02
}

/// Press Close on a Memory Match board left up (red, and it reads Close). True if there was one.
pub fn shut_board() -> bool {
    let b = layout().close;
    if !red(b) || !game::fuzzy_has(&ocr::text(&game::grab(b)), "close") {
        return false;
    }
    for _ in 0..3 {
        click(mid(b));
        game::paced(0.5);
        if !red(b) {
            break;
        }
    }
    true
}

// ================================================================ one game
struct Board<'a> {
    halt: Halt<'a>,
    say: Say<'a>,
    skip: Vec<&'static (&'static str, Rgb, Tint)>, // rewards not worth a chance
    boxes: Vec<Rect>,
    close: Rect,
    back: Rgb,
    faces: BTreeMap<usize, Rgb>, // seen and turned back
    done: HashSet<usize>,
    apart: HashSet<(usize, usize)>, // pairs that looked alike but didn't match
    dead: HashSet<usize>,           // cards that wouldn't turn
    memo: HashMap<(usize, usize), bool>,
    retried: bool,
    turns: usize, // each pair uses a chance
    tints: HashMap<usize, Tint>,
    amounts: HashMap<usize, u64>,
    names: HashMap<usize, &'static str>, // known reward it matches
    raws: HashMap<usize, Rgb>,
    missed: bool,
}

impl<'a> Board<'a> {
    fn new(halt: Halt<'a>, say: Say<'a>, skip: &[String]) -> Board<'a> {
        let o = layout();
        Board {
            halt,
            say,
            skip: LOOKS.iter().filter(|l| skip.iter().any(|s| s == l.0)).collect(),
            boxes: o.cards,
            close: o.close,
            back: Rgb::new(SIZE, SIZE),
            faces: Default::default(),
            done: Default::default(),
            apart: Default::default(),
            dead: Default::default(),
            memo: Default::default(),
            retried: false,
            turns: 0,
            tints: Default::default(),
            amounts: Default::default(),
            names: Default::default(),
            raws: Default::default(),
            missed: false,
        }
    }
    fn look(&self, i: usize) -> Rgb {
        small(&game::grab(self.boxes[i]))
    }
    fn down(&self, look: &Rgb) -> bool {
        near(look, &self.back, BACK)
    }
    fn wait(&self, s: f64) -> bool {
        game::paced(s);
        !(self.halt)()
    }

    /// Wait for every card face down and still.
    fn ready(&mut self) -> bool {
        let end = mono() + START_S * LIMIT.get();
        let (mut since, mut last): (Option<f64>, Option<Rgb>) = (None, None);
        while mono() < end && self.wait(0.5) {
            let looks: Vec<Rgb> = (0..CARDS).map(|i| self.look(i)).collect();
            let mut back = Rgb::new(SIZE, SIZE);
            for (i, v) in back.data.iter_mut().enumerate() {
                let mut col: Vec<u8> = looks.iter().map(|l| l.data[i]).collect();
                col.sort_unstable();
                *v = ((col[CARDS / 2 - 1] as u16 + col[CARDS / 2] as u16) / 2) as u8;
            }
            if looks.iter().all(|x| near(x, &back, BACK)) && last.as_ref().map_or(false, |l| moved(&back, l) < HELD) {
                if mono() - *since.get_or_insert_with(mono) >= STILL_S {
                    self.back = back;
                    return true;
                }
            } else {
                since = None;
            }
            last = Some(back);
        }
        false
    }

    /// Every card face up: all matched, or the chances ran out and the rest turned over.
    fn over(&self) -> bool {
        !(0..CARDS).any(|i| self.down(&self.look(i)))
    }

    /// Click a face-down card and read its face once still. None if it never turned or didn't hold.
    fn flip(&mut self, i: usize) -> Option<Rgb> {
        for go in 1..=FLIPS {
            click(mid(self.boxes[i]));
            let (end, mut open) = (mono() + FLIP_S * LIMIT.get(), true);
            while self.down(&self.look(i)) {
                if mono() > end || !self.wait(STEP) {
                    open = false;
                    break;
                }
            }
            if open {
                let opened = mono();
                let face = self.settle(i)?;
                if self.down(&face) {
                    return Some(face);
                }
                return Some(self.read(i, &face, opened).unwrap_or(face));
            }
            if (self.halt)() {
                return None;
            }
            (self.say)(&format!("WARN card_no_turn card={} attempt={go}/{FLIPS}", i + 1));
        }
        None
    }

    /// Look of a face up card once its white flash has faded: 0.1 s apart until two reads agree, longer while the picture
    /// loads. Or None.
    fn read(&mut self, i: usize, face: &Rgb, opened: f64) -> Option<Rgb> {
        while mono() < opened + FADE_S {
            if !self.wait(0.05) {
                return None;
            }
        }
        let (start, mut last, mut face): (f64, Option<Tint>, Rgb) = (mono(), None, face.clone());
        loop {
            let raw = game::grab(self.boxes[i]);
            let now = small(&raw);
            if self.down(&now) {
                return None;
            }
            let item = face_of(&raw, &face);
            let empty = item.as_ref().map_or(false, |x| blank(&x.0));
            if let (Some((look, t)), Some(l), false) = (&item, &last, empty) {
                if same_tint(l, t, TINT / 3.0) {
                    if let Some(n) = amount(&raw) {
                        self.amounts.insert(i, n);
                    }
                    if let Some(n) = name_of(look, t) {
                        self.names.insert(i, n);
                    }
                    self.tints.insert(i, t.clone());
                    self.raws.insert(i, raw);
                    return item.map(|x| x.0);
                }
            }
            if mono() > start + if empty { BLANK_S } else { READ_S } || !self.wait(0.1) {
                return None;
            }
            face = now; // flash fading or picture loading: compare with this next
            last = item.filter(|_| !empty).map(|x| x.1);
        }
    }

    fn settle(&self, i: usize) -> Option<Rgb> {
        let (start, mut prev) = (mono(), self.look(i));
        while mono() < start + SETTLE_S * LIMIT.get() && self.wait(0.1) {
            let now = self.look(i);
            if self.down(&now) {
                return (mono() - start >= SHOWN_S).then_some(prev); // wrong pair already turning back
            }
            if moved(&prev, &now) < HELD {
                return Some(now);
            }
            prev = now;
        }
        None
    }

    /// True if a and b matched (they go green), False if they turned back, None if neither in time.
    fn verdict(&self, a: usize, fa: &Rgb, b: usize, fb: Option<&Rgb>) -> Option<bool> {
        let end = mono() + TURN_S * LIMIT.get();
        while mono() < end && self.wait(STEP) {
            let (la, lb) = (self.look(a), self.look(b));
            if self.down(&la) && self.down(&lb) {
                return Some(false);
            }
            if green(&la) && !green(fa) || fb.map_or(false, |f| green(&lb) && !green(f)) {
                return Some(true); // green that wasn't in its picture
            }
        }
        None
    }

    /// Same reward: item first (picture and colour), then amount (numbers if both read, else pictures).
    fn same(&self, fa: &Rgb, a: usize, fb: &Rgb, b: usize) -> bool {
        if blank(fa) || blank(fb) {
            return false;
        }
        if let (Some(x), Some(y)) = (self.names.get(&a), self.names.get(&b)) {
            if x != y {
                return false; // each matched a different known reward picture
            }
        }
        if unlike(fa, fb) || !same_picture(fa, fb) {
            return false;
        }
        let tints = match (self.tints.get(&a), self.tints.get(&b)) {
            (Some(x), Some(y)) => same_tint(x, y, TINT),
            _ => same_tint(&tint(fa), &tint(fb), 1.5 * TINT), // pictures blur colour: same item within 9, others 17+
        };
        tints
            && match (self.amounts.get(&a), self.amounts.get(&b)) {
                (Some(x), Some(y)) => x == y,
                _ => same_look(fa, fb),
            }
    }

    fn free(&self, k: usize) -> bool {
        !self.done.contains(&k) && !self.dead.contains(&k)
    }
    fn twin(&self, face: &Rgb, i: usize) -> Option<usize> {
        self.faces
            .iter()
            .find(|(k, f)| **k != i && self.free(**k) && !self.apart.contains(&(**k, i)) && self.same(f, **k, face, i))
            .map(|(k, _)| *k)
    }
    /// A skipped reward: never paired on purpose, last chance or not.
    fn useless(&self, face: &Rgb, i: usize) -> bool {
        self.skip.iter().any(|s| same_picture(face, &s.1) && self.tints.get(&i).map_or(true, |t| same_tint(t, &s.2, TINT)))
    }
    fn shown(&self, k: usize) -> String {
        format!("card {} x{}", k + 1, self.amounts.get(&k).map_or("?".into(), |n| n.to_string()))
    }

    /// One pair. False when there's nothing left to try.
    fn turn(&mut self) -> bool {
        let known: Vec<usize> = self.faces.keys().copied().filter(|k| self.free(*k)).collect();
        // a wrong pair can end the game: sure pairs (one known reward) first, then the biggest
        let mut pair: Option<((bool, u64), usize, usize)> = None;
        for (n, &i) in known.iter().enumerate() {
            for &j in &known[n + 1..] {
                let alike = match self.memo.get(&(i, j)) {
                    Some(v) => *v,
                    None => {
                        let v = !self.apart.contains(&(i, j)) && self.same(&self.faces[&i], i, &self.faces[&j], j);
                        self.memo.insert((i, j), v);
                        v
                    }
                };
                if alike && !self.useless(&self.faces[&i], i) {
                    let sure = self.names.contains_key(&i) && self.names.get(&i) == self.names.get(&j);
                    let size = self.amounts.get(&i).or(self.amounts.get(&j)).copied().unwrap_or(0);
                    if pair.map_or(true, |p| (sure, size) > p.0) {
                        pair = Some(((sure, size), i, j));
                    }
                }
            }
        }
        let fresh: Vec<usize> = (0..CARDS).filter(|k| !self.faces.contains_key(k) && self.free(*k)).collect();
        let a = match pair {
            Some((_, a, _)) => a,
            None => match fresh.first().or(known.first()) {
                Some(a) => *a,
                None if self.dead.is_empty() || self.retried => {
                    (self.say)(&format!("WARN turn_failed why=no_cards_left dead={}", self.dead.len()));
                    return false;
                }
                None => {
                    self.dead.clear();
                    self.retried = true;
                    return true;
                }
            },
        };
        let Some(fa) = self.flip(a) else {
            self.dead.insert(a);
            return !(self.halt)();
        };
        let b = if let Some((_, _, b)) = pair {
            b
        } else {
            let twin = if self.useless(&fa, a) { None } else { self.twin(&fa, a) };
            let picked = twin.or_else(|| {
                // a skipped reward's twin is left alone
                fresh
                    .iter()
                    .copied()
                    .find(|k| *k != a)
                    .or_else(|| known.iter().copied().find(|k| *k != a && !self.same(&self.faces[k], *k, &fa, a)))
                    .or_else(|| {
                        let t = self.twin(&fa, a)?;
                        (self.say)(&format!("pair_skipped_last a=\"{}\" b=\"{}\"", self.shown(a), self.shown(t)));
                        Some(t)
                    })
                    .or_else(|| known.iter().copied().find(|k| *k != a)) // only failed look-alikes: play on
            });
            let Some(b) = picked else {
                (self.say)(&format!("WARN turn_failed why=no_second_card a=\"{}\"", self.shown(a)));
                return false;
            };
            b
        };
        let fb = self.flip(b);
        self.turns += 1;
        let alike = |me: &Self| fb.as_ref().map_or(false, |f| me.same(&fa, a, f, b));
        let matched = match self.verdict(a, &fa, b, fb.as_ref()) {
            Some(m) => m,
            None if self.over() => {
                (self.say)(&format!(
                    "WARN turn_failed why=all_face_up_unjudged a=\"{}\" b=\"{}\"",
                    self.shown(a),
                    self.shown(b)
                ));
                return false; // the game may be over
            }
            None => alike(self),
        };
        if matched {
            self.done.extend([a, b]);
            let n = self.amounts.get(&a).or(self.amounts.get(&b));
            let k = self.names.get(&a).or(self.names.get(&b)).copied().unwrap_or("Unknown item");
            LAST.lock().won.push(format!("{k}{}", n.map_or(String::new(), |n| format!(" x{n}"))));
            (self.say)(&format!("pair_matched n={} a=\"{}\" b=\"{}\"", self.done.len() / 2, self.shown(a), self.shown(b)));
            return true;
        }
        if alike(self) {
            self.apart.extend([(a, b), (b, a)]); // alike to us, not to the game
            let known = |k| self.names.get(&k).copied().unwrap_or("None");
            (self.say)(&format!(
                "WARN pair_mismatch a=\"{}\" b=\"{}\" known=\"{}/{}\"",
                self.shown(a),
                self.shown(b),
                known(a),
                known(b)
            ));
            self.missed = true;
            for k in [a, b] {
                if let Some(r) = self.raws.get(&k) {
                    keep(&format!("card{}.png", k + 1), r);
                }
            }
        }
        for (k, f) in [(a, Some(fa)), (b, fb)] {
            if let Some(f) = f {
                self.faces.insert(k, f);
                self.memo.retain(|p, _| p.0 != k && p.1 != k);
            }
        }
        true
    }

    /// Pairs matched, or None if the cards never showed.
    fn play(&mut self) -> Option<usize> {
        if !self.ready() {
            return None;
        }
        let end = mono() + GAME_S * LIMIT.get();
        let mut why = "turns"; // every one of the 4 * CARDS turns used
        for _ in 0..4 * CARDS {
            let stop = if self.done.len() == CARDS {
                Some("all")
            } else if (self.halt)() {
                Some("halt")
            } else if mono() > end {
                Some("time")
            } else if self.turns >= CHANCES {
                Some("chances")
            } else if !self.turn() {
                Some(if (self.halt)() { "halt" } else { "turn_failed" })
            } else {
                None
            };
            if let Some(w) = stop {
                why = w;
                break;
            }
        }
        let mut l = LAST.lock();
        l.why = why;
        l.skipped = self.faces.iter().filter(|(k, f)| !self.done.contains(k) && self.useless(f, **k)).count();
        Some(self.done.len() / 2)
    }

    /// Picture the face-up board, then press Close once it shows. True if it closed.
    fn finish(&self) -> bool {
        let (end, mut shot) = (mono() + END_S * LIMIT.get(), false);
        while mono() < end && self.wait(STEP) {
            if !red(self.close) {
                continue;
            }
            if !shot {
                if !self.over() && mono() < end - 1.0 {
                    continue; // still turning
                }
                game::paced(SHOWN_S);
                let img = game::grab_window();
                LAST.lock().shot = img.png();
                shot = true;
                if self.missed {
                    keep("board.png", &img);
                }
            }
            click(mid(self.close));
            game::paced(0.5);
            if !red(self.close) {
                return true;
            }
        }
        false
    }
}

pub enum Played {
    Pairs(usize),
    /// Seconds until it is back, None if unread.
    Wait(Option<f64>),
    Failed(&'static str),
}

/// At the stand: E and play, avoiding `skip` rewards.
pub fn play(halt: Halt, say: Say, skip: &[String]) -> R<Played> {
    let mut got = None;
    for _ in 0..TRIES {
        input::interact()?;
        got = wait_for(screen, OPEN_S, halt);
        if got.is_some() || halt() {
            break;
        }
    }
    if halt() {
        return Ok(Played::Failed("stopped"));
    }
    let o = layout();
    match got {
        None => return Ok(Played::Failed("the Memory Match window did not open")),
        Some(Screen::Wait(s)) => {
            click(o.shut);
            return Ok(Played::Wait(s));
        }
        Some(Screen::Ready) => {}
    }
    *LAST.lock() = Last::default();
    let mut board = Board::new(halt, say, skip);
    for _ in 0..TRIES {
        game::held(START_WAIT_S);
        click(mid(o.start));
        let pairs = board.play();
        if halt() {
            return Ok(Played::Failed("stopped")); // mid-game: timer read next time
        }
        if let Some(n) = pairs {
            if !board.finish() {
                say("WARN close_missing");
            }
            return Ok(Played::Pairs(n));
        }
        if screen() != Some(Screen::Ready) {
            break;
        }
    }
    click(o.shut);
    Ok(Played::Failed("Start did not bring up the cards"))
}
