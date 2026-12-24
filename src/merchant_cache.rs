//! Merchant detection: watch rbx-storage.db for a merchant's animation being used.
use crate::log::local_dir;
use crate::logs::mtime;
use crate::util::{mono, now};
use rusqlite::{params_from_iter, types::Value as Sql, Connection, OpenFlags};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Keys per merchant.
pub type Keys = BTreeMap<String, BTreeSet<String>>;

fn keys_of(rows: [(&str, &str); 3]) -> Keys {
    rows.into_iter().map(|(n, k)| (n.to_string(), BTreeSet::from([k.to_string()]))).collect()
}
/// Learned addresses per merchant.
pub fn addresses() -> Keys {
    keys_of([("Mari", "e19e08c3454fe2d8fac8d447434a7c16"), ("Jester", "7a41a0002e8294562cd0ac3048386152"),
             ("Rin", "6a3e15a8e4d909486bc445bdb8fe4996")])
}
/// Cache keys per merchant.
pub fn files() -> Keys {
    keys_of([("Mari", "3322c570efc137a477a1e2f04bb39fe7"), ("Jester", "1fc3405b9963491cf03fd7b5f89b801b"),
             ("Rin", "25f70ebc3654f26af69047a7d941c859")])
}
/// Old block files: only given back.
pub const OLD_FILES: [&str; 2] = ["741269bab3f96bb43876567e4cd50ac1", "a8e0b2c3883e429349fa4130714abf8c"];

fn beside(path: &Path, tail: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(tail);
    s.into()
}

/// This account's rbx-storage.db (normal or Store Roblox), the newest if there are several.
pub fn db_path() -> Option<PathBuf> {
    let local = local_dir();
    let mut found = vec![local.join("Roblox").join("rbx-storage.db")];
    for e in std::fs::read_dir(local.join("Packages")).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().to_uppercase().starts_with("ROBLOXCORPORATION.ROBLOX") {
            found.push(e.path().join(r"LocalCache\Local\Roblox\rbx-storage.db"));
            found.push(e.path().join(r"LocalState\rbx-storage.db"));
        }
    }
    let changed = |p: &PathBuf| mtime(p).max(mtime(&beside(p, "-wal")));
    found.into_iter().filter(|p| p.is_file()).max_by(|a, b| changed(a).total_cmp(&changed(b)))
}

/// The cache files this Windows user can't open.
pub fn unreadable(path: &Path) -> Vec<String> {
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|t| {
            let f = beside(path, t);
            match std::fs::File::open(&f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Some(format!("{} ({:?})", f.file_name()?.to_string_lossy(), e.kind()))
                }
                _ => None,
            }
        })
        .collect()
}

type Q<T> = rusqlite::Result<T>;

fn open(path: &Path, write: bool) -> Q<Connection> {
    // never creates a db
    let flags = if write { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
    let con = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    con.busy_timeout(Duration::from_secs(if write { 5 } else { 2 }))?;
    Ok(con)
}

/// (address, atime ms) of asset rows used after since_ms.
pub fn touched(since_ms: i64, path: &Path) -> Q<Vec<(String, i64)>> {
    let con = open(path, false)?;
    // +category makes sqlite use the atime index
    let mut st = con.prepare("SELECT content, atime FROM files WHERE +category = 11 AND atime > ?")?;
    let mut rows = st.query([since_ms])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let Ok(content) = r.get_ref(0)?.as_bytes_or_null().map(|b| b.unwrap_or(&[]).to_vec()) else { continue };
        let text = String::from_utf8_lossy(&content);
        if let Some(m) = re!(r"/(?:v\d+/)?sc\d+/([0-9a-f]{32})").captures(&text) {
            out.push((m[1].to_string(), r.get(1)?));
        }
    }
    Ok(out)
}

/// XXH32 with Roblox's cache seed.
fn xxh32(data: &[u8]) -> u32 {
    const P: [u32; 5] = [0x9E3779B1, 0x85EBCA77, 0xC2B2AE3D, 0x27D4EB2F, 0x165667B1];
    let seed: u32 = 0x00C4E564;
    let lane = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let (blocks, mut h) = (data.chunks_exact(16), seed.wrapping_add(P[4]));
    let rest = blocks.remainder();
    if data.len() >= 16 {
        let mut v = [seed.wrapping_add(P[0]).wrapping_add(P[1]), seed.wrapping_add(P[1]), seed, seed.wrapping_sub(P[0])];
        for b in blocks {
            for (k, v) in v.iter_mut().enumerate() {
                *v = v.wrapping_add(lane(&b[k * 4..]).wrapping_mul(P[1])).rotate_left(13).wrapping_mul(P[0]);
            }
        }
        h = v[0].rotate_left(1).wrapping_add(v[1].rotate_left(7)).wrapping_add(v[2].rotate_left(12)).wrapping_add(v[3].rotate_left(18));
    }
    h = h.wrapping_add(data.len() as u32);
    let words = rest.chunks_exact(4);
    let tail = words.remainder();
    for w in words {
        h = h.wrapping_add(lane(w).wrapping_mul(P[2])).rotate_left(17).wrapping_mul(P[3]);
    }
    for b in tail {
        h = h.wrapping_add((*b as u32).wrapping_mul(P[4])).rotate_left(11).wrapping_mul(P[0]);
    }
    h = (h ^ (h >> 15)).wrapping_mul(P[1]);
    h = (h ^ (h >> 13)).wrapping_mul(P[2]);
    h ^ (h >> 16)
}

/// Valid cache record, but not an animation: it fails to load. The text is MMacro's own, so records it left behind
/// are recognised too.
fn blocked() -> Vec<u8> {
    let body = b"MMacro: this merchant animation is blocked so every visit is seen\n";
    let mut out = b"RBXH".to_vec();
    out.extend([2u32, 0].iter().flat_map(|v| v.to_le_bytes()));
    out.push(0);
    out.extend([200, 0, 0, body.len() as u32, xxh32(body), 0].iter().flat_map(|v| v.to_le_bytes()));
    out.extend_from_slice(body);
    out
}

fn unhex(k: &str) -> Vec<u8> {
    (0..k.len() / 2).filter_map(|i| u8::from_str_radix(&k[2 * i..2 * i + 2], 16).ok()).collect()
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}
fn args(keys: &BTreeSet<String>) -> (String, Vec<Sql>) {
    let mut v = vec![Sql::Blob(blocked())];
    v.extend(keys.iter().map(|k| Sql::Blob(unhex(k))));
    (vec!["?"; keys.len()].join(","), v)
}

/// key -> (last used atime ms, does it hold our block record).
pub fn reads(keys: &BTreeSet<String>, path: &Path) -> Q<HashMap<String, (i64, bool)>> {
    if keys.is_empty() || !path.exists() {
        return Ok(HashMap::new());
    }
    let con = open(path, false)?;
    let (marks, v) = args(keys);
    let mut st = con.prepare(&format!("SELECT id, atime, content = ? FROM files WHERE id IN ({marks})"))?;
    let rows = st.query_map(params_from_iter(v), |r| {
        Ok((hex(r.get_ref(0)?.as_blob().unwrap_or(&[])), (r.get(1)?, r.get::<_, Option<bool>>(2)?.unwrap_or(false))))
    })?;
    rows.collect()
}

/// Swap these files for the block record. Returns key -> last real read in ms, or None if it wasn't cached.
pub fn block(keys: &BTreeSet<String>, path: &Path) -> Q<HashMap<String, Option<i64>>> {
    let mut wrote = HashMap::new();
    if keys.is_empty() || !path.exists() {
        return Ok(wrote);
    }
    let was = reads(keys, path)?;
    let todo: Vec<&String> = keys.iter().filter(|k| !was.get(*k).map_or(false, |r| r.1)).collect();
    if todo.is_empty() {
        return Ok(wrote);
    }
    let (con, rec) = (open(path, true)?, blocked());
    for key in todo {
        let k = unhex(key);
        // keep its atime: a later stamp means Roblox read it
        let n = con.execute("UPDATE files SET content = ?1, size = ?2 WHERE id = ?3 AND category = 10", (&rec, rec.len() as i64, &k))?;
        if n > 0 {
            wrote.insert(key.clone(), was.get(key).map(|r| r.0));
        } else if !was.contains_key(key) {
            let t = (now() * 1000.0) as i64;
            con.execute("INSERT INTO files (id, content, size, hits, atime, category, score, ttl) VALUES (?1, ?2, ?3, 0, ?4, 10, ?4, 0)",
                        (&k, &rec, rec.len() as i64, t))?;
            wrote.insert(key.clone(), None);
        } else {
            continue; // other row kind, leave it
        }
        // drop the old disk file; the row holds it now
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_file(dir.join("rbx-storage").join(&key[..2]).join(key));
        }
    }
    Ok(wrote)
}

/// Remove our block records (Roblox re-downloads the real ones). Returns how many.
pub fn unblock(keys: &BTreeSet<String>, path: &Path) -> Q<usize> {
    if keys.is_empty() || !path.exists() {
        return Ok(0);
    }
    let (marks, v) = args(keys);
    open(path, true)?.execute(&format!("DELETE FROM files WHERE content = ? AND id IN ({marks})"), params_from_iter(v))
}

/// Watches the cache for merchants that just came.
#[derive(Default)]
pub struct Tracker {
    found: Option<PathBuf>,
    found_at: f64,
    since: i64,
    /// blocked key -> when Roblox last read it
    file_read: HashMap<String, i64>,
    pub ours: BTreeSet<String>,
}

impl Tracker {
    pub fn new() -> Self {
        Self { since: (now() * 1000.0) as i64, ..Default::default() }
    }
    pub fn cache(&mut self) -> Option<PathBuf> {
        if mono() - self.found_at > 60.0 || !self.found.as_ref().map_or(false, |p| p.is_file()) {
            self.found = db_path();
            self.found_at = mono();
        }
        self.found.clone()
    }
    /// Just written, so their next stamp is a baseline, not a visit.
    pub fn forget<'a>(&mut self, keys: impl IntoIterator<Item = &'a String>) {
        for k in keys {
            self.file_read.remove(k);
        }
    }
    /// Merchants seen since the last look, by learned address or by a blocked file read again.
    pub fn poll(&mut self, known: &Keys, files: &Keys) -> Q<Vec<String>> {
        let Some(path) = self.cache() else { return Ok(Vec::new()) };
        let rows = touched(self.since, &path)?;
        let read = reads(&files.values().flatten().cloned().collect(), &path)?;
        let mut came = BTreeSet::new();
        let ahead = (now() * 1000.0) as i64 + 60000; // stamped while the PC clock ran ahead: would hide every later visit
        let mut add = |set: &Keys, key: &String| came.extend(set.iter().filter(|(_, k)| k.contains(key)).map(|(n, _)| n.clone()));
        for (address, atime) in rows.iter().filter(|r| r.1 <= ahead) {
            self.since = self.since.max(*atime);
            add(known, address);
        }
        for (key, (atime, _)) in &read {
            if self.file_read.get(key).map_or(false, |t| atime > t) {
                add(files, key);
            }
            self.file_read.insert(key.clone(), *atime);
        }
        self.ours = read.into_iter().filter(|r| r.1 .1).map(|r| r.0).collect();
        Ok(came.into_iter().collect())
    }
}
