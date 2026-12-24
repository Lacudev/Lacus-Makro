//! Eden: spotting it, walking to it, and the contract.
use crate::img::{best_match, same_score, Gray};
use crate::util::{mono, now, sleep, Halt, R};
use crate::{fishing, game, input, log};

pub const EDEN_POINTS: [(&str, &str); 1] = [("contract", "Eden: Contract button")];
const SHOWS: f64 = 0.75;
const SIGNED: f64 = 0.8;
const SAME: f64 = 0.98; // screen like the last one: not searched again
const LOOK_EVERY_S: f64 = 3.0; // searches are costly; Eden lasts minutes
pub const SETTLE_S: f64 = 25.0; // after Eden shows, before walking
pub const TALK_S: f64 = 5.0; // after E, before the Contract button
const CONTRACT_S: f64 = 50.0; // max wait for the signed contract
pub const COOLDOWN_S: f64 = 60.0; // after Eden, before looking again
pub const RECORD_S: f64 = 60.0;
const COARSE: usize = 4; // first pass on a picture this much smaller

/// Walk from the Portable Crack spawn to Eden (camera squared first).
const PATH: [(f64, bool, &str); 24] = [
    (0.0, true, "s"), (0.17, false, "s"), (0.22, true, "s"), (0.22, true, "d"), (2.57, false, "d"), (4.37, false, "s"),
    (4.42, true, "d"), (4.87, false, "d"), (4.92, true, "d"), (4.92, true, "w"), (7.92, false, "w"), (8.12, true, "w"),
    (9.12, false, "w"), (9.32, true, "w"), (10.32, false, "w"), (10.47, true, "w"), (12.47, false, "w"), (12.47, false, "d"),
    (12.52, true, "s"), (12.82, true, "d"), (12.97, false, "d"), (14.02, true, " "), (14.82, false, " "), (20.17, false, "s"),
];

fn client() -> Gray {
    game::grab_window().gray()
}

fn scaled(t: &Gray, f: f64) -> Gray {
    t.resize(((t.w as f64 * f).round() as usize).max(2), ((t.h as f64 * f).round() as usize).max(2))
}

/// Best score of the picture at 20 sizes from half to one and a half: found small first, then checked whole.
fn best_score(screen: &Gray, pic: &Gray) -> f64 {
    let small = screen.resize(screen.w / COARSE, screen.h / COARSE);
    let mut best = (-1.0f32, 1.0, 0, 0);
    for i in 0..20 {
        let f = 0.5 + i as f64 / 19.0;
        let t = scaled(pic, f / COARSE as f64);
        if t.w > small.w || t.h > small.h {
            continue;
        }
        let (s, x, y) = best_match(&small, &t);
        if s > best.0 {
            best = (s, f, x, y);
        }
    }
    if (best.0 as f64) < SHOWS - 0.15 {
        return best.0 as f64;
    }
    let t = scaled(pic, best.1);
    let (x, y, m) = ((best.2 * COARSE) as i32, (best.3 * COARSE) as i32, 2 * COARSE as i32);
    let part = screen.crop(
        (x - m).max(0),
        (y - m).max(0),
        (x + t.w as i32 + m).min(screen.w as i32),
        (y + t.h as i32 + m).min(screen.h as i32),
    );
    if t.w > part.w || t.h > part.h {
        return best.0 as f64;
    }
    best_match(&part, &t).0 as f64
}

/// Watches for Eden, skipping screens that haven't changed.
pub struct Watcher {
    eden: Gray,
    last: Option<Gray>,
    looked: f64,
}

impl Watcher {
    pub fn new() -> Watcher {
        Watcher { eden: Gray::from_png(include_bytes!("../assets/eden.png")).unwrap_or(Gray::new(1, 1)), last: None, looked: 0.0 }
    }

    pub fn seen(&mut self) -> bool {
        if mono() - self.looked < LOOK_EVERY_S {
            return false;
        }
        self.looked = mono();
        let gray = client();
        let small = gray.resize(64, 64);
        if self.last.as_ref().map_or(false, |l| same_score(&small, l) >= SAME) {
            return false;
        }
        self.last = Some(small);
        best_score(&gray, &self.eden) >= SHOWS
    }
}

pub fn signed(stop: Halt) -> bool {
    let Some(pic) = Gray::from_png(include_bytes!("../assets/contract.png")) else { return false };
    let end = mono() + CONTRACT_S;
    while mono() < end && !stop() {
        let g = client();
        if g.w >= pic.w && g.h >= pic.h && best_match(&g, &pic).0 as f64 >= SIGNED {
            return true;
        }
        sleep(0.5);
    }
    false
}

/// Drag the camera down 250 px.
pub fn tilt() {
    let b = game::client_box((0.5, 0.4, 0.5, 0.4));
    input::glide(b.0, b.1);
    sleep(0.05);
    input::button(true, true);
    for _ in 0..5 {
        input::nudge(0, 50);
        sleep(0.01);
    }
    input::button(true, false);
    sleep(0.5);
}

pub fn walk(stop: Halt) -> R<bool> {
    let route = PATH.iter().map(|(t, down, k)| fishing::Move { t: *t, down: *down, key: k.to_string() }).collect();
    let r = fishing::walk(&route, stop);
    input::release_all(true);
    r
}

/// Record the client to an .avi in the app folder. Never fails loudly.
pub fn record(seconds: f64, stop: Halt) {
    let c = crate::util::local(now());
    let name = format!("eden_{:04}{:02}{:02}_{:02}{:02}{:02}.avi", c.0, c.1, c.2, c.3, c.4, c.5);
    let Ok(mut avi) = crate::avi::Avi::create(&log::APP_DIR.join(name)) else { return };
    let (mut size, mut n, start) = (None, 0u32, mono());
    while mono() < start + seconds && !stop() {
        let t = mono();
        let f = game::grab_window();
        if *size.get_or_insert((f.w, f.h)) == (f.w, f.h) {
            if let Some(j) = crate::clipper::encode(&f) {
                n += avi.frame(&j).is_ok() as u32;
            }
        }
        sleep(0.05 - (mono() - t));
    }
    let (w, h) = size.unwrap_or((2, 2));
    let _ = avi.finish(w, h, (n as f64 / (mono() - start).max(0.1)).max(1.0));
}
