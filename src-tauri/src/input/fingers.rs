//! How long an injected touch device lives, which is how fingers are taken
//! away. No OS calls, so that it is tested everywhere.
//!
//! Windows ends the contacts of a destroyed device as cancelled. A frame that
//! says "cancelled" reaches the window as an ordinary lift instead, and for one
//! resting finger that is a click (both seen on Windows Server 2025). So
//! letting go of the fingers destroys the device.

use super::{Contact, InputError, TouchPhase};

/// A device that fingers are injected with. Dropping it destroys it.
pub(super) trait Injector {
    /// One frame holding all of `contacts`.
    fn inject(&self, contacts: &[Contact]) -> Result<(), InputError>;
}

/// The device, made with the first finger as few people have a use for it.
pub(super) struct Fingers<D> {
    device: Option<D>,
}

impl<D> Default for Fingers<D> {
    fn default() -> Self {
        Self { device: None }
    }
}

impl<D: Injector> Fingers<D> {
    /// Every finger that is touching. After an error none is.
    pub fn send(
        &mut self,
        contacts: &[Contact],
        make: impl FnOnce() -> Result<D, InputError>,
    ) -> Result<(), InputError> {
        // With no finger staying there is nothing a frame could say that
        // destroying the device does not say better. A finger cancelled while
        // others stay can only be told by its frame.
        if contacts
            .iter()
            .all(|contact| contact.phase == TouchPhase::Cancel)
        {
            self.cancel();
            return Ok(());
        }
        let sent = match &self.device {
            Some(device) => device.inject(contacts),
            None => self.device.insert(make()?).inject(contacts),
        };
        if sent.is_err() {
            self.cancel();
        }
        sent
    }

    /// Takes every finger away, as if it had never meant to touch.
    pub fn cancel(&mut self) {
        self.device = None;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;

    #[derive(Debug, PartialEq)]
    enum Event {
        Made,
        /// A frame, taken or not.
        Frame(Vec<Contact>),
        Destroyed,
    }

    #[derive(Default)]
    struct World {
        log: RefCell<Vec<Event>>,
        /// The next frame is refused.
        refusing: Cell<bool>,
    }

    impl World {
        fn take(&self) -> Vec<Event> {
            self.log.take()
        }
    }

    struct Fake(Rc<World>);

    impl Injector for Fake {
        fn inject(&self, contacts: &[Contact]) -> Result<(), InputError> {
            self.0
                .log
                .borrow_mut()
                .push(Event::Frame(contacts.to_vec()));
            if self.0.refusing.replace(false) {
                Err(InputError::Rejected)
            } else {
                Ok(())
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.0.log.borrow_mut().push(Event::Destroyed);
        }
    }

    fn send(
        world: &Rc<World>,
        fingers: &mut Fingers<Fake>,
        contacts: &[Contact],
    ) -> Result<(), InputError> {
        fingers.send(contacts, || {
            world.log.borrow_mut().push(Event::Made);
            Ok(Fake(world.clone()))
        })
    }

    fn contact(id: u8, phase: TouchPhase, x: u16) -> Contact {
        Contact {
            id,
            x,
            y: x + 1,
            phase,
        }
    }

    fn frame(contacts: &[Contact]) -> Event {
        Event::Frame(contacts.to_vec())
    }

    use TouchPhase::{Cancel, Down, Move as Moving, Up};

    /// Finger 0 down at 10, finger 1 down at 20.
    fn two_down() -> (Rc<World>, Fingers<Fake>) {
        let world = Rc::new(World::default());
        let mut fingers = Fingers::default();
        send(&world, &mut fingers, &[contact(0, Down, 10)]).unwrap();
        send(
            &world,
            &mut fingers,
            &[contact(0, Moving, 10), contact(1, Down, 20)],
        )
        .unwrap();
        world.take();
        (world, fingers)
    }

    #[test]
    fn one_device_serves_one_finger_after_another() {
        let world = Rc::new(World::default());
        let mut fingers = Fingers::default();
        fingers.cancel();
        assert_eq!(world.take(), []);
        send(&world, &mut fingers, &[contact(0, Down, 10)]).unwrap();
        send(&world, &mut fingers, &[contact(0, Up, 10)]).unwrap();
        send(&world, &mut fingers, &[contact(0, Down, 30)]).unwrap();
        assert_eq!(
            world.take(),
            [
                Event::Made,
                frame(&[contact(0, Down, 10)]),
                frame(&[contact(0, Up, 10)]),
                frame(&[contact(0, Down, 30)]),
            ]
        );
    }

    #[test]
    fn cancelling_destroys_the_device_and_sends_nothing() {
        let (world, mut fingers) = two_down();
        fingers.cancel();
        assert_eq!(world.take(), [Event::Destroyed]);
        fingers.cancel();
        assert_eq!(world.take(), [], "nothing is left");
        send(&world, &mut fingers, &[contact(0, Down, 10)]).unwrap();
        assert_eq!(
            world.take(),
            [Event::Made, frame(&[contact(0, Down, 10)])],
            "a new one for the next finger"
        );
    }

    #[test]
    fn a_frame_that_only_cancels_is_not_sent() {
        for cancelled in [
            &[contact(0, Cancel, 10)][..],
            &[contact(0, Cancel, 10), contact(1, Cancel, 20)],
        ] {
            let (world, mut fingers) = two_down();
            send(&world, &mut fingers, cancelled).unwrap();
            assert_eq!(world.take(), [Event::Destroyed]);
        }
    }

    #[test]
    fn a_finger_cancelled_beside_others_is_sent_and_they_stay() {
        let (world, mut fingers) = two_down();
        let one = [contact(0, Cancel, 10), contact(1, Moving, 20)];
        send(&world, &mut fingers, &one).unwrap();
        assert_eq!(world.take(), [frame(&one)]);
    }

    #[test]
    fn a_refused_frame_destroys_the_device_and_nothing_more_is_sent() {
        let (world, mut fingers) = two_down();
        world.refusing.set(true);
        let refused = [contact(0, Moving, 30), contact(1, Up, 40)];
        assert_eq!(
            send(&world, &mut fingers, &refused),
            Err(InputError::Rejected)
        );
        assert_eq!(world.take(), [frame(&refused), Event::Destroyed]);
        fingers.cancel();
        assert_eq!(world.take(), [], "nothing is left");
    }

    #[test]
    fn a_device_that_cannot_be_made_is_asked_for_again() {
        let world = Rc::new(World::default());
        let mut fingers = Fingers::default();
        assert!(fingers
            .send(&[contact(0, Down, 10)], || Err(InputError::Rejected))
            .is_err());
        send(&world, &mut fingers, &[contact(0, Down, 10)]).unwrap();
        assert_eq!(world.take(), [Event::Made, frame(&[contact(0, Down, 10)])]);
    }
}
