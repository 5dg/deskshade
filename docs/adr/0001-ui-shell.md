# ADR-0001: UI shell

- Status: Accepted (Phase 0)
- Date: 2026-11-27

## Context

We need three things on the controlling PC:
- a top-of-screen shade (Phase 2);
- a live grid of RustDesk sessions (Phase 3);
- later, per-device extras.

Studying RustDesk's source showed:

1. **RustDesk renders sessions in its own Flutter engine**, with all its windows in one process (`desktop_multi_window`). Another app can't embed those sessions.
2. **RustDesk already has what a grid needs:** per-session `custom_fps` (1–120 on the host), `custom_image_quality`, back-pressure that drops frames, and many sessions per process.
3. **Stock RustDesk has no local API** for listing or focusing sessions (only `--connect`, URI, DBus `NewConnection` and WM_COPYDATA). It also has **no fullscreen flag**. Any deeper control interface has to live in a fork.
4. **Building RustDesk is heavy:** Flutter 3.24.5 with a custom Windows engine, vcpkg with ffmpeg/libvpx/aom, FRB 1.80 codegen, LLVM 15 and Rust 1.75. Phase 2 is meant to work against *stock* RustDesk.

## Options

**A: Separate small shade app that launches stock RustDesk.**
- Good:
  - Light, with a fast iteration loop.
  - Phase 2 needs no RustDesk build.
  - Tauri 2 has a global-shortcut plugin, and the `keyring` crate covers credential stores.
  - The shade can speak `OnlineRequest` itself.
- Bad: it can't embed sessions.

**B: Everything inside a RustDesk Flutter fork.**
- Good: one process with direct access to sessions.
- Bad:
  - Phase 2 would need the full RustDesk build from day one.
  - A session crash takes the launcher down with it.
  - Every UI feature we add raises the cost of rebasing on upstream.

**C (hybrid): A, plus a thin RustDesk fork later.**
- The shade is A.
- Low-FPS background sessions and a localhost control interface go into a minimal RustDesk fork, right next to the sessions.
- The shade drives the fork over that interface.

## Decision

**C: a Tauri 2 shade in `apps/shade/`, and a minimal RustDesk fork only when stock RustDesk can't do something.**

- **Phase 2:** the shade launches stock `rustdesk --connect <id> --password <pw>`.
  - It reads the password from the OS credential store.
  - It shows online status by speaking `OnlineRequest` directly to the ID server.
  - It shows live tiles of open sessions through DWM thumbnails (ADR-0002).
- **Phase 3:** the fork adds per-tile FPS and quality, background sessions, a fullscreen-on-open option and the control interface. The shade switches from the CLI to the control interface, which also takes the password off the command line. Fork changes stay small and in self-contained files.

## Consequences

- There are two toolchains: Rust stable plus Node for the shade, and Rust 1.75 plus Flutter 3.24.5 plus vcpkg for the fork. Build scripts keep them separate.
- The shade must keep working with stock RustDesk, whether installed or downloaded by DeskShade itself.
- The whole project ships under AGPL-3.0.
