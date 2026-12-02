# Installs Morph for the current user. No administrator rights needed.
#   powershell -ExecutionPolicy Bypass -File scripts\install.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$dest = Join-Path $env:LOCALAPPDATA 'Programs\Morph'
$exe = Join-Path $dest 'morph.exe'

$needed = @(
  (Join-Path $root 'target\release\morph.exe'),
  (Join-Path $root 'target\release\morph_shell.dll'),
  (Join-Path $root 'vendor\ffmpeg.exe'),
  (Join-Path $root 'vendor\pdfium.dll')
)
foreach ($f in $needed) { if (-not (Test-Path $f)) { throw "Missing $f - build first." } }

# Close any running copy of the installed app so its files can be replaced.
# Unregistering the menu package first lets Windows release its library.
Get-AppxPackage -Name 'Morph.Converter' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue
Get-Process morph -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
Start-Sleep -Milliseconds 300

New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item $needed -Destination $dest -Force
Copy-Item (Join-Path $root 'crates\app\icons\icon.ico') -Destination $dest -Force
Copy-Item (Join-Path $PSScriptRoot 'uninstall.ps1') -Destination $dest -Force

# Shortcuts: Desktop and Start menu.
$shell = New-Object -ComObject WScript.Shell
$links = @(
  (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Morph.lnk'),
  (Join-Path ([Environment]::GetFolderPath('Programs')) 'Morph.lnk')
)
foreach ($l in $links) {
  $s = $shell.CreateShortcut($l)
  $s.TargetPath = $exe
  $s.WorkingDirectory = $dest
  $s.IconLocation = "$exe,0"
  $s.Description = 'Convert and compress files'
  $s.Save()
}

# Right-click menu in File Explorer.
$p = Start-Process $exe -ArgumentList '--install-menu' -PassThru -Wait
if ($p.ExitCode -ne 0) { Write-Warning 'The right-click menu could not be registered.' }

# Show up in Settings > Apps so it can be removed like any other program.
$un = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Morph'
New-Item $un -Force | Out-Null
$size = [int]((Get-ChildItem $dest -File | Measure-Object Length -Sum).Sum / 1KB)
Set-ItemProperty $un DisplayName 'Morph'
Set-ItemProperty $un DisplayVersion '1.0.0'
Set-ItemProperty $un Publisher 'Morph'
Set-ItemProperty $un DisplayIcon "$exe,0"
Set-ItemProperty $un InstallLocation $dest
Set-ItemProperty $un UninstallString "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$dest\uninstall.ps1`""
Set-ItemProperty $un NoModify 1 -Type DWord
Set-ItemProperty $un NoRepair 1 -Type DWord
Set-ItemProperty $un EstimatedSize $size -Type DWord

"Installed to $dest"
