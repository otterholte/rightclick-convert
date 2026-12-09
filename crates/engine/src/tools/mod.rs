//! Image tools: resize, AI upscaling, background removal, photo restoration
//! and metadata removal. Like the converter, nothing here has a UI and
//! nothing is ever sent anywhere: models run on this computer.

pub mod addon;
pub mod analyze;
pub mod background;
pub mod faces;
pub mod filters;
pub mod metadata;
pub mod models;
pub mod restore;
pub mod runtime;
pub mod seedvr;
pub mod tile;
pub mod upscale;

use crate::catalog::{canonical, ext_of, tools_ext};
use crate::image_conv::{self, Converted, Pixels};
use crate::util::{output_path, write_atomic};
use crate::{Level, Options};
use anyhow::{anyhow, bail, Result};
use runtime::Backend;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::AtomicBool;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    #[default]
    Resize,
    Upscale,
    RemoveBackground,
    /// Looks at the photo and applies only the stages it needs.
    Restore,
    Faces,
    Deblur,
    Denoise,
    Scratches,
    Colorize,
    StripMetadata,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpscaleModel {
    /// Real-ESRGAN General v3: quick, good for everyday photos.
    #[default]
    Fast,
    /// Best: SeedVR2 on the graphics card (Real-ESRGAN x4plus without one).
    Quality,
    /// Like Best, but SeedVR2 enlarges to three quarters of the size and a
    /// plain Lanczos step does the rest: nearly the same detail in a little
    /// over half the time. Best switches to it by itself on big pictures.
    Balanced,
    /// Real-ESRGAN Anime 6B: drawings and digital art.
    Artwork,
    /// No AI: plain Lanczos, instant.
    Lanczos,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Strength {
    Light,
    #[default]
    Standard,
    Strong,
}

impl Strength {
    pub fn parse(s: &str) -> Option<Strength> {
        Some(match s.to_ascii_lowercase().as_str() {
            "light" | "low" => Strength::Light,
            "standard" | "medium" => Strength::Standard,
            "strong" | "high" => Strength::Strong,
            _ => return None,
        })
    }
    pub fn pick<T: Copy>(self, light: T, standard: T, strong: T) -> T {
        match self {
            Strength::Light => light,
            Strength::Standard => standard,
            Strength::Strong => strong,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolOptions {
    pub tool: Tool,
    pub upscale: UpscaleModel,
    /// Enlargement for Upscale (2 or 4) when no exact size is given.
    pub scale: f32,
    /// Resize / custom resolution: the result fits inside this box, keeping
    /// its shape. Either side may be left out.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Resize by percentage instead (50 = half size).
    pub percent: Option<f32>,
    /// How hard noise removal, deblurring and face enhancement work.
    pub strength: Strength,
    /// Remove Background: fill with this colour (`#rrggbb`) instead of
    /// leaving it transparent.
    pub background: Option<String>,
    /// Remove Background: the small model, for computers short on memory.
    pub small_model: bool,
    /// Automatic Restoration: also make a colourised copy of a black and
    /// white photo. Never replaces the black and white result.
    pub colorize: bool,
    /// Output format (`jpg`, `png`, `webp`); `None` keeps the picture's own.
    pub format: Option<String>,
    pub backend: Backend,
    /// Most memory one job may use, in MB. `None` works it out from the
    /// computer (a third of its memory).
    pub memory_mb: Option<u64>,
}

impl Default for ToolOptions {
    fn default() -> Self {
        ToolOptions {
            tool: Tool::Resize,
            upscale: UpscaleModel::Fast,
            scale: 4.0,
            width: None,
            height: None,
            percent: None,
            strength: Strength::Standard,
            background: None,
            small_model: false,
            colorize: false,
            format: None,
            backend: Backend::Auto,
            memory_mb: None,
        }
    }
}

impl ToolOptions {
    /// The options a right-click menu entry stands for.
    pub fn from_action(id: &str) -> Option<ToolOptions> {
        let d = ToolOptions::default();
        Some(match id {
            "resize" => ToolOptions { tool: Tool::Resize, ..d },
            "resize-50" => ToolOptions { tool: Tool::Resize, percent: Some(50.0), ..d },
            "resize-1920" => ToolOptions { tool: Tool::Resize, width: Some(1920), height: Some(1920), ..d },
            "upscale" | "upscale-4x" => ToolOptions { tool: Tool::Upscale, ..d },
            "upscale-2x" => ToolOptions { tool: Tool::Upscale, scale: 2.0, ..d },
            "upscale-4x-hq" => ToolOptions { tool: Tool::Upscale, upscale: UpscaleModel::Quality, ..d },
            "upscale-art" => ToolOptions { tool: Tool::Upscale, upscale: UpscaleModel::Artwork, ..d },
            "remove-bg" => ToolOptions { tool: Tool::RemoveBackground, ..d },
            "restore" => ToolOptions { tool: Tool::Restore, ..d },
            "restore-faces" => ToolOptions { tool: Tool::Faces, ..d },
            "restore-deblur" => ToolOptions { tool: Tool::Deblur, ..d },
            "restore-denoise" => ToolOptions { tool: Tool::Denoise, ..d },
            "restore-scratches" => ToolOptions { tool: Tool::Scratches, ..d },
            "restore-colorize" => ToolOptions { tool: Tool::Colorize, ..d },
            "strip-metadata" => ToolOptions { tool: Tool::StripMetadata, ..d },
            _ => return None,
        })
    }

    pub fn memory_budget_mb(&self) -> u64 {
        self.memory_mb.map(|m| m.max(256)).unwrap_or_else(runtime::default_memory_mb)
    }

    /// Does this job run a model (and so need the AI engine)?
    pub fn uses_ai(&self) -> bool {
        match self.tool {
            Tool::Resize | Tool::StripMetadata => false,
            Tool::Upscale => self.upscale != UpscaleModel::Lanczos,
            _ => true,
        }
    }

    /// Models this job needs, whatever the picture. Automatic Restoration
    /// depends on the picture: see `restore::plan`.
    pub fn models(&self) -> Vec<&'static str> {
        match self.tool {
            Tool::Resize | Tool::StripMetadata | Tool::Restore => vec![],
            Tool::Upscale => {
                let mut ids: Vec<&'static str> = upscale::model_for(self.upscale).into_iter().collect();
                // Best and Balanced run SeedVR2 where they can, Real-ESRGAN x4plus elsewhere.
                if matches!(self.upscale, UpscaleModel::Quality | UpscaleModel::Balanced) {
                    ids.extend(seedvr::model_ids());
                }
                ids
            }
            Tool::RemoveBackground => vec![background::model_for(self)],
            Tool::Faces => vec!["yunet", "gfpgan"],
            Tool::Denoise => vec!["scunet"],
            Tool::Deblur => vec![restore::DEBLUR_MODEL],
            Tool::Scratches => vec!["scratch-detector"],
            Tool::Colorize => vec![restore::COLORIZE_MODEL],
        }
    }

    /// Models needed for these files, including what Automatic Restoration
    /// decides after looking at each one.
    pub fn models_for(&self, inputs: &[std::path::PathBuf]) -> Vec<&'static str> {
        let mut ids = self.models();
        if self.tool == Tool::Restore {
            for input in inputs {
                if let Ok(plan) = restore::plan_file(input, self) {
                    for id in plan.models() {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
            }
        }
        ids
    }
}

/// `#rrggbb` or `rrggbb`.
pub fn parse_colour(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// What the result is saved as. Lossy originals stay lossy (a 4x PNG of a
/// phone photo would be enormous); everything else becomes PNG.
pub fn output_format(input: &Path, opts: &ToolOptions, needs_alpha: bool) -> String {
    if let Some(f) = &opts.format {
        let f = canonical(&f.to_ascii_lowercase()).to_string();
        if matches!(f.as_str(), "jpg" | "png" | "webp") && !(needs_alpha && f == "jpg") {
            return f;
        }
    }
    if needs_alpha {
        return "png".into();
    }
    match canonical(&ext_of(input)) {
        "jpg" | "heic" => "jpg".into(),
        "webp" => "webp".into(),
        "avif" => "jpg".into(),
        _ => "png".into(),
    }
}

/// Encode and save a result beside its original (or in the output folder).
pub fn save(input: &Path, px: &Pixels, icc: Option<&[u8]>, suffix: &str, format: &str, opts: &Options) -> Result<Converted> {
    let data = image_conv::encode(px, format, Level::Off, icc)?;
    let out = output_path(input, opts.out_dir.as_deref(), suffix, format);
    write_atomic(&out, &data)?;
    Ok(Converted { output: Some(out), note: None })
}

/// What the AI side of this computer looks like, for the settings window
/// and for bug reports.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    /// `None` when the engine works; otherwise why it does not.
    pub problem: Option<String>,
    /// "DirectML", "Core ML", or `None` when only the processor is used.
    pub gpu: Option<&'static str>,
    pub memory_mb: u64,
    pub default_budget_mb: u64,
    pub models_dir: std::path::PathBuf,
}

pub fn engine_info() -> EngineInfo {
    EngineInfo {
        problem: runtime::check().err().map(|e| e.to_string()),
        gpu: runtime::gpu_backend(),
        memory_mb: runtime::system_memory_mb(),
        default_budget_mb: runtime::default_memory_mb(),
        models_dir: models::models_dir(),
    }
}

/// Download every model in `ids` that is not here yet, one after another.
/// `progress` gets the model, bytes so far for it, and (done, total) bytes
/// over the whole set.
pub fn install(ids: &[&str], cancel: &AtomicBool, progress: &(dyn Fn(&models::Model, u64, u64, u64) + Sync)) -> Result<()> {
    // Never start filling a folder whose drive is not connected.
    if let Some(problem) = addon::storage_problem() {
        bail!(problem);
    }
    let todo = models::missing(ids);
    let total: u64 = todo.iter().map(|m| m.bytes).sum();
    let mut before = 0u64;
    for m in todo {
        models::download(m, cancel, &|have| progress(m, have, before + have, total))?;
        before += m.bytes;
    }
    Ok(())
}

/// Run one tool on one picture.
pub fn run_one(input: &Path, opts: &Options, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Converted> {
    let t = opts.tool.as_ref().ok_or_else(|| anyhow!("No tool was chosen"))?;
    let ext = ext_of(input);
    if !tools_ext(&ext) {
        bail!("Image tools cannot be used on .{ext} files");
    }
    if t.uses_ai() {
        runtime::check()?;
        let missing = models::missing(&t.models());
        if let Some(m) = missing.first() {
            return Err(models::not_installed(m));
        }
    }
    match t.tool {
        Tool::Resize => upscale::resize(input, t, opts),
        Tool::Upscale => upscale::upscale(input, t, opts, cancel, progress),
        Tool::RemoveBackground => background::remove(input, t, opts, cancel, progress),
        Tool::StripMetadata => metadata::strip(input, opts),
        Tool::Restore | Tool::Faces | Tool::Deblur | Tool::Denoise | Tool::Scratches | Tool::Colorize => {
            restore::run(input, t, opts, cancel, progress)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_action_maps_to_options() {
        for a in crate::catalog::TOOL_ACTIONS {
            assert!(ToolOptions::from_action(a.id).is_some(), "{} has no options", a.id);
        }
        assert!(ToolOptions::from_action("jpg").is_none());
    }

    #[test]
    fn colours() {
        assert_eq!(parse_colour("#ffffff"), Some([255, 255, 255]));
        assert_eq!(parse_colour("1E90ff"), Some([30, 144, 255]));
        assert_eq!(parse_colour("#fff"), None);
    }

    #[test]
    fn formats() {
        let d = ToolOptions::default();
        assert_eq!(output_format(Path::new("a.JPG"), &d, false), "jpg");
        assert_eq!(output_format(Path::new("a.heic"), &d, false), "jpg");
        assert_eq!(output_format(Path::new("a.bmp"), &d, false), "png");
        assert_eq!(output_format(Path::new("a.jpg"), &d, true), "png");
        let webp = ToolOptions { format: Some("webp".into()), ..ToolOptions::default() };
        assert_eq!(output_format(Path::new("a.jpg"), &webp, true), "webp");
        let jpg = ToolOptions { format: Some("jpeg".into()), ..ToolOptions::default() };
        assert_eq!(output_format(Path::new("a.png"), &jpg, true), "png");
    }
}
