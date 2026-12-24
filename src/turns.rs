//! The jobs the main loop does between fish: items, Biome Selector, potions, crafting, Memory Match, Fischl, the Quest
//! Board, the Chalice and the kept aura.
use crate::app::*;
use crate::discord::{BAD, GOOD, INFO};
use crate::run::{boost, still_public, Run};
use crate::util::{mono, now, R};
use crate::{biomes, cfg, chalice, clipper, crafter, craftpath, equip, fischl, fishing, game, grail, memmatch, points};
use crate::{potions, questboard, selector};
use biomes::{base, colour, one_of, pretty};
use questboard::{Gave, Plan};

pub const MEMORY_EVERY_S: f64 = 12.0 * 3600.0 + 60.0; // 12 h after a game
pub const FISCHL_EVERY_S: f64 = 24.0 * 3600.0; // his shop's own timer says when, this if it can't be read
const MEMORY_RETRY_S: f64 = 15.0 * 60.0; // doubles up to 2 h
const BR_CHECK_S: f64 = 20.0; // a Biome Randomizer that worked starts a biome by then
const BR_AGAIN_S: [f64; 3] = [60.0, 120.0, 240.0]; // else (still on cooldown, or another player's BR) again after
const SELECTOR_RETRY_S: f64 = 5.0 * 60.0; // after an unstable biome
const SELECTOR_REFUSED_S: f64 = 11.0 * 60.0; // 3 refusals outlast the 20 min cooldown
const SELECTOR_REFUSALS: u32 = 3; // likely out of that Drive
const SELECTOR_MISSES: u32 = 3;
const CRAFT_POINTS_S: f64 = 5.0 * 60.0; // too few fish points: look again (the next sale reads them)
const CRAFT_RETRY_S: f64 = 10.0 * 60.0; // after a failed buy or cauldron trip
const QUEST_EVERY_S: f64 = 3600.0; // a new paper an hour, while a slot is free
const QUEST_RETRY_S: f64 = 15.0 * 60.0;
const QUEST_SOON_S: f64 = 120.0; // back to the board after a delivery or a hunt
const HUNT_REST_S: f64 = 3600.0; // a Player Hunt that gave up waits this long before the next one
const CHALICE_TRIPS: u32 = 2; // Grail trips per biome that don't get an offer in, then left alone
const CHALICE_RETRY_S: f64 = 60.0;
const EQUIP_RETRY_S: f64 = 5.0 * 60.0;
const EQUIP_TELL_AT: u32 = 3; // failed tries in a row before the kept aura posts

fn or<'a>(s: &'a str, other: &'a str) -> &'a str {
    if s.is_empty() { other } else { s }
}
/// 2 raised, for waits that double.
fn double(n: u32) -> f64 {
    2f64.powi(n.min(20) as i32)
}
fn same_aura(a: &str, b: &str) -> bool {
    clipper::norm(a) == clipper::norm(b)
}
fn put_on(aura: &str) -> bool {
    let no = |_: f64| false;
    equip::equip(aura, &cut, &|m| note!("equip", "{m}"), &no, &|_| None).unwrap_or_else(|e| {
        note!("equip", "WARN equip_skipped msg=\"{e}\"");
        false
    })
}

impl Run {
    // ------------------------------------------------------------------ the kept aura
    /// Put the kept aura back on; backs off when it fails.
    pub fn equip_turn(&mut self) -> R<()> {
        let Some(aura) = EQUIP_AURA.lock().clone() else {
            EQUIP_DUE.set(NEVER);
            return Ok(());
        };
        let say = |m: &str| note!("equip", "{m}");
        let since = |s: f64| s.max(RUN_WALL.get());
        let logged = |s: f64| {
            let (name, at) = AURA.lock().clone();
            !name.is_empty() && same_aura(&name, &aura) && at >= since(s)
        };
        let other = |s: f64| {
            let (name, at) = AURA.lock().clone();
            (!name.is_empty() && name != "_None_" && !same_aura(&name, &aura) && at >= since(s)).then_some(name)
        };
        EQUIP_DUE.set(NEVER);
        EQUIP_BUSY.set(mono());
        let on = equip::equip(&aura, &cut, &say, &logged, &other).unwrap_or_else(|e| {
            say(&format!("ERROR equip_failed msg=\"{e}\""));
            self.close_guis();
            false
        });
        EQUIP_BUSY.set(mono());
        if on {
            self.equip_fails = 0;
        } else if cut() {
            EQUIP_DUE.set(mono());
        } else {
            self.equip_fails += 1;
            let wait = (EQUIP_RETRY_S * double(self.equip_fails - 1)).min(3600.0); // 5, 10, 20, 40, 60 minutes
            EQUIP_DUE.set(mono() + wait);
            say(&format!("WARN equip_retry attempt={} retry_s={wait:.0}", self.equip_fails));
            if self.equip_fails == EQUIP_TELL_AT {
                // once per losing streak
                let text = format!("Tried {} times, trying again in {:.0} minutes", self.equip_fails, wait / 60.0);
                tell(&format!("Could not put {aura} back on"), &text, BAD, "Aura", game::shot_png());
            }
        }
        Ok(())
    }

    /// Abyssal Hunter on for a walk. True if it is worn.
    pub fn abyssal(&mut self) -> bool {
        ABYSSAL_AT.set(mono());
        self.abyssal_on = put_on(ABYSSAL);
        ABYSSAL_AT.set(mono());
        self.abyssal_on
    }

    /// After an Abyssal walk: your own aura back on, or Abyssal off if none is set.
    fn abyssal_off(&mut self) {
        if !self.abyssal_on || cut() {
            return;
        }
        ABYSSAL_AT.set(mono());
        let own = EQUIP_AURA.lock().clone().filter(|a| !same_aura(a, ABYSSAL));
        let ok = match own {
            Some(a) => put_on(&a),
            None => equip::unequip(ABYSSAL, &cut, &|m| note!("equip", "{m}")).unwrap_or(false),
        };
        self.abyssal_on = !ok;
        ABYSSAL_AT.set(mono());
    }

    // ------------------------------------------------------------------ SC and BR
    /// A used Biome Randomizer starts a biome. If none did, it was on cooldown: retry soon (it is never used up). After the
    /// last of BR_AGAIN_S (it rolled the biome already on), the normal wait.
    fn br_landed(&mut self) {
        let Some(used) = self.br_used.filter(|u| now() - u >= BR_CHECK_S) else { return };
        self.br_used = None;
        if BIOME_AT.get() >= used || self.br_try >= BR_AGAIN_S.len() {
            self.br_try = 0;
            return;
        }
        let wait = BR_AGAIN_S[self.br_try];
        self.br_try += 1;
        self.keep.item_due.insert(game::BR.into(), mono() + wait);
        note!("items", "WARN br_no_biome_change try={} again_s={wait:.0}", self.br_try);
    }

    fn item_ready(&self, t: &str) -> bool {
        mono() >= self.keep.item_due.get(t).copied().unwrap_or(0.0)
    }

    /// True when an item is due and no "Doesn't use in" biome is on; a hold posts once per biome.
    pub fn items_due(&mut self) -> bool {
        self.br_landed();
        let due = self.item_ready(game::BR) || self.item_ready(game::SC);
        let held = if due { one_of(&biome(), &hold_biomes()) } else { None };
        if let Some(b) = held.as_ref().filter(|b| Some(*b) != self.items_held.as_ref()) {
            let text = format!("{} is on, using them once it ends", pretty(b));
            tell("Holding SC + BR", &text, colour(b), "Auto SC + BR", None);
        }
        self.items_held = held;
        due && self.items_held.is_none()
    }

    /// Use whichever items are due.
    pub fn spend_items(&mut self) -> R<()> {
        let say = |m: &str| note!("items", "{m}");
        let due: Vec<&str> = [game::BR, game::SC].into_iter().filter(|t| self.item_ready(t)).collect();
        if due.is_empty() {
            return Ok(());
        }
        let held = || one_of(&biome(), &hold_biomes()); // read live: a biome can start mid-trip
        let began = now(); // a biome from the BR can start before the pass ends
        let got = match game::item_pass(&say, &due, &held) {
            Ok(Some(got)) => got,
            // the Inventory never seen (cutscene): nothing was missing
            Ok(None) => {
                self.keep.item_due.extend(due.iter().map(|t| (t.to_string(), mono() + ITEM_RETRY_S)));
                return Ok(());
            }
            Err(e) => {
                self.keep.item_due.extend(due.iter().map(|t| (t.to_string(), mono() + ITEM_RETRY_S)));
                say(&format!("ERROR items_failed msg=\"{e}\""));
                tell("Auto SC + BR failed", &format!("`{e}`"), BAD, "Auto SC + BR", None);
                self.close_guis();
                return Ok(());
            }
        };
        let done = mono(); // the cooldown starts at Use
        let used = |t: &str| got.iter().any(|g| g == t);
        let cut_by = Some(dropped()).filter(|d| !d.is_empty()).or_else(|| held().map(|_| "hold")); // held ones stay due
        let tried: Vec<&str> = due.iter().copied().filter(|t| used(t) || cut_by.is_none()).collect();
        for t in &tried {
            // one not found again and again: longer waits, up to its cooldown
            let miss = if used(t) { 0 } else { self.keep.item_miss.get(*t).copied().unwrap_or(0) + 1 };
            self.keep.item_miss.insert(t.to_string(), miss);
            let wait = if miss == 0 { item_every(t) + ITEM_SPARE_S } else { (ITEM_RETRY_S * double(miss - 1)).min(item_every(t)) };
            self.keep.item_due.insert(t.to_string(), done + wait);
        }
        if used(game::BR) {
            self.br_used = Some(began);
        }
        for t in due.iter().filter(|t| !tried.contains(t)) {
            say(&format!("item_deferred item=\"{t}\" until={}", cut_by.unwrap_or("")));
        }
        if tried.is_empty() {
            return Ok(());
        }
        let missed = tried.iter().filter(|t| !used(t)).map(|t| pretty(t)).collect::<Vec<_>>().join(", ");
        if got.is_empty() {
            tell("Found nothing to use", &missed, INFO, "Auto SC + BR", None);
        } else {
            let names: Vec<String> = got.iter().map(|t| pretty(t)).collect();
            let rest = if missed.is_empty() { String::new() } else { format!("{missed} wasn't used") };
            tell(&format!("Used a {}", names.join(" and a ")), &rest, INFO, "Auto SC + BR", None);
        }
        if !missed.is_empty() {
            self.close_guis();
        }
        Ok(())
    }

    // ------------------------------------------------------------------ potions
    /// Use each listed potion, in order, while the biome lasts.
    pub fn pop_turn(&mut self) {
        let Some(b) = POP.lock().take() else { return };
        let left = POP_LEFT.lock().take().filter(|l| l.0 == b).map(|l| l.1);
        let mut left = left.unwrap_or_else(|| pop_items().remove(&b).unwrap_or_default());
        let say = |m: &str| note!("pop", "{m}");
        let gone = || one_of(&biome(), &[&b]).is_none();
        let over = || cut() || gone(); // also stops mid-potion
        let shown = || pretty(&biome());
        say(&format!("pop_start biome=\"{}\" now=\"{}\"", pretty(&b), or(&shown(), "unknown")));
        let mut used = vec![];
        for (name, amount) in left.clone() {
            if over() {
                break;
            }
            let n = potions::use_potion(&name, amount, &over, &say).unwrap_or_else(|e| {
                say(&format!("WARN pop_failed potion=\"{name}\" msg=\"{e}\""));
                0
            });
            if n > 0 {
                used.push(format!("{name} x{n}"));
            }
            // done, or not in the Inventory: off the list; cut short: the rest later
            let rest = if cut() { amount.saturating_sub(n) } else { 0 };
            left.retain_mut(|l| {
                if l.0 == name {
                    l.1 = rest;
                }
                l.1 > 0
            });
        }
        self.close_guis();
        if !left.is_empty() && gone() {
            say(&format!("WARN pop_stopped reason=biome_over biome=\"{}\" now=\"{}\"", pretty(&b), or(&shown(), "unknown")));
        } else if !left.is_empty() && cut() && !game::aborted() && POP.lock().is_none() {
            // a rejoin or a merchant cut it short: finish later
            let names: Vec<&str> = left.iter().map(|l| l.0.as_str()).collect();
            say(&format!("WARN pop_interrupted left=[{}] resume=later", names.join(",")));
            *POP_LEFT.lock() = Some((b.clone(), left));
            *POP.lock() = Some(b.clone());
        }
        if !used.is_empty() {
            tell(&format!("Popped in {}", pretty(&b)), &used.join(", "), colour(&b), "Pop", None);
        } else if !over() {
            tell(&format!("Nothing popped in {}", pretty(&b)), "None of the listed potions were found", BAD, "Pop", None);
        }
    }

    // ------------------------------------------------------------------ Biome Selector
    pub fn selector_landed(&self) -> bool {
        let want = self.selector_biome.as_deref().unwrap_or("").replace(' ', "");
        base(&biome()).replace(' ', "") == want
    }

    pub fn selector_turn(&mut self) -> R<()> {
        use selector::Outcome::*;
        let Some(b) = self.selector_biome.clone() else {
            self.selector_due = NEVER;
            return Ok(());
        };
        let say = |m: &str| note!("selector", "{m}");
        let stop = || cut() || one_of(&biome(), &hold_biomes()).is_some(); // a held biome started mid-trip
        let drive = selector::DRIVES.iter().find(|d| d.0 == b).map_or("", |d| d.1);
        let out = selector::use_it(&b, &stop, &say).unwrap_or_else(|e| {
            say(&format!("ERROR selector_failed msg=\"{e}\""));
            self.close_guis();
            Refused
        });
        let t = mono();
        self.selector_refused = if matches!(out, Refused) { self.selector_refused + 1 } else { 0 };
        let missed = matches!(out, NoSelector | NoDrive); // a lost key or a cutscene does this too
        self.selector_missed = if missed { self.selector_missed + 1 } else { 0 };
        match out {
            NoSelector | NoDrive => {
                let wait = (SELECTOR_RETRY_S * double(self.selector_missed - 1)).min(3600.0); // 5-60 min, never give up
                self.selector_due = t + wait;
                let what = if matches!(out, NoSelector) {
                    "No Biome Selector found in the Inventory".into()
                } else {
                    format!("{drive} is not in its list (not unlocked yet?)")
                };
                say(&format!("WARN selector_missing reason=\"{what}\" attempt={} retry_s={wait:.0}", self.selector_missed));
                if self.selector_missed == SELECTOR_MISSES {
                    let text = format!("{what}. Trying again every hour at most");
                    tell("Biome Selector not used", &text, BAD, "Selector", None);
                }
            }
            Refused if self.selector_refused >= SELECTOR_REFUSALS => {
                self.selector_due = NEVER;
                let text = format!("Refused {SELECTOR_REFUSALS} times in a row: out of {drive}?");
                tell("Biome Selector stopped", &text, BAD, "Selector", None);
            }
            Refused => self.selector_due = t + SELECTOR_REFUSED_S,
            Used => {
                self.selector_due = t + selector::EVERY_S;
                tell("Biome Selector used", &format!("{} ({drive})", pretty(&b)), GOOD, "Selector", None);
            }
            Recharging(wait) => {
                self.selector_due = t + wait + ITEM_SPARE_S;
                say(&format!("selector_recharging retry_s={:.0}", wait + ITEM_SPARE_S));
            }
            Stopped => {
                self.selector_due = t;
                self.selector_stray = 3; // its window may be up still, hidden from the close
            }
            Unstable => self.selector_due = t + SELECTOR_RETRY_S,
        }
        Ok(())
    }

    // ------------------------------------------------------------------ crafting
    pub fn craft_jobs(&mut self) {
        let (stage, at) = {
            let c = CRAFT.lock();
            (c.stage, c.at)
        };
        if stage == Some(Stage::Buy) && self.fisher.is_some() {
            let f = self.fisher.as_ref();
            let bought = f.map_or(false, |f| f.to_buy.is_none() && f.bought.map_or(false, |b| b != fishing::Got::Unsure));
            if bought && !CRAFT.lock().order {
                self.lucky_done(); // a sell trip bought them
            } else if mono() >= at && !cut() {
                // no walk for a buy it can't pay
                if fishing::affords("Lucky Potion", Some(CRAFT_LUCKIES)) == Some(false) {
                    note!("craft", "lucky_buy_waiting reason=\"not enough fish points\" recheck_s={CRAFT_POINTS_S}");
                    CRAFT.lock().at = mono() + CRAFT_POINTS_S;
                } else {
                    self.between_fish("craft", "buying Lucky Potions", |s| s.lucky_turn());
                }
            }
        }
        let go = {
            let c = CRAFT.lock();
            let t = mono();
            c.stage == Some(Stage::Cauldron) && t >= c.at || c.due.map_or(false, |d| t >= d) || c.again.is_some()
        };
        if go && !cut() {
            self.between_fish("craft", "to Stella's cauldron", |s| s.cauldron_turn());
        }
    }

    fn lucky_turn(&mut self) -> R<()> {
        CRAFT.lock().order = false;
        note!("craft", "lucky_buy n={CRAFT_LUCKIES} sell=false");
        if let Some(f) = self.fisher.as_mut() {
            f.bought = None;
            f.buy_trip(&cut, "Lucky Potion", CRAFT_LUCKIES)?;
        }
        self.lucky_done();
        Ok(())
    }

    /// After a buy (its own trip or a sell trip): the cauldron's Auto takes them in; short: buy trips later.
    fn lucky_done(&mut self) {
        let Some(f) = self.fisher.as_mut() else { return };
        let got = f.bought;
        if let Some(fishing::Got::N(n)) = got.filter(|g| *g != fishing::Got::N(0)) {
            // even if a merchant cut the walk back short
            f.bought = None;
            note!("craft", "lucky_bought n={n}");
            let text = format!("{n} at Captain Flarg, for the next Heavenly Potion");
            tell("Bought Lucky Potions", &text, GOOD, "Craft", None);
            CRAFT.lock().stage = Some(Stage::Wait);
            self.craft_short = 0;
        } else if !cut() {
            let short = got == Some(fishing::Got::N(0));
            self.craft_short = if short { self.craft_short + 1 } else { 0 };
            let wait = CRAFT_RETRY_S * double(self.craft_short.saturating_sub(1)).min(6.0); // 10, 20, 40, 60 min
            let why = if short { "not enough fish points or sold out" } else { "the shop did not answer" };
            note!("craft", "WARN lucky_buy_failed reason=\"{why}\" attempt={} retry_s={wait:.0}", self.craft_short);
            CRAFT.lock().at = mono() + wait;
            (f.bought, f.to_buy) = (None, None);
        }
    }

    fn cauldron_turn(&mut self) -> R<()> {
        self.lost();
        CRAFT.lock().at_cauldron = true;
        if let Err(e) = self.at_the_cauldron() {
            note!("craft", "WARN cauldron_skipped reason=\"{e}\"");
        }
        crafter::close(&halt); // a reset leaves it up
        points::leave_dialogue(true); // and Stella's talk, if E opened that
        CRAFT.lock().at_cauldron = false;
        self.abyssal_off();
        if cut() {
            // cut off: not straight back
            let later = mono() + CRAFT_RETRY_S;
            let mut c = CRAFT.lock();
            c.due = c.due.map(|d| d.max(later));
            if c.stage == Some(Stage::Cauldron) {
                c.at = c.at.max(later);
            }
        }
        Ok(())
    }

    fn at_the_cauldron(&mut self) -> R<()> {
        use crafter::Started;
        let say = |m: &str| note!("craft", "{m}");
        if !self.to_cauldron()? {
            if !cut() {
                say(&format!("WARN cauldron_closed retry_s={CRAFT_RETRY_S}"));
                let mut c = CRAFT.lock();
                c.at = mono() + CRAFT_RETRY_S;
                c.due = c.due.map(|_| mono() + CRAFT_RETRY_S);
            }
            return Ok(());
        }
        let word = |s: &Started| match s {
            Started::Crafted => "crafted",
            Started::Added => "added",
            Started::Failed => "failed",
        };
        if CRAFT.lock().stage == Some(Stage::Cauldron) {
            let got = crafter::auto_start(&cut, "Heavenly Potion", &say)?;
            say(&format!("craft_result item=\"Heavenly Potion\" result={}", word(&got)));
            match got {
                Started::Crafted => crafted(crafter::LAST_SHOT.lock().clone()),
                Started::Added => {
                    // Auto adds the rest; no revisit
                    say(&format!("craft_pending item=\"Heavenly Potion\" luckies={CRAFT_LUCKIES}"));
                    want_luckies();
                }
                Started::Failed if !cut() => CRAFT.lock().at = mono() + CRAFT_RETRY_S,
                Started::Failed => {}
            }
        }
        let (again, list, due, stage) = {
            let mut c = CRAFT.lock();
            (c.again.take(), c.list.clone(), c.due, c.stage)
        };
        if let Some(name) = again {
            return readd_here(&name);
        }
        if list.is_empty() || !due.map_or(false, |d| mono() >= d) {
            return Ok(());
        }
        let name = list[self.craft_turn % list.len()].clone();
        let got = crafter::auto_start(&cut, &name, &say)?;
        let (made, ok) = (matches!(got, Started::Crafted), !matches!(got, Started::Failed));
        say(&format!("craft_result item=\"{name}\" result={} next_min={:.0}", word(&got), craft_minutes()));
        if made {
            tell("Crafted", &name, GOOD, "Craft", crafter::LAST_SHOT.lock().clone());
            CRAFT.lock().posted = mono();
        }
        if ok {
            self.craft_turn += 1;
        }
        if ok && list.len() == 1 && stage.is_none() {
            CRAFT.lock().due = None; // back once its crafted notification shows
            say(&format!("craft_wait item=\"{name}\" until=crafted_notification"));
        } else if ok || !cut() {
            CRAFT.lock().due = Some(mono() + craft_minutes() * 60.0); // failed: waits its turn too
        }
        if made && stage.is_none() && (list.len() == 1 || cfg::on("craft_readd")) {
            readd_here(&name)?; // standing here: not a walk straight back
        }
        if stage.is_some() && name != "Heavenly Potion" && !cut() {
            crafter::auto_back(&cut, "Heavenly Potion", &say)?; // its Auto took the cauldron's one Auto
        }
        Ok(())
    }

    // ------------------------------------------------------------------ Memory Match and Fischl
    /// Walk to Memory Match and play it, or read when it's back; a started game stops only for Stop or a rejoin.
    pub fn memory_turn(&mut self) -> R<()> {
        use memmatch::Played;
        let say = |m: &str| note!("memory", "{m}");
        self.lost();
        let fresh = self.at_spawn(); // just joined: already where the walk starts
        if fresh {
            say("memory_walk reset=skipped why=just_joined");
        }
        let route = craftpath::walk("memory", self.vip);
        let go = || -> R<Played> {
            if (fresh || fishing::respawn(&cut)?) && game::align_camera(&cut) && fishing::walk(route, &cut)? {
                return memmatch::play(&halt, &say, &cfg::list("memory_skip"));
            }
            Ok(Played::Failed("the walk was cut short"))
        };
        let got = go();
        self.crack_back("Memory Match");
        let why = match got {
            Ok(Played::Pairs(n)) => {
                self.memory_fails = 0;
                self.memory_next(MEMORY_EVERY_S, true);
                let l = memmatch::LAST.lock().clone();
                say(&format!("memory_done pairs={n}/10 reason={} skipped_cards={}", or(l.why, "unknown"), l.skipped));
                let ended = match l.why {
                    "all" => ", ended: every pair found",
                    "halt" => ", ended: stopped early",
                    "time" => ", ended: took too long",
                    "chances" => ", ended: no chances left",
                    "turns" => ", ended: out of turns",
                    "turn_failed" => ", ended: a card could not be read",
                    _ => "",
                };
                let mut text = format!("{n} of 10 pairs{ended}");
                if l.skipped > 0 {
                    text += &format!("\nLeft alone: {} cards on your skip list", l.skipped);
                }
                if !l.won.is_empty() {
                    text += &format!("\nWon: {}", l.won.join(", "));
                }
                tell("Memory match completed", &text, if n == 10 { GOOD } else { INFO }, "Memory Match", l.shot);
                return Ok(());
            }
            Ok(Played::Wait(left)) => {
                self.memory_fails = 0;
                match left {
                    Some(s) => self.memory_next(s + 60.0, true),
                    None => self.memory_next(MEMORY_RETRY_S, false),
                }
                say(&format!("memory_not_ready retry_s={}", left.map_or("unread".into(), |s| format!("{s:.0}"))));
                return Ok(());
            }
            Ok(Played::Failed(why)) => why.to_string(),
            Err(e) => e.to_string(),
        };
        if cut() {
            self.memory_due = mono();
            return Ok(());
        }
        self.memory_fails += 1;
        let wait = MEMORY_RETRY_S * double(self.memory_fails - 1).min(8.0);
        self.memory_next(wait, false);
        say(&format!("WARN memory_failed reason=\"{why}\" attempt={} retry_s={wait:.0}", self.memory_fails));
        Ok(())
    }

    fn memory_next(&mut self, s: f64, keep: bool) {
        self.memory_due = mono() + s;
        if keep {
            let _ = cfg::set("memory_at", ((now() + s) as i64).into());
        }
    }

    /// Walk to Fischl and buy all but the skipped items; an hour later if the walk or shop failed.
    pub fn fischl_turn(&mut self) -> R<()> {
        let say = |m: &str| note!("fischl", "{m}");
        self.lost();
        let route = craftpath::walk("fischl", self.vip);
        let go = || -> R<Option<(Vec<String>, Option<f64>)>> {
            if !(fishing::respawn(&cut)? && game::align_camera(&cut) && fishing::walk(route, &cut)?) {
                return Ok(None);
            }
            fischl::shop(&cfg::list("fischl_skip"), &cfg::list("fischl_points"), &cut, &say, self.vip, cfg::on("vip_plus"))
        };
        let got = go().unwrap_or_else(|e| {
            say(&format!("WARN fischl_skipped reason=\"{e}\""));
            None
        });
        if cut() {
            self.fischl_due = mono();
            return Ok(());
        }
        let Some((got, left)) = got else {
            self.fischl_due = mono() + 3600.0;
            say("WARN fischl_failed retry_min=60");
            return Ok(());
        };
        let wait = left.filter(|l| *l > 0.0).map_or(FISCHL_EVERY_S, |l| l + 60.0);
        self.fischl_due = mono() + wait;
        let _ = cfg::set("fischl_at", ((now() + wait) as i64).into());
        say(&format!("fischl_done clicked=[{}] next_min={:.0}", got.join(","), wait / 60.0));
        if !got.is_empty() {
            tell("Fischl shop", &format!("Bought: {}", got.join(", ")), GOOD, "Fischl", None);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ Quest Board
    /// Seconds the visit cap still holds the board off (0 = go). A quest ready to claim, or a Resonance quest's biome on,
    /// goes anyway.
    pub fn board_wait(&self) -> f64 {
        if !cfg::on("quest_cap_on") || self.keep.look_board || questboard::waits_for(&biome()) || self.keep.board_at == 0.0 {
            return 0.0;
        }
        (self.keep.board_at + cfg::num("quest_cap_min", 30.0) * 60.0 - mono()).max(0.0)
    }

    /// Walk to the Quest Board: claim, take, dismiss. Back in an hour while a slot is free, else on the dot.
    pub fn quest_turn(&mut self) -> R<()> {
        let say = |m: &str| note!("quest", "{m}");
        self.lost();
        let mut picked = cfg::list("quest_kinds");
        if cfg::on("merchant_on") {
            picked.extend(["mari".into(), "jester".into()]); // the merchant visit's talk does these
        }
        let plan = Plan {
            picked,
            vip: self.vip,
            drop: self.keep.tried.iter().filter(|t| *t.1 >= 2).map(|t| t.0.clone()).collect(),
            look: std::mem::take(&mut self.keep.look_board),
            dismiss: cfg::on("quest_dismiss"),
            skip: questboard::skip_list(&cfg::text("quest_skip")),
            biomes: cfg::list("quest_break_biomes"),
            fresh: self.at_spawn(), // just joined: already where the walk starts
        };
        self.keep.board_at = mono();
        let mut shot = None;
        let mut done = questboard::Done::default();
        let got = match questboard::visit(&cut, &plan, &say) {
            Ok((got, open)) => {
                shot = questboard::LAST_SHOT.lock().clone();
                done = questboard::LAST_DONE.lock().clone();
                self.keep.tried.retain(|t, _| open.iter().any(|o| game::fuzzy_same(t, &o.0)));
                for (title, task) in &open {
                    if cut() {
                        break;
                    }
                    if let Err(e) = self.quest(title, task, &plan) {
                        say(&format!("WARN quest_failed reason=\"{e}\""));
                        break;
                    }
                }
                got
            }
            Err(e) => {
                say(&format!("WARN quest_failed reason=\"{e}\""));
                None
            }
        };
        self.crack_back("the Quest Board");
        let Some(n) = got else {
            QUEST_DUE.set(mono() + if cut() && !game::aborted() { 0.0 } else { QUEST_RETRY_S });
            say(&format!("WARN quest_board_not_opened retry_s={QUEST_RETRY_S}"));
            return Ok(());
        };
        if QUEST_DUE.get() == NEVER || QUEST_DUE.get() <= mono() {
            QUEST_DUE.set(if n.active < questboard::MAX_ACTIVE { mono() + QUEST_EVERY_S } else { NEVER });
        }
        say(&format!("quest_done claimed={} accepted={} dismissed={} active={}", n.claimed, n.accepted, n.dismissed, n.active));
        if n.claimed + n.accepted + n.dismissed > 0 {
            let row = |what: &str, n: i32, l: &[String]| (n > 0).then(|| format!("{what} {n}: {}", or(&l.join(", "), "-")));
            let mut lines: Vec<String> = [
                row("Claimed", n.claimed, &done.claim),
                row("Took", n.accepted, &done.accept),
                row("Dismissed", n.dismissed, &done.dismiss),
            ]
            .into_iter()
            .flatten()
            .collect();
            lines.push(format!("{} of {} quests active", n.active, questboard::MAX_ACTIVE));
            let title = if n.claimed > 0 { "Quests claimed" } else if n.accepted > 0 { "Quests taken" } else { "Quests dismissed" };
            let c = if n.claimed + n.accepted > 0 { GOOD } else { INFO };
            tell(title, &lines.join("\n"), c, "Quest Board", shot.filter(|_| n.claimed > 0));
        }
        Ok(())
    }

    /// Do one open quest, if it is one we do: a delivery, a Resonance or a Player Hunt.
    fn quest(&mut self, title: &str, task: &str, plan: &Plan) -> R<()> {
        let say = |m: &str| note!("quest", "{m}");
        let wants = |k: &str| plan.picked.iter().any(|p| p == k);
        let key = self.keep.tried.keys().find(|t| game::fuzzy_same(t, title)).cloned().unwrap_or_else(|| title.to_string());
        let n = self.keep.tried.get(&key).copied();
        if questboard::listed(title, task, &plan.skip) {
            if n != Some(2) {
                QUEST_DUE.set(mono() + QUEST_SOON_S); // back soon to dismiss it, even with every slot taken
            }
            self.keep.tried.insert(key, 2); // on the dismiss list: never done, dismissed next visit
            return Ok(());
        }
        match questboard::kind(title, task) {
            Some("delivery") if wants("delivery") && n != Some(0) && n.unwrap_or(0) < 2 => {
                let who = questboard::npc(task).unwrap_or("");
                if self.vip && cfg::on("walk_abyssal") && matches!(who, "Lime" | "Jake") {
                    self.abyssal(); // Stella's stays as it is
                }
                let how = questboard::deliver(who, &cut, self.vip, &say, self.abyssal_on);
                self.abyssal_off();
                let how = how?;
                if how != Gave::No {
                    // 0 = may have gone through: never walked again nor dismissed; 2 clear fails = dismissed next visit.
                    // A delivery with no hand-over choice stays taken till the player acts
                    self.keep.tried.insert(key, if how == Gave::Failed { n.unwrap_or(0) + 1 } else { 0 });
                    QUEST_DUE.set(mono() + QUEST_SOON_S);
                    self.keep.look_board = true;
                }
            }
            Some("resonance") if wants("resonance") && questboard::res_wanted(title, task) => {
                let want = grail::biome_for(title, task);
                let here = Some(biome()).filter(|b| !b.is_empty()).unwrap_or_else(grail::current_biome);
                let Some(b) = want.filter(|b| grail::biome_is(&here, b)) else {
                    if let Some(b) = want {
                        self.keep.grail_wait = Some(b.into()); // the main loop calls us back when it starts
                    }
                    say(&format!("resonance_waits biome={} title=\"{title}\" task=\"{task}\"", want.unwrap_or("None")));
                    return Ok(());
                };
                self.keep.grail_wait = None;
                let on = || {
                    let now = biome();
                    now.is_empty() || grail::biome_is(&now, b) // never up there once it's over
                };
                if grail::offer(&|| cut() || !on(), &say, grail::item_for(task).unwrap_or(""), 2, self.vip)? {
                    QUEST_DUE.set(mono() + QUEST_SOON_S);
                    if let Some(c) = chalice::key(b) {
                        self.chalice_done(c); // the same offer is the Chalice boost
                    }
                } else {
                    // interrupted or missed: again while the biome lasts, or in the next one
                    self.keep.grail_wait = Some(b.into());
                    if !on() {
                        say(&format!("resonance_dropped biome={b} now=\"{}\"", or(&pretty(&biome()), "unknown")));
                    }
                }
            }
            Some("player") if wants("player") && mono() < self.keep.hunt_rest => {
                say(&format!("hunt_rests left_s={:.0}", self.keep.hunt_rest - mono()));
            }
            Some("player") if wants("player") => self.hunt(),
            _ => {}
        }
        Ok(())
    }

    fn hunt(&mut self) {
        let say = |m: &str| note!("quest", "{m}");
        self.lost();
        // the hunt switches servers itself: only a real Stop ends it, not the disconnect it causes
        HUNTING.set(true);
        let stop = || {
            BEAT.set(mono()); // the stall watchdog would end a hunt
            game::aborted()
        };
        let news = |t: &str, d: &str| tell(t, d, INFO, "Quest Board", None);
        let why = questboard::hunt_players(&stop, cfg::text("hunt_aura").trim(), &server_link(), &say, &news);
        let hunt = questboard::LAST_HUNT.lock().clone();
        WATCH.lock().dropped = None; // the hunt's server switches are not drops
        if !hunt.back && !game::aborted() {
            still_public();
        }
        HUNT_END.set(mono());
        HUNTING.set(false);
        if EQUIP_AURA.lock().is_some() {
            EQUIP_DUE.set(mono());
        }
        self.keep.look_board = why != "stopped"; // the menu can miss it finished: the board's Claim tells
        if matches!(why, "timeout" | "join_failed") {
            self.keep.hunt_rest = mono() + HUNT_REST_S; // gave up means gave up: not straight back after the board
        }
        let late = format!("Not finished after 30 minutes, next try in {:.0} minutes", HUNT_REST_S / 60.0);
        let (title, text, c) = match why {
            "done" => ("Player Hunt finished", "All kills done", GOOD),
            "dot" => ("Player Hunt paused", "A quest finished, checking the Quest Board", INFO),
            "timeout" => ("Player Hunt gave up", late.as_str(), BAD),
            "join_failed" => ("Player Hunt stopped", "Could not join a public server", BAD),
            _ => ("Player Hunt stopped", "The macro was stopped", INFO),
        };
        let text = format!("{text}{}\nPublic servers tried: {}", questboard::kills(hunt.progress), hunt.servers);
        tell(title, &text, c, "Quest Board", questboard::LAST_SHOT.lock().clone());
        QUEST_DUE.set(mono() + QUEST_SOON_S);
    }

    // ------------------------------------------------------------------ Chalice
    /// The biome on now if it still needs its Grail offer.
    pub fn chalice_wanted(&self) -> Option<&'static str> {
        let b = chalice_key()?;
        let picked = cfg::list("chalice_biomes");
        if mono() < self.chalice_at || !boost(|c| c.due(b, &picked)) {
            return None;
        }
        let tries = self.chalice_tries.get(&(b.to_string(), BIOME_AT.get().to_bits())).copied().unwrap_or(0);
        (tries < CHALICE_TRIPS).then_some(b)
    }

    /// To the Grail with the biome's item; a missed offer goes again while the biome lasts.
    pub fn chalice_turn(&mut self) -> R<()> {
        let say = |m: &str| note!("chalice", "{m}");
        let Some(b) = self.chalice_wanted() else { return Ok(()) };
        self.lost();
        let item = chalice::BOOST.iter().find(|x| x.0 == b).map_or("", |x| x.1);
        let on = || chalice_key() == Some(b);
        let at = BIOME_AT.get();
        say(&format!("chalice_trip biome=\"{}\" item=\"{item}\"", pretty(b)));
        let got = grail::offer(&|| cut() || !on(), &say, &grail::squash(item), 2, self.vip).unwrap_or_else(|e| {
            say(&format!("WARN chalice_skipped reason=\"{e}\""));
            false
        });
        self.crack_back("the Grail");
        if got {
            self.chalice_done(b);
        } else if !on() {
            // the biome ended on the way: no offer, no retry
            say(&format!("chalice_dropped biome=\"{}\" now=\"{}\"", pretty(b), or(&pretty(&biome()), "unknown")));
        } else if !cut() {
            // cut short by a merchant or a rejoin: not counted
            let n = self.chalice_tries.entry((b.into(), at.to_bits())).or_default();
            *n += 1;
            say(&format!("WARN chalice_missed biome=\"{}\" trip={n}/{CHALICE_TRIPS}", pretty(b)));
            self.chalice_at = mono() + CHALICE_RETRY_S;
        }
        Ok(())
    }

    /// An offer went in: the biome joins the boost, the hour starts again, a Resonance quest needs no walk.
    fn chalice_done(&mut self, b: &'static str) {
        let (names, luck, speed) = boost(|c| {
            c.offered(b);
            c.save();
            (c.live().iter().map(|n| pretty(n)).collect::<Vec<_>>().join(", "), c.luck(), c.speed())
        });
        let plus = chalice::BOOST.iter().find(|x| x.0 == b).map_or(0.0, |x| x.2);
        note!("chalice", "chalice_boost biome=\"{}\" luck={plus} active=\"{names}\"", pretty(b));
        if self.keep.grail_wait.as_deref().map_or(false, |w| grail::biome_is(b, w)) {
            self.keep.grail_wait = None;
            QUEST_DUE.set(mono()); // done: the board claims it
        }
        let text = format!("Active: {names}\nTotal: +{luck}% luck, +{speed}% roll speed\nTime left: 60 min");
        tell(&format!("Chalice boost: {} (+{plus}% luck)", pretty(b)), &text, GOOD, "Chalice", None);
    }
}

/// Add everything for `name` on this cauldron visit, up to 3 rounds if it crafts again on the spot. Posting marks the
/// notification as ours, so the watcher sends no trip for it after we leave.
fn readd_here(name: &str) -> R<()> {
    let say = |m: &str| note!("craft", "{m}");
    for _ in 0..3 {
        if cut() {
            break;
        }
        let made = matches!(crafter::auto_start(&cut, name, &say)?, crafter::Started::Crafted);
        say(&format!("craft_result item=\"{name}\" crafted={made} reason=add_all_after_crafted"));
        if !made {
            break;
        }
        tell("Crafted", name, GOOD, "Craft", crafter::LAST_SHOT.lock().clone());
        CRAFT.lock().posted = mono();
    }
    Ok(())
}
