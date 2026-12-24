//! Discord bot: run and watch the macro from Discord. Only its owners' commands are taken.
//! Setup is on the Discord page: bot token, Discord user ids with commas (blank = the bot's owner), Remote bot on.
use crate::discord::{self, Post, BAD, GOOD, INFO, NAME, VERSION};
use crate::legacy::accounts as ma;
use crate::util::{hhmm, mono, now, sleep, stamp, Af64};
use crate::webui::{self, actions, live, settings};
use crate::{accounts, app, cfg, clipper, game, img::Rgb, net, run, stats};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, LazyLock};
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

const API: &str = "https://discord.com/api/v10";
const GATEWAY: &str = "gateway.discord.gg";
const RETRY_S: f64 = 60.0;
const LIVE_S: i64 = 5; // live view: a new picture this often
const LIVE_SLOW_S: f64 = 60.0; // Discord or Roblox not answering: wait up to this long between tries
const TICK_S: f64 = 30.0; // pause end and stuck checks
const LOOK_S: f64 = 60.0; // stuck check: a picture this often while running
const SAME: f64 = 1.0; // pictures closer than this (0-255 grey levels) look the same
const SURE_S: f64 = 60.0; // a Yes button works this long
const HIDDEN: u64 = 64; // only you see the answer

const FEATURES: [(&str, &str); 16] = [
    ("fish_on", "Fishing"),
    ("auto_items", "Items"),
    ("merchant_on", "Merchants"),
    ("collect_on", "Collect"),
    ("eden_on", "Eden"),
    ("pop_on", "Auto pop"),
    ("selector_on", "Biome Selector"),
    ("craft_on", "Crafting"),
    ("craft_hp", "Heavenly"),
    ("quest_on", "Quests"),
    ("memory_on", "Memory Match"),
    ("equip_on", "Aura equip"),
    ("clip_on", "Clips"),
    ("auto_reconnect", "Reconnect"),
    ("anti_afk", "Anti-AFK"),
    ("multi_on", "Legacy alts"),
];
const PRESETS: [&str; 3] = ["Idle", "Fishing", "Eden"];
const HELP: [(&str, &str); 5] = [
    ("Run", "`/start` `/stop` `/restart`\n`/status` is it running, biome, run time\n`/pause 30` stop, start again in 30 min\n\
             `/resume` start again now"),
    ("Watch", "`/screenshot` a picture of Roblox\n`/live` a picture that updates while it runs. `seconds` sets how often\n\
               `/stats` `/biomes` what it found\n`/logs` the log"),
    ("Alerts", "`/alerts` DMs, this channel or off\n`/summary 60` a report every 60 min\n\
                `/stuck 10` ping if Roblox is frozen 10 min"),
    ("Settings", "`/features` on/off buttons\n`/setting` change any setting\n`/profile` load a profile"),
    ("More", "`/rejoin` rejoin your server\n`/alts` your accounts\n`/alt` a Legacy account on or off\n\
              `/close` close Lacus Makro\n`/pc` shut down or restart the PC"),
];

// ---------------------------------------------------------------- state
static STATE: Mutex<(&str, String)> = Mutex::new(("off", String::new())); // the Discord page shows this
/// Raised by every restart: an older bot sees it and ends.
static GEN: AtomicU64 = AtomicU64::new(0);
static LIVE: AtomicU64 = AtomicU64::new(0); // the same for the live view
static ME: Mutex<Option<Arc<Bot>>> = Mutex::new(None);
static PAUSED: Af64 = Af64::new(0.0); // start again at this time
/// One picture at a time.
static SHOOTING: Mutex<()> = Mutex::new(());

pub fn status() -> Value {
    let s = STATE.lock();
    json!({"state": s.0, "text": if s.1.is_empty() { "Off" } else { &s.1 }})
}

/// A failed call: the HTTP code (0 = no answer) and why.
struct Fail(u16, String);
type Call<T> = Result<T, Fail>;
type Say = Result<Msg, String>;

/// A message as Discord wants it.
#[derive(Default)]
struct Msg {
    embed: Value,
    rows: Vec<Value>,
    file: Option<(&'static str, Arc<Vec<u8>>)>,
    public: bool,
}

impl Msg {
    fn data(&self) -> Value {
        let files: Vec<Value> = self.file.iter().map(|f| json!({"id": 0, "filename": f.0})).collect();
        let embeds = if self.embed.is_null() { json!([]) } else { json!([self.embed]) };
        json!({"embeds": embeds, "components": self.rows, "attachments": files, "allowed_mentions": {"parse": []}})
    }
    fn rows(mut self, r: Vec<Value>) -> Msg {
        self.rows = r;
        self
    }
    fn field(mut self, name: &str, value: &str, inline: bool) -> Msg {
        let value = if value.is_empty() { "-".into() } else { cut(value, 1024) };
        if let Some(f) = self.embed["fields"].as_array_mut() {
            if f.len() < 25 {
                f.push(json!({"name": cut(name, 256), "value": value, "inline": inline}));
            }
        }
        self
    }
    fn picture(mut self, name: &'static str, data: Vec<u8>) -> Msg {
        self.embed["image"] = json!({"url": format!("attachment://{name}")});
        self.file = Some((name, Arc::new(data)));
        self
    }
}

fn cut(s: &str, n: usize) -> String {
    crate::util::head(s, n)
}
fn embed(title: &str, text: &str, colour: u32) -> Msg {
    let e = json!({"title": cut(title, 256), "description": cut(text, 4000), "color": colour, "fields": [],
                   "footer": {"text": format!("{NAME} {VERSION}")}});
    Msg { embed: e, ..Default::default() }
}
fn button(label: &str, style: u8, id: &str) -> Value {
    json!({"type": 2, "label": label, "style": style, "custom_id": id})
}
fn row(of: Vec<Value>) -> Value {
    json!({"type": 1, "components": of})
}

// ---------------------------------------------------------------- Discord's web API
struct Bot {
    token: String,
    app: String,
    owners: Vec<String>, // the first one gets the alerts in DMs
    gen: u64,
    dm: Mutex<String>,
}

fn rest(token: &str, method: &str, path: &str, payload: &Value, file: Option<&(&'static str, Arc<Vec<u8>>)>) -> Call<Value> {
    let files: Vec<_> = file.cloned().into_iter().collect();
    let (data, kind) = if payload.is_null() { (vec![], String::new()) } else { discord::body(payload, &files) };
    let mut tries = 0;
    loop {
        let mut r = net::AGENT.request(method, &format!("{API}{path}")).set("User-Agent", concat!("DiscordBot (LacusMakro, ", env!("CARGO_PKG_VERSION"), ")"));
        if !token.is_empty() {
            r = r.set("Authorization", &format!("Bot {token}"));
        }
        if !kind.is_empty() {
            r = r.set("Content-Type", &kind);
        }
        let got = if method == "GET" { r.call() } else { r.send_bytes(&data) };
        tries += 1;
        match got {
            Ok(r) => return Ok(r.into_json().unwrap_or(Value::Null)), // 204 has no body
            Err(ureq::Error::Status(429, r)) if tries < 6 => {
                let v: Value = r.into_json().unwrap_or(Value::Null);
                sleep(v["retry_after"].as_f64().unwrap_or(1.0).clamp(0.2, 60.0));
            }
            Err(ureq::Error::Status(code, r)) => {
                if code >= 500 && tries < 3 {
                    sleep(1.0);
                    continue;
                }
                let v: Value = r.into_json().unwrap_or(Value::Null);
                return Err(Fail(code, format!("HTTP {code} {}", v["message"].as_str().unwrap_or("")).trim().into()));
            }
            Err(e) => return Err(Fail(0, net::why(&e))),
        }
    }
}

impl Bot {
    fn alive(&self) -> bool {
        GEN.load(Ordering::Relaxed) == self.gen
    }
    fn call(&self, method: &str, path: &str, payload: Value) -> Call<Value> {
        rest(&self.token, method, path, &payload, None)
    }
    /// Where alerts go: the first owner's DMs or the picked channel.
    fn place(&self) -> Call<String> {
        let to = cfg::text("bot_alerts");
        if !to.is_empty() && to.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(to);
        }
        let mut dm = self.dm.lock();
        if dm.is_empty() {
            *dm = self.dm_with(&self.owners[0])?;
        }
        Ok(dm.clone())
    }
    fn dm_with(&self, user: &str) -> Call<String> {
        let c = self.call("POST", "/users/@me/channels", json!({"recipient_id": user}))?;
        Ok(c["id"].as_str().unwrap_or("").into())
    }
    fn post(&self, channel: &str, m: &Msg) -> Call<Value> {
        rest(&self.token, "POST", &format!("/channels/{channel}/messages"), &m.data(), m.file.as_ref())
    }
    fn edit(&self, at: &(String, String), m: &Msg) -> Call<Value> {
        rest(&self.token, "PATCH", &format!("/channels/{}/messages/{}", at.0, at.1), &m.data(), m.file.as_ref())
    }
    fn say(&self, m: Msg) {
        if let Err(e) = self.place().and_then(|c| self.post(&c, &m)) {
            note!("bot", "WARN alert_not_sent msg=\"{}\"", e.1);
        }
    }
}

// ---------------------------------------------------------------- alerts: webhook messages also go to Discord
/// Every biome start would be too many messages: only pinged ones. The summary if it is set to come here.
fn wanted(p: &Post) -> bool {
    match p.area.as_str() {
        "Summary" => cfg::on_or("summary_bot", true),
        _ => !p.ping.is_empty() || p.rare || !p.title.starts_with("Biome Started"),
    }
}

pub fn alert(p: &Post) {
    static OUT: LazyLock<mpsc::SyncSender<(Arc<Bot>, Msg)>> = LazyLock::new(|| {
        let (tx, rx) = mpsc::sync_channel::<(Arc<Bot>, Msg)>(50);
        std::thread::spawn(move || rx.iter().for_each(|(b, m)| b.say(m)));
        tx
    });
    if !cfg::on("bot_on") || cfg::text("bot_alerts") == "off" || !wanted(p) {
        return;
    }
    let Some(b) = ME.lock().clone() else { return };
    let mut m = embed(&p.title, &p.text, p.colour);
    m.embed["author"] = json!({"name": p.area});
    for (name, value, inline) in p.fields.iter().take(20) {
        m = m.field(name, value, *inline);
    }
    if let Some(s) = &p.shot {
        let name = discord::shot_name(s);
        m.embed["image"] = json!({"url": format!("attachment://{name}")});
        m.file = Some((name, s.clone()));
    }
    if OUT.try_send((b, m)).is_err() {
        note!("bot", "WARN alert_not_sent msg=\"too many waiting\"");
    }
}

// ---------------------------------------------------------------- connecting
/// At launch and whenever a bot setting changes.
pub fn restart() {
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    LIVE.fetch_add(1, Ordering::Relaxed);
    *ME.lock() = None;
    let say = |state, text: &str| *STATE.lock() = (state, text.into());
    if !cfg::on("bot_on") {
        return say("off", "Off");
    }
    let token = cfg::text("bot_token").trim().to_string();
    if token.is_empty() {
        return say("bad", "Paste your bot token first");
    }
    let typed = cfg::text("bot_owner");
    let ids: Vec<String> = if typed.trim().is_empty() { vec![] } else { typed.split(',').map(|p| p.trim().into()).collect() };
    // never fall back to the bot's owner on a typo
    if ids.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return say("bad", "Discord user ids are numbers only, with commas between them");
    }
    say("wait", "Connecting");
    std::thread::spawn(move || serve(gen, token, ids));
}

fn tell(gen: u64, state: &'static str, text: &str) {
    if GEN.load(Ordering::Relaxed) == gen {
        *STATE.lock() = (state, text.into());
    }
}

/// Tries again every minute while Discord can't be reached (no internet yet, Discord down).
fn serve(gen: u64, token: String, owners: Vec<String>) {
    const REFUSED: &str = "Discord refused the token. Copy it again from the Developer Portal";
    let current = || GEN.load(Ordering::Relaxed) == gen;
    let offline = |why: &str| {
        tell(gen, "bad", &format!("Could not reach Discord ({why}), trying again in a minute"));
        note!("bot", "WARN bot_offline msg=\"{why}\"");
        let end = mono() + RETRY_S;
        while current() && mono() < end {
            sleep(0.5);
        }
    };
    let bot = loop {
        if !current() {
            return;
        }
        match hello(gen, &token, &owners) {
            Ok(b) => break Arc::new(b),
            Err(Fail(401, _)) => return tell(gen, "bad", REFUSED),
            Err(e) => offline(&e.1),
        }
    };
    if !current() {
        return;
    }
    *ME.lock() = Some(bot.clone());
    let b = bot.clone();
    std::thread::spawn(move || tick(&b));
    while current() {
        match gateway(&bot) {
            Ok(()) => sleep(2.0), // Discord asked for a new connection
            Err(Fail(4004, _)) => return tell(gen, "bad", REFUSED),
            Err(e) => offline(&e.1),
        }
    }
}

/// Who the bot is and who owns it; puts the commands up.
fn hello(gen: u64, token: &str, owners: &[String]) -> Call<Bot> {
    let me = rest(token, "GET", "/applications/@me", &Value::Null, None)?;
    let id = |v: &Value| v.as_str().unwrap_or("").to_string();
    let mut owners = owners.to_vec();
    if owners.is_empty() {
        let team = id(&me["team"]["owner_user_id"]);
        owners.push(if team.is_empty() { id(&me["owner"]["id"]) } else { team });
    }
    let bot = Bot { token: token.into(), app: id(&me["id"]), owners, gen, dm: Mutex::new(String::new()) };
    if let Err(e) = bot.call("PUT", &format!("/applications/{}/commands", bot.app), commands()) {
        note!("bot", "WARN commands_not_set msg=\"{}\"", e.1);
    }
    Ok(bot)
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

fn connect() -> Result<Socket, String> {
    let e = |e: std::io::Error| e.kind().to_string();
    let mut last = "the server was not found (no internet?)".to_string();
    for a in (GATEWAY, 443).to_socket_addrs().map_err(e)? {
        match TcpStream::connect_timeout(&a, Duration::from_secs(10)) {
            Ok(s) => {
                s.set_read_timeout(Some(Duration::from_secs(15))).map_err(e)?;
                s.set_write_timeout(Some(Duration::from_secs(15))).map_err(e)?;
                let url = format!("wss://{GATEWAY}/?v=10&encoding=json");
                let (ws, _) = tungstenite::client_tls(url, s).map_err(|_| "the connection was refused".to_string())?;
                let raw = match ws.get_ref() {
                    MaybeTlsStream::NativeTls(t) => t.get_ref(),
                    MaybeTlsStream::Plain(t) => t,
                    _ => return Err("no secure connection".into()),
                };
                raw.set_read_timeout(Some(Duration::from_millis(1000))).map_err(e)?; // so heartbeats go out on time
                return Ok(ws);
            }
            Err(x) => last = e(x),
        }
    }
    Err(last)
}

/// One connection, until it ends. Ok = connect again right away.
fn gateway(bot: &Arc<Bot>) -> Call<()> {
    let gone = |e: tungstenite::Error| {
        let why = match &e {
            tungstenite::Error::Io(e) => e.kind().to_string(),
            _ => "the connection broke".into(),
        };
        Fail(0, why)
    };
    let mut ws = connect().map_err(|e| Fail(0, e))?;
    let (mut every, mut due, mut acked, mut seq) = (f64::INFINITY, f64::INFINITY, true, Value::Null);
    let (began, mut ready) = (mono(), false);
    loop {
        if !bot.alive() {
            let _ = ws.close(None);
            let _ = ws.flush();
            return Ok(());
        }
        if mono() >= due {
            if !acked {
                return Ok(()); // a dead line
            }
            acked = false;
            due = mono() + every;
            ws.send(Message::Text(json!({"op": 1, "d": seq}).to_string())).map_err(gone)?;
        }
        if !ready && mono() - began > 60.0 {
            return Err(Fail(0, "no answer".into()));
        }
        let text = match ws.read() {
            Ok(Message::Text(t)) => t,
            Ok(Message::Close(f)) => {
                let code = f.map_or(1000, |f| u16::from(f.code));
                return if code == 4004 || code >= 4010 { Err(Fail(code, format!("closed with {code}"))) } else { Ok(()) };
            }
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(_) if ready => return Ok(()), // it worked until now: once more before saying anything
            Err(e) => return Err(gone(e)),
        };
        let Ok(mut m) = serde_json::from_str::<Value>(&text) else { continue };
        match m["op"].as_i64() {
            Some(10) => {
                every = (m["d"]["heartbeat_interval"].as_f64().unwrap_or(41250.0) / 1000.0).max(5.0);
                due = mono() + every * crate::util::rand01();
                let props = json!({"os": "windows", "browser": "LacusMakro", "device": "LacusMakro"});
                let login = json!({"op": 2, "d": {"token": bot.token, "intents": 0, "properties": props}});
                ws.send(Message::Text(login.to_string())).map_err(gone)?;
            }
            Some(11) => acked = true,
            Some(1) => due = mono(),
            Some(7) => return Ok(()),
            Some(9) => {
                sleep(5.0);
                return Ok(());
            }
            Some(0) => {
                seq = m["s"].take();
                match m["t"].as_str() {
                    Some("READY") => {
                        ready = true;
                        let user = m["d"]["user"]["username"].as_str().unwrap_or("?").to_string();
                        tell(bot.gen, "ok", &format!("Online as {user}"));
                        note!("bot", "bot_online user=\"{user}\"");
                    }
                    Some("INTERACTION_CREATE") => {
                        let (b, d) = (bot.clone(), m["d"].take());
                        std::thread::spawn(move || Asked { bot: b, d, later: Mutex::new(false) }.handle());
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- pictures
fn see() -> Result<Rgb, String> {
    let _one = SHOOTING.lock();
    let r = game::roblox_window().map(|_| game::grab_window()).filter(|r| !r.is_empty());
    r.ok_or("Could not see Roblox. Is it open?".into())
}

/// A JPEG at most 1280 wide: quick to send every few seconds.
fn small(i: &Rgb) -> Option<Vec<u8>> {
    let k = 1280.0 / i.w.max(i.h) as f64;
    if k >= 1.0 {
        return clipper::encode(i);
    }
    clipper::encode(&i.area((i.w as f64 * k) as usize, (i.h as f64 * k) as usize))
}

fn screenshot() -> Say {
    let png = see()?.png().ok_or("Could not see Roblox. Is it open?")?;
    Ok(embed("Screenshot", "", INFO).picture("shot.png", png))
}

/// Pause end and the stuck check.
fn tick(bot: &Arc<Bot>) {
    let (mut look, mut old, mut still, mut told) = (0.0, None::<Vec<f32>>, mono(), false);
    let mut next = mono() + TICK_S;
    while bot.alive() {
        sleep(0.5);
        if mono() < next {
            continue;
        }
        next = mono() + TICK_S;
        let running = app::RUNNING.on();
        if PAUSED.get() > 0.0 && now() >= PAUSED.get() {
            PAUSED.set(0.0);
            if !running {
                bot.say(match start_run() {
                    Ok(_) => embed("Pause over: starting", "", GOOD),
                    Err(e) => embed("Pause over: starting failed", &e, BAD),
                });
            }
        }
        let t = mono();
        if !(running && cfg::on("bot_stuck")) {
            (old, still, told) = (None, t, false);
        } else if t >= look {
            look = t + LOOK_S;
            let Ok(i) = see() else { continue };
            let thumb = i.area(64, 36).gray().data;
            let same = old.as_ref().map_or(false, |o| {
                o.len() == thumb.len() && o.iter().zip(&thumb).map(|(a, b)| (a - b).abs() as f64).sum::<f64>() / thumb.len() as f64 <= SAME
            });
            if !same {
                (still, told) = (t, false);
            }
            old = Some(thumb);
            if !told && t - still >= cfg::num("bot_stuck_min", 10.0) * 60.0 {
                told = true;
                let text = format!("Roblox has not changed for {}. Rejoin?", discord::span(t - still));
                let m = embed("Looks stuck", &text, BAD).rows(panel());
                bot.say(match i.png() {
                    Some(p) => m.picture("shot.png", p),
                    None => m,
                });
            }
        }
    }
}

// ---------------------------------------------------------------- the live view
/// One message, edited with a new picture every few seconds. Pinned while it runs, where the bot may pin.
fn watch(bot: &Bot, at: (String, String), minutes: Option<i64>, every: i64) {
    let me = LIVE.fetch_add(1, Ordering::Relaxed) + 1;
    let on = || LIVE.load(Ordering::Relaxed) == me && bot.alive();
    let pin = format!("/channels/{}/messages/pins/{}", at.0, at.1);
    let _ = bot.call("PUT", &pin, Value::Null);
    let until = minutes.map_or(f64::INFINITY, |m| mono() + m as f64 * 60.0);
    let (mut wait, mut idle) = (every as f64, false);
    let mut deleted = false;
    while on() && mono() < until {
        let t0 = mono();
        if minutes.is_none() && !app::RUNNING.on() {
            if !idle {
                idle = bot.edit(&at, &embed("Live view paused", "The macro is off. Pictures come back when it starts", INFO).rows(live_stop())).is_ok();
            }
        } else {
            idle = false;
            let left = if minutes.is_none() { "while the macro runs".into() } else { format!("until {}", hhmm(now() + until - t0)) };
            let sent = match see().ok().and_then(|i| small(&i)) {
                Some(jpg) => {
                    let text = format!("A new picture every {every} s, {left}. Last one <t:{}:T>", now() as i64);
                    bot.edit(&at, &embed("Live view", &text, INFO).picture("live.jpg", jpg).rows(live_stop())).map(|_| ())
                }
                None => Err(Fail(0, String::new())),
            };
            match sent {
                Ok(()) => wait = every as f64,
                Err(Fail(404, _)) => {
                    deleted = true;
                    break;
                }
                Err(_) => wait = (wait.max(LIVE_S as f64) * 2.0).min(LIVE_SLOW_S),
            }
        }
        while on() && mono() < (t0 + wait).min(until) {
            sleep(0.25);
        }
    }
    if !deleted {
        if LIVE.load(Ordering::Relaxed) == me {
            let _ = bot.edit(&at, &embed("Live view ended", "/live to watch again", INFO));
        }
        let _ = bot.call("DELETE", &pin, Value::Null);
    }
}
fn live_stop() -> Vec<Value> {
    vec![row(vec![button("Stop live view", 4, "lm:live:stop")])]
}

// ---------------------------------------------------------------- what commands and buttons do
/// An action of the page, one at a time with the page's own.
fn act(name: &str, args: Value) -> Result<Value, String> {
    let _g = webui::BUSY.lock();
    actions::run(name, &args)
}
fn put(key: &str, v: Value) -> Result<Value, String> {
    let _g = webui::BUSY.lock();
    settings::put(key, v)
}

fn start_run() -> Say {
    let got = act("start", json!({}))?;
    PAUSED.set(0.0); // started by hand: the pause is over
    if got["running"] != true {
        let why = app::GAVE_UP.lock().clone();
        return Err(if why.is_empty() { "It did not start, look at the PC".into() } else { why });
    }
    Ok(embed("Starting", "", GOOD))
}
fn stop_run() -> Say {
    act("stop", json!({}))?;
    Ok(embed("Stopping", "", BAD))
}

fn rejoin_run() -> Say {
    if !cfg::on("auto_reconnect") {
        return Err("Turn on Auto reconnect first: /setting auto_reconnect on".into());
    }
    if !app::RUNNING.on() {
        return Err("The macro is not running".into());
    }
    if game::deeplink(&game::tidy_link(&cfg::text("private_server"))).is_none() {
        return Err("Add your private server link first: /setting private_server".into());
    }
    run::want_rejoin("rejoin asked from Discord");
    Ok(embed("Rejoining", "", GOOD))
}

fn load_profile(name: &str) -> Say {
    let mine = actions::profile_list().iter().any(|n| n == name);
    let what = if !mine && PRESETS.contains(&name) { "profiles.preset" } else { "profiles.load" };
    let got = act(what, json!({"name": name}))?;
    let skipped = cfg::names(got.get("skipped")).join(", ");
    let text = if skipped.is_empty() { String::new() } else { format!("Skipped: {skipped}") };
    Ok(embed(&format!("Loaded {name}"), &text, GOOD))
}
fn profiles() -> Vec<String> {
    let mut l = actions::profile_list();
    l.extend(PRESETS.iter().filter(|p| !l.iter().any(|n| n == *p)).map(|p| p.to_string()).collect::<Vec<_>>());
    l
}

fn status_msg() -> Msg {
    let l = live::of(Some(""));
    let s = |k: &str| l[k].as_str().unwrap_or("").to_string();
    let span = |k: &str| discord::span(l[k].as_f64().unwrap_or(0.0));
    let mut m = if l["running"] == true {
        embed("Running", &s("phase"), GOOD).field("Run time", &span("run_s"), true)
    } else {
        let mut why = app::GAVE_UP.lock().clone();
        if why.is_empty() {
            why = app::STOP_WHY.lock().clone();
        }
        embed("Stopped", &if why.is_empty() { why } else { format!("Last stop: {why}") }, BAD)
    };
    if PAUSED.get() > 0.0 {
        m = m.field("Paused until", &hhmm(PAUSED.get()), true);
    }
    if !s("biome").is_empty() {
        m = m.field("Biome", &format!("{} ({})", s("biome"), span("biome_since")), true);
    }
    if let Some(n) = l["alts_running"].as_i64() {
        m = m.field("Other accounts open", &n.to_string(), true);
    }
    let recent: Vec<String> = l["recent"].as_array().into_iter().flatten().take(5).map(seen).collect();
    if !recent.is_empty() {
        m = m.field("Recent biomes", &recent.join(", "), false);
    }
    m.public = true;
    m.rows(panel())
}
fn seen(r: &Value) -> String {
    format!("{} {}", r["name"].as_str().unwrap_or(""), r["at"].as_str().unwrap_or(""))
}

/// Under /status; keeps working after a restart.
fn panel() -> Vec<Value> {
    vec![
        row(vec![
            button("Start", 3, "lm:start"),
            button("Stop", 4, "lm:stop"),
            button("Screenshot", 2, "lm:shot"),
            button("Refresh", 2, "lm:refresh"),
            button("Rejoin", 1, "lm:rejoin"),
        ]),
        row(vec![button("Profile", 2, "lm:profile")]),
    ]
}
fn switches() -> Vec<Value> {
    let all: Vec<Value> = FEATURES
        .iter()
        .map(|(k, label)| button(label, if settings::value(k) == true { 3 } else { 2 }, &format!("lm:f:{k}")))
        .collect();
    all.chunks(5).map(|c| row(c.to_vec())).collect()
}
fn sure(title: &str, what: &str) -> Msg {
    let id = format!("lm:do:{what}:{}", now() as i64);
    embed(title, "", INFO).rows(vec![row(vec![button("Yes, do it", 4, &id), button("Cancel", 2, "lm:no")])])
}

fn pc(what: &str) -> Say {
    use std::os::windows::process::CommandExt;
    let (args, title): (&[&str], _) = match what {
        "shutdown" => (&["/s", "/t", "60"], "Shutting down in 60 s"),
        "restart" => (&["/r", "/t", "60"], "Restarting in 60 s"),
        "cancel" => (&["/a"], "Cancelled"),
        _ => return Err("shutdown, restart or cancel".into()),
    };
    note!("bot", "pc what={what}");
    std::process::Command::new("shutdown").args(args).creation_flags(0x0800_0000).status().map_err(|e| e.to_string())?;
    Ok(embed(title, if what == "cancel" { "" } else { "/pc cancel stops it" }, BAD))
}

fn changeable() -> impl Iterator<Item = &'static str> {
    settings::SETTINGS.iter().map(|s| s.key).filter(|k| !settings::SECRET.contains(k) && !k.starts_with("bot_"))
}

/// "on", "3", "Glitched" or JSON for lists, as the setting's kind wants.
fn value_of(key: &str, text: &str) -> Result<Value, String> {
    use settings::Kind::*;
    let t = text.trim();
    let number = || format!("{key} needs a number");
    Ok(match settings::spec(key).ok_or(format!("No setting called {key}"))?.kind {
        Bool => match t.to_lowercase().as_str() {
            "on" | "true" | "yes" => true.into(),
            "off" | "false" | "no" => false.into(),
            _ => return Err(format!("{key} is on or off")),
        },
        Int(..) => t.parse::<i64>().map_err(|_| number())?.into(),
        Float(..) => t.parse::<f64>().map_err(|_| number())?.into(),
        Multi(..) => serde_json::from_str(t)
            .unwrap_or_else(|_| t.split(',').map(str::trim).filter(|n| !n.is_empty()).collect::<Vec<_>>().into()),
        List(..) | Json(..) => serde_json::from_str(t).unwrap_or(t.into()),
        Text(..) | Choice(..) => t.into(),
    })
}
fn shown(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "on" } else { "off" }.into(),
        Value::String(s) if s.is_empty() => "(empty)".into(),
        Value::String(s) => cut(s, 900),
        v => cut(&v.to_string(), 900),
    }
}

fn stats_msg(view: &str) -> Msg {
    let d = live::stats_of(view, None);
    let label = d["label"].as_str().unwrap_or(view);
    if d["empty"] == true {
        return embed(&format!("No stats for {label} yet"), "", INFO);
    }
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    let mut m = embed(&format!("Stats: {label}"), "", INFO);
    for t in d["tiles"].as_array().into_iter().flatten() {
        m = m.field(&text(&t[0]), &text(&t[1]), true);
    }
    for s in d["sections"].as_array().into_iter().flatten() {
        let rows = s[1].as_array().into_iter().flatten().filter(|r| !["", "0"].contains(&text(&r[1]).as_str()));
        let lines: Vec<String> = rows.map(|r| format!("{}: {}", text(&r[0]), text(&r[1]))).collect();
        if !lines.is_empty() {
            m = m.field(&text(&s[0]), &lines.join("\n"), lines.len() < 6);
        }
    }
    m
}

fn biomes_msg() -> Msg {
    let l = live::of(Some("biomes"));
    let c = &l["biome_counts"];
    let rows = c["seen"].as_array().into_iter().flatten().take(20);
    let rows: Vec<String> = rows.map(|b| format!("{}: {}", b["name"].as_str().unwrap_or(""), b["n"])).collect();
    let last: Vec<String> = l["recent"].as_array().into_iter().flatten().map(seen).collect();
    let or = |l: Vec<String>| if l.is_empty() { "None yet".to_string() } else { l.join("\n") };
    embed(&format!("Biomes ({} seen)", c["total"]), "", INFO).field("Count", &or(rows), true).field("Latest", &or(last), true)
}

fn logs_msg(lines: usize, whole: bool) -> Say {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(crate::log::APP_DIR.join("logs.txt"))?;
        let size = f.metadata()?.len();
        f.seek(SeekFrom::Start(size.saturating_sub(if whole { 8 << 20 } else { 256 << 10 })))?; // Discord takes 10 MB
        let mut b = vec![];
        f.read_to_end(&mut b)?;
        Ok(b)
    };
    let data = read().map_err(|_| "No logs.txt yet")?;
    if whole {
        return Ok(Msg { file: Some(("logs.txt", Arc::new(data))), ..Default::default() });
    }
    let text = String::from_utf8_lossy(&data);
    let all: Vec<&str> = text.lines().collect();
    let tail = all[all.len().saturating_sub(lines)..].join("\n");
    if tail.chars().count() < 3900 {
        return Ok(embed(&format!("Last {lines} lines of logs.txt"), &format!("```\n{}\n```", tail.replace("```", "'''")), INFO));
    }
    Ok(Msg { file: Some(("logs_tail.txt", Arc::new(tail.into_bytes()))), ..Default::default() })
}

fn alts_msg() -> Msg {
    let mut lines = vec![];
    let line = |mark: &str, a: &Value, up: bool| {
        let mut s = format!("{mark} {}", a["name"].as_str().unwrap_or("?"));
        if up {
            s += &format!(" · {}", discord::span(a["up"].as_f64().unwrap_or(0.0)));
        }
        if let Some(b) = a["biome"].as_str().filter(|b| !b.is_empty()) {
            s += &format!(" · {b}");
        }
        s
    };
    for a in accounts::live().as_array().into_iter().flatten() {
        lines.push(line(if a["main"] == true { "⭐" } else { "🟢" }, a, true));
    }
    let l = live::of(Some("legacy"));
    for a in l["alts"].as_array().into_iter().flatten().filter(|a| a["running"] != true) {
        lines.push(line(if a["on"] == true { "⚪" } else { "⛔" }, a, false));
    }
    let text = if lines.is_empty() { "No Roblox window open".into() } else { lines.join("\n") };
    embed(&format!("Accounts ({})", lines.len()), &text, INFO)
}

/// Minutes for a repeating message, 0 = off.
fn every(on: &str, key: &str, lo: i64, minutes: i64, said: impl Fn(i64) -> String) -> Say {
    if minutes == 0 {
        put(on, false.into())?;
        return Ok(embed("Off", "", BAD));
    }
    let m = minutes.max(lo);
    put(key, m.into())?;
    put(on, true.into())?;
    Ok(embed(&said(m), "", GOOD))
}

// ---------------------------------------------------------------- one command, press or half-typed option
struct Asked {
    bot: Arc<Bot>,
    d: Value,
    later: Mutex<bool>, // answered with "thinking": the answer is an edit
}

impl Asked {
    fn back(&self, kind: u8, data: Value, file: Option<&(&'static str, Arc<Vec<u8>>)>) -> Call<Value> {
        let s = |k: &str| self.d[k].as_str().unwrap_or("").to_string();
        rest("", "POST", &format!("/interactions/{}/{}/callback", s("id"), s("token")), &json!({"type": kind, "data": data}), file)
    }
    /// Only you see the answer, everywhere but your DM with the bot (servers, group chats, other people's DMs).
    fn quiet(&self) -> bool {
        self.d["context"] != 1
    }
    /// Discord waits 3 seconds for an answer: say one is coming.
    fn thinking(&self) {
        if !std::mem::replace(&mut *self.later.lock(), true) {
            let flags = if self.quiet() { HIDDEN } else { 0 };
            let _ = self.back(5, json!({"flags": flags}), None);
        }
    }
    fn answer(&self, m: Msg) -> Call<()> {
        let mut data = m.data();
        if *self.later.lock() {
            let path = format!("/webhooks/{}/{}/messages/@original", self.bot.app, self.d["token"].as_str().unwrap_or(""));
            return rest("", "PATCH", &path, &data, m.file.as_ref()).map(|_| ());
        }
        data["flags"] = json!(if self.quiet() && !m.public { HIDDEN } else { 0 });
        self.back(4, data, m.file.as_ref()).map(|_| ())
    }
    /// Changes the message the pressed button is under.
    fn change(&self, m: Msg) -> Call<()> {
        self.back(7, m.data(), m.file.as_ref()).map(|_| ())
    }
    fn opt(&self, name: &str) -> &Value {
        let l = self.d["data"]["options"].as_array();
        l.into_iter().flatten().find(|o| o["name"] == name).map_or(&Value::Null, |o| &o["value"])
    }
    fn word(&self, name: &str) -> &str {
        self.opt(name).as_str().unwrap_or("")
    }

    fn handle(self) {
        let user = if self.d["member"].is_object() { &self.d["member"]["user"] } else { &self.d["user"] };
        let mine = user["id"].as_str().map_or(false, |u| self.bot.owners.iter().any(|o| o == u));
        if self.d["type"] == 4 {
            let c = if mine { self.choices() } else { vec![] };
            let _ = self.back(8, json!({"choices": c}), None);
            return;
        }
        let got = if !mine {
            Err("This Lacus Makro only takes commands from its owners".into())
        } else if self.d["type"] == 2 {
            self.command().map(Some)
        } else {
            self.press()
        };
        let sent = match got {
            Ok(Some(m)) => self.answer(m),
            Ok(None) => Ok(()),
            Err(e) => self.answer(embed(&discord::capital(&e), "", BAD)),
        };
        if let Err(e) = sent {
            note!("bot", "WARN answer_not_sent msg=\"{}\"", e.1);
        }
    }

    fn choices(&self) -> Vec<Value> {
        let typed = self.d["data"]["options"].as_array().into_iter().flatten().find(|o| o["focused"] == true);
        let typed = typed.and_then(|o| o["value"].as_str()).unwrap_or("").to_lowercase();
        let all: Vec<(String, String)> = match self.d["data"]["name"].as_str() {
            Some("setting") => changeable().map(|k| (k.into(), k.into())).collect(),
            Some("profile") => profiles().into_iter().map(|p| (p.clone(), p)).collect(),
            Some("alt") => ma::list().into_iter().map(|a| (if a.name.is_empty() { a.uid.clone() } else { a.name }, a.uid)).collect(),
            _ => vec![],
        };
        let fits = all.into_iter().filter(|c| c.0.to_lowercase().contains(&typed)).take(25);
        fits.map(|(n, v)| json!({"name": cut(&n, 100), "value": cut(&v, 100)})).collect()
    }

    fn command(&self) -> Say {
        let name = self.d["data"]["name"].as_str().unwrap_or("");
        let whole = |k: &str, or: i64| self.opt(k).as_i64().unwrap_or(or);
        note!("bot", "command name={name}");
        match name {
            "status" => Ok(status_msg()),
            "start" => start_run(),
            "stop" => stop_run(),
            "restart" => {
                self.thinking();
                stop_run()?;
                let end = mono() + 90.0;
                while app::RUNNING.on() {
                    if mono() > end {
                        return Err("It is still stopping after 90 seconds".into());
                    }
                    sleep(0.5);
                }
                start_run()
            }
            "rejoin" => rejoin_run(),
            "screenshot" => {
                self.thinking();
                screenshot()
            }
            "stats" => {
                let v = self.word("view");
                Ok(stats_msg(stats::VIEWS.iter().find(|x| **x == v).unwrap_or(&stats::VIEWS[0])))
            }
            "biomes" => Ok(biomes_msg()),
            "logs" => {
                self.thinking();
                logs_msg(whole("lines", 25).clamp(1, 200) as usize, self.opt("whole_file") == true)
            }
            "setting" => {
                let key = self.word("key");
                if !changeable().any(|k| k == key) {
                    return Err(format!("No setting called {key}"));
                }
                match self.opt("value").as_str() {
                    None => Ok(embed(key, &shown(&settings::value(key)), INFO)),
                    Some(t) => Ok(embed(&format!("{key} set"), &shown(&put(key, value_of(key, t)?)?), GOOD)),
                }
            }
            "features" => Ok(embed("Features", "Green is on. Press one to switch it.", INFO).rows(switches())),
            "profile" => {
                self.thinking();
                load_profile(self.word("name"))
            }
            "alts" => Ok(alts_msg()),
            "alt" => {
                let (who, on) = (self.word("name"), self.opt("on") == true);
                let id = ma::list().into_iter().find(|a| a.name.eq_ignore_ascii_case(who) || a.uid == who).map(|a| a.uid);
                act("alt_on", json!({"user_id": id.ok_or("No Legacy account called that")?, "on": on}))?;
                Ok(embed(if on { "Alt on" } else { "Alt off" }, "", if on { GOOD } else { BAD }))
            }
            "alerts" => {
                let (dest, title) = match self.word("where") {
                    "here" => (self.d["channel_id"].as_str().unwrap_or("dm"), "Alerts come to this channel"),
                    "off" => ("off", "No alerts"),
                    _ => ("dm", "Alerts come to your DMs"),
                };
                cfg::set("bot_alerts", dest.into()).map_err(|e| e.to_string())?;
                let text = "Same as the webhook: start and stop, rare biomes, merchants, Eden, clips, reconnects and problems.";
                Ok(embed(title, text, GOOD))
            }
            "close" => Ok(sure("Close Lacus Makro?", "close")),
            "pc" => match self.word("action") {
                "cancel" => pc("cancel"),
                a @ ("shutdown" | "restart") => Ok(sure(&format!("{} the PC?", discord::capital(a)), a)),
                _ => Err("shutdown, restart or cancel".into()),
            },
            "live" => self.live(),
            "pause" => {
                let m = whole("minutes", 30).clamp(1, 1440);
                act("stop", json!({}))?;
                PAUSED.set(now() + m as f64 * 60.0);
                Ok(embed(&format!("Paused until {}", hhmm(PAUSED.get())), "/resume starts it sooner", BAD))
            }
            "resume" => {
                PAUSED.set(0.0);
                start_run()
            }
            "summary" => every("summary_on", "summary_min", 5, whole("minutes", 0), |m| format!("A summary every {m} minutes while running")),
            "stuck" => every("bot_stuck", "bot_stuck_min", 3, whole("minutes", 0), |m| format!("Stuck alert after {m} minutes without a change")),
            "help" => {
                let m = embed("Lacus Makro commands", "Type / and pick one. Numbers are minutes", INFO);
                Ok(HELP.iter().fold(m, |m, h| m.field(h.0, h.1, false)))
            }
            _ => Err("No such command".into()),
        }
    }

    fn live(&self) -> Say {
        self.thinking();
        let b = &self.bot;
        let first = embed("Live view", "Starting", INFO).rows(live_stop());
        let here = self.d["channel_id"].as_str().unwrap_or("").to_string();
        // the bot can't post here: your DMs
        let sent = b.post(&here, &first).map(|m| (here, m)).or_else(|_| {
            let dm = b.dm_with(&b.owners[0])?;
            b.post(&dm, &first).map(|m| (dm, m))
        });
        let (channel, m) = sent.map_err(|e| format!("Discord did not take the message ({})", e.1))?;
        let at = (channel, m["id"].as_str().unwrap_or("").to_string());
        let minutes = self.opt("minutes").as_i64().map(|m| m.clamp(1, 720));
        let every = self.opt("seconds").as_i64().unwrap_or(LIVE_S).clamp(1, 60);
        let bot = b.clone();
        std::thread::spawn(move || watch(&bot, at, minutes, every));
        let how = minutes.map_or("While the macro runs, paused while it is off".into(), |m| format!("For {m} minutes"));
        Ok(embed("Live view on", &format!("{how}. Press Stop live view under it to end it."), GOOD))
    }

    /// A button or menu. None = the message under it was changed instead.
    fn press(&self) -> Result<Option<Msg>, String> {
        let id = self.d["data"]["custom_id"].as_str().unwrap_or("");
        let change = |m: Msg| {
            self.change(m).map_err(|e| e.1)?;
            Ok(None)
        };
        match id {
            "lm:start" => start_run().map(Some),
            "lm:stop" => stop_run().map(Some),
            "lm:shot" => {
                self.thinking();
                screenshot().map(Some)
            }
            "lm:refresh" => change(status_msg()),
            "lm:rejoin" => rejoin_run().map(Some),
            "lm:profile" => {
                let l: Vec<Value> = profiles().iter().take(25).map(|p| json!({"label": p, "value": p})).collect();
                let pick = json!({"type": 3, "custom_id": "lm:pick", "placeholder": "Profile", "options": l});
                Ok(Some(embed("Load which profile?", "", INFO).rows(vec![row(vec![pick])])))
            }
            "lm:pick" => {
                self.thinking();
                load_profile(self.d["data"]["values"][0].as_str().unwrap_or("")).map(Some)
            }
            "lm:live:stop" => {
                LIVE.fetch_add(1, Ordering::Relaxed);
                change(embed("Live view stopped", "/live to watch again", INFO))
            }
            "lm:no" => change(embed("Cancelled", "", INFO)),
            _ => {
                if let Some(key) = id.strip_prefix("lm:f:").filter(|k| FEATURES.iter().any(|f| f.0 == *k)) {
                    put(key, (settings::value(key) != true).into())?;
                    return change(embed("Features", "Green is on. Press one to switch it.", INFO).rows(switches()));
                }
                let Some((what, at)) = id.strip_prefix("lm:do:").and_then(|r| r.split_once(':')) else {
                    return Err("That button is from an older version".into());
                };
                if now() - at.parse::<f64>().unwrap_or(0.0) > SURE_S {
                    return change(embed("Too late, ask again", "", INFO));
                }
                if what != "close" {
                    return change(pc(what)?);
                }
                change(embed("Closing Lacus Makro", "Stopping first if it was running. Ask again once stopped to quit.", BAD))?;
                note!("bot", "close at={}", stamp(now()));
                act("close", json!({}))?;
                Ok(None)
            }
        }
    }
}

// ---------------------------------------------------------------- the list of commands
fn commands() -> Value {
    let cmd = |name: &str, about: &str, options: Value| {
        // in servers, DMs with the bot and other DMs; added to a server or to your own account
        json!({"name": name, "description": about, "type": 1, "options": options, "contexts": [0, 1, 2], "integration_types": [0, 1]})
    };
    let text = |name: &str, about: &str, need: bool, typed: bool| {
        json!({"type": 3, "name": name, "description": about, "required": need, "autocomplete": typed})
    };
    let one_of = |name: &str, about: &str, need: bool, of: &[&str]| {
        let c: Vec<Value> = of.iter().map(|x| json!({"name": x, "value": x})).collect();
        json!({"type": 3, "name": name, "description": about, "required": need, "choices": c})
    };
    let num = |name: &str, about: &str, need: bool, lo: i64, hi: i64| {
        json!({"type": 4, "name": name, "description": about, "required": need, "min_value": lo, "max_value": hi})
    };
    let yes = |name: &str, about: &str, need: bool| json!({"type": 5, "name": name, "description": about, "required": need});
    let none = json!([]);
    json!([
        cmd("status", "Is Lacus Makro running, the biome, run time, with Start / Stop buttons", none.clone()),
        cmd("start", "Start the macro", none.clone()),
        cmd("stop", "Stop the macro", none.clone()),
        cmd("restart", "Stop the macro, wait for it, then start it again", none.clone()),
        cmd("rejoin", "Close Roblox and join your private server again", none.clone()),
        cmd("screenshot", "A picture of Roblox right now", none.clone()),
        cmd("stats", "Fish, points, items, merchants and biomes counted", json!([one_of("view", "Which time", false, &stats::VIEWS[..6])])),
        cmd("biomes", "Biomes seen, most first, and the latest ones", none.clone()),
        cmd("logs", "The last lines of logs.txt, or the whole file",
            json!([num("lines", "How many lines", false, 1, 200), yes("whole_file", "The whole file", false)])),
        cmd("setting", "See or change any setting, as on the Lacus Makro page",
            json!([text("key", "Setting name", true, true), text("value", "on/off, a number, text, or a list (Glitched, Dreamspace)", false, false)])),
        cmd("features", "Turn features on and off with buttons", none.clone()),
        cmd("profile", "Load a saved profile or a built-in one (Idle, Fishing, Eden)", json!([text("name", "Profile", true, true)])),
        cmd("alts", "Your open Roblox accounts: how long, server, biome", none.clone()),
        cmd("alt", "Turn one Legacy account on or off", json!([text("name", "Account", true, true), yes("on", "On or off", true)])),
        cmd("alerts", "Where alerts go: your DMs, this channel, or nowhere", json!([one_of("where", "Where", true, &["dm", "here", "off"])])),
        cmd("close", "Close Lacus Makro on the PC (stops the macro first)", none.clone()),
        cmd("pc", "Shut down or restart the PC in 60 seconds, or cancel that",
            json!([one_of("action", "What", true, &["shutdown", "restart", "cancel"])])),
        cmd("live", "A picture of Roblox that updates while the macro runs. Minutes and seconds optional",
            json!([num("minutes", "Stop after this many minutes (empty: while the macro runs)", false, 1, 720),
                   num("seconds", "A new picture this often (1-60, default 5)", false, 1, 60)])),
        cmd("pause", "Stop now and start again by itself after some minutes", json!([num("minutes", "Minutes", true, 1, 1440)])),
        cmd("resume", "End a pause and start now", none.clone()),
        cmd("summary", "Run time, stats and biomes every some minutes while running (0 = off)",
            json!([num("minutes", "Minutes", true, 0, 1440)])),
        cmd("stuck", "Ping with a picture when Roblox has not changed for some minutes (0 = off)",
            json!([num("minutes", "Minutes", true, 0, 240)])),
        cmd("help", "What each command does, in plain words", none),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Discord refuses the whole list when one breaks its limits.
    #[test]
    fn commands_fit_discord() {
        let ok = |s: &Value| (1..=100).contains(&s.as_str().unwrap().chars().count());
        let all = commands();
        for c in all.as_array().unwrap() {
            assert!(crate::re!(r"^[a-z_]{1,32}$").is_match(c["name"].as_str().unwrap()) && ok(&c["description"]), "{c}");
            let mut optional = false;
            for o in c["options"].as_array().unwrap() {
                assert!(ok(&o["description"]), "{o}");
                assert!(!(optional && o["required"] == true), "needed options go first: {o}");
                optional |= o["required"] == false;
            }
        }
    }
    #[test]
    fn features_are_settings() {
        for (k, _) in FEATURES {
            assert!(settings::spec(k).is_some(), "{k}");
        }
        assert!(changeable().all(|k| !k.contains("token") && !k.contains("webhook")));
    }
    #[test]
    fn typed_values() {
        assert_eq!(value_of("anti_afk", "ON").unwrap(), true);
        assert!(value_of("anti_afk", "maybe").is_err());
        assert!(value_of("summary_min", "x").is_err());
    }
}
