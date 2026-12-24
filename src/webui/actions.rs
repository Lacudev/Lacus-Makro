//! The page's buttons. Err = what to tell the user.
use super::live::{self, ADDING, HOOK_TEST, VIEW};
use super::settings;
use crate::legacy::{accounts as ma, actions as act, admin, launch, tools, web, windows as lw};
use crate::log::APP_DIR;
use crate::util::{sleep, Defer};
use crate::{accounts, app, biomes, bugreport, cfg, clipper, discord, fishing_paths, game, img, memmatch};
use crate::{selector, stats, ui, win};
use base64::Engine;
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};

type Q = Result<Value, String>;

const ORIGINAL: &str = "https://github.com/ManasAarohi1/MMacro";
const INVITE: &str = "https://discord.gg/oppression"; // Manas' server, linked in the credits

pub const NAMES: &[&str] = &[
    "start", "stop", "close", "open_folder", "open_link", "stats_view", "credits", "setup.check", "update.check", "calibration", "calibrate", "show_point",
    "reset_point", "hook_test", "discord.reveal", "hook_save", "hook_on", "hook_remove", "hook_move", "hook_row_test", "hooks_report",
    "account_main", "account_name", "account_link", "fishing.paths", "fishing.import_path", "fishing.clear_path", "items.info",
    "items.rewards", "clip_keys_capture", "profiles.names", "profiles.save", "profiles.load", "profiles.delete", "profiles.preset",
    "report.make", "add_alt", "alt_on", "remove_alt", "alt_up", "alt_link", "import_alts", "tile_alts", "merchant_fix", "act_test",
    "act_pause", "act_pick", "act_preset_save", "act_preset_load", "act_preset_delete", "admin_start", "admin_restart", "admin_close",
    "admin_show", "admin_hide", "admin_enable", "admin_disable", "admin_clear", "admin_delete", "admin_edit", "admin_match",
    "admin_import", "admin_backup", "admin_backups_open", "admin_restore", "launch_priority", "launch_last_once", "launch_clear_flags",
    "launch_pause", "launch_close_all", "launch_orphans", "web_block", "web_links", "win_afk_test", "win_save_spot", "win_clean_logs",
    "win_rs_read", "win_rs_write", "win_rs_lock", "win_rs_profile", "win_clock_sync", "win_heap", "win_multi_check", "win_multi_fix",
];

// ---------------------------------------------------------------- arguments
fn text<'a>(a: &'a Value, k: &str) -> &'a str {
    a[k].as_str().unwrap_or("")
}
fn flag(a: &Value, k: &str) -> Result<bool, String> {
    a[k].as_bool().ok_or(format!("{k} is true or false"))
}
fn alt(a: &Value) -> Result<ma::Account, String> {
    a["user_id"].as_str().and_then(ma::get).ok_or("no such alt".into())
}
fn ids(a: &Value) -> Result<Vec<String>, String> {
    let out: Vec<String> = cfg::names(a.get("ids")).into_iter().filter(|u| ma::get(u).is_some()).collect();
    if out.is_empty() { Err("pick at least one alt first".into()) } else { Ok(out) }
}
fn io<T>(r: std::io::Result<T>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}
fn s(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
fn good(t: &str) {
    ui::notice(t, ui::GOOD, 2500);
}
fn dim(t: &str) {
    ui::notice(t, ui::DIM, 5000);
}

pub fn run(name: &str, a: &Value) -> Q {
    Ok(match name {
        // ------------------------------------------------ every page
        "start" => {
            if !app::RUNNING.on() {
                app::start();
            }
            json!({"running": app::RUNNING.on()})
        }
        "stop" => {
            if app::RUNNING.on() {
                app::stop("Stop pressed");
            }
            json!({"running": app::RUNNING.on()})
        }
        "close" => app::close().into(),
        "open_folder" => {
            let dir = match text(a, "what") {
                "logs" => APP_DIR.clone(),
                "settings" => crate::log::SETTINGS_DIR.clone(),
                "clips" => clipper::clip_dir(),
                _ => return Err("what is logs, settings or clips".into()),
            };
            io(std::fs::create_dir_all(&dir))?;
            io(win::shell_open(&dir.to_string_lossy()))?;
            true.into()
        }
        "open_link" => {
            let to = match text(a, "to") {
                "invite" => INVITE,
                "original" => ORIGINAL,
                "github" => crate::update::REPO,
                _ => return Err("to is invite, original or github".into()),
            };
            io(win::shell_open(to))?;
            true.into()
        }
        "update.check" => crate::update::check(true).into(),
        "stats_view" => stats_view(a)?,
        "credits" => credits(),
        "setup.check" => json!({"ocr": crate::ocr::available(), "english": crate::ocr::english(), "roblox": crate::game::roblox_window().is_some(),
                                "folder": crate::log::SETTINGS_DIR.to_string_lossy()}),
        "calibration" => ui::calibration(text(a, "only")),
        "calibrate" => {
            ui::calibrate(text(a, "name"))?;
            true.into()
        }
        "show_point" => {
            ui::show_point(text(a, "name"))?;
            true.into()
        }
        "reset_point" => {
            ui::reset_point(text(a, "name"))?;
            true.into()
        }
        // ------------------------------------------------ Discord
        "hook_test" => test_hook(&cfg::text("webhook_url"), "main")?,
        "hook_row_test" => {
            let (l, i) = hook_at(a)?;
            test_hook(text(&l[i], "url"), &i.to_string())?
        }
        "discord.reveal" => {
            let key = text(a, "key");
            if let Some(i) = a["index"].as_u64() {
                let l = hooks();
                l.get(i as usize).map(|r| r["url"].clone()).ok_or("no such webhook")?
            } else if settings::SECRET.contains(&key) {
                settings::value(key)
            } else {
                return Err("unknown setting".into());
            }
        }
        "hook_save" => hook_save(a)?,
        "hook_on" => {
            let on = flag(a, "on")?;
            let (mut l, i) = hook_at(a)?;
            l[i]["on"] = on.into();
            save_hooks(l)?
        }
        "hook_remove" => {
            let (mut l, i) = hook_at(a)?;
            l.remove(i);
            save_hooks(l)?
        }
        "hook_move" => {
            let (mut l, i) = hook_at(a)?;
            if i > 0 {
                l.swap(i, i - 1);
            }
            save_hooks(l)?
        }
        "hooks_report" => {
            if !discord::accounts_report() {
                return Err("add a report webhook or your Discord webhook first".into());
            }
            true.into()
        }
        // ------------------------------------------------ Accounts
        "account_main" => {
            accounts::set_main(text(a, "id"))?;
            true.into()
        }
        "account_name" => {
            let (id, name) = (window(a)?, text(a, "name"));
            if name.chars().count() > 40 || name.chars().any(char::is_control) {
                return Err("names are up to 40 characters".into());
            }
            accounts::rename(&id, name);
            true.into()
        }
        "account_link" => {
            let id = window(a)?;
            let l = link(a)?;
            accounts::set_link(&id, &l);
            (!l.is_empty()).into()
        }
        // ------------------------------------------------ Fishing and Items
        "fishing.paths" => fishing_paths::status(),
        "fishing.import_path" => {
            let p = std::path::PathBuf::from(text(a, "path").trim().trim_matches('"'));
            if !p.extension().map_or(false, |e| e.eq_ignore_ascii_case("ahk")) || !p.is_file() {
                return Err("Pick an .ahk file".into());
            }
            fishing_paths::import_part(&p, path_part(a)?).map_err(|e| e.to_string())?
        }
        "fishing.clear_path" => fishing_paths::clear_part(path_part(a)?).map_err(|e| e.to_string())?,
        "items.info" => json!({
            "colours": biomes::COLOURS.iter().map(|b| (b.0.to_string(), biomes::hex(b.1).into())).collect::<Map<_, _>>(),
            "drives": selector::DRIVES.iter().map(|d| (d.0.to_string(), d.1.into())).collect::<Map<_, _>>(),
            "quest_hints": {
                "fishing": "Only finish with Auto Fish on",
                "delivery": "Walks over and hands the item in; dismissed if you don't have it",
                "resonance": "Walks to the Grail and offers the item once its biome comes",
                "player": "Joins a public server and spams the aura below until it's done (30 min max)",
            },
            "luckies": app::CRAFT_LUCKIES,
        }),
        "items.rewards" => rewards(),
        "clip_keys_capture" => {
            app::capture_clip_key()?;
            "press it now".into()
        }
        // ------------------------------------------------ Profiles and reports
        "profiles.names" => profile_names(),
        "profiles.save" => profile_save(a)?,
        "profiles.load" => {
            let n = profile_name(a)?;
            let got = profiles().get(&n).and_then(Value::as_object).cloned().ok_or(format!("no profile called {n}"))?;
            apply(&got, false)?
        }
        "profiles.delete" => {
            let mut all = profiles();
            all.shift_remove(&profile_name(a)?);
            io(cfg::set("profiles", all.into()))?;
            profile_names()
        }
        "profiles.preset" => apply(&preset(text(a, "name")).ok_or("preset is Idle, Fishing or Eden")?, true)?,
        "report.make" => {
            let wrong = a["wrong"].as_str().ok_or("wrong is text")?;
            let (state, said) = bugreport::make_and_send(wrong, text(a, "who"))?;
            json!({"state": state, "text": said})
        }
        _ => return legacy(name, a),
    })
}

/// The old account manager's buttons.
fn legacy(name: &str, a: &Value) -> Q {
    Ok(match name {
        "add_alt" => add_alt(text(a, "cookie"))?,
        "alt_on" => {
            let (x, on) = (alt(a)?, flag(a, "on")?);
            ma::edit(&x.uid, |x| x.on = on)?;
            on.into()
        }
        "remove_alt" => {
            let x = alt(a)?;
            ma::kill(&x.uid);
            io(ma::change(|l| l.retain(|b| b.uid != x.uid)))?;
            true.into()
        }
        "alt_up" => {
            let x = alt(a)?;
            io(ma::change(|l| {
                let i = l.iter().position(|b| b.uid == x.uid).unwrap_or(0);
                if i > 0 {
                    l.swap(i, i - 1);
                }
                i > 0
            }))?
            .into()
        }
        "alt_link" => {
            let (x, l) = (alt(a)?, link(a)?);
            let set = !l.is_empty();
            ma::edit(&x.uid, |x| x.link = l)?;
            set.into()
        }
        "import_alts" => {
            import(7963, String::new(), String::new(), true, true, false);
            "started".into()
        }
        "tile_alts" => {
            let n = tools::tile();
            if n == 0 {
                dim("No alt window open");
            }
            (n > 0).into()
        }
        "merchant_fix" => {
            let on = flag(a, "on")?;
            if let Err(e) = tools::merchant_fix(on) {
                note!("multi", "WARN merchant_fix_failed on={on} msg=\"{e}\"");
                return Err(format!("Merchant fix not changed: {e}"));
            }
            note!("multi", "merchant_fix on={on}");
            on.into()
        }
        // ------------------------------------------------ actions
        "act_test" => {
            let n = act::test(&act::text(&a["name"], "Name", 40)?)?;
            format!("Testing on {n} alt{}", s(n)).into()
        }
        "act_pause" => {
            act::PAUSED.set(!act::PAUSED.on());
            act::PAUSED.on().into()
        }
        "act_pick" => {
            act::pick();
            true.into()
        }
        "act_preset_save" => {
            let (n, mut p) = (act::text(&a["name"], "Name", 40)?, act::presets());
            if !p.contains_key(&n) && p.len() >= 20 {
                return Err("Up to 20 presets".into());
            }
            p.insert(n, act::rows().into());
            act_presets(p)?
        }
        "act_preset_load" => {
            let n = act::text(&a["name"], "Name", 40)?;
            let p = act::presets().get(&n).cloned().ok_or(format!("No preset called {n}"))?;
            io(cfg::set("multi_actions", act::clean(&p)?.into()))?;
            true.into()
        }
        "act_preset_delete" => {
            let mut p = act::presets();
            p.shift_remove(&act::text(&a["name"], "Name", 40)?);
            act_presets(p)?
        }
        // ------------------------------------------------ admin
        "admin_start" | "admin_restart" => {
            let (l, link) = (ids(a)?, app::server_link());
            if link.is_empty() && l.iter().any(|u| ma::get(u).map_or(false, |a| a.link.is_empty())) {
                return Err("set your private server link first, or give these alts their own".into());
            }
            let n = l.len();
            admin::start(l, link, name == "admin_restart");
            n.into()
        }
        "admin_close" => admin::close(&ids(a)?).into(),
        "admin_show" => admin::show(&ids(a)?, true).into(),
        "admin_hide" => admin::show(&ids(a)?, false).into(),
        "admin_enable" | "admin_disable" => {
            let l = ids(a)?;
            admin::set_on(&l, name == "admin_enable")?;
            l.len().into()
        }
        "admin_clear" => {
            let l = ids(a)?;
            admin::clear_flags(&l)?;
            l.len().into()
        }
        "admin_delete" => admin::delete(&ids(a)?)?.into(),
        "admin_edit" => {
            admin::edit(&alt(a)?.uid, a)?;
            true.into()
        }
        "admin_match" => {
            let days = if a["days"].is_null() { 30 } else { a["days"].as_i64().unwrap_or(0) };
            if !(1..=36500).contains(&days) {
                return Err("days: a whole number from 1".into());
            }
            let flags = cfg::names(a.get("flags"));
            if flags.iter().any(|f| !admin::FLAGS.contains(&f.as_str())) {
                return Err("unknown flag".into());
            }
            admin::stale(days, a["use_days"] != false, a["never"] == true, &flags, a["all"] == true)
                .iter()
                .map(|x| json!({"id": x.uid, "name": x.name}))
                .collect::<Vec<_>>()
                .into()
        }
        "admin_import" => {
            let port = if a["port"].is_null() { 7963 } else { a["port"].as_i64().unwrap_or(0) };
            if !(1..=65535).contains(&port) {
                return Err("port: 1 to 65535".into());
            }
            let (pw, group) = (text(a, "password"), text(a, "group"));
            if pw.len() > 200 || group.len() > 100 {
                return Err("password or group too long".into());
            }
            import(port as u16, pw.into(), group.into(), a["merge"] != false, a["cookies"] == true, a["links"] == true);
            "started".into()
        }
        "admin_backup" => admin::backup("")?.into(),
        "admin_backups_open" => {
            io(std::fs::create_dir_all(admin::folder()))?;
            io(win::shell_open(&admin::folder().to_string_lossy()))?;
            true.into()
        }
        "admin_restore" => restore(text(a, "name"))?.into(),
        // ------------------------------------------------ starting
        "launch_priority" => {
            let x = alt(a)?;
            let v = a["value"].as_i64().filter(|v| (-3..=3).contains(v)).ok_or("priority is a whole number from -3 to 3")?;
            ma::edit(&x.uid, |x| x.priority = v)?;
            v.into()
        }
        "launch_last_once" => {
            let x = alt(a)?;
            ma::edit(&x.uid, |x| x.last_once = !x.last_once)?;
            (!x.last_once).into()
        }
        "launch_clear_flags" => {
            admin::clear_flags(&[alt(a)?.uid])?;
            true.into()
        }
        "launch_pause" => {
            let on = flag(a, "on")?;
            ma::set_paused(on);
            on.into()
        }
        "launch_close_all" => launch::close_all().into(),
        "launch_orphans" => launch::kill_orphans().into(),
        // ------------------------------------------------ on the web
        "web_block" => {
            let t = a["names"].as_str().filter(|t| t.chars().count() <= 4000).ok_or("needs a list of players")?;
            let (names, un) = (web::parse_names(t), flag(a, "unblock")?);
            if names.is_empty() {
                return Err("type some usernames or user ids first".into());
            }
            let what = if un { "unblocking" } else { "blocking" };
            web::start(what, true, move |alts, tell| web::block_all(alts, names, un, tell))?;
            what.into()
        }
        "web_links" => {
            let price = if a["create"] == true {
                Some(a["price"].as_i64().filter(|p| (0..=10000).contains(p)).ok_or("price is a whole number of Robux")?)
            } else {
                None
            };
            web::start("private servers", true, move |alts, tell| web::grab_links(alts, price, tell))?;
            "private servers".into()
        }
        // ------------------------------------------------ windows
        "win_afk_test" => afk_test(a)?,
        "win_save_spot" => lw::save_spot()?,
        "win_clean_logs" => {
            let (n, mb) = lw::clean_logs(cfg::num("multi_logs_h", 24.0));
            format!("Deleted {n} old logs ({mb:.0} MB)").into()
        }
        "win_rs_read" => json!(io(lw::rs_read())?),
        "win_rs_write" => {
            let v = a["values"].as_object().filter(|v| (1..=500).contains(&v.len())).ok_or("nothing to save")?;
            lw::rs_write(v)?;
            v.len().into()
        }
        "win_rs_lock" => {
            io(tools::lock(a["on"] == true))?;
            tools::locked().into()
        }
        "win_rs_profile" => json!(lw::profile(text(a, "do"), text(a, "name"))?),
        "win_clock_sync" => {
            std::thread::spawn(|| good(&format!("Clock: {}", lw::clock_sync())));
            "syncing".into()
        }
        "win_heap" => {
            if a["undo"] == true {
                lw::heap_restore()?;
            } else if !lw::heap_raise()? {
                return Ok("already raised".into());
            }
            "restart the PC for it to work".into()
        }
        "win_multi_check" => {
            if !ma::hold_mutex() {
                return Err("a Roblox opened before Lacus Makro is in the way: close Roblox, or use Fix".into());
            }
            "Several Roblox windows can open".into()
        }
        "win_multi_fix" => lw::multi_start(a["close"] == true).into(),
        _ => return Err("unknown action".into()),
    })
}

// ---------------------------------------------------------------- stats and credits
fn stats_view(a: &Value) -> Q {
    let view = text(a, "view");
    if !stats::VIEWS.contains(&view) {
        return Err("not a stats view".into());
    }
    let mut span = VIEW.lock().1;
    if view == "Custom" {
        let got = stats::custom_span(text(a, "from"), text(a, "to"));
        span = Some(got.ok_or("Dates are YYYY-MM-DD, with To on or after From.")?);
    }
    *VIEW.lock() = (view.into(), span);
    Ok(live::run_stats())
}

fn picture(kind: &str, data: &[u8]) -> Value {
    format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(data)).into()
}

fn credits() -> Value {
    json!({
        "maker": {"name": "Lacudev", "picture": "img/lacudev.webp", "what": "Developer of Lacus Makro"},
        "testers": [{"name": "Feffen94", "picture": "img/feffen94.webp", "what": "Tester"},
                    {"name": "möwin", "picture": "img/moewin.webp", "what": "Tester"}],
        "original": [
            {"name": "Manas", "picture": picture("png", include_bytes!("../../assets/axolotl.png")), "what": "Creator of MMacro", "link": "invite"},
            {"name": "@criticize.", "picture": picture("png", include_bytes!("../../assets/coteab.png")), "what": "Fishing logic, Coteab"},
            {"name": "Cresqnt, Jirach1", "picture": picture("gif", include_bytes!("../../assets/jirach1.gif")), "what": "Legacy accounts, M.J.JARAM"},
        ],
    })
}

// ---------------------------------------------------------------- webhooks
fn test_hook(url: &str, id: &str) -> Q {
    static N: AtomicU64 = AtomicU64::new(0);
    let url = discord::clean_url(url);
    if !url.starts_with("https://") {
        return Err("Add your Discord webhook first".into());
    }
    let n = N.fetch_add(1, Ordering::Relaxed) + 1;
    let id = id.to_string();
    let say = move |state: &str, text: &str| *HOOK_TEST.lock() = json!({"n": n, "id": id, "state": state, "text": text});
    say("sending", "Sending a test");
    let secret = url.clone();
    discord::test(&url, Box::new(move |r| match r {
        Ok(()) => say("ok", "Test sent to Discord"),
        Err(why) if why.contains("404") || why.contains("401") => {
            say("bad", "Discord doesn't know this webhook. Copy it again from the channel's settings")
        }
        Err(why) => say("bad", &discord::capital(&why.replace(&secret, "the webhook"))),
    }));
    Ok(n.into())
}

fn hooks() -> Vec<Value> {
    cfg::get("webhooks").as_array().cloned().unwrap_or_default()
}
fn hook_at(a: &Value) -> Result<(Vec<Value>, usize), String> {
    let l = hooks();
    let i = a["index"].as_u64().map(|i| i as usize).filter(|i| *i < l.len()).ok_or("no such webhook")?;
    Ok((l, i))
}
fn save_hooks(l: Vec<Value>) -> Q {
    io(cfg::set("webhooks", l.into()))?;
    Ok(live::hook_rows())
}
/// Add a webhook (no index) or change one. The page never has the saved link, so an empty one keeps it.
fn hook_save(a: &Value) -> Q {
    let mut row = a["hook"].clone();
    let mut l = hooks();
    let at = match a["index"].is_null() {
        true => None,
        false => Some(hook_at(a)?.1),
    };
    if let Some(i) = at {
        if text(&row, "url").trim().is_empty() {
            row["url"] = l[i]["url"].clone();
        }
    }
    let row = discord::check_hook(&row)?;
    let same = |r: &Value| discord::clean_url(text(r, "url")) == text(&row, "url");
    if l.iter().enumerate().any(|(i, r)| Some(i) != at && same(r)) || text(&row, "url") == cfg::text("webhook_url") {
        return Err("this webhook is already on the list".into());
    }
    match at {
        Some(i) => l[i] = row,
        None if l.len() >= discord::MAX_HOOKS => return Err(format!("up to {} webhooks", discord::MAX_HOOKS)),
        None => l.push(row),
    }
    save_hooks(l)
}

// ---------------------------------------------------------------- accounts
fn window(a: &Value) -> Result<String, String> {
    let id = text(a, "id");
    if !re!(r"^\d{1,20}$").is_match(id) {
        return Err("that window has not joined a game yet".into());
    }
    Ok(id.into())
}
fn link(a: &Value) -> Result<String, String> {
    let l = a["link"].as_str().filter(|l| l.chars().count() <= 600 && !l.chars().any(char::is_control));
    let l = game::tidy_link(l.ok_or("needs a link up to 600 characters")?);
    if !l.is_empty() && game::deeplink(&l).is_none() {
        return Err("not a Roblox game or private server link".into());
    }
    Ok(l)
}

// ---------------------------------------------------------------- fishing and items
fn path_part(a: &Value) -> Result<&str, String> {
    Some(text(a, "part")).filter(|p| ["fish", "sell"].contains(p)).ok_or("part must be fish or sell".into())
}

/// [{name, label, pic}] for the skip picker; pic is cut above the amount.
fn rewards() -> Value {
    static ALL: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        let pic = |n: &str| -> Option<Value> {
            let i = img::Rgb::decode(memmatch::picture(n)?)?;
            let i = i.crop(0, 0, i.w as i32, (0.76 * i.h as f64) as i32);
            let k = (64.0 / i.w.max(i.h) as f64).min(1.0);
            let i = i.area(((i.w as f64 * k) as usize).max(1), ((i.h as f64 * k) as usize).max(1));
            Some(picture("png", &i.png()?))
        };
        let label = |n: &str| n.rsplit_once('.').map_or(n, |x| x.0).to_string();
        memmatch::rewards().map(|n| json!({"name": n, "label": label(n), "pic": pic(n).unwrap_or("".into())})).collect::<Vec<_>>().into()
    });
    ALL.clone()
}

// ---------------------------------------------------------------- profiles
/// Your own links, ids and PC are the same whatever you run.
const KEEP: [&str; 7] = ["webhook_url", "private_server", "eden_ping", "pc_speed", "webhooks", "setup_done", "auto_update"];
fn ours(k: &str) -> bool {
    !KEEP.contains(&k) && !["multi_", "bot_", "accounts_", "ui_"].iter().any(|p| k.starts_with(p))
}
fn profiles() -> Map<String, Value> {
    cfg::get("profiles").as_object().cloned().unwrap_or_default()
}
fn profile_names() -> Value {
    let mut n: Vec<String> = profiles().into_iter().map(|p| p.0).collect();
    n.sort_by_key(|n| n.to_lowercase());
    n.into()
}
fn profile_name(a: &Value) -> Result<String, String> {
    let n = text(a, "name").trim();
    if n.is_empty() || n.chars().count() > 30 {
        return Err("a profile name is 1 to 30 letters".into());
    }
    Ok(n.into())
}
fn profile_save(a: &Value) -> Q {
    let (n, mut all) = (profile_name(a)?, profiles());
    if !all.contains_key(&n) && all.len() >= 30 {
        return Err("30 profiles at most, delete one first".into());
    }
    let c = cfg::load();
    let mine = settings::SETTINGS.iter().filter(|s| ours(s.key)).map(|s| (s.key.to_string(), settings::get(s, &c)));
    all.insert(n, mine.collect::<Map<_, _>>().into());
    io(cfg::set("profiles", all.into()))?;
    Ok(profile_names())
}
pub fn profile_list() -> Vec<String> {
    cfg::names(Some(&profile_names()))
}

/// Built in: only these switches change.
fn preset(name: &str) -> Option<Map<String, Value>> {
    let on = |keys: &[&str], v: bool| keys.iter().map(|k| (k.to_string(), v.into())).collect::<Vec<(String, Value)>>();
    let (yes, no): (&[&str], &[&str]) = match name {
        // Anti-AFK is the only thing that touches Roblox
        "Idle" => (&["anti_afk"], &[
            "auto_reconnect", "merchant_on", "collect_on", "auto_items", "fish_on", "eden_on", "quest_on", "craft_on", "craft_hp",
            "memory_on", "chalice_on", "selector_on", "pop_on", "equip_on", "clip_on", "clip_key_on", "fischl_on", "multi_fish",
            "multi_actions_on", "multi_sol_items", "multi_sol_chat",
        ]),
        "Fishing" => (&["anti_afk", "auto_reconnect", "merchant_on", "fish_on"], &["eden_on"]),
        "Eden" => (&["anti_afk", "auto_reconnect", "merchant_on", "eden_on"], &["fish_on"]),
        _ => return None,
    };
    Some(on(no, false).into_iter().chain(on(yes, true)).collect())
}

fn apply(got: &Map<String, Value>, built_in: bool) -> Q {
    if app::RUNNING.on() {
        return Err("stop the macro first".into());
    }
    let mut skipped = vec![];
    // offs first: Fishing and Eden (and the two crafters) can't both be on
    for on in [false, true] {
        for (k, v) in got.iter().filter(|(_, v)| (**v == true) == on) {
            if settings::spec(k).is_some() && (built_in || ours(k)) && settings::put(k, v.clone()).is_err() {
                skipped.push(k.clone()); // a setting whose choices changed since it was saved
            }
        }
    }
    Ok(json!({"skipped": skipped}))
}

// ---------------------------------------------------------------- Legacy helpers
fn act_presets(p: Map<String, Value>) -> Q {
    let mut names: Vec<String> = p.keys().cloned().collect();
    names.sort();
    io(cfg::set("multi_actions_presets", p.into()))?;
    Ok(names.into())
}

/// The cookie goes straight to the saved alts, never into a log or an answer.
fn add_alt(cookie: &str) -> Q {
    if cookie.trim().is_empty() {
        return Err("paste the cookie first".into());
    }
    if cookie.len() > 8192 {
        return Err("that is too long for a cookie".into());
    }
    let mut job = ADDING.lock();
    if job.1 {
        return Err("still adding the last one".into());
    }
    *job = (job.0 + 1, true, String::new());
    let (id, cookie) = (job.0, cookie.to_string());
    drop(job);
    std::thread::spawn(move || {
        let _g = Defer(|| ADDING.lock().1 = false);
        match ma::add(&cookie) {
            Ok(name) => good(&format!("Added {name}")),
            Err(e) => ADDING.lock().2 = e,
        }
    });
    Ok(json!({"id": id}))
}

fn import(port: u16, password: String, group: String, merge: bool, cookies: bool, links: bool) {
    std::thread::spawn(move || {
        let got = admin::ram_rows(port, &password, &group).and_then(|r| admin::ram_import(&r, merge, cookies, links));
        match got {
            Ok(n) => good(&format!("Imported {n} alt{}", s(n))),
            Err(e) => ui::notice(&e, ui::BAD, 8000),
        }
    });
}

/// Alts and their notes back from the file; settings go through the page's checks. How many no longer fit.
fn restore(name: &str) -> Result<usize, String> {
    let Some(c) = admin::restore(name)? else { return Ok(0) };
    let (mut skipped, mut rest) = (0, Map::new());
    for (k, v) in c {
        match settings::spec(&k) {
            Some(sp) => {
                // the file holds stored values, put() takes the page's
                let mut one = Map::new();
                one.insert(k.clone(), v);
                skipped += settings::put(&k, settings::get(sp, &one)).is_err() as usize;
            }
            None => {
                rest.insert(k, v);
            }
        }
    }
    io(cfg::save_map(rest))?;
    Ok(skipped)
}

/// One Anti-AFK action now, in one alt or in all, with their own settings.
fn afk_test(a: &Value) -> Q {
    let (uid, runs) = (text(a, "user_id"), ma::runs());
    let pids: Vec<u32> = runs.iter().filter(|r| uid.is_empty() || r.0 == uid).map(|r| r.1.pid).collect();
    if pids.is_empty() {
        return Err(if uid.is_empty() { "no alt running" } else { "that alt is not running" }.into());
    }
    let n = pids.len();
    std::thread::spawn(move || {
        for pid in pids {
            let ok = tools::afk_one(pid, &app::busy);
            let said = match ok {
                Some(true) => "done",
                Some(false) => "window not reached",
                None => "set to do nothing",
            };
            (if ok == Some(false) { dim } else { good })(&format!("Anti-AFK test: {said}"));
            sleep(0.2);
        }
    });
    Ok(n.into())
}
