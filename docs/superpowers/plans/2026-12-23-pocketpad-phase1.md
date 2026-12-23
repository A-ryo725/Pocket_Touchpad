# PocketPad Phase 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A single Windows .exe that shows a QR code and turns a phone's browser into a low-latency touchpad.

**Architecture:** The phone page (Vanilla TS) turns pointer events into gestures and sends 3-5 byte binary frames over WebSocket. The Rust side (axum in a Tauri v2 app) authenticates, applies sensitivity/acceleration, and injects input through the `InputBackend` trait. All settings live on the PC and are pushed to the phone as JSON text frames.

**Tech Stack:** Rust (stable), Tauri 2 (NOT 3 alpha), tokio, axum 0.8, rust-embed 8, if-addrs, qrcode, serde, rand, `windows` crate; TypeScript, Vite, Vitest; pnpm workspace.

**Spec:** `docs/superpowers/specs/2026-12-23-pocketpad-phase1-design.md` (with `requirements.md` and `AGENTS.md`)

## Global Constraints

- Product name is `PocketPad` everywhere. User-facing text is Japanese. Code comments: sparse.
- No JSON on the hot path (move/button/scroll/shortcut). All integers Little Endian. `TCP_NODELAY = true` on every accepted socket.
- No file I/O, blocking work, long locks, or avoidable heap allocation between receiving a frame and OS input.
- Never delay cursor movement to decide tap vs move: at 4px travel, start sending immediately, including the accumulated travel.
- No settings UI, gear or button on the phone page beyond the optional button zone and shortcut bar.
- No React/Vue. `src-mobile/dist` total <= 100KB (target 50KB).
- OS-specific input APIs only inside `src-tauri/src/input/`, behind `#[cfg(target_os = ...)]`.
- On disconnect, timeout, error, takeover, token regeneration and app exit: release every held mouse button and modifier.
- Token >= 128 bits, new on every launch; unauthenticated or mismatched WebSocket is rejected before upgrade.
- No external communication, telemetry or CDN. No Wake Lock, no `getCoalescedEvents()`.
- Tunable numbers live in a tuning/config struct, not scattered literals.
- Phase 1 only: no pinch, no 3-finger swipe, no PWA, no pause hotkey, no macOS backend, no signing/updater.
- Must pass: `pnpm exec tsc --noEmit`, `pnpm test`, `pnpm build` in both frontends; `cargo test`; `cargo clippy --all-targets -- -D warnings`; `cargo clippy --target x86_64-pc-windows-gnu -- -D warnings`.
- Commit messages end with the attribution trailer lines given in the dispatch. Never write an AI model identifier elsewhere in the repo.

## Wire protocol (shared by Tasks 1-3)

| Byte 0 | Direction | Payload | Total |
|---|---|---|---|
| `0x01` move | phone→PC | `dx:i16 dy:i16`, finger CSS px x16 | 5 |
| `0x02` button | phone→PC | `button:u8` 0 left/1 right/2 middle, `state:u8` 0 up/1 down/2 click | 3 |
| `0x03` scroll | phone→PC | `dx:i16 dy:i16`, finger CSS px x16 | 5 |
| `0x05` ping | PC→phone, echoed unchanged | `timestamp:u32` microseconds, wrapping | 5 |
| `0x06` shortcut | phone→PC | `shortcutId:u16` | 3 |

`0x07` is a JSON **text** frame, PC→phone only, on connect and on change:
`{"type":"config","showButtons":bool,"showShortcutBar":bool,"shortcutBarPosition":"top"|"bottom","orientation":"auto"|"portrait"|"landscape","tapClick":bool,"dragLock":bool,"haptics":bool,"shortcuts":[{"id":number,"label":string}]}`

HTTP: page `/?t=<token>`; `GET /auth?t=<token>&c=<clientId>` → 204 ok / 401 bad token / 409 another phone connected; `GET /ws?t=<token>&c=<clientId>` → upgrade, or 401/409 with the same meaning.

## Review Focus

1. Phone locks or leaves Wi-Fi mid-drag: PC releases the button within 2s; a late frame from the old socket does nothing. (Task 3 `silent_client_times_out_and_releases`, `takeover_ignores_old_session`)
2. Double-tap-drag on a file must drag, not open it: only one Down is sent. (Task 1 `tapThenDragSendsSingleDown`)
3. Lifting one of two fingers after scrolling must not jump the cursor. (Task 1 `fingerLeftAfterScrollDoesNotMove`)
4. A corrupt or hand-edited settings file: app starts with defaults, original kept as `.bak`, out-of-range values clamped. (Task 2)
5. Move travel larger than an i16 x16 (2047px): split over several frames, none lost. (Task 1 `largeDeltaIsSplit`)

---

### Task 1: Phone client (`src-mobile/`)

**Files:**
- Create: root `package.json`, `pnpm-workspace.yaml` (`src-mobile`, `src-desktop`), `.gitignore` (node_modules, dist, target, .superpowers, `src-tauri/gen/schemas`)
- Create: `src-mobile/{package.json,tsconfig.json,vite.config.ts,index.html}`, `src-mobile/src/{main,touchpad,protocol,connection,ui}.ts`, `src-mobile/src/style.css`
- Test: `src-mobile/src/{protocol,touchpad,connection}.test.ts` (Vitest)

**Interfaces — Produces:**
```ts
// protocol.ts
export const enum Button { Left, Right, Middle }
export const enum ButtonState { Up, Down, Click }
export function encodeMove(dx: number, dy: number): ArrayBuffer;   // already x16 integers
export function encodeScroll(dx: number, dy: number): ArrayBuffer;
export function encodeButton(b: Button, s: ButtonState): ArrayBuffer;
export function encodeShortcut(id: number): ArrayBuffer;
export function isPing(d: ArrayBuffer): boolean;
export interface ClientConfig { /* fields of the 0x07 frame, minus type */ }
export function parseConfig(text: string): ClientConfig | null;     // null when malformed
// touchpad.ts — pure, no DOM, time injected in ms
export interface Output { move(dx: number, dy: number): void; scroll(dx: number, dy: number): void; button(b: Button, s: ButtonState): void }  // px floats
export const defaultTuning: GestureTuning; // moveThresholdPx 4, tapMaxMs 250, tapReleaseMs 180, dragLockMs 400, inertia start/friction/stop
export class TouchpadMachine {
  constructor(out: Output, tuning?: GestureTuning);
  setOptions(o: { tapClick: boolean; dragLock: boolean }): void;
  down(id: number, x: number, y: number, t: number): void;
  move(id: number, x: number, y: number, t: number): void;
  up(id: number, t: number): void;
  cancel(id: number, t: number): void;
  tick(t: number): void;        // timers and inertia
  needsTick(): boolean;
  reset(): void;                // drop state without output; used on disconnect
}
```

**Behavior:**
- One finger: move. Tap: left Down at lift, Up when `tapReleaseMs` elapses. Touch again before that: past the threshold it becomes a drag (still the same Down); lifted quickly it sends Up, then a new tap's Down. A second touch held past `tapMaxMs` without moving is also a drag hold. Drag lift: Up after `dragLockMs`, or immediately with dragLock off; a touch inside the lock window continues the drag, even if that finger is then lifted without moving (restart the lock window).
- Two-finger tap: right Click. Three-finger tap: middle Click. Tap time is first down to last up; any finger past the threshold cancels it. `tapClick:false` disables all taps and tap-drag.
- Two fingers: scroll by the mean finger delta; on lift, continue with decaying inertia; any new touch stops inertia. Threshold applies before scrolling starts. After scrolling, a remaining finger does nothing until all fingers lift. Extra fingers during a drag are ignored. 3+ finger motion does nothing.
- `cancel` ends without a tap and releases a held drag at once.
- Sender (in `connection.ts` or `main.ts`): keeps x16 remainders, coalesces moves/scrolls, sends at once when >= 8ms since the last send, otherwise on the next animation frame. Pending motion is flushed before any button or shortcut frame. When `ws.bufferedAmount > 256` discard pending motion, never buttons.
- Connection: client id from `crypto.getRandomValues` (works on HTTP; `randomUUID` does not) in `sessionStorage`. Echo pings immediately. No ping for 3s: close and reconnect. Retry after 250ms doubling to 2s; reconnect at once on `visibilitychange` to visible, `online`, `pageshow`. Before each retry `fetch('/auth…')` decides the state: 401 → stop, "QRコードを読み取り直してください"; 409 → "別のスマホが接続中です", keep retrying at 2s; otherwise "接続中…".
- On socket close: `reset()` the machine. No input is sent or queued while disconnected.
- UI: black `#000`; optional left/right button zone at the bottom (pointerdown→Down, up/cancel→Up; usable with another finger moving in the pad); optional shortcut bar, wrapping grid, fires on pointerdown. Pointers starting in the bar or zone never reach the machine. A release after the zone is hidden by config must still send Up. Status text is non-interactive (`pointer-events:none`). Labels are set with `textContent`.
- Lockdown: viewport `user-scalable=no, viewport-fit=cover`; CSS `touch-action:none; overscroll-behavior:none; user-select:none; -webkit-touch-callout:none`; non-passive `touchstart`/`touchmove`/`gesturestart`/`contextmenu` preventDefault. Pointers starting within the safe margin (left/right 12px, top 16px, bottom 20px, plus `safe-area-inset`) are ignored; bar and zone sit inside it.
- On pointerup, if fullscreen is supported and not active, request it, then `screen.orientation.lock()` for portrait/landscape (`unlock()` for auto); swallow failures. Reapply when the config changes.
- Haptics: `navigator.vibrate?.(10)` on click, drag start and shortcut, when enabled.

- [ ] **Step 1:** Write failing `protocol.test.ts`: `encodeMove(-1, 300)` bytes `[1,0xff,0xff,0x2c,0x01]`; min/max i16; every frame's length; `parseConfig` returns null for invalid JSON, wrong `type`, and non-array shortcuts.
- [ ] **Step 2:** Write failing `touchpad.test.ts` with a recording Output: `movesImmediatelyPastThreshold` (5px move at t=1 outputs 5px at t=1); `tapSendsDownThenDelayedUp`; `tapThenDragSendsSingleDown`; `doubleTapSendsTwoPairs` (Down,Up,Down,Up); `dragLockContinuesAcrossLift`; `dragLockOffReleasesImmediately`; `twoFingerTapRightClick`; `threeFingerTapMiddleClick`; `twoFingerScrollNoMove`; `fingerLeftAfterScrollDoesNotMove`; `inertiaDecaysAndStopsOnTouch`; `cancelReleasesDrag`; `tapClickOffSendsNothing`; `slowPressIsNotTap`.
- [ ] **Step 3:** Write failing `connection.test.ts` with a fake socket: `largeDeltaIsSplit`; `flushesMotionBeforeButton`; `keepsSubpixelRemainder` (sixteen 1/32px moves total 8 units); `dropsMotionWhenBuffered`; `echoesPing`.
- [ ] **Step 4:** Run `pnpm test` in `src-mobile`; confirm failures; implement; confirm passes.
- [ ] **Step 5:** `pnpm exec tsc --noEmit && pnpm build`; dist total under 100KB. Open the build in the preinstalled Playwright Chromium (mobile emulation) and look at a screenshot with both bar and zone on. Commit.

---

### Task 2: Rust core (`src-tauri/`: protocol, input, config, network)

**Files:**
- Create: `src-tauri/Cargo.toml` (package `pocketpad`, lib `pocketpad_lib`; release profile lto, codegen-units 1, strip, opt-level 3, panic unwind), `src-tauri/src/lib.rs`, `protocol/mod.rs`, `input/{mod,engine,keys,windows,unsupported}.rs`, `config/{mod,shortcuts}.rs`, `network/{mod,qr}.rs`. No Tauri dependency yet. Tests inline `#[cfg(test)]`.

**Interfaces — Produces:**
```rust
// protocol
pub enum ClientEvent { Move{dx:i16,dy:i16}, Button{button:MouseButton,state:ButtonState}, Scroll{dx:i16,dy:i16}, Pong{timestamp:u32}, Shortcut{id:u16} }
pub fn decode(frame:&[u8]) -> Result<ClientEvent, DecodeError>;   // exact length required
pub fn encode(ev:&ClientEvent) -> ([u8;5], usize);                 // for round-trip tests and ping
// input
pub trait InputBackend: Send { fn move_rel(&mut self,dx:i32,dy:i32)->Result<(),InputError>; fn button(&mut self,b:MouseButton,down:bool)->Result<(),InputError>; fn scroll(&mut self,dx:i32,dy:i32)->Result<(),InputError>; fn key(&mut self,k:Key,down:bool)->Result<(),InputError>; } // scroll: 120 = one notch, +y = wheel up, +x = right
pub fn platform_backend() -> Box<dyn InputBackend>;
pub struct InputEngine; // new(Box<dyn InputBackend>, &Settings), apply_settings(&Settings), begin_session()->u64, end_session(u64), handle(session:u64,&ClientEvent,now:Instant), release_all()
// config
pub struct Settings { pointer_speed:f32, acceleration:f32, scroll_speed:f32, natural_scroll:bool, tap_click:bool, drag_lock:bool, show_buttons:bool, show_shortcut_bar:bool, shortcut_bar_position:BarPosition, orientation:Orientation, haptics:bool, shortcuts:Vec<Shortcut>, preferred_ip:Option<Ipv4Addr> } // serde camelCase, #[serde(default)]
pub struct Shortcut { id:u16, label:String, modifiers:Vec<Modifier>, key:Key } // Modifier: primary|ctrl|alt|shift|meta
pub fn default_shortcuts(os:TargetOs)->Vec<Shortcut>;
impl Settings { pub fn sanitized(self)->Self; pub fn client_config_json(&self)->String; }
pub struct SettingsStore; // load(path)->(Self, Settings), save(&Settings)->io::Result<()> (temp file + rename)
// network
pub struct Candidate { ip:Ipv4Addr, name:String, is_virtual:bool }
pub fn candidates()->Vec<Candidate>; pub fn rank(Vec<Candidate>, default_route:Option<Ipv4Addr>)->Vec<Candidate>;
pub fn is_local_peer(peer:IpAddr, nets:&[(Ipv4Addr,Ipv4Addr)])->bool; // (ip, netmask)
pub fn generate_token()->String; // 32 random bytes from the OS RNG, base64url or hex
pub fn token_matches(a:&str,b:&str)->bool; // constant time
pub fn qr_svg(url:&str)->String;
```

**Behavior:**
- `Key` serializes as `KeyboardEvent.code` names: `KeyA`-`KeyZ`, `Digit0`-`9`, `F1`-`F24`, arrows, `Home End PageUp PageDown Insert Delete Backspace Tab Enter Escape Space`, `Minus Equal Comma Period Slash Semicolon BracketLeft BracketRight`, `AudioVolumeUp AudioVolumeDown AudioVolumeMute MediaPlayPause MediaTrackNext MediaTrackPrevious BrowserBack BrowserForward`, plus modifier keys used internally. `primary` resolves to Ctrl on Windows, Cmd on macOS.
- Pointer: gain = `pointer_speed * BASE * accel(speed)`; `accel` is monotonic, about 0.6x at very slow, bounded above, and exactly 1 at `acceleration = 0`. Speed is smoothed from `|delta|/dt`, dt clamped to 6-50ms so Wi-Fi bursts do not cause spikes; reset after a 100ms gap. Remainders of move and scroll are kept separately. Constants in a `Tuning` struct.
- Clamp: speeds 0.2-5.0, acceleration 0.0-1.0; NaN → default. Label trimmed to 20 chars, empty label → key name. Duplicate ids are reassigned. At most 24 shortcuts.
- Engine ignores events whose session is not current. Duplicate Down and unmatched Up send nothing to the OS. Click = down+up; if the button is already held, ignore. Shortcut: modifiers down, key down, key up, modifiers up in reverse; tracked so `release_all` covers a failure midway. A failed OS call does not panic and does not lose the need to release. `begin_session` and matching `end_session` release everything.
- Natural scroll ON: finger down moves content down (wheel up).
- Presets, in order. Windows: コピー primary+KeyC, 貼り付け primary+KeyV, 元に戻す primary+KeyZ, 戻る alt+ArrowLeft, 進む alt+ArrowRight, 次のタブ ctrl+Tab, アプリ切替 alt+Tab, デスクトップ meta+KeyD, 音量＋, 音量−, 再生/停止. macOS: 戻る primary+BracketLeft, 進む primary+BracketRight, アプリ切替 primary+Tab, デスクトップ F11, others the same.
- `windows.rs`: `SendInput`, `MOUSEEVENTF_MOVE` relative, WHEEL/HWHEEL, VK codes, `KEYEVENTF_EXTENDEDKEY` for navigation/media/Win keys; batch of one, return value checked. Separate pure functions build `INPUT` values so they can be tested on Windows CI.
- `rank`: exclude loopback; physical before virtual (name contains, case-insensitive: vEthernet, WSL, Docker, VMware, VirtualBox, Hyper-V, Tailscale, WireGuard, ZeroTier, TAP, VPN, br-, veth); then default route; then 192.168 > 10 > 172.16/12 > other; 169.254 last. Find the default route with a UDP `connect` to 192.0.2.1 (sends no packet). Read the `if-addrs` source: if its Windows name is a GUID, obtain the friendly name (cfg-gated `GetAdaptersAddresses`).

- [ ] **Step 1:** Failing protocol tests: round trip for every type incl. `i16::MIN/MAX`, exact bytes `[1,0xff,0xff,0x2c,0x01]` = Move{-1,300}; empty, short, long, unknown type and bad enum values are errors.
- [ ] **Step 2:** Failing engine tests with a recording backend: `subpixel_accumulates`, `slow_negative_motion_is_symmetric`, `accel_zero_is_linear`, `accel_monotonic_and_bounded`, `burst_does_not_spike`, `release_all_releases_buttons_and_modifiers`, `stale_session_ignored`, `duplicate_down_sent_once`, `shortcut_order`, `failed_shortcut_releases_modifiers`, `natural_scroll_flips_sign`.
- [ ] **Step 3:** Failing config tests: round trip; missing fields → defaults; corrupt file → defaults and `.bak`; clamps; NaN; duplicate ids; both presets; `client_config_json` matches the protocol table and contains no key bindings.
- [ ] **Step 4:** Failing network tests: Wi-Fi beats vEthernet even when the virtual one is the default route; `is_local_peer` true for 192.168.1.5 and same-subnet public, false for 8.8.8.8; IPv4-mapped IPv6 handled; tokens differ and carry >= 128 bits; QR is SVG.
- [ ] **Step 5:** Implement; run `cargo test`, both clippy commands. Commit.

---

### Task 3: Server (`src-tauri/src/server/`)

**Files:**
- Create: `src-tauri/src/server/{mod,hub,session,assets}.rs`, `src-tauri/build.rs` (clear error if `src-mobile/dist/index.html` is missing), `src-tauri/examples/dev_server.rs`
- Test: `src-tauri/tests/server.rs` (tokio-tungstenite as dev-dependency)

**Interfaces — Consumes:** Task 2. **Produces:**
```rust
pub struct Hub; // Arc-shared
impl Hub {
  pub fn new(engine: InputEngine, settings: Settings) -> Arc<Hub>;
  pub fn token(&self) -> String;
  pub fn regenerate(&self) -> String;                 // new token, disconnects the phone, releases input
  pub fn settings(&self) -> Settings;
  pub fn update_settings(&self, s: Settings);         // engine + push to phone; no file I/O
  pub fn status(&self) -> Status;                     // { connected: bool, rtt_median_ms: Option<f32>, rtt_p95_ms: Option<f32> }
  pub fn subscribe(&self) -> tokio::sync::watch::Receiver<Status>;
  pub fn shutdown(&self);                             // release everything
}
pub async fn bind() -> std::io::Result<tokio::net::TcpListener>; // 0.0.0.0:47800, falling back to a free port
pub async fn serve(listener: TcpListener, hub: Arc<Hub>) -> std::io::Result<()>;
```

**Behavior:** routes per the protocol section; `/` and assets from rust-embed with correct MIME, `Cache-Control: no-cache` for HTML, `Referrer-Policy: no-referrer`, CSP limited to self (`connect-src 'self' ws:`); non-local peers get 403. Session loop: ping every 500ms, 2s without any frame → end. Undecodable frames are ignored; inbound WebSocket messages limited to 1KB. RTT over the last 60 pongs. Same client id takes over; a different id gets 409 while one is active. The check-and-claim is atomic. A drop guard ends the session on every exit path, including panic. Mutex poisoning must not stop release. `dev_server` prints URL and one line per injected call (`move 3 4`, `button left down`, `key ControlLeft down`…) to stdout; flags `--show-buttons --show-bar`.

- [ ] **Step 1:** Failing integration tests on 127.0.0.1 with a recording backend: `rejects_bad_token` (401 before upgrade), `config_pushed_on_connect_and_change`, `move_reaches_backend`, `disconnect_releases_button`, `silent_client_times_out_and_releases`, `second_phone_gets_409`, `same_client_takes_over`, `takeover_ignores_old_session`, `regenerate_disconnects_and_invalidates`, `accepted_socket_has_nodelay` (test the socket-setup function directly), `serves_index_html`, `garbage_frame_keeps_session`.
- [ ] **Step 2:** Implement; `cargo test`, both clippy commands. Run `dev_server` and curl `/`. Commit.

---

### Task 4: Tauri shell and settings window

**Files:**
- Create: `src-tauri/{tauri.conf.json,capabilities/default.json,icons/*,.cargo/config.toml}` (`+crt-static` for `x86_64-pc-windows-msvc`), `src-tauri/src/{main,app}.rs`
- Create: `src-desktop/{package.json,tsconfig.json,vite.config.ts,index.html}`, `src-desktop/src/{main,api,settings,shortcuts}.ts`, `style.css`
- Modify: root `package.json` (`@tauri-apps/cli` 2.x, scripts `build:web`, `build:app` = `tauri build --no-bundle`), `Cargo.toml`, `lib.rs`, `build.rs`
- Test: `src-desktop/src/shortcuts.test.ts`

**Interfaces — Consumes:** `Hub`, `Settings`, `network`. **Produces** Tauri commands: `get_state() -> AppState { url, qrSvg, ip, candidates, settings, status, os }`, `update_settings(settings)`, `reset_shortcuts()`, `regenerate()`, `select_ip(ip: string | null)`; event `state` with a fresh `AppState`.

**Behavior:**
- Start: single instance (a second launch opens the window), settings from the app config dir, hub, server on the async runtime, tray, window. If the server cannot bind or no LAN address exists, the window says so in Japanese instead of showing a broken QR.
- Closing the window destroys the WebView and keeps running in the tray; tray left click or 「設定を開く」 recreates it. Tray menu: 設定を開く / 切断してQRを更新 / 終了. Exit calls `hub.shutdown()`. Tray tooltip shows connected state; a notification is shown when a phone connects.
- Settings apply at once; disk save is debounced 300ms on a background task and flushed on exit.
- Recompute IP candidates when the window opens and every 5s while it exists.
- Window (vanilla TS, dark, Japanese): connection section with large QR, URL, status, RTT median/p95, NIC select, 「切断してQRを更新」, a line saying the window can be closed to the tray; sensitivity sliders (カーソル速度, 加速度, スクロール速度); toggles for natural scroll, tap click, drag lock, buttons, bar, haptics; bar position; orientation; shortcut list with add, edit, delete, up/down and 初期値に戻す. Keys are recorded from `KeyboardEvent.code`, plus a select for combinations the browser cannot capture (Win+D, Alt+Tab, media keys). An incoming `state` event must not overwrite a field being edited.
- Tauri CSP restrictive; capabilities minimal.

- [ ] **Step 1:** Failing tests for `shortcuts.ts`: `fromKeyboardEvent` (Ctrl+Shift+T → `{modifiers:["ctrl","shift"],key:"KeyT"}`; modifier alone → null; unsupported code → null), `format` (`Ctrl + Shift + T`), `move(list, i, dir)`, `nextId`.
- [ ] **Step 2:** Implement; all checks in Global Constraints pass.
- [ ] **Step 3:** Run the app under `xvfb-run`, confirm the process stays up, the server answers, and look at a screenshot of the UI (built page in Playwright with a mocked Tauri API is acceptable). Commit.

---

### Task 5: E2E, CI, README

**Files:** Create `e2e/run.mjs`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`; Modify `README.md`, root `package.json` (`e2e`, `check` scripts).

- [ ] **Step 1:** `e2e/run.mjs`: start `dev_server` on a free port, drive the page with preinstalled Playwright Chromium (touch via CDP `Input.dispatchTouchEvent`, page opened via the machine's LAN IP so the context is insecure like a real phone), assert on dev_server stdout: move, tap, tap-drag with one Down, two-finger tap, scroll, button zone, shortcut, closing the page mid-drag releases, reload reconnects. Finishes within 60s. Kills only its own child.
- [ ] **Step 2:** `ci.yml` on push and pull_request, `windows-latest`: pnpm install --frozen-lockfile, tests, tsc, builds, dist size check (<= 100KB), cargo test, clippy, `pnpm build:app`, exe size check (<= 15MB), upload `PocketPad.exe`. Independent parts run as parallel jobs. Minimal `permissions`. `release.yml`: on tag `v*`, build and attach `PocketPad.exe` to a GitHub release.
- [ ] **Step 3:** README in Japanese: what it is, 3-step usage, firewall/SmartScreen notes, limits (elevated windows cannot be controlled because of UIPI; Windows pointer precision setting affects feel; same Wi-Fi; no sleep prevention), development commands, device checklist for latency and feel. Commit.
