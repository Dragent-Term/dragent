# Prints the folder of a CMake that can build speech recognition: the one that
# is installed, else a pinned copy downloaded once into target\tools.
$ErrorActionPreference = "Stop"

$found = Get-Command cmake -ErrorAction SilentlyContinue
if ($found) { return Split-Path $found.Source }

$version = "3.31.6"
if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") {
  $name = "windows-arm64"
  $sum = "fa648fd417f44e6cb08928964a480ade0d18df421f9b623639dba22f9b301e4e"
} else {
  $name = "windows-x86_64"
  $sum = "d163cd3ab4959b0a53fa8988f2ddbd2e6c501658201e6a154386bad9dbe4f836"
}
$tools = Join-Path (Split-Path $PSScriptRoot) "target\tools"
$folder = Join-Path $tools "cmake-$version-$name"
if (-not (Test-Path (Join-Path $folder "bin\cmake.exe"))) {
  Write-Host "Getting CMake $version, once ..."
  New-Item -ItemType Directory -Force $tools | Out-Null
  $zip = Join-Path $tools "cmake-$PID.zip"
  try {
    curl.exe -fsSL --retry 8 --retry-delay 15 --retry-all-errors -o $zip `
      "https://github.com/Kitware/CMake/releases/download/v$version/cmake-$version-$name.zip"
    if ($LASTEXITCODE -ne 0) { throw "Couldn't download CMake." }
    if ((Get-FileHash -Algorithm SHA256 $zip).Hash -ne $sum) { throw "The downloaded CMake is not the expected one." }
    Expand-Archive -Force $zip $tools
  } finally {
    Remove-Item -Force -ErrorAction SilentlyContinue $zip
  }
}
return Join-Path $folder "bin"
