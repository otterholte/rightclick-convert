//! RightClick-Convert-Setup.exe: one file that carries RightClick Convert inside it.
//!
//! It copies RightClick Convert into the current user's Programs folder (no administrator
//! rights), then starts RightClick Convert, whose welcome screen asks the three setup
//! questions. Nothing is added to Windows start-up and nothing keeps running
//! in the background.

#![windows_subsystem = "windows"]

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateFontW, HFONT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;

/// RightClick Convert's files, zipped by scripts/make_installer.ps1.
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/payload/payload.zip"));

const NO_WINDOW: u32 = 0x0800_0000;

fn target_dir() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("Programs").join("RightClick Convert"))
        .ok_or_else(|| "Windows did not say where programs go for this account.".to_string())
}

/// Close a copy that is already installed, so its files can be replaced.
fn release_old_copy(dir: &Path) {
    if !dir.join("rightclick-convert.exe").exists() {
        return;
    }
    let path = dir.join("rightclick-convert.exe").to_string_lossy().replace('\'', "''");
    let script = format!(
        "Get-Process rightclick-convert -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -eq '{path}' }} | Stop-Process -Force; \
         Get-AppxPackage -Name 'RightClickConvert.*' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue"
    );
    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .creation_flags(NO_WINDOW)
        .status();
}

fn extract(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(PAYLOAD)).map_err(|e| format!("The installer is damaged ({e}). Download it again."))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("The installer is damaged ({e}). Download it again."))?;
        // Only plain relative names are ever written, whatever the archive says.
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = dir.join(rel);
        if entry.is_dir() {
            let _ = std::fs::create_dir_all(&out);
            continue;
        }
        if let Some(parent) = out.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut data).map_err(|e| format!("The installer is damaged ({e}). Download it again."))?;
        // A file still held open for a moment (antivirus, the old copy
        // closing) gets a few tries before this counts as a failure.
        let mut last = String::new();
        let mut written = false;
        for attempt in 0..6 {
            match std::fs::write(&out, &data) {
                Ok(()) => {
                    written = true;
                    break;
                }
                Err(e) => {
                    last = e.to_string();
                    std::thread::sleep(std::time::Duration::from_millis(250 * (attempt + 1)));
                }
            }
        }
        if !written {
            return Err(format!("Could not write {}: {last}", out.display()));
        }
    }
    Ok(())
}

fn install() -> Result<PathBuf, String> {
    let dir = target_dir()?;
    release_old_copy(&dir);
    extract(&dir)?;
    Ok(dir)
}

fn message(text: &str, flags: MESSAGEBOX_STYLE) {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe { MessageBoxW(None, PCWSTR(wide.as_ptr()), w!("RightClick Convert Setup"), flags) };
}

/// A small "Installing RightClick Convert…" window, so a double-click visibly does something.
fn progress_window() -> Option<HWND> {
    unsafe {
        let scale = GetDpiForSystem().max(96) as f32 / 96.0;
        let (w, h) = ((360.0 * scale) as i32, (120.0 * scale) as i32);
        let x = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
        let y = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;
        let instance = GetModuleHandleW(None).ok()?;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("STATIC"),
            w!("Installing RightClick Convert\u{2026}"),
            WS_POPUP | WS_CAPTION | WS_VISIBLE | WINDOW_STYLE(0x0001 | 0x0200), // SS_CENTER | SS_CENTERIMAGE
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let _ = SetWindowTextW(hwnd, w!("Installing RightClick Convert\u{2026}"));
        let font: HFONT = CreateFontW((-17.0 * scale) as i32, 0, 0, 0, 400, 0, 0, 0, Default::default(), Default::default(), Default::default(), Default::default(), 0, w!("Segoe UI"));
        SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        Some(hwnd)
    }
}

fn pump_until<T>(worker: std::thread::JoinHandle<T>) -> T {
    unsafe {
        let mut msg = MSG::default();
        while !worker.is_finished() {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
    worker.join().expect("the installer thread stopped unexpectedly")
}

fn main() {
    // `RightClick-Convert-Setup.exe /quiet` installs without the welcome screen (used by tests).
    let quiet = std::env::args().skip(1).any(|a| a.eq_ignore_ascii_case("/quiet") || a == "--quiet");
    let window = if quiet { None } else { progress_window() };
    let result = pump_until(std::thread::spawn(install));
    if let Some(hwnd) = window {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    // The website offers the same installer under a second name,
    // "RightClick-Convert-Setup-with-AI-tools.exe": started from that, the
    // welcome screen has the AI tools switched on. A browser's " (1)" on a
    // second download keeps the name.
    let with_ai = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
        .is_some_and(|n| n.contains("with-ai"));
    match result {
        Ok(dir) => {
            let started = std::process::Command::new(dir.join("rightclick-convert.exe"))
                .arg(if quiet { "--setup-quiet" } else if with_ai { "--setup-ai" } else { "--setup" })
                .current_dir(&dir)
                .spawn();
            if started.is_err() && !quiet {
                message("RightClick Convert was copied to this PC but could not be started. Look for RightClick Convert in the Start menu.", MB_OK | MB_ICONWARNING);
            }
        }
        Err(e) => {
            if !quiet {
                message(&format!("RightClick Convert could not be installed.\n\n{e}"), MB_OK | MB_ICONERROR);
            }
            std::process::exit(1);
        }
    }
}
