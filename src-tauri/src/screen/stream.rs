//! Sends the pictures straight to the tablet over WebRTC, encrypted.

use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use str0m::change::SdpAnswer;
use str0m::format::Codec;
use str0m::media::{Direction, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::time::sleep_until;

use super::{Picture, Pictures, Source, Wanted, MAX_BITS_PER_SECOND};

/// How long the tablet has to answer and get through.
const PATIENCE: Duration = Duration::from_secs(5);
const MIN_BITS_PER_SECOND: u32 = 1_000_000;
/// The share of lost packets from which the network counts as congested.
const CONGESTED: f32 = 0.02;
/// No UDP packet on a local network is longer.
const PACKET_BYTES: usize = 2000;

const NOT_CONNECTED: &str = "タブレットと映像の接続ができませんでした";
const BROKEN_OFF: &str = "タブレットとの映像の接続が切れました";
const NO_PICTURES: &str = "画面の取り込みが止まりました";

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// To be passed to the tablet, whose answer is due.
    Offer { sdp: String },
    /// The first picture is on its way.
    Playing,
    /// It is over, for this reason.
    Failed(String),
}

/// A connection that shows the screen. Dropping it ends it.
pub struct Mirror {
    answers: mpsc::UnboundedSender<String>,
}

impl Mirror {
    /// Shows the screen that `source` knows as `screen`, or the main one.
    pub fn start(
        tablet: IpAddr,
        source: Source,
        screen: Option<String>,
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let wanted = Wanted {
            screen,
            ..Wanted::default()
        };
        Self::with_patience(tablet, source, wanted, PATIENCE)
    }

    fn with_patience(
        tablet: IpAddr,
        source: Source,
        wanted: Wanted,
        patience: Duration,
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (answers, inbox) = mpsc::unbounded_channel();
        let (tell, events) = mpsc::unbounded_channel();
        // Its own thread, as encrypting takes time that input must not wait for.
        thread::spawn(move || {
            let ended = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| NOT_CONNECTED.to_string())
                .and_then(|runtime| {
                    runtime.block_on(stream(tablet, source, wanted, patience, inbox, &tell))
                });
            if let Err(reason) = ended {
                let _ = tell.send(Event::Failed(reason));
            }
        });
        (Self { answers }, events)
    }

    pub fn answer(&self, sdp: String) {
        let _ = self.answers.send(sdp);
    }
}

/// Ends the source however `stream` ends.
struct StopOnDrop(Arc<Wanted>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

/// The pictures being made, and how that ended.
struct Running {
    pictures: mpsc::Receiver<Picture>,
    ended: oneshot::Receiver<Result<(), String>>,
}

impl Running {
    fn start(source: Source, wanted: Arc<Wanted>) -> Self {
        let (sender, pictures) = mpsc::channel(1);
        let (tell, ended) = oneshot::channel();
        thread::spawn(move || {
            let result = source(&wanted, &Pictures(sender));
            let _ = tell.send(result);
        });
        Self { pictures, ended }
    }

    async fn next(&mut self) -> Result<Picture, String> {
        if let Some(picture) = self.pictures.recv().await {
            return Ok(picture);
        }
        match (&mut self.ended).await {
            Ok(Err(reason)) => Err(reason),
            _ => Err(NO_PICTURES.into()),
        }
    }
}

/// Sends until `answers` closes, or something fails.
async fn stream(
    tablet: IpAddr,
    source: Source,
    wanted: Wanted,
    patience: Duration,
    mut answers: mpsc::UnboundedReceiver<String>,
    tell: &mpsc::UnboundedSender<Event>,
) -> Result<(), String> {
    // What goes wrong before the first picture has the same meaning to the user.
    fn failed<E>(_: E) -> String {
        NOT_CONNECTED.into()
    }
    let socket = open_towards(tablet).await.map_err(failed)?;
    let here = socket.local_addr().map_err(failed)?;
    let begin = Instant::now();
    let mut rtc = RtcConfig::new()
        .clear_codecs()
        .enable_h264(true)
        .set_stats_interval(Some(Duration::from_secs(1)))
        .build(begin);
    rtc.add_local_candidate(Candidate::host(here, "udp").map_err(failed)?);
    let mut change = rtc.sdp_api();
    let mid = change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
    let (offer, pending) = change.apply().ok_or(NOT_CONNECTED)?;
    let mut pending = Some(pending);
    let sdp = offer.to_sdp_string();
    let _ = tell.send(Event::Offer { sdp });

    let wanted = Arc::new(wanted);
    let _stop = StopOnDrop(wanted.clone());
    let mut running: Option<Running> = None;
    let mut playing = false;
    let mut buffer = [0; PACKET_BYTES];
    loop {
        let until = loop {
            match rtc.poll_output().map_err(|_| BROKEN_OFF)? {
                Output::Timeout(at) => break at,
                Output::Transmit(t) => {
                    // A packet that is lost is asked for again.
                    let _ = socket.send_to(&t.contents, t.destination).await;
                }
                Output::Event(str0m::Event::Connected) => {
                    running = Some(Running::start(source.clone(), wanted.clone()));
                }
                Output::Event(str0m::Event::IceConnectionStateChange(
                    IceConnectionState::Disconnected,
                )) => return Err(BROKEN_OFF.into()),
                Output::Event(str0m::Event::KeyframeRequest(_)) => {
                    wanted.key.store(true, Ordering::Relaxed);
                }
                Output::Event(str0m::Event::MediaEgressStats(stats)) => {
                    if let Some(loss) = stats.loss {
                        let bits = next_rate(wanted.bits_per_second(), loss);
                        wanted.bits.store(bits, Ordering::Relaxed);
                    }
                }
                Output::Event(_) => {}
            }
        };
        tokio::select! {
            received = socket.recv_from(&mut buffer) => {
                // Windows reports here that an earlier packet did not arrive.
                let Ok((size, source)) = received else { continue };
                let Ok(contents) = buffer[..size].try_into() else { continue };
                let receive = Receive { proto: Protocol::Udp, source, destination: here, contents };
                rtc.handle_input(Input::Receive(Instant::now(), receive)).map_err(|_| BROKEN_OFF)?;
            }
            answer = answers.recv() => {
                let Some(answer) = answer else { return Ok(()) };
                let Some(pending) = pending.take() else { continue };
                let answer = SdpAnswer::from_sdp_string(&with_ip(&answer, tablet)).map_err(failed)?;
                rtc.sdp_api().accept_answer(pending, answer).map_err(failed)?;
            }
            picture = async { running.as_mut().unwrap().next().await }, if running.is_some() => {
                write(&mut rtc, mid, picture?, begin)?;
                if !playing {
                    playing = true;
                    let _ = tell.send(Event::Playing);
                }
            }
            () = sleep_until(until.into()) => {
                rtc.handle_input(Input::Timeout(Instant::now())).map_err(|_| BROKEN_OFF)?;
            }
            () = sleep_until((begin + patience).into()), if running.is_none() => {
                return Err(NOT_CONNECTED.into());
            }
        }
    }
}

/// A socket on the address this PC has on the network of the tablet.
async fn open_towards(tablet: IpAddr) -> io::Result<UdpSocket> {
    let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    // Sends nothing: it only has the OS pick the way there. The port is any.
    probe.connect((tablet, 9)).await?;
    UdpSocket::bind((probe.local_addr()?.ip(), 0)).await
}

fn write(rtc: &mut Rtc, mid: Mid, picture: Picture, begin: Instant) -> Result<(), String> {
    const REFUSED: &str = "タブレットがこの形式の映像に対応していません";
    let writer = rtc.writer(mid).ok_or(REFUSED)?;
    // The profile every tablet can decode, if there is a choice.
    let baseline = |level: u32| level >> 8 == 0x42e0;
    let pt = writer
        .payload_params()
        .filter(|p| p.spec().codec == Codec::H264 && p.spec().format.packetization_mode == Some(1))
        .max_by_key(|p| p.spec().format.profile_level_id.is_some_and(baseline))
        .ok_or(REFUSED)?
        .pt();
    let since = picture.at.saturating_duration_since(begin);
    let time = MediaTime::from_90khz((since.as_micros() * 9 / 100) as u64);
    writer
        .write(pt, picture.at, time, picture.data)
        .map_err(|_| BROKEN_OFF.into())
}

/// Browsers hide their address behind a name that Windows may not resolve; the
/// WebSocket has shown what it is.
fn with_ip(sdp: &str, ip: IpAddr) -> String {
    let ip = ip.to_string();
    let word = |word| match word {
        name if str::ends_with(name, ".local") => ip.as_str(),
        other => other,
    };
    sdp.split(' ').map(word).collect::<Vec<_>>().join(" ")
}

/// What to send from now on, given the share of packets lost in the last second.
fn next_rate(bits: u32, loss: f32) -> u32 {
    let share = if loss > CONGESTED { 70 } else { 105 };
    let next = u64::from(bits) * share / 100;
    (next as u32).clamp(MIN_BITS_PER_SECOND, MAX_BITS_PER_SECOND)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Mutex;

    use str0m::media::KeyframeRequestKind;
    use tokio::time::timeout;

    use super::*;

    const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
    const SOON: Duration = Duration::from_secs(5);
    /// Parameter sets and a key picture, as far as a packetizer looks.
    const KEY: &[u8] = &[
        0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x1f, 1, 0, 0, 0, 1, 0x68, 0xce, 1, 0, 0, 0, 1, 0x65, 9, 8, 7,
    ];

    /// Says what it was asked on `told`, and sends `KEY` every 10ms.
    fn source(told: Sender<&'static str>) -> Source {
        let told = Mutex::new(told);
        Arc::new(move |wanted, pictures| {
            let told = told.lock().unwrap();
            let _ = told.send("start");
            while !wanted.stopped() {
                if wanted.take_key() {
                    let _ = told.send("key");
                }
                let (data, at) = (KEY.to_vec(), Instant::now());
                if !pictures.send(Picture { data, at }) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            let _ = told.send("stop");
            Ok(())
        })
    }

    fn heard(told: &Receiver<&'static str>) -> &'static str {
        told.recv_timeout(SOON).unwrap()
    }

    /// The tablet's side.
    struct Tablet {
        rtc: Rtc,
        socket: UdpSocket,
        mid: Option<Mid>,
    }

    impl Tablet {
        async fn answering(mirror: &Mirror, offer: Event) -> Self {
            let Event::Offer { sdp } = offer else {
                panic!("{offer:?}")
            };
            let socket = UdpSocket::bind((HERE, 0)).await.unwrap();
            let mut rtc = RtcConfig::new().build(Instant::now());
            let here = Candidate::host(socket.local_addr().unwrap(), "udp").unwrap();
            rtc.add_local_candidate(here);
            let offer = str0m::change::SdpOffer::from_sdp_string(&sdp).unwrap();
            let answer = rtc.sdp_api().accept_offer(offer).unwrap();
            // As Safari does, without its address.
            mirror.answer(answer.to_sdp_string().replace("127.0.0.1", "ab-c.local"));
            Self {
                rtc,
                socket,
                mid: None,
            }
        }

        /// Runs until the next picture, and gives its bytes.
        async fn picture(&mut self) -> Vec<u8> {
            let mut buffer = [0; PACKET_BYTES];
            loop {
                let until = loop {
                    match self.rtc.poll_output().unwrap() {
                        Output::Timeout(at) => break at,
                        Output::Transmit(t) => {
                            let sent = self.socket.send_to(&t.contents, t.destination);
                            sent.await.unwrap();
                        }
                        Output::Event(str0m::Event::MediaData(m)) => {
                            self.mid = Some(m.mid);
                            return m.data.to_vec();
                        }
                        Output::Event(_) => {}
                    }
                };
                tokio::select! {
                    got = self.socket.recv_from(&mut buffer) => {
                        let (size, source) = got.unwrap();
                        let receive = Receive {
                            proto: Protocol::Udp,
                            source,
                            destination: self.socket.local_addr().unwrap(),
                            contents: buffer[..size].try_into().unwrap(),
                        };
                        self.rtc.handle_input(Input::Receive(Instant::now(), receive)).unwrap();
                    }
                    () = sleep_until(until.into()) => {
                        self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
                    }
                }
            }
        }
    }

    async fn next(events: &mut mpsc::UnboundedReceiver<Event>) -> Event {
        timeout(SOON, events.recv()).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn a_picture_arrives_and_dropping_it_stops_the_source() {
        let (tell, told) = channel();
        let (mirror, mut events) = Mirror::start(HERE, source(tell), None);
        let offer = next(&mut events).await;
        thread::sleep(Duration::from_millis(50));
        assert!(
            told.try_recv().is_err(),
            "started before the tablet was ready"
        );
        let mut tablet = Tablet::answering(&mirror, offer).await;
        let data = timeout(SOON, tablet.picture()).await.unwrap();
        assert_eq!(data, KEY);
        assert_eq!(next(&mut events).await, Event::Playing);
        assert_eq!(heard(&told), "start");
        assert_eq!(heard(&told), "key");

        drop(mirror);
        assert_eq!(told.recv_timeout(Duration::from_secs(1)), Ok("stop"));
        assert_eq!(timeout(SOON, events.recv()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_key_picture_is_asked_for_again() {
        let (tell, told) = channel();
        let (mirror, mut events) = Mirror::start(HERE, source(tell), None);
        let offer = next(&mut events).await;
        let mut tablet = Tablet::answering(&mirror, offer).await;
        timeout(SOON, tablet.picture()).await.unwrap();
        assert_eq!([heard(&told), heard(&told)], ["start", "key"]);
        for _ in 0..5 {
            timeout(SOON, tablet.picture()).await.unwrap();
        }
        assert!(told.try_recv().is_err(), "asked for without need");

        let mid = tablet.mid.unwrap();
        let mut writer = tablet.rtc.writer(mid).unwrap();
        writer
            .request_keyframe(None, KeyframeRequestKind::Pli)
            .unwrap();
        for _ in 0..20 {
            timeout(SOON, tablet.picture()).await.unwrap();
        }
        assert_eq!(told.try_recv(), Ok("key"));
        assert!(told.try_recv().is_err(), "asked for more than once");
    }

    #[tokio::test]
    async fn without_an_answer_it_fails_and_the_source_never_starts() {
        let (tell, told) = channel();
        let patience = Duration::from_millis(50);
        let (_mirror, mut events) =
            Mirror::with_patience(HERE, source(tell), Wanted::default(), patience);
        assert!(matches!(next(&mut events).await, Event::Offer { .. }));
        let failed = Event::Failed("タブレットと映像の接続ができませんでした".into());
        assert_eq!(next(&mut events).await, failed);
        assert!(told.try_recv().is_err());
    }

    #[tokio::test]
    async fn an_answer_that_makes_no_sense_fails() {
        let (tell, _told) = channel();
        let (mirror, mut events) = Mirror::start(HERE, source(tell), None);
        assert!(matches!(next(&mut events).await, Event::Offer { .. }));
        mirror.answer("v=1".into());
        let failed = Event::Failed("タブレットと映像の接続ができませんでした".into());
        assert_eq!(next(&mut events).await, failed);
    }

    #[tokio::test]
    async fn the_reason_of_the_source_is_passed_on() {
        let (mirror, mut events) = Mirror::start(HERE, Arc::new(|_, _| Err("理由".into())), None);
        let offer = next(&mut events).await;
        let mut tablet = Tablet::answering(&mirror, offer).await;
        let failed = tokio::select! {
            event = next(&mut events) => event,
            _ = tablet.picture() => panic!("a picture"),
        };
        assert_eq!(failed, Event::Failed("理由".into()));
    }

    #[tokio::test]
    async fn the_source_is_told_which_screen_to_film() {
        for screen in [None, Some(r"\\.\DISPLAY3".to_string())] {
            let (tell, told) = channel();
            let tell = Mutex::new(tell);
            let source: Source = Arc::new(move |wanted, _| {
                let _ = tell.lock().unwrap().send(wanted.screen().map(String::from));
                Err("理由".into())
            });
            let (mirror, mut events) = Mirror::start(HERE, source, screen.clone());
            let offer = next(&mut events).await;
            let mut tablet = Tablet::answering(&mirror, offer).await;
            tokio::select! {
                _ = next(&mut events) => {}
                _ = tablet.picture() => panic!("a picture"),
            }
            assert_eq!(told.recv_timeout(SOON), Ok(screen));
        }
    }

    #[test]
    fn nothing_is_ready_until_the_last_picture_is_taken() {
        let (sender, mut receiver) = mpsc::channel(1);
        let pictures = Pictures(sender);
        assert!(pictures.ready());
        let picture = || Picture {
            data: vec![],
            at: Instant::now(),
        };
        assert!(pictures.send(picture()));
        assert!(!pictures.ready());
        receiver.try_recv().unwrap();
        assert!(pictures.ready());
        drop(receiver);
        assert!(!pictures.send(picture()));
    }

    #[test]
    fn only_a_hidden_address_is_replaced() {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 9));
        assert_eq!(
            with_ip("a=candidate:1 1 udp 1 ab-c.local 5 typ host\r\na=candidate:2 1 udp 1 10.0.0.2 5 typ host\r\na=ice-ufrag:x.local\r\n", ip),
            "a=candidate:1 1 udp 1 192.168.1.9 5 typ host\r\na=candidate:2 1 udp 1 10.0.0.2 5 typ host\r\na=ice-ufrag:x.local\r\n"
        );
    }

    #[test]
    fn loss_slows_it_down_and_its_absence_speeds_it_up() {
        assert_eq!(next_rate(10_000_000, 0.021), 7_000_000);
        assert_eq!(next_rate(1_200_000, 0.5), 1_000_000);
        assert_eq!(next_rate(4_000_000, 0.02), 4_200_000);
        assert_eq!(next_rate(9_900_000, 0.0), 10_000_000);
    }
}
