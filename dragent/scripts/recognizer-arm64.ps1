# Sets up this PowerShell to build speech recognition for Windows on ARM.
# Its CPU code can't be compiled there by MSVC, so it alone is built with the
# Clang that Visual Studio comes with (the "C++ Clang Compiler for Windows"
# component), which always fits Visual Studio's own headers.
$ErrorActionPreference = "Stop"

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
function Find-InVisualStudio($path) {
    $found = & $vswhere -latest -products * -find $path | Select-Object -First 1
    if (-not $found) { throw "Visual Studio has no $path. Add its Clang and CMake components." }
    return $found
}
$clang = (Find-InVisualStudio "VC\Tools\Llvm\x64\bin\clang-cl.exe") -replace '\\', '/'
$ninja = Split-Path (Find-InVisualStudio "Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe")
$env:PATH += ";$ninja"
$env:CMAKE_GENERATOR = "Ninja"
# The spaces in the compiler's folder are quoted for the recognizer's build.
# Nothing here is made for one processor: any Windows on ARM can run it.
$env:TRANSCRIBE_CMAKE_ARGS = @(
    "-DGGML_NATIVE=OFF"
    "`"-DCMAKE_C_COMPILER=$clang`""
    "`"-DCMAKE_CXX_COMPILER=$clang`""
    "-DCMAKE_C_COMPILER_TARGET=arm64-pc-windows-msvc"
    "-DCMAKE_CXX_COMPILER_TARGET=arm64-pc-windows-msvc"
    # Checking the compiler by linking a program would need the ARM linker set up.
    "-DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY"
) -join " "
Write-Host "Speech recognition for ARM is built with $clang"
