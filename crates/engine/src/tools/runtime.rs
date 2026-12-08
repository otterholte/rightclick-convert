//! Running a model: loads ONNX Runtime from the app folder, picks the
//! graphics card when there is a usable one and the processor otherwise, and
//! falls back to the processor if the graphics card gives up half-way.
//!
//!   Windows  DirectML: any DirectX 12 graphics card (Intel, AMD, Nvidia)
//!   Mac      Core ML: Apple silicon's GPU and Neural Engine
//!   else     the processor

use super::models;
use anyhow::{anyhow, Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;

/// What the user asked for.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// Graphics card when it works, otherwise the processor.
    #[default]
    Auto,
    Gpu,
    Cpu,
}

impl Backend {
    pub fn parse(s: &str) -> Option<Backend> {
        Some(match s.to_ascii_lowercase().as_str() {
            "auto" => Backend::Auto,
            "gpu" => Backend::Gpu,
            "cpu" => Backend::Cpu,
            _ => return None,
        })
    }
}

/// What a model actually runs on.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    Gpu,
    Cpu,
}

#[cfg(windows)]
const LIB: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
const LIB: &str = "libonnxruntime.dylib";
#[cfg(all(not(windows), not(target_os = "macos")))]
const LIB: &str = "libonnxruntime.so";

/// ONNX Runtime ships next to the program (like FFmpeg and PDFium).
pub fn library_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RCC_ORT") {
        return Some(PathBuf::from(p));
    }
    let dir = crate::util::tools_dir();
    [dir.join(LIB), dir.join("onnxruntime").join(LIB)].into_iter().find(|p| p.exists())
}

fn environment() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<std::result::Result<ort::environment::Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        let lib = library_path().ok_or_else(|| "The AI engine (ONNX Runtime) is missing from the RightClick Convert folder".to_string())?;
        // A library that cannot be loaded (wrong system version, damaged
        // file) must be a message, never a crash.
        let loaded = std::panic::catch_unwind(|| ort::init_from(&lib).map_err(|e| e.to_string()).and_then(|b| b.with_name("rightclick-convert").build().map_err(|e| e.to_string())));
        match loaded {
            Ok(Ok(env)) => Ok(env),
            Ok(Err(e)) => Err(format!("The AI engine could not start on this computer ({e})")),
            Err(_) => Err("The AI engine could not start on this computer".to_string()),
        }
    })
    .as_ref()
    .map_err(|e| anyhow!("{e}"))
}

/// Can AI tools run at all here? The message says why not.
pub fn check() -> Result<()> {
    environment().map(|_| ())
}

/// Is there a graphics backend worth trying on this system?
pub fn gpu_backend() -> Option<&'static str> {
    if std::env::var_os("RCC_NO_GPU").is_some() {
        return None;
    }
    if cfg!(windows) {
        Some("DirectML")
    } else if cfg!(target_os = "macos") {
        Some("Core ML")
    } else {
        None
    }
}

/// Is this model faster on the graphics backend than on the processor?
/// Core ML cannot run SCUNet's attention layers itself and keeps handing them
/// back to the processor, which measured four times slower than not using
/// it at all (docs/BENCHMARKS.md).
fn gpu_suits(model_id: &str) -> bool {
    !(cfg!(target_os = "macos") && model_id == "scunet")
}

/// Try the graphics backend for real, by loading the small face detector
/// on it. `None` when there is no backend to try or no model to try it
/// with; otherwise whether it worked, and why not.
pub fn probe_gpu() -> Option<std::result::Result<(), String>> {
    gpu_backend()?;
    let path = models::model("yunet").ok().and_then(models::installed_path)?;
    Some(match std::panic::catch_unwind(|| build(&path, Device::Gpu, None)) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(format!("{e:#}")),
        Err(_) => Err("The graphics driver crashed while starting".into()),
    })
}

/// Memory installed in this computer, in megabytes.
pub fn system_memory_mb() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut s: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        s.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut s) } != 0 {
            return s.ullTotalPhys / 1_048_576;
        }
        8192
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.memsize"]).output();
        out.ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok())
            .map(|b| b / 1_048_576)
            .unwrap_or(8192)
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find(|l| l.starts_with("MemTotal:"))
                    .and_then(|l| l.split_whitespace().nth(1).and_then(|kb| kb.parse::<u64>().ok()))
            })
            .map(|kb| kb / 1024)
            .unwrap_or(8192)
    }
}

/// How much memory one job may use when the user has not set a limit: a
/// third of what is installed, between 1 and 6 GB. On an 8 GB computer that
/// leaves plenty for everything else that is open.
pub fn default_memory_mb() -> u64 {
    (system_memory_mb() / 3).clamp(1024, 6144)
}

/// A loaded model.
pub struct Net {
    session: Session,
    pub device: Device,
    model_id: String,
    path: PathBuf,
    /// Fixed height and width, when the model was loaded for one size.
    fixed: Option<(usize, usize)>,
    input: String,
}

fn build(path: &PathBuf, device: Device, fixed: Option<(usize, usize)>) -> Result<Session> {
    use ort::session::builder::GraphOptimizationLevel;
    let env = environment()?;
    let e = |err: ort::Error<ort::session::builder::SessionBuilder>| anyhow!("{err}");
    let mut b = Session::builder(env)?.with_optimization_level(GraphOptimizationLevel::All).map_err(e)?;
    // Telling the engine the exact picture size up front lets graphics
    // backends plan memory once instead of on every tile.
    if let Some((h, w)) = fixed {
        b = b.with_dimension_override("batch", 1).map_err(e)?;
        b = b.with_dimension_override("height", h as i64).map_err(e)?;
        b = b.with_dimension_override("width", w as i64).map_err(e)?;
    }
    match device {
        Device::Cpu => {}
        Device::Gpu => {
            if cfg!(windows) {
                // DirectML's own requirements.
                b = b.with_memory_pattern(false).map_err(e)?.with_parallel_execution(false).map_err(e)?;
                // On a laptop with two graphics cards, the stronger one.
                let dml = ort::ep::DirectML::default()
                    .with_performance_preference(ort::ep::directml::PerformancePreference::HighPerformance)
                    .build()
                    .error_on_failure();
                b = b.with_execution_providers([dml]).map_err(e)?;
            } else if cfg!(target_os = "macos") {
                use ort::ep::coreml::{ComputeUnits, ModelFormat};
                // Compiled models are kept, so only the first use is slow.
                let cache = coreml_cache(path, fixed);
                let coreml = ort::ep::CoreML::default()
                    .with_model_format(ModelFormat::MLProgram)
                    .with_compute_units(ComputeUnits::All)
                    .with_model_cache_dir(cache.to_string_lossy())
                    .build()
                    .error_on_failure();
                b = b.with_execution_providers([coreml]).map_err(e)?;
            } else {
                return Err(anyhow!("No graphics backend on this system"));
            }
        }
    }
    b.commit_from_file(path).map_err(|err| anyhow!("{err}"))
}

/// Where Core ML keeps its compiled copy of a model. Core ML compiles for
/// one input size and the cache does not tell sizes apart (a copy made for
/// 160 pixel tiles refuses 288 pixel ones), so each size gets a folder of
/// its own. Only the few most recently used sizes of a model are kept.
fn coreml_cache(model: &std::path::Path, fixed: Option<(usize, usize)>) -> PathBuf {
    const KEEP: usize = 3;
    let root = models::models_dir().join("coreml-cache");
    let stem = model.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "model".into());
    let size = match fixed {
        Some((h, w)) => format!("{h}x{w}"),
        None => "any".into(),
    };
    let dir = root.join(format!("{stem}@{size}"));
    let _ = std::fs::create_dir_all(&dir);
    // A marker rewritten on every use says how recently this size was wanted.
    let _ = std::fs::write(dir.join("used"), b"");
    let used = |d: &std::path::Path| std::fs::metadata(d.join("used")).and_then(|m| m.modified()).ok();
    let mut same: Vec<PathBuf> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p != &dir && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{stem}@"))))
        .collect();
    same.sort_by_key(|p| std::cmp::Reverse(used(p)));
    for old in same.into_iter().skip(KEEP - 1) {
        let _ = std::fs::remove_dir_all(old);
    }
    dir
}

/// A model run through Core ML is compiled once per input size, which takes
/// seconds and disk space. So on a Mac's graphics backend, tiles come in a
/// few standard sizes instead of one made to measure for each picture.
pub fn standard_tile(model_id: &str, backend: Backend, wanted: usize, limit: usize) -> usize {
    let coreml = cfg!(target_os = "macos") && backend != Backend::Cpu && gpu_backend().is_some() && (backend == Backend::Gpu || gpu_suits(model_id));
    if !coreml {
        return wanted;
    }
    [64usize, 96, 128, 192, 256, 384, 512, 768, 1024].into_iter().find(|s| *s >= wanted).unwrap_or(limit).min(limit.max(wanted))
}

/// With RCC_TRACE set, say on the error stream why a model left the
/// graphics backend (scripts/bench.py prints these under its table).
fn trace(model_id: &str, what: String) {
    if std::env::var_os("RCC_TRACE").is_some() {
        eprintln!("[trace] {model_id}: {}", what.replace('\n', " "));
    }
}

impl Net {
    /// Load an installed model. `fixed` is the one input size it will be
    /// run at, when that is known.
    pub fn load(model_id: &str, backend: Backend, fixed: Option<(usize, usize)>) -> Result<Net> {
        let path = models::require(model_id)?;
        let name = &models::model(model_id)?.name;
        // Automatic uses the graphics backend only where it was measured to
        // help; choosing "Graphics card" in Settings always tries it.
        let want_gpu = backend != Backend::Cpu && gpu_backend().is_some() && (backend == Backend::Gpu || gpu_suits(model_id));
        let (session, device) = if want_gpu {
            // A graphics driver that fails here must not take the job down.
            match std::panic::catch_unwind(|| build(&path, Device::Gpu, fixed)) {
                Ok(Ok(s)) => (s, Device::Gpu),
                failed => {
                    trace(model_id, match &failed {
                        Ok(Err(e)) => format!("could not be prepared for the graphics backend: {e:#}"),
                        _ => "the graphics backend crashed while preparing it".into(),
                    });
                    (build(&path, Device::Cpu, fixed).with_context(|| format!("The {name} model could not be loaded"))?, Device::Cpu)
                }
            }
        } else {
            (build(&path, Device::Cpu, fixed).with_context(|| format!("The {name} model could not be loaded"))?, Device::Cpu)
        };
        let input = session.inputs().first().map(|i| i.name().to_string()).unwrap_or_else(|| "input".into());
        Ok(Net { session, device, model_id: model_id.to_string(), path, fixed, input })
    }

    /// Reload on the processor after the graphics card failed.
    pub fn fall_back_to_cpu(&mut self) -> Result<()> {
        self.session = build(&self.path, Device::Cpu, self.fixed)?;
        self.device = Device::Cpu;
        Ok(())
    }

    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Run on one NCHW float tensor; returns every output as (shape, data).
    pub fn run_all(&mut self, shape: [usize; 4], data: Vec<f32>) -> Result<Vec<(Vec<usize>, Vec<f32>)>> {
        let dims: Vec<i64> = shape.iter().map(|d| *d as i64).collect();
        let tensor = Tensor::from_array((dims, data))?;
        let outputs = self.session.run(ort::inputs![self.input.as_str() => tensor])?;
        let mut out = Vec::new();
        for (_, value) in outputs.iter() {
            let (shape, data) = value.try_extract_tensor::<f32>()?;
            out.push((shape.iter().map(|d| *d as usize).collect(), data.to_vec()));
        }
        Ok(out)
    }

    /// Run and return the first output.
    pub fn run(&mut self, shape: [usize; 4], data: Vec<f32>) -> Result<(Vec<usize>, Vec<f32>)> {
        self.run_all(shape, data)?.into_iter().next().ok_or_else(|| anyhow!("The model returned nothing"))
    }

    /// Like `run`, but a failure on the graphics card (out of memory, a
    /// driver reset) is retried once on the processor. `fell_back` is set
    /// when that happened.
    pub fn run_safe(&mut self, shape: [usize; 4], data: &[f32], fell_back: &mut bool) -> Result<(Vec<usize>, Vec<f32>)> {
        let first = self.run(shape, data.to_vec());
        let bad = |r: &(Vec<usize>, Vec<f32>)| r.1.iter().take(4096).any(|v| !v.is_finite());
        match first {
            Ok(r) if !(self.device == Device::Gpu && bad(&r)) => Ok(r),
            other => {
                if self.device != Device::Gpu {
                    return other;
                }
                trace(&self.model_id, match &other {
                    Err(e) => format!("failed on the graphics backend: {e:#}"),
                    Ok(_) => "the graphics backend returned numbers that are not numbers".into(),
                });
                self.fall_back_to_cpu()?;
                *fell_back = true;
                self.run(shape, data.to_vec())
            }
        }
    }
}
