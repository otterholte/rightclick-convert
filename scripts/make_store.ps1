# Builds dist\RightClick-Convert.msix, the package uploaded to the Microsoft Store.
# It is not signed here: the Store signs it after review.
#   powershell -ExecutionPolicy Bypass -File scripts\make_store.ps1 [-SkipBuild] [-RegisterLayout]
# -RegisterLayout installs the unpacked layout on this PC to try it (needs Developer Mode).
param([switch]$SkipBuild, [switch]$RegisterLayout)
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
  'crates\app\icons\icon.ico',
  'crates\app\icons\compress.ico',
  'crates\app\icons\tools.ico',
  'LICENSE',
  'licenses\THIRD-PARTY-NOTICES.txt'
)
foreach ($f in $files) { if (-not (Test-Path $f)) { throw "Missing $f (for onnxruntime.dll run scripts\fetch_ai_runtime.ps1)" } }

$layout = Join-Path $root 'dist\store\layout'
Remove-Item $layout -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force (Join-Path $layout 'Assets') | Out-Null
Copy-Item $files -Destination $layout
New-Item -ItemType Directory -Force (Join-Path $layout 'models') | Out-Null
Copy-Item 'models\bundled\*.onnx' -Destination (Join-Path $layout 'models')
# Tells the app and the menu library they are the Store copy (Windows adds the menu itself).
Set-Content -Path (Join-Path $layout 'store.mode') -Value 'Microsoft Store package' -Encoding ascii

# The manifest comes from the catalog, so every format the app reads gets the menu.
$manifest = & 'target\release\rcc-cli.exe' --store-manifest
if ($LASTEXITCODE -ne 0) { throw 'Could not write the manifest.' }
[IO.File]::WriteAllText((Join-Path $layout 'AppxManifest.xml'), ($manifest -join "`r`n"), (New-Object Text.UTF8Encoding $false))

# Tiles and Store logo, drawn from the 256px icon.
python scripts\store_assets.py (Join-Path $layout 'Assets')
if ($LASTEXITCODE -ne 0) { throw 'Could not draw the Store images.' }

if ($RegisterLayout) {
  Get-AppxPackage -Name 'HoltDesignCo.RightClickConvert' | Remove-AppxPackage
  Add-AppxPackage -Register (Join-Path $layout 'AppxManifest.xml')
  Get-AppxPackage -Name 'HoltDesignCo.RightClickConvert' | Select-Object Name, Version, InstallLocation
  return
}

$sdk = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\makeappx.exe' | Sort-Object FullName | Select-Object -Last 1
if (-not $sdk) { throw 'makeappx.exe not found: install the Windows SDK.' }
$out = Join-Path $root 'dist\RightClick-Convert.msix'
Remove-Item $out -ErrorAction SilentlyContinue
& $sdk.FullName pack /d $layout /p $out /o
if ($LASTEXITCODE -ne 0) { throw 'makeappx could not pack the layout.' }
"{0}  {1:N1} MB" -f $out, ((Get-Item $out).Length / 1MB)
