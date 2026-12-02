# Builds the installer and runs it quietly on this PC (for development).
#   powershell -ExecutionPolicy Bypass -File scripts\install.ps1 [-SkipBuild]
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'make_installer.ps1') -SkipBuild:$SkipBuild
$setup = Join-Path (Split-Path $PSScriptRoot -Parent) 'dist\RightClick-Convert-Setup.exe'
$p = Start-Process $setup -ArgumentList '/quiet' -PassThru -Wait
if ($p.ExitCode -ne 0) { throw 'The installer reported a problem.' }
# The installer starts "rightclick-convert.exe --setup-quiet"; give it a moment to finish.
Start-Sleep -Seconds 4
"Installed to $env:LOCALAPPDATA\Programs\RightClick Convert"