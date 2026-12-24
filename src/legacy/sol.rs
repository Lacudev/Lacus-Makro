// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Alt accounts: Strange Controller + Biome Randomizer in each alt window, Play pressed on their title screens, and
//! merchants read from alt chat.
use super::accounts as ma;
use super::{fish, in_window, say, tools, wait, Stop};
use crate::util::{hhmm, mono, now, Flag};
use crate::win::{self, Hwnd};
use crate::{app, biomes, cfg, game, input, ocr, scope};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const IDLE_S: f64 = 2.0; // a pause in your typing first
const CHAT: (f64, f64, f64, f64) = (0.0, 40.0, 460.0, 330.0); // chat box from the client's top left, unscaled
const GONE_S: f64 = 120.0; // an arrival line gone this long: the next is a new visit
const BOTTOM: usize = 3; // chat lines read as new: the newest few

/// (user id, item) -> next use; kept across runs.
static DUE: LazyLock<Mutex<HashMap<(String, &'static str), f64>>> = LazyLock::new(Default::default);
pub static SAID_ITEMS: Mutex<String> = Mutex::new(String::new());
pub static SAID_CHAT: Mutex<String> = Mutex::new(String::new());

fn busy() -> bool {
    app::busy() || input::user_idle_s() < IDLE_S
}

/// Thread body: each alt that's due and not in a held biome gets its items while the main rests.
pub fn items_loop(stop: Stop) {
    while !wait(&stop, 5.0) {
        if cfg::on("multi_sol_items") {
            items_turn(&stop);
        }
    }
}

fn items_turn(stop: &Flag) {
    let skip = cfg::list("multi_sol_skip");
    for (uid, run) in ma::runs() {
        let name = ma::name_of(&uid);
        let due = |t: &&'static str| mono() >= DUE.lock().get(&(uid.clone(), *t)).copied().unwrap_or(0.0);
        let terms: Vec<&'static str> = [game::BR, game::SC].into_iter().filter(due).collect();
        let held = || biomes::one_of(&fish::biome_of(&name), &app::hold_biomes());
        if skip.contains(&uid) || terms.is_empty() || held().is_some() || game::aborted() {
            continue;
        }
        let Some(hwnd) = tools::windows_of(run.pid).first().copied() else { continue };
        while busy() && !stop.on() {
            wait(stop, 0.2);
        }
        if stop.on() {
            return;
        }
        let got = tools::fronted(hwnd, &|| busy() || game::aborted(), || {
            in_window(hwnd, run.pid, || game::item_pass(&say, &terms, &held))
        });
        let Some(got) = got else { continue };
        let used = got.unwrap_or_else(|e| {
            say(&format!("ERROR alt_items_failed name=\"{name}\" msg=\"{e}\""));
            None
        });
        let used = used.unwrap_or_default();
        let cut = held().is_some();
        for t in &terms {
            let next = if used.iter().any(|u| u == t) {
                app::item_every(t) + app::ITEM_SPARE_S
            } else if !cut {
                app::ITEM_RETRY_S
            } else {
                continue; // held ones stay due: used once the biome ends
            };
            DUE.lock().insert((uid.clone(), *t), mono() + next);
        }
        let words = if used.is_empty() { "nothing used".into() } else { used.join(" and ") };
        *SAID_ITEMS.lock() = format!("{name}: {words}");
        say(&format!("alt_items name=\"{name}\" used={used:?}"));
    }
}

/// "Alt: Strange Controller in 12m" for the page.
pub fn due_text() -> String {
    let mut by: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for ((uid, item), at) in DUE.lock().iter() {
        let m = ((at - mono()).max(0.0) / 60.0) as i64;
        by.entry(ma::name_of(uid)).or_default().push(format!("{} in {m}m", crate::util::title_case(item)));
    }
    by.into_iter().map(|(n, v)| format!("{n}: {}", v.join(", "))).collect::<Vec<_>>().join("   ")
}

/// Starts the Play watcher once: every alt showing its title screen gets Play clicked, also before Start.
pub fn play_watch() {
    static ON: Flag = Flag::new(false);
    if ON.swap(true) {
        return;
    }
    std::thread::spawn(|| {
        let mut due: HashMap<String, f64> = HashMap::new();
        loop {
            crate::util::sleep(5.0);
            for (uid, run) in ma::runs() {
                if mono() < due.get(&uid).copied().unwrap_or(0.0) || !ma::same(&run) {
                    continue;
                }
                let Some(hwnd) = tools::windows_of(run.pid).first().copied() else { continue };
                if win::minimised(hwnd) || busy() {
                    continue;
                }
                let at = in_window(hwnd, run.pid, || {
                    // reads only: the window must show, not covered
                    let b = game::client_box(game::PLAY_BOX);
                    if game::window_at((b.0 + b.2) / 2, (b.1 + b.3) / 2) != hwnd { None } else { game::find_play() }
                });
                let Some((x, y)) = at else { continue };
                let ok = tools::fronted(hwnd, &busy, || in_window(hwnd, run.pid, || input::click(x, y, false)));
                due.insert(uid.clone(), mono() + 20.0);
                say(&format!("alt_play_pressed name=\"{}\" ok={}", ma::name_of(&uid), ok == Some(true)));
            }
        }
    });
}

// ---------------------------------------------------------------- chat
#[derive(Default)]
struct Chat {
    turn: usize,
    seen: HashMap<(String, String), f64>,
    ready: HashSet<String>,
    ink: HashMap<Hwnd, (Vec<bool>, Vec<String>)>, // bright pixels and lines of the last read
}

impl Chat {
    /// Text lines in an alt's chat; None when the window is minimised or something covers its chat.
    fn lines(&mut self, hwnd: Hwnd) -> Option<Vec<String>> {
        if win::minimised(hwnd) {
            return None;
        }
        let w = win::window(hwnd);
        let ((x0, y0, cw, ch), s) = (game::client_rect(&w), game::window_scale(&w));
        let at = |v: f64| (v * s) as i32;
        let b = (x0 + at(CHAT.0), y0 + at(CHAT.1), x0 + at(CHAT.2).min(cw), y0 + at(CHAT.3).min(ch));
        if b.2 <= b.0 || b.3 <= b.1 || game::window_at((b.0 + b.2) / 2, (b.1 + b.3) / 2) != hwnd {
            return None;
        }
        let img = game::grab(b);
        // chat text is bright (white or a merchant colour)
        let ink: Vec<bool> = img.data.chunks_exact(3).step_by(4).map(|p| p.iter().any(|v| *v > 200)).collect();
        if let Some((was, lines)) = self.ink.get(&hwnd) {
            let diff = was.iter().zip(&ink).filter(|(a, b)| a != b).count();
            if was.len() == ink.len() && (diff as f64) < 0.002 * ink.len() as f64 {
                return Some(lines.clone()); // no new line since the last read: skip OCR
            }
        }
        let lines = ocr::lines(&img);
        self.ink.insert(hwnd, (ink, lines.clone()));
        Some(lines)
    }

    /// Read one alt's chat (round robin) and pass on a merchant that just arrived there.
    fn turn(&mut self) {
        let runs = ma::runs();
        if runs.is_empty() {
            return;
        }
        let (uid, run) = &runs[self.turn % runs.len()];
        self.turn += 1;
        let Some(hwnd) = tools::windows_of(run.pid).first().copied() else { return };
        let Some(lines) = self.lines(hwnd) else { return };
        let name = ma::name_of(uid);
        let tail = &lines[lines.len().saturating_sub(BOTTOM)..];
        let text = if tail.is_empty() { "chat empty".into() } else { tail.join(" | ") };
        *SAID_CHAT.lock() = format!("{name}: {text}  ({})", hhmm(now()));
        let first = self.ready.insert(uid.clone()); // lines already there at the first read are old
        for who in arrivals(if first { &lines } else { tail }) {
            let was = self.seen.insert((uid.clone(), who.clone()), now());
            if !first && was.map_or(true, |t| now() - t > GONE_S) {
                say(&format!("alt_chat_merchant name=\"{name}\" merchant=\"{who}\""));
                let server = scope::server_of(&name).map_or(String::new(), |s| s.server);
                app::alt_event(&scope::Event { kind: scope::Kind::Merchant, account: name.clone(), server, data: who });
            }
        }
    }
}

/// The merchant a chat line says arrived.
fn arrival(text: &str) -> Option<String> {
    let t = text.to_lowercase().replace(['1', '|'], "i");
    // reads sometimes drop the spaces
    let m = re!(r"(?:^|[^a-z])(mari|jester|rin)\W*(?:has\W*)?ar+iv").captures(&t)?;
    Some(crate::discord::capital(&m[1]))
}

fn arrivals(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in 0..lines.len() {
        // a line can wrap onto the next
        let both = lines[i..(i + 2).min(lines.len())].join(" ");
        if let Some(n) = arrival(&lines[i]).or_else(|| arrival(&both)).filter(|n| !out.contains(n)) {
            out.push(n);
        }
    }
    out
}

pub fn chat_loop(stop: Stop) {
    let mut c = Chat::default();
    while !wait(&stop, 4.0) {
        if cfg::on("multi_sol_chat") {
            c.turn();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chat_arrivals() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(super::arrivals(&v(&["[Merchant]: Mari has arrived on the island"])), ["Mari"]);
        assert_eq!(super::arrivals(&v(&["[Merchant]: Jester has", "arrived on the island"])), ["Jester"]);
        assert!(super::arrivals(&v(&["marijester says hi", "a marina arrived"])).is_empty());
    }
}
