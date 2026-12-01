# Removes Morph: right-click menu, shortcuts, settings and program files.
$ErrorActionPreference = 'SilentlyContinue'
$dest = Join-Path $env:LOCALAPPDATA 'Programs\Morph'
$exe = Join-Path $dest 'morph.exe'

Get-Process morph | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
if (Test-Path $exe) { Start-Process $exe -ArgumentList '--remove-menu' -Wait }

Remove-Item (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Morph.lnk') -Force
Remove-Item (Join-Path ([Environment]::GetFolderPath('Programs')) 'Morph.lnk') -Force
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Morph' -Recurse -Force
Remove-Item (Join-Path $env:APPDATA 'Morph') -Recurse -Force
Remove-Item (Join-Path $env:LOCALAPPDATA 'Morph') -Recurse -Force

# This script lives in the folder it is deleting, so finish from a detached shell.
Start-Process cmd.exe -ArgumentList "/c timeout /t 2 /nobreak >nul & rmdir /s /q `"$dest`"" -WindowStyle Hidden
