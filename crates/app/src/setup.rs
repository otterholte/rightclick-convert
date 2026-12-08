//! Putting RightClick Convert on a PC and taking it off again. Everything is per-user:
//! no administrator rights, nothing that starts with Windows, no background
//! process. RightClick Convert only runs when it is opened or picked from a right-click.

use crate::integration;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use winreg::enums::*;
use winreg::RegKey;

const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RightClickConvert";

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn install_dir() -> PathBuf {
    exe().parent().map(Path::to_path_buf).unwrap_or_default()
}

fn known_folder(name: &str) -> Option<PathBuf> {
    // Desktop and Start menu can be redirected (OneDrive, policies), so ask
    // Windows where they are instead of guessing.
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders")
        .ok()?;
    let raw: String = key.get_value(name).ok()?;
    let mut out = raw.clone();
    for var in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Ok(value) = std::env::var(var) {
            out = out.replace(&format!("%{var}%"), &value).replace(&format!("%{}%", var.to_uppercase()), &value);
        }
    }
    if out.contains('%') {
        None
    } else {
        Some(PathBuf::from(out))
    }
}

fn desktop_link() -> Option<PathBuf> {
    known_folder("Desktop").map(|d| d.join("RightClick Convert.lnk"))
}

fn start_link() -> Option<PathBuf> {
    known_folder("Programs").map(|d| d.join("RightClick Convert.lnk"))
}

fn powershell(script: &str) -> bool {
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(0x0800_0000)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn make_shortcut(link: &Path) -> bool {
    let quote = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let exe = exe();
    powershell(&format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath = '{}'; \
         $s.WorkingDirectory = '{}'; $s.IconLocation = '{},0'; $s.Description = 'Convert and compress files'; $s.Save()",
        quote(link),
        quote(&exe),
        quote(&install_dir()),
        quote(&exe)
    ))
}

pub fn desktop_shortcut_exists() -> bool {
    desktop_link().map(|l| l.exists()).unwrap_or(false)
}

pub fn set_desktop_shortcut(on: bool) {
    let Some(link) = desktop_link() else { return };
    if on {
        if !link.exists() {
            make_shortcut(&link);
        }
    } else {
        let _ = std::fs::remove_file(link);
    }
}

fn folder_kb(dir: &Path) -> u32 {
    let bytes: u64 = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
        .unwrap_or(0);
    (bytes / 1024) as u32
}

/// Before version 1.1 this app was called Morph. Bring its settings and
/// desktop shortcut across, then remove the old copy so the right-click menu
/// never shows both. Does nothing on a PC that never had Morph.
fn retire_old_name() {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return };
    let old_exe = local.join("Programs").join("Morph").join("morph.exe");
    if !old_exe.exists() {
        return;
    }
    if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let old = appdata.join("Morph").join("settings.json");
        let new = crate::settings::path();
        if old.exists() && !new.exists() {
            if let Some(dir) = new.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::copy(&old, &new);
        }
    }
    let had_desktop = known_folder("Desktop").map(|d| d.join("Morph.lnk").exists()).unwrap_or(false);
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "morph.exe"])
        .creation_flags(0x0800_0000)
        .output();
    let _ = std::process::Command::new(&old_exe).arg("--uninstall").creation_flags(0x0800_0000).status();
    if had_desktop {
        set_desktop_shortcut(true);
    }
}

/// Run once after the files are in place (and again on every update).
/// Shortcuts on the desktop and the right-click menu are the user's choice
/// and are set from the welcome screen; an update keeps what they chose.
pub fn install() {
    retire_old_name();
    let exe = exe();
    let dir = install_dir();
    if let Some(link) = start_link() {
        make_shortcut(&link);
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok((key, _)) = hkcu.create_subkey(UNINSTALL_KEY) {
        let _ = key.set_value("DisplayName", &"RightClick Convert");
        let _ = key.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION"));
        let _ = key.set_value("Publisher", &"RightClick Convert");
        let _ = key.set_value("DisplayIcon", &format!("{},0", exe.to_string_lossy()));
        let _ = key.set_value("InstallLocation", &dir.to_string_lossy().to_string());
        let _ = key.set_value("UninstallString", &format!("\"{}\" --uninstall", exe.to_string_lossy()));
        let _ = key.set_value("NoModify", &1u32);
        let _ = key.set_value("NoRepair", &1u32);
        let _ = key.set_value("EstimatedSize", &folder_kb(&dir));
    }
    // An update re-registers the menu so it points at the new files.
    let settings = crate::settings::load();
    if settings.onboarded && settings.menu {
        let _ = integration::install();
    }
}

/// Remove everything RightClick Convert added, then the program folder itself.
pub fn uninstall() {
    let _ = integration::remove();
    for link in [desktop_link(), start_link()].into_iter().flatten() {
        let _ = std::fs::remove_file(link);
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let _ = hkcu.delete_subkey_all(UNINSTALL_KEY);
    // The AI tools may be in a folder the user chose (another drive): take
    // the models out of it too. Anything else in that folder stays.
    let _ = rcc_engine::tools::addon::remove();
    for var in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let _ = std::fs::remove_dir_all(PathBuf::from(base).join("RightClick Convert"));
        }
    }
    // A running program cannot delete its own folder, so a detached command
    // does it a moment after we exit.
    let dir = install_dir();
    if dir.join("rightclick-convert.exe").exists() && dir.file_name().map(|n| n == "RightClick Convert").unwrap_or(false) {
        let _ = std::process::Command::new("cmd.exe")
            .raw_arg(format!("/c timeout /t 2 /nobreak >nul & rmdir /s /q \"{}\"", dir.to_string_lossy()))
            .creation_flags(0x0800_0000)
            .spawn();
    }
}
