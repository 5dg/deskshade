import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Online = "online" | "offline" | "unknown";

interface Device {
  name: string;
  rustdesk_id: string;
  os: string;
  icon: string;
  tags: string[];
  status: Online;
  has_password: boolean;
  session: boolean;
  /** Fields left blank by the user and filled in from the machine ("name", "os", "icon"). */
  auto?: string[];
}

interface Settings {
  hotkey: string;
  monitor: number;
  id_server: string;
  relay_server: string;
  key: string;
  rustdesk_path: string;
  devices_path: string;
  poll_secs: number;
  hide_ids: boolean;
}

interface AppState {
  devices: Device[];
  settings: Settings;
  monitors: string[];
  devices_path: string;
  devices_error: string | null;
  poll_error: string | null;
  hotkey_error: string | null;
  expanded: boolean;
  /** RustDesk IDs with an open session window (including ones not in devices.json). */
  sessions: string[];
  /** Logical size of the shade's monitor. */
  screen: [number, number];
  /** RustDesk exe in use; null if this PC has none yet. */
  rustdesk: string | null;
  rd_download: [number, number] | null;
  rd_error: string | null;
  account: { signed_in: boolean; name: string | null };
  signin: { state: "idle" | "waiting" | "restart" | "error"; url: string | null; name: string | null; error: string | null };
  public_server: boolean;
}

const pillDots = document.getElementById("pill-dots")!;
const panel = document.getElementById("panel")!;

let state: AppState | null = null;
let view: "list" | "settings" | "device" = "list";
let query = "";
let selected = 0;
/** Device form: the device being edited (null = adding), its in-progress values, and whether
 *  Delete has been clicked once (it needs a second click to confirm). */
let editing: Device | null = null;
let draft = { name: "", rustdesk_id: "", os: "", icon: "", tags: "", password: "" };
let confirmDelete = false;
let busy: string | null = null;
let flash: string | null = null;
/** The user chose "Later" for a sign-in that needs RustDesk to restart. */
let signinLater = false;

// Layout (logical px). Must match styles.css.
const PANEL_MIN_W = 460;
const PAD = 8; // panel padding
const GAP = 8; // between tiles
const TILE_W_MAX = 180;
const TILE_W_MIN = 120;
const TILE_CAPTION = 24;
const SCREEN_MARGIN = 24; // matches lib.rs

// ---------- helpers ----------

const ICONS: Record<string, string> = {
  desktop: '<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>',
  laptop: '<svg viewBox="0 0 24 24"><rect x="5" y="5" width="14" height="10" rx="1.5"/><path d="M3 19h18"/></svg>',
  server: '<svg viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="7" rx="1.5"/><rect x="4" y="13" width="16" height="7" rx="1.5"/><path d="M8 7.5h.01M8 16.5h.01"/></svg>',
};
const I = {
  gear: '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>',
  refresh: '<svg viewBox="0 0 24 24"><path d="M21 12a9 9 0 1 1-3-6.7L21 8"/><path d="M21 3v5h-5"/></svg>',
  edit: '<svg viewBox="0 0 24 24"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z"/></svg>',
  key: '<svg viewBox="0 0 24 24"><circle cx="7.5" cy="15.5" r="4.5"/><path d="m10.7 12.3 9.3-9.3M17 6l3 3M15 8l2 2"/></svg>',
  lock: '<svg viewBox="0 0 24 24"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>',
  plus: '<svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>',
};

const esc = (s: string) =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

function iconFor(d: Device): string {
  return ICONS[d.icon] ?? (d.os === "linux" ? ICONS.server : ICONS.desktop);
}

function filtered(): Device[] {
  if (!state) return [];
  const q = query.trim().toLowerCase();
  if (!q) return state.devices;
  return state.devices.filter(
    (d) =>
      d.name.toLowerCase().includes(q) ||
      d.rustdesk_id.includes(q) ||
      d.tags.some((t) => t.toLowerCase().includes(q)),
  );
}

/** Fit `n` 16:9 tiles side by side on this screen, wrapping into rows and shrinking if needed. */
function tileLayout(n: number): { cols: number; tileW: number; panelW: number } {
  const [sw, sh] = state?.screen ?? [1280, 720];
  const maxInner = sw - 2 * SCREEN_MARGIN - 2 * PAD - 2;
  const maxTilesH = sh * 0.62; // leave room for the device list below
  let tileW = TILE_W_MAX;
  let cols = 1;
  for (; tileW >= TILE_W_MIN; tileW -= 5) {
    cols = Math.max(1, Math.min(n, Math.floor((maxInner + GAP) / (tileW + GAP))));
    const rows = Math.ceil(n / cols);
    if (rows * (tileW * 9 / 16 + TILE_CAPTION + GAP) <= maxTilesH) break;
  }
  tileW = Math.max(tileW, TILE_W_MIN);
  const inner = n ? cols * tileW + (cols - 1) * GAP : 0;
  return { cols, tileW, panelW: Math.max(PANEL_MIN_W, inner + 2 * PAD + 2) };
}

// ---------- rendering ----------

function renderPill() {
  const devs = state?.devices ?? [];
  if (devs.length === 0) {
    pillDots.innerHTML = '<span class="bar"></span>';
    return;
  }
  pillDots.innerHTML = devs
    .slice(0, 16)
    .map((d) => `<span class="${d.status}${d.session ? " live" : ""}" title="${esc(d.name)}"></span>`)
    .join("");
}

function renderTiles(): string {
  const s = state!;
  const ids = s.sessions;
  if (ids.length === 0) return "";
  const { cols, tileW } = tileLayout(ids.length);
  const byId = new Map(s.devices.map((d) => [d.rustdesk_id, d]));
  const tiles = ids
    .map((id) => {
      const d = byId.get(id);
      return `
        <div class="tile" data-connect="${esc(id)}" title="Switch to this session">
          <div class="tile-frame" data-tile="${esc(id)}"></div>
          <div class="tile-cap">
            <span class="dot ${d?.status ?? "online"}"></span>
            <span class="tile-name" ${s.settings.hide_ids ? "" : `title="${esc(id)}"`}>${esc(d?.name ?? (s.settings.hide_ids ? "Session" : id))}</span>
          </div>
        </div>`;
    })
    .join("");
  return `<div class="tiles" style="grid-template-columns: repeat(${cols}, ${tileW}px)">${tiles}</div>`;
}

const mb = (n: number) => (n / 1048576).toFixed(1);

/** "Get RustDesk" when this PC has none; progress while downloading; sign-in hint afterwards. */
function renderRustDeskBanner(): string {
  const s = state!;
  if (s.rd_download) {
    const [done, total] = s.rd_download;
    const pct = total ? Math.round((done / total) * 100) : 0;
    return `<div class="banner">
      <div class="banner-text">Downloading RustDesk… ${total ? `${mb(done)} / ${mb(total)} MB` : ""}</div>
      <div class="bar-track"><div class="bar-fill" style="width:${pct}%"></div></div>
    </div>`;
  }
  if (!s.rustdesk) {
    return `<div class="banner">
      <div class="banner-text"><b>One more step:</b> DeskShade connects through RustDesk, which isn't on this PC yet.
        It's downloaded from RustDesk's official GitHub releases (about 25 MB), then its checksum and signature are verified. No installer or admin rights needed.</div>
      ${s.rd_error ? `<div class="err">${esc(s.rd_error)}</div>` : ""}
      <button class="primary" data-get-rd>${s.rd_error ? "Try again" : "Get RustDesk"}</button>
    </div>`;
  }
  return renderSignInBanner();
}

const PROVIDERS: [string, string][] = [["google", "Google"], ["github", "GitHub"], ["microsoft", "Microsoft"]];
const providerButtons = () =>
  PROVIDERS.map(([op, label]) => `<button data-signin="${op}">${label}</button>`).join("");

/** Signing in to RustDesk, right here in DeskShade. RustDesk's public server only connects
 *  signed-in users. */
function renderSignInBanner(): string {
  const s = state!;
  const si = s.signin;
  if (si.state === "waiting") {
    return `<div class="banner">
      <div class="banner-text"><b>Finish signing in in your browser…</b> DeskShade picks it up automatically.</div>
      <div class="banner-actions">${si.url ? '<button data-signin-reopen>Open the sign-in page again</button>' : ""}<button class="ghost" data-signin-cancel>Cancel</button></div>
    </div>`;
  }
  if (si.state === "restart" && !signinLater) {
    const n = s.sessions.length;
    return `<div class="banner">
      <div class="banner-text"><b>Signed in${si.name ? ` as ${esc(si.name)}` : ""}.</b> RustDesk has to restart to use it, which closes your ${n} open session${n === 1 ? "" : "s"}.</div>
      <div class="banner-actions"><button class="primary" data-signin-finish>Restart RustDesk now</button><button class="ghost" data-signin-later>Later</button></div>
    </div>`;
  }
  if (si.state === "error") {
    return `<div class="banner">
      <div class="banner-text"><b>Sign-in didn't work.</b></div>
      <div class="err">${esc(si.error ?? "")}</div>
      <div class="banner-actions">${providerButtons()}</div>
    </div>`;
  }
  if (s.public_server && s.rustdesk && !s.account.signed_in && si.state === "idle") {
    return `<div class="banner">
      <div class="banner-text"><b>Sign in to RustDesk</b> (free). RustDesk's public server only connects signed-in users. Your browser opens for the sign-in.</div>
      <div class="banner-actions">${providerButtons()}</div>
    </div>`;
  }
  return "";
}

function renderList(): string {
  const s = state!;
  const devs = filtered();
  selected = Math.min(selected, Math.max(0, devs.length - 1));
  const online = s.devices.filter((d) => d.status === "online").length;

  const rows = devs
    .map((d, i) => {
      const sub = [s.settings.hide_ids ? "" : d.rustdesk_id, d.os, ...d.tags.map((t) => `<span class="tag">#${esc(t)}</span>`)]
        .filter(Boolean)
        .join(" · ");
      return `
        <div class="cell">
        <div class="row ${i === selected ? "sel" : ""} ${busy === d.rustdesk_id ? "busy" : ""}" data-connect="${esc(d.rustdesk_id)}" data-idx="${i}">
          <span class="dot ${d.status}" title="${d.status}"></span>
          <span class="glyph">${iconFor(d)}</span>
          <div class="main">
            <div class="name">${esc(d.name)}${d.session ? ' <span class="live" title="A RustDesk session is open. Click to switch to it">LIVE</span>' : ""}</div>
            <div class="sub">${busy === d.rustdesk_id ? "Opening RustDesk…" : sub}</div>
          </div>
          <span class="lock ${d.has_password ? "" : "off"}" title="${d.has_password ? "Password stored in Credential Manager" : "No stored password: RustDesk will ask"}">${I.lock}</span>
          <button class="icon ghost act" title="Edit device" data-edit-device="${esc(d.rustdesk_id)}">${I.edit}</button>
        </div>
        </div>`;
    })
    .join("");

  const errors = [s.devices_error, s.hotkey_error, s.poll_error && `Online status: ${s.poll_error}`, flash]
    .filter(Boolean)
    .map((e) => `<div class="err">${esc(e!)}</div>`)
    .join("");

  const empty =
    s.devices.length === 0
      ? `<div class="empty">No devices yet. Add the computers you control with RustDesk.<br/><br/><button class="primary" data-add>${I.plus} Add a device</button></div>`
      : devs.length === 0
        ? `<div class="empty">No device matches “${esc(query)}”.</div>`
        : "";

  const keys = `${s.settings.hotkey} toggle · ↑↓ Enter connect · Esc close · click a tile to switch to that session · drag here to move the shade to another monitor`;
  return `
    <div class="head" title="${esc(keys)}">
      <span class="title">DeskShade</span>
      <span class="count">${online}/${s.devices.length} online${s.sessions.length ? ` · ${s.sessions.length} open` : ""}</span>
      <span class="spacer"></span>
      <button class="icon ghost" title="Refresh devices and status" data-reload>${I.refresh}</button>
      <button class="icon ghost" title="Add a device" data-add>${I.plus}</button>
      <button class="icon ghost" title="Settings" data-settings>${I.gear}</button>
    </div>
    ${renderRustDeskBanner()}
    ${renderTiles()}
    ${s.devices.length > 4 ? `<input class="search" placeholder="Filter devices…" value="${esc(query)}" data-search />` : ""}
    <div class="list">${rows}${empty}</div>
    ${errors}`;
}

// "" = Auto: filled in from the machine itself.
const TYPES: [string, string][] = [["", "Auto"], ["desktop", "Desktop"], ["laptop", "Laptop"], ["server", "Server"]];
const OSES: [string, string][] = [["", "Auto"], ["windows", "Windows"], ["linux", "Linux"], ["macos", "macOS"], ["other", "Other"]];
const isAuto = (d: Device | null, f: string) => !!d?.auto?.includes(f);

function startDeviceForm(d: Device | null) {
  editing = d;
  confirmDelete = false;
  flash = null;
  draft = d
    ? {
        name: isAuto(d, "name") ? "" : d.name,
        rustdesk_id: d.rustdesk_id,
        os: isAuto(d, "os") ? "" : d.os,
        icon: isAuto(d, "icon") ? "" : d.icon,
        tags: d.tags.join(", "),
        password: "",
      }
    : { name: "", rustdesk_id: "", os: "", icon: "", tags: "", password: "" };
  view = "device";
  render();
  panel.querySelector<HTMLInputElement>(d ? "[data-draft=name]" : "[data-draft=rustdesk_id]")?.focus();
}

/** Add or edit a device. Values live in `draft`, so a background refresh never wipes typing. */
function renderDevice(): string {
  const d = draft;
  const pwHint = editing?.has_password
    ? "A password is saved. Leave empty to keep it."
    : "Optional. Without one, RustDesk asks each time.";
  const autoName = isAuto(editing, "name") && editing && !editing.name.startsWith("Device ") ? editing.name : "";
  const label = (list: [string, string][], v: string | undefined) => list.find(([k]) => k === v)?.[1] ?? "";
  const autoNow = (f: "os" | "icon", list: [string, string][]) =>
    isAuto(editing, f) && editing?.[f] ? ` (now ${label(list, editing[f])})` : "";
  return `
    <div class="head"><span class="title">${editing ? "Edit device" : "Add a device"}</span></div>
    <div class="form">
      <label>RustDesk ID</label><input data-draft="rustdesk_id" value="${esc(d.rustdesk_id)}" placeholder="e.g. 123 456 789" inputmode="numeric" autocomplete="off" />
      <div class="hint">Shown in RustDesk on that computer, under "Your Desktop" → ID. This is the only field you need.</div>
      <label>Name</label><input data-draft="name" value="${esc(d.name)}" placeholder="${autoName ? `Auto: ${esc(autoName)}` : "Auto: the computer's own name"}" maxlength="60" />
      <label>Type</label>
      <div class="seg">${TYPES.map(([v, l]) => `<button type="button" class="${d.icon === v ? "on" : ""}" data-pick-icon="${v}">${ICONS[v] ?? ""} ${l}${v === "" ? esc(autoNow("icon", TYPES)) : ""}</button>`).join("")}</div>
      <label>System</label>
      <div class="seg">${OSES.map(([v, l]) => `<button type="button" class="${d.os === v ? "on" : ""}" data-pick-os="${v}">${l}${v === "" ? esc(autoNow("os", OSES)) : ""}</button>`).join("")}</div>
      <div class="hint">Auto fills these in from the computer itself (after your first connection to it) and keeps them up to date.</div>
      <label>Tags</label><input data-draft="tags" value="${esc(d.tags)}" placeholder="e.g. work, home (optional)" />
      <label>Password</label><input data-draft="password" type="password" value="${esc(d.password)}" placeholder="${editing?.has_password ? "•••••••• (saved)" : "optional"}" autocomplete="new-password" />
      <div class="hint">${pwHint} Stored in Windows Credential Manager, never in a file.</div>
    </div>
    ${flash ? `<div class="err">${esc(flash)}</div>` : ""}
    <div class="actions">
      ${editing ? `<button class="danger ghost" data-dev-delete>${confirmDelete ? "Click again to delete" : "Delete"}</button><span class="spacer"></span>` : ""}
      <button class="ghost" data-cancel>Cancel</button>
      <button class="primary" data-dev-save>${editing ? "Save" : "Add device"}</button>
    </div>`;
}

async function saveDevice() {
  const device = {
    name: draft.name,
    rustdesk_id: draft.rustdesk_id,
    os: draft.os,
    icon: draft.icon,
    tags: draft.tags.split(",").map((t) => t.trim()).filter(Boolean),
  };
  try {
    await invoke("device_save", { originalId: editing?.rustdesk_id ?? null, device, password: draft.password || null });
    draft.password = "";
    flash = null;
    view = "list";
    editing = null;
  } catch (e) {
    flash = String(e);
  }
  refresh();
}

async function deleteDevice() {
  if (!editing) return;
  if (!confirmDelete) {
    confirmDelete = true;
    render();
    return;
  }
  try {
    await invoke("device_delete", { id: editing.rustdesk_id });
    view = "list";
    editing = null;
    flash = null;
  } catch (e) {
    flash = String(e);
  }
  refresh();
}

function renderSettings(): string {
  const s = state!.settings;
  const mons = state!.monitors.length ? state!.monitors : ["Primary"];
  return `
    <div class="head"><span class="title">Settings</span></div>
    <form class="form" data-form>
      <label>Hotkey</label><input name="hotkey" value="${esc(s.hotkey)}" />
      <div class="hint">e.g. Ctrl+Alt+Space, Ctrl+Alt+D</div>
      <label>Monitor</label>
      <select name="monitor">${mons.map((m, i) => `<option value="${i}" ${i === s.monitor ? "selected" : ""}>${esc(m)}</option>`).join("")}</select>
      <label>Status poll (s)</label><input name="poll_secs" type="number" min="5" max="600" value="${s.poll_secs}" />
      <label>Privacy</label><label class="check"><input type="checkbox" name="hide_ids" ${s.hide_ids ? "checked" : ""} /> Hide RustDesk IDs</label>
      <div class="hint">For screenshots, recordings and screen sharing.</div>
      <h4>RustDesk account</h4>
      <label>Status</label>
      <div class="account">${
        state!.account.signed_in
          ? `Signed in${state!.account.name ? ` as <b>${esc(state!.account.name)}</b>` : ""} <button type="button" class="ghost" data-signout>Sign out</button>`
          : state!.signin.state === "restart"
            ? `Signed in; <button type="button" class="primary" data-signin-finish>Restart RustDesk to finish</button>`
            : `Not signed in ${providerButtons().replaceAll("<button", '<button type="button"')}`
      }</div>
      <label>RustDesk app</label>
      <div class="account"><button type="button" data-open-rd ${state!.rustdesk ? "" : "disabled"}>Open RustDesk</button></div>
      <h4>RustDesk server</h4>
      <label>ID server</label><input name="id_server" value="${esc(s.id_server)}" placeholder="empty = public server" />
      <label>Relay server</label><input name="relay_server" value="${esc(s.relay_server)}" placeholder="empty = default" />
      <label>Key</label><input name="key" value="${esc(s.key)}" placeholder="empty = public key" />
      <div class="hint">Public servers need you to be signed in to RustDesk on this PC.</div>
      <h4>Paths</h4>
      <label>RustDesk.exe</label><input name="rustdesk_path" value="${esc(s.rustdesk_path)}" placeholder="C:\\Program Files\\RustDesk\\RustDesk.exe" />
      <label>Devices file</label><input name="devices_path" value="${esc(s.devices_path)}" placeholder="default" />
      <div class="hint path">${esc(state!.devices_path)} · <a href="#" data-edit>open file</a></div>
    </form>
    ${flash ? `<div class="err">${esc(flash)}</div>` : ""}
    <div class="actions">
      <button class="ghost" data-cancel>Cancel</button>
      <button class="primary" data-save>Save</button>
    </div>`;
}

function render() {
  if (!state) return;
  document.body.classList.toggle("expanded", state.expanded);
  renderPill();
  panel.hidden = !state.expanded;
  if (!state.expanded) return;
  const focused = document.activeElement as HTMLInputElement | null;
  const refocus = focused?.matches?.("[data-search]") ? focused.selectionStart : null;
  panel.style.width = `${view === "list" ? tileLayout(state.sessions.length).panelW : PANEL_MIN_W}px`;
  // Keep focus (and the caret) in whichever field had it across re-renders.
  const focusKey = focused?.dataset?.draft ?? (refocus !== null ? "search" : null);
  const caret = focused?.selectionStart ?? null;
  panel.innerHTML = view === "settings" ? renderSettings() : view === "device" ? renderDevice() : renderList();
  if (focusKey) {
    const el = panel.querySelector<HTMLInputElement>(focusKey === "search" ? "[data-search]" : `[data-draft="${focusKey}"]`);
    el?.focus();
    if (caret !== null && el?.type !== "password") el?.setSelectionRange(caret, caret);
  }
  reportSize();
  syncTiles();
}

let lastSize = "";
function reportSize() {
  const r = panel.getBoundingClientRect();
  const w = Math.ceil(r.width);
  const h = Math.ceil(r.height);
  const key = `${w}x${h}`;
  if (w > 0 && h > 0 && key !== lastSize) {
    lastSize = key;
    invoke("panel_size", { width: w, height: h });
  }
}
new ResizeObserver(() => {
  if (state?.expanded) {
    reportSize();
    syncTiles();
  }
}).observe(panel);

// Windows (DWM) draws each live session over its tile's frame box, so we send the backend the
// boxes in physical pixels. Re-sent only when something moved.
let tilesKey = "";
function syncTiles() {
  const k = window.devicePixelRatio || 1;
  const tiles = state?.expanded
    ? [...panel.querySelectorAll<HTMLElement>("[data-tile]")].map((el) => {
        const r = el.getBoundingClientRect();
        return { id: el.dataset.tile!, rect: { x: r.left * k, y: r.top * k, w: r.width * k, h: r.height * k } };
      })
    : [];
  const key = JSON.stringify(tiles.map((t) => [t.id, ...Object.values(t.rect).map(Math.round)]));
  if (key === tilesKey) return;
  tilesKey = key;
  invoke("tiles_sync", { tiles });
}

async function refresh() {
  state = await invoke<AppState>("get_state");
  if (state.signin.state !== "restart") signinLater = false;
  render();
}

// ---------- actions ----------

async function connect(id: string) {
  if (busy) return;
  busy = id;
  flash = null;
  render();
  try {
    await invoke("connect", { id });
  } catch (e) {
    flash = String(e);
  } finally {
    setTimeout(() => {
      busy = null;
      refresh();
    }, 800);
  }
}

async function saveSettings() {
  const form = panel.querySelector<HTMLFormElement>("[data-form]")!;
  const f = new FormData(form);
  const str = (k: string) => String(f.get(k) ?? "").trim();
  const settings: Settings = {
    hotkey: str("hotkey") || "Ctrl+Alt+Space",
    monitor: Number(f.get("monitor") ?? 0),
    poll_secs: Math.max(5, Number(f.get("poll_secs") ?? 20)),
    id_server: str("id_server"),
    relay_server: str("relay_server"),
    key: str("key"),
    rustdesk_path: str("rustdesk_path"),
    devices_path: str("devices_path"),
    hide_ids: f.get("hide_ids") === "on",
  };
  try {
    await invoke("save_settings", { settings });
    flash = null;
    view = "list";
  } catch (e) {
    flash = String(e);
  }
  refresh();
}

// ---------- events ----------

panel.addEventListener("click", (ev) => {
  const t = ev.target as HTMLElement;
  const rd = t.closest<HTMLElement>(
    "[data-get-rd],[data-open-rd],[data-signin],[data-signin-reopen],[data-signin-cancel],[data-signin-finish],[data-signin-later],[data-signout]",
  );
  if (rd) {
    const fail = (e: unknown) => { flash = String(e); render(); };
    if (rd.matches("[data-get-rd]")) invoke("get_rustdesk");
    else if (rd.matches("[data-open-rd]")) invoke("open_rustdesk").catch(fail);
    else if (rd.dataset.signin) invoke("signin_start", { op: rd.dataset.signin }).catch(fail);
    else if (rd.matches("[data-signin-reopen]")) invoke("signin_reopen").catch(fail);
    else if (rd.matches("[data-signin-cancel]")) invoke("signin_cancel");
    else if (rd.matches("[data-signin-finish]")) invoke("signin_finish");
    else if (rd.matches("[data-signin-later]")) { signinLater = true; render(); }
    else if (rd.matches("[data-signout]")) invoke("sign_out");
    return;
  }
  const el = t.closest<HTMLElement>(
    "[data-edit-device],[data-add],[data-dev-save],[data-dev-delete],[data-pick-icon],[data-pick-os],[data-connect],[data-settings],[data-edit],[data-reload],[data-save],[data-cancel]",
  );
  if (!el) return;
  if (el.dataset.editDevice) {
    ev.stopPropagation(); // the pencil sits inside the row, which would connect
    const d = state?.devices.find((x) => x.rustdesk_id === el.dataset.editDevice);
    if (d) startDeviceForm(d);
  } else if (el.matches("[data-add]")) startDeviceForm(null);
  else if (el.matches("[data-dev-save]")) saveDevice();
  else if (el.matches("[data-dev-delete]")) deleteDevice();
  else if (el.dataset.pickIcon !== undefined) { draft.icon = el.dataset.pickIcon; render(); }
  else if (el.dataset.pickOs !== undefined) { draft.os = el.dataset.pickOs; render(); }
  else if (el.dataset.connect) connect(el.dataset.connect);
  else if (el.matches("[data-settings]")) { view = "settings"; flash = null; render(); }
  else if (el.matches("[data-edit]")) { ev.preventDefault(); invoke("open_devices_file").catch((e) => { flash = String(e); render(); }); }
  else if (el.matches("[data-reload]")) invoke("reload_devices");
  else if (el.matches("[data-save]")) saveSettings();
  else if (el.matches("[data-cancel]")) { view = "list"; editing = null; flash = null; render(); }
});

panel.addEventListener("input", (ev) => {
  const t = ev.target as HTMLInputElement;
  const key = t.dataset.draft as keyof typeof draft | undefined;
  if (key) {
    draft[key] = t.value;
    confirmDelete = false;
    return;
  }
  if (t.matches("[data-search]")) {
    query = t.value;
    selected = 0;
    render();
  }
});

// Keep tiles and LIVE badges current while the list is open (sessions opened or closed elsewhere).
setInterval(() => { if (state?.expanded && view === "list") refresh(); }, 2000);

// Any interaction pins the panel open until Esc or a click outside.
panel.addEventListener("pointerdown", (ev) => {
  invoke("pin");
  // Drag the shade by its header (not its buttons) to move it to another monitor.
  const t = ev.target as HTMLElement;
  if (ev.button === 0 && t.closest(".head") && !t.closest("button, input, select, a")) {
    ev.preventDefault();
    invoke("drag_start", { fromPill: false });
  }
});
// The pill: a click opens the shade and a drag moves it; drag_start tells them apart.
document.getElementById("pill")!.addEventListener("pointerdown", (ev) => {
  if (ev.button === 0) invoke("drag_start", { fromPill: true });
});

window.addEventListener("keydown", (ev) => {
  invoke("pin");
  if (ev.key === "Escape") {
    ev.preventDefault();
    if (view !== "list") { view = "list"; editing = null; flash = null; render(); }
    else invoke("collapse");
    return;
  }
  if (view === "device" && ev.key === "Enter") { ev.preventDefault(); saveDevice(); return; }
  if (view !== "list") return;
  const devs = filtered();
  if (ev.key === "ArrowDown") { selected = Math.min(devs.length - 1, selected + 1); render(); ev.preventDefault(); }
  else if (ev.key === "ArrowUp") { selected = Math.max(0, selected - 1); render(); ev.preventDefault(); }
  else if (ev.key === "Enter" && devs[selected]) { ev.preventDefault(); connect(devs[selected].rustdesk_id); }
});

listen<boolean>("shade://mode", (e) => {
  if (state) state.expanded = e.payload;
  if (!e.payload) { editing = null; view = "list"; query = ""; flash = null; lastSize = ""; tilesKey = ""; }
  refresh();
});
listen("shade://changed", () => refresh());
listen("shade://settings", () => { view = "settings"; refresh(); });
listen("shade://add-device", () => { refresh().then(() => startDeviceForm(null)); });

refresh();
