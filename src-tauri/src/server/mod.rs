//! The HTTP and WebSocket server the phone talks to.

mod assets;
mod hub;
mod mirror;
mod session;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Query, Request, State, WebSocketUpgrade};
use axum::http::{header, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::{ListenerExt, TapIo};
use axum::Router;
use serde::Deserialize;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::spawn_blocking;

use crate::config::{image_mime, ImageId, ImageStore};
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
pub async fn serve(
    listener: TcpListener,
    hub: Arc<Hub>,
    images: Arc<ImageStore>,
) -> io::Result<()> {
    let app = router(hub.clone(), images).into_make_service_with_connect_info::<SocketAddr>();
    tokio::select! {
        result = axum::serve(tuned(listener), app) => result,
        never = hub.retry_releases() => match never {},
    }
}

fn router(hub: Arc<Hub>, images: Arc<ImageStore>) -> Router {
    Router::new()
        .route("/auth", get(auth))
        .route("/ws", get(ws))
        // Everything under it, so that none of it falls through to the page.
        .route("/images/{*name}", get(image).with_state(images))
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

/// An image of the user's. One is never changed, so a phone asks once.
async fn image(State(images): State<Arc<ImageStore>>, uri: Uri) -> Response {
    // As it came: a number needs no decoding, and nothing else is one.
    let id = uri.path().strip_prefix("/images/").and_then(ImageId::parse);
    let Some(id) = id else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // These threads carry the input, and a disk can be slow.
    let Ok(Ok(bytes)) = spawn_blocking(move || images.read(&id)).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(mime) = image_mime(&bytes) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let headers = [
        (header::CONTENT_TYPE, mime),
        (
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, bytes).into_response()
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
            .on_upgrade(move |socket| session::run(socket, claim, peer.ip().to_canonical())),
        Err(refusal) => refusal.status().into_response(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use axum::body::Body;
    use axum::extract::connect_info::MockConnectInfo;
    use axum::serve::Listener;
    use tower::ServiceExt;

    use super::*;
    use crate::config::Settings;
    use crate::input::{platform_backend, InputEngine};
    use crate::testing::TempDir;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nimage";

    async fn get_from(peer: &str, images: Arc<ImageStore>, path: &str) -> Response {
        let engine = InputEngine::new(platform_backend(), &Settings::default());
        router(Hub::new(engine, Settings::default()), images)
            .layer(MockConnectInfo(SocketAddr::new(peer.parse().unwrap(), 5)))
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn an_image_is_served_to_be_fetched_once() {
        let dir = TempDir::new();
        let images = Arc::new(ImageStore::new(&dir.0));
        let webp: &[u8] = b"RIFF\x04\0\0\0WEBPimage";
        for (bytes, kind) in [(PNG, "image/png"), (webp, "image/webp")] {
            let path = format!("/images/{}", images.add(bytes).unwrap());
            let response = get_from("192.168.1.9", images.clone(), &path).await;
            assert_eq!(response.status(), StatusCode::OK);
            let header = |name| response.headers()[name].to_str().unwrap().to_string();
            assert_eq!(header("content-type"), kind);
            assert_eq!(
                header("cache-control"),
                "private, max-age=31536000, immutable"
            );
            assert_eq!(header("x-content-type-options"), "nosniff");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX);
            assert_eq!(&body.await.unwrap()[..], bytes);

            let outside = get_from("203.0.113.9", images.clone(), &path).await;
            assert_eq!(outside.status(), StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn nothing_but_a_known_image_is_to_be_had_under_images() {
        let dir = TempDir::new();
        let folder = dir.0.join("images");
        let images = Arc::new(ImageStore::new(&folder));
        let id = images.add(PNG).unwrap().to_string();
        fs::write(dir.0.join("settings.json"), PNG).unwrap();
        // Named like an image, but no image.
        let other = "a".repeat(32);
        fs::write(folder.join(&other), "{}").unwrap();
        for path in [
            format!("/images/{}", "0".repeat(32)),
            format!("/images/{other}"),
            format!("/images/{}", "A".repeat(32)),
            format!("/images/{id}/"),
            format!("/images/x/{id}"),
            "/images/..%2Fsettings.json".into(),
            "/images/../settings.json".into(),
            "/images/%2e%2e%2fsettings.json".into(),
            "/images/%ff".into(),
            "/images/index.html".into(),
            "/images/".into(),
            "/images".into(),
        ] {
            let response = get_from("192.168.1.9", images.clone(), &path).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert!(!response.headers().contains_key("cache-control"), "{path}");
        }
    }

    async fn status_for(peer: &str, path: &str) -> StatusCode {
        let engine = InputEngine::new(platform_backend(), &Settings::default());
        let hub = Hub::new(engine, Settings::default());
        let path = path.replace("TOKEN", &hub.token());
        router(hub, Arc::default())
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
            router(hub.clone(), Arc::default())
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
