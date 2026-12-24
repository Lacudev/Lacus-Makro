//! Pictures and the few OpenCV operations the macro needs, written for one thread and little memory.
use rustfft::{num_complex::Complex32, FftPlanner};

/// An RGB picture.
#[derive(Clone, Default)]
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

/// One f32 per pixel.
#[derive(Clone, Default)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

/// One bool per pixel.
#[derive(Clone, Default)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub data: Vec<bool>,
}

fn clamp_range(a: i32, b: i32, n: usize) -> (usize, usize) {
    let a = a.clamp(0, n as i32) as usize;
    (a, (b.clamp(0, n as i32) as usize).max(a))
}

impl Rgb {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, data: vec![0; w * h * 3] }
    }
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
    #[inline]
    pub fn px(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.w + x) * 3;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
    pub fn pixels(&self) -> impl Iterator<Item = [u8; 3]> + '_ {
        self.data.chunks_exact(3).map(|p| [p[0], p[1], p[2]])
    }
    /// rows y0..y1, columns x0..x1, cut to the picture.
    pub fn crop(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Rgb {
        let (x0, x1) = clamp_range(x0, x1, self.w);
        let (y0, y1) = clamp_range(y0, y1, self.h);
        let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
        for y in y0..y1 {
            out.extend_from_slice(&self.data[(y * self.w + x0) * 3..(y * self.w + x1) * 3]);
        }
        Rgb { w: x1 - x0, h: y1 - y0, data: out }
    }
    pub fn mask(&self, f: impl Fn([u8; 3]) -> bool) -> Mask {
        Mask { w: self.w, h: self.h, data: self.pixels().map(f).collect() }
    }
    pub fn plane(&self, f: impl Fn([u8; 3]) -> f32) -> Gray {
        Gray { w: self.w, h: self.h, data: self.pixels().map(f).collect() }
    }
    /// Share of pixels f holds for.
    pub fn share(&self, f: impl Fn([u8; 3]) -> bool) -> f64 {
        if self.is_empty() {
            return 0.0;
        }
        self.pixels().filter(|p| f(*p)).count() as f64 / (self.w * self.h) as f64
    }
    pub fn count(&self, f: impl Fn([u8; 3]) -> bool) -> usize {
        self.pixels().filter(|p| f(*p)).count()
    }
    /// cv2.COLOR_RGB2GRAY
    pub fn gray(&self) -> Gray {
        self.plane(|[r, g, b]| (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32).round())
    }
    pub fn brightest(&self) -> Gray {
        self.plane(|p| max3(p) as f32)
    }
    /// Repeat the border `n` px outwards.
    pub fn pad_edge(&self, n: usize) -> Rgb {
        if self.is_empty() {
            return self.clone();
        }
        let mut out = Rgb::new(self.w + 2 * n, self.h + 2 * n);
        for y in 0..out.h {
            let sy = y.saturating_sub(n).min(self.h - 1);
            for x in 0..out.w {
                let sx = x.saturating_sub(n).min(self.w - 1);
                let i = (y * out.w + x) * 3;
                out.data[i..i + 3].copy_from_slice(&self.px(sx, sy));
            }
        }
        out
    }
    fn resize_with(&self, w: usize, h: usize, f: image::imageops::FilterType) -> Rgb {
        let (w, h) = (w.max(1), h.max(1));
        match image::RgbImage::from_raw(self.w as u32, self.h as u32, self.data.clone()) {
            Some(i) if !self.is_empty() => {
                Rgb { w, h, data: image::imageops::resize(&i, w as u32, h as u32, f).into_raw() }
            }
            _ => Rgb::new(w, h),
        }
    }
    pub fn cubic(&self, w: usize, h: usize) -> Rgb {
        self.resize_with(w, h, image::imageops::FilterType::CatmullRom)
    }
    pub fn lanczos(&self, w: usize, h: usize) -> Rgb {
        self.resize_with(w, h, image::imageops::FilterType::Lanczos3)
    }
    /// Scaled up k times.
    pub fn zoom(&self, k: usize) -> Rgb {
        if k <= 1 { self.clone() } else { self.cubic(self.w * k, self.h * k) }
    }
    fn planes(&self) -> [Gray; 3] {
        [0, 1, 2].map(|i| self.plane(|p| p[i] as f32))
    }
    fn merge([r, g, b]: [Gray; 3]) -> Rgb {
        let mut out = Rgb::new(r.w, r.h);
        for i in 0..r.data.len() {
            for (k, p) in [&r, &g, &b].iter().enumerate() {
                out.data[i * 3 + k] = p.data[i].round().clamp(0.0, 255.0) as u8;
            }
        }
        out
    }
    /// Shrunk by averaging (INTER_AREA).
    pub fn area(&self, w: usize, h: usize) -> Rgb {
        Rgb::merge(self.planes().map(|p| p.resize(w, h)))
    }
    /// 5 x 5 Gaussian blur.
    pub fn blur5(&self) -> Rgb {
        const K: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];
        Rgb::merge(self.planes().map(|p| p.conv(&K, &K)))
    }
    /// Any picture file the image crate reads (PNG, JPEG).
    pub fn decode(data: &[u8]) -> Option<Rgb> {
        Rgb::from_png(data)
    }
    pub fn png(&self) -> Option<Vec<u8>> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_raw(self.w as u32, self.h as u32, self.data.clone())?
            .write_to(&mut out, image::ImageFormat::Png)
            .ok()?;
        Some(out.into_inner())
    }
    pub fn from_png(data: &[u8]) -> Option<Rgb> {
        let i = image::load_from_memory(data).ok()?.to_rgb8();
        Some(Rgb { w: i.width() as usize, h: i.height() as usize, data: i.into_raw() })
    }
}

#[inline]
pub fn max3(p: [u8; 3]) -> u8 {
    p[0].max(p[1]).max(p[2])
}
#[inline]
pub fn min3(p: [u8; 3]) -> u8 {
    p[0].min(p[1]).min(p[2])
}

/// H 0..179 as a float, from one pixel.
pub fn hue(p: [u8; 3]) -> f64 {
    let (r, g, b) = (p[0] as f64, p[1] as f64, p[2] as f64);
    let v = max3(p) as f64;
    let c = v - min3(p) as f64;
    if c == 0.0 {
        return 0.0;
    }
    let h = if v == r {
        30.0 * (g - b) / c
    } else if v == g {
        60.0 + 30.0 * (b - r) / c
    } else {
        120.0 + 30.0 * (r - g) / c
    };
    h.rem_euclid(180.0)
}

/// (hue 0..179, saturation 0..255, value 0..255)
pub fn hsv(p: [u8; 3]) -> (f64, f64, f64) {
    let v = max3(p) as f64;
    let c = v - min3(p) as f64;
    (hue(p), if v == 0.0 { 0.0 } else { 255.0 * c / v }, v)
}

pub fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// numpy's linear percentile.
pub fn percentile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let at = q / 100.0 * (v.len() - 1) as f64;
    let i = at.floor() as usize;
    let j = (i + 1).min(v.len() - 1);
    v[i] + (v[j] - v[i]) * (at - i as f64)
}

impl Mask {
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> bool {
        self.data[y * self.w + x]
    }
    pub fn count(&self) -> usize {
        self.data.iter().filter(|v| **v).count()
    }
    pub fn mean(&self) -> f64 {
        if self.data.is_empty() { 0.0 } else { self.count() as f64 / self.data.len() as f64 }
    }
    pub fn crop(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Mask {
        let (x0, x1) = clamp_range(x0, x1, self.w);
        let (y0, y1) = clamp_range(y0, y1, self.h);
        let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            out.extend_from_slice(&self.data[y * self.w + x0..y * self.w + x1]);
        }
        Mask { w: x1 - x0, h: y1 - y0, data: out }
    }
    pub fn row_any(&self) -> Vec<usize> {
        (0..self.h).filter(|&y| self.data[y * self.w..(y + 1) * self.w].iter().any(|v| *v)).collect()
    }
    pub fn col_any(&self) -> Vec<usize> {
        let mut hit = vec![false; self.w];
        for y in 0..self.h {
            for (x, h) in hit.iter_mut().enumerate() {
                *h |= self.at(x, y);
            }
        }
        (0..self.w).filter(|&x| hit[x]).collect()
    }
    /// Share of set pixels in each row.
    pub fn row_mean(&self) -> Vec<f64> {
        let n = self.w.max(1) as f64;
        (0..self.h).map(|y| self.data[y * self.w..(y + 1) * self.w].iter().filter(|v| **v).count() as f64 / n).collect()
    }
}

/// Split sorted indices wherever they jump by more than `gap`: (first, last) of each run.
pub fn runs(idx: &[usize], gap: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &i in idx {
        match out.last_mut() {
            Some(r) if i - r.1 <= gap => r.1 = i,
            _ => out.push((i, i)),
        }
    }
    out
}

/// Patches of a mask, biggest first: (centre x, centre y, area), offset by origin.
pub fn group(m: &Mask, origin: (i32, i32), row_gap: usize, col_gap: usize, min_area: f64) -> Vec<(f64, f64, usize)> {
    let mut out = Vec::new();
    for (r0, r1) in runs(&m.row_any(), row_gap) {
        let band = m.crop(0, r0 as i32, m.w as i32, r1 as i32 + 1);
        for (c0, c1) in runs(&band.col_any(), col_gap) {
            let (mut n, mut sx, mut sy) = (0usize, 0f64, 0f64);
            for y in 0..band.h {
                for x in c0..=c1 {
                    if band.at(x, y) {
                        n += 1;
                        sx += x as f64;
                        sy += y as f64;
                    }
                }
            }
            if n > 0 && n as f64 >= min_area {
                out.push((origin.0 as f64 + sx / n as f64, origin.1 as f64 + r0 as f64 + sy / n as f64, n));
            }
        }
    }
    out.sort_by(|a, b| b.2.cmp(&a.2));
    out
}

#[inline]
fn reflect(i: isize, n: usize) -> usize {
    // BORDER_REFLECT_101
    if n == 1 {
        return 0;
    }
    let p = 2 * (n as isize - 1);
    let i = i.rem_euclid(p);
    (if i >= n as isize { p - i } else { i }) as usize
}

impl Gray {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, data: vec![0.0; w * h] }
    }
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.data[y * self.w + x]
    }
    pub fn from_png(data: &[u8]) -> Option<Gray> {
        let i = image::load_from_memory(data).ok()?.to_luma8();
        Some(Gray { w: i.width() as usize, h: i.height() as usize, data: i.into_raw().iter().map(|v| *v as f32).collect() })
    }
    pub fn crop(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Gray {
        let (x0, x1) = clamp_range(x0, x1, self.w);
        let (y0, y1) = clamp_range(y0, y1, self.h);
        let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            out.extend_from_slice(&self.data[y * self.w + x0..y * self.w + x1]);
        }
        Gray { w: x1 - x0, h: y1 - y0, data: out }
    }
    pub fn map(&self, f: impl Fn(f32) -> f32) -> Gray {
        Gray { w: self.w, h: self.h, data: self.data.iter().map(|v| f(*v)).collect() }
    }
    pub fn zip(&self, o: &Gray, f: impl Fn(f32, f32) -> f32) -> Gray {
        Gray { w: self.w, h: self.h, data: self.data.iter().zip(&o.data).map(|(a, b)| f(*a, *b)).collect() }
    }
    pub fn mean(&self) -> f64 {
        if self.data.is_empty() { 0.0 } else { self.data.iter().map(|v| *v as f64).sum::<f64>() / self.data.len() as f64 }
    }
    pub fn var(&self) -> f64 {
        if self.data.is_empty() {
            return 0.0;
        }
        let m = self.mean();
        self.data.iter().map(|v| (*v as f64 - m).powi(2)).sum::<f64>() / self.data.len() as f64
    }
    pub fn pad(&self, n: usize) -> Gray {
        let mut out = Gray::new(self.w + 2 * n, self.h + 2 * n);
        for y in 0..self.h {
            let at = (y + n) * out.w + n;
            out.data[at..at + self.w].copy_from_slice(&self.data[y * self.w..(y + 1) * self.w]);
        }
        out
    }
    /// INTER_AREA when it shrinks, INTER_LINEAR when it grows.
    pub fn resize(&self, w: usize, h: usize) -> Gray {
        let (w, h) = (w.max(1), h.max(1));
        if self.is_empty() || (w == self.w && h == self.h) {
            return self.clone();
        }
        let xs = weights(self.w, w);
        let ys = weights(self.h, h);
        let mut mid = Gray::new(w, self.h);
        for y in 0..self.h {
            let row = &self.data[y * self.w..(y + 1) * self.w];
            for (x, (at, ws)) in xs.iter().enumerate() {
                mid.data[y * w + x] = ws.iter().enumerate().map(|(i, k)| row[at + i] * k).sum();
            }
        }
        let mut out = Gray::new(w, h);
        for (y, (at, ws)) in ys.iter().enumerate() {
            let dst = &mut out.data[y * w..(y + 1) * w];
            for (i, k) in ws.iter().enumerate() {
                let src = &mid.data[(at + i) * w..(at + i + 1) * w];
                for (d, s) in dst.iter_mut().zip(src) {
                    *d += s * k;
                }
            }
        }
        out
    }
    fn conv(&self, kx: &[f32], ky: &[f32]) -> Gray {
        let (rx, ry) = (kx.len() as isize / 2, ky.len() as isize / 2);
        let mut mid = Gray::new(self.w, self.h);
        for y in 0..self.h {
            let row = &self.data[y * self.w..(y + 1) * self.w];
            for x in 0..self.w {
                let mut s = 0.0;
                if x as isize >= rx && (x as isize) < self.w as isize - rx {
                    let from = x - rx as usize;
                    for (k, v) in kx.iter().zip(&row[from..]) {
                        s += k * v;
                    }
                } else {
                    for (i, k) in kx.iter().enumerate() {
                        s += k * row[reflect(x as isize + i as isize - rx, self.w)];
                    }
                }
                mid.data[y * self.w + x] = s;
            }
        }
        let mut out = Gray::new(self.w, self.h);
        for y in 0..self.h {
            let dst = &mut out.data[y * self.w..(y + 1) * self.w];
            for (i, k) in ky.iter().enumerate() {
                if *k == 0.0 {
                    continue;
                }
                let sy = reflect(y as isize + i as isize - ry, self.h);
                for (d, s) in dst.iter_mut().zip(&mid.data[sy * self.w..(sy + 1) * self.w]) {
                    *d += k * s;
                }
            }
        }
        out
    }
    pub fn blur(&self, sigma: f32) -> Gray {
        let n = ((sigma * 8.0 + 1.0).round() as usize) | 1;
        let r = (n / 2) as f32;
        let mut k: Vec<f32> = (0..n).map(|i| (-(i as f32 - r).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
        let s: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= s);
        self.conv(&k, &k)
    }
    /// Edge strength, blurred a little (labels.edges).
    pub fn edges(&self, sigma: f32) -> Gray {
        if self.is_empty() {
            return self.clone();
        }
        let dx = self.conv(&[-1.0, 0.0, 1.0], &[1.0, 2.0, 1.0]);
        let dy = self.conv(&[1.0, 2.0, 1.0], &[-1.0, 0.0, 1.0]);
        dx.zip(&dy, |a, b| (a * a + b * b).sqrt()).blur(sigma)
    }
    fn rank(&self, kw: usize, kh: usize, back: bool, pick: fn(f32, f32) -> f32) -> Gray {
        // running max / min over kw x kh; what lies outside doesn't count. `back`: the kernel's mirrored anchor.
        let (ax, ay) = (kw / 2, kh / 2);
        let (lx, rx) = if back { (kw - 1 - ax, ax) } else { (ax, kw - 1 - ax) };
        let (ly, ry) = if back { (kh - 1 - ay, ay) } else { (ay, kh - 1 - ay) };
        let mut mid = self.clone();
        if kw > 1 {
            for y in 0..self.h {
                let row = &self.data[y * self.w..(y + 1) * self.w];
                slide(row, lx, rx, pick, &mut mid.data[y * self.w..(y + 1) * self.w]);
            }
        }
        if kh <= 1 {
            return mid;
        }
        let mut out = mid.clone();
        let (mut col, mut got) = (vec![0.0; self.h], vec![0.0; self.h]);
        for x in 0..self.w {
            for y in 0..self.h {
                col[y] = mid.data[y * self.w + x];
            }
            slide(&col, ly, ry, pick, &mut got);
            for y in 0..self.h {
                out.data[y * self.w + x] = got[y];
            }
        }
        out
    }
    pub fn dilate(&self, kw: usize, kh: usize) -> Gray {
        self.rank(kw, kh, false, f32::max)
    }
    pub fn erode(&self, kw: usize, kh: usize) -> Gray {
        self.rank(kw, kh, false, f32::min)
    }
    pub fn open(&self, kw: usize, kh: usize) -> Gray {
        self.erode(kw, kh).rank(kw, kh, true, f32::max)
    }
    /// Highest value and where.
    pub fn peak(&self) -> (f32, usize, usize) {
        let mut best = (f32::MIN, 0);
        for (i, v) in self.data.iter().enumerate() {
            if *v > best.0 {
                best = (*v, i);
            }
        }
        (best.0, best.1 % self.w.max(1), best.1 / self.w.max(1))
    }
}

/// Window max / min of a line in O(n) (van Herk), `l` back and `r` ahead.
fn slide(src: &[f32], l: usize, r: usize, pick: fn(f32, f32) -> f32, out: &mut [f32]) {
    let n = src.len();
    let k = l + r + 1;
    if k <= 7 {
        for i in 0..n {
            let mut v = src[i];
            for s in &src[i.saturating_sub(l)..(i + r + 1).min(n)] {
                v = pick(v, *s);
            }
            out[i] = v;
        }
        return;
    }
    let (mut fwd, mut bwd) = (src.to_vec(), src.to_vec());
    for i in 1..n {
        if i % k != 0 {
            fwd[i] = pick(fwd[i - 1], src[i]);
        }
    }
    for i in (0..n.saturating_sub(1)).rev() {
        if (i + 1) % k != 0 {
            bwd[i] = pick(bwd[i + 1], src[i]);
        }
    }
    for (i, o) in out.iter_mut().enumerate() {
        let (a, b) = (i.saturating_sub(l), (i + r).min(n - 1));
        *o = if a / k == b / k {
            // cut off by the end of the line: the window sits inside one block
            src[a..=b].iter().copied().fold(src[a], pick)
        } else {
            pick(bwd[a], fwd[b])
        };
    }
}

/// For each output pixel: first source pixel and its weights.
fn weights(n: usize, m: usize) -> Vec<(usize, Vec<f32>)> {
    let k = n as f64 / m as f64;
    (0..m)
        .map(|i| {
            if k > 1.0 {
                let (a, b) = (i as f64 * k, ((i + 1) as f64 * k).min(n as f64));
                let first = a.floor() as usize;
                let last = (b.ceil() as usize).clamp(first + 1, n);
                let ws: Vec<f32> = (first..last)
                    .map(|j| (((j + 1) as f64).min(b) - (j as f64).max(a)).max(0.0) as f32)
                    .collect();
                let s: f32 = ws.iter().sum();
                (first, ws.iter().map(|w| w / s).collect())
            } else {
                let at = ((i as f64 + 0.5) * k - 0.5).clamp(0.0, (n - 1) as f64);
                let first = (at.floor() as usize).min(n.saturating_sub(2));
                let f = (at - first as f64) as f32;
                if n == 1 { (0, vec![1.0]) } else { (first, vec![1.0 - f, f]) }
            }
        })
        .collect()
}

/// Running sums of a picture and its squares: window means and variances in O(1).
pub struct Sums {
    w: usize,
    s1: Vec<f64>,
    s2: Vec<f64>,
}

impl Sums {
    pub fn new(g: &Gray) -> Sums {
        let w = g.w + 1;
        let (mut s1, mut s2) = (vec![0.0; w * (g.h + 1)], vec![0.0; w * (g.h + 1)]);
        for y in 0..g.h {
            let (mut a, mut b) = (0.0, 0.0);
            for x in 0..g.w {
                let v = g.data[y * g.w + x] as f64;
                a += v;
                b += v * v;
                let i = (y + 1) * w + x + 1;
                s1[i] = s1[i - w] + a;
                s2[i] = s2[i - w] + b;
            }
        }
        Sums { w, s1, s2 }
    }
    /// Variance of the tw x th window at (x, y).
    #[inline]
    pub fn var(&self, x: usize, y: usize, tw: usize, th: usize) -> f64 {
        let n = (tw * th) as f64;
        let (a, b) = (y * self.w + x, (y + th) * self.w + x);
        let m = (self.s1[b + tw] - self.s1[a + tw] - self.s1[b] + self.s1[a]) / n;
        (self.s2[b + tw] - self.s2[a + tw] - self.s2[b] + self.s2[a]) / n - m * m
    }
}

/// cv2.matchTemplate(TM_CCOEFF_NORMED). A flat window scores 0. Empty when t is bigger than g.
pub fn match_template(g: &Gray, t: &Gray) -> Gray {
    match_with(g, t, &Sums::new(g))
}

pub fn match_with(g: &Gray, t: &Gray, sums: &Sums) -> Gray {
    if t.is_empty() || t.w > g.w || t.h > g.h {
        return Gray::default();
    }
    let (rw, rh) = (g.w - t.w + 1, g.h - t.h + 1);
    let mean = t.mean() as f32;
    let tz = t.map(|v| v - mean);
    let tvar = t.var();
    let n = (t.w * t.h) as f64;
    let mut out = if (rw * rh) as f64 * n < 4.0e6 { direct(g, &tz, rw, rh) } else { fft(g, &tz, rw, rh) };
    for y in 0..rh {
        for x in 0..rw {
            let v = sums.var(x, y, t.w, t.h);
            let d = n * (v.max(0.0) * tvar).sqrt();
            let p = &mut out.data[y * rw + x];
            *p = if v < 1e-6 || d < 1e-9 { 0.0 } else { (*p as f64 / d).clamp(-1.0, 1.0) as f32 };
        }
    }
    out
}

fn direct(g: &Gray, t: &Gray, rw: usize, rh: usize) -> Gray {
    let mut out = Gray::new(rw, rh);
    for y in 0..rh {
        for ty in 0..t.h {
            let row = &g.data[(y + ty) * g.w..(y + ty + 1) * g.w];
            let tr = &t.data[ty * t.w..(ty + 1) * t.w];
            for x in 0..rw {
                out.data[y * rw + x] += row[x..x + t.w].iter().zip(tr).map(|(a, b)| a * b).sum::<f32>();
            }
        }
    }
    out
}

/// Next size the FFT likes (2, 3, 5 only).
fn fast(n: usize) -> usize {
    (n..)
        .find(|&v| {
            let mut v = v;
            for p in [2, 3, 5] {
                while v % p == 0 {
                    v /= p;
                }
            }
            v == 1
        })
        .unwrap_or(n)
}

fn fft2(d: &mut Vec<Complex32>, w: usize, h: usize, plan: &mut FftPlanner<f32>, back: bool) {
    let mut f = |d: &mut Vec<Complex32>, n: usize| {
        let p = if back { plan.plan_fft_inverse(n) } else { plan.plan_fft_forward(n) };
        p.process(d);
    };
    f(d, w);
    let mut t = flip(d, w, h);
    f(&mut t, h);
    *d = flip(&t, h, w);
}

fn flip(d: &[Complex32], w: usize, h: usize) -> Vec<Complex32> {
    let mut out = vec![Complex32::default(); d.len()];
    for by in (0..h).step_by(32) {
        for bx in (0..w).step_by(32) {
            for y in by..(by + 32).min(h) {
                for x in bx..(bx + 32).min(w) {
                    out[x * h + y] = d[y * w + x];
                }
            }
        }
    }
    out
}

fn fft(g: &Gray, t: &Gray, rw: usize, rh: usize) -> Gray {
    // Only the wrapped-around part is wrong, and that part is never read: the picture's own size is enough.
    let (w, h) = (fast(g.w), fast(g.h));
    let mean = g.mean() as f32;
    let mut plan = FftPlanner::new();
    // both real pictures in one complex transform, split apart after
    let mut d = vec![Complex32::default(); w * h];
    for y in 0..g.h {
        for x in 0..g.w {
            d[y * w + x].re = g.data[y * g.w + x] - mean;
        }
    }
    for y in 0..t.h {
        for x in 0..t.w {
            d[y * w + x].im = t.data[y * t.w + x];
        }
    }
    fft2(&mut d, w, h, &mut plan, false);
    let mut p = vec![Complex32::default(); w * h];
    for y in 0..h {
        for x in 0..w {
            let a = d[y * w + x];
            let b = d[((h - y) % h) * w + (w - x) % w].conj();
            let gg = (a + b) * 0.5;
            let tt = (a - b) * Complex32::new(0.0, -0.5);
            p[y * w + x] = gg * tt.conj();
        }
    }
    fft2(&mut p, w, h, &mut plan, true);
    let k = 1.0 / (w * h) as f32;
    let mut out = Gray::new(rw, rh);
    for y in 0..rh {
        for x in 0..rw {
            out.data[y * rw + x] = p[y * w + x].re * k;
        }
    }
    out
}

/// Best score of `t` anywhere in `g`, and where.
pub fn best_match(g: &Gray, t: &Gray) -> (f32, usize, usize) {
    let r = match_template(g, t);
    if r.is_empty() { (-1.0, 0, 0) } else { r.peak() }
}

/// Score of two pictures of the same size.
pub fn same_score(a: &Gray, b: &Gray) -> f64 {
    if a.is_empty() || a.w != b.w || a.h != b.h {
        return -1.0;
    }
    let (ma, mb) = (a.mean(), b.mean());
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.data.iter().zip(&b.data) {
        let (x, y) = (*x as f64 - ma, *y as f64 - mb);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa * bb < 1e-9 { 0.0 } else { ab / (aa * bb).sqrt() }
}
