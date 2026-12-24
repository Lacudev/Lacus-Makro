//! Small web helpers: one shared HTTP agent, dates, url quoting.
use crate::util::timegm;
use std::sync::LazyLock;
use std::time::Duration;

pub static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    let mut b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(30)).user_agent("LacusMakro");
    if let Ok(tls) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(tls));
    }
    b.build()
});

/// A failed call in a few words, never with the address in it (webhook links are secrets).
pub fn why(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(t) => match t.kind() {
            ureq::ErrorKind::Dns => "the server was not found (no internet?)".into(),
            ureq::ErrorKind::ConnectionFailed => "no connection".into(),
            ureq::ErrorKind::Io => "the connection broke or timed out".into(),
            k => format!("{k:?}"),
        },
    }
}

/// A web server's Date header as epoch seconds.
pub fn head_date(url: &str) -> Result<f64, String> {
    let r = AGENT.head(url).timeout(Duration::from_secs(10)).call().map_err(|e| why(&e))?;
    r.header("Date").and_then(http_date).ok_or_else(|| "no date in the answer".into())
}

/// "Sun, 06 Nov 1994 08:49:37 GMT"
pub fn http_date(s: &str) -> Option<f64> {
    let m = crate::re!(r"(\d{1,2}) (\w{3}) (\d{4}) (\d{2}):(\d{2}):(\d{2})").captures(s)?;
    let mon = "JanFebMarAprMayJunJulAugSepOctNovDec".find(&m[2])? as u32 / 3 + 1;
    let n = |i: usize| m[i].parse::<u32>().ok();
    Some(timegm(m[3].parse().ok()?, mon, n(1)?, n(4)?, n(5)?, n(6)?) as f64)
}

pub fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%' && i + 2 < b.len()).then(|| std::str::from_utf8(&b[i + 1..i + 3]).ok()).flatten();
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn quote(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// n random bytes from Windows as hex (page token, form boundary).
pub fn token(n: usize) -> String {
    let mut b = vec![0u8; n];
    unsafe {
        windows_sys::Win32::Security::Cryptography::BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), n as u32, 2);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}
