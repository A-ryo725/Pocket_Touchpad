//! One WebSocket connection, from upgrade to release.

use axum::extract::ws::{Message, WebSocket};
use tokio::time::{interval, sleep, timeout_at, Instant, MissedTickBehavior};

use super::hub::Claim;
use crate::protocol::{self, text};

/// Ends when the phone goes quiet or away, or loses its claim; dropping the
/// claim then releases all input.
pub(super) async fn run(mut socket: WebSocket, mut claim: Claim) {
    let hub = claim.hub.clone();
    let timing = hub.timing;
    let mut ping = interval(timing.ping_interval);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    let idle = sleep(timing.idle_timeout);
    tokio::pin!(idle);
    // Send the config that is already there.
    claim.config.mark_changed();

    loop {
        let outgoing = tokio::select! {
            received = socket.recv() => match received {
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(message)) => {
                    heard = Instant::now();
                    let Message::Binary(frame) = message else { continue };
                    match protocol::decode(&frame) {
                        Ok(event) => {
                            hub.handle(claim.session, event);
                            continue;
                        }
                        // No input event, so perhaps text, which is answered.
                        Err(_) => match answer(&claim, &frame) {
                            Some(result) => Message::binary(result.to_vec()),
                            None => continue,
                        },
                    }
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
            _ = ping.tick() => Message::binary(hub.ping_frame(claim.session)),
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

/// Opens a text frame before the state is locked, has it typed and returns what
/// to tell the phone.
fn answer(claim: &Claim, frame: &[u8]) -> Option<[u8; 4]> {
    let frame = text::open(&claim.key, frame)?;
    let outcome = claim.hub.type_text(claim.session, &frame)?;
    Some(text::result_frame(frame.seq, outcome))
}
