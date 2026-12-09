//! The AI models: which ones exist, where they live on this computer, and
//! downloading them. Nothing here runs a model.
//!
//! Every model is pinned in `models/manifest.json` (compiled into the app)
//! by exact size and SHA-256, so a download that was cut short, corrupted or
//! swapped for something else is never used.

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    /// What people call it.
    pub name: String,
    /// One short line: what it is for.
    #[serde(rename = "use")]
    pub purpose: String,
    pub file: String,
    /// Where it is downloaded from, when that is not the project's own
    /// models release.
    #[serde(default)]
    pub url: Option<String>,
    pub bytes: u64,
    pub sha256: String,
    pub license: String,
    pub source: String,
    /// A zip of program files rather than one model file: it is unpacked
    /// into a folder named after it, and only that folder is kept.
    #[serde(default)]
    pub unpack: bool,
    /// Only on this system (`std::env::consts::OS`, e.g. "windows"); left
    /// out of the add-on everywhere else.
    #[serde(default)]
    pub os: Option<String>,
    /// Only useful with a graphics card of its own (SeedVR2): left out of
    /// the add-on on PCs that have just the processor's graphics.
    #[serde(default)]
    pub gpu: bool,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: u32,
    pub base_url: String,
    pub models: Vec<Model>,
}

fn full_manifest() -> &'static Manifest {
    static M: OnceLock<Manifest> = OnceLock::new();
    M.get_or_init(|| {
        serde_json::from_str(include_str!("../../../../models/manifest.json")).expect("models/manifest.json is valid")
    })
}

/// The models this computer can use: everything in the manifest except
/// what is made for another system.
pub fn manifest() -> &'static Manifest {
    static M: OnceLock<Manifest> = OnceLock::new();
    M.get_or_init(|| {
        let mut m = full_manifest().clone();
        m.models.retain(|x| x.os.as_deref().map(|os| os == std::env::consts::OS).unwrap_or(true));
        if m.models.iter().any(|x| x.gpu) && !super::seedvr::supported() {
            m.models.retain(|x| !x.gpu);
        }
        m
    })
}

pub fn model(id: &str) -> Result<&'static Model> {
    manifest().models.iter().find(|m| m.id == id).ok_or_else(|| anyhow!("Unknown model {id}"))
}

impl Model {
    pub fn download_url(&self) -> String {
        // RCC_MODELS_URL points the downloads somewhere else: a mirror on a
        // company network, or a local folder server in the tests.
        if let Ok(base) = std::env::var("RCC_MODELS_URL") {
            return format!("{}/{}", base.trim_end_matches('/'), self.file);
        }
        match &self.url {
            Some(u) => u.clone(),
            None => format!("{}{}", manifest().base_url, self.file),
        }
    }
}

/// Where downloaded models are kept: the folder the user chose when adding
/// the AI tools, or else a per-user folder. No administrator rights.
pub fn models_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("RCC_MODELS") {
        return PathBuf::from(p);
    }
    crate::catalog::addon().folder.unwrap_or_else(default_dir)
}

/// The usual place, when the user has not chosen one.
pub fn default_dir() -> PathBuf {
    crate::catalog::data_dir().join("models")
}

/// Models that came with the app (the complete offline package): a `models`
/// folder next to the program. Read-only; never downloaded into or deleted.
pub fn bundled_dir() -> PathBuf {
    let dir = crate::util::tools_dir();
    // In a Mac app the program is in Contents/MacOS and data belongs in
    // Contents/Resources.
    if cfg!(target_os = "macos") {
        if let Some(resources) = dir.parent().map(|c| c.join("Resources").join("models")).filter(|p| p.is_dir()) {
            return resources;
        }
    }
    dir.join("models")
}

/// The folder an unpacked zip goes into: its name without `.zip`.
pub fn unpacked_name(m: &Model) -> &str {
    m.file.strip_suffix(".zip").unwrap_or(&m.file)
}

/// Written into an unpacked folder once every file is out, so a folder
/// left half-unpacked is never used.
const UNPACKED_MARK: &str = ".unpacked-sha256";

/// What a model is called once installed in a folder: its file, or for a
/// zip the folder it was unpacked into.
pub fn stored_name(m: &Model) -> &str {
    if m.unpack {
        unpacked_name(m)
    } else {
        &m.file
    }
}

/// The model (or unpacked folder) in `dir`, when it is complete.
pub fn present_in(dir: &Path, m: &Model) -> Option<PathBuf> {
    if m.unpack {
        let folder = dir.join(unpacked_name(m));
        let mark = std::fs::read_to_string(folder.join(UNPACKED_MARK)).ok()?;
        return (mark.trim() == m.sha256).then_some(folder);
    }
    let p = dir.join(&m.file);
    std::fs::metadata(&p).map(|md| md.len() == m.bytes).unwrap_or(false).then_some(p)
}

/// The file of an installed model (the folder, for an unpacked zip),
/// wherever it is.
pub fn installed_path(m: &Model) -> Option<PathBuf> {
    [bundled_dir(), models_dir()].into_iter().find_map(|d| present_in(&d, m))
}

/// Came with the app, so it is never downloaded or removed.
pub fn is_bundled(m: &Model) -> bool {
    present_in(&bundled_dir(), m).is_some()
}

pub fn is_installed(id: &str) -> bool {
    model(id).ok().and_then(installed_path).is_some()
}

/// The path of a model that must already be installed.
pub fn require(id: &str) -> Result<PathBuf> {
    let m = model(id)?;
    installed_path(m).ok_or_else(|| not_installed(m))
}

/// Why a model that is needed is not here: its drive is not connected, or
/// it was never downloaded.
pub fn not_installed(m: &Model) -> anyhow::Error {
    match super::addon::storage_problem() {
        Some(problem) => anyhow!(problem),
        None => anyhow!("The {} model is not installed", m.name),
    }
}

/// The models in `ids` that still have to be downloaded.
pub fn missing(ids: &[&str]) -> Vec<&'static Model> {
    let mut out: Vec<&'static Model> = Vec::new();
    for id in ids {
        if let Ok(m) = model(id) {
            if installed_path(m).is_none() && !out.iter().any(|x| x.id == m.id) {
                out.push(m);
            }
        }
    }
    out
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    pub model: Model,
    pub installed: bool,
    /// Came with the app, so it cannot be removed from here.
    pub bundled: bool,
}

pub fn status() -> Vec<Status> {
    manifest()
        .models
        .iter()
        .map(|m| {
            let path = installed_path(m);
            Status {
                model: m.clone(),
                installed: path.is_some(),
                bundled: path.map(|p| p.starts_with(bundled_dir())).unwrap_or(false),
            }
        })
        .collect()
}

pub fn remove(id: &str) -> Result<()> {
    let m = model(id)?;
    if m.unpack {
        let folder = models_dir().join(unpacked_name(m));
        if folder.exists() {
            std::fs::remove_dir_all(&folder).with_context(|| format!("Could not remove {}", m.name))?;
        }
    }
    let path = models_dir().join(&m.file);
    if path.is_file() {
        std::fs::remove_file(&path).with_context(|| format!("Could not remove {}", m.name))?;
    }
    let _ = std::fs::remove_file(part_path(m));
    Ok(())
}

fn part_path(m: &Model) -> PathBuf {
    models_dir().join(format!("{}.part", m.file))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Big files come in pieces of this size, each its own request, so a slow
/// connection only has to finish one piece in time, and a dropped one costs
/// one piece.
const PIECE: u64 = 32 << 20;
/// Tries per piece before the download is reported as failed.
const TRIES: u32 = 5;

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    // The system's own certificate store and proxy settings, so downloads
    // also work on office networks that inspect traffic.
    ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(60)))
        // Per request, so per piece: 32 MB in 5 minutes is about 110 KB/s.
        .timeout_recv_body(Some(std::time::Duration::from_secs(300)))
        .build()
        .new_agent()
}

/// Download one model. `progress` gets bytes so far (of `Model::bytes`).
/// A download that was interrupted carries on where it stopped. The file
/// only takes its real name once its size and checksum are right.
pub fn download(m: &Model, cancel: &AtomicBool, progress: &(dyn Fn(u64) + Sync)) -> Result<PathBuf> {
    if let Some(p) = installed_path(m) {
        return Ok(p);
    }
    let dir = models_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("Could not create {}", dir.display()))?;
    let dest = if m.unpack { dir.join(unpacked_name(m)) } else { dir.join(&m.file) };
    let part = part_path(m);
    let mut have = std::fs::metadata(&part).map(|md| md.len()).unwrap_or(0);
    if have > m.bytes {
        let _ = std::fs::remove_file(&part);
        have = 0;
    }
    let url = m.download_url();
    let agent = agent();
    progress(have);
    let mut failures = 0;
    while have < m.bytes {
        let before = have;
        match fetch_piece(&agent, &url, m, &part, &mut have, cancel, progress) {
            Ok(()) => failures = 0,
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    bail!("Cancelled");
                }
                // Anything received counts as progress, so only a piece that
                // keeps failing with nothing to show ends the download.
                failures = if have > before { 1 } else { failures + 1 };
                if failures >= TRIES {
                    return Err(e);
                }
                for _ in 0..failures * 4 {
                    if cancel.load(Ordering::Relaxed) {
                        bail!("Cancelled");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
        }
    }
    verify_and_install(m, &part, &dest)
}

/// Fetch the next piece of `m` into `part`, which holds `have` bytes, and
/// add what arrives to `have` (also when it fails part way).
fn fetch_piece(
    agent: &ureq::Agent,
    url: &str,
    m: &Model,
    part: &Path,
    have: &mut u64,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u64) + Sync),
) -> Result<()> {
    let end = (*have + PIECE).min(m.bytes) - 1;
    let resp = agent
        .get(url)
        .header("Range", &format!("bytes={}-{end}", *have))
        .call()
        .map_err(|e| anyhow!("Could not download {}: {e}", m.name))?;
    // A server that ignores the range sends the whole file again.
    let resumed = resp.status() == 206;
    if !resumed {
        *have = 0;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .with_context(|| format!("Could not write {}", part.display()))?;
    let mut body = resp.into_body().into_with_config().limit(m.bytes + 1).reader();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        let n = body.read(&mut buf).map_err(|e| anyhow!("The download of {} was interrupted: {e}", m.name))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).with_context(|| format!("Could not write {}", part.display()))?;
        *have += n as u64;
        progress((*have).min(m.bytes));
    }
    file.flush()?;
    if *have > m.bytes {
        let _ = std::fs::remove_file(part);
        *have = 0;
        bail!("The download of {} was longer than expected", m.name);
    }
    Ok(())
}

fn verify_and_install(m: &Model, part: &Path, dest: &Path) -> Result<PathBuf> {
    let size = std::fs::metadata(part).map(|md| md.len()).unwrap_or(0);
    if size < m.bytes {
        bail!("The download of {} stopped early. Try again and it will carry on.", m.name);
    }
    let sum = if size == m.bytes { sha256_file(part)? } else { String::new() };
    if sum != m.sha256 {
        let _ = std::fs::remove_file(part);
        bail!("The downloaded {} file did not pass its checksum and was discarded", m.name);
    }
    if m.unpack {
        unpack(m, part, dest)?;
        let _ = std::fs::remove_file(part);
        return Ok(dest.to_path_buf());
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(part, dest).with_context(|| format!("Could not save {}", dest.display()))?;
    Ok(dest.to_path_buf())
}

/// Unpack a checked zip into `dest`, replacing whatever was there. The
/// mark that makes it count as installed goes in last.
fn unpack(m: &Model, zip_path: &Path, dest: &Path) -> Result<()> {
    let _ = std::fs::remove_dir_all(dest);
    std::fs::create_dir_all(dest).with_context(|| format!("Could not create {}", dest.display()))?;
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| anyhow!("{} is not a readable zip: {e}", m.name))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        // Only plain files at safe places inside `dest`; folders are made as needed.
        let Some(rel) = entry.enclosed_name() else { continue };
        if entry.is_dir() {
            continue;
        }
        let out = dest.join(rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut f = std::fs::File::create(&out).with_context(|| format!("Could not write {}", out.display()))?;
        std::io::copy(&mut entry, &mut f).with_context(|| format!("Could not write {}", out.display()))?;
        // On a Mac, a program in the zip must stay runnable.
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            drop(f);
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode & 0o755))?;
        }
    }
    std::fs::write(dest.join(UNPACKED_MARK), &m.sha256)?;
    Ok(())
}

/// Install models from a folder of files (the offline package, or files
/// copied over from another computer). Returns the names of what was added.
pub fn import_folder(folder: &Path) -> Result<Vec<String>> {
    let dir = models_dir();
    std::fs::create_dir_all(&dir)?;
    let mut added = Vec::new();
    for m in &manifest().models {
        let src = folder.join(&m.file);
        if installed_path(m).is_some() || !src.is_file() {
            continue;
        }
        let part = part_path(m);
        std::fs::copy(&src, &part).with_context(|| format!("Could not copy {}", src.display()))?;
        let dest = if m.unpack { dir.join(unpacked_name(m)) } else { dir.join(&m.file) };
        verify_and_install(m, &part, &dest)?;
        added.push(m.name.clone());
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_is_complete() {
        let m = manifest();
        assert!(m.base_url.starts_with("https://") && m.base_url.ends_with('/'));
        let mut ids = std::collections::HashSet::new();
        for model in &m.models {
            assert!(ids.insert(&model.id), "duplicate id {}", model.id);
            assert_eq!(model.sha256.len(), 64, "{}", model.id);
            assert!(model.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(model.bytes > 1000);
            let kind_ok = if model.unpack {
                model.file.ends_with(".zip")
            } else {
                [".onnx", ".gguf", ".safetensors"].iter().any(|e| model.file.ends_with(e))
            };
            assert!(kind_ok && !model.file.contains(['/', '\\']), "{}", model.file);
            assert!(model.download_url().starts_with("https://"));
            assert!(["MIT", "BSD-3-Clause", "Apache-2.0"].contains(&model.license.as_str()), "{}", model.license);
        }
    }

    #[test]
    fn unpacks_a_zip_and_marks_it_last() {
        let dir = std::env::temp_dir().join(format!("rcc-unpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("engine.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("tool.exe", o).unwrap();
            w.write_all(b"hello").unwrap();
            w.start_file("../escape.txt", o).unwrap();
            w.write_all(b"no").unwrap();
            w.finish().unwrap();
        }
        let m = Model {
            id: "e".into(),
            name: "Engine".into(),
            purpose: String::new(),
            file: "engine.zip".into(),
            url: None,
            bytes: std::fs::metadata(&zip_path).unwrap().len(),
            sha256: sha256_file(&zip_path).unwrap(),
            license: "MIT".into(),
            source: String::new(),
            unpack: true,
            os: None,
            gpu: false,
        };
        assert!(present_in(&dir, &m).is_none());
        let dest = dir.join(unpacked_name(&m));
        verify_and_install(&m, &zip_path, &dest).unwrap();
        assert_eq!(present_in(&dir, &m), Some(dest.clone()));
        assert_eq!(std::fs::read(dest.join("tool.exe")).unwrap(), b"hello");
        assert!(!dir.join("escape.txt").exists());
        assert!(!zip_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
