//! Live tiles of open RustDesk sessions, drawn the way the Windows taskbar draws window previews.
//!
//! Windows' compositor (DWM) can mirror one window's live content into a rectangle of another
//! window (`DwmRegisterThumbnail`). It's GPU-composited, so it costs us almost nothing and needs
//! no capture code. We find each RustDesk session window by its title, which stock RustDesk sets
//! to `<ID> - Remote Desktop - RustDesk` (seen in the Phase 0 hand test).
//!
//! Limits:
//! - Only devices with an open RustDesk session have a window to show.
//! - A *minimized* session window doesn't render, so its tile is frozen or blank.
//! - The tile shows RustDesk's own rendering, at whatever FPS and quality the session runs.
//!
//! Windows-only. Other platforms get no-op stubs.

#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Tile {
    pub id: String,
    /// Physical px, relative to our window's client area.
    pub rect: Rect,
}

/// The RustDesk ID from the start of a session window title. RustDesk shows either `<ID>` or
/// `<ID>@<peer hostname>` there (both seen with 1.5.3), so anything from `@` on is dropped.
pub fn session_id(title_head: &str) -> String {
    title_head.split('@').next().unwrap_or("").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::session_id;

    #[test]
    fn session_id_from_title() {
        assert_eq!(session_id("123456789"), "123456789");
        assert_eq!(session_id("123456789@office-pc"), "123456789");
        assert_eq!(session_id(" 123456789 @ host "), "123456789");
    }
}

#[cfg(windows)]
mod imp {
    use super::{session_id, Rect, Tile};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT, SIZE};
    use windows::Win32::Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
        DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    };
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible,
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    /// RustDesk's tab bar above the remote screen, in logical px
    /// (vendor/rustdesk flutter/lib/consts.dart:12 `kDesktopRemoteTabBarHeight`).
    const RUSTDESK_TAB_BAR: f64 = 28.0;

    struct Thumb {
        handle: isize,
        src: isize,
    }

    /// Live thumbnails by RustDesk ID. The handles are plain `isize`s, so they can live in a static.
    static THUMBS: Mutex<Option<HashMap<String, Thumb>>> = Mutex::new(None);

    fn title(h: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(h);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(h, &mut buf);
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }

    /// Visible RustDesk remote-control windows, as (ID, hwnd). The match assumes the English UI
    /// title; localized titles won't match.
    fn session_windows() -> Vec<(String, isize)> {
        unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
            let out = &mut *(lp.0 as *mut Vec<(String, isize)>);
            if IsWindowVisible(h).as_bool() {
                let t = title(h);
                if let Some(head) = t.strip_suffix(" - Remote Desktop - RustDesk") {
                    out.push((session_id(head), h.0 as isize));
                }
            }
            BOOL(1)
        }
        let mut out: Vec<(String, isize)> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize));
        }
        out
    }

    pub fn open_ids() -> Vec<String> {
        let mut ids: Vec<String> = session_windows().into_iter().map(|(id, _)| id).collect();
        ids.dedup();
        ids
    }

    /// Physical height of RustDesk's tab bar in `h`, or 0 when the window is fullscreen
    /// (RustDesk hides the tab bar then).
    fn tab_bar_px(h: HWND) -> i32 {
        unsafe {
            let mut wr = RECT::default();
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            if GetWindowRect(h, &mut wr).is_ok() && GetMonitorInfoW(mon, &mut mi).as_bool() {
                let m = mi.rcMonitor;
                if wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom {
                    return 0;
                }
            }
            let dpi = GetDpiForWindow(h).max(96) as f64;
            (RUSTDESK_TAB_BAR * dpi / 96.0).round() as i32
        }
    }

    /// Point `thumb` at `r`: aspect-fit, centred, with RustDesk's tab bar cropped off.
    fn place(thumb: isize, src: isize, r: Rect) {
        unsafe {
            let size: SIZE = DwmQueryThumbnailSourceSize(thumb).unwrap_or(SIZE { cx: 16, cy: 9 });
            let crop = tab_bar_px(HWND(src as *mut _)).min(size.cy / 2);
            let (sw, sh) = (size.cx.max(1) as f64, (size.cy - crop).max(1) as f64);
            let scale = (r.w / sw).min(r.h / sh);
            let (w, h) = (sw * scale, sh * scale);
            let (x, y) = (r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0);
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_RECTSOURCE
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT {
                    left: x.round() as i32,
                    top: y.round() as i32,
                    right: (x + w).round() as i32,
                    bottom: (y + h).round() as i32,
                },
                rcSource: RECT { left: 0, top: crop, right: size.cx, bottom: size.cy },
                opacity: 255,
                fVisible: true.into(),
                fSourceClientAreaOnly: true.into(),
            };
            let _ = DwmUpdateThumbnailProperties(thumb, &props);
        }
    }

    /// Make exactly `tiles` visible in `dest` (our window). New tiles are registered, moved tiles
    /// are updated, and tiles that are gone are released. Returns the IDs that are live.
    pub fn sync(dest: isize, tiles: &[Tile]) -> Vec<String> {
        let windows: HashMap<String, isize> = session_windows().into_iter().collect();
        let mut guard = THUMBS.lock().unwrap();
        let thumbs = guard.get_or_insert_with(HashMap::new);

        // Release thumbnails that aren't wanted, or whose window changed or closed.
        thumbs.retain(|id, t| {
            let keep = tiles.iter().any(|tile| &tile.id == id) && windows.get(id) == Some(&t.src);
            if !keep {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t.handle);
                }
            }
            keep
        });

        let mut live = Vec::new();
        for tile in tiles {
            let Some(&src) = windows.get(&tile.id) else { continue };
            if !thumbs.contains_key(&tile.id) {
                let Ok(handle) = (unsafe { DwmRegisterThumbnail(HWND(dest as *mut _), HWND(src as *mut _)) }) else {
                    continue;
                };
                thumbs.insert(tile.id.clone(), Thumb { handle, src });
            }
            place(thumbs[&tile.id].handle, src, tile.rect);
            live.push(tile.id.clone());
        }
        live
    }

    pub fn hide_all() {
        if let Some(thumbs) = THUMBS.lock().unwrap().as_mut() {
            for (_, t) in thumbs.drain() {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t.handle);
                }
            }
        }
    }

    /// Bring this device's session window to the front. Returns false if there's no session.
    pub fn focus(id: &str) -> bool {
        let Some((_, h)) = session_windows().into_iter().find(|(sid, _)| sid == id) else { return false };
        let h = HWND(h as *mut _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
        true
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Tile;
    pub fn open_ids() -> Vec<String> {
        vec![]
    }
    pub fn sync(_dest: isize, _tiles: &[Tile]) -> Vec<String> {
        vec![]
    }
    pub fn hide_all() {}
    pub fn focus(_id: &str) -> bool {
        false
    }
}

pub use imp::{focus, hide_all, open_ids, sync};
