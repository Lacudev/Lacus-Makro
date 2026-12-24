//! Keeps the program up to date: asks GitHub for the newest release, downloads its exe, checks it against the SHA-256
//! GitHub gives for it, swaps the exe and starts again. Never while the macro runs.
use crate::log::APP_DIR;
use crate::util::{mono, sleep, Flag};
use crate::{app, cfg, discord, net, ui};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const REPO: &str = "https://github.com/Lacudev/Lacus-Makro";
const LATEST: &str = "https://api.github.com/repos/Lacudev/Lacus-Makro/releases/latest";
const FILE: &str = "LacusMakro.exe";
const MOST: u64 = 200 << 20;
const EVERY_S: f64 = 6.0 * 3600.0;
/// The argument the new exe is started with, before the old one's process id.
pub const ARG: &str = "--after-update";

static STATE: Mutex<(&str, String)> = Mutex::new(("", String::new())); // the page shows this
static BUSY: Flag = Flag::new(false);

struct Release {
    version: String,
    url: String,
    sha: String,
    size: u64,
}

fn say(state: &'static str, text: impl Into<String>) {
    *STATE.lock() = (state, text.into());
}

pub fn status() -> Value {
    let s = STATE.lock();
    json!({"state": s.0, "text": s.1, "busy": BUSY.on()})
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut p = v.trim().trim_start_matches(['v', 'V']).split('.').map(|n| n.parse::<u32>().ok());
    let got = [p.next()??, p.next()??, p.next().unwrap_or(Some(0))?];
    p.next().is_none().then_some(got)
}

fn newer(theirs: &str, ours: &str) -> bool {
    matches!((numbers(theirs), numbers(ours)), (Some(a), Some(b)) if a > b)
}

/// The parts of GitHub's answer that matter; only a file of our own releases with a checksum will do.
fn release(v: &Value) -> Result<Release, String> {
    let version = v["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string();
    if numbers(&version).is_none() {
        return Err("the release has no version number".into());
    }
    let a = v["assets"].as_array().into_iter().flatten().find(|a| a["name"] == FILE).ok_or("the release has no exe")?;
    let url = a["browser_download_url"].as_str().unwrap_or("").to_string();
    let sha = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or("").to_lowercase();
    let size = a["size"].as_u64().unwrap_or(0);
    if !url.starts_with(&format!("{REPO}/releases/download/")) || sha.len() != 64 || size == 0 || size > MOST {
        return Err("the release's file can't be checked".into());
    }
    Ok(Release { version, url, sha, size })
}

fn latest() -> Result<Release, String> {
    match net::AGENT.get(LATEST).set("Accept", "application/vnd.github+json").call() {
        Ok(r) => release(&r.into_json().map_err(|_| "GitHub's answer makes no sense")?),
        Err(ureq::Error::Status(404, _)) => Err("there is no public release yet".into()),
        Err(ureq::Error::Status(403 | 429, _)) => Err("GitHub wants a break, try again in an hour".into()),
        Err(e) => Err(net::why(&e)),
    }
}

fn sha256(data: &[u8]) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    let r = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), u32::try_from(data.len()).ok()?, out.as_mut_ptr(), 32)
    };
    (r == 0).then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

/// The file is what GitHub says it is, and a Windows program.
fn whole(data: &[u8], r: &Release) -> Result<(), String> {
    if data.len() as u64 != r.size || sha256(data).as_deref() != Some(r.sha.as_str()) || !data.starts_with(b"MZ") {
        return Err("the download is damaged".into());
    }
    Ok(())
}

fn download(r: &Release) -> Result<Vec<u8>, String> {
    let got = net::AGENT.get(&r.url).timeout(Duration::from_secs(900)).call().map_err(|e| net::why(&e))?;
    let mut data = Vec::with_capacity(r.size as usize);
    got.into_reader().take(r.size + 1).read_to_end(&mut data).map_err(|_| "the download broke off")?;
    whole(&data, r)?;
    Ok(data)
}

fn beside(exe: &Path, end: &str) -> PathBuf {
    let mut n = exe.as_os_str().to_os_string();
    n.push(end);
    n.into()
}

/// Windows lets a running exe be renamed, not overwritten. If the new one can't take its place the old one goes back.
fn swap(exe: &Path, data: &[u8]) -> std::io::Result<()> {
    let (new, old) = (beside(exe, ".new"), beside(exe, ".old"));
    std::fs::write(&new, data)?;
    let _ = std::fs::remove_file(&old);
    let r = std::fs::rename(exe, &old).and_then(|_| {
        std::fs::rename(&new, exe).map_err(|e| {
            let _ = std::fs::rename(&old, exe);
            e
        })
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    r
}

/// The version last installed. If it is on offer again it didn't take: not a second time by itself, that would never end.
fn tried() -> PathBuf {
    APP_DIR.join("updated.txt")
}

fn go(by_hand: bool) -> Result<(), String> {
    say("busy", "Looking for a new version");
    let r = latest()?;
    if !newer(&r.version, discord::VERSION) {
        say("ok", format!("{} is the newest version", discord::VERSION));
        return Ok(());
    }
    let again = std::fs::read_to_string(tried()).map_or(false, |t| t.trim() == r.version);
    if !by_hand && (again || !cfg::on_or("auto_update", true)) {
        note!("update", "update_found version={} installed=no", r.version);
        say("new", format!("Version {} is out", r.version));
        ui::page(&format!("Version {} is out: see Updates on the Macro page", r.version), ui::GOOD, 10000);
        return Ok(());
    }
    say("busy", format!("Downloading version {}", r.version));
    let data = download(&r)?;
    note!("update", "update_downloaded version={} bytes={}", r.version, data.len());
    if app::RUNNING.on() {
        say("wait", format!("Version {} is installed as soon as the macro stops", r.version));
    }
    // a run is never cut short, and the first setup isn't either
    let mut calm = 0;
    while calm < 5 {
        if app::CLOSING.on() {
            return Ok(());
        }
        calm = if app::RUNNING.on() || !cfg::on("setup_done") { 0 } else { calm + 1 };
        if calm == 1 {
            say("busy", format!("Installing version {}", r.version));
            ui::page(&format!("Updating to {}. Lacus Makro opens again by itself", r.version), ui::GOOD, 8000);
        }
        sleep(1.0);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let _ = std::fs::write(tried(), &r.version);
    swap(&exe, &data).map_err(|e| format!("Windows didn't let the file be replaced ({e}). Move Lacus Makro to a normal folder or download it from GitHub"))?;
    let me = std::process::id().to_string();
    std::process::Command::new(&exe).args([ARG, &me]).spawn().map_err(|e| format!("installed, but it could not be started ({e}). Open it again"))?;
    note!("update", "update_installed version={}", r.version);
    app::quit();
    Ok(())
}

/// Look now; false when it is already at it.
pub fn check(by_hand: bool) -> bool {
    if BUSY.swap(true) {
        return false;
    }
    std::thread::spawn(move || {
        if let Err(why) = go(by_hand) {
            note!("update", "WARN update_failed msg=\"{why}\"");
            say("bad", format!("No update: {why}"));
        }
        BUSY.set(false);
    });
    true
}

/// The new exe waits here until the old program is gone: only one may run.
pub fn after(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    unsafe {
        let h = OpenProcess(0x0010_0000, 0, pid); // SYNCHRONIZE
        if !h.is_null() {
            WaitForSingleObject(h, 30_000);
            CloseHandle(h);
        }
    }
}

/// Clears what the last update left, then looks now and every few hours.
pub fn watch() {
    if cfg!(debug_assertions) {
        return;
    }
    std::thread::spawn(|| {
        sleep(4.0);
        if let Ok(exe) = std::env::current_exe() {
            for end in [".old", ".new"] {
                let _ = std::fs::remove_file(beside(&exe, end));
            }
        }
        let mut next = 0.0;
        loop {
            if mono() >= next {
                check(false);
                next = mono() + EVERY_S;
            }
            sleep(60.0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(data: &[u8]) -> Value {
        json!({"tag_name": "v0.2.0", "assets": [{"name": "notes.txt"}, {"name": FILE, "size": data.len(),
            "digest": format!("sha256:{}", sha256(data).unwrap()), "browser_download_url": format!("{REPO}/releases/download/v0.2.0/{FILE}")}]})
    }

    #[test]
    fn versions() {
        assert!(newer("v0.1.1", "0.1.0") && newer("0.10.0", "0.9.9") && newer("1.0", "0.9.9"));
        assert!(!newer("0.1.0", "0.1.0") && !newer("0.0.9", "0.1.0") && !newer("latest", "0.1.0") && !newer("1.2.3.4", "0.1.0"));
    }

    #[test]
    fn only_our_own_whole_file() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let good = answer(b"MZ new");
        let r = release(&good).ok().unwrap();
        assert_eq!(r.version, "0.2.0");
        assert!(whole(b"MZ new", &r).is_ok() && whole(b"MZ nev", &r).is_err() && whole(b"MZ", &r).is_err());
        let mut v = good.clone();
        v["assets"][1]["browser_download_url"] = json!("https://github.com/Someone/else/releases/download/v1/LacusMakro.exe");
        assert!(release(&v).is_err());
        let mut v = good;
        v["assets"][1]["digest"] = Value::Null;
        assert!(release(&v).is_err());
    }

    /// With a real running program, as in an update.
    #[test]
    fn swaps_a_running_exe() {
        let dir = std::env::temp_dir().join(format!("lacus_swap_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("run.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        let mut c = std::process::Command::new(&exe).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let r = swap(&exe, b"MZ new");
        let (now, old) = (std::fs::read(&exe).unwrap(), beside(&exe, ".old").exists());
        let _ = c.kill();
        let _ = c.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.is_ok() && now == b"MZ new" && old);
    }
}
