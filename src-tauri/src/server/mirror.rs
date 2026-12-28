//! Shows the screen for as long as a connection asks for it, starting over when
//! the video breaks off.

use std::future::pending;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{sleep_until, Instant};

use super::hub::{Hub, Showing};
use crate::display::Size;
use crate::protocol::screen::{self, FromTablet};
use crate::screen::{Event, Mirror};

/// The wait after a failure doubles up to this, as it may be here to stay.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

pub(super) struct Show {
    hub: Arc<Hub>,
    session: u64,
    tablet: IpAddr,
    /// Of the last offer.
    id: u32,
    current: Option<(Mirror, UnboundedReceiver<Event>)>,
    /// The screen to show, by its name, while one is.
    screen: Option<String>,
    /// When to start; nothing is to be shown without it or `current`.
    due: Option<Instant>,
    started: Option<Instant>,
    /// After the next failure.
    wait: Duration,
}

impl Show {
    pub(super) fn new(hub: Arc<Hub>, session: u64, tablet: IpAddr) -> Self {
        let wait = hub.timing.screen_restart;
        Self {
            hub,
            session,
            tablet,
            id: 0,
            current: None,
            screen: None,
            due: None,
            started: None,
            wait,
        }
    }

    /// Starts anew, or stops.
    pub(super) fn set(&mut self, showing: Showing) {
        self.current = None;
        self.wait = self.hub.timing.screen_restart;
        self.due = match showing {
            Showing::Off => None,
            Showing::On(screen) => {
                self.screen = screen;
                Some(Instant::now())
            }
        };
    }

    /// A text from the tablet.
    pub(super) fn hear(&mut self, text: &str) {
        match screen::parse(text) {
            Some(FromTablet::Answer { id, sdp }) if id == self.id => {
                if let Some((mirror, _)) = &self.current {
                    mirror.answer(sdp);
                }
            }
            Some(FromTablet::View { width, height }) => {
                self.hub.view(self.session, Size { width, height });
            }
            // Without a current one, it is about to start already.
            Some(FromTablet::Retry) if self.current.is_some() => {
                self.current = None;
                let earliest = self.started.map(|at| at + self.hub.timing.screen_restart);
                self.due = earliest.max(Some(Instant::now()));
            }
            _ => {}
        }
    }

    /// The next offer for the tablet. May be dropped and called again.
    pub(super) async fn next(&mut self) -> String {
        loop {
            if let Some((_, events)) = &mut self.current {
                let event = events.recv().await;
                match event {
                    Some(Event::Offer { sdp }) => return screen::offer(self.id, &sdp),
                    Some(Event::Playing) => {
                        self.wait = self.hub.timing.screen_restart;
                        self.hub.screen_problem(self.session, None);
                    }
                    Some(Event::Failed(reason)) => {
                        self.hub.screen_problem(self.session, Some(reason));
                        self.start_over();
                    }
                    None => self.start_over(),
                }
            } else if let Some(due) = self.due {
                sleep_until(due).await;
                self.due = None;
                self.started = Some(Instant::now());
                self.id = self.id.wrapping_add(1);
                let (source, screen) = (self.hub.screen_source(), self.screen.clone());
                self.current = Some(Mirror::start(self.tablet, source, screen));
            } else {
                pending::<()>().await;
            }
        }
    }

    fn start_over(&mut self) {
        self.current = None;
        self.due = Some(Instant::now() + self.wait);
        self.wait = (self.wait * 2).min(LONGEST_WAIT);
    }
}
