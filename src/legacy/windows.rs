// Ported from M.J.JARAM (https://github.com/ManasAarohi1/M.J.JARAM) by Jirach1, Cresqnt and Manas.
// Licensed under the GNU Affero General Public License v3.0: see LICENSES/AGPL-3.0.md and NOTICE.
//! Alt windows, RAM cap, Roblox logs and settings, and Windows tools.
use super::accounts as ma;
use super::{launch, say, tools, wait, Stop};
use crate::log::{local_dir, APP_DIR};
use crate::util::{mono, now, sleep};
use crate::win::{self, reg, Hwnd};
use crate::{cfg, logs};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- window spot and size
/// No title bar or borders: the window is only the game picture.
fn bare(hwnd: Hwnd) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongW, SetWindowLongW, SetWindowPos};
    unsafe {
        let style = GetWindowLongW(win::h(hwnd), -16);
        let new = style & !(0x00C00000 | 0x00040000 | 0x00080000 | 0x00030000); // caption, frame, menu, min/max
        if new != style {
            SetWindowLongW(win::h(hwnd), -16, new);
            SetWindowPos(win::h(hwnd), std::ptr::null_mut(), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020 | 0x0400);
        }
    }
}

struct Spot {
    slot: usize,
    ok: u32,
    tries: u32,
}

/// New alt windows to the saved spot and size, again each pass until they stay.
fn place_pass(state: &mut HashMap<Hwnd, Spot>) {
    let mode = cfg::text("multi_win_place");
    if !matches!(mode.as_str(), "spot" | "grid") {
        state.clear();
        return;
    }
    let all: Vec<Hwnd> = tools::alts().into_iter().filter_map(|p| tools::windows_of(p).first().copied()).collect();
    state.retain(|h, _| all.contains(h));
    let n = |k: &str, d: i64| cfg::int(k, d) as i32;
    let (w, h, x, y) = (n("multi_win_w", 800), n("multi_win_h", 600), n("multi_win_x", 0), n("multi_win_y", 0));
    for hwnd in all {
        if !state.contains_key(&hwnd) {
            let slot = (0..).find(|i| !state.values().any(|s| s.slot == *i)).unwrap_or(0);
            state.insert(hwnd, Spot { slot, ok: 0, tries: 0 });
        }
        let Some(s) = state.get_mut(&hwnd).filter(|s| s.ok < 3 && s.tries < 30) else { continue };
        if cfg::on("multi_win_bare") {
            bare(hwnd);
        }
        let (dw, dh) = tools::frame(hwnd);
        let (ow, oh) = (w + dw + 4, h + dh + 4);
        let (px, py) = if mode == "grid" {
            let cols = ((win::metric(0) - x) / ow).max(1);
            (x + s.slot as i32 % cols * ow, y + s.slot as i32 / cols * oh)
        } else {
            (x, y)
        };
        let (o, c) = (win::rect(hwnd), win::client_size(hwnd));
        let near = |a: i32, b: i32| (a - b).abs() <= 2;
        if near(o.left, px) && near(o.top, py) && near(c.0, w) && near(c.1, h) {
            s.ok += 1;
        } else {
            s.ok = 0;
            s.tries += 1;
            tools::place(hwnd, px, py, w, h);
        }
    }
}

/// The first alt window's spot and size become the saved ones.
pub fn save_spot() -> Result<Value, String> {
    let h = tools::alts().into_iter().find_map(|p| tools::windows_of(p).first().copied()).ok_or("no alt window open")?;
    let (o, c) = (win::rect(h), win::client_size(h));
    let got = json!({"multi_win_x": o.left, "multi_win_y": o.top, "multi_win_w": c.0, "multi_win_h": c.1});
    cfg::save(got.clone()).map_err(|e| e.to_string())?;
    Ok(got)
}

// ---------------------------------------------------------------- extra windows, launcher helpers, error popups
/// Alt clients with more than one game window are closed; the alt starts again by itself.
fn extra_windows() -> usize {
    let mut count: HashMap<u32, u32> = HashMap::new();
    for w in win::windows().iter().filter(|w| w.class == "WINDOWSCLIENT" && w.visible) {
        *count.entry(w.pid).or_default() += 1;
    }
    let two = |r: &&(String, ma::Run)| count.get(&r.1.pid).map_or(false, |n| *n > 1) && ma::same(&r.1);
    ma::runs().iter().filter(two).filter(|r| win::kill(r.1.pid)).count()
}

/// Keeps the oldest *strap helper; extras open a minute or more are closed.
fn strap_extras() -> usize {
    let mut all: Vec<(f64, u32)> = win::processes()
        .into_iter()
        .filter(|p| p.name.ends_with("strap.exe") && win::mine(p.pid))
        .filter_map(|p| Some((win::proc_started(p.pid)?, p.pid)))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.iter().skip(1).filter(|p| now() - p.0 >= 60.0 && win::kill(p.1)).count()
}

/// Closes *strap 'Connectivity error' popups (many alts start at once).
fn close_popups() -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
    let bad = |w: &&win::Win| {
        w.visible && w.title.trim().eq_ignore_ascii_case("connectivity error")
            && win::proc_name(w.pid).map_or(false, |n| n.ends_with("strap.exe"))
    };
    let all = win::windows();
    all.iter().filter(bad).map(|w| unsafe { PostMessageW(win::h(w.hwnd), 0x0010, 0, 0) }).count()
}

// ---------------------------------------------------------------- old Roblox logs
/// Deletes Roblox logs untouched for `hours`, never a folder's newest or one in use. (files, MB)
pub fn clean_logs(hours: f64) -> (usize, f64) {
    let cut = now() - hours * 3600.0;
    let mut keep: HashSet<PathBuf> = ma::logs();
    keep.extend(crate::accounts::windows().into_iter().filter_map(|w| w.log));
    keep.extend(logs::newest_log());
    let (mut n, mut size) = (0, 0);
    for d in logs::log_dirs() {
        let mut files: Vec<(f64, PathBuf)> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map_or(false, |t| t.is_file()))
            .map(|e| e.path())
            .filter(|p| p.extension().map_or(false, |x| x.eq_ignore_ascii_case("log")))
            .map(|p| (logs::mtime(&p), p))
            .collect();
        files.sort_by(|a, b| a.0.total_cmp(&b.0));
        files.pop();
        for (_, p) in files.into_iter().filter(|f| f.0 < cut && !keep.contains(&f.1)) {
            let b = logs::size(&p);
            if std::fs::remove_file(&p).is_ok() {
                n += 1;
                size += b;
            }
        }
    }
    (n, size as f64 / 1048576.0)
}

// ---------------------------------------------------------------- Roblox settings file: values and profiles
fn leaves(text: &str) -> Vec<(String, String, String)> {
    let r = re!(r#"<(bool|int|int64|float|double|string|token) name="([^"<>]+)">([^<]*)</(\w+)>"#);
    let mut seen = HashSet::new();
    r.captures_iter(text)
        .filter(|m| m[1] == m[4] && seen.insert(m[2].to_string()))
        .map(|m| (m[2].to_string(), m[1].to_string(), m[3].to_string()))
        .collect()
}

/// [name, kind, value] for each plain value in Roblox's settings file, first of each name.
pub fn rs_read() -> io::Result<Vec<(String, String, String)>> {
    Ok(leaves(&std::fs::read_to_string(tools::settings_file())?))
}

/// Sets {name: value}; the lock stays as it was.
pub fn rs_write(values: &Map<String, Value>) -> Result<(), String> {
    let err = |e: io::Error| e.to_string();
    let mut text = std::fs::read_to_string(tools::settings_file()).map_err(err)?;
    let known = leaves(&text);
    for (name, v) in values {
        let kind = &known.iter().find(|k| k.0 == *name).ok_or(format!("no setting called {name}"))?.1;
        let v = v.as_str().map_or(v.to_string(), String::from);
        let v = if kind == "string" { v } else { v.trim().to_string() };
        let ok = match kind.as_str() {
            "bool" => v == "true" || v == "false",
            "int" | "int64" | "token" => v.parse::<i64>().is_ok(),
            "float" | "double" => v.parse::<f64>().is_ok(),
            _ => true,
        };
        if !ok {
            return Err(format!("{name} needs a {kind} value"));
        }
        let v = v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let open = format!("<{kind} name=\"{name}\">");
        if let Some(a) = text.find(&open).map(|i| i + open.len()) {
            if let Some(b) = text[a..].find('<').map(|i| a + i) {
                text.replace_range(a..b, &v);
            }
        }
    }
    tools::unlocked(|| std::fs::write(tools::settings_file(), &text)).map_err(err)
}

fn profile_dir() -> PathBuf {
    APP_DIR.join("roblox_profiles")
}
pub fn profiles() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(profile_dir())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok()?.strip_suffix(".xml").map(String::from))
        .collect();
    out.sort();
    out
}
pub fn profile(what: &str, name: &str) -> Result<Vec<String>, String> {
    let name = name.trim();
    if !re!(r"^[A-Za-z0-9][\w .-]{0,39}$").is_match(name) {
        return Err("name it with letters and numbers, up to 40".into());
    }
    let (file, rs) = (profile_dir().join(format!("{name}.xml")), tools::settings_file());
    match what {
        "save" => std::fs::create_dir_all(profile_dir()).and_then(|_| std::fs::read(&rs)).and_then(|b| std::fs::write(&file, b)),
        "apply" => std::fs::read(&file).and_then(|b| tools::unlocked(|| std::fs::write(&rs, b))),
        "delete" => std::fs::remove_file(&file),
        _ => return Err("save, apply or delete".into()),
    }
    .map_err(|e| e.to_string())?;
    Ok(profiles())
}

// ---------------------------------------------------------------- FPS limit
const FPS_FLAG: &str = "DFIntTaskSchedulerTargetFps";

/// 0 = none, else 10 (under that the reel misses most fish) to 240.
pub fn fps_cap() -> i64 {
    match cfg::int("multi_fps_cap", 0) {
        n if n <= 0 => 0,
        n => n.clamp(10, 240),
    }
}

/// ClientAppSettings.json in each Roblox version folder, and in *strap launchers' Modifications.
fn flag_files() -> Vec<PathBuf> {
    let mut dirs = vec![];
    let kids = |d: &Path| std::fs::read_dir(d).into_iter().flatten().filter_map(|e| Some(e.ok()?.path())).collect::<Vec<_>>();
    for app in kids(&local_dir()) {
        dirs.extend(kids(&app.join("Versions")).into_iter().filter(|v| v.join("RobloxPlayerBeta.exe").is_file()));
        let mods = app.join("Modifications");
        if app.to_string_lossy().to_lowercase().ends_with("strap") && mods.is_dir() {
            dirs.push(mods);
        }
    }
    dirs.into_iter().map(|d| d.join("ClientSettings").join("ClientAppSettings.json")).collect()
}

/// Every Roblox opened after this runs at most the limit (0 = Roblox's own value back). Run at each Start.
pub fn fps_apply() {
    let (fps, was) = (fps_cap(), cfg::int("fps_cap_on", 0));
    if fps == 0 && was == 0 {
        return;
    }
    for path in flag_files() {
        let mut flags = match std::fs::read_to_string(&path) {
            Ok(t) => match serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')) {
                Ok(Value::Object(m)) => m,
                _ => continue, // not plain JSON: left alone
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Map::new(),
            Err(_) => continue,
        };
        if fps > 0 {
            flags.insert(FPS_FLAG.into(), fps.into());
        } else if flags.get(FPS_FLAG).map_or(false, |v| v.to_string().trim_matches('"') == was.to_string()) {
            flags.remove(FPS_FLAG);
        } else {
            continue;
        }
        let dir = path.parent().map_or(Ok(()), std::fs::create_dir_all);
        let _ = dir.and_then(|_| std::fs::write(&path, serde_json::to_vec_pretty(&flags)?));
    }
    let had = rs_read().ok().and_then(|l| l.into_iter().find(|k| k.0 == "FramerateCap")).map(|k| k.2);
    if fps > 0 && was == 0 {
        let _ = cfg::set("fps_cap_old", json!(had)); // Roblox's own, kept to put back
    }
    let cap = if fps > 0 { json!(fps) } else { cfg::get("fps_cap_old") };
    if !cap.is_null() && had.is_some() {
        let mut m = Map::new();
        m.insert("FramerateCap".into(), cap);
        if let Err(e) = rs_write(&m) {
            say(&format!("WARN fps_limit_not_written msg=\"{e}\""));
        }
    }
    let _ = cfg::set("fps_cap_on", fps.into());
}

// ---------------------------------------------------------------- Windows clock, desktop heap, multi-instance
fn as_admin(exe: &str, args: &str) -> Result<(), String> {
    let path = tools::win_dir().join("System32").join(exe);
    win::shell_run("runas", &path.to_string_lossy(), args, 0).map_err(|_| "Windows did not allow it".into())
}

/// Asks Windows Time to set the clock now. Without admin, Windows asks for it.
pub fn clock_sync() -> String {
    use std::os::windows::process::CommandExt;
    let exe = tools::win_dir().join("System32").join("w32tm.exe");
    match std::process::Command::new(exe).arg("/resync").creation_flags(0x08000000).output() {
        Err(e) => format!("could not run: {e}"),
        Ok(o) if o.status.success() => "clock synced".into(),
        Ok(o) => {
            let said = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).to_string();
            if said.contains("0x80070005") || said.to_lowercase().contains("denied") {
                return as_admin("w32tm.exe", "/resync").map_or_else(|e| e, |_| "asked Windows to sync the clock".into());
            }
            let t = said.split_whitespace().collect::<Vec<_>>().join(" ");
            if t.is_empty() { "failed".into() } else { crate::util::head(&t, 200) }
        }
    }
}

const SUBSYS: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\SubSystems";
const HEAP_KB: u64 = 131072;
fn heap_file() -> PathBuf {
    APP_DIR.join("desktop_heap_backup.txt")
}

/// (full value, desktop heap KB)
pub fn heap_now() -> Option<(String, u64)> {
    let v = reg::text(reg::MACHINE, SUBSYS, "Windows")?;
    let kb = re!(r"SharedSection=\d+,(\d+)").captures(&v)?[1].parse().ok()?;
    Some((v, kb))
}
fn heap_write(v: &str, kb: u64) -> Result<(), String> {
    let new = re!(r"(SharedSection=\d+,)\d+").replace(v, |m: &regex::Captures| format!("{}{kb}", &m[1])).into_owned();
    if new.contains('"') || new.ends_with('\\') {
        return Err("unexpected value, left alone".into());
    }
    as_admin("reg.exe", &format!("add \"HKLM\\{SUBSYS}\" /v Windows /t REG_EXPAND_SZ /d \"{new}\" /f"))
}

/// More room for windows (needs a restart). The first original value is kept. False if it is big enough.
pub fn heap_raise() -> Result<bool, String> {
    let (v, kb) = heap_now().ok_or("could not read the Windows value")?;
    if kb >= HEAP_KB {
        return Ok(false);
    }
    if !heap_file().exists() {
        crate::util::write_swap(&heap_file(), kb.to_string().as_bytes()).map_err(|e| e.to_string())?;
    }
    heap_write(&v, HEAP_KB)?;
    Ok(true)
}
pub fn heap_restore() -> Result<(), String> {
    let saved = std::fs::read_to_string(heap_file()).map_err(|_| "no backup: it was never raised from here")?;
    let kb = saved.trim().parse::<u64>().ok().filter(|k| (1024..=HEAP_KB).contains(k));
    let kb = kb.ok_or("the backup does not hold a heap size, left alone")?;
    heap_write(&heap_now().ok_or("could not read the Windows value")?.0, kb)?;
    let _ = std::fs::remove_file(heap_file());
    Ok(())
}

pub static REPAIR: Mutex<String> = Mutex::new(String::new());

/// Close Roblox (or wait for it to close), then take the multi-instance guard.
pub fn multi_start(close: bool) -> String {
    if ma::hold_mutex() {
        return "already working".into();
    }
    let said = if close { "Closing Roblox" } else { "Waiting for Roblox to close" };
    *REPAIR.lock() = said.into();
    std::thread::spawn(move || {
        let end = mono() + if close { 30.0 } else { 3600.0 };
        while !ma::hold_mutex() {
            let left = launch::clients();
            if close {
                left.iter().for_each(|p| {
                    win::kill(p.pid);
                });
            }
            if mono() >= end {
                *REPAIR.lock() = "Gave up: Roblox did not close".into();
                return;
            }
            *REPAIR.lock() = format!("Waiting for {} Roblox to close", left.len());
            sleep(if close { 1.0 } else { 3.0 });
        }
        REPAIR.lock().clear();
    });
    said.into()
}

/// Thread body for all of it; every setting is read each pass so it can change while alts run.
pub fn watch(stop: Stop) {
    if cfg::on("multi_clock_start") {
        std::thread::spawn(|| say(&format!("Clock: {}", clock_sync())));
    }
    let (mut state, mut capped, mut t) = (HashMap::new(), HashSet::new(), 0);
    while !wait(&stop, 3.0) {
        t += 3;
        place_pass(&mut state);
        if cfg::on("multi_ram_cap") {
            let mb = cfg::int("multi_ram_cap_mb", 2048).max(256) as usize;
            for (_, r) in ma::runs() {
                if ma::same(&r) && !capped.contains(&(r.pid, r.at.to_bits())) && tools::ram_cap(r.pid, mb) {
                    capped.insert((r.pid, r.at.to_bits()));
                    say(&format!("RAM cap {mb} MB on alt {}", r.pid));
                }
            }
        }
        let did = |n: usize, what: &str| {
            if n > 0 {
                say(&format!("Closed {n} {what}"));
            }
        };
        if cfg::on("multi_popups") {
            did(close_popups(), "Roblox launcher error popups");
        }
        if cfg::on("multi_one_window") && t % 15 == 3 {
            did(extra_windows(), "alts with more than one window");
        }
        if cfg::on("multi_strap_one") && t % 30 == 3 {
            did(strap_extras(), "extra launcher helpers");
        }
        if cfg::on("multi_logs_clean") && t % 3600 == 3 {
            let (n, mb) = clean_logs(cfg::num("multi_logs_h", 24.0));
            if n > 0 {
                say(&format!("Deleted {n} old Roblox logs ({mb:.0} MB)"));
            }
        }
    }
}
