//! Which fingers an injected touch device holds down, and what letting go of
//! them takes. No OS calls, so that it is tested everywhere.

use super::{Contact, InputError, TouchPhase, MAX_TOUCHES};

/// A device that fingers are injected with. Dropping it destroys it.
pub(super) trait Injector {
    /// One frame holding all of `contacts`; after an error none of it is taken.
    fn inject(&self, contacts: &[Contact]) -> Result<(), InputError>;
}

/// The device, made with the first finger as few people have a use for it, and
/// what it was last told.
pub(super) struct Fingers<D> {
    device: Option<D>,
    /// Where each finger that is touching was last said to be.
    told: [Option<(u16, u16)>; MAX_TOUCHES],
}

impl<D> Default for Fingers<D> {
    fn default() -> Self {
        Self {
            device: None,
            told: [None; MAX_TOUCHES],
        }
    }
}

impl<D: Injector> Fingers<D> {
    /// Every finger that is touching. After an error none is.
    pub fn send(
        &mut self,
        contacts: &[Contact],
        make: impl FnOnce() -> Result<D, InputError>,
    ) -> Result<(), InputError> {
        let device = match &self.device {
            Some(device) => Ok(device),
            None => make().map(|device| &*self.device.insert(device)),
        };
        let sent = device.and_then(|device| device.inject(contacts));
        match sent {
            Ok(()) => self.take_in(contacts),
            Err(_) => {
                // None of the refused frame was taken, so what was told before
                // it may still be down.
                self.cancel();
                self.discard();
            }
        }
        sent
    }

    /// Takes every finger away, as if it had never meant to touch.
    pub fn cancel(&mut self) {
        let mut contacts = [Contact {
            id: 0,
            x: 0,
            y: 0,
            phase: TouchPhase::Cancel,
        }; MAX_TOUCHES];
        let mut count = 0;
        for (id, at) in (0..).zip(self.told) {
            if let Some((x, y)) = at {
                contacts[count] = Contact {
                    id,
                    x,
                    y,
                    ..contacts[count]
                };
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let contacts = &contacts[..count];
        match self.device.as_ref().map(|device| device.inject(contacts)) {
            Some(Ok(())) => self.take_in(contacts),
            _ => self.discard(),
        }
    }

    fn take_in(&mut self, contacts: &[Contact]) {
        for contact in contacts {
            if let Some(told) = self.told.get_mut(usize::from(contact.id)) {
                let gone = matches!(contact.phase, TouchPhase::Up | TouchPhase::Cancel);
                *told = (!gone).then_some((contact.x, contact.y));
            }
        }
    }

    /// Without its device no finger is there.
    fn discard(&mut self) {
        self.device = None;
        self.told = [None; MAX_TOUCHES];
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
        /// This many of the next frames are refused.
        refusals: Cell<usize>,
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
            match self.0.refusals.get().checked_sub(1) {
                Some(left) => {
                    self.0.refusals.set(left);
                    Err(InputError::Rejected)
                }
                None => Ok(()),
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
    fn one_device_is_made_with_the_first_finger() {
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
    fn cancelling_takes_only_what_is_left_where_it_was_last() {
        for end in [Up, Cancel] {
            let (world, mut fingers) = two_down();
            send(
                &world,
                &mut fingers,
                &[contact(0, end, 30), contact(1, Moving, 40)],
            )
            .unwrap();
            world.take();
            fingers.cancel();
            assert_eq!(world.take(), [frame(&[contact(1, Cancel, 40)])], "{end:?}");
            fingers.cancel();
            assert_eq!(world.take(), [], "nothing is left");
        }
    }

    #[test]
    fn a_refused_frame_cancels_what_was_down_before_it_and_destroys_the_device() {
        let (world, mut fingers) = two_down();
        world.refusals.set(1);
        let refused = [
            contact(0, Moving, 30),
            contact(1, Up, 40),
            contact(2, Down, 50),
        ];
        assert_eq!(
            send(&world, &mut fingers, &refused),
            Err(InputError::Rejected)
        );
        assert_eq!(
            world.take(),
            [
                frame(&refused),
                frame(&[contact(0, Cancel, 10), contact(1, Cancel, 20)]),
                Event::Destroyed,
            ]
        );
        fingers.cancel();
        assert_eq!(world.take(), [], "nothing is left");
    }

    #[test]
    fn the_device_is_destroyed_even_if_the_cancel_is_refused_too() {
        let (world, mut fingers) = two_down();
        world.refusals.set(2);
        assert!(send(&world, &mut fingers, &[contact(0, Moving, 30)]).is_err());
        assert_eq!(
            world.take(),
            [
                frame(&[contact(0, Moving, 30)]),
                frame(&[contact(0, Cancel, 10), contact(1, Cancel, 20)]),
                Event::Destroyed,
            ]
        );
    }

    #[test]
    fn a_refused_cancel_destroys_the_device() {
        let (world, mut fingers) = two_down();
        world.refusals.set(1);
        fingers.cancel();
        assert_eq!(
            world.take(),
            [
                frame(&[contact(0, Cancel, 10), contact(1, Cancel, 20)]),
                Event::Destroyed,
            ]
        );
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
    fn a_first_finger_that_is_refused_leaves_nothing_to_cancel() {
        let world = Rc::new(World::default());
        let mut fingers = Fingers::default();
        world.refusals.set(1);
        assert!(send(&world, &mut fingers, &[contact(0, Down, 10)]).is_err());
        assert_eq!(
            world.take(),
            [
                Event::Made,
                frame(&[contact(0, Down, 10)]),
                Event::Destroyed
            ]
        );
        assert!(fingers
            .send(&[contact(0, Down, 10)], || Err(InputError::Rejected))
            .is_err());
        assert_eq!(world.take(), [], "a device that cannot be made");
    }
}
