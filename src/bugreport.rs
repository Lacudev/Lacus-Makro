//! Report a bug: one zip with the player's words, the end of the logs and the settings without links or passwords. It
//! stays on this PC; the player sends it to whoever should look at it.
use crate::log::APP_DIR;
use crate::util::{local, now, write_swap};
use crate::{app, cfg, zip};
use serde_json::{Map, Value};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const TAIL: u64 = 2 << 20; // last 2 MB of each log
const HIDDEN: &str = "(hidden)";
const LEAST: usize = 20;
const MOST: usize = 4000;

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

fn make(wrong: &str) -> std::io::Result<PathBuf> {
    let c = local(now());
    let at = format!("{:04}-{:02}-{:02} {:02}{:02}{:02}", c.0, c.1, c.2, c.3, c.4, c.5);
    let path = APP_DIR.join("bug reports").join(format!("Lacus Makro bug report {at}.zip"));
    let text = format!("What went wrong:\n{}\n\n{}\nMade {at}\n", wrong.trim(), app::device_line());
    let mut files = vec![("report.txt".to_string(), clean_text(&text).into_bytes())];
    files.push(("settings.json".into(), serde_json::to_vec_pretty(&clean(&Value::Object((*cfg::load()).clone()), ""))?));
    for name in ["logs.txt", "crash.txt"] {
        if let Ok(t) = tail(&APP_DIR.join(name)) {
            files.push((name.into(), clean_text(&t).into_bytes()));
        }
    }
    write_swap(&path, &zip::pack(&files))?;
    Ok(path)
}

/// (state, what to tell the player)
pub fn make_and_show(wrong: &str) -> Result<(&'static str, String), String> {
    let n = wrong.trim().chars().count();
    if n < LEAST {
        return Err(format!("Say what went wrong in at least {LEAST} characters"));
    }
    if wrong.chars().count() > MOST {
        return Err(format!("Keep it under {MOST} characters"));
    }
    let path = make(wrong).map_err(|e| format!("Could not save the report: {e}"))?;
    note!("app", "bug_report_saved");
    let _ = std::process::Command::new("explorer").arg("/select,").arg(&path).spawn();
    let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    Ok(("saved", format!("Saved as \"{name}\". Send that file to whoever should look at it.")))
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
    }
}
