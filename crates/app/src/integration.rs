//! The File Explorer right-click menu. Everything lives under the current
//! user's registry hive: no administrator rights, nothing system-wide.

use anyhow::Result;
use morph_engine::catalog::{all_exts, compress_target, targets_for_ext, Kind};
use winreg::enums::*;
use winreg::RegKey;

const VERB: &str = "Morph";
const PROG_ID: &str = "Morph.Convert";

fn base(ext: &str) -> String {
    format!("Software\\Classes\\SystemFileAssociations\\.{ext}\\shell\\{VERB}")
}

fn exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn is_installed() -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey(format!("{}\\shell\\90options\\command", base("jpg"))) {
        Ok(k) => k
            .get_value::<String, _>("")
            .map(|v| v.to_lowercase().contains(&exe().to_lowercase()))
            .unwrap_or(false),
        Err(_) => false,
    }
}

struct Item {
    key: String,
    label: String,
    args: String,
    separator_before: bool,
}

fn items_for(ext: &str, kind: Kind) -> Vec<Item> {
    let mut items = Vec::new();
    for (i, t) in targets_for_ext(ext).into_iter().enumerate() {
        items.push(Item {
            key: format!("{:02}{}", 10 + i, t.id),
            label: t.label.to_string(),
            args: format!("--quick {}", t.id),
            separator_before: false,
        });
    }
    let mut first_extra = true;
    let mut extra = |key: &str, label: &str, args: &str, items: &mut Vec<Item>| {
        items.push(Item { key: key.into(), label: label.into(), args: args.into(), separator_before: first_extra });
        first_extra = false;
    };
    if compress_target(ext).is_some() {
        extra("50compress", "Compress", "--quick compress", &mut items);
    }
    match kind {
        Kind::Image => extra("60combine", "Combine into one PDF", "--quick combine", &mut items),
        Kind::Pdf => extra("60combine", "Merge into one PDF", "--quick combine", &mut items),
        Kind::Audio => extra("60combine", "Join into one track", "--quick combine", &mut items),
        _ => {}
    }
    items.push(Item { key: "90options".into(), label: "More options…".into(), args: "--open".into(), separator_before: true });
    items
}

pub fn install() -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let exe = exe();
    for (ext, kind) in all_exts() {
        let path = base(ext);
        let _ = hkcu.delete_subkey_all(&path);
        let (key, _) = hkcu.create_subkey(&path)?;
        key.set_value("MUIVerb", &"Convert with Morph")?;
        key.set_value("Icon", &format!("\"{exe}\",0"))?;
        key.set_value("SubCommands", &"")?;
        key.set_value("MultiSelectModel", &"Player")?;
        for item in items_for(ext, kind) {
            let (k, _) = hkcu.create_subkey(format!("{path}\\shell\\{}", item.key))?;
            k.set_value("MUIVerb", &item.label)?;
            k.set_value("MultiSelectModel", &"Player")?;
            if item.separator_before {
                k.set_value("CommandFlags", &0x20u32)?;
            }
            let (c, _) = hkcu.create_subkey(format!("{path}\\shell\\{}\\command", item.key))?;
            c.set_value("", &format!("\"{exe}\" {} \"%1\"", item.args))?;
        }
    }
    // Folders: open Morph with everything inside.
    let dir = format!("Software\\Classes\\Directory\\shell\\{VERB}");
    let (key, _) = hkcu.create_subkey(&dir)?;
    key.set_value("MUIVerb", &"Convert with Morph")?;
    key.set_value("Icon", &format!("\"{exe}\",0"))?;
    let (c, _) = hkcu.create_subkey(format!("{dir}\\command"))?;
    c.set_value("", &format!("\"{exe}\" --open \"%1\""))?;
    // "Open with > Morph": a top-level route on Windows 11. This never
    // changes which app opens a file by default.
    let (prog, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}"))?;
    prog.set_value("", &"File to convert")?;
    prog.set_value("FriendlyTypeName", &"File to convert")?;
    let (app, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}\\Application"))?;
    app.set_value("ApplicationName", &"Morph")?;
    app.set_value("ApplicationDescription", &"Convert and compress files")?;
    app.set_value("ApplicationIcon", &format!("\"{exe}\",0"))?;
    let (icon, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}\\DefaultIcon"))?;
    icon.set_value("", &format!("\"{exe}\",0"))?;
    let (open, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}\\shell\\open\\command"))?;
    open.set_value("", &format!("\"{exe}\" --open \"%1\""))?;
    let (appkey, _) = hkcu.create_subkey("Software\\Classes\\Applications\\morph.exe")?;
    appkey.set_value("FriendlyAppName", &"Morph")?;
    let (appcmd, _) = hkcu.create_subkey("Software\\Classes\\Applications\\morph.exe\\shell\\open\\command")?;
    appcmd.set_value("", &format!("\"{exe}\" --open \"%1\""))?;
    let (types, _) = hkcu.create_subkey("Software\\Classes\\Applications\\morph.exe\\SupportedTypes")?;
    for (ext, _) in all_exts() {
        types.set_value(format!(".{ext}"), &"")?;
        let (owp, _) = hkcu.create_subkey(format!("Software\\Classes\\.{ext}\\OpenWithProgids"))?;
        owp.set_value(PROG_ID, &"")?;
    }
    notify_shell();
    Ok(())
}

pub fn remove() -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let _ = hkcu.delete_subkey_all(format!("Software\\Classes\\{PROG_ID}"));
    let _ = hkcu.delete_subkey_all("Software\\Classes\\Applications\\morph.exe");
    for (ext, _) in all_exts() {
        if let Ok(k) = hkcu.open_subkey_with_flags(format!("Software\\Classes\\.{ext}\\OpenWithProgids"), KEY_SET_VALUE) {
            let _ = k.delete_value(PROG_ID);
        }
    }
    for (ext, _) in all_exts() {
        let _ = hkcu.delete_subkey_all(base(ext));
        // Tidy up containers we created, but only if nothing else lives there.
        for parent in [
            format!("Software\\Classes\\SystemFileAssociations\\.{ext}\\shell"),
            format!("Software\\Classes\\SystemFileAssociations\\.{ext}"),
        ] {
            if let Ok(k) = hkcu.open_subkey(&parent) {
                if k.enum_keys().next().is_none() && k.enum_values().next().is_none() {
                    let _ = hkcu.delete_subkey(&parent);
                }
            }
        }
    }
    let _ = hkcu.delete_subkey_all(format!("Software\\Classes\\Directory\\shell\\{VERB}"));
    notify_shell();
    Ok(())
}

fn notify_shell() {
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
}
