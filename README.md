# RightClick Convert

*Called Morph before version 1.1. Installing 1.1 replaces Morph and keeps its settings.*

A free, local file converter for Windows. Right-click files in File Explorer and
choose **RightClick Convert** or **RightClick Compress**, or open the app and drop
files in. Nothing is uploaded; everything runs on this PC. Nothing runs at
start-up or in the background.

## What it converts

| From | To |
| --- | --- |
| Images: JPG, JFIF, PNG, WebP, AVIF, HEIC, GIF, BMP, TIFF, ICO, TGA, QOI, SVG | JPG, PNG, WebP, AVIF, PDF, GIF, BMP, TIFF, ICO |
| Video: MP4, MOV, MKV, WebM, AVI, WMV, M4V, MPG, FLV, 3GP, TS | MP4, WebM, MOV, MKV, GIF, MP3, M4A, WAV |
| Audio: MP3, WAV, FLAC, M4A, AAC, OGG, Opus, WMA, AIFF | MP3, M4A, WAV, FLAC, OGG, Opus |
| PDF | JPG, PNG, WebP, text, Word |
| Word (DOCX, DOC, RTF, ODT) | PDF, Word, text, HTML, RTF |
| Excel (XLSX, XLS, CSV) | PDF, Excel, CSV |
| PowerPoint (PPTX, PPT) | PDF, PNG, JPG |

Plus: compression (Off, Light, Balanced, Max, or **to a size**: fit a whole
selection under, say, 10 MB) on its own or while converting,
resize, combine images into one PDF, merge PDFs, join audio files, even out
loudness. Office conversions use the copy of Microsoft Office on the PC.

Originals are never changed or overwritten. A result saved next to a file of the
same name is named by its type (`photo (JPG)`), because Windows hides file
extensions by default. A file that fails is retried up to three times before it
is reported.

## Layout

- `crates/engine` – the conversion engine (Rust). `rcc-cli` is a small command-line front end for tests.
- `crates/catalog` – which formats convert to which; shared by everything.
- `crates/app` – the Windows app (Tauri): main window, right-click toast, menu registration.
- `crates/shellext` – `rcc_shell.dll`, the Windows 11 top-level right-click entry. Registered as a small unsigned package pointing at the install folder, which needs Developer Mode; without it RightClick Convert falls back to the classic menu under "Show more options".
- `ui` – the interface (plain HTML, CSS, JS).
- `vendor` – `ffmpeg.exe` and `pdfium.dll` (not in git).
- `scripts` – install, uninstall, test data and test runners.

## Build, test, install

```powershell
cargo build --release
python scripts\make_testdata.py                                   # once, builds sample files
python scripts\run_tests.py                                       # end-to-end conversions
powershell -ExecutionPolicy Bypass -File scripts\make_installer.ps1   # dist\RightClick-Convert-Setup.exe
powershell -ExecutionPolicy Bypass -File scripts\install.ps1          # build + install here
```

`dist\RightClick-Convert-Setup.exe` is the one file to give people. It installs per user to
`%LOCALAPPDATA%\Programs\RightClick Convert` (no administrator rights) and opens a welcome
screen with three choices: right-click menu, desktop shortcut, and how converted
files are named. Remove it from Settings > Apps.

- `crates/setup` – the installer itself (carries the app as a zip).
- `site` – the landing page (static, GitHub Pages).

## Licence

GPL v3 (see `LICENSE`), because RightClick Convert bundles a GPL build of FFmpeg and links
imagequant. Third-party notices are in `licenses/`.