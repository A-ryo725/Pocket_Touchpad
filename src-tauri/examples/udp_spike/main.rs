//! THROWAWAY: compares how old the newest input is on the PC when a tablet sends
//! it over the WebSocket and over an unreliable WebRTC channel. Not product code.
//!
//! cargo run --example udp_spike [-- IP]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Instant;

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
use str0m::change::SdpAnswer;
use str0m::channel::{ChannelConfig, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::time::sleep_until;

struct Shared {
    token: String,
    host: Ipv4Addr,
}

#[derive(Deserialize)]
struct Who {
    #[serde(default)]
    t: String,
}

/// When a sample was sent by the tablet's clock and got here by ours, in ms.
type Sample = (f64, f64);
type Log = Arc<Mutex<Vec<Sample>>>;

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
    Html(include_str!("tablet.html")).into_response()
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
    upgrade.on_upgrade(move |socket| run(socket, shared.host, peer.ip()))
}

fn note(log: &Log, begin: Instant, data: &[u8]) {
    if let Ok(sent) = data.try_into() {
        let sample = (
            f64::from_le_bytes(sent),
            begin.elapsed().as_secs_f64() * 1e3,
        );
        log.lock().unwrap().push(sample);
    }
}

async fn run(mut socket: WebSocket, host: Ipv4Addr, tablet: IpAddr) {
    println!("タブレットが接続しました");
    let begin = Instant::now();
    let (tcp, udp) = (Log::default(), Log::default());
    let (tell, mut offers) = unbounded_channel();
    let (answer, answers) = unbounded_channel();
    let log = udp.clone();
    let channel = tokio::spawn(async move {
        let ended = receive(host, tablet, answers, begin, log, |sdp| {
            let _ = tell.send(sdp);
        });
        if let Err(error) = ended.await {
            println!("UDPの接続に失敗しました: {error}");
        }
    });
    loop {
        tokio::select! {
            Some(sdp) = offers.recv() => {
                let text = serde_json::json!({ "offer": sdp }).to_string();
                if socket.send(Message::text(text)).await.is_err() { break }
            }
            message = socket.recv() => match message {
                Some(Ok(Message::Binary(data))) => note(&tcp, begin, &data),
                Some(Ok(Message::Text(text))) => {
                    let value: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                    if let Some(sdp) = value["answer"].as_str() {
                        let _ = answer.send(sdp.to_string());
                    } else if value["start"] == true {
                        tcp.lock().unwrap().clear();
                        udp.lock().unwrap().clear();
                    } else if let Some(sent) = value["sent"].as_u64() {
                        let (tcp, udp) = (tcp.lock().unwrap().clone(), udp.lock().unwrap().clone());
                        let result = compare(&tcp, &udp, sent);
                        println!("{result}");
                        let text = serde_json::json!({ "result": result }).to_string();
                        if socket.send(Message::text(text)).await.is_err() { break }
                    }
                }
                Some(Ok(_)) => {}
                _ => break,
            }
        }
    }
    channel.abort();
    println!("タブレットが切断しました");
}

/// Sampled every millisecond: how old the newest position is that has arrived.
fn ages(samples: &[Sample], offset: f64, from: f64, to: f64) -> Vec<f64> {
    let mut samples = samples.to_vec();
    samples.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (mut next, mut newest) = (0, f64::MIN);
    let mut ages = vec![];
    let mut now = from;
    while now < to {
        while next < samples.len() && samples[next].1 <= now {
            newest = newest.max(samples[next].0);
            next += 1;
        }
        if newest > f64::MIN {
            ages.push(now - offset - newest);
        }
        now += 1.0;
    }
    ages.sort_by(f64::total_cmp);
    ages
}

fn compare(tcp: &[Sample], udp: &[Sample], sent: u64) -> String {
    // The two clocks differ by an unknown time; the fastest sample is taken to
    // have needed none, which is the same for both ways.
    let arrived = || tcp.iter().chain(udp).map(|s| s.1);
    let offset = tcp
        .iter()
        .chain(udp)
        .map(|s| s.1 - s.0)
        .fold(f64::MAX, f64::min);
    let from = arrived().fold(f64::MAX, f64::min) + 500.0;
    let to = arrived().fold(f64::MIN, f64::max) - 100.0;
    let mut text = String::new();
    for (name, samples) in [("今の方式", tcp), ("UDP", udp)] {
        let ages = ages(samples, offset, from, to);
        if ages.is_empty() {
            text += &format!("{name}: 届きませんでした\n");
            continue;
        }
        let at = |share: f64| ages[((ages.len() - 1) as f64 * share) as usize];
        let late = |ms: f64| {
            let count = ages.iter().filter(|&&age| age > ms).count();
            count as f64 * 100.0 / ages.len() as f64
        };
        text += &format!(
            "{name}: 中央値 {:.0} / p95 {:.0} / p99 {:.0} / 最大 {:.0} ms\n　50ms超の時間 {:.1}%、100ms超 {:.1}%、届いた割合 {:.1}%\n",
            at(0.5), at(0.95), at(0.99), at(1.0),
            late(50.0), late(100.0),
            samples.len() as f64 * 100.0 / sent.max(1) as f64,
        );
    }
    text
}

async fn receive(
    host: Ipv4Addr,
    tablet: IpAddr,
    mut answers: UnboundedReceiver<String>,
    begin: Instant,
    log: Log,
    offer_to: impl Fn(String),
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let socket = UdpSocket::bind((host, 0)).await?;
    let here = socket.local_addr()?;
    let mut rtc = Rtc::builder().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(here, "udp")?);
    let mut change = rtc.sdp_api();
    change.add_channel_with_config(ChannelConfig {
        label: "input".into(),
        ordered: false,
        reliability: Reliability::MaxRetransmits { retransmits: 0 },
        ..Default::default()
    });
    let (offer, pending) = change.apply().ok_or("offer")?;
    offer_to(offer.to_sdp_string());
    let mut pending = Some(pending);
    let mut buffer = [0; 2000];
    loop {
        let until = loop {
            match rtc.poll_output()? {
                Output::Timeout(at) => break at,
                Output::Transmit(t) => {
                    let _ = socket.send_to(&t.contents, t.destination).await;
                }
                Output::Event(Event::ChannelData(data)) => note(&log, begin, &data.data),
                Output::Event(_) => {}
            }
        };
        tokio::select! {
            received = socket.recv_from(&mut buffer) => {
                let Ok((size, source)) = received else { continue };
                let Ok(contents) = buffer[..size].try_into() else { continue };
                let receive = Receive { proto: Protocol::Udp, source, destination: here, contents };
                rtc.handle_input(Input::Receive(Instant::now(), receive))?;
            }
            Some(answer) = answers.recv() => {
                // Browsers hide their address behind a name.
                let ip = tablet.to_string();
                let word = |w: &str| if w.ends_with(".local") { ip.clone() } else { w.to_string() };
                let answer: Vec<_> = answer.split(' ').map(word).collect();
                if let Some(pending) = pending.take() {
                    rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer.join(" "))?)?;
                }
            }
            () = sleep_until(until.into()) => rtc.handle_input(Input::Timeout(Instant::now()))?,
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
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
    println!("タブレットのカメラで読み取ってください: {url}");
    println!("このPCのアドレス: {ips:?}（つながらないときは udp_spike.exe アドレス で起動）");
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
