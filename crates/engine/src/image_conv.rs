//! Still images: decode anything, resize, encode well.

use crate::catalog::{canonical, ext_of};
use crate::util::{ffmpeg_path, quiet_command, write_atomic};
use crate::{Level, Options};
use anyhow::{anyhow, bail, Context, Result};
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::borrow::Cow;
use std::io::Cursor;
use std::path::{Path, PathBuf};

pub fn jpg_quality(l: Level) -> u8 {
    l.pick(92, 85, 76, 60)
}
pub fn webp_quality(l: Level) -> f32 {
    l.pick(90.0, 82.0, 74.0, 55.0)
}
pub fn avif_quality(l: Level) -> f32 {
    l.pick(80.0, 70.0, 60.0, 45.0)
}

/// 8-bit pixels, RGBA when `alpha` is set and RGB otherwise.
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub alpha: bool,
    pub data: Vec<u8>,
}

impl Pixels {
    pub fn from_dynamic(img: DynamicImage) -> Pixels {
        if img.color().has_alpha() {
            let rgba = img.into_rgba8();
            let (w, h) = rgba.dimensions();
            let data = rgba.into_raw();
            // Plenty of "transparent" PNGs are fully opaque. Dropping the unused
            // channel makes every encoder faster and the files smaller.
            if data.chunks_exact(4).all(|p| p[3] == 255) {
                let mut rgb = Vec::with_capacity((w * h * 3) as usize);
                for p in data.chunks_exact(4) {
                    rgb.extend_from_slice(&p[..3]);
                }
                Pixels { w, h, alpha: false, data: rgb }
            } else {
                Pixels { w, h, alpha: true, data }
            }
        } else {
            let rgb = img.into_rgb8();
            let (w, h) = rgb.dimensions();
            Pixels { w, h, alpha: false, data: rgb.into_raw() }
        }
    }

    /// RGB, with any transparency flattened onto white (what JPG, BMP and PDF need).
    pub fn rgb_on_white(&self) -> Cow<'_, [u8]> {
        if !self.alpha {
            return Cow::Borrowed(&self.data);
        }
        let mut out = Vec::with_capacity((self.w * self.h * 3) as usize);
        for p in self.data.chunks_exact(4) {
            let a = p[3] as u32;
            let inv = 255 - a;
            out.push(((p[0] as u32 * a + 255 * inv + 127) / 255) as u8);
            out.push(((p[1] as u32 * a + 255 * inv + 127) / 255) as u8);
            out.push(((p[2] as u32 * a + 255 * inv + 127) / 255) as u8);
        }
        Cow::Owned(out)
    }

    pub fn rgba(&self) -> Cow<'_, [u8]> {
        if self.alpha {
            return Cow::Borrowed(&self.data);
        }
        let mut out = Vec::with_capacity((self.w * self.h * 4) as usize);
        for p in self.data.chunks_exact(3) {
            out.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
        Cow::Owned(out)
    }

    pub fn is_gray(&self) -> bool {
        let step = if self.alpha { 4 } else { 3 };
        self.data.chunks_exact(step).all(|p| p[0] == p[1] && p[1] == p[2])
    }

    /// Shrink so the longest edge is at most `max`. Never enlarges.
    pub fn fit(self, max: u32) -> Result<Pixels> {
        let longest = self.w.max(self.h);
        if max == 0 || longest <= max {
            return Ok(self);
        }
        let scale = max as f64 / longest as f64;
        let nw = ((self.w as f64 * scale).round() as u32).max(1);
        let nh = ((self.h as f64 * scale).round() as u32).max(1);
        self.resize_exact(nw, nh)
    }

    pub fn resize_exact(&self, nw: u32, nh: u32) -> Result<Pixels> {
        use fast_image_resize as fr;
        let pt = if self.alpha { fr::PixelType::U8x4 } else { fr::PixelType::U8x3 };
        let src = fr::images::ImageRef::new(self.w, self.h, &self.data, pt)
            .map_err(|e| anyhow!("resize: {e}"))?;
        let mut dst = fr::images::Image::new(nw, nh, pt);
        let mut resizer = fr::Resizer::new();
        let opts = fr::ResizeOptions::new()
            .resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::Lanczos3));
        resizer.resize(&src, &mut dst, &opts).map_err(|e| anyhow!("resize: {e}"))?;
        Ok(Pixels { w: nw, h: nh, alpha: self.alpha, data: dst.into_vec() })
    }
}

pub struct Loaded {
    pub px: Pixels,
    pub icc: Option<Vec<u8>>,
}

pub fn is_jpeg_bytes(b: &[u8]) -> bool {
    b.len() > 3 && b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF
}

/// Decode any supported still image, upright, as 8-bit pixels.
/// `want_max` lets vector art render straight at the size that is needed.
pub fn load(path: &Path, want_max: Option<u32>) -> Result<Loaded> {
    let bytes = std::fs::read(path).map_err(|e| crate::util::friendly_io(&e, path))?;
    load_bytes(&bytes, path, want_max)
}

pub fn load_bytes(bytes: &[u8], path: &Path, want_max: Option<u32>) -> Result<Loaded> {
    let ext = ext_of(path);
    if ext == "svg" || looks_like_svg(bytes) {
        return load_svg(bytes, path, want_max);
    }
    let native = (|| -> Result<Loaded> {
        let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        if reader.format().is_none() {
            bail!("unknown format");
        }
        reader.no_limits();
        let mut decoder = reader.into_decoder()?;
        let orientation = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let icc = decoder.icc_profile().ok().flatten();
        let mut img = DynamicImage::from_decoder(decoder)?;
        img.apply_orientation(orientation);
        Ok(Loaded { px: Pixels::from_dynamic(img), icc })
    })();
    match native {
        Ok(l) => Ok(l),
        // HEIC, AVIF and anything exotic: FFmpeg reads nearly everything.
        Err(first) => load_via_ffmpeg(path).map_err(|second| {
            if matches!(ext.as_str(), "heic" | "heif" | "avif") {
                second
            } else {
                anyhow!("This image could not be read ({first})")
            }
        }),
    }
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let s = String::from_utf8_lossy(head);
    let s = s.trim_start_matches('\u{feff}').trim_start();
    s.starts_with("<svg") || (s.starts_with("<?xml") && s.contains("<svg"))
}

fn load_svg(bytes: &[u8], path: &Path, want_max: Option<u32>) -> Result<Loaded> {
    use resvg::{tiny_skia, usvg};
    let mut opt = usvg::Options::default();
    opt.resources_dir = path.parent().map(Path::to_path_buf);
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_data(bytes, &opt).context("This SVG could not be read")?;
    let size = tree.size();
    let (sw, sh) = (size.width() as f64, size.height() as f64);
    let longest = sw.max(sh).max(1.0);
    // Vector art has no real pixel size: render small icons up to something
    // useful, and never produce an absurd canvas.
    let target = match want_max {
        Some(m) => m as f64,
        None => longest.clamp(1024.0, 8192.0),
    };
    let scale = target / longest;
    let w = ((sw * scale).round() as u32).max(1);
    let h = ((sh * scale).round() as u32).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow!("SVG is too large"))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale as f32, scale as f32),
        &mut pixmap.as_mut(),
    );
    // tiny-skia stores premultiplied alpha.
    let mut data = pixmap.take();
    for p in data.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a != 0 && a != 255 {
            p[0] = ((p[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            p[1] = ((p[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            p[2] = ((p[2] as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
    let img = image::RgbaImage::from_raw(w, h, data).ok_or_else(|| anyhow!("SVG render failed"))?;
    Ok(Loaded { px: Pixels::from_dynamic(DynamicImage::ImageRgba8(img)), icc: None })
}

fn load_via_ffmpeg(path: &Path) -> Result<Loaded> {
    let ff = ffmpeg_path()?;
    let out = quiet_command(ff)
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-frames:v", "1", "-pix_fmt", "rgba", "-f", "image2pipe", "-c:v", "png",
            "-compression_level", "1", "-",
        ])
        .output()
        .context("FFmpeg could not start")?;
    if out.stdout.is_empty() {
        let msg = String::from_utf8_lossy(&out.stderr);
        let last = msg.lines().last().unwrap_or("unknown error").trim().to_string();
        bail!("This image could not be read ({last})");
    }
    let img = image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png)
        .context("This image could not be read")?;
    Ok(Loaded { px: Pixels::from_dynamic(img), icc: None })
}

// ---------------------------------------------------------------- encoders

pub fn encode_jpg(px: &Pixels, quality: u8, icc: Option<&[u8]>, small: bool) -> Result<Vec<u8>> {
    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
    if px.w > 65535 || px.h > 65535 {
        bail!("JPG cannot be larger than 65,535 pixels on a side. Use Resize to shrink it.");
    }
    let mut out = Vec::with_capacity((px.w * px.h / 4) as usize);
    let mut enc = Encoder::new(&mut out, quality);
    // Full colour detail at high quality; 4:2:0 is invisible below that and
    // saves a lot.
    enc.set_sampling_factor(if quality >= 90 { SamplingFactor::R_4_4_4 } else { SamplingFactor::R_4_2_0 });
    enc.set_optimized_huffman_tables(true);
    // Progressive is smaller but slower to write: worth it only when the
    // point is a small file.
    enc.set_progressive(small);
    if let Some(icc) = icc {
        let _ = enc.add_icc_profile(icc);
    }
    if px.is_gray() {
        let step = if px.alpha { 4 } else { 3 };
        let rgb = px.rgb_on_white();
        let gray: Vec<u8> = if px.alpha {
            rgb.chunks_exact(3).map(|p| p[0]).collect()
        } else {
            px.data.chunks_exact(step).map(|p| p[0]).collect()
        };
        enc.encode(&gray, px.w as u16, px.h as u16, ColorType::Luma)
            .map_err(|e| anyhow!("JPG encoding failed: {e}"))?;
    } else {
        enc.encode(&px.rgb_on_white(), px.w as u16, px.h as u16, ColorType::Rgb)
            .map_err(|e| anyhow!("JPG encoding failed: {e}"))?;
    }
    Ok(out)
}

pub fn encode_png(px: &Pixels, level: Level, icc: Option<&[u8]>) -> Result<Vec<u8>> {
    match level {
        Level::Off => {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            use image::ImageEncoder;
            let mut out = Vec::new();
            let mut enc = PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive);
            if let Some(icc) = icc {
                let _ = enc.set_icc_profile(icc.to_vec());
            }
            let ct = if px.alpha { image::ExtendedColorType::Rgba8 } else { image::ExtendedColorType::Rgb8 };
            enc.write_image(&px.data, px.w, px.h, ct)?;
            Ok(out)
        }
        Level::Light => png_lossless_small(px, 2),
        Level::Balanced | Level::Max => {
            match png_quantized(px, if level == Level::Max { 70 } else { 92 }) {
                Ok(v) => Ok(v),
                Err(_) => png_lossless_small(px, 2),
            }
        }
    }
}

fn png_lossless_small(px: &Pixels, preset: u8) -> Result<Vec<u8>> {
    let ct = if px.alpha { oxipng::ColorType::RGBA } else { oxipng::ColorType::RGB { transparent_color: None } };
    let raw = oxipng::RawImage::new(px.w, px.h, ct, oxipng::BitDepth::Eight, px.data.clone())
        .map_err(|e| anyhow!("PNG encoding failed: {e}"))?;
    let opts = oxipng::Options::from_preset(preset);
    raw.create_optimized_png(&opts).map_err(|e| anyhow!("PNG encoding failed: {e}"))
}

/// The TinyPNG trick: pick the best 256 colours, dither, then pack tightly.
fn png_quantized(px: &Pixels, max_quality: u8) -> Result<Vec<u8>> {
    let rgba = px.rgba();
    let pixels: Vec<imagequant::RGBA> = rgba
        .chunks_exact(4)
        .map(|p| imagequant::RGBA::new(p[0], p[1], p[2], p[3]))
        .collect();
    let mut attr = imagequant::new();
    attr.set_quality(0, max_quality).map_err(|e| anyhow!("{e}"))?;
    attr.set_speed(if (px.w as u64 * px.h as u64) > 4_000_000 { 6 } else { 4 })
        .map_err(|e| anyhow!("{e}"))?;
    let mut img = attr
        .new_image(pixels, px.w as usize, px.h as usize, 0.0)
        .map_err(|e| anyhow!("{e}"))?;
    let mut res = attr.quantize(&mut img).map_err(|e| anyhow!("{e}"))?;
    res.set_dithering_level(1.0).map_err(|e| anyhow!("{e}"))?;
    let (palette, indices) = res.remapped(&mut img).map_err(|e| anyhow!("{e}"))?;
    let palette: Vec<oxipng::RGBA8> = palette
        .iter()
        .map(|c| oxipng::RGBA8::new(c.r, c.g, c.b, c.a))
        .collect();
    let raw = oxipng::RawImage::new(
        px.w,
        px.h,
        oxipng::ColorType::Indexed { palette },
        oxipng::BitDepth::Eight,
        indices,
    )
    .map_err(|e| anyhow!("{e}"))?;
    let opts = oxipng::Options::from_preset(2);
    raw.create_optimized_png(&opts).map_err(|e| anyhow!("{e}"))
}

pub fn encode_webp(px: &Pixels, quality: f32) -> Result<Vec<u8>> {
    let enc = if px.alpha {
        webp::Encoder::from_rgba(&px.data, px.w, px.h)
    } else {
        webp::Encoder::from_rgb(&px.data, px.w, px.h)
    };
    let mem = enc
        .encode_simple(false, quality)
        .map_err(|e| anyhow!("WebP encoding failed: {e:?}"))?;
    Ok(mem.to_vec())
}

pub fn encode_avif(px: &Pixels, quality: f32, level: Level) -> Result<Vec<u8>> {
    // Opaque pictures go through libaom (hand-tuned assembly, roughly ten
    // times faster). Transparent ones use the pure-Rust encoder, which
    // handles alpha properly.
    if !px.alpha {
        if let Ok(v) = encode_avif_libaom(px, level.pick(18, 24, 30, 38), matches!(level, Level::Off | Level::Light)) {
            return Ok(v);
        }
    }
    use rgb::FromSlice;
    let enc = ravif::Encoder::new()
        .with_quality(quality)
        .with_alpha_quality(quality.max(70.0))
        .with_speed(level.pick(8, 8, 7, 7));
    let res = if px.alpha {
        enc.encode_rgba(ravif::Img::new(px.data.as_rgba(), px.w as usize, px.h as usize))
    } else {
        enc.encode_rgb(ravif::Img::new(px.data.as_rgb(), px.w as usize, px.h as usize))
    }
    .map_err(|e| anyhow!("AVIF encoding failed: {e}"))?;
    Ok(res.avif_file)
}

fn encode_avif_libaom(px: &Pixels, crf: u32, full_chroma: bool) -> Result<Vec<u8>> {
    use std::io::Write;
    use std::process::Stdio;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("morph-{}-{n}.avif", std::process::id()));
    // Full colour detail when quality matters most, 4:2:0 when size does.
    let fmt = if full_chroma { "yuv444p" } else { "yuv420p" };
    let vf = format!("scale=out_color_matrix=bt709:out_range=full,format={fmt}");
    let mut child = quiet_command(ffmpeg_path()?)
        .args(["-v", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s"])
        .arg(format!("{}x{}", px.w, px.h))
        .args(["-i", "pipe:0", "-vf", &vf, "-frames:v", "1", "-c:v", "libaom-av1", "-still-picture", "1"])
        .args(["-usage", "allintra", "-cpu-used", "7", "-row-mt", "1", "-crf", &crf.to_string()])
        .args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "iec61966-2-1", "-color_range", "pc"])
        .arg(&tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    {
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(&px.data);
    }
    let status = child.wait()?;
    let data = std::fs::read(&tmp);
    let _ = std::fs::remove_file(&tmp);
    match (status.success(), data) {
        (true, Ok(d)) if d.len() > 100 => Ok(d),
        _ => bail!("AVIF encoding failed"),
    }
}
fn encode_with_image(px: &Pixels, fmt: image::ImageFormat) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    let ct = if px.alpha { image::ExtendedColorType::Rgba8 } else { image::ExtendedColorType::Rgb8 };
    image::write_buffer_with_format(&mut out, &px.data, px.w, px.h, ct, fmt)?;
    Ok(out.into_inner())
}

pub fn encode_gif(px: &Pixels) -> Result<Vec<u8>> {
    use image::codecs::gif::GifEncoder;
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 8);
        enc.encode(&px.rgba(), px.w, px.h, image::ExtendedColorType::Rgba8)?;
    }
    Ok(out)
}

pub fn encode_bmp(px: &Pixels) -> Result<Vec<u8>> {
    let flat = Pixels { w: px.w, h: px.h, alpha: false, data: px.rgb_on_white().into_owned() };
    encode_with_image(&flat, image::ImageFormat::Bmp)
}

pub fn encode_tiff(px: &Pixels) -> Result<Vec<u8>> {
    use tiff::encoder::{colortype, Compression, TiffEncoder};
    let mut out = Cursor::new(Vec::new());
    {
        let mut enc = TiffEncoder::new(&mut out)
            .map_err(|e| anyhow!("TIFF encoding failed: {e}"))?
            .with_compression(Compression::Lzw);
        if px.alpha {
            enc.write_image::<colortype::RGBA8>(px.w, px.h, &px.data)
        } else {
            enc.write_image::<colortype::RGB8>(px.w, px.h, &px.data)
        }
        .map_err(|e| anyhow!("TIFF encoding failed: {e}"))?;
    }
    Ok(out.into_inner())
}

/// A proper multi-size Windows icon, padded to a square so nothing is squashed.
pub fn encode_ico(px: &Pixels) -> Result<Vec<u8>> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    let side = px.w.max(px.h);
    let rgba = px.rgba();
    let mut square = vec![0u8; (side * side * 4) as usize];
    let (ox, oy) = ((side - px.w) / 2, (side - px.h) / 2);
    for y in 0..px.h {
        let src = &rgba[(y * px.w * 4) as usize..((y + 1) * px.w * 4) as usize];
        let at = (((y + oy) * side + ox) * 4) as usize;
        square[at..at + src.len()].copy_from_slice(src);
    }
    let mut frames = Vec::new();
    let mut sizes: Vec<u32> = [256u32, 128, 64, 48, 32, 24, 16].into_iter().filter(|s| *s <= side.max(16)).collect();
    if sizes.is_empty() {
        sizes.push(16);
    }
    for s in sizes {
        let base = Pixels { w: side, h: side, alpha: true, data: square.clone() };
        let scaled = if s == side { base } else { base.resize_exact(s, s)? };
        frames.push(IcoFrame::as_png(&scaled.data, s, s, image::ExtendedColorType::Rgba8)?);
    }
    let mut out = Vec::new();
    IcoEncoder::new(&mut out).encode_images(&frames)?;
    Ok(out)
}

pub fn encode(px: &Pixels, target: &str, level: Level, icc: Option<&[u8]>) -> Result<Vec<u8>> {
    match target {
        "jpg" => encode_jpg(px, jpg_quality(level), icc, level != Level::Off),
        "png" => encode_png(px, level, icc),
        "webp" => encode_webp(px, webp_quality(level)),
        "avif" => encode_avif(px, avif_quality(level), level),
        "gif" => encode_gif(px),
        "bmp" => encode_bmp(px),
        "tiff" => encode_tiff(px),
        "ico" => encode_ico(px),
        other => bail!("Images cannot be converted to {other}"),
    }
}

/// Hard limits of each format, so an oversized picture is shrunk to fit
/// instead of failing.
fn format_max_dim(target: &str) -> Option<u32> {
    match target {
        "webp" => Some(16383),
        "jpg" => Some(65535),
        "gif" => Some(65535),
        "avif" => Some(16384),
        _ => None,
    }
}

pub struct Converted {
    /// `None` when nothing was written (see `note`).
    pub output: Option<PathBuf>,
    pub note: Option<String>,
}

/// Convert one image file. `target` is a canonical format id.
pub fn convert(input: &Path, target: &str, opts: &Options) -> Result<Converted> {
    let src_ext = ext_of(input);
    let same_format = canonical(&src_ext) == target;
    let suffix = if same_format && src_ext == target {
        if opts.compress != Level::Off {
            "-compressed"
        } else if opts.max_dim.is_some() {
            "-resized"
        } else {
            ""
        }
    } else if same_format && opts.keeps_format() {
        "-compressed"
    } else {
        ""
    };

    let bytes = std::fs::read(input).map_err(|e| crate::util::friendly_io(&e, input))?;

    // jfif/jpeg -> jpg with nothing else asked for is a rename, not a re-encode:
    // instant and bit-for-bit lossless.
    if target == "jpg" && opts.compress == Level::Off && opts.max_dim.is_none() && is_jpeg_bytes(&bytes) {
        let out = crate::util::output_path(input, opts.out_dir.as_deref(), suffix, "jpg");
        write_atomic(&out, &bytes)?;
        return Ok(Converted { output: Some(out), note: None });
    }

    let loaded = load_bytes(&bytes, input, if src_ext == "svg" { opts.max_dim } else { None })?;
    let mut px = loaded.px;
    if let Some(max) = opts.max_dim {
        px = px.fit(max)?;
    }
    if let Some(limit) = format_max_dim(target) {
        px = px.fit(limit)?;
    }
    let data = encode(&px, target, opts.compress, loaded.icc.as_deref())?;

    // Compressing a file that is already tight can make it bigger. Say so
    // instead of handing back a worse copy.
    if same_format && opts.max_dim.is_none() && data.len() as u64 >= bytes.len() as u64 {
        return Ok(Converted { output: None, note: Some("Already as small as it gets".into()) });
    }

    let out = crate::util::output_path(input, opts.out_dir.as_deref(), suffix, target);
    write_atomic(&out, &data)?;
    Ok(Converted { output: Some(out), note: None })
}

/// True for GIFs with more than one frame.
pub fn is_animated_gif(path: &Path) -> bool {
    use image::AnimationDecoder;
    let Ok(file) = std::fs::File::open(path) else { return false };
    let Ok(dec) = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(file)) else {
        return false;
    };
    dec.into_frames().take(2).filter(|f| f.is_ok()).count() > 1
}

// ------------------------------------------------------- fit under a size

/// Encode at an explicit quality from 1 (smallest) to 100 (best).
pub fn encode_at(px: &Pixels, target: &str, q: u8, icc: Option<&[u8]>) -> Result<Vec<u8>> {
    match target {
        "jpg" => encode_jpg(px, q.clamp(1, 100), icc, true),
        "webp" => encode_webp(px, q as f32),
        "avif" => {
            if !px.alpha {
                let crf = (63.0 - q as f32 * 0.55).round().clamp(8.0, 58.0) as u32;
                if let Ok(v) = encode_avif_libaom(px, crf, q >= 80) {
                    return Ok(v);
                }
            }
            use rgb::FromSlice;
            let enc = ravif::Encoder::new().with_quality(q as f32).with_alpha_quality((q as f32).max(60.0)).with_speed(8);
            let res = if px.alpha {
                enc.encode_rgba(ravif::Img::new(px.data.as_rgba(), px.w as usize, px.h as usize))
            } else {
                enc.encode_rgb(ravif::Img::new(px.data.as_rgb(), px.w as usize, px.h as usize))
            }
            .map_err(|e| anyhow!("AVIF encoding failed: {e}"))?;
            Ok(res.avif_file)
        }
        other => bail!("{other} cannot be compressed to a size"),
    }
}

enum Attempt {
    Fits(Vec<u8>),
    /// Even the smallest setting was this many bytes.
    Smallest(usize),
}

/// The best quality whose file is no larger than `budget`.
fn lossy_under(px: &Pixels, target: &str, budget: u64, icc: Option<&[u8]>) -> Result<Attempt> {
    let (lo, hi) = (28u8, 92u8);
    let top = encode_at(px, target, hi, icc)?;
    if top.len() as u64 <= budget {
        return Ok(Attempt::Fits(top));
    }
    let floor = encode_at(px, target, lo, icc)?;
    if floor.len() as u64 > budget {
        return Ok(Attempt::Smallest(floor.len()));
    }
    let (mut a, mut b, mut best) = (lo, hi, floor);
    while b - a > 3 {
        let mid = a + (b - a) / 2;
        let data = encode_at(px, target, mid, icc)?;
        if data.len() as u64 <= budget {
            a = mid;
            best = data;
        } else {
            b = mid;
        }
    }
    Ok(Attempt::Fits(best))
}

fn png_under(px: &Pixels, budget: u64) -> Result<Attempt> {
    let mut smallest = usize::MAX;
    if let Ok(d) = png_lossless_small(px, 2) {
        if d.len() as u64 <= budget {
            return Ok(Attempt::Fits(d));
        }
        smallest = smallest.min(d.len());
    }
    for q in [92u8, 70, 45] {
        if let Ok(d) = png_quantized(px, q) {
            if d.len() as u64 <= budget {
                return Ok(Attempt::Fits(d));
            }
            smallest = smallest.min(d.len());
        }
    }
    if smallest == usize::MAX {
        bail!("PNG encoding failed");
    }
    Ok(Attempt::Smallest(smallest))
}

/// Compress an image so the result is at most `budget` bytes, keeping as much
/// quality as fits. Quality is lowered first; only if that is not enough is
/// the picture made smaller in pixels.
pub fn fit_bytes(input: &Path, target: &str, budget: u64, opts: &Options) -> Result<Converted> {
    let src_ext = ext_of(input);
    let bytes = std::fs::read(input).map_err(|e| crate::util::friendly_io(&e, input))?;
    let loaded = load_bytes(&bytes, input, None)?;
    let mut base = loaded.px;
    if let Some(max) = opts.max_dim {
        base = base.fit(max)?;
    }
    if let Some(limit) = format_max_dim(target) {
        base = base.fit(limit)?;
    }
    let mut scale = 1.0f64;
    let mut result: Option<Vec<u8>> = None;
    for _ in 0..7 {
        let scaled;
        let px = if scale < 0.999 {
            let w = ((base.w as f64 * scale).round() as u32).max(1);
            let h = ((base.h as f64 * scale).round() as u32).max(1);
            scaled = base.resize_exact(w, h)?;
            &scaled
        } else {
            &base
        };
        let attempt = if target == "png" { png_under(px, budget)? } else { lossy_under(px, target, budget, loaded.icc.as_deref())? };
        match attempt {
            Attempt::Fits(data) => {
                result = Some(data);
                break;
            }
            Attempt::Smallest(n) => {
                scale *= ((budget as f64 / n as f64).sqrt() * 0.9).clamp(0.35, 0.92);
                if (base.w.min(base.h) as f64) * scale < 24.0 {
                    break;
                }
            }
        }
    }
    let data = result.ok_or_else(|| anyhow!("This image cannot be made that small"))?;
    let same = canonical(&src_ext) == target;
    let out = crate::util::output_path(input, opts.out_dir.as_deref(), if same { "-compressed" } else { "" }, target);
    write_atomic(&out, &data)?;
    Ok(Converted { output: Some(out), note: None })
}