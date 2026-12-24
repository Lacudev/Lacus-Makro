//! The running macro: what all threads share, Start and Stop, the hotkeys, and the watchers next to the main loop (biomes,
//! merchants, the connection, crafted notifications, other accounts). The loop itself is in run.rs.
use crate::clipper::{self, Clipper};
use crate::discord::{self, capital, span, Post, BAD, GOOD, INFO};
use crate::legacy::{self, accounts as ma};
use crate::logs::Watch;
use crate::stats::{self, Stats};
use crate::util::{mono, now, sleep, Af64, Defer, Flag};
use crate::{accounts, biomes, cfg, chalice, crafter, equip, fishing, game, grail, input, logs, merchant, merchant_cache};
use crate::{potions, questboard, run, scope, ui, win};
use biomes::{one_of, pretty};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

pub const NEVER: f64 = f64::INFINITY; // "not due"
pub const ITEM_SPARE_S: f64 = 15.0; // lands just after the cooldown
pub const ITEM_RETRY_S: f64 = 5.0 * 60.0;
pub const ABYSSAL: &str = "Abyssal Hunter"; // worn for walks when "Abyssal for walks" is on
pub const CRAFT_LUCKIES: i64 = 250; // Lucky Potions per Heavenly Potion
pub const CRAFT_SELL_SOON_S: f64 = 3.0 * 60.0; // a sell trip this soon buys the Luckies
const CRAFT_POSTED_S: f64 = 15.0; // same craft as our post
const STALL_S: f64 = 600.0; // loop stuck this long = restart the run
const SLEPT_S: f64 = 60.0; // clock jumped this far = PC slept
const WATCH_EVERY: f64 = 0.5;
const CRASH_WAITS: [f64; 4] = [30.0, 60.0, 120.0, 300.0]; // last one repeats
const JOIN_NONE_S: f64 = 300.0; // "nothing equipped" right after a join = title screen
const EQUIP_GAP_S: f64 = 90.0; // auto roll swaps fast
const MERCHANT_REPEAT_S: f64 = 600.0;
const BLOCK_HOLD_S: f64 = 60.0; // re-blocked sooner = being undone
const BOSS_EARLY_S: f64 = 5.0; // seen just before its biome starts still counts
const BOSS_UNREAD_S: f64 = 60.0; // just joined: wait for the biome
const F2_GRACE_S: f64 = 0.5; // F2 this soon after Start is the same key press, not a stop
const SPEED_NORMAL: f64 = 1.2; // slider 1.0x = old 1.2x

const CACHE_UNREADABLE: &str = "Roblox's cache (rbx-storage.db) could not be read, so merchants and the boss are not seen. Close \
    Roblox, delete the rbx-storage.db files in %LOCALAPPDATA%\\Roblox (Roblox makes them again) and open Roblox normally, not as \
    administrator.";
const STORE_ROBLOX: &str = "Merchant detection reads Roblox's cache (rbx-storage.db), which was not found on this PC. It works \
    with Roblox from roblox.com, Bloxstrap or Fishstrap.\n\nOpen Roblox once, or leave Merchant detection off.";
/// With all of these off only Anti-AFK touches Roblox: no Play, daily, stray-window, points or window-size clicks.
const IDLE_OFF: [&str; 15] = [
    "fish_on", "eden_on", "quest_on", "craft_on", "craft_hp", "memory_on", "fischl_on", "chalice_on", "selector_on", "pop_on",
    "equip_on", "auto_items", "merchant_on", "collect_on", "auto_reconnect",
];

// ================================================================ what the threads share
pub static RUNNING: Flag = Flag::new(false);
pub static RESTING: Flag = Flag::new(false); // main loop napping: alts may take focus
pub static REJOINING: Flag = Flag::new(false);
pub static HUNTING: Flag = Flag::new(false); // Player Hunt wears its own aura
pub static CLOSING: Flag = Flag::new(false);
pub static IDLE_ONLY: Flag = Flag::new(false);
pub static MERCHANTS: Flag = Flag::new(false);
pub static RECONNECT: Flag = Flag::new(false);
pub static PAST_BLOCK: Flag = Flag::new(false); // a real merchant animation got loaded: reopen
pub static CAPTURING: Flag = Flag::new(false); // the clip key box waits for a key
static RESTART: Flag = Flag::new(false);
static AGAIN: Flag = Flag::new(false); // F1 while stopping: start right after
static KEY_STOP: Flag = Flag::new(false);
static BLOCK_ON: Flag = Flag::new(false);

pub static BEAT: Af64 = Af64::new(0.0);
pub static BIOME_AT: Af64 = Af64::new(0.0);
pub static RUN_WALL: Af64 = Af64::new(0.0);
pub static JOINED_AT: Af64 = Af64::new(0.0);
pub static EQUIP_DUE: Af64 = Af64::new(NEVER);
pub static EQUIP_BUSY: Af64 = Af64::new(-1e9); // so our own equip isn't clipped as a roll
pub static ABYSSAL_AT: Af64 = Af64::new(-1e9); // nor the Abyssal swap for a walk
pub static HUNT_END: Af64 = Af64::new(-1e9);
pub static QUEST_DUE: Af64 = Af64::new(NEVER);
static STARTED_AT: Af64 = Af64::new(-1e9);

pub static NEED_REJOIN: Mutex<Option<String>> = Mutex::new(None);
/// The merchant to visit, and when it came.
pub static MERCHANT: Mutex<Option<(String, f64)>> = Mutex::new(None);
pub static MERCHANT_TRIES: AtomicU32 = AtomicU32::new(0);
pub static POP: Mutex<Option<String>> = Mutex::new(None);
/// Potions left after an interrupted pop.
pub static POP_LEFT: Mutex<Option<(String, Vec<(String, u32)>)>> = Mutex::new(None);
static BIOME: Mutex<String> = Mutex::new(String::new());
pub static AURA: Mutex<(String, f64)> = Mutex::new((String::new(), 0.0));
pub static EQUIP_AURA: Mutex<Option<String>> = Mutex::new(None);
static CLIPPER: Mutex<Option<Arc<Clipper>>> = Mutex::new(None);
static CLIP_MIN: AtomicU64 = AtomicU64::new(0);
pub static STATS: Mutex<Option<Stats>> = Mutex::new(None);
pub static WATCH: LazyLock<Mutex<Watch>> = LazyLock::new(|| Mutex::new(Watch::new()));
pub static FISH: Mutex<Option<Arc<fishing::State>>> = Mutex::new(None);
pub static PHASE: Mutex<String> = Mutex::new(String::new());
pub static STOP_WHY: Mutex<String> = Mutex::new(String::new());
/// Why it would not start or gave up, for the bot's status.
pub static GAVE_UP: Mutex<String> = Mutex::new(String::new());
pub static LINK: Mutex<String> = Mutex::new(String::new());
static RUN_THREAD: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
static BIOME_STOP: Mutex<Option<Arc<Flag>>> = Mutex::new(None);
static ALT_STOP: Mutex<Option<Arc<Flag>>> = Mutex::new(None);
static POSTED: LazyLock<Mutex<HashMap<String, f64>>> = LazyLock::new(Default::default); // merchant -> last post
static BOSS: LazyLock<Mutex<HashMap<String, f64>>> = LazyLock::new(Default::default); // boss -> posted if its biome starts by

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    /// To the cauldron once, to turn Heavenly Potion's Auto on.
    Cauldron,
    /// Until a Heavenly Potion is crafted.
    Wait,
    /// Lucky Potions to buy.
    Buy,
}
/// Auto craft and Auto Heavenly Potion, shared with the watcher of crafted notifications.
#[derive(Default)]
pub struct Craft {
    pub list: Vec<String>,
    pub due: Option<f64>,
    /// Re-add everything after it crafts.
    pub again: Option<String>,
    pub stage: Option<Stage>,
    pub at: f64,
    /// The next sell trip should buy the Luckies (the loop tells its Fisher).
    pub order: bool,
    pub at_cauldron: bool,
    pub posted: f64,
    pub buy: bool,
}
pub static CRAFT: LazyLock<Mutex<Craft>> = LazyLock::new(Default::default);

pub fn biome() -> String {
    BIOME.lock().clone()
}
pub fn hold_biomes() -> Vec<String> {
    cfg::list("hold_biomes")
}
pub fn item_every(term: &str) -> f64 {
    if term == game::SC { 20.0 * 60.0 } else { 35.0 * 60.0 }
}
/// The main account needs the screen: alts wait.
pub fn busy() -> bool {
    RUNNING.on() && !RESTING.on()
}
pub fn toast(text: &str, good: bool) {
    ui::notice(text, if good { ui::GOOD } else { ui::BAD }, if good { 2500 } else { 12000 });
}
/// Something ended the run or took the character away: stop what you are doing.
pub fn halt() -> bool {
    game::aborted() || NEED_REJOIN.lock().is_some()
}
/// These drop everything.
pub fn cut() -> bool {
    halt() || MERCHANT.lock().is_some() || POP.lock().is_some()
}
/// Only a merchant presses Exit on a catch.
pub fn catching() -> bool {
    halt() || MERCHANT.lock().is_some()
}
pub fn fishing_now() -> bool {
    FISH.lock().as_ref().map_or(false, |s| s.at_spot.on() && s.line_out.on())
}
/// "merchant" or "pop" if one is waiting, else "".
pub fn dropped() -> &'static str {
    if MERCHANT.lock().is_some() {
        "merchant"
    } else if POP.lock().is_some() {
        "pop"
    } else {
        ""
    }
}
/// Other accounts play next to the main: merchants come from everyone's logs, not the shared cache.
pub fn multi_live() -> bool {
    RUNNING.on() && !accounts::others().is_empty()
}

pub fn phase(text: &str) {
    *PHASE.lock() = text.replace(" - ", ", ");
}

/// Discord and the dashboard at once.
pub fn tell(title: &str, detail: &str, colour: u32, area: &str, shot: Option<Vec<u8>>) {
    Post::new(title, detail, colour, area).shot(shot).send();
    phase(&if detail.is_empty() { title.to_string() } else { format!("{title}, {detail}") });
}

/// Sleep that answers `halt`. False if stopped.
pub fn nap(seconds: f64, halt: &dyn Fn() -> bool) -> bool {
    let end = mono() + seconds;
    while mono() < end {
        BEAT.set(mono());
        if halt() {
            return false;
        }
        sleep(0.2f64.min(end - mono()));
    }
    !halt()
}

/// Wait multiplier: 2.0 (Potato) to 0.2 (mouse at full speed). Named paces of old settings still read.
pub fn speed_of(v: &Value) -> f64 {
    let n = match v.as_str() {
        Some("potato") => 2.0,
        Some("fast") => 0.6,
        _ => cfg::num_of(Some(v)).unwrap_or(1.0 / SPEED_NORMAL),
    };
    (n.clamp(0.2, 2.0) * 1000.0).round() / 1000.0
}
/// The slider's number for a pace: right = faster, Normal 1.0x.
pub fn shown_speed(pace: f64) -> f64 {
    (10.0 / (pace * SPEED_NORMAL)).round() / 10.0
}
pub fn pace_of(shown: f64) -> f64 {
    speed_of(&(1.0 / (shown.max(0.1) * SPEED_NORMAL)).into())
}

/// Potions for each biome, in list order.
pub fn pop_items() -> BTreeMap<String, Vec<(String, u32)>> {
    let v = cfg::get("pop_items");
    let row = |(n, a): (&String, &Value)| (n.clone(), cfg::num_of(Some(a)).filter(|a| *a >= 1.0).unwrap_or(1.0) as u32);
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(b, items)| Some((b.clone(), items.as_object()?.iter().map(row).collect::<Vec<_>>())))
        .filter(|(_, l)| !l.is_empty())
        .collect()
}
fn pop_biomes() -> Vec<String> {
    if cfg::on("pop_on") { pop_items().into_keys().collect() } else { vec![] }
}

/// What to buy from this merchant; no amount = as many as the shop has.
pub fn wanted(name: &str) -> merchant::Wanted {
    let v = cfg::get("buy_items");
    let row = |(n, q): (&String, &Value)| (n.clone(), cfg::num_of(Some(q)).filter(|q| *q >= 1.0).map(|q| q as u32));
    v.get(name).and_then(Value::as_object).into_iter().flatten().map(row).collect()
}

pub fn craft_minutes() -> f64 {
    cfg::num("craft_every", 60.0).max(5.0)
}

/// Every switch that acts in game is off (the clip keys only press with clips on).
fn idle_now() -> bool {
    !IDLE_OFF.iter().any(|k| cfg::on(k)) && !(cfg::on("clip_on") && cfg::on("clip_key_on"))
}
pub fn update_idle() {
    IDLE_ONLY.set(idle_now());
}

/// PC info for logs and bug reports.
pub fn device_line() -> String {
    let w = game::find_roblox_window();
    let client = match &w {
        None => "no Roblox window".into(),
        Some(w) => {
            let ((x, y, cw, ch), s) = (game::client_rect(w), game::window_scale(w));
            let laid = |v: i32| (v as f64 / s).round();
            let drawn = format!(", laid out at {}x{}, drawn {:.0}% bigger", laid(cw), laid(ch), s * 100.0);
            format!("{cw}x{ch} at {x},{y} ({}{})", win::awareness(Some(w.hwnd)), if s == 1.0 { "" } else { &drawn })
        }
    };
    let os = win::reg::text(win::reg::MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild").unwrap_or_default();
    format!(
        "v{}, Windows build {os}, screen {}x{} (all {}x{}), Roblox client {client}, scale {:.0}%, {} {}{}{}",
        discord::VERSION,
        win::metric(0),
        win::metric(1),
        win::metric(78),
        win::metric(79),
        w.map_or(0.0, |w| win::dpi(w.hwnd) * 100.0),
        discord::NAME,
        win::awareness(None),
        if win::metric(0x1000) != 0 { ", remote desktop" } else { "" },
        if win::metric(23) != 0 { ", mouse buttons swapped" } else { "" },
    )
}

// ================================================================ start and stop
/// Why Start was refused, on the page and over Roblox.
fn refused(short: &str, why: &str) {
    phase(short);
    let text = format!("Cannot start: {}", capital(why));
    let first = text.lines().next().unwrap_or("").to_string();
    *GAVE_UP.lock() = first.clone();
    ui::over(&first, ui::BAD, 8000);
    ui::page(&text, ui::BAD, 4000 + 40 * text.len() as u64);
}

/// The aura to keep on, with typos put right; None if it isn't one.
pub fn correct_aura() -> Option<String> {
    let typed = cfg::text("equip_aura").trim().to_string();
    let name = equip::resolve(&typed).filter(|_| !typed.is_empty())?;
    if name != typed {
        let _ = cfg::set("equip_aura", name.clone().into());
        note!("equip", "aura_name_corrected typed=\"{typed}\" name=\"{name}\"");
    }
    Some(name)
}

/// "from 1 in" as a number; junk means 1 in a billion, never every roll.
fn clip_floor() -> u64 {
    cfg::num("clip_min", 1e9).max(1.0) as u64
}

pub fn start() {
    static GATE: Mutex<()> = Mutex::new(());
    let _g = GATE.lock();
    if RUNNING.on() || CLOSING.on() {
        return;
    }
    STARTED_AT.set(mono());
    STOP_WHY.lock().clear();
    GAVE_UP.lock().clear();
    let c = cfg::load();
    let on = |k: &str| c.get(k) == Some(&Value::Bool(true));
    let link = game::tidy_link(&cfg::text("private_server"));
    let linked = game::deeplink(&link).is_some();
    *LINK.lock() = link.clone();
    RECONNECT.set(on("auto_reconnect"));
    update_idle();
    if RECONNECT.on() && !linked {
        return refused(
            "auto reconnect needs a private server link",
            "auto reconnect is on - paste a Roblox private server link in Discord and server",
        );
    }
    if on("multi_on") && !linked && ma::list().iter().any(|a| a.on && a.link.is_empty()) {
        return refused(
            "the Legacy accounts need a private server link",
            "the Legacy account manager is on - paste a Roblox private server link in Discord and server",
        );
    }
    if game::roblox_elevated() {
        return refused(
            "Roblox is running as administrator",
            "Roblox is running as administrator, so Windows will not let the macro press keys or click in it.\n\nClose Roblox and \
             open it normally (not with \"Run as administrator\", and with no compatibility setting that runs it as \
             administrator), then press Start again.",
        );
    }
    MERCHANTS.set(on("merchant_on"));
    if MERCHANTS.on() && merchant_cache::db_path().is_none() {
        return refused("Roblox's cache was not found", STORE_ROBLOX);
    }
    if on("collect_on") && !MERCHANTS.on() {
        return refused(
            "auto merchant collection needs merchant detection",
            "auto merchant collection finds merchants through Roblox's cache - turn on Merchant detection too",
        );
    }
    *MERCHANT.lock() = None;
    *POP.lock() = None;
    *POP_LEFT.lock() = None;
    *BIOME.lock() = grail::current_biome(); // a biome already on at Start: the watcher skips old lines
    BIOME_AT.set(0.0);
    start_craft();
    CLIP_MIN.store(clip_floor(), Ordering::Relaxed);
    start_clips();
    let aura = if on("equip_on") { correct_aura() } else { None };
    if on("equip_on") && aura.is_none() {
        note!("equip", "WARN equip_off reason=\"aura not in list\"");
    }
    EQUIP_DUE.set(if aura.is_some() { mono() } else { NEVER });
    *EQUIP_AURA.lock() = aura;
    EQUIP_BUSY.set(-1e9);
    RUN_WALL.set(now());
    start_biomes();
    legacy::windows::fps_apply();
    fishing::FPS.store(legacy::windows::fps_cap() as u32, Ordering::Relaxed);
    if on("multi_on") {
        start_alts(&link);
    }
    if on("accounts_multi") {
        ma::hold_mutex();
    }
    let run = run::Run::new();
    RESTING.set(false);
    RUNNING.set(true);
    if CRAFT.lock().stage.is_some() || !CRAFT.lock().list.is_empty() {
        std::thread::spawn(watch_crafted);
    }
    std::thread::Builder::new().name("run".into()).stack_size(8 << 20).spawn(move || guard(run)).ok();
}

fn start_craft() {
    let names = cfg::text("craft_names");
    let list: Vec<String> = names.split(',').map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect();
    let (hp, buy) = (cfg::on("craft_hp"), cfg::on_or("craft_buy_lucky", true));
    let list = if cfg::on("craft_on") && !hp { list } else { vec![] };
    let stage = if hp && (cfg::on("fish_on") || !buy) { Some(Stage::Cauldron) } else { None };
    if hp && stage.is_none() {
        note!("craft", "WARN craft_hp_off reason=\"buying Lucky Potions needs Auto fishing\"");
    }
    let due = if list.is_empty() { None } else { Some(mono()) };
    *CRAFT.lock() = Craft { list, due, stage, buy, posted: -1e9, ..Default::default() };
}

fn start_clips() {
    let say: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(|m: &str| note!("clip", "{m}"));
    let new = if !cfg::on("clip_on") {
        None
    } else if cfg::on("clip_key_on") {
        match Clipper::with_keys(say, &cfg::text("clip_keys")) {
            Ok(c) => Some(Arc::new(c)),
            Err(e) => {
                note!("clip", "ERROR clip_key_invalid msg=\"{e}\" clips=off");
                None
            }
        }
    } else {
        let q = cfg::text("clip_quality");
        Some(Arc::new(Clipper::new(say, clipper::HEIGHTS.iter().find(|h| h.0 == q).map_or(768, |h| h.1))))
    };
    if let Some(c) = &new {
        c.start();
    }
    *CLIPPER.lock() = new;
}

/// The Legacy manager's threads until the run ends; its alts keep running after it.
fn start_alts(link: &str) {
    ma::hold_mutex();
    let stop = Arc::new(Flag::new(false));
    if let Some(old) = ALT_STOP.lock().replace(stop.clone()) {
        old.set(true);
    }
    legacy::launch::STARTED.set(now());
    let mut jobs: Vec<Box<dyn FnOnce(legacy::Stop) + Send>> = vec![
        Box::new(legacy::launch::closer),
        Box::new(legacy::admin::watch),
        Box::new(legacy::limit::run),
        Box::new(legacy::windows::watch),
        Box::new(legacy::sol::items_loop),
        Box::new(legacy::sol::chat_loop),
        Box::new(legacy::actions::run_rows),
        Box::new(legacy::actions::hotkey),
    ];
    let link = link.to_string();
    jobs.push(Box::new(move |s| ma::keep(link, s)));
    if cfg::on("multi_trim") {
        jobs.push(Box::new(legacy::tools::trim_loop));
    }
    if cfg::on("multi_lowcpu") {
        jobs.push(Box::new(legacy::tools::low_cpu_loop));
    }
    for j in jobs {
        let s = stop.clone();
        std::thread::spawn(move || j(s));
    }
}

fn panic_text(p: Box<dyn std::any::Any + Send>) -> String {
    let s = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned());
    s.unwrap_or_else(|| "panic".into())
}

/// Runs until Stop; restarts after a crash.
fn guard(mut run: run::Run) {
    use windows_sys::Win32::System::Power::SetThreadExecutionState;
    unsafe { SetThreadExecutionState(0x80000003) }; // the PC and its screen stay on
    // anti-AFK for the other windows runs with every run: it looks at the settings itself
    let afk = Arc::new(Flag::new(false));
    let a = afk.clone();
    std::thread::spawn(move || legacy::tools::anti_afk(a));
    *RUN_THREAD.lock() = Some(std::thread::current().id());
    let mut k = 0;
    loop {
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.play()));
        let why = match got {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e.to_string()),
            Err(p) => Some(panic_text(p)),
        };
        if why.is_none() && !RESTART.on() {
            break;
        }
        if let Some(why) = why {
            run.crashed();
            input::release_all(true);
            note!("crash", "ERROR run_crash msg=\"{why}\"");
            if !RESTART.on() {
                if game::aborted() {
                    tell("Macro crashed", &format!("`{why}`"), BAD, "Macro", None);
                    break;
                }
                let wait = CRASH_WAITS[k.min(CRASH_WAITS.len() - 1)];
                tell("Macro crashed", &format!("`{why}`\nStarting again in {wait:.0}s"), BAD, "Macro", None);
                if !nap(wait, &game::aborted) {
                    break;
                }
            }
        }
        if RESTART.swap(false) {
            // watchdog restart: straight back in
            input::release_all(true);
            note!("run", "WARN run_restart reason=stall");
            STOP_WHY.lock().clear();
        }
        k += 1;
    }
    unsafe { SetThreadExecutionState(0x80000000) };
    afk.set(true);
    run.end();
    *FISH.lock() = None;
    RUNNING.set(false);
    {
        let mut why = STOP_WHY.lock();
        if why.is_empty() {
            *why = "run ended by itself (see logs.txt)".into();
        }
        note!("run", "run_over why=\"{why}\"");
    }
    for s in [&BIOME_STOP, &ALT_STOP] {
        if let Some(s) = s.lock().take() {
            s.set(true); // alts keep running
        }
    }
    if let Some(c) = CLIPPER.lock().take() {
        c.stop();
    }
    phase("");
    if KEY_STOP.swap(false) {
        ui::notice("Lacus Makro: stopped", ui::DIM, 2200);
    }
    if AGAIN.swap(false) {
        sleep(0.2);
        start();
    }
}

pub fn stop(why: &str) {
    {
        let mut w = STOP_WHY.lock();
        if w.is_empty() {
            *w = why.into();
        }
        note!("run", "stop_pressed why=\"{w}\"");
    }
    AGAIN.set(false);
    RESTART.set(false);
    game::ABORT.store(true, Ordering::Relaxed);
    phase("stopping");
    std::thread::spawn(|| input::release_all(true));
}

/// The window's X: stops a run if one is going ("stopping"), else quits.
pub fn close() -> &'static str {
    if RUNNING.on() {
        stop("window closed");
        return "stopping";
    }
    std::thread::spawn(|| {
        sleep(0.05);
        quit();
    });
    "quit"
}

pub fn quit() {
    if CLOSING.swap(true) {
        return;
    }
    BLOCK_ON.set(false);
    // so Roblox gets the real animations back
    if let Some(mut b) = BLOCK.try_lock_for(std::time::Duration::from_secs(5)) {
        if !b.blocked.is_empty() || !b.tracker.ours.is_empty() {
            let mut keys = block_keys();
            keys.extend(merchant_cache::OLD_FILES.iter().map(|k| k.to_string()));
            b.unblock(&keys);
        }
    }
    game::ABORT.store(true, Ordering::Relaxed);
    input::release_all(false);
    legacy::limit::resume_all(); // no alt left paused
    ui::shut();
    std::process::exit(0);
}

// ================================================================ hotkeys
/// F1/F2 by polling; a keyboard hook can freeze Alt+Tab, and Windows can silently drop it.
fn hotkeys() {
    let (mut was, mut last) = ([false; 2], [-1e9; 2]);
    while !CLOSING.on() {
        for (i, vk) in [0x70u16, 0x71].into_iter().enumerate() {
            let held = input::key_held(vk);
            if held && !was[i] && !CAPTURING.on() && mono() - last[i] >= 0.75 {
                last[i] = mono();
                note!("run", "hotkey key=F{}", i + 1);
                if i == 0 { f1() } else { f2() }
            }
            was[i] = held;
        }
        sleep(0.01); // a quick tap lasts 30-50 ms
    }
}

fn f1() {
    if RUNNING.on() && game::aborted() {
        AGAIN.set(true);
        ui::notice("Lacus Makro: stopping - starts again right after", ui::DIM, 2200);
    } else if RUNNING.on() {
        ui::notice("Lacus Makro is already running  (F2 stops it)", ui::DIM, 2200);
    } else {
        ui::notice("Lacus Makro: starting", ui::GOOD, 1200);
        std::thread::spawn(start);
    }
}

fn f2() {
    let since = mono() - STARTED_AT.get();
    if input::key_held(0x70) || since < F2_GRACE_S {
        note!("run", "WARN hotkey_f2_ignored f1_held_or_just_started=true since_start_s={since:.2}");
        return; // a key that sends F1 and F2 together
    }
    if !RUNNING.on() {
        return ui::notice("Lacus Makro is not running  (F1 starts it)", ui::DIM, 2200);
    }
    KEY_STOP.set(true);
    ui::notice("Lacus Makro: stopping", ui::BAD, 2200);
    stop("F2 pressed");
}

// ================================================================ biomes and auras from the main's log
struct Reader {
    watcher: biomes::Watcher,
    aura: Option<String>, // the first one seen was already on
}

fn start_biomes() {
    let mut slot = BIOME_STOP.lock();
    if slot.as_ref().map_or(false, |s| !s.on()) {
        return;
    }
    let stop = Arc::new(Flag::new(false));
    *slot = Some(stop.clone());
    std::thread::spawn(move || {
        Post::new("Macro started", "", GOOD, "Macro").send();
        POSTED.lock().clear();
        let mut r = Reader { watcher: biomes::Watcher::new(cfg::num("cooldown_seconds", 300.0)), aura: None };
        logs::follow(&|| stop.on(), 0.5, &mut |line| {
            if let Some(line) = line {
                r.line(line);
            }
        });
        let why = STOP_WHY.lock().clone();
        Post::new("Macro stopped", why, INFO, "Macro").send();
    });
}

impl Reader {
    fn line(&mut self, line: &str) {
        let biome = logs::biome_from_line(line);
        if let Some(b) = &biome {
            *BIOME.lock() = b.clone();
        }
        let (clips, keep) = (CLIPPER.lock().is_some(), EQUIP_AURA.lock().clone());
        if clips || keep.is_some() {
            if let Some(aura) = logs::aura_from_line(line) {
                self.worn(aura, line, clips, keep);
            }
        }
        if let Some((name, alert)) = self.watcher.feed(biome.as_deref()) {
            biome_started(&name, alert);
        }
    }

    fn worn(&mut self, aura: String, line: &str, clips: bool, keep: Option<String>) {
        if aura == "_None_" && (self.aura.is_none() || mono() - JOINED_AT.get() < JOIN_NONE_S) {
            return; // title screen after a join, not a roll
        }
        *AURA.lock() = (aura.clone(), now());
        if self.aura.as_ref() == Some(&aura) {
            return;
        }
        let same = |b: &str| clipper::norm(&aura) == clipper::norm(b);
        let hunt = cfg::text("hunt_aura").trim().to_string();
        let kept = keep.as_deref().map_or(false, same);
        let ours = HUNTING.on()
            || !hunt.is_empty() && same(&hunt) && mono() - HUNT_END.get() < 300.0 // late hunt line
            || kept && mono() - EQUIP_BUSY.get() < 120.0
            || (same(ABYSSAL) || kept) && mono() - ABYSSAL_AT.get() < 120.0;
        if clips && self.aura.is_some() && aura != "_None_" && !ours {
            clip_aura(&aura, line);
        }
        if let (Some(k), false, false) = (&keep, HUNTING.on(), kept) {
            note!("equip", "aura_changed worn=\"{aura}\" reequip=\"{k}\"");
            if EQUIP_DUE.get() == NEVER {
                EQUIP_DUE.set(mono().max(EQUIP_BUSY.get() + EQUIP_GAP_S));
            }
        }
        self.aura = Some(aura);
    }
}

/// Everyone in the main account's server, by name; empty until it is known.
fn main_company() -> Vec<String> {
    if !accounts::on() {
        return vec![];
    }
    let me = accounts::main_name();
    match scope::server_of(&me) {
        Some(s) => s.accounts,
        None if me != accounts::MAIN_NAME => vec![me],
        None => vec![],
    }
}

fn biome_started(name: &str, alert: bool) {
    note!("biome", "biome_start biome=\"{}\"", pretty(name));
    BIOME_AT.set(now());
    pop_changed(name);
    let seen: Vec<(String, f64)> = BOSS.lock().drain().collect();
    for (boss, until) in seen {
        if mono() <= until && boss_biome(&boss).map_or(false, |b| one_of(name, &[b]).is_some()) {
            merchant_arrived(&boss, &format!("before {}", pretty(name)), &[]);
        }
    }
    biomes::append_history(name);
    if questboard::IN_PUBLIC.on() {
        return; // a hunt's public server: nobody wants that link
    }
    let who = main_company();
    if let Some(s) = who.first().and_then(|n| scope::server_of(n)) {
        scope::allow("biome", name, &s.server); // posted: an alt in the same server says nothing
    }
    let times = RUNNING.on().then(|| (now() - RUN_WALL.get(), mono() - JOINED_AT.get()));
    let shot = if discord::anyone() && biomes::concert(name).is_some() { game::shot_png() } else { None };
    let link = accounts::link_for(&who, &server_link());
    discord::biome(name, alert, &link, times, &who, shot);
}

pub fn server_link() -> String {
    let l = LINK.lock().clone();
    if l.is_empty() { cfg::text("private_server") } else { l }
}

/// A picked biome started: pop now. Leaving it cancels a pop that hasn't started.
fn pop_changed(name: &str) {
    let b = one_of(name, &pop_biomes());
    if let Some(b) = &b {
        let list: Vec<String> = pop_items()[b].iter().map(|(n, a)| format!("{n} x{a}")).collect();
        note!("pop", "pop_due biome=\"{}\" potions=[{}]", pretty(b), list.join(","));
    }
    *POP_LEFT.lock() = None;
    *POP.lock() = b;
}

fn clip_aura(aura: &str, line: &str) {
    let n = clipper::rarity(aura, &biome(), line);
    if n.map_or(false, |n| n < CLIP_MIN.load(Ordering::Relaxed)) {
        return; // not on the list: may be a new rare
    }
    let Some(c) = CLIPPER.lock().clone() else { return };
    let odds = n.map_or("rarity unknown".into(), |n| format!("1 in {}", stats::grouped(n as f64)));
    note!("clip", "clip_start aura=\"{aura}\" rarity={}", n.map_or("unknown".into(), |n| n.to_string()));
    phase(&format!("{aura} rolled, clipping"));
    let (shot, title, keyed) = (c.shot(now()), format!("Aura Clipped - {aura}"), cfg::on("clip_key_on"));
    c.clip(aura.to_string(), move |path| {
        let Some(path) = path else { return };
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let how = if keyed { "Clipped using hotkey".into() } else { format!("clips\\{file}") };
        Post::new(title, "", discord::clip_colour(n), "Clip")
            .field("Rarity", odds, true)
            .field("Biome", pretty(&biome()), true)
            .field("Clip", how, true)
            .shot(shot)
            .send();
    });
}

// ================================================================ merchants
fn boss_biome(name: &str) -> Option<&'static str> {
    match name {
        "Boss" => Some("GRAVEYARD"),
        "Sinister P." => Some("PUMPKIN MOON"),
        _ => None,
    }
}

/// Another server: the merchants of the old one don't count any more.
pub fn new_server() {
    POSTED.lock().clear();
}

/// Posts a merchant in the main's server once per visit and queues collection if wanted.
fn merchant_arrived(name: &str, how: &str, who: &[String]) {
    if questboard::IN_PUBLIC.on() {
        return; // the hunt's public server: not ours to post or visit
    }
    {
        let mut posted = POSTED.lock();
        if now() - posted.get(name).copied().unwrap_or(0.0) <= MERCHANT_REPEAT_S {
            return;
        }
        let b = biome();
        if let Some(need) = boss_biome(name).filter(|n| one_of(&b, &[*n]).is_none()) {
            let mut seen = BOSS.lock();
            if mono() > seen.get(name).copied().unwrap_or(-1e9) {
                let why = if b.is_empty() { "biome_unread" } else { "wrong_biome" };
                note!("merchant", "boss_held name=\"{name}\" reason={why} needs=\"{}\"", pretty(need));
            }
            seen.insert(name.into(), mono() + if b.is_empty() { BOSS_UNREAD_S } else { BOSS_EARLY_S });
            return;
        }
        posted.insert(name.into(), now());
    }
    note!("merchant", "merchant_arrived name=\"{name}\" via=\"{how}\"");
    let who = if who.is_empty() { main_company() } else { who.to_vec() };
    discord::merchant(name, &accounts::link_for(&who, &server_link()), &who);
    phase(&format!("{name} arrived"));
    if cfg::on("collect_on") && cfg::list("collect_merchants").iter().any(|n| n == name) {
        MERCHANT_TRIES.store(0, Ordering::Relaxed);
        *MERCHANT.lock() = Some((name.into(), mono()));
    }
}

#[derive(Default)]
struct Block {
    tracker: merchant_cache::Tracker,
    blocked: HashMap<String, Option<i64>>, // file key: when Roblox last read the real one (ms)
    at: HashMap<String, f64>,              // last write per block
    undone: bool,
    path: Option<std::path::PathBuf>,
}
static BLOCK: LazyLock<Mutex<Block>> =
    LazyLock::new(|| Mutex::new(Block { tracker: merchant_cache::Tracker::new(), ..Default::default() }));

fn block_keys() -> BTreeSet<String> {
    merchant_cache::files().into_values().flatten().collect()
}

impl Block {
    /// Block merchant animations while detection is on, take the block out when off.
    fn keep(&mut self) -> Result<(), String> {
        let keys = block_keys();
        if CLOSING.on() || keys.is_empty() {
            return Ok(());
        }
        if !BLOCK_ON.on() {
            if !self.blocked.is_empty() || !self.tracker.ours.is_empty() {
                self.unblock(&keys);
            }
            return Ok(());
        }
        let Some(path) = self.tracker.cache() else { return Ok(()) };
        let wrote = merchant_cache::block(&keys, &path).map_err(|e| e.to_string())?;
        if wrote.is_empty() {
            return Ok(());
        }
        self.tracker.forget(wrote.keys());
        let undone = wrote.keys().any(|k| mono() - self.at.get(k).copied().unwrap_or(-1e9) < BLOCK_HOLD_S);
        self.at.extend(wrote.keys().map(|k| (k.clone(), mono())));
        if undone {
            // not a merchant load: no reopen
            if !self.undone {
                note!("merchant", "WARN block_undone action=reblock reopen=false");
            }
        } else {
            let past = loaded_already(&wrote);
            let again = !self.blocked.is_empty();
            note!("merchant", "block_written n={} again={again} already_loaded={past}", wrote.len());
            // alts load them too, so only the main's log tells: no reopen
            if past && !multi_live() {
                PAST_BLOCK.set(true);
            }
        }
        self.undone = undone;
        self.blocked.extend(wrote);
        self.path = Some(path);
        Ok(())
    }

    fn unblock(&mut self, keys: &BTreeSet<String>) {
        if let Some(path) = self.path.take().or_else(|| self.tracker.cache()) {
            match merchant_cache::unblock(keys, &path) {
                Ok(n) => note!("merchant", "block_removed n={n}"),
                Err(e) => note!("merchant", "WARN block_not_removed msg=\"{e}\""),
            }
        }
        self.blocked.clear();
    }
}

/// True if Roblox loaded a real animation before the block (it won't reread it until reopened).
fn loaded_already(blocked: &HashMap<String, Option<i64>>) -> bool {
    let first = game::roblox_processes()
        .iter()
        .filter(|p| p.name == game::PLAYER)
        .filter_map(|p| win::proc_started(p.pid))
        .fold(f64::INFINITY, f64::min);
    first.is_finite() && blocked.values().flatten().any(|t| *t as f64 / 1000.0 > first)
}
pub fn merchant_preloaded() -> bool {
    loaded_already(&BLOCK.lock().blocked)
}

/// Watches Roblox's cache for merchant animations and keeps the block up.
fn watch_cache() {
    let (mut said, mut posted) = (false, false);
    while !CLOSING.on() {
        BLOCK_ON.set(cfg::on("merchant_on"));
        if !BLOCK_ON.on() {
            MERCHANTS.set(false);
        }
        if BLOCK_ON.on() || !BLOCK.lock().blocked.is_empty() {
            let got = {
                let mut b = BLOCK.lock();
                let came = b.tracker.poll(&merchant_cache::addresses(), &merchant_cache::files()).map_err(|e| e.to_string());
                came.and_then(|c| b.keep().map(|_| c))
            };
            match got {
                Ok(came) => {
                    (said, posted) = (false, false);
                    if !came.is_empty() && RUNNING.on() && MERCHANTS.on() && !multi_live() {
                        came.iter().for_each(|n| merchant_arrived(n, "cache", &[]));
                    }
                }
                Err(e) => {
                    if !said {
                        said = true;
                        let path = merchant_cache::db_path();
                        let bad = path.as_deref().map(merchant_cache::unreadable).unwrap_or_default();
                        note!("merchant", "ERROR cache_unreadable msg=\"{e}\" locked=[{}]", bad.join(","));
                    }
                    if !posted && RUNNING.on() && MERCHANTS.on() {
                        posted = true;
                        Post::new("Merchant detection is not working", CACHE_UNREADABLE, BAD, "Merchant").send();
                    }
                }
            }
        }
        sleep(2.0);
    }
}

// ================================================================ the other accounts
/// The page looked at the accounts: keep reading their logs for a while, also without a run.
pub static ACCOUNTS_SEEN: Af64 = Af64::new(-1e9);

/// Every window's log, once a second while a run is on or the Accounts page is open.
fn watch_accounts() {
    let (mut on, mut began) = (false, now());
    while !CLOSING.on() {
        let want = accounts::on() && (RUNNING.on() || mono() - ACCOUNTS_SEEN.get() < 15.0) || ALT_STOP.lock().is_some();
        if want {
            if !on {
                began = now(); // what is in the logs already is old news
            }
            scope::poll(&accounts::followed(), began, &mut |e| alt_event(e));
        }
        on = want;
        sleep(1.0);
    }
}

/// Biomes and merchants from every account's log. The main handles its own server (merchants once per server, whoever saw
/// it first); the others are posted with the names of everyone in that server.
pub fn alt_event(e: &scope::Event) {
    use scope::Kind::*;
    if !RUNNING.on() || !matches!(e.kind, Biome | Merchant | Player) {
        return;
    }
    let row = scope::servers().into_iter().find(|s| s.server == e.server);
    let me = accounts::main_name();
    let unknown = e.server.is_empty() || e.account.chars().all(|c| c.is_ascii_digit()) || server_link().is_empty();
    if e.account != me && unknown && cfg::on("multi_hook_skip_unknown") {
        return;
    }
    let mut who = row.as_ref().map(|r| r.accounts.clone()).unwrap_or_default();
    if who.is_empty() {
        who.push(e.account.clone());
    }
    let mine = who.contains(&me);
    if e.kind == Player {
        if !(mine && questboard::IN_PUBLIC.on()) && scope::allow("player", &e.data, &e.server) {
            let mut p = Post::new(format!("{} joined", e.data), "", INFO, "Players")
                .field("Accounts", who.join(", "), true)
                .who(&who);
            p.kind = "players";
            p.send();
        }
        return;
    }
    if mine {
        if e.kind == Merchant && MERCHANTS.on() && multi_live() {
            merchant_arrived(&e.data, &format!("log of {}", e.account), &who);
        }
        return;
    }
    if e.account == me {
        return;
    }
    if e.kind == Merchant {
        let there = row.as_ref().map_or("", |r| r.biome.as_str());
        let wrong = boss_biome(&e.data).map_or(false, |need| one_of(there, &[need]).is_none());
        if wrong || !cfg::on_or("multi_merchants", true) {
            return;
        }
    }
    let kind = if e.kind == Merchant { "merchant" } else { "biome" };
    if !scope::allow(kind, &e.data, &e.server) {
        return;
    }
    note!("accounts", "alt_{kind} name=\"{}\" server={} accounts=\"{}\"", e.data, crate::util::head(&e.server, 8), who.join(", "));
    let link = accounts::link_for(&who, &server_link());
    if e.kind == Merchant {
        discord::merchant(&e.data, &link, &who);
    } else {
        discord::biome(&e.data, biomes::is_rare(&e.data), &link, None, &who, None);
    }
}

// ================================================================ crafted notifications
/// A Heavenly Potion was crafted: Lucky Potions on a sell trip soon, else a buy trip.
pub fn crafted(shot: Option<Vec<u8>>) {
    note!("craft", "craft_done item=\"Heavenly Potion\" luckies={CRAFT_LUCKIES} sell_window_s={CRAFT_SELL_SOON_S}");
    tell("Heavenly Potion crafted", "", GOOD, "Craft", shot);
    CRAFT.lock().posted = mono();
    want_luckies();
}

pub fn want_luckies() {
    let mut c = CRAFT.lock();
    if !c.buy {
        // buying off: the cauldron uses the bag's Lucky Potions
        c.stage = Some(Stage::Wait);
        drop(c);
        return note!("craft", "lucky_buy_skipped reason=\"Buy Lucky Potions off\"");
    }
    (c.stage, c.at, c.order) = (Some(Stage::Buy), mono() + CRAFT_SELL_SOON_S, true);
}

/// An Auto craft item was crafted: one item is visited again now; with several, the crafted one gets an extra visit to add
/// everything if "Add all after item crafted" is on.
fn craft_again_for(name: &str) {
    let list = CRAFT.lock().list.clone();
    if list.len() == 1 {
        CRAFT.lock().due = Some(mono());
        return note!("craft", "craft_revisit item=\"{}\" reason=crafted_notification", list[0]);
    }
    if !cfg::on("craft_readd") {
        return;
    }
    let item = list.into_iter().find(|n| !name.is_empty() && (n == name || crafter::base(n) == name));
    match &item {
        None => note!("craft", "WARN craft_revisit_skipped crafted=\"{name}\" reason=not_in_list"),
        Some(i) => note!("craft", "craft_revisit item=\"{i}\" reason=crafted_notification"),
    }
    if item.is_some() {
        CRAFT.lock().again = item;
    }
}

/// Posts each "crafted" notification with its picture; a Heavenly Potion also starts the Lucky Potion buying.
fn watch_crafted() {
    let (mut up, mut heard, mut owed) = (false, false, false);
    while RUNNING.on() {
        let (stage, some, there, posted) = {
            let c = CRAFT.lock();
            (c.stage, !c.list.is_empty(), c.at_cauldron, c.posted)
        };
        if stage.is_none() && !some {
            return;
        }
        if owed && stage == Some(Stage::Wait) {
            // crafted while the last buy was still on its way
            owed = false;
            note!("craft", "crafted_during_buy item=\"Heavenly Potion\" luckies={CRAFT_LUCKIES}");
            want_luckies();
        }
        match if there { None } else { crafter::crafted_name() } {
            None => {
                up = false;
                let words = crafter::LAST_WORDS.lock().clone();
                if !words.is_empty() && !heard {
                    note!("craft", "DEBUG notification_not_crafted text=\"{words}\"");
                }
                heard = !words.is_empty();
            }
            Some(name) if !up && mono() - posted > CRAFT_POSTED_S => {
                up = true;
                let shot = crafter::toast_png();
                note!("craft", "crafted_notification item=\"{}\"", if name.is_empty() { "unreadable" } else { &name });
                let hp = name == "Heavenly Potion";
                // its Auto is the only one on, or was lit before a failed visit
                if (hp || name.is_empty()) && stage == Some(Stage::Wait) || hp && stage == Some(Stage::Cauldron) {
                    crafted(shot);
                } else {
                    owed |= (hp || name.is_empty()) && stage == Some(Stage::Buy);
                    tell("Crafted", if name.is_empty() { "a potion" } else { &name }, GOOD, "Craft", shot);
                    if some && stage.is_none() {
                        craft_again_for(&name);
                    }
                }
            }
            Some(_) => {}
        }
        sleep(0.5);
    }
}

// ================================================================ the connection watcher, summary, counters
/// Run time, biome, stats and biomes seen.
pub fn summary() -> Post {
    let state = PHASE.lock().clone();
    let state = if state.is_empty() { "Running".into() } else { capital(&state) };
    let mut p = Post::new("Summary", state, INFO, "Summary").field("Run time", span(now() - RUN_WALL.get()), true);
    let b = biome();
    if !b.is_empty() {
        let since = if BIOME_AT.get() > 0.0 { span(now() - BIOME_AT.get()) } else { "-".into() };
        p = p.field("Biome", format!("{} ({since})", pretty(&biomes::base(&b))), true);
    }
    let tiles = STATS.lock().as_ref().map(|s| s.summary().layout().0);
    for t in tiles.iter().flat_map(|t| t.as_array().into_iter().flatten()).filter(|t| t[0] != "Running") {
        p = p.field(t[0].as_str().unwrap_or(""), t[1].as_str().unwrap_or(""), true);
    }
    let mut seen: HashMap<String, u32> = HashMap::new();
    for (_, n) in biomes::history() {
        *seen.entry(n).or_default() += 1;
    }
    if !seen.is_empty() {
        let mut rows: Vec<(String, u32)> = seen.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1));
        let total: u32 = rows.iter().map(|r| r.1).sum();
        let text: Vec<String> = rows.iter().take(8).map(|(n, c)| format!("{} {c}", pretty(n))).collect();
        p = p.field(&format!("Biomes seen ({total})"), text.join(", "), false);
    }
    p
}

/// Flags disconnects, sleeps and stalls while a run is going. `alive` goes false when a newer watcher starts.
pub fn watch_connection(alive: Arc<Flag>) {
    let (mut last, mut summed) = (now(), mono());
    while RUNNING.on() && !CLOSING.on() && alive.on() {
        if !cfg::on("summary_on") {
            summed = mono();
        } else if mono() - summed >= cfg::num("summary_min", 60.0) * 60.0 {
            summary().send(); // to the webhooks and the bot, as switched on the Discord page
            summed = mono();
        }
        let gap = now() - last;
        last = now();
        if gap > SLEPT_S {
            // lid shut, Sleep, flat battery: not a stall
            BEAT.set(mono());
            note!("run", "WARN pc_slept slept_s={gap:.0}");
            let text = format!(
                "Nothing ran for {:.0} minutes. Lacus Makro keeps the PC awake, but not through a closed lid, Sleep or a flat battery",
                gap / 60.0
            );
            tell("PC was asleep", &text, BAD, "Macro", None);
        }
        if !REJOINING.on() && !HUNTING.on() && NEED_REJOIN.lock().is_none() {
            let why = WATCH.lock().trouble(game::QUIET_S);
            if let Some(why) = why {
                *NEED_REJOIN.lock() = Some(why);
                input::release_all(true);
            }
        }
        let limit = STALL_S * game::LIMIT.get();
        if mono() - BEAT.get() > limit && !RESTART.on() && !game::aborted() {
            // never ends: abort, the guard restarts it
            note!("run", "ERROR run_stalled idle_s={limit:.0} action=restart");
            let text = format!("No progress for {:.0} minutes, restarting the run", limit / 60.0);
            tell("Macro stuck", &text, BAD, "Macro", None);
            *STOP_WHY.lock() = "stuck, restarting".into();
            RESTART.set(true);
            game::ABORT.store(true, Ordering::Relaxed);
        }
        sleep(WATCH_EVERY);
    }
}
pub fn restarting() -> bool {
    RESTART.on()
}

/// Every log line: the run's counters, and a sign of life from the run's own thread.
fn count_event(tag: &str, msg: &str) {
    if !RUNNING.on() {
        return;
    }
    if !msg.starts_with("WARN") && !msg.starts_with("ERROR") && *RUN_THREAD.lock() == Some(std::thread::current().id()) {
        BEAT.set(mono()); // a step logged: slow, not stuck
    }
    // whoever holds the counters is logging from inside them: that line isn't an event
    if let Some(mut g) = STATS.try_lock_for(std::time::Duration::from_millis(200)) {
        if let Some(s) = g.as_mut() {
            s.event(tag, msg);
            for v in crate::stats::readings_for(msg) {
                s.points(v); // the sell step's reads: points/h from the first sale
            }
        }
    }
}

pub fn sync_clock() {
    match biomes::sync_clock() {
        Ok(off) if off.abs() >= 60.0 => {
            let way = if off > 0.0 { "behind" } else { "ahead" };
            note!("daily", "WARN pc_clock_off off_s={:.0} clock={way} using=internet_time", off.abs());
        }
        Ok(_) => {}
        Err(e) => note!("daily", "WARN clock_sync_failed using=pc_clock msg=\"{e}\""),
    }
}

/// Settings of older versions into today's shape, once at launch.
fn tidy_settings() {
    let c = cfg::load();
    let mut new = serde_json::Map::new();
    let speed = c.get("pc_speed").cloned().unwrap_or(if cfg::on("low_end") { "potato".into() } else { "normal".into() });
    let old = c.get("pc_speed_v").and_then(Value::as_i64) != Some(2);
    let pace = if old && speed_of(&speed) == 1.0 { speed_of(&"normal".into()) } else { speed_of(&speed) };
    new.insert("pc_speed".into(), pace.into());
    new.insert("pc_speed_v".into(), 2.into());
    // one potion list for every picked biome
    let pop = c.get("pop_items").and_then(Value::as_object).cloned().unwrap_or_default();
    if !pop.is_empty() && !pop.values().any(Value::is_object) {
        let picked = Some(cfg::names(c.get("pop_biomes"))).filter(|p| !p.is_empty());
        let picked = picked.unwrap_or_else(|| ["GLITCHED", "DREAMSPACE", "CYBERSPACE"].map(String::from).to_vec());
        new.insert("pop_items".into(), picked.into_iter().map(|b| (b, Value::from(pop.clone()))).collect::<serde_json::Map<_, _>>().into());
    }
    let known: Vec<(String, Value)> = pop
        .iter()
        .filter_map(|(b, items)| Some((b, items.as_object()?)))
        .filter(|(b, _)| biomes::find(b).is_some())
        .map(|(b, i)| (b.clone(), i.iter().filter(|(n, _)| potions::POTIONS.contains(&n.as_str())).map(|(n, a)| (n.clone(), a.clone())).collect()))
        .collect();
    if pop.values().any(Value::is_object) {
        new.insert("pop_items".into(), known.into_iter().collect::<serde_json::Map<_, _>>().into());
    }
    // an old shopping list shared by the merchants, and an older one as text
    let buy = c.get("buy_items").and_then(Value::as_object).cloned().unwrap_or_default();
    let names = ["Jester", "Mari"];
    let mut lists: BTreeMap<&str, serde_json::Map<String, Value>> =
        names.iter().map(|m| (*m, buy.get(*m).and_then(Value::as_object).cloned().unwrap_or_default())).collect();
    if buy.keys().any(|k| k != "Rin" && !names.contains(&k.as_str())) {
        for (n, v) in buy.iter().filter(|(_, v)| v["on"] == true) {
            for l in lists.values_mut() {
                l.insert(n.clone(), v["qty"].clone());
            }
        }
    }
    let all: Vec<&str> = merchant::known().collect();
    for (n, q) in merchant::wanted_from_text(&cfg::text("buy_list")) {
        let n = merchant::identify(&n, &all).map_or(n.clone(), String::from);
        for l in lists.values_mut() {
            l.entry(n.clone()).or_insert(q.map_or("".into(), |q| q.to_string().into()));
        }
    }
    new.insert("buy_items".into(), serde_json::to_value(lists).unwrap_or_default());
    new.insert("buy_list".into(), "".into());
    // both on: keep Eden, keep Heavenly Potion
    if cfg::on("eden_on") && cfg::on("fish_on") {
        new.insert("fish_on".into(), false.into());
    }
    if cfg::on("craft_hp") && cfg::on("craft_on") {
        new.insert("craft_on".into(), false.into());
    }
    let _ = cfg::save_map(new);
}

/// Once at launch, before the window opens.
pub fn init() {
    cfg::adopt_old();
    discord::adopt_old();
    tidy_settings();
    let _ = crate::log::HOOK.set(Box::new(count_event));
    game::set_pace(speed_of(&cfg::get("pc_speed")));
    std::thread::spawn(hotkeys);
    std::thread::spawn(watch_cache);
    std::thread::spawn(watch_accounts);
    std::thread::spawn(sync_clock);
    std::thread::spawn(|| {
        if !crate::ocr::available() {
            note!("ocr", "ERROR no_text_reader");
            ui::notice(
                "Windows can't read text on this PC, so fishing, merchants and quests will not work. Add English under Settings > Time and \
                 language > Language and region",
                ui::BAD,
                15000,
            );
        }
    });
    if cfg::on("accounts_multi") {
        legacy::accounts::hold_mutex(); // before the first Roblox opens
    }
    std::thread::spawn(|| loop {
        sleep(3600.0);
        if RUNNING.on() && cfg::on("multi_hook_hourly") {
            note!("accounts", "hourly_report sent={}", discord::accounts_report());
        }
    });
    // idle memory back to Windows, once a minute
    std::thread::spawn(|| loop {
        sleep(60.0);
        win::trim(std::process::id());
    });
}

/// The next key combo pressed becomes the clip key.
pub fn capture_clip_key() -> Result<(), String> {
    if RUNNING.on() {
        return Err("Stop the macro first, then set the clip key".into()); // would catch our own keys
    }
    if CAPTURING.swap(true) {
        return Ok(());
    }
    std::thread::spawn(|| {
        let _g = Defer(|| CAPTURING.set(false));
        let Some(keys) = clipper::capture_keys(15.0) else { return };
        match clipper::parse_keys(&keys) {
            Ok(_) => {
                note!("clip", "clip_key_set keys=\"{keys}\"");
                let _ = cfg::set("clip_keys", keys.into());
            }
            Err(e) => ui::page(&format!("Clip key not set\n{e}"), ui::BAD, 6000),
        }
    });
    Ok(())
}

/// Seconds until a saved time; 0 when it's past, odd or too far off.
pub fn saved_left(key: &str, most: f64) -> f64 {
    let left = cfg::num(key, 0.0) - now();
    if left > 0.0 && left <= most { left } else { 0.0 }
}
pub fn chalice_key() -> Option<&'static str> {
    chalice::key(&biome())
}
