//! File Explorer starts one copy of RightClick Convert per selected file. This turns that
//! burst of processes back into a single list: every copy writes its file to
//! a shared spool, one of them takes the whole list, and the rest exit.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

fn clean(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

fn spool_path(key: &str) -> PathBuf {
    std::env::temp_dir().join(format!("rcc-spool-{}.txt", clean(key)))
}

fn append(spool: &Path, file: &Path) {
    let line = format!("{}\n", file.to_string_lossy());
    for _ in 0..100 {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(spool) {
            if f.write_all(line.as_bytes()).is_ok() {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// Returns the full list if this process is the one that should do the work,
/// or `None` if another copy has taken this file along with its own.
pub fn gather(key: &str, file: &Path) -> Option<Vec<PathBuf>> {
    let spool = spool_path(key);
    append(&spool, file);

    let name: Vec<u16> = format!("Local\\RCCGather-{}", clean(key)).encode_utf16().chain(Some(0)).collect();
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if mutex.is_null() {
        return Some(vec![file.to_path_buf()]);
    }
    let wait = unsafe { WaitForSingleObject(mutex, 6000) };
    if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
        unsafe { CloseHandle(mutex) };
        return Some(vec![file.to_path_buf()]);
    }

    // Another copy already took our file along with its own: nothing to do.
    if !spool.exists() {
        unsafe {
            ReleaseMutex(mutex);
            CloseHandle(mutex);
        }
        return None;
    }

    // We are the collector. Wait until the other copies have stopped arriving.
    let size = || std::fs::metadata(&spool).map(|m| m.len()).unwrap_or(0);
    let began = Instant::now();
    let mut last = size();
    let mut calm = Instant::now();
    while began.elapsed() < Duration::from_millis(4000) {
        std::thread::sleep(Duration::from_millis(30));
        let now = size();
        if now != last {
            last = now;
            calm = Instant::now();
        } else if calm.elapsed() >= Duration::from_millis(170) {
            break;
        }
    }

    // Take the list in one atomic step, so a late arrival starts a fresh one
    // instead of being lost.
    let taken = spool.with_extension(format!("{}.taken", std::process::id()));
    let mut text = String::new();
    for _ in 0..50 {
        if std::fs::rename(&spool, &taken).is_ok() {
            text = std::fs::read_to_string(&taken).unwrap_or_default();
            let _ = std::fs::remove_file(&taken);
            break;
        }
        if !spool.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe {
        ReleaseMutex(mutex);
        CloseHandle(mutex);
    }

    let mut seen = std::collections::HashSet::new();
    let files: Vec<PathBuf> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter(|l| seen.insert(l.to_lowercase()))
        .map(PathBuf::from)
        .collect();
    if files.is_empty() {
        None
    } else {
        Some(files)
    }
}
