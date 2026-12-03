//! What RightClick Convert can read, and what each kind of file can become.
//! This is the single source of truth for the app UI and the right-click menu.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
    Audio,
    Pdf,
    Document,
    Spreadsheet,
    Presentation,
}

pub const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jfif", "jpe", "png", "webp", "avif", "heic", "heif", "gif", "bmp", "tif",
    "tiff", "ico", "tga", "qoi", "svg",
];
pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "mov", "mkv", "webm", "avi", "wmv", "m4v", "mpg", "mpeg", "flv", "3gp", "ts", "mts",
];
pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "wma", "aiff", "aif",
];
pub const PDF_EXTS: &[&str] = &["pdf"];
pub const DOCUMENT_EXTS: &[&str] = &["docx", "doc", "rtf", "odt"];
pub const SPREADSHEET_EXTS: &[&str] = &["xlsx", "xls", "csv"];
pub const PRESENTATION_EXTS: &[&str] = &["pptx", "ppt"];

/// Word, Excel and PowerPoint files are converted by Microsoft Office's
/// Windows automation, so other systems leave them out.
pub const OFFICE: bool = cfg!(windows);

pub fn all_exts() -> Vec<(&'static str, Kind)> {
    let mut v = Vec::new();
    for (list, kind) in [
        (IMAGE_EXTS, Kind::Image),
        (VIDEO_EXTS, Kind::Video),
        (AUDIO_EXTS, Kind::Audio),
        (PDF_EXTS, Kind::Pdf),
        (DOCUMENT_EXTS, Kind::Document),
        (SPREADSHEET_EXTS, Kind::Spreadsheet),
        (PRESENTATION_EXTS, Kind::Presentation),
    ] {
        if !OFFICE && matches!(kind, Kind::Document | Kind::Spreadsheet | Kind::Presentation) {
            continue;
        }
        for e in list {
            v.push((*e, kind));
        }
    }
    v
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn kind_of_ext(ext: &str) -> Option<Kind> {
    let e = ext.to_ascii_lowercase();
    all_exts().into_iter().find(|(x, _)| *x == e).map(|(_, k)| k)
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    kind_of_ext(&ext_of(path))
}

/// Formats that are the same thing under different names.
pub fn canonical(ext: &str) -> &str {
    match ext {
        "jpeg" | "jfif" | "jpe" => "jpg",
        "tif" => "tiff",
        "heif" => "heic",
        "aif" => "aiff",
        "mpeg" => "mpg",
        "m4v" => "mp4",
        other => other,
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Target {
    pub id: &'static str,
    pub label: &'static str,
    /// One short line explaining when to pick it.
    pub hint: &'static str,
}

const fn t(id: &'static str, label: &'static str, hint: &'static str) -> Target {
    Target { id, label, hint }
}

pub const IMAGE_TARGETS: &[Target] = &[
    t("jpg", "JPG", "Photos, works everywhere"),
    t("png", "PNG", "Lossless, keeps transparency"),
    t("webp", "WebP", "Small files for the web"),
    t("avif", "AVIF", "Smallest files, newest format"),
    t("pdf", "PDF", "Document you can share or print"),
    t("gif", "GIF", "Simple graphics"),
    t("bmp", "BMP", "Uncompressed bitmap"),
    t("tiff", "TIFF", "Print and archiving"),
    t("ico", "ICO", "Windows icon"),
];
pub const GIF_EXTRA_TARGETS: &[Target] = &[
    t("mp4", "MP4", "Animation as a small video"),
    t("webm", "WebM", "Animation as a web video"),
];
pub const VIDEO_TARGETS: &[Target] = &[
    t("mp4", "MP4", "Plays everywhere"),
    t("webm", "WebM", "Open format for the web"),
    t("mov", "MOV", "Apple and editing apps"),
    t("mkv", "MKV", "Flexible container"),
    t("gif", "GIF", "Short silent loop"),
    t("mp3", "MP3", "Audio only"),
    t("m4a", "M4A", "Audio only, AAC"),
    t("wav", "WAV", "Audio only, uncompressed"),
];
pub const AUDIO_TARGETS: &[Target] = &[
    t("mp3", "MP3", "Plays everywhere"),
    t("m4a", "M4A", "AAC, small and clear"),
    t("wav", "WAV", "Uncompressed"),
    t("flac", "FLAC", "Lossless, half the size of WAV"),
    t("ogg", "OGG", "Open format"),
    t("opus", "Opus", "Best quality at low bitrates"),
];
pub const PDF_TARGETS: &[Target] = &[
    t("jpg", "JPG", "One image per page"),
    t("png", "PNG", "One sharp image per page"),
    t("webp", "WebP", "One small image per page"),
    t("txt", "Text", "Just the words"),
    t("docx", "Word", "Editable document"),
];
pub const DOCUMENT_TARGETS: &[Target] = &[
    t("pdf", "PDF", "Looks the same everywhere"),
    t("docx", "Word", "Modern Word document"),
    t("txt", "Text", "Just the words"),
    t("html", "HTML", "Web page"),
    t("rtf", "RTF", "Opens in any editor"),
];
pub const SPREADSHEET_TARGETS: &[Target] = &[
    t("pdf", "PDF", "Looks the same everywhere"),
    t("xlsx", "Excel", "Modern Excel workbook"),
    t("csv", "CSV", "Plain data, first sheet"),
];
pub const PRESENTATION_TARGETS: &[Target] = &[
    t("pdf", "PDF", "One page per slide"),
    t("png", "PNG", "One image per slide"),
    t("jpg", "JPG", "One image per slide"),
];

/// Everything a file with this extension can become, most useful first.
/// A format never lists itself (use compression for that).
pub fn targets_for_ext(ext: &str) -> Vec<Target> {
    let ext = ext.to_ascii_lowercase();
    let Some(kind) = kind_of_ext(&ext) else {
        return vec![];
    };
    let same = canonical(&ext).to_string();
    let mut list: Vec<Target> = match kind {
        Kind::Image => IMAGE_TARGETS.to_vec(),
        Kind::Video => VIDEO_TARGETS.to_vec(),
        Kind::Audio => AUDIO_TARGETS.to_vec(),
        Kind::Pdf => PDF_TARGETS.to_vec(),
        Kind::Document => DOCUMENT_TARGETS.to_vec(),
        Kind::Spreadsheet => SPREADSHEET_TARGETS.to_vec(),
        Kind::Presentation => PRESENTATION_TARGETS.to_vec(),
    };
    if ext == "gif" {
        list.extend(GIF_EXTRA_TARGETS.iter().cloned());
    }
    if !OFFICE {
        list.retain(|t| t.id != "docx");
    }
    // jfif -> jpg is a real, wanted conversion even though they are the same codec.
    let keep_same = matches!(ext.as_str(), "jfif" | "jpe" | "m4v" | "heif");
    list.retain(|t| keep_same || t.id != same);
    list
}

/// Targets every file in a mixed selection of one kind can become.
pub fn targets_for_kind(kind: Kind) -> Vec<Target> {
    let mut list = kind_targets(kind);
    if !OFFICE {
        list.retain(|t| t.id != "docx");
    }
    list
}

fn kind_targets(kind: Kind) -> Vec<Target> {
    match kind {
        Kind::Image => IMAGE_TARGETS.to_vec(),
        Kind::Video => VIDEO_TARGETS.to_vec(),
        Kind::Audio => AUDIO_TARGETS.to_vec(),
        Kind::Pdf => PDF_TARGETS.to_vec(),
        Kind::Document => DOCUMENT_TARGETS.to_vec(),
        Kind::Spreadsheet => SPREADSHEET_TARGETS.to_vec(),
        Kind::Presentation => PRESENTATION_TARGETS.to_vec(),
    }
}

/// Can this file be made smaller while staying the same kind of file?
/// Returns the extension the compressed copy will have.
pub fn compress_target(ext: &str) -> Option<&'static str> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jfif" | "jpe" => "jpg",
        "png" => "png",
        "webp" => "webp",
        "avif" => "avif",
        "mp4" | "mov" | "mkv" | "avi" | "wmv" | "m4v" | "mpg" | "mpeg" | "flv" | "3gp" | "ts"
        | "mts" => "mp4",
        "webm" => "webm",
        "mp3" => "mp3",
        "m4a" | "aac" => "m4a",
        "ogg" => "ogg",
        "opus" => "opus",
        "wav" | "aiff" | "aif" | "flac" => "flac",
        "pdf" => "pdf",
        _ => return None,
    })
}

pub fn kind_label(kind: Kind, n: usize) -> String {
    let (one, many) = match kind {
        Kind::Image => ("image", "images"),
        Kind::Video => ("video", "videos"),
        Kind::Audio => ("audio file", "audio files"),
        Kind::Pdf => ("PDF", "PDFs"),
        Kind::Document => ("document", "documents"),
        Kind::Spreadsheet => ("spreadsheet", "spreadsheets"),
        Kind::Presentation => ("presentation", "presentations"),
    };
    format!("{} {}", n, if n == 1 { one } else { many })
}

// ------------------------------------------------- File Explorer extension

/// Package name of the Windows 11 right-click menu extension.
pub const SHELL_PACKAGE: &str = "RightClickConvert.Menu";
/// A second package holds just "Compress": Windows 11 groups every command of
/// one package under the package name, so each command gets a package of its
/// own to sit at the top level of the menu.
pub const COMPRESS_PACKAGE: &str = "RightClickConvert.Compress";

pub const KINDS: [Kind; 7] = [
    Kind::Image,
    Kind::Video,
    Kind::Audio,
    Kind::Pdf,
    Kind::Document,
    Kind::Spreadsheet,
    Kind::Presentation,
];

/// COM class id of the menu entry for one kind of file; `None` is the entry
/// for folders. The app writes these into the package manifest and the
/// extension answers to them, so they must come from one place.
pub fn shell_clsid(kind: Option<Kind>) -> u128 {
    let n: u128 = match kind {
        None => 0,
        Some(k) => 1 + KINDS.iter().position(|x| *x == k).unwrap_or(0) as u128,
    };
    0x6D0A7F51_3C2E_4B8A_9E41_5A1B6F2C7D00 + n
}

pub fn shell_kind_of_clsid(clsid: u128) -> Option<Option<Kind>> {
    if clsid == shell_clsid(None) {
        return Some(None);
    }
    KINDS.iter().find(|k| shell_clsid(Some(**k)) == clsid).map(|k| Some(*k))
}

/// `6D0A7F51-3C2E-4B8A-9E41-5A1B6F2C7D00` form, as manifests want it.
pub fn guid_string(v: u128) -> String {
    let h = format!("{v:032X}");
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Kinds of file that can be compressed as they are.
pub const COMPRESS_KINDS: [Kind; 4] = [Kind::Image, Kind::Video, Kind::Audio, Kind::Pdf];

pub fn shell_compress_clsid(kind: Kind) -> u128 {
    0x6D0A7F51_3C2E_4B8A_9E41_5A1B6F2C7D10 + KINDS.iter().position(|x| *x == kind).unwrap_or(0) as u128
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShellClass {
    /// "RightClick Convert"; `None` is the entry for folders.
    Convert(Option<Kind>),
    Compress(Kind),
}

pub fn shell_class(clsid: u128) -> Option<ShellClass> {
    if let Some(kind) = shell_kind_of_clsid(clsid) {
        return Some(ShellClass::Convert(kind));
    }
    COMPRESS_KINDS.iter().find(|k| shell_compress_clsid(**k) == clsid).map(|k| ShellClass::Compress(*k))
}