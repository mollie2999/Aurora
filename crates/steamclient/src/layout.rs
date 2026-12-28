//! The controller layout inside the game: one engine for each controller.
//! The game's XInput calls, its Steam Input calls and the thread that sends
//! keys and mouse all step the same engine, so they agree on every press.
use crate::pads::{Pad, SteamInputPad};
use crate::pads_shm::{self, PadCalibration};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use vdf::controller::engine::{Engine, Outbox, Rest, Seat, Seats, Virtual};
use vdf::controller::layout::Layout;

/// What XInput and the game's own calls remember about a controller.
#[derive(Default)]
struct Caller {
    device: u32,
    /// The set and layers the game asked for last: a layout can change them by itself afterwards.
    asked: Option<(String, Vec<String>)>,
    /// XInput counts the changes of a controller.
    packet: u32,
    sent: Option<Pad>,
}

#[derive(Default)]
struct Runner {
    seats: Seats,
    callers: [Caller; 4],
}

static RUNNER: LazyLock<Mutex<Runner>> = LazyLock::new(Default::default);

fn runner() -> std::sync::MutexGuard<'static, Runner> {
    RUNNER.lock().unwrap_or_else(|e| e.into_inner())
}

fn clock() -> Duration {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed()
}

/// A new layout. What the game asked for has to be asked again.
pub(crate) fn set(layout: Option<Arc<Layout>>) {
    let mut runner = runner();
    runner.seats.set_layout(layout);
    for caller in &mut runner.callers {
        caller.asked = None;
    }
}

/// Forget what the layout holds: the game ends or another window has the keyboard.
pub(crate) fn release() {
    let mut runner = runner();
    runner.seats.release();
    // The layers go with it. Those that the game asked for come back with its next question.
    for (_, layers) in runner.callers.iter_mut().filter_map(|caller| caller.asked.as_mut()) {
        layers.clear();
    }
}

/// The controller that the game gets, without its number of changes.
fn xinput(v: &Virtual) -> Pad {
    let (buttons, [lt, rt], [lx, ly], [rx, ry]) = pads_shm::xinput(v);
    Pad { packet: 0, buttons, lt, rt, lx, ly, rx, ry }
}

/// Dead zones of the player, unless they are in the reading already.
fn rest(entry: &SteamInputPad, cal: &PadCalibration) -> Rest {
    if entry.calibrated {
        Rest { left: 0.0, right: 0.0, trigger: 0.0 }
    } else {
        Rest { left: cal.left_deadzone, right: cal.right_deadzone, trigger: cal.trigger_threshold }
    }
}

impl Runner {
    fn drive(&mut self, slot: usize, entry: &SteamInputPad, motion: Option<([f32; 3], [f32; 3])>) -> Option<(&mut Seat, &mut Caller)> {
        let cal = crate::pads::calibration();
        let mut state = entry.state;
        if !entry.calibrated && cal.nintendo_layout {
            state.buttons = pads_shm::swap_nintendo_buttons(state.buttons);
        }
        state.has_motion = false;
        if let Some((accel, gyro)) = motion {
            state.set_motion(accel, gyro);
        }
        let seat = self.seats.drive(slot, entry.device_id, rest(entry, &cal), clock(), &state.reading())?;
        let caller = self.callers.get_mut(slot)?;
        if caller.device != entry.device_id {
            *caller = Caller { device: entry.device_id, ..Caller::default() };
        }
        Some((seat, caller))
    }
}

/// The game reads a slot of XInput. `None` leaves the controller as it is.
pub(crate) fn pad(slot: usize, entry: &SteamInputPad, motion: Option<([f32; 3], [f32; 3])>) -> Option<Pad> {
    let mut runner = runner();
    let (seat, caller) = runner.drive(slot, entry, motion)?;
    let pad = xinput(&seat.frame.pad);
    if caller.sent != Some(pad) {
        caller.packet = caller.packet.wrapping_add(1);
        caller.sent = Some(pad);
    }
    Some(Pad { packet: caller.packet, ..pad })
}

/// Step every controller and take what the keyboard and the mouse have to do: nothing while the game does not have the
/// keyboard (`active`). The game goes on reading its controllers then, so the layout goes on too, and what it wanted to
/// move or to press meanwhile is dropped on both ways.
#[cfg_attr(not(windows), allow(dead_code))] // the sender runs on Windows and under Proton only
pub(crate) fn outbox(active: bool, was_active: &mut bool, pads: impl FnOnce() -> [Option<SteamInputPad>; 4]) -> Outbox {
    if active != std::mem::replace(was_active, active) {
        release();
    }
    if !active {
        return Outbox::default();
    }
    let pads = pads();
    let motions: [_; 4] = std::array::from_fn(|i| pads[i].and_then(|_| crate::pads::motion(i)));
    let mut runner = runner();
    for (slot, entry) in pads.iter().enumerate() {
        match entry {
            Some(entry) => drop(runner.drive(slot, entry, motions[slot])),
            None => runner.seats.leave(slot),
        }
    }
    runner.seats.take()
}

/// The game closed Steam. Until it opens it again nothing is sent.
static LEFT: AtomicBool = AtomicBool::new(false);

/// Is there a layout to run?
pub(crate) fn runs() -> bool {
    !LEFT.load(Ordering::Acquire) && runner().seats.layout().is_some()
}

/// Let go of every key before the game goes.
pub(crate) fn leave() {
    if runs() {
        LEFT.store(true, Ordering::Release);
        release();
        // The thread that sends the keys looks every 4 ms.
        #[cfg(windows)]
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub(crate) fn come_back() {
    LEFT.store(false, Ordering::Release);
}

/// A question about the actions of a controller, asked in the set and layers that the game wants.
pub(crate) fn actions<R>(slot: usize, entry: &SteamInputPad, wanted: &(String, Vec<String>), ask: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    let motion = crate::pads::motion(slot);
    let mut runner = runner();
    let (seat, caller) = runner.drive(slot, entry, motion)?;
    if caller.asked.as_ref() != Some(wanted) {
        want(&mut seat.engine, caller.asked.as_ref(), wanted);
        caller.asked = Some(wanted.clone());
    }
    Some(ask(&mut seat.engine))
}

fn want(engine: &mut Engine, before: Option<&(String, Vec<String>)>, (set, layers): &(String, Vec<String>)) {
    let layout = engine.layout().clone();
    if before.is_none_or(|(old, _)| old != set)
        && let Some(set) = layout.set_named(set)
    {
        engine.use_set(set);
    }
    for gone in before.into_iter().flat_map(|(_, old)| old).filter(|l| !layers.contains(l)) {
        if let Some(layer) = layout.set_named(gone) {
            engine.remove_layer(layer);
        }
    }
    for layer in layers.iter().filter_map(|l| layout.set_named(l)) {
        engine.add_layer(layer);
    }
}

/// The controllers and the layout of this process are for one test at a time.
#[cfg(test)]
pub(crate) fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vdf::controller::LayoutDocument;

    #[test]
    fn the_layout_waits_for_the_keyboard_and_goes_on_after_a_game_server() {
        let _alone = alone();
        let doc = LayoutDocument::parse(r#""controller_mappings" { "action_layers" { "Aim" { } } "group" { "id" "0" "mode" "joystick_mouse" }
            "group" { "id" "1" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "mouse_wheel SCROLL_UP" "binding" "controller_action SCREENSHOT" } } } } } }
            "preset" { "id" "0" "name" "Play" "group_source_bindings" { "0" "right_joystick active" "1" "button_diamond active" } } "preset" { "id" "1" "name" "Aim" } }"#);
        set(Some(Arc::new(Layout::read(&doc.unwrap()))));
        let entry = |rx: i16, buttons: u16| SteamInputPad::from(pads_shm::State { rx, buttons, device_id: 3, ..Default::default() });
        let wanted = ("Play".to_string(), vec!["Aim".to_string()]);
        let layers = || actions(0, &entry(0, 0), &wanted, |engine| engine.sets().1.len()).unwrap();
        assert_eq!(layers(), 1);

        // The game has the keyboard, loses it to the overlay and goes on reading its pad.
        let mut was = false;
        let mut take = |active, entry: SteamInputPad| outbox(active, &mut was, || [Some(entry), None, None, None]);
        take(true, entry(20_000, 0));
        for n in 0..6 {
            std::thread::sleep(Duration::from_millis(5));
            assert_eq!(take(false, entry(20_000, 0)), Outbox::default());
            pad(0, &entry(20_000, if n == 3 { 0x1000 } else { 0 }), None);
        }
        let back = take(true, entry(0, 0));
        assert_eq!((back.mouse, back.wheel, back.screenshot), ([0.0; 2], 0, false));
        assert_eq!(layers(), 1, "the layer of the game is there again");

        // A game server in the game has a pipe of its own. Only the end of the player's one is the end of the game.
        use crate::ifaces::{connect_player, new_pipe, release_pipe};
        let (player, server) = (new_pipe(), new_pipe());
        connect_player(player);
        assert!(runs());
        release_pipe(server);
        assert!(runs());
        release_pipe(player);
        assert!(!runs());
        connect_player(new_pipe());
        assert!(runs());
        set(None);
    }

    /// B is Escape. It also closes the overlay, and must not open the menu of the game with the same press.
    #[test]
    fn the_button_that_closes_the_overlay_is_none_of_the_game() {
        use vdf::controller::engine::Key;
        let _alone = alone();
        let doc = LayoutDocument::parse(r#""controller_mappings" { "group" { "id" "1" "mode" "four_buttons" "inputs" { "button_b" { "activators" { "Full_Press" { "bindings" { "binding" "key_press ESCAPE" } } } } } }
            "preset" { "id" "0" "name" "Play" "group_source_bindings" { "1" "button_diamond active" } } }"#);
        set(Some(Arc::new(Layout::read(&doc.unwrap()))));
        let mut was = false;
        let mut take = |active, down: bool| {
            std::thread::sleep(Duration::from_millis(2));
            let entry = SteamInputPad::from(pads_shm::State { buttons: if down { 0x2000 } else { 0 }, device_id: 3, ..Default::default() });
            outbox(active, &mut was, || [Some(entry), None, None, None]).held
        };
        let escape = std::collections::BTreeSet::from([Key::Key(0x1b)]);
        assert!(take(true, false).is_empty());
        // The overlay opens, B goes down in it, and it closes while B is still down.
        assert!(take(false, false).is_empty() && take(false, true).is_empty());
        assert!(take(true, true).is_empty() && take(true, true).is_empty() && take(true, false).is_empty());
        assert_eq!(take(true, true), escape, "the next press is one for the game");
        set(None);
    }

    #[test]
    fn the_game_changes_only_what_it_asks_anew() {
        let doc = LayoutDocument::parse(r#""controller_mappings" { "action_layers" { "Aim" { } }
            "group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "game_action Play jump" } } } } } }
            "preset" { "id" "0" "name" "Play" "group_source_bindings" { "0" "button_diamond active" } } "preset" { "id" "1" "name" "Menu" } "preset" { "id" "2" "name" "Aim" } }"#);
        let mut engine = Engine::new(Arc::new(Layout::read(&doc.unwrap())), Rest::default());
        let ask = |set: &str, layers: &[&str]| (set.to_string(), layers.iter().map(|l| l.to_string()).collect::<Vec<_>>());
        let (menu, aim) = (ask("Menu", &[]), ask("Play", &["Aim", "nobody"]));
        want(&mut engine, None, &menu);
        assert_eq!(engine.sets(), (1, &[][..]));
        want(&mut engine, Some(&menu), &aim);
        assert_eq!(engine.sets(), (0, &[2][..]));
        engine.use_set(1);
        want(&mut engine, Some(&aim), &ask("Play", &[]));
        assert_eq!(engine.sets(), (1, &[][..]), "the player changed the set; the game only took its layer away");
    }
}
