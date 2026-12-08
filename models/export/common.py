"""Shared helpers for the model export scripts.

Every source file (official weights, upstream network definitions) is fetched
from a pinned URL and checked against a pinned SHA-256 before it is used, so
an export can be repeated and audited. Weights are loaded with
``weights_only=True``: no code inside a checkpoint is ever run.
"""
import hashlib, json, os, sys, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CACHE = Path(os.environ.get("RCC_EXPORT_CACHE", ROOT / "cache"))
OUT = Path(os.environ.get("RCC_EXPORT_OUT", ROOT / "out"))
SOURCES = json.loads((ROOT / "sources.json").read_text())
OPSET = 17


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def fetch(name: str) -> Path:
    """Local path of a pinned source file, downloading it if needed."""
    src = SOURCES[name]
    path = CACHE / src.get("file", name)
    path.parent.mkdir(parents=True, exist_ok=True)
    if not path.exists():
        print(f"downloading {src['url']}", flush=True)
        tmp = path.with_suffix(path.suffix + ".part")
        with urllib.request.urlopen(src["url"]) as r, open(tmp, "wb") as f:
            while chunk := r.read(1 << 20):
                f.write(chunk)
        tmp.rename(path)
    got = sha256(path)
    if got != src["sha256"]:
        sys.exit(f"{name}: checksum mismatch\n  expected {src['sha256']}\n  got      {got}")
    if "member" in src:
        # One file out of a (checked) zip archive.
        import zipfile
        inner = CACHE / name
        if not inner.exists():
            with zipfile.ZipFile(path) as z, z.open(src["member"]) as r, open(inner, "wb") as f:
                while chunk := r.read(1 << 20):
                    f.write(chunk)
        return inner
    return path


def load_module(name: str, replace=()):
    """Import an upstream network definition from its pinned source file.
    `replace` is a list of (old, new) text edits, used to drop imports of
    training frameworks the definition does not need for inference."""
    import types
    text = fetch(name).read_text()
    for old, new in replace:
        if old not in text:
            sys.exit(f"{name}: expected to find {old!r}")
        text = text.replace(old, new)
    mod = types.ModuleType(name.replace(".py", ""))
    mod.__file__ = name
    sys.modules[mod.__name__] = mod
    exec(compile(text, name, "exec"), mod.__dict__)
    return mod


def load_weights(name: str, key=None):
    import torch
    ckpt = torch.load(fetch(name), map_location="cpu", weights_only=True)
    if key:
        ckpt = ckpt[key]
    return ckpt


def export(model, example, out_name: str, dynamic_hw=True, input_names=("input",), output_names=("output",), dynamic=None, fold=True):
    """Write `out_name` and check that ONNX Runtime reproduces PyTorch.

    `fold=False` keeps batch normalisation as its own step instead of folding
    it into the convolution before it. Folding is arithmetic done at export
    time, and its last bits depend on the processor doing it; without it the
    file comes out the same, byte for byte, on any computer. (ONNX Runtime
    folds it anyway when it loads the model.)"""
    import numpy as np, onnx, onnxruntime as ort, torch
    OUT.mkdir(parents=True, exist_ok=True)
    path = OUT / out_name
    model.eval()
    args = example if isinstance(example, tuple) else (example,)
    if dynamic is None:
        dynamic = {n: {0: "batch", 2: "height", 3: "width"} for n in (*input_names, *output_names)} if dynamic_hw else None
    with torch.no_grad():
        torch.onnx.export(model, args, str(path), opset_version=OPSET, input_names=list(input_names),
                          output_names=list(output_names), dynamic_axes=dynamic, do_constant_folding=fold, dynamo=False,
                          training=torch.onnx.TrainingMode.EVAL if fold else torch.onnx.TrainingMode.PRESERVE)
        want = model(*args)
    m = onnx.load(str(path))
    onnx.checker.check_model(str(path))
    # One self-contained file, with where it came from written inside it.
    meta = {"exported_by": "rightclick-convert models/export", "source": out_name}
    del m.metadata_props[:]
    for k, v in meta.items():
        p = m.metadata_props.add(); p.key, p.value = k, v
    m.producer_name, m.producer_version, m.doc_string = "rightclick-convert", "1", ""
    onnx.save(m, str(path))
    sess = ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    got = sess.run(None, {n: a.numpy() for n, a in zip(input_names, args)})[0]
    want = (want[0] if isinstance(want, (tuple, list)) else want).numpy()
    err = float(np.abs(got - want).max())
    # Rounding differs a little between processors; judge it against the
    # size of the output (DDColor's colour channels run to about 100).
    limit = 2e-3 * max(1.0, float(np.abs(want).max()))
    print(f"{out_name}: {path.stat().st_size / 1e6:.1f} MB, max |onnx - torch| = {err:.2e} (limit {limit:.1e})", flush=True)
    if not err < limit:
        sys.exit(f"{out_name}: ONNX output differs from PyTorch")
    return path


def passthrough(name: str, out_name: str = None):
    """A model that upstream already publishes as ONNX: verified and copied."""
    import shutil
    OUT.mkdir(parents=True, exist_ok=True)
    dst = OUT / (out_name or name)
    shutil.copyfile(fetch(name), dst)
    print(f"{dst.name}: {dst.stat().st_size / 1e6:.1f} MB (upstream ONNX, unchanged)", flush=True)
    return dst
