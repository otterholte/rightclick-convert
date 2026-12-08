//! Takes a list of files and options, decides how each one is converted, runs
//! everything as fast as the machine allows, and reports progress as events.

use crate::catalog::{canonical, compress_target, ext_of, kind_of, targets_for_ext, Kind};
use crate::image_conv::Converted;
use crate::util::{dir_size, file_size, output_path, unique_path, write_atomic};
use crate::{image_conv, media, office, pdf, Level, Options};
use anyhow::{anyhow, bail, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    Started { total: usize },
    ItemStart { index: usize },
    ItemProgress { index: usize, fraction: f32 },
    ItemDone {
        index: usize,
        /// File or folder that was written. `None` when nothing needed doing.
        output: Option<PathBuf>,
        in_bytes: u64,
        out_bytes: u64,
        ms: u64,
        note: Option<String>,
    },
    ItemFailed { index: usize, error: String },
    Finished(Summary),
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
    /// Sizes of the originals that produced a result, and of those results.
    pub in_bytes: u64,
    pub out_bytes: u64,
    pub ms: u64,
    pub outputs: Vec<PathBuf>,
    pub first_error: Option<String>,
    /// Set when the job was "fit everything in this many bytes".
    pub target_bytes: Option<u64>,
    /// What the whole set weighs afterwards: results plus anything left as it was.
    pub final_bytes: u64,
}

struct Tracker<'a> {
    emit: &'a (dyn Fn(Event) + Sync),
    summary: Mutex<Summary>,
}

impl Tracker<'_> {
    fn start(&self, index: usize) {
        (self.emit)(Event::ItemStart { index });
    }
    fn progress(&self, index: usize, fraction: f32) {
        (self.emit)(Event::ItemProgress { index, fraction });
    }
    fn done(&self, index: usize, input: &Path, res: Converted, started: Instant) {
        let in_bytes = file_size(input);
        let out_bytes = match &res.output {
            Some(p) if p.is_dir() => dir_size(p),
            Some(p) => file_size(p),
            None => 0,
        };
        {
            let mut s = self.summary.lock().unwrap();
            if let Some(p) = &res.output {
                s.done += 1;
                s.in_bytes += in_bytes;
                s.out_bytes += out_bytes;
                if !s.outputs.contains(p) {
                    s.outputs.push(p.clone());
                }
            } else {
                s.skipped += 1;
            }
        }
        (self.emit)(Event::ItemDone {
            index,
            output: res.output,
            in_bytes,
            out_bytes,
            ms: started.elapsed().as_millis() as u64,
            note: res.note,
        });
    }
    /// An input folded into a shared result (merge): counts as done, adds its
    /// input size, but the output size is only counted once.
    fn done_merged(&self, index: usize, input: &Path, output: &Path, count_output: bool, started: Instant) {
        let in_bytes = file_size(input);
        let out_bytes = if count_output { file_size(output) } else { 0 };
        {
            let mut s = self.summary.lock().unwrap();
            s.done += 1;
            s.in_bytes += in_bytes;
            s.out_bytes += out_bytes;
            if !s.outputs.iter().any(|p| p == output) {
                s.outputs.push(output.to_path_buf());
            }
        }
        (self.emit)(Event::ItemDone {
            index,
            output: Some(output.to_path_buf()),
            in_bytes,
            out_bytes,
            ms: started.elapsed().as_millis() as u64,
            note: None,
        });
    }
    fn failed(&self, index: usize, error: String) {
        {
            let mut s = self.summary.lock().unwrap();
            if error == "Cancelled" {
                s.cancelled = true;
            } else {
                s.failed += 1;
                if s.first_error.is_none() {
                    s.first_error = Some(error.clone());
                }
            }
        }
        (self.emit)(Event::ItemFailed { index, error });
    }
}

/// Total tries per file. Many failures are passing: a file still being
/// written, a busy disk, a sync tool holding a lock, a GPU hiccup.
pub const ATTEMPTS: u32 = 3;

/// Failures that will be exactly the same next time: do not waste time on them.
fn is_permanent(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    [
        "cancelled",
        "password",
        "no sound",
        "no selectable text",
        "has no pages",
        "cannot be converted to",
        "cannot be compressed",
        "cannot be combined",
        "at least two",
        "is not installed",
        "can't be found right now",
        "does not know",
        "cannot convert .",
        "too long to fit",
        "cannot be made that small",
        "alone are larger",
        "image tools cannot be used",
        "not available in this version",
        "choose a size",
        "is not a colour",
        "is larger than a",
        "megapixels",
        "ai engine",
    ]
    .iter()
    .any(|s| m.contains(s))
}

/// Run `op`, trying again after a short pause if it fails for a reason that
/// might not last.
fn with_retries<T>(cancel: &AtomicBool, mut op: impl FnMut() -> Result<T>) -> Result<T> {
    let mut attempt = 1;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => {
                if attempt >= ATTEMPTS || cancel.load(Ordering::Relaxed) || is_permanent(&e.to_string()) {
                    return Err(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(250 * attempt as u64));
                attempt += 1;
            }
        }
    }
}

/// Which format a file ends up as, or why it cannot.
pub fn resolve_target(path: &Path, opts: &Options) -> Result<(Kind, String)> {
    let ext = ext_of(path);
    let kind = kind_of(path).ok_or_else(|| {
        if ext.is_empty() {
            anyhow!("RightClick Convert does not know what kind of file this is")
        } else {
            anyhow!("RightClick Convert cannot convert .{ext} files yet")
        }
    })?;
    if opts.keeps_format() {
        return match compress_target(&ext) {
            Some(t) => Ok((kind, t.to_string())),
            None => bail!(".{ext} files cannot be compressed as they are. Convert them instead."),
        };
    }
    let target = canonical(&opts.to.to_ascii_lowercase()).to_string();
    let same = canonical(&ext) == target;
    let allowed = targets_for_ext(&ext).iter().any(|t| t.id == target)
        || same
        || (kind == Kind::Audio && target == "aac");
    if !allowed {
        bail!("{} cannot be converted to {}", ext.to_uppercase(), target.to_uppercase());
    }
    Ok((kind, target))
}

fn office_app(kind: Kind, ext: &str, target: &str) -> Option<office::App> {
    match kind {
        Kind::Document => Some(office::App::Word),
        Kind::Spreadsheet => Some(office::App::Excel),
        Kind::Presentation => Some(office::App::PowerPoint),
        Kind::Pdf if target == "docx" => Some(office::App::Word),
        _ => {
            let _ = ext;
            None
        }
    }
}

struct Planned {
    index: usize,
    path: PathBuf,
    kind: Kind,
    target: String,
}

fn convert_one(item: &Planned, opts: &Options, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Converted> {
    let ext = ext_of(&item.path);
    let target = item.target.as_str();
    let same = canonical(&ext) == target;
    if same && ext == target && opts.compress == Level::Off && opts.max_dim.is_none() && !opts.keeps_format() && !opts.normalize {
        return Ok(Converted { output: None, note: Some(format!("Already {}", target.to_uppercase())) });
    }
    match item.kind {
        Kind::Image => match target {
            "mp4" | "webm" => media::convert(&item.path, target, opts, cancel, progress),
            "webp" if ext == "gif" && image_conv::is_animated_gif(&item.path) => {
                media::convert(&item.path, target, opts, cancel, progress)
            }
            "pdf" => {
                let out = pdf::images_to_pdf(std::slice::from_ref(&item.path), opts, cancel, progress)?;
                Ok(Converted { output: Some(out), note: None })
            }
            _ => image_conv::convert(&item.path, target, opts),
        },
        Kind::Video | Kind::Audio => media::convert(&item.path, target, opts, cancel, progress),
        Kind::Pdf => match target {
            "jpg" | "png" | "webp" => {
                let out = pdf::to_images(&item.path, target, opts, cancel, progress)?;
                Ok(Converted { output: Some(out), note: None })
            }
            "txt" => {
                let out = pdf::to_text(&item.path, opts, cancel, progress)?;
                Ok(Converted { output: Some(out), note: None })
            }
            "pdf" => pdf::compress(&item.path, opts, cancel, progress),
            other => bail!("PDFs cannot be converted to {other}"),
        },
        Kind::Document if target == "txt" && ext == "docx" => {
            let text = office::docx_text(&item.path)?;
            let out = output_path(&item.path, opts.out_dir.as_deref(), "", "txt");
            write_atomic(&out, text.replace('\n', "\r\n").as_bytes())?;
            Ok(Converted { output: Some(out), note: None })
        }
        _ => bail!("Not supported"),
    }
}

/// Run a whole job. Blocks until everything is finished or cancelled.
pub fn run(inputs: &[PathBuf], opts: &Options, cancel: &AtomicBool, emit: &(dyn Fn(Event) + Sync)) -> Summary {
    let began = Instant::now();
    emit(Event::Started { total: inputs.len() });
    // Other programs (Office, FFmpeg) resolve relative paths their own way.
    let inputs: Vec<PathBuf> = inputs
        .iter()
        .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()))
        .collect();
    let inputs = inputs.as_slice();
    let mut opts = opts.clone();
    opts.out_dir = opts.out_dir.map(|d| std::path::absolute(&d).unwrap_or(d));
    let opts = &opts;
    let tracker = Tracker { emit, summary: Mutex::new(Summary::default()) };

    if let Some(dir) = &opts.out_dir {
        let _ = std::fs::create_dir_all(dir);
    }

    crate::util::set_naming(opts.naming);
    if opts.tool.is_some() {
        run_tools(inputs, opts, cancel, &tracker);
    } else if let Some(total) = opts.target_bytes {
        run_to_size(inputs, opts, total, cancel, &tracker);
    } else if opts.merge && inputs.len() > 1 {
        run_merge(inputs, opts, cancel, &tracker);
    } else {
        run_each(inputs, opts, cancel, &tracker);
    }

    let mut summary = tracker.summary.into_inner().unwrap();
    summary.ms = began.elapsed().as_millis() as u64;
    if cancel.load(Ordering::Relaxed) {
        summary.cancelled = true;
    }
    emit(Event::Finished(summary.clone()));
    summary
}

/// Image tools. Jobs that run a model go one at a time: each already uses
/// every processor core (or the whole graphics card), and two at once would
/// double the memory for no gain. Plain resizing and metadata removal run
/// side by side like conversions do.
fn run_tools(inputs: &[PathBuf], opts: &Options, cancel: &AtomicBool, tracker: &Tracker) {
    let uses_ai = opts.tool.as_ref().is_some_and(|t| t.uses_ai());
    let one = |index: usize, path: &PathBuf| {
        if cancel.load(Ordering::Relaxed) {
            tracker.failed(index, "Cancelled".into());
            return;
        }
        let started = Instant::now();
        tracker.start(index);
        let progress = |f: f32| tracker.progress(index, f);
        match with_retries(cancel, || crate::tools::run_one(path, opts, cancel, &progress)) {
            Ok(res) => tracker.done(index, path, res, started),
            Err(e) => tracker.failed(index, if cancel.load(Ordering::Relaxed) { "Cancelled".into() } else { format!("{e:#}") }),
        }
    };
    if uses_ai {
        inputs.iter().enumerate().for_each(|(i, p)| one(i, p));
    } else {
        inputs.par_iter().enumerate().for_each(|(i, p)| one(i, p));
    }
}

fn run_merge(inputs: &[PathBuf], opts: &Options, cancel: &AtomicBool, tracker: &Tracker) {
    let started = Instant::now();
    let kinds: Vec<Option<Kind>> = inputs.iter().map(|p| kind_of(p)).collect();
    let all = |k: Kind| kinds.iter().all(|x| *x == Some(k));
    for i in 0..inputs.len() {
        tracker.start(i);
    }
    let progress = |f: f32| {
        for i in 0..inputs.len() {
            tracker.progress(i, f);
        }
    };
    let target = opts.to.to_ascii_lowercase();
    let result: Result<PathBuf> = if all(Kind::Image) && (target == "pdf" || target.is_empty()) {
        with_retries(cancel, || pdf::images_to_pdf(inputs, opts, cancel, &progress))
    } else if all(Kind::Pdf) && matches!(target.as_str(), "pdf" | "" | "same") {
        with_retries(cancel, || pdf::merge(inputs, opts, cancel, &progress))
    } else if all(Kind::Audio) {
        with_retries(cancel, || media::combine_audio(inputs, &target, opts, cancel, &progress))
    } else {
        Err(anyhow!("These files cannot be combined into one. Combine images into a PDF, PDFs together, or audio files together."))
    };
    match result {
        Ok(out) => {
            for (i, p) in inputs.iter().enumerate() {
                tracker.done_merged(i, p, &out, i == 0, started);
            }
        }
        Err(e) => {
            let msg = e.to_string();
            for i in 0..inputs.len() {
                tracker.failed(i, msg.clone());
            }
        }
    }
}

fn run_each(inputs: &[PathBuf], opts: &Options, cancel: &AtomicBool, tracker: &Tracker) {
    let mut quick: Vec<Planned> = Vec::new(); // images, audio: many at once
    let mut heavy: Vec<Planned> = Vec::new(); // video, PDF: one at a time, each uses every core
    let mut office_jobs: Vec<(office::App, Planned)> = Vec::new();

    for (index, path) in inputs.iter().enumerate() {
        match resolve_target(path, opts) {
            Err(e) => tracker.failed(index, e.to_string()),
            Ok((kind, target)) => {
                let ext = ext_of(path);
                let item = Planned { index, path: path.clone(), kind, target };
                let docx_fast = kind == Kind::Document && item.target == "txt" && ext == "docx";
                let already = canonical(&ext) == item.target && ext == item.target && !opts.keeps_format();
                if let (Some(app), false, false) = (office_app(kind, &ext, &item.target), docx_fast, already) {
                    // Word would sit on a password prompt nobody can see.
                    if kind == Kind::Pdf {
                        if let Err(e) = pdf::page_count(path) {
                            tracker.failed(index, e.to_string());
                            continue;
                        }
                    }
                    office_jobs.push((app, item));
                } else {
                    let is_gif_video = kind == Kind::Image && matches!(item.target.as_str(), "mp4" | "webm");
                    match kind {
                        Kind::Video | Kind::Pdf => heavy.push(item),
                        _ if is_gif_video => heavy.push(item),
                        _ => quick.push(item),
                    }
                }
            }
        }
    }

    let run_item = |item: &Planned| {
        if cancel.load(Ordering::Relaxed) {
            tracker.failed(item.index, "Cancelled".into());
            return;
        }
        let started = Instant::now();
        tracker.start(item.index);
        let progress = |f: f32| tracker.progress(item.index, f);
        // A bad file must never take the whole batch down with it.
        let res = with_retries(cancel, || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| convert_one(item, opts, cancel, &progress)))
                .unwrap_or_else(|_| Err(anyhow!("This file could not be converted")))
        });
        match res {
            Ok(c) => tracker.done(item.index, &item.path, c, started),
            Err(e) => tracker.failed(item.index, e.to_string()),
        }
    };

    // Biggest first, so the long ones start early and the tail is short.
    quick.sort_by_key(|i| std::cmp::Reverse(file_size(&i.path)));
    quick.par_iter().for_each(run_item);
    heavy.iter().for_each(run_item);

    // Word, Excel and PowerPoint each take a moment to start: start them together.
    std::thread::scope(|scope| {
        for app in [office::App::Word, office::App::Excel, office::App::PowerPoint] {
            let batch: Vec<&Planned> = office_jobs.iter().filter(|(a, _)| *a == app).map(|(_, i)| i).collect();
            if batch.is_empty() {
                continue;
            }
            scope.spawn(move || run_office(app, batch, opts, cancel, tracker));
        }
    });
}

fn run_office(app: office::App, batch: Vec<&Planned>, opts: &Options, cancel: &AtomicBool, tracker: &Tracker) {
    if cancel.load(Ordering::Relaxed) {
        for i in &batch {
            tracker.failed(i.index, "Cancelled".into());
        }
        return;
    }
    let items: Vec<office::Item> = batch
        .iter()
        .map(|i| {
            let slides = app == office::App::PowerPoint && i.target != "pdf";
            let output = if slides {
                let dir = opts
                    .out_dir
                    .clone()
                    .or_else(|| i.path.parent().map(Path::to_path_buf))
                    .unwrap_or_default();
                unique_path(&dir, &format!("{} slides", crate::util::stem_of(&i.path)), "")
            } else {
                output_path(&i.path, opts.out_dir.as_deref(), "", &i.target)
            };
            office::Item { index: i.index, input: i.path.clone(), output, format: i.target.clone() }
        })
        .collect();
    let starts: Mutex<std::collections::HashMap<usize, Instant>> = Mutex::new(Default::default());
    let on = |u: office::Update| match u {
        office::Update::Start(i) => {
            starts.lock().unwrap().insert(i, Instant::now());
            tracker.start(i);
        }
        office::Update::Done(i) => {
            if let Some(item) = items.iter().find(|x| x.index == i) {
                let started = starts.lock().unwrap().get(&i).copied().unwrap_or_else(Instant::now);
                if item.output.exists() {
                    tracker.done(i, &item.input, Converted { output: Some(item.output.clone()), note: None }, started);
                } else {
                    tracker.failed(i, format!("{} did not produce a file", app.name()));
                }
            }
        }
        office::Update::Failed(i, e) => tracker.failed(i, e),
    };
    // Failures are held back and retried with a fresh copy of the Office app;
    // only what still fails on the last try is reported.
    let mut pending: Vec<office::Item> = items.iter().map(clone_item).collect();
    for attempt in 1..=ATTEMPTS {
        let failures: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());
        let last = attempt == ATTEMPTS;
        let on_try = |u: office::Update| match u {
            office::Update::Failed(i, e) if !last && !is_permanent(&e) && e != "Cancelled" => {
                failures.lock().unwrap().push((i, e));
            }
            other => on(other),
        };
        if let Err(e) = office::run_batch(app, &pending, opts.compress, cancel, &on_try) {
            for i in &pending {
                tracker.failed(i.index, e.to_string());
            }
            return;
        }
        let failed = failures.into_inner().unwrap();
        if failed.is_empty() {
            return;
        }
        if cancel.load(Ordering::Relaxed) {
            for (i, _) in failed {
                tracker.failed(i, "Cancelled".into());
            }
            return;
        }
        pending = pending.iter().filter(|p| failed.iter().any(|(i, _)| *i == p.index)).map(clone_item).collect();
        for p in &pending {
            // A half-written result from the failed try must not block the name.
            let _ = if p.output.is_dir() { std::fs::remove_dir_all(&p.output) } else { std::fs::remove_file(&p.output) };
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

fn clone_item(i: &office::Item) -> office::Item {
    office::Item { index: i.index, input: i.input.clone(), output: i.output.clone(), format: i.format.clone() }
}

/// "Make all of this fit in N bytes." Every file that can shrink gets a share
/// of the budget in proportion to its size, and is compressed to the best
/// quality that fits its share.
fn run_to_size(inputs: &[PathBuf], opts: &Options, total: u64, cancel: &AtomicBool, tracker: &Tracker) {
    let began = Instant::now();
    let all_bytes: u64 = inputs.iter().map(|p| file_size(p)).sum();
    let mut shrinkable: Vec<(usize, &PathBuf, Kind, u64)> = Vec::new();
    let mut fixed: u64 = 0;
    let skip = |index: usize, path: &Path, why: &str| {
        tracker.done(index, path, Converted { output: None, note: Some(why.to_string()) }, began);
    };
    for (index, path) in inputs.iter().enumerate() {
        let ext = ext_of(path);
        match kind_of(path) {
            Some(kind @ (Kind::Image | Kind::Video | Kind::Audio | Kind::Pdf)) if !matches!(ext.as_str(), "gif" | "svg" | "ico") => {
                shrinkable.push((index, path, kind, file_size(path)));
            }
            Some(_) => {
                fixed += file_size(path);
                skip(index, path, "Can't be made smaller");
            }
            None => tracker.failed(index, format!("RightClick Convert cannot convert .{ext} files yet")),
        }
    }
    // Small files are not worth degrading: squeezing a 10 KB logo saves
    // nothing. Leave the smallest ones alone (up to a quarter of the budget)
    // and take the savings from the big files instead.
    let total_shrinkable: u64 = shrinkable.iter().map(|s| s.3).sum();
    if total_shrinkable + fixed > total {
        let small = total / 30;
        let mut spared: u64 = 0;
        let mut order: Vec<usize> = (0..shrinkable.len()).collect();
        order.sort_by_key(|i| shrinkable[*i].3);
        let mut spare: Vec<usize> = Vec::new();
        for i in order {
            let size = shrinkable[i].3;
            if size <= small && spared + size <= total / 4 && spare.len() + 1 < shrinkable.len() {
                spared += size;
                spare.push(i);
            }
        }
        spare.sort_unstable_by(|a, b| b.cmp(a));
        for i in spare {
            let (index, path, _, size) = shrinkable.remove(i);
            fixed += size;
            skip(index, path, "Small enough already");
        }
    }
    let in_sum: u64 = shrinkable.iter().map(|s| s.3).sum();
    let finish = |tracker: &Tracker| {
        let mut s = tracker.summary.lock().unwrap();
        s.target_bytes = Some(total);
        s.final_bytes = s.out_bytes + all_bytes.saturating_sub(s.in_bytes);
    };
    if in_sum + fixed <= total {
        for (index, path, _, _) in &shrinkable {
            skip(*index, path, "Already under the limit");
        }
        return finish(tracker);
    }
    if fixed >= total || in_sum == 0 {
        for (index, _, _, _) in &shrinkable {
            tracker.failed(*index, "The files that cannot shrink alone are larger than the limit".into());
        }
        return finish(tracker);
    }
    let ratio = (total - fixed) as f64 / in_sum as f64;

    let run_item = |item: &(usize, &PathBuf, Kind, u64)| {
        let (index, path, kind, size) = *item;
        if cancel.load(Ordering::Relaxed) {
            tracker.failed(index, "Cancelled".into());
            return;
        }
        let started = Instant::now();
        tracker.start(index);
        let budget = (size as f64 * ratio * 0.985) as u64;
        let progress = |f: f32| tracker.progress(index, f);
        let res = with_retries(cancel, || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match kind {
                Kind::Image => {
                    let ext = ext_of(path);
                    let asked = canonical(&opts.to.to_ascii_lowercase()).to_string();
                    let target = match asked.as_str() {
                        "jpg" | "png" | "webp" | "avif" => asked.as_str(),
                        _ => match compress_target(&ext) {
                            Some(t @ ("jpg" | "png" | "webp" | "avif")) => t,
                            _ => "jpg",
                        },
                    };
                    image_conv::fit_bytes(path, target, budget, opts)
                }
                Kind::Pdf => pdf::fit_bytes(path, budget, opts, cancel, &progress),
                _ => media::fit_bytes(path, budget, opts, cancel, &progress),
            }))
            .unwrap_or_else(|_| Err(anyhow!("This file could not be compressed")))
        });
        match res {
            Ok(c) => tracker.done(index, path, c, started),
            Err(e) => tracker.failed(index, e.to_string()),
        }
    };
    let (quick, heavy): (Vec<_>, Vec<_>) = shrinkable.iter().partition(|s| matches!(s.2, Kind::Image | Kind::Audio));
    quick.par_iter().for_each(|s| run_item(s));
    heavy.iter().for_each(|s| run_item(s));
    finish(tracker);
}