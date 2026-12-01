"""Shows when each event of a conversion arrives. Usage: timing.py ARGS..."""
import json, shutil, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
out = ROOT / "testdata" / "out" / "_timing"
shutil.rmtree(out, ignore_errors=True)
t0 = time.time()
p = subprocess.Popen([str(ROOT / "target/release/morph-cli.exe"), *sys.argv[1:], "--out", str(out)],
                     stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace")
for line in p.stdout:
    e = json.loads(line)
    if e["type"] != "itemProgress":
        extra = e.get("error") or e.get("ms") or ""
        print(f"  {time.time() - t0:6.2f}s  {e['type']:12} {e.get('index', '')} {extra}")
p.wait()
print(f"  {time.time() - t0:6.2f}s  process exit")
