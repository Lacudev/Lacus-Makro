// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Block lists and private server links. Talks only to roblox.com, as each account, with its own cookie.
use super::accounts::{self as ma, Account};
use crate::util::sleep;
use crate::game;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

const PLACE: &str = "15532962292";
const PACE_S: f64 = 1.5; // between calls on one account
static TOKENS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

/// The page's one job at a time.
#[derive(Default)]
pub struct Job {
    pub busy: bool,
    pub what: String,
    pub lines: Vec<String>,
}
pub static JOB: LazyLock<Mutex<Job>> = LazyLock::new(Default::default);

/// Run `work` on its own thread; what it says shows on the page.
pub fn start(what: &str, need_alts: bool, work: impl FnOnce(Vec<Account>, &dyn Fn(&str)) -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let alts: Vec<Account> = ma::list().into_iter().filter(|a| !a.cookie.is_empty()).collect();
    if need_alts && alts.is_empty() {
        return Err("add an account first".into());
    }
    {
        let mut j = JOB.lock();
        if j.busy {
            return Err(format!("still busy with {}", j.what));
        }
        *j = Job { busy: true, what: what.into(), lines: vec![] };
    }
    std::thread::spawn(move || {
        let tell = |m: &str| {
            let mut j = JOB.lock();
            j.lines.push(m.into());
            let n = j.lines.len().saturating_sub(80);
            j.lines.drain(..n);
        };
        if let Err(e) = work(alts, &tell) {
            tell(&format!("Stopped: {e}"));
        }
        JOB.lock().busy = false;
    });
    Ok(())
}

/// (status, json) as this account. Redoes a 403 with the token it hands back, waits out 429s.
fn api(a: &mut Account, url: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
    let mut last = (0, Value::Null);
    for _ in 0..4 {
        let token = TOKENS.lock().get(&a.uid).cloned().unwrap_or_default();
        let r = ma::http(url, &a.cookie, body, &token)?;
        if r.cookie != a.cookie {
            a.cookie = r.cookie.clone();
            let fresh = r.cookie.clone();
            ma::edit(&a.uid, |x| x.cookie = fresh)?;
        }
        last = (r.status, r.data);
        if r.status == 403 && !r.token.is_empty() && r.token != token {
            TOKENS.lock().insert(a.uid.clone(), r.token);
        } else if r.status == 429 {
            sleep(r.retry.clamp(1.0, 60.0));
        } else {
            break;
        }
    }
    Ok(last)
}

fn why(d: &Value) -> String {
    d["errors"][0]["message"].as_str().filter(|m| !m.is_empty()).map_or(String::new(), |m| format!(": {}", crate::util::head(m, 80)))
}

/// Usernames and user ids from a pasted list: commas, spaces or lines.
pub fn parse_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for w in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|w| !w.is_empty()) {
        if !out.iter().any(|o| o == w) {
            out.push(w.into());
        }
    }
    out.truncate(100);
    out
}

fn result(status: u16, d: &Value, un: bool) -> String {
    if matches!(status, 200 | 204) {
        return if un { "unblocked" } else { "blocked" }.into();
    }
    let msg = d["errors"][0]["message"].as_str().unwrap_or("").to_lowercase();
    let code = d["errors"][0]["code"].as_i64();
    let had = code == Some(if un { 4 } else { 1 }) || msg.contains("already") || msg.contains("not blocked");
    match status {
        409 => "already".into(),
        404 if un => "already".into(),
        400 if had => "already".into(),
        401 => "signed out".into(),
        _ => format!("failed (HTTP {status}){}", why(d)),
    }
}

/// Block (or unblock) every name on every account, one call at a time.
pub fn block_all(mut alts: Vec<Account>, names: Vec<String>, un: bool, tell: &dyn Fn(&str)) -> Result<(), String> {
    let (mut ids, words): (Vec<String>, Vec<String>) = names.into_iter().partition(|n| n.chars().all(|c| c.is_ascii_digit()));
    let ok: Vec<&String> = words.iter().filter(|w| re!(r"^\w{3,20}$").is_match(w)).collect();
    let mut found: HashMap<String, String> = HashMap::new();
    if !ok.is_empty() {
        let url = "https://users.roblox.com/v1/usernames/users";
        let (_, d) = api(&mut alts[0], url, Some(&json!({"usernames": ok, "excludeBannedUsers": false})))?;
        for r in d["data"].as_array().into_iter().flatten() {
            if let (Some(n), Some(id)) = (r["requestedUsername"].as_str(), r["id"].as_u64()) {
                found.insert(n.to_lowercase(), id.to_string());
            }
        }
    }
    let missing: Vec<&str> = words.iter().filter(|w| !found.contains_key(&w.to_lowercase())).map(|w| w.as_str()).collect();
    if !missing.is_empty() {
        tell(&format!("Not found: {}", missing.join(", ")));
    }
    ids.extend(found.into_values());
    if ids.is_empty() {
        tell("No players left to do");
        return Ok(());
    }
    for a in &mut alts {
        let mut tally: Vec<(String, u32)> = vec![];
        let me = a.uid.clone();
        for id in ids.iter().filter(|i| **i != me) {
            sleep(PACE_S);
            let do_ = if un { "unblock-user" } else { "block-user" };
            let url = format!("https://apis.roblox.com/user-blocking-api/v1/users/{id}/{do_}");
            let (s, d) = api(a, &url, Some(&json!({})))?;
            let got = result(s, &d, un);
            match tally.iter_mut().find(|t| t.0 == got) {
                Some(t) => t.1 += 1,
                None => tally.push((got.clone(), 1)),
            }
            if got == "signed out" {
                break;
            }
        }
        let said: Vec<String> = tally.iter().map(|(k, n)| format!("{n} {k}")).collect();
        tell(&format!("{}: {}", a.name, if said.is_empty() { "nothing to do".into() } else { said.join(", ") }));
    }
    Ok(())
}

/// A launchable link from a private server's details, or "".
fn link_of(d: &Value) -> String {
    let code = d["joinCode"].as_str().unwrap_or("");
    if !code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric()) {
        return format!("https://www.roblox.com/games/{PLACE}/-?privateServerLinkCode={code}");
    }
    let link = game::tidy_link(d["link"].as_str().unwrap_or(""));
    if game::deeplink(&link).is_some() { link } else { String::new() }
}

/// (link or "", what happened). Makes a server only when `price` is set (the page asked first).
fn server_link(a: &mut Account, price: Option<i64>) -> Result<(String, String), String> {
    let no = |s: String| Ok((String::new(), s));
    let url = format!("https://games.roblox.com/v1/games/{PLACE}/private-servers?limit=25&excludeFriendServers=true");
    let (s, d) = api(a, &url, None)?;
    if s != 200 {
        return no(if s == 401 { "signed out".into() } else { format!("lookup failed (HTTP {s})") });
    }
    let mine = |v: &&Value| v["owner"]["id"].as_u64().map_or(true, |i| i.to_string() == a.uid) && v["vipServerId"].is_u64();
    let own = d["data"].as_array().and_then(|l| l.iter().find(mine)).and_then(|v| v["vipServerId"].as_u64());
    let (id, made) = match (own, price) {
        (Some(id), _) => (id, ""),
        (None, None) => return no("has no private server".into()),
        (None, Some(price)) => {
            sleep(PACE_S);
            let (s, d) = api(a, &format!("https://apis.roblox.com/universes/v1/places/{PLACE}/universe"), None)?;
            let Some(uni) = d["universeId"].as_u64() else { return no(format!("game lookup failed (HTTP {s})")) };
            sleep(PACE_S);
            let body = json!({"name": crate::util::head(&a.name, 50), "expectedPrice": price});
            let (s, d) = api(a, &format!("https://games.roblox.com/v1/games/vip-servers/{uni}"), Some(&body))?;
            match d["vipServerId"].as_u64().or(d["id"].as_u64()) {
                Some(id) if matches!(s, 200 | 201) => (id, "made one, "),
                _ => return no(format!("not made (HTTP {s}){}", why(&d))),
            }
        }
    };
    sleep(PACE_S);
    let (s, d) = api(a, &format!("https://games.roblox.com/v1/vip-servers/{id}"), None)?;
    if s != 200 {
        return no(format!("{made}link lookup failed (HTTP {s})"));
    }
    if d["active"] == false {
        return no(format!("{made}its server is off"));
    }
    let link = link_of(&d);
    let said = if link.is_empty() { "no link yet: make one on its Roblox server page" } else { "link saved" };
    Ok((link, format!("{made}{said}")))
}

/// Each alt without its own link gets its private server's link.
pub fn grab_links(alts: Vec<Account>, price: Option<i64>, tell: &dyn Fn(&str)) -> Result<(), String> {
    for mut a in alts {
        if !a.link.is_empty() {
            tell(&format!("{}: has a link already, skipped", a.name));
            continue;
        }
        let (link, said) = server_link(&mut a, price)?;
        if !link.is_empty() {
            ma::edit(&a.uid, |x| x.link = link)?;
        }
        tell(&format!("{}: {said}", a.name));
    }
    Ok(())
}
