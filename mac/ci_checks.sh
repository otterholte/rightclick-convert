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

# The AI tools as a user who added them and keeps them on another drive: the
# state file names the folder the build server made the models in, so
# nothing is downloaded and nothing is copied to the usual place.
DATA="$HOME/Library/Application Support/RightClick Convert"
mkdir -p "$DATA"
rm -rf "$DATA/models"
if [ -d "$ROOT/models-out" ]; then printf 'on\n%s\n' "$ROOT/models-out" > "$DATA/ai-tools.txt"; else rm -f "$DATA/ai-tools.txt"; fi

echo "== Finder extension"
# Listen to what the extension says as it starts.
MENU_LOG="$(mktemp /tmp/rcc-menu-log.XXXX)"
log stream --style compact --level info --predicate 'process == "RightClickConvertFinder" OR eventMessage CONTAINS "RightClickConvertFinder"' > "$MENU_LOG" 2>&1 &
LOG_PID=$!
sleep 3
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
if [ -d "$ROOT/models-out" ]; then
  if wait_for 30 grep -q "AI tools: added" "$MENU_LOG"; then
    pass "the Finder menu sees that the AI tools are added (it can read the app's state from inside its sandbox)"
  else
    fail "the Finder menu does not see the AI tools as added. What the extension logged:"
    grep -v "^Filtering\|^Timestamp" "$MENU_LOG" | tail -15 | cut -c1-300 | sed 's/^/    /'
  fi
fi
kill "$LOG_PID" 2>/dev/null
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
  wait_for 240 test -f "$E2E/Portrait-faces-enhanced.jpg" && pass "Enhance Faces from the menu link (models read from the folder the add-on names)" || fail "Enhance Faces: $(ls "$E2E")"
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

echo "== Without the AI add-on"
sleep 2
printf 'off\n\n' > "$DATA/ai-tools.txt"
cp "$ROOT/scripts/fixtures/portrait.jpg" "$E2E/Second.jpg"
open "$(link --quick remove-bg -- "$E2E/Second.jpg")"
sleep 10
shot app-add-ai-tools
# The app's own window is 1000 wide; the progress popup of a tool that ran would be 480.
size=$(osascript -e 'tell application "System Events" to get size of every window of (first process whose name is "rightclick-convert")' 2>/dev/null)
width=$(echo "$size" | cut -d, -f1 | tr -dc '0-9')
if [ "${width:-0}" -ge 700 ] && [ ! -f "$E2E/Second-no-background.png" ]; then
  pass "an AI tool clicked without the add-on opens the app window to add it (window: $size); nothing is downloaded behind the user's back"
else
  fail "an AI tool without the add-on: window size '$size', files: $(ls "$E2E" | grep Second)"
fi
[ ! -d "$DATA/models" ] && pass "nothing was put in the usual models folder" || fail "the usual models folder appeared: $(ls "$DATA/models")"
pkill -x rightclick-convert 2>/dev/null
open "$(link --quick resize-50 -- "$E2E/Second.jpg")"
wait_for 60 test -f "$E2E/Second-resized.jpg" && pass "Resize still works without the add-on" || fail "Resize without the add-on: $(ls "$E2E")"
sleep 8
pkill -x rightclick-convert 2>/dev/null

echo
echo "$fails check(s) failed"
exit $fails
