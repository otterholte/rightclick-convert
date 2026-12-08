# Benchmarks and quality comparisons

What the image tools cost in time and memory, how the model choices were made,
and what has not been measured yet.

## What was measured, and what was not

- **Measured**: every tool, through the same code the app runs (`rcc-cli`), on a
  4-core 2.3 GHz Xeon with 16 GB of memory and **no graphics card**. This is the
  slow end: a computer with no usable graphics card at all.
- **Measured on GitHub's build machines**: the same tools on Windows and on an
  Apple silicon Mac, as part of the automated tests (see the end of this page).
- **Not measured**: real graphics cards (Intel, AMD, Nvidia through DirectML) and
  Intel Macs. The graphics paths are written, and fall back to the processor when
  they fail, but their speed and memory use on real hardware are unknown until
  someone runs them. `rcc-cli --engine-info` reports whether the graphics backend
  works on a given computer.

Peak memory is for the whole program, measured by the operating system.

## Time and memory on a processor alone

| Tool | Picture | Time | Peak memory |
| --- | --- | ---: | ---: |
| Resize, half size | 4000×3000 | 0.1 s | 80 MB |
| Remove Metadata | 4000×3000 JPG | under 0.1 s | 13 MB |
| Upscale 4× (Standard) | 512×512 | 2.0 s | 200 MB |
| | 1024×768 | 5.5 s | 380 MB |
| | 2000×1500 (result 8000×6000) | 19 s | 600 MB |
| Upscale 2× (Fast) | 2000×1500 | 19 s | 440 MB |
| Upscale 4× High Quality | 160×160 | 3.4 s | 730 MB |
| | 451×300 | 16 s | 920 MB |
| Enhance Artwork | 451×300 | 5.2 s | 800 MB |
| Remove Background | 512×512 | 1.5 s | 1.2 GB |
| | 4000×3000 | 3.2 s | 1.3 GB |
| Remove Background, small model | 512×512 | 0.4 s | 320 MB |
| | 4000×3000 | 2.4 s | 480 MB |
| Enhance Faces | 512×512, one face | 2.0 s | 1.0 GB |
| Remove Noise | 256×256 | 7 s | 1.6 GB |
| | 512×512 | 12 s | 1.6 GB |
| | 1024×768 | 28 s | 1.6 GB |
| Repair Scratches | 512×512 | 1.2 s | 0.6 to 1.0 GB |
| | 2000×1500 | 2.1 s | 0.9 GB |
| Automatic Restoration | 512×512 old photo (scratches, noise, 4× upscale, one face) | 18 s | 1.6 GB |

What follows from this:

- **Everything fits in 8 GB with room to spare.** The largest job stays under
  2 GB. Memory does not grow with picture size, because large pictures are
  processed in tiles; a 1 GB limit instead of the default gave the same time for
  the 1024×768 upscale.
- **2× takes as long as 4×**: the model always enlarges 4×, and 2× shrinks the
  result. "2× Fast" is fast because of the model, not the factor.
- **Remove Noise is the slow one** on a processor: about 35 seconds per megapixel,
  so around 7 minutes for a 12-megapixel photo. On a graphics card this should be
  many times faster, but that is not measured yet. The window says so next to the
  tool, and the job can be cancelled at any point.
- **High Quality upscaling** is about 8 times slower than Standard, which is why
  Standard is the default and High Quality is a choice.

## How the models were chosen

### Upscaling

<img src="img/upscale.jpg" width="860" alt="A face from a 160-pixel photo: the original pixels, Lanczos, 4x Standard and 4x High Quality">

A 160-pixel photo, enlarged 4×. Lanczos (no AI) is blurry. Standard (Real-ESRGAN
General v3) gives clean edges in 0.3 s. High Quality (x4plus) adds texture in
3.4 s. Note the eyes: when a face is this small, an upscaler has to invent
detail, and it shows. That is what Enhance Faces and Automatic Restoration are
for, and why Automatic Restoration runs the face stage after upscaling.

The measured cost per 512×512 tile was 1.7 GB for the General v3 model and 26 GB
for x4plus, so x4plus is run in 256-pixel tiles and smaller.

### Background removal

<img src="img/background.jpg" width="860" alt="A portrait, the cut-out from the standard model and the cut-out from the small model">

| Model | Time, 512×512 | Memory | Result |
| --- | ---: | ---: | --- |
| IS-Net general use (170 MB) | 1.5 s | 1.2 GB | Clean edges, hair and the gap under the arm handled. **Default.** |
| U²-Net small (4 MB) | 0.4 s | 320 MB | Same subject, rougher edges. Offered as "Small model" for weak computers. |
| BiRefNet (lite) | | 12 GB | Best edges of the three, but far over the 8 GB target. Rejected. |
| BRIA RMBG 2.0 | | | Not tested: its licence needs a paid agreement for commercial use. |

The model's mask is refined against the picture itself (a guided filter) so the
edge follows the real outline, and edge pixels have the old background colour
taken out of them, which is what stops a coloured fringe on a new background.

### Noise

Noise was added to three clean photos and each model's result compared with the
clean original (PSNR in dB; higher is closer to the original).

| Photo and noise | Noisy | SCUNet | DRUNet told σ=15 | DRUNet told σ=25 | DRUNet told σ=40 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Astronaut, Gaussian σ=15 | 24.9 | 34.6 | **35.4** | 33.6 | 31.4 |
| Astronaut, Gaussian σ=30 | 19.2 | **32.2** | 22.0 | 29.1 | 30.4 |
| Astronaut, camera-like noise + JPEG | 23.2 | **32.5** | 25.1 | 28.7 | 30.8 |
| Coffee, Gaussian σ=15 | 25.1 | 33.5 | **34.7** | 32.4 | 30.2 |
| Coffee, Gaussian σ=30 | 19.5 | **31.1** | 22.4 | 28.9 | 29.1 |
| Coffee, camera-like noise + JPEG | 24.4 | **31.3** | 26.7 | 29.6 | 29.6 |
| Cat, Gaussian σ=15 | 24.6 | 34.7 | **35.2** | 32.7 | 30.4 |
| Cat, Gaussian σ=30 | 18.7 | **31.9** | 21.2 | 27.9 | 30.6 |
| Cat, camera-like noise + JPEG | 23.5 | **32.3** | 25.7 | 30.2 | 30.6 |

DRUNet is five times faster and wins by a little when it is told exactly the right
noise level, and loses badly when it is not. A right-click tool cannot ask the
user for a noise level, and real noise is not Gaussian. SCUNet needs no setting
and is the best or close to it in every row, so it was chosen despite its speed.
Light, Standard and Strong blend 60%, 85% and 100% of its result with the
original, so Light keeps some grain.

<img src="img/denoise.jpg" width="620" alt="A noisy photo and the same photo after Remove Noise">

NAFNet was the other candidate in the brief; its weights could not be fetched
from the build environment, so it was not measured.

### Faces

<img src="img/faces.jpg" width="620" alt="A soft, low-resolution face and the same face after Enhance Faces">

YuNet finds faces (232 KB, a few milliseconds); each is aligned, restored by
GFPGAN v1.4 at 512×512, and blended back through a soft-edged mask so only the
face changes. The default blend is 80% ("conservative mode"); Light is 55%,
Strong 100%. Faces that are already large and sharp are left alone, because
restoring them at 512 pixels would lose detail rather than add it.

### Scratches and Automatic Restoration

<img src="img/restore.jpg" width="860" alt="An old scratched photo, the scratches repaired, and the result of Automatic Restoration">

On synthetic damage (white scratches and dust drawn on two photos) the detector
found 93% and 70% of the damaged pixels and wrongly changed 0.1% of the clean
ones. The picture above shows the pattern: scratches over light and mid-tone
areas are found; a scratch across a very dark area (the helmet) can be missed.
The detector must be run with the photo's short side at 256 pixels, as its
authors do; at larger sizes it found almost nothing.

The repair fills the damage from its surroundings, coarse to fine. It is seamless
on thin scratches and dust, and smooth rather than textured on wide tears. LaMa
(Apache-2.0) would do better on those and is the planned upgrade.

Automatic Restoration on that photo chose: scratch repair, strong noise removal,
4× upscale, one face. Thresholds were set on photos with known amounts of noise
and blur, on the cautious side: a clean, large colour photo is left alone.

## On GitHub's build machines

Each build runs the image-tool tests twice: once with the graphics backend
allowed, once on the processor alone. The log of the latest run of the **Windows**
and **Mac** workflows shows, at the top of the tools group, whether the graphics
backend worked on that machine, and the time of each case.

BUILD-MACHINE-RESULTS

## Repeating these

```
rcc-cli --engine-info                          # backend, memory, models folder
rcc-cli --quiet --tool upscale-4x photo.jpg    # prints one line per file with "ms"
rcc-cli --plan old-photo.jpg                   # what Automatic Restoration would do
python scripts/run_tests.py tools              # every tool, with checks on the results
```
