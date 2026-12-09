# Image tools: design, choices and status

How the right-click image tools are built, which models and runtime were chosen and
why, what they cost in download size and memory, and what is done and not done.
Licences are in [LICENSING.md](LICENSING.md); measurements are in
[BENCHMARKS.md](BENCHMARKS.md).

## What the user gets

Right-click one or more pictures:

```
Image Tools
├─ Resize Image      Half size · Fit in 1920 pixels · Custom size…
├─ AI Upscale        Upscale · Quick Upscale
├─ Remove Background
└─ Colorize Black & White
```

Eli kept the tools to these four on 2026-12-08: Enhance Artwork, Custom
Resolution, Remove Noise, Repair Scratches and Remove Metadata are out of the
menus and the window, and their models out of the add-on. The engine code for
them is still there (and documented below), but nothing downloads their models.

Convert and Compress stay where they were, as their own top-level entries.

### The AI tools are a free add-on

RightClick Convert on its own is the converter it always was, plus Resize
(plain code, nothing to download). AI Upscale, Remove Background and Colorize
are an optional add-on. Until it is added the menu reads:

```
Image Tools
├─ Resize Image      Half size · Fit in 1920 pixels · Custom size…
└─ Add Free AI Tools…
```

- **Add Free AI Tools…** opens a window that says the tools are free, what they are and how big
  (about 3.9 GB on a Windows PC with a graphics card, 1.5 GB on other PCs and on a Mac), lets the user choose where to keep it, downloads everything in
  one go with one progress bar, and then switches the tools on. The same window
  is in Settings, and it is what the Image Tools panel offers when an AI tool is
  picked without the add-on.
- **Where it is kept** is the user's choice: the usual per-user folder, or any
  other folder, including another drive. A folder named `RightClick Convert AI
  tools` is made inside what they pick. Settings can **move** it later (files
  already downloaded move along; nothing is downloaded twice) or **remove** it.
- **A drive that is not connected**: the tool says "The AI tools are kept in …,
  which can't be found right now. If that is on an external drive, connect it
  and try again." Nothing is downloaded to a second place behind the user's
  back.
- **State**: `ai-tools.txt` in the app's data folder, two lines (`on` or `off`,
  then the folder). The app, the Windows 11 menu and the Finder menu all read it,
  so the menu changes the moment the add-on is added or removed; the classic
  Windows menu is rewritten at that moment. The Finder extension is sandboxed and
  has one read-only exception for that folder.
- **Uninstalling** on Windows removes the models from a chosen folder too and
  leaves anything else in that folder alone.
- From the command line: `rcc-cli --ai-tools status | add [--folder DIR] |
  move DIR | use DIR | remove`. `use` points at a folder that already holds the
  models (copied from another computer) without downloading anything.

- **Windows 11 menu**: Image Tools is one flyout with every action in a flat list
  (that menu allows one level only). The classic menu (**Show more options**,
  and Windows 10) and Finder show the grouped form above.
- An action without "…" starts at once and shows the small progress popup. An
  action with "…" opens the window on that tool, with its options and a
  before/after preview.
- Results are saved next to the original as `photo-upscaled-4x.png`,
  `photo-no-background.png`, `photo-restored.jpg`, `photo-faces-enhanced.jpg`,
  `photo-denoised.jpg`, `photo-repaired.jpg`, `photo-resized.jpg`,
  `photo-no-metadata.jpg`. The original is never changed, and an existing result
  is never replaced (`photo-resized (2).jpg`). The names use a dash, like the
  existing `photo-compressed.jpg`, rather than the underscore in the brief.
- Everything runs on the computer. The only network use is downloading the AI
  tools when the user adds them, from pinned addresses with checksums.

## Architecture

```
Explorer / Finder menu ──► rightclick-convert --quick <tool> files…      (popup)
                      └──► rightclick-convert --open --tool <tool> files… (window)
                                        │
                         crates/app (Tauri: window, popup, settings, model manager)
                                        │
                         crates/engine/src/tools
                         ├─ mod.rs        options, output names and formats, run one file
                         ├─ models.rs     manifest, download + SHA-256, install/remove/import
                         ├─ runtime.rs    ONNX Runtime: pick GPU or processor, fall back
                         ├─ tile.rs       cut big pictures into tiles sized to the memory budget
                         ├─ upscale.rs    Real-ESRGAN, Lanczos, resize
                         ├─ seedvr.rs     Upscale: SeedVR2 through stable-diffusion.cpp
                         ├─ background.rs IS-Net / U²-Net, edge refinement, colour fill
                         ├─ faces.rs      YuNet face detection (GFPGAN restoration, no longer shipped)
                         ├─ restore.rs    noise, scratches, the automatic pipeline
                         ├─ analyze.rs    noise, blur and black-and-white measurements
                         └─ metadata.rs   lossless metadata removal
```

| Part | Where | Notes |
| --- | --- | --- |
| Tool list and menu wording | `crates/catalog` | One list drives the Windows menus, the Finder menu (`menu.json`), the window and the tests. |
| Windows 11 menu | `crates/shellext` | A third `IExplorerCommand` entry next to Convert and Compress, shown only when every selected file is a picture. |
| Classic menu, packages | `crates/app/src/integration.rs` | Registry entries under the current user; no administrator rights. |
| Finder menu | `mac/finder` | `MenuPlan.swift` builds the submenu from `menu.json`; tested without Finder. |
| Window | `ui/tools.js`, `ui/index.html` | A Convert / Image Tools switch; options per tool; preview; download dialog. |
| Models | `models/manifest.json`, `models/export/` | What exists, where it comes from, its checksum; scripts that rebuild each file from the official weights. |

### Runtime: ONNX Runtime, one engine everywhere

| | Windows | Mac | Fallback |
| --- | --- | --- | --- |
| Engine | ONNX Runtime 1.24.4 | ONNX Runtime 1.23.2 (universal) | |
| Graphics | DirectML: any DirectX 12 card (Intel, AMD, Nvidia) | Core ML: Apple silicon GPU and Neural Engine | the processor |

The library is loaded from the app folder at run time; if it is missing or will
not load, the AI tools say so and everything else keeps working.

Why not the alternatives in the brief:

- **NCNN + Vulkan** (what Real-ESRGAN's own tool uses) is fast for that one model
  family, but it would be a second runtime with its own model format, converters
  and driver problems, and it has no Core ML path. ONNX Runtime runs every chosen
  model on every platform with one set of files.
- **Core ML directly** would mean maintaining a second copy of each model. ONNX
  Runtime's Core ML backend uses the same ONNX files and caches the compiled
  model, so only the first use is slow.
- **CUDA / PyTorch**: never needed by the user. DirectML covers Nvidia cards
  without a CUDA install.

### Staying inside 8 GB

- A picture is processed in square tiles with mirrored edges and an overlap that
  is thrown away, so tile borders do not show.
- The tile size comes from a memory budget: by default a third of the installed
  memory, between 1 and 6 GB, adjustable in Settings. Each model has a measured
  cost per tile (`upscale.rs`), so the budget is kept rather than hoped for.
- Files in a batch run one after another for AI tools (resize and metadata run in
  parallel).
- If the graphics card fails mid-job (out of memory, driver reset, or it returns
  garbage), that tile is redone on the processor and the job carries on.
- Cancel stops between tiles; nothing half-written is left behind.
- Output is limited to 250 megapixels and to what the chosen format allows; a
  request beyond that is reduced and the result says so.

### Automatic Restoration (not in the menu)

Taken out of the menu on 2026-12-07: on real old photos it did not do a good
enough job (see the test photos). The engine still has it, for `rcc-cli --tool
restore` and `--plan`, in case it comes back. What it does:

The photo is measured first, and a stage runs only when its measurement is clearly
on the wrong side:

1. **Scratches**: only on black-and-white or sepia pictures, which is what the
   detector was trained on.
2. **Noise**: measured in the flattest parts of the picture (so texture is not
   taken for noise, and JPEG-smeared camera noise is still caught); Light,
   Standard or Strong, or skipped.
3. **Blur**: planned (see status).
4. **Upscale**: 4× when the long side is under 600 pixels, 2× under 1200.
5. **Faces**: only when a face of a usable size is found: after the upscale if it
   still fits the face model then, otherwise before it (so a small, poor photo of
   one face still gets its face restored).
6. **Colour**: never automatic. **Colorize Black & White** is its own action and
   writes `photo-colorized.jpg`.

The result names what was done ("Applied scratch repair, noise removal, 4× upscale,
1 face"), and a photo that needs nothing is left alone with a note. `rcc-cli --plan
photo.jpg` shows the decision without running it.

### Model manager

- `models/manifest.json` lists each model: file, size, SHA-256, licence, source.
- A download resumes if interrupted, is checked against its SHA-256, and is thrown
  away if it does not match. Files live in the user's own folder
  (`%LOCALAPPDATA%\RightClick Convert\models`, `~/Library/Application
  Support/RightClick Convert/models`); no administrator rights.
- Adding the AI tools downloads every model at once. Settings also lists each
  model with its size and licence, with Download and Remove for each; a tool
  whose model was removed asks before downloading it again and shows the size
  (this can be turned off).
- Files live in the folder chosen when the add-on was added (see above).
- **Offline**: `models/export/build.py` (or the Models workflow's artifact)
  produces a folder with every model; Settings > Import models, or `rcc-cli
  --models import FOLDER`, installs them with the same checksum check. After that
  the tools never use the network.

## Recommended models (chosen after measuring)

| Tool | Model | Download | Why this one |
| --- | --- | --- | --- |
| Upscale (Best, Windows and Mac) | SeedVR2 3B, Q4_K, run by stable-diffusion.cpp | 1.93 GB + 501 MB VAE + 33 MB engine | Real skin, fabric and foliage texture instead of the smooth "AI" look; closer to the real photo than Real-ESRGAN on 10 of the 12 test pictures. See below. |
| Upscale (elsewhere, or when the card cannot run SeedVR2) | Real-ESRGAN x4plus | 64 MB | Visibly more texture than General v3; about 8 times slower. |
| Custom Resolution, "Quick" in the window | Real-ESRGAN General v3 | 5 MB | 2 s for a 512-pixel picture on a processor alone, 200 MB of memory. (2× Fast and 4× Standard left the menu on 2026-12-08: Upscale replaced them.) |
| Enhance Artwork | Real-ESRGAN Anime 6B | 17 MB | Clean lines on illustrations. |
| No AI | Lanczos | none | Instant, exact; also used for the last step to a custom size. |
| Remove Background | IS-Net general use | 170 MB | Clean edges at 1024 pixels in 1.3 s, 1.1 GB of memory. |
| Remove Background, small model | U²-Net small | 4 MB | For weak computers: 0.4 s, 320 MB; rougher edges. |
| Remove Noise | SCUNet | 71 MB | Needs no noise-level setting and holds up on real (camera, JPEG) noise. |
| Repair Scratches | Old Photos detector + built-in fill | 144 MB | The detector finds the damage; the fill is the app's own code. |

### Upscale: SeedVR2

The menu entry is **Upscale** (`--quick upscale-4x-hq`); it enlarges 4×.

Real-ESRGAN x4plus keeps edges but removes most fine texture in flat areas,
which is what makes its results look smooth and slightly uncanny. SeedVR2
(ByteDance, Apache-2.0) is a one-step diffusion model that puts plausible
texture back. On 12 photos with a real high-resolution original (each shrunk
to a quarter and saved as a JPEG, then enlarged 4×), the app's SeedVR2 was
closer to the original than Real-ESRGAN x4plus on 10 of 12 by LPIPS (0.314
against 0.363 on average; lower is closer), and it is the one Eli preferred by
eye across the board. The Q4_K file was kept after comparing; a larger Q6_K
(2.8 GB) can be tried with `RCC_SEEDVR2_DIT=C:\path\to\file.gguf`.

- **Engine.** SeedVR2 is a 3-billion-parameter model with no workable ONNX
  export, so it runs in [stable-diffusion.cpp](https://github.com/leejet/stable-diffusion.cpp)'s
  `sd-cli.exe` (Vulkan build), which the add-on downloads and unpacks. The app
  writes the picture to a private temporary folder, has `sd-cli` run
  `seedvr2.dgl` on it, and reads the result back.
- **Which chip.** `sd-cli --list-devices`: a graphics card of its own first,
  then graphics built into the processor (Intel UHD/Iris, AMD "Radeon
  Graphics"), then the processor. On a Mac, Apple silicon's graphics (Metal),
  else the processor; the Mac `sd-cli` is our own universal build
  (`seedvr-engine-mac.yml`). Every Windows x64 PC and every Mac downloads
  SeedVR2; Windows on Arm uses Real-ESRGAN x4plus (`"gpu": true` in the
  manifest marks what it skips). `RCC_SEEDVR2_DEVICE=Vulkan1` (or `CPU`)
  overrides the choice.
- **Regions and tiles.** The model sees up to 1536 × 1536 output pixels in
  one run of `sd-cli`; bigger pictures are split into overlapping regions
  (128 pixels, blended), one run each. Inside a region, sd-cli encodes and
  decodes in 512-pixel VAE tiles overlapping by a quarter. Measured on an RTX
  3060 Laptop GPU (6 GB): a bigger region scores better because the model
  sees more of the picture (LPIPS 0.42 for the test portrait in one piece,
  0.50 in 640-pixel pieces); 2048 × 2048 spills out of video memory and the
  model step alone takes minutes. Many regions in one `sd-cli` run made each
  later one ten times slower, so each gets a fresh run (about two seconds to
  start).
- **The VAE uses direct convolution.** Left on "auto", sd.cpp times both
  methods at start-up and sometimes picks im2col, which needs gigabytes of
  scratch memory at these sizes and took 60 to 90 s per step instead of 1 to 2.
- **When the card runs short.** If `sd-cli` reports running out of video
  memory, or a region takes eight times longer than it should, the run stops
  and starts again with smaller regions (1024, then 768). If it still fails,
  the picture is done with Real-ESRGAN x4plus and the result says so.
- **How long.** Measured on that card: 22 to 33 s for a 320-pixel picture
  enlarged to about 1280 × 850, 1 to 2 minutes for 1280 × 1920, 89 s for
  2560 × 1664 (four regions). Regions are shared out evenly so a picture just
  over the limit is not done twice over. When a job is expected to take
  45 s or more, the progress popup says so before it starts ("Large picture:
  this may take about 7 minutes"), and it can be cancelled at any time.

Rejected after measuring: BiRefNet (12 GB of memory), DRUNet (needs the noise
level; worse on real noise), the full Old Photos pipeline (heavy, and only its
detector had clear enough terms).

## Sizes

| | Before | Now |
| --- | --- | --- |
| Windows installer | 49 MB | 60 MB, measured on the build machine (ONNX Runtime is most of the difference); 160 MB once installed |
| Mac disk image | 90 MB | 115 MB, measured on the build machine (the universal ONNX Runtime library is 75 MB unpacked) |
| Bundled model | | 0.2 MB (face detector) |

The installers above hold no AI models: the add-on is one download of 3.7 GB on a Windows PC with a graphics card (1.2 GB elsewhere),
made of these parts.

| Part | Size |
| --- | --- |
| Quick Upscale | 5 MB |
| Upscale without a graphics card (Real-ESRGAN x4plus) | 64 MB |
| Remove Background | 170 MB (or 4 MB with the small model) |
| Colorize Black & White | 935 MB |
| Upscale (SeedVR2, Windows with a graphics card) | 2.46 GB (model 1.93 GB, VAE 501 MB, engine 33 MB) |
| Everything (what Add Free AI Tools downloads) | 3.7 GB on Windows with a graphics card, 1.2 GB elsewhere |

## Hardware

| Computer | What runs |
| --- | --- |
| Windows 10/11 with a DirectX 12 graphics card (Intel, AMD, Nvidia) | DirectML. On a laptop with two cards the stronger one is used. |
| Windows without a usable card, or with an old DirectML | The processor. Slower, same result. |
| Mac with Apple silicon | Core ML (GPU and Neural Engine). |
| Intel Mac | Core ML where it helps, otherwise the processor. |
| 8 GB of memory | Supported: the default budget there is 2.7 GB per job. |

Settings has Automatic / Graphics card / Processor only, and the memory limit.

Tested so far on the processor (4 cores) and on GitHub's Windows and Mac build
machines. **Not yet tested on real graphics cards**; see BENCHMARKS.md for what
that leaves open.

## Status against the brief's phases

| Phase | Item | Status |
| --- | --- | --- |
| 1 | Convert and Compress kept, Image Tools added beside them | Done |
| 1 | Native menus (Windows 11, classic, Finder) | Done; the Windows and Mac builds and menu logic are checked on the build machines, Explorer and Finder themselves need a look on a real desktop |
| 1 | Resize | Done |
| 1 | AI Upscale (Upscale, Artwork, Custom, No AI) | Done |
| 1 | Remove Background (transparent PNG, edge refinement, colour fill) | Done |
| 1 | Batch processing | Done |
| 2 | Enhance Faces | **Removed** 2026-12-08: GFPGAN invented faces on real photos (and its licence was the least clear). |
| 2 | Remove Noise (Light, Standard, Strong) | Done |
| 2 | Remove Blur | **Not shipped**: the NAFNet weights could not be fetched (Google Drive). Hidden from the menus. |
| 2 | Hardware selection, memory limit, fallback | Done; untested on real graphics cards |
| 2 | Model downloads (ask first, sizes, checksums, remove, offline import) | Done; needs the `models-v1` release published |
| 3 | Repair Scratches | Done (smooth fill; LaMa would improve large tears) |
| 3 | Colorize Black & White | Done (DDColor, ModelScope weights; tested on real old photos on a Windows PC with a graphics card) |
| 3 | Automatic multi-stage restoration | Done, without the blur and colour stages |
| 3 | Before/after preview | Done |
| 3 | Wider hardware testing | Open |
| | Remove Metadata | Done (lossless for JPG, PNG, WebP, GIF) |
| | Signed installers | Unchanged from before: the Mac build signs with a Developer ID when one is configured; the Windows installer is unsigned |

### Next milestones

1. Publish the `models-v1` release (Actions > Publish models), then cut the app
   release.
2. Try the build on real hardware: one Windows PC with a graphics card, one
   without, an Apple silicon Mac and an Intel Mac. Record the numbers in
   BENCHMARKS.md.
3. Add Remove Blur (NAFNet, MIT): fetch the weights, add an export script and
   manifest entry, write the stage (the pipeline already has its slot), remove
   its id from `TOOLS_UNAVAILABLE`.
4. Optional: LaMa for scratch filling; a pause between tiles when the computer is
   on battery.
