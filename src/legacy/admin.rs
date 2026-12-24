// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Notes, groups, pings, bulk actions, clean up, backups and the Roblox Account Manager import.
use super::accounts::{self as ma, Account, Fail};
use super::{say, tools, wait, Stop};
use crate::log::APP_DIR;
use crate::util::{mono, now, stamp, write_swap};
use crate::win::{self, Hwnd};
use crate::{cfg, net};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

const KEEP: usize = 30;
const DAY_S: f64 = 86400.0;
pub const FLAGS: [&str; 3] = ["nolink", "bad", "off"];
/// user id -> windows we hid.
pub static HIDDEN: LazyLock<Mutex<HashMap<String, Vec<Hwnd>>>> = LazyLock::new(Default::default);
/// user id -> (client start, first seen in the server).
pub static JOINED: LazyLock<Mutex<HashMap<String, (f64, f64)>>> = LazyLock::new(Default::default);

fn path() -> PathBuf {
    APP_DIR.join("alts_admin.json") // user id -> note, group, ping, exempt, launched, active
}
pub fn folder() -> PathBuf {
    APP_DIR.join("backups")
}
static EXTRA: LazyLock<Mutex<Map<String, Value>>> = LazyLock::new(|| Mutex::new(read()));

fn read() -> Map<String, Value> {
    let v = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    v.and_then(|v| v.as_object().cloned()).unwrap_or_default()
}
fn write(m: &Map<String, Value>) {
    if let Err(e) = write_swap(&path(), Value::Object(m.clone()).to_string().as_bytes()) {
        say(&format!("WARN alt_notes_not_saved msg=\"{e}\""));
    }
}

pub fn of(uid: &str) -> Value {
    EXTRA.lock().get(uid).cloned().unwrap_or(json!({}))
}
pub fn put(uid: &str, new: Value) {
    let mut m = EXTRA.lock();
    let r = m.entry(uid.to_string()).or_insert_with(|| json!({}));
    for (k, v) in new.as_object().into_iter().flatten() {
        r[k.as_str()] = v.clone();
    }
    write(&m);
}

/// Checked per-account fields. ping: any text, the Discord user ids in it are kept.
pub fn edit(uid: &str, a: &Value) -> Result<(), String> {
    let mut new = Map::new();
    for (k, most) in [("note", 200), ("group", 40)] {
        if let Some(v) = a.get(k).filter(|v| !v.is_null()) {
            let s = v.as_str().filter(|s| s.chars().count() <= most && !s.chars().any(char::is_control));
            new.insert(k.into(), s.ok_or(format!("{k}: text up to {most} characters"))?.trim().into());
        }
    }
    if let Some(p) = a["ping"].as_str() {
        let mut ids: Vec<&str> = re!(r"\d{17,20}").find_iter(p).map(|m| m.as_str()).collect();
        ids.dedup();
        ids.truncate(10);
        new.insert("ping".into(), json!(ids));
    }
    if let Some(e) = a["exempt"].as_bool() {
        new.insert("exempt".into(), e.into());
    }
    put(uid, new.into());
    Ok(())
}

/// Alts that never count against the window limit.
pub fn exempt_ids() -> HashSet<String> {
    EXTRA.lock().iter().filter(|x| x.1["exempt"].as_bool() == Some(true)).map(|x| x.0.clone()).collect()
}

fn flag(a: &Account, f: &str) -> bool {
    match f {
        "nolink" => a.link.is_empty(),
        "bad" => a.bad || a.cookie.is_empty(),
        _ => !a.on,
    }
}

/// Alts to delete: not launched for `days` (and never launched, with `never`), and/or with the flags.
pub fn stale(days: i64, use_days: bool, never: bool, flags: &[String], every: bool) -> Vec<Account> {
    if !use_days && flags.is_empty() {
        return vec![];
    }
    ma::list()
        .into_iter()
        .filter(|a| {
            let t = of(&a.uid)["launched"].as_f64().unwrap_or(0.0);
            let old = if t > 0.0 { now() - t >= days as f64 * DAY_S } else { never };
            let has = flags.iter().filter(|f| flag(a, f)).count();
            (!use_days || old) && (flags.is_empty() || has >= if every { flags.len() } else { 1 })
        })
        .collect()
}

/// Show or hide each alt's Roblox window; hidden ones keep running. How many windows changed.
pub fn show(uids: &[String], on: bool) -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow;
    let mut n = 0;
    for uid in uids {
        let hid = if on { HIDDEN.lock().remove(uid) } else { None };
        let pid = ma::RUN.lock().get(uid).map(|r| r.pid);
        let all = hid.unwrap_or_else(|| pid.map_or(vec![], tools::windows_of));
        for h in all.iter().filter(|h| win::is_window(**h)) {
            unsafe { ShowWindow(win::h(*h), if on { 5 } else { 0 }) };
            if on && win::minimised(*h) {
                unsafe { ShowWindow(win::h(*h), 9) };
            }
            n += 1;
        }
        if !on && !all.is_empty() {
            HIDDEN.lock().insert(uid.clone(), all);
        }
    }
    n
}

/// Start (or close then start) these alts one after another on a thread.
pub fn start(uids: Vec<String>, link: String, restart: bool) {
    super::sol::play_watch(); // alts started before Start need Play clicked too
    std::thread::spawn(move || {
        let mut done = 0;
        for (i, uid) in uids.iter().enumerate() {
            let Some(a) = ma::get(uid).filter(|a| !a.cookie.is_empty()) else { continue };
            if restart {
                ma::kill(uid);
            }
            if i > 0 {
                crate::util::sleep(cfg::int("multi_stagger", ma::STAGGER_S).max(2) as f64);
            }
            match ma::launch(&a, if a.link.is_empty() { &link } else { &a.link }, "") {
                Ok(_) => {
                    put(uid, json!({"launched": now()}));
                    let _ = ma::edit(uid, |a| a.bad = false);
                    done += 1;
                }
                Err(e) => {
                    if matches!(e, Fail::Refused(_)) {
                        let _ = ma::edit(uid, |a| a.bad = true);
                    }
                    say(e.text());
                    crate::app::toast(e.text(), false);
                }
            }
        }
        crate::app::toast(&format!("Started {done} alt{}", if done == 1 { "" } else { "s" }), true);
    });
}

pub fn close(uids: &[String]) -> usize {
    for uid in uids {
        ma::kill(uid);
        HIDDEN.lock().remove(uid);
    }
    uids.len()
}

pub fn set_on(uids: &[String], on: bool) -> Result<(), String> {
    ma::change(|l| l.iter_mut().filter(|a| uids.contains(&a.uid)).for_each(|a| a.on = on)).map_err(|e| e.to_string())?;
    if !on {
        close(uids);
    }
    Ok(())
}

pub fn clear_flags(uids: &[String]) -> Result<(), String> {
    ma::change(|l| {
        for a in l.iter_mut().filter(|a| uids.contains(&a.uid)) {
            a.bad = false;
            a.cap = false;
        }
    })
    .map_err(|e| e.to_string())?;
    for u in uids {
        ma::STREAK.lock().remove(u);
        ma::RESTARTS.lock().remove(u);
    }
    Ok(())
}

/// A backup first.
pub fn delete(uids: &[String]) -> Result<usize, String> {
    backup("before delete")?;
    close(uids);
    ma::change(|l| l.retain(|a| !uids.contains(&a.uid))).map_err(|e| e.to_string())?;
    let mut m = EXTRA.lock();
    m.retain(|k, _| !uids.contains(k));
    write(&m);
    Ok(uids.len())
}

// ---------------------------------------------------------------- Roblox Account Manager
/// Accounts from Roblox Account Manager's web server on this PC. Errors never hold the password.
pub fn ram_rows(port: u16, password: &str, group: &str) -> Result<Vec<Value>, String> {
    let mut url = format!("http://127.0.0.1:{port}/GetAccountsJson?IncludeCookies=true");
    for (k, v) in [("Password", password), ("Group", group)] {
        if !v.is_empty() {
            url += &format!("&{k}={}", net::quote(v));
        }
    }
    match net::AGENT.get(&url).call() {
        Ok(r) => Ok(r.into_json::<Value>().ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()),
        Err(ureq::Error::Status(400, _)) => {
            Err("turn on Allow external connections and Allow GetCookie in Account Manager".into())
        }
        Err(ureq::Error::Status(401, _)) => Err("Account Manager refused the password".into()),
        Err(ureq::Error::Status(c, _)) => Err(format!("Account Manager answered HTTP {c}")),
        Err(_) => Err(format!("Roblox Account Manager did not answer on port {port} (is its web server on?)")),
    }
}

/// Account Manager rows into the saved alts. merge off = replace them all. Returns how many came in.
pub fn ram_import(rows: &[Value], merge: bool, cookies: bool, links: bool) -> Result<usize, String> {
    let mut l = if merge { ma::list() } else { vec![] };
    let (mut n, mut groups) = (0, vec![]);
    for r in rows {
        let uid = r["UserID"].to_string().trim_matches('"').to_string();
        let cookie = ma::clean_cookie(r["Cookie"].as_str().unwrap_or(""));
        if uid.is_empty() || !uid.chars().all(|c| c.is_ascii_digit()) || cookie.is_empty() {
            continue;
        }
        let link = crate::game::tidy_link(r["Fields"]["SavedJobId"].as_str().unwrap_or(""));
        let link = if crate::game::deeplink(&link).is_some() { link } else { String::new() };
        match l.iter_mut().find(|a| a.uid == uid) {
            Some(a) => {
                if cookies {
                    a.cookie = cookie;
                    a.bad = false;
                }
                if links {
                    a.link = link;
                }
            }
            None => {
                let name = crate::util::head(r["Username"].as_str().unwrap_or(&uid), 40);
                l.push(Account { name, uid: uid.clone(), cookie, on: true, link, ..Default::default() });
            }
        }
        if let Some(g) = r["Group"].as_str().map(str::trim).filter(|g| !g.is_empty()) {
            groups.push((uid, crate::util::head(g, 40)));
        }
        n += 1;
    }
    if n == 0 {
        return Err("Account Manager gave no account with a sign-in".into());
    }
    backup("before import")?;
    if !merge {
        let gone: Vec<String> = ma::runs().into_iter().map(|r| r.0).filter(|u| !l.iter().any(|a| a.uid == *u)).collect();
        close(&gone);
    }
    ma::change(|x| *x = l).map_err(|e| e.to_string())?;
    for (uid, g) in groups {
        if of(&uid)["group"].as_str().unwrap_or("").is_empty() {
            put(&uid, json!({"group": g}));
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------- backups
/// Newest first.
pub fn backups() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".zip"))
        .collect();
    out.sort_by(|a, b| b.cmp(a));
    out
}

/// Zip of the alts, their notes and the settings. Sign-ins stay locked to this Windows user.
pub fn backup(why: &str) -> Result<String, String> {
    let name = format!("{}{}{why}.zip", stamp(now()).replace(':', "-"), if why.is_empty() { "" } else { " " });
    let files = ["accounts.json", "config.json", "alts_admin.json"];
    let files: Vec<(String, Vec<u8>)> =
        files.iter().filter_map(|f| Some((f.to_string(), std::fs::read(if *f == "config.json" { crate::cfg::FILE.clone() } else { APP_DIR.join(f) }).ok()?))).collect();
    write_swap(&folder().join(&name), &crate::zip::pack(&files)).map_err(|e| e.to_string())?;
    for old in backups().into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(folder().join(old));
    }
    Ok(name)
}

/// Puts a backup's alts and notes back. Returns its settings for the caller to apply.
pub fn restore(name: &str) -> Result<Option<Map<String, Value>>, String> {
    if !backups().iter().any(|b| b == name) {
        return Err("no such backup".into());
    }
    let bad = || "that backup is damaged".to_string();
    let files = crate::zip::unpack(&std::fs::read(folder().join(name)).map_err(|e| e.to_string())?).ok_or_else(bad)?;
    let get = |k: &str| -> Result<Option<Value>, String> {
        files.iter().find(|f| f.0 == k).map(|f| serde_json::from_slice(&f.1).map_err(|_| bad())).transpose()
    };
    let (alts, notes, conf) = (get("accounts.json")?, get("alts_admin.json")?, get("config.json")?);
    if alts.as_ref().map_or(false, |v| !v.is_array())
        || notes.as_ref().map_or(false, |v| !v.is_object())
        || conf.as_ref().map_or(false, |v| !v.is_object())
    {
        return Err(bad());
    }
    backup("before restore")?;
    if let Some(v) = alts {
        write_swap(&APP_DIR.join("accounts.json"), v.to_string().as_bytes()).map_err(|e| e.to_string())?;
        ma::reload();
    }
    if let Some(Value::Object(m)) = notes {
        write(&m);
        *EXTRA.lock() = m;
    }
    Ok(conf.and_then(|c| c.as_object().cloned()))
}

/// Thread body: when each alt last started and was last in its server. Writes at most once a minute.
pub fn watch(stop: Stop) {
    let newest = backups().first().map_or(0.0, |b| crate::logs::mtime(&folder().join(b)));
    if now() - newest >= DAY_S {
        if let Err(e) = backup("daily") {
            say(&format!("WARN backup_failed msg=\"{e}\""));
        }
    }
    let mut wrote = 0.0;
    while !wait(&stop, 5.0) {
        let mut new = vec![];
        for (uid, r) in ma::runs() {
            let had = of(&uid);
            if had["launched"].as_f64().unwrap_or(0.0) < r.at - 1.0 {
                new.push((uid.clone(), json!({"launched": r.at})));
            }
            if r.inside {
                let mut j = JOINED.lock();
                if j.get(&uid).map_or(true, |x| x.0 != r.at) {
                    j.insert(uid.clone(), (r.at, now()));
                }
                if mono() - wrote >= 60.0 {
                    new.push((uid, json!({"active": now()})));
                }
            }
        }
        if !new.is_empty() {
            wrote = mono();
        }
        for (uid, v) in new {
            put(&uid, v);
        }
    }
}
