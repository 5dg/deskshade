<#
.SYNOPSIS
  Build stock RustDesk (Flutter desktop) from source on Windows x64.

.DESCRIPTION
  Mirrors RustDesk's CI job `build-for-windows-flutter` (.github/workflows/flutter-build.yml)
  and the bridge job (.github/workflows/bridge.yml). See docs/BUILD_NOTES.md.

  It builds in its own checkout ($SrcDir, git-ignored), never in vendor/.
  Run scripts/bootstrap-windows.ps1 first.

  Output: $SrcDir\flutter\build\windows\x64\runner\Release\rustdesk.exe
#>
[CmdletBinding()]
param(
  [string]$Repo = 'https://github.com/rustdesk/rustdesk',
  [string]$Commit = '104ef2a86505ba4988dd7dca040aa92de49ab139',
  [string]$SrcDir = (Join-Path $PSScriptRoot '..\build\rustdesk'),
  [string]$RustToolchain = '1.75',
  [string]$Triplet = 'x64-windows-static',
  [string]$BuildArgs = '--hwcodec --vram',
  [switch]$SkipVcpkg,
  [switch]$SkipBridge
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
function Write-Step($msg) { Write-Host "`n==> $msg" -ForegroundColor Cyan }
function Invoke-Native {
  param([Parameter(Mandatory)][string]$Exe, [string[]]$Arguments)
  & $Exe @Arguments
  if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') failed with exit code $LASTEXITCODE" }
}

# Pick up PATH and env changes from bootstrap without needing a new terminal.
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
foreach ($v in 'VCPKG_ROOT', 'LIBCLANG_PATH') {
  if (-not (Get-Item "env:$v" -ErrorAction SilentlyContinue)) {
    $val = [Environment]::GetEnvironmentVariable($v, 'User'); if ($val) { Set-Item "env:$v" $val }
  }
}

Write-Step 'Checking tools'
foreach ($t in 'git', 'cargo', 'rustup', 'flutter', 'python', 'clang') {
  if (-not (Get-Command $t -ErrorAction SilentlyContinue)) { throw "$t not found. Run scripts/bootstrap-windows.ps1" }
}
if (-not $env:VCPKG_ROOT) { throw 'VCPKG_ROOT not set. Run scripts/bootstrap-windows.ps1' }
$env:RUSTUP_TOOLCHAIN = $RustToolchain   # build.py calls plain `cargo`
Invoke-Native rustc @('--version')
Invoke-Native flutter @('--version')

Write-Step "Source $Repo @ $Commit -> $SrcDir"
New-Item -ItemType Directory -Force $SrcDir | Out-Null
$SrcDir = (Resolve-Path $SrcDir).Path
if (-not (Test-Path "$SrcDir\.git")) {
  Invoke-Native git @('-C', $SrcDir, 'init', '-q')
  Invoke-Native git @('-C', $SrcDir, 'remote', 'add', 'origin', $Repo)
}
$head = git -C $SrcDir rev-parse HEAD 2>$null
if ($head -ne $Commit) {
  Invoke-Native git @('-C', $SrcDir, 'fetch', '--depth', '1', 'origin', $Commit)
  Invoke-Native git @('-C', $SrcDir, 'checkout', '-q', '--force', $Commit)
}
Invoke-Native git @('-C', $SrcDir, 'submodule', 'update', '--init', '--recursive', '--depth', '1')
Set-Location $SrcDir

if (-not $SkipVcpkg) {
  Write-Step "vcpkg install ($Triplet); the first run builds ffmpeg/aom/libvpx and takes a while"
  $env:VCPKG_DEFAULT_HOST_TRIPLET = $Triplet
  Invoke-Native "$env:VCPKG_ROOT\vcpkg.exe" @('install', '--triplet', $Triplet, "--x-install-root=$env:VCPKG_ROOT\installed")
}

Write-Step 'Flutter: RustDesk custom engine + dropdown patch (once per Flutter SDK)'
$flutterRoot = Split-Path (Split-Path (Get-Command flutter).Source)
$marker = Join-Path $flutterRoot '.rustdesk-engine-patched'
if (-not (Test-Path $marker)) {
  Invoke-Native flutter @('precache', '--windows')
  $tmp = Join-Path $env:TEMP "rustdesk-engine-$([guid]::NewGuid())"
  New-Item -ItemType Directory $tmp | Out-Null
  Invoke-WebRequest 'https://github.com/rustdesk/engine/releases/download/main/windows-x64-release.zip' -OutFile "$tmp\engine.zip"
  Expand-Archive "$tmp\engine.zip" -DestinationPath "$tmp\engine"
  Copy-Item "$tmp\engine\*" "$flutterRoot\bin\cache\artifacts\engine\windows-x64-release\" -Recurse -Force
  Remove-Item $tmp -Recurse -Force
  $diff = Join-Path $SrcDir '.github\patches\flutter_3.24.4_dropdown_menu_enableFilter.diff'
  Invoke-Native git @('-C', $flutterRoot, 'apply', $diff)
  Set-Content $marker $Commit
} else { Write-Host '    already patched' }

if (-not $SkipBridge) {
  Write-Step 'flutter_rust_bridge codegen (1.80.1)'
  $have = cargo install --list | Out-String
  if ($have -notmatch 'cargo-expand v1\.0\.95') { Invoke-Native cargo @('install', 'cargo-expand', '--version', '1.0.95', '--locked') }
  if ($have -notmatch 'flutter_rust_bridge_codegen v1\.80\.1') {
    Invoke-Native cargo @('install', 'flutter_rust_bridge_codegen', '--version', '1.80.1', '--features', 'uuid', '--locked')
  }
  Push-Location flutter; Invoke-Native flutter @('pub', 'get'); Pop-Location
  Invoke-Native flutter_rust_bridge_codegen @('--rust-input', './src/flutter_ffi.rs',
    '--dart-output', './flutter/lib/generated_bridge.dart',
    '--c-output', './flutter/macos/Runner/bridge_generated.h')
}

Write-Step "build.py --portable --flutter --skip-portable-pack $BuildArgs"
$pyArgs = @('.\build.py', '--portable', '--flutter', '--skip-portable-pack') + ($BuildArgs -split ' ' | Where-Object { $_ })
Invoke-Native python $pyArgs

$out = Join-Path $SrcDir 'flutter\build\windows\x64\runner\Release\rustdesk.exe'
if (-not (Test-Path $out)) { throw "Build finished but $out is missing" }
Write-Host "`nBuilt: $out" -ForegroundColor Green
