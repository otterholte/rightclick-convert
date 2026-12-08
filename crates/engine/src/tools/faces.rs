//! Enhance Faces: YuNet finds faces and their five landmarks, each face is
//! straightened to GFPGAN's 512 x 512 template, restored, and blended back
//! with a soft edge. Everything outside the faces is left untouched.

use super::runtime::Net;
use super::{Strength, ToolOptions};
use crate::image_conv::Pixels;
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicBool, Ordering};

const DET: usize = 640;
/// How sure the detector must be. 0.7 missed real faces (an 1860s portrait
/// scored 0.69); the faces it lets through below that were all real in the
/// test photos, and a stray one is too small to be enhanced anyway.
const MIN_SCORE: f32 = 0.62;
const FACE: usize = 512;
/// Where GFPGAN expects eyes, nose and mouth corners (FFHQ alignment).
const TEMPLATE: [[f32; 2]; 5] =
    [[192.98138, 239.94708], [318.90277, 240.1936], [256.63416, 314.01935], [201.26117, 371.41043], [313.08905, 371.15118]];

#[derive(Clone, Debug)]
pub struct Face {
    /// x, y, width, height in picture pixels.
    pub rect: [f32; 4],
    /// Left eye, right eye, nose, left and right mouth corner (as seen).
    pub points: [[f32; 2]; 5],
    pub score: f32,
}

/// Run the detector on one region of the picture, shrunk to fit its input.
fn detect_region(px: &Pixels, net: &mut Net, region: [usize; 4], fit: usize, fell_back: &mut bool) -> Result<Vec<Face>> {
    let [x0, y0, rw, rh] = region;
    let step = if px.alpha { 4 } else { 3 };
    let mut crop = Vec::with_capacity(rw * rh * 3);
    for y in y0..y0 + rh {
        for x in x0..x0 + rw {
            let p = (y * px.w as usize + x) * step;
            crop.extend_from_slice(&px.data[p..p + 3]);
        }
    }
    let scale = (fit.min(DET) as f32 / rw.max(rh) as f32).min(1.0);
    let (sw, sh) = (((rw as f32 * scale).round() as usize).clamp(1, DET), ((rh as f32 * scale).round() as usize).clamp(1, DET));
    let crop = Pixels { w: rw as u32, h: rh as u32, alpha: false, data: crop };
    let small = if (sw, sh) == (rw, rh) { crop } else { crop.resize_exact(sw as u32, sh as u32)? };
    // The detector wants blue, green, red in 0..255, on a black canvas.
    let plane = DET * DET;
    let mut input = vec![0f32; 3 * plane];
    for y in 0..sh {
        for x in 0..sw {
            let p = (y * sw + x) * 3;
            let o = y * DET + x;
            input[o] = small.data[p + 2] as f32;
            input[plane + o] = small.data[p + 1] as f32;
            input[2 * plane + o] = small.data[p] as f32;
        }
    }
    let outs = match net.run_all([1, 3, DET, DET], input.clone()) {
        Ok(o) => o,
        Err(e) => {
            if net.device != super::runtime::Device::Gpu {
                return Err(e);
            }
            net.fall_back_to_cpu()?;
            *fell_back = true;
            net.run_all([1, 3, DET, DET], input)?
        }
    };
    if outs.len() < 12 {
        bail!("The face detector returned an unexpected result");
    }
    let (sx, sy) = (rw as f32 / sw as f32, rh as f32 / sh as f32);
    let mut faces = Vec::new();
    for (i, stride) in [8usize, 16, 32].into_iter().enumerate() {
        let cols = DET / stride;
        let (cls, obj, bbox, kps) = (&outs[i].1, &outs[i + 3].1, &outs[i + 6].1, &outs[i + 9].1);
        if cls.len() < cols * cols || obj.len() < cols * cols || bbox.len() < cols * cols * 4 || kps.len() < cols * cols * 10 {
            bail!("The face detector returned an unexpected result");
        }
        let s = stride as f32;
        for r in 0..cols {
            for c in 0..cols {
                let idx = r * cols + c;
                let score = (cls[idx].clamp(0.0, 1.0) * obj[idx].clamp(0.0, 1.0)).sqrt();
                if score < MIN_SCORE {
                    continue;
                }
                let cx = (c as f32 + bbox[idx * 4]) * s;
                let cy = (r as f32 + bbox[idx * 4 + 1]) * s;
                let w = bbox[idx * 4 + 2].exp() * s;
                let h = bbox[idx * 4 + 3].exp() * s;
                let mut points = [[0f32; 2]; 5];
                for (n, pt) in points.iter_mut().enumerate() {
                    pt[0] = (kps[idx * 10 + 2 * n] + c as f32) * s * sx + x0 as f32;
                    pt[1] = (kps[idx * 10 + 2 * n + 1] + r as f32) * s * sy + y0 as f32;
                }
                faces.push(Face {
                    rect: [(cx - w / 2.0) * sx + x0 as f32, (cy - h / 2.0) * sy + y0 as f32, w * sx, h * sy],
                    points,
                    score,
                });
            }
        }
    }
    Ok(faces)
}

fn overlap(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    let inter = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    // Measured against the smaller box, so a face found whole and again cut
    // in half by a tile edge counts as one.
    inter / (a[2] * a[3]).min(b[2] * b[3]).max(1e-6)
}

/// Find the faces in a picture. Large pictures are also searched in
/// overlapping quarters, so small faces in a group photo are not missed.
pub fn detect(px: &Pixels, net: &mut Net, fell_back: &mut bool) -> Result<Vec<Face>> {
    let (w, h) = (px.w as usize, px.h as usize);
    // The detector sees each face best at a certain size, so the whole
    // picture is searched twice: fitted to 640 pixels (small faces) and to
    // 320 (a face that fills the picture, which at 640 is too big for it).
    let longest = w.max(h);
    let mut regions = vec![([0, 0, w, h], DET, false)];
    if longest > 400 {
        regions.push(([0, 0, w, h], 320, false));
    }
    if longest > 1400 {
        let n = if longest > 3600 { 3 } else { 2 };
        let (tw, th) = ((w as f32 / n as f32 * 1.25) as usize, (h as f32 / n as f32 * 1.25) as usize);
        let (tw, th) = (tw.min(w), th.min(h));
        for j in 0..n {
            for i in 0..n {
                let x = if n == 1 { 0 } else { (w - tw) * i / (n - 1) };
                let y = if n == 1 { 0 } else { (h - th) * j / (n - 1) };
                regions.push(([x, y, tw, th], DET, true));
            }
        }
    }
    let mut all = Vec::new();
    for (region, fit, tile) in regions {
        let mut found = detect_region(px, net, region, fit, fell_back)?;
        if tile {
            // A face touching a quarter's inner edge is probably cut off; the
            // neighbouring quarter or the whole-picture pass has it complete.
            let [x0, y0, rw, rh] = region;
            found.retain(|f| {
                let m = 2.0;
                let left = x0 > 0 && f.rect[0] < x0 as f32 + m;
                let top = y0 > 0 && f.rect[1] < y0 as f32 + m;
                let right = x0 + rw < w && f.rect[0] + f.rect[2] > (x0 + rw) as f32 - m;
                let bottom = y0 + rh < h && f.rect[1] + f.rect[3] > (y0 + rh) as f32 - m;
                !(left || top || right || bottom)
            });
        }
        all.extend(found);
    }
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Face> = Vec::new();
    for f in all {
        if f.rect[2] < 4.0 || f.rect[3] < 4.0 {
            continue;
        }
        if kept.iter().all(|k| overlap(&k.rect, &f.rect) < 0.45) {
            kept.push(f);
        }
    }
    Ok(kept)
}

/// The rotation, scale and shift that best maps `from` onto `to` (least
/// squares). Returns [a, b, tx, ty] for x' = a x - b y + tx, y' = b x + a y + ty.
pub fn similarity(from: &[[f32; 2]; 5], to: &[[f32; 2]; 5]) -> [f32; 4] {
    let n = from.len() as f32;
    let mean = |p: &[[f32; 2]; 5]| {
        let s = p.iter().fold([0f32; 2], |a, v| [a[0] + v[0], a[1] + v[1]]);
        [s[0] / n, s[1] / n]
    };
    let (mf, mt) = (mean(from), mean(to));
    let (mut re, mut im, mut norm) = (0f32, 0f32, 0f32);
    for (p, q) in from.iter().zip(to) {
        let (px, py) = (p[0] - mf[0], p[1] - mf[1]);
        let (qx, qy) = (q[0] - mt[0], q[1] - mt[1]);
        re += px * qx + py * qy;
        im += px * qy - py * qx;
        norm += px * px + py * py;
    }
    let norm = norm.max(1e-9);
    let (a, b) = (re / norm, im / norm);
    [a, b, mt[0] - (a * mf[0] - b * mf[1]), mt[1] - (b * mf[0] + a * mf[1])]
}

fn invert(m: &[f32; 4]) -> [f32; 4] {
    let [a, b, tx, ty] = *m;
    let d = (a * a + b * b).max(1e-12);
    let (ia, ib) = (a / d, -b / d);
    [ia, ib, -(ia * tx - ib * ty), -(ib * tx + ia * ty)]
}

#[inline]
fn apply(m: &[f32; 4], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x - m[1] * y + m[2], m[1] * x + m[0] * y + m[3])
}

/// Bilinear sample of interleaved 8-bit pixels, edges repeated.
#[inline]
fn sample_u8(data: &[u8], w: usize, h: usize, step: usize, x: f32, y: f32) -> [f32; 3] {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let mut out = [0f32; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let p = |xx: usize, yy: usize| data[(yy * w + xx) * step + c] as f32;
        let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
        let bottom = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
        *o = top * (1.0 - ty) + bottom * ty;
    }
    out
}

/// How much of the restored square is used at (u, v): all of it around the
/// face, fading to nothing before the square's edge.
#[inline]
fn feather(u: f32, v: f32) -> f32 {
    let half = FACE as f32 / 2.0;
    let (dx, dy) = (((u - half) / half).abs(), ((v - half) / half).abs());
    let r = (dx.powi(4) + dy.powi(4)).powf(0.25);
    let t = ((0.97 - r) / 0.27).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub struct Enhanced {
    pub restored: usize,
    /// Faces left alone because they are already sharper than the model's output.
    pub large: usize,
}

/// Restore the faces in `px` in place.
pub fn enhance(
    px: &mut Pixels,
    t: &ToolOptions,
    strength: Strength,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
    fell_back: &mut bool,
) -> Result<Enhanced> {
    let (w, h) = (px.w as usize, px.h as usize);
    let step = if px.alpha { 4 } else { 3 };
    let faces = {
        let mut det = Net::load("yunet", t.backend, None)?;
        detect(px, &mut det, fell_back)?
    };
    progress(0.1);
    let mut result = Enhanced { restored: 0, large: 0 };
    if faces.is_empty() {
        return Ok(result);
    }
    let mix = strength.pick(0.55, 0.8, 1.0);
    let mut net = Net::load("gfpgan", t.backend, Some((FACE, FACE)))?;
    let total = faces.len() as f32;
    for (n, face) in faces.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        progress(0.1 + 0.9 * n as f32 / total);
        // Template pixels per picture pixel.
        let to_template = similarity(&face.points, &TEMPLATE);
        let zoom = (to_template[0] * to_template[0] + to_template[1] * to_template[1]).sqrt();
        // A face that fills more than the model's 512 pixels would come back
        // softer than it went in. A face of a few pixels cannot be lined up.
        if zoom < 0.62 {
            result.large += 1;
            continue;
        }
        if zoom > 18.0 {
            continue;
        }
        let to_picture = invert(&to_template);
        let plane = FACE * FACE;
        let mut input = vec![0f32; 3 * plane];
        for v in 0..FACE {
            for u in 0..FACE {
                let (x, y) = apply(&to_picture, u as f32, v as f32);
                let p = sample_u8(&px.data, w, h, step, x, y);
                let o = v * FACE + u;
                for c in 0..3 {
                    input[c * plane + o] = p[c] / 127.5 - 1.0;
                }
            }
        }
        let (shape, out) = net.run_safe([1, 3, FACE, FACE], &input, fell_back)?;
        if shape.len() != 4 || shape[1] != 3 || shape[2] != FACE || shape[3] != FACE {
            bail!("The face model returned an unexpected result");
        }
        // Blend back over the part of the picture the square covers.
        let corners = [(0.0, 0.0), (FACE as f32, 0.0), (0.0, FACE as f32), (FACE as f32, FACE as f32)].map(|(u, v)| apply(&to_picture, u, v));
        let min_x = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let max_x = (corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil().max(0.0) as usize).min(w.saturating_sub(1));
        let min_y = corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let max_y = (corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil().max(0.0) as usize).min(h.saturating_sub(1));
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let (u, v) = apply(&to_template, x as f32, y as f32);
                if !(0.0..=(FACE - 1) as f32).contains(&u) || !(0.0..=(FACE - 1) as f32).contains(&v) {
                    continue;
                }
                let k = feather(u, v) * mix;
                if k <= 0.0 {
                    continue;
                }
                let (u0, v0) = (u as usize, v as usize);
                let (u1, v1) = ((u0 + 1).min(FACE - 1), (v0 + 1).min(FACE - 1));
                let (tu, tv) = (u - u0 as f32, v - v0 as f32);
                let p = (y * w + x) * step;
                for c in 0..3 {
                    let g = |uu: usize, vv: usize| out[c * plane + vv * FACE + uu];
                    let top = g(u0, v0) * (1.0 - tu) + g(u1, v0) * tu;
                    let bottom = g(u0, v1) * (1.0 - tu) + g(u1, v1) * tu;
                    let restored = ((top * (1.0 - tv) + bottom * tv).clamp(-1.0, 1.0) + 1.0) * 127.5;
                    let old = px.data[p + c] as f32;
                    px.data[p + c] = (old + (restored - old) * k + 0.5).clamp(0.0, 255.0) as u8;
                }
            }
        }
        result.restored += 1;
    }
    progress(1.0);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_recovers_a_known_transform() {
        // Rotate by 30 degrees, scale by 2, shift by (10, -5).
        let (s, c) = (30f32.to_radians().sin() * 2.0, 30f32.to_radians().cos() * 2.0);
        let known = [c, s, 10.0, -5.0];
        let from = TEMPLATE;
        let mut to = [[0f32; 2]; 5];
        for (p, q) in from.iter().zip(to.iter_mut()) {
            let (x, y) = apply(&known, p[0], p[1]);
            *q = [x, y];
        }
        let m = similarity(&from, &to);
        for (a, b) in m.iter().zip(known) {
            assert!((a - b).abs() < 1e-2, "{m:?}");
        }
        let back = invert(&m);
        let (x, y) = apply(&back, to[2][0], to[2][1]);
        assert!((x - from[2][0]).abs() < 0.05 && (y - from[2][1]).abs() < 0.05);
    }

    #[test]
    fn feather_is_full_in_the_middle_and_zero_at_the_edge() {
        assert_eq!(feather(256.0, 256.0), 1.0);
        assert_eq!(feather(256.0, 330.0), 1.0);
        assert_eq!(feather(0.0, 256.0), 0.0);
        assert_eq!(feather(511.0, 511.0), 0.0);
        let mid = feather(256.0, 470.0);
        assert!(mid > 0.0 && mid < 1.0);
    }

    #[test]
    fn overlapping_boxes() {
        assert!(overlap(&[0.0, 0.0, 10.0, 10.0], &[2.0, 2.0, 4.0, 4.0]) > 0.99);
        assert_eq!(overlap(&[0.0, 0.0, 10.0, 10.0], &[20.0, 20.0, 4.0, 4.0]), 0.0);
    }
}
