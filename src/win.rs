//! Windows calls: processes, windows, DPI, registry, clipboard, admin.
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// A window handle as a number, so it can cross threads.
pub type Hwnd = isize;

#[inline]
pub fn h(w: Hwnd) -> HWND {
    w as HWND
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn from_wide(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn open(pid: u32, access: u32) -> Option<Handle> {
    let p = unsafe { OpenProcess(access, 0, pid) };
    if p.is_null() { None } else { Some(Handle(p)) }
}

// ---------------------------------------------------------------- processes
#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    /// exe name, lower case
    pub name: String,
}

pub fn processes() -> Vec<Proc> {
    let mut out = Vec::new();
    unsafe {
        let snap = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
        if snap.0 == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap.0, &mut e);
        while more != 0 {
            out.push(Proc { pid: e.th32ProcessID, parent: e.th32ParentProcessID, name: from_wide(&e.szExeFile).to_lowercase() });
            more = Process32NextW(snap.0, &mut e);
        }
    }
    out
}

pub fn proc_name(pid: u32) -> Option<String> {
    proc_path(pid).and_then(|p| p.rsplit('\\').next().map(|n| n.to_lowercase()))
}

pub fn proc_path(pid: u32) -> Option<String> {
    let p = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(p.0, 0, buf.as_mut_ptr(), &mut n) };
    if ok == 0 { None } else { Some(from_wide(&buf[..n as usize])) }
}

/// Start time in epoch seconds; None once the process is gone.
pub fn proc_started(pid: u32) -> Option<f64> {
    let p = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let mut code = 0;
        if GetExitCodeProcess(p.0, &mut code) != 0 && code != STILL_ACTIVE as u32 {
            return None;
        }
        let mut t: [FILETIME; 4] = std::mem::zeroed();
        let q = t.as_mut_ptr();
        if GetProcessTimes(p.0, q, q.add(1), q.add(2), q.add(3)) == 0 {
            return None;
        }
        let ticks = (t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64;
        Some(ticks as f64 / 1e7 - 11644473600.0)
    }
}

pub fn alive(pid: u32) -> bool {
    proc_started(pid).is_some()
}

pub fn kill(pid: u32) -> bool {
    open(pid, PROCESS_TERMINATE).map_or(false, |p| unsafe { TerminateProcess(p.0, 1) != 0 })
}

pub fn session_of(pid: u32) -> Option<u32> {
    let mut s = 0;
    if unsafe { ProcessIdToSessionId(pid, &mut s) } == 0 { None } else { Some(s) }
}

/// Is this pid in our Windows session? Remote desktop and other accounts share the process list.
pub fn mine(pid: u32) -> bool {
    session_of(pid).is_some() && session_of(pid) == session_of(std::process::id())
}

/// The user a process runs as, as raw SID bytes.
pub fn proc_user(pid: u32) -> Option<Vec<u8>> {
    let p = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let mut t = null_mut();
        if OpenProcessToken(p.0, TOKEN_QUERY, &mut t) == 0 {
            return None;
        }
        let t = Handle(t);
        let mut n = 0;
        GetTokenInformation(t.0, TokenUser, null_mut(), 0, &mut n);
        let mut buf = vec![0u64; (n as usize).div_ceil(8)];
        if n == 0 || GetTokenInformation(t.0, TokenUser, buf.as_mut_ptr().cast(), n, &mut n) == 0 {
            return None;
        }
        let sid = (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid;
        let len = GetLengthSid(sid) as usize;
        Some(std::slice::from_raw_parts(sid as *const u8, len).to_vec())
    }
}

/// Some(true) if elevated, None if it can't be told.
pub fn elevated(pid: u32) -> Option<bool> {
    let p = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let mut t = null_mut();
        if OpenProcessToken(p.0, TOKEN_QUERY, &mut t) == 0 {
            return if GetLastError() == ERROR_ACCESS_DENIED { Some(true) } else { None };
        }
        let t = Handle(t);
        let (mut v, mut n) = (0u32, 0);
        if GetTokenInformation(t.0, TokenElevation, (&mut v as *mut u32).cast(), 4, &mut n) == 0 {
            return None;
        }
        Some(v != 0)
    }
}

pub fn is_admin() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(p: HANDLE, class: u32, info: *mut core::ffi::c_void, len: u32, got: *mut u32) -> i32;
    pub fn NtSuspendProcess(p: HANDLE) -> i32;
    pub fn NtResumeProcess(p: HANDLE) -> i32;
}

/// A process's command line.
pub fn cmdline(pid: u32) -> Option<String> {
    let p = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let mut buf = vec![0u64; 8192];
        let mut n = 0;
        if NtQueryInformationProcess(p.0, 60, buf.as_mut_ptr().cast(), 65536, &mut n) < 0 {
            return None;
        }
        // UNICODE_STRING { len: u16, max: u16, buf: *u16 } then the text
        let len = *(buf.as_ptr() as *const u16) as usize / 2;
        let at = *((buf.as_ptr() as *const u8).add(8) as *const *const u16);
        if at.is_null() || len > 32000 {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(at, len)))
    }
}

/// Open a process for `f`, closed after.
pub fn with_process<T>(pid: u32, access: u32, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
    open(pid, access).map(|p| f(p.0))
}

/// Give idle memory pages of a process back to Windows.
pub fn trim(pid: u32) -> bool {
    use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    with_process(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA, |p| unsafe { K32EmptyWorkingSet(p) != 0 })
        .unwrap_or(false)
}

/// Working set in bytes.
pub fn memory(pid: u32) -> u64 {
    use windows_sys::Win32::System::ProcessStatus::*;
    with_process(pid, PROCESS_QUERY_LIMITED_INFORMATION, |p| unsafe {
        let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(p, &mut m, m.cb) == 0 { 0 } else { m.WorkingSetSize as u64 }
    })
    .unwrap_or(0)
}

// ---------------------------------------------------------------- windows
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub hwnd: Hwnd,
    pub pid: u32,
    pub class: String,
    pub title: String,
    pub visible: bool,
    pub w: i32,
    pub h: i32,
}

unsafe extern "system" fn collect(w: HWND, out: LPARAM) -> BOOL {
    (*(out as *mut Vec<Hwnd>)).push(w as Hwnd);
    1
}

/// Every top-level window's handle.
pub fn handles() -> Vec<Hwnd> {
    let mut out: Vec<Hwnd> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut out as *mut _ as LPARAM) };
    out
}

pub fn pid_of(w: Hwnd) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h(w), &mut pid) };
    pid
}

pub fn title(w: Hwnd) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(h(w), b.as_mut_ptr(), 512) };
    from_wide(&b[..n.max(0) as usize])
}

pub fn class(w: Hwnd) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetClassNameW(h(w), b.as_mut_ptr(), 256) };
    from_wide(&b[..n.max(0) as usize])
}

pub fn rect(w: Hwnd) -> RECT {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetWindowRect(h(w), &mut r) };
    r
}

pub fn window(w: Hwnd) -> Win {
    let r = in_dpi(REAL, || rect(w));
    Win {
        hwnd: w,
        pid: pid_of(w),
        class: class(w),
        title: title(w),
        visible: unsafe { IsWindowVisible(h(w)) != 0 },
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

pub fn windows() -> Vec<Win> {
    handles().into_iter().map(window).collect()
}

pub fn is_window(w: Hwnd) -> bool {
    unsafe { IsWindow(h(w)) != 0 }
}

pub fn minimised(w: Hwnd) -> bool {
    unsafe { IsIconic(h(w)) != 0 }
}

pub fn foreground() -> Hwnd {
    unsafe { GetForegroundWindow() as Hwnd }
}

/// Per-monitor v2: real pixels.
pub const REAL: isize = -4;

/// Run f with this thread in a DPI context (REAL or a window's own).
pub fn in_dpi<T>(context: isize, f: impl FnOnce() -> T) -> T {
    unsafe {
        let mut old = SetThreadDpiAwarenessContext(context as DPI_AWARENESS_CONTEXT);
        if old.is_null() && context == REAL {
            old = SetThreadDpiAwarenessContext(-3isize as DPI_AWARENESS_CONTEXT);
        }
        let out = f();
        if !old.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        out
    }
}

/// The DPI context a window lays itself out in.
pub fn window_context(w: Hwnd) -> isize {
    unsafe { GetWindowDpiAwarenessContext(h(w)) as isize }
}

/// Display scale a window draws at (1 if Windows stretches it).
pub fn dpi(w: Hwnd) -> f64 {
    let d = unsafe { GetDpiForWindow(h(w)) };
    if d == 0 { 1.0 } else { d as f64 / 96.0 }
}

pub fn awareness(w: Option<Hwnd>) -> &'static str {
    unsafe {
        let c = match w {
            Some(w) => GetWindowDpiAwarenessContext(h(w)),
            None => GetThreadDpiAwarenessContext(),
        };
        if AreDpiAwarenessContextsEqual(c, REAL as DPI_AWARENESS_CONTEXT) != 0 {
            return "per monitor v2";
        }
        match GetAwarenessFromDpiAwarenessContext(c) {
            0 => "DPI unaware",
            1 => "system DPI aware",
            2 => "per monitor",
            _ => "?",
        }
    }
}

pub fn dpi_aware() {
    unsafe { SetProcessDpiAwarenessContext(REAL as DPI_AWARENESS_CONTEXT) };
}

/// Client (width, height) in the current DPI context.
pub fn client_size(w: Hwnd) -> (i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(h(w), &mut r) };
    (r.right - r.left, r.bottom - r.top)
}

pub fn metric(i: i32) -> i32 {
    unsafe { GetSystemMetrics(i) }
}

pub fn message_box(title: &str, text: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), flags) }
}

/// Open a link, file or folder the normal Windows way.
pub fn shell_open(target: &str) -> std::io::Result<()> {
    shell_run("open", target, "", 1)
}

pub fn shell_run(verb: &str, file: &str, args: &str, show: i32) -> std::io::Result<()> {
    let r = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            null_mut(), wide(verb).as_ptr(), wide(file).as_ptr(),
            if args.is_empty() { null() } else { wide(args).as_ptr() }, null(), show,
        )
    } as isize;
    if r > 32 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(if r == 5 { 1223 } else { r as i32 })) }
}

// ---------------------------------------------------------------- registry
pub mod reg {
    use super::{from_wide, wide};
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::*;

    pub const USER: isize = 0x80000001u32 as i32 as isize; // HKEY_CURRENT_USER
    pub const MACHINE: isize = 0x80000002u32 as i32 as isize; // HKEY_LOCAL_MACHINE

    fn raw(hive: isize, key: &str, name: &str, want: u32) -> Option<Vec<u8>> {
        unsafe {
            let (k, v) = (wide(key), wide(name));
            let mut n = 0;
            if RegGetValueW(hive as HKEY, k.as_ptr(), v.as_ptr(), want, null_mut(), null_mut(), &mut n) != 0 {
                return None;
            }
            let mut buf = vec![0u8; n as usize + 2];
            n = buf.len() as u32;
            if RegGetValueW(hive as HKEY, k.as_ptr(), v.as_ptr(), want, null_mut(), buf.as_mut_ptr().cast(), &mut n) != 0 {
                return None;
            }
            buf.truncate(n as usize);
            Some(buf)
        }
    }
    pub fn text(hive: isize, key: &str, name: &str) -> Option<String> {
        let b = raw(hive, key, name, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ)?;
        Some(from_wide(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
    }
}
