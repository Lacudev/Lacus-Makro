// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Several Roblox accounts at once: saved sign-ins, launch into one server, keep them running.
use super::{admin, say, wait};
use crate::log::APP_DIR;
use crate::logs::{self, has};
use crate::util::{mono, now, rand01, sleep, write_swap, Flag};
use crate::{cfg, game, net, win};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

pub const STAGGER_S: i64 = 8; // between launches
const RETRY_S: f64 = 60.0; // after a failed launch
const POLL_S: f64 = 5.0;
pub const JOIN_S: f64 = 360.0; // open this long and never in the server: start it again
pub const MARK: &str = "796379"; // browsertrackerid start: our alt clients
pub const BLOCKED: &str = "a Roblox opened before Lacus Makro is in the way, so only one can open at a time: use Fix next to \
Multi-instance on the Legacy page, then start the alts again";

fn path() -> PathBuf {
    APP_DIR.join("accounts.json")
}
fn run_path() -> PathBuf {
    APP_DIR.join("alts_running.json") // no cookies in it
}
fn pause_path() -> PathBuf {
    APP_DIR.join("alts_paused") // there = paused, across restarts
}

#[derive(Clone, Default)]
pub struct Account {
    pub name: String,
    pub uid: String,
    pub cookie: String,
    pub on: bool,
    pub link: String,
    pub priority: i64,
    pub last_once: bool,
    pub bad: bool,
    pub cap: bool,
}

/// A client we launched.
#[derive(Clone, Default)]
pub struct Run {
    pub pid: u32,
    pub at: f64,
    pub log: Option<PathBuf>,
    pos: u64,
    pub inside: bool,
    in_at: f64,
    seen: f64,
    rpc: bool,
    pub menu: f64,
    pub play: bool,
    job: String,
    gone: Option<String>,
}

pub static LIST: LazyLock<Mutex<Vec<Account>>> = LazyLock::new(|| Mutex::new(load()));
pub static RUN: LazyLock<Mutex<BTreeMap<String, Run>>> = LazyLock::new(|| Mutex::new(restore_run()));
/// Times keep() started it again, this macro run.
pub static RESTARTS: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Default::default);
/// Restarts in a row without getting into the game.
pub static STREAK: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Default::default);
pub static PAUSED: LazyLock<Flag> = LazyLock::new(|| Flag::new(pause_path().exists()));
pub static LAUNCHING: Mutex<()> = Mutex::new(());
static GUARD: Mutex<isize> = Mutex::new(0);

pub fn list() -> Vec<Account> {
    LIST.lock().clone()
}
pub fn get(uid: &str) -> Option<Account> {
    LIST.lock().iter().find(|a| a.uid == uid).cloned()
}
pub fn runs() -> Vec<(String, Run)> {
    RUN.lock().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}
pub fn name_of(uid: &str) -> String {
    get(uid).map_or(uid.to_string(), |a| a.name)
}

/// Change the saved accounts, then write them.
pub fn change<T>(f: impl FnOnce(&mut Vec<Account>) -> T) -> std::io::Result<T> {
    let mut l = LIST.lock();
    let out = f(&mut l);
    save(&l)?;
    Ok(out)
}
pub fn edit(uid: &str, f: impl FnOnce(&mut Account)) -> Result<(), String> {
    let mut found = false;
    change(|l| {
        if let Some(a) = l.iter_mut().find(|a| a.uid == uid) {
            f(a);
            found = true;
        }
    })
    .map_err(|e| e.to_string())?;
    if found { Ok(()) } else { Err("no such alt".into()) }
}

// ---------------------------------------------------------------- saved sign-ins
fn dpapi(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::*;
    unsafe {
        let src = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        let n = std::ptr::null();
        let ok = if lock {
            CryptProtectData(&src, n, std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&src, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(),
                               CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 {
            return None;
        }
        let got = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(got)
    }
}

/// Locked to this Windows user.
pub fn lock(text: &str) -> std::io::Result<String> {
    use base64::Engine;
    let b = dpapi(text.as_bytes(), true).ok_or_else(|| std::io::Error::other("Windows could not lock a saved sign-in"))?;
    Ok(format!("dpapi:{}", base64::engine::general_purpose::STANDARD.encode(b)))
}

/// "" for one that isn't locked, or was locked by another Windows user or PC.
pub fn unlock(text: &str) -> String {
    use base64::Engine;
    text.strip_prefix("dpapi:")
        .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok())
        .and_then(|b| dpapi(&b, false))
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default()
}

/// Raw .ROBLOSECURITY value from a pasted cookie, header or 'name=value; ...' line.
pub fn clean_cookie(value: &str) -> String {
    let s = value.trim();
    let key = "roblosecurity=";
    let s = s.to_ascii_lowercase().find(key).map_or(s, |i| &s[i + key.len()..]);
    let s: String = s.split(';').next().unwrap_or("").split_whitespace().collect();
    let s = s.trim_matches(|c| c == '"' || c == '\'').to_string();
    if s.chars().all(|c| ('!'..='~').contains(&c)) { s } else { String::new() } // header-safe or nothing
}

fn load() -> Vec<Account> {
    let rows = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let one = |r: &Value| {
        let t = |k: &str| r[k].as_str().unwrap_or("").to_string();
        let b = |k: &str| r[k].as_bool().unwrap_or(false);
        Account {
            name: t("name"), uid: t("user_id"), cookie: unlock(&t("cookie")), on: r["on"].as_bool().unwrap_or(true),
            link: t("link"), priority: r["priority"].as_i64().unwrap_or(0).clamp(-3, 3), last_once: b("last_once"), bad: b("bad"),
            cap: b("cap"),
        }
    };
    rows.as_ref().and_then(Value::as_array).into_iter().flatten().filter(|r| r.is_object()).map(one).collect()
}

fn save(l: &[Account]) -> std::io::Result<()> {
    let mut rows = Vec::new();
    for a in l {
        let mut r = Map::new();
        r.insert("name".into(), a.name.clone().into());
        r.insert("user_id".into(), a.uid.clone().into());
        r.insert("cookie".into(), if a.cookie.is_empty() { String::new() } else { lock(&a.cookie)? }.into());
        r.insert("on".into(), a.on.into());
        if !a.link.is_empty() {
            r.insert("link".into(), a.link.clone().into());
        }
        if a.priority != 0 {
            r.insert("priority".into(), a.priority.into());
        }
        for (k, v) in [("last_once", a.last_once), ("bad", a.bad), ("cap", a.cap)] {
            if v {
                r.insert(k.into(), true.into());
            }
        }
        rows.push(Value::Object(r));
    }
    write_swap(&path(), &serde_json::to_vec_pretty(&rows)?)
}

/// Read the file again (a backup was put back).
pub fn reload() {
    *LIST.lock() = load();
}

// ---------------------------------------------------------------- Roblox, as one account
pub struct Answer {
    pub status: u16,
    pub data: Value,
    /// The cookie, new if Roblox rotated it.
    pub cookie: String,
    pub token: String,
    pub retry: f64,
    ticket: String,
}

/// Never follows a redirect: the cookie only ever goes to the address asked for.
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    let mut b = ureq::AgentBuilder::new().redirects(0).timeout(std::time::Duration::from_secs(15)).user_agent("Roblox/WinInet");
    if let Ok(c) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(c));
    }
    b.build()
});

/// Errors never hold the cookie.
pub fn http(url: &str, cookie: &str, body: Option<&Value>, token: &str) -> Result<Answer, String> {
    let mut r = AGENT.request(if body.is_some() { "POST" } else { "GET" }, url);
    r = r.set("Referer", "https://www.roblox.com/").set("Accept", "application/json");
    if !cookie.is_empty() {
        r = r.set("Cookie", &format!(".ROBLOSECURITY={cookie}"));
    }
    if !token.is_empty() {
        r = r.set("X-CSRF-TOKEN", token);
    }
    let got = match body {
        Some(b) => r.set("Content-Type", "application/json").send_string(&b.to_string()),
        None => r.call(),
    };
    let r = match got {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(format!("Roblox did not answer ({})", net::why(&e))),
    };
    let head = |k: &str| r.header(k).unwrap_or("").to_string();
    let fresh = r
        .all("set-cookie")
        .into_iter()
        .filter(|c| c.to_ascii_lowercase().starts_with(".roblosecurity="))
        .map(clean_cookie)
        .filter(|c| !c.is_empty())
        .last()
        .unwrap_or_else(|| cookie.to_string());
    Ok(Answer {
        status: r.status(),
        cookie: fresh,
        token: head("x-csrf-token"),
        ticket: head("rbx-authentication-ticket"),
        retry: head("retry-after").parse().unwrap_or(10.0),
        data: r.into_json().unwrap_or(Value::Null),
    })
}

/// POST, redoing it once with the token a 403 hands back.
fn post(url: &str, cookie: &str, body: &Value) -> Result<Answer, String> {
    let a = http(url, cookie, Some(body), "")?;
    if a.status == 403 && !a.token.is_empty() {
        return http(url, &a.cookie, Some(body), &a.token);
    }
    Ok(a)
}

pub fn whoami(cookie: &str) -> Result<(String, String), String> {
    let a = http("https://users.roblox.com/v1/users/authenticated", cookie, None, "")?;
    match a.data["id"].as_u64() {
        Some(id) if a.status == 200 => Ok((id.to_string(), a.data["name"].as_str().map_or(id.to_string(), String::from))),
        _ => Err(format!("that sign-in was refused (HTTP {})", a.status)),
    }
}

/// Save an account from its .ROBLOSECURITY cookie; same user = cookie replaced.
pub fn add(cookie: &str) -> Result<String, String> {
    let cookie = clean_cookie(cookie);
    if cookie.is_empty() {
        return Err("no cookie given".into());
    }
    let (uid, name) = whoami(&cookie)?;
    change(|l| {
        l.retain(|a| a.uid != uid);
        l.push(Account { name: name.clone(), uid, cookie, on: true, ..Default::default() });
    })
    .map_err(|e| e.to_string())?;
    Ok(name)
}

/// Hold Roblox's one-client lock so more clients can open. Call before the first client starts.
pub fn hold_mutex() -> bool {
    let mut g = GUARD.lock();
    if *g == 0 {
        let name = win::wide("ROBLOX_singletonEvent");
        *g = unsafe { windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 1, name.as_ptr()) } as isize;
    }
    *g != 0
}
pub fn holds_mutex() -> bool {
    *GUARD.lock() != 0
}

/// (place id, link code or "") from a game / private / share link or a bare place id.
fn target(link: &str, cookie: &str) -> Result<(String, String), String> {
    let s = link.trim();
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
        return Ok((s.into(), String::new()));
    }
    let deep = game::deeplink(&game::tidy_link(s)).unwrap_or_default();
    if let Some(m) = re!(r"placeId=(\d+)(?:&linkCode=(\w+))?").captures(&deep) {
        return Ok((m[1].into(), m.get(2).map_or("", |x| x.as_str()).into()));
    }
    let Some(m) = re!(r"share_links\?code=(\w+)").captures(&deep) else {
        return Err("not a Roblox game or private server link".into());
    };
    if cookie.is_empty() {
        return Err("a share link needs a signed-in account to open".into());
    }
    let a = post("https://apis.roblox.com/sharelinks/v1/resolve-link", cookie, &json!({"linkId": &m[1], "linkType": "Server"}))?;
    let inv = &a.data["privateServerInviteData"];
    match inv["linkCode"].as_str().filter(|c| a.status == 200 && !c.is_empty()) {
        Some(c) => Ok((inv["placeId"].to_string().trim_matches('"').into(), c.into())),
        None => Err(format!("that share link could not be opened (HTTP {})", a.status)),
    }
}

pub enum Fail {
    /// Roblox turned the saved sign-in down.
    Refused(String),
    Other(String),
}
impl From<String> for Fail {
    fn from(s: String) -> Fail {
        Fail::Other(s)
    }
}
impl Fail {
    pub fn text(&self) -> &str {
        match self {
            Fail::Refused(s) | Fail::Other(s) => s,
        }
    }
}

/// One-use sign-in ticket. Saves a cookie Roblox rotates.
fn ticket(a: &Account) -> Result<String, Fail> {
    let r = post("https://auth.roblox.com/v1/authentication-ticket", &a.cookie, &json!({}))?;
    if r.cookie != a.cookie {
        let fresh = r.cookie.clone();
        if edit(&a.uid, |x| x.cookie = fresh).is_err() {
            say(&format!("{}: new sign-in not saved", a.name));
        }
    }
    if !r.ticket.is_empty() {
        return Ok(r.ticket);
    }
    let why = format!("{}: sign-in refused (HTTP {}), add the account again", a.name, r.status);
    Err(if r.status == 401 { Fail::Refused(why) } else { Fail::Other(why) })
}

/// Roblox clients on this desktop: pid -> start time.
fn players() -> HashMap<u32, f64> {
    win::processes()
        .into_iter()
        .filter(|p| p.name == game::PLAYER && win::mine(p.pid))
        .filter_map(|p| Some((p.pid, win::proc_started(p.pid)?)))
        .collect()
}

/// One of the clients this manager opened, by its command line.
pub fn marked(pid: u32) -> bool {
    win::cmdline(pid).map_or(false, |c| c.contains(&format!("browsertrackerid:{MARK}")))
}

/// New client pid that lives 3 s (the first one can hand off to a second). One with `mark` in its command line first.
fn new_pid(before: &HashSet<u32>, t0: f64, mark: &str) -> Option<u32> {
    let end = mono() + 60.0;
    let (mut pick, mut since) = (None, 0.0);
    while mono() < end {
        let live = players();
        if pick.map_or(true, |p| !live.contains_key(&p)) {
            let fresh: Vec<u32> = live.iter().filter(|(p, t)| !before.contains(p) && **t >= t0 - 2.0).map(|x| *x.0).collect();
            let ours: Vec<u32> =
                fresh.iter().filter(|p| win::cmdline(**p).map_or(false, |c| c.contains(mark))).copied().collect();
            let from = if ours.is_empty() { fresh } else { ours };
            pick = from.into_iter().max_by(|a, b| live[a].total_cmp(&live[b]));
            since = mono();
        } else if mono() - since >= 3.0 {
            return pick;
        }
        sleep(0.5);
    }
    pick.filter(|p| win::alive(*p))
}

fn save_run() {
    let rows: Map<String, Value> = RUN
        .lock()
        .iter()
        .map(|(k, r)| (k.clone(), json!({"pid": r.pid, "log": r.log, "pos": r.pos, "at": r.at, "in": r.inside})))
        .collect();
    let _ = write_swap(&run_path(), Value::Object(rows).to_string().as_bytes());
}

/// Same client still there (same pid and start time)?
pub fn same(r: &Run) -> bool {
    win::proc_started(r.pid).map_or(false, |t| (t - r.at).abs() <= 1.0) && win::proc_name(r.pid).as_deref() == Some(game::PLAYER)
}

/// Clients a previous macro run launched that still live.
fn restore_run() -> BTreeMap<String, Run> {
    let rows = std::fs::read(run_path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
    let mut out = BTreeMap::new();
    for (uid, r) in rows.as_object().into_iter().flatten() {
        let run = Run {
            pid: r["pid"].as_u64().unwrap_or(0) as u32,
            at: r["at"].as_f64().unwrap_or(0.0),
            log: r["log"].as_str().map(PathBuf::from),
            pos: r["pos"].as_u64().unwrap_or(0),
            inside: r["in"].as_bool().unwrap_or(true),
            ..Default::default()
        };
        if same(&run) && win::mine(run.pid) {
            out.insert(uid.clone(), run);
        }
    }
    out
}

/// The log born nearest after the client's start that no other alt has.
fn claim_log(t0: f64) -> Option<PathBuf> {
    let taken: HashSet<PathBuf> = RUN.lock().values().filter_map(|r| r.log.clone()).collect();
    let free: Vec<PathBuf> = logs::all_logs().into_iter().filter(|p| !taken.contains(p) && !logs::tray_log(p)).collect();
    logs::born_after(&free, t0)
}

/// Start a client signed in as this account in that server. One at a time.
pub fn launch(a: &Account, link: &str, job: &str) -> Result<u32, Fail> {
    let _g = LAUNCHING.lock();
    if let Some(r) = RUN.lock().get(&a.uid) {
        return Ok(r.pid);
    }
    if !hold_mutex() {
        return Err(Fail::Other(BLOCKED.into())); // a new client would close the one before it
    }
    let (place, code) = target(link, &a.cookie)?;
    let tick = ticket(a)?;
    let mark = format!("browsertrackerid:{MARK}{:06}", (rand01() * 1e6) as u32);
    let req = if !code.is_empty() {
        format!("RequestPrivateGame&placeId={place}&linkCode={code}")
    } else if !job.is_empty() {
        format!("RequestGameJob&placeId={place}&gameId={job}")
    } else {
        format!("RequestGame&placeId={place}")
    };
    let uri = format!(
        "roblox-player:1+launchmode:play+gameinfo:{tick}+launchtime:{:.0}+{mark}+placelauncherurl:\
         https://assetgame.roblox.com/game/PlaceLauncher.ashx?request={req}+robloxLocale:en_us+gameLocale:en_us",
        now() * 1000.0
    );
    let before: HashSet<u32> = players().into_keys().collect();
    let t0 = now();
    // the error text would hold the ticket
    win::shell_open(&uri).map_err(|_| Fail::Other("Roblox is not installed or would not start".into()))?;
    let Some(pid) = new_pid(&before, t0, &mark) else {
        return Err(Fail::Other(format!("{}: no Roblox window came up", a.name)));
    };
    let at = win::proc_started(pid).unwrap_or(t0);
    let run = Run { pid, at, log: claim_log(at), ..Default::default() };
    RUN.lock().insert(a.uid.clone(), run);
    save_run();
    Ok(pid)
}

pub fn account_of(pid: u32) -> Option<String> {
    RUN.lock().iter().find(|(_, r)| r.pid == pid).map(|x| x.0.clone())
}
pub fn name_of_pid(pid: u32) -> Option<String> {
    account_of(pid).map(|u| name_of(&u))
}
pub fn pids() -> HashSet<u32> {
    RUN.lock().values().map(|r| r.pid).collect()
}
pub fn logs() -> HashSet<PathBuf> {
    RUN.lock().values().filter_map(|r| r.log.clone()).collect()
}
pub fn named_logs() -> BTreeMap<String, PathBuf> {
    runs().into_iter().filter_map(|(u, r)| Some((name_of(&u), r.log?))).collect()
}
pub fn links_of(who: &[String]) -> Vec<String> {
    LIST.lock().iter().filter(|a| who.contains(&a.name)).map(|a| a.link.clone()).collect()
}

/// Why this client needs starting again, or None. Also notes its server, main menu time and last log line.
fn lost(r: &mut Run, join_s: f64) -> Option<String> {
    if !same(r) {
        return Some("closed".into());
    }
    let t = now();
    let stuck = (!r.inside && t - r.at >= join_s).then(|| "never got into the server".to_string());
    let Some(log) = r.log.clone() else {
        r.log = claim_log(r.at);
        return stuck;
    };
    let Ok((mut data, _)) = logs::read_from(&log, r.pos) else { return stuck };
    data.truncate(data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)); // half-written line: next time
    r.pos += data.len() as u64;
    if !data.is_empty() {
        r.seen = t;
    }
    let mut stuck = stuck;
    for line in String::from_utf8_lossy(&data).lines() {
        if line.contains(logs::RPC_MARKER) {
            r.rpc = true;
            if logs::aura_from_line(line).is_some() {
                r.menu = 0.0;
                r.play = true;
            } else if line.contains("In Main Menu") && r.menu == 0.0 {
                r.menu = t;
            }
            continue;
        }
        if let Some(m) = re!(r"Joining game '([0-9a-fA-F-]+)'").captures(line) {
            r.job = m[1].to_lowercase();
        }
        if line.contains(logs::GAME_OUTPUT) {
            continue;
        }
        if has(line, &logs::LOST) {
            return Some("disconnected".into());
        }
        if !r.inside && has(line, &logs::JOINED) {
            r.inside = true;
            r.in_at = t;
            stuck = None;
        }
    }
    stuck
}

/// lost() on the client of this account, its notes kept.
fn check(uid: &str) -> Option<String> {
    let mut r = RUN.lock().get(uid).cloned()?;
    if let Some(g) = r.gone.take() {
        return Some(g);
    }
    let was = (r.inside, r.log.clone());
    let why = lost(&mut r, cfg::num("multi_join_s", JOIN_S));
    let changed = was != (r.inside, r.log.clone());
    if let Some(x) = RUN.lock().get_mut(uid).filter(|x| x.at == r.at) {
        *x = r;
    }
    if changed {
        save_run();
    }
    why
}

/// Idle or stuck by the user's limits (0 = off), or None.
fn stale(r: &Run) -> Option<String> {
    let t = now();
    let n = |k: &str| cfg::num(k, 0.0);
    let (quiet, idle, menu) = (n("multi_offline_s"), n("multi_inactive_s"), n("multi_menu_min"));
    if quiet > 0.0 && t - r.at.max(r.seen) >= quiet {
        return Some(format!("log quiet for {quiet:.0} s"));
    }
    if idle > 0.0 && r.inside && !r.rpc && t - r.in_at.max(r.at) >= idle {
        return Some(format!("no game status for {idle:.0} s"));
    }
    (menu > 0.0 && r.menu > 0.0 && t - r.menu >= menu * 60.0).then(|| format!("sat in the main menu {menu} min"))
}

/// A public game (any server), not a private one.
fn public(link: &str) -> bool {
    let s = link.trim();
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    game::deeplink(&game::tidy_link(s)).map_or(false, |d| !d.contains("linkCode=") && !d.contains("share_links"))
}

/// Launch order: priority +3..-3, 'last once' ones at the end; list order breaks ties.
pub fn order(mut l: Vec<Account>) -> Vec<Account> {
    l.sort_by_key(|a| (a.last_once, -a.priority));
    l
}

pub fn set_paused(on: bool) {
    PAUSED.set(on);
    let _ = if on { std::fs::write(pause_path(), b"") } else { std::fs::remove_file(pause_path()) };
}

pub fn kill(uid: &str) {
    let run = RUN.lock().remove(uid);
    if let Some(r) = run {
        save_run();
        if same(&r) {
            win::kill(r.pid);
        }
    }
}
pub fn forget_runs() {
    RUN.lock().clear();
    save_run();
}

/// Thread body: keep every account that is on in a server, at most `multi_limit` clients.
/// Spares: one that won't start hands its place (and server) to the next.
pub fn keep(link: String, stop: super::Stop) {
    let tell = |m: &str| {
        say(m);
        super::launch::news(m);
    };
    let mut failed: HashMap<String, f64> = HashMap::new();
    let (mut over, mut rest, mut told): (HashSet<String>, HashSet<String>, HashSet<String>) = Default::default();
    let mut hand: Vec<(String, String, String)> = Vec::new(); // uid, link, server
    let mut first = true;
    hold_mutex();
    while !stop.on() {
        if PAUSED.on() {
            wait(&stop, POLL_S);
            continue;
        }
        let (limit, spares) = (cfg::int("multi_limit", 4).max(0) as usize, cfg::on("multi_spares"));
        let age = cfg::num("multi_age_h", 0.0);
        let all = list();
        let mut on = order(all.iter().filter(|a| a.on && !a.cookie.is_empty() && !a.bad && !a.cap).cloned().collect());
        if let Some(m) = crate::accounts::main_uid() {
            if let Some(a) = all.iter().find(|a| a.uid == m) {
                on.retain(|a| a.uid != m);
                if told.insert(m.clone()) {
                    tell(&format!(
                        "{} is the account your main Roblox is signed in to, so it is not started as an alt. Remove it from \
                         Legacy, or sign Roblox in to another account for your main",
                        a.name
                    ));
                }
                kill(&m);
            }
        }
        let pick = |failed: &HashMap<String, f64>, rest: &HashSet<String>| -> Vec<String> {
            let run = pids_by_uid();
            let mut pool = on.clone();
            if spares {
                pool.retain(|a| now() >= failed.get(&a.uid).copied().unwrap_or(0.0));
                pool.sort_by_key(|a| (!run.contains(&a.uid), rest.contains(&a.uid)));
            }
            let free = admin::exempt_ids(); // "no window limit" alts always start
            let (mut out, held): (Vec<String>, Vec<String>) =
                pool.into_iter().map(|a| a.uid).partition(|u| free.contains(u));
            out.extend(held.into_iter().take(limit));
            out
        };
        let mut want = pick(&failed, &rest);
        let mut servers: HashMap<String, String> = HashMap::new();
        for (uid, _) in runs() {
            let a = all.iter().find(|a| a.uid == uid);
            let name = a.map_or(uid.clone(), |a| a.name.clone());
            let own = a.map(|a| a.link.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| link.clone());
            let wanted = want.contains(&uid);
            let mut why = if wanted { check(&uid) } else { Some("not wanted".into()) };
            let Some(r) = RUN.lock().get(&uid).cloned() else { continue };
            why = why.or_else(|| stale(&r));
            if why.is_none() && age > 0.0 && now() - r.at >= age * 3600.0 {
                why = Some(format!("ran {age} h"));
            }
            if why.is_none() && !r.job.is_empty() && cfg::on("multi_one_server") && public(&own) {
                if let Some(n) = servers.get(&r.job) {
                    why = Some(format!("shared a public server with {n}"));
                }
                servers.entry(r.job.clone()).or_insert(name.clone());
            }
            if r.play {
                STREAK.lock().remove(&uid);
            }
            let Some(why) = why else { continue };
            if wanted {
                *RESTARTS.lock().entry(uid.clone()).or_default() += 1;
                tell(&format!("{name} {why}, starting it again"));
                if why.starts_with("never got into the server") || why.starts_with("no game status") {
                    strike(&uid, &name, &tell);
                }
                if spares {
                    let job = if public(&own) { r.job.clone() } else { String::new() };
                    rest.insert(uid.clone());
                    hand.push((uid.clone(), own, job));
                }
            }
            kill(&uid);
        }
        if spares && !hand.is_empty() {
            want = pick(&failed, &rest); // the restarted ones go behind the spares
        }
        let left: HashSet<String> = on.iter().filter(|a| !want.contains(&a.uid)).map(|a| a.name.clone()).collect();
        let mut new: Vec<String> = left.difference(&over).cloned().collect();
        if !new.is_empty() {
            new.sort();
            let why = if spares { "waiting as spares".into() } else { format!("not started: the window limit is {limit}") };
            tell(&format!("{} {why}", new.join(", ")));
        }
        over = left;
        for a in &on {
            let flagged = get(&a.uid).map_or(true, |x| x.cap || x.bad);
            if stop.on() || flagged || !want.contains(&a.uid) || RUN.lock().contains_key(&a.uid)
                || now() < failed.get(&a.uid).copied().unwrap_or(0.0)
            {
                continue;
            }
            if first && wait(&stop, cfg::num("multi_first_s", 0.0)) {
                break;
            }
            first = false;
            let took = hand.iter().position(|h| h.0 != a.uid).map(|i| hand.remove(i));
            tell(&format!("Starting {}{}", a.name, if took.is_some() { " in its server" } else { "" }));
            let own = if a.link.is_empty() { link.clone() } else { a.link.clone() };
            let (lk, job) = took.map_or((own, String::new()), |t| (t.1, t.2));
            match launch(a, &lk, &job) {
                Ok(_) => {
                    failed.remove(&a.uid);
                    rest.remove(&a.uid);
                    if a.last_once {
                        let _ = edit(&a.uid, |x| x.last_once = false);
                    }
                }
                Err(Fail::Refused(e)) => {
                    tell(&e);
                    let _ = edit(&a.uid, |x| x.bad = true);
                    tell(&format!("{} flagged: bad sign-in. Add the account again, then clear the flag", a.name));
                }
                Err(Fail::Other(e)) => {
                    tell(&e);
                    failed.insert(a.uid.clone(), now() + RETRY_S);
                }
            }
            gate(&a.uid, &stop);
            wait(&stop, cfg::int("multi_stagger", STAGGER_S).max(2) as f64);
        }
        hand.clear(); // unused: no spare was free
        wait(&stop, POLL_S);
    }
}

fn pids_by_uid() -> HashSet<String> {
    RUN.lock().keys().cloned().collect()
}

/// Wait for this alt's log to show it joined before the next launch.
fn gate(uid: &str, stop: &Flag) {
    if !cfg::on_or("multi_gate", true) {
        return;
    }
    let end = mono() + cfg::num("multi_gate_s", 120.0);
    while mono() < end && !stop.on() {
        match RUN.lock().get(uid) {
            Some(r) if !r.inside => {}
            _ => return,
        }
        if let Some(why) = check(uid) {
            if let Some(r) = RUN.lock().get_mut(uid) {
                r.gone = Some(why); // keep() acts on it next
            }
            return;
        }
        wait(stop, 1.0);
    }
}

/// One more start in a row that never got into the game: at the limit the account is flagged.
fn strike(uid: &str, name: &str, tell: &dyn Fn(&str)) {
    let limit = cfg::int("multi_cap_limit", 3).max(0) as u32;
    let n = {
        let mut s = STREAK.lock();
        let n = s.entry(uid.into()).or_default();
        *n += 1;
        *n
    };
    if limit > 0 && n >= limit {
        STREAK.lock().remove(uid);
        let _ = edit(uid, |a| a.cap = true);
        tell(&format!(
            "{name} flagged: did not get in {limit} times in a row, it may need a captcha. Sign in to it in a browser, then \
             clear the flag"
        ));
    }
}
