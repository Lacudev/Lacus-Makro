// Queue and rate limits ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Discord webhooks. Every post goes to all webhooks that want it at the same time: the main one and any number of
//! extra ones, each with its own queue (Discord's rate limits are waited out per webhook), its own accounts, kinds of
//! posts and biome modes.
use crate::biomes::{self, base, pretty, utc_now};
use crate::util::{civil, mono, sleep, Af64};
use crate::update::REPO;
use crate::{cfg, net};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

pub const NAME: &str = "Lacus Makro";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const GOOD: u32 = 0x57F287;
pub const BAD: u32 = 0xED4245;
pub const INFO: u32 = 0x8A8F98;
pub const GOLD: u32 = 0xFFD700;
const CLIP: [(u64, u32); 4] = [(10_000_000_000, 0xFFC94D), (1_000_000_000, 0xB38CFF), (100_000_000, 0x58B9FF), (1, GOOD)];

pub const MAX_HOOKS: usize = 25;
pub const MODES: [&str; 3] = ["off", "post", "ping"];
/// What a webhook can take: key, label.
pub const KINDS: [(&str, &str); 4] =
    [("biome", "Biomes"), ("merchant", "Merchants"), ("macro", "Macro messages"), ("players", "Players joining")];

const MAX_WAIT_S: f64 = 60.0; // longer rate-limit wait: the post is dropped
const LOGO: &[u8] = include_bytes!("../assets/logo.png");

pub fn merchant_colour(name: &str) -> u32 {
    match name {
        "Rin" => 0xFF8C00,
        "Mari" => 0xFFD700,
        "Jester" => 0x9B59B6,
        "Boss" | "Sinister P." => 0x6A0DAD,
        _ => GOLD,
    }
}
pub fn clip_colour(rarity: Option<u64>) -> u32 {
    CLIP.iter().find(|c| rarity.unwrap_or(0) >= c.0).map_or(INFO, |c| c.1)
}

pub type Field = (String, String, bool);

/// One message, before it is known which webhooks take it.
#[derive(Clone, Default)]
pub struct Post {
    pub title: String,
    pub text: String,
    pub colour: u32,
    /// Shown after the name on top: Macro, Biome, Merchant, Connection, ...
    pub area: String,
    pub fields: Vec<Field>,
    /// Mentions; for a biome it is worked out per webhook.
    pub ping: String,
    /// PNG or JPEG under the message.
    pub shot: Option<Arc<Vec<u8>>>,
    pub thumb: String,
    /// biome, merchant, macro or players.
    pub kind: &'static str,
    /// Accounts it is about; a webhook limited to other accounts skips it. Empty = every webhook.
    pub who: Vec<String>,
    /// The biome's log name, for the per-webhook modes.
    pub biome: String,
    pub rare: bool,
}

impl Post {
    pub fn new(title: impl Into<String>, text: impl Into<String>, colour: u32, area: &str) -> Post {
        Post { title: title.into(), text: text.into(), colour, area: area.into(), kind: "macro", ..Default::default() }
    }
    pub fn field(mut self, name: &str, value: impl Into<String>, inline: bool) -> Post {
        self.fields.push((name.into(), value.into(), inline));
        self
    }
    pub fn shot(mut self, png: Option<Vec<u8>>) -> Post {
        self.shot = png.map(Arc::new);
        self
    }
    pub fn ping(mut self, p: String) -> Post {
        self.ping = p;
        self
    }
    pub fn who(mut self, w: &[String]) -> Post {
        self.who = w.to_vec();
        self
    }
    /// To every webhook that takes it, and to the Discord bot. Returns at once.
    pub fn send(self) {
        crate::bot::alert(&self);
        if self.area == "Summary" && !cfg::on_or("summary_hook", true) {
            return;
        }
        for h in hooks().into_iter().filter(|h| h.wants(&self)) {
            let ping = h.ping(&self);
            self.to(&h.url, &ping, on_fail(&h.name, &self.area));
        }
    }
    fn to(&self, url: &str, ping: &str, done: Done) {
        let mut files = vec![("logo.png", Arc::new(LOGO.to_vec()))];
        if let Some(s) = &self.shot {
            files.push((shot_name(s), s.clone()));
        }
        send(url, json!({"username": NAME, "content": ping, "embeds": [self.embed()]}), files, done);
    }
    fn embed(&self) -> Value {
        let mut e = json!({
            "author": {"name": format!("{NAME} {VERSION} · {}", self.area), "icon_url": "attachment://logo.png", "url": REPO},
            "title": cut(&self.title, 256),
            "color": self.colour,
            "timestamp": timestamp(),
            "footer": {"text": format!("{NAME} {VERSION}")},
        });
        let gap = if self.text.is_empty() { "" } else { "\n\n" };
        e["description"] = format!("{}{gap}[{NAME} on GitHub]({REPO})", cut(&self.text, 3900)).into();
        if !self.fields.is_empty() {
            let row = |f: &Field| json!({"name": cut(&f.0, 256), "value": if f.1.is_empty() { "-".into() } else { cut(&f.1, 1024) }, "inline": f.2});
            e["fields"] = self.fields.iter().take(25).map(row).collect::<Vec<_>>().into();
        }
        if !self.thumb.is_empty() {
            e["thumbnail"] = json!({"url": self.thumb});
        }
        if let Some(s) = &self.shot {
            e["image"] = json!({"url": format!("attachment://{}", shot_name(s))});
        }
        e
    }
}

pub fn shot_name(b: &[u8]) -> &'static str {
    if b.starts_with(&[0xFF, 0xD8]) { "shot.jpg" } else { "shot.png" }
}

fn cut(s: &str, n: usize) -> String {
    crate::util::head(s, n)
}

fn timestamp() -> String {
    let c = civil(utc_now() as i64);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.000Z", c.0, c.1, c.2, c.3, c.4, c.5)
}

// ---------------------------------------------------------------- the webhooks
/// One webhook: the main one, or a row of the list on the Discord page.
#[derive(Clone, Default)]
pub struct Hook {
    pub name: String,
    pub url: String,
    kinds: Option<Vec<String>>,   // None = everything but players
    accounts: Vec<String>,        // empty = every account
    modes: Map<String, Value>,    // biome -> off / post / ping
    roles: Map<String, Value>,    // biome -> role id
}

impl Hook {
    fn main(url: String) -> Hook {
        Hook { name: "Main".into(), url, ..Default::default() }
    }
    fn from(v: &Value) -> Hook {
        let map = |k: &str| v[k].as_object().cloned().unwrap_or_default();
        Hook {
            name: v["name"].as_str().unwrap_or("").into(),
            url: clean_url(v["url"].as_str().unwrap_or("")),
            kinds: v.get("kinds").map(|k| cfg::names(Some(k))),
            accounts: cfg::names(v.get("accounts")),
            modes: map("modes"),
            roles: map("roles"),
        }
    }
    /// off / post / ping for this biome; unset = ping rare biomes, post the rest.
    fn mode(&self, biome: &str, rare: bool) -> &str {
        self.modes.get(biome).and_then(Value::as_str).unwrap_or(if rare { "ping" } else { "post" })
    }
    fn wants(&self, p: &Post) -> bool {
        let kind = match &self.kinds {
            Some(k) => k.iter().any(|k| k == p.kind),
            None => p.kind != "players",
        };
        kind && (self.accounts.is_empty() || p.who.is_empty() || p.who.iter().any(|w| self.accounts.contains(w)))
            && (p.kind != "biome" || self.mode(&p.biome, p.rare) != "off")
    }
    fn ping(&self, p: &Post) -> String {
        if p.kind != "biome" {
            return p.ping.clone();
        }
        match (self.mode(&p.biome, p.rare), self.roles.get(&p.biome).and_then(Value::as_str)) {
            ("ping", Some(role)) => format!("<@&{role}>"),
            ("ping", None) => "@everyone".into(),
            _ => String::new(),
        }
    }
}

/// Spaces and line breaks taken out; pasted links often pick some up.
pub fn clean_url(s: &str) -> String {
    s.split_whitespace().collect()
}

/// The main webhook and every extra one that is on, each link once.
pub fn hooks() -> Vec<Hook> {
    let c = cfg::load();
    let main = clean_url(c.get("webhook_url").and_then(Value::as_str).unwrap_or(""));
    let mut out = vec![Hook::main(main)];
    for v in c.get("webhooks").and_then(Value::as_array).into_iter().flatten() {
        if v["on"].as_bool() != Some(false) {
            out.push(Hook::from(v));
        }
    }
    let mut seen = HashSet::new();
    out.retain(|h| h.url.starts_with("https://") && seen.insert(h.url.clone()));
    out
}

pub fn any_hook() -> bool {
    !hooks().is_empty()
}

/// A webhook or the bot is there to take a screenshot.
pub fn anyone() -> bool {
    any_hook() || cfg::on("bot_on")
}

/// A row of the webhook list from the page, checked; Err says what is wrong.
pub fn check_hook(v: &Value) -> Result<Value, String> {
    let o = v.as_object().ok_or("a webhook has unknown parts")?;
    let url = clean_url(o.get("url").and_then(Value::as_str).unwrap_or(""));
    if !crate::re!(r"^https://\S{3,400}$").is_match(&url) {
        return Err("each webhook needs its https:// link".into());
    }
    let name = o.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if name.chars().count() > 40 {
        return Err("names are up to 40 characters".into());
    }
    let accounts = cfg::names(o.get("accounts"));
    if accounts.len() > 200 {
        return Err("up to 200 accounts".into());
    }
    let kinds: Vec<String> = match o.get("kinds") {
        Some(k) => cfg::names(Some(k)),
        None => KINDS[..3].iter().map(|k| k.0.to_string()).collect(),
    };
    if kinds.iter().any(|k| !KINDS.iter().any(|x| x.0 == k)) {
        return Err("a webhook takes biomes, merchants, macro messages or players".into());
    }
    let map = |k: &str| o.get(k).and_then(Value::as_object).cloned().unwrap_or_default();
    let (modes, roles) = (map("modes"), map("roles"));
    if modes.values().any(|m| !m.as_str().map_or(false, |m| MODES.contains(&m))) {
        return Err("biome modes are off, post or ping".into());
    }
    if roles.values().any(|r| !r.as_str().map_or(false, |r| crate::re!(r"^\d{5,25}$").is_match(r))) {
        return Err("a role ping needs the role id (numbers)".into());
    }
    Ok(json!({"name": name, "url": url, "on": o.get("on").and_then(Value::as_bool).unwrap_or(true),
              "kinds": kinds, "accounts": accounts, "modes": modes, "roles": roles}))
}

/// Webhooks saved by MMacro's multi-account page become rows of the list, once.
pub fn adopt_old() {
    let c = cfg::load();
    let old = c.get("multi_hooks").and_then(Value::as_array).cloned().unwrap_or_default();
    // one link each for merchants, for Sinister and for players joining
    let single = [("multi_hook_merchant", "Merchants", "merchant"), ("multi_hook_sinister", "Sinister", "merchant"),
                  ("multi_hook_players", "Players", "players")]
        .map(|(k, name, kind)| json!({"name": name, "url": c.get(k).cloned().unwrap_or("".into()), "kinds": [kind]}));
    if old.is_empty() && single.iter().all(|s| s["url"] == "") {
        return;
    }
    let mut list = c.get("webhooks").and_then(Value::as_array).cloned().unwrap_or_default();
    for h in &old {
        let mut row = h.clone();
        row["on"] = json!(h["off"].as_bool() != Some(true));
        row["kinds"] = json!(["biome"]); // all they got in MMacro
        list.extend(check_hook(&row));
    }
    list.extend(single.iter().filter_map(|s| check_hook(s).ok()));
    list.truncate(MAX_HOOKS);
    let _ = cfg::save(json!({"webhooks": list, "multi_hooks": [], "multi_hook_merchant": "", "multi_hook_sinister": "",
                             "multi_hook_players": ""}));
}

// ---------------------------------------------------------------- the queues
pub type Done = Box<dyn FnOnce(Result<(), String>) + Send>;

struct Item {
    payload: Value,
    files: Vec<(&'static str, Arc<Vec<u8>>)>,
    done: Done,
    queued: f64,
}

#[derive(Default)]
struct Gate {
    waiting: HashMap<String, VecDeque<Item>>, // present while the webhook's sender thread runs
    until: HashMap<String, f64>,              // may send again at ("" = every webhook)
}
static GATE: LazyLock<Mutex<Gate>> = LazyLock::new(Default::default);
pub static SENT: AtomicU64 = AtomicU64::new(0);
pub static FAILED: AtomicU64 = AtomicU64::new(0);
pub static LIMITED: AtomicU64 = AtomicU64::new(0);
/// How long the last post took from asked to sent, ms.
pub static LAST_MS: Af64 = Af64::new(0.0);

/// (posts waiting, seconds the longest pause still lasts)
pub fn queued() -> (usize, f64) {
    let g = GATE.lock();
    let n = g.waiting.values().map(VecDeque::len).sum();
    (n, g.until.values().map(|t| t - mono()).fold(0.0, f64::max))
}

fn on_fail(name: &str, area: &str) -> Done {
    let (name, area) = (name.to_string(), area.to_string());
    Box::new(move |r| {
        if let Err(why) = r {
            note!("webhook", "WARN hook_failed name=\"{name}\" area={area} msg=\"{why}\"");
        }
    })
}

/// Posts to one webhook go one at a time, never faster than Discord allows; other webhooks don't wait for it.
fn send(url: &str, payload: Value, files: Vec<(&'static str, Arc<Vec<u8>>)>, done: Done) {
    let item = Item { payload, files, done, queued: mono() };
    let mut g = GATE.lock();
    if let Some(q) = g.waiting.get_mut(url) {
        q.push_back(item);
        return;
    }
    g.waiting.insert(url.to_string(), VecDeque::from([item]));
    drop(g);
    let u = url.to_string();
    if std::thread::Builder::new().name("webhook".into()).spawn(move || drain(&u)).is_err() {
        for i in GATE.lock().waiting.remove(url).into_iter().flatten() {
            (i.done)(Err("no thread to spare".into()));
        }
    }
}

fn drain(url: &str) {
    loop {
        let item = {
            let mut g = GATE.lock();
            match g.waiting.get_mut(url).and_then(VecDeque::pop_front) {
                Some(i) => i,
                None => {
                    g.waiting.remove(url);
                    return;
                }
            }
        };
        let r = deliver(url, &item);
        if r.is_ok() { &SENT } else { &FAILED }.fetch_add(1, Ordering::Relaxed);
        (item.done)(r);
    }
}

/// (body, content type) of a Discord message with files; also used by the bot.
pub fn body(payload: &Value, files: &[(&'static str, Arc<Vec<u8>>)]) -> (Vec<u8>, String) {
    let text = payload.to_string();
    if files.is_empty() {
        return (text.into_bytes(), "application/json".into());
    }
    let b = net::token(16);
    let mut out = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{text}\r\n"
    )
    .into_bytes();
    for (i, (name, data)) in files.iter().enumerate() {
        let kind = if name.ends_with(".zip") { "application/zip" } else if name.ends_with(".jpg") { "image/jpeg" } else if name.ends_with(".png") { "image/png" } else { "text/plain" };
        out.extend(
            format!("--{b}\r\nContent-Disposition: form-data; name=\"files[{i}]\"; filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n")
                .into_bytes(),
        );
        out.extend(data.iter());
        out.extend(b"\r\n");
    }
    out.extend(format!("--{b}--\r\n").into_bytes());
    (out, format!("multipart/form-data; boundary={b}"))
}

/// Stop this webhook (or all on a global limit) for as long as Discord says.
fn pause(url: &str, wait: f64, every: bool) {
    if wait.is_finite() && wait > 0.0 {
        let mut g = GATE.lock();
        let t = mono() + wait.min(600.0);
        let u = g.until.entry(if every { String::new() } else { url.to_string() }).or_insert(0.0);
        *u = u.max(t);
    }
}

fn timed_out(e: &ureq::Error) -> bool {
    let mut s: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(x) = s {
        if let Some(io) = x.downcast_ref::<std::io::Error>() {
            return matches!(io.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock);
        }
        s = x.source();
    }
    false
}

fn deliver(url: &str, item: &Item) -> Result<(), String> {
    let (data, kind) = body(&item.payload, &item.files);
    let mut tries = 0;
    loop {
        let wait = {
            let g = GATE.lock();
            let at = |k: &str| g.until.get(k).copied().unwrap_or(0.0);
            at(url).max(at("")) - mono()
        };
        if wait > 0.0 {
            if mono() + wait - item.queued > MAX_WAIT_S {
                return Err("rate limited for too long".into());
            }
            sleep(wait);
        }
        match net::AGENT.post(url).set("Content-Type", &kind).send_bytes(&data) {
            Ok(r) => {
                if r.header("X-RateLimit-Remaining") == Some("0") {
                    pause(url, r.header("X-RateLimit-Reset-After").and_then(|s| s.parse().ok()).unwrap_or(0.0), false);
                }
                let ms = (mono() - item.queued) * 1000.0;
                LAST_MS.set(ms);
                crate::scope::sample("webhook", ms);
                return Ok(());
            }
            Err(ureq::Error::Status(429, r)) => {
                LIMITED.fetch_add(1, Ordering::Relaxed);
                let head = r.header("Retry-After").and_then(|s| s.parse::<f64>().ok());
                let global = r.header("X-RateLimit-Global").map_or(false, |s| s.eq_ignore_ascii_case("true"));
                let got: Value = r.into_json().unwrap_or(Value::Null);
                let wait = head.or(got["retry_after"].as_f64()).filter(|w| w.is_finite() && *w > 0.0).unwrap_or(1.0);
                pause(url, wait, global || got["global"].as_bool() == Some(true));
                continue;
            }
            Err(ureq::Error::Status(code, _)) if code < 500 || tries >= 2 => {
                return Err(match code {
                    401 | 404 => "Discord doesn't know this webhook. Copy it again from the channel's settings".into(),
                    _ => format!("HTTP {code}"),
                });
            }
            // Discord may have posted it: a resend could ping twice
            Err(e) if timed_out(&e) => return Err("timed out".into()),
            Err(e) if tries >= 2 => return Err(net::why(&e)),
            Err(_) => {}
        }
        tries += 1;
        sleep(2.0 * tries as f64);
    }
}

/// A test message to one webhook; `done` hears how it went.
pub fn test(url: &str, done: Done) {
    Post::new(format!("Test from {NAME}"), "Your webhook works", GOOD, "Macro").to(url, "", done);
}

/// A bug report to the maker's webhook. Nothing in it can ping anyone.
pub fn report(url: &str, text: &str, zip: Vec<u8>, done: Done) {
    let e = Post::new("Bug report", text, BAD, "Bug report").embed();
    let files = vec![("logo.png", Arc::new(LOGO.to_vec())), ("bug-report.zip", Arc::new(zip))];
    send(url, json!({"username": NAME, "embeds": [e], "allowed_mentions": {"parse": []}}), files, done);
}

/// A plain text line to one webhook.
pub fn text(url: &str, line: &str) {
    send(url, json!({"username": NAME, "content": format!("{line}\n[{NAME} on GitHub](<{REPO}>)")}), vec![], on_fail("report", "Report"));
}

/// How many accounts, servers, biomes and merchants the last hour had, to the report webhook or else the main one.
pub fn accounts_report() -> bool {
    let c = cfg::load();
    let url = |k: &str| clean_url(c.get(k).and_then(Value::as_str).unwrap_or(""));
    let url = Some(url("multi_hook_report")).filter(|u| !u.is_empty()).unwrap_or_else(|| url("webhook_url"));
    if !url.starts_with("https://") {
        return false;
    }
    let got = crate::scope::found(3600.0);
    let of = |k: &str| got.get(k).map_or(0, |m| m.values().sum::<u64>());
    let n = |n: u64, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let (open, servers) = (crate::accounts::followed().len() as u64, crate::scope::servers().len() as u64);
    text(&url, &format!("Accounts report: {}, in {}. Last hour: {}, {}.", n(open, "account"), n(servers, "server"),
                        n(of("biome"), "biome"), n(of("merchant"), "merchant")));
    true
}

// ---------------------------------------------------------------- the messages
/// "3h 12m", "47m" or "<1m".
pub fn span(seconds: f64) -> String {
    let m = seconds.max(0.0) as i64 / 60;
    match m {
        0 => "<1m".into(),
        1..=59 => format!("{m}m"),
        _ => format!("{}h {}m", m / 60, m % 60),
    }
}

pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

pub fn mention(id: &str) -> String {
    let id: String = id.chars().filter(char::is_ascii_digit).collect();
    if id.is_empty() { id } else { format!("<@{id}>") }
}

pub fn server_field(link: &str) -> String {
    let link = link.trim();
    if link.is_empty() {
        "No private server inserted".into()
    } else if (link.starts_with("https://") || link.starts_with("http://")) && !link.contains(' ') {
        format!("[Join]({})", cut(link, 900))
    } else {
        cut(link, 1000)
    }
}

/// Your own biome entry (colour, picture, timer) from the accounts page.
fn own_biome(b: &str) -> Value {
    cfg::load().get("multi_biomes").and_then(|m| m.get(b)).cloned().unwrap_or(Value::Null)
}

/// A biome started. `who` = the accounts in that server; `times` = run and server time.
pub fn biome(name: &str, alert: bool, server: &str, times: Option<(f64, f64)>, who: &[String], shot: Option<Vec<u8>>) {
    let b = base(name);
    let own = own_biome(&b);
    let colour = own["colour"].as_str().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok());
    let timer = own["timer"].as_u64().filter(|t| *t > 0).or(biomes::concert(name).map(u64::from));
    let mut text = format!("Found <t:{}:R>", utc_now() as i64);
    if let Some(t) = timer {
        text += &format!("\nEnds <t:{}:R>", utc_now() as i64 + t as i64);
    }
    let mut p = Post::new(format!("Biome Started - {}", pretty(name)), text, colour.unwrap_or(biomes::colour(name)), "Biome")
        .field("Private server", server_field(server), true);
    if !who.is_empty() {
        p = p.field("Accounts", who.join(", "), true).who(who);
    }
    if let Some((running, here)) = times {
        p = p.field("Running", span(running), true).field("This server", span(here), true);
    }
    p.thumb = own["thumb"].as_str().unwrap_or("").into();
    p.kind = "biome";
    p.rare = alert;
    p.ping = if alert { "@everyone".into() } else { String::new() };
    p.biome = b;
    p.shot(shot).send();
}

/// A merchant came. `who` = the accounts in that server.
pub fn merchant(name: &str, server: &str, who: &[String]) {
    let title = match name {
        "Boss" => "Sinister S. has spawned".into(),
        "Sinister P." => "Sinister P. has spawned".into(),
        _ => format!("Merchant Arrived - {name}"),
    };
    let mut p = Post::new(title, format!("Found <t:{}:R>", utc_now() as i64), merchant_colour(name), "Merchant")
        .field("Private server", server_field(server), true);
    if !who.is_empty() {
        p = p.field("Accounts", who.join(", "), true).who(who);
    }
    p.kind = "merchant";
    p.send();
}

/// With a picture of Roblox under it; skipped when nobody would get it.
pub fn shot(mut p: Post, ping: &str) {
    if !anyone() {
        return;
    }
    p.ping = mention(ping);
    p.shot = crate::game::shot_png().map(Arc::new);
    p.send();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_links_github() {
        for t in ["", "Found it", &"x".repeat(9000)] {
            let e = Post::new("Biome", t, GOOD, "Biome").embed();
            let d = e["description"].as_str().unwrap();
            assert!(d.ends_with(&format!("({REPO})")) && d.chars().count() <= 4096);
        }
    }
}
