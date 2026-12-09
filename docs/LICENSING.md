# Licensing audit: image tools

What the image tools are built from, under which terms, and what was left out and why.
Checked on 2026-12-08 against each project's own `LICENSE` and `README` files, not
against summaries of them.

This is an engineering audit, not legal advice. Three points needed a decision from
the project owner; they are listed first.

## Decisions for the project owner

### 1. GFPGAN (Enhance Faces): dropped

GFPGAN's weights were declared Apache-2.0 but trained from Nvidia's
non-commercial StyleGAN2 and the CC BY-NC-SA FFHQ faces. Enhance Faces was
dropped on 2026-12-08, mainly because it invented faces on real photos, which
also removes that question. Nothing from GFPGAN is downloaded or shipped.

### 2. DirectML: the redistributable DLL does not mix with the GPL

RightClick Convert is GPL v3, and it links imagequant, which is third-party GPL
code. The `DirectML.dll` in Microsoft's `Microsoft.AI.DirectML` package is under
the *Microsoft Software License Terms*, a proprietary licence that allows shipping
it inside an application but not under GPL terms. Loading it into the same process
as GPL code is the combination the GPL does not permit.

What was done: the app ships only `onnxruntime.dll` (MIT) and uses the **DirectML
that is part of Windows** (`System32\DirectML.dll`), which falls under the GPL's
system-library exception. Nothing proprietary is redistributed.

The cost: the copy in Windows is older than the redistributable. On Windows
versions whose DirectML is too old for a model, the app falls back to the
processor, which is slower but gives the same result. If you later want the newest
DirectML on every PC, the route is to replace imagequant (the only third-party GPL
code linked in) or buy its commercial licence, and add a linking exception for your
own code.

### 3. Scratch detector: MIT, from an archived research repository

Microsoft's *Bringing Old Photos Back to Life* has an MIT `LICENSE`, and its README
says in so many words: "The codes and the pretrained model in this repository are
under the MIT license as specified by the LICENSE file." That confirms the
redistribution rights the brief asks for, so the scratch **detector** is used.

The same README also says the project "is for academic research use only". That
sentence describes how the project is maintained, not its licence, but the
repository is archived, so nobody can be asked to clarify. Only the detection
network is used (150 MB); the repair itself is the app's own code. The rest of that
project (its restoration networks, and the face model it depends on) is not used.
It is a separate download and can be dropped by removing its manifest
entry and adding `restore-scratches` to `TOOLS_UNAVAILABLE`.

## What is shipped

### In the installer

| Component | Licence | Notes |
| --- | --- | --- |
| ONNX Runtime 1.24.4 (Windows, DirectML build), 1.23.2 (Mac, universal) | MIT | Microsoft's own builds, pinned by version and SHA-256 in `scripts/fetch_ai_runtime.ps1` and `mac/fetch_tools.sh`. Its third-party notices are shipped alongside. |
| `ort` (Rust bindings) | MIT or Apache-2.0 | |
| YuNet face detector (232 KB) | MIT | From OpenCV Zoo; "All files in this directory are licensed under MIT License." |
| `sha2`, `ureq` | MIT or Apache-2.0 | Checksums and model downloads. |

### Downloaded on first use

Every file is fetched from a pinned address and checked against the SHA-256 in
`models/manifest.json` before it is used.

| Model | Used for | Size | Code and weights | Trained on |
| --- | --- | --- | --- | --- |
| Real-ESRGAN General v3 | Upscale 2× and 4× | 5 MB | BSD-3-Clause | DIV2K, Flickr2K, OST |
| Real-ESRGAN x4plus | Upscale | 64 MB | BSD-3-Clause | DIV2K, Flickr2K, OST |
| Real-ESRGAN Anime 6B | Enhance Artwork | 17 MB | BSD-3-Clause | Illustration data |
| IS-Net general use | Remove Background | 170 MB | Apache-2.0 (DIS) | DIS5K |
| U²-Net small | Remove Background, small model | 4 MB | Apache-2.0 | DUTS |
| SCUNet | Remove Noise | 71 MB | Apache-2.0 | DIV2K, Flickr2K, WED, BSD |
| Old Photos scratch detector | Repair Scratches | 144 MB | MIT, see decision 3 | The authors' own labelled data |
| DDColor (ModelScope) | Colorize Black & White | 935 MB | Apache-2.0 (code and weights) | ImageNet |
| SeedVR2 3B, Q4_K GGUF (Windows) | Upscale | 1.93 GB | Apache-2.0 (code and weights; GGUF by moonbox-dev, same licence) | Not published by ByteDance |
| SeedVR2 VAE (Comfy-Org fp16 repack) | Upscale | 501 MB | Apache-2.0 | Not published by ByteDance |

Real-ESRGAN, SCUNet, DDColor and the scratch detector are published by their authors
as PyTorch checkpoints. `models/export/` converts them to ONNX: sources pinned by
URL and SHA-256, checkpoints loaded with `weights_only=True` so no code inside them
runs, and each result checked numerically against PyTorch. The conversion changes
the file format, not the weights, and each licence above permits redistributing a
converted copy with attribution. IS-Net, U²-Net and YuNet are used exactly as
their authors (or rembg, for the ONNX copies) publish them.

**Training data.** The right-hand column is there because the brief asks not to
assume a permissive repository licence settles everything. Most public research
datasets carry "research purposes" wording. The model authors chose permissive
licences for their weights knowing this; whether a dataset's terms bind a model
trained on it is not settled law anywhere. This applies to effectively every
open image model, and it is recorded here rather than resolved.

### The SeedVR2 engine (stable-diffusion.cpp)

Upscale on Windows and Mac runs SeedVR2 in **stable-diffusion.cpp** (`sd-cli.exe`
and its ggml libraries, MIT, by leejet and contributors), the official Windows
Vulkan build `master-1204-682da3a`, downloaded with the add-on from its GitHub
release and checked against the SHA-256 in `models/manifest.json`. It is not
linked into RightClick Convert: the app starts it as a separate program and
exchanges picture files with it, so the GPL question in decision 2 does not
arise (and MIT is GPL-compatible anyway). It reaches the graphics card through
the Vulkan loader that comes with the card's driver; nothing from a GPU vendor
is redistributed. The release zip also carries libwebp and libwebm (BSD-3-Clause)
and BoringSSL (Apache-2.0, older parts ISC) with their licence files, which are unpacked
next to the program.

On a Mac, the same engine version is built from source by
`.github/workflows/seedvr-engine-mac.yml` (the project's own Mac download needs
the newest macOS): one universal `sd-cli`, Metal on Apple silicon and the
processor on Intel, for macOS 11 or newer. Its zip, on this project's
`models-v1` release, holds only `sd-cli`, with libwebp and libwebm
(BSD-3-Clause) compiled in, and the licence files of all four.

## What was left out

| Component | Why |
| --- | --- |
| BRIA RMBG, BEN | rembg's default and best background model (BRIA) needs a paid agreement for commercial use; BEN carries the DINOv3 licence. Both avoided. |
| BiRefNet | MIT, but measured at 12 GB of memory for one picture, far over the 8 GB target. |
| CodeFormer | Non-commercial licence (S-Lab). |
| Old Photos restoration networks | Only the scratch detector is needed; see decision 3. |
| NCNN, Real-ESRGAN-ncnn-vulkan | Licences are fine (BSD-3-Clause, MIT). Left out on engineering grounds: a second runtime for one model family, when ONNX Runtime already covers it. (SeedVR2 did get a second runtime, see below: it is a 3-billion-parameter diffusion model with no workable ONNX export, and nothing else came close on real photos.) |
| DRUNet | MIT (KAIR), converted and measured, but it needs to be told the noise level and did worse than SCUNet on real noise (`docs/BENCHMARKS.md`). |
| `Microsoft.AI.DirectML` redistributable | See decision 2. |
| Any Python, PyTorch or CUDA runtime | Not needed by users; PyTorch is used only by the export scripts. |

## Planned, not yet shipped

| Model | For | Licence | Status |
| --- | --- | --- | --- |
| NAFNet (REDS deblurring) | Remove Blur | MIT | Weights are published only on Google Drive and Baidu, which the build environment could not reach. The menu entry is hidden until the model is added. |
| LaMa | Better scratch filling | Apache-2.0 | Optional upgrade over the built-in fill. |

## Obligations

- **Attribution**: `licenses/THIRD-PARTY-NOTICES.txt` lists every component and
  model with its licence and source, and is installed with the app. ONNX Runtime's
  own notices are installed next to it.
- **BSD-3-Clause and Apache-2.0**: the notices above satisfy the attribution and
  licence-text requirements; no NOTICE files are published by the model projects.
- **GPL v3** (the app itself): unchanged. Everything added is MIT, BSD or
  Apache-2.0 licensed, all of which can be combined with GPL v3 code.
- **Cost**: no component has royalties, usage fees or an API; everything runs on
  the user's computer.
