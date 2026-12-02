//! PDFs: pages to images, text out, merge, compress, and images in.

use crate::catalog::ext_of;
use crate::image_conv::{self, Converted, Pixels};
use crate::util::{output_path, pdfium_path, stem_of, temp_sibling, unique_path, write_atomic};
use crate::{Level, Options};
use anyhow::{anyhow, bail, Context, Result};
use lopdf::{dictionary, Document, Object, Stream};
use pdfium_render::prelude::*;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// PDFium is one shared native library: it is loaded once, and only one PDF
/// job touches it at a time.
static PDFIUM: Mutex<Option<Pdfium>> = Mutex::new(None);

struct PdfiumGuard(std::sync::MutexGuard<'static, Option<Pdfium>>);

impl std::ops::Deref for PdfiumGuard {
    type Target = Pdfium;
    fn deref(&self) -> &Pdfium {
        self.0.as_ref().expect("pdfium is initialised before the guard is handed out")
    }
}

fn pdfium() -> Result<PdfiumGuard> {
    let mut guard = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let bindings = Pdfium::bind_to_library(pdfium_path()?)
            .map_err(|e| anyhow!("The PDF engine could not start ({e})"))?;
        *guard = Some(Pdfium::new(bindings));
    }
    Ok(PdfiumGuard(guard))
}
fn open<'a>(pdfium: &'a Pdfium, path: &Path) -> Result<PdfDocument<'a>> {
    pdfium.load_pdf_from_file(path, None).map_err(|e| {
        let s = format!("{e:?}");
        if s.contains("Password") {
            anyhow!("This PDF is password-protected. Remove the password first.")
        } else if !path.exists() {
            anyhow!("The file could not be found. Was it moved or deleted?")
        } else {
            anyhow!("This PDF is damaged or not really a PDF")
        }
    })
}

pub fn page_count(path: &Path) -> Result<usize> {
    let pdfium = pdfium()?;
    let doc = open(&pdfium, path)?;
    Ok(doc.pages().len() as usize)
}

/// One image per page. A single page lands beside the PDF; several pages get
/// their own folder so they never flood the one you are working in.
pub fn to_images(
    input: &Path,
    target: &str,
    opts: &Options,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<PathBuf> {
    let pdfium = pdfium()?;
    let doc = open(&pdfium, input)?;
    let n = doc.pages().len() as usize;
    if n == 0 {
        bail!("This PDF has no pages");
    }
    let dpi = opts.compress.pick(200.0f32, 150.0, 120.0, 96.0);
    let dir = opts
        .out_dir
        .clone()
        .or_else(|| input.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let stem = stem_of(input);
    let (folder, single) = if n == 1 {
        (dir.clone(), Some(output_path(input, opts.out_dir.as_deref(), "", target)))
    } else {
        let f = unique_path(&dir, &format!("{stem} pages"), "");
        std::fs::create_dir_all(&f).map_err(|e| anyhow!("Could not create a folder for the pages: {e}"))?;
        (f, None)
    };
    let digits = n.to_string().len().max(2);
    let level = opts.compress;
    let batch = rayon::current_num_threads().clamp(2, 12);
    let mut done = 0usize;
    let mut pending: Vec<(usize, Pixels)> = Vec::new();

    let flush = |pending: &mut Vec<(usize, Pixels)>| -> Result<()> {
        pending
            .par_drain(..)
            .map(|(i, px)| {
                let data = image_conv::encode(&px, target, level, None)?;
                let path = match &single {
                    Some(p) => p.clone(),
                    None => folder.join(format!("{stem}-{:0width$}.{target}", i + 1, width = digits)),
                };
                write_atomic(&path, &data)
            })
            .collect::<Result<Vec<_>>>()
            .map(|_| ())
    };

    for (i, page) in doc.pages().iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        let mut cfg = PdfRenderConfig::new()
            .scale_page_by_factor(dpi / 72.0)
            .render_form_data(true)
            .render_annotations(true);
        if let Some(max) = opts.max_dim {
            cfg = cfg.set_maximum_width(max as i32).set_maximum_height(max as i32);
        }
        let bitmap = page
            .render_with_config(&cfg)
            .map_err(|e| anyhow!("Page {} could not be drawn ({e})", i + 1))?;
        let img = bitmap
            .as_image()
            .map_err(|e| anyhow!("Page {} could not be drawn ({e})", i + 1))?;
        pending.push((i, Pixels::from_dynamic(img)));
        if pending.len() >= batch {
            flush(&mut pending)?;
        }
        done += 1;
        progress(done as f32 / n as f32 * 0.98);
    }
    flush(&mut pending)?;
    Ok(single.unwrap_or(folder))
}

pub fn to_text(input: &Path, opts: &Options, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<PathBuf> {
    let pdfium = pdfium()?;
    let doc = open(&pdfium, input)?;
    let n = doc.pages().len() as usize;
    let mut text = String::new();
    for (i, page) in doc.pages().iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        let t = page.text().map(|t| t.all()).unwrap_or_default();
        let t = t.replace("\r\n", "\n").replace('\r', "\n");
        if !t.trim().is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(t.trim_end());
        }
        progress((i + 1) as f32 / n.max(1) as f32 * 0.98);
    }
    if text.trim().is_empty() {
        bail!("This PDF has no selectable text. It is probably a scan.");
    }
    text.push('\n');
    let out = output_path(input, opts.out_dir.as_deref(), "", "txt");
    write_atomic(&out, text.replace('\n', "\r\n").as_bytes())?;
    Ok(out)
}

pub fn merge(inputs: &[PathBuf], opts: &Options, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<PathBuf> {
    if inputs.len() < 2 {
        bail!("Pick at least two PDFs to merge");
    }
    let pdfium = pdfium()?;
    let mut out_doc = pdfium
        .create_new_pdf()
        .map_err(|e| anyhow!("The PDF engine could not start ({e})"))?;
    for (i, p) in inputs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        let doc = open(&pdfium, p).map_err(|e| {
            anyhow!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy())
        })?;
        out_doc
            .pages_mut()
            .append(&doc)
            .map_err(|e| anyhow!("Could not add {} ({e})", p.file_name().unwrap_or_default().to_string_lossy()))?;
        progress((i + 1) as f32 / inputs.len() as f32 * 0.9);
    }
    let dir = opts
        .out_dir
        .clone()
        .or_else(|| inputs[0].parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let out = unique_path(&dir, &format!("{} merged", stem_of(&inputs[0])), "pdf");
    let bytes = out_doc
        .save_to_bytes()
        .map_err(|e| anyhow!("Could not save the merged PDF ({e})"))?;
    write_atomic(&out, &bytes)?;
    Ok(out)
}

// ------------------------------------------------------------ images -> PDF

struct PdfPicture {
    w: u32,
    h: u32,
    gray: bool,
    jpeg: bool,
    data: Vec<u8>,
}

/// Width, height and component count from a JPEG's frame header.
fn jpeg_info(b: &[u8]) -> Option<(u32, u32, u8)> {
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if (0xD0..=0xD9).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        let len = ((b[i + 2] as usize) << 8) | b[i + 3] as usize;
        if matches!(m, 0xC0 | 0xC1 | 0xC2) {
            let h = ((b[i + 5] as u32) << 8) | b[i + 6] as u32;
            let w = ((b[i + 7] as u32) << 8) | b[i + 8] as u32;
            return Some((w, h, b[i + 9]));
        }
        i += 2 + len;
    }
    None
}

fn jpeg_is_upright(bytes: &[u8]) -> bool {
    use image::ImageDecoder;
    let Ok(mut dec) = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes)) else {
        return false;
    };
    matches!(dec.orientation(), Ok(image::metadata::Orientation::NoTransforms))
}

fn prepare_picture(path: &Path, level: Level, max_dim: Option<u32>) -> Result<PdfPicture> {
    let bytes = std::fs::read(path).map_err(|e| crate::util::friendly_io(&e, path))?;
    // A plain JPEG can be placed in a PDF untouched: no quality loss, no work.
    if level == Level::Off && max_dim.is_none() && image_conv::is_jpeg_bytes(&bytes) {
        if let Some((w, h, comps)) = jpeg_info(&bytes) {
            if (comps == 1 || comps == 3) && jpeg_is_upright(&bytes) {
                return Ok(PdfPicture { w, h, gray: comps == 1, jpeg: true, data: bytes });
            }
        }
    }
    let loaded = image_conv::load_bytes(&bytes, path, None)?;
    let cap = max_dim.unwrap_or(level.pick(u32::MAX, 3000, 2200, 1600));
    let px = loaded.px.fit(cap)?;
    let lossless_source = matches!(ext_of(path).as_str(), "png" | "bmp" | "gif" | "tif" | "tiff" | "svg" | "ico" | "qoi" | "tga");
    if level == Level::Off && lossless_source {
        // Screenshots and drawings stay pixel-perfect.
        use std::io::Write;
        let gray = px.is_gray();
        let rgb = px.rgb_on_white();
        let raw: Vec<u8> = if gray { rgb.chunks_exact(3).map(|p| p[0]).collect() } else { rgb.into_owned() };
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
        z.write_all(&raw)?;
        return Ok(PdfPicture { w: px.w, h: px.h, gray, jpeg: false, data: z.finish()? });
    }
    let gray = px.is_gray();
    let data = image_conv::encode_jpg(&px, image_conv::jpg_quality(level), None, level != Level::Off)?;
    Ok(PdfPicture { w: px.w, h: px.h, gray, jpeg: true, data })
}

/// One PDF, one page per image, each page shaped like its picture.
pub fn images_to_pdf(
    inputs: &[PathBuf],
    opts: &Options,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<PathBuf> {
    if inputs.is_empty() {
        bail!("No images to put in the PDF");
    }
    let done = std::sync::atomic::AtomicUsize::new(0);
    let pictures: Vec<PdfPicture> = inputs
        .par_iter()
        .map(|p| {
            if cancel.load(Ordering::Relaxed) {
                bail!("Cancelled");
            }
            let pic = prepare_picture(p, opts.compress, opts.max_dim)
                .map_err(|e| anyhow!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy()))?;
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(d as f32 / inputs.len() as f32 * 0.9);
            Ok(pic)
        })
        .collect::<Result<Vec<_>>>()?;

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    for pic in pictures {
        // Longest side becomes 11 inches, so a letter-shaped scan is a letter page.
        let scale = 792.0 / pic.w.max(pic.h) as f32;
        let (pw, ph) = (pic.w as f32 * scale, pic.h as f32 * scale);
        let dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => pic.w as i64,
            "Height" => pic.h as i64,
            "ColorSpace" => if pic.gray { "DeviceGray" } else { "DeviceRGB" },
            "BitsPerComponent" => 8,
            "Filter" => if pic.jpeg { "DCTDecode" } else { "FlateDecode" },
        };
        let img_id = doc.add_object(Stream::new(dict, pic.data).with_compression(false));
        let content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(pw), Object::Real(ph)],
            "Contents" => content_id,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id } },
        });
        kids.push(page_id.into());
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);

    let out = if inputs.len() == 1 {
        output_path(&inputs[0], opts.out_dir.as_deref(), "", "pdf")
    } else {
        let dir = opts
            .out_dir
            .clone()
            .or_else(|| inputs[0].parent().map(Path::to_path_buf))
            .unwrap_or_default();
        unique_path(&dir, &format!("{} combined", stem_of(&inputs[0])), "pdf")
    };
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).context("Could not build the PDF")?;
    write_atomic(&out, &bytes)?;
    progress(1.0);
    Ok(out)
}

// ----------------------------------------------------------------- compress

fn name_is(dict: &lopdf::Dictionary, key: &[u8], value: &[u8]) -> bool {
    matches!(dict.get(key), Ok(Object::Name(n)) if n.as_slice() == value)
}

fn int_of(dict: &lopdf::Dictionary, key: &[u8]) -> Option<i64> {
    match dict.get(key) {
        Ok(Object::Integer(i)) => Some(*i),
        _ => None,
    }
}

/// Re-encode one embedded picture smaller. Returns new (dict changes, data)
/// only when it is safe and actually helps.
fn shrink_picture(stream: &Stream, max_px: u32, quality: u8, allow_lossy_flate: bool) -> Option<(u32, u32, bool, Vec<u8>)> {
    let d = &stream.dict;
    if !name_is(d, b"Subtype", b"Image") {
        return None;
    }
    if d.has(b"Decode") || d.has(b"Mask") || matches!(d.get(b"ImageMask"), Ok(Object::Boolean(true))) {
        return None;
    }
    if int_of(d, b"BitsPerComponent") != Some(8) {
        return None;
    }
    let filters = stream.filters().ok()?;
    let (w, h) = (int_of(d, b"Width")? as u32, int_of(d, b"Height")? as u32);
    if w < 64 || h < 64 {
        return None;
    }
    let px = if filters.len() == 1 && filters[0] == b"DCTDecode" {
        let (_, _, comps) = jpeg_info(&stream.content)?;
        if comps != 1 && comps != 3 {
            return None; // CMYK and friends: leave print files alone.
        }
        let img = image::load_from_memory_with_format(&stream.content, image::ImageFormat::Jpeg).ok()?;
        Pixels::from_dynamic(img)
    } else if filters.len() == 1 && filters[0] == b"FlateDecode" && allow_lossy_flate {
        let comps = if name_is(d, b"ColorSpace", b"DeviceRGB") {
            3
        } else if name_is(d, b"ColorSpace", b"DeviceGray") {
            1
        } else {
            return None;
        };
        // Small flat-colour graphics compress better as they are.
        if (w as u64 * h as u64) < 250_000 {
            return None;
        }
        let raw = stream.decompressed_content().ok()?;
        if raw.len() != (w as usize * h as usize * comps) {
            return None;
        }
        let rgb = if comps == 3 { raw } else { raw.iter().flat_map(|g| [*g, *g, *g]).collect() };
        Pixels { w, h, alpha: false, data: rgb }
    } else {
        return None;
    };
    let px = px.fit(max_px).ok()?;
    let gray = px.is_gray();
    let data = image_conv::encode_jpg(&px, quality, None, true).ok()?;
    if data.len() as f64 > stream.content.len() as f64 * 0.92 {
        return None;
    }
    Some((px.w, px.h, gray, data))
}

/// Make a PDF smaller: shrink its pictures, drop dead weight, pack tightly.
pub fn compress(input: &Path, opts: &Options, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Converted> {
    let level = if opts.compress == Level::Off { Level::Balanced } else { opts.compress };
    let original = std::fs::read(input).map_err(|e| crate::util::friendly_io(&e, input))?;
    let bytes = rebuild(&original, level, cancel, progress)?;
    if bytes.len() >= original.len() {
        return Ok(Converted { output: None, note: Some("Already as small as it gets".into()) });
    }
    save_checked(input, &bytes, opts)
}

/// Compress a PDF so it is at most `budget` bytes, using the gentlest
/// setting that gets there.
pub fn fit_bytes(input: &Path, budget: u64, opts: &Options, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Converted> {
    let original = std::fs::read(input).map_err(|e| crate::util::friendly_io(&e, input))?;
    let mut smallest = original.len();
    for (i, level) in [Level::Light, Level::Balanced, Level::Max].into_iter().enumerate() {
        let part = |f: f32| progress((i as f32 + f) / 3.0);
        let bytes = rebuild(&original, level, cancel, &part)?;
        smallest = smallest.min(bytes.len());
        if bytes.len() as u64 <= budget {
            return save_checked(input, &bytes, opts);
        }
    }
    bail!(
        "This PDF cannot be made that small (the smallest it gets is {})",
        crate::util::human_size(smallest as u64)
    )
}

/// A smaller copy of the PDF, as bytes.
fn rebuild(original: &[u8], level: Level, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(original).map_err(|_| anyhow!("This PDF is damaged or not really a PDF"))?;
    if doc.is_encrypted() {
        doc.decrypt("")
            .map_err(|_| anyhow!("This PDF is password-protected. Remove the password first."))?;
    }
    let (max_px, quality) = level.pick((2400, 82), (2400, 82), (1600, 72), (1100, 58));
    let lossy_flate = level != Level::Light;

    let ids: Vec<lopdf::ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| matches!(o, Object::Stream(s) if name_is(&s.dict, b"Subtype", b"Image")))
        .map(|(id, _)| *id)
        .collect();
    let total = ids.len().max(1);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let replacements: Vec<(lopdf::ObjectId, (u32, u32, bool, Vec<u8>))> = ids
        .par_iter()
        .filter_map(|id| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let res = match doc.objects.get(id) {
                Some(Object::Stream(s)) => shrink_picture(s, max_px, quality, lossy_flate),
                _ => None,
            };
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(d as f32 / total as f32 * 0.85);
            res.map(|r| (*id, r))
        })
        .collect();
    if cancel.load(Ordering::Relaxed) {
        bail!("Cancelled");
    }
    for (id, (w, h, gray, data)) in replacements {
        if let Some(Object::Stream(s)) = doc.objects.get_mut(&id) {
            s.dict.set("Width", w as i64);
            s.dict.set("Height", h as i64);
            s.dict.set("Filter", "DCTDecode");
            s.dict.remove(b"DecodeParms");
            // A grey picture re-saved as grey must say so; colour ones keep
            // whatever colour space (and profile) they had.
            let was_gray = name_is(&s.dict, b"ColorSpace", b"DeviceGray");
            if gray && !was_gray {
                s.dict.set("ColorSpace", "DeviceGray");
            } else if !gray && was_gray {
                s.dict.set("ColorSpace", "DeviceRGB");
            }
            s.set_content(data);
            s.allows_compression = false;
        }
    }
    doc.prune_objects();
    doc.delete_zero_length_streams();
    doc.compress();
    let mut bytes = Vec::new();
    let save_opts = lopdf::SaveOptions::builder()
        .use_object_streams(true)
        .use_xref_streams(true)
        .build();
    doc.save_with_options(&mut bytes, save_opts)
        .context("Could not rebuild the PDF")?;
    progress(0.92);
    Ok(bytes)
}

/// Write a rebuilt PDF, but never hand back one we cannot open ourselves.
fn save_checked(input: &Path, bytes: &[u8], opts: &Options) -> Result<Converted> {
    let out = output_path(input, opts.out_dir.as_deref(), "-compressed", "pdf");
    let tmp = temp_sibling(&out);
    std::fs::write(&tmp, bytes).map_err(|e| anyhow!("Could not write the result: {e}"))?;
    let check = (|| -> Result<bool> {
        let pdfium = pdfium()?;
        let before = open(&pdfium, input)?.pages().len();
        let after = open(&pdfium, &tmp)?.pages().len();
        Ok(before == after && after > 0)
    })();
    if !matches!(check, Ok(true)) {
        let _ = std::fs::remove_file(&tmp);
        bail!("This PDF could not be compressed safely, so it was left alone");
    }
    std::fs::rename(&tmp, &out).map_err(|e| anyhow!("Could not save the result: {e}"))?;
    Ok(Converted { output: Some(out), note: None })
}
