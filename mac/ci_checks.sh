#!/bin/bash
# After mac/build.sh, on a Mac with a logged-in desktop (GitHub's Mac runners
# have one): installs the app, turns the Finder extension on, and drives a
# real right-click hand-over through the rightclickconvert:// link exactly as
# the Finder menu sends it. Screenshots go to dist/mac/shots.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/dist/mac/RightClick Convert.app"
APP="/Applications/RightClick Convert.app"
APPEX="$APP/Contents/PlugIns/RightClickConvertFinder.appex"
SHOTS="$ROOT/dist/mac/shots" && mkdir -p "$SHOTS"
fails=0
pass() { echo "  PASS  $1"; }
fail() { echo "  FAIL  $1"; fails=$((fails + 1)); }
shot() { screencapture -x "$SHOTS/$1.png" 2>/dev/null || true; }
wait_for() { # seconds, then a test command
  local n=$1; shift
  for _ in $(seq 1 "$n"); do "$@" && return 0; sleep 1; done
  return 1
}

echo "== Install"
rm -rf "$APP" && cp -R "$SRC" "$APP"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP"
codesign --verify --deep --strict "$APP" && pass "signature is valid" || fail "signature"

echo "== Finder extension"
pluginkit -a "$APPEX"
pluginkit -e use -i app.rightclickconvert.finder
if wait_for 15 sh -c 'pluginkit -m -i app.rightclickconvert.finder | grep -q "^+"'; then
  pass "macOS lists the Finder extension as turned on: $(pluginkit -m -v -i app.rightclickconvert.finder | head -1 | xargs)"
else
  fail "Finder extension is not turned on: $(pluginkit -m -v -i app.rightclickconvert.finder)"
fi
open "$HOME"
if wait_for 30 pgrep -x RightClickConvertFinder > /dev/null; then
  pass "Finder started the extension (it passed macOS's sandbox and signature checks)"
else
  fail "Finder did not start the extension"
  log show --last 2m --predicate 'process == "pkd" OR process == "Finder"' --style compact 2>/dev/null | grep -i -m 20 rightclick || true
fi
shot finder

echo "== Right-click hand-over (the link the Finder menu opens)"
E2E="$(mktemp -d /tmp/rcc-e2e.XXXX)"
cp "$ROOT/testdata/in/photo.jpg" "$E2E/Beach Trip & Co.jpg"
cp "$ROOT/testdata/in/phone.heic" "$E2E/IMG_0001.heic"
cp "$ROOT/testdata/in/clip.mp4" "$E2E/clip.mp4"
link() { # args... -- paths...
  python3 -c 'import sys, urllib.parse as u; print("rightclickconvert://run?" + "&".join("a=" + u.quote(a, safe="-._~/") for a in sys.argv[1:]))' "$@"
}

open "$(link --quick png -- "$E2E/Beach Trip & Co.jpg")"
sleep 2; shot toast-convert
wait_for 60 test -f "$E2E/Beach Trip & Co (PNG).png" && pass "JPG -> PNG from the menu link (odd file name kept)" || fail "JPG -> PNG: $(ls "$E2E")"

open "$(link --quick jpg -- "$E2E/IMG_0001.heic")"
wait_for 60 test -f "$E2E/IMG_0001 (JPG).jpg" && pass "HEIC -> JPG from the menu link" || fail "HEIC -> JPG: $(ls "$E2E")"
sleep 1; shot toast-done
echo "  app copies running:"; ps -axo pid,args | grep "[r]ightclick-convert" | sed 's/^/    /'
echo "  their windows (name, position, size):"
osascript -e 'tell application "System Events" to get {name, position, size} of every window of (every process whose unix id is not 0 and name is "rightclick-convert")' 2>&1 | sed 's/^/    /'
echo "  in the Dock / app switcher:"; lsappinfo list 2>/dev/null | grep -A3 -i "rightclick" | grep -i "name\|type" | sed 's/^/    /'

before=$(ls "$E2E" | wc -l)
open "$(link --quick compress -- "$E2E/clip.mp4")"
wait_for 120 sh -c "[ \$(ls '$E2E' | wc -l) -gt $before ]" && pass "Compress video from the menu link: $(ls "$E2E" | grep -v '^clip.mp4$' | grep -i mp4)" || fail "Compress video: $(ls "$E2E")"

echo "== Image tools from the menu link"
# The app looks for models in its own folder in the user's Library; the build
# server puts the ones it built there, so nothing is downloaded.
if [ -d "$ROOT/models-out" ]; then
  mkdir -p "$HOME/Library/Application Support/RightClick Convert/models"
  cp "$ROOT"/models-out/*.onnx "$HOME/Library/Application Support/RightClick Convert/models/"
fi
cp "$ROOT/scripts/fixtures/portrait.jpg" "$E2E/Portrait.jpg"
open "$(link --quick resize-50 -- "$E2E/Portrait.jpg")"
wait_for 60 test -f "$E2E/Portrait-resized.jpg" && pass "Resize to half size from the menu link" || fail "Resize: $(ls "$E2E")"
open "$(link --quick strip-metadata -- "$E2E/Portrait.jpg")"
wait_for 60 test -f "$E2E/Portrait-no-metadata.jpg" && pass "Remove Metadata from the menu link" || fail "Remove Metadata: $(ls "$E2E")"
if [ -d "$ROOT/models-out" ]; then
  open "$(link --quick remove-bg -- "$E2E/Portrait.jpg")"
  sleep 2; shot toast-tool
  wait_for 240 test -f "$E2E/Portrait-no-background.png" && pass "Remove Background from the menu link (AI engine loaded from inside the app)" || fail "Remove Background: $(ls "$E2E")"
  open "$(link --quick restore-faces -- "$E2E/Portrait.jpg")"
  wait_for 240 test -f "$E2E/Portrait-faces-enhanced.jpg" && pass "Enhance Faces from the menu link" || fail "Enhance Faces: $(ls "$E2E")"
fi

open "$(link --quick jpg -- "$E2E/Beach Trip & Co (PNG).png")"
wait_for 60 test -f "$E2E/Beach Trip & Co (JPG).jpg" && pass "converting a converted file swaps the tag: Beach Trip & Co (JPG).jpg" || fail "tag swap: $(ls "$E2E")"
sleep 3; shot toast-last
# Each popup closes itself 5 seconds after its job; nothing should be left.
sleep 10
if pgrep -fl "rightclick-convert"; then fail "copies of the app were left running"; else pass "every popup closed itself; no copies left running"; fi

echo "== App window"
pkill -x rightclick-convert 2>/dev/null
open "$APP"
sleep 8
shot app-window
osascript -e 'tell application "System Events" to get name of every window of (first process whose name is "rightclick-convert")' 2>/dev/null \
  && pass "the app window opened" || echo "  (could not list windows; see the screenshot)"
pkill -x rightclick-convert 2>/dev/null
sleep 2
open "$(link --open --tool upscale -- "$E2E/Portrait.jpg")"
sleep 8
shot app-image-tools
pgrep -x rightclick-convert > /dev/null && pass "Custom Resolution opened the app window" || fail "Custom Resolution did not open the app"
pkill -x rightclick-convert 2>/dev/null

echo
echo "$fails check(s) failed"
exit $fails
