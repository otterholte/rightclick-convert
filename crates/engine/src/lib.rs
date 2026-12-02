//! Morph's conversion engine. No UI in here: the app, the right-click menu and
//! the tests all drive the same code.

pub use morph_catalog as catalog;
pub mod image_conv;
pub mod media;
pub mod office;
pub mod pdf;
pub mod run;
pub mod util;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How hard to squeeze. `Off` still picks high-quality settings; it just does
/// not trade any visible quality for size.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Off,
    Light,
    Balanced,
    Max,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        Some(match s.to_ascii_lowercase().as_str() {
            "off" | "none" => Level::Off,
            "light" | "low" => Level::Light,
            "balanced" | "medium" => Level::Balanced,
            "max" | "strong" | "high" => Level::Max,
            _ => return None,
        })
    }
    /// Pick one of four values by level.
    pub fn pick<T: Copy>(self, off: T, light: T, balanced: T, max: T) -> T {
        match self {
            Level::Off => off,
            Level::Light => light,
            Level::Balanced => balanced,
            Level::Max => max,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    /// Target format id (`jpg`, `mp4`, `pdf`...). Empty or `same` keeps each
    /// file's own format, which only makes sense together with `compress`.
    pub to: String,
    pub compress: Level,
    /// Longest edge in pixels for images, frame height for video.
    pub max_dim: Option<u32>,
    /// Where results go. `None` means beside each original.
    pub out_dir: Option<PathBuf>,
    /// Combine every input into one result (images or PDFs into one PDF,
    /// audio files into one track).
    pub merge: bool,
    /// Even out audio loudness.
    pub normalize: bool,
    /// Use the graphics card for video when it has a hardware encoder.
    pub gpu: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            to: String::new(),
            compress: Level::Off,
            max_dim: None,
            out_dir: None,
            merge: false,
            normalize: false,
            gpu: true,
        }
    }
}

impl Options {
    pub fn keeps_format(&self) -> bool {
        self.to.is_empty() || self.to == "same"
    }
}
