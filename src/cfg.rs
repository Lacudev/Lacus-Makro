//! config.json: read again only when the file changes; saves merge into it.
use crate::log::{local_dir, APP_DIR, SETTINGS_DIR};
use crate::util::{epoch, write_swap};
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

pub type Cfg = Arc<Map<String, Value>>;

pub static FILE: LazyLock<PathBuf> = LazyLock::new(|| SETTINGS_DIR.join("config.json"));
pub static HISTORY: LazyLock<PathBuf> = LazyLock::new(|| APP_DIR.join("history.jsonl"));

type Key = (u64, u64); // modified time bits, size
static LOADED: RwLock<Option<(Key, Cfg)>> = RwLock::new(None);
static SAVING: Mutex<()> = Mutex::new(());

pub static DEFAULTS: LazyLock<Map<String, Value>> = LazyLock::new(|| {
    let mut all = json!({
        "webhook_url": "",
        "webhooks": [], // more webhooks: [{name, url, on, kinds, accounts, modes, roles}]
        "setup_done": false, // the first start's opening and quick setup were seen
        "ui_motion": true,
        "auto_update": true,
        "ui_open": {}, // which sections of the pages are folded out
        "cooldown_seconds": 300,
        "auto_items": false,
        "anti_afk": true,
        "clicks": {},
        "private_server": "",
        "auto_reconnect": false,
        "low_end": false,
        "rejoin_browser": false,
        "eden_on": false,
        "eden_ping": "",
        "eden_record": false,
        "eden_path": true,
        "merchant_on": false,
        "collect_on": false,
        "collect_merchants": ["Jester", "Mari"],
        "buy_items": {},
        "buy_list": "",
        "fish_on": false,
        "fish_vip": true,
        "fischl_on": false,
        "fischl_skip": [],
        "fischl_points": [],
        "walk_abyssal": false,
        "fish_sell": 0,
        "fish_sell_all": true,
        "fish_full_check": true,
        "fish_sell_amount": 10,
        "clip_on": false,
        "clip_min": "1,000,000,000",
        "clip_quality": "768p",
        "clip_key_on": false,
        "clip_keys": "Win+Alt+G",
        "equip_on": false,
        "equip_aura": "",
        "fish_shop_on": false,
        "fish_shop": {},
        "hold_biomes": crate::biomes::HOLD,
        "selector_on": false,
        "selector_biome": "HEAVEN",
        "pop_on": false,
        "pop_items": {},
        "craft_hp": false,
        "craft_buy_lucky": true,
        "craft_on": false,
        "craft_names": "Heavenly Potion",
        "craft_every": 60,
        "craft_readd": false,
        "memory_on": false,
        "memory_skip": [],
        "chalice_on": false,
        "chalice_biomes": crate::chalice::BOOST.map(|b| b.0),
        "vip_plus": false,
        "quest_on": false,
        "quest_kinds": ["aura", "biome", "meditation"],
        "quest_skip": "",
        "quest_dismiss": false,
        "quest_break_biomes": [],
        "quest_res_biomes": [],
        "quest_cap_on": false,
        "quest_cap_min": 30,
        "hunt_aura": "",
        "eden_leave": [],
        "summary_on": false,
        "summary_min": 60,
        "summary_hook": true,
        "summary_bot": true,
        "bot_on": false,
        "bot_token": "",
        "bot_owner": "",
        "bot_alerts": "dm",
        "bot_stuck": true,
        "bot_stuck_min": 10,
        "profiles": {}
    });
    // the Accounts page, then the Legacy manager
    let more = json!({
        "accounts_on": true,
        "accounts_multi": false,
        "accounts_main": "",
        "accounts_names": {},
        "accounts_known": {},
        "accounts_links": {},
        "multi_on": false,
        "multi_limit": 4,
        "multi_afk": true,
        "multi_afk_min": 10,
        "multi_afk_action": "jump",
        "multi_trim": false,
        "multi_low": false,
        "multi_stagger": 8,
        "multi_spares": false,
        "multi_age_h": 0,
        "multi_lowcpu": false,
        "multi_merchants": true,
        "multi_actions_on": false,
        "multi_actions": [],
        "multi_actions_key": "F6",
        "multi_actions_presets": {},
        "multi_cpu_on": false,
        "multi_cpu_game_pct": 50,
        "multi_cpu_menu_pct": 80,
        "multi_cpu_min_fps": 10,
        "multi_cpu_exempt": [],
        "multi_cpu_wait_name": true,
        "multi_cpu_hold_biome": true,
        "multi_cpu_hold_merchant": true,
        "multi_cpu_edge": false,
        "multi_hook_report": "",
        "multi_hook_skip_unknown": false,
        "multi_hook_hourly": false,
        "multi_found_window": "3600",
        "multi_biomes": {},
        "multi_gate": true,
        "multi_gate_s": 120,
        "multi_first_s": 0,
        "multi_join_s": 360,
        "multi_offline_s": 0,
        "multi_inactive_s": 0,
        "multi_menu_min": 0,
        "multi_one_server": false,
        "multi_cap_limit": 3,
        "multi_close_h": 0.0,
        "multi_close_warn_min": 5,
        "multi_close_ping": "",
        "multi_sol_items": false,
        "multi_sol_skip": [],
        "multi_sol_chat": false,
        "multi_fish": false,
        "multi_fish_vip": [],
        "multi_afk_accounts": {},
        "multi_trim_s": 15,
        "multi_trim_mb": 1024,
        "multi_ram_cap": false,
        "multi_ram_cap_mb": 2048,
        "multi_win_place": "off",
        "multi_win_x": 0,
        "multi_win_y": 0,
        "multi_win_w": 800,
        "multi_win_h": 600,
        "multi_win_bare": false,
        "multi_one_window": false,
        "multi_strap_one": false,
        "multi_popups": false,
        "multi_logs_clean": false,
        "multi_logs_h": 24,
        "multi_clock_start": false,
        "multi_fps_cap": 0
    });
    if let (Some(a), Some(b)) = (all.as_object_mut(), more.as_object()) {
        a.extend(b.clone());
    }
    all.as_object().cloned().unwrap_or_default()
});

fn same_kind(a: &Value, b: &Value) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

fn key() -> Option<Key> {
    let m = std::fs::metadata(&*FILE).ok()?;
    Some((epoch(m.modified().ok()?).to_bits(), m.len()))
}

/// Settings, with anything unreadable or of the wrong type left at its default.
pub fn load() -> Cfg {
    let k = key();
    if let (Some(k), Some((had, cfg))) = (k, LOADED.read().as_ref()) {
        if *had == k {
            return cfg.clone();
        }
    }
    let mut cfg = DEFAULTS.clone();
    let stored = std::fs::read(&*FILE).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let good = stored.is_some();
    if let Some(Value::Object(m)) = stored {
        for (k, v) in m {
            if DEFAULTS.get(&k).map_or(true, |d| same_kind(d, &v)) {
                cfg.insert(k, v);
            }
        }
    }
    let cfg = Arc::new(cfg);
    if let (Some(k), true) = (k, good) {
        *LOADED.write() = Some((k, cfg.clone()));
    }
    cfg
}

/// Merge into the stored file.
pub fn save_map(new: Map<String, Value>) -> std::io::Result<()> {
    let _g = SAVING.lock();
    let mut all = (*load()).clone();
    for (k, v) in new {
        all.insert(k, v);
    }
    write_swap(&FILE, &serde_json::to_vec_pretty(&all)?)?;
    if let Some(k) = key() {
        *LOADED.write() = Some((k, Arc::new(all)));
    }
    Ok(())
}

pub fn save(v: Value) -> std::io::Result<()> {
    save_map(v.as_object().cloned().unwrap_or_default())
}

pub fn set(key: &str, v: Value) -> std::io::Result<()> {
    let mut m = Map::new();
    m.insert(key.into(), v);
    save_map(m)
}

pub fn get(key: &str) -> Value {
    load().get(key).cloned().unwrap_or(Value::Null)
}
pub fn on(key: &str) -> bool {
    load().get(key) == Some(&Value::Bool(true))
}
/// A switch that is on unless it was turned off.
pub fn on_or(key: &str, default: bool) -> bool {
    load().get(key).and_then(Value::as_bool).unwrap_or(default)
}
pub fn num(key: &str, default: f64) -> f64 {
    num_of(load().get(key)).unwrap_or(default)
}
pub fn int(key: &str, default: i64) -> i64 {
    num(key, default as f64) as i64
}
pub fn text(key: &str) -> String {
    load().get(key).and_then(Value::as_str).unwrap_or("").to_string()
}
pub fn list(key: &str) -> Vec<String> {
    names(load().get(key))
}
pub fn names(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}
/// A number, also when it was saved as text ("1,000").
pub fn num_of(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.replace([',', '_', ' '], "").parse().ok(),
        _ => None,
    }
}

/// First start: take over the settings of an older Lacus Makro (they used to lie between the logs), else those of an
/// MMacro on this PC (no sign-ins, clips or logs). The old files stay where they are.
pub fn adopt_old() {
    let _ = std::fs::create_dir_all(&*SETTINGS_DIR);
    let paths = SETTINGS_DIR.join("fishing_paths.json");
    if !FILE.exists() && !paths.exists() {
        let _ = std::fs::copy(APP_DIR.join("fishing_paths.json"), &paths);
    }
    if FILE.exists() {
        return;
    }
    for (from, dir) in [("LacusMakro", APP_DIR.clone()), ("MMacro", local_dir().join("MMacro"))] {
        let Ok(b) = std::fs::read(dir.join("config.json")) else { continue };
        if serde_json::from_slice::<Value>(&b).map_or(false, |v| v.is_object()) && write_swap(&FILE, &b).is_ok() {
            crate::note!("app", "settings_adopted from={from}");
            return;
        }
    }
}
