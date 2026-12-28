//! All controllers of a game: an engine for each, one keyboard and one mouse
//! for all of them together.

use super::{Engine, Frame, Haptic, Key, Menu, Pad, Rest};
use crate::controller::layout::Layout;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

pub struct Seat {
    /// Tells one controller from another that takes its place.
    pub device: u32,
    pub engine: Engine,
    pub frame: Frame,
    stepped: Duration,
}

#[derive(Default)]
pub struct Seats {
    layout: Option<Arc<Layout>>,
    seats: [Option<Seat>; 4],
    out: Outbox,
}

/// Keys and mouse on their way to the game. `held` is what is down now, the rest came since the last time.
#[derive(Debug, Default, PartialEq)]
pub struct Outbox {
    pub held: BTreeSet<Key>,
    pub mouse: [f32; 2],
    pub wheel: i32,
    pub cursor: Option<[f32; 2]>,
    pub screenshot: bool,
    /// (seat, pulse)
    pub haptics: Vec<(usize, Haptic)>,
    pub menus: Vec<Menu>,
}

impl Seats {
    /// A new layout. Everything the old one held is let go of.
    pub fn set_layout(&mut self, layout: Option<Arc<Layout>>) {
        *self = Self { layout: layout.filter(|l| !l.sets.is_empty()), ..Self::default() };
    }

    pub fn layout(&self) -> Option<&Arc<Layout>> {
        self.layout.as_ref()
    }

    /// Forget what the layout holds: the game ends or another window has the keyboard.
    pub fn release(&mut self) {
        for seat in self.seats.iter_mut().flatten() {
            seat.frame = seat.engine.release();
        }
        self.out = Outbox::default();
    }

    /// The controller of a seat is gone.
    pub fn leave(&mut self, slot: usize) {
        if let Some(seat) = self.seats.get_mut(slot) {
            *seat = None;
        }
    }

    /// Step the controller of a seat. `None` without a layout: the game gets it as it is.
    pub fn drive(&mut self, slot: usize, device: u32, rest: Rest, now: Duration, pad: &Pad) -> Option<&mut Seat> {
        let layout = self.layout.as_ref()?;
        let place = self.seats.get_mut(slot)?;
        if place.as_ref().is_some_and(|seat| seat.device != device) {
            *place = None;
        }
        let new = place.is_none();
        let seat = place.get_or_insert_with(|| Seat { device, engine: Engine::new(layout.clone(), rest), frame: Frame::default(), stepped: now });
        // Several callers ask for the same moment. A millisecond is less than the time between two readings.
        if new || now.saturating_sub(seat.stepped) >= Duration::from_millis(1) {
            seat.frame = seat.engine.step(now, pad);
            seat.stepped = now;
            let out = &mut self.out;
            out.mouse = std::array::from_fn(|i| out.mouse[i] + seat.frame.mouse[i]);
            out.wheel += seat.frame.wheel;
            out.cursor = seat.frame.cursor.or(out.cursor);
            out.screenshot |= seat.frame.screenshot;
            out.haptics.extend(seat.frame.haptics.iter().map(|h| (slot, *h)));
        }
        Some(seat)
    }

    /// What the keyboard and the mouse have to do now.
    pub fn take(&mut self) -> Outbox {
        let seats = || self.seats.iter().flatten();
        let held = seats().flat_map(|seat| seat.frame.held.iter().copied()).collect();
        let menus = seats().flat_map(|seat| seat.frame.menus.iter().cloned()).collect();
        Outbox { held, menus, ..std::mem::take(&mut self.out) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::LayoutDocument;

    fn seats() -> Seats {
        let doc = LayoutDocument::parse(r#""controller_mappings" { "group" { "id" "0" "mode" "four_buttons" "inputs" {
                "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press W" } } } }
                "button_b" { "activators" { "Full_Press" { "bindings" { "binding" "key_press W" "binding" "mouse_wheel SCROLL_DOWN" } } } } } }
            "group" { "id" "1" "mode" "joystick_mouse" }
            "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" "1" "right_joystick active" } } }"#);
        let mut seats = Seats::default();
        seats.set_layout(Some(Arc::new(Layout::read(&doc.unwrap()))));
        seats
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn pad(buttons: u32) -> Pad {
        Pad { buttons, ..Pad::default() }
    }

    #[test]
    fn a_key_of_two_controllers_is_held_until_both_let_go() {
        let mut s = seats();
        let mut both = |now, a, b| {
            s.drive(0, 1, Rest::default(), now, &pad(a));
            s.drive(1, 2, Rest::default(), now, &pad(b));
            s.take()
        };
        let first = both(ms(0), 0x1000, 0x2000);
        assert_eq!((first.held.len(), first.wheel), (1, -1), "one W, one notch");
        assert_eq!(both(ms(4), 0, 0x2000).held, first.held);
        assert_eq!(both(ms(4), 0, 0x2000).wheel, 0);
        assert!(both(ms(8), 0, 0).held.is_empty());
    }

    #[test]
    fn motion_between_two_letters_is_added_up() {
        let mut s = seats();
        for n in 0..=10 {
            s.drive(0, 1, Rest::default(), ms(n * 2), &Pad { right: [0.0, 1.0], ..Pad::default() });
        }
        let out = s.take();
        assert!((out.mouse[1] + 30.0).abs() < 0.5 && out.mouse[0] == 0.0, "20 ms of a full stick, upwards: {:?}", out.mouse);
        assert_eq!(s.take().mouse, [0.0; 2]);
    }

    #[test]
    fn another_controller_or_none_lets_go() {
        let mut s = seats();
        for leave in [false, true] {
            s.drive(0, 1, Rest::default(), ms(0), &pad(0x1000));
            assert_eq!(s.take().held.len(), 1);
            if leave {
                s.leave(0);
            } else {
                s.drive(0, 2, Rest::default(), ms(4), &pad(0));
            }
            assert!(s.take().held.is_empty());
        }
        s.set_layout(None);
        assert!(s.drive(0, 1, Rest::default(), ms(8), &pad(0x1000)).is_none(), "without a layout the pad goes through");
    }
}
