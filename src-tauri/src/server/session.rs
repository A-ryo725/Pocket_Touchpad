//! One WebSocket connection, from upgrade to release.

use std::net::IpAddr;

use axum::extract::ws::{Message, WebSocket};
use tokio::time::{interval, sleep, timeout_at, Instant, MissedTickBehavior};

use super::hub::Claim;
use super::mirror::Show;
use crate::protocol;

/// Ends when the phone goes quiet or away, or loses its claim; dropping the
/// claim then releases all input.
pub(super) async fn run(mut socket: WebSocket, mut claim: Claim, phone: IpAddr) {
    let hub = claim.hub.clone();
    let timing = hub.timing;
    let mut ping = interval(timing.ping_interval);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    let idle = sleep(timing.idle_timeout);
    tokio::pin!(idle);
    // When the OS last heard of the pen and of the fingers. Apart, as one that
    // moves says nothing of the other.
    let mut pen_said = heard;
    let mut touch_said = heard;
    let rest = sleep(timing.pointer_refresh);
    tokio::pin!(rest);
    // Once, soon after a first finger went down, as Windows holds its down back
    // until it hears of the finger again. What the phone says meanwhile does
    // not put it off.
    let first_repeat = sleep(timing.first_touch_repeat);
    tokio::pin!(first_repeat);
    let mut repeat_due = false;
    // Send the config that is already there.
    claim.config.mark_changed();
    // Ends with this function, and the video with it.
    let mut show = Show::new(hub.clone(), claim.session, phone);
    show.set(claim.screen.borrow_and_update().clone());

    loop {
        let outgoing = tokio::select! {
            received = socket.recv() => match received {
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(message)) => {
                    heard = Instant::now();
                    match message {
                        Message::Binary(frame) => {
                            if let Ok(event) = protocol::decode(&frame) {
                                // A frame that was dropped must not keep what
                                // rests from being said again.
                                let said = hub.handle(claim.session, event);
                                if said.pen {
                                    pen_said = heard;
                                }
                                if said.touch {
                                    touch_said = heard;
                                }
                                if said.first_touch {
                                    // From now: the finger was injected after
                                    // `heard`, and must not be followed sooner.
                                    first_repeat
                                        .as_mut()
                                        .reset(Instant::now() + timing.first_touch_repeat);
                                    repeat_due = true;
                                }
                            }
                        }
                        Message::Text(text) => show.hear(&text),
                        _ => {}
                    }
                    continue;
                }
            },
            changed = claim.config.changed() => {
                // Taken over, token regenerated or shutting down.
                if changed.is_err() {
                    break;
                }
                let config = claim.config.borrow_and_update().clone();
                Message::text(config)
            }
            Ok(()) = claim.screen.changed() => {
                show.set(claim.screen.borrow_and_update().clone());
                continue;
            }
            offer = show.next() => Message::text(offer),
            _ = ping.tick() => Message::binary(hub.ping_frame(claim.session)),
            () = &mut rest, if hub.pointer_active(claim.session) => {
                // As with `idle`: what moves does not touch the timer.
                let pen = pen_said.elapsed() >= timing.pointer_refresh;
                let touch = touch_said.elapsed() >= timing.pointer_refresh;
                if pen || touch {
                    hub.refresh_pointers(claim.session, pen, touch);
                    let now = Instant::now();
                    if pen {
                        pen_said = now;
                    }
                    if touch {
                        touch_said = now;
                    }
                }
                rest.as_mut()
                    .reset(pen_said.min(touch_said) + timing.pointer_refresh);
                continue;
            }
            () = &mut first_repeat, if repeat_due => {
                repeat_due = false;
                // Says nothing if the finger has gone.
                hub.refresh_pointers(claim.session, false, true);
                touch_said = Instant::now();
                continue;
            }
            () = &mut idle => {
                // Frames only move `heard`, so the timer is reset just here.
                let deadline = heard + timing.idle_timeout;
                if Instant::now() >= deadline {
                    break;
                }
                idle.as_mut().reset(deadline);
                continue;
            }
        };
        // A phone that has stopped reading must not hold up the release, which
        // is due at the same moment whether or not a send is under way.
        let sent = timeout_at(heard + timing.idle_timeout, socket.send(outgoing)).await;
        if !matches!(sent, Ok(Ok(()))) {
            break;
        }
    }
}
