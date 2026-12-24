//! Numbers in the game's own font (Sarpanch), read by shape: Windows' reader takes "8,813" for "H,ma" there.
//! Gives nothing rather than a guess, so the callers can fall back or look again.
use crate::img::{Gray, Rgb};
use std::sync::LazyLock;

const GLYPHS: &str = "0123456789kmbKMB/";
const TW: usize = 12;
const TH: usize = 18;
const LINE: usize = 44; // the text is looked at about this tall
const SURE: f64 = 0.72; // least likeness of a shape to its glyph
const CLEAR: f64 = 0.03; // and this much ahead of the next best

struct Glyph {
    c: char,
    aspect: f64,
    pic: Vec<f32>,
}

/// Bold and regular, zero mean and unit length.
static SHAPES: LazyLock<Vec<Glyph>> = LazyLock::new(|| {
    const ASPECT: [[f64; 17]; 2] = [
        [0.905, 0.486, 0.905, 0.905, 1.054, 0.892, 0.892, 0.838, 0.892, 0.878, 0.838, 1.776, 0.787, 1.0, 1.216, 0.919, 0.68],
        [0.824, 0.365, 0.811, 0.824, 0.973, 0.797, 0.797, 0.757, 0.797, 0.797, 0.75, 1.672, 0.7, 0.892, 1.081, 0.824, 0.61],
    ];
    let Some(all) = Gray::from_png(include_bytes!("../assets/digits.png")) else { return Vec::new() };
    let mut out = Vec::new();
    for (r, aspects) in ASPECT.iter().enumerate() {
        for (i, c) in GLYPHS.chars().enumerate() {
            let (x, y) = ((i * TW) as i32, (r * TH) as i32);
            if matches!(c, 'b' | 'B' | '/') {
                continue; // no one has billions, and a "b" is an "8" here; the slash is told by its height
            }
            let pic = unit(&all.crop(x, y, x + TW as i32, y + TH as i32));
            out.push(Glyph { c, aspect: aspects[i], pic });
        }
    }
    out
});

fn unit(g: &Gray) -> Vec<f32> {
    let m = g.mean() as f32;
    let len = g.data.iter().map(|v| (v - m).powi(2)).sum::<f32>().sqrt().max(1e-6);
    g.data.iter().map(|v| (v - m) / len).collect()
}

/// A connected patch: x0, y0, x1, y1 (ends included).
#[derive(Clone, Copy)]
struct Patch(usize, usize, usize, usize);

impl Patch {
    fn w(&self) -> f64 {
        (self.2 - self.0 + 1) as f64
    }
    fn h(&self) -> f64 {
        (self.3 - self.1 + 1) as f64
    }
    /// Both as one shape: the K is drawn in two pieces.
    fn with(&self, o: &Patch) -> Patch {
        Patch(self.0.min(o.0), self.1.min(o.1), self.2.max(o.2), self.3.max(o.3))
    }
}

fn patches(v: &Gray, cut: f32) -> Vec<Patch> {
    let (w, h) = (v.w, v.h);
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    for start in 0..w * h {
        if seen[start] || v.data[start] <= cut {
            continue;
        }
        seen[start] = true;
        let (mut todo, mut of) = (vec![start], Vec::new());
        while let Some(i) = todo.pop() {
            of.push(i);
            let (x, y) = (i % w, i / w);
            for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                if nx < w && ny < h && !seen[ny * w + nx] && v.data[ny * w + nx] > cut {
                    seen[ny * w + nx] = true;
                    todo.push(ny * w + nx);
                }
            }
        }
        let xs = || of.iter().map(|i| i % w);
        let ys = || of.iter().map(|i| i / w);
        out.push(Patch(xs().min().unwrap_or(0), ys().min().unwrap_or(0), xs().max().unwrap_or(0), ys().max().unwrap_or(0)));
    }
    out.sort_by_key(|p| p.0);
    out
}

/// The glyph a shape is, or None when none or two of them fit.
fn glyph(v: &Gray, p: &Patch) -> Option<char> {
    let pic = unit(&v.crop(p.0 as i32, p.1 as i32, p.2 as i32 + 1, p.3 as i32 + 1).resize(TW, TH));
    let aspect = p.w() / p.h();
    let mut best: Vec<(char, f64)> = Vec::new();
    for g in SHAPES.iter() {
        let near: f32 = g.pic.iter().zip(&pic).map(|(a, b)| a * b).sum();
        let off = (aspect / g.aspect).ln().abs();
        let s = near as f64 - 0.35 * (off - 0.12).max(0.0);
        let c = g.c.to_ascii_lowercase();
        match best.iter_mut().find(|b| b.0 == c) {
            Some(b) => b.1 = b.1.max(s),
            None => best.push((c, s)),
        }
    }
    best.sort_by(|a, b| b.1.total_cmp(&a.1));
    if best[0].0 == '1' && aspect < 0.42 && best[0].1 > 0.3 && best[0].1 - best[1].1 > 0.15 {
        return Some('1'); // its foot and flag are lost on small text
    }
    (best[0].1 >= SURE && best[0].1 - best[1].1 >= CLEAR).then(|| best[0].0)
}

/// One number as the game writes it ("15,420", "12.3k", "250/1,000"), or None if any part of it isn't clear.
pub fn read(img: &Rgb) -> Option<String> {
    if img.w < 4 || img.h < 6 {
        return None;
    }
    let k = (LINE as f64 / img.h as f64 * 1.6).clamp(1.0, 5.0);
    let big = img.cubic((img.w as f64 * k).round() as usize, (img.h as f64 * k).round() as usize);
    let v = big.brightest();
    let mut all: Vec<f64> = v.data.iter().map(|v| *v as f64).collect();
    let (lo, hi) = (crate::img::percentile(&mut all, 20.0), crate::img::percentile(&mut all, 99.0));
    if hi - lo < 60.0 {
        return None;
    }
    // thin strokes can close up at one cut and break at another
    let v = v.map(|p| ((p as f64 - lo) / (hi - lo)).clamp(0.0, 1.0) as f32);
    [0.55, 0.68, 0.45].iter().find_map(|cut| at_cut(&v, *cut))
}

fn at_cut(v: &Gray, cut: f32) -> Option<String> {
    let edge = |p: &Patch| p.0 == 0 || p.1 == 0 || p.2 + 1 == v.w || p.3 + 1 == v.h;
    let ps: Vec<Patch> = patches(v, cut).into_iter().filter(|p| !edge(p) && p.w() * p.h() >= 9.0).collect();
    let mut hs: Vec<f64> = ps.iter().map(Patch::h).filter(|h| *h > 0.2 * v.h as f64).collect();
    let tall = crate::img::median(&mut hs);
    if tall < 8.0 {
        return None;
    }
    let digits: Vec<&Patch> = ps.iter().filter(|p| (p.h() / tall - 1.0).abs() < 0.3).collect();
    let mut feet: Vec<f64> = digits.iter().map(|p| p.3 as f64).collect();
    let foot = crate::img::median(&mut feet);
    let mut out = String::new();
    for (i, p) in ps.iter().enumerate() {
        let rest = &ps[i + 1..];
        if !out.is_empty() && rest.len() == 1 && p.w() < 0.35 * tall && (rest[0].0 as f64 - p.2 as f64) < 0.2 * tall {
            if glyph(v, &p.with(&rest[0])) == Some('k') {
                out.push('k');
                break;
            }
        }
        let off = (p.3 as f64 - foot).abs() / tall;
        if (p.h() / tall - 1.0).abs() < 0.3 && off < 0.2 {
            out.push(glyph(v, p)?);
        } else if (1.15..1.7).contains(&(p.h() / tall)) && off < 0.4 && p.w() > 0.35 * p.h() {
            out.push('/');
        } else if p.h() < 0.55 * tall && p.w() < 0.5 * tall && off < 0.35 && p.h() > 0.1 * tall {
            out.push(',');
        } else if p.h() > 0.3 * tall {
            return None; // something else in the line
        }
    }
    if out.ends_with(['k', 'm']) {
        out = out.replace(',', "."); // 12.3k: the only place the game writes a point
    }
    re!(r"^(\d{1,3}(,\d{3})*(/\d{1,3}(,\d{3})*)?|\d{1,3}(\.\d{1,2})?[km])$").is_match(&out).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers() {
        let dir = std::env::var("NUM_DIR").unwrap_or("tests/numbers".into());
        let (mut n, mut hit, mut wrong) = (0, 0, Vec::new());
        for f in std::fs::read_dir(dir).unwrap() {
            let f = f.unwrap().path();
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            let want = name.split('@').next().unwrap().replace('÷', "/");
            let got = read(&Rgb::from_png(&std::fs::read(&f).unwrap()).unwrap());
            n += 1;
            match got {
                Some(g) if g == want => hit += 1,
                Some(g) => wrong.push(format!("{name} -> {g}")),
                None => println!("unread {name}"),
            }
        }
        println!("{hit}/{n} read");
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(hit * 10 >= n * 8, "{hit}/{n}");
    }
}
