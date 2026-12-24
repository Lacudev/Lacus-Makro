//! Report a bug: one zip with the player's words, the end of the logs and the settings without links, passwords or account
//! names. It goes to the maker's Discord webhook when this exe was built with one (see build.rs), and stays on the PC when
//! not or when that fails.
include!(concat!(env!("OUT_DIR"), "/bughook.rs")); // static HOOK: &[u8]
use crate::log::APP_DIR;
use crate::util::{local, mono, now, write_swap, Af64};
use crate::webui::live::REPORT;
use crate::{accounts, app, cfg, discord, legacy, zip};
use serde_json::{Map, Value};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const TAIL: u64 = 2 << 20; // last 2 MB of each log
const HIDDEN: &str = "(hidden)";
const LEAST: usize = 20;
const MOST: usize = 4000;
const GAP_S: f64 = 300.0; // between two sent reports

/// Where reports go; "" in a build without a webhook. Only scrambled in the exe, so it doesn't show up in a text search.
fn hook() -> String {
    // black_box: else the compiler works the link out while building and writes it into the exe
    let at = std::hint::black_box(HOOK);
    String::from_utf8(at.iter().enumerate().map(|(i, b)| b ^ mask(std::hint::black_box(i))).collect()).unwrap_or_default()
}
const fn mask(i: usize) -> u8 {
    (i as u8).wrapping_mul(29) ^ 0xA7
}
pub fn online() -> bool {
    !HOOK.is_empty()
}

/// Roblox and Discord names the program knows, longest first.
fn names() -> Vec<String> {
    let mut all: Vec<String> = accounts::followed().into_keys().chain([accounts::main_name()]).collect();
    all.extend(legacy::accounts::list().into_iter().map(|a| a.name));
    all.extend(cfg::load().get("accounts_known").and_then(Value::as_object).into_iter().flatten().filter_map(|(_, v)| v.as_str().map(String::from)));
    all.retain(|n| n.chars().count() >= 3);
    all.sort_by_key(|n| std::cmp::Reverse(n.len()));
    all.dedup();
    all
}

fn clean_names(s: &str, names: &[String]) -> String {
    let s = re!(r#"\b(accounts|user)="[^"]*""#).replace_all(s, r#"$1="(account)""#);
    let s = re!(r#"\b(account_found|hook_failed) name="[^"]*""#).replace_all(&s, r#"$1 name="(name)""#);
    let mut s = re!(r"\buser_id=\d+|\b\d{17,20}\b").replace_all(&s, "(id)").into_owned();
    for n in names {
        if let Ok(r) = regex::Regex::new(&format!(r"(?i)\b{}\b", regex::escape(n))) {
            s = r.replace_all(&s, "(account)").into_owned();
        }
    }
    s
}

/// Links, long keys, the home folder and the Windows user name taken out.
pub fn clean_text(s: &str) -> String {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let swap = |s: String, what: &str, by: &str| match regex::Regex::new(&format!("(?i){what}")) {
        Ok(r) => r.replace_all(&s, by).into_owned(),
        Err(_) => s,
    };
    let mut s = s.to_string();
    let home = env("USERPROFILE");
    if home.len() > 3 {
        s = swap(s, &regex::escape(&home), "~");
    }
    let secret = re!(r#"(?i)https?://\S+|discord(?:app)?\.gg/\S+|roblox\.com/\S+|_\|WARNING[^\s"']*|[\w+/=-]{40,}"#);
    s = secret.replace_all(&s, HIDDEN).into_owned();
    let user = env("USERNAME");
    if user.chars().count() >= 3 {
        s = swap(s, &format!(r"\b{}\b", regex::escape(&user)), "(user)");
    }
    s
}

/// Settings as they are, but secret-looking keys keep only whether they are set.
fn clean(v: &Value, key: &str) -> Value {
    let secret = re!(r"(?i)pw|pass|pin|webhook|hook|server|link|url|cookie|token|secret|ping|user|account");
    if secret.is_match(key) && !v.is_boolean() {
        let unset = v.is_null() || v == "" || *v == 0 || v.as_array().map_or(false, Vec::is_empty) || v.as_object().map_or(false, Map::is_empty);
        return if unset { v.clone() } else { HIDDEN.into() };
    }
    match v {
        Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), clean(x, k))).collect::<Map<_, _>>().into(),
        Value::Array(a) => a.iter().map(|x| clean(x, "")).collect::<Vec<_>>().into(),
        Value::String(s) => clean_text(s).into(),
        _ => v.clone(),
    }
}

fn tail(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let size = f.metadata()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
    let mut b = vec![];
    f.read_to_end(&mut b)?;
    let at = if size > TAIL { b.iter().position(|c| *c == b'\n').map_or(0, |i| i + 1) } else { 0 };
    Ok(String::from_utf8_lossy(&b[at..]).into_owned())
}

/// (where it was saved, the zip, the player's words)
fn make(wrong: &str, who: &str) -> std::io::Result<(PathBuf, Vec<u8>, String)> {
    let c = local(now());
    let at = format!("{:04}-{:02}-{:02} {:02}{:02}{:02}", c.0, c.1, c.2, c.3, c.4, c.5);
    let path = APP_DIR.join("bug reports").join(format!("Lacus Makro bug report {at}.zip"));
    let names = names();
    let tidy = |s: &str| clean_names(&clean_text(s), &names);
    let from = if who.trim().is_empty() { String::new() } else { format!("\n\nFrom: {}", crate::util::head(who.trim(), 60)) };
    let text = format!("{}{from}\n\n{}", tidy(wrong.trim()), tidy(&app::device_line())); // the name was given on purpose
    let mut files = vec![("report.txt".to_string(), format!("What went wrong:\n{text}\nMade {at}\n").into_bytes())];
    files.push(("settings.json".into(), serde_json::to_vec_pretty(&clean(&Value::Object((*cfg::load()).clone()), ""))?));
    for name in ["logs.txt", "crash.txt"] {
        if let Ok(t) = tail(&APP_DIR.join(name)) {
            files.push((name.into(), tidy(&t).into_bytes()));
        }
    }
    let zip = zip::pack(&files);
    write_swap(&path, &zip)?;
    Ok((path, zip, text))
}

/// (state, what to tell the player)
pub fn make_and_send(wrong: &str, who: &str) -> Result<(&'static str, String), String> {
    let n = wrong.trim().chars().count();
    if n < LEAST {
        return Err(format!("Say what went wrong in at least {LEAST} characters"));
    }
    if wrong.chars().count() > MOST {
        return Err(format!("Keep it under {MOST} characters"));
    }
    static SENT_AT: Af64 = Af64::new(f64::NEG_INFINITY);
    let wait = GAP_S - (mono() - SENT_AT.get());
    if online() && wait > 0.0 {
        return Err(format!("You just sent one. The next can go in {} min", (wait / 60.0).ceil()));
    }
    let (path, zip, text) = make(wrong, who).map_err(|e| format!("Could not save the report: {e}"))?;
    note!("app", "bug_report_saved");
    let tell = |state: &'static str, said: String| {
        *REPORT.lock() = (state.into(), said.clone());
        (state, said)
    };
    if !online() {
        return Ok(tell("saved", show(&path)));
    }
    SENT_AT.set(mono());
    let out = tell("sending", "Sending".into());
    discord::report(&hook(), &text, zip, Box::new(move |r| match r {
        Ok(()) => {
            tell("sent", "Sent, thank you!".into());
        }
        Err(why) => {
            note!("app", "WARN bug_report_not_sent msg=\"{why}\"");
            SENT_AT.set(f64::NEG_INFINITY);
            tell("saved", format!("It could not be sent. {}", show(&path)));
        }
    }));
    Ok(out)
}

/// Opens the folder with the zip marked, and says so.
fn show(path: &Path) -> String {
    let _ = std::process::Command::new("explorer").arg("/select,").arg(path).spawn();
    let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    format!("Saved as \"{name}\". Pass that file on yourself.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn secrets_go() {
        let t = clean_text("post https://discord.com/api/webhooks/1/abc failed _|WARNING:-DO-NOT-SHARE x");
        assert!(!t.contains("webhooks") && !t.contains("WARNING"), "{t}");
        let c = clean(&json!({"webhook_url": "https://x", "anti_afk": true, "webhooks": [{"url": "https://y"}], "fish_sell": 3, "bot_token": ""}), "");
        assert_eq!(c, json!({"webhook_url": HIDDEN, "anti_afk": true, "webhooks": HIDDEN, "fish_sell": 3, "bot_token": ""}));
        let t = clean_names(r#"accounts alt_biome name="Hell" accounts="Foo, Bar" account_found name="Foo" user_id=12 hi Foo_1 12345678901234567"#, &["Foo_1".into()]);
        assert_eq!(t, r#"accounts alt_biome name="Hell" accounts="(account)" account_found name="(name)" (id) hi (account) (id)"#);
    }

    #[test]
    fn hook_is_a_webhook_or_nothing() {
        let h = hook();
        assert!(!online() || crate::re!(r"^https://discord\.com/api/webhooks/\d+/[\w-]+$").is_match(&h), "the bug webhook is not a webhook link");
    }
}
