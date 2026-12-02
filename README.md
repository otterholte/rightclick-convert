# Morph

A free, local file converter for Windows. Right-click files in File Explorer and
choose **Convert with Morph**, or open the app and drop files in. Nothing is
uploaded; everything runs on this PC.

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

Plus: compression (Off, Light, Balanced, Max) on its own or while converting,
resize, combine images into one PDF, merge PDFs, join audio files, even out
loudness. Office conversions use the copy of Microsoft Office on the PC.

Originals are never changed or overwritten. A result saved next to a file of the
same name is named by its type (`photo (JPG)`), because Windows hides file
extensions by default. A file that fails is retried up to three times before it
is reported.

## Layout

- `crates/engine` – the conversion engine (Rust). `morph-cli` is a small command-line front end for tests.
- `crates/catalog` – which formats convert to which; shared by everything.
- `crates/app` – the Windows app (Tauri): main window, right-click toast, menu registration.
- `crates/shellext` – `morph_shell.dll`, the Windows 11 top-level right-click entry. Registered as a small unsigned package pointing at the install folder, which needs Developer Mode; without it Morph falls back to the classic menu under "Show more options".
- `ui` – the interface (plain HTML, CSS, JS).
- `vendor` – `ffmpeg.exe` and `pdfium.dll` (not in git).
- `scripts` – install, uninstall, test data and test runners.

## Build, test, install

```powershell
cargo build --release
python scripts\make_testdata.py          # once, builds sample files
python scripts\run_tests.py              # 279 end-to-end conversions
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

Installs per user to `%LOCALAPPDATA%\Programs\Morph` with Desktop and Start menu
shortcuts. Remove it from Settings > Apps, or run `uninstall.ps1` from that folder.
