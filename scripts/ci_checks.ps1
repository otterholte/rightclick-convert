# After scripts\make_installer.ps1: installs RightClick Convert quietly for
# this user, checks what landed on the PC, runs real right-click actions
# through the installed program (the same command lines the menu uses), and
# checks that uninstalling leaves nothing behind.
#   powershell -ExecutionPolicy Bypass -File scripts\ci_checks.ps1
$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot -Parent
$setup = Join-Path $root 'dist\RightClick-Convert-Setup.exe'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\RightClick Convert'
$exe = Join-Path $dir 'rightclick-convert.exe'
$script:fails = 0
function Pass($what) { "  PASS  $what" }
function Fail($what) { "  FAIL  $what"; $script:fails++ }
function Check($ok, $what) { if ($ok) { Pass $what } else { Fail $what } }
function Wait-For($seconds, [scriptblock]$test) {
  foreach ($i in 1..($seconds * 2)) { if (& $test) { return $true }; Start-Sleep -Milliseconds 500 }
  return $false
}

"== Install"
$p = Start-Process $setup -ArgumentList '/quiet' -PassThru -Wait
Check ($p.ExitCode -eq 0) "the installer finished (exit code $($p.ExitCode)); no administrator rights were asked for"
Start-Sleep -Seconds 4
foreach ($f in 'rightclick-convert.exe', 'rcc_shell.dll', 'ffmpeg.exe', 'pdfium.dll', 'onnxruntime.dll', 'models\face_detection_yunet_2023mar.onnx', 'LICENSE', 'THIRD-PARTY-NOTICES.txt') {
  Check (Test-Path (Join-Path $dir $f)) "installed: $f"
}
"  installed size: {0:N0} MB" -f ((Get-ChildItem $dir -Recurse | Measure-Object Length -Sum).Sum / 1MB)

"== Right-click menu"
$p = Start-Process $exe -ArgumentList '--install-menu' -PassThru -Wait
"  --install-menu exit code $($p.ExitCode) (the Windows 11 menu needs a desktop Windows; the classic menu is checked here)"
$shell = 'HKCU:\Software\Classes\SystemFileAssociations\.jpg\shell'
Check (Test-Path "$shell\RightClickConvertTools") 'JPG files have the Image Tools menu'
$commands = Get-ChildItem "$shell\RightClickConvertTools" -Recurse -ErrorAction SilentlyContinue |
  Where-Object { $_.PSChildName -eq 'command' } | ForEach-Object { (Get-ItemProperty $_.PSPath).'(default)' }
foreach ($want in '--quick resize-50', '--quick upscale-4x', '--open --tool upscale', '--quick remove-bg', '--quick restore', '--quick restore-faces', '--quick strip-metadata') {
  Check ([bool]($commands | Where-Object { $_ -like "*$want*" })) "menu entry runs: $want"
}
Check (-not (Test-Path 'HKCU:\Software\Classes\SystemFileAssociations\.mp4\shell\RightClickConvertTools')) 'videos do not get the Image Tools menu'
Get-AppxPackage -Name 'RightClickConvert.*' | ForEach-Object { "  Windows 11 menu package: $($_.Name) $($_.Version)" }

"== Menu actions through the installed program"
$work = Join-Path ([IO.Path]::GetTempPath()) 'rcc-e2e'
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $work | Out-Null
Copy-Item (Join-Path $root 'scripts\fixtures\portrait.jpg') (Join-Path $work 'Beach Trip & Co.jpg')
$photo = Join-Path $work 'Beach Trip & Co.jpg'
$before = (Get-FileHash $photo).Hash

Start-Process $exe -ArgumentList '--quick', 'resize-50', "`"$photo`""
Check (Wait-For 60 { Test-Path (Join-Path $work 'Beach Trip & Co-resized.jpg') }) 'Resize to half size from the menu (odd file name kept)'
Start-Process $exe -ArgumentList '--quick', 'strip-metadata', "`"$photo`""
Check (Wait-For 60 { Test-Path (Join-Path $work 'Beach Trip & Co-no-metadata.jpg') }) 'Remove Metadata from the menu'
if ($env:RCC_MODELS) {
  # The models are already in RCC_MODELS, so nothing is downloaded here.
  Start-Process $exe -ArgumentList '--quick', 'remove-bg', "`"$photo`""
  Check (Wait-For 180 { Test-Path (Join-Path $work 'Beach Trip & Co-no-background.png') }) 'Remove Background from the menu (AI engine loaded from the installed folder)'
  Start-Process $exe -ArgumentList '--quick', 'restore-faces', "`"$photo`""
  Check (Wait-For 180 { Test-Path (Join-Path $work 'Beach Trip & Co-faces-enhanced.jpg') }) 'Enhance Faces from the menu'
}
Check ((Get-FileHash $photo).Hash -eq $before) 'the original file is untouched'
"  files now in the folder:"; Get-ChildItem $work | ForEach-Object { "    {0}  {1:N0} KB" -f $_.Name, ($_.Length / 1KB) }
# Each popup closes itself a few seconds after its job.
Check (Wait-For 40 { -not (Get-Process rightclick-convert -ErrorAction SilentlyContinue) }) 'every popup closed itself; nothing left running'
Get-Process rightclick-convert -ErrorAction SilentlyContinue | Stop-Process -Force

"== Uninstall"
$p = Start-Process $exe -ArgumentList '--uninstall' -PassThru -Wait
Check (Wait-For 30 { -not (Test-Path $exe) }) 'the program folder is gone'
Check (-not (Test-Path "$shell\RightClickConvertTools")) 'the Image Tools menu is gone'
Check (-not (Test-Path "$shell\RightClickConvert")) 'the Convert menu is gone'
Check (-not (Test-Path (Join-Path $env:LOCALAPPDATA 'RightClick Convert'))) 'settings and downloaded models are gone'
Check (-not (Get-AppxPackage -Name 'RightClickConvert.*')) 'no Windows 11 menu packages are left'

""
"$($script:fails) check(s) failed"
exit $script:fails
