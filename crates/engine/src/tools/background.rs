//! Remove Background: IS-Net (or the small U2-Net) finds the subject, a
//! guided filter makes the cut-out follow the picture's real edges, and the
//! edge pixels are cleaned of the old background's colour.

use super::filters::{bilinear as sample, box_blur, guided_filter, luma, resize_plane};
use super::runtime::Net;
use super::{output_format, parse_colour, save, ToolOptions};
use crate::image_conv::{self, Converted, Pixels};
use crate::Options;
use anyhow::{anyhow, bail, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub fn model_for(t: &ToolOptions) -> &'static str {
    if t.small_model {
        "u2netp"
    } else {
        "isnet-general"
    }
}

struct Spec {
    size: usize,
    mean: [f32; 3],
    std: [f32; 3],
}

fn spec(model_id: &str) -> Spec {
    match model_id {
        "u2netp" | "u2net" => Spec { size: 320, mean: [0.485, 0.456, 0.406], std: [0.229, 0.224, 0.225] },
        _ => Spec { size: 1024, mean: [0.5, 0.5, 0.5], std: [1.0, 1.0, 1.0] },
    }
}

/// How much of each pixel is subject (0..1), at the picture's own size.
pub fn mask(px: &Pixels, model_id: &str, t: &ToolOptions, fell_back: &mut bool) -> Result<Vec<f32>> {
    let s = spec(model_id);
    let rgb = Pixels { w: px.w, h: px.h, alpha: false, data: px.rgb_on_white().into_owned() };
    let small = rgb.resize_exact(s.size as u32, s.size as u32)?;
    let peak = small.data.iter().copied().max().unwrap_or(255).max(1) as f32;
    let plane = s.size * s.size;
    let mut input = vec![0f32; 3 * plane];
    for (i, p) in small.data.chunks_exact(3).enumerate() {
        for c in 0..3 {
            input[c * plane + i] = (p[c] as f32 / peak - s.mean[c]) / s.std[c];
        }
    }
    let mut net = Net::load(model_id, t.backend, Some((s.size, s.size)))?;
    let (shape, out) = net.run_safe([1, 3, s.size, s.size], &input, fell_back)?;
    if shape.len() != 4 || shape[2] * shape[3] != plane || out.len() < plane {
        bail!("The background model returned an unexpected result");
    }
    let m = &out[..plane];
    let (lo, hi) = m.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let span = (hi - lo).max(1e-6);
    let m: Vec<f32> = m.iter().map(|v| (v - lo) / span).collect();
    Ok(resize_plane(&m, s.size, s.size, px.w as usize, px.h as usize).into_iter().map(|v| v.clamp(0.0, 1.0)).collect())
}

/// Make the soft model mask follow the picture's own edges. Works at a
/// reduced size (the mask has no more detail than that) and applies the
/// result at full size, so a 50 megapixel photo costs no more than a small one.
pub fn refine(px: &Pixels, mask: &[f32]) -> Vec<f32> {
    let (w, h) = (px.w as usize, px.h as usize);
    let step = if px.alpha { 4 } else { 3 };
    let full_luma = luma(&px.data, step);
    let longest = w.max(h);
    let f = (longest as f32 / 1536.0).max(1.0);
    let (lw, lh) = (((w as f32 / f).round() as usize).max(1), ((h as f32 / f).round() as usize).max(1));
    let low_luma = resize_plane(&full_luma, w, h, lw, lh);
    let low_mask = resize_plane(mask, w, h, lw, lh);
    let r = ((lw.max(lh) as f32 / 1024.0 * 5.0).round() as usize).max(2);
    let (a, b) = guided_filter(&low_luma, &low_mask, lw, lh, r, 1e-4);
    let (sx, sy) = (lw as f32 / w as f32, lh as f32 / h as f32);
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let fy = (y as f32 + 0.5) * sy - 0.5;
        for x in 0..w {
            let i = y * w + x;
            let m = mask[i];
            // Sure areas stay exactly as the model said.
            if m <= 0.004 || m >= 0.996 {
                out[i] = m;
                continue;
            }
            let fx = (x as f32 + 0.5) * sx - 0.5;
            let q = sample(&a, lw, lh, fx, fy) * full_luma[i] + sample(&b, lw, lh, fx, fy);
            // A little extra contrast: haze around the subject goes, soft
            // edges such as hair stay soft.
            out[i] = ((q - 0.04) / 0.92).clamp(0.0, 1.0);
        }
    }
    out
}

/// The subject's own colour at its edges. A pixel that is half subject and
/// half old background would carry a coloured fringe onto a new background;
/// this estimates what the subject alone looked like there (Forte and
/// Pitie's blur-fusion estimate, computed small and applied at full size).
pub fn decontaminate(px: &Pixels, alpha: &[f32]) -> Vec<u8> {
    let (w, h) = (px.w as usize, px.h as usize);
    let step = if px.alpha { 4 } else { 3 };
    let longest = w.max(h);
    let f = (longest as f32 / 1024.0).max(1.0);
    let (lw, lh) = (((w as f32 / f).round() as usize).max(1), ((h as f32 / f).round() as usize).max(1));
    let n = lw * lh;
    let la = resize_plane(alpha, w, h, lw, lh);
    let mut chans: Vec<Vec<f32>> = Vec::with_capacity(3);
    for c in 0..3 {
        let full: Vec<f32> = px.data.chunks_exact(step).map(|p| p[c] as f32 / 255.0).collect();
        chans.push(resize_plane(&full, w, h, lw, lh));
    }
    let mut fg = chans.clone();
    let mut bg = chans.clone();
    for (pass, r) in [(0usize, (lw.max(lh) / 12).max(4)), (1, (lw.max(lh) / 170).max(2))] {
        let blur_a = box_blur(&la, lw, lh, r);
        for c in 0..3 {
            let fa: Vec<f32> = (0..n).map(|i| fg[c][i] * la[i]).collect();
            let ba: Vec<f32> = (0..n).map(|i| bg[c][i] * (1.0 - la[i])).collect();
            let bfa = box_blur(&fa, lw, lh, r);
            let bba = box_blur(&ba, lw, lh, r);
            for i in 0..n {
                let f_hat = bfa[i] / (blur_a[i] + 1e-5);
                let b_hat = bba[i] / (1.0 - blur_a[i] + 1e-5);
                let a = la[i];
                let f = f_hat + a * (chans[c][i] - a * f_hat - (1.0 - a) * b_hat);
                fg[c][i] = f.clamp(0.0, 1.0);
                if pass == 0 {
                    bg[c][i] = b_hat.clamp(0.0, 1.0);
                }
            }
        }
    }
    let (sx, sy) = (lw as f32 / w as f32, lh as f32 / h as f32);
    let mut out = vec![0u8; w * h * 3];
    for y in 0..h {
        let fy = (y as f32 + 0.5) * sy - 0.5;
        for x in 0..w {
            let i = y * w + x;
            let p = &px.data[i * step..i * step + 3];
            let a = alpha[i];
            let o = &mut out[i * 3..i * 3 + 3];
            if a >= 0.996 || a <= 0.004 {
                o.copy_from_slice(p);
                continue;
            }
            let fx = (x as f32 + 0.5) * sx - 0.5;
            for c in 0..3 {
                // Keep the picture's own fine detail: move the pixel by the
                // difference between the small estimate and the small picture.
                let shift = sample(&fg[c], lw, lh, fx, fy) - sample(&chans[c], lw, lh, fx, fy);
                let v = p[c] as f32 / 255.0 + shift * (1.0 - a);
                o[c] = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
    out
}

pub fn remove(
    input: &Path,
    t: &ToolOptions,
    opts: &Options,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<Converted> {
    let fill = match &t.background {
        Some(c) if !c.trim().is_empty() => Some(parse_colour(c).ok_or_else(|| anyhow!("{c} is not a colour like #ffffff"))?),
        _ => None,
    };
    let loaded = image_conv::load(input, None)?;
    let px = loaded.px;
    progress(0.05);
    let mut fell_back = false;
    let raw = mask(&px, model_for(t), t, &mut fell_back)?;
    progress(0.6);
    if cancel.load(Ordering::Relaxed) {
        bail!("Cancelled");
    }
    let mut alpha = refine(&px, &raw);
    drop(raw);
    // A picture that already had transparency keeps it.
    if px.alpha {
        for (a, p) in alpha.iter_mut().zip(px.data.chunks_exact(4)) {
            *a = a.min(p[3] as f32 / 255.0);
        }
    }
    progress(0.75);
    let rgb = decontaminate(&px, &alpha);
    progress(0.9);
    let n = alpha.len();
    let out = match fill {
        Some(colour) => {
            let mut data = Vec::with_capacity(n * 3);
            for i in 0..n {
                let a = alpha[i];
                for c in 0..3 {
                    data.push((rgb[i * 3 + c] as f32 * a + colour[c] as f32 * (1.0 - a) + 0.5) as u8);
                }
            }
            Pixels { w: px.w, h: px.h, alpha: false, data }
        }
        None => {
            let mut data = Vec::with_capacity(n * 4);
            for i in 0..n {
                data.extend_from_slice(&[rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2], (alpha[i] * 255.0 + 0.5) as u8]);
            }
            Pixels { w: px.w, h: px.h, alpha: true, data }
        }
    };
    let subject = alpha.iter().filter(|a| **a > 0.5).count() as f64 / n.max(1) as f64;
    let format = output_format(input, t, out.alpha);
    let mut done = save(input, &out, loaded.icc.as_deref(), "-no-background", &format, opts)?;
    let mut notes: Vec<&str> = Vec::new();
    if subject < 0.002 {
        notes.push("No clear subject was found, so almost everything was removed");
    }
    if fell_back {
        notes.push("The graphics card could not finish, so the processor did");
    }
    if !notes.is_empty() {
        done.note = Some(notes.join(". "));
    }
    progress(1.0);
    Ok(done)
}
