use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Folder holding ffmpeg.exe and pdfium.dll: next to the exe when installed,
/// the repo's `vendor` folder during development.
pub fn tools_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(p) = std::env::var("RCC_TOOLS") {
            return PathBuf::from(p);
        }
        let exe = std::env::current_exe().unwrap_or_default();
        let mut dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        if dir.join("ffmpeg.exe").exists() || dir.join("pdfium.dll").exists() {
            return dir;
        }
        for _ in 0..5 {
            let v = dir.join("vendor");
            if v.join("ffmpeg.exe").exists() {
                return v;
            }
            if !dir.pop() {
                break;
            }
        }
        exe.parent().map(Path::to_path_buf).unwrap_or_default()
    })
}

pub fn ffmpeg_path() -> Result<PathBuf> {
    let p = tools_dir().join("ffmpeg.exe");
    if p.exists() {
        Ok(p)
    } else {
        Err(anyhow!("FFmpeg is missing from the RightClick Convert folder"))
    }
}

pub fn pdfium_path() -> Result<PathBuf> {
    let p = tools_dir().join("pdfium.dll");
    if p.exists() {
        Ok(p)
    } else {
        Err(anyhow!("PDFium is missing from the RightClick Convert folder"))
    }
}

/// A command that never flashes a console window.
pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

pub fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(path) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                total += dir_size(&p);
            } else {
                total += file_size(&p);
            }
        }
    }
    total
}

pub fn stem_of(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into())
}

/// Where the result for `input` goes. Never returns a path that already exists,
/// so originals and earlier results are never overwritten.
pub fn output_path(input: &Path, out_dir: Option<&Path>, suffix: &str, ext: &str) -> PathBuf {
    let dir = out_dir
        .map(Path::to_path_buf)
        .or_else(|| input.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let stem = stem_of(input);
    // Windows hides file extensions by default, so "photo.jfif" and
    // "photo.jpg" look identical side by side. When the result would sit next
    // to a file of the same name, say what it is: "photo (JPG)".
    if suffix.is_empty() && !ext.is_empty() && shares_name(&dir, input, &stem) {
        match naming() {
            crate::Naming::Paren => return unique_path(&dir, &format!("{stem} ({})", ext.to_uppercase()), ext),
            crate::Naming::Dash => return unique_path(&dir, &format!("{stem}-{}", ext.to_lowercase()), ext),
            crate::Naming::Plain => {}
        }
    }
    unique_path(&dir, &format!("{stem}{suffix}"), ext)
}

/// Does `dir` already hold a file called `stem` (with any extension)?
fn shares_name(dir: &Path, input: &Path, stem: &str) -> bool {
    // Saving beside the original: the original itself is that file.
    if input.parent().map(|p| p == dir).unwrap_or(false) && input.exists() {
        return true;
    }
    let wanted = stem.to_lowercase();
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                let p = e.path();
                p.is_file() && p.file_stem().map(|s| s.to_string_lossy().to_lowercase() == wanted).unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

static CLAIMS: OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();

/// `dir/stem.ext`, or `dir/stem (2).ext` and so on if taken. Pass an empty
/// `ext` for a folder name. Names handed out are remembered so that parallel
/// conversions never collide.
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let claims = CLAIMS.get_or_init(Default::default);
    let mut claims = claims.lock().unwrap();
    let make = |n: u32| {
        let name = match (n, ext.is_empty()) {
            (1, true) => stem.to_string(),
            (1, false) => format!("{stem}.{ext}"),
            (n, true) => format!("{stem} ({n})"),
            (n, false) => format!("{stem} ({n}).{ext}"),
        };
        dir.join(name)
    };
    let mut n = 1;
    loop {
        let p = make(n);
        if !p.exists() && !claims.contains(&p) {
            claims.insert(p.clone());
            return p;
        }
        n += 1;
    }
}

/// Write to a temp file beside the destination and rename, so a cancelled or
/// failed conversion never leaves a half-written result behind.
pub fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;
    const HIDDEN: u32 = 0x2;
    let tmp = temp_sibling(dest);
    let _ = std::fs::remove_file(&tmp);
    let fail = |e: std::io::Error| anyhow!("Could not write {}: {e}", dest.display());
    // Hidden while it is being written, so the folder you are looking at does
    // not flicker with half-finished files.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .attributes(HIDDEN)
        .open(&tmp)
        .map_err(fail)?;
    if let Err(e) = file.write_all(bytes) {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(e));
    }
    drop(file);
    if let Err(e) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(e));
    }
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(dest.as_os_str()).chain(Some(0)).collect();
    unsafe { windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(wide.as_ptr(), 0x80) }; // FILE_ATTRIBUTE_NORMAL
    Ok(())
}

pub fn temp_sibling(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    // Keep the real extension last so tools that pick a format from it still work.
    let ext = dest
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    dest.with_file_name(format!(".{name}.rcc-tmp{ext}"))
}

pub fn friendly_io(e: &std::io::Error, path: &Path) -> anyhow::Error {
    use std::io::ErrorKind::*;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    match e.kind() {
        NotFound => anyhow!("{name} could not be found. Was it moved or deleted?"),
        PermissionDenied => anyhow!("Windows would not let RightClick Convert read or write {name}"),
        _ => anyhow!("{name}: {e}"),
    }
}

static NAMING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The naming style for this run (set once per job from its options).
pub fn set_naming(n: crate::Naming) {
    NAMING.store(n as u8, std::sync::atomic::Ordering::Relaxed);
}

pub fn naming() -> crate::Naming {
    match NAMING.load(std::sync::atomic::Ordering::Relaxed) {
        1 => crate::Naming::Dash,
        2 => crate::Naming::Plain,
        _ => crate::Naming::Paren,
    }
}

pub fn human_size(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", (bytes / 1024).max(1))
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    }
}