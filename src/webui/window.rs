//! The window around the page, as its own process: LacusMakro.exe --webui-window <url> <app pid>.
use crate::log::APP_DIR;
use crate::{discord, net, win};
use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::{IconExtWindows, WindowExtWindows};
use tao::window::{Icon, Theme, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

enum Ev {
    PickAhk,
    Leave,
}

/// window.lacus.pickAhk() for the page. Each click also lets the app's own windows come to the front.
const SCRIPT: &str = r#"
(() => {
  let done = null;
  window.lacus = {
    pickAhk: () => new Promise(r => { done = r; window.ipc.postMessage('ahk'); }),
    picked: path => { const d = done; done = null; if (d) d(path); },
  };
  addEventListener('pointerdown', () => window.ipc.postMessage('focus'), true);
})();
"#;

/// The page's X: stops a run, else ends the app. False keeps the window open.
fn may_close(url: &str) -> bool {
    let Some((base, token)) = url.split_once("/?t=") else { return true };
    let r = net::AGENT.post(&format!("{base}/api/do")).set("X-Token", token).send_json(json!({"action": "close"}));
    let got = r.ok().and_then(|r| r.into_json::<Value>().ok());
    got.map_or(true, |v| v["result"] != "stopping") // no answer: the app is gone already
}

/// Windows' own open-file box; "" when cancelled.
fn pick_ahk(owner: isize) -> String {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let filter = win::wide("AutoHotkey script (*.ahk)\0*.ahk\0All files (*.*)\0*.*\0");
    let mut file = [0u16; 1024];
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = win::h(owner);
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = file.as_mut_ptr();
        o.nMaxFile = file.len() as u32;
        o.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetOpenFileNameW(&mut o) == 0 {
            return String::new();
        }
    }
    win::from_wide(&file)
}

fn when_app_dies(pid: u32) {
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE};
    unsafe {
        let h = OpenProcess(0x0010_0000, 0, pid); // SYNCHRONIZE
        if !h.is_null() {
            WaitForSingleObject(h, INFINITE);
        }
    }
    std::process::exit(0);
}

/// Runs until the window is closed. Exit code 3: no WebView2 on this PC.
pub fn main(url: String, pid: u32) -> ! {
    if wry::webview_version().is_err() {
        std::process::exit(3);
    }
    std::thread::spawn(move || when_app_dies(pid));
    let events = EventLoopBuilder::<Ev>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(discord::NAME)
        .with_inner_size(LogicalSize::new(1140.0, 760.0))
        .with_min_inner_size(LogicalSize::new(900.0, 560.0))
        .with_theme(Some(Theme::Dark))
        .with_background_color((0x07, 0x0A, 0x05, 0xFF))
        .with_window_icon(Icon::from_resource(1, None).ok())
        .build(&events);
    let Ok(window) = window else { std::process::exit(3) };
    let hwnd = window.hwnd() as isize;
    unsafe {
        let on = 1i32;
        let on: *const i32 = &on;
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(win::h(hwnd), 20, on.cast(), 4); // dark title bar
    }

    let (home, tell) = (url.split("/?t=").next().unwrap_or("").to_string() + "/", events.create_proxy());
    let mut data = WebContext::new(Some(APP_DIR.join("webview")));
    let view = WebViewBuilder::with_web_context(&mut data)
        .with_url(url.as_str())
        .with_incognito(true)
        .with_background_color((0x07, 0x0A, 0x05, 0xFF))
        .with_initialization_script(SCRIPT)
        .with_navigation_handler(move |to| to.starts_with(&home)) // only ever our own page
        .with_new_window_req_handler(|_| false)
        .with_ipc_handler(move |m| match m.body().as_str() {
            "ahk" => {
                let _ = tell.send_event(Ev::PickAhk);
            }
            "focus" => unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
            },
            _ => {}
        })
        .build(&window);
    let Ok(view) = view else { std::process::exit(3) };

    let tell = events.create_proxy();
    let mut asking = false;
    events.run(move |e, _, flow| {
        *flow = ControlFlow::Wait;
        match e {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                let (url, tell) = (url.clone(), tell.clone());
                std::thread::spawn(move || {
                    if may_close(&url) {
                        let _ = tell.send_event(Ev::Leave);
                    }
                });
            }
            Event::UserEvent(Ev::PickAhk) if !asking => {
                asking = true;
                let path = pick_ahk(hwnd);
                asking = false;
                let _ = view.evaluate_script(&format!("window.lacus.picked({})", json!(path)));
            }
            Event::UserEvent(Ev::Leave) => *flow = ControlFlow::Exit,
            _ => {}
        }
    })
}
