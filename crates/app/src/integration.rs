//! The File Explorer right-click menu. Everything lives under the current
//! user's registry hive: no administrator rights, nothing system-wide.

use anyhow::Result;
use rcc_engine::catalog::{
    all_exts, compress_target, guid_string, shell_clsid, shell_compress_clsid, shell_tools_clsid, targets_for_ext, tool_group_label, tool_menu, tools_ext,
    Kind, COMPRESS_KINDS, COMPRESS_PACKAGE, KINDS, SHELL_PACKAGE, TOOLS_PACKAGE,
};
use std::path::{Path, PathBuf};
use winreg::enums::*;
use winreg::RegKey;

const VERB: &str = "RightClickConvert";
const PROG_ID: &str = "RightClickConvert.File";

fn base(ext: &str) -> String {
    format!("Software\\Classes\\SystemFileAssociations\\.{ext}\\shell\\{VERB}")
}

fn exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn is_installed() -> bool {
    if store() {
        return true;
    }
    package_registered() || classic_installed()
}

fn classic_installed() -> bool {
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
    /// What to run. Empty for a submenu.
    args: String,
    separator_before: bool,
    /// A submenu ("Convert ›", "Compress ›").
    children: Vec<Item>,
}

fn item(key: &str, label: &str, args: &str, separator_before: bool) -> Item {
    Item { key: key.into(), label: label.into(), args: args.into(), separator_before, children: Vec::new() }
}

/// The "Convert" flyout: the formats, then the extras. Kept within the 16
/// entries Windows shows in a classic cascading menu.
fn items_for(ext: &str, kind: Kind) -> Vec<Item> {
    let mut targets = targets_for_ext(ext);
    let others = usize::from(matches!(kind, Kind::Image | Kind::Pdf | Kind::Audio)) + 1;
    for rare in ["ico", "tiff", "bmp", "gif"] {
        if targets.len() + others <= 16 {
            break;
        }
        targets.retain(|t| t.id != rare);
    }
    let mut items: Vec<Item> = targets
        .into_iter()
        .enumerate()
        .map(|(i, t)| item(&format!("{:02}{}", 10 + i, t.id), t.label, &format!("--quick {}", t.id), false))
        .collect();
    match kind {
        Kind::Image => items.push(item("60combine", "Combine into one PDF", "--quick combine", true)),
        Kind::Pdf => items.push(item("60combine", "Merge into one PDF", "--quick combine", true)),
        Kind::Audio => items.push(item("60combine", "Join into one track", "--quick combine", true)),
        _ => {}
    }
    items.push(item("90options", "More options…", "--open", true));
    items
}

fn compress_items() -> Vec<Item> {
    vec![
        item("10light", "Light", "--quick compress-light", false),
        item("20balanced", "Balanced", "--quick compress", false),
        item("30max", "Max", "--quick compress-max", false),
        item("90size", "To a specific size…", "--open --target-size", true),
    ]
}

/// The "Image Tools" menu. The classic menu can nest, so each group of
/// tools gets its own submenu; single tools sit beside them.
fn tools_items() -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut last = None;
    for (i, t) in tool_menu(rcc_engine::catalog::addon().on).into_iter().enumerate() {
        let args = if t.opens_app { format!("--open --tool {}", t.id) } else { format!("--quick {}", t.id) };
        let new_group = last != Some(t.group);
        last = Some(t.group);
        match tool_group_label(t.group) {
            Some(group) => {
                if new_group {
                    items.push(Item { key: format!("{:02}{:?}", 10 + i, t.group).to_lowercase(), label: group.into(), args: String::new(), separator_before: false, children: Vec::new() });
                }
                let parent = items.last_mut().expect("just pushed");
                let custom = t.opens_app && !parent.children.is_empty();
                parent.children.push(item(&format!("{:02}{}", 10 + i, t.id), t.label, &args, custom));
            }
            None => items.push(item(&format!("{:02}{}", 10 + i, t.id), t.label, &args, false)),
        }
    }
    items
}

fn tools_base(ext: &str) -> String {
    format!("Software\\Classes\\SystemFileAssociations\\.{ext}\\shell\\{VERB}Tools")
}

fn compress_base(ext: &str) -> String {
    format!("Software\\Classes\\SystemFileAssociations\\.{ext}\\shell\\{VERB}Compress")
}

/// The icon files the menus point at live next to the app.
fn write_icons() {
    let dir = install_dir();
    let files: [(&str, &[u8]); 3] = [
        ("icon.ico", include_bytes!("../icons/icon.ico")),
        ("compress.ico", include_bytes!("../icons/compress.ico")),
        ("tools.ico", include_bytes!("../icons/tools.ico")),
    ];
    for (name, bytes) in files {
        let path = dir.join(name);
        if std::fs::read(&path).map(|old| old != bytes).unwrap_or(true) {
            let _ = std::fs::write(&path, bytes);
        }
    }
}

fn write_menu(hkcu: &RegKey, path: &str, title: &str, icon: &str, items: Vec<Item>, exe: &str) -> Result<()> {
    let _ = hkcu.delete_subkey_all(path);
    let (key, _) = hkcu.create_subkey(path)?;
    key.set_value("MUIVerb", &title)?;
    key.set_value("Icon", &icon)?;
    key.set_value("SubCommands", &"")?;
    key.set_value("MultiSelectModel", &"Player")?;
    write_items(hkcu, path, items, exe)
}

fn write_items(hkcu: &RegKey, path: &str, items: Vec<Item>, exe: &str) -> Result<()> {
    for item in items {
        let here = format!("{path}\\shell\\{}", item.key);
        let (k, _) = hkcu.create_subkey(&here)?;
        k.set_value("MUIVerb", &item.label)?;
        k.set_value("MultiSelectModel", &"Player")?;
        if item.separator_before {
            k.set_value("CommandFlags", &0x20u32)?;
        }
        if item.children.is_empty() {
            let (c, _) = hkcu.create_subkey(format!("{here}\\command"))?;
            c.set_value("", &format!("\"{exe}\" {} \"%1\"", item.args))?;
        } else {
            k.set_value("SubCommands", &"")?;
            write_items(hkcu, &here, item.children, exe)?;
        }
    }
    Ok(())
}

/// The classic menu (under "Show more options" on Windows 11) and "Open with".
fn install_registry() -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let exe = exe();
    write_icons();
    let squeeze_icon = install_dir().join("compress.ico").to_string_lossy().to_string();
    let tools_icon = install_dir().join("tools.ico").to_string_lossy().to_string();
    for (ext, kind) in all_exts() {
        write_menu(&hkcu, &base(ext), "Convert", &format!("\"{exe}\",0"), items_for(ext, kind), &exe)?;
        let _ = hkcu.delete_subkey_all(compress_base(ext));
        if compress_target(ext).is_some() {
            write_menu(&hkcu, &compress_base(ext), "Compress", &squeeze_icon, compress_items(), &exe)?;
        }
        let _ = hkcu.delete_subkey_all(tools_base(ext));
        if tools_ext(ext) {
            write_menu(&hkcu, &tools_base(ext), "Image Tools", &tools_icon, tools_items(), &exe)?;
        }
    }
    // Folders: open RightClick Convert with everything inside.
    let dir = format!("Software\\Classes\\Directory\\shell\\{VERB}");
    let (key, _) = hkcu.create_subkey(&dir)?;
    key.set_value("MUIVerb", &"RightClick Convert")?;
    key.set_value("Icon", &format!("\"{exe}\",0"))?;
    let (c, _) = hkcu.create_subkey(format!("{dir}\\command"))?;
    c.set_value("", &format!("\"{exe}\" --open \"%1\""))?;
    // "Open with > RightClick Convert": a top-level route on Windows 11. This never
    // changes which app opens a file by default.
    let (prog, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}"))?;
    prog.set_value("", &"File to convert")?;
    prog.set_value("FriendlyTypeName", &"File to convert")?;
    let (app, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}\\Application"))?;
    app.set_value("ApplicationName", &"RightClick Convert")?;
    app.set_value("ApplicationDescription", &"Convert and compress files")?;
    app.set_value("ApplicationIcon", &format!("\"{exe}\",0"))?;
    let (icon, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}\\DefaultIcon"))?;
    icon.set_value("", &format!("\"{exe}\",0"))?;
    let (open, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROG_ID}\\shell\\open\\command"))?;
    open.set_value("", &format!("\"{exe}\" --open \"%1\""))?;
    let (appkey, _) = hkcu.create_subkey("Software\\Classes\\Applications\\rightclick-convert.exe")?;
    appkey.set_value("FriendlyAppName", &"RightClick Convert")?;
    let (appcmd, _) = hkcu.create_subkey("Software\\Classes\\Applications\\rightclick-convert.exe\\shell\\open\\command")?;
    appcmd.set_value("", &format!("\"{exe}\" --open \"%1\""))?;
    let (types, _) = hkcu.create_subkey("Software\\Classes\\Applications\\rightclick-convert.exe\\SupportedTypes")?;
    for (ext, _) in all_exts() {
        types.set_value(format!(".{ext}"), &"")?;
        let (owp, _) = hkcu.create_subkey(format!("Software\\Classes\\.{ext}\\OpenWithProgids"))?;
        owp.set_value(PROG_ID, &"")?;
    }
    notify_shell();
    Ok(())
}

fn remove_registry() -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let _ = hkcu.delete_subkey_all(format!("Software\\Classes\\{PROG_ID}"));
    let _ = hkcu.delete_subkey_all("Software\\Classes\\Applications\\rightclick-convert.exe");
    for (ext, _) in all_exts() {
        if let Ok(k) = hkcu.open_subkey_with_flags(format!("Software\\Classes\\.{ext}\\OpenWithProgids"), KEY_SET_VALUE) {
            let _ = k.delete_value(PROG_ID);
        }
    }
    for (ext, _) in all_exts() {
        let _ = hkcu.delete_subkey_all(base(ext));
        let _ = hkcu.delete_subkey_all(compress_base(ext));
        let _ = hkcu.delete_subkey_all(tools_base(ext));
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

// ------------------------------------------------ Windows 11 menu (package)
//
// The top level of the Windows 11 right-click menu only accepts entries from
// apps that Windows knows as a "package". RightClick Convert registers a small one that
// points at its own folder: no installer, no administrator rights, and it is
// removed again with one command.

fn install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

/// Is the Explorer extension library sitting next to the app?
fn modern_available() -> bool {
    // RCC_CLASSIC_MENU lets tests exercise the fallback that PCs without
    // Developer Mode get.
    std::env::var_os("RCC_CLASSIC_MENU").is_none() && install_dir().join("rcc_shell.dll").exists()
}

fn package_registered() -> bool {
    is_registered(SHELL_PACKAGE)
}

fn is_registered(package: &str) -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(packages) = hkcu.open_subkey(
        "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages",
    ) else {
        return false;
    };
    let prefix = format!("{}_", package.to_lowercase());
    packages.enum_keys().flatten().any(|k| k.to_lowercase().starts_with(&prefix))
}

/// Windows 11 puts all of one package's commands under a submenu named after
/// the package, which would push the formats a level too deep (it only shows
/// one submenu level). So Convert, Compress and Image Tools are three packages.
enum Menu {
    Convert,
    Compress,
    Tools,
}

impl Menu {
    fn package(&self) -> &'static str {
        match self {
            Menu::Convert => SHELL_PACKAGE,
            Menu::Compress => COMPRESS_PACKAGE,
            Menu::Tools => TOOLS_PACKAGE,
        }
    }
    /// Where the package's manifest and logos live (its install location);
    /// the app folder is the external location for both.
    fn dir(&self) -> PathBuf {
        match self {
            Menu::Convert => install_dir(),
            Menu::Compress => install_dir().join("compress-menu"),
            Menu::Tools => install_dir().join("tools-menu"),
        }
    }
}

fn manifest(menu: &Menu) -> String {
    let class = |clsid| {
        format!(
            "              <com:Class Id=\"{}\" Path=\"rcc_shell.dll\" ThreadingModel=\"STA\"/>\n",
            guid_string(clsid)
        )
    };
    let mut classes = String::new();
    let mut types = String::new();
    let (name, app_id, description) = match menu {
        Menu::Convert => {
            for kind in std::iter::once(None).chain(KINDS.iter().map(|k| Some(*k))) {
                classes.push_str(&class(shell_clsid(kind)));
            }
            for (ext, kind) in all_exts() {
                types.push_str(&format!(
                    "            <desktop4:ItemType Type=\".{ext}\"><desktop4:Verb Id=\"RCConvert\" Clsid=\"{}\"/></desktop4:ItemType>\n",
                    guid_string(shell_clsid(Some(kind)))
                ));
            }
            types.push_str(&format!(
                "            <desktop5:ItemType Type=\"Directory\"><desktop5:Verb Id=\"RCConvert\" Clsid=\"{}\"/></desktop5:ItemType>\n",
                guid_string(shell_clsid(None))
            ));
            ("RightClick Convert", "RightClickConvert", "Convert files")
        }
        Menu::Compress => {
            for kind in COMPRESS_KINDS {
                classes.push_str(&class(shell_compress_clsid(kind)));
            }
            for (ext, kind) in all_exts() {
                if compress_target(ext).is_some() && COMPRESS_KINDS.contains(&kind) {
                    types.push_str(&format!(
                        "            <desktop4:ItemType Type=\".{ext}\"><desktop4:Verb Id=\"RCCompress\" Clsid=\"{}\"/></desktop4:ItemType>\n",
                        guid_string(shell_compress_clsid(kind))
                    ));
                }
            }
            ("RightClick Compress", "RightClickCompress", "Compress files")
        }
        Menu::Tools => {
            classes.push_str(&class(shell_tools_clsid()));
            for (ext, _) in all_exts() {
                if tools_ext(ext) {
                    types.push_str(&format!(
                        "            <desktop4:ItemType Type=\".{ext}\"><desktop4:Verb Id=\"RCTools\" Clsid=\"{}\"/></desktop4:ItemType>\n",
                        guid_string(shell_tools_clsid())
                    ));
                }
            }
            ("RightClick Image Tools", "RightClickImageTools", "Upscale, restore and edit pictures")
        }
    };
    let package = menu.package();
    let version = format!("{}.0", env!("CARGO_PKG_VERSION"));
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:uap10="http://schemas.microsoft.com/appx/manifest/uap/windows10/10"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  xmlns:desktop4="http://schemas.microsoft.com/appx/manifest/desktop/windows10/4"
  xmlns:desktop5="http://schemas.microsoft.com/appx/manifest/desktop/windows10/5"
  xmlns:com="http://schemas.microsoft.com/appx/manifest/com/windows10"
  IgnorableNamespaces="uap uap10 rescap desktop4 desktop5 com">
  <Identity Name="{package}" Publisher="CN=RightClick Convert" Version="{version}" ProcessorArchitecture="x64"/>
  <Properties>
    <DisplayName>{name}</DisplayName>
    <PublisherDisplayName>RightClick Convert</PublisherDisplayName>
    <Logo>menu-150.png</Logo>
    <uap10:AllowExternalContent>true</uap10:AllowExternalContent>
  </Properties>
  <Resources>
    <Resource Language="en-us"/>
  </Resources>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0"/>
  </Dependencies>
  <Capabilities>
    <rescap:Capability Name="runFullTrust"/>
    <rescap:Capability Name="unvirtualizedResources"/>
  </Capabilities>
  <Applications>
    <Application Id="{app_id}" Executable="rightclick-convert.exe" uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="win32App">
      <uap:VisualElements DisplayName="{name}" Description="{description}" BackgroundColor="transparent"
        Square150x150Logo="menu-150.png" Square44x44Logo="menu-44.png" AppListEntry="none"/>
      <Extensions>
        <desktop4:Extension Category="windows.fileExplorerContextMenus">
          <desktop4:FileExplorerContextMenus>
{types}          </desktop4:FileExplorerContextMenus>
        </desktop4:Extension>
        <com:Extension Category="windows.comServer">
          <com:ComServer>
            <com:SurrogateServer DisplayName="{name} right-click menu">
{classes}            </com:SurrogateServer>
          </com:ComServer>
        </com:Extension>
      </Extensions>
    </Application>
  </Applications>
</Package>
"#
    )
}

fn powershell(script: &str) -> (bool, String) {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(0x0800_0000)
        .output();
    match out {
        Ok(o) => (
            o.status.success(),
            format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
        ),
        Err(e) => (false, e.to_string()),
    }
}

fn log(package: &str, text: &str) {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("RightClick Convert")) {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(format!("menu-install-{package}.log")), text);
    }
}

fn register_package() -> bool {
    register(&Menu::Convert) && register(&Menu::Compress) && register(&Menu::Tools)
}

fn register(menu: &Menu) -> bool {
    let dir = menu.dir();
    let _ = std::fs::create_dir_all(&dir);
    let files: [(&str, &[u8]); 2] = match menu {
        Menu::Convert => [
            ("menu-44.png", include_bytes!("../icons/icon-44.png")),
            ("menu-150.png", include_bytes!("../icons/icon-150.png")),
        ],
        Menu::Compress => [
            ("menu-44.png", include_bytes!("../icons/compress-44.png")),
            ("menu-150.png", include_bytes!("../icons/compress-150.png")),
        ],
        Menu::Tools => [
            ("menu-44.png", include_bytes!("../icons/tools-44.png")),
            ("menu-150.png", include_bytes!("../icons/tools-150.png")),
        ],
    };
    for (name, bytes) in files {
        if std::fs::write(dir.join(name), bytes).is_err() {
            return false;
        }
    }
    let manifest_path = dir.join("AppxManifest.xml");
    if std::fs::write(&manifest_path, manifest(menu)).is_err() {
        return false;
    }
    let quote = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let package = menu.package();
    let script = format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; \
         Get-AppxPackage -Name '{package}' | Remove-AppxPackage; \
         Add-AppxPackage -Register '{}' -ExternalLocation '{}'",
        quote(&manifest_path),
        quote(&install_dir())
    );
    let (ok, output) = powershell(&script);
    log(package, &format!("register ok={ok}\n{output}"));
    ok && is_registered(package)
}

fn unregister_package() {
    for package in [SHELL_PACKAGE, COMPRESS_PACKAGE, TOOLS_PACKAGE] {
        if is_registered(package) {
            let (ok, output) = powershell(&format!(
                "$ProgressPreference='SilentlyContinue'; Get-AppxPackage -Name '{package}' | Remove-AppxPackage"
            ));
            log(package, &format!("unregister ok={ok}\n{output}"));
        }
    }
}

/// Only the classic right-click entries; "Open with" stays.
fn remove_classic_verbs() {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for (ext, _) in all_exts() {
        let _ = hkcu.delete_subkey_all(base(ext));
        let _ = hkcu.delete_subkey_all(compress_base(ext));
        let _ = hkcu.delete_subkey_all(tools_base(ext));
    }
    let _ = hkcu.delete_subkey_all(format!("Software\\Classes\\Directory\\shell\\{VERB}"));
    notify_shell();
}

/// Installed from the Microsoft Store: Windows itself adds the menu from the
/// package, so there is nothing to register and nothing to turn off.
pub fn store() -> bool {
    let dir = install_dir();
    dir.join("store.mode").exists() || dir.to_string_lossy().to_ascii_lowercase().contains(r"\windowsapps\")
}

/// Turn the right-click menu on. Prefers the Windows 11 top-level entry and
/// keeps the classic one only when that is not possible, so the menu never
/// shows RightClick Convert twice.
pub fn install() -> Result<()> {
    if store() {
        // A copy downloaded from the website may still have its own menu: drop
        // it so the menu never shows RightClick Convert twice.
        if package_registered() || is_registered(COMPRESS_PACKAGE) || is_registered(TOOLS_PACKAGE) {
            unregister_package();
        }
        let _ = remove_registry();
        return Ok(());
    }
    install_registry()?;
    if modern_available() && register_package() {
        remove_classic_verbs();
    } else {
        // Never show RightClick Convert twice: no top-level entry alongside the classic one.
        unregister_package();
    }
    Ok(())
}

/// The AI tools were added or removed: bring the classic menu's Image Tools
/// up to date. (The Windows 11 menu reads the state each time it opens.)
pub fn refresh_tools() {
    if store() {
        return;
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if hkcu.open_subkey(tools_base("jpg")).is_err() {
        return;
    }
    let exe = exe();
    let tools_icon = install_dir().join("tools.ico").to_string_lossy().to_string();
    for (ext, _) in all_exts() {
        if tools_ext(ext) {
            let _ = hkcu.delete_subkey_all(tools_base(ext));
            let _ = write_menu(&hkcu, &tools_base(ext), "Image Tools", &tools_icon, tools_items(), &exe);
        }
    }
}

pub fn remove() -> Result<()> {
    if store() {
        return Ok(());
    }
    unregister_package();
    remove_registry()
}