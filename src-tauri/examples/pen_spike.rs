//! THROWAWAY: tries out pen injection on a real PC and tablet. Not product code.
//!
//! cargo run --example pen_spike
//!
//! Prints a QR code to open on the tablet. Enter switches the repeating of a
//! resting pen on and off, to see whether Windows needs it.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{ConnectInfo, Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use axum::Router;
use pocketpad_lib::network::{
    candidates, generate_token, is_local_peer, local_nets, token_matches,
};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::time::{interval, MissedTickBehavior};

const REFRESH: Duration = Duration::from_millis(40);
/// A tablet that has gone quiet lets go of the pen.
const QUIET: Duration = Duration::from_secs(2);

const PAGE: &str = r#"<!doctype html><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,user-scalable=no,viewport-fit=cover">
<style>
*{margin:0;touch-action:none;user-select:none;-webkit-user-select:none;-webkit-touch-callout:none}
html,body{height:100%;overflow:hidden;background:#000;color:#888;font:14px system-ui}
#sheet{position:fixed;border:1px solid #444;box-sizing:border-box}
#info{position:fixed;inset:0;display:grid;place-items:center;text-align:center;white-space:pre;pointer-events:none}
</style><div id="sheet"></div><div id="info">接続中…</div><script>
const aspect = ASPECT, sheet = document.getElementById('sheet'), info = document.getElementById('info');
function fit() {
  const w = innerWidth - 24, h = innerHeight - 40, width = Math.min(w, h * aspect), height = width / aspect;
  Object.assign(sheet.style, { width: width + 'px', height: height + 'px',
    left: (innerWidth - width) / 2 + 'px', top: (innerHeight - height) / 2 + 'px' });
}
fit(); addEventListener('resize', fit);
for (const t of ['touchstart', 'touchmove', 'gesturestart', 'contextmenu'])
  document.addEventListener(t, e => e.cancelable && e.preventDefault(), { passive: false });
const ws = new WebSocket('ws://' + location.host + '/ws' + location.search);
let count = 0, fingers = 0, hover = false, peak = 0, drawing = null;
ws.onclose = () => { clearInterval(timer); info.textContent = '切断しました。再読み込みしてください'; };
const timer = setInterval(() => {
  if (ws.readyState !== 1) return;
  ws.send(new Uint8Array([0]));
  info.textContent = `ペンで枠の中に描いてください\nペン ${count} 回/秒  最大の筆圧 ${peak.toFixed(2)}\n` +
    `浮いたペンの検知 ${hover ? 'あり' : 'まだなし'}  無視した指 ${fingers}`;
  count = 0; peak = 0;
}, 1000);
function send(state, e) {
  const r = sheet.getBoundingClientRect(), v = new DataView(new ArrayBuffer(8));
  const at = (p, from, size) => Math.round(Math.min(1, Math.max(0, (p - from) / size)) * 65535);
  v.setUint8(0, 8); v.setUint8(1, state);
  v.setUint16(2, at(e.clientX, r.left, r.width), true);
  v.setUint16(4, at(e.clientY, r.top, r.height), true);
  v.setUint16(6, state === 2 ? Math.max(1, Math.round(e.pressure * 1024)) : 0, true);
  if (ws.readyState === 1) ws.send(v.buffer);
}
const pen = e => e.pointerType === 'pen';
addEventListener('pointerdown', e => {
  if (!pen(e)) { fingers++; return; }
  if (drawing !== null) return;
  drawing = e.pointerId; sheet.setPointerCapture(e.pointerId); send(2, e);
});
addEventListener('pointermove', e => {
  if (!pen(e)) return;
  if (drawing === null) { hover = true; send(1, e); }
  else if (e.pointerId === drawing) { count++; peak = Math.max(peak, e.pressure); send(2, e); }
});
addEventListener('pointerup', e => { if (e.pointerId === drawing) { drawing = null; send(1, e); } });
const away = e => { if (pen(e) && (drawing === null || drawing === e.pointerId)) { drawing = null; send(0, e); } };
addEventListener('pointercancel', away);
document.documentElement.addEventListener('pointerleave', away);
</script>"#;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Leave,
    Hover,
    Contact,
}

#[derive(Clone, Copy)]
struct Sample {
    phase: Phase,
    x: u16,
    y: u16,
    pressure: u16,
}

fn decode(frame: &[u8]) -> Option<Sample> {
    let &[8, phase, x0, x1, y0, y1, p0, p1] = frame else {
        return None;
    };
    Some(Sample {
        phase: match phase {
            0 => Phase::Leave,
            1 => Phase::Hover,
            2 => Phase::Contact,
            _ => return None,
        },
        x: u16::from_le_bytes([x0, x1]),
        y: u16::from_le_bytes([y0, y1]),
        pressure: u16::from_le_bytes([p0, p1]).min(1024),
    })
}

#[cfg(windows)]
mod inject {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Controls::{
        CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
        POINTER_FEEDBACK_NONE, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::Pointer::{
        InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT,
        POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_INFO, POINTER_PEN_INFO,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, PEN_MASK_PRESSURE, PT_PEN, SM_CXSCREEN, SM_CYSCREEN,
    };

    use super::{Phase, Sample};

    pub fn init() {
        // Without it a scaled display would be reported smaller than it is.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    }

    pub fn screen() -> (i32, i32) {
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    pub struct Pen {
        device: Option<HSYNTHETICPOINTERDEVICE>,
        phase: Phase,
    }

    // SAFETY: the handle is owned by this value alone and is not tied to a thread.
    unsafe impl Send for Pen {}

    impl Pen {
        pub fn new() -> Self {
            Self {
                device: None,
                phase: Phase::Leave,
            }
        }

        pub fn send(&mut self, sample: Sample) {
            let there = POINTER_FLAG_INRANGE;
            let touching = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            let flags: &[POINTER_FLAGS] = match (self.phase, sample.phase) {
                (Phase::Leave, Phase::Leave) => &[],
                (Phase::Contact, Phase::Contact) => &[touching | POINTER_FLAG_UPDATE],
                (_, Phase::Contact) => &[touching | POINTER_FLAG_DOWN],
                (Phase::Contact, Phase::Hover) => &[there | POINTER_FLAG_UP],
                (_, Phase::Hover) => &[there | POINTER_FLAG_UPDATE],
                (Phase::Contact, Phase::Leave) => &[there | POINTER_FLAG_UP, POINTER_FLAG_UPDATE],
                (Phase::Hover, Phase::Leave) => &[POINTER_FLAG_UPDATE],
            };
            for &flags in flags {
                if let Err(error) = self.inject(sample, flags) {
                    println!("注入に失敗: {error} (flags {:#x})", flags.0);
                    self.destroy();
                    return;
                }
            }
            self.phase = sample.phase;
        }

        fn inject(&mut self, sample: Sample, flags: POINTER_FLAGS) -> windows::core::Result<()> {
            let device = match self.device {
                Some(device) => device,
                None => {
                    let made =
                        unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE)? };
                    *self.device.insert(made)
                }
            };
            let (width, height) = screen();
            let pixel =
                |at: u16, size: i32| (f64::from(at) / 65535.0 * f64::from(size - 1)).round() as i32;
            let info = POINTER_TYPE_INFO {
                r#type: PT_PEN,
                Anonymous: POINTER_TYPE_INFO_0 {
                    penInfo: POINTER_PEN_INFO {
                        pointerInfo: POINTER_INFO {
                            pointerType: PT_PEN,
                            pointerFlags: flags,
                            ptPixelLocation: POINT {
                                x: pixel(sample.x, width),
                                y: pixel(sample.y, height),
                            },
                            ..Default::default()
                        },
                        penMask: PEN_MASK_PRESSURE,
                        pressure: sample.pressure.into(),
                        ..Default::default()
                    },
                },
            };
            unsafe { InjectSyntheticPointerInput(device, &[info]) }
        }

        fn destroy(&mut self) {
            if let Some(device) = self.device.take() {
                unsafe { DestroySyntheticPointerDevice(device) };
            }
            self.phase = Phase::Leave;
        }
    }

    impl Drop for Pen {
        fn drop(&mut self) {
            self.destroy();
        }
    }
}

/// Elsewhere the pen is printed, to try the page and the server.
#[cfg(not(windows))]
mod inject {
    use super::{Phase, Sample};

    pub fn init() {}

    pub fn screen() -> (i32, i32) {
        (1920, 1080)
    }

    pub struct Pen;

    impl Pen {
        pub fn new() -> Self {
            Self
        }

        pub fn send(&mut self, s: Sample) {
            let phase = match s.phase {
                Phase::Leave => "leave",
                Phase::Hover => "hover",
                Phase::Contact => "contact",
            };
            println!("{phase} {} {} {}", s.x, s.y, s.pressure);
        }
    }

    impl Drop for Pen {
        fn drop(&mut self) {
            println!("destroyed");
        }
    }
}

struct Shared {
    token: String,
    refresh: AtomicBool,
    busy: AtomicBool,
}

#[derive(Deserialize)]
struct Who {
    #[serde(default)]
    t: String,
}

fn allowed(shared: &Shared, peer: SocketAddr, who: &Who) -> bool {
    is_local_peer(peer.ip(), &local_nets()) && token_matches(&shared.token, &who.t)
}

async fn page(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(who): Query<Who>,
) -> Response {
    if !allowed(&shared, peer, &who) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let (width, height) = inject::screen();
    let aspect = f64::from(width) / f64::from(height);
    Html(PAGE.replace("ASPECT", &aspect.to_string())).into_response()
}

async fn ws(
    upgrade: WebSocketUpgrade,
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(who): Query<Who>,
) -> Response {
    if !allowed(&shared, peer, &who) {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade.on_upgrade(move |socket| run(socket, shared))
}

async fn run(mut socket: WebSocket, shared: Arc<Shared>) {
    if shared.busy.swap(true, Ordering::SeqCst) {
        println!("別の端末が接続中です。先にそのページを閉じてください");
        return;
    }
    println!("タブレットが接続しました");
    // Dropping it destroys the device, which lifts the pen.
    let mut pen = inject::Pen::new();
    let mut last: Option<Sample> = None;
    let mut refresh = interval(REFRESH);
    refresh.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut second = interval(Duration::from_secs(1));
    let mut heard = tokio::time::Instant::now();
    let (mut frames, mut peak) = (0, 0);
    loop {
        tokio::select! {
            received = socket.recv() => {
                let Some(Ok(message)) = received else { break };
                heard = tokio::time::Instant::now();
                let Message::Binary(frame) = message else { continue };
                let Some(sample) = decode(&frame) else { continue };
                frames += 1;
                peak = peak.max(sample.pressure);
                pen.send(sample);
                last = (sample.phase != Phase::Leave).then_some(sample);
            }
            _ = refresh.tick(), if last.is_some() && shared.refresh.load(Ordering::Relaxed) => {
                if let Some(sample) = last {
                    pen.send(sample);
                }
            }
            _ = second.tick() => {
                if heard.elapsed() > QUIET {
                    break;
                }
                if frames > 0 {
                    println!("受信 {frames} 回/秒  最大の筆圧 {peak}/1024");
                }
                (frames, peak) = (0, 0);
            }
        }
    }
    drop(pen);
    shared.busy.store(false, Ordering::SeqCst);
    println!("タブレットが切断しました");
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    inject::init();
    let shared = Arc::new(Shared {
        token: generate_token(),
        refresh: AtomicBool::new(true),
        busy: AtomicBool::new(false),
    });
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    let port = listener.local_addr()?.port();
    let ips: Vec<_> = candidates()?.into_iter().map(|c| c.ip).collect();
    let best = ips.first().ok_or("LANのIPアドレスが見つかりません")?;
    let url = |ip: &Ipv4Addr| format!("http://{ip}:{port}/?t={}", shared.token);
    let code = qrcode::QrCode::new(url(best))?;
    // Swapped, as a terminal writes light on dark.
    use qrcode::render::unicode::Dense1x2;
    let mut picture = code.render::<Dense1x2>();
    picture
        .dark_color(Dense1x2::Light)
        .light_color(Dense1x2::Dark);
    println!("{}", picture.build());
    for ip in &ips {
        println!("URL {}", url(ip));
    }
    println!("止めたペンの送り直し: オン（Enterで切り替え、Ctrl+Cで終了）");

    let control = shared.clone();
    std::thread::spawn(move || {
        for _ in std::io::stdin().lines().map_while(Result::ok) {
            let on = !control.refresh.fetch_xor(true, Ordering::Relaxed);
            println!("止めたペンの送り直し: {}", if on { "オン" } else { "オフ" });
        }
    });
    let app = Router::new()
        .route("/", get(page))
        .route("/ws", get(ws))
        .with_state(shared)
        .into_make_service_with_connect_info::<SocketAddr>();
    let listener = listener.tap_io(|stream| {
        let _ = stream.set_nodelay(true);
    });
    axum::serve(listener, app).await?;
    Ok(())
}
