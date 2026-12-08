//! RightClick Convert's conversion engine. No UI in here: the app, the right-click menu and
//! the tests all drive the same code.

pub use rcc_catalog as catalog;
pub mod image_conv;
pub mod media;
pub mod office;
pub mod pdf;
pub mod run;
pub mod tools;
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
    /// How a result is named when a file of the same name is already there.
    pub naming: Naming,
    /// Make everything fit: the results together must not exceed this many
    /// bytes. RightClick Convert picks the best quality that fits.
    pub target_bytes: Option<u64>,
    /// An image tool to run instead of converting (see `tools`).
    pub tool: Option<tools::ToolOptions>,
}

/// Windows hides file extensions by default, so `photo.jfif` and `photo.jpg`
/// look the same side by side. This decides how the new one is told apart.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Naming {
    /// `photo (JPG).jpg`
    #[default]
    Paren,
    /// `photo-jpg.jpg`, the same shape as `photo-compressed.jpg`
    Dash,
    /// `photo.jpg`, or `photo (2).jpg` when that name is taken
    Plain,
}

impl Naming {
    pub fn parse(s: &str) -> Option<Naming> {
        Some(match s.to_ascii_lowercase().as_str() {
            "paren" => Naming::Paren,
            "dash" => Naming::Dash,
            "plain" => Naming::Plain,
            _ => return None,
        })
    }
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
            naming: Naming::Paren,
            target_bytes: None,
            tool: None,
        }
    }
}

impl Options {
    pub fn keeps_format(&self) -> bool {
        self.to.is_empty() || self.to == "same"
    }
}
