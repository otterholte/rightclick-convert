//! Remove Metadata: camera details, location, dates, comments, thumbnails
//! and anything appended after the picture are taken out. For JPEG, PNG,
//! WebP and GIF the picture data itself is copied byte for byte, so there
//! is no quality loss at all.

use crate::catalog::{canonical, ext_of};
use crate::image_conv::{self, Converted};
use crate::util::{human_size, output_path, write_atomic};
use crate::{Level, Options};
use anyhow::{bail, Result};
use std::path::Path;

pub struct Stripped {
    pub data: Vec<u8>,
    /// Kinds of metadata that were found and removed ("EXIF", "XMP"...).
    pub removed: Vec<&'static str>,
}

fn note_once(list: &mut Vec<&'static str>, what: &'static str) {
    if !list.contains(&what) {
        list.push(what);
    }
}

/// The Orientation value (1..8) in a TIFF-structured EXIF block.
pub fn exif_orientation(tiff: &[u8]) -> Option<u16> {
    if tiff.len() < 14 {
        return None;
    }
    let le = match &tiff[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let b = tiff.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let b = tiff.get(o..o + 4)?;
        Some(if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) })
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for i in 0..count.min(512) {
        let entry = ifd + 2 + i * 12;
        if u16_at(entry)? == 0x0112 {
            let v = u16_at(entry + 8)?;
            return (1..=8).contains(&v).then_some(v);
        }
    }
    None
}

/// The smallest EXIF block that says only which way up the picture is.
fn orientation_tiff(orientation: u16) -> Vec<u8> {
    let mut t = Vec::with_capacity(26);
    t.extend_from_slice(b"II*\0");
    t.extend_from_slice(&8u32.to_le_bytes());
    t.extend_from_slice(&1u16.to_le_bytes());
    t.extend_from_slice(&0x0112u16.to_le_bytes());
    t.extend_from_slice(&3u16.to_le_bytes());
    t.extend_from_slice(&1u32.to_le_bytes());
    t.extend_from_slice(&orientation.to_le_bytes());
    t.extend_from_slice(&[0, 0]);
    t.extend_from_slice(&0u32.to_le_bytes());
    t
}

pub fn strip_jpeg(src: &[u8]) -> Result<Stripped> {
    if !image_conv::is_jpeg_bytes(src) {
        bail!("This is not a JPEG picture");
    }
    let mut removed = Vec::new();
    let mut kept: Vec<&[u8]> = Vec::new();
    let mut orientation = None;
    let mut i = 2usize;
    // Header segments, up to the first scan.
    loop {
        if i + 4 > src.len() {
            bail!("The JPEG file is cut short");
        }
        if src[i] != 0xFF {
            bail!("The JPEG file is damaged");
        }
        // Fill bytes before a marker are allowed.
        if src[i + 1] == 0xFF {
            i += 1;
            continue;
        }
        let marker = src[i + 1];
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([src[i + 2], src[i + 3]]) as usize;
        if len < 2 || i + 2 + len > src.len() {
            bail!("The JPEG file is damaged");
        }
        let seg = &src[i..i + 2 + len];
        let body = &seg[4..];
        if marker == 0xDA {
            break;
        }
        let keep = match marker {
            0xE0 => {
                // JFIF stays; a JFXX block is a thumbnail.
                let jfif = body.starts_with(b"JFIF\0");
                if !jfif {
                    note_once(&mut removed, "thumbnail");
                }
                jfif
            }
            0xE1 => {
                if body.starts_with(b"Exif\0\0") {
                    orientation = orientation.or(exif_orientation(&body[6..]));
                    note_once(&mut removed, "EXIF");
                } else {
                    note_once(&mut removed, "XMP");
                }
                false
            }
            0xE2 => {
                let icc = body.starts_with(b"ICC_PROFILE\0");
                if !icc {
                    note_once(&mut removed, "extra pictures");
                }
                icc
            }
            // Adobe's colour marker changes how the picture decodes.
            0xEE => body.starts_with(b"Adobe"),
            0xED => {
                note_once(&mut removed, "IPTC");
                false
            }
            0xE3..=0xEF => {
                note_once(&mut removed, "app data");
                false
            }
            0xFE => {
                note_once(&mut removed, "comment");
                false
            }
            _ => true,
        };
        if keep {
            kept.push(seg);
        }
        i += 2 + len;
    }
    // The scans: copy up to and including the end-of-image marker, and
    // drop whatever follows (previews, depth maps, a motion-photo video).
    let scan_start = i;
    let mut j = i;
    let end = loop {
        if j + 4 > src.len() {
            break src.len();
        }
        // A segment (the scan header, or tables between progressive scans).
        let len = u16::from_be_bytes([src[j + 2], src[j + 3]]) as usize;
        j += 2 + len;
        // Entropy-coded data up to the next real marker.
        let mut found = None;
        while j + 1 < src.len() {
            if src[j] == 0xFF {
                let m = src[j + 1];
                if m == 0x00 || (0xD0..=0xD7).contains(&m) || m == 0xFF {
                    j += if m == 0xFF { 1 } else { 2 };
                    continue;
                }
                found = Some(m);
                break;
            }
            j += 1;
        }
        match found {
            Some(0xD9) => break j + 2,
            Some(_) => continue,
            None => break src.len(),
        }
    };
    if end < src.len() && src.len() - end > 16 {
        note_once(&mut removed, "appended data");
    }
    let mut out = Vec::with_capacity(end);
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut wrote_exif = false;
    let write_exif = |out: &mut Vec<u8>| {
        if let Some(o) = orientation.filter(|o| *o != 1) {
            let tiff = orientation_tiff(o);
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
            out.extend_from_slice(b"Exif\0\0");
            out.extend_from_slice(&tiff);
        }
    };
    for seg in kept {
        // The orientation note goes right after JFIF, before everything else.
        if !wrote_exif && seg[1] != 0xE0 {
            write_exif(&mut out);
            wrote_exif = true;
        }
        out.extend_from_slice(seg);
    }
    if !wrote_exif {
        write_exif(&mut out);
    }
    out.extend_from_slice(&src[scan_start..end.min(src.len())]);
    Ok(Stripped { data: out, removed })
}

/// PNG chunks that change how the picture looks. Everything else goes.
const PNG_KEEP: &[&[u8; 4]] = &[
    b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"sBIT", b"bKGD", b"pHYs",
    b"acTL", b"fcTL", b"fdAT", b"cICP", b"mDCV", b"cLLI",
];

pub fn strip_png(src: &[u8]) -> Result<Stripped> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !src.starts_with(SIG) {
        bail!("This is not a PNG picture");
    }
    let mut out = Vec::with_capacity(src.len());
    out.extend_from_slice(SIG);
    let mut removed = Vec::new();
    let mut i = SIG.len();
    let mut ended = false;
    while i + 12 <= src.len() {
        let len = u32::from_be_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]]) as usize;
        let kind: &[u8; 4] = src[i + 4..i + 8].try_into().unwrap();
        let total = len.checked_add(12).filter(|t| i + t <= src.len());
        let Some(total) = total else { bail!("The PNG file is damaged") };
        if PNG_KEEP.contains(&kind) {
            out.extend_from_slice(&src[i..i + total]);
        } else {
            note_once(
                &mut removed,
                match kind {
                    b"eXIf" => "EXIF",
                    b"tEXt" | b"zTXt" | b"iTXt" => "text",
                    b"tIME" => "date",
                    _ => "app data",
                },
            );
        }
        i += total;
        if kind == b"IEND" {
            ended = true;
            break;
        }
    }
    if !ended {
        bail!("The PNG file is cut short");
    }
    if src.len() - i > 16 {
        note_once(&mut removed, "appended data");
    }
    Ok(Stripped { data: out, removed })
}

pub fn strip_webp(src: &[u8]) -> Result<Stripped> {
    if src.len() < 20 || &src[..4] != b"RIFF" || &src[8..12] != b"WEBP" {
        bail!("This is not a WebP picture");
    }
    let riff_end = (8 + u32::from_le_bytes([src[4], src[5], src[6], src[7]]) as usize).min(src.len());
    let mut removed = Vec::new();
    let mut chunks: Vec<(&[u8], &[u8])> = Vec::new();
    let mut orientation = None;
    let mut i = 12usize;
    while i + 8 <= riff_end {
        let kind = &src[i..i + 4];
        let len = u32::from_le_bytes([src[i + 4], src[i + 5], src[i + 6], src[i + 7]]) as usize;
        let Some(end) = (i + 8).checked_add(len).filter(|e| *e <= riff_end) else { bail!("The WebP file is damaged") };
        let body = &src[i + 8..end];
        match kind {
            b"EXIF" => {
                let tiff = body.strip_prefix(b"Exif\0\0").unwrap_or(body);
                orientation = orientation.or(exif_orientation(tiff));
                note_once(&mut removed, "EXIF");
            }
            b"XMP " => note_once(&mut removed, "XMP"),
            b"VP8X" | b"VP8 " | b"VP8L" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP" => chunks.push((kind, body)),
            _ => note_once(&mut removed, "app data"),
        }
        i = end + (len & 1);
    }
    if src.len() > riff_end + 16 {
        note_once(&mut removed, "appended data");
    }
    let keep_exif = orientation.filter(|o| *o != 1);
    let mut out = Vec::with_capacity(src.len());
    out.extend_from_slice(b"RIFF\0\0\0\0WEBP");
    let push = |out: &mut Vec<u8>, kind: &[u8], body: &[u8]| {
        out.extend_from_slice(kind);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() & 1 == 1 {
            out.push(0);
        }
    };
    for (kind, body) in chunks {
        if kind == b"VP8X" && !body.is_empty() {
            // Flags: 0x08 says EXIF follows, 0x04 says XMP follows.
            let mut b = body.to_vec();
            b[0] &= !0x04;
            if keep_exif.is_none() {
                b[0] &= !0x08;
            }
            push(&mut out, kind, &b);
        } else {
            push(&mut out, kind, body);
        }
    }
    if let Some(o) = keep_exif {
        push(&mut out, b"EXIF", &orientation_tiff(o));
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(Stripped { data: out, removed })
}

pub fn strip_gif(src: &[u8]) -> Result<Stripped> {
    if src.len() < 13 || !(src.starts_with(b"GIF87a") || src.starts_with(b"GIF89a")) {
        bail!("This is not a GIF picture");
    }
    let cut = || anyhow::anyhow!("The GIF file is cut short");
    let mut removed = Vec::new();
    let mut out = Vec::with_capacity(src.len());
    let mut i = 13usize;
    if src[10] & 0x80 != 0 {
        i += 3 * (1usize << ((src[10] & 7) + 1));
    }
    out.extend_from_slice(src.get(..i).ok_or_else(cut)?);
    // Skips a run of length-prefixed sub-blocks, returning the index after it.
    let sub_blocks = |mut j: usize| -> Result<usize> {
        loop {
            let n = *src.get(j).ok_or_else(cut)? as usize;
            j += 1 + n;
            if n == 0 {
                return Ok(j);
            }
        }
    };
    loop {
        match *src.get(i).ok_or_else(cut)? {
            0x3B => {
                out.push(0x3B);
                if src.len() - i > 16 {
                    note_once(&mut removed, "appended data");
                }
                break;
            }
            0x2C => {
                let flags = *src.get(i + 9).ok_or_else(cut)?;
                let mut j = i + 10;
                if flags & 0x80 != 0 {
                    j += 3 * (1usize << ((flags & 7) + 1));
                }
                let end = sub_blocks(j + 1)?;
                out.extend_from_slice(src.get(i..end).ok_or_else(cut)?);
                i = end;
            }
            0x21 => {
                let label = *src.get(i + 1).ok_or_else(cut)?;
                let end = sub_blocks(i + 2)?;
                let block = src.get(i..end).ok_or_else(cut)?;
                // Keep timing and transparency, and the loop count.
                let keep = match label {
                    0xF9 => true,
                    0xFF => block.get(3..14).is_some_and(|id| id == b"NETSCAPE2.0" || id == b"ANIMEXTS1.0"),
                    _ => false,
                };
                if keep {
                    out.extend_from_slice(block);
                } else {
                    note_once(&mut removed, if label == 0xFE { "comment" } else { "app data" });
                }
                i = end;
            }
            _ => bail!("The GIF file is damaged"),
        }
    }
    Ok(Stripped { data: out, removed })
}

pub fn strip(input: &Path, opts: &Options) -> Result<Converted> {
    let ext = canonical(&ext_of(input)).to_string();
    let src = std::fs::read(input).map_err(|e| crate::util::friendly_io(&e, input))?;
    // Go by what the file is, not what it is called.
    let kind = if image_conv::is_jpeg_bytes(&src) {
        "jpg"
    } else if src.starts_with(b"\x89PNG") {
        "png"
    } else if src.len() > 12 && &src[..4] == b"RIFF" && &src[8..12] == b"WEBP" {
        "webp"
    } else if src.starts_with(b"GIF8") {
        "gif"
    } else {
        ext.as_str()
    };
    let (stripped, out_ext, lossless) = match kind {
        "jpg" => (strip_jpeg(&src)?, "jpg", true),
        "png" => (strip_png(&src)?, "png", true),
        "webp" => (strip_webp(&src)?, "webp", true),
        "gif" => (strip_gif(&src)?, "gif", true),
        other => {
            // These cannot be cleaned in place: decode and save afresh,
            // which writes nothing but the picture.
            let loaded = image_conv::load_bytes(&src, input, None)?;
            let target = match other {
                "tiff" | "bmp" => other,
                "avif" => "avif",
                _ if loaded.px.alpha => "png",
                _ => "jpg",
            };
            let data = image_conv::encode(&loaded.px, target, Level::Off, loaded.icc.as_deref())?;
            (Stripped { data, removed: Vec::new() }, target, false)
        }
    };
    let out = output_path(input, opts.out_dir.as_deref(), "-no-metadata", out_ext);
    write_atomic(&out, &stripped.data)?;
    let note = if !lossless {
        if canonical(&ext) != out_ext {
            Some(format!("Saved as {}: {} files cannot be rewritten", out_ext.to_uppercase(), ext.to_uppercase()))
        } else {
            Some("Saved afresh without metadata".to_string())
        }
    } else if stripped.removed.is_empty() {
        Some("No metadata was found; this is a clean copy".to_string())
    } else {
        let saved = src.len().saturating_sub(stripped.data.len()) as u64;
        Some(format!("Removed {} ({})", stripped.removed.join(", "), human_size(saved)))
    };
    Ok(Converted { output: Some(out), note })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_conv::Pixels;

    fn picture() -> Pixels {
        let (w, h) = (40u32, 30u32);
        let data = (0..w * h).flat_map(|i| [(i % 251) as u8, (i * 7 % 253) as u8, (i * 13 % 255) as u8]).collect();
        Pixels { w, h, alpha: false, data }
    }

    fn exif_segment(orientation: u16) -> Vec<u8> {
        let mut tiff = orientation_tiff(orientation);
        tiff.extend_from_slice(b"secret GPS 51.5007N 0.1246W");
        let mut seg = vec![0xFF, 0xE1];
        seg.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
        seg.extend_from_slice(b"Exif\0\0");
        seg.extend_from_slice(&tiff);
        seg
    }

    fn has(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn jpeg_loses_metadata_but_not_pixels() {
        let px = picture();
        let clean = image_conv::encode(&px, "jpg", Level::Off, None).unwrap();
        let mut dirty = clean[..2].to_vec();
        dirty.extend_from_slice(&exif_segment(6));
        dirty.extend_from_slice(&[0xFF, 0xFE, 0, 9]);
        dirty.extend_from_slice(b"comment");
        dirty.extend_from_slice(&clean[2..]);
        dirty.extend_from_slice(&vec![0x55; 64]);
        let s = strip_jpeg(&dirty).unwrap();
        assert!(!has(&s.data, b"secret GPS") && !has(&s.data, b"comment"));
        assert!(s.removed.contains(&"EXIF") && s.removed.contains(&"comment") && s.removed.contains(&"appended data"));
        assert_eq!(&s.data[s.data.len() - 2..], &[0xFF, 0xD9]);
        // The orientation survives, and the pixels are identical.
        let seg = s.data.windows(6).position(|w| w == b"Exif\0\0").unwrap();
        assert_eq!(exif_orientation(&s.data[seg + 6..]), Some(6));
        let a = image::load_from_memory(&clean).unwrap().into_rgb8();
        let b = image::load_from_memory(&s.data).unwrap().into_rgb8();
        assert_eq!(a.as_raw(), b.as_raw());
        // A clean file comes back unchanged.
        let again = strip_jpeg(&clean).unwrap();
        assert!(again.removed.is_empty());
        assert_eq!(again.data, clean);
    }

    #[test]
    fn png_loses_text_chunks() {
        let px = picture();
        let clean = image_conv::encode(&px, "png", Level::Off, None).unwrap();
        let iend = clean.len() - 12;
        let mut dirty = clean[..iend].to_vec();
        let body = b"Comment\0taken at home";
        dirty.extend_from_slice(&(body.len() as u32).to_be_bytes());
        dirty.extend_from_slice(b"tEXt");
        dirty.extend_from_slice(body);
        dirty.extend_from_slice(&[0, 0, 0, 0]);
        dirty.extend_from_slice(&clean[iend..]);
        let s = strip_png(&dirty).unwrap();
        assert_eq!(s.removed, vec!["text"]);
        assert_eq!(s.data, clean);
        assert!(strip_png(&dirty[..dirty.len() - 20]).is_err());
    }

    #[test]
    fn webp_loses_exif_and_keeps_orientation() {
        let px = picture();
        let simple = image_conv::encode(&px, "webp", Level::Off, None).unwrap();
        let payload = &simple[12..];
        let mut dirty = b"RIFF\0\0\0\0WEBP".to_vec();
        dirty.extend_from_slice(b"VP8X");
        dirty.extend_from_slice(&10u32.to_le_bytes());
        dirty.push(0x08 | 0x04);
        dirty.extend_from_slice(&[0, 0, 0]);
        dirty.extend_from_slice(&[39, 0, 0, 29, 0, 0]);
        dirty.extend_from_slice(payload);
        let mut tiff = orientation_tiff(8);
        tiff.extend_from_slice(b"secret GPS!");
        dirty.extend_from_slice(b"EXIF");
        dirty.extend_from_slice(&(tiff.len() as u32).to_le_bytes());
        dirty.extend_from_slice(&tiff);
        dirty.push(0);
        dirty.extend_from_slice(b"XMP ");
        dirty.extend_from_slice(&4u32.to_le_bytes());
        dirty.extend_from_slice(b"<x/>");
        let size = (dirty.len() - 8) as u32;
        dirty[4..8].copy_from_slice(&size.to_le_bytes());
        let s = strip_webp(&dirty).unwrap();
        assert!(!has(&s.data, b"secret GPS") && !has(&s.data, b"<x/>"));
        assert_eq!(s.data[20] & 0x04, 0);
        assert_eq!(s.data[20] & 0x08, 0x08);
        assert_eq!(u32::from_le_bytes(s.data[4..8].try_into().unwrap()) as usize, s.data.len() - 8);
        let a = image::load_from_memory(&simple).unwrap().into_rgb8();
        let b = image::load_from_memory(&s.data).unwrap().into_rgb8();
        assert_eq!(a.as_raw(), b.as_raw());
    }

    #[test]
    fn gif_loses_comments() {
        let px = picture();
        let clean = image_conv::encode(&px, "gif", Level::Off, None).unwrap();
        let mut dirty = clean[..clean.len() - 1].to_vec();
        dirty.extend_from_slice(&[0x21, 0xFE, 5]);
        dirty.extend_from_slice(b"hello");
        dirty.extend_from_slice(&[0, 0x3B]);
        let s = strip_gif(&dirty).unwrap();
        assert!(s.removed.contains(&"comment"));
        assert!(!has(&s.data, b"hello"));
        let a = image::load_from_memory(&clean).unwrap().into_rgb8();
        let b = image::load_from_memory(&s.data).unwrap().into_rgb8();
        assert_eq!(a.as_raw(), b.as_raw());
    }
}
