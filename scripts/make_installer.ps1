# Builds dist\RightClick-Convert-Setup.exe: one file that installs RightClick Convert for the current user.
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
  'target\release\rightclick-convert.exe',
  'target\release\rcc_shell.dll',
  'vendor\ffmpeg.exe',
  'vendor\pdfium.dll',
  'vendor\onnxruntime.dll',
  'vendor\onnxruntime-LICENSE.txt',
  'vendor\onnxruntime-ThirdPartyNotices.txt',
  'LICENSE',
  'licenses\THIRD-PARTY-NOTICES.txt'
)
foreach ($f in $files) { if (-not (Test-Path $f)) { throw "Missing $f (for onnxruntime.dll run scripts\fetch_ai_runtime.ps1)" } }

# Stage in TEMP (short path, no spaces), zip, hand the zip to the setup crate.
$stage = Join-Path ([IO.Path]::GetTempPath()) 'rcc-pkg'
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $files -Destination $stage
# The small model every face tool needs comes with the app; the large ones
# are downloaded the first time a tool is used.
New-Item -ItemType Directory -Force (Join-Path $stage 'models') | Out-Null
Copy-Item 'models\bundled\*.onnx' -Destination (Join-Path $stage 'models')
$zip = Join-Path $root 'crates\setup\payload\payload.zip'
New-Item -ItemType Directory -Force (Split-Path $zip) | Out-Null
Remove-Item $zip -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
Remove-Item $stage -Recurse -Force

cargo build --release -p rcc-setup
if ($LASTEXITCODE -ne 0) { throw 'The installer did not build.' }

New-Item -ItemType Directory -Force (Join-Path $root 'dist') | Out-Null
$out = Join-Path $root 'dist\RightClick-Convert-Setup.exe'
Copy-Item 'target\release\rcc-setup.exe' $out -Force
"{0}  {1:N1} MB" -f $out, ((Get-Item $out).Length / 1MB)
