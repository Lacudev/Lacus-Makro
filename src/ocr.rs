//! Reading text off the screen with the reader built into Windows: no model files, little CPU and memory.
//! Every line comes back put right (autocorrect), and the same pixels are never read twice.
use crate::img::Rgb;
use crate::autocorrect;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

/// One read line and its box in the picture's pixels.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Line {
    pub fn cx(&self) -> f64 {
        (self.x0 + self.x1) / 2.0
    }
    pub fn cy(&self) -> f64 {
        (self.y0 + self.y1) / 2.0
    }
}

const KEEP: usize = 64;
const LEAST: usize = 40; // Windows' reader refuses anything smaller
const PAD: usize = 12;

static SEEN: Mutex<VecDeque<(u64, Vec<Line>)>> = Mutex::new(VecDeque::new());
static TOLD: std::sync::Once = std::sync::Once::new();

fn engine() -> windows::core::Result<OcrEngine> {
    // English first: the game's text is English and a German reader bends it
    use windows::Globalization::Language;
    for tag in ["en-US", "en-GB"] {
        if let Ok(l) = Language::CreateLanguage(&tag.into()) {
            if OcrEngine::IsLanguageSupported(&l).unwrap_or(false) {
                return OcrEngine::TryCreateFromLanguage(&l);
            }
        }
    }
    OcrEngine::TryCreateFromUserProfileLanguages()
}

/// Is there a reader for English? Another language's bends the game's words.
pub fn english() -> bool {
    engine().and_then(|e| e.RecognizerLanguage()?.LanguageTag()).map_or(false, |t| t.to_string_lossy().starts_with("en"))
}

/// Can this PC read text at all? (Windows N or a PC with no language pack may not.)
pub fn available() -> bool {
    engine().is_ok()
}

fn read_raw(img: &Rgb) -> windows::core::Result<Vec<Line>> {
    let engine = engine()?;
    let most = OcrEngine::MaxImageDimension().unwrap_or(2600) as usize - 2 * PAD;
    let mut k = 1.0f64;
    if img.w.max(img.h) > most {
        k = most as f64 / img.w.max(img.h) as f64;
    } else if img.h.min(img.w) < LEAST {
        k = (LEAST as f64 / img.h.min(img.w) as f64).min(most as f64 / img.w.max(img.h) as f64).min(4.0);
    }
    let scaled = if k == 1.0 {
        img.pad_edge(PAD)
    } else {
        img.cubic((img.w as f64 * k).round() as usize, (img.h as f64 * k).round() as usize).pad_edge(PAD)
    };
    let mut bgra = Vec::with_capacity(scaled.w * scaled.h * 4);
    for [r, g, b] in scaled.pixels() {
        bgra.extend_from_slice(&[b, g, r, 255]);
    }
    let w = DataWriter::new()?;
    w.WriteBytes(&bgra)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&w.DetachBuffer()?, BitmapPixelFormat::Bgra8, scaled.w as i32, scaled.h as i32)?;
    let got = engine.RecognizeAsync(&bmp)?.get()?;
    let mut out = Vec::new();
    for l in got.Lines()? {
        // words far apart are separate texts (two buttons side by side), as the callers expect
        let mut parts: Vec<Line> = Vec::new();
        for w in l.Words()? {
            let r = w.BoundingRect()?;
            let at = |v: f32| (v as f64 - PAD as f64) / k;
            let word = Line {
                text: w.Text()?.to_string_lossy(),
                x0: at(r.X),
                y0: at(r.Y),
                x1: at(r.X + r.Width),
                y1: at(r.Y + r.Height),
            };
            match parts.last_mut() {
                Some(p) if word.x0 - p.x1 < 1.5 * (p.y1 - p.y0).max(word.y1 - word.y0) => {
                    p.text = format!("{} {}", p.text, word.text);
                    p.x1 = p.x1.max(word.x1);
                    p.y0 = p.y0.min(word.y0);
                    p.y1 = p.y1.max(word.y1);
                }
                _ => parts.push(word),
            }
        }
        out.extend(parts);
    }
    Ok(out)
}

/// Lines in reading order. Nothing readable, or a failed read, is an empty list.
pub fn read(img: &Rgb) -> Vec<Line> {
    if img.is_empty() {
        return Vec::new();
    }
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    (img.w, img.h, &img.data).hash(&mut hs);
    let key = hs.finish();
    if let Some(got) = SEEN.lock().iter().find(|s| s.0 == key) {
        return got.1.clone();
    }
    match read_raw(img) {
        Ok(mut lines) => {
            for l in &mut lines {
                l.text = autocorrect::fix(&l.text);
            }
            let mut s = SEEN.lock();
            s.push_back((key, lines.clone()));
            if s.len() > KEEP {
                s.pop_front();
            }
            lines
        }
        Err(e) => {
            TOLD.call_once(|| {
                note!("ocr", "ERROR ocr_unavailable code={:#x} hint=\"add the English language pack in Windows settings\"", e.code().0)
            });
            Vec::new()
        }
    }
}

pub fn lines(img: &Rgb) -> Vec<String> {
    read(img).into_iter().map(|l| l.text).collect()
}

pub fn text(img: &Rgb) -> String {
    lines(img).join(" ")
}

