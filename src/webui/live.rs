//! What each page shows that is not a setting, asked once a second.
use crate::biomes::{self, page_colour, pretty};
use crate::legacy::{accounts as ma, actions as act, admin, fish, launch, limit, sol, tools, web, windows as lw};
use crate::stats::{self, Total};
use crate::util::{hhmm, local, mono, now};
use crate::{accounts, app, bot, cfg, clipper, discord, equip, game, run, scope, ui};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::LazyLock;

/// The view picked on the Stats page, and the span of Custom.
pub static VIEW: Mutex<(String, Option<(f64, f64)>)> = Mutex::new((String::new(), None));
/// How the last webhook test went: {n, id, state, text}.
pub static HOOK_TEST: Mutex<Value> = Mutex::new(Value::Null);
pub static REPORT: Mutex<(String, String)> = Mutex::new((String::new(), String::new())); // state, text
/// The Legacy page's Add: {id, busy, error}.
pub static ADDING: Mutex<(u64, bool, String)> = Mutex::new((0, false, String::new()));

fn add(out: &mut Map<String, Value>, v: Value) {
    if let Value::Object(m) = v {
        out.extend(m);
    }
}

/// Live data of one page; "" = only what the window frame needs.
pub fn of(page: Option<&str>) -> Value {
    let mut out = Map::new();
    add(&mut out, core());
    let all = page.is_none();
    let is = |p: &[&str]| all || page.map_or(false, |x| p.contains(&x));
    if is(&["dashboard", "items"]) {
        add(&mut out, items());
    }
    if is(&["dashboard", "items", "fishing"]) {
        add(&mut out, fishing());
    }
    if is(&["macro"]) {
        add(&mut out, macro_page());
    }
    if is(&["biomes"]) {
        add(&mut out, json!({"stats": run_stats(), "biome_counts": biome_counts()}));
    }
    if is(&["discord"]) {
        add(&mut out, hooks_page());
    }
    if is(&["report"]) {
        let r = REPORT.lock();
        add(&mut out, json!({"report": {"state": r.0, "text": r.1, "online": crate::bugreport::online()}}));
    }
    if is(&["accounts"]) {
        app::ACCOUNTS_SEEN.set(mono());
        add(&mut out, accounts_page());
    }
    if is(&["legacy"]) {
        app::ACCOUNTS_SEEN.set(mono());
        add(&mut out, legacy_page());
    }
    // the calibrator opens over any page
    out.insert("calibrating".into(), ui::calibration("")["asking"].clone());
    out.into()
}

fn whole(v: f64) -> i64 {
    v.max(0.0) as i64
}

fn core() -> Value {
    let running = app::RUNNING.on();
    let name = if running { biomes::base(&app::biome()) } else { String::new() };
    let phase = if running { app::PHASE.lock().clone() } else { String::new() };
    let phase = if running && phase.is_empty() { "Running".into() } else { discord::capital(&phase) };
    let since = |at: f64| if running && at > 0.0 { whole(now() - at) } else { 0 };
    json!({
        "version": discord::VERSION,
        "running": running,
        "stopping": running && game::aborted(),
        "biome": if name.is_empty() { String::new() } else { pretty(&name) },
        "biome_colour": page_colour(&name),
        "biome_since": since(app::BIOME_AT.get()),
        "run_s": since(app::RUN_WALL.get()),
        "phase": phase,
        "recent": recent(),
        "alts_running": if accounts::on() { json!(accounts::others().len()) } else { Value::Null },
        "webhook_set": discord::any_hook(),
        "link_set": !cfg::text("private_server").trim().is_empty(),
        "notices": ui::notes(),
        "dialogs": [],
    })
}

/// Rebuilt only when the history file changes.
struct History {
    key: Option<(u64, u64)>,
    recent: Value,
    counts: Value,
}
static HISTORY: Mutex<Option<History>> = Mutex::new(None);

fn history<T>(f: impl FnOnce(&History) -> T) -> T {
    let mut h = HISTORY.lock();
    let key = file_key(&cfg::HISTORY);
    if h.as_ref().map_or(true, |h| h.key != key) {
        let all = biomes::history();
        let rows = all.iter().rev().take(7);
        let recent = rows.map(|(t, n)| json!({"name": pretty(n), "colour": page_colour(n), "at": hhmm(*t)})).collect::<Vec<_>>();
        *h = Some(History { key, recent: recent.into(), counts: counts(&all) });
    }
    f(h.as_ref().unwrap_or(&History { key: None, recent: json!([]), counts: Value::Null }))
}
fn recent() -> Value {
    history(|h| h.recent.clone())
}
fn biome_counts() -> Value {
    history(|h| h.counts.clone())
}

fn counts(all: &[(f64, String)]) -> Value {
    let mut seen: HashMap<&str, u64> = HashMap::new();
    for (_, n) in all {
        *seen.entry(n).or_default() += 1;
    }
    let mut rows: Vec<(&str, u64)> = seen.iter().map(|(n, c)| (*n, *c)).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let top = rows.first().map_or(1, |r| r.1) as f64;
    let row = |(n, c): &(&str, u64)| json!({"name": pretty(n), "colour": page_colour(n), "n": c, "f": *c as f64 / top});
    let unseen = biomes::COLOURS.iter().map(|b| b.0).filter(|n| !seen.contains_key(n) && !biomes::HALLOWEEN.contains(n));
    json!({
        "total": all.len(),
        "seen": rows.iter().map(row).collect::<Vec<_>>(),
        "unseen": unseen.map(|n| json!({"name": pretty(n), "colour": page_colour(n)})).collect::<Vec<_>>(),
    })
}

fn items() -> Value {
    let (live, luck, speed, left) = run::boost(|c| (c.live().to_vec(), c.luck(), c.speed(), c.left()));
    let active: Vec<Value> = live.iter().map(|b| json!({"name": pretty(b), "colour": page_colour(b)})).collect();
    // false: not running or off, null: only on the Quests dot
    let quest = if !(app::RUNNING.on() && cfg::on("quest_on")) {
        json!(false)
    } else {
        Some(app::QUEST_DUE.get()).filter(|d| d.is_finite()).map_or(Value::Null, |d| json!(whole((d - mono()).round())))
    };
    json!({"chalice": {"active": active, "luck": luck, "speed": speed, "left": whole(left)}, "quest_next": quest})
}

// ---------------------------------------------------------------- stats
fn file_key(p: &std::path::Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((crate::util::epoch(m.modified().ok()?).to_bits(), m.len()))
}

/// (numbers of the run here, its part not saved yet, running)
fn this_run() -> Option<(Total, Value, bool)> {
    app::STATS.lock().as_ref().map(|s| (s.summary(), s.pending(), app::RUNNING.on()))
}

fn day(t: f64) -> String {
    let c = local(t);
    format!("{:04}-{:02}-{:02}", c.0, c.1, c.2)
}

pub fn run_stats() -> Value {
    let (view, custom) = VIEW.lock().clone();
    stats_of(if view.is_empty() { stats::VIEWS[0] } else { &view }, custom)
}

pub fn stats_of(view: &str, custom: Option<(f64, f64)>) -> Value {
    type Read = (Option<(u64, u64)>, Vec<Value>);
    static RECORDS: LazyLock<Mutex<Option<Read>>> = LazyLock::new(Default::default);
    let mut records = {
        let mut r = RECORDS.lock();
        let key = file_key(&stats::history());
        if r.as_ref().map_or(true, |r| r.0 != key) {
            *r = Some((key, stats::load()));
        }
        r.as_ref().map_or(vec![], |r| r.1.clone())
    };
    let here = this_run();
    let (label, got) = match stats::span(view, custom) {
        None => {
            let running = here.as_ref().map_or(false, |h| h.2);
            let last = stats::last_run(&records);
            let old = (!last.is_empty()).then(|| stats::total(&last, 0.0, f64::INFINITY));
            (format!("{}{}", view, if running { " (running)" } else { "" }), here.map(|h| h.0).or(old))
        }
        Some((since, until)) => {
            records.extend(here.map(|h| h.1).filter(Value::is_object));
            let label = if view == "Custom" { format!("{} to {}", day(since), day(until - 1.0)) } else { view.to_string() };
            (label, Some(stats::total(&records, since, until)))
        }
    };
    let empty = got.is_none();
    let (tiles, sections) = got.map_or((json!([]), json!([])), |t| t.layout());
    let (from, to) = custom.map_or((String::new(), String::new()), |c| (day(c.0), day(c.1 - 1.0)));
    json!({"view": view, "views": stats::VIEWS, "label": label, "from": from, "to": to, "tiles": tiles, "sections": sections, "empty": empty})
}

fn fishing() -> Value {
    let Some((d, _, running)) = this_run() else { return json!({"fishing": null}) };
    let (caught, points) = (d.get("Fish caught"), d.get("Fish points gained"));
    json!({"fishing": {
        "caught": caught,
        "per_h": (caught * 36000.0 / d.s.max(1.0)).round() / 10.0,
        "points": points,
        "reading": d.reading && points == 0.0,
        "sells": d.get("Sells"),
        "lost": d.get("Fish lost"),
        "running": running,
    }})
}

// ---------------------------------------------------------------- macro and core, Discord
fn macro_page() -> Value {
    let typed = cfg::text("equip_aura");
    let (hint, bad) = match typed.trim() {
        "" => ("Type an aura", false),
        t if equip::resolve(t).is_none() => ("No aura found so type more of its name", true),
        _ => ("", false),
    };
    json!({
        "clip_capturing": app::CAPTURING.on(),
        "clip_big": clipper::HEIGHTS.iter().filter(|h| h.1 > 1080).map(|h| h.0).collect::<Vec<_>>(),
        "equip_hint": hint,
        "equip_bad": bad,
        "update": crate::update::status(),
    })
}

/// A link with its secret part cut away, enough to tell the rows apart.
fn masked(url: &str) -> String {
    let u = discord::clean_url(url);
    if u.is_empty() {
        return u;
    }
    let tail: String = u.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    let host = u.trim_start_matches("https://").split('/').next().unwrap_or("").to_string();
    format!("{host}/…{tail}")
}

/// The biomes a webhook can treat on its own: the known ones and your own.
fn biome_names() -> Vec<String> {
    let mut out: Vec<String> = biomes::COLOURS.iter().map(|b| b.0).filter(|b| !biomes::HALLOWEEN.contains(b)).map(String::from).collect();
    let own = cfg::get("multi_biomes");
    out.extend(own.as_object().into_iter().flatten().map(|b| b.0.clone()).filter(|b| biomes::find(b).is_none()));
    out
}

pub fn hook_rows() -> Value {
    let rows = cfg::get("webhooks");
    let row = |v: &Value| {
        let mut r = v.clone();
        r["url"] = masked(v["url"].as_str().unwrap_or("")).into();
        r
    };
    rows.as_array().into_iter().flatten().map(row).collect::<Vec<_>>().into()
}

fn hooks_page() -> Value {
    let (queued, paused) = discord::queued();
    let n = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
    let mut who: Vec<String> = accounts::windows().into_iter().map(|w| w.name).collect();
    who.extend(ma::list().into_iter().map(|a| a.name));
    for v in cfg::get("webhooks").as_array().into_iter().flatten() {
        who.extend(cfg::names(v.get("accounts")));
    }
    let mut had = std::collections::HashSet::new();
    who.retain(|w| !w.is_empty() && had.insert(w.clone()));
    json!({
        "hook_test": *HOOK_TEST.lock(),
        "bot": bot::status(),
        "bot_token_set": !cfg::text("bot_token").is_empty(),
        "report_hook_set": !cfg::text("multi_hook_report").is_empty(),
        "main_hook": masked(&cfg::text("webhook_url")),
        "webhooks": hook_rows(),
        "webhooks_max": discord::MAX_HOOKS,
        "hook_kinds": discord::KINDS.iter().map(|k| json!([k.0, k.1])).collect::<Vec<_>>(),
        "hooks_gate": {"sent": n(&discord::SENT), "failed": n(&discord::FAILED), "limited": n(&discord::LIMITED),
                       "queued": queued, "paused": paused.max(0.0).round()},
        "hooks_accounts": who,
        "hooks_biomes": biome_names(),
    })
}

// ---------------------------------------------------------------- accounts
fn servers() -> Value {
    let row = |r: &scope::Server| {
        let mut m: Vec<(&String, &f64)> = r.merchants.iter().collect();
        m.sort_by(|a, b| b.1.total_cmp(a.1));
        let name = |n: &str| if n == "Boss" { "Sinister S.".to_string() } else { n.to_string() };
        json!({
            "server": crate::util::head(&r.server, 8),
            "accounts": r.accounts.join(", "),
            "biome": if r.biome.is_empty() { String::new() } else { pretty(&r.biome) },
            "colour": if r.biome.is_empty() { String::new() } else { page_colour(&r.biome) },
            "merchants": m.iter().map(|(n, t)| json!([name(n), hhmm(**t)])).collect::<Vec<_>>(),
        })
    };
    scope::servers().iter().map(row).collect::<Vec<_>>().into()
}

fn finds() -> Value {
    // counts change slowly
    static CACHE: Mutex<(f64, i64, Value)> = Mutex::new((-1e9, -1, Value::Null));
    let window = cfg::text("multi_found_window").parse::<i64>().unwrap_or(3600);
    let mut c = CACHE.lock();
    if mono() - c.0 > 10.0 || c.1 != window {
        let got = scope::found(window as f64);
        let rows = |k: &str| {
            let mut r: Vec<(String, u64)> = got.get(k).map_or(vec![], |m| m.iter().map(|(n, c)| (n.clone(), *c)).collect());
            r.sort_by(|a, b| b.1.cmp(&a.1));
            r.into_iter().map(|(n, c)| json!([n, c])).collect::<Vec<_>>()
        };
        *c = (mono(), window, json!({"biome": rows("biome"), "merchant": rows("merchant")}));
    }
    c.2.clone()
}

fn accounts_page() -> Value {
    json!({
        "account_windows": accounts::live(),
        "account_main_picked": !cfg::text("accounts_main").is_empty(),
        "multi_held": ma::holds_mutex(),
        "servers": servers(),
        "hooks_found": finds(),
        "hooks_timing": scope::timings(),
        "hooks_biomes": biome_names(),
        "report_hook_set": !cfg::text("multi_hook_report").is_empty(),
    })
}

// ---------------------------------------------------------------- Legacy
fn state_of(a: &ma::Account, r: Option<&ma::Run>) -> &'static str {
    match r {
        Some(r) if !r.inside => "Joining",
        Some(r) if r.menu > 0.0 => "In the main menu",
        Some(r) if r.play => "In game",
        Some(_) => "In the server",
        None if a.bad => "Flagged: bad sign-in",
        None if a.cap => "Flagged: may need a captcha",
        None if a.on => "Waiting",
        None => "Off",
    }
}

fn legacy_page() -> Value {
    let add = ADDING.lock().clone();
    let mut out = json!({
        "alt_add": {"id": add.0, "busy": add.1, "error": add.2},
        "alts": null, "servers": null, "merchant_fix": null, "admin_rows": null, "admin_backups": [], "launch_rows": [],
        "launch_paused": ma::PAUSED.on(), "launch_close_in": null, "cpu_status": *limit::STATUS.lock(),
        "act_paused": act::PAUSED.on(), "act_last": *act::LAST.lock(), "act_pick": *act::PICK.lock(),
        "act_presets": act::presets().keys().collect::<Vec<_>>(),
    });
    if !cfg::on("multi_on") {
        return out;
    }
    let (list, t) = (ma::list(), now());
    let runs: HashMap<String, ma::Run> = ma::runs().into_iter().collect();
    let known = scope::servers();
    let on_server = |name: &str| known.iter().find(|s| s.accounts.iter().any(|a| a == name));
    let show = |b: &str| if b.is_empty() { (String::new(), String::new()) } else { (pretty(b), page_colour(b)) };
    let afk = tools::AFK_LAST.lock().clone();
    let (mut alts, mut rows) = (vec![], vec![]);
    for a in &list {
        let (r, s) = (runs.get(&a.uid), on_server(&a.name));
        let (biome, colour) = show(s.map_or("", |s| s.biome.as_str()));
        alts.push(json!({
            "id": a.uid, "name": a.name, "on": a.on, "running": r.is_some(),
            "server": s.map_or(String::new(), |s| crate::util::head(&s.server, 8)),
            "up": r.map_or(0, |r| whole(t - r.at)), "restarts": ma::RESTARTS.lock().get(&a.uid).copied().unwrap_or(0),
            "link": !a.link.is_empty(), "biome": biome, "colour": colour,
        }));
        let x = admin::of(&a.uid);
        let inside = r.map_or(false, |r| r.inside);
        let joined = admin::JOINED.lock().get(&a.uid).copied();
        let ingame = joined.filter(|j| inside && r.map_or(false, |r| r.at == j.0)).map_or(0, |j| whole(t - j.1));
        let merchant = s.and_then(|s| s.merchants.iter().max_by(|a, b| a.1.total_cmp(b.1)));
        rows.push(json!({
            "id": a.uid, "name": a.name, "on": a.on, "running": r.is_some(), "in": inside,
            "hidden": admin::HIDDEN.lock().contains_key(&a.uid), "bad": a.bad || a.cookie.is_empty(),
            "exempt": x["exempt"] == true, "group": x["group"].as_str().unwrap_or(""), "note": x["note"].as_str().unwrap_or(""),
            "ping": cfg::names(x.get("ping")).join(" "), "link": !a.link.is_empty(), "biome": biome,
            "launched": x["launched"].as_f64().unwrap_or(0.0), "active": if inside { t } else { x["active"].as_f64().unwrap_or(0.0) },
            "ingame": ingame, "merchant": merchant.map(|(n, t)| json!([if n == "Boss" { "Sinister S." } else { n.as_str() }, t])),
            "afk": r.and_then(|r| afk.get(&r.pid)),
        }));
    }
    let launches: Vec<Value> = ma::order(list.clone())
        .iter()
        .map(|a| json!({
            "id": a.uid, "name": a.name, "priority": a.priority, "last": a.last_once, "flag": a.bad || a.cap,
            "state": state_of(a, runs.get(&a.uid)), "streak": ma::STREAK.lock().get(&a.uid).copied().unwrap_or(0),
        }))
        .collect();
    let who: HashMap<u32, String> = runs.iter().map(|(u, r)| (r.pid, ma::name_of(u))).collect();
    let late = tools::afk_late().into_iter().map(|(p, m)| format!("{} {m} min", who.get(&p).cloned().unwrap_or(p.to_string())));
    let job = web::JOB.lock();
    let repair = lw::REPAIR.lock().clone();
    let more = json!({
        "alts": alts,
        "servers": servers(),
        "merchant_fix": tools::merchant_fix_on(),
        "admin_rows": rows,
        "admin_backups": admin::backups().into_iter().take(12).collect::<Vec<_>>(),
        "launch_rows": launches,
        "launch_close_in": launch::close_in().map(|s| whole(s)),
        "sol_items": *sol::SAID_ITEMS.lock(), "sol_chat": *sol::SAID_CHAT.lock(), "sol_fish": *fish::SAID.lock(), "sol_due": sol::due_text(),
        "web_job": {"busy": job.busy, "what": job.what, "lines": job.lines},
        "web_alts": list.iter().filter(|a| !a.cookie.is_empty()).map(|a| json!([a.uid, if a.name.is_empty() { &a.uid } else { &a.name }])).collect::<Vec<_>>(),
        "win_afk_late": late.collect::<Vec<_>>(),
        "win_multi": if !repair.is_empty() { repair } else if ma::holds_mutex() { "working".into() } else { String::new() },
        "win_rs_locked": tools::locked(),
        "win_rs_profiles": lw::profiles(),
        "win_heap": lw::heap_now().map(|h| h.1),
    });
    if let (Some(o), Value::Object(m)) = (out.as_object_mut(), more) {
        o.extend(m);
    }
    out
}
