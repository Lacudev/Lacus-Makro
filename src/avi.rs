//! A Motion-JPEG .avi from JPEG frames: nothing to re-encode, so saving a clip costs next to no CPU.
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

pub struct Avi {
    f: std::io::BufWriter<std::fs::File>,
    index: Vec<(u32, u32)>, // offset inside movi, size
    at: u32,
}

const HEAD: u32 = 224; // everything before the first frame

fn put(b: &mut Vec<u8>, tag: &[u8; 4]) {
    b.extend_from_slice(tag);
}
fn n(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}

fn header(w: u32, h: u32, fps: f64, frames: u32, biggest: u32, movi: u32, whole: u32) -> Vec<u8> {
    let b = &mut Vec::with_capacity(HEAD as usize);
    put(b, b"RIFF");
    n(b, whole - 8);
    put(b, b"AVI ");
    put(b, b"LIST");
    n(b, 192);
    put(b, b"hdrl");
    put(b, b"avih");
    n(b, 56);
    n(b, (1e6 / fps) as u32);
    n(b, (biggest as f64 * fps) as u32);
    n(b, 0);
    n(b, 0x10); // has an index
    n(b, frames);
    for v in [0, 1, biggest, w, h, 0, 0, 0, 0] {
        n(b, v);
    }
    put(b, b"LIST");
    n(b, 116);
    put(b, b"strl");
    put(b, b"strh");
    n(b, 56);
    put(b, b"vids");
    put(b, b"MJPG");
    for v in [0, 0, 0, 1000, (fps * 1000.0) as u32, 0, frames, biggest, u32::MAX, 0] {
        n(b, v);
    }
    n(b, 0);
    n(b, w | h << 16);
    put(b, b"strf");
    n(b, 40);
    n(b, 40);
    n(b, w);
    n(b, h);
    n(b, 1 | 24 << 16);
    put(b, b"MJPG");
    for v in [w * h * 3, 0, 0, 0, 0] {
        n(b, v);
    }
    put(b, b"LIST");
    n(b, movi + 4);
    put(b, b"movi");
    std::mem::take(b)
}

impl Avi {
    pub fn create(path: &Path) -> std::io::Result<Avi> {
        let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
        f.write_all(&[0; HEAD as usize])?;
        Ok(Avi { f, index: Vec::new(), at: 4 })
    }

    pub fn frame(&mut self, jpg: &[u8]) -> std::io::Result<()> {
        if self.at as u64 + jpg.len() as u64 > 1_900_000_000 {
            return Ok(()); // an .avi holds 2 GB
        }
        self.f.write_all(b"00dc")?;
        self.f.write_all(&(jpg.len() as u32).to_le_bytes())?;
        self.f.write_all(jpg)?;
        let pad = jpg.len() as u32 & 1;
        if pad == 1 {
            self.f.write_all(&[0])?;
        }
        self.index.push((self.at, jpg.len() as u32));
        self.at += 8 + jpg.len() as u32 + pad;
        Ok(())
    }

    pub fn finish(mut self, w: usize, h: usize, fps: f64) -> std::io::Result<()> {
        let mut idx = Vec::with_capacity(self.index.len() * 16 + 8);
        put(&mut idx, b"idx1");
        n(&mut idx, self.index.len() as u32 * 16);
        for (at, size) in &self.index {
            put(&mut idx, b"00dc");
            for v in [0x10, *at, *size] {
                n(&mut idx, v);
            }
        }
        self.f.write_all(&idx)?;
        let movi = self.at - 4;
        let biggest = self.index.iter().map(|i| i.1).max().unwrap_or(0);
        let head = header(w as u32, h as u32, fps, self.index.len() as u32, biggest, movi, HEAD + movi + idx.len() as u32);
        debug_assert_eq!(head.len(), HEAD as usize);
        self.f.seek(SeekFrom::Start(0))?;
        self.f.write_all(&head)?;
        self.f.flush()
    }
}
