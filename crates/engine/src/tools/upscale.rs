//! Resize (plain Lanczos) and AI upscaling (Real-ESRGAN).

use super::runtime::Net;
use super::tile::{self, Tiling};
use super::{output_format, save, ToolOptions, UpscaleModel};
use crate::image_conv::{self, Converted, Pixels};
use crate::Options;
use anyhow::{bail, Result};
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// The biggest picture the upscaler will make. 250 megapixels is 750 MB of
/// pixels in memory, about what an 8 GB computer can encode comfortably.
pub const MAX_OUTPUT_MP: f64 = 250.0;

pub fn model_for(m: UpscaleModel) -> Option<&'static str> {
    match m {
        UpscaleModel::Fast => Some("realesr-general-x4v3"),
        UpscaleModel::Quality | UpscaleModel::Balanced => Some("realesrgan-x4plus"),
        UpscaleModel::Artwork => Some("realesrgan-anime"),
        UpscaleModel::Lanczos => None,
    }
}

/// Memory a model needs: (MB per megapixel of tile, fixed MB, largest tile
/// worth using). Measured on the processor; see docs/BENCHMARKS.md.
pub fn memory_profile(model_id: &str) -> (f64, f64, usize) {
    match model_id {
        "realesr-general-x4v3" => (1700.0, 80.0, 512),
        "realesrgan-x4plus" => (26500.0, 200.0, 256),
        "realesrgan-anime" => (25500.0, 150.0, 256),
        _ => (26500.0, 200.0, 256),
    }
}

/// The size a `width` x `height` box (either side optional) or a percentage
/// asks for, keeping the picture's shape.
pub fn target_size(w: u32, h: u32, t: &ToolOptions) -> Option<(u32, u32)> {
    let scale = if let Some(p) = t.percent {
        (p as f64 / 100.0).max(0.001)
    } else {
        match (t.width.filter(|v| *v > 0), t.height.filter(|v| *v > 0)) {
            (Some(bw), Some(bh)) => (bw as f64 / w as f64).min(bh as f64 / h as f64),
            (Some(bw), None) => bw as f64 / w as f64,
            (None, Some(bh)) => bh as f64 / h as f64,
            (None, None) => return None,
        }
    };
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    Some((nw, nh))
}

fn check_size(nw: u32, nh: u32, format: &str) -> Result<()> {
    let limit = match format {
        "webp" => 16383,
        "jpg" => 65535,
        _ => 100_000,
    };
    if nw > limit || nh > limit {
        bail!("{nw} x {nh} is larger than a {} file can be", format.to_uppercase());
    }
    Ok(())
}

/// Resize Image: no AI, never changes the picture's shape.
pub fn resize(input: &Path, t: &ToolOptions, opts: &Options) -> Result<Converted> {
    let loaded = image_conv::load(input, None)?;
    let px = loaded.px;
    let Some((nw, nh)) = target_size(px.w, px.h, t) else {
        bail!("Choose a size to resize to");
    };
    let format = output_format(input, t, px.alpha);
    check_size(nw, nh, &format)?;
    if nw as f64 * nh as f64 > MAX_OUTPUT_MP * 1e6 {
        bail!("{nw} x {nh} is more than {MAX_OUTPUT_MP:.0} megapixels");
    }
    if (nw, nh) == (px.w, px.h) {
        return Ok(Converted { output: None, note: Some("Already that size".into()) });
    }
    let out = px.resize_exact(nw, nh)?;
    save(input, &out, loaded.icc.as_deref(), "-resized", &format, opts)
}

/// Run a x4 model over the RGB of `px`. Transparency is enlarged
/// separately, smoothly: the models were never shown see-through pixels.
pub fn run_model(
    px: &Pixels,
    model_id: &str,
    t: &ToolOptions,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
    fell_back: &mut bool,
) -> Result<Pixels> {
    let (per_mp, base, largest) = memory_profile(model_id);
    // The finished picture has to fit in memory too.
    let held = (px.w as u64 * px.h as u64 * (16 * 3 + 4)) / 1_000_000;
    let budget = t.memory_budget_mb().saturating_sub(held).max(300);
    let pad = 16usize;
    let limit = tile::tile_for_budget(budget, per_mp, base, 8, largest);
    let tile = tile::balanced(px.w as usize, px.h as usize, limit, pad, 8).max(48);
    let tile = super::runtime::standard_tile(model_id, t.backend, tile, limit);
    let mut net = Net::load(model_id, t.backend, Some((tile, tile)))?;
    let tiling = Tiling { scale: 4, tile, pad, multiple: 8, extra: None, range: (0.0, 1.0) };
    let rgb = tile::run(&mut net, px, &tiling, cancel, progress, fell_back)?;
    let big = Pixels { w: px.w * 4, h: px.h * 4, alpha: false, data: rgb };
    if !px.alpha {
        return Ok(big);
    }
    let alpha = Pixels { w: px.w, h: px.h, alpha: false, data: px.data.chunks_exact(4).flat_map(|p| [p[3]; 3]).collect() };
    let alpha = alpha.resize_exact(big.w, big.h)?;
    let mut data = Vec::with_capacity(big.data.len() / 3 * 4);
    for (c, a) in big.data.chunks_exact(3).zip(alpha.data.chunks_exact(3)) {
        data.extend_from_slice(&[c[0], c[1], c[2], a[0]]);
    }
    Ok(Pixels { w: big.w, h: big.h, alpha: true, data })
}

/// Balanced: SeedVR2 does this share of the enlargement, Lanczos the rest.
/// On a 4x upscale that is SeedVR2 at 3x, which measured almost as close to
/// the real photo as 4x (LPIPS 0.244 vs 0.230) in 8 s instead of 13.5 s.
const BALANCED_SHARE: f64 = 0.75;
/// Best uses Balanced by itself on a picture it would take longer than this on.
pub const BEST_SECONDS_LIMIT: f64 = 60.0;

/// The size SeedVR2 enlarges a `w` x `h` picture to, on the way to `nw` x
/// `nh`, and whether that is Balanced standing in for Best on a big picture.
pub fn seedvr_size(m: UpscaleModel, w: u32, h: u32, nw: u32, nh: u32) -> (u32, u32, bool) {
    let auto = m == UpscaleModel::Quality && super::seedvr::estimate_seconds(nw, nh) > BEST_SECONDS_LIMIT;
    let aw = (nw as f64 * BALANCED_SHARE).round() as u32;
    let ah = (nh as f64 * BALANCED_SHARE).round() as u32;
    // Only worth it while SeedVR2 still enlarges.
    if (m == UpscaleModel::Balanced || auto) && aw > w && ah > h {
        (aw, ah, auto)
    } else {
        (nw, nh, false)
    }
}

/// How long Best or Balanced will take on these files on this PC, to say
/// so before it starts.
#[derive(serde::Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    /// What it will take, in seconds.
    pub seconds: f64,
    /// What Best at full size would take, for "Best would take ...".
    pub best_seconds: f64,
    /// Best will use Balanced on at least one of the pictures.
    pub switched: bool,
    /// What does the work: "card", "builtin" or "processor".
    pub device: &'static str,
    /// The speed was measured on this PC, not assumed.
    pub measured: bool,
}

/// How long Best or Balanced is likely to take on these files when it runs
/// SeedVR2; `None` when it will not (another upscale, or SeedVR2 is not
/// installed). For saying how long before it starts.
pub fn seedvr_estimate(t: &ToolOptions, inputs: &[std::path::PathBuf]) -> Option<Estimate> {
    if t.tool != super::Tool::Upscale || !matches!(t.upscale, UpscaleModel::Quality | UpscaleModel::Balanced) || !super::seedvr::ready() {
        return None;
    }
    let mut total = 0.0;
    let mut best = 0.0;
    let mut switched = false;
    for p in inputs {
        let Ok((w, h)) = image::ImageReader::open(p).and_then(|r| r.with_guessed_format()).map_err(|_| ()).and_then(|r| r.into_dimensions().map_err(|_| ())) else {
            continue;
        };
        let (nw, nh) = target_size(w, h, t).unwrap_or_else(|| {
            let s = t.scale.clamp(1.0, 8.0) as f64;
            ((w as f64 * s).round() as u32, (h as f64 * s).round() as u32)
        });
        let mp = nw as f64 * nh as f64 / 1e6;
        let (nw, nh) = if mp > MAX_OUTPUT_MP {
            let k = (MAX_OUTPUT_MP / mp).sqrt();
            ((nw as f64 * k) as u32, (nh as f64 * k) as u32)
        } else {
            (nw, nh)
        };
        let (aw, ah, auto) = seedvr_size(t.upscale, w, h, nw, nh);
        total += super::seedvr::estimate_seconds(aw, ah);
        best += super::seedvr::estimate_seconds(nw, nh);
        switched |= auto;
    }
    let device = match super::seedvr::device().map(|d| d.kind) {
        Some(super::seedvr::Kind::Builtin) => "builtin",
        Some(super::seedvr::Kind::Processor) => "processor",
        _ => "card",
    };
    Some(Estimate { seconds: total, best_seconds: best, switched, device, measured: super::seedvr::measured() })
}

/// `seedvr_estimate` in seconds alone.
pub fn seedvr_seconds(t: &ToolOptions, inputs: &[std::path::PathBuf]) -> Option<f64> {
    seedvr_estimate(t, inputs).map(|e| e.seconds)
}

fn scale_label(s: f64) -> String {
    if (s - s.round()).abs() < 0.005 {
        format!("{}x", s.round() as u32)
    } else {
        format!("{s:.1}x")
    }
}

pub fn upscale(
    input: &Path,
    t: &ToolOptions,
    opts: &Options,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<Converted> {
    let loaded = image_conv::load(input, None)?;
    let px = loaded.px;
    let (w, h) = (px.w, px.h);
    let exact = target_size(w, h, t);
    let (mut nw, mut nh) = exact.unwrap_or_else(|| {
        let s = t.scale.clamp(1.0, 8.0) as f64;
        ((w as f64 * s).round() as u32, (h as f64 * s).round() as u32)
    });
    let format = output_format(input, t, px.alpha);
    let mut note: Option<String> = None;
    let limit = match format.as_str() {
        "webp" => 16383.0,
        "jpg" => 65535.0,
        _ => 100_000.0,
    };
    let shrink = (MAX_OUTPUT_MP * 1e6 / (nw as f64 * nh as f64)).sqrt().min(limit / nw.max(nh) as f64);
    if shrink < 1.0 {
        nw = ((nw as f64 * shrink).floor() as u32).max(1);
        nh = ((nh as f64 * shrink).floor() as u32).max(1);
        note = Some(format!(
            "Enlarged {} instead: {} x {} is the largest result this format and this computer's memory allow",
            scale_label(nw as f64 / w as f64),
            nw,
            nh
        ));
    }
    let factor = nw as f64 / w as f64;
    let suffix = if exact.is_some() || shrink < 1.0 { "-upscaled".to_string() } else { format!("-upscaled-{}", scale_label(factor)) };
    let model = model_for(t.upscale);
    let mut fell_back = false;
    // Best and Balanced: SeedVR2 on the graphics card when this computer can
    // run it; Real-ESRGAN x4plus when it cannot, or when it fails.
    let mut seedvr_out = None;
    if matches!(t.upscale, UpscaleModel::Quality | UpscaleModel::Balanced) && factor > 1.0 && super::seedvr::ready() {
        let (aw, ah, auto) = seedvr_size(t.upscale, w, h, nw, nh);
        match super::seedvr::upscale(&px, aw, ah, cancel, progress) {
            Ok(big) => {
                seedvr_out = Some(if (big.w, big.h) == (nw, nh) { big } else { big.resize_exact(nw, nh)? });
                if auto {
                    let extra = "Balanced was used, as Best would take over a minute on this computer: nearly the same detail in about half the time";
                    note = Some(match note {
                        Some(n) => format!("{n}. {extra}"),
                        None => extra.to_string(),
                    });
                }
            }
            Err(e) if cancel.load(std::sync::atomic::Ordering::Relaxed) => return Err(e),
            Err(e) => {
                eprintln!("SeedVR2 failed, using Real-ESRGAN: {e:#}");
                let extra = "SeedVR2 could not run on this computer, so the standard upscaler was used";
                note = Some(match note {
                    Some(n) => format!("{n}. {extra}"),
                    None => extra.to_string(),
                });
            }
        }
    }
    let out = match model {
        _ if seedvr_out.is_some() => seedvr_out.take().unwrap(),
        // Nothing to invent when the picture is not getting bigger.
        Some(id) if factor > 1.0 => {
            // More than 4x: enlarge twice. Only for small pictures, so it stays quick.
            let mut big = run_model(&px, id, t, cancel, &|p| progress(p * if factor > 4.0 { 0.2 } else { 0.95 }), &mut fell_back)?;
            if factor > 4.0 {
                big = run_model(&big, id, t, cancel, &|p| progress(0.2 + p * 0.75), &mut fell_back)?;
            }
            if (big.w, big.h) == (nw, nh) {
                big
            } else {
                big.resize_exact(nw, nh)?
            }
        }
        _ => px.resize_exact(nw, nh)?,
    };
    if fell_back {
        let extra = "The graphics card could not finish, so the processor did";
        note = Some(match note {
            Some(n) => format!("{n}. {extra}"),
            None => extra.to_string(),
        });
    }
    let mut done = save(input, &out, loaded.icc.as_deref(), &suffix, &format, opts)?;
    done.note = note;
    progress(1.0);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        let half = ToolOptions { percent: Some(50.0), ..ToolOptions::default() };
        assert_eq!(target_size(4000, 3000, &half), Some((2000, 1500)));
        let boxed = ToolOptions { width: Some(1920), height: Some(1920), ..ToolOptions::default() };
        assert_eq!(target_size(4000, 3000, &boxed), Some((1920, 1440)));
        assert_eq!(target_size(3000, 4000, &boxed), Some((1440, 1920)));
        let wide = ToolOptions { width: Some(800), ..ToolOptions::default() };
        assert_eq!(target_size(400, 300, &wide), Some((800, 600)));
        assert_eq!(target_size(400, 300, &ToolOptions::default()), None);
    }

    #[test]
    fn labels() {
        assert_eq!(scale_label(4.0), "4x");
        assert_eq!(scale_label(2.0), "2x");
        assert_eq!(scale_label(3.25), "3.2x");
    }
}
