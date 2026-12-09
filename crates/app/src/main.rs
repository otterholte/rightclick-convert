#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod settings;

// The same three jobs, done the Windows way or the Mac way.
#[cfg(windows)]
mod gather;
#[cfg(windows)]
mod integration;
#[cfg(windows)]
mod setup;
#[cfg(target_os = "macos")]
#[path = "mac/gather.rs"]
mod gather;
#[cfg(target_os = "macos")]
#[path = "mac/integration.rs"]
mod integration;
#[cfg(target_os = "macos")]
#[path = "mac/setup.rs"]
mod setup;

use rcc_engine::catalog::{self, compress_target, ext_of, kind_of, Kind};
use rcc_engine::run::{run, Event, Summary};
use rcc_engine::tools::{self, models, ToolOptions};
use rcc_engine::{Level, Naming, Options};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

// ---------------------------------------------------------------- arguments

enum Mode {
    /// The normal window, optionally with files already loaded.
    App { files: Vec<PathBuf> },
    /// A right-click action: convert straight away and show a small toast.
    Quick { action: String, files: Vec<PathBuf>, gathered: bool },
    /// "More options…" from the right-click menu. `target_size` opens it
    /// ready to fit the files under a size.
    /// `tool` opens it on an image tool that needs a size typed in.
    Open { files: Vec<PathBuf>, gathered: bool, target_size: bool, tool: Option<String> },
    InstallMenu,
    RemoveMenu,
    /// Run by the installer after copying files. `quiet` skips opening the app.
    Setup { quiet: bool, ai: bool },
    Uninstall,
}

/// A list of files handed over on disk (a right-click selection can be far
/// too long for a command line). It is not deleted here: when RightClick Convert is
/// already open, this copy only passes the list on, and the open window
/// still has to read it. `sweep_old_lists` tidies up later.
fn read_list(path: &str) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn parse_args(args: &[String]) -> Mode {
    let mut files = Vec::new();
    let mut quick: Option<String> = None;
    let mut open = false;
    let mut gathered = false;
    let mut target_size = false;
    let mut tool: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--install-menu" => return Mode::InstallMenu,
            "--remove-menu" => return Mode::RemoveMenu,
            "--setup" => return Mode::Setup { quiet: false, ai: false },
            "--setup-ai" => return Mode::Setup { quiet: false, ai: true },
            "--setup-quiet" => return Mode::Setup { quiet: true, ai: false },
            "--uninstall" => return Mode::Uninstall,
            "--target-size" => {
                target_size = true;
                open = true;
            }
            "--quick" => quick = it.next().cloned(),
            "--tool" => {
                tool = it.next().cloned().filter(|id| catalog::tool_action(id).is_some());
                open = true;
            }
            "--open" => open = true,
            "--list" => {
                if let Some(p) = it.next() {
                    files.extend(read_list(p));
                    gathered = true;
                }
            }
            other if other.starts_with("--") => {}
            other => files.push(PathBuf::from(other)),
        }
    }
    match quick {
        Some(action) if !files.is_empty() => Mode::Quick { action, files, gathered },
        _ if open => Mode::Open { files, gathered, target_size, tool },
        _ => Mode::App { files },
    }
}

/// Remove hand-over lists that have long since been read.
fn sweep_old_lists() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let ours = (name.starts_with("rcc-menu-") || name.starts_with("rcc-list-")) && name.ends_with(".txt");
        let old = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .map(|age| age.as_secs() > 600)
            .unwrap_or(false);
        if ours && old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Start another copy of RightClick Convert with a (possibly long) list of files.
fn spawn_self(flags: &[&str], files: &[PathBuf]) {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let list = std::env::temp_dir().join(format!("rcc-list-{}-{}-{n}.txt", std::process::id(), files.len()));
    let text: String = files.iter().map(|p| format!("{}\n", p.to_string_lossy())).collect();
    if std::fs::write(&list, text).is_err() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    // On a Mac, a copy started straight from the program file while this one
    // is still starting up never becomes a proper app (no window). Starting
    // it through macOS's own launcher as a new instance does.
    #[cfg(target_os = "macos")]
    if let Some(bundle) = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app")) {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .arg("--args")
            .args(flags)
            .arg("--list")
            .arg(&list)
            .spawn();
        return;
    }
    let _ = std::process::Command::new(exe).args(flags).arg("--list").arg(&list).spawn();
}

// -------------------------------------------------------------- main window

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileInfo {
    path: String,
    name: String,
    ext: String,
    kind: Kind,
    size: u64,
    compress_target: Option<&'static str>,
}

fn collect(path: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if out.len() >= 5000 {
        return;
    }
    if path.is_dir() {
        if depth > 6 {
            return;
        }
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        entries.sort();
        for e in entries {
            let hidden = e.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(false);
            if !hidden {
                collect(&e, depth + 1, out);
            }
        }
    } else if kind_of(path).is_some() {
        out.push(path.to_path_buf());
    }
}

#[tauri::command(async)]
fn inspect(paths: Vec<String>) -> Vec<FileInfo> {
    let mut files = Vec::new();
    for p in paths {
        collect(Path::new(&p), 0, &mut files);
    }
    files
        .into_iter()
        .filter_map(|p| {
            let kind = kind_of(&p)?;
            let ext = ext_of(&p);
            Some(FileInfo {
                name: p.file_name()?.to_string_lossy().to_string(),
                size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
                compress_target: compress_target(&ext),
                path: p.to_string_lossy().to_string(),
                ext,
                kind,
            })
        })
        .collect()
}

#[tauri::command]
fn catalog() -> serde_json::Value {
    let word = rcc_engine::office::installed(rcc_engine::office::App::Word);
    let mut map = serde_json::Map::new();
    for kind in [Kind::Image, Kind::Video, Kind::Audio, Kind::Pdf, Kind::Document, Kind::Spreadsheet, Kind::Presentation] {
        let mut targets = catalog::targets_for_kind(kind);
        if kind == Kind::Pdf && !word {
            targets.retain(|t| t.id != "docx");
        }
        let key = serde_json::to_value(kind).unwrap().as_str().unwrap().to_string();
        map.insert(key, serde_json::to_value(targets).unwrap());
    }
    serde_json::Value::Object(map)
}

#[derive(Default)]
struct AppState {
    cancel: Arc<AtomicBool>,
    initial: Mutex<Vec<PathBuf>>,
    target_size: AtomicBool,
    /// The image tool the window should open on.
    tool: Mutex<Option<String>>,
    /// Stops a model download started from the window.
    stop_download: Arc<AtomicBool>,
}

#[derive(Serialize, Clone)]
struct JobEvent<'a> {
    job: &'a str,
    event: Event,
}

#[tauri::command]
fn convert(app: AppHandle, state: tauri::State<AppState>, job: String, paths: Vec<String>, mut options: Options) {
    let s = settings::load();
    options.naming = s.naming;
    apply_ai_settings(&mut options, &s);
    let cancel = state.cancel.clone();
    cancel.store(false, Ordering::Relaxed);
    std::thread::spawn(move || {
        let inputs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        // Progress can arrive hundreds of times a second; the window only
        // needs a few updates per file.
        let last: Mutex<std::collections::HashMap<usize, (std::time::Instant, f32)>> = Mutex::new(Default::default());
        run(&inputs, &options, &cancel, &|event: Event| {
            if let Event::ItemProgress { index, fraction } = &event {
                let mut last = last.lock().unwrap();
                let now = std::time::Instant::now();
                if let Some((t, f)) = last.get(index) {
                    if now.duration_since(*t).as_millis() < 80 && fraction - f < 0.2 {
                        return;
                    }
                }
                last.insert(*index, (now, *fraction));
            }
            let _ = app.emit("job-event", JobEvent { job: &job, event });
        });
    });
}

#[tauri::command]
fn cancel(state: tauri::State<AppState>) {
    state.cancel.store(true, Ordering::Relaxed);
}

#[tauri::command]
fn initial_files(state: tauri::State<AppState>) -> serde_json::Value {
    let files: Vec<String> = std::mem::take(&mut *state.initial.lock().unwrap())
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    serde_json::json!({
        "paths": files,
        "targetSize": state.target_size.swap(false, Ordering::Relaxed),
        "tool": state.tool.lock().unwrap().take(),
    })
}

// -------------------------------------------------------------- image tools

/// Hardware choices live in Settings, not in each job.
fn apply_ai_settings(options: &mut Options, s: &settings::Settings) {
    if let Some(t) = options.tool.as_mut() {
        t.backend = s.ai_backend;
        t.memory_mb = s.ai_memory_mb;
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ModelNeed {
    id: String,
    name: String,
    bytes: u64,
}

fn needs(missing: &[&'static models::Model]) -> Vec<ModelNeed> {
    missing.iter().map(|m| ModelNeed { id: m.id.clone(), name: m.name.clone(), bytes: m.bytes }).collect()
}

/// The menu of image tools, for the window.
#[tauri::command]
fn tool_catalog() -> serde_json::Value {
    let actions: Vec<serde_json::Value> = catalog::tool_actions()
        .iter()
        .map(|t| serde_json::json!({ "id": t.id, "label": t.label, "flat": t.flat, "group": t.group, "opensApp": t.opens_app, "ai": t.needs_ai() }))
        .collect();
    let exts: Vec<&str> = catalog::all_exts().into_iter().map(|(e, _)| e).filter(|e| catalog::tools_ext(e)).collect();
    serde_json::json!({ "actions": actions, "exts": exts })
}

/// What a job needs before it can start: models still to download, or the
/// reason AI tools cannot run here at all.
#[tauri::command(async)]
fn tool_needs(paths: Vec<String>, options: Options) -> serde_json::Value {
    let Some(t) = options.tool.as_ref() else { return serde_json::json!({ "missing": [], "bytes": 0 }) };
    if !t.uses_ai() {
        return serde_json::json!({ "missing": [], "bytes": 0 });
    }
    let problem = tools::runtime::check().err().map(|e| e.to_string()).or_else(tools::addon::storage_problem);
    let inputs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let missing = models::missing(&t.models_for(&inputs));
    let bytes: u64 = missing.iter().map(|m| m.bytes).sum();
    serde_json::json!({ "problem": problem, "missing": needs(&missing), "bytes": bytes })
}

/// How long Upscale (Best or Balanced) will take on these files here.
#[tauri::command(async)]
fn upscale_estimate(paths: Vec<String>, options: Options) -> Option<rcc_engine::tools::upscale::Estimate> {
    let inputs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    rcc_engine::tools::upscale::seedvr_estimate(options.tool.as_ref()?, &inputs)
}

#[tauri::command(async)]
fn models_status() -> serde_json::Value {
    serde_json::json!({ "models": models::status(), "engine": tools::engine_info(), "addon": tools::addon::status() })
}

// ---------------------------------------------------------- the AI add-on

#[tauri::command(async)]
fn addon_status() -> tools::addon::Status {
    if tools::addon::heal() {
        integration::refresh_tools();
    }
    tools::addon::status()
}

/// Where the models would go if the user picked `chosen`, and the room there.
#[tauri::command(async)]
fn addon_where(chosen: Option<String>) -> serde_json::Value {
    let folder = match chosen {
        Some(c) => tools::addon::folder_in(Path::new(&c)),
        None => models::default_dir(),
    };
    serde_json::json!({ "folder": folder, "freeBytes": tools::addon::free_bytes(&folder) })
}

/// Add the AI tools: download everything into `folder` (the usual place
/// when `None`) and switch them on. Progress arrives as `models-event`.
#[tauri::command]
fn addon_add(app: AppHandle, state: tauri::State<AppState>, folder: Option<String>) {
    let stop = state.stop_download.clone();
    stop.store(false, Ordering::Relaxed);
    std::thread::spawn(move || {
        let last = Mutex::new(std::time::Instant::now());
        let result = tools::addon::add(folder.as_deref().map(Path::new), &stop, &|m, have, done, total| {
            let mut last = last.lock().unwrap();
            if last.elapsed().as_millis() < 100 && have < m.bytes {
                return;
            }
            *last = std::time::Instant::now();
            let _ = app.emit("models-event", serde_json::json!({ "type": "progress", "id": m.id, "name": m.name, "have": have, "bytes": m.bytes, "done": done, "total": total }));
        });
        if result.is_ok() {
            integration::refresh_tools();
        }
        let _ = app.emit(
            "models-event",
            match result {
                Ok(()) => serde_json::json!({ "type": "done" }),
                Err(e) if stop.load(Ordering::Relaxed) => serde_json::json!({ "type": "cancelled", "error": e.to_string() }),
                Err(e) => serde_json::json!({ "type": "failed", "error": format!("{e:#}") }),
            },
        );
    });
}

/// Move the models to another folder (`None`: back to the usual place).
#[tauri::command(async)]
fn addon_move(folder: Option<String>) -> Option<String> {
    tools::addon::set_folder(folder.as_deref().map(Path::new)).err().map(|e| format!("{e:#}"))
}

/// Take the AI tools off and delete their models.
#[tauri::command(async)]
fn addon_remove() -> Option<String> {
    let r = tools::addon::remove().err().map(|e| format!("{e:#}"));
    integration::refresh_tools();
    r
}

/// Download models; progress arrives as `models-event`.
#[tauri::command]
fn models_install(app: AppHandle, state: tauri::State<AppState>, ids: Vec<String>) {
    let stop = state.stop_download.clone();
    stop.store(false, Ordering::Relaxed);
    std::thread::spawn(move || {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let last = Mutex::new(std::time::Instant::now());
        let result = tools::install(&ids, &stop, &|m, have, done, total| {
            let mut last = last.lock().unwrap();
            if last.elapsed().as_millis() < 100 && have < m.bytes {
                return;
            }
            *last = std::time::Instant::now();
            let _ = app.emit("models-event", serde_json::json!({ "type": "progress", "id": m.id, "name": m.name, "have": have, "bytes": m.bytes, "done": done, "total": total }));
        });
        let _ = app.emit(
            "models-event",
            match result {
                Ok(()) => serde_json::json!({ "type": "done" }),
                Err(e) if stop.load(Ordering::Relaxed) => serde_json::json!({ "type": "cancelled", "error": e.to_string() }),
                Err(e) => serde_json::json!({ "type": "failed", "error": format!("{e:#}") }),
            },
        );
    });
}

#[tauri::command]
fn models_cancel(state: tauri::State<AppState>) {
    state.stop_download.store(true, Ordering::Relaxed);
}

#[tauri::command(async)]
fn models_remove(id: String) -> Option<String> {
    models::remove(&id).err().map(|e| format!("{e:#}"))
}

/// Install models from a folder (the offline package).
#[tauri::command(async)]
fn models_import(folder: String) -> serde_json::Value {
    match models::import_folder(Path::new(&folder)) {
        Ok(added) => serde_json::json!({ "added": added }),
        Err(e) => serde_json::json!({ "added": [], "error": format!("{e:#}") }),
    }
}

/// A before and after of one picture, made on a small piece of it so it
/// takes a moment instead of minutes.
#[tauri::command(async)]
fn tool_preview(path: String, mut options: Options) -> serde_json::Value {
    use base64::Engine;
    let fail = |e: String| serde_json::json!({ "error": e });
    let s = settings::load();
    apply_ai_settings(&mut options, &s);
    let Some(t) = options.tool.clone() else { return fail("No tool was chosen".into()) };
    let loaded = match rcc_engine::image_conv::load(Path::new(&path), None) {
        Ok(l) => l,
        Err(e) => return fail(format!("{e:#}")),
    };
    let px = loaded.px;
    let (full_w, full_h) = (px.w, px.h);
    // Tools that work on fine detail are shown on a piece at full size;
    // tools that look at the whole picture get the whole picture, smaller.
    let piece = match t.tool {
        tools::Tool::Upscale => Some(160u32),
        tools::Tool::Denoise | tools::Tool::Deblur => Some(384),
        _ => None,
    };
    let before = match piece {
        Some(side) => {
            let (w, h) = (px.w.min(side), px.h.min(side));
            let (x0, y0) = ((px.w - w) / 2, (px.h - h) / 2);
            let step = if px.alpha { 4 } else { 3 };
            let mut data = Vec::with_capacity((w * h) as usize * step);
            for y in y0..y0 + h {
                let row = ((y * px.w + x0) as usize) * step;
                data.extend_from_slice(&px.data[row..row + w as usize * step]);
            }
            rcc_engine::image_conv::Pixels { w, h, alpha: px.alpha, data }
        }
        None => match px.fit(900) {
            Ok(p) => p,
            Err(e) => return fail(format!("{e:#}")),
        },
    };
    let dir = std::env::temp_dir().join(format!("rcc-preview-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return fail("Could not make a temporary folder".into());
    }
    let source = dir.join("preview.png");
    let encoded = rcc_engine::image_conv::encode(&before, "png", Level::Off, None).and_then(|b| Ok(std::fs::write(&source, b)?));
    if let Err(e) = encoded {
        return fail(format!("{e:#}"));
    }
    options.out_dir = Some(dir.clone());
    if let Some(tool) = options.tool.as_mut() {
        // A custom size was chosen for the whole picture, not for this piece.
        if piece.is_some() && (tool.width.is_some() || tool.height.is_some()) {
            let (bw, bh) = (tool.width.unwrap_or(u32::MAX) as f64 / full_w as f64, tool.height.unwrap_or(u32::MAX) as f64 / full_h as f64);
            tool.scale = bw.min(bh).clamp(1.0, 8.0) as f32;
            tool.width = None;
            tool.height = None;
        }
        tool.format = Some("png".into());
    }
    let cancel = AtomicBool::new(false);
    let result = tools::run_one(&source, &options, &cancel, &|_| {});
    let url = |p: &Path| std::fs::read(p).ok().map(|b| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)));
    let out = match result {
        Ok(done) => serde_json::json!({
            "before": url(&source),
            "after": done.output.as_deref().and_then(url),
            "note": done.note,
            "piece": piece.is_some(),
        }),
        Err(e) => fail(format!("{e:#}")),
    };
    let _ = std::fs::remove_dir_all(&dir);
    out
}

#[cfg(target_os = "macos")]
#[tauri::command]
fn reveal(path: String) {
    let p = Path::new(&path);
    let mut cmd = std::process::Command::new("/usr/bin/open");
    if p.is_dir() {
        cmd.arg(p);
    } else if p.exists() {
        cmd.arg("-R").arg(p); // select it in Finder
    } else if let Some(parent) = p.parent() {
        cmd.arg(parent);
    }
    let _ = cmd.spawn();
}

#[cfg(windows)]
#[tauri::command]
fn reveal(path: String) {
    use std::os::windows::process::CommandExt;
    let p = Path::new(&path);
    let mut cmd = std::process::Command::new("explorer.exe");
    if p.is_dir() {
        cmd.arg(p);
    } else if p.exists() {
        cmd.raw_arg(format!("/select,\"{}\"", path));
    } else if let Some(parent) = p.parent() {
        cmd.arg(parent);
    }
    let _ = cmd.spawn();
}

#[tauri::command(async)]
fn thumb(path: String) -> Option<String> {
    use base64::Engine;
    let p = Path::new(&path);
    if kind_of(p) != Some(Kind::Image) || std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) > 80_000_000 {
        return None;
    }
    let loaded = rcc_engine::image_conv::load(p, Some(96)).ok()?;
    let small = loaded.px.fit(96).ok()?;
    let jpg = rcc_engine::image_conv::encode_jpg(&small, 78, None, false).ok()?;
    Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpg)))
}

#[cfg(windows)]
fn store_copy() -> bool {
    integration::store()
}
#[cfg(not(windows))]
fn store_copy() -> bool {
    false
}

#[tauri::command(async)]
fn get_settings() -> serde_json::Value {
    let s = settings::load();
    serde_json::json!({
        "quickCompress": s.quick_compress,
        "gpu": s.gpu,
        "gpuAvailable": rcc_engine::media::nvenc_available(),
        "platform": if cfg!(target_os = "macos") { "mac" } else { "windows" },
        "menu": integration::is_installed(),
        "naming": s.naming,
        "onboarded": s.onboarded,
        "desktopShortcut": setup::desktop_shortcut_exists(),
        "version": env!("CARGO_PKG_VERSION"),
        "store": store_copy(),
        "aiBackend": s.ai_backend,
        "aiMemoryMb": s.ai_memory_mb,
        "askDownload": s.ask_download,
    })
}

#[tauri::command]
fn set_settings(patch: serde_json::Value) {
    let mut s = settings::load();
    if let Some(v) = patch.get("quickCompress").and_then(|v| v.as_str()).and_then(Level::parse) {
        s.quick_compress = v;
    }
    if let Some(v) = patch.get("gpu").and_then(|v| v.as_bool()) {
        s.gpu = v;
    }
    if let Some(v) = patch.get("naming").and_then(|v| v.as_str()).and_then(Naming::parse) {
        s.naming = v;
    }
    if let Some(v) = patch.get("onboarded").and_then(|v| v.as_bool()) {
        s.onboarded = v;
    }
    if let Some(v) = patch.get("aiBackend").and_then(|v| v.as_str()).and_then(tools::runtime::Backend::parse) {
        s.ai_backend = v;
    }
    if let Some(v) = patch.get("aiMemoryMb") {
        s.ai_memory_mb = v.as_u64().filter(|mb| *mb >= 256);
    }
    if let Some(v) = patch.get("askDownload").and_then(|v| v.as_bool()) {
        s.ask_download = v;
    }
    settings::save(&s);
}

/// The answers from the welcome screen, applied in one go.
#[tauri::command(async)]
fn finish_onboarding(menu: bool, desktop: bool, naming: String) -> bool {
    let mut s = settings::load();
    s.naming = Naming::parse(&naming).unwrap_or_default();
    s.onboarded = true;
    s.menu = menu;
    settings::save(&s);
    setup::set_desktop_shortcut(desktop);
    let _ = if menu { integration::install() } else { integration::remove() };
    integration::is_installed()
}

#[tauri::command(async)]
fn set_desktop_shortcut(on: bool) -> bool {
    setup::set_desktop_shortcut(on);
    setup::desktop_shortcut_exists()
}

#[tauri::command]
fn set_menu(on: bool) -> bool {
    let mut s = settings::load();
    s.menu = on;
    settings::save(&s);
    let _ = if on { integration::install() } else { integration::remove() };
    integration::is_installed()
}

// -------------------------------------------------------------------- toast

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct QuickInfo {
    /// "convert", "compress", "combine" or "tool".
    verb: String,
    /// For a tool: what to say while it works and when it is done
    /// ("Upscaling", "Upscaled").
    doing: Option<String>,
    finished: Option<String>,
    /// Display name of the target format, when converting.
    target: Option<String>,
    total: usize,
    names: Vec<String>,
}

struct QuickState {
    info: QuickInfo,
    files: Vec<PathBuf>,
    events: Mutex<Vec<Event>>,
    summary: Mutex<Option<Summary>>,
    cancel: AtomicBool,
    app: Mutex<Option<AppHandle>>,
    /// The model download this job is waiting on, as last told to the toast.
    download: Mutex<Option<serde_json::Value>>,
    /// The answer to "download these models?".
    consent: (Mutex<Option<bool>>, std::sync::Condvar),
    /// A warning that this job will take a while ("This may take about 6 minutes").
    hint: Mutex<Option<String>>,
    /// A laptop running on its battery during a job that uses the graphics
    /// card hard (Upscale with SeedVR2): the toast asks to plug in.
    battery: AtomicBool,
}

/// Whether this computer is a laptop running on its battery. Graphics cards
/// slow down a lot on battery, so the heavy tools ask to plug in.
/// RCC_ON_BATTERY=1 or 0 pretends, for trying it out.
fn on_battery() -> bool {
    if let Some(v) = std::env::var_os("RCC_ON_BATTERY") {
        return v == "1";
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { GetSystemPowerStatus(&mut st) } == 0 {
            return false;
        }
        // ACLineStatus 0 is "unplugged"; BatteryFlag 128 is "no battery".
        return st.ACLineStatus == 0 && st.BatteryFlag != 128;
    }
    #[cfg(target_os = "macos")]
    {
        return std::process::Command::new("pmset")
            .args(["-g", "batt"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("'Battery Power'"))
            .unwrap_or(false);
    }
    #[allow(unreachable_code)]
    false
}

/// For the main window: is this laptop on battery right now?
#[tauri::command]
fn power_state() -> serde_json::Value {
    serde_json::json!({ "battery": on_battery() })
}

/// What to tell someone about to wait `seconds`: nothing for a short job.
fn wait_hint(seconds: f64) -> Option<String> {
    if seconds < 45.0 {
        return None;
    }
    let minutes = (seconds / 60.0).round().max(1.0) as u64;
    Some(if minutes <= 1 {
        "This takes about a minute on this computer".to_string()
    } else if minutes < 60 {
        format!("This takes about {minutes} minutes on this computer")
    } else {
        let half_hours = (minutes as f64 / 30.0).round() as u64;
        match half_hours {
            0..=2 => "Very large picture: this may take about an hour".to_string(),
            n if n % 2 == 0 => format!("Very large picture: this may take about {} hours", n / 2),
            n => format!("Very large picture: this may take about {}.5 hours", n / 2),
        }
    })
}

/// What the toast says for each tool.
fn tool_words(id: &str) -> (&'static str, &'static str) {
    match id {
        "resize-50" | "resize-1920" | "resize" => ("Resizing", "Resized"),
        "upscale-2x" => ("Upscaling 2\u{d7}", "Upscaled 2\u{d7}"),
        "upscale-art" => ("Upscaling artwork", "Artwork upscaled"),
        "upscale-4x" | "upscale-4x-hq" | "upscale" => ("Upscaling", "Upscaled"),
        "remove-bg" => ("Removing the background", "Background removed"),
        "restore" => ("Restoring", "Restored"),
        "restore-faces" => ("Enhancing faces", "Faces enhanced"),
        "restore-deblur" => ("Removing blur", "Blur removed"),
        "restore-denoise" => ("Removing noise", "Noise removed"),
        "restore-scratches" => ("Repairing scratches", "Scratches repaired"),
        "restore-colorize" => ("Colorizing", "Colorized"),
        "strip-metadata" => ("Removing metadata", "Metadata removed"),
        _ => ("Working", "Done"),
    }
}

fn quick_options(action: &str, files: &[PathBuf]) -> (Options, QuickInfo) {
    let s = settings::load();
    let mut opts = Options { gpu: s.gpu, naming: s.naming, ..Default::default() };
    let first_kind = files.first().and_then(|f| kind_of(f));
    let names = files
        .iter()
        .map(|f| f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
        .collect();
    let mut info = QuickInfo { verb: "convert".into(), doing: None, finished: None, target: None, total: files.len(), names };
    if let Some(mut tool) = catalog::tool_action(action).and_then(|a| ToolOptions::from_action(a.id)) {
        tool.backend = s.ai_backend;
        tool.memory_mb = s.ai_memory_mb;
        opts.tool = Some(tool);
        let (doing, finished) = tool_words(action);
        info.verb = "tool".into();
        info.doing = Some(doing.into());
        info.finished = Some(finished.into());
        return (opts, info);
    }
    match action {
        "compress" | "compress-light" | "compress-max" => {
            opts.compress = match action {
                "compress-light" => Level::Light,
                "compress-max" => Level::Max,
                _ => Level::Balanced,
            };
            info.verb = "compress".into();
        }
        "combine" => {
            opts.merge = true;
            opts.compress = s.quick_compress;
            opts.to = match first_kind {
                Some(Kind::Audio) => "mp3".into(),
                _ => "pdf".into(),
            };
            info.verb = "combine".into();
            // One file cannot be combined; make it a plain conversion instead.
            if files.len() < 2 {
                opts.merge = false;
                info.verb = "convert".into();
                info.target = Some(if opts.to == "mp3" { "MP3".into() } else { "PDF".into() });
            }
        }
        target => {
            opts.to = target.to_string();
            opts.compress = s.quick_compress;
            let label = first_kind
                .map(catalog::targets_for_kind)
                .unwrap_or_default()
                .into_iter()
                .chain(catalog::GIF_EXTRA_TARGETS.iter().cloned())
                .find(|t| t.id == target)
                .map(|t| t.label.to_string())
                .unwrap_or_else(|| target.to_uppercase());
            info.target = Some(label);
        }
    }
    (opts, info)
}

#[tauri::command]
fn quick_state(state: tauri::State<Arc<QuickState>>) -> serde_json::Value {
    serde_json::json!({
        "info": state.info,
        "events": *state.events.lock().unwrap(),
        "summary": *state.summary.lock().unwrap(),
        "download": *state.download.lock().unwrap(),
        "hint": *state.hint.lock().unwrap(),
        "battery": state.battery.load(Ordering::Relaxed),
    })
}

/// The answer to the toast's "download these models?".
#[tauri::command]
fn quick_download(state: tauri::State<Arc<QuickState>>, ok: bool) {
    *state.consent.0.lock().unwrap() = Some(ok);
    state.consent.1.notify_all();
}

/// Before a right-click tool starts: make sure its models are here, asking
/// first (with sizes) unless the user has said not to. `Err` is why the job
/// cannot run; `Ok(false)` means the user said no.
fn quick_models(st: &QuickState, opts: &Options, files: &[PathBuf]) -> Result<bool, String> {
    let Some(t) = opts.tool.as_ref().filter(|t| t.uses_ai()) else { return Ok(true) };
    tools::runtime::check().map_err(|e| e.to_string())?;
    if let Some(problem) = tools::addon::storage_problem() {
        return Err(problem);
    }
    let missing = models::missing(&t.models_for(files));
    if missing.is_empty() {
        return Ok(true);
    }
    let total: u64 = missing.iter().map(|m| m.bytes).sum();
    let tell = |value: serde_json::Value| {
        *st.download.lock().unwrap() = Some(value.clone());
        if let Some(app) = st.app.lock().unwrap().as_ref() {
            let _ = app.emit("quick-download", value);
        }
    };
    if settings::load().ask_download {
        tell(serde_json::json!({ "state": "ask", "models": needs(&missing), "total": total }));
        let mut answer = st.consent.0.lock().unwrap();
        while answer.is_none() && !st.cancel.load(Ordering::Relaxed) {
            answer = st.consent.1.wait_timeout(answer, std::time::Duration::from_millis(200)).unwrap().0;
        }
        if *answer != Some(true) {
            return Ok(false);
        }
    }
    let ids: Vec<&str> = missing.iter().map(|m| m.id.as_str()).collect();
    let last = Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(1));
    tell(serde_json::json!({ "state": "progress", "name": missing[0].name, "done": 0, "total": total }));
    let result = tools::install(&ids, &st.cancel, &|m, _have, done, total| {
        let mut last = last.lock().unwrap();
        if last.elapsed().as_millis() < 100 && done < total {
            return;
        }
        *last = std::time::Instant::now();
        tell(serde_json::json!({ "state": "progress", "name": m.name, "done": done, "total": total }));
    });
    match result {
        Ok(()) => {
            tell(serde_json::json!({ "state": "done" }));
            Ok(true)
        }
        Err(_) if st.cancel.load(Ordering::Relaxed) => Ok(false),
        Err(e) => Err(format!("{e:#}")),
    }
}

#[tauri::command]
fn quick_close(app: AppHandle, state: tauri::State<Arc<QuickState>>) {
    state.cancel.store(true, Ordering::Relaxed);
    app.exit(0);
}

#[tauri::command]
fn open_app(state: tauri::State<Arc<QuickState>>) {
    spawn_self(&["--open"], &state.files);
}

/// This right-click action is an AI tool, the AI tools have not been added,
/// and what it needs is not here either.
fn needs_addon(action: &str, files: &[PathBuf]) -> bool {
    if catalog::addon().on || !catalog::tool_action(action).is_some_and(|t| t.needs_ai()) {
        return false;
    }
    let (opts, _) = quick_options(action, files);
    opts.tool.as_ref().is_some_and(|t| !models::missing(&t.models_for(files)).is_empty())
}

fn run_quick(action: String, files: Vec<PathBuf>) {
    let (opts, info) = quick_options(&action, &files);
    let state = Arc::new(QuickState {
        info,
        files: files.clone(),
        events: Mutex::new(Vec::new()),
        summary: Mutex::new(None),
        cancel: AtomicBool::new(false),
        app: Mutex::new(None),
        download: Mutex::new(None),
        consent: (Mutex::new(None), std::sync::Condvar::new()),
        hint: Mutex::new(None),
        battery: AtomicBool::new(false),
    });

    // Start converting immediately; the toast catches up when it has drawn.
    let worker_state = state.clone();
    let worker = std::thread::spawn(move || {
        let st = worker_state.clone();
        let last_progress = Mutex::new(std::time::Instant::now());
        // A tool may first need its model, once.
        let stopped = match quick_models(&st, &opts, &files) {
            Ok(true) => None,
            Ok(false) => Some(Summary { cancelled: true, ..Default::default() }),
            Err(e) => Some(Summary { failed: files.len(), first_error: Some(e), ..Default::default() }),
        };
        // Upscale (SeedVR2) on a big picture can take minutes: say so first.
        if stopped.is_none() {
            let seconds = opts.tool.as_ref().and_then(|t| rcc_engine::tools::upscale::seedvr_seconds(t, &files));
            if let Some(h) = seconds.and_then(wait_hint) {
                *st.hint.lock().unwrap() = Some(h.clone());
                if let Some(app) = st.app.lock().unwrap().as_ref() {
                    let _ = app.emit("quick-hint", h);
                }
            }
            // It runs on the graphics card: on battery, ask to plug in, and
            // stop asking as soon as the charger goes in.
            if seconds.is_some() {
                let watch = st.clone();
                std::thread::spawn(move || {
                    while watch.summary.lock().unwrap().is_none() {
                        let now = on_battery();
                        if watch.battery.swap(now, Ordering::Relaxed) != now {
                            if let Some(app) = watch.app.lock().unwrap().as_ref() {
                                let _ = app.emit("quick-power", now);
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_secs(2));
                    }
                });
            }
        }
        if let Some(summary) = stopped {
            let event = Event::Finished(summary.clone());
            st.events.lock().unwrap().push(event.clone());
            if let Some(app) = st.app.lock().unwrap().as_ref() {
                let _ = app.emit("quick-event", event);
            }
            *worker_state.summary.lock().unwrap() = Some(summary);
            return;
        }
        let summary = run(&files, &opts, &st.cancel, &|event: Event| {
            if matches!(event, Event::ItemProgress { .. }) {
                let mut last = last_progress.lock().unwrap();
                if last.elapsed().as_millis() < 60 {
                    return;
                }
                *last = std::time::Instant::now();
            } else {
                st.events.lock().unwrap().push(event.clone());
            }
            if let Some(app) = st.app.lock().unwrap().as_ref() {
                let _ = app.emit("quick-event", event);
            }
        });
        *worker_state.summary.lock().unwrap() = Some(summary);
    });

    let setup_state = state.clone();
    let app = tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![quick_state, quick_close, quick_download, open_app, reveal])
        .setup(move |app| {
            // A Mac toast is not an app of its own: no Dock icon, no menu bar.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let (w, h) = (480.0, 128.0);
            let mut builder = WebviewWindowBuilder::new(app, "toast", WebviewUrl::App("toast.html".into()))
                .title("RightClick Convert")
                .inner_size(w, h)
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .resizable(false)
                .maximizable(false)
                .minimizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .focused(false)
                .visible(false);
            if let Ok(Some(m)) = app.primary_monitor() {
                let scale = m.scale_factor();
                let area = m.work_area();
                let x = (area.position.x as f64 + area.size.width as f64) / scale - w - 12.0;
                let y = (area.position.y as f64 + area.size.height as f64) / scale - h - 12.0;
                builder = builder.position(x, y);
            }
            let window = builder.build()?;
            // If the page never reports in, show the window anyway.
            let fallback = window.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                let _ = fallback.show();
            });
            *setup_state.app.lock().unwrap() = Some(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(_) => {
            // No window (WebView2 missing or busy): the files still get converted.
            let _ = worker.join();
            rcc_engine::office::finish_cleanup();
            return;
        }
    };
    app.run(|_, event| match event {
        tauri::RunEvent::Exit => rcc_engine::office::finish_cleanup(),
        // While this popup is up, macOS sends the next Finder menu click here
        // (it counts as the running app). Pass each one on to a fresh copy.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Opened { urls } => {
            for url in urls {
                if let Some((flags, files)) = finder_args(&url).map(split_args) {
                    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
                    spawn_self(&flags, &files);
                }
            }
        }
        _ => {}
    });
}

/// `["--quick", "jpg", "--", "/a", "/b"]` -> (`["--quick", "jpg"]`, `["/a", "/b"]`).
#[cfg(target_os = "macos")]
fn split_args(args: Vec<String>) -> (Vec<String>, Vec<PathBuf>) {
    let cut = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let files = args[cut..].iter().skip(1).map(PathBuf::from).collect();
    (args[..cut].to_vec(), files)
}

fn run_app(files: Vec<PathBuf>, target_size: bool, tool: Option<String>) {
    let state = AppState::default();
    *state.initial.lock().unwrap() = files;
    state.target_size.store(target_size, Ordering::Relaxed);
    *state.tool.lock().unwrap() = tool;
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch hands its files to the window that is already open.
            let (files, target_size, tool) = match parse_args(&argv[1..]) {
                Mode::App { files } => (files, false, None),
                Mode::Open { files, target_size, tool, .. } => (files, target_size, tool),
                _ => (vec![], false, None),
            };
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
            if !files.is_empty() {
                let list: Vec<String> = files.iter().map(|p| p.to_string_lossy().to_string()).collect();
                let _ = app.emit("files-added", serde_json::json!({ "paths": list, "targetSize": target_size, "tool": tool }));
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            inspect, catalog, convert, cancel, initial_files, reveal, thumb, get_settings, set_settings, set_menu,
            finish_onboarding, set_desktop_shortcut, tool_catalog, tool_needs, upscale_estimate, tool_preview, models_status, models_install,
            models_cancel, models_remove, models_import, addon_status, addon_where, addon_add, addon_move, addon_remove,
            power_state
        ])
        .setup(|app| {
            let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("RightClick Convert")
                .inner_size(1000.0, 700.0)
                .min_inner_size(760.0, 540.0)
                .shadow(true)
                .center()
                .visible(false);
            // Windows: the app draws its own title bar. Mac: the system's
            // red/yellow/green buttons sit over the app's own header.
            #[cfg(windows)]
            let builder = builder.decorations(false);
            #[cfg(target_os = "macos")]
            let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
            let window = builder.build()?;
            let fallback = window.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1200));
                let _ = fallback.show();
            });
            // Warm the graphics-card check so Settings opens instantly.
            std::thread::spawn(|| {
                rcc_engine::media::nvenc_available();
                sweep_old_lists();
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("RightClick Convert could not start");
    #[cfg(target_os = "macos")]
    let started = std::time::Instant::now();
    app.run(move |app, event| match event {
        tauri::RunEvent::ExitRequested { .. } => {
            app.state::<AppState>().cancel.store(true, Ordering::Relaxed);
        }
        tauri::RunEvent::Exit => rcc_engine::office::finish_cleanup(),
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Opened { urls } => {
            // A click in the Finder menu arrives as a rightclickconvert:// link.
            // If that link is what started the app, this copy only passes the
            // job on and quits; otherwise the open window stays as it is.
            let launched_by_link = started.elapsed() < std::time::Duration::from_millis(2500);
            let mut handled = false;
            for url in urls {
                let Some((flags, files)) = finder_args(&url).map(split_args) else { continue };
                handled = true;
                let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
                if flags.first() == Some(&"--open") && !launched_by_link {
                    // The window is already open: give it the files.
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.unminimize();
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                    let list: Vec<String> = files.iter().map(|p| p.to_string_lossy().to_string()).collect();
                    let target_size = flags.contains(&"--target-size");
                    let tool = flags.iter().position(|f| *f == "--tool").and_then(|i| flags.get(i + 1)).map(|t| t.to_string());
                    let _ = app.emit("files-added", serde_json::json!({ "paths": list, "targetSize": target_size, "tool": tool }));
                } else {
                    spawn_self(&flags, &files);
                }
            }
            if handled && launched_by_link {
                app.exit(0);
            }
        }
        _ => {}
    });
}

/// The command a Finder menu click stands for:
/// `rightclickconvert://run?a=--quick&a=jpg&a=--&a=/path/one&a=/path/two`.
#[cfg(target_os = "macos")]
fn finder_args(url: &tauri::Url) -> Option<Vec<String>> {
    if url.scheme() != "rightclickconvert" {
        return None;
    }
    let args: Vec<String> = url.query_pairs().filter(|(k, _)| k == "a").map(|(_, v)| v.to_string()).collect();
    let allowed = ["--quick", "--open", "--target-size"];
    match args.first() {
        Some(first) if allowed.contains(&first.as_str()) && args.iter().any(|a| a == "--") => Some(args),
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args) {
        Mode::InstallMenu => {
            let ok = integration::install().is_ok();
            std::process::exit(if ok { 0 } else { 1 });
        }
        Mode::RemoveMenu => {
            let _ = integration::remove();
        }
        Mode::Quick { action, files, gathered } => {
            let files = if gathered || files.len() != 1 {
                files
            } else {
                match gather::gather(&format!("quick-{action}"), &files[0]) {
                    Some(all) => all,
                    None => return,
                }
            };
            // An AI tool from a menu drawn before the add-on was removed (or
            // that could not read its state): offer the add-on instead of
            // downloading piecemeal.
            if needs_addon(&action, &files) {
                run_app(files, false, Some(catalog::ADD_AI_TOOLS.id.to_string()));
            } else {
                run_quick(action, files);
            }
        }
        Mode::Open { files, gathered, target_size, tool } => {
            if gathered || files.len() != 1 {
                run_app(files, target_size, tool);
            } else {
                let key = match (&tool, target_size) {
                    (Some(t), _) => format!("open-tool-{t}"),
                    (None, true) => "open-size".to_string(),
                    (None, false) => "open".to_string(),
                };
                if let Some(all) = gather::gather(&key, &files[0]) {
                    run_app(all, target_size, tool);
                }
            }
        }
        Mode::App { files } => {
            // The Store copy: if the website copy's menu is still there, take
            // it away so the menu never shows RightClick Convert twice.
            #[cfg(windows)]
            if integration::store() {
                std::thread::spawn(|| {
                    let _ = integration::install();
                });
            }
            run_app(files, false, None)
        }
        Mode::Setup { quiet, ai } => {
            setup::install();
            if !quiet {
                // "ai-tools" asks the window for the AI tools; on a first
                // run the welcome screen turns that into its switch.
                run_app(vec![], false, ai.then(|| "ai-tools".to_string()));
            }
        }
        Mode::Uninstall => setup::uninstall(),
    }
}
