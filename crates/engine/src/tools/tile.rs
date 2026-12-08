//! Runs an image-to-image model over a picture of any size, a tile at a
//! time, so memory use depends on the tile and not on the picture.

use super::runtime::Net;
use crate::image_conv::Pixels;
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Tiling {
    /// Model output pixels per input pixel (4 for the upscalers, 1 otherwise).
    pub scale: usize,
    /// Side of one tile in input pixels, context included.
    pub tile: usize,
    /// Context around each tile that is computed but thrown away, so tile
    /// edges do not show.
    pub pad: usize,
    /// Tile sides must be a multiple of this (1 when the model does not care).
    pub multiple: usize,
    /// Extra constant input channel after R, G, B (a noise level, say).
    pub extra: Option<f32>,
    /// Model values for black and white: (0, 1) or (-1, 1).
    pub range: (f32, f32),
}

/// Mirror an index into 0..n.
fn reflect(i: isize, n: usize) -> usize {
    if n == 1 {
        return 0;
    }
    let period = 2 * (n as isize - 1);
    let mut m = i.rem_euclid(period);
    if m >= n as isize {
        m = period - m;
    }
    m as usize
}

/// The largest tile that fits the memory budget. `mb_per_mp` is how much
/// memory the model needs per megapixel of tile (measured, see BENCHMARKS).
pub fn tile_for_budget(budget_mb: u64, mb_per_mp: f64, base_mb: f64, multiple: usize, largest: usize) -> usize {
    let mut best = 64usize;
    for t in [64usize, 96, 128, 192, 256, 384, 512, 768, 1024] {
        let need = base_mb + mb_per_mp * (t * t) as f64 / 1e6;
        if t <= largest && need <= budget_mb as f64 {
            best = t;
        }
    }
    let m = multiple.max(1);
    (best / m).max(1) * m
}

/// Shrink `tile` so the tiles divide the picture evenly: a 600 pixel picture
/// is covered by four 332 pixel tiles instead of four 512 pixel ones, which
/// is the same result for half the work.
pub fn balanced(w: usize, h: usize, tile: usize, pad: usize, multiple: usize) -> usize {
    let core = tile.saturating_sub(2 * pad).max(1);
    let even = |len: usize| len.div_ceil(len.div_ceil(core));
    let m = multiple.max(1);
    let wanted = (even(w).max(even(h)) + 2 * pad).div_ceil(m) * m;
    wanted.min(tile).max(m)
}

/// Run `net` over the RGB of `src`. Returns RGB at `scale` times the size.
/// `tiles_done` reports progress as (done, total).
pub fn run(
    net: &mut Net,
    src: &Pixels,
    t: &Tiling,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
    fell_back: &mut bool,
) -> Result<Vec<u8>> {
    let (w, h) = (src.w as usize, src.h as usize);
    let step = if src.alpha { 4 } else { 3 };
    let s = t.scale;
    let core = t.tile - 2 * t.pad;
    let channels = 3 + usize::from(t.extra.is_some());
    let (lo, hi) = t.range;
    let span = hi - lo;
    let mut out = vec![0u8; w * s * h * s * 3];
    let cols = w.div_ceil(core);
    let rows = h.div_ceil(core);
    let total = (cols * rows) as f32;
    let mut done = 0f32;
    let plane = t.tile * t.tile;
    for ty in 0..rows {
        for tx in 0..cols {
            if cancel.load(Ordering::Relaxed) {
                bail!("Cancelled");
            }
            let (x0, y0) = (tx * core, ty * core);
            // Every tile has the same shape: edges are filled by mirroring.
            let mut input = vec![0f32; channels * plane];
            for yy in 0..t.tile {
                let sy = reflect(y0 as isize + yy as isize - t.pad as isize, h);
                for xx in 0..t.tile {
                    let sx = reflect(x0 as isize + xx as isize - t.pad as isize, w);
                    let p = (sy * w + sx) * step;
                    let o = yy * t.tile + xx;
                    input[o] = src.data[p] as f32 / 255.0 * span + lo;
                    input[plane + o] = src.data[p + 1] as f32 / 255.0 * span + lo;
                    input[2 * plane + o] = src.data[p + 2] as f32 / 255.0 * span + lo;
                }
            }
            if let Some(v) = t.extra {
                input[3 * plane..].fill(v);
            }
            let (shape, data) = net.run_safe([1, channels, t.tile, t.tile], &input, fell_back)?;
            let (oh, ow) = (shape[2], shape[3]);
            if oh != t.tile * s || ow != t.tile * s || shape[1] < 3 {
                bail!("The model returned an unexpected picture size");
            }
            let oplane = oh * ow;
            let cw = core.min(w - x0) * s;
            let ch = core.min(h - y0) * s;
            for yy in 0..ch {
                let srow = (yy + t.pad * s) * ow + t.pad * s;
                let drow = ((y0 * s + yy) * w * s + x0 * s) * 3;
                for xx in 0..cw {
                    for c in 0..3 {
                        let v = (data[c * oplane + srow + xx] - lo) / span;
                        out[drow + xx * 3 + c] = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                }
            }
            done += 1.0;
            progress(done / total);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflect_stays_inside() {
        for n in 1..9usize {
            for i in -20..30isize {
                assert!(reflect(i, n) < n);
            }
        }
        assert_eq!(reflect(-1, 5), 1);
        assert_eq!(reflect(5, 5), 3);
        assert_eq!(reflect(2, 5), 2);
    }

    #[test]
    fn tile_respects_budget() {
        // 1900 MB for a 256 tile => about 29 GB per megapixel.
        assert_eq!(tile_for_budget(2000, 26000.0, 200.0, 1, 512), 256);
        assert_eq!(tile_for_budget(700, 26000.0, 200.0, 1, 512), 128);
        assert_eq!(tile_for_budget(10, 26000.0, 200.0, 1, 512), 64);
        assert_eq!(tile_for_budget(100000, 26000.0, 200.0, 8, 256), 256);
    }

    #[test]
    fn balanced_tiles_never_grow_and_still_cover() {
        assert_eq!(balanced(512, 512, 512, 16, 8), 288);
        assert_eq!(balanced(100, 80, 512, 16, 8), 136);
        assert_eq!(balanced(4000, 3000, 512, 16, 8), 480);
        for (w, h) in [(1, 1), (37, 900), (480, 480), (481, 100), (5000, 3)] {
            let t = balanced(w, h, 512, 16, 8);
            assert!(t <= 512 && t % 8 == 0 && t > 32, "{w}x{h} gave {t}");
        }
    }
}
