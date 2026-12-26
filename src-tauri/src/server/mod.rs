//! The HTTP and WebSocket server the phone talks to.

mod assets;
mod hub;
mod mirror;
mod session;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Query, Request, State, WebSocketUpgrade};
use axum::http::{StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::{ListenerExt, TapIo};
use axum::Router;
use serde::Deserialize;
use tokio::net::{TcpListener, TcpStream};

use crate::network::{is_local_peer, local_nets};
use crate::protocol::screen;
use hub::Refusal;
pub use hub::{Hub, Status, Timing};

const PORT: u16 = 47800;
/// The longest is the tablet's side of the video. Input is a few bytes.
const MAX_MESSAGE_BYTES: usize = screen::MAX_BYTES;
/// tungstenite zero-fills this before every read, so its 128 KiB default would
/// cost more than handling a frame.
const READ_BUFFER_BYTES: usize = 4096;

/// Port 47800 on every interface, or any free port if that one is taken.
pub async fn bind() -> io::Result<TcpListener> {
    match TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).await {
        Ok(listener) => Ok(listener),
        Err(_) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await,
    }
}

/// Applied to every accepted connection.
pub fn setup_socket(stream: &mut TcpStream) {
    // Failing only means the connection is already broken.
    let _ = stream.set_nodelay(true);
}

/// The listener `serve` accepts phones through.
fn tuned(listener: TcpListener) -> TapIo<TcpListener, fn(&mut TcpStream)> {
    listener.tap_io(setup_socket)
}

/// Serves phones until dropped, and retries failed releases meanwhile.
pub async fn serve(listener: TcpListener, hub: Arc<Hub>) -> io::Result<()> {
    let app = router(hub.clone()).into_make_service_with_connect_info::<SocketAddr>();
    tokio::select! {
        result = axum::serve(tuned(listener), app) => result,
        never = hub.retry_releases() => match never {},
    }
}

fn router(hub: Arc<Hub>) -> Router {
    Router::new()
        .route("/auth", get(auth))
        .route("/ws", get(ws))
        .fallback(get(page))
        .layer(middleware::from_fn(local_only))
        .with_state(hub)
}

/// The embedded files. A request for the page itself is noted, as the window
/// gives other advice once a phone has got this far.
async fn page(State(hub): State<Arc<Hub>>, uri: Uri) -> Response {
    if matches!(uri.path(), "/" | "/index.html") {
        hub.page_requested();
    }
    assets::serve(uri).await
}

async fn local_only(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let ip = peer.ip();
    // Interfaces are only listed for a peer outside the private ranges.
    if is_local_peer(ip, &[]) || is_local_peer(ip, &local_nets()) {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

#[derive(Deserialize)]
struct Credentials {
    /// Token.
    #[serde(default)]
    t: String,
    /// Client id.
    #[serde(default)]
    c: String,
}

impl Refusal {
    fn status(self) -> StatusCode {
        match self {
            Self::BadToken => StatusCode::UNAUTHORIZED,
            Self::Busy => StatusCode::CONFLICT,
            Self::ShuttingDown => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

async fn auth(state: State<Arc<Hub>>, who: Query<Credentials>) -> Response {
    let last = session::LAST.lock().map(|l| l.clone()).unwrap_or_default();
    let last: String = last
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(200)
        .collect();
    (auth_status(state, who).await, [("x-last", last)]).into_response()
}

async fn auth_status(State(hub): State<Arc<Hub>>, Query(who): Query<Credentials>) -> StatusCode {
    // Without an id a reconnecting phone could not be told from another one.
    if who.c.is_empty() {
        return StatusCode::BAD_REQUEST;
    }
    match hub.check(&who.t, &who.c) {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(refusal) => refusal.status(),
    }
}

async fn ws(
    upgrade: WebSocketUpgrade,
    State(hub): State<Arc<Hub>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(who): Query<Credentials>,
) -> Response {
    if who.c.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match hub.claim(&who.t, &who.c) {
        // A failed upgrade drops the callback, and the claim with it.
        Ok(claim) => upgrade
            .read_buffer_size(READ_BUFFER_BYTES)
            .max_message_size(MAX_MESSAGE_BYTES)
            .max_frame_size(MAX_MESSAGE_BYTES)
            .on_failed_upgrade(|error| session::last(format!("upgrade {error}")))
            .on_upgrade(move |socket| session::run(socket, claim, peer.ip().to_canonical())),
        Err(refusal) => {
            session::last(format!("refused {}", refusal.status()));
            refusal.status().into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::connect_info::MockConnectInfo;
    use axum::serve::Listener;
    use tower::ServiceExt;

    use super::*;
    use crate::config::Settings;
    use crate::input::{platform_backend, InputEngine};

    async fn status_for(peer: &str, path: &str) -> StatusCode {
        let engine = InputEngine::new(platform_backend(), &Settings::default());
        let hub = Hub::new(engine, Settings::default());
        let path = path.replace("TOKEN", &hub.token());
        router(hub)
            .layer(MockConnectInfo(SocketAddr::new(peer.parse().unwrap(), 5)))
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn only_local_peers_are_served() {
        for path in ["/", "/ws?t=TOKEN&c=a", "/auth?t=TOKEN&c=a"] {
            // Documentation addresses, on no interface of this PC.
            for peer in ["203.0.113.9", "::ffff:203.0.113.9", "2001:db8::9"] {
                let status = status_for(peer, path).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{peer} {path}");
            }
            for peer in ["192.168.1.9", "::ffff:192.168.1.9"] {
                let status = status_for(peer, path).await;
                assert_ne!(status, StatusCode::FORBIDDEN, "{peer} {path}");
            }
        }
    }

    #[tokio::test]
    async fn a_page_request_that_is_turned_away_did_not_reach_it() {
        for (peer, reached) in [("203.0.113.9", false), ("192.168.1.9", true)] {
            let engine = InputEngine::new(platform_backend(), &Settings::default());
            let hub = Hub::new(engine, Settings::default());
            router(hub.clone())
                .layer(MockConnectInfo(SocketAddr::new(peer.parse().unwrap(), 5)))
                .oneshot(Request::get("/").body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(hub.status().page_reached, reached, "{peer}");
        }
    }

    #[tokio::test]
    async fn accepted_connections_have_nodelay() {
        let mut listener = tuned(TcpListener::bind("127.0.0.1:0").await.unwrap());
        let address = listener.local_addr().unwrap();
        let _phone = TcpStream::connect(address).await.unwrap();
        let (accepted, _) = listener.accept().await;
        assert!(accepted.nodelay().unwrap());
    }
}
