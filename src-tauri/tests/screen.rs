//! The video of the screen, as part of a tablet's connection.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use pocketpad_lib::config::{Mode, MonitorKind, Settings};
use pocketpad_lib::display::{Area, Layout, Look, Monitors, Shown, Size};
use pocketpad_lib::input::{
    Aim, Contact, InputBackend, InputEngine, InputError, Key, MouseButton, PenSample,
};
use pocketpad_lib::screen::{Picture, Pictures, Source, Wanted};
use pocketpad_lib::server::{self, Hub, Timing};
use serde_json::{json, Value};
use str0m::change::SdpOffer;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Input, Output, Rtc, RtcConfig};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{sleep, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

const PATIENCE: Duration = Duration::from_secs(5);
const RESTART: Duration = Duration::from_millis(200);
const PEN: [u8; 8] = [8, 1, 1, 0, 2, 0, 0, 0];

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Tells of pens only.
struct Pens(mpsc::UnboundedSender<PenSample>);

impl InputBackend for Pens {
    fn move_rel(&mut self, _: i32, _: i32) -> Result<(), InputError> {
        Ok(())
    }
    fn button(&mut self, _: MouseButton, _: bool) -> Result<(), InputError> {
        Ok(())
    }
    fn scroll(&mut self, _: i32, _: i32) -> Result<(), InputError> {
        Ok(())
    }
    fn key(&mut self, _: Key, _: bool) -> Result<(), InputError> {
        Ok(())
    }
    fn zoom(&mut self, _: i32) -> Result<(), InputError> {
        Ok(())
    }
    fn aim(&mut self, _: Option<Aim>) {}
    fn pen(&mut self, sample: PenSample) -> Result<(), InputError> {
        let _ = self.0.send(sample);
        Ok(())
    }
    fn pen_leave(&mut self) {}
    fn touch(&mut self, _: &[Contact]) -> Result<(), InputError> {
        Ok(())
    }
    fn touch_cancel(&mut self) {}
}

/// A stand-in for the screen that can be told to fail.
#[derive(Default)]
struct Camera {
    running: AtomicI32,
    started: AtomicU32,
    failing: Mutex<Option<String>>,
    /// The screen asked for, each time it started.
    screens: Mutex<Vec<Option<String>>>,
}

impl Camera {
    fn source(self: &Arc<Self>) -> Source {
        let camera = self.clone();
        Arc::new(move |wanted: &Wanted, pictures: &Pictures| {
            camera.started.fetch_add(1, Ordering::SeqCst);
            let screen = wanted.screen().map(str::to_string);
            camera.screens.lock().unwrap().push(screen);
            camera.running.fetch_add(1, Ordering::SeqCst);
            let result = camera.film(wanted, pictures);
            camera.running.fetch_sub(1, Ordering::SeqCst);
            result
        })
    }

    fn film(&self, wanted: &Wanted, pictures: &Pictures) -> Result<(), String> {
        while !wanted.stopped() {
            if let Some(reason) = self.failing.lock().unwrap().clone() {
                return Err(reason);
            }
            let picture = Picture {
                data: vec![0, 0, 0, 1, 0x65, 9, 8, 7],
                at: Instant::now(),
            };
            if !pictures.send(picture) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn running(&self) -> i32 {
        self.running.load(Ordering::SeqCst)
    }

    async fn until_running(&self, count: i32) {
        let waiting = async {
            while self.running() != count {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(PATIENCE, waiting).await.expect("running");
    }
}

struct Server {
    hub: Arc<Hub>,
    addr: SocketAddr,
    camera: Arc<Camera>,
    pens: mpsc::UnboundedReceiver<PenSample>,
}

async fn start() -> Server {
    let settings = Settings {
        mode: Mode::Pen,
        mirror_screen: true,
        ..Settings::default()
    };
    let timing = Timing {
        idle_timeout: Duration::from_secs(60),
        screen_restart: RESTART,
        ..Timing::default()
    };
    let (tell, pens) = mpsc::unbounded_channel();
    let engine = InputEngine::new(Box::new(Pens(tell)), &settings);
    let hub = Hub::with_timing(engine, settings, timing);
    let camera = Arc::new(Camera::default());
    hub.set_screen_source(camera.source());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server::serve(listener, hub.clone(), Arc::default()));
    Server {
        hub,
        addr,
        camera,
        pens,
    }
}

impl Server {
    async fn connect(&self) -> Socket {
        let url = format!("ws://{}/ws?t={}&c=a", self.addr, self.hub.token());
        connect_async(url).await.unwrap().0
    }

    fn change(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.hub.settings();
        change(&mut settings);
        self.hub.update_settings(settings);
    }

    async fn pen_works(&mut self, socket: &mut Socket) {
        while self.pens.try_recv().is_ok() {}
        socket.send(Message::binary(PEN.to_vec())).await.unwrap();
        timeout(PATIENCE, self.pens.recv()).await.unwrap().unwrap();
    }

    async fn problem(&self, wanted: Option<&str>) {
        let mut status = self.hub.subscribe();
        let same = status.wait_for(|status| status.screen_problem.as_deref() == wanted);
        timeout(PATIENCE, same).await.expect("problem").unwrap();
    }
}

/// The next text that says it is of this kind.
async fn next(socket: &mut Socket, kind: &str) -> Value {
    let found = async {
        loop {
            if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
                let value: Value = serde_json::from_str(&text).unwrap();
                if value["type"] == kind {
                    return value;
                }
            }
        }
    };
    timeout(PATIENCE, found).await.expect(kind)
}

async fn say(socket: &mut Socket, value: Value) {
    socket.send(Message::text(value.to_string())).await.unwrap();
}

/// Answers, and keeps the video going until dropped.
struct Video(JoinHandle<()>);

impl Drop for Video {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn watch(socket: &mut Socket, offer: &Value) -> Video {
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut rtc = RtcConfig::new().build(Instant::now());
    let here = udp.local_addr().unwrap();
    rtc.add_local_candidate(Candidate::host(here, "udp").unwrap());
    let sdp = SdpOffer::from_sdp_string(offer["sdp"].as_str().unwrap()).unwrap();
    let answer = rtc.sdp_api().accept_offer(sdp).unwrap().to_sdp_string();
    say(
        socket,
        json!({"type": "answer", "id": offer["id"], "sdp": answer}),
    )
    .await;
    Video(tokio::spawn(run(rtc, udp)))
}

async fn run(mut rtc: Rtc, udp: UdpSocket) {
    let destination = udp.local_addr().unwrap();
    let mut buffer = [0; 2000];
    loop {
        let until = loop {
            match rtc.poll_output().unwrap() {
                Output::Timeout(at) => break at,
                Output::Transmit(t) => {
                    let _ = udp.send_to(&t.contents, t.destination).await;
                }
                Output::Event(_) => {}
            }
        };
        tokio::select! {
            got = udp.recv_from(&mut buffer) => {
                let Ok((size, source)) = got else { continue };
                let contents = buffer[..size].try_into().unwrap();
                let receive = Receive { proto: Protocol::Udp, source, destination, contents };
                rtc.handle_input(Input::Receive(Instant::now(), receive)).unwrap();
            }
            () = sleep_until(until.into()) => {
                rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
            }
        }
    }
}

#[tokio::test]
async fn it_runs_only_while_everything_asks_for_it() {
    let server = start().await;
    let mut socket = server.connect().await;
    let offer = next(&mut socket, "offer").await;
    let mut video = watch(&mut socket, &offer).await;
    server.camera.until_running(1).await;

    let mut id = offer["id"].as_u64().unwrap();
    type Switch = fn(&Server, bool);
    let switches: [Switch; 3] = [
        |server, on| {
            let mode = if on { Mode::Pen } else { Mode::Touchpad };
            server.change(|settings| settings.mode = mode);
        },
        |server, on| server.change(|settings| settings.mirror_screen = on),
        |server, on| server.hub.set_paused(!on),
    ];
    for switch in switches {
        switch(&server, false);
        while next(&mut socket, "config").await["screen"] == true {}
        server.camera.until_running(0).await;
        switch(&server, true);
        let offer = next(&mut socket, "offer").await;
        assert!(offer["id"].as_u64().unwrap() > id);
        id = offer["id"].as_u64().unwrap();
        video = watch(&mut socket, &offer).await;
        server.camera.until_running(1).await;
    }
    drop(video);
}

#[tokio::test]
async fn nothing_is_offered_while_it_is_off() {
    let server = start().await;
    server.change(|settings| settings.mirror_screen = false);
    let mut socket = server.connect().await;
    assert_eq!(next(&mut socket, "config").await["screen"], false);
    let offered = timeout(Duration::from_millis(300), next(&mut socket, "offer")).await;
    assert!(offered.is_err());
}

#[tokio::test]
async fn a_second_monitor_is_shown_without_the_switch_and_through_a_pause() {
    let server = start().await;
    server.change(|settings| {
        settings.mode = Mode::Monitor;
        settings.mirror_screen = false;
    });
    let mut socket = server.connect().await;
    let offer = next(&mut socket, "offer").await;
    let _video = watch(&mut socket, &offer).await;
    server.camera.until_running(1).await;

    server.hub.set_paused(true);
    let told = loop {
        let config = next(&mut socket, "config").await;
        if config["paused"] == true {
            break config;
        }
    };
    assert_eq!(told["screen"], true);
    // Neither stopped nor begun anew.
    let again = timeout(Duration::from_millis(300), next(&mut socket, "offer")).await;
    assert!(again.is_err());
    assert_eq!(server.camera.running(), 1);
    assert_eq!(server.camera.started.load(Ordering::SeqCst), 1);
}

/// The screens of a pretend PC, with room for one monitor more.
#[derive(Default)]
struct Desk(Option<Shown>);

const EXTRA: &str = r"\\.\DISPLAY2";

impl Monitors for Desk {
    fn attach(&mut self, _: Size, _: Option<(i32, i32)>) -> Result<Shown, String> {
        let shown = Shown {
            name: Some(EXTRA.into()),
            area: Area {
                x: 1920,
                y: 0,
                width: 1440,
                height: 1080,
            },
        };
        self.0 = Some(shown.clone());
        Ok(shown)
    }

    fn detach(&mut self) -> Result<(), String> {
        self.0 = None;
        Ok(())
    }

    fn tidy(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn look(&self) -> Option<Look> {
        let main = Area {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        Some(Look {
            layout: Layout {
                main,
                origin: (0, 0),
                extra: self.0.clone(),
            },
            ours: self.0.is_some(),
        })
    }

    fn watch(&mut self, _: Box<dyn Fn() + Send>) {}
}

#[tokio::test]
async fn a_wider_desktop_films_the_monitor_it_attached() {
    let server = start().await;
    server.hub.set_monitors(Box::new(Desk::default()));
    server.change(|settings| settings.mode = Mode::Monitor);
    let mut socket = server.connect().await;
    let early = timeout(Duration::from_millis(300), next(&mut socket, "offer")).await;
    assert!(early.is_err(), "before the tablet has said its size");

    let view = json!({"type": "view", "width": 1024, "height": 768});
    say(&mut socket, view).await;
    let offer = next(&mut socket, "offer").await;
    let _video = watch(&mut socket, &offer).await;
    server.camera.until_running(1).await;
    assert_eq!(
        *server.camera.screens.lock().unwrap(),
        [Some(EXTRA.to_string())]
    );

    // The same as the main screen instead.
    server.change(|settings| settings.monitor_kind = MonitorKind::Mirror);
    let offer = next(&mut socket, "offer").await;
    let _video = watch(&mut socket, &offer).await;
    server.camera.until_running(1).await;
    let main = async {
        while server.camera.screens.lock().unwrap().last() != Some(&None) {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(PATIENCE, main).await.expect("the main screen");
}

#[tokio::test]
async fn off_and_on_at_once_starts_it_anew() {
    let server = start().await;
    let mut socket = server.connect().await;
    let first = next(&mut socket, "offer").await;
    server.hub.set_paused(true);
    server.hub.set_paused(false);
    let second = next(&mut socket, "offer").await;
    assert_ne!(first["id"], second["id"]);
}

#[tokio::test]
async fn it_ends_with_its_connection() {
    let server = start().await;
    let mut socket = server.connect().await;
    let offer = next(&mut socket, "offer").await;
    let _video = watch(&mut socket, &offer).await;
    server.camera.until_running(1).await;

    // The same tablet again takes over.
    let mut again = server.connect().await;
    let offer = next(&mut again, "offer").await;
    server.camera.until_running(0).await;
    let _video = watch(&mut again, &offer).await;
    server.camera.until_running(1).await;

    drop(again);
    server.camera.until_running(0).await;
}

#[tokio::test]
async fn texts_that_make_no_sense_change_nothing() {
    let mut server = start().await;
    let mut socket = server.connect().await;
    let offer = next(&mut socket, "offer").await;
    let id = offer["id"].as_u64().unwrap();
    say(
        &mut socket,
        json!({"type": "answer", "id": id + 1, "sdp": "v=1"}),
    )
    .await;
    say(&mut socket, json!({"type": "nonsense"})).await;
    socket.send(Message::text("{")).await.unwrap();
    socket.send(Message::binary(vec![8; 2000])).await.unwrap();
    server.pen_works(&mut socket).await;
    let _video = watch(&mut socket, &offer).await;
    server.camera.until_running(1).await;
}

#[tokio::test]
async fn asking_again_and_again_starts_it_no_more_often_than_allowed() {
    let server = start().await;
    // From before the first start, so that an offer that is slow to get here
    // cannot make the time to the next look too short.
    let begin = Instant::now();
    let mut socket = server.connect().await;
    next(&mut socket, "offer").await;
    for again in 1..=3 {
        for _ in 0..3 {
            say(&mut socket, json!({"type": "retry"})).await;
        }
        next(&mut socket, "offer").await;
        assert!(begin.elapsed() >= RESTART * again, "{:?}", begin.elapsed());
    }
}

#[tokio::test]
async fn the_reason_is_told_until_it_plays_or_is_turned_off() {
    let mut server = start().await;
    *server.camera.failing.lock().unwrap() = Some("理由".into());
    let mut socket = server.connect().await;
    let offer = next(&mut socket, "offer").await;
    let _video = watch(&mut socket, &offer).await;
    server.problem(Some("理由")).await;
    server.pen_works(&mut socket).await;

    *server.camera.failing.lock().unwrap() = None;
    let offer = next(&mut socket, "offer").await;
    let _video = watch(&mut socket, &offer).await;
    server.problem(None).await;

    *server.camera.failing.lock().unwrap() = Some("理由".into());
    server.problem(Some("理由")).await;
    server.change(|settings| settings.mirror_screen = false);
    server.problem(None).await;
}
