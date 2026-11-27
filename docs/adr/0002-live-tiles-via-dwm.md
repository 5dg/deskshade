# ADR-0002: Live session tiles via DWM thumbnails

- Status: Accepted (Phase 2)
- Date: 2026-11-27

## Context

The user asked for live views of the remote screens in the shade, side by side, "like how Windows shows window previews when you hover the taskbar". The brief puts the live grid in Phase 3, inside a RustDesk fork (ADR-0001). That fork needs the full RustDesk build (Flutter 3.24.5 with a custom engine, vcpkg/ffmpeg, FRB codegen), which hasn't run yet.

The controller is Windows-only for now. Windows' compositor exposes the API the taskbar uses for those previews: `DwmRegisterThumbnail`. It mirrors one top-level window's live content into a rectangle of another window, composited on the GPU.

## Options

1. **DWM thumbnails of stock RustDesk session windows**, drawn inside the shade.
   - Good: no fork and no extra decoding. It costs almost no CPU and works today with stock RustDesk 1.5.3.
   - Bad:
     - Windows-only.
     - Every session needs a real, non-minimized RustDesk window.
     - Tiles run at whatever FPS and quality the session runs (default 30 fps, so full bandwidth).
     - Windows are matched by title (`<ID> - Remote Desktop - RustDesk`, English UI).
2. **The grid inside the RustDesk fork** (ADR-0001 Phase 3 plan).
   - Good: per-tile low FPS and quality, tiles without visible windows, and input on tiles.
   - Bad: needs the heavy build and a fork to maintain. Weeks, not hours.
3. **Our own capture** (PrintWindow or Windows.Graphics.Capture on the session windows).
   - Good: works on minimized windows.
   - Bad: more code and more CPU than DWM, with the same window requirement.

## Decision

**Option 1 now.** The shade shows a "Sessions" row with a live DWM tile for every open RustDesk session, side by side. Tiles wrap and shrink to fit the monitor. Clicking a tile brings that session window to the front. Code: `apps/shade/src-tauri/src/preview.rs`.

Details:
- RustDesk's 28 px tab bar is cropped from each tile (`DWM_TNP_RECTSOURCE`), except in fullscreen, where RustDesk hides it.
- Thumbnails are created and released as tiles appear and disappear (`tiles_sync`). All are released when the shade collapses.

**Option 2 stays the Phase 3 plan for what DWM can't do:**
- low-FPS background sessions with no visible window (and so lower bandwidth);
- input on tiles;
- tiles for devices with no open session.

## Consequences

- The "grid" exists in Phase 2 already, as long as sessions are open.
- Open sessions clutter the desktop and use full bandwidth. A possible next step on stock RustDesk is to set each session's FPS per session in its toolbar. The real fix is the fork's control interface (Phase 3).
- Minimized session windows show a frozen or blank tile. That is a DWM limit.
- A localized RustDesk UI breaks the title match. If this matters, match on the RustDesk process and its window class instead.
