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
    /// "Image Tools", for pictures.
    Tools,
}

pub fn shell_class(clsid: u128) -> Option<ShellClass> {
    if let Some(kind) = shell_kind_of_clsid(clsid) {
        return Some(ShellClass::Convert(kind));
    }
    if clsid == shell_tools_clsid() {
        return Some(ShellClass::Tools);
    }
    COMPRESS_KINDS.iter().find(|k| shell_compress_clsid(**k) == clsid).map(|k| ShellClass::Compress(*k))
}
// ------------------------------------------------------------- image tools
//
// Everything "Image Tools" offers in the right-click menu. One list drives
// the Windows 11 menu, the classic Windows menu, the Finder menu and the app.

/// Pictures the image tools work on (every still image except vector art
/// and icons).
pub fn tools_ext(ext: &str) -> bool {
    let e = ext.to_ascii_lowercase();
    IMAGE_EXTS.contains(&e.as_str()) && !matches!(e.as_str(), "svg" | "ico")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolGroup {
    Resize,
    Upscale,
    Background,
    Restore,
    Metadata,
    /// Not a tool: the entry that adds the AI tools.
    Addon,
}

#[derive(Serialize, Clone, Copy, Debug)]
pub struct ToolAction {
    /// What the app is started with: `--quick <id>`, or `--open --tool <id>`
    /// when `opens_app` is set.
    pub id: &'static str,
    pub group: ToolGroup,
    /// Inside its submenu ("4× Standard" under "AI Upscale").
    pub label: &'static str,
    /// On its own in a flat list ("Upscale 4× (Standard)").
    pub flat: &'static str,
    /// Opens the window to ask for a size instead of starting straight away.
    pub opens_app: bool,
}

impl ToolAction {
    /// Part of the AI add-on (needs downloaded models). Resize and Remove
    /// Metadata are plain code and always there.
    pub fn needs_ai(&self) -> bool {
        matches!(self.group, ToolGroup::Upscale | ToolGroup::Background | ToolGroup::Restore)
    }
}

const fn a(id: &'static str, group: ToolGroup, label: &'static str, flat: &'static str, opens_app: bool) -> ToolAction {
    ToolAction { id, group, label, flat, opens_app }
}

pub const TOOL_ACTIONS: &[ToolAction] = &[
    a("resize-50", ToolGroup::Resize, "Half size", "Resize to half size", false),
    a("resize-1920", ToolGroup::Resize, "Fit in 1920 pixels", "Resize to fit 1920 pixels", false),
    a("resize", ToolGroup::Resize, "Custom size\u{2026}", "Resize\u{2026}", true),
    a("upscale-2x", ToolGroup::Upscale, "2\u{d7} Fast", "Upscale 2\u{d7} (Fast)", false),
    a("upscale-4x-hq", ToolGroup::Upscale, "Upscale", "Upscale", false),
    a("upscale-4x", ToolGroup::Upscale, "Quick Upscale", "Quick Upscale", false),
    a("upscale-art", ToolGroup::Upscale, "Enhance Artwork", "Upscale Artwork", false),
    a("upscale", ToolGroup::Upscale, "Custom Resolution\u{2026}", "Upscale to a custom size\u{2026}", true),
    a("remove-bg", ToolGroup::Background, "Remove Background", "Remove Background", false),
    a("restore", ToolGroup::Restore, "Automatic Restoration", "Restore Photo (Automatic)", false),
    a("restore-faces", ToolGroup::Restore, "Enhance Faces", "Enhance Faces", false),
    a("restore-deblur", ToolGroup::Restore, "Remove Blur", "Remove Blur", false),
    a("restore-denoise", ToolGroup::Restore, "Remove Noise", "Remove Noise", false),
    a("restore-scratches", ToolGroup::Restore, "Repair Scratches", "Repair Scratches", false),
    a("restore-colorize", ToolGroup::Restore, "Colorize Black & White", "Colorize Black & White", false),
    a("strip-metadata", ToolGroup::Metadata, "Remove Metadata", "Remove Metadata", false),
];

/// Tools left out of every menu: Sharpen Blur because its model is not
/// published yet; Automatic Restoration because on real old photos it did
/// not do a good enough job (Eli's call, 2026-12-07); 2x Fast because
/// Upscale (SeedVR2) replaced it, and Enhance Faces because it invented
/// faces (Eli's calls, 2026-12-08); Enhance Artwork, Custom Resolution,
/// Remove Noise, Repair Scratches and Remove Metadata because Eli kept the
/// tools to Resize, Upscale (Best and Quick), Remove Background and
/// Colorize (2026-12-08). Their models are no longer in the add-on.
pub const TOOLS_UNAVAILABLE: &[&str] = &[
    "restore-deblur",
    "restore",
    "upscale-2x",
    "restore-faces",
    "upscale-art",
    "upscale",
    "restore-denoise",
    "restore-scratches",
    "strip-metadata",
];

pub fn tool_actions() -> Vec<ToolAction> {
    TOOL_ACTIONS.iter().copied().filter(|t| !TOOLS_UNAVAILABLE.contains(&t.id)).collect()
}

/// The menu entry that opens the window to add the AI tools.
pub const ADD_AI_TOOLS: ToolAction = a("ai-tools", ToolGroup::Addon, "Add Free AI Tools\u{2026}", "Add Free AI Tools\u{2026}", true);

/// What the right-click menu lists. With the AI add-on: every tool. Without
/// it: the tools that need nothing extra, and one entry to get the rest.
pub fn tool_menu(ai: bool) -> Vec<ToolAction> {
    if ai {
        return tool_actions();
    }
    let mut list: Vec<ToolAction> = tool_actions().into_iter().filter(|t| !t.needs_ai()).collect();
    list.push(ADD_AI_TOOLS);
    list
}

pub fn tool_action(id: &str) -> Option<ToolAction> {
    tool_actions().into_iter().find(|t| t.id == id)
}

/// The title of a group's submenu, where menus can nest.
pub fn tool_group_label(group: ToolGroup) -> Option<&'static str> {
    match group {
        ToolGroup::Resize => Some("Resize Image"),
        ToolGroup::Upscale => Some("AI Upscale"),
        // Colorize is the only one left: on its own, not in a submenu.
        ToolGroup::Restore | ToolGroup::Background | ToolGroup::Metadata | ToolGroup::Addon => None,
    }
}

// ---------------------------------------------------------- the AI add-on
//
// Upscale, Remove Background and Restore Photo are an add-on: off until the
// user adds them, which downloads their models into a folder of the user's
// choosing. Whether they are added, and where, is kept in a two-line text
// file that the app, the Windows menu and the Finder menu can all read
// without any parser:
//
//     on
//     E:\RightClick Convert AI tools

/// This user's RightClick Convert data folder (no administrator rights).
pub fn data_dir() -> std::path::PathBuf {
    use std::path::PathBuf;
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("RightClick Convert"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/RightClick Convert"));
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|d| d.join("rightclick-convert"));
    base.unwrap_or_else(std::env::temp_dir)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Addon {
    /// The AI tools have been added and are shown in the menus.
    pub on: bool,
    /// Where their models are kept, when not in the usual place.
    pub folder: Option<std::path::PathBuf>,
}

/// The file the add-on's state is kept in. `RCC_AI_STATE` moves it (tests).
pub fn addon_path() -> std::path::PathBuf {
    match std::env::var_os("RCC_AI_STATE") {
        Some(p) => p.into(),
        None => data_dir().join("ai-tools.txt"),
    }
}

pub fn parse_addon(text: &str) -> Addon {
    let mut lines = text.lines().map(|l| l.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace()));
    let on = lines.next() == Some("on");
    let folder = lines.next().filter(|l| !l.is_empty()).map(std::path::PathBuf::from);
    Addon { on, folder }
}

/// The add-on's state; off when nothing has been saved.
pub fn addon() -> Addon {
    std::fs::read_to_string(addon_path()).map(|t| parse_addon(&t)).unwrap_or_default()
}

pub fn set_addon(state: &Addon) -> std::io::Result<()> {
    let path = addon_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let folder = state.folder.as_ref().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    std::fs::write(path, format!("{}\n{}\n", if state.on { "on" } else { "off" }, folder))
}

/// Package and class of the Windows 11 "Image Tools" entry.
pub const TOOLS_PACKAGE: &str = "RightClickConvert.Tools";

pub fn shell_tools_clsid() -> u128 {
    0x6D0A7F51_3C2E_4B8A_9E41_5A1B6F2C7D20
}

#[cfg(test)]
mod tools_tests {
    use super::*;

    #[test]
    fn tool_ids_are_unique_and_plain() {
        let mut seen = std::collections::HashSet::new();
        for t in TOOL_ACTIONS {
            assert!(seen.insert(t.id), "duplicate {}", t.id);
            assert!(t.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        }
    }

    #[test]
    fn without_the_addon_the_menu_has_the_plain_tools_and_a_way_to_get_the_rest() {
        let ids: Vec<&str> = tool_menu(false).iter().map(|t| t.id).collect();
        assert_eq!(ids, ["resize-50", "resize-1920", "resize", "ai-tools"]);
        assert!(tool_menu(false).last().unwrap().opens_app);
        let all: Vec<&str> = tool_menu(true).iter().map(|t| t.id).collect();
        assert!(all.contains(&"upscale-4x-hq") && all.contains(&"remove-bg") && all.contains(&"restore-colorize"));
        // Eli's four tools, and nothing else.
        assert_eq!(all, ["resize-50", "resize-1920", "resize", "upscale-4x-hq", "upscale-4x", "remove-bg", "restore-colorize"]);
        assert_eq!(tool_action("upscale-4x-hq").unwrap().flat, "Upscale");
        assert_eq!(tool_action("upscale-4x").unwrap().flat, "Quick Upscale");
        assert!(!all.contains(&"ai-tools"));
        // The entry is not a tool that can be run.
        assert!(tool_action("ai-tools").is_none());
    }

    #[test]
    fn addon_state_is_two_plain_lines() {
        assert_eq!(parse_addon(""), Addon::default());
        assert_eq!(parse_addon("off\n\n"), Addon::default());
        assert_eq!(parse_addon("on\n"), Addon { on: true, folder: None });
        let a = parse_addon("on\r\nE:\\RightClick Convert AI tools\r\n");
        assert!(a.on);
        assert_eq!(a.folder.unwrap().to_string_lossy(), "E:\\RightClick Convert AI tools");
        // A file from another program's hands (a byte-order mark, nonsense) is "off", never a crash.
        assert!(parse_addon("\u{feff}on\n/Volumes/SSK/AI\n").on);
        assert!(!parse_addon("yes please").on);
    }

    #[test]
    fn tools_are_for_raster_images_only() {
        assert!(tools_ext("jpg") && tools_ext("HEIC") && tools_ext("png"));
        assert!(!tools_ext("svg") && !tools_ext("ico") && !tools_ext("mp4") && !tools_ext("pdf"));
    }

    #[test]
    fn tools_class_does_not_collide() {
        assert!(shell_class(shell_tools_clsid()) == Some(ShellClass::Tools));
        for k in KINDS {
            assert_ne!(shell_clsid(Some(k)), shell_tools_clsid());
            assert_ne!(shell_compress_clsid(k), shell_tools_clsid());
        }
    }
}
