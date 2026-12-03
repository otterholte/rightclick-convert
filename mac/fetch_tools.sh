#!/bin/bash
# Puts the Mac builds of FFmpeg and PDFium into vendor/ (both as universal
# binaries, for Apple Silicon and Intel Macs) and checks FFmpeg has every
# encoder RightClick Convert uses.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
V="$ROOT/vendor"
TMP="$(mktemp -d)"
mkdir -p "$V"

get() { # url out: retried, because downloads fail now and then
  for i in 1 2 3 4; do
    curl -fsSL --retry 3 -o "$2" "$1" && return 0
    echo "download failed ($i): $1"; sleep $((i * 5))
  done
  return 1
}

# FFmpeg: static GPL builds by Martin Riedl (ffmpeg.martin-riedl.de), one per architecture.
for arch in arm64 amd64; do
  get "https://ffmpeg.martin-riedl.de/redirect/latest/macos/$arch/release/ffmpeg.zip" "$TMP/ffmpeg-$arch.zip"
  mkdir -p "$TMP/$arch" && unzip -q -o "$TMP/ffmpeg-$arch.zip" -d "$TMP/$arch"
done
lipo -create "$TMP/arm64/ffmpeg" "$TMP/amd64/ffmpeg" -output "$V/ffmpeg"
chmod +x "$V/ffmpeg"

# PDFium: bblanchon/pdfium-binaries, already universal.
get "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-mac-univ.tgz" "$TMP/pdfium.tgz"
mkdir -p "$TMP/pdfium" && tar -xzf "$TMP/pdfium.tgz" -C "$TMP/pdfium"
cp "$TMP/pdfium/lib/libpdfium.dylib" "$V/libpdfium.dylib"

"$V/ffmpeg" -hide_banner -version | head -1
lipo -info "$V/ffmpeg" "$V/libpdfium.dylib"
missing=0
for enc in libx264 libmp3lame libopus libvorbis libwebp libvpx-vp9 libaom-av1 aac flac gif png; do
  if ! "$V/ffmpeg" -hide_banner -encoders 2>/dev/null | grep -qw -- "$enc"; then
    echo "MISSING encoder: $enc"; missing=1
  fi
done
"$V/ffmpeg" -hide_banner -decoders 2>/dev/null | grep -qw hevc || { echo "MISSING decoder: hevc (HEIC photos)"; missing=1; }
[ "$missing" = 0 ] && echo "FFmpeg has every encoder RightClick Convert uses"
exit $missing
