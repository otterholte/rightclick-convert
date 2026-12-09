//! 4x High Quality upscaling with SeedVR2 (ByteDance, Apache-2.0): a
//! one-step diffusion model that puts back real-looking detail and texture
//! where Real-ESRGAN smooths it away.
//!
//! It runs in stable-diffusion.cpp's `sd-cli` (MIT), a separate program
//! that comes with the AI add-on, on the graphics card through Vulkan. The
//! picture is written to a private temporary folder, `sd-cli` runs a small
//! script (`seedvr2.dgl`) over it, and the result is read back. Pictures
//! bigger than 1536 x 1536 output pixels are done in overlapping regions,
//! one run of `sd-cli` each, then blended together.
//!
//! Only on Windows, and only with a graphics card of its own (not one built
//! into the processor): anywhere else, or when the card cannot run it, the
//! upscale uses Real-ESRGAN x4plus as before.

use super::models;
use crate::image_conv::Pixels;
use anyhow::{anyhow, bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const ENGINE: &str = "seedvr2-engine";
pub const DIT: &str = "seedvr2-3b";
pub const VAE: &str = "seedvr2-vae";

const SCRIPT: &str = include_str!("seedvr2.dgl");

/// Side of a square region, in output pixels, that one run of the model
/// sees, tried in this order: a card that runs out of memory gets smaller
/// regions before giving up. Bigger is better: the model sees more of the
/// picture (on the test portrait, LPIPS 0.42 for the whole picture at once
/// against 0.50 in 640-pixel pieces). Measured on a 6 GB laptop card
/// (RTX 3060): up to 1536 x 1536 fits; 2048 x 2048 spills out of video
/// memory and the model step alone takes minutes.
const TILE_SIDES: [u32; 3] = [1536, 1024, 768];
/// How much neighbouring regions share, in output pixels, to blend the seam.
const OVERLAP: u32 = 128;
/// Inside a region, sd-cli encodes and decodes in tiles of this many pixels,
/// overlapping by a quarter: same result as untiled, and the VAE's memory
/// stays small. (Untiled, it needs several GB above 768 x 768.)
const VAE_TILE: u32 = 512;

/// Seconds to start sd-cli and load the model (once per tile), and seconds
/// per output megapixel, measured on an RTX 3060 Laptop GPU. For the "this
/// may take a while" warning and the progress ring.
const LOAD_SECONDS: f64 = 2.0;
/// Measured 2026-12-08 (Vulkan, one region): 18.5 s for 1600 x 1128, about
/// 9 s per megapixel after loading; a little more here for a hot laptop.
const SECONDS_PER_MP: f64 = 11.0;

/// This build can use SeedVR2 at all.
pub fn supported() -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
}

/// The models SeedVR2 needs: none where it is not supported, or on a PC
/// with no graphics card of its own, which would download 2.5 GB it cannot
/// use.
pub fn model_ids() -> Vec<&'static str> {
    if supported() && has_card() {
        vec![ENGINE, DIT, VAE]
    } else {
        vec![]
    }
}

/// Is there a graphics card that is not built into the processor? Asks
/// sd-cli once it is installed; before that, the display adapters Windows
/// lists (good enough to decide whether to download it).
pub fn has_card() -> bool {
    if !card_listed() {
        return false;
    }
    if models::is_installed(ENGINE) {
        return device().is_some();
    }
    true
}

/// Windows lists a graphics card that is not built into the processor (or
/// RCC_SEEDVR2_DEVICE says to use one). Cheap: reads the registry only.
pub fn card_listed() -> bool {
    std::env::var_os("RCC_SEEDVR2_DEVICE").is_some() || display_adapters().iter().any(|d| !integrated(d) && !virtual_adapter(d))
}

/// Display adapters that are not real graphics cards.
fn virtual_adapter(d: &str) -> bool {
    let d = d.to_ascii_lowercase();
    ["basic display", "basic render", "remote", "virtual", "parsec", "hyper-v", "vmware", "virtualbox", "citrix", "mirror", "idd"]
        .iter()
        .any(|k| d.contains(k))
}

/// Names of the display adapters installed on this PC.
fn display_adapters() -> Vec<String> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_LOCAL_MACHINE;
        const CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
        let Ok(class) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(CLASS) else { return vec![] };
        class
            .enum_keys()
            .flatten()
            .filter(|k| k.chars().all(|c| c.is_ascii_digit()))
            .filter_map(|k| class.open_subkey(&k).ok()?.get_value::<String, _>("DriverDesc").ok())
            .collect()
    }
    #[cfg(not(windows))]
    {
        vec![]
    }
}

/// Everything is installed and there is a graphics card to run it on.
pub fn ready() -> bool {
    supported() && model_ids().iter().all(|id| models::is_installed(id)) && device().is_some()
}

/// Roughly how long enlarging to `w` x `h` takes, in seconds, on a mid-range
/// laptop graphics card.
pub fn estimate_seconds(w: u32, h: u32) -> f64 {
    let mp = w as f64 * h as f64 / 1e6;
    // Tiles overlap, so they cover more than the picture.
    let tiles = plan(w, h, TILE_SIDES[0]);
    let covered: f64 = tiles.iter().map(|t| t.2 as f64 * t.3 as f64 / 1e6).sum();
    tiles.len() as f64 * LOAD_SECONDS + covered.max(mp) * SECONDS_PER_MP
}

fn sd_cli() -> Result<PathBuf> {
    let dir = models::require(ENGINE)?;
    let exe = dir.join("sd-cli.exe");
    if !exe.is_file() {
        bail!("The SeedVR2 engine is incomplete: sd-cli.exe is missing");
    }
    Ok(exe)
}

/// Integrated graphics share the computer's memory and are too slow for
/// this; software renderers are slower still.
fn integrated(description: &str) -> bool {
    let d = description.to_ascii_lowercase();
    ["intel(r) uhd", "intel(r) hd", "intel(r) iris", "intel(r) graphics", "llvmpipe", "microsoft basic", "swiftshader"]
        .iter()
        .any(|k| d.contains(k))
        || (d.contains("amd radeon(tm)") && d.contains("graphics") && !d.contains(" rx"))
        || d == "amd radeon graphics"
}

/// The Vulkan device to run on: the first graphics card that is not built
/// into the processor. Asked of `sd-cli` once per run of the app.
pub fn device() -> Option<String> {
    static DEV: OnceLock<Option<String>> = OnceLock::new();
    DEV.get_or_init(|| {
        if let Ok(d) = std::env::var("RCC_SEEDVR2_DEVICE") {
            return Some(d);
        }
        let exe = sd_cli().ok()?;
        let out = crate::util::quiet_command(&exe).arg("--list-devices").output().ok()?;
        pick_device(&String::from_utf8_lossy(&out.stdout))
    })
    .clone()
}

fn pick_device(listing: &str) -> Option<String> {
    listing
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .find(|(name, desc)| name.to_ascii_lowercase().starts_with("vulkan") && !integrated(desc))
        .map(|(name, _)| name.trim().to_string())
}

/// One tile: where it comes from in the input and goes in the output.
#[derive(Debug, Clone, PartialEq)]
struct Tile {
    /// Input crop.
    ix: u32,
    iy: u32,
    iw: u32,
    ih: u32,
    /// Where its enlargement goes, and how big it is.
    ox: u32,
    oy: u32,
    ow: u32,
    oh: u32,
}

/// The length of the pieces a side of `size` is cut into: as few pieces as
/// fit within `side`, shared out evenly, so a picture just over the limit
/// is not done as two nearly whole overlapping regions.
fn piece(size: u32, side: u32) -> u32 {
    if size <= side {
        return size;
    }
    let n = ((size - OVERLAP) as f64 / (side - OVERLAP) as f64).ceil() as u32;
    let even = (size + (n - 1) * OVERLAP).div_ceil(n);
    (even.div_ceil(16) * 16).min(side)
}

/// Start positions along one side of `size` for pieces of `piece` that
/// overlap by at least `OVERLAP`.
fn starts(size: u32, piece: u32) -> Vec<u32> {
    if size <= piece {
        return vec![0];
    }
    let n = ((size - OVERLAP) as f64 / (piece - OVERLAP) as f64).ceil() as u32;
    let step = (size - piece) as f64 / (n - 1) as f64;
    (0..n).map(|i| (i as f64 * step).round() as u32).collect()
}

/// The tiles for an output of `nw` x `nh`, in output pixels only; see
/// `tiles` for the input side. Tiles of at most `side` x `side`.
fn plan(nw: u32, nh: u32, side: u32) -> Vec<(u32, u32, u32, u32)> {
    // What fills the card is the area, not the length of a side: a picture
    // that fits goes in whole, rather than as two overlapping halves (which
    // took a 1600 x 1128 result from 18 to 25 s).
    if nw as u64 * nh as u64 <= side as u64 * side as u64 && nw.max(nh) <= side * 4 / 3 {
        return vec![(0, 0, nw, nh)];
    }
    let tw = piece(nw, side);
    let th = piece(nh, side);
    let mut out = Vec::new();
    for y in starts(nh, th) {
        for x in starts(nw, tw) {
            out.push((x, y, tw, th));
        }
    }
    out
}

/// Tiles for enlarging `w` x `h` to `nw` x `nh`. Each input crop is whole
/// pixels; its output lands where those pixels land in the enlargement.
fn tiles(w: u32, h: u32, nw: u32, nh: u32, side: u32) -> Vec<Tile> {
    let (sx, sy) = (nw as f64 / w as f64, nh as f64 / h as f64);
    plan(nw, nh, side)
        .into_iter()
        .map(|(x, y, tw, th)| {
            let ix = ((x as f64 / sx).floor() as u32).min(w - 1);
            let iy = ((y as f64 / sy).floor() as u32).min(h - 1);
            let ix1 = (((x + tw) as f64 / sx).ceil() as u32).clamp(ix + 1, w);
            let iy1 = (((y + th) as f64 / sy).ceil() as u32).clamp(iy + 1, h);
            let ox = ((ix as f64 * sx).round() as u32).min(nw - 1);
            let oy = ((iy as f64 * sy).round() as u32).min(nh - 1);
            let ow = ((ix1 as f64 * sx).round() as u32).min(nw) - ox;
            let oh = ((iy1 as f64 * sy).round() as u32).min(nh) - oy;
            Tile { ix, iy, iw: ix1 - ix, ih: iy1 - iy, ox, oy, ow, oh }
        })
        .collect()
}

fn crop_rgb(px: &Pixels, t: &Tile) -> image::RgbImage {
    let ch = if px.alpha { 4 } else { 3 };
    let mut img = image::RgbImage::new(t.iw, t.ih);
    for y in 0..t.ih {
        for x in 0..t.iw {
            let i = (((t.iy + y) * px.w + t.ix + x) as usize) * ch;
            img.put_pixel(x, y, image::Rgb([px.data[i], px.data[i + 1], px.data[i + 2]]));
        }
    }
    img
}

/// A private folder for one job's files, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch> {
        use std::sync::atomic::AtomicU64;
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rcc-seedvr2-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).with_context(|| format!("Could not create {}", dir.display()))?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A DGL string: JSON escaping, forward slashes.
fn dgl_str(p: &Path) -> String {
    serde_json::to_string(&p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

fn script(dit: &Path, vae: &Path, jobs: &[(PathBuf, PathBuf, u32, u32)]) -> String {
    let list: Vec<String> = jobs
        .iter()
        .map(|(i, o, w, h)| format!("{{ input = {}, output = {}, w = {w}, h = {h} }}", dgl_str(i), dgl_str(o)))
        .collect();
    format!(
        "# version: 0.0.0\nvar {{\n    dit_path = {}\n    vae_path = {}\n    seed = 42\n    vae_tiled = true\n    vae_tile = {VAE_TILE}\n    vae_overlap = 0.25\n    jobs = [{}]\n}}\n\n{}",
        dgl_str(dit),
        dgl_str(vae),
        list.join(", "),
        SCRIPT
    )
}

/// The last lines `sd-cli` wrote, for an error message.
fn tail(log: &str) -> String {
    let lines: Vec<&str> = log
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('|') && !l.contains("it/s"))
        .collect();
    lines[lines.len().saturating_sub(4)..].join(" / ")
}

/// The card ran out of video memory (as opposed to any other failure).
#[derive(Debug)]
struct OutOfMemory(String);

impl std::fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SeedVR2 ran out of graphics card memory ({})", self.0)
    }
}

impl std::error::Error for OutOfMemory {}

fn out_of_memory(log: &str) -> bool {
    ["ErrorOutOfDeviceMemory", "ErrorOutOfHostMemory", "failed to allocate", "out of memory"].iter().any(|k| log.contains(k))
}

/// Enlarge the RGB of `px` to `nw` x `nh`. Transparency is enlarged
/// smoothly on its own, as the other upscalers do. A card short of memory
/// is tried again with smaller tiles.
pub fn upscale(px: &Pixels, nw: u32, nh: u32, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Pixels> {
    let mut result = Err(anyhow!("SeedVR2 did not run"));
    for (i, side) in TILE_SIDES.iter().enumerate() {
        result = attempt(px, nw, nh, *side, i + 1 == TILE_SIDES.len(), cancel, progress);
        match &result {
            Err(e) if e.downcast_ref::<OutOfMemory>().is_some() && !cancel.load(Ordering::Relaxed) => {
                eprintln!("{e}; trying smaller tiles");
            }
            _ => break,
        }
    }
    result
}

fn attempt(px: &Pixels, nw: u32, nh: u32, side: u32, last_try: bool, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Pixels> {
    let exe = sd_cli()?;
    // RCC_SEEDVR2_DIT: another SeedVR2 GGUF, for comparing quantisations.
    let dit = match std::env::var_os("RCC_SEEDVR2_DIT") {
        Some(p) => PathBuf::from(p),
        None => models::require(DIT)?,
    };
    let vae = models::require(VAE)?;
    let device = device().ok_or_else(|| anyhow!("No graphics card that can run SeedVR2 was found"))?;
    let scratch = Scratch::new()?;
    let plan = tiles(px.w, px.h, nw, nh, side);
    let mut jobs = Vec::new();
    for (i, t) in plan.iter().enumerate() {
        let input = scratch.0.join(format!("in{i}.png"));
        let output = scratch.0.join(format!("out{i}.png"));
        crop_rgb(px, t).save(&input).with_context(|| format!("Could not write {}", input.display()))?;
        jobs.push((input, output, t.ow, t.oh));
    }
    // One run of sd-cli per region: in one long run its memory use creeps
    // up until every region spills out of video memory and takes ten times
    // as long. Starting it again costs about two seconds.
    let seconds: Vec<f64> = plan.iter().map(|t| tile_seconds(t.ow, t.oh)).collect();
    let total: f64 = seconds.iter().sum();
    let mut before = 0.0;
    for (i, job) in jobs.iter().enumerate() {
        let script_path = scratch.0.join(format!("tile{i}.dgl"));
        std::fs::write(&script_path, script(&dit, &vae, std::slice::from_ref(job)))?;
        let expected = seconds[i];
        run_tile(&exe, &device, &script_path, &scratch.0, expected, last_try, cancel, &|f| {
            progress(((before + f * expected) / total) as f32 * 0.95)
        })?;
        if !job.1.is_file() {
            bail!("SeedVR2 finished without saving its picture");
        }
        before += expected;
    }

    let mut out = Pixels { w: nw, h: nh, alpha: false, data: vec![0; nw as usize * nh as usize * 3] };
    if plan.len() == 1 {
        let img = image::open(&jobs[0].1)?.to_rgb8();
        if img.dimensions() != (nw, nh) {
            bail!("SeedVR2 made a picture of the wrong size");
        }
        out.data = img.into_raw();
    } else {
        blend(&mut out, &plan, &jobs)?;
    }
    progress(0.97);
    if !px.alpha {
        return Ok(out);
    }
    let alpha = Pixels { w: px.w, h: px.h, alpha: false, data: px.data.chunks_exact(4).flat_map(|p| [p[3]; 3]).collect() };
    let alpha = alpha.resize_exact(nw, nh)?;
    let mut data = Vec::with_capacity(out.data.len() / 3 * 4);
    for (c, a) in out.data.chunks_exact(3).zip(alpha.data.chunks_exact(3)) {
        data.extend_from_slice(&[c[0], c[1], c[2], a[0]]);
    }
    Ok(Pixels { w: nw, h: nh, alpha: true, data })
}

/// Seconds one tile of `w` x `h` takes, start-up included.
fn tile_seconds(w: u32, h: u32) -> f64 {
    LOAD_SECONDS + w as f64 * h as f64 / 1e6 * SECONDS_PER_MP
}

/// Run `sd-cli` on one tile's script. Gives up early, as `OutOfMemory`,
/// when the card runs out of memory: sd-cli would carry on in a fallback
/// that takes minutes, and a smaller tile is quicker. Unless this is the
/// last try, a tile that takes many times longer than it should is treated
/// the same way: it has spilled out of video memory.
#[allow(clippy::too_many_arguments)]
fn run_tile(
    exe: &Path,
    device: &str,
    script_path: &Path,
    dir: &Path,
    expected: f64,
    last_try: bool,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<()> {
    let mut cmd = crate::util::quiet_command(exe);
    // In script mode the engine picks a card itself and ignores --backend
    // (seen 2026-12-08), so it is shown only the one chosen here: on a PC
    // that lists its built-in graphics first it could otherwise use those.
    if let Some(n) = device.strip_prefix("Vulkan").filter(|n| n.parse::<u32>().is_ok()) {
        cmd.env("GGML_VK_VISIBLE_DEVICES", n);
    }
    let mut child = cmd
        .args(["-M", "dgl", "--script"])
        .arg(script_path)
        .args(["--backend", device])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("Could not start the SeedVR2 engine")?;
    // Keep what it says, to notice running out of memory and for an error
    // message; reading also stops it blocking on a full pipe.
    let log = Arc::new(Mutex::new(String::new()));
    let reader = {
        let log = log.clone();
        let mut err = child.stderr.take().expect("piped");
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut l = log.lock().unwrap();
                l.push_str(&String::from_utf8_lossy(&buf[..n]));
                if l.len() > 64 * 1024 {
                    let cut = l.len() - 32 * 1024;
                    let cut = (cut..l.len()).find(|i| l.is_char_boundary(*i)).unwrap_or(l.len());
                    l.drain(..cut);
                }
            }
        })
    };
    let stop = |child: &mut std::process::Child| {
        let _ = child.kill();
        let _ = child.wait();
    };
    let start = Instant::now();
    let too_slow = (expected * 8.0).max(90.0);
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            bail!("Cancelled");
        }
        if let Some(s) = child.try_wait()? {
            break s;
        }
        let elapsed = start.elapsed().as_secs_f64();
        if out_of_memory(&log.lock().unwrap()) {
            stop(&mut child);
            let _ = reader.join();
            return Err(OutOfMemory(tail(&log.lock().unwrap())).into());
        }
        if !last_try && elapsed > too_slow {
            stop(&mut child);
            let _ = reader.join();
            return Err(OutOfMemory(format!("a tile took over {too_slow:.0} s")).into());
        }
        progress((elapsed / expected).min(0.97));
        std::thread::sleep(Duration::from_millis(200));
    };
    let _ = reader.join();
    let log = log.lock().unwrap().clone();
    if !status.success() {
        if out_of_memory(&log) {
            return Err(OutOfMemory(tail(&log)).into());
        }
        bail!("SeedVR2 could not finish ({})", tail(&log));
    }
    progress(1.0);
    Ok(())
}

/// Put the tiles together, fading each into its neighbours across the
/// overlap so no seam shows.
fn blend(out: &mut Pixels, plan: &[Tile], jobs: &[(PathBuf, PathBuf, u32, u32)]) -> Result<()> {
    let (nw, nh) = (out.w as usize, out.h as usize);
    let mut acc = vec![0f32; nw * nh * 3];
    let mut wsum = vec![0f32; nw * nh];
    // Weight rises from the tile's edge over the overlap, except at the
    // picture's own edges, which nothing else covers.
    let ramp = |pos: u32, len: u32, at_start: bool, at_end: bool| -> f32 {
        let r = OVERLAP as f32;
        let a = if at_start { 1.0 } else { ((pos as f32 + 0.5) / r).min(1.0) };
        let b = if at_end { 1.0 } else { ((len - pos) as f32 - 0.5).max(0.0) / r };
        a.min(b.min(1.0)).max(1e-3)
    };
    for (t, job) in plan.iter().zip(jobs) {
        let img = image::open(&job.1)?.to_rgb8();
        if img.dimensions() != (t.ow, t.oh) {
            bail!("SeedVR2 made a tile of the wrong size");
        }
        let left = t.ox == 0;
        let top = t.oy == 0;
        let right = t.ox + t.ow >= out.w;
        let bottom = t.oy + t.oh >= out.h;
        for y in 0..t.oh {
            let wy = ramp(y, t.oh, top, bottom);
            let row = (t.oy + y) as usize * nw;
            for x in 0..t.ow {
                let w = wy * ramp(x, t.ow, left, right);
                let o = row + (t.ox + x) as usize;
                let p = img.get_pixel(x, y).0;
                acc[o * 3] += p[0] as f32 * w;
                acc[o * 3 + 1] += p[1] as f32 * w;
                acc[o * 3 + 2] += p[2] as f32 * w;
                wsum[o] += w;
            }
        }
    }
    for (i, w) in wsum.iter().enumerate() {
        let w = w.max(1e-6);
        for c in 0..3 {
            out.data[i * 3 + c] = (acc[i * 3 + c] / w).round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_graphics_card_not_the_processor_graphics() {
        let l = "Vulkan0\tIntel(R) UHD Graphics\nVulkan1\tNVIDIA GeForce RTX 3060 Laptop GPU\nCPU\tIntel Core\n";
        assert_eq!(pick_device(l), Some("Vulkan1".into()));
        assert_eq!(pick_device("Vulkan0\tAMD Radeon RX 7600\n"), Some("Vulkan0".into()));
        assert_eq!(pick_device("Vulkan0\tAMD Radeon(TM) Graphics\nCPU\tAMD Ryzen\n"), None);
        assert_eq!(pick_device("Vulkan0\tIntel(R) Iris(R) Xe Graphics\n"), None);
        assert_eq!(pick_device("CPU\tsomething\n"), None);
        assert!(virtual_adapter("Microsoft Basic Display Adapter"));
        assert!(!virtual_adapter("NVIDIA GeForce RTX 3060 Laptop GPU"));
    }

    #[test]
    #[cfg(windows)]
    fn lists_display_adapters() {
        // Every Windows PC has at least one, even if only the basic adapter.
        assert!(!display_adapters().is_empty());
    }

    #[test]
    fn tiles_cover_the_picture_and_overlap() {
        for (w, h, nw, nh) in [(300, 200, 1200, 800), (1000, 750, 4000, 3000), (1001, 333, 4004, 1332), (640, 480, 2000, 1500)] {
            let plan = tiles(w, h, nw, nh, 640);
            let mut seen = vec![false; (nw * nh) as usize];
            for t in &plan {
                assert!(t.ix + t.iw <= w && t.iy + t.ih <= h, "{t:?}");
                assert!(t.ox + t.ow <= nw && t.oy + t.oh <= nh, "{t:?}");
                // The tile's output matches the scale of its input crop.
                assert!((t.ow as f64 / t.iw as f64 - nw as f64 / w as f64).abs() < 0.05, "{t:?}");
                for y in t.oy..t.oy + t.oh {
                    for x in t.ox..t.ox + t.ow {
                        seen[(y * nw + x) as usize] = true;
                    }
                }
            }
            assert!(seen.iter().all(|s| *s), "{w}x{h} -> {nw}x{nh}");
        }
        assert_eq!(tiles(150, 150, 600, 600, 640).len(), 1);
        // Wider than a tile but no bigger in area: one region, not two.
        assert_eq!(plan(1600, 1128, 1536).len(), 1);
        assert_eq!(plan(2100, 900, 1536).len(), 2);
        assert_eq!(tiles(256, 256, 1024, 1024, 640).len(), 4);
        // Shared out evenly rather than two whole regions overlapping.
        let p = plan(2560, 1664, 1536);
        assert_eq!(p.len(), 4);
        assert!(p.iter().all(|t| t.2 <= 1360 && t.3 <= 912), "{p:?}");
    }

    #[test]
    fn the_script_names_every_job() {
        let jobs = vec![(PathBuf::from(r"C:\a b\in0.png"), PathBuf::from(r"C:\a b\out0.png"), 64, 48)];
        let s = script(Path::new(r"C:\m\dit.gguf"), Path::new(r"C:\m\vae.safetensors"), &jobs);
        assert!(s.contains(r#"input = "C:/a b/in0.png", output = "C:/a b/out0.png", w = 64, h = 48"#));
        assert!(s.contains(r#"dit_path = "C:/m/dit.gguf""#));
        assert!(s.contains("fn main()"));
        assert!(s.starts_with("# version: 0.0.0\nvar {"));
    }

    #[test]
    fn estimates_grow_with_size() {
        assert!(estimate_seconds(1024, 1024) < estimate_seconds(4000, 3000));
        assert!(estimate_seconds(4000, 3000) > 60.0);
    }
}
