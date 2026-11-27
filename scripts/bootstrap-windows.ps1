<#
.SYNOPSIS
  Install the Windows toolchain for building RustDesk (Flutter) and the shade.
  Safe to re-run: each step is skipped when it is already satisfied.

.DESCRIPTION
  Versions follow RustDesk's CI (.github/workflows/flutter-build.yml, bridge.yml);
  see RustDesk's .github/workflows/flutter-build.yml. Tools that are not system installers go under $DevRoot.

  Needs winget. Some installers ask for elevation (UAC).
#>
[CmdletBinding()]
param(
  [string]$DevRoot = "$env:USERPROFILE\dev",
  [string]$RustDeskRust = '1.75',
  [string]$LlvmVersion = '15.0.6',
  [string]$FlutterVersion = '3.24.5',
  [string]$VcpkgCommit = '9e593bb18ea69cc5095e012465dcd675a822ed0d'
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Write-Step($msg) { Write-Host "`n==> $msg" -ForegroundColor Cyan }

function Install-Winget {
  param([string]$Id, [string]$Version, [string]$Override)
  $listed = winget list --id $Id -e --disable-interactivity 2>$null | Out-String
  if ($listed -match [regex]::Escape($Id) -and (-not $Version -or $listed -match [regex]::Escape($Version))) {
    Write-Host "    $Id already installed"; return
  }
  $wingetArgs = @('install', '--id', $Id, '-e', '--source', 'winget', '--silent',
    '--accept-package-agreements', '--accept-source-agreements', '--disable-interactivity')
  if ($Version) { $wingetArgs += @('--version', $Version) }
  if ($Override) { $wingetArgs += @('--override', $Override) }
  & winget @wingetArgs
  # -1978335189 = already installed / no applicable upgrade
  if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne -1978335189) { throw "winget install $Id failed ($LASTEXITCODE)" }
}

function Update-SessionPath {
  $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
              [Environment]::GetEnvironmentVariable('Path', 'User')
}

function Set-UserEnv($name, $value) {
  [Environment]::SetEnvironmentVariable($name, $value, 'User')
  Set-Item -Path "env:$name" -Value $value
  Write-Host "    $name=$value"
}

function Add-UserPath($dir) {
  $p = [Environment]::GetEnvironmentVariable('Path', 'User')
  if (($p -split ';') -notcontains $dir) {
    [Environment]::SetEnvironmentVariable('Path', ($p.TrimEnd(';') + ';' + $dir), 'User')
  }
  if (($env:Path -split ';') -notcontains $dir) { $env:Path += ";$dir" }
}

New-Item -ItemType Directory -Force $DevRoot | Out-Null

Write-Step 'Visual Studio 2022 Build Tools (C++ workload + Windows SDK)'
Install-Winget -Id 'Microsoft.VisualStudio.2022.BuildTools' -Override `
  '--wait --quiet --norestart --nocache --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'

Write-Step "LLVM $LlvmVersion (libclang for bindgen)"
Install-Winget -Id 'LLVM.LLVM' -Version $LlvmVersion
Set-UserEnv 'LIBCLANG_PATH' 'C:\Program Files\LLVM\bin'

Write-Step 'Python 3.12 (RustDesk build.py)'
Install-Winget -Id 'Python.Python.3.12'

Write-Step 'Node.js LTS + pnpm (shade)'
Install-Winget -Id 'OpenJS.NodeJS.LTS'
Install-Winget -Id 'pnpm.pnpm'

Write-Step "Rust (rustup, stable + $RustDeskRust)"
Install-Winget -Id 'Rustlang.Rustup'
Update-SessionPath
Add-UserPath "$env:USERPROFILE\.cargo\bin"
rustup toolchain install stable --profile minimal
rustup toolchain install $RustDeskRust --profile minimal
rustup default stable

Update-SessionPath

Write-Step "Flutter $FlutterVersion -> $DevRoot\flutter"
$flutterDir = Join-Path $DevRoot 'flutter'
$flutterBin = Join-Path $flutterDir 'bin'
$haveFlutter = (Test-Path "$flutterBin\flutter.bat") -and
  ((git -C $flutterDir describe --tags --exact-match 2>$null) -eq $FlutterVersion)
if (-not $haveFlutter) {
  # A git checkout at the release tag, so that `flutter` reports the right version.
  if (Test-Path $flutterDir) { throw "$flutterDir exists but is not Flutter $FlutterVersion; remove it and re-run" }
  git clone --depth 1 --branch $FlutterVersion https://github.com/flutter/flutter.git $flutterDir
  if ($LASTEXITCODE -ne 0) { throw 'flutter clone failed' }
} else { Write-Host '    already present' }
Add-UserPath $flutterBin
& "$flutterBin\flutter.bat" config --no-analytics --enable-windows-desktop | Out-Null
& "$flutterBin\flutter.bat" --version

Write-Step "vcpkg @ $VcpkgCommit -> $DevRoot\vcpkg"
$vcpkgDir = Join-Path $DevRoot 'vcpkg'
if (-not (Test-Path "$vcpkgDir\.git")) {
  git clone https://github.com/microsoft/vcpkg.git $vcpkgDir
  if ($LASTEXITCODE -ne 0) { throw 'vcpkg clone failed' }
}
git -C $vcpkgDir fetch --quiet origin $VcpkgCommit
git -C $vcpkgDir checkout --quiet $VcpkgCommit
if (-not (Test-Path "$vcpkgDir\vcpkg.exe")) { & "$vcpkgDir\bootstrap-vcpkg.bat" -disableMetrics }
Set-UserEnv 'VCPKG_ROOT' $vcpkgDir

Write-Step 'Versions'
foreach ($c in @('rustc --version', "rustc +$RustDeskRust --version", 'cargo --version',
                 'clang --version', 'python --version', 'node --version', 'pnpm --version')) {
  try { $out = Invoke-Expression $c 2>&1 | Select-Object -First 1; Write-Host "    $c : $out" }
  catch { Write-Host "    $c : NOT FOUND" -ForegroundColor Yellow }
}
Write-Host "`nDone. Open a new terminal so PATH and env changes take effect."
