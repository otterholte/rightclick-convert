//! Looks at a photo and measures what is wrong with it, so Automatic
//! Restoration applies only the stages that photo needs.

use super::filters::luma;
use crate::image_conv::Pixels;

#[derive(Clone, Debug)]
pub struct Analysis {
    /// Black and white, or toned in one colour (sepia).
    pub monochrome: bool,
    /// Noise in the flat parts of the picture, on the 0..255 brightness
    /// scale. A clean photo is under 1; high-ISO camera noise and film grain
    /// are 2 or more.
    pub noise: f32,
    /// 0 (crisp) to 1 (very blurred). Sharp photos are under 0.4.
    pub blur: f32,
    pub long_side: u32,
}

/// The middle of the picture, at most `side` pixels square, as brightness.
fn centre_luma(px: &Pixels, side: usize) -> (Vec<f32>, usize, usize) {
    let (w, h) = (px.w as usize, px.h as usize);
    let step = if px.alpha { 4 } else { 3 };
    let (cw, ch) = (w.min(side), h.min(side));
    let (x0, y0) = ((w - cw) / 2, (h - ch) / 2);
    let mut out = Vec::with_capacity(cw * ch);
    for y in y0..y0 + ch {
        let row = &px.data[(y * w + x0) * step..(y * w + x0 + cw) * step];
        out.extend(luma(row, step).into_iter().map(|v| v * 255.0));
    }
    (out, cw, ch)
}

/// Noise, measured where the picture itself is flat. Fine detail is what is
/// left after taking away a 3x3 average; its spread is measured in 8x8
/// blocks, and the quietest tenth of the blocks (sky, walls, skin) is the
/// noise. Measuring only there keeps real texture (knitwear, foliage) from
/// being taken for noise, and catches camera noise that JPEG has smeared
/// into blotches, which a pixel-to-pixel measure misses.
pub fn noise_level(l: &[f32], w: usize, h: usize) -> f32 {
    const BLK: usize = 8;
    if w < 3 * BLK || h < 3 * BLK {
        return 0.0;
    }
    let local = super::filters::box_blur(l, w, h, 1);
    let mut spreads = Vec::with_capacity((w / BLK) * (h / BLK));
    let mut all = Vec::with_capacity(spreads.capacity());
    for by in (1..h / BLK - 1).map(|b| b * BLK) {
        for bx in (1..w / BLK - 1).map(|b| b * BLK) {
            let (mut sum, mut sq, mut mean) = (0f32, 0f32, 0f32);
            for y in by..by + BLK {
                for x in bx..bx + BLK {
                    let i = y * w + x;
                    let r = l[i] - local[i];
                    sum += r;
                    sq += r * r;
                    mean += l[i];
                }
            }
            let n = (BLK * BLK) as f32;
            let spread = (sq / n - (sum / n) * (sum / n)).max(0.0).sqrt();
            all.push(spread);
            // Nearly black or white blocks are clipped: noise can't show there.
            if (20.0..235.0).contains(&(mean / n)) {
                spreads.push(spread);
            }
        }
    }
    let mut v = if spreads.len() >= 20 { spreads } else { all };
    if v.is_empty() {
        return 0.0;
    }
    let k = v.len() / 10;
    let (_, m, _) = v.select_nth_unstable_by(k, |a, b| a.total_cmp(b));
    *m
}

/// Crete's blur measure: blur the picture again and see how much it
/// changes. A sharp picture loses a lot; an already blurred one hardly any.
pub fn blur_level(l: &[f32], w: usize, h: usize) -> f32 {
    if w < 12 || h < 12 {
        return 0.0;
    }
    let mut worst = 0f32;
    for vertical in [false, true] {
        let (len, lines) = if vertical { (h, w) } else { (w, h) };
        let at = |line: usize, i: usize| if vertical { l[i * w + line] } else { l[line * w + i] };
        let (mut total, mut kept) = (0f64, 0f64);
        let mut blurred = vec![0f32; len];
        for line in 0..lines {
            let mut sum = 0f32;
            for i in 0..len {
                sum += at(line, i);
                if i >= 9 {
                    sum -= at(line, i - 9);
                }
                if i >= 8 {
                    blurred[i - 4] = sum / 9.0;
                }
            }
            for i in 5..len - 4 {
                let sharp = (at(line, i) - at(line, i - 1)).abs();
                let soft = (blurred[i] - blurred[i - 1]).abs();
                total += sharp as f64;
                kept += (sharp - soft).max(0.0) as f64;
            }
        }
        if total > 1e-6 {
            worst = worst.max(((total - kept) / total) as f32);
        }
    }
    worst
}

/// Is every pixel the same hue? True for black and white and for sepia.
pub fn is_monochrome(px: &Pixels) -> bool {
    let step = if px.alpha { 4 } else { 3 };
    let n = px.data.len() / step;
    if n == 0 {
        return false;
    }
    // Sample about 200 thousand pixels: colour at each brightness level
    // must hardly vary.
    let skip = (n / 200_000).max(1);
    let mut bins = [[0f64; 5]; 16];
    for p in px.data.chunks_exact(step).step_by(skip) {
        let (r, g, b) = (p[0] as f64, p[1] as f64, p[2] as f64);
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        let (cb, cr) = (b - y, r - y);
        let bin = &mut bins[((y / 16.0) as usize).min(15)];
        bin[0] += 1.0;
        bin[1] += cb;
        bin[2] += cr;
        bin[3] += cb * cb;
        bin[4] += cr * cr;
    }
    let (mut count, mut spread) = (0f64, 0f64);
    for b in bins.iter().filter(|b| b[0] > 0.0) {
        spread += (b[3] - b[1] * b[1] / b[0]) + (b[4] - b[2] * b[2] / b[0]);
        count += b[0];
    }
    (spread / count.max(1.0) / 2.0).sqrt() < 3.0
}

pub fn analyze(px: &Pixels) -> Analysis {
    let (l, w, h) = centre_luma(px, 1024);
    Analysis { monochrome: is_monochrome(px), noise: noise_level(&l, w, h), blur: blur_level(&l, w, h), long_side: px.w.max(px.h) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A deterministic test picture with edges and texture.
    pub(crate) fn scene(w: u32, h: u32) -> Pixels {
        let mut data = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let block = ((x / 37 + y / 29) % 2) as f32;
                let wave = ((x as f32 * 0.07).sin() + (y as f32 * 0.05).cos()) * 0.25 + 0.5;
                let v = (0.25 + 0.4 * block + 0.3 * wave).clamp(0.0, 1.0);
                data.extend_from_slice(&[(v * 255.0) as u8, (v * 200.0 + 20.0) as u8, ((1.0 - v) * 180.0 + 30.0) as u8]);
            }
        }
        Pixels { w, h, alpha: false, data }
    }

    fn noisy(px: &Pixels, sigma: f32) -> Pixels {
        // A small fixed pseudo-random generator, so the test never changes.
        let mut s = 0x2545F491u32;
        let mut next = move || {
            let mut sum = 0f32;
            for _ in 0..12 {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                sum += (s >> 8) as f32 / 16_777_216.0;
            }
            sum - 6.0
        };
        let data = px.data.iter().map(|v| (*v as f32 + next() * sigma).round().clamp(0.0, 255.0) as u8).collect();
        Pixels { w: px.w, h: px.h, alpha: false, data }
    }

    fn blurred(px: &Pixels, r: usize) -> Pixels {
        let (w, h) = (px.w as usize, px.h as usize);
        let mut data = vec![0u8; px.data.len()];
        for c in 0..3 {
            let plane: Vec<f32> = px.data.chunks_exact(3).map(|p| p[c] as f32).collect();
            let b = super::super::filters::box_blur(&super::super::filters::box_blur(&plane, w, h, r), w, h, r);
            for (i, v) in b.iter().enumerate() {
                data[i * 3 + c] = v.round() as u8;
            }
        }
        Pixels { w: px.w, h: px.h, alpha: false, data }
    }

    #[test]
    fn noise_is_measured() {
        let clean = scene(400, 300);
        let a = analyze(&clean);
        assert!(a.noise < 1.0, "clean picture measured {}", a.noise);
        // Noise of 15 per colour is about 10 in brightness.
        let n = analyze(&noisy(&clean, 15.0)).noise;
        assert!((6.0..13.0).contains(&n), "measured {n}");
    }

    #[test]
    fn blur_is_measured() {
        let clean = scene(400, 300);
        let sharp = analyze(&clean).blur;
        let soft = analyze(&blurred(&clean, 3)).blur;
        assert!(sharp < 0.4, "sharp picture measured {sharp}");
        assert!(soft > 0.6, "blurred picture measured {soft}");
    }

    #[test]
    fn monochrome_is_recognised() {
        let colour = scene(200, 150);
        assert!(!is_monochrome(&colour));
        let gray: Vec<u8> = colour.data.chunks_exact(3).flat_map(|p| [p[0]; 3]).collect();
        assert!(is_monochrome(&Pixels { w: 200, h: 150, alpha: false, data: gray }));
        let sepia: Vec<u8> =
            colour.data.chunks_exact(3).flat_map(|p| [p[0], (p[0] as f32 * 0.85) as u8, (p[0] as f32 * 0.62) as u8]).collect();
        assert!(is_monochrome(&Pixels { w: 200, h: 150, alpha: false, data: sepia }));
    }
}
