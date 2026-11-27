<#
.SYNOPSIS
  Build the DeskShade installer for a public release, without leaking build-machine paths.

.DESCRIPTION
  rustc embeds absolute source paths in release binaries (for panic messages), for example
  C:\Users\<name>\.cargo\registry\... . --remap-path-prefix rewrites them, so the published exe
  doesn't contain the builder's username or folder layout. The script then checks the result.

  The installer also ships deskshade-cli.exe next to DeskShade. It is built first, copied to
  src-tauri\binaries\ under Tauri's sidecar name, and bundled via tauri.release.conf.json.

  Output: apps\shade\src-tauri\target\release\bundle\nsis\DeskShade_<ver>_x64-setup.exe
#>
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }

# When several prefixes match a path, rustc uses the last one, so the most specific prefixes go last.
$env:RUSTFLAGS = @(
  "--remap-path-prefix=$env:USERPROFILE=~",
  "--remap-path-prefix=$rustupHome=~/.rustup",
  "--remap-path-prefix=$cargoHome=~/.cargo",
  "--remap-path-prefix=$repo=deskshade"
) -join ' '

Push-Location (Join-Path $repo 'apps\shade')
try {
  pnpm install --frozen-lockfile
  if ($LASTEXITCODE) { throw 'pnpm install failed' }

  # deskshade-cli sidecar: Tauri wants it as binaries\<name>-<target triple>.exe
  Push-Location src-tauri
  try {
    cargo build --release --bin deskshade-cli
    if ($LASTEXITCODE) { throw 'building deskshade-cli failed' }
    $triple = ((rustc -vV) | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
    New-Item -ItemType Directory -Force binaries | Out-Null
    Copy-Item target\release\deskshade-cli.exe "binaries\deskshade-cli-$triple.exe" -Force
  } finally { Pop-Location }

  pnpm tauri build --config src-tauri/tauri.release.conf.json
  if ($LASTEXITCODE) { throw 'tauri build failed' }
} finally { Pop-Location }

$user = Split-Path $env:USERPROFILE -Leaf
foreach ($name in 'deskshade.exe', 'deskshade-cli.exe') {
  $exe = Join-Path $repo "apps\shade\src-tauri\target\release\$name"
  $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
  if ($text.IndexOf($user, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
    throw "$name still contains the build user's name ('$user'); don't publish it"
  }
}
Get-ChildItem (Join-Path $repo 'apps\shade\src-tauri\target\release\bundle\nsis') -Filter *-setup.exe |
  ForEach-Object { Write-Host "Release-ready: $($_.FullName) ($([math]::Round($_.Length / 1MB, 2)) MB)" -ForegroundColor Green }
