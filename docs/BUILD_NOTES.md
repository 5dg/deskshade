# Build notes

Record every build failure here with the exact error and the fix.

The expected toolchains, taken from RustDesk's CI (`.github/workflows/flutter-build.yml`, `bridge.yml`):

- **RustDesk** needs Rust **1.75**, LLVM 15.0.6, Flutter **3.24.5** (on Windows with RustDesk's custom engine zip and a dropdown patch), vcpkg @ `9e593bb1`, and flutter_rust_bridge_codegen 1.80.1 (codegen run under Flutter 3.22.3).
- **The shade** (`apps/shade`) needs Rust stable, Node 20+ and pnpm. WebView2 is preinstalled on Windows 11.

## Windows setup from a clean machine

```powershell
powershell -ExecutionPolicy Bypass -File scripts\bootstrap-windows.ps1   # toolchains; a UAC prompt or two
# open a new terminal so PATH changes take effect

# the shade
cd apps\shade
pnpm install
pnpm tauri dev                  # dev, with hot reload
pnpm tauri build --no-bundle    # -> src-tauri\target\release\deskshade.exe

# stock RustDesk from source (Phase 1; not yet run)
powershell -ExecutionPolicy Bypass -File scripts\build-rustdesk.ps1
```

## Log

### 2026-11-27: bootstrap on Windows 11 Pro 26200
- **Python:** `python` on a fresh Windows is a Microsoft Store stub (`WindowsApps\python.exe`) that prints "Python was not found". Install real Python (the bootstrap does this) and open a new terminal.
- **RustDesk via winget:** RustDesk is **not in the winget catalog** (`winget search rustdesk --source winget` finds nothing). Use the signed MSI from GitHub releases: `rustdesk-<ver>-x86_64.msi`, signer `PURSLANE`. Install it with `msiexec /i … /qn`.
- **rustup stderr:** rustup prints progress to stderr. Under Windows PowerShell 5.1 with `*>&1`, each line shows up as a `NativeCommandError` record. It's cosmetic: the install still succeeds.
- **UAC prompts:** the Node.js MSI and the VS Build Tools installer each ask for UAC. The bootstrap waits until someone approves.

### 2026-11-27: shade (`apps/shade`)
- **pnpm 12 and esbuild:** `pnpm install` fails with `ERR_PNPM_IGNORED_BUILDS … esbuild`, because pnpm 12 blocks dependency build scripts by default. Fix: allowlist only esbuild in `apps/shade/pnpm-workspace.yaml`.
- **First compile:** `pnpm tauri build --no-bundle` takes 3m53s cold and about 36s incremental.
- **Hotkey already registered:** `Ctrl+Alt+Space` fails with "HotKey already registered" on the dev PC because another app owns it. Choose a different hotkey in Settings. The shade now says so in plain words.
- **Transparent window:** in a transparent Tauri/WebView2 window, CSS backgrounds with alpha (e.g. `rgba(…, 0.97)`) let the windows behind show through far more than the alpha suggests. Use opaque panel colours; only the rounded corners rely on transparency.
- **PowerShell byte arrays:** a hand-written PowerShell protobuf test failed silently because a field tag ≥ 16 has to be **varint**-encoded. Field 23 → `ba 01`, not `ba`. Hand-rolled protobuf is covered by unit tests in `online.rs`.
