//! DeskShade: a slim bar at the top-centre of the screen that drops down to list RustDesk devices.
//!
//! Behaviour:
//! - **Collapsed:** a small pill at the top-centre of the chosen monitor. It is always on top,
//!   borderless and has no taskbar entry.
//! - **Hovering the pill** for about 120 ms expands it, without taking focus. Moving the cursor
//!   away collapses it again, unless the panel has been clicked (focused).
//! - **The global hotkey** (default Ctrl+Alt+Space) toggles the shade and focuses it.
//! - **Escape, or a click outside** (focus lost), collapses it.
//! - **Dragging** the pill or the panel's header moves the shade to the top-centre of whichever
//!   monitor it's dropped on.
//!
//! Hover detection polls the global cursor position, so it works without focus on every OS.

mod config;
mod creds;
mod launch;
mod online;
mod preview;
mod rustdesk_get;
mod signin;
pub mod cli;

use config::{Device, Settings};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const WINDOW: &str = "shade";
/// Logical sizes. The window is resized physically per monitor scale.
const COLLAPSED: (f64, f64) = (220.0, 14.0);
/// The expanded panel's width follows its content (session tiles side by side), within these
/// bounds and the monitor's width.
const EXPANDED_W_MIN: f64 = 460.0;
const EXPANDED_H_MIN: f64 = 120.0;
/// Margin kept free on each side of the panel when it grows to the monitor's size.
const SCREEN_MARGIN: f64 = 24.0;
const HOVER_TICK: Duration = Duration::from_millis(40);
const HOVER_OPEN_TICKS: u32 = 3; // ~120 ms
const HOVER_CLOSE_TICKS: u32 = 12; // ~480 ms

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Collapsed,
    Expanded { pinned: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Online {
    Online,
    Offline,
    Unknown,
}

struct Shared {
    settings: Settings,
    devices: Vec<Device>,
    devices_error: Option<String>,
    status: HashMap<String, Online>,
    poll_error: Option<String>,
    last_poll: Option<Instant>,
    mode: Mode,
    /// The shade is being dragged to another spot or monitor (`drag_loop`). Hover and focus
    /// changes leave it alone meanwhile.
    dragging: bool,
    panel_w: f64,
    panel_h: f64,
    hotkey_error: Option<String>,
    /// RustDesk download in progress: (bytes done, total).
    rd_download: Option<(u64, u64)>,
    rd_error: Option<String>,
    signin: SignIn,
    signin_cancel: Arc<std::sync::atomic::AtomicBool>,
}

/// Signing in to RustDesk from DeskShade (signin.rs).
#[derive(Clone)]
enum SignIn {
    Idle,
    /// Waiting for the user to finish in the browser.
    Waiting { url: String },
    /// Signed in, but saving it means restarting RustDesk, which closes open sessions. Ask first.
    NeedsRestart { token: String, user_info: String, name: String },
    Error(String),
}

#[derive(Serialize)]
struct SignInDto {
    state: &'static str,
    url: Option<String>,
    name: Option<String>,
    error: Option<String>,
}

impl From<&SignIn> for SignInDto {
    fn from(s: &SignIn) -> Self {
        let mut d = SignInDto { state: "idle", url: None, name: None, error: None };
        match s {
            SignIn::Idle => {}
            SignIn::Waiting { url } => {
                d.state = "waiting";
                d.url = Some(url.clone());
            }
            SignIn::NeedsRestart { name, .. } => {
                d.state = "restart";
                d.name = Some(name.clone());
            }
            SignIn::Error(e) => {
                d.state = "error";
                d.error = Some(e.clone());
            }
        }
        d
    }
}

struct AppState {
    inner: Mutex<Shared>,
    poll_tx: Mutex<Sender<()>>,
}

type State<'a> = tauri::State<'a, Arc<AppState>>;

#[derive(Serialize)]
struct DeviceDto {
    #[serde(flatten)]
    device: Device,
    status: Online,
    has_password: bool,
    /// A RustDesk session window is open for this device, so it can be previewed and focused.
    session: bool,
}

#[derive(Serialize)]
struct StateDto {
    devices: Vec<DeviceDto>,
    settings: Settings,
    monitors: Vec<String>,
    devices_path: String,
    devices_error: Option<String>,
    poll_error: Option<String>,
    hotkey_error: Option<String>,
    expanded: bool,
    /// RustDesk IDs with an open session window, including ones not in devices.json.
    sessions: Vec<String>,
    /// Logical size of the monitor the shade is on, so the UI can lay out tiles to fit.
    screen: (f64, f64),
    /// The RustDesk exe in use, or None if this PC has none yet (offer "Get RustDesk").
    rustdesk: Option<String>,
    rd_download: Option<(u64, u64)>,
    rd_error: Option<String>,
    /// RustDesk account sign-in on this PC (required by RustDesk's public server).
    account: signin::Account,
    signin: SignInDto,
    /// True when using RustDesk's public servers (no custom ID server set).
    public_server: bool,
}

// ---------- window placement ----------

/// Monitor list for settings: primary first, then the rest in OS order.
fn monitors(w: &WebviewWindow) -> Vec<tauri::Monitor> {
    let mut all = w.available_monitors().unwrap_or_default();
    if let Ok(Some(primary)) = w.primary_monitor() {
        if let Some(i) = all.iter().position(|m| m.position() == primary.position() && m.size() == primary.size()) {
            let p = all.remove(i);
            all.insert(0, p);
        }
    }
    all
}

/// Logical size of the chosen monitor.
fn screen_size(w: &WebviewWindow, monitor_idx: usize) -> (f64, f64) {
    let mons = monitors(w);
    mons.get(monitor_idx)
        .or_else(|| mons.first())
        .map(|m| {
            let s = m.scale_factor();
            (m.size().width as f64 / s, m.size().height as f64 / s)
        })
        .unwrap_or((1280.0, 720.0))
}

/// Size and place the window at the top-centre of the chosen monitor, clamped to fit on it.
fn place(w: &WebviewWindow, monitor_idx: usize, logical: (f64, f64)) {
    let mons = monitors(w);
    let Some(m) = mons.get(monitor_idx).or_else(|| mons.first()) else { return };
    let scale = m.scale_factor();
    let (mw, mh) = (m.size().width as i32, m.size().height as i32);
    let max_w = (mw as f64 - 2.0 * SCREEN_MARGIN * scale).max(1.0);
    let max_h = (mh as f64 - SCREEN_MARGIN * scale).max(1.0);
    let pw = (logical.0 * scale).round().min(max_w) as u32;
    let ph = (logical.1 * scale).round().min(max_h) as u32;
    let (mx, my) = (m.position().x, m.position().y);
    let x = mx + (mw - pw as i32) / 2;
    let _ = w.set_size(PhysicalSize::new(pw, ph));
    let _ = w.set_position(PhysicalPosition::new(x, my));
}

fn set_mode(app: &AppHandle, mode: Mode) {
    let Some(w) = app.get_webview_window(WINDOW) else { return };
    let state = app.state::<Arc<AppState>>();
    let (monitor, size, changed, poll) = {
        let mut s = state.inner.lock().unwrap();
        if s.dragging {
            return; // drag_loop places the window itself, and sets the mode when it's dropped
        }
        let was_collapsed = s.mode == Mode::Collapsed;
        let changed = s.mode != mode;
        s.mode = mode;
        let size = match mode {
            Mode::Collapsed => COLLAPSED,
            Mode::Expanded { .. } => (s.panel_w, s.panel_h),
        };
        // Refresh online dots when opening, at most every 5 s.
        let poll = was_collapsed
            && mode != Mode::Collapsed
            && s.last_poll.map_or(true, |t| t.elapsed() > Duration::from_secs(5));
        (s.settings.monitor, size, changed, poll)
    };
    if mode == Mode::Collapsed {
        preview::hide_all();
    }
    place(&w, monitor, size);
    if let Mode::Expanded { pinned: true } = mode {
        let _ = w.show();
        let _ = w.set_focus();
    }
    if changed {
        let _ = app.emit("shade://mode", mode != Mode::Collapsed);
    }
    if poll {
        let _ = state.poll_tx.lock().unwrap().send(());
    }
}

fn toggle(app: &AppHandle) {
    let mode = app.state::<Arc<AppState>>().inner.lock().unwrap().mode;
    match mode {
        Mode::Collapsed | Mode::Expanded { pinned: false } => set_mode(app, Mode::Expanded { pinned: true }),
        Mode::Expanded { pinned: true } => set_mode(app, Mode::Collapsed),
    }
}

fn hover_loop(app: AppHandle) {
    let mut inside_ticks = 0u32;
    let mut outside_ticks = 0u32;
    loop {
        std::thread::sleep(HOVER_TICK);
        let Some(w) = app.get_webview_window(WINDOW) else { continue };
        let (Ok(cur), Ok(pos), Ok(size)) = (w.cursor_position(), w.outer_position(), w.outer_size()) else {
            continue;
        };
        let inside = cur.x >= pos.x as f64
            && cur.x < (pos.x + size.width as i32) as f64
            && cur.y >= pos.y as f64 - 2.0 // the screen's top edge counts as "on the pill"
            && cur.y < (pos.y + size.height as i32) as f64;
        if inside {
            inside_ticks += 1;
            outside_ticks = 0;
        } else {
            outside_ticks += 1;
            inside_ticks = 0;
        }
        let (mode, dragging) = {
            let st = app.state::<Arc<AppState>>();
            let s = st.inner.lock().unwrap();
            (s.mode, s.dragging)
        };
        if dragging {
            (inside_ticks, outside_ticks) = (0, 0);
            continue;
        }
        match mode {
            Mode::Collapsed if inside_ticks == HOVER_OPEN_TICKS => {
                set_mode(&app, Mode::Expanded { pinned: false })
            }
            // Only `pinned` (a hotkey, tray, click or keypress in the panel) keeps it open. Window
            // focus isn't a reliable signal: on Windows, `show()` at startup activates the window.
            Mode::Expanded { pinned: false } if outside_ticks == HOVER_CLOSE_TICKS => {
                set_mode(&app, Mode::Collapsed)
            }
            _ => {}
        }
    }
}

// ---------- dragging to another monitor ----------

/// The monitor (index in `monitors()` order) containing a physical screen point.
fn monitor_at(w: &WebviewWindow, x: f64, y: f64) -> Option<(usize, tauri::Monitor)> {
    monitors(w).into_iter().enumerate().find(|(_, m)| {
        let (p, s) = (m.position(), m.size());
        x >= p.x as f64 && x < (p.x + s.width as i32) as f64 && y >= p.y as f64 && y < (p.y + s.height as i32) as f64
    })
}

/// Whether the primary mouse button is held (the physical left one, unless buttons are swapped).
fn primary_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // SAFETY: plain Win32 queries with no pointers.
    unsafe {
        let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0
    }
}

/// Movement (logical px) before a press becomes a drag rather than a click.
const DRAG_THRESHOLD: f64 = 6.0;

/// The mouse was pressed on the pill or the panel's header. Follow it from here: if the cursor
/// moves, the shade shrinks to the pill and follows it, and when released it snaps to the
/// top-centre of the monitor it was dropped on, which becomes the shade's monitor. A press on the
/// pill that doesn't move is a click and opens the shade.
#[tauri::command]
fn drag_start(app: AppHandle, from_pill: bool) {
    std::thread::spawn(move || drag_loop(app, from_pill));
}

fn drag_loop(app: AppHandle, from_pill: bool) {
    let Some(w) = app.get_webview_window(WINDOW) else { return };
    let Ok(start) = w.cursor_position() else { return };
    let state = app.state::<Arc<AppState>>();
    let was_expanded = {
        let mut s = state.inner.lock().unwrap();
        if s.dragging {
            return;
        }
        s.dragging = true;
        s.mode != Mode::Collapsed
    };
    let began = Instant::now();
    let mut moved = false;
    let mut last = start;
    // Safety cap in case the button-up is never seen.
    while primary_button_down() && began.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(8));
        let Ok(c) = w.cursor_position() else { continue };
        if (c.x - last.x).abs() < 1.0 && (c.y - last.y).abs() < 1.0 && moved {
            continue;
        }
        last = c;
        let scale = monitor_at(&w, c.x, c.y).map_or(1.0, |(_, m)| m.scale_factor());
        if !moved {
            if (c.x - start.x).hypot(c.y - start.y) < DRAG_THRESHOLD * scale {
                continue;
            }
            moved = true;
            preview::hide_all();
            state.inner.lock().unwrap().mode = Mode::Collapsed;
            let _ = app.emit("shade://mode", false);
        }
        // Carry the pill under the cursor, sized for the monitor it's over.
        let (pw, ph) = ((COLLAPSED.0 * scale).round() as i32, (COLLAPSED.1 * scale).round() as i32);
        let _ = w.set_size(PhysicalSize::new(pw as u32, ph as u32));
        let _ = w.set_position(PhysicalPosition::new(c.x as i32 - pw / 2, c.y as i32 - ph / 2));
    }
    state.inner.lock().unwrap().dragging = false;

    if !moved {
        if from_pill {
            set_mode(&app, Mode::Expanded { pinned: true });
        }
        return;
    }
    let settings = {
        let mut s = state.inner.lock().unwrap();
        if let Some((i, _)) = monitor_at(&w, last.x, last.y) {
            s.settings.monitor = i;
        }
        s.settings.clone()
    };
    if let Err(e) = config::save_settings(&settings) {
        eprintln!("couldn't save the shade's monitor: {e}");
    }
    // Snap to the top of the new monitor; reopen there if it was open.
    set_mode(&app, if was_expanded { Mode::Expanded { pinned: true } } else { Mode::Collapsed });
    let _ = app.emit("shade://changed", ());
}

// ---------- online polling ----------

fn poll_loop(app: AppHandle, rx: Receiver<()>) {
    loop {
        // Fill in blank device names/types from what RustDesk has learned (e.g. after a
        // first connection), then reload the list if anything changed.
        let settings = app.state::<Arc<AppState>>().inner.lock().unwrap().settings.clone();
        if let Ok(true) = config::refresh_auto(&settings) {
            if let Ok(d) = config::load_devices(&settings) {
                app.state::<Arc<AppState>>().inner.lock().unwrap().devices = d;
            }
        }
        let (server, ids, every) = {
            let st = app.state::<Arc<AppState>>();
            let s = st.inner.lock().unwrap();
            let ids: Vec<String> = s.devices.iter().map(|d| d.rustdesk_id.clone()).collect();
            (s.settings.id_server.clone(), ids, Duration::from_secs(s.settings.poll_secs.max(5)))
        };
        let result = online::query(&server, &ids, Duration::from_secs(4));
        {
            let st = app.state::<Arc<AppState>>();
            let mut s = st.inner.lock().unwrap();
            s.last_poll = Some(Instant::now());
            match result {
                Ok(states) => {
                    s.poll_error = None;
                    for (id, on) in ids.iter().zip(states) {
                        s.status.insert(id.clone(), if on { Online::Online } else { Online::Offline });
                    }
                }
                Err(e) => {
                    s.poll_error = Some(e);
                    for id in &ids {
                        s.status.insert(id.clone(), Online::Unknown);
                    }
                }
            }
        }
        let _ = app.emit("shade://changed", ());
        // Wait for the interval, or an early wake-up (expand, settings or devices changed).
        match rx.recv_timeout(every) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        while rx.try_recv().is_ok() {}
    }
}

fn reload_devices_inner(app: &AppHandle) {
    let st = app.state::<Arc<AppState>>();
    let settings = st.inner.lock().unwrap().settings.clone();
    let _ = config::refresh_auto(&settings);
    let mut s = st.inner.lock().unwrap();
    match config::load_devices(&s.settings) {
        Ok(d) => {
            s.devices = d;
            s.devices_error = None;
        }
        Err(e) => s.devices_error = Some(e),
    }
    let _ = st.poll_tx.lock().unwrap().send(());
    drop(s);
    let _ = app.emit("shade://changed", ());
}

fn register_hotkey(app: &AppHandle, hotkey: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let sc: Shortcut = hotkey.parse().map_err(|e| format!("invalid hotkey '{hotkey}': {e}"))?;
    gs.register(sc).map_err(|e| {
        let detail = e.to_string();
        if detail.contains("already registered") {
            format!("Hotkey {hotkey} is already used by another app. Pick a different one in Settings.")
        } else {
            format!("Couldn't register hotkey {hotkey}: {detail}")
        }
    })
}

// ---------- commands ----------

#[tauri::command]
fn get_state(app: AppHandle, state: State) -> StateDto {
    let monitors = app
        .get_webview_window(WINDOW)
        .map(|w| {
            monitors(&w)
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let name = m.name().cloned().unwrap_or_else(|| format!("Monitor {}", i + 1));
                    let primary = if i == 0 { " (primary)" } else { "" };
                    format!("{}: {}x{}{}", name.trim_start_matches(r"\\.\"), m.size().width, m.size().height, primary)
                })
                .collect()
        })
        .unwrap_or_default();
    let sessions = preview::open_ids();
    let monitor = state.inner.lock().unwrap().settings.monitor;
    let screen = app.get_webview_window(WINDOW).map(|w| screen_size(&w, monitor)).unwrap_or((1280.0, 720.0));
    let s = state.inner.lock().unwrap();
    StateDto {
        devices: s
            .devices
            .iter()
            .map(|d| DeviceDto {
                status: s.status.get(&d.rustdesk_id).copied().unwrap_or(Online::Unknown),
                has_password: creds::has(&d.rustdesk_id),
                session: sessions.contains(&d.rustdesk_id),
                device: d.clone(),
            })
            .collect(),
        settings: s.settings.clone(),
        monitors,
        devices_path: config::devices_path(&s.settings).display().to_string(),
        devices_error: s.devices_error.clone(),
        poll_error: s.poll_error.clone(),
        hotkey_error: s.hotkey_error.clone(),
        expanded: s.mode != Mode::Collapsed,
        sessions,
        screen,
        rustdesk: launch::find_rustdesk(&s.settings).map(|p| p.display().to_string()),
        rd_download: s.rd_download,
        rd_error: s.rd_error.clone(),
        account: signin::account(),
        signin: SignInDto::from(&s.signin),
        public_server: s.settings.id_server.trim().is_empty(),
    }
}

fn set_signin(app: &AppHandle, v: SignIn) {
    app.state::<Arc<AppState>>().inner.lock().unwrap().signin = v;
    let _ = app.emit("shade://changed", ());
}

/// Save a finished sign-in for RustDesk. This restarts RustDesk's client, so it only runs
/// unprompted when no sessions are open.
fn finish_signin(app: &AppHandle, token: &str, user_info: &str) {
    match signin::finish(token, user_info) {
        Ok(()) => set_signin(app, SignIn::Idle),
        Err(e) => set_signin(app, SignIn::Error(e)),
    }
}

/// Start signing in to RustDesk with a provider (`google`, `github`, `microsoft`): open the
/// browser, then wait for it in the background.
#[tauri::command]
fn signin_start(app: AppHandle, state: State, op: String) -> Result<(), String> {
    if !matches!(op.as_str(), "google" | "github" | "microsoft") {
        return Err(format!("unknown sign-in provider '{op}'"));
    }
    let settings = state.inner.lock().unwrap().settings.clone();
    let exe = launch::find_rustdesk(&settings).ok_or("Get RustDesk first")?;
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let mut s = state.inner.lock().unwrap();
        s.signin_cancel.store(true, std::sync::atomic::Ordering::SeqCst); // stop any earlier attempt
        s.signin_cancel = cancel.clone();
    }
    set_signin(&app, SignIn::Waiting { url: String::new() });
    std::thread::spawn(move || {
        let pending = match signin::start(&settings.id_server, &exe, &op) {
            Ok(p) => p,
            Err(e) => return set_signin(&app, SignIn::Error(e)),
        };
        if let Err(e) = signin::open_in_browser(&pending.url) {
            return set_signin(&app, SignIn::Error(e));
        }
        set_signin(&app, SignIn::Waiting { url: pending.url.clone() });
        let c = cancel.clone();
        match signin::wait(&pending, move || c.load(std::sync::atomic::Ordering::SeqCst)) {
            Ok((token, user_info, name)) => {
                if preview::open_ids().is_empty() {
                    finish_signin(&app, &token, &user_info);
                } else {
                    set_signin(&app, SignIn::NeedsRestart { token, user_info, name });
                }
            }
            Err(e) if e == "cancelled" => {}
            Err(e) => set_signin(&app, SignIn::Error(e)),
        }
    });
    Ok(())
}

/// Finish a sign-in that's waiting for RustDesk to restart. This closes open sessions.
#[tauri::command]
fn signin_finish(app: AppHandle, state: State) {
    let pending = state.inner.lock().unwrap().signin.clone();
    if let SignIn::NeedsRestart { token, user_info, .. } = pending {
        std::thread::spawn(move || finish_signin(&app, &token, &user_info));
    }
}

/// Reopen the browser on the pending sign-in page (only the URL RustDesk's server gave us).
#[tauri::command]
fn signin_reopen(state: State) -> Result<(), String> {
    let s = state.inner.lock().unwrap().signin.clone();
    match s {
        SignIn::Waiting { url } if !url.is_empty() => signin::open_in_browser(&url),
        _ => Err("no sign-in in progress".into()),
    }
}

#[tauri::command]
fn signin_cancel(app: AppHandle, state: State) {
    state.inner.lock().unwrap().signin_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    set_signin(&app, SignIn::Idle);
}

/// Sign RustDesk out on this PC. Restarts RustDesk's client, closing open sessions.
#[tauri::command]
fn sign_out(app: AppHandle, state: State) {
    let settings = state.inner.lock().unwrap().settings.clone();
    std::thread::spawn(move || {
        let exe = launch::find_rustdesk(&settings);
        match signin::sign_out(&settings.id_server, exe.as_deref()) {
            Ok(()) => set_signin(&app, SignIn::Idle),
            Err(e) => set_signin(&app, SignIn::Error(e)),
        }
    });
}

/// Download DeskShade's own portable RustDesk in the background (see rustdesk_get.rs).
#[tauri::command]
fn get_rustdesk(app: AppHandle, state: State) {
    {
        let mut s = state.inner.lock().unwrap();
        if s.rd_download.is_some() {
            return;
        }
        s.rd_download = Some((0, 0));
        s.rd_error = None;
    }
    let _ = app.emit("shade://changed", ());
    std::thread::spawn(move || {
        let st = app.state::<Arc<AppState>>();
        let mut last = Instant::now();
        let result = rustdesk_get::download(|done, total| {
            st.inner.lock().unwrap().rd_download = Some((done, total));
            if last.elapsed() > Duration::from_millis(150) {
                last = Instant::now();
                let _ = app.emit("shade://changed", ());
            }
        });
        {
            let mut s = st.inner.lock().unwrap();
            s.rd_download = None;
            s.rd_error = result.err();
        }
        let _ = app.emit("shade://changed", ());
    });
}

#[tauri::command]
fn open_rustdesk(state: State) -> Result<(), String> {
    let settings = state.inner.lock().unwrap().settings.clone();
    launch::open_rustdesk(&settings)
}

#[tauri::command]
fn connect(app: AppHandle, state: State, id: String) -> Result<(), String> {
    // If a session is already open, bring it to the front, like clicking a taskbar preview.
    if preview::focus(&id) {
        set_mode(&app, Mode::Collapsed);
        return Ok(());
    }
    let settings = state.inner.lock().unwrap().settings.clone();
    let pw = creds::get(&id);
    launch::connect(&settings, &id, pw.as_deref())?;
    set_mode(&app, Mode::Collapsed);
    Ok(())
}

/// Add or edit a device; shared by the shade's form and `deskshade-cli add`.
/// - `original_id`: the device being edited (None to add).
/// - `password`: Some(non-empty) saves it; Some("") or None keeps whatever is saved. A saved
///   password follows the device if its ID changes.
pub(crate) fn save_device(
    settings: &Settings,
    original_id: Option<&str>,
    device: Device,
    password: Option<&str>,
) -> Result<Device, String> {
    let saved = config::upsert_device(settings, original_id, device)?;
    if let Some(old) = original_id.filter(|old| *old != saved.rustdesk_id) {
        if let Some(pw) = creds::get(old) {
            creds::set(&saved.rustdesk_id, &pw)?;
        }
        creds::clear(old)?;
    }
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        creds::set(&saved.rustdesk_id, pw)?;
    }
    Ok(saved)
}

/// Remove a device and its saved password; shared by the shade and `deskshade-cli remove`.
pub(crate) fn delete_device(settings: &Settings, id: &str) -> Result<Device, String> {
    let d = config::remove_device(settings, id)?;
    creds::clear(id)?;
    Ok(d)
}

#[tauri::command]
fn device_save(
    app: AppHandle,
    state: State,
    original_id: Option<String>,
    device: Device,
    password: Option<String>,
) -> Result<(), String> {
    let settings = state.inner.lock().unwrap().settings.clone();
    save_device(&settings, original_id.as_deref(), device, password.as_deref())?;
    reload_devices_inner(&app);
    Ok(())
}

#[tauri::command]
fn device_delete(app: AppHandle, state: State, id: String) -> Result<(), String> {
    let settings = state.inner.lock().unwrap().settings.clone();
    delete_device(&settings, &id)?;
    reload_devices_inner(&app);
    Ok(())
}

#[tauri::command]
fn set_password(app: AppHandle, id: String, password: String) -> Result<(), String> {
    creds::set(&id, &password)?;
    let _ = app.emit("shade://changed", ());
    Ok(())
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State, settings: Settings) -> Result<(), String> {
    config::save_settings(&settings)?;
    let hotkey_error = register_hotkey(&app, &settings.hotkey).err();
    let mode = {
        let mut s = state.inner.lock().unwrap();
        s.settings = settings;
        s.hotkey_error = hotkey_error.clone();
        s.mode
    };
    reload_devices_inner(&app);
    set_mode(&app, mode); // re-place on the (possibly new) monitor
    match hotkey_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[tauri::command]
fn reload_devices(app: AppHandle) {
    reload_devices_inner(&app);
}

#[tauri::command]
fn open_devices_file(state: State) -> Result<(), String> {
    let path = config::devices_path(&state.inner.lock().unwrap().settings);
    #[cfg(windows)]
    let r = std::process::Command::new("notepad.exe").arg(&path).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&path).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// The panel reports its laid-out size (logical px). The window follows it; `place` keeps it on screen.
#[tauri::command]
fn panel_size(app: AppHandle, state: State, width: f64, height: f64) {
    let (w, h) = (width.max(EXPANDED_W_MIN), height.max(EXPANDED_H_MIN));
    let mode = {
        let mut s = state.inner.lock().unwrap();
        if (s.panel_w - w).abs() < 1.0 && (s.panel_h - h).abs() < 1.0 {
            return;
        }
        s.panel_w = w;
        s.panel_h = h;
        s.mode
    };
    if mode != Mode::Collapsed {
        set_mode(&app, mode);
    }
}

/// Show live tiles for these open sessions (rects in physical px, relative to the panel) and drop
/// any others. Returns the IDs that are live.
#[tauri::command]
fn tiles_sync(app: AppHandle, tiles: Vec<preview::Tile>) -> Vec<String> {
    let Some(w) = app.get_webview_window(WINDOW) else { return vec![] };
    let Ok(hwnd) = w.hwnd() else { return vec![] };
    preview::sync(hwnd.0 as isize, &tiles)
}

#[tauri::command]
fn collapse(app: AppHandle) {
    set_mode(&app, Mode::Collapsed);
}

/// Called when the user clicks or types in the panel: keep it open when the cursor leaves.
#[tauri::command]
fn pin(app: AppHandle, state: State) {
    let mode = state.inner.lock().unwrap().mode;
    if mode == (Mode::Expanded { pinned: false }) {
        set_mode(&app, Mode::Expanded { pinned: true });
    }
}

// ---------- entry points ----------

/// Window commands from `deskshade-cli` (or a second launch of DeskShade), passed as arguments:
/// `--show`, `--hide`, `--toggle`, `--settings`, `--reload`. A second launch with no command
/// opens the shade; a first launch with no command just starts collapsed.
fn handle_instance_args(app: &AppHandle, args: &[String], second_launch: bool) {
    let has = |f: &str| args.iter().skip(1).any(|a| a == f);
    if has("--hide") {
        set_mode(app, Mode::Collapsed);
    } else if has("--toggle") {
        toggle(app);
    } else if has("--settings") {
        set_mode(app, Mode::Expanded { pinned: true });
        let _ = app.emit("shade://settings", ());
    } else if has("--reload") {
        reload_devices_inner(app);
    } else if has("--show") || second_launch {
        set_mode(app, Mode::Expanded { pinned: true });
    }
}

pub fn cli_get_rustdesk() -> i32 {
    let mut shown = 0u64;
    match rustdesk_get::download(|done, total| {
        let pct = if total > 0 { done * 100 / total } else { 0 };
        if pct >= shown + 10 {
            shown = pct;
            println!("  {pct}%");
        }
    }) {
        Ok(ver) => {
            println!("RustDesk {ver} verified (SHA-256 + signature) -> {}", rustdesk_get::managed_exe().display());
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

pub fn cli_set_password(id: Option<&str>) -> i32 {
    let Some(id) = id.filter(|s| !s.trim().is_empty()) else {
        eprintln!("usage: deskshade --set-password <rustdesk_id>   (password on stdin)");
        return 2;
    };
    let mut pw = String::new();
    if std::io::stdin().read_line(&mut pw).is_err() {
        eprintln!("couldn't read password from stdin");
        return 1;
    }
    match creds::set(id.trim(), pw.trim_end_matches(['\r', '\n'])) {
        Ok(()) => {
            println!("stored password for {} in the OS credential store", id.trim());
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

pub fn run() {
    let settings = config::load_settings();
    let (devices, devices_error) = match config::load_devices(&settings) {
        Ok(d) => (d, None),
        Err(e) => (vec![], Some(e)),
    };
    let (poll_tx, poll_rx) = mpsc::channel();
    let state = Arc::new(AppState {
        inner: Mutex::new(Shared {
            settings,
            devices,
            devices_error,
            status: HashMap::new(),
            poll_error: None,
            last_poll: None,
            mode: Mode::Collapsed,
            dragging: false,
            panel_w: EXPANDED_W_MIN,
            panel_h: 320.0,
            hotkey_error: None,
            rd_download: None,
            rd_error: None,
            signin: SignIn::Idle,
            signin_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }),
        poll_tx: Mutex::new(poll_tx),
    });

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            handle_instance_args(app, &args, true);
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle(app);
                    }
                })
                .build(),
        )
        .manage(state.clone())
        .invoke_handler(tauri::generate_handler![
            get_state,
            connect,
            set_password,
            save_settings,
            reload_devices,
            open_devices_file,
            panel_size,
            collapse,
            pin,
            drag_start,
            tiles_sync,
            get_rustdesk,
            open_rustdesk,
            device_save,
            device_delete,
            signin_start,
            signin_finish,
            signin_reopen,
            signin_cancel,
            sign_out
        ])
        .on_window_event(|window, event| {
            if window.label() == WINDOW {
                if let WindowEvent::Focused(false) = event {
                    let app = window.app_handle();
                    let mode = app.state::<Arc<AppState>>().inner.lock().unwrap().mode;
                    if mode != Mode::Collapsed {
                        set_mode(app, Mode::Collapsed);
                    }
                }
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();

            // Hotkey
            let hotkey = state.inner.lock().unwrap().settings.hotkey.clone();
            if let Err(e) = register_hotkey(&handle, &hotkey) {
                state.inner.lock().unwrap().hotkey_error = Some(e);
            }

            // Tray
            let open = MenuItem::with_id(app, "open", "Open shade", true, None::<&str>)?;
            let edit = MenuItem::with_id(app, "edit", "Add device…", true, None::<&str>)?;
            let reload = MenuItem::with_id(app, "reload", "Reload devices", true, None::<&str>)?;
            let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
            let rustdesk = MenuItem::with_id(app, "rustdesk", "Open RustDesk", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit DeskShade", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let menu = Menu::with_items(app, &[&open, &settings, &rustdesk, &sep, &edit, &reload, &sep, &quit])?;
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().expect("bundle icon"))
                .tooltip("DeskShade")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id.as_ref() {
                    "open" => set_mode(app, Mode::Expanded { pinned: true }),
                    "settings" => {
                        set_mode(app, Mode::Expanded { pinned: true });
                        let _ = app.emit("shade://settings", ());
                    }
                    "edit" => {
                        set_mode(app, Mode::Expanded { pinned: true });
                        let _ = app.emit("shade://add-device", ());
                    }
                    "reload" => reload_devices_inner(app),
                    "rustdesk" => {
                        let settings = app.state::<Arc<AppState>>().inner.lock().unwrap().settings.clone();
                        if launch::open_rustdesk(&settings).is_err() {
                            // Not set up yet: open the shade, which offers "Get RustDesk".
                            set_mode(app, Mode::Expanded { pinned: true });
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        toggle(tray.app_handle());
                    }
                })
                .build(app)?;

            // Window: collapsed pill at the top-centre.
            if let Some(w) = app.get_webview_window(WINDOW) {
                let monitor = state.inner.lock().unwrap().settings.monitor;
                place(&w, monitor, COLLAPSED);
                let _ = w.show();
            }

            // Started by `deskshade-cli open` etc. while DeskShade wasn't running.
            let args: Vec<String> = std::env::args().collect();
            handle_instance_args(&handle, &args, false);

            let h = handle.clone();
            std::thread::spawn(move || hover_loop(h));
            std::thread::spawn(move || poll_loop(handle, poll_rx));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running DeskShade");
}
