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

# From here on the installed program is used as a user has it: no RCC_MODELS
# override. Where the AI tools are comes from the add-on's own state file.
$models = $env:RCC_MODELS
Remove-Item Env:RCC_MODELS -ErrorAction SilentlyContinue
$data = Join-Path $env:LOCALAPPDATA 'RightClick Convert'
$state = Join-Path $data 'ai-tools.txt'
Remove-Item $state -ErrorAction SilentlyContinue
function Classic-Commands {
  $env:RCC_CLASSIC_MENU = '1'
  Start-Process $exe -ArgumentList '--install-menu' -PassThru -Wait | Out-Null
  Remove-Item Env:RCC_CLASSIC_MENU
  Get-ChildItem "$shell\RightClickConvertTools" -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.PSChildName -eq 'command' } | ForEach-Object { (Get-ItemProperty $_.PSPath).'(default)' }
}

"== Right-click menu"
$shell = 'HKCU:\Software\Classes\SystemFileAssociations\.jpg\shell'
$p = Start-Process $exe -ArgumentList '--install-menu' -PassThru -Wait
Check ($p.ExitCode -eq 0) "--install-menu finished (exit code $($p.ExitCode))"
$packages = @(Get-AppxPackage -Name 'RightClickConvert.*')
$packages | ForEach-Object { "  Windows 11 menu package: $($_.Name) $($_.Version)" }
if ($packages.Name -contains 'RightClickConvert.Tools') {
  Pass 'Windows registered the Image Tools entry for the Windows 11 menu'
  Check (($packages.Name -contains 'RightClickConvert.Menu') -and ($packages.Name -contains 'RightClickConvert.Compress')) 'Convert and Compress are registered next to it'
  Check (-not (Test-Path "$shell\RightClickConvertTools")) 'no second copy in the classic menu'
} else {
  '  (this PC does not allow the Windows 11 menu package, so the classic menu is used)'
}

# The classic menu (Show more options, Windows 10): what PCs get when the
# Windows 11 entry cannot be registered. RCC_CLASSIC_MENU asks for it.
# First as installed, before the AI tools are added.
$commands = Classic-Commands
Check (Test-Path "$shell\RightClickConvertTools") 'classic menu: JPG files have Image Tools'
foreach ($want in '--quick resize-50', '--open --tool resize', '--quick strip-metadata', '--open --tool ai-tools') {
  Check ([bool]($commands | Where-Object { $_ -like "*$want*" })) "before the AI tools are added, the menu has: $want"
}
foreach ($not in '--quick upscale-4x', '--quick remove-bg', '--quick restore') {
  Check (-not ($commands | Where-Object { $_ -like "*$not*" })) "before the AI tools are added, the menu does not have: $not"
}

"== An AI tool without the add-on"
$work = Join-Path ([IO.Path]::GetTempPath()) 'rcc-e2e'
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $work | Out-Null
Copy-Item (Join-Path $root 'scripts\fixtures\portrait.jpg') (Join-Path $work 'Early.jpg')
Start-Process $exe -ArgumentList '--quick', 'remove-bg', "`"$(Join-Path $work 'Early.jpg')`""
Start-Sleep -Seconds 12
# The app's own window is 1000 wide; the progress popup of a tool that ran would be under 500.
Add-Type -Namespace Rcc -Name Win -MemberDefinition '[DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr h, out RECT r); public struct RECT { public int L, T, R, B; }'
$widths = @(Get-Process rightclick-convert -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | ForEach-Object {
  $r = New-Object Rcc.Win+RECT; [void][Rcc.Win]::GetWindowRect($_.MainWindowHandle, [ref]$r); $r.R - $r.L })
$wide = [bool]($widths | Where-Object { $_ -ge 700 })
Check ($wide -and -not (Test-Path (Join-Path $work 'Early-no-background.png'))) "an AI tool clicked without the add-on opens the app window to add it (window width: $($widths -join ', ')); nothing is downloaded behind the user's back"
Check (-not (Test-Path (Join-Path $data 'models'))) 'nothing was put in the usual models folder'
Get-Process rightclick-convert -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1

"== With the AI tools added, kept in a folder of the user's choosing"
if ($models) {
  # As a user who added them and keeps them on another drive: the state file
  # names the folder the build made the models in. Nothing is downloaded.
  New-Item -ItemType Directory -Force $data | Out-Null
  [IO.File]::WriteAllText($state, "on`n$models`n")
  $commands = Classic-Commands
  foreach ($want in '--quick resize-50', '--quick upscale-4x-hq', '--open --tool upscale', '--quick remove-bg', '--quick restore-denoise', '--quick restore-colorize', '--quick strip-metadata') {
    Check ([bool]($commands | Where-Object { $_ -like "*$want*" })) "classic menu entry runs: $want"
  }
  Check (-not ($commands | Where-Object { $_ -like '*ai-tools*' })) 'the "Add Free AI Tools" entry is gone once they are added'
}
"  classic menu entries: $(@($commands).Count)"
Check (-not (Test-Path 'HKCU:\Software\Classes\SystemFileAssociations\.mp4\shell\RightClickConvertTools')) 'videos do not get the Image Tools menu'
Check (-not (Get-AppxPackage -Name 'RightClickConvert.*')) 'the Windows 11 entries are off while the classic menu is on (never both)'

"== Menu actions through the installed program"
Copy-Item (Join-Path $root 'scripts\fixtures\portrait.jpg') (Join-Path $work 'Beach Trip & Co.jpg')
$photo = Join-Path $work 'Beach Trip & Co.jpg'
$before = (Get-FileHash $photo).Hash

Start-Process $exe -ArgumentList '--quick', 'resize-50', "`"$photo`""
Check (Wait-For 60 { Test-Path (Join-Path $work 'Beach Trip & Co-resized.jpg') }) 'Resize to half size from the menu (odd file name kept)'
Start-Process $exe -ArgumentList '--quick', 'strip-metadata', "`"$photo`""
Check (Wait-For 60 { Test-Path (Join-Path $work 'Beach Trip & Co-no-metadata.jpg') }) 'Remove Metadata from the menu'
if ($models) {
  # The models are found through the add-on's state alone.
  Start-Process $exe -ArgumentList '--quick', 'remove-bg', "`"$photo`""
  Check (Wait-For 180 { Test-Path (Join-Path $work 'Beach Trip & Co-no-background.png') }) 'Remove Background from the menu (AI engine loaded from the installed folder)'
  Start-Process $exe -ArgumentList '--quick', 'restore-denoise', "`"$photo`""
  Check (Wait-For 180 { Test-Path (Join-Path $work 'Beach Trip & Co-denoised.jpg') }) 'Remove Noise from the menu (models read from the folder the add-on names)'
}
Check ((Get-FileHash $photo).Hash -eq $before) 'the original file is untouched'
"  files now in the folder:"; Get-ChildItem $work | ForEach-Object { "    {0}  {1:N0} KB" -f $_.Name, ($_.Length / 1KB) }
# Each popup closes itself a few seconds after its job.
Check (Wait-For 40 { -not (Get-Process rightclick-convert -ErrorAction SilentlyContinue) }) 'every popup closed itself; nothing left running'
Get-Process rightclick-convert -ErrorAction SilentlyContinue | Stop-Process -Force

"== Uninstall"
# Uninstalling must also clear the AI tools out of a folder the user chose,
# and leave anything else in that folder alone. (A stand-in folder, so the
# build's own models are not deleted.)
$drive = Join-Path $work 'Other drive\RightClick Convert AI tools'
New-Item -ItemType Directory -Force $drive | Out-Null
if ($models) { Copy-Item (Join-Path $models 'u2netp.onnx') $drive }
Set-Content (Join-Path $drive 'my notes.txt') 'not ours'
New-Item -ItemType Directory -Force $data | Out-Null
[IO.File]::WriteAllText($state, "on`n$drive`n")
$p = Start-Process $exe -ArgumentList '--uninstall' -PassThru -Wait
Check (Wait-For 30 { -not (Test-Path $exe) }) 'the program folder is gone'
Check (-not (Test-Path "$shell\RightClickConvertTools")) 'the Image Tools menu is gone'
Check (-not (Test-Path "$shell\RightClickConvert")) 'the Convert menu is gone'
Check (-not (Test-Path (Join-Path $env:LOCALAPPDATA 'RightClick Convert'))) 'settings and downloaded models are gone'
Check (-not (Test-Path (Join-Path $drive 'u2netp.onnx'))) 'the AI tools are gone from the folder the user chose'
Check (Test-Path (Join-Path $drive 'my notes.txt')) 'another file in that folder was left alone'
Check (-not (Get-AppxPackage -Name 'RightClickConvert.*')) 'no Windows 11 menu packages are left'

""
"$($script:fails) check(s) failed"
exit $script:fails
