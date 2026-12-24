//! Every setting the page may read or change: its kind, limits and choices, and the check a new value goes through.
use crate::biomes::{pretty, HALLOWEEN};
use crate::legacy::{accounts as ma, actions, tools};
use crate::{app, biomes, cfg, chalice, clipper, crafter, discord, fischl, fishing, game, memmatch, merchant, potions};
use crate::{questboard, selector};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

type Q<T> = Result<T, String>;
type Choices = Vec<(String, String)>;

pub enum Kind {
    Bool,
    Int(i64, i64),
    Float(f64, f64, f64),        // lo, hi, step
    Text(usize, &'static str),   // most characters, pattern ("" = any)
    Choice(fn() -> Choices),
    Multi(fn() -> Choices),      // any of these
    List(fn() -> Choices, fn(Value) -> Q<Value>), // own shape, checked and tidied by the function
    Json(fn(Value) -> Q<Value>),
}
use Kind::*;

pub struct Spec {
    pub key: &'static str,
    pub kind: Kind,
    items: Option<fn() -> Value>,
    presets: Option<fn() -> Value>,
}

fn s(key: &'static str, kind: Kind) -> Spec {
    Spec { key, kind, items: None, presets: None }
}
fn with(key: &'static str, kind: Kind, items: fn() -> Value) -> Spec {
    Spec { key, kind, items: Some(items), presets: None }
}
fn full(key: &'static str, kind: Kind, items: fn() -> Value, presets: fn() -> Value) -> Spec {
    Spec { key, kind, items: Some(items), presets: Some(presets) }
}

/// Never sent with the state; the page asks for one when Show is pressed.
pub const SECRET: [&str; 3] = ["webhook_url", "bot_token", "multi_hook_report"];
const URL: &str = r"https://\S{3,400}";

// ---------------------------------------------------------------- choices
fn same<'a>(names: impl IntoIterator<Item = &'a str>) -> Choices {
    names.into_iter().map(|n| (n.into(), n.into())).collect()
}
fn pairs(p: &[(&str, &str)]) -> Choices {
    p.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}
fn named<'a>(names: impl IntoIterator<Item = &'a str>) -> Choices {
    names.into_iter().map(|n| (n.into(), pretty(n))).collect()
}
/// Every biome that can be picked: not Normal, not the Halloween ones.
fn picks() -> Choices {
    named(biomes::COLOURS.iter().map(|b| b.0).filter(|b| *b != "NORMAL" && !HALLOWEEN.contains(b)))
}
fn alts() -> Choices {
    ma::list().into_iter().map(|a| (a.uid.clone(), if a.name.is_empty() { a.uid } else { a.name })).collect()
}
const MERCHANTS: [&str; 2] = ["Jester", "Mari"];

// ---------------------------------------------------------------- checks of the ones with their own shape
fn words(v: &Value) -> Q<Vec<String>> {
    let bad = || "needs a list of names".to_string();
    let out: Vec<String> =
        v.as_array().ok_or_else(bad)?.iter().map(|x| x.as_str().map(String::from)).collect::<Option<_>>().ok_or_else(bad)?;
    if out.iter().collect::<HashSet<_>>().len() != out.len() {
        return Err(bad());
    }
    Ok(out)
}
fn only(v: &[String], ok: impl Fn(&str) -> bool) -> Q<()> {
    let bad: Vec<&str> = v.iter().map(String::as_str).filter(|n| !ok(n)).take(3).collect();
    if bad.is_empty() { Ok(()) } else { Err(format!("unknown: {}", bad.join(", "))) }
}
fn plain(t: &str, most: usize) -> Q<()> {
    if t.chars().count() > most || t.chars().any(|c| c.is_ascii_control()) {
        return Err(format!("needs text up to {most} characters"));
    }
    Ok(())
}
fn whole(v: &Value, lo: i64, hi: i64) -> Q<i64> {
    let n = v.as_f64().filter(|n| (lo as f64..=hi as f64).contains(n)).ok_or(format!("needs a number from {lo} to {hi}"))?;
    if n.fract() != 0.0 {
        return Err("needs a whole number".into());
    }
    Ok(n as i64)
}

fn craft(v: Value) -> Q<Value> {
    let l = words(&v)?;
    let have = crafts();
    only(&l, |n| crafter::CRAFTABLE.contains(&n) || have.iter().any(|h| h == n))?;
    Ok(l.join(", ").into())
}
fn crafts() -> Vec<String> {
    cfg::text("craft_names").split(',').map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect()
}

fn pop(v: Value) -> Q<Value> {
    let m = v.as_object().ok_or("needs {biome: {potion: amount}}")?;
    let ok: HashSet<String> = picks().into_iter().map(|p| p.0).collect();
    let had = cfg::get("pop_items");
    only(&m.keys().cloned().collect::<Vec<_>>(), |b| ok.contains(b) || had.get(b).is_some())?;
    for items in m.values() {
        let items = items.as_object().ok_or("needs {potion: amount} for each biome")?;
        only(&items.keys().cloned().collect::<Vec<_>>(), |n| potions::POTIONS.contains(&n))?;
        for a in items.values() {
            whole(a, 1, 9999)?;
        }
    }
    Ok(v)
}

fn shop(v: Value) -> Q<Value> {
    let m = v.as_object().filter(|m| m.len() <= 50).ok_or("needs {item: amount}")?;
    let most = fishing::MOST_WANTED;
    for (n, q) in m {
        plain(n, 80)?;
        if n.trim().is_empty() {
            return Err("item names cannot be empty".into());
        }
        if q != "" && !q.as_i64().map_or(false, |q| (1..=most).contains(&q)) {
            return Err(format!("amounts are whole numbers from 1 to {most}, or empty for all"));
        }
    }
    Ok(v)
}

/// {merchant: {item: amount or ""}}; merchants left out keep their list.
fn buy(v: Value) -> Q<Value> {
    let m = v.as_object().ok_or("needs {merchant: {item: amount}}")?;
    only(&m.keys().cloned().collect::<Vec<_>>(), |n| MERCHANTS.contains(&n))?;
    let all: Vec<&str> = merchant::known().collect();
    let mut out = cfg::get("buy_items").as_object().cloned().unwrap_or_default();
    for (who, items) in m {
        let items = items.as_object().filter(|i| i.len() <= 100).ok_or("needs {item: amount} for each merchant")?;
        let mut list = Map::new();
        for (n, q) in items {
            plain(n, 80)?;
            if n.trim().is_empty() {
                return Err("item names cannot be empty".into());
            }
            let q = if q.is_null() || q == "" { Value::from("") } else { whole(q, 1, 1_000_000)?.to_string().into() };
            let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
            let n = merchant::identify(&n, &all).map_or(n.clone(), String::from); // a typo becomes the real item name
            let n = list.keys().find(|k| k.to_lowercase() == n.to_lowercase()).cloned().unwrap_or(n);
            list.insert(n, q);
        }
        out.insert(who.clone(), list.into());
    }
    Ok(out.into())
}

fn skip(v: Value) -> Q<Value> {
    let mut l = words(&v)?;
    let ok: HashSet<&str> = memmatch::rewards().collect();
    only(&l, |n| ok.contains(n))?;
    l.sort();
    Ok(json!(l))
}

fn own_biomes(v: Value) -> Q<Value> {
    let m = v.as_object().filter(|m| m.len() <= 100).ok_or("needs up to 100 biomes")?;
    for (k, b) in m {
        if k.trim().is_empty() || k.chars().count() > 40 || k.to_uppercase().trim() != k {
            return Err("biome names are capitals, up to 40 characters".into());
        }
        let b = b.as_object().filter(|b| b.keys().all(|k| ["colour", "thumb", "timer"].contains(&k.as_str())));
        let b = b.ok_or("a biome has unknown parts")?;
        let set = |k: &str| b.get(k).filter(|v| !v.is_null() && *v != "");
        let is = |v: &Value, r: &regex::Regex| v.as_str().map_or(false, |t| r.is_match(t));
        if set("colour").map_or(false, |c| !is(c, re!(r"^#[0-9a-fA-F]{6}$"))) {
            return Err("colour looks like #ff6a00".into());
        }
        if set("thumb").map_or(false, |c| !is(c, re!(r"^https://\S{3,400}$"))) {
            return Err("the picture needs an https:// link".into());
        }
        if set("timer").map_or(false, |t| whole(t, 0, 86400).is_err()) {
            return Err("timer is seconds, up to a day".into());
        }
    }
    Ok(v)
}

/// {"page/section": open}
fn folds(v: Value) -> Q<Value> {
    let ok = v.as_object().map_or(false, |m| m.len() <= 200 && m.iter().all(|(k, o)| k.len() <= 80 && o.is_boolean()));
    if ok { Ok(v) } else { Err("not a list of sections".into()) }
}

fn rows(v: Value) -> Q<Value> {
    actions::clean(&v)?;
    Ok(v)
}

/// {user_id: {action, menu, hold_ms, alternate}}
fn afk(v: Value) -> Q<Value> {
    let m = v.as_object().filter(|m| m.len() <= 500).ok_or("needs a list of alts")?;
    for (uid, o) in m {
        let keys = |o: &Map<String, Value>| o.keys().all(|k| ["action", "menu", "hold_ms", "alternate"].contains(&k.as_str()));
        let o = o.as_object().filter(|o| re!(r"^\d{1,20}$").is_match(uid) && keys(o)).ok_or("not a valid alt setting")?;
        let one = |k: &str, of: &[&str]| o.get(k).map_or(true, |v| v.as_str().map_or(false, |v| of.contains(&v)));
        if !one("action", &["", "jump", "ws", "zoom", "off"]) || !one("menu", &["", "skip", "jump", "ws", "zoom"]) {
            return Err("not one of the actions".into());
        }
        if !o.get("hold_ms").map_or(true, |h| whole(h, 50, 5000).is_ok()) {
            return Err("key hold is 50 to 5000 ms".into());
        }
        if !o.get("alternate").map_or(true, Value::is_boolean) {
            return Err("alternate is on or off".into());
        }
    }
    Ok(v)
}

// ---------------------------------------------------------------- the registry
pub static SETTINGS: LazyLock<Vec<Spec>> = LazyLock::new(|| {
    vec![
        // the page itself
        s("setup_done", Bool),
        s("ui_motion", Bool),
        s("auto_update", Bool),
        s("ui_open", Json(folds)),
        // macro and core
        s("anti_afk", Bool),
        s("clip_on", Bool),
        s("clip_min", Text(20, r"[\d,\s_]+")),
        s("clip_quality", Choice(|| same(clipper::HEIGHTS.map(|h| h.0)))),
        s("clip_key_on", Bool),
        s("clip_keys", Text(40, "")),
        s("equip_on", Bool),
        s("equip_aura", Text(80, "")),
        s("auto_reconnect", Bool),
        s("rejoin_browser", Bool),
        s("pc_speed", Float(0.4, 4.0, 0.1)),
        // fishing
        s("fish_on", Bool),
        s("fish_vip", Bool),
        s("vip_plus", Bool),
        s("walk_abyssal", Bool),
        s("fish_sell", Int(0, 100000)),
        s("fish_sell_all", Bool),
        s("fish_full_check", Bool),
        s("fish_sell_amount", Int(1, 1000)),
        s("fish_shop_on", Bool),
        full("fish_shop", Json(shop), || json!(fishing::SHOP_ITEMS), || {
            fishing::DAILY.iter().map(|(n, a)| (n.to_string(), json!(a))).collect::<Map<_, _>>().into()
        }),
        // items and potions
        s("auto_items", Bool),
        s("hold_biomes", Multi(picks)),
        s("selector_on", Bool),
        s("selector_biome", Choice(|| named(selector::DRIVES.map(|d| d.0)))),
        s("pop_on", Bool),
        with("pop_items", List(picks, pop), || json!(potions::POTIONS)),
        s("craft_hp", Bool),
        s("craft_buy_lucky", Bool),
        s("craft_on", Bool),
        s("craft_names", List(|| same(crafter::CRAFTABLE), craft)),
        s("craft_every", Int(5, 1440)),
        s("craft_readd", Bool),
        s("memory_on", Bool),
        with("memory_skip", List(Vec::new, skip), || memmatch::rewards().collect::<Vec<_>>().into()),
        s("fischl_on", Bool),
        s("fischl_skip", Multi(|| same(fischl::ITEMS))),
        s("fischl_points", Multi(|| same(fischl::ITEMS))),
        s("quest_on", Bool),
        s("quest_kinds", Multi(|| pairs(&questboard::KINDS))),
        s("hunt_aura", Text(80, "")),
        with("quest_skip", Text(300, ""), || questboard::QUESTS.iter().chain(&questboard::MORE_QUESTS).copied().collect::<Vec<_>>().into()),
        s("quest_dismiss", Bool),
        s("quest_break_biomes", Multi(|| named(questboard::BREAK_BIOMES))),
        s("quest_res_biomes", Multi(|| named(questboard::BREAK_BIOMES))),
        s("quest_cap_on", Bool),
        s("quest_cap_min", Int(5, 1440)),
        s("chalice_on", Bool),
        s("chalice_biomes", Multi(|| named(chalice::BOOST.map(|b| b.0)))),
        // merchants and eden
        s("merchant_on", Bool),
        s("collect_on", Bool),
        s("collect_merchants", Multi(|| same(MERCHANTS))),
        full("buy_items", List(|| same(MERCHANTS), buy), || merchant::known().collect::<Vec<_>>().into(), merchant::presets),
        s("eden_on", Bool),
        s("eden_path", Bool),
        s("eden_record", Bool),
        s("eden_ping", Text(40, r"\d{5,25}")),
        s("eden_leave", Multi(picks)),
        // discord and server
        s("webhook_url", Text(400, "")),
        s("private_server", Text(600, "")),
        s("summary_on", Bool),
        s("summary_min", Int(5, 1440)),
        s("summary_hook", Bool),
        s("summary_bot", Bool),
        s("bot_on", Bool),
        s("bot_token", Text(120, r"[\w.-]{50,120}")),
        s("bot_owner", Text(300, r"\d{15,25}(\s*,\s*\d{15,25})*")),
        s("bot_stuck", Bool),
        s("bot_stuck_min", Int(3, 240)),
        // accounts: the windows found
        s("accounts_on", Bool),
        s("accounts_multi", Bool),
        s("multi_merchants", Bool),
        s("multi_hook_report", Text(400, URL)),
        s("multi_hook_hourly", Bool),
        s("multi_hook_skip_unknown", Bool),
        s("multi_found_window", Choice(|| pairs(&[("3600", "Last hour"), ("86400", "Last day"), ("604800", "Last 7 days"), ("0", "All time")]))),
        s("multi_biomes", Json(own_biomes)),
        // legacy: the old manager that starts alts itself
        s("multi_on", Bool),
        s("multi_limit", Int(1, 50)),
        s("multi_afk", Bool),
        s("multi_afk_min", Int(1, 1440)),
        s("multi_afk_action", Choice(|| pairs(&[("jump", "Jump"), ("ws", "Walk"), ("zoom", "Zoom")]))),
        s("multi_afk_accounts", Json(afk)),
        s("multi_trim", Bool),
        s("multi_low", Bool),
        s("multi_stagger", Int(2, 300)),
        s("multi_spares", Bool),
        s("multi_age_h", Int(0, 168)),
        s("multi_lowcpu", Bool),
        s("multi_actions_on", Bool),
        s("multi_actions", Json(rows)),
        s("multi_actions_key", Choice(|| actions::HOTKEYS.iter().map(|h| (h.0.into(), h.1.into())).collect())),
        s("multi_cpu_on", Bool),
        s("multi_cpu_game_pct", Int(0, 95)),
        s("multi_cpu_menu_pct", Int(0, 95)),
        s("multi_cpu_min_fps", Int(0, 60)),
        s("multi_cpu_exempt", Multi(alts)),
        s("multi_cpu_wait_name", Bool),
        s("multi_cpu_hold_biome", Bool),
        s("multi_cpu_hold_merchant", Bool),
        s("multi_cpu_edge", Bool),
        s("multi_gate", Bool),
        s("multi_gate_s", Int(10, 900)),
        s("multi_first_s", Int(0, 900)),
        s("multi_join_s", Int(60, 3600)),
        s("multi_offline_s", Int(0, 3600)),
        s("multi_inactive_s", Int(0, 3600)),
        s("multi_menu_min", Int(0, 240)),
        s("multi_one_server", Bool),
        s("multi_cap_limit", Int(0, 50)),
        s("multi_close_h", Float(0.0, 168.0, 0.25)),
        s("multi_close_warn_min", Int(0, 240)),
        s("multi_close_ping", Text(40, r"<?@?!?\d{5,25}>?")),
        s("multi_sol_items", Bool),
        s("multi_sol_skip", Multi(alts)),
        s("multi_sol_chat", Bool),
        s("multi_fish", Bool),
        s("multi_fish_vip", Multi(alts)),
        s("multi_trim_s", Int(5, 3600)),
        s("multi_trim_mb", Int(0, 65536)),
        s("multi_ram_cap", Bool),
        s("multi_ram_cap_mb", Int(256, 65536)),
        s("multi_win_place", Choice(|| pairs(&[("off", "Off"), ("spot", "One spot"), ("grid", "Grid")]))),
        s("multi_win_x", Int(-10000, 10000)),
        s("multi_win_y", Int(-10000, 10000)),
        s("multi_win_w", Int(80, 7680)),
        s("multi_win_h", Int(60, 4320)),
        s("multi_win_bare", Bool),
        s("multi_one_window", Bool),
        s("multi_strap_one", Bool),
        s("multi_popups", Bool),
        s("multi_logs_clean", Bool),
        s("multi_logs_h", Int(1, 720)),
        s("multi_clock_start", Bool),
        s("multi_fps_cap", Int(0, 240)),
    ]
});

pub fn spec(key: &str) -> Option<&'static Spec> {
    SETTINGS.iter().find(|s| s.key == key)
}

/// The value as the page shows it.
pub fn get(sp: &Spec, c: &Map<String, Value>) -> Value {
    let v = c.get(sp.key).cloned().unwrap_or(Value::Null);
    match sp.key {
        "pc_speed" => return json!(app::shown_speed(app::speed_of(&v))),
        "craft_names" => return json!(crafts()),
        "memory_skip" => {
            // names of pictures no longer shipped are left out, or every save would be refused
            let known: HashSet<&str> = memmatch::rewards().collect();
            return cfg::names(Some(&v)).into_iter().filter(|n| known.contains(n.as_str())).collect::<Vec<_>>().into();
        }
        "pop_items" | "buy_items" => {
            // {who: {item: amount}}, amounts as numbers
            let none = if sp.key == "pop_items" { json!(1) } else { json!("") };
            let row = |v: &Value| cfg::num_of(Some(v)).filter(|n| *n >= 1.0).map_or(none.clone(), |n| json!(n as i64));
            let mut out: Map<String, Value> = v
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, i)| Some((k.clone(), i.as_object()?.iter().map(|(n, q)| (n.clone(), row(q))).collect::<Map<_, _>>().into())))
                .collect();
            if sp.key == "buy_items" {
                out.retain(|k, _| MERCHANTS.contains(&k.as_str()));
                for m in MERCHANTS {
                    out.entry(m).or_insert(json!({}));
                }
            }
            return out.into();
        }
        _ => {}
    }
    match &sp.kind {
        Bool => (v == true).into(),
        Int(..) => cfg::num_of(Some(&v)).map_or(Value::Null, |n| json!(n as i64)),
        Float(..) => cfg::num_of(Some(&v)).map_or(Value::Null, |n| json!((n * 100.0).round() / 100.0)),
        Text(..) => match v {
            Value::String(s) => s.into(),
            Value::Number(n) => n.to_string().into(),
            _ => "".into(),
        },
        Multi(of) => {
            let ok: HashSet<String> = of().into_iter().map(|c| c.0).collect();
            cfg::names(Some(&v)).into_iter().filter(|n| ok.contains(n)).collect::<Vec<_>>().into()
        }
        _ => v,
    }
}

pub fn value(key: &str) -> Value {
    spec(key).map_or(Value::Null, |s| get(s, &cfg::load()))
}

/// What a value has to be; the checked one to store.
fn check(sp: &Spec, v: Value) -> Q<Value> {
    Ok(match &sp.kind {
        Bool => {
            v.as_bool().ok_or("needs true or false")?;
            v
        }
        Int(lo, hi) => whole(&v, *lo, *hi)?.into(),
        Float(lo, hi, step) => {
            let n = v.as_f64().filter(|n| (*lo..=*hi).contains(n)).ok_or(format!("needs a number from {lo} to {hi}"))?;
            json!(((n / step).round() * step * 100.0).round() / 100.0)
        }
        Text(most, pattern) => {
            let t = v.as_str().ok_or(format!("needs text up to {most} characters"))?;
            plain(t, *most)?;
            if !pattern.is_empty() && !t.trim().is_empty() {
                let r = regex::Regex::new(&format!("^(?:{pattern})$")).map_err(|e| e.to_string())?;
                if !r.is_match(t.trim()) {
                    return Err("not a valid value".into());
                }
            }
            v
        }
        Choice(of) => {
            if !of().iter().any(|c| v == c.0.as_str()) {
                return Err("not one of the choices".into());
            }
            v
        }
        Multi(of) => {
            let l = words(&v)?;
            let ok: HashSet<String> = of().into_iter().map(|c| c.0).collect();
            only(&l, |n| ok.contains(n))?;
            v
        }
        List(_, f) | Json(f) => f(v)?,
    })
}

/// Checks and saves a value; returns it as the page shows it.
pub fn put(key: &str, v: Value) -> Q<Value> {
    let sp = spec(key).ok_or("unknown setting")?;
    let mut v = check(sp, v)?;
    let on = v == true;
    match key {
        "fish_on" if on && cfg::on("eden_on") => {
            return Err("Fishing and Eden can't run together. Turn off Eden detector first".into())
        }
        "eden_on" if on && cfg::on("fish_on") => {
            return Err("Fishing and Eden can't run together. Turn off Auto fishing first".into())
        }
        "craft_on" if on && cfg::on("craft_hp") => {
            return Err("Auto craft and Auto Heavenly Potion can't run together. Turn off Auto Heavenly Potion first".into())
        }
        "craft_hp" if on && cfg::on("craft_on") => {
            return Err("Auto craft and Auto Heavenly Potion can't run together. Turn off Auto craft first".into())
        }
        "clip_keys" => {
            clipper::parse_keys(v.as_str().unwrap_or(""))?;
        }
        "pc_speed" => v = json!(app::pace_of(v.as_f64().unwrap_or(1.0))),
        "webhook_url" | "multi_hook_report" => v = discord::clean_url(v.as_str().unwrap_or("")).into(),
        "equip_aura" | "hunt_aura" | "bot_token" | "bot_owner" => v = v.as_str().unwrap_or("").trim().into(),
        "private_server" => v = game::tidy_link(v.as_str().unwrap_or("")).into(),
        "accounts_multi" if on && !ma::hold_mutex() => {
            return Err("A Roblox opened before is in the way: close every Roblox window, then turn this on again".into())
        }
        _ => {}
    }
    cfg::set(key, v).map_err(|e| format!("could not save: {e}"))?;
    match key {
        "equip_aura" => {
            app::correct_aura();
        }
        "pc_speed" => game::set_pace(app::speed_of(&cfg::get("pc_speed"))),
        "private_server" if app::RUNNING.on() => *app::LINK.lock() = cfg::text("private_server"),
        "multi_low" => {
            if let Err(e) = tools::low_graphics(on) {
                crate::note!("multi", "WARN low_graphics_failed on={on} msg=\"{e}\"");
            }
        }
        "bot_on" | "bot_token" | "bot_owner" => crate::bot::restart(),
        _ => {}
    }
    Ok(value(key))
}

/// What the page needs to draw each control.
pub fn meta() -> Value {
    let list = |c: Choices| c.into_iter().map(|(v, l)| json!([v, l])).collect::<Vec<_>>();
    let one = |sp: &Spec| {
        let mut m = match &sp.kind {
            Bool => json!({"kind": "bool"}),
            Int(lo, hi) => json!({"kind": "int", "lo": lo, "hi": hi}),
            Float(lo, hi, step) => json!({"kind": "float", "lo": lo, "hi": hi, "step": step}),
            Text(most, _) => json!({"kind": "text", "max": most}),
            Choice(of) => json!({"kind": "choice", "choices": list(of())}),
            Multi(of) => json!({"kind": "multi", "choices": list(of())}),
            List(of, _) => json!({"kind": "list", "choices": list(of())}),
            Json(_) => json!({"kind": "json"}),
        };
        if let Some(f) = sp.items {
            m["items"] = f();
        }
        if let Some(f) = sp.presets {
            m["presets"] = f();
        }
        (sp.key.to_string(), m)
    };
    SETTINGS.iter().map(one).collect::<Map<_, _>>().into()
}

pub fn all() -> Value {
    let c = cfg::load();
    let one = |sp: &Spec| (sp.key.to_string(), if SECRET.contains(&sp.key) { "".into() } else { get(sp, &c) });
    SETTINGS.iter().map(one).collect::<Map<_, _>>().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every setting has a default, and its own check takes that default.
    #[test]
    fn defaults_fit() {
        for sp in SETTINGS.iter().filter(|s| !["pc_speed", "craft_names"].contains(&s.key)) {
            let d = cfg::DEFAULTS.get(sp.key).unwrap_or_else(|| panic!("{} has no default", sp.key));
            if d != "" {
                check(sp, d.clone()).unwrap_or_else(|e| panic!("{}: {e}", sp.key));
            }
        }
    }
    #[test]
    fn bad_values_are_refused() {
        let no = |k: &str, v: Value| assert!(check(spec(k).unwrap(), v).is_err(), "{k}");
        no("anti_afk", json!(1));
        no("fish_sell", json!(1.5));
        no("fish_sell", json!(-1));
        no("hold_biomes", json!(["NOPE"]));
        no("clip_quality", json!("8K"));
        no("eden_ping", json!("abc"));
        no("pop_items", json!({"GLITCHED": {"Lucky Potion": 0}}));
        no("multi_close_ping", json!("hello"));
    }
}
