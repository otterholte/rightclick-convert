# Puts FFmpeg and PDFium into vendor\ (they are not kept in git).
#   powershell -ExecutionPolicy Bypass -File scripts\fetch_tools.ps1
# FFmpeg: the "essentials" build by Gyan Doshi (GPL v3). PDFium: bblanchon/pdfium-binaries.
# For the AI image tools also run scripts\fetch_ai_runtime.ps1.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Split-Path $PSScriptRoot -Parent
$vendor = Join-Path $root 'vendor'
$tmp = Join-Path ([IO.Path]::GetTempPath()) 'rcc-fetch'
Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $vendor, $tmp | Out-Null

function Get-File($url, $out) {
  foreach ($i in 1..4) {
    try { Invoke-WebRequest -Uri $url -OutFile $out -UseBasicParsing; return } catch { "download failed ($i): $url"; Start-Sleep -Seconds ($i * 5) }
  }
  throw "Could not download $url"
}

Get-File 'https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip' "$tmp\ffmpeg.zip"
Expand-Archive "$tmp\ffmpeg.zip" -DestinationPath "$tmp\ffmpeg"
Copy-Item (Get-ChildItem "$tmp\ffmpeg" -Recurse -Filter ffmpeg.exe | Select-Object -First 1).FullName (Join-Path $vendor 'ffmpeg.exe') -Force

Get-File 'https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-x64.tgz' "$tmp\pdfium.tgz"
New-Item -ItemType Directory -Force "$tmp\pdfium" | Out-Null
tar -xzf "$tmp\pdfium.tgz" -C "$tmp\pdfium"
if ($LASTEXITCODE -ne 0) { throw 'Could not unpack PDFium.' }
Copy-Item "$tmp\pdfium\bin\pdfium.dll" (Join-Path $vendor 'pdfium.dll') -Force

& (Join-Path $vendor 'ffmpeg.exe') -hide_banner -version | Select-Object -First 1
$encoders = & (Join-Path $vendor 'ffmpeg.exe') -hide_banner -encoders 2>$null
$missing = @('libx264', 'libmp3lame', 'libopus', 'libvorbis', 'libwebp', 'libvpx-vp9', 'libaom-av1', 'aac', 'flac', 'gif', 'png') |
  Where-Object { -not ($encoders -match "\s$([regex]::Escape($_))\s") }
if ($missing) { throw "FFmpeg is missing encoders: $($missing -join ', ')" }
'FFmpeg has every encoder RightClick Convert uses'
Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
