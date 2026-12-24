//! Auto clip rare auras: keeps recent frames and saves a video when a rare one rolls. Also the aura list.
use crate::img::Rgb;
use crate::log::APP_DIR;
use crate::util::{local, mono, now, sleep, title_case};
use crate::{game, input};
use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};

const FPS: u32 = 20;
const BEFORE_S: f64 = 90.0; // log shows the aura after its cutscene
const AFTER_S: f64 = 30.0;
/// Two minutes of frames in memory.
pub const HEIGHTS: [(&str, usize); 4] = [("768p", 768), ("1080p", 1080), ("1440p", 1440), ("4K", 2160)];
const QUALITY: u8 = 75;
const SHOT_S: f64 = 5.0; // embed picture this long before the log line

pub fn clip_dir() -> PathBuf {
    APP_DIR.join("clips")
}

// ================================================================ the aura list
pub fn norm(name: &str) -> String {
    name.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}
fn biome_key(name: &str) -> String {
    norm(&re!(r"(?i)^\W*the\s+").replace(name.trim(), ""))
}

pub type Odds = (u64, BTreeMap<String, u64>);
pub struct Auras {
    names: Vec<String>,
    table: HashMap<String, Odds>,
}
static AURAS: LazyLock<Mutex<Option<Arc<Auras>>>> = LazyLock::new(Default::default);

fn live() -> PathBuf {
    APP_DIR.join("auras.json")
}

/// {name: [1 in N, {biome: 1 in M}]}, bad entries dropped.
fn read(body: &[u8]) -> Map<String, Value> {
    let mut d = serde_json::from_slice::<Value>(body).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    d.retain(|_, v| {
        v.as_array().map_or(false, |a| {
            a.len() == 2 && a[0].is_u64() && a[1].as_object().map_or(false, |b| b.values().all(Value::is_u64))
        })
    });
    d
}

fn auras() -> Arc<Auras> {
    AURAS
        .lock()
        .get_or_insert_with(|| {
            // built-in list, then the player's own on top (adds and changes, never removes)
            let mut all = read(include_bytes!("../assets/auras.json"));
            all.extend(read(&std::fs::read(live()).unwrap_or_default()));
            let odds = |v: &Value| {
                let b = v[1].as_object().into_iter().flatten().map(|(k, m)| (k.clone(), m.as_u64().unwrap_or(0))).collect();
                (v[0].as_u64().unwrap_or(0), b)
            };
            let table = all.iter().map(|(k, v)| (norm(k), odds(v))).collect();
            Arc::new(Auras { names: all.keys().cloned().collect(), table })
        })
        .clone()
}

pub fn names() -> Vec<String> {
    auras().names.clone()
}
/// norm(aura) -> (1 in N, {biome: 1 in M}).
pub fn table() -> HashMap<String, Odds> {
    auras().table.clone()
}

/// 1 in N for this aura in this biome, or None.
pub fn rarity(aura: &str, biome: &str, line: &str) -> Option<u64> {
    if let Some(m) = re!(r"1 in ([\d,]+)").captures(line) {
        return m[1].replace(',', "").parse().ok();
    }
    let a = auras();
    let (n, biomes) = a.table.get(&norm(aura))?;
    let b = biome_key(biome);
    if let Some(m) = biomes.get(&b) {
        return Some(*m);
    }
    if b == "glitched" {
        // Glitched counts as every biome
        return Some(biomes.values().copied().min().unwrap_or(*n));
    }
    Some(*n)
}

// ================================================================ the player's own clip key
const NAMED: [(&str, u16); 23] = [
    ("space", 0x20), ("enter", 0x0D), ("tab", 0x09), ("esc", 0x1B), ("home", 0x24), ("end", 0x23), ("insert", 0x2D),
    ("delete", 0x2E), ("pageup", 0x21), ("pagedown", 0x22), ("printscreen", 0x2C), ("pause", 0x13), ("scrolllock", 0x91),
    ("up", 0x26), ("down", 0x28), ("left", 0x25), ("right", 0x27), ("ins", 0x2D), ("del", 0x2E), ("prtsc", 0x2C),
    ("capslock", 0x14), ("backspace", 0x08), ("numlock", 0x90),
];

fn modifier(m: &str) -> Option<u16> {
    Some(match m {
        "ctrl" | "control" => 0xA2,
        "shift" => 0xA0,
        "alt" => 0xA4,
        "win" | "windows" => 0x5B,
        _ => return None,
    })
}

/// "Win+Alt+G" as (modifier keys, key), or what is wrong with it.
pub fn parse_keys(text: &str) -> Result<(Vec<u16>, u16), String> {
    let parts: Vec<String> = text.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
    let Some((key, mods)) = parts.split_last() else { return Err("no key set".into()) };
    let mut out = Vec::new();
    for m in mods {
        let Some(v) = modifier(m) else { return Err(format!("{text}: only Ctrl, Shift, Alt and Win go before the key")) };
        if !out.contains(&v) {
            out.push(v);
        }
    }
    if modifier(key).is_some() {
        return Err(format!("{text}: needs a key after the modifiers"));
    }
    let b = key.as_bytes();
    let vk = if re!(r"^f([1-9]|1[0-9]|2[0-4])$").is_match(key) {
        0x6F + key[1..].parse::<u16>().unwrap_or(1)
    } else if re!(r"^(num|numpad)[0-9]$").is_match(key) {
        0x60 + (b[b.len() - 1] - b'0') as u16
    } else if let Some(n) = NAMED.iter().find(|n| n.0 == key) {
        n.1
    } else if b.len() == 1 && b[0].is_ascii_alphanumeric() {
        b[0].to_ascii_uppercase() as u16
    } else if re!(r"^key[0-9a-f]{2}$").is_match(key) {
        u16::from_str_radix(&key[3..], 16).unwrap_or(0)
    } else {
        return Err(format!("{text}: \"{key}\" is not a key this knows"));
    };
    if vk == 0x70 || vk == 0x71 {
        return Err(format!("{text}: F1 and F2 start and stop the macro"));
    }
    Ok((out, vk))
}

fn mod_name(vk: u16) -> Option<&'static str> {
    Some(match vk {
        0xA0 | 0xA1 => "Shift",
        0xA2 | 0xA3 => "Ctrl",
        0xA4 | 0xA5 => "Alt",
        0x5B | 0x5C => "Win",
        _ => return None,
    })
}

fn key_name(vk: u16) -> String {
    match vk {
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        _ => NAMED.iter().find(|n| n.1 == vk).map_or_else(|| format!("Key{vk:02X}"), |n| title_case(n.0)),
    }
}

/// Held keys as "Ctrl+Shift+S": modifiers, then the last key pressed.
fn combo_text(held: &[u16]) -> Option<String> {
    let last = held.iter().rev().find(|v| mod_name(**v).is_none())?;
    let mut out: Vec<String> = ["Win", "Ctrl", "Shift", "Alt"]
        .iter()
        .filter(|n| held.iter().any(|v| mod_name(*v) == Some(**n)))
        .map(|n| n.to_string())
        .collect();
    out.push(key_name(*last));
    Some(out.join("+"))
}

/// Wait for the player's clip key (or combo). None on timeout or Esc.
pub fn capture_keys(timeout: f64) -> Option<String> {
    let (end, mut held) = (mono() + timeout, Vec::new());
    while mono() < end {
        // mouse buttons and the generic Shift/Ctrl/Alt are left out
        let now: Vec<u16> = (7..0xFF).filter(|v| !(0x10..=0x12).contains(v) && input::key_held(*v)).collect();
        if now.contains(&0x1B) {
            return None;
        }
        for vk in &now {
            if !held.contains(vk) {
                held.push(*vk);
            }
        }
        if !held.is_empty() && now.is_empty() {
            if let Some(t) = combo_text(&held) {
                return Some(t);
            }
            held.clear(); // modifiers only: wait for a real key
        }
        sleep(0.02);
    }
    None
}

/// Press and release the combo, always letting go of every key.
pub fn press_keys(text: &str) -> Result<(), String> {
    let (mods, vk) = parse_keys(text)?;
    let _g = input::INPUT_LOCK.lock(); // keep macro input out of the middle
    let all: Vec<u16> = mods.into_iter().chain([vk]).collect();
    for k in &all {
        input::raw_key(*k, false);
        sleep(0.03);
    }
    sleep(0.08);
    for k in all.iter().rev() {
        if matches!(k, 0x5B | 0x5C) {
            input::mask_win(); // so letting go of Win doesn't open Start
        }
        input::raw_key(*k, true);
        sleep(0.02);
    }
    Ok(())
}

// ================================================================ recording
type Frame = (f64, Arc<Vec<u8>>, usize, usize);

/// Keeps the last two minutes of the Roblox window, or presses the player's own recorder key instead.
pub struct Clipper {
    say: Arc<dyn Fn(&str) + Send + Sync>,
    fps: u32,
    keep_s: f64,
    height: usize,
    keys: Option<String>,
    frames: Mutex<VecDeque<Frame>>,
    stop: AtomicBool,
    running: AtomicBool,
    saves: AtomicU32,
}

pub fn encode(img: &Rgb) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(img.data.len() / 12);
    let mut e = jpeg_encoder::Encoder::new(&mut out, QUALITY);
    e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    e.encode(&img.data, img.w as u16, img.h as u16, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(out)
}

impl Clipper {
    pub fn new(say: Arc<dyn Fn(&str) + Send + Sync>, height: usize) -> Clipper {
        Clipper {
            say,
            fps: FPS,
            keep_s: BEFORE_S + AFTER_S,
            height,
            keys: None,
            frames: Default::default(),
            stop: false.into(),
            running: false.into(),
            saves: 0.into(),
        }
    }
    /// The player's own recorder: a few frames are kept for the embed picture.
    pub fn with_keys(say: Arc<dyn Fn(&str) + Send + Sync>, keys: &str) -> Result<Clipper, String> {
        parse_keys(keys)?;
        Ok(Clipper { fps: 2, keep_s: SHOT_S + 5.0, keys: Some(keys.into()), ..Clipper::new(say, 768) })
    }

    pub fn start(self: &Arc<Self>) {
        self.stop.store(false, Ordering::Relaxed);
        if !self.running.swap(true, Ordering::Relaxed) {
            let me = self.clone();
            std::thread::spawn(move || me.run());
        }
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn grab(&self) -> Option<Rgb> {
        game::roblox_window()?;
        let b = game::client_box(game::ALL);
        let (w, h) = ((b.2 - b.0) as usize, (b.3 - b.1) as usize);
        let img = if h > self.height {
            game::grab_small(b, ((w * self.height / h) / 2 * 2) as i32, self.height as i32)? // Windows shrinks it
        } else {
            game::grab(b)
        };
        (!img.is_empty()).then_some(img)
    }

    fn run(&self) {
        let gap = 1.0 / self.fps as f64;
        let mut last: Option<Rgb> = None;
        while !self.stop.load(Ordering::Relaxed) {
            let t0 = mono();
            if let Some(img) = self.grab() {
                let same = last.as_ref().map_or(false, |l| l.w == img.w && l.data == img.data);
                let mut f = self.frames.lock();
                let kept = if same { f.back().map(|b| b.1.clone()) } else { None }; // unchanged screen: kept once
                drop(f);
                if let Some(jpg) = kept.or_else(|| encode(&img).map(Arc::new)) {
                    f = self.frames.lock();
                    f.push_back((now(), jpg, img.w, img.h));
                    while f.front().map_or(false, |x| x.0 < now() - self.keep_s) {
                        f.pop_front();
                    }
                }
                last = Some(img);
            }
            sleep(gap - (mono() - t0));
        }
        self.running.store(false, Ordering::Relaxed);
        self.free();
    }

    /// Free the buffer once nothing needs it; it's most of the memory.
    fn free(&self) {
        if self.stop.load(Ordering::Relaxed) && self.saves.load(Ordering::Relaxed) == 0 {
            let mut f = self.frames.lock();
            f.clear();
            f.shrink_to_fit();
        }
    }

    /// PNG of the last frame at least SHOT_S before `at`, or None.
    pub fn shot(&self, at: f64) -> Option<Vec<u8>> {
        let jpg = self.frames.lock().iter().rev().find(|f| f.0 <= at - SHOT_S).map(|f| f.1.clone())?;
        Rgb::decode(&jpg)?.png()
    }

    /// Save the buffer after AFTER_S more seconds (or press the clip key), then done(path, "" for the key; None if it failed).
    pub fn clip(self: &Arc<Self>, label: String, done: impl FnOnce(Option<PathBuf>) + Send + 'static) {
        let me = self.clone();
        if let Some(keys) = self.keys.clone() {
            std::thread::spawn(move || match press_keys(&keys) {
                Ok(()) => {
                    (me.say)(&format!("clip_key_pressed keys=\"{keys}\""));
                    done(Some(PathBuf::new()));
                }
                Err(e) => {
                    (me.say)(&format!("ERROR clip_key_failed keys=\"{keys}\" msg=\"{e}\""));
                    done(None);
                }
            });
            return;
        }
        self.saves.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            sleep(AFTER_S);
            let frames: Vec<Frame> = me.frames.lock().iter().cloned().collect();
            me.saves.fetch_sub(1, Ordering::Relaxed);
            me.free();
            done(match me.save(&label, &frames) {
                Ok(p) => p,
                Err(e) => {
                    (me.say)(&format!("ERROR clip_failed label=\"{label}\" msg=\"{e}\""));
                    None
                }
            });
        });
    }

    fn save(&self, label: &str, frames: &[Frame]) -> std::io::Result<Option<PathBuf>> {
        let (Some(first), Some(last)) = (frames.first(), frames.last()) else { return Ok(None) };
        if frames.len() < 2 {
            return Ok(None);
        }
        std::fs::create_dir_all(clip_dir())?;
        let c = local(now());
        let name = re!(r"[^\w\- ]").replace_all(label, "").trim().replace(' ', "_");
        let name = if name.is_empty() { "aura".to_string() } else { name };
        let stamp = format!("{:04}{:02}{:02}_{:02}{:02}{:02}", c.0, c.1, c.2, c.3, c.4, c.5);
        let path = clip_dir().join(format!("{stamp}_{name}.avi"));
        let mut avi = crate::avi::Avi::create(&path)?;
        for f in frames.iter().filter(|f| (f.2, f.3) == (first.2, first.3)) {
            avi.frame(&f.1)?;
        }
        avi.finish(first.2, first.3, ((frames.len() - 1) as f64 / (last.0 - first.0).max(0.1)).max(1.0))?;
        Ok(Some(path))
    }
}
