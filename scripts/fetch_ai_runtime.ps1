# Puts ONNX Runtime (the engine that runs the AI image tools) into vendor\.
#   powershell -ExecutionPolicy Bypass -File scripts\fetch_ai_runtime.ps1
#
# It is the DirectML build from Microsoft's NuGet package, pinned by version
# and SHA-256. Only onnxruntime.dll (MIT) is taken. DirectML itself is the
# copy that is part of Windows, in System32: the separately downloadable
# DirectML.dll has a Microsoft licence that does not mix with the GPL (see
# docs\LICENSING.md), so it is not shipped.
$ErrorActionPreference = 'Stop'
$version = '1.24.4'
$sha256 = '57e9f11b73437bef7a309496135d4c1f96b1a8e9ddba60013fa27bfc1d788681'
$url = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/$version/microsoft.ml.onnxruntime.directml.$version.nupkg"

$root = Split-Path $PSScriptRoot -Parent
$vendor = Join-Path $root 'vendor'
New-Item -ItemType Directory -Force $vendor | Out-Null
$pkg = Join-Path ([IO.Path]::GetTempPath()) "onnxruntime-directml-$version.zip"

if (-not (Test-Path $pkg) -or (Get-FileHash $pkg -Algorithm SHA256).Hash -ne $sha256) {
  $ProgressPreference = 'SilentlyContinue'
  Invoke-WebRequest -Uri $url -OutFile $pkg -UseBasicParsing
}
$got = (Get-FileHash $pkg -Algorithm SHA256).Hash.ToLower()
if ($got -ne $sha256) { throw "ONNX Runtime download does not match its checksum ($got)." }

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($pkg)
try {
  $want = @{
    'runtimes/win-x64/native/onnxruntime.dll' = 'onnxruntime.dll'
    'LICENSE'                                 = 'onnxruntime-LICENSE.txt'
    'ThirdPartyNotices.txt'                   = 'onnxruntime-ThirdPartyNotices.txt'
  }
  foreach ($name in $want.Keys) {
    $entry = $zip.Entries | Where-Object { $_.FullName -eq $name }
    if (-not $entry) { throw "The package has no $name." }
    [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $vendor $want[$name]), $true)
  }
} finally { $zip.Dispose() }
"ONNX Runtime $version (DirectML build) is in $vendor"
