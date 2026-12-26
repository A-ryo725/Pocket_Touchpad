//! Sends the pictures over WebRTC, encrypted, straight to the tablet.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use axum::extract::ws::Message;
use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::rtp::Extension;
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::source;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// One encoded picture, in Annex B form.
pub struct Picture {
    pub data: Vec<u8>,
    /// When the screen changed.
    pub at: Instant,
}

/// What the stream asks of whoever makes the pictures.
#[derive(Default)]
pub struct Wanted {
    pub key: AtomicBool,
    pub stop: AtomicBool,
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}
struct StopOnDrop(Arc<Wanted>);

pub async fn run(
    host: IpAddr,
    tablet: IpAddr,
    mut answers: UnboundedReceiver<String>,
    tell: UnboundedSender<Message>,
    urgent: Arc<AtomicBool>,
) {
    if let Err(error) = stream(host, tablet, &mut answers, &tell, &urgent).await {
        println!("映像が終わりました: {error}");
    }
}

async fn stream(
    host: IpAddr,
    tablet: IpAddr,
    answers: &mut UnboundedReceiver<String>,
    tell: &UnboundedSender<Message>,
    urgent: &AtomicBool,
) -> Result<(), Error> {
    let socket = UdpSocket::bind((host, 0)).await?;
    let here = socket.local_addr()?;
    let mut rtc = RtcConfig::new()
        .clear_codecs()
        .enable_h264(true)
        .set_extension(5, Extension::PlayoutDelay)
        .build(Instant::now());
    rtc.add_local_candidate(Candidate::host(here, "udp")?);
    let mut change = rtc.sdp_api();
    let mid = change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
    let (offer, pending) = change.apply().ok_or("申し出を作れません")?;
    let mut pending: Option<SdpPendingOffer> = Some(pending);
    for line in offer
        .to_sdp_string()
        .lines()
        .filter(|l| l.contains("extmap"))
    {
        println!("申し出 {line}");
    }
    let text = serde_json::json!({ "offer": offer.to_sdp_string() }).to_string();
    tell.send(Message::Text(text.into()))?;

    let wanted = Arc::new(Wanted::default());
    let _stop = StopOnDrop(wanted.clone());
    let mut pictures = None;
    let begin = Instant::now();
    let mut buffer = vec![0; 2000];
    loop {
        let deadline = loop {
            match rtc.poll_output()? {
                Output::Timeout(at) => break at,
                Output::Transmit(t) => {
                    // A lost packet is asked for again.
                    let _ = socket.send_to(&t.contents, t.destination).await;
                }
                Output::Event(Event::IceConnectionStateChange(state)) => {
                    println!("映像の経路 {state:?}");
                    if state == IceConnectionState::Disconnected {
                        return Err("経路が切れました".into());
                    }
                }
                Output::Event(Event::Connected) => {
                    println!("映像がつながりました");
                    pictures = Some(source::start(wanted.clone(), tell.clone()));
                }
                Output::Event(Event::KeyframeRequest(_)) => {
                    wanted.key.store(true, Ordering::Relaxed);
                }
                Output::Event(_) => {}
            }
        };
        tokio::select! {
            received = socket.recv_from(&mut buffer) => {
                // Windows reports here that an earlier packet did not arrive.
                let Ok((size, source)) = received else { continue };
                let Ok(contents) = buffer[..size].try_into() else { continue };
                rtc.handle_input(Input::Receive(
                    Instant::now(),
                    Receive { proto: Protocol::Udp, source, destination: here, contents },
                ))?;
            }
            answer = answers.recv() => {
                let Some(answer) = answer else { return Ok(()) };
                let Some(pending) = pending.take() else { continue };
                let answer = with_ip(&answer, tablet);
                for line in answer.lines().filter(|l| l.contains("candidate") || l.contains("extmap")) {
                    println!("返事 {line}");
                }
                rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer)?)?;
            }
            picture = next(&mut pictures) => {
                let Some(picture) = picture else { return Err("画面の取り込みが止まりました".into()) };
                write(&mut rtc, mid, picture, begin, urgent.load(Ordering::Relaxed))?;
            }
            () = tokio::time::sleep_until(deadline.into()) => {
                rtc.handle_input(Input::Timeout(Instant::now()))?;
            }
        }
    }
}

async fn next(pictures: &mut Option<UnboundedReceiver<Picture>>) -> Option<Picture> {
    match pictures {
        Some(pictures) => pictures.recv().await,
        None => std::future::pending().await,
    }
}

fn write(
    rtc: &mut Rtc,
    mid: Mid,
    picture: Picture,
    begin: Instant,
    urgent: bool,
) -> Result<(), Error> {
    let writer = rtc.writer(mid).ok_or("映像を送れません")?;
    let plain = |level: u32| level >> 8 == 0x42e0;
    let h264: Vec<_> = writer
        .payload_params()
        .filter(|p| p.spec().codec == Codec::H264 && p.spec().format.packetization_mode == Some(1))
        .collect();
    let pt = h264
        .iter()
        .find(|p| p.spec().format.profile_level_id.is_some_and(plain))
        .or(h264.first())
        .ok_or("H.264を受け取れない端末です")?
        .pt();
    let time =
        MediaTime::from_90khz((picture.at.duration_since(begin).as_micros() * 9 / 100) as u64);
    // The tablet keeps to the last it was told, so the usual range is said as well.
    let most = if urgent {
        MediaTime::ZERO
    } else {
        MediaTime::from_seconds(10)
    };
    let writer = writer.playout_delay(MediaTime::ZERO, most);
    writer.write(pt, picture.at, time, picture.data)?;
    Ok(())
}

/// Browsers hide their address behind a name that Windows may not resolve.
fn with_ip(sdp: &str, ip: IpAddr) -> String {
    sdp.split(' ')
        .map(|word| {
            if word.ends_with(".local") {
                ip.to_string()
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
