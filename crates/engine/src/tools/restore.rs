//! Restore Photo: noise removal, scratch repair, face enhancement, and the
//! automatic mode that looks at a photo and applies only what it needs.

use super::analyze::{self, Analysis};
use super::filters::{bilinear, luma, resize_plane};
use super::runtime::Net;
use super::tile::{self, Tiling};
use super::{faces, models, output_format, runtime, save, upscale, Strength, Tool, ToolOptions};
use crate::image_conv::{self, Converted, Pixels};
use crate::Options;
use anyhow::{bail, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Not shipped yet: see docs/LICENSING.md. The tool appears once the
/// manifest lists this model.
pub const DEBLUR_MODEL: &str = "nafnet-deblur";
/// DDColor (Apache-2.0), the ModelScope photo model.
pub const COLORIZE_MODEL: &str = "ddcolor";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Scratches,
    Denoise(Strength),
    Deblur,
    /// Enlarge by this factor (2 or 4).
    Upscale(u32),
    Faces,
    Colorize,
}

impl Stage {
    pub fn models(&self) -> Vec<&'static str> {
        match self {
            Stage::Scratches => vec!["scratch-detector"],
            Stage::Denoise(_) => vec!["scunet"],
            Stage::Deblur => vec![DEBLUR_MODEL],
            Stage::Upscale(_) => vec!["realesr-general-x4v3"],
            Stage::Faces => vec!["yunet", "gfpgan"],
            Stage::Colorize => vec![COLORIZE_MODEL],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub stages: Vec<Stage>,
    pub analysis: Analysis,
}

impl Plan {
    pub fn models(&self) -> Vec<&'static str> {
        let mut ids = Vec::new();
        for s in &self.stages {
            for id in s.models() {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }
}

fn available(model_id: &str) -> bool {
    models::model(model_id).is_ok()
}

/// Decide what a photo needs. Deliberately cautious: a stage runs only when
/// the measurement is clearly on the wrong side, and nothing here ever
/// colourises unless that was asked for.
pub fn plan(px: &Pixels, t: &ToolOptions) -> Plan {
    let a = analyze::analyze(px);
    let mut stages = Vec::new();
    // Scratch detection was trained on old black and white prints, and is
    // only trusted there.
    if a.monochrome && available("scratch-detector") {
        stages.push(Stage::Scratches);
    }
    // Measured on real photos (docs/BENCHMARKS.md): a clean ISO 125 shot
    // is 0.5, the same scene at ISO 12800 is 2.5, film grain 1.7 to 3.4.
    if a.noise >= 4.5 {
        stages.push(Stage::Denoise(Strength::Strong));
    } else if a.noise >= 2.2 {
        stages.push(Stage::Denoise(Strength::Standard));
    } else if a.noise >= 1.6 {
        stages.push(Stage::Denoise(Strength::Light));
    }
    if a.blur >= 0.55 && available(DEBLUR_MODEL) {
        stages.push(Stage::Deblur);
    }
    let factor = if a.long_side < 600 {
        4
    } else if a.long_side < 1200 {
        2
    } else {
        1
    };
    // Faces: look, when the detector is here; otherwise assume there may be some.
    // A face is enhanced where it is between 24 and 700 pixels wide: after
    // the upscale if it still fits then, otherwise before it (a small, poor
    // photo of one face would otherwise grow past what the face model can
    // improve, and be left out).
    let (faces_after, faces_before) = if models::is_installed("yunet") && runtime::check().is_ok() {
        let mut fell_back = false;
        let widths: Vec<f32> = Net::load("yunet", t.backend, None)
            .and_then(|mut net| faces::detect(px, &mut net, &mut fell_back))
            .map(|found| found.iter().map(|f| f.rect[2]).collect())
            .unwrap_or_default();
        let fits = |k: f32| widths.iter().any(|w| (24.0..700.0).contains(&(w * k)));
        let after = fits(factor as f32);
        (after, !after && factor > 1 && fits(1.0))
    } else {
        (true, false)
    };
    let faces_ok = available("gfpgan");
    if faces_before && faces_ok {
        stages.push(Stage::Faces);
    }
    if factor > 1 {
        stages.push(Stage::Upscale(factor));
    }
    if faces_after && faces_ok {
        stages.push(Stage::Faces);
    }
    if t.colorize && a.monochrome && available(COLORIZE_MODEL) {
        stages.push(Stage::Colorize);
    }
    Plan { stages, analysis: a }
}

pub fn plan_file(input: &Path, t: &ToolOptions) -> Result<Plan> {
    Ok(plan(&image_conv::load(input, None)?.px, t))
}

/// Put new RGB into a picture, keeping its transparency.
fn replace_rgb(px: &mut Pixels, rgb: &[u8]) {
    if px.alpha {
        for (p, c) in px.data.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
            p[..3].copy_from_slice(c);
        }
    } else {
        px.data.copy_from_slice(rgb);
    }
}

/// Remove Noise. The model decides what is noise; `strength` is how much of
/// its answer is used, so Light keeps some grain and Strong keeps none.
pub fn denoise(
    px: &mut Pixels,
    t: &ToolOptions,
    strength: Strength,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
    fell_back: &mut bool,
) -> Result<()> {
    // SCUNet's attention windows fix its input size.
    let tile = 256;
    let mut net = Net::load("scunet", t.backend, Some((tile, tile)))?;
    let tiling = Tiling { scale: 1, tile, pad: 24, multiple: 64, extra: None, range: (0.0, 1.0) };
    let clean = tile::run(&mut net, px, &tiling, cancel, progress, fell_back)?;
    let mix = strength.pick(0.6f32, 0.85, 1.0);
    let step = if px.alpha { 4 } else { 3 };
    for (p, c) in px.data.chunks_exact_mut(step).zip(clean.chunks_exact(3)) {
        for i in 0..3 {
            p[i] = (p[i] as f32 + (c[i] as f32 - p[i] as f32) * mix + 0.5) as u8;
        }
    }
    Ok(())
}

// ---- Colorize: CIE Lab the way OpenCV computes it (sRGB, D65), which is
// what DDColor was trained with.

const LAB_EPS: f32 = 0.008856;
const XN: f32 = 0.950456;
const ZN: f32 = 1.088754;

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[inline]
fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

#[inline]
fn lab_f_inv(t: f32) -> f32 {
    if t > 0.206893 { t * t * t } else { (t - 16.0 / 116.0) / 7.787 }
}

/// L (0..100) of an sRGB colour with channels in 0..1.
#[inline]
fn lab_l(r: f32, g: f32, b: f32) -> f32 {
    let y = 0.212671 * srgb_to_linear(r) + 0.715160 * srgb_to_linear(g) + 0.072169 * srgb_to_linear(b);
    if y > LAB_EPS { 116.0 * y.cbrt() - 16.0 } else { 903.3 * y }
}

/// sRGB (0..1) of a Lab colour.
#[inline]
fn lab_to_srgb(l: f32, a: f32, b: f32) -> [f32; 3] {
    let fy = (l + 16.0) / 116.0;
    let y = if l > 8.0 { fy * fy * fy } else { l / 903.3 };
    let (x, z) = (XN * lab_f_inv(fy + a / 500.0), ZN * lab_f_inv(fy - b / 200.0));
    [
        linear_to_srgb(3.240479 * x - 1.537150 * y - 0.498535 * z),
        linear_to_srgb(-0.969256 * x + 1.875991 * y + 0.041556 * z),
        linear_to_srgb(0.055648 * x - 0.204043 * y + 1.057311 * z),
    ]
}

/// The grey sRGB value (0..1) that has lightness `l` and no colour.
#[inline]
fn grey_of_l(l: f32) -> f32 {
    let fy = (l + 16.0) / 116.0;
    linear_to_srgb(if l > 8.0 { fy * fy * fy } else { l / 903.3 })
}

/// Colorize Black & White. DDColor guesses the colours (Lab a and b) from a
/// 512x512 grey copy; they are enlarged to the photo's size and put together
/// with the photo's own lightness, so every bit of its detail is kept.
pub fn colorize(px: &mut Pixels, t: &ToolOptions, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync), fell_back: &mut bool) -> Result<()> {
    const SIZE: usize = 512;
    let (w, h) = (px.w as usize, px.h as usize);
    let step = if px.alpha { 4 } else { 3 };
    let light: Vec<f32> = px.data.chunks_exact(step).map(|p| lab_l(p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0)).collect();
    progress(0.05);
    // The network's input: the photo at 512x512, made grey through Lab as
    // DDColor's own pipeline does.
    let mut planes = [vec![0f32; w * h], vec![0f32; w * h], vec![0f32; w * h]];
    for (i, p) in px.data.chunks_exact(step).enumerate() {
        for c in 0..3 {
            planes[c][i] = p[c] as f32 / 255.0;
        }
    }
    let small: Vec<Vec<f32>> = planes.iter().map(|pl| resize_plane(pl, w, h, SIZE, SIZE)).collect();
    drop(planes);
    let mut input = vec![0f32; 3 * SIZE * SIZE];
    for i in 0..SIZE * SIZE {
        let g = grey_of_l(lab_l(small[0][i].clamp(0.0, 1.0), small[1][i].clamp(0.0, 1.0), small[2][i].clamp(0.0, 1.0)));
        input[i] = g;
        input[SIZE * SIZE + i] = g;
        input[2 * SIZE * SIZE + i] = g;
    }
    drop(small);
    if cancel.load(Ordering::Relaxed) {
        bail!("Cancelled");
    }
    progress(0.1);
    let mut net = Net::load(COLORIZE_MODEL, t.backend, Some((SIZE, SIZE)))?;
    let (shape, out) = net.run_safe([1, 3, SIZE, SIZE], &input, fell_back)?;
    if shape.len() != 4 || shape[1] != 2 || shape[2] != SIZE || shape[3] != SIZE {
        bail!("The colorize model returned an unexpected result");
    }
    progress(0.8);
    let a = resize_plane(&out[..SIZE * SIZE], SIZE, SIZE, w, h);
    let b = resize_plane(&out[SIZE * SIZE..], SIZE, SIZE, w, h);
    for (i, p) in px.data.chunks_exact_mut(step).enumerate() {
        let rgb = lab_to_srgb(light[i], a[i], b[i]);
        for c in 0..3 {
            p[c] = (rgb[c] * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    progress(1.0);
    Ok(())
}

/// Find scratches, dust and tears: returns how likely each pixel is damage
/// (0..1), at the picture's own size.
pub fn scratch_mask(px: &Pixels, t: &ToolOptions, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync), fell_back: &mut bool) -> Result<Vec<f32>> {
    let (w, h) = (px.w as usize, px.h as usize);
    let step = if px.alpha { 4 } else { 3 };
    let full = luma(&px.data, step);
    // The detector expects the picture's short side at 256 pixels, as its
    // authors run it: at that size a scratch is the thin line it was
    // trained to see.
    let f = w.min(h) as f32 / 256.0;
    let (lw, lh) = (((w as f32 / f).round() as usize).max(1), ((h as f32 / f).round() as usize).max(1));
    // Sampled the way the authors do it (plain bilinear, no smoothing
    // first): a hairline scratch keeps its contrast instead of fading.
    let mut small = vec![0f32; lw * lh];
    for y in 0..lh {
        let fy = (y as f32 + 0.5) * f - 0.5;
        for x in 0..lw {
            small[y * lw + x] = bilinear(&full, w, h, (x as f32 + 0.5) * f - 0.5, fy);
        }
    }
    drop(full);
    let (tile, pad) = (320usize, 32usize);
    let core = tile - 2 * pad;
    let mut net = Net::load("scratch-detector", t.backend, Some((tile, tile)))?;
    let reflect = |i: isize, n: usize| -> usize {
        if n == 1 {
            return 0;
        }
        let period = 2 * (n as isize - 1);
        let m = i.rem_euclid(period);
        (if m >= n as isize { period - m } else { m }) as usize
    };
    let (cols, rows) = (lw.div_ceil(core), lh.div_ceil(core));
    let mut out = vec![0f32; lw * lh];
    let mut done = 0f32;
    for ty in 0..rows {
        for tx in 0..cols {
            if cancel.load(Ordering::Relaxed) {
                bail!("Cancelled");
            }
            let (x0, y0) = (tx * core, ty * core);
            let mut input = vec![0f32; tile * tile];
            for yy in 0..tile {
                let sy = reflect(y0 as isize + yy as isize - pad as isize, lh);
                for xx in 0..tile {
                    let sx = reflect(x0 as isize + xx as isize - pad as isize, lw);
                    input[yy * tile + xx] = small[sy * lw + sx].clamp(0.0, 1.0) * 2.0 - 1.0;
                }
            }
            let (shape, data) = net.run_safe([1, 1, tile, tile], &input, fell_back)?;
            if shape.len() != 4 || shape[2] != tile || shape[3] != tile {
                bail!("The scratch detector returned an unexpected result");
            }
            for yy in 0..core.min(lh - y0) {
                for xx in 0..core.min(lw - x0) {
                    out[(y0 + yy) * lw + x0 + xx] = data[(yy + pad) * tile + xx + pad];
                }
            }
            done += 1.0;
            progress(done / (cols * rows) as f32);
        }
    }
    Ok(resize_plane(&out, lw, lh, w, h))
}

/// Grow a yes/no mask by `r` pixels.
fn dilate(mask: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    if r == 0 {
        return mask.to_vec();
    }
    let mut rows = vec![false; w * h];
    for y in 0..h {
        let mut last: Option<usize> = None;
        // Forward then backward: distance to the nearest set pixel in the row.
        for x in 0..w {
            if mask[y * w + x] {
                last = Some(x);
            }
            if last.is_some_and(|l| x - l <= r) {
                rows[y * w + x] = true;
            }
        }
        last = None;
        for x in (0..w).rev() {
            if mask[y * w + x] {
                last = Some(x);
            }
            if last.is_some_and(|l| l - x <= r) {
                rows[y * w + x] = true;
            }
        }
    }
    let mut out = vec![false; w * h];
    for x in 0..w {
        let mut last: Option<usize> = None;
        for y in 0..h {
            if rows[y * w + x] {
                last = Some(y);
            }
            if last.is_some_and(|l| y - l <= r) {
                out[y * w + x] = true;
            }
        }
        last = None;
        for y in (0..h).rev() {
            if rows[y * w + x] {
                last = Some(y);
            }
            if last.is_some_and(|l| l - y <= r) {
                out[y * w + x] = true;
            }
        }
    }
    out
}

/// Fill the marked pixels from their surroundings (push-pull): the picture
/// is averaged down until the holes close, then built back up, so each hole
/// takes the colours around it and wide holes get a smooth blend.
pub fn inpaint(rgb: &mut [u8], w: usize, h: usize, hole: &[bool]) {
    struct Level {
        w: usize,
        h: usize,
        colour: Vec<f32>,
        weight: Vec<f32>,
    }
    let mut levels = vec![Level {
        w,
        h,
        colour: rgb.iter().map(|v| *v as f32).collect(),
        weight: hole.iter().map(|m| if *m { 0.0 } else { 1.0 }).collect(),
    }];
    while levels.last().is_some_and(|l| (l.w > 1 || l.h > 1) && l.weight.iter().any(|v| *v < 1.0)) {
        let l = levels.last().unwrap();
        let (nw, nh) = (l.w.div_ceil(2), l.h.div_ceil(2));
        let mut colour = vec![0f32; nw * nh * 3];
        let mut weight = vec![0f32; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let (mut sum, mut acc) = (0f32, [0f32; 3]);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((2 * x + dx).min(l.w - 1), (2 * y + dy).min(l.h - 1));
                    let wt = l.weight[sy * l.w + sx];
                    sum += wt;
                    for c in 0..3 {
                        acc[c] += l.colour[(sy * l.w + sx) * 3 + c] * wt;
                    }
                }
                if sum > 0.0 {
                    for c in 0..3 {
                        colour[(y * nw + x) * 3 + c] = acc[c] / sum;
                    }
                }
                weight[y * nw + x] = sum.min(1.0);
            }
        }
        levels.push(Level { w: nw, h: nh, colour, weight });
    }
    for i in (0..levels.len() - 1).rev() {
        let (fine, coarse) = levels.split_at_mut(i + 1);
        let (fine, coarse) = (&mut fine[i], &coarse[0]);
        for y in 0..fine.h {
            let fy = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (coarse.h - 1) as f32);
            let (y0, ty) = (fy as usize, fy.fract());
            let y1 = (y0 + 1).min(coarse.h - 1);
            for x in 0..fine.w {
                let wt = fine.weight[y * fine.w + x];
                if wt >= 1.0 {
                    continue;
                }
                let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (coarse.w - 1) as f32);
                let (x0, tx) = (fx as usize, fx.fract());
                let x1 = (x0 + 1).min(coarse.w - 1);
                for c in 0..3 {
                    let g = |xx: usize, yy: usize| coarse.colour[(yy * coarse.w + xx) * 3 + c];
                    let up = (g(x0, y0) * (1.0 - tx) + g(x1, y0) * tx) * (1.0 - ty) + (g(x0, y1) * (1.0 - tx) + g(x1, y1) * tx) * ty;
                    let v = &mut fine.colour[(y * fine.w + x) * 3 + c];
                    *v = *v * wt + up * (1.0 - wt);
                }
                fine.weight[y * fine.w + x] = 1.0;
            }
        }
    }
    for (i, m) in hole.iter().enumerate() {
        if *m {
            for c in 0..3 {
                rgb[i * 3 + c] = (levels[0].colour[i * 3 + c] + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Repair Scratches. Returns the share of the picture that was repaired
/// (0 when nothing was found).
pub fn repair_scratches(px: &mut Pixels, t: &ToolOptions, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync), fell_back: &mut bool) -> Result<f32> {
    let (w, h) = (px.w as usize, px.h as usize);
    let soft = scratch_mask(px, t, cancel, &|p| progress(p * 0.8), fell_back)?;
    // The published threshold for this detector.
    let hard: Vec<bool> = soft.iter().map(|v| *v >= 0.4).collect();
    drop(soft);
    let found = hard.iter().filter(|m| **m).count() as f32 / hard.len().max(1) as f32;
    // Next to nothing: a clean photo. A third of the picture: the detector
    // is confused (not an old print), and filling that much would ruin it.
    if !(0.0002..=0.3).contains(&found) {
        return Ok(0.0);
    }
    // Cover the soft rim of each scratch too.
    let grow = ((w.min(h) as f32 / 256.0).ceil() as usize + 1).clamp(2, 24);
    let hole = dilate(&hard, w, h, grow);
    let step = if px.alpha { 4 } else { 3 };
    let mut rgb: Vec<u8> = if px.alpha { px.data.chunks_exact(step).flat_map(|p| [p[0], p[1], p[2]]).collect() } else { std::mem::take(&mut px.data) };
    inpaint(&mut rgb, w, h, &hole);
    if px.alpha {
        replace_rgb(px, &rgb);
    } else {
        px.data = rgb;
    }
    progress(1.0);
    Ok(hole.iter().filter(|m| **m).count() as f32 / hole.len().max(1) as f32)
}

fn stage_name(s: &Stage) -> &'static str {
    match s {
        Stage::Scratches => "scratch repair",
        Stage::Denoise(_) => "noise removal",
        Stage::Deblur => "blur removal",
        Stage::Upscale(_) => "upscale",
        Stage::Faces => "face enhancement",
        Stage::Colorize => "colourising",
    }
}

pub fn run(input: &Path, t: &ToolOptions, opts: &Options, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Converted> {
    let loaded = image_conv::load(input, None)?;
    let mut px = loaded.px;
    let (stages, suffix) = match t.tool {
        Tool::Restore => (plan(&px, t).stages, "-restored"),
        Tool::Faces => (vec![Stage::Faces], "-faces-enhanced"),
        Tool::Denoise => (vec![Stage::Denoise(t.strength)], "-denoised"),
        Tool::Deblur => (vec![Stage::Deblur], "-deblurred"),
        Tool::Scratches => (vec![Stage::Scratches], "-repaired"),
        Tool::Colorize => (vec![Stage::Colorize], "-colorized"),
        _ => bail!("Not a restoration tool"),
    };
    let auto = t.tool == Tool::Restore;
    // The plan may need models that the fixed list did not cover.
    let needed: Vec<&str> = stages.iter().flat_map(|s| s.models()).collect();
    if let Some(m) = models::missing(&needed).first() {
        return Err(models::not_installed(m));
    }
    let mut fell_back = false;
    let mut applied: Vec<String> = Vec::new();
    let mut skipped: Vec<&str> = Vec::new();
    let count = stages.len().max(1) as f32;
    for (i, stage) in stages.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        let part = |p: f32| progress((i as f32 + p.clamp(0.0, 1.0)) / count * 0.95);
        match stage {
            Stage::Scratches => {
                let share = repair_scratches(&mut px, t, cancel, &part, &mut fell_back)?;
                if share > 0.0 {
                    applied.push(stage_name(stage).into());
                } else {
                    skipped.push("No scratches were found");
                }
            }
            Stage::Denoise(strength) => {
                denoise(&mut px, t, *strength, cancel, &part, &mut fell_back)?;
                applied.push(stage_name(stage).into());
            }
            Stage::Upscale(factor) => {
                let big = upscale::run_model(&px, "realesr-general-x4v3", t, cancel, &part, &mut fell_back)?;
                px = if *factor == 4 { big } else { big.resize_exact(px.w * factor, px.h * factor)? };
                applied.push(format!("{factor}x upscale"));
            }
            Stage::Faces => {
                let strength = if auto { Strength::Standard } else { t.strength };
                let done = faces::enhance(&mut px, t, strength, cancel, &part, &mut fell_back)?;
                if done.restored > 0 {
                    applied.push(if done.restored == 1 { "1 face".into() } else { format!("{} faces", done.restored) });
                } else if done.large > 0 {
                    skipped.push("The faces are already sharper than enhancing could make them");
                } else {
                    skipped.push("No faces were found");
                }
            }
            Stage::Deblur => bail!("Remove Blur is not available in this version"),
            Stage::Colorize => {
                colorize(&mut px, t, cancel, &part, &mut fell_back)?;
                applied.push(stage_name(stage).into());
            }
        }
    }
    if applied.is_empty() {
        let why = if auto && skipped.is_empty() { "This photo did not need restoring" } else { skipped.first().copied().unwrap_or("Nothing needed doing") };
        return Ok(Converted { output: None, note: Some(why.to_string()) });
    }
    let format = output_format(input, t, px.alpha);
    let mut done = save(input, &px, loaded.icc.as_deref(), suffix, &format, opts)?;
    let mut notes: Vec<String> = Vec::new();
    if auto {
        notes.push(format!("Applied {}", applied.join(", ")));
    }
    if fell_back {
        notes.push("The graphics card could not finish, so the processor did".into());
    }
    if !notes.is_empty() {
        done.note = Some(notes.join(". "));
    }
    progress(1.0);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inpaint_fills_a_scratch_from_its_surroundings() {
        // A left-to-right ramp with a vertical scratch through it.
        let (w, h) = (64usize, 32usize);
        let mut rgb: Vec<u8> = (0..w * h).flat_map(|i| [((i % w) * 4) as u8; 3]).collect();
        let original = rgb.clone();
        let mut hole = vec![false; w * h];
        for y in 0..h {
            for x in 30..33 {
                hole[y * w + x] = true;
                rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        inpaint(&mut rgb, w, h, &hole);
        for i in 0..w * h {
            let diff = (rgb[i * 3] as i32 - original[i * 3] as i32).abs();
            if hole[i] {
                assert!(diff <= 10, "pixel {i} is off by {diff}");
            } else {
                assert_eq!(diff, 0);
            }
        }
    }

    #[test]
    fn dilate_grows_by_the_radius() {
        let (w, h) = (9usize, 9usize);
        let mut m = vec![false; w * h];
        m[4 * w + 4] = true;
        let d = dilate(&m, w, h, 2);
        assert!(d[4 * w + 2] && d[4 * w + 6] && d[2 * w + 4] && d[6 * w + 6]);
        assert!(!d[4 * w + 1] && !d[w + 4]);
        assert_eq!(d.iter().filter(|v| **v).count(), 25);
    }

    #[test]
    fn auto_plan_is_cautious_with_a_clean_large_colour_photo() {
        let px = super::super::analyze::tests::scene(1600, 1200);
        let t = ToolOptions { tool: Tool::Restore, ..ToolOptions::default() };
        let p = plan(&px, &t);
        assert!(!p.stages.iter().any(|s| matches!(s, Stage::Scratches | Stage::Denoise(_) | Stage::Upscale(_) | Stage::Colorize | Stage::Deblur)), "{:?}", p.stages);
    }
}
