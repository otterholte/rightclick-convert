# Models

The AI models behind the image tools, and how each file is made.

| File | What it is |
| --- | --- |
| `manifest.json` | Every model the app knows: file name, size, SHA-256, licence, source, and where it is downloaded from. The app is built with this list inside it. |
| `bundled/` | The one model that ships inside the installer (the 232 KB face detector). |
| `export/` | Scripts that rebuild every model file from its official source. |

## Where the app gets a model

1. A `models` folder next to the program (what the installer bundles).
2. The user's models folder: `%LOCALAPPDATA%\RightClick Convert\models` on Windows,
   `~/Library/Application Support/RightClick Convert/models` on a Mac. Downloads go here.
3. If it is in neither, the tool asks to download it. Models that their authors
   already publish as ONNX come straight from the address in the manifest; the
   converted ones come from this project's `models-v1` release.

A download is checked against the manifest's SHA-256 and thrown away if it does
not match.

For testing: `RCC_MODELS` points the app at another models folder, and
`RCC_MODELS_URL` at another download address (a mirror, or a local folder
server).

## Rebuilding the files

```
pip install -r models/export/requirements.txt
python models/export/build.py --out models/out
```

`build.py` downloads each official checkpoint and network definition from a
pinned address, checks it against a pinned SHA-256 (`export/sources.json`), loads
the weights with `weights_only=True` so no code inside a checkpoint is run,
exports to ONNX (opset 17), checks that ONNX Runtime gives the same numbers as
PyTorch, and finally compares every file with `manifest.json`. With the pinned
package versions the output is identical byte for byte on any computer, which
is how the published files can be audited.

The **Models** workflow does this on every build and hands the files to the
tests. **Publish models** (run by hand in the Actions tab) puts them on the
`models-v1` release.

The resulting folder is also the complete offline package: copy it to a
computer without internet and use Settings > Import models, or
`rcc-cli --models import FOLDER`.

## Adding a model

1. Add its sources to `export/sources.json` (address and SHA-256) and an export
   script, or `passthrough` if it is already ONNX.
2. Add it to `EXPORTS` or `UPSTREAM` in `export/build.py`, run it, and put the
   file's size and SHA-256 in `manifest.json`.
3. Record its licence in `docs/LICENSING.md` and `licenses/THIRD-PARTY-NOTICES.txt`.

`rcc-cli --models list | install ID… | install all | remove ID… | import FOLDER`
manages models from a command line.
