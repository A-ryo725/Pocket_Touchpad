//! The HTTP and WebSocket server the phone talks to.

mod assets;
mod hub;
mod session;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Query, Request, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use axum::Router;
use serde::Deserialize;
use tokio::net::{TcpListener, TcpStream};

use crate::network::{is_local_peer, local_nets};
use hub::Refusal;
pub use hub::{Hub, Status, Timing};

const PORT: u16 = 47800;
const MAX_MESSAGE_BYTES: usize = 1024;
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

/// Serves phones until dropped, and retries failed releases meanwhile.
pub async fn serve(listener: TcpListener, hub: Arc<Hub>) -> io::Result<()> {
    let app = router(hub.clone()).into_make_service_with_connect_info::<SocketAddr>();
    tokio::select! {
        result = axum::serve(listener.tap_io(setup_socket), app) => result,
        never = hub.retry_releases() => match never {},
    }
}

fn router(hub: Arc<Hub>) -> Router {
    Router::new()
        .route("/auth", get(auth))
        .route("/ws", get(ws))
        .fallback(get(assets::serve))
        .layer(middleware::from_fn(local_only))
        .with_state(hub)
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

async fn auth(State(hub): State<Arc<Hub>>, Query(who): Query<Credentials>) -> StatusCode {
    match hub.check(&who.t, &who.c) {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(refusal) => refusal.status(),
    }
}

async fn ws(
    upgrade: WebSocketUpgrade,
    State(hub): State<Arc<Hub>>,
    Query(who): Query<Credentials>,
) -> Response {
    match hub.claim(&who.t, &who.c) {
        // A failed upgrade drops the callback, and the claim with it.
        Ok(claim) => upgrade
            .read_buffer_size(READ_BUFFER_BYTES)
            .max_message_size(MAX_MESSAGE_BYTES)
            .max_frame_size(MAX_MESSAGE_BYTES)
            .on_upgrade(|socket| session::run(socket, claim)),
        Err(refusal) => refusal.status().into_response(),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::connect_info::MockConnectInfo;
    use tower::ServiceExt;

    use super::*;
    use crate::config::Settings;
    use crate::input::{platform_backend, InputEngine};

    async fn status_for(peer: &str) -> StatusCode {
        let engine = InputEngine::new(platform_backend(), &Settings::default());
        let hub = Hub::new(engine, Settings::default());
        let path = format!("/auth?t={}&c=a", hub.token());
        router(hub)
            .layer(MockConnectInfo(SocketAddr::new(peer.parse().unwrap(), 5)))
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn only_local_peers_are_served() {
        assert_eq!(status_for("192.168.1.9").await, StatusCode::NO_CONTENT);
        // Documentation addresses, on no interface of this PC.
        assert_eq!(status_for("203.0.113.9").await, StatusCode::FORBIDDEN);
        assert_eq!(status_for("2001:db8::9").await, StatusCode::FORBIDDEN);
    }
}
