use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use pocketpad_lib::config::{Mode, Settings};
use pocketpad_lib::input::{
    Aim, Contact, InputBackend, InputEngine, InputError, Key, MouseButton, PenPhase, PenSample,
    TouchPhase, MAX_TOUCHES,
};
use pocketpad_lib::server::{self, Hub, Status, Timing};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

/// Upper bound for anything that should happen at once.
const PATIENCE: Duration = Duration::from_secs(5);
/// Long enough to see that nothing happens.
const QUIET: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Move(i32, i32),
    Button(MouseButton, bool),
    Scroll(i32, i32),
    Key(Key, bool),
    Zoom(i32),
    Pen(PenSample),
    PenLeave,
    /// The contacts of one call, then `None`.
    Touch([Option<Contact>; MAX_TOUCHES]),
    TouchCancel,
}

const LEFT_DOWN: Call = Call::Button(MouseButton::Left, true);
const LEFT_UP: Call = Call::Button(MouseButton::Left, false);

#[derive(Default)]
struct Faults {
    failing: Vec<Call>,
    panicking: Option<Call>,
}

struct Recorder {
    calls: mpsc::UnboundedSender<Call>,
    faults: Arc<Mutex<Faults>>,
}

impl Recorder {
    fn record(&self, call: Call) -> Result<(), InputError> {
        let _ = self.calls.send(call);
        let (panics, fails) = {
            let faults = self.faults.lock().unwrap();
            (
                faults.panicking == Some(call),
                faults.failing.contains(&call),
            )
        };
        assert!(!panics, "backend panic requested by the test");
        if fails {
            Err(InputError::Rejected)
        } else {
            Ok(())
        }
    }
}

impl InputBackend for Recorder {
    fn move_rel(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        self.record(Call::Move(dx, dy))
    }
    fn button(&mut self, b: MouseButton, down: bool) -> Result<(), InputError> {
        self.record(Call::Button(b, down))
    }
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        self.record(Call::Scroll(dx, dy))
    }
    fn key(&mut self, k: Key, down: bool) -> Result<(), InputError> {
        self.record(Call::Key(k, down))
    }
    fn zoom(&mut self, delta: i32) -> Result<(), InputError> {
        self.record(Call::Zoom(delta))
    }
    fn aim(&mut self, _: Option<Aim>) {}
    fn pen(&mut self, sample: PenSample) -> Result<(), InputError> {
        self.record(Call::Pen(sample))
    }
    fn pen_leave(&mut self) {
        let _ = self.record(Call::PenLeave);
    }
    fn touch(&mut self, contacts: &[Contact]) -> Result<(), InputError> {
        let mut all = [None; MAX_TOUCHES];
        for (slot, &contact) in all.iter_mut().zip(contacts) {
            *slot = Some(contact);
        }
        self.record(Call::Touch(all))
    }
    fn touch_cancel(&mut self) {
        let _ = self.record(Call::TouchCancel);
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Server {
    hub: Arc<Hub>,
    addr: SocketAddr,
    calls: mpsc::UnboundedReceiver<Call>,
    faults: Arc<Mutex<Faults>>,
}

/// No timeout gets in the way unless a test asks for one.
fn patient() -> Timing {
    Timing {
        idle_timeout: Duration::from_secs(60),
        ..Timing::default()
    }
}

async fn start() -> Server {
    start_with(patient()).await
}

async fn start_with(timing: Timing) -> Server {
    let (tx, calls) = mpsc::unbounded_channel();
    let faults = Arc::new(Mutex::new(Faults::default()));
    let recorder = Recorder {
        calls: tx,
        faults: faults.clone(),
    };
    let settings = Settings {
        acceleration: 0.0,
        ..Settings::default()
    };
    let engine = InputEngine::new(Box::new(recorder), &settings);
    let hub = Hub::with_timing(engine, settings, timing);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server::serve(listener, hub.clone(), Arc::default()));
    Server {
        hub,
        addr,
        calls,
        faults,
    }
}

impl Server {
    async fn try_connect(&self, token: &str, client: &str) -> Result<Socket, u16> {
        let url = format!("ws://{}/ws?t={token}&c={client}", self.addr);
        match timeout(PATIENCE, connect_async(url)).await.unwrap() {
            Ok((socket, _)) => Ok(socket),
            Err(Error::Http(response)) => Err(response.status().as_u16()),
            Err(error) => panic!("{error}"),
        }
    }

    async fn connect(&self, client: &str) -> Socket {
        self.try_connect(&self.hub.token(), client).await.unwrap()
    }

    /// Returns (status, headers in lower case, body).
    async fn get(&self, path: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(self.addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.addr
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        timeout(PATIENCE, stream.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        let response = String::from_utf8_lossy(&response).into_owned();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, head.to_lowercase(), body.to_string())
    }

    async fn auth(&self, token: &str, client: &str) -> u16 {
        self.get(&format!("/auth?t={token}&c={client}")).await.0
    }

    async fn call(&mut self) -> Call {
        timeout(PATIENCE, self.calls.recv()).await.unwrap().unwrap()
    }

    async fn no_call(&mut self) {
        sleep(QUIET).await;
        assert!(self.calls.try_recv().is_err());
    }

    async fn status_when(&self, wanted: impl FnMut(&Status) -> bool) -> Status {
        let mut status = self.hub.subscribe();
        let found = timeout(PATIENCE, status.wait_for(wanted))
            .await
            .unwrap()
            .unwrap();
        found.clone()
    }
}

async fn send<S>(socket: &mut WebSocketStream<S>, frame: &[u8])
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    socket.send(Message::binary(frame.to_vec())).await.unwrap();
}

const DOWN: [u8; 3] = [2, 0, 1];
const UP: [u8; 3] = [2, 0, 0];

fn move_frame(dx: i16, dy: i16) -> [u8; 5] {
    let [a, b] = dx.to_le_bytes();
    let [c, d] = dy.to_le_bytes();
    [1, a, b, c, d]
}

/// 160 wire units are 10 finger px, 15 PC px at the default gain.
const MOVE_10: [u8; 5] = [1, 160, 0, 0, 0];
const MOVED_10: Call = Call::Move(15, 0);

async fn next_message(socket: &mut Socket) -> Option<Message> {
    match timeout(PATIENCE, socket.next()).await.unwrap() {
        Some(Ok(message)) => Some(message),
        _ => None,
    }
}

async fn next_config(socket: &mut Socket) -> serde_json::Value {
    loop {
        if let Message::Text(text) = next_message(socket).await.expect("socket open") {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

/// Reads until the server has closed the connection.
async fn closed(socket: &mut Socket) {
    while let Some(message) = next_message(socket).await {
        if message.is_close() {
            break;
        }
    }
}

#[tokio::test]
async fn rejects_bad_token() {
    let server = start().await;
    let token = server.hub.token();
    for wrong in ["", "nope", &token[1..]] {
        assert_eq!(server.try_connect(wrong, "a").await.err(), Some(401));
        assert_eq!(server.auth(wrong, "a").await, 401);
    }
    assert_eq!(server.get("/ws").await.0 / 100, 4);
    assert_eq!(server.auth(&token, "a").await, 204);
    assert!(!server.hub.status().connected);
}

#[tokio::test]
async fn config_pushed_on_connect_and_change() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    let config = next_config(&mut socket).await;
    assert_eq!(config["type"], "config");
    assert_eq!(config["showButtons"], false);
    assert_eq!(config["shortcuts"][0]["label"], "コピー");

    let mut settings = server.hub.settings();
    settings.show_buttons = true;
    settings.natural_scroll = false;
    settings.pointer_speed = 100.0;
    settings.shortcuts[0].label = "x".repeat(50);
    server.hub.update_settings(settings);

    let config = next_config(&mut socket).await;
    assert_eq!(config["showButtons"], true);
    assert_eq!(config["shortcuts"][0]["label"], "x".repeat(20));
    assert_eq!(server.hub.settings().pointer_speed, 5.0);

    // The engine follows the new settings too: 1 px down is no longer natural.
    send(&mut socket, &[3, 0, 0, 16, 0]).await;
    assert_eq!(server.call().await, Call::Scroll(0, -2));
}

#[tokio::test]
async fn pinch_and_gestures_reach_the_backend_and_the_config() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    let config = next_config(&mut socket).await;
    assert_eq!(config["pinchZoom"], true);
    assert_eq!(config["gestures"], serde_json::json!([1, 2, 3, 4, 5]));

    // Unknown ids and values are dropped, and the session carries on.
    send(&mut socket, &[4, 6, 0, 0]).await;
    send(&mut socket, &[4, 5, 1, 0]).await;
    // ln 2 x 1000, one over, is five notches.
    send(&mut socket, &[4, 0, 0xb6, 0x02]).await;
    for _ in 0..5 {
        assert_eq!(server.call().await, Call::Zoom(120));
    }
    send(&mut socket, &[4, 5, 0, 0]).await;
    for down in [true, false] {
        assert_eq!(server.call().await, Call::Button(MouseButton::Middle, down));
    }
    send(&mut socket, &[4, 2, 0, 0]).await;
    for call in [
        Call::Key(Key::MetaLeft, true),
        Call::Key(Key::KeyD, true),
        Call::Key(Key::KeyD, false),
        Call::Key(Key::MetaLeft, false),
    ] {
        // The default gestures of macOS are other keys.
        if !cfg!(target_os = "macos") {
            assert_eq!(server.call().await, call);
        }
    }
}

#[tokio::test]
async fn unchanged_config_is_not_pushed_again() {
    let server = start().await;
    let mut socket = server.connect("a").await;
    next_config(&mut socket).await;
    let mut settings = server.hub.settings();
    settings.pointer_speed = 2.0;
    server.hub.update_settings(settings);
    let pushed = timeout(QUIET, next_config(&mut socket)).await;
    assert!(pushed.is_err());
}

#[tokio::test]
async fn move_reaches_backend() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &move_frame(160, -320)).await;
    assert_eq!(server.call().await, Call::Move(15, -30));
}

#[tokio::test]
async fn disconnect_releases_button() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    assert!(server.hub.status().connected);
    drop(socket);
    assert_eq!(server.call().await, LEFT_UP);
    server.status_when(|s| !s.connected).await;
    server.connect("b").await;
}

#[tokio::test]
async fn closing_the_socket_releases_button() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    socket.close(None).await.unwrap();
    assert_eq!(server.call().await, LEFT_UP);
}

#[tokio::test]
async fn silent_client_times_out_and_releases() {
    let mut server = start_with(Timing {
        ping_interval: Duration::from_millis(50),
        idle_timeout: Duration::from_millis(300),
        ..Timing::default()
    })
    .await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    let sent = Instant::now();
    assert_eq!(server.call().await, LEFT_DOWN);
    // The client now says nothing, though the connection stays open.
    assert_eq!(server.call().await, LEFT_UP);
    let waited = sent.elapsed();
    assert!(waited >= Duration::from_millis(300), "{waited:?}");
    assert!(waited < Duration::from_secs(2), "{waited:?}");
    server.status_when(|s| !s.connected).await;
    closed(&mut socket).await;
}

#[tokio::test]
async fn a_phone_that_stops_reading_is_released_by_its_deadline() {
    let idle = Duration::from_secs(1);
    let mut server = start_with(Timing {
        idle_timeout: idle,
        ..Timing::default()
    })
    .await;
    // A small window, so that the server's sends soon have nowhere to go.
    let phone = TcpSocket::new_v4().unwrap();
    phone.set_recv_buffer_size(4096).unwrap();
    let stream = phone.connect(server.addr).await.unwrap();
    let url = format!("ws://{}/ws?t={}&c=a", server.addr, server.hub.token());
    let (mut socket, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    let heard = Instant::now();

    // Late in the idle time, so a send timed from its own start would overrun.
    sleep(idle * 7 / 10).await;
    let mut settings = server.hub.settings();
    let release = loop {
        if let Ok(call) = server.calls.try_recv() {
            break call;
        }
        assert!(heard.elapsed() < PATIENCE, "never released");
        // Large configs that differ, until the connection is full.
        let fill = if settings.shortcuts[0].label.starts_with('あ') {
            "い"
        } else {
            "あ"
        };
        for shortcut in &mut settings.shortcuts {
            shortcut.label = fill.repeat(20);
        }
        server.hub.update_settings(settings.clone());
        tokio::task::yield_now().await;
    };
    let waited = heard.elapsed();
    assert_eq!(release, LEFT_UP);
    assert!(waited < idle + Duration::from_millis(350), "{waited:?}");
}

#[tokio::test]
async fn an_empty_client_id_is_a_bad_request() {
    let server = start().await;
    let token = server.hub.token();
    assert_eq!(server.auth(&token, "").await, 400);
    assert_eq!(server.get(&format!("/auth?t={token}")).await.0, 400);
    assert_eq!(server.try_connect(&token, "").await.err(), Some(400));
    assert!(!server.hub.status().connected);
}

#[tokio::test]
async fn frames_keep_the_session_alive() {
    let mut server = start_with(Timing {
        idle_timeout: Duration::from_millis(300),
        ..Timing::default()
    })
    .await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    for _ in 0..10 {
        sleep(Duration::from_millis(100)).await;
        send(&mut socket, &[5, 0, 0, 0, 0]).await;
    }
    assert!(server.calls.try_recv().is_err());
    assert!(server.hub.status().connected);
}

#[tokio::test]
async fn second_phone_gets_409() {
    let mut server = start().await;
    let token = server.hub.token();
    let mut first = server.connect("a").await;
    assert_eq!(server.try_connect(&token, "b").await.err(), Some(409));
    assert_eq!(server.auth(&token, "b").await, 409);
    // The connected phone may ask about itself, and is not disturbed.
    assert_eq!(server.auth(&token, "a").await, 204);
    send(&mut first, &MOVE_10).await;
    assert_eq!(server.call().await, MOVED_10);
}

#[tokio::test]
async fn same_client_takes_over() {
    let mut server = start().await;
    let mut old = server.connect("a").await;
    send(&mut old, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);

    let mut new = server.connect("a").await;
    assert_eq!(server.call().await, LEFT_UP);
    closed(&mut old).await;
    // The old connection ending must not end the new session.
    send(&mut new, &MOVE_10).await;
    assert_eq!(server.call().await, MOVED_10);
    assert!(server.hub.status().connected);
    let token = server.hub.token();
    assert_eq!(server.auth(&token, "b").await, 409);
}

#[tokio::test]
async fn takeover_ignores_old_session() {
    let mut server = start().await;
    let mut old = server.connect("a").await;
    send(&mut old, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    let mut new = server.connect("a").await;
    assert_eq!(server.call().await, LEFT_UP);
    // The socket may already be gone, which is as good.
    let _ = old.send(Message::binary(DOWN.to_vec())).await;
    let _ = old.send(Message::binary(move_frame(16, 16).to_vec())).await;
    server.no_call().await;
    send(&mut new, &MOVE_10).await;
    assert_eq!(server.call().await, MOVED_10);
}

#[tokio::test]
async fn regenerate_disconnects_and_invalidates() {
    let mut server = start().await;
    let old_token = server.hub.token();
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);

    let new_token = server.hub.regenerate();
    // Released before regenerate returned.
    assert_eq!(server.calls.try_recv(), Ok(LEFT_UP));
    assert!(!server.hub.status().connected);
    assert_ne!(new_token, old_token);
    assert_eq!(server.hub.token(), new_token);
    closed(&mut socket).await;
    assert_eq!(server.try_connect(&old_token, "a").await.err(), Some(401));
    assert_eq!(server.auth(&old_token, "a").await, 401);
    assert_eq!(server.auth(&new_token, "b").await, 204);
    server.connect("b").await;
}

#[tokio::test]
async fn shutdown_releases_and_refuses() {
    let mut server = start().await;
    let token = server.hub.token();
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    server.hub.shutdown();
    assert_eq!(server.calls.try_recv(), Ok(LEFT_UP));
    closed(&mut socket).await;
    // The phone retries while the app is exiting; nothing may be pressed again.
    assert_eq!(server.try_connect(&token, "a").await.err(), Some(503));
}

#[tokio::test]
async fn garbage_frame_keeps_session() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    for frame in [&[][..], &[9, 1, 2], &[1, 1], &[2, 7, 7]] {
        send(&mut socket, frame).await;
    }
    socket
        .send(Message::text("{\"type\":\"x\"}"))
        .await
        .unwrap();
    send(&mut socket, &MOVE_10).await;
    assert_eq!(server.call().await, MOVED_10);
}

#[tokio::test]
async fn oversized_message_ends_session() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    let _ = socket.send(Message::binary(vec![0; 64 * 1024 + 1])).await;
    assert_eq!(server.call().await, LEFT_UP);
}

#[tokio::test]
async fn rtt_is_measured_from_echoed_pings() {
    let server = start_with(Timing {
        ping_interval: Duration::from_millis(20),
        ..patient()
    })
    .await;
    let mut socket = server.connect("a").await;
    let mut echoed = 0;
    while echoed < 3 {
        if let Message::Binary(frame) = next_message(&mut socket).await.unwrap() {
            assert_eq!((frame.len(), frame[0]), (5, 5));
            sleep(Duration::from_millis(30)).await;
            send(&mut socket, &frame).await;
            echoed += 1;
        }
    }
    let status = server.status_when(|s| s.rtt_median_ms.is_some()).await;
    let (median, p95) = (status.rtt_median_ms.unwrap(), status.rtt_p95_ms.unwrap());
    assert!((30.0..2000.0).contains(&median), "{median}");
    assert!(p95 >= median, "{p95} {median}");
    drop(socket);
    let status = server.status_when(|s| !s.connected).await;
    assert_eq!(
        status,
        Status {
            phone_seen: true,
            ..Status::default()
        }
    );
}

#[tokio::test]
async fn failed_release_is_retried_without_a_phone() {
    let mut server = start_with(Timing {
        release_retry: Duration::from_millis(20),
        ..patient()
    })
    .await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    server.faults.lock().unwrap().failing.push(LEFT_UP);
    drop(socket);
    for _ in 0..3 {
        assert_eq!(server.call().await, LEFT_UP);
    }
    server.faults.lock().unwrap().failing.clear();
    sleep(QUIET).await;
    while server.calls.try_recv().is_ok() {}
    // Released now, so the retries stop.
    server.no_call().await;
}

#[tokio::test]
async fn failed_release_from_an_event_is_retried() {
    let mut server = start_with(Timing {
        release_retry: Duration::from_millis(20),
        ..patient()
    })
    .await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    server.faults.lock().unwrap().failing.push(LEFT_UP);
    // The phone stays connected but sends nothing more.
    send(&mut socket, &UP).await;
    for _ in 0..3 {
        assert_eq!(server.call().await, LEFT_UP);
    }
}

#[tokio::test]
async fn panic_in_the_session_releases_and_frees_the_slot() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    server.faults.lock().unwrap().panicking = Some(MOVED_10);
    send(&mut socket, &MOVE_10).await;
    assert_eq!(server.call().await, MOVED_10);
    assert_eq!(server.call().await, LEFT_UP);
    server.status_when(|s| !s.connected).await;

    server.faults.lock().unwrap().panicking = None;
    let mut socket = server.connect("b").await;
    send(&mut socket, &MOVE_10).await;
    assert_eq!(server.call().await, MOVED_10);
}

#[tokio::test]
async fn accepted_socket_has_nodelay() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (mut accepted, _) = listener.accept().await.unwrap();
    assert!(!accepted.nodelay().unwrap());
    server::setup_socket(&mut accepted);
    assert!(accepted.nodelay().unwrap());
}

#[tokio::test]
async fn bind_falls_back_to_a_free_port() {
    let first = server::bind().await.unwrap();
    let second = server::bind().await.unwrap();
    let address = second.local_addr().unwrap();
    assert!(address.ip().is_unspecified());
    assert_ne!(address.port(), 47800);
    assert_ne!(address.port(), first.local_addr().unwrap().port());
}

#[tokio::test]
async fn serves_index_html() {
    let server = start().await;
    let (status, head, body) = server.get(&format!("/?t={}", server.hub.token())).await;
    assert_eq!(status, 200);
    assert!(body.contains("<title>PocketPad</title>"));
    for header in [
        "content-type: text/html",
        "cache-control: no-cache",
        "referrer-policy: no-referrer",
        "content-security-policy: default-src 'self'; connect-src 'self' ws:",
    ] {
        assert!(head.contains(header), "{header}\n{head}");
    }

    for (extension, mime) in [("js", "javascript"), ("css", "text/css")] {
        let end = body.find(&format!(".{extension}\"")).unwrap() + extension.len() + 1;
        let start = body[..end].rfind('"').unwrap() + 1;
        let (status, head, asset) = server.get(&body[start..end]).await;
        assert_eq!(status, 200);
        assert!(!asset.is_empty());
        let kind = head
            .lines()
            .find(|l| l.starts_with("content-type:"))
            .unwrap();
        assert!(kind.contains(mime), "{kind}");
        assert!(head.contains("referrer-policy: no-referrer"));
    }

    for missing in ["/nope", "/../Cargo.toml", "/assets/"] {
        assert_eq!(server.get(missing).await.0, 404, "{missing}");
    }
}

/// Messages read and pings echoed for `time`, as a live phone does. False once
/// the server has closed the connection.
async fn stays_open(socket: &mut Socket, time: Duration) -> bool {
    let end = Instant::now() + time;
    while Instant::now() < end {
        match next_message(socket).await {
            Some(Message::Binary(frame)) => send(socket, &frame).await,
            Some(Message::Close(_)) | None => return false,
            Some(_) => {}
        }
    }
    true
}

/// Move, scroll, button down, click, shortcut 1, pinch and a gesture.
const EVERY_INPUT: [&[u8]; 7] = [
    &MOVE_10,
    &[3, 0, 0, 160, 0],
    &DOWN,
    &[2, 1, 2],
    &[6, 1, 0],
    &[4, 0, 0xb6, 0x02],
    &[4, 5, 0, 0],
];

#[tokio::test]
async fn pausing_releases_what_is_held_and_drops_all_input() {
    let mut server = start().await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);

    server.hub.set_paused(true);
    // Released before set_paused returned.
    assert_eq!(server.calls.try_recv(), Ok(LEFT_UP));
    assert!(server.hub.paused());
    let status = server.hub.status();
    assert!(status.paused && status.connected);
    for frame in EVERY_INPUT {
        send(&mut socket, frame).await;
    }
    server.no_call().await;

    server.hub.set_paused(false);
    assert!(!server.hub.status().paused);
    // Nothing was kept from the pause, and the connection is the same one.
    server.no_call().await;
    send(&mut socket, &MOVE_10).await;
    assert_eq!(server.call().await, MOVED_10);
}

#[tokio::test]
async fn toggling_the_pause_switches_it_each_time() {
    let server = start().await;
    assert!(!server.hub.paused(), "every start is unpaused");
    server.hub.toggle_pause();
    assert!(server.hub.paused() && server.hub.status().paused);
    server.hub.toggle_pause();
    assert!(!server.hub.paused() && !server.hub.status().paused);
}

#[tokio::test]
async fn a_paused_phone_is_still_pinged_and_kept() {
    let server = start_with(Timing {
        ping_interval: Duration::from_millis(20),
        idle_timeout: Duration::from_millis(200),
        ..Timing::default()
    })
    .await;
    let mut socket = server.connect("a").await;
    server.hub.set_paused(true);
    // Three times the idle timeout with nothing but pongs.
    assert!(stays_open(&mut socket, Duration::from_millis(600)).await);
    assert!(server.hub.status().connected);
}

#[tokio::test]
async fn the_phone_is_told_of_the_pause() {
    let server = start().await;
    let mut socket = server.connect("a").await;
    assert_eq!(next_config(&mut socket).await["paused"], false);
    server.hub.set_paused(true);
    assert_eq!(next_config(&mut socket).await["paused"], true);

    // A settings change does not end the pause.
    let mut settings = server.hub.settings();
    settings.show_buttons = true;
    server.hub.update_settings(settings);
    let config = next_config(&mut socket).await;
    assert_eq!(
        (&config["paused"], &config["showButtons"]),
        (&true.into(), &true.into())
    );

    // Saying it again changes nothing.
    server.hub.set_paused(true);
    assert!(timeout(QUIET, next_config(&mut socket)).await.is_err());

    server.hub.toggle_pause();
    assert_eq!(next_config(&mut socket).await["paused"], false);
}

#[tokio::test]
async fn one_phone_regenerate_and_shutdown_work_the_same_while_paused() {
    let mut server = start().await;
    server.hub.set_paused(true);
    let mut socket = server.connect("a").await;
    // A phone that connects while paused is told so.
    assert_eq!(next_config(&mut socket).await["paused"], true);
    assert_eq!(
        server.try_connect(&server.hub.token(), "b").await.err(),
        Some(409)
    );

    server.hub.regenerate();
    closed(&mut socket).await;
    assert!(!server.hub.status().connected);
    assert!(server.hub.paused());
    let mut socket = server.connect("b").await;
    assert_eq!(next_config(&mut socket).await["paused"], true);
    send(&mut socket, &DOWN).await;
    server.no_call().await;

    let token = server.hub.token();
    server.hub.shutdown();
    closed(&mut socket).await;
    assert_eq!(server.try_connect(&token, "b").await.err(), Some(503));
    assert!(server.calls.try_recv().is_err());
}

#[tokio::test]
async fn a_release_refused_at_the_pause_is_retried() {
    let mut server = start_with(Timing {
        release_retry: Duration::from_millis(20),
        ..patient()
    })
    .await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &DOWN).await;
    assert_eq!(server.call().await, LEFT_DOWN);
    server.faults.lock().unwrap().failing.push(LEFT_UP);
    server.hub.set_paused(true);
    for _ in 0..3 {
        assert_eq!(server.call().await, LEFT_UP);
    }
}

#[tokio::test]
async fn the_receive_rate_counts_input_and_falls_back_to_zero() {
    let server = start_with(Timing {
        ping_interval: Duration::from_millis(100),
        ..patient()
    })
    .await;
    let mut socket = server.connect("a").await;
    assert_eq!(server.hub.status().receive_rate, 0);

    let mut status = server.hub.subscribe();
    let found = timeout(PATIENCE, async {
        loop {
            send(&mut socket, &MOVE_10).await;
            sleep(Duration::from_millis(10)).await;
            let rate = status.borrow_and_update().receive_rate;
            if rate > 0 {
                return rate;
            }
        }
    })
    .await
    .unwrap();
    // About 100 a second; loose, as the machine may be busy.
    assert!((10..=200).contains(&found), "{found}");
    server.status_when(|s| s.receive_rate == 0).await;
}

#[tokio::test]
async fn pings_do_not_count_as_input() {
    let server = start_with(Timing {
        ping_interval: Duration::from_millis(20),
        ..patient()
    })
    .await;
    let mut socket = server.connect("a").await;
    assert!(stays_open(&mut socket, Duration::from_millis(200)).await);
    assert_eq!(server.hub.status().receive_rate, 0);
}

#[tokio::test]
async fn only_a_request_for_the_page_counts_as_reaching_it() {
    let server = start().await;
    let token = server.hub.token();
    for path in ["/favicon.ico", "/nothing", &format!("/auth?t={token}&c=a")] {
        server.get(path).await;
    }
    assert!(!server.hub.status().page_reached);
    server.get(&format!("/?t={token}")).await;
    assert!(server.hub.status().page_reached);
    assert!(
        !server.hub.status().phone_seen,
        "the page is not a phone yet"
    );

    server.hub.regenerate();
    assert!(server.hub.status().page_reached, "it holds for the run");
}

#[tokio::test]
async fn index_html_by_name_is_the_page_too() {
    let server = start().await;
    server.get("/index.html").await;
    assert!(server.hub.status().page_reached);
}

#[tokio::test]
async fn a_phone_that_connected_is_remembered() {
    let server = start().await;
    assert!(!server.hub.status().phone_seen);
    let socket = server.connect("a").await;
    server.status_when(|s| s.phone_seen).await;
    drop(socket);
    let status = server.status_when(|s| !s.connected).await;
    assert!(status.phone_seen);
}

/// In contact at (258, 515) with a pressure of 512.
const PEN_DOWN: [u8; 8] = [8, 2, 2, 1, 3, 2, 0, 2];
const PEN: Call = Call::Pen(PenSample {
    phase: PenPhase::Contact,
    x: 258,
    y: 515,
    pressure: 512,
});

/// A server in pen mode, told to repeat a resting pen every `refresh`.
async fn start_pen(refresh: Duration) -> Server {
    let server = start_with(Timing {
        pointer_refresh: refresh,
        ..patient()
    })
    .await;
    server.hub.update_settings(Settings {
        mode: Mode::Pen,
        ..server.hub.settings()
    });
    server
}

/// Longer than any test.
const NEVER: Duration = Duration::from_secs(600);

#[tokio::test]
async fn a_resting_pen_is_repeated_until_it_leaves() {
    let mut server = start_pen(Duration::from_millis(10)).await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &PEN_DOWN).await;
    for _ in 0..4 {
        assert_eq!(server.call().await, PEN);
    }
    send(&mut socket, &[8, 0, 0, 0, 0, 0, 0, 0]).await;
    while server.call().await != Call::PenLeave {}
    server.no_call().await;
}

#[tokio::test]
async fn a_lost_connection_lifts_the_pen() {
    let mut server = start_pen(NEVER).await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &PEN_DOWN).await;
    assert_eq!(server.call().await, PEN);
    drop(socket);
    assert_eq!(server.call().await, Call::PenLeave);
}

#[tokio::test]
async fn repeating_a_pen_does_not_keep_a_silent_tablet_connected() {
    let mut server = start_with(Timing {
        pointer_refresh: Duration::from_millis(10),
        idle_timeout: Duration::from_millis(300),
        ..Timing::default()
    })
    .await;
    server.hub.update_settings(Settings {
        mode: Mode::Pen,
        ..server.hub.settings()
    });
    let mut socket = server.connect("a").await;
    send(&mut socket, &PEN_DOWN).await;
    // Not read from, so the pings are not answered either.
    while server.call().await != Call::PenLeave {}
    server.status_when(|s| !s.connected).await;
}

#[tokio::test]
async fn pausing_lifts_the_pen_and_stops_repeating_it() {
    let mut server = start_pen(Duration::from_millis(10)).await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &PEN_DOWN).await;
    assert_eq!(server.call().await, PEN);
    server.hub.set_paused(true);
    while server.call().await != Call::PenLeave {}
    send(&mut socket, &PEN_DOWN).await;
    server.no_call().await;
}

#[tokio::test]
async fn turning_pen_mode_off_lifts_the_pen_and_tells_the_tablet() {
    let mut server = start_pen(NEVER).await;
    let mut socket = server.connect("a").await;
    let config = next_config(&mut socket).await;
    assert_eq!(config["mode"], "pen");
    assert!(config["screenAspect"].as_f64().unwrap() > 0.0);
    send(&mut socket, &PEN_DOWN).await;
    assert_eq!(server.call().await, PEN);
    server.hub.update_settings(Settings {
        mode: Mode::Touchpad,
        ..server.hub.settings()
    });
    assert_eq!(server.call().await, Call::PenLeave);
    assert_eq!(next_config(&mut socket).await["mode"], "touchpad");
}

/// Finger 0 at (258, 515): down and lifted.
const TOUCH_DOWN: [u8; 7] = [10, 0, 1, 2, 1, 3, 2];
const TOUCH_UP: [u8; 7] = [10, 0, 0, 2, 1, 3, 2];

/// One call of `touch` with that finger alone.
fn finger(phase: TouchPhase) -> Call {
    finger_numbered(0, phase)
}

fn finger_numbered(id: u8, phase: TouchPhase) -> Call {
    let mut all = [None; MAX_TOUCHES];
    all[0] = Some(Contact {
        id,
        x: 258,
        y: 515,
        phase,
    });
    Call::Touch(all)
}

/// A server as second monitor.
async fn start_monitor(timing: Timing) -> Server {
    let server = start_with(timing).await;
    server.hub.update_settings(Settings {
        mode: Mode::Monitor,
        ..server.hub.settings()
    });
    server
}

/// Puts a finger down and leaves it there.
async fn touching(server: &mut Server) -> Socket {
    let mut socket = server.connect("a").await;
    send(&mut socket, &TOUCH_DOWN).await;
    assert_eq!(server.call().await, finger(TouchPhase::Down));
    socket
}

fn refreshed_every(refresh: Duration) -> Timing {
    repeated(refresh, refresh)
}

/// A finger is said again `first` after it went down where none was, and then
/// every `refresh`.
fn repeated(first: Duration, refresh: Duration) -> Timing {
    Timing {
        first_touch_repeat: first,
        pointer_refresh: refresh,
        ..patient()
    }
}

const fn millis(milliseconds: u64) -> Duration {
    Duration::from_millis(milliseconds)
}

#[tokio::test]
async fn a_first_finger_is_repeated_soon_and_then_at_the_refresh() {
    let mut server = start_monitor(repeated(millis(10), millis(400))).await;
    let mut socket = server.connect("a").await;
    let sent = Instant::now();
    send(&mut socket, &TOUCH_DOWN).await;
    assert_eq!(server.call().await, finger(TouchPhase::Down));
    assert_eq!(server.call().await, finger(TouchPhase::Move));
    let soon = sent.elapsed();
    assert!(
        soon >= millis(10) && soon < millis(250),
        "repeated after {soon:?}"
    );
    assert_eq!(server.call().await, finger(TouchPhase::Move));
    let next = sent.elapsed() - soon;
    assert!(next >= millis(300), "and again {next:?} later");
}

#[tokio::test]
async fn a_move_does_not_put_the_first_repeat_off() {
    let mut server = start_monitor(repeated(millis(1000), NEVER)).await;
    let mut socket = touching(&mut server).await;
    sleep(millis(700)).await;
    let moved = Instant::now();
    send(&mut socket, &[10, 0, 2, 2, 1, 3, 2]).await;
    assert_eq!(server.call().await, finger(TouchPhase::Move));
    assert_eq!(server.call().await, finger(TouchPhase::Move));
    // Due 300ms after the move at the latest; put off by it, 1000ms after.
    let waited = moved.elapsed();
    assert!(waited < millis(650), "repeated {waited:?} after the move");
    server.no_call().await;
}

#[tokio::test]
async fn a_finger_lifted_before_the_first_repeat_is_not_repeated() {
    let mut server = start_monitor(repeated(millis(50), NEVER)).await;
    let mut socket = touching(&mut server).await;
    send(&mut socket, &TOUCH_UP).await;
    assert_eq!(server.call().await, finger(TouchPhase::Up));
    server.no_call().await;
}

#[tokio::test]
async fn a_finger_joining_another_is_not_repeated_early() {
    let mut server = start_monitor(repeated(millis(50), NEVER)).await;
    let mut socket = touching(&mut server).await;
    assert_eq!(server.call().await, finger(TouchPhase::Move));
    send(&mut socket, &[10, 1, 1, 2, 1, 3, 2]).await;
    server.call().await;
    server.no_call().await;
}

#[tokio::test]
async fn a_resting_finger_is_repeated_until_it_lifts() {
    let mut server = start_monitor(refreshed_every(Duration::from_millis(10))).await;
    let mut socket = touching(&mut server).await;
    for _ in 0..4 {
        assert_eq!(server.call().await, finger(TouchPhase::Move));
    }
    send(&mut socket, &TOUCH_UP).await;
    while server.call().await != finger(TouchPhase::Up) {}
    server.no_call().await;
}

#[tokio::test]
async fn a_lost_connection_cancels_touches() {
    let mut server = start_monitor(refreshed_every(NEVER)).await;
    let socket = touching(&mut server).await;
    drop(socket);
    assert_eq!(server.call().await, Call::TouchCancel);
    server.no_call().await;
}

#[tokio::test]
async fn a_tablet_gone_silent_has_its_touches_cancelled() {
    let mut server = start_monitor(Timing {
        pointer_refresh: Duration::from_millis(10),
        idle_timeout: Duration::from_millis(300),
        ..Timing::default()
    })
    .await;
    // Not read from, so the pings are not answered either.
    let _socket = touching(&mut server).await;
    while server.call().await != Call::TouchCancel {}
    server.status_when(|s| !s.connected).await;
}

#[tokio::test]
async fn pausing_cancels_touches_and_stops_repeating_them() {
    let mut server = start_monitor(refreshed_every(Duration::from_millis(10))).await;
    let mut socket = touching(&mut server).await;
    server.hub.set_paused(true);
    while server.call().await != Call::TouchCancel {}
    send(&mut socket, &TOUCH_DOWN).await;
    server.no_call().await;
}

#[tokio::test]
async fn leaving_the_monitor_new_codes_and_quitting_cancel_touches() {
    type End = fn(&Hub);
    let ends: [End; 3] = [
        |hub| {
            hub.update_settings(Settings {
                mode: Mode::Touchpad,
                ..hub.settings()
            })
        },
        |hub| {
            hub.regenerate();
        },
        Hub::shutdown,
    ];
    for end in ends {
        let mut server = start_monitor(refreshed_every(NEVER)).await;
        let _socket = touching(&mut server).await;
        end(&server.hub);
        assert_eq!(server.call().await, Call::TouchCancel);
        server.no_call().await;
    }
}

/// Sends `frame` every 10 ms until `wanted` has been called twice.
async fn called_while_sending(
    server: &mut Server,
    socket: &mut Socket,
    frame: &[u8],
    wanted: Call,
) {
    let mut found = 0;
    let waiting = async {
        while found < 2 {
            send(socket, frame).await;
            sleep(Duration::from_millis(10)).await;
            while let Ok(call) = server.calls.try_recv() {
                found += u32::from(call == wanted);
            }
        }
    };
    timeout(PATIENCE, waiting).await.expect("repeated");
}

#[tokio::test]
async fn a_moving_pen_does_not_keep_a_resting_finger_from_being_repeated() {
    let mut server = start_monitor(refreshed_every(Duration::from_millis(100))).await;
    let mut socket = touching(&mut server).await;
    called_while_sending(
        &mut server,
        &mut socket,
        &PEN_DOWN,
        finger(TouchPhase::Move),
    )
    .await;
}

#[tokio::test]
async fn a_moving_finger_does_not_keep_a_resting_pen_from_being_repeated() {
    let mut server = start_monitor(refreshed_every(Duration::from_millis(100))).await;
    let mut socket = touching(&mut server).await;
    send(&mut socket, &PEN_DOWN).await;
    assert_eq!(server.call().await, PEN);
    let moved = [10, 0, 2, 2, 1, 3, 2];
    called_while_sending(&mut server, &mut socket, &moved, PEN).await;
}

#[tokio::test]
async fn a_moving_finger_that_is_ignored_does_not_keep_a_resting_one_from_being_repeated() {
    let mut server = start_monitor(refreshed_every(Duration::from_millis(100))).await;
    let mut socket = server.connect("a").await;
    send(&mut socket, &[10, 1, 1, 2, 1, 3, 2]).await;
    assert_eq!(server.call().await, finger_numbered(1, TouchPhase::Down));
    // Finger 0 is not down on the PC, as after a refused frame.
    let moved = [10, 0, 2, 2, 1, 3, 2];
    let resting = finger_numbered(1, TouchPhase::Move);
    called_while_sending(&mut server, &mut socket, &moved, resting).await;
}
