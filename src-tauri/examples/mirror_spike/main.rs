//! THROWAWAY: measures how late the PC's screen shows on a tablet as video, and
//! lets a pen draw on it. Not product code.
//!
//! cargo run --example mirror_spike
//!
//! The PC's page only shows the test pattern. The screen is captured, encoded and
//! sent from here.

#[cfg_attr(windows, path = "windows/mod.rs")]
mod source;
mod stream;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{ConnectInfo, Path, Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use axum::Router;
use pocketpad_lib::input::{platform_backend, screen_aspect};
use pocketpad_lib::network::{
    candidates, generate_token, is_local_peer, local_nets, token_matches,
};
use pocketpad_lib::protocol::{decode, ClientEvent, PenPhase};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::time::{interval, Instant, MissedTickBehavior};

const REFRESH: Duration = Duration::from_millis(40);
/// The tablet pings ten times a second.
const QUIET: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Pc,
    Tablet,
}

struct Peer {
    out: UnboundedSender<Message>,
    id: u64,
}

#[derive(Default)]
struct Peers {
    pc: Option<Peer>,
    tablet: Option<Peer>,
    ids: u64,
}

struct Shared {
    token: String,
    /// The address in the QR code.
    host: Ipv4Addr,
    peers: Mutex<Peers>,
}

impl Peers {
    fn slot(&mut self, side: Side) -> &mut Option<Peer> {
        match side {
            Side::Pc => &mut self.pc,
            Side::Tablet => &mut self.tablet,
        }
    }

    fn tell(&self, side: Side, message: Message) {
        let peer = match side {
            Side::Pc => &self.pc,
            Side::Tablet => &self.tablet,
        };
        if let Some(peer) = peer {
            let _ = peer.out.send(message);
        }
    }
}

#[derive(Deserialize)]
struct Who {
    #[serde(default)]
    t: String,
}

/// The PC's page is for the PC alone.
fn allowed(shared: &Shared, peer: SocketAddr, who: &Who, side: Side) -> bool {
    let near = match side {
        Side::Pc => peer.ip().is_loopback(),
        Side::Tablet => is_local_peer(peer.ip(), &local_nets()),
    };
    near && token_matches(&shared.token, &who.t)
}

async fn tablet_page(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(who): Query<Who>,
) -> Response {
    if !allowed(&shared, peer, &who, Side::Tablet) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let page = include_str!("tablet.html").replace("ASPECT", &screen_aspect().to_string());
    Html(page).into_response()
}

async fn pc_page(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(who): Query<Who>,
) -> Response {
    if !allowed(&shared, peer, &who, Side::Pc) {
        return StatusCode::FORBIDDEN.into_response();
    }
    Html(include_str!("pc.html")).into_response()
}

async fn ws(
    upgrade: WebSocketUpgrade,
    State(shared): State<Arc<Shared>>,
    Path(side): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(who): Query<Who>,
) -> Response {
    let side = match side.as_str() {
        "pc" => Side::Pc,
        "tablet" => Side::Tablet,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    if !allowed(&shared, peer, &who, side) {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade.on_upgrade(move |socket| run(socket, shared, side, peer.ip()))
}

async fn run(mut socket: WebSocket, shared: Arc<Shared>, side: Side, ip: IpAddr) {
    let (out, mut inbox) = unbounded_channel();
    let tell = out.clone();
    let id = {
        let mut peers = shared.peers.lock().unwrap();
        peers.ids += 1;
        let id = peers.ids;
        // The one before gives way: its inbox closes, which ends its loop.
        *peers.slot(side) = Some(Peer { out, id });
        id
    };
    let (answers, urgent) = (
        unbounded_channel::<String>(),
        Arc::new(AtomicBool::new(true)),
    );
    let answer_to = answers.0;
    if side == Side::Tablet {
        let (urgent, host) = (urgent.clone(), shared.host.into());
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            runtime
                .unwrap()
                .block_on(stream::run(host, ip, answers.1, tell, urgent));
        });
    }
    let (name, other) = match side {
        Side::Pc => ("PCのページ", Side::Tablet),
        Side::Tablet => ("タブレット", Side::Pc),
    };
    println!("{name}が接続しました");
    let mut backend = platform_backend();
    let mut last = None;
    let mut refresh = interval(REFRESH);
    refresh.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            received = socket.recv() => {
                let Some(Ok(message)) = received else { break };
                heard = Instant::now();
                match message {
                    Message::Text(ref text) if text.starts_with(r#"{"log":"#) => {
                        println!("[{name}] {}", &text[7..text.len() - 1]);
                    }
                    Message::Text(ref text) if text.starts_with(r#"{"answer":"#) => {
                        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
                            let _ = answer_to.send(value["answer"].as_str().unwrap_or("").into());
                        }
                    }
                    Message::Text(ref text) if text.starts_with(r#"{"mode":"#) => {
                        urgent.store(text.contains("now"), Ordering::Relaxed);
                    }
                    Message::Text(_) => shared.peers.lock().unwrap().tell(other, message),
                    // A ping, by its length.
                    Message::Binary(ref frame) if frame.len() == 9 => {
                        if socket.send(message).await.is_err() {
                            break;
                        }
                    }
                    Message::Binary(frame) if side == Side::Tablet => {
                        if let Ok(ClientEvent::Pen(sample)) = decode(&frame) {
                            if sample.phase == PenPhase::Leave {
                                backend.pen_leave();
                                last = None;
                            } else {
                                last = backend.pen(sample).is_ok().then_some(sample);
                            }
                        }
                    }
                    _ => {}
                }
            }
            message = inbox.recv() => {
                let Some(message) = message else { break };
                if socket.send(message).await.is_err() {
                    break;
                }
            }
            _ = refresh.tick(), if side == Side::Tablet => {
                if heard.elapsed() > QUIET {
                    break;
                }
                if let Some(sample) = last {
                    let _ = backend.pen(sample);
                }
            }
        }
    }
    backend.pen_leave();
    let mut peers = shared.peers.lock().unwrap();
    if peers.slot(side).as_ref().is_some_and(|peer| peer.id == id) {
        *peers.slot(side) = None;
    }
    println!("{name}が切断しました");
}

#[cfg(windows)]
fn prepare() {
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    // SAFETY: takes a plain value. Without it a scaled display is reported smaller than it is.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

#[cfg(not(windows))]
fn prepare() {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    prepare();
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some("--self-test") {
        return Ok(source::self_test()?);
    }
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    let port = listener.local_addr()?.port();
    let ips: Vec<_> = candidates()?.into_iter().map(|c| c.ip).collect();
    // Another address may be given, for a PC on several networks.
    let host = match std::env::args().nth(1) {
        Some(ip) => ip.parse()?,
        None => *ips.first().ok_or("LANのIPアドレスが見つかりません")?,
    };
    let shared = Arc::new(Shared {
        token: generate_token(),
        host,
        peers: Mutex::default(),
    });
    let url = format!("http://{host}:{port}/?t={}", shared.token);
    // Swapped, as a terminal writes light on dark.
    use qrcode::render::unicode::Dense1x2;
    let code = qrcode::QrCode::new(&url)?;
    let mut picture = code.render::<Dense1x2>();
    picture
        .dark_color(Dense1x2::Light)
        .light_color(Dense1x2::Dark);
    println!("{}", picture.build());
    println!("タブレット {url}");
    let pc = format!("http://localhost:{port}/pc?t={}", shared.token);
    println!("PC {pc}");
    println!("このPCのアドレス: {ips:?}（つながらないときは mirror_spike.exe アドレス で起動）");
    #[cfg(windows)]
    let _ = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", &pc])
        .spawn();

    let app = Router::new()
        .route("/", get(tablet_page))
        .route("/pc", get(pc_page))
        .route("/ws/{side}", get(ws))
        .with_state(shared)
        .into_make_service_with_connect_info::<SocketAddr>();
    let listener = listener.tap_io(|stream| {
        let _ = stream.set_nodelay(true);
    });
    axum::serve(listener, app).await?;
    Ok(())
}
