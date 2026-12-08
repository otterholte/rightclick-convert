//! The Finder right-click menu on a Mac: a Finder Sync extension
//! (`Contents/PlugIns/RightClickConvertFinder.appex`) that macOS loads into
//! Finder once it is turned on. Turning it on and off goes through
//! `pluginkit`, the same switch as System Settings > Login Items & Extensions.

use anyhow::{anyhow, Result};
use std::path::PathBuf;
use std::process::Command;

pub const EXTENSION_ID: &str = "app.rightclickconvert.finder";

/// The extension inside this app bundle (the program is in Contents/MacOS).
fn extension_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    let appex = contents.join("PlugIns").join("RightClickConvertFinder.appex");
    appex.exists().then_some(appex)
}

fn pluginkit(args: &[&str]) -> Option<String> {
    let out = Command::new("/usr/bin/pluginkit").args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Is the Finder menu turned on? `pluginkit -m` marks an enabled
/// extension with a "+".
pub fn is_installed() -> bool {
    pluginkit(&["-m", "-i", EXTENSION_ID])
        .map(|s| s.lines().any(|l| l.trim_start().starts_with('+')))
        .unwrap_or(false)
}

pub fn install() -> Result<()> {
    let appex = extension_path().ok_or_else(|| anyhow!("The Finder extension is missing from the app"))?;
    // Make sure macOS knows about this copy (it may have just been moved
    // into Applications), then switch it on.
    let _ = pluginkit(&["-a", &appex.to_string_lossy()]);
    let _ = pluginkit(&["-e", "use", "-i", EXTENSION_ID]);
    restart_extension();
    if is_installed() {
        Ok(())
    } else {
        Err(anyhow!("macOS did not turn the Finder extension on"))
    }
}

pub fn remove() -> Result<()> {
    let _ = pluginkit(&["-e", "ignore", "-i", EXTENSION_ID]);
    restart_extension();
    Ok(())
}

/// Finder keeps a running extension until it quits; stop it so the change
/// shows on the next right-click.
fn restart_extension() {
    let _ = Command::new("/usr/bin/killall").arg("RightClickConvertFinder").output();
}

/// The Finder menu reads whether the AI tools are added each time it opens.
pub fn refresh_tools() {}
