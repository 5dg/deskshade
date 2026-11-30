# Progress

## Scope

- **The controller is Windows-only for now.** That covers the shade, the RustDesk build and the fork. Machines being controlled can run anything RustDesk supports. Linux controller work is deferred; `scripts/build-rustdesk.sh` is kept but has never been run.
- **RustDesk findings that shaped the design** (tested by hand 2026-11-27 with stock RustDesk 1.5.3, Windows controller to a Linux target):
  - `RustDesk.exe --connect <ID> --password <PW>` opens an authenticated session. If RustDesk is already running, the new process hands off to it and exits.
  - Stock RustDesk has no fullscreen-on-connect flag and no local API for listing or focusing sessions.
  - RustDesk's public server now refuses connections from controllers that aren't signed in to a (free) RustDesk account.
  - Online status comes from RustDesk's `OnlineRequest` to the ID server (port 21115). It works without signing in and with an empty caller ID (see `apps/shade/src-tauri/src/online.rs`).

## Phase 1: Toolchain (2026-11-27)

Status: **toolchain installed; the RustDesk source build hasn't run yet.**

- `scripts/bootstrap-windows.ps1` installs:
  - VS 2022 Build Tools (C++ and Windows SDK)
  - LLVM 15.0.6
  - Python 3.12
  - Node LTS and pnpm
  - rustup with stable and 1.75
  - Flutter 3.24.5
  - vcpkg @ `9e593bb1`
- `scripts/build-rustdesk.ps1` mirrors RustDesk's CI, but **hasn't been run yet**. The shade uses stock RustDesk, so it doesn't depend on it.

## Phase 2: The Shade (2026-11-27)

Status: **working on Windows with stock RustDesk 1.5.3.** The app is `apps/shade/`: Tauri 2 with Rust, plus a vanilla TypeScript and Vite UI.

Done and checked by hand (1920×1080 at 150%):
- **Collapsed pill:** sits at the top-centre of the chosen monitor. It is borderless, always on top, and has no taskbar entry. It shows one dot per device: green online, grey offline, amber unknown.
- **Opening and closing:**
  - Hovering the pill (~120 ms) opens it without stealing focus, and moving away closes it (~480 ms).
  - The global hotkey (default `Ctrl+Alt+Space`, configurable) toggles it and focuses it.
  - Escape, or a click outside, closes it.
  - Dragging the pill, or the open panel by its header, moves the shade. On release it snaps to the top centre of the monitor under the cursor, and that monitor is saved as the shade's monitor (the same setting as Settings → Monitor). Tested on one monitor (drag, drop back, click to open). Moving between two monitors is untested here.
  - The tray menu has Open, Settings, Open RustDesk, Add device, Reload and Quit.
- **Devices:** managed in the shade (the **+** form, and ✎ to edit or delete) or from the CLI.
  - Only the RustDesk ID is required. A blank name, type or system is filled in from RustDesk's record of the machine (`peers\<ID>.toml` `[info] hostname/platform`, written after the first connection) and kept up to date. Typed values are never overwritten.
  - The list is stored in `%APPDATA%\DeskShade\devices.json`, which starts empty.
  - Tested: adding a known machine by ID alone filled in its real name and OS; an unknown one got a placeholder name.
- **Command line:** `deskshade-cli` (a console exe shipped next to the app):
  - commands: `list`, `sessions`, `status` (each with `--json`), `connect`, `add`, `remove`, `set-password`, `clear-password`, `get-rustdesk` and `add-to-path`;
  - `open`, `close`, `toggle`, `settings` and `reload` drive the running shade through its single-instance hook.
  - Tested against the running app.
- **Online status:** the shade speaks RustDesk's `OnlineRequest` protocol directly to the ID server.
- **Passwords:** stored in Windows Credential Manager. Set them from the key button, or with `deskshade --set-password <id>` (password on stdin).
- **Connect:** `RustDesk.exe --connect <id> --password <pw>`. If a session for that device is already open, its window is brought to the front instead.
- **Live session tiles** (ADR-0002): every open RustDesk session appears as a live DWM thumbnail, side by side, wrapping and shrinking to fit. Clicking a tile switches to that session.
- **No separate RustDesk install needed:**
  - If this PC has no RustDesk, "Get RustDesk" downloads the official portable build from RustDesk's GitHub releases, checks GitHub's SHA-256 digest **and** RustDesk's Authenticode signature, and keeps it in `%LOCALAPPDATA%\DeskShade\rustdesk\`. An existing install is used if present.
  - Tested end to end on a PC with RustDesk uninstalled: download and verification succeed, and connecting through the portable copy opens an authenticated session with a live tile. `deskshade --get-rustdesk` does the same download from a terminal.
- **Settings panel:** hotkey, monitor, poll interval, server fields (empty means public servers), RustDesk path, devices file.
- **Release builds:** `scripts/release-shade.ps1` builds the NSIS installer with build-machine paths scrubbed from the binary.
- **Sign in to RustDesk inside DeskShade:** Google, GitHub or Microsoft, through RustDesk's own OIDC flow. The token is saved to RustDesk's config and RustDesk's client is restarted (with a prompt if sessions are open). Settings shows the account and has Sign out. Tested end to end (2026-11-27): Sign out stopped RustDesk and removed the token. Signing in with GitHub saved a new token while keeping RustDesk's other settings, and the public server then accepted a connection (session and video, no "log in first" refusal).
- `cargo test`: 11 unit tests pass.

Not done, or limited:
- **Fullscreen on connect:** needs the RustDesk fork (Phase 3).
- **The "3+ devices at once" check** is untested: there's only one device so far.
- **Custom-server connect** (the `rustdesk://connect/ID@host?key=` URI) is implemented but untested.
- **Tiles need open, non-minimized RustDesk windows**, and run at the session's own FPS (ADR-0002).
- **The password is visible on RustDesk's command line.** The Phase 3 control interface fixes that.
