//! The AI add-on. Upscale, Remove Background and Colorize are off
//! until the user adds them: one step that downloads every model into a
//! folder of their choosing (another drive, say), after which the tools show
//! up in the right-click menu. The state itself (on or off, and the folder)
//! lives in `catalog`, where the menus can read it.

use super::models;
use crate::catalog::{self, Addon};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// The folder made inside whatever place the user picks, so that picking a
/// drive or Documents does not scatter model files over it.
pub const FOLDER_NAME: &str = "RightClick Convert AI tools";

/// Where the models go when the user picks `chosen`.
pub fn folder_in(chosen: &Path) -> PathBuf {
    let ours = chosen.file_name().map(|n| n == FOLDER_NAME).unwrap_or(false);
    // A folder that already holds the models (copied from another computer) is used as it is.
    let holds_models = models::manifest().models.iter().any(|m| models::present_in(chosen, m).is_some());
    if ours || holds_models {
        chosen.to_path_buf()
    } else {
        chosen.join(FOLDER_NAME)
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The AI tools have been added.
    pub on: bool,
    /// Where the models are, or would go.
    pub folder: PathBuf,
    /// `folder` is one the user chose, not the usual place.
    pub custom: bool,
    /// Everything the add-on needs, and how much of it is still to download.
    pub total_bytes: u64,
    pub missing_bytes: u64,
    /// Room left on the drive `folder` is on.
    pub free_bytes: Option<u64>,
    /// Why the folder cannot be used right now (its drive is not connected).
    pub problem: Option<String>,
}

fn all_ids() -> Vec<&'static str> {
    models::manifest().models.iter().map(|m| m.id.as_str()).collect()
}

/// Every model is in the folder but the add-on is still marked off: a
/// download that was cancelled after the files had arrived some other way
/// (copied from another computer, say), or one that finished while the
/// window was closed. Switch it on, so the menus and the window agree with
/// what is on disk. True when it changed.
pub fn heal() -> bool {
    let mut state = catalog::addon();
    if state.on || storage_problem().is_some() || !models::missing(&all_ids()).is_empty() {
        return false;
    }
    state.on = true;
    catalog::set_addon(&state).is_ok()
}

pub fn status() -> Status {
    let state = catalog::addon();
    let folder = models::models_dir();
    let total_bytes = models::manifest().models.iter().filter(|m| !models::is_bundled(m)).map(|m| m.bytes).sum();
    let missing_bytes = models::missing(&all_ids()).iter().map(|m| m.bytes).sum();
    Status {
        on: state.on,
        free_bytes: free_bytes(&folder),
        custom: state.folder.is_some(),
        folder,
        total_bytes,
        missing_bytes,
        problem: storage_problem(),
    }
}

/// Set when the models are kept in a folder the user chose and that folder
/// is not there: an external drive that is not plugged in, usually.
pub fn storage_problem() -> Option<String> {
    if std::env::var_os("RCC_MODELS").is_some() {
        return None;
    }
    let folder = catalog::addon().folder?;
    if folder.is_dir() {
        return None;
    }
    Some(format!(
        "The AI tools are kept in {}, which can't be found right now. If that is on an external drive, connect it and try again.",
        folder.display()
    ))
}

/// Free space on the drive that holds `path` (or will, once it is made).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.is_dir())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = existing.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(existing.as_os_str().as_bytes()).ok()?;
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
    }
}

fn mb(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
    } else {
        format!("{} MB", bytes.div_ceil(1 << 20))
    }
}

/// Get `folder` ready to hold the models: make it, check it can be written
/// to and has room for `needed` bytes.
fn check_folder(folder: &Path, needed: u64) -> Result<()> {
    std::fs::create_dir_all(folder).with_context(|| format!("{} could not be created", folder.display()))?;
    let probe = folder.join(".rcc-write-test");
    std::fs::write(&probe, b"ok").with_context(|| format!("{} can't be written to", folder.display()))?;
    let _ = std::fs::remove_file(&probe);
    if let Some(free) = free_bytes(folder) {
        // A little over, so the drive is not left completely full.
        if free < needed + (64 << 20) {
            bail!("There is not enough room in {}: {} is needed and {} is free", folder.display(), mb(needed), mb(free));
        }
    }
    Ok(())
}

/// Move the model files that are already here from `from` to `to`
/// (across drives if need be). Files that are missing or damaged stay
/// behind and are simply downloaded again later.
fn carry_over(from: &Path, to: &Path) -> Result<()> {
    if from == to {
        return Ok(());
    }
    for m in &models::manifest().models {
        let name = models::stored_name(m);
        let (src, dest) = (from.join(name), to.join(name));
        if models::present_in(from, m).is_none() || models::present_in(to, m).is_some() {
            continue;
        }
        if std::fs::rename(&src, &dest).is_err() {
            let part = to.join(format!("{name}.moving"));
            if m.unpack {
                let _ = std::fs::remove_dir_all(&part);
                copy_dir(&src, &part).with_context(|| format!("{} could not be copied to {}", m.name, to.display()))?;
                let _ = std::fs::remove_dir_all(&dest);
                std::fs::rename(&part, &dest)?;
                let _ = std::fs::remove_dir_all(&src);
            } else {
                std::fs::copy(&src, &part).with_context(|| format!("{} could not be copied to {}", m.name, to.display()))?;
                std::fs::rename(&part, &dest)?;
                let _ = std::fs::remove_file(&src);
            }
        }
    }
    // What Core ML prepared belongs to the old place; it is made again when needed.
    let _ = std::fs::remove_dir_all(from.join("coreml-cache"));
    let _ = std::fs::remove_dir(from);
    Ok(())
}

/// Copy a folder and everything in it.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

/// Choose where the models are kept. `chosen` is what the user picked
/// (`None` for the usual place); models already downloaded move along.
/// Returns the folder that is now in use.
pub fn set_folder(chosen: Option<&Path>) -> Result<PathBuf> {
    let mut state = catalog::addon();
    let old = models::models_dir();
    let old_there = old.is_dir();
    let new = match chosen {
        Some(c) => folder_in(c),
        None => models::default_dir(),
    };
    let to_move: u64 = if old_there && old != new {
        models::manifest().models.iter().filter(|m| models::present_in(&old, m).is_some() && models::present_in(&new, m).is_none()).map(|m| m.bytes).sum()
    } else {
        0
    };
    let to_download: u64 = models::manifest()
        .models
        .iter()
        .filter(|m| !models::is_bundled(m) && models::present_in(&old, m).is_none() && models::present_in(&new, m).is_none())
        .map(|m| m.bytes)
        .sum();
    check_folder(&new, to_move + to_download)?;
    if old_there {
        carry_over(&old, &new)?;
    }
    state.folder = chosen.map(|_| new.clone());
    catalog::set_addon(&state).context("The choice of folder could not be saved")?;
    Ok(new)
}

/// Add the AI tools: download every model that is not here yet into the
/// chosen folder, then switch the tools on. Safe to run again after a
/// failure or a cancel: downloads carry on where they stopped.
pub fn add(chosen: Option<&Path>, cancel: &AtomicBool, progress: &(dyn Fn(&models::Model, u64, u64, u64) + Sync)) -> Result<()> {
    super::runtime::check()?;
    if chosen.is_some() || catalog::addon().folder.is_none() {
        set_folder(chosen)?;
    } else if let Some(problem) = storage_problem() {
        bail!(problem);
    }
    super::install(&all_ids(), cancel, progress)?;
    let mut state = catalog::addon();
    state.on = true;
    catalog::set_addon(&state).context("The AI tools were downloaded, but switching them on could not be saved")?;
    Ok(())
}

/// Use models that are already in `folder` (copied from another computer,
/// or the offline package): nothing is downloaded or moved.
pub fn use_folder(folder: &Path) -> Result<()> {
    if !folder.is_dir() {
        bail!("{} is not a folder", folder.display());
    }
    let absent: Vec<&str> = models::manifest()
        .models
        .iter()
        .filter(|m| !models::is_bundled(m) && models::present_in(folder, m).is_none())
        .map(|m| m.name.as_str())
        .collect();
    if !absent.is_empty() {
        bail!("{} does not hold all of the AI tools. Missing: {}", folder.display(), absent.join(", "));
    }
    catalog::set_addon(&Addon { on: true, folder: Some(folder.to_path_buf()) }).context("The choice of folder could not be saved")
}

/// Take the AI tools off again and delete their models.
pub fn remove() -> Result<()> {
    let dir = models::models_dir();
    if dir.is_dir() {
        for id in all_ids() {
            models::remove(id)?;
        }
        let _ = std::fs::remove_dir_all(dir.join("coreml-cache"));
        // Only goes if nothing else is in it.
        let _ = std::fs::remove_dir(&dir);
    }
    catalog::set_addon(&Addon::default()).context("Switching the AI tools off could not be saved")
}
