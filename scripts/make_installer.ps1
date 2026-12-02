# Builds dist\Morph-Setup.exe: one file that installs Morph for the current user.
#   powershell -ExecutionPolicy Bypass -File scripts\make_installer.ps1 [-SkipBuild]
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

if (-not $SkipBuild) {
  cargo build --release
  if ($LASTEXITCODE -ne 0) { throw 'The app did not build.' }
}

$files = @(
  'target\release\morph.exe',
  'target\release\morph_shell.dll',
  'vendor\ffmpeg.exe',
  'vendor\pdfium.dll',
  'LICENSE',
  'licenses\THIRD-PARTY-NOTICES.txt'
)
foreach ($f in $files) { if (-not (Test-Path $f)) { throw "Missing $f" } }

# Stage in TEMP (short path, no spaces), zip, hand the zip to the setup crate.
$stage = Join-Path ([IO.Path]::GetTempPath()) 'morph-pkg'
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $files -Destination $stage
$zip = Join-Path $root 'crates\setup\payload\payload.zip'
New-Item -ItemType Directory -Force (Split-Path $zip) | Out-Null
Remove-Item $zip -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
Remove-Item $stage -Recurse -Force

cargo build --release -p morph-setup
if ($LASTEXITCODE -ne 0) { throw 'The installer did not build.' }

New-Item -ItemType Directory -Force (Join-Path $root 'dist') | Out-Null
$out = Join-Path $root 'dist\Morph-Setup.exe'
Copy-Item 'target\release\morph-setup.exe' $out -Force
"{0}  {1:N1} MB" -f $out, ((Get-Item $out).Length / 1MB)
