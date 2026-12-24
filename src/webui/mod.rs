//! The settings page: a small web server on 127.0.0.1 for the page, shown in its own window.
pub mod actions;
pub mod live;
pub mod settings;
pub mod window;

use crate::util::{mono, sleep, Af64, Flag};
use crate::{app, discord, net, ui, win};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

include!(concat!(env!("OUT_DIR"), "/static.rs")); // FILES: [(path, bytes)]

const PAGES: [(&str, &str, &str); 11] = [
    ("dashboard", "Dashboard", "What it is doing now"),
    ("macro", "Macro and core", "What keeps a run going overnight"),
    ("accounts", "Accounts", "The Roblox windows that are open, found by themselves"),
    ("legacy", "Legacy accounts", "The old manager: starts alts with saved Roblox sign-ins"),
    ("fishing", "Auto fishing", "Walks to the ocean, fishes and sells at Flarg's shop"),
    ("items", "Items and potions", "Used from your inventory while the run goes on"),
    ("merchant", "Merchants and Eden", "Fishing and the Eden detector can't run at the same time"),
    ("biomes", "Stats", "Your runs, and every biome seen while Lacus Makro ran"),
    ("credits", "Credits", "Who made this"),
    ("report", "Report a bug", "What went wrong, saved with your logs"),
    ("discord", "Discord and server", "Saved as you type"),
];
const READY_S: f64 = 25.0; // the window must load the page this soon
const BODY_MAX: usize = 256 << 10;
const HEAD_MAX: u64 = 16 << 10;
const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self'; \
                   frame-ancestors 'none'";

static READY: Flag = Flag::new(false); // the page asked for its data once
static ASKED: Af64 = Af64::new(0.0); // when it last did
/// One change at a time.
pub static BUSY: Mutex<()> = Mutex::new(());

struct Server {
    port: u16,
    token: String,
}

struct Request {
    method: String,
    path: String,
    query: String,
    host: String,
    origin: String,
    token: String,
    length: Option<usize>,
}

type Answer = (u16, &'static str, Vec<u8>);

fn say(code: u16, v: Value) -> Answer {
    (code, "application/json", v.to_string().into_bytes())
}
fn wrong(code: u16, why: &str) -> Answer {
    say(code, json!({"error": why}))
}

fn read_head(r: &mut impl BufRead) -> Option<Request> {
    let mut r = r.take(HEAD_MAX);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut it = line.split_whitespace();
    let (method, target) = (it.next()?.to_string(), it.next()?.to_string());
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let mut q = Request {
        method,
        path: path.into(),
        query: query.into(),
        host: String::new(),
        origin: String::new(),
        token: String::new(),
        length: Some(0),
    };
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None; // cut off, or too long
        }
        let line = line.trim_end();
        if line.is_empty() {
            return Some(q);
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim().to_string();
        match k.to_ascii_lowercase().as_str() {
            "host" => q.host = v,
            "origin" => q.origin = v,
            "x-token" => q.token = v,
            "content-length" => q.length = v.parse().ok(),
            _ => {}
        }
    }
}

fn param(query: &str, key: &str) -> Option<String> {
    query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == key).map(|p| net::unquote(p.1))
}

impl Server {
    /// Takes as long for a wrong token as for the right one.
    fn token_ok(&self, given: &str) -> bool {
        given.len() == self.token.len() && given.bytes().zip(self.token.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) == 0
    }

    fn answer(&self, q: &Request, body: &mut dyn Read) -> Answer {
        // only this server's own page: the right Host (no DNS rebinding) and, for /api, the token
        let host = format!("127.0.0.1:{}", self.port);
        if q.host != host || !q.origin.is_empty() && q.origin != format!("http://{host}") {
            return wrong(403, "forbidden");
        }
        let api = q.path.starts_with("/api/");
        if api && !self.token_ok(&q.token) {
            return wrong(403, "forbidden");
        }
        match (q.method.as_str(), api) {
            ("GET", true) => self.get(q),
            ("GET", false) => self.file(q),
            ("POST", true) => {
                let Some(n) = q.length else { return wrong(400, "bad body") };
                if n > BODY_MAX {
                    return wrong(413, "bad body");
                }
                let mut b = vec![0; n];
                if body.read_exact(&mut b).is_err() {
                    return wrong(400, "bad body");
                }
                match serde_json::from_slice::<Value>(if n == 0 { b"{}" } else { &b }) {
                    Ok(v) if v.is_object() => self.post(&q.path, &v),
                    _ => wrong(400, "bad json"),
                }
            }
            _ => wrong(404, "not found"),
        }
    }

    fn file(&self, q: &Request) -> Answer {
        let rel = if q.path == "/" || q.path == "/index.html" {
            if !self.token_ok(&param(&q.query, "t").unwrap_or_default()) {
                return wrong(403, "forbidden");
            }
            "index.html"
        } else {
            &q.path[1..]
        };
        let Some((_, data)) = FILES.iter().find(|f| f.0 == rel) else { return wrong(404, "not found") };
        let kind = match rel.rsplit('.').next() {
            Some("html") => "text/html; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("js") => "text/javascript; charset=utf-8",
            Some("png") => "image/png",
            Some("webp") => "image/webp",
            Some("svg") => "image/svg+xml",
            Some("ico") => "image/x-icon",
            _ => "application/octet-stream",
        };
        (200, kind, data.to_vec())
    }

    fn get(&self, q: &Request) -> Answer {
        match q.path.as_str() {
            "/api/state" => {
                READY.set(true);
                ASKED.set(mono());
                say(200, json!({"settings": settings::all(), "live": live::of(param(&q.query, "page").as_deref())}))
            }
            "/api/meta" => {
                let pages: Vec<Value> = PAGES.iter().map(|p| json!({"key": p.0, "title": p.1, "sub": p.2})).collect();
                say(200, json!({"settings": settings::meta(), "version": discord::VERSION, "actions": actions::NAMES, "pages": pages}))
            }
            _ => wrong(404, "not found"),
        }
    }

    fn post(&self, path: &str, body: &Value) -> Answer {
        let action = body["action"].as_str().unwrap_or("");
        // Stop and the window's X never wait for another button
        let _one = if path == "/api/do" && ["stop", "close"].contains(&action) {
            None
        } else {
            match BUSY.try_lock_for(Duration::from_secs(10)) {
                Some(g) => Some(g),
                None => return wrong(503, "the app is busy"),
            }
        };
        let got = match path {
            "/api/set" => match body["key"].as_str().and_then(settings::spec) {
                None => Err("unknown setting".into()),
                Some(sp) => settings::put(sp.key, body["value"].clone()).map(|v| json!({"ok": true, "value": v})),
            },
            "/api/do" if !actions::NAMES.contains(&action) => Err("unknown action".into()),
            "/api/do" => actions::run(action, &body["args"]).map(|v| json!({"ok": true, "result": v})),
            _ => return wrong(404, "not found"),
        };
        got.map_or_else(|e| wrong(400, &e), |v| say(200, v))
    }

    fn serve(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        let mut r = BufReader::new(&stream);
        let Some(q) = read_head(&mut r) else { return Ok(()) };
        let run = std::panic::AssertUnwindSafe(|| self.answer(&q, &mut r));
        let (code, kind, body) = std::panic::catch_unwind(run).unwrap_or_else(|_| {
            note!("webui", "ERROR api_failed path={}", q.path);
            wrong(500, "something went wrong, see logs.txt")
        });
        let mut w = &stream;
        let head = format!(
            "HTTP/1.1 {code} {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nContent-Security-Policy: {CSP}\r\nConnection: close\r\n\r\n",
            if code == 200 { "OK" } else { "Error" },
            body.len(),
        );
        w.write_all(&[head.as_bytes(), &body].concat())?;
        w.flush()
    }
}

/// The page's address, with its token.
fn start() -> std::io::Result<String> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let me = Arc::new(Server { port: l.local_addr()?.port(), token: net::token(24) });
    let url = format!("http://127.0.0.1:{}/?t={}", me.port, me.token);
    note!("webui", "webui_started port={}", me.port);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let me = me.clone();
            std::thread::spawn(move || me.serve(s));
        }
    });
    Ok(url)
}

/// None while the window is open, else its exit code.
fn window_ended() -> Option<i32> {
    match ui::WINDOW.lock().as_mut() {
        Some(c) => c.try_wait().ok().flatten().map(|s| s.code().unwrap_or(-1)),
        None => Some(0), // shut by us
    }
}

/// Opens the window and stays until it is closed; then stops the macro and ends the program.
pub fn run() -> ! {
    let url = match start() {
        Ok(u) => u,
        Err(e) => {
            win::message_box(discord::NAME, &format!("Lacus Makro could not open its page: {e}"), 0x10);
            std::process::exit(1)
        }
    };
    let me = std::process::id().to_string();
    let child = std::env::current_exe().and_then(|x| std::process::Command::new(x).args(["--webui-window", &url, &me]).spawn());
    let opened = child.map(|c| *ui::WINDOW.lock() = Some(c));
    let end = mono() + READY_S;
    while opened.is_ok() && !READY.on() && window_ended().is_none() && mono() < end {
        sleep(0.25);
    }
    if !READY.on() {
        let code = window_ended();
        note!("webui", "WARN window_failed code={code:?}");
        ui::shut();
        let ask = "The Lacus Makro window could not open. It needs Microsoft Edge WebView2, which is part of Windows 11 and \
                   can be installed from Microsoft's website.\n\nOpen the page in your browser instead?";
        if win::message_box(discord::NAME, ask, 0x24) != 6 {
            std::process::exit(1);
        }
        let _ = win::shell_open(&url);
        ASKED.set(mono());
        // no window to close: ends once the page has been gone for a while and nothing runs
        while app::RUNNING.on() || mono() - ASKED.get() < 180.0 {
            sleep(1.0);
        }
    }
    let code = loop {
        if let Some(c) = window_ended() {
            break c;
        }
        sleep(0.5);
    };
    note!("webui", "webui_window_closed code={code}");
    if app::RUNNING.on() {
        app::stop("window closed"); // it crashed mid-run
        let end = mono() + 60.0;
        while app::RUNNING.on() && mono() < end {
            sleep(0.5);
        }
    }
    app::quit();
    sleep(10.0); // quit() is already running on another thread
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(head: &str, body: &str) -> Answer {
        let s = Server { port: 5, token: "abc".into() };
        let text = format!("{head}\r\n\r\n{body}");
        let mut r = BufReader::new(text.as_bytes());
        let q = read_head(&mut r).unwrap();
        s.answer(&q, &mut r)
    }

    #[test]
    fn only_our_own_page_gets_in() {
        assert_eq!(ask("GET / HTTP/1.1\r\nHost: 127.0.0.1:5", "").0, 403);
        assert_eq!(ask("GET /?t=abc HTTP/1.1\r\nHost: evil.com", "").0, 403);
        assert_eq!(ask("GET /?t=abc HTTP/1.1\r\nHost: 127.0.0.1:5\r\nOrigin: http://evil.com", "").0, 403);
        assert_eq!(ask("GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:5", "").0, 403);
        assert_eq!(ask("GET /?t=abc HTTP/1.1\r\nHost: 127.0.0.1:5", "").0, 200);
        assert_eq!(ask("GET /app.js HTTP/1.1\r\nHost: 127.0.0.1:5", "").0, 200);
        assert_eq!(ask("GET /../Cargo.toml HTTP/1.1\r\nHost: 127.0.0.1:5", "").0, 404);
    }
    #[test]
    fn bad_posts_are_refused() {
        let h = |n: usize| format!("POST /api/do HTTP/1.1\r\nHost: 127.0.0.1:5\r\nX-Token: abc\r\nContent-Length: {n}");
        assert_eq!(ask(&h(3), "[1]").0, 400);
        assert_eq!(ask(&h(BODY_MAX + 1), "").0, 413);
        assert_eq!(ask(&h(16), r#"{"action":"nope"}"#).0, 400);
    }
    /// Every action the page scripts ask for exists.
    #[test]
    fn page_actions_exist() {
        for (name, data) in FILES.iter().filter(|f| f.0.ends_with(".js")) {
            let text = String::from_utf8_lossy(data);
            for m in crate::re!(r"(?:\bdo|\bgo|\brun|\bbulk)\('([a-z_.]+)'").captures_iter(&text) {
                assert!(actions::NAMES.contains(&&m[1]), "{name}: {}", &m[1]);
            }
        }
    }
    /// Every setting the page scripts name exists.
    #[test]
    fn page_settings_exist() {
        for (name, data) in FILES.iter().filter(|f| f.0.ends_with(".js")) {
            let text = String::from_utf8_lossy(data);
            for m in crate::re!(r"(?:^|[^.\w])(?:toggle|switchEl|number|text|select|chips|when|below)\('([a-z_]+)'").captures_iter(&text) {
                assert!(settings::spec(&m[1]).is_some(), "{name}: {}", &m[1]);
            }
        }
    }
}
