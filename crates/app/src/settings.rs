use rcc_engine::{Level, Naming};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Compression applied to "Convert to ..." choices in the right-click menu.
    pub quick_compress: Level,
    pub gpu: bool,
    /// How a result is named when a same-named file is already there.
    pub naming: Naming,
    /// The welcome screen has been answered.
    pub onboarded: bool,
    /// The user wants the right-click menu. Remembered so that an update,
    /// which has to take the menu down to replace its files, puts it back.
    pub menu: bool,
    /// What the AI image tools run on: the graphics card when it works
    /// (auto), always the graphics card, or always the processor.
    pub ai_backend: rcc_engine::tools::runtime::Backend,
    /// Most memory one AI job may use, in MB. `None` works it out.
    pub ai_memory_mb: Option<u64>,
    /// Ask before downloading a model the first time a tool needs it.
    pub ask_download: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            quick_compress: Level::Off,
            gpu: true,
            naming: Naming::Paren,
            onboarded: false,
            menu: true,
            ai_backend: Default::default(),
            ai_memory_mb: None,
            ask_download: true,
        }
    }
}

pub fn path() -> PathBuf {
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"));
    #[cfg(not(target_os = "macos"))]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    base
        .unwrap_or_else(std::env::temp_dir)
        .join("RightClick Convert")
        .join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) {
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(s) {
        let _ = std::fs::write(p, bytes);
    }
}
