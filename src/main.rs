#![recursion_limit = "512"]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[macro_use]
mod util;
#[macro_use]
mod log;
mod accounts;
mod app;
mod autocorrect;
mod avi;
mod biomes;
mod bot;
mod bugreport;
mod cfg;
mod chalice;
mod clipper;
mod crafter;
mod craftpath;
mod difflib;
mod digits;
mod discord;
mod eden;
mod equip;
mod fischl;
mod fishing;
mod fishing_paths;
mod game;
mod grail;
mod img;
mod input;
mod labels;
mod legacy;
mod logs;
mod memmatch;
mod merchant;
mod merchant_cache;
mod net;
mod ocr;
mod points;
mod potions;
mod questboard;
mod run;
mod scope;
mod selector;
mod sight;
mod stats;
mod turns;
mod ui;
mod update;
mod webui;
mod win;
mod zip;

use crate::util::now;

const BUSY: u32 = 183; // ERROR_ALREADY_EXISTS

/// Why this copy may not run, or None. One per session, one per Windows account (they share the logs).
fn only_one() -> Option<&'static str> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let held = |name: &str| {
        let name = win::wide(name); // lives past GetLastError, freeing it could change the answer
        unsafe {
            CreateMutexW(std::ptr::null(), 0, name.as_ptr()); // kept until the program ends
            GetLastError() == BUSY
        }
    };
    if held(r"Local\LacusMakro") {
        return Some("Lacus Makro is already open.");
    }
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let user = format!("{}.{}", env("USERDOMAIN"), env("USERNAME"));
    let user: String = user.chars().map(|c| if c.is_alphanumeric() || "_.-".contains(c) { c } else { '_' }).collect();
    held(&format!(r"Global\LacusMakro-{user}")).then_some(
        "Lacus Makro is already running for this Windows account in another session (another RDP).\n\nTwo macros on one \
         account share Roblox's logs and the settings, so each RDP needs its own Windows account.",
    )
}

/// Opened inside a zip: Windows deletes that folder while the program runs.
fn in_temp() -> bool {
    let low = |p: std::path::PathBuf| p.to_string_lossy().to_lowercase();
    let exe = std::env::current_exe().map(low).unwrap_or_default();
    exe.starts_with(&low(std::env::temp_dir()))
}

/// Panics go to crash.txt: there is no console.
fn keep_crashes() {
    std::panic::set_hook(Box::new(|p| {
        use std::io::Write;
        let _ = std::fs::create_dir_all(&*log::APP_DIR);
        let path = log::APP_DIR.join("crash.txt");
        let big = std::fs::metadata(&path).map_or(false, |m| m.len() > 1 << 20);
        let f = std::fs::OpenOptions::new().create(true).append(!big).write(true).truncate(big).open(path);
        if let Ok(mut f) = f {
            let _ = writeln!(f, "{} v{} {p}", util::stamp(now()), discord::VERSION);
        }
    }));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, url, pid] = args.as_slice() {
        if mode == "--webui-window" {
            webui::window::main(url.clone(), pid.parse().unwrap_or(0));
        }
    }
    win::dpi_aware();
    keep_crashes();
    if let [mode, pid] = args.as_slice() {
        if mode == update::ARG {
            update::after(pid.parse().unwrap_or(0));
        }
    }
    if let Some(why) = only_one() {
        win::message_box(discord::NAME, why, 0x40);
        return;
    }
    if !cfg!(debug_assertions) && in_temp() {
        let why = "Lacus Makro was opened straight from the download, so it runs from a temporary folder that Windows \
                   clears.\n\nUnzip it first (right-click the zip > Extract All), then open LacusMakro.exe from the new folder.";
        win::message_box(discord::NAME, why, 0x40);
        return;
    }
    app::init();
    note!("app", "started {}", app::device_line());
    bot::restart();
    update::watch();
    webui::run()
}
