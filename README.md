<img src="apps/shade/app-icon.svg" width="72" height="72" alt="">

# DeskShade

**A drop-down shade for all your computers.** A slim bar sits at the top of your Windows screen. Hover it, or press a hotkey, and it drops down with:

- **every device** you control with [RustDesk](https://github.com/rustdesk/rustdesk), with a live online/offline dot;
- **every open RustDesk session as a live thumbnail**, side by side, the way the Windows taskbar previews windows.

Click a device to connect. Click a thumbnail to jump to that session.

> Status: early (v0.2). DeskShade runs on **Windows 10/11**. **Linux and macOS support are coming soon.** The machines you control can already run anything RustDesk supports (Windows, Linux, macOS). See [docs/PROGRESS.md](docs/PROGRESS.md) for what works and what's planned.

## Install and set up

1. **On each machine you want to control,** install [RustDesk](https://github.com/rustdesk/rustdesk/releases). It's the agent that shares that machine's screen.
2. **On this PC, install DeskShade:** download `DeskShade_x.y.z_x64-setup.exe` from [Releases](../../releases) and run it. Windows SmartScreen may warn you because the build isn't code-signed; choose *More info → Run anyway*. Or build it yourself (see below).
3. **Start DeskShade.** A small pill appears at the top centre of your screen, and an icon appears in the tray.
4. **Get RustDesk for this PC:** you don't need to install RustDesk on this PC yourself. If it isn't already installed, the shade shows **Get RustDesk**. One click downloads RustDesk's official build from its GitHub releases, verifies its checksum and code signature, and keeps it in DeskShade's folder. No installer or admin rights needed. If RustDesk is already installed, DeskShade uses that copy instead.
   - **If you use RustDesk's public servers,** sign in to RustDesk once (free) straight from the shade: click **Google**, **GitHub** or **Microsoft** and finish in your browser. DeskShade saves the sign-in for RustDesk. RustDesk's public server refuses connections from clients that aren't signed in. You don't need this with your own server. You can sign out under Settings → RustDesk account.
5. **Add your devices:** open the shade and click the ✎ icon to edit `devices.json`, then save it and click ⟳:
   ```json
   { "devices": [
     { "name": "Office PC",   "rustdesk_id": "123456789", "os": "windows", "icon": "desktop", "tags": ["work"] },
     { "name": "Home server", "rustdesk_id": "987654321", "os": "linux",   "icon": "server",  "tags": ["home"] }
   ] }
   ```
   The file lives in `%APPDATA%\DeskShade\devices.json`. Icons can be `desktop`, `laptop` or `server`.
6. **Optional: save passwords.** Click the 🔑 on a device. Passwords go into **Windows Credential Manager**, never into `devices.json`. Without one, RustDesk asks each time.
7. **Use it:**
   - Hover the pill or press the hotkey (default **Ctrl+Alt+Space**) to open the shade.
   - Click a device to connect.
   - Open sessions appear as live tiles; click one to switch to it.
   - **Esc** or a click outside closes the shade.
8. **Settings** (⚙): hotkey, which monitor, and your own RustDesk server (ID server, relay, key). Leave the server fields empty to use the public servers.

## Build from source

You need Rust (stable), Node 20+ and pnpm, plus the Visual Studio C++ build tools. `scripts/bootstrap-windows.ps1` installs all of these with winget.

```powershell
cd apps\shade
pnpm install
pnpm tauri dev          # run in development
pnpm tauri build        # installer in src-tauri\target\release\bundle\nsis\
```

## How it works

| What | How |
|---|---|
| Online dots | DeskShade asks your RustDesk ID server directly, using the same `OnlineRequest` the RustDesk client sends. |
| Connecting | It runs stock `RustDesk.exe --connect <id> [--password …]`, using your installed RustDesk or DeskShade's own verified copy. |
| Live tiles | Windows DWM thumbnails of each RustDesk session window, the same API the taskbar uses. They use almost no CPU ([ADR-0002](docs/adr/0002-live-tiles-via-dwm.md)). |
| Passwords | Windows Credential Manager (`keyring` crate). |
| RustDesk sign-in | The same browser sign-in RustDesk uses (`/api/oidc/auth`). The token is saved into RustDesk's own config, and RustDesk's client restarts to pick it up. If sessions are open, DeskShade asks first. |

**Known limits:**
- Tiles only exist for sessions that are open and not minimized.
- Stock RustDesk can't be told to open sessions fullscreen.
- The password is passed to RustDesk on its command line.

A RustDesk fork with low-FPS background sessions and a private control channel is planned to fix these ([ADR-0001](docs/adr/0001-ui-shell.md)).

## Project docs

- [docs/adr/](docs/adr/): design decisions
- [docs/PROGRESS.md](docs/PROGRESS.md) and [docs/BUILD_NOTES.md](docs/BUILD_NOTES.md)

## License

[AGPL-3.0](LICENSE), matching RustDesk. DeskShade is an independent project, not affiliated with RustDesk.
