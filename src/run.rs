//! The main loop: gets into the game and stays there, fishes, and gives every other job its turn between fish.
//! The jobs themselves are in turns.rs.
use crate::app::{self, *};
use crate::discord::{self, capital, Post, BAD, GOLD, GOOD};
use crate::legacy::{fish, tools};
use crate::logs::{self, Watch};
use crate::stats::{self, Stats};
use crate::util::{head, mono, now, sleep, Af64, Defer, Flag, Halt, R};
use crate::{biomes, cfg, chalice, craftpath, eden, fishing, fishing_paths, game, input, memmatch, merchant};
use crate::{points, questboard, selector, ui};
use biomes::{one_of, pretty};
use fishing::Fisher;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const STILL_PUBLIC: &str = "still in a public server"; // rejoins the private link even with Auto reconnect off
const REOPEN_WHY: &str = "a merchant was loaded past the block";
const REJOIN_WAITS: [f64; 3] = [15.0, 30.0, 60.0]; // last one repeats
const NO_WINDOW_TRIES: u32 = 5; // rejoins in a row with no Roblox window: stop, retrying won't help
const IN_GAME_S: f64 = 150.0; // after a rejoin, time to really be in game
const OUT_S: f64 = 180.0; // Roblox up, not in game = disconnect
const PLAY_EVERY_S: f64 = 20.0;
const LOOK_EVERY_S: f64 = 1.5; // also how often Eden is looked for
const AFK_EVERY_S: f64 = 300.0; // Roblox kicks after 20 idle min
const AFK_QUIET_S: f64 = 1.5; // jump in a pause this long in your typing,
const AFK_WAIT_S: f64 = 120.0; // or after this long anyway
const AFK_RETRY_S: f64 = 60.0; // a jump Windows would not let through
const EDEN_RETRY_S: f64 = 60.0;
const EDEN_GIVE_UP_S: f64 = 30.0 * 60.0; // path on
const EDEN_AFK_REST_S: f64 = 900.0; // no jumps while the contract is up
const CRACK: &str = "portable crack"; // goes to Eden's spawn
const CRACK_S: f64 = 3.0;
const MERCHANT_STALE_S: f64 = 150.0; // merchants stay ~3 min
const TRIES_MERCHANT: u32 = 3; // retried while the merchant stays
const LATE_RESULT_S: f64 = 8.0; // reel result can be this late
const DAILY_WAIT_S: f64 = 2.0;
const DAILY_LATE_S: f64 = 90.0; // no reset seen: claim anyway
const STATS_FIRST_S: f64 = 30.0;
const STATS_EVERY_S: f64 = 600.0;
const STRAY_EVERY_S: f64 = 20.0; // a cutscene can hide an open window
const STRAY_QUIET_S: f64 = 60.0; // no stray closing while you use mouse or keys
const WALKS: [&str; 5] = ["quest", "memory", "chalice", "craft", "fischl"]; // jobs that walk (the others are menu work)

/// When the last join and the last walk were: just joined = still on the spawn pad.
static SPAWN_AT: Af64 = Af64::new(0.0);
static MOVED_AT: Af64 = Af64::new(0.0);
/// Until when the daily rewards wait for the first camera squaring.
static DAILY_BY: Af64 = Af64::new(0.0);
/// The Chalice boost now, for the page too.
pub static CHALICE: Mutex<Option<chalice::Boost>> = Mutex::new(None);

pub fn boost<T>(f: impl FnOnce(&mut chalice::Boost) -> T) -> T {
    f(CHALICE.lock().get_or_insert_with(chalice::Boost::from_cfg))
}

/// What outlives one run: cooldowns, and the quests it read.
#[derive(Default)]
pub struct Keep {
    pub item_due: HashMap<String, f64>,
    pub item_miss: HashMap<String, u32>,
    /// Only the first Start since the app opened goes straight to the board. A later one (often a stop to join a biome by
    /// hand) keeps the board's schedule and the quests it read.
    pub quest_seen: bool,
    pub quest_on: bool,
    /// Delivery title -> clear fails (0 = may have gone through).
    pub tried: HashMap<String, u32>,
    /// The next visit walks the board even with every slot taken.
    pub look_board: bool,
    /// The biome a Resonance quest waits for.
    pub grail_wait: Option<String>,
    /// Last board visit, for the visit cap.
    pub board_at: f64,
    pub hunt_rest: f64,
}
static KEEP: Mutex<Option<Keep>> = Mutex::new(None);

pub struct Run {
    pub keep: Keep,
    pub fisher: Option<Fisher>,
    pool: Option<fish::Pool>,
    pub vip: bool,
    alive: Arc<Flag>, // this play()'s connection watcher
    out_since: Option<f64>,
    look_at: f64,
    played_at: f64,
    played: bool,
    daily_at: f64,
    browser: bool,
    pub crack_on: bool,
    pub in_dimension: bool,
    eden_leave: Vec<String>,
    eden_back: bool,
    pub selector_biome: Option<String>,
    pub selector_due: f64,
    pub selector_refused: u32,
    pub selector_missed: u32,
    pub selector_stray: u32,
    pub br_used: Option<f64>,
    pub br_try: usize,
    pub items_held: Option<String>,
    pub craft_turn: usize,
    pub craft_short: u32,
    pub memory_due: f64,
    pub memory_fails: u32,
    pub fischl_due: f64,
    pub quest_look: f64,
    pub chalice_tries: HashMap<(String, u64), u32>,
    pub chalice_at: f64,
    pub equip_fails: u32,
    pub abyssal_on: bool,
}

impl Run {
    /// From the settings as they are at Start.
    pub fn new() -> Run {
        let sel = Some(cfg::text("selector_biome")).filter(|b| cfg::on("selector_on") && selector::DRIVES.iter().any(|d| d.0 == b));
        let mut keep = KEEP.lock().take().unwrap_or_default();
        if !keep.quest_seen {
            keep.quest_seen = true;
            QUEST_DUE.set(NEVER);
        }
        boost(|_| ());
        Run {
            keep,
            fisher: None,
            pool: None,
            vip: cfg::on_or("fish_vip", true),
            alive: Arc::new(Flag::new(false)),
            out_since: None,
            look_at: 0.0,
            played_at: 0.0,
            played: false,
            daily_at: NEVER,
            browser: cfg::on("rejoin_browser"),
            crack_on: cfg::on("eden_on"),
            in_dimension: true,
            eden_leave: cfg::list("eden_leave"),
            eden_back: false,
            selector_due: if sel.is_some() { mono() } else { NEVER },
            selector_biome: sel,
            selector_refused: 0,
            selector_missed: 0,
            selector_stray: 0,
            br_used: None,
            br_try: 0,
            items_held: None,
            craft_turn: 0,
            craft_short: 0,
            // the stand's time and the next restock from the last run hold
            memory_due: if cfg::on("memory_on") { mono() + saved_left("memory_at", crate::turns::MEMORY_EVERY_S) } else { NEVER },
            memory_fails: 0,
            fischl_due: if cfg::on("fischl_on") { mono() + saved_left("fischl_at", crate::turns::FISCHL_EVERY_S + 120.0) } else { NEVER },
            quest_look: 0.0,
            chalice_tries: HashMap::new(),
            chalice_at: 0.0,
            equip_fails: 0,
            abyssal_on: false,
        }
    }

    /// After a panic or an error: nothing keeps pulling windows forward.
    pub fn crashed(&mut self) {
        self.pool = None;
        *game::INTERRUPT.lock() = None;
        HUNTING.set(false);
        REJOINING.set(false);
        RESTING.set(false);
        CRAFT.lock().at_cauldron = false;
    }

    /// The run is over: what the next one goes on with is put aside.
    pub fn end(&mut self) {
        self.alive.set(false);
        self.pool = None;
        self.fisher = None;
        *KEEP.lock() = Some(std::mem::take(&mut self.keep));
    }

    // ------------------------------------------------------------------ one go
    fn new_fisher(tag: Option<String>, vip: bool) -> Fisher {
        let end = tag.map_or(String::new(), |n| format!(" alt=\"{n}\""));
        let full = cfg::on_or("fish_full_check", true);
        let o = fishing::Options {
            vip,
            sell_every: if full { 0 } else { cfg::num("fish_sell", 0.0).max(0.0) as u32 },
            sell_amount: cfg::num("fish_sell_amount", 10.0).max(1.0) as u32,
            sell_all: cfg::on_or("fish_sell_all", true),
            full_check: full,
            paths: fishing_paths::imported(),
        };
        let mut f = Fisher::new(o, Arc::new(move |m: &str| note!("fishing", "{m}{end}")));
        f.alive = Box::new(|| BEAT.set(mono()));
        f
    }

    fn start_fishing(&mut self) {
        self.fisher = None;
        self.pool = None;
        if cfg::on("fish_on") {
            let mut f = Self::new_fisher(None, self.vip);
            f.report = Some(Arc::new(|d: &str| post_fishing(d)));
            f.shop_list = Box::new(fishing::shop_wanted); // auto-buy on the main account only
            // skip the reset right after a join, not after a quest or other walk
            f.joined = Box::new(|| if SPAWN_AT.get() > MOVED_AT.get() { SPAWN_AT.get() } else { 0.0 });
            if fish::wanted() {
                let make: fish::Make = Box::new(|name, uid| {
                    let mut f = Self::new_fisher(Some(name.into()), fish::vip(uid));
                    let n = name.to_string();
                    f.report = Some(Arc::new(move |d: &str| post_fishing(&format!("{n}: {d}"))));
                    f
                });
                self.pool = Some(fish::Pool::new(make, &f, Box::new(|name| biomes::stays(&fish::biome_of(name)))));
            }
            self.fisher = Some(f);
        }
        *FISH.lock() = self.fisher.as_ref().map(|f| f.s.clone());
    }

    pub fn play(&mut self) -> R<()> {
        self.alive.set(false); // the last go's watcher
        self.alive = Arc::new(Flag::new(true));
        BEAT.set(mono()); // before ABORT clears: that watcher may still look
        game::ABORT.store(false, Ordering::Relaxed);
        game::fresh_session();
        game::set_pace(speed_of(&cfg::get("pc_speed")));
        *STATS.lock() = Some(Stats::new());
        note!("run", "run_start device=\"{}\"", device_line());
        JOINED_AT.set(mono()); // wherever Start finds the character: not known at spawn
        MOVED_AT.set(mono());
        *NEED_REJOIN.lock() = None;
        self.out_since = None;
        {
            let mut w = WATCH.lock();
            *w = Watch::new();
            w.poll();
        }
        if !game::roblox_running() {
            want_rejoin("Roblox is not running");
        } else if MERCHANTS.on() && RECONNECT.on() && !multi_live() && merchant_preloaded() {
            note!("merchant", "WARN merchant_preloaded action=reopen_roblox at=start");
            game::close_roblox(15.0);
            want_rejoin("a merchant was loaded before the block");
        }
        PAST_BLOCK.set(false);
        BEAT.set(mono());
        if !self.ready_to_play() {
            input::release_all(true);
            note!("run", "run_end reason=\"Roblox not ready\" stop_pressed={}", game::aborted());
            return Ok(());
        }
        fit_roblox();
        daily_later(); // joined by hand before Start
        let mut seer = self.crack_on.then(eden::Watcher::new);
        let mut afk_due = mono() + AFK_EVERY_S;
        let mut stray_due = mono() + STRAY_EVERY_S;
        self.daily_at = biomes::next_daily();
        self.start_fishing();
        let mut stats_due = mono() + STATS_FIRST_S;
        phase("running");
        while !game::aborted() {
            BEAT.set(mono()); // the watchdog is for a hung call
            update_idle(); // a switch turned on mid-run brings its clicks back
            let why = NEED_REJOIN.lock().clone();
            if let Some(why) = why {
                *MERCHANT.lock() = None;
                if why != REOPEN_WHY {
                    app::new_server(); // same server after a reopen: its merchant was seen
                }
                if let Some(f) = &self.fisher {
                    f.s.hold.set(false);
                    f.s.pause.set(false);
                }
                if !self.reconnect() {
                    note!("run", "ERROR run_stop reason=\"could not get back in\"");
                    tell("Could not get back in", "Macro stopped", BAD, "Connection", None);
                    break;
                }
                joined();
                PAST_BLOCK.set(false);
                self.in_dimension = false; // new servers start in the main dimension
                fit_roblox();
                self.lost();
                if self.crack_on && NEED_REJOIN.lock().is_none() {
                    self.use_crack(&halt, "back to Eden's dimension after the rejoin");
                }
            }
            let line_out = self.line_out();
            if PAST_BLOCK.on() && MERCHANTS.on() && RECONNECT.on() && MERCHANT.lock().is_none() && !line_out && !biomes::stays(&biome()) {
                PAST_BLOCK.set(false);
                note!("merchant", "WARN merchant_preloaded action=reopen_roblox at=run");
                game::close_roblox(15.0);
                sleep(2.0); // closing Roblox can swallow it
                want_rejoin(REOPEN_WHY);
                continue;
            }
            self.check_in_game();
            if NEED_REJOIN.lock().is_some() {
                continue;
            }
            // not fishing: Roblox may be behind your windows, or you may be playing (opening windows)
            let shown = self.fisher.is_some() || game::in_front() && input::user_idle_s() >= STRAY_QUIET_S;
            if mono() >= stray_due && !cut() && !fishing_now() && shown {
                stray_due = mono() + STRAY_EVERY_S;
                self.close_strays();
            }
            if self.crack_on && !halt() && MERCHANT.lock().is_none() {
                self.eden_biome_turn(); // before Auto pop: a picked biome's potions go on in the main world
            }
            let pop = POP.lock().clone().filter(|_| !halt());
            if let Some(b) = pop {
                if fishing_now() {
                    // land this fish first
                    if let Some(f) = self.fisher.as_ref().filter(|f| !f.s.pause.swap(true)) {
                        let _ = f;
                        note!("pop", "wait_for_catch biome=\"{}\"", pretty(&b));
                    }
                } else {
                    self.drop_fishing(&format!("fishing_dropped for=pop biome=\"{}\"", pretty(&b)));
                    self.shut_selector();
                    self.pop_turn();
                    self.lost();
                    continue;
                }
            }
            let due = MERCHANT.lock().clone();
            if let Some((name, came)) = due {
                if mono() - came > MERCHANT_STALE_S {
                    let age = mono() - came;
                    note!("merchant", "WARN merchant_stale name=\"{name}\" age_s={age:.0} limit_s={MERCHANT_STALE_S} action=skip");
                    *MERCHANT.lock() = None;
                } else if !halt() {
                    self.drop_fishing(&format!("fishing_dropped for=merchant name=\"{name}\""));
                    MERCHANT_TRIES.fetch_add(1, Ordering::Relaxed);
                    self.shut_selector();
                    if self.collect_merchant(&name) || MERCHANT_TRIES.load(Ordering::Relaxed) >= TRIES_MERCHANT {
                        *MERCHANT.lock() = None;
                        MERCHANT_TRIES.store(0, Ordering::Relaxed);
                    }
                    MOVED_AT.set(mono()); // a merchant teleport or walk
                    self.lost();
                    continue;
                }
            }
            if mono() >= stats_due && !cut() {
                // saved every 10 min, so "Last hour" is about an hour
                stats_due = mono() + STATS_EVERY_S;
                self.stats_turn(false, shown && !self.line_out()); // a screen read: never mid-catch
            }
            self.jobs(shown);
            if let Some(s) = seer.as_mut().filter(|_| !halt()) {
                if s.seen() {
                    self.eden_found();
                    MOVED_AT.set(mono());
                    afk_due = mono() + EDEN_AFK_REST_S;
                    nap(eden::COOLDOWN_S, &cut);
                    self.lost();
                }
            }
            if self.fisher.is_some() && !catching() && (!cut() || fishing_now()) {
                self.fish();
                continue;
            }
            if cfg::on_or("anti_afk", true) && mono() >= afk_due && !halt() {
                afk_due = mono() + if self.jump() { AFK_EVERY_S } else { AFK_RETRY_S };
            }
            RESTING.set(true);
            nap(LOOK_EVERY_S, &game::aborted);
            let _g = input::INPUT_LOCK.lock(); // an alt's SC + BR visit finishes first
            RESTING.set(false);
        }
        self.pool = None;
        input::release_all(true);
        self.stats_turn(true, true);
        self.alive.set(false);
        if app::restarting() {
            note!("run", "run_end reason=stall");
        } else {
            note!("run", "run_end stop_pressed={}", game::aborted());
        }
        Ok(())
    }

    /// Everything that gets a turn between fish, most urgent first.
    fn jobs(&mut self, shown: bool) {
        if cfg::on("auto_items") && !game::aborted() && self.items_due() {
            self.between_fish("items", "SC/BR due", |s| s.spend_items());
        }
        let free = |due: f64| mono() >= due && !cut();
        if free(self.selector_due) && one_of(&biome(), &hold_biomes()).is_none() && !self.selector_landed() {
            self.between_fish("selector", "Biome Selector due", |s| s.selector_turn());
        }
        if biomes::utc_now() >= self.daily_at && !cut() && shown {
            self.between_fish("daily", "daily rewards reset", |s| {
                claim_daily();
                s.daily_at = biomes::next_daily();
                std::thread::spawn(app::sync_clock);
                Ok(())
            });
        }
        if mono() >= DAILY_BY.get() && !cut() && !fishing_now() && game::AFTER_ALIGN.lock().take().is_some() {
            claim_daily();
        }
        self.craft_jobs();
        if self.fisher.is_some() && !cut() && !tools::afk_due().is_empty() {
            // fishing never naps: the other windows get theirs between fish
            self.between_fish("multi", "alt Anti-AFK due", |_| {
                for (pid, ok) in tools::afk_now(&cut) {
                    note!("multi", "Anti-AFK: alt {pid} {} (between fish)", if ok { "kept active" } else { "skipped" });
                }
                Ok(())
            });
        }
        if free(EQUIP_DUE.get()) {
            let aura = EQUIP_AURA.lock().clone().unwrap_or_default();
            self.between_fish("equip", &format!("putting {aura} back on"), |s| s.equip_turn());
        }
        if free(self.memory_due) && cfg::on("memory_on") {
            self.between_fish("memory", "Memory Match due", |s| s.memory_turn()); // switched off mid-run: not played
        }
        if free(self.fischl_due) && cfg::on("fischl_on") {
            self.between_fish("fischl", "Fischl shop due", |s| s.fischl_turn());
        }
        if cfg::on("chalice_on") && !cut() && self.chalice_wanted().is_some() {
            self.between_fish("chalice", "Chalice boost", |s| s.chalice_turn());
        }
        self.quest_jobs();
    }

    fn quest_jobs(&mut self) {
        let on = cfg::on("quest_on");
        if on != self.keep.quest_on {
            // on at Start or switched on mid-run: go soon
            self.keep.quest_on = on;
            QUEST_DUE.set(if on { mono() } else { NEVER });
        }
        if on && !cut() && mono() >= self.quest_look {
            self.quest_look = mono() + 30.0; // how often the Quests dot is looked for
            let here = Some(biome()).filter(|b| !b.is_empty()).unwrap_or_else(crate::grail::current_biome);
            if QUEST_DUE.get() > mono() && questboard::badge() {
                note!("quest", "quest_dot_seen");
                QUEST_DUE.set(mono());
                self.keep.look_board = true;
            } else if questboard::waits_for(&here) {
                note!("quest", "resonance_biome_started biome={here}");
                self.keep.grail_wait = None;
                QUEST_DUE.set(mono());
            }
        }
        if on && mono() >= QUEST_DUE.get() && !cut() {
            let held = self.board_wait();
            if held > 0.0 {
                QUEST_DUE.set(mono() + held); // visit cap: due later
                note!("quest", "quest_board_capped wait_s={held:.0}");
            } else {
                self.between_fish("quest", "Quest Board due", |s| s.quest_turn());
            }
        }
    }

    /// One step of fishing, then a turn for the alts.
    fn fish(&mut self) {
        let Some(f) = self.fisher.as_mut() else { return };
        if f.s.pause.on() && !f.s.line_out.on() {
            f.s.pause.set(false);
            f.s.recast.set(f.s.at_spot.on());
        }
        let walks = f.s.rejoin.lock().is_none(); // a step walks to the spot or fishes there: off the pad
        if std::mem::take(&mut CRAFT.lock().order) {
            f.bought = None;
            f.to_buy = Some(("Lucky Potion".into(), Some(CRAFT_LUCKIES)));
        }
        if let Some(p) = self.pool.as_mut() {
            p.main_step();
        }
        let stop: Halt = if fishing_now() { &catching } else { &cut };
        if let Err(e) = f.step(stop, if self.pool.is_some() { 0.05 } else { LOOK_EVERY_S * 4.0 }) {
            note!("fishing", "ERROR fishing_step_failed msg=\"{e}\"");
            f.s.lost();
            nap(LOOK_EVERY_S, &game::aborted);
        }
        if walks {
            MOVED_AT.set(mono());
        }
        if let Some(p) = self.pool.as_mut() {
            p.turn(&cut, &catching);
        }
        if !biomes::stays(&biome()) {
            // a rejoin would lose the biome
            if let Some(why) = f.s.rejoin.lock().take() {
                if RECONNECT.on() {
                    game::close_roblox(15.0);
                    want_rejoin(&why);
                } else {
                    note!("fishing", "WARN rejoin_skipped why=\"{why}\" reconnect=false");
                }
            }
        }
        BEAT.set(mono());
    }

    pub fn lost(&self) {
        if let Some(f) = &self.fisher {
            f.s.lost();
        }
    }
    pub fn line_out(&self) -> bool {
        self.fisher.as_ref().map_or(false, |f| f.s.line_out.on())
    }
    /// Joined and nothing walked since (Start counts as a walk): still on the spawn pad, so no reset first.
    pub fn at_spawn(&self) -> bool {
        SPAWN_AT.get() > MOVED_AT.get() && !self.fisher.as_ref().map_or(false, |f| f.s.at_spot.on())
    }

    /// Menu work between fish, never with a line out.
    pub fn between_fish(&mut self, tag: &str, why: &str, work: impl FnOnce(&mut Self) -> R<()>) {
        if let Some(f) = self.fisher.as_ref().filter(|f| f.s.at_spot.on() && f.s.line_out.on()) {
            if !f.s.pause.swap(true) {
                note!(tag, "wait_for_catch task=\"{why}\"");
            }
            return;
        }
        if self.fisher.is_some() && fishing::window_state() == Some(fishing::St::Catch) {
            fishing::close_catch(&cut);
        }
        *game::INTERRUPT.lock() = Some(Arc::new(|| !dropped().is_empty()));
        BEAT.set(mono());
        {
            let _back = Defer(|| *game::INTERRUPT.lock() = None); // also on a panic
            if let Err(e) = work(self) {
                note!(tag, "WARN turn_failed msg=\"{e}\"");
                nap(LOOK_EVERY_S, &cut);
            }
        }
        if WALKS.contains(&tag) {
            MOVED_AT.set(mono()); // off the spawn pad now: the next walk resets first
        }
        if !dropped().is_empty() {
            note!(tag, "interrupted next={}", dropped()); // an open Inventory is reused
        }
        if let Some(f) = &self.fisher {
            f.s.pause.set(false);
            f.s.recast.set(f.s.at_spot.on() && !f.s.line_out.on());
        }
    }

    /// A merchant came or a pop is due: reel in or shut the catch window now, no waiting for the fish.
    fn drop_fishing(&mut self, why: &str) {
        let Some(f) = self.fisher.as_mut() else { return };
        note!("fishing", "{why}");
        f.s.pause.set(false);
        f.s.hold.set(false);
        if !f.s.at_spot.on() {
            // may have been mid-sale at Flarg
            fishing::fclick(fishing::CATCH_X, 0.2); // a catch left up covers the shop too
            points::click("fishingShopCloseButton", 0.2);
            points::leave_dialogue(true);
        } else {
            if f.s.line_out.on() {
                f.reel_in(&halt);
            }
            let end = mono() + LATE_RESULT_S; // the result window can show late
            loop {
                if mono() >= end || halt() {
                    fishing::fclick(fishing::CATCH_X, 0.2); // unread: a centred catch window
                    break;
                }
                match fishing::window_state() {
                    Some(fishing::St::Catch | fishing::St::Failed) => {
                        fishing::close_catch(&halt);
                        break;
                    }
                    Some(fishing::St::Fish) => break,
                    _ => sleep(0.2),
                }
            }
        }
        f.s.line_out.set(false);
    }

    /// Jump in the background: waits for a pause in typing, brings Roblox forward for a moment, then gives focus back.
    fn jump(&mut self) -> bool {
        let Some(w) = game::roblox_window() else {
            note!("run", "WARN afk_jump_skipped why=\"no Roblox window\"");
            return false;
        };
        let end = mono() + AFK_WAIT_S;
        while !game::in_front() && input::user_idle_s() < AFK_QUIET_S && mono() < end {
            if !nap(0.5, &game::aborted) {
                return false;
            }
        }
        if tools::jump(w.hwnd) {
            note!("run", "afk_jump background={}", !game::in_front());
            return true;
        }
        note!("run", "WARN afk_jump_skipped why=\"Roblox would not come forward or keys were held\" again_s={AFK_RETRY_S}");
        false
    }

    /// Read the fish points (not with a line out), log the run stats and add them to the history.
    fn stats_turn(&mut self, last: bool, read: bool) {
        let t = mono();
        let value = if IDLE_ONLY.on() || !read { None } else { stats::read_points_sure() };
        let mut change = 0;
        let line = {
            let mut g = STATS.lock();
            let Some(s) = g.as_mut() else { return };
            if let Some(v) = value {
                change = s.points(v);
            }
            s.save();
            if last {
                s.end = Some(mono());
            }
            s.summary().line()
        };
        match value {
            Some(v) => note!("stats", "points_read value={v} change={change:+} took_s={:.1}", mono() - t),
            None if read => note!("stats", "WARN points_unread took_s={:.1}", mono() - t),
            None => {}
        }
        note!("stats", "{} {line}", if last { "run_stats" } else { "stats" });
    }

    // ------------------------------------------------------------------ Eden
    /// Post Eden, then go sign the contract.
    fn eden_found(&mut self) {
        let ping = cfg::text("eden_ping");
        note!("eden", "eden_seen");
        phase("Eden on screen");
        game::take_foreground(2);
        if cfg::on("eden_record") {
            std::thread::spawn(|| eden::record(eden::RECORD_S, &halt));
        }
        discord::shot(Post::new("Eden Detected", "", GOOD, "Eden"), &ping);
        if !nap(eden::SETTLE_S, &halt) {
            return;
        }
        let (path, began, mut go) = (cfg::on_or("eden_path", true), mono(), 0);
        while !halt() {
            go += 1;
            let tried = mono();
            let ok = self.eden_try(path, go).unwrap_or_else(|e| {
                note!("eden", "WARN eden_attempt_skipped attempt={go} reason=\"{e}\"");
                false
            });
            if ok {
                note!("eden", "contract_signed attempt={go}");
                return discord::shot(Post::new("Eden Obtained", "", GOLD, "Eden"), &ping);
            }
            if halt() {
                return;
            }
            if path && mono() - began >= EDEN_GIVE_UP_S {
                note!("eden", "ERROR contract_give_up waited_s={EDEN_GIVE_UP_S} attempts={go}");
                let text = format!("Tried for {:.0} minutes, giving up", EDEN_GIVE_UP_S / 60.0);
                return tell("Eden Contract not seen", &text, BAD, "Eden", None);
            }
            note!("eden", "WARN contract_missing attempt={go} retry_s={EDEN_RETRY_S}");
            if go == 1 {
                tell("Eden Contract not seen", &format!("Trying again every {EDEN_RETRY_S}s"), BAD, "Eden", None);
            }
            if !nap((EDEN_RETRY_S - (mono() - tried)).max(0.0), &halt) {
                return;
            }
        }
    }

    /// One go at the contract. Later goes reset first, so a Portable Crack brings us back.
    fn eden_try(&mut self, path: bool, go: u32) -> R<bool> {
        if path {
            if go > 1 {
                if !fishing::respawn(&halt)? {
                    return Ok(false);
                }
                self.in_dimension = false;
            }
            if !self.in_dimension && !self.use_crack(&halt, &format!("the Eden walk starts at its spawn (go {go})")) {
                return Ok(false);
            }
            if !game::align_camera(&halt) {
                note!("eden", "WARN camera_align_failed action=skip_walk");
                return Ok(false);
            }
            eden::tilt();
            note!("eden", "eden_walk attempt={go}");
            eden::walk(&halt)?;
            sleep(0.5);
        }
        if halt() {
            return Ok(false);
        }
        input::down("e")?;
        sleep(0.1);
        input::up("e")?;
        if !nap(eden::TALK_S, &halt) {
            return Ok(false);
        }
        if !game::press_point("contract", 0.2) {
            note!("eden", "ERROR contract_press_failed fix=\"Set Contract in Merchants and Eden\"");
            return Ok(false);
        }
        Ok(eden::signed(&halt))
    }

    /// A picked biome on: reset to the main world. It changed: Portable Crack back to Eden's dimension.
    fn eden_biome_turn(&mut self) {
        let away = one_of(&biome(), &self.eden_leave);
        if let (Some(b), true) = (&away, self.in_dimension) {
            note!("eden", "eden_leave biome=\"{}\" action=reset", pretty(b));
            if fishing::respawn(&halt).unwrap_or(false) {
                (self.in_dimension, self.eden_back) = (false, true);
            }
        } else if away.is_none() && self.eden_back {
            self.eden_back = false;
            let b = pretty(&biome());
            self.use_crack(&halt, &format!("the biome changed to {}", if b.is_empty() { "unknown" } else { &b }));
        }
    }

    /// Portable Crack back to Eden's spawn. True once used.
    pub fn use_crack(&mut self, halt: Halt, why: &str) -> bool {
        let say = |m: &str| note!("eden", "{m}");
        if let Some(b) = one_of(&biome(), &self.eden_leave) {
            // waited out in the main world: crack when it ends
            say(&format!("crack_held biome=\"{}\" reason=\"{why}\"", pretty(&b)));
            self.eden_back = true;
            return false;
        }
        say(&format!("crack_use reason=\"{why}\""));
        merchant::WHY.lock().clear();
        MOVED_AT.set(mono()); // to Eden's dimension: not on the spawn pad
        let used = merchant::use_item(CRACK, halt, &say);
        if let Err(e) = &used {
            say(&format!("ERROR crack_failed msg=\"{e}\""));
            self.close_guis();
        }
        let ok = used.unwrap_or(false) && nap(CRACK_S, halt);
        self.in_dimension = ok;
        if !ok && !halt() {
            let w = merchant::WHY.lock().clone();
            tell("Portable Crack not used", if w.is_empty() { "Ensure you have a Portable Crack" } else { &w }, BAD, "Eden", None);
        }
        ok
    }

    /// After a trip that reset the character: back to Eden's dimension, unless something more urgent waits.
    pub fn crack_back(&mut self, after: &str) {
        if self.crack_on {
            self.in_dimension = false;
            if !cut() {
                self.use_crack(&cut, &format!("back to Eden's dimension after {after}"));
            }
        }
    }

    // ------------------------------------------------------------------ merchants
    /// Teleport to the merchant, buy what's wanted, post the shop. False if it is worth another go.
    fn collect_merchant(&mut self, name: &str) -> bool {
        let say = |m: &str| note!("merchant", "{m}");
        let tries = || MERCHANT_TRIES.load(Ordering::Relaxed);
        phase(&format!("going to {name}"));
        let (mut moved, mut got, mut over) = (true, false, true);
        let visit = || -> R<Option<merchant::Visit>> {
            if self.fisher.is_some() && !fishing::respawn(&halt)? {
                return Ok(None);
            }
            game::tilt_up(&halt);
            merchant::collect(name, &wanted(name), &halt, &say).map(Some)
        };
        match visit() {
            Ok(None) => {}
            Ok(Some(merchant::Visit::Done(found, bought))) => {
                got = true;
                let items: Vec<&str> = found.values().map(String::as_str).collect();
                let items = if items.is_empty() { "Could not read the items".into() } else { items.join(", ") };
                let list = if bought.is_empty() { "Nothing".into() } else { bought.join("\n") };
                let p = Post::new(format!("Merchant Items - {name}"), "", discord::merchant_colour(name), "Merchant");
                discord::shot(p.field("Item list", items, false).field("Bought", list, false), "");
                merchant::close_shop();
            }
            Ok(Some(v)) => {
                over = false;
                moved = !matches!(v, merchant::Visit::NoTeleport); // no teleport: no crack needed
                if moved {
                    // a teleporter went and no shop: one more teleport at most
                    MERCHANT_TRIES.fetch_max(TRIES_MERCHANT - 1, Ordering::Relaxed);
                }
                let w = merchant::WHY.lock().clone();
                let w = if w.is_empty() { "The shop did not open".into() } else { w };
                if !halt() && tries() >= TRIES_MERCHANT {
                    tell(&format!("Could not open {name}'s shop"), &w, BAD, "Merchant", None);
                } else if !halt() {
                    say(&format!("WARN shop_retry name=\"{name}\" reason=\"{w}\""));
                }
                self.close_guis();
            }
            Err(e) => {
                say(&format!("ERROR collect_failed msg=\"{e}\""));
                tell("Merchant collection failed", &format!("`{e}`"), BAD, "Merchant", None);
                MERCHANT_TRIES.store(TRIES_MERCHANT, Ordering::Relaxed); // errors get no second go
                merchant::close_shop();
                self.close_guis();
            }
        }
        if !halt() {
            let back = || {
                if let Err(e) = fishing::respawn(&halt) {
                    say(&format!("WARN respawn_failed msg=\"{e}\""));
                }
            };
            if moved {
                back();
            }
            let fails = game::ALIGN_FAILS.load(Ordering::Relaxed);
            if !game::align_camera(&halt) && moved && !halt() {
                game::screenshot("merchant_after.png");
                say("WARN merchant_leftover shot=merchant_after.png action=close_and_retry");
                game::ALIGN_FAILS.store(fails, Ordering::Relaxed); // not a strike till the cleanup is tried
                merchant::close_shop();
                self.close_guis();
                back();
                game::align_camera(&halt);
            }
        }
        if moved {
            self.in_dimension = false;
            // the crack waits if this merchant is retried
            if self.crack_on && !halt() && (got || tries() >= TRIES_MERCHANT) {
                self.use_crack(&halt, &format!("back to Eden's dimension after {name}"));
            }
        }
        over
    }

    // ------------------------------------------------------------------ getting into the game
    /// Roblox open and connected? Rejoins if not.
    fn ready_to_play(&mut self) -> bool {
        let mut why = WATCH.lock().trouble(f64::INFINITY);
        if let Some(w) = why.as_ref().filter(|_| game::roblox_running() && game::find_play().is_none()) {
            // old disconnect lines; no Play button = in game
            note!("run", "WARN stale_disconnect why=\"{w}\" in_game=true action=start");
            WATCH.lock().forget(); // else the watcher rejoins on the old line
            why = None;
        }
        // started only now: it would flag the old line before the check above clears it
        let alive = self.alive.clone();
        std::thread::spawn(move || app::watch_connection(alive));
        if let Some(w) = why {
            want_rejoin(&w);
        }
        let asked = NEED_REJOIN.lock().clone();
        if let Some(w) = asked {
            if !self.reconnect() {
                tell("Roblox is not ready", &capital(&w), BAD, "Connection", None);
                return false;
            }
            joined();
        }
        true
    }

    /// Get back in game. True once in, false only on Stop; the connection watcher waits meanwhile.
    fn reconnect(&mut self) -> bool {
        REJOINING.set(true);
        let _off = Defer(|| REJOINING.set(false));
        let out = mono();
        let back = self.get_back();
        let gone = mono() - out; // SC/BR cooldowns don't run while out of the game
        self.keep.item_due.values_mut().for_each(|d| *d += gone);
        back
    }

    fn get_back(&mut self) -> bool {
        let why = NEED_REJOIN.lock().take().unwrap_or_default();
        let link = server_link();
        self.out_since = None;
        let fresh_watch = || *WATCH.lock() = Watch::new();
        if why.contains("by itself") && connected(&mut Watch::new()) && self.wait_in_game() {
            // past Play before any crack
            note!("connection", "already_in_game why=\"{why}\"");
            daily_later();
            fresh_watch();
            return true;
        }
        let public = why.starts_with(STILL_PUBLIC);
        // frozen: closed and rejoined even with Auto reconnect off
        let frozen = why.starts_with(game::FROZEN);
        if !RECONNECT.on() && !public && !(frozen && game::deeplink(&link).is_some()) {
            return self.wait_for_game(&why);
        }
        note!("connection", "reconnect_start reason=\"{why}\"");
        tell("Reconnecting", &capital(&why), BAD, "Connection", None);
        let (mut k, mut no_window) = (0usize, 0);
        loop {
            BEAT.set(mono());
            if game::aborted() {
                return false;
            }
            let say = |m: &str| {
                note!("connection", "{m}");
                let word = m.split_whitespace().find(|w| !crate::log::LEVELS.contains(w)).unwrap_or("");
                phase(&format!("reconnecting, {}", word.replace('_', " ")));
            };
            let r = game::Rejoin {
                link: &link,
                browser: self.browser,
                frozen: (k > 0 || public || frozen).then(|| why.clone()),
                join_s: if k > 0 { game::JOIN_SLOW_S } else { game::JOIN_S },
            };
            let mut ok = game::rejoin(r, &say, &game::aborted);
            BEAT.set(mono());
            let mut failed = String::new();
            if ok && !self.wait_in_game() {
                (ok, failed) = (false, format!("not in the game {IN_GAME_S} s after joining"));
            }
            fresh_watch();
            if game::aborted() {
                return false;
            }
            if ok {
                note!("connection", "reconnect_done attempt={}", k + 1);
                {
                    let mut c = CRAFT.lock();
                    if !c.list.is_empty() && c.due.is_none() {
                        c.due = Some(mono()); // a lone recipe's Auto is checked once more
                    }
                }
                tell("Rejoined the private server", "", GOOD, "Connection", None);
                daily_later();
                return true;
            }
            no_window = if game::roblox_window().is_none() { no_window + 1 } else { 0 };
            if no_window >= NO_WINDOW_TRIES {
                note!("connection", "ERROR roblox_never_opened tries={no_window} action=stop");
                *STOP_WHY.lock() = "Roblox would not open".into();
                let text = format!(
                    "Roblox would not open after {no_window} tries, so the macro stopped. Check Roblox opens by itself (it may \
                     need an update or a PC restart), then press Start."
                );
                *GAVE_UP.lock() = text.clone();
                tell("Roblox would not open", &text, BAD, "Connection", None);
                game::ABORT.store(true, Ordering::Relaxed);
                return false;
            }
            let wait = REJOIN_WAITS[k.min(REJOIN_WAITS.len() - 1)];
            k += 1;
            let shown = if failed.is_empty() { "see above" } else { &failed };
            note!("connection", "WARN rejoin_failed attempt={k} reason=\"{shown}\" retry_s={wait}");
            let first = if failed.is_empty() { String::new() } else { capital(&failed) + "\n" };
            tell("Could not rejoin", &format!("{first}Trying again in {wait}s"), BAD, "Connection", None);
            if !nap(wait, &game::aborted) {
                return false;
            }
        }
    }

    /// Reconnect off: wait for the game to come back, pressing Play. False on Stop.
    fn wait_for_game(&mut self, why: &str) -> bool {
        note!("connection", "WARN reconnect_off action=wait_for_game reason=\"{why}\"");
        tell("Disconnected", "Auto Reconnect is disabled", BAD, "Connection", None);
        let (mut clicked, mut w) = (0.0, Watch::new());
        while nap(5.0, &game::aborted) {
            if !game::roblox_running() {
                continue;
            }
            if connected(&mut w) {
                note!("connection", "back_in_game");
                tell("Back in the game", "", GOOD, "Connection", None);
                daily_later();
                *WATCH.lock() = Watch::new();
                return true;
            }
            if game::find_play().is_some() && mono() - clicked > PLAY_EVERY_S {
                press_play();
                clicked = mono();
            }
        }
        false
    }

    /// True once in game. No log or no aura counts after 20 s off the title screen.
    fn wait_in_game(&mut self) -> bool {
        let (end, mut clicked, mut clear) = (mono() + IN_GAME_S, 0.0, None);
        let mut w = Watch::new();
        while mono() < end && !game::aborted() {
            if !game::roblox_running() {
                return false;
            }
            w.poll();
            let in_server = w.state == Some(logs::State::Joined);
            if in_server && game::in_game(&w) {
                return true;
            }
            if game::find_play().is_some() || w.in_menu && now() - w.menu_at < game::MENU_S {
                clear = None;
                if mono() - clicked > PLAY_EVERY_S {
                    press_play();
                    clicked = mono();
                }
            } else if w.path.is_none() || in_server {
                if mono() - *clear.get_or_insert_with(mono) > 20.0 {
                    return true;
                }
            }
            sleep(2.0);
        }
        false
    }

    /// Title screen or stuck load: click Play, and after OUT_S call it a disconnect.
    fn check_in_game(&mut self) {
        let t = mono();
        if t < self.look_at || NEED_REJOIN.lock().is_some() {
            return;
        }
        self.look_at = t + 5.0;
        let (logged_in, menu) = {
            let w = WATCH.lock();
            (w.path.is_some() && game::in_game(&w), w.in_menu && now() - w.menu_at < game::MENU_S)
        };
        if !game::roblox_running() || logged_in || !menu && game::find_play().is_none() {
            self.out_since = None;
            if self.played && logged_in {
                self.played = false;
                daily_later();
            }
            return;
        }
        let since = *self.out_since.get_or_insert(t);
        if t - self.played_at > PLAY_EVERY_S {
            press_play();
            self.played_at = t;
            self.played = true;
        }
        if t - since > OUT_S {
            note!("connection", "WARN not_in_game for_s={OUT_S}");
            self.out_since = None;
            want_rejoin(&format!("not in a game for {:.0} minutes", OUT_S / 60.0));
        }
    }

    // ------------------------------------------------------------------ windows left open
    /// Shut a Biome Selector window left up by a cut-short use; it covers the Inventory.
    fn shut_selector(&mut self) {
        if self.selector_stray > 0 {
            self.selector_stray = if selector::shut() { 0 } else { self.selector_stray - 1 };
        }
    }

    /// Shut any window, talk or Daily Rewards left open over what fishing, selling and items press.
    fn close_strays(&mut self) {
        if IDLE_ONLY.on() {
            return;
        }
        self.shut_selector();
        let shut = |w: &str| note!("menus", "stray_closed window={w}");
        if points::dialogue_up() {
            shut("talk");
            points::leave_dialogue(true);
        }
        if points::skip_talk(&|m| note!("menus", "{m}")) {
            shut("talk_box");
        }
        if game::shut_daily() {
            shut("daily_rewards");
        }
        if memmatch::shut_board() {
            shut("memory_match");
        }
        if !game::inventory_open() {
            return;
        }
        shut("inventory");
        self.close_guis();
        if let Some(f) = &self.fisher {
            f.s.line_out.set(false);
            f.s.recast.set(f.s.at_spot.on());
        }
    }

    pub fn close_guis(&self) {
        if self.fisher.is_some() && matches!(fishing::window_state(), Some(fishing::St::Catch | fishing::St::Failed)) {
            fishing::close_catch(&game::aborted); // it sits over the Inventory
        }
        game::close_guis();
    }

    /// Reset, walk to Stella and open her screen; a walk that ends somewhere else is walked once more.
    pub fn to_cauldron(&mut self) -> R<bool> {
        let mut route = craftpath::walk("cauldron", self.vip);
        if self.vip && cfg::on("walk_abyssal") && self.abyssal() {
            route = craftpath::abyssal();
        }
        for go in 1..=2 {
            let why = if !fishing::respawn(&cut)? {
                "the reset did not go through"
            } else if !game::align_camera(&cut) {
                "the camera could not be set"
            } else if !fishing::walk(route, &cut)? {
                return Ok(false);
            } else if crate::crafter::open_cauldron(&cut)? {
                return Ok(true);
            } else {
                points::leave_dialogue(true); // E on Stella opens her talk
                "E at the end of the walk opened nothing (the walk went off course)"
            };
            if cut() {
                return Ok(false);
            }
            note!("craft", "WARN cauldron_walk_failed attempt={go}/2 reason=\"{why}\"");
        }
        Ok(false)
    }
}

pub fn want_rejoin(why: &str) {
    *NEED_REJOIN.lock() = Some(why.into());
}
pub fn still_public() {
    want_rejoin(&format!("{STILL_PUBLIC} after the Player Hunt")); // retried till home
}

fn joined() {
    JOINED_AT.set(mono());
    SPAWN_AT.set(mono());
}

/// True if the log shows we're in game.
fn connected(w: &mut Watch) -> bool {
    w.poll();
    game::roblox_running() && w.state == Some(logs::State::Joined) && game::in_game(w)
}

/// Resize a windowed Roblox to a known size.
fn fit_roblox() {
    if !IDLE_ONLY.on() {
        game::fit_window(&|m| {
            note!("window", "{m}");
            if m.contains("F11") {
                ui::notice(m, ui::BAD, 6000);
            }
        });
    }
}

/// Click Play where it's seen, else the calibrated spot.
fn press_play() {
    if IDLE_ONLY.on() {
        return;
    }
    let via = if let Some((x, y)) = game::find_play() {
        input::click(x, y, false);
        "seen"
    } else if game::press_point("play", 1.0) {
        if game::load_points().contains_key("play") { "set_play" } else { "built_in" }
    } else {
        return;
    };
    note!("connection", "play_pressed via={via}");
}

/// Daily rewards after the first reset and camera squaring since joining: the window shows late.
fn daily_later() {
    *game::AFTER_ALIGN.lock() = Some(Box::new(claim_daily));
    DAILY_BY.set(mono() + DAILY_LATE_S);
}

/// Claim daily rewards, after every Play back into the game.
fn claim_daily() {
    use game::{Daily, DailyDone::*};
    if game::aborted() || IDLE_ONLY.on() {
        return;
    }
    game::paced(DAILY_WAIT_S);
    let said = match game::daily_by_clicks(&game::stopped) {
        Closed(Daily::Claim) => "daily_claimed",
        Closed(Daily::Claimed) => "daily_already_claimed action=closed",
        NoWindow => "daily_window_missing",
        StayedUp => "WARN daily_check_failed",
    };
    note!("daily", "{said}");
}

/// Fishing failsafe screenshot to the webhooks.
fn post_fishing(detail: &str) {
    discord::shot(Post::new("Fishing failsafe", head(detail, 3900), BAD, "Fishing"), "");
}

