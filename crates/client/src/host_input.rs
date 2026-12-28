//! The controller layout of a game that cannot run it itself: a game for
//! Linux, or one that Valve's own library serves without a window. The reader
//! of the controllers steps the layout, the virtual gamepad carries what the
//! game gets as a pad, and a virtual keyboard and mouse the rest.
//!
//! The virtual keyboard types into whatever window is in front, so it is
//! silent unless the app says that this is the game ([`set_front_probe`]).

use crate::pads::PadCalibration;
use crate::vpad::{VirtualKeys, VirtualPadState};
use model::AppId;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use vdf::controller::LayoutDocument;
use vdf::controller::engine::{Key, Menu, Outbox, Pad, Rest, Seats};
use vdf::controller::layout::Layout;

/// The time between two questions about the window in front.
const LOOK: Duration = Duration::from_millis(100);

#[derive(Clone)]
struct Game {
    app: AppId,
    dir: PathBuf,
    layout: Option<Arc<Layout>>,
    /// Grows with every change, so that the reader takes a new layout at once.
    version: u64,
}

static GAME: Mutex<Option<Game>> = Mutex::new(None);
static FRONT: OnceLock<fn(&Path) -> bool> = OnceLock::new();
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static MENUS: Mutex<Vec<Menu>> = Mutex::new(Vec::new());
static COVERED: AtomicBool = AtomicBool::new(false);
static SHOT: AtomicBool = AtomicBool::new(false);

fn game() -> std::sync::MutexGuard<'static, Option<Game>> {
    GAME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tell this crate how to find out whether a program from a folder has the window in front, and whom to
/// call when a menu of the layout opens, moves or closes, or when the layout takes a screenshot.
pub fn set_front_probe(probe: fn(&Path) -> bool, wake: impl Fn() + Send + Sync + 'static) {
    let _ = FRONT.set(probe);
    let _ = WAKE.set(Box::new(wake));
}

/// Radial and touch menus that are open right now, for the overlay.
pub fn controller_menus() -> Vec<Menu> {
    MENUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The overlay lies over the game and has the keyboard, although the window in front is still that of the game.
pub fn set_game_covered(covered: bool) {
    COVERED.store(covered, Ordering::Relaxed);
}

/// Did the layout ask for a screenshot since the last call?
pub fn controller_screenshot() -> bool {
    SHOT.swap(false, Ordering::Relaxed)
}

pub(crate) fn begin(app: AppId, dir: &Path) {
    *game() = Some(Game { app, dir: dir.to_path_buf(), layout: None, version: 0 });
}

pub(crate) fn end(app: AppId) {
    let mut game = game();
    if game.as_ref().is_some_and(|g| g.app == app) {
        *game = None;
    }
}

pub(crate) fn plays(app: AppId) -> bool {
    game().as_ref().is_some_and(|g| g.app == app)
}

/// Run a layout for the game. One with actions of the game's own needs the game to ask for them,
/// which it does not do here: its controller stays as it is. True when the layout runs.
pub(crate) fn set_layout(app: AppId, text: &str) -> bool {
    let layout = LayoutDocument::parse(text).ok().map(|doc| Layout::read(&doc)).filter(|l| !l.native && !l.sets.is_empty());
    for name in layout.iter().flat_map(|l| &l.unknown) {
        tracing::info!(app, "the controller layout has something Aurora does not carry out: {name}");
    }
    let runs = layout.is_some();
    if let Some(game) = game().as_mut().filter(|g| g.app == app) {
        game.layout = layout.map(Arc::new);
        game.version += 1;
    }
    runs
}

/// A keyboard and mouse to type with.
pub(crate) trait Hands {
    fn key(&mut self, key: Key, down: bool);
    /// Pixels to the right and down, notches up.
    fn mouse(&mut self, x: i32, y: i32, wheel: i32);
}

impl Hands for VirtualKeys {
    fn key(&mut self, key: Key, down: bool) {
        if let Err(e) = VirtualKeys::key(self, key, down) {
            tracing::warn!("controllers: the virtual keyboard failed: {e}");
        }
    }

    fn mouse(&mut self, x: i32, y: i32, wheel: i32) {
        if let Err(e) = VirtualKeys::mouse(self, x, y, wheel) {
            tracing::warn!("controllers: the virtual mouse failed: {e}");
        }
    }
}

/// Whether the game in `dir` has the window in front, as long as somebody keeps the result. The desktop can take its
/// time for an answer, so the question has a thread of its own and the reader of the controllers sees the last one.
fn watch_front(dir: PathBuf) -> Arc<AtomicBool> {
    let front = Arc::new(AtomicBool::new(false));
    let last = Arc::downgrade(&front);
    let thread = std::thread::Builder::new().name("layout-front".into()).spawn(move || {
        while let Some(front) = last.upgrade() {
            front.store(FRONT.get().is_some_and(|probe| probe(&dir)), Ordering::Relaxed);
            drop(front);
            std::thread::sleep(LOOK);
        }
    });
    if let Err(e) = thread {
        tracing::warn!("controllers: the layout gets no keyboard: {e}");
    }
    front
}

/// What the reader of the controllers keeps for the game.
pub(crate) struct Host<H: Hands = VirtualKeys> {
    seats: Seats,
    running: Option<(AppId, u64)>,
    hands: Option<H>,
    make: fn() -> Option<H>,
    front: Arc<AtomicBool>,
    typist: Typist,
}

impl Default for Host {
    fn default() -> Self {
        Self::with(|| {
            VirtualKeys::create().inspect_err(|e| tracing::warn!("controllers: no virtual keyboard: {e}")).ok()
        })
    }
}

impl<H: Hands> Host<H> {
    fn with(make: fn() -> Option<H>) -> Self {
        Self { seats: Seats::default(), running: None, hands: None, make, front: Arc::default(), typist: Typist::default() }
    }

    /// Before the controllers are read: take a new layout, or let go of everything after the game.
    pub fn sync(&mut self) {
        let game = game().clone();
        let now = game.as_ref().map(|g| (g.app, g.version));
        if self.running == now {
            return;
        }
        self.running = now;
        self.seats.set_layout(game.as_ref().and_then(|g| g.layout.clone()));
        self.front = game.filter(|_| self.seats.layout().is_some()).map(|g| watch_front(g.dir)).unwrap_or_default();
        match self.seats.layout() {
            None => {
                if let Some(hands) = &mut self.hands {
                    self.typist.send(Outbox::default(), hands);
                }
                self.hands = None;
                MENUS.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            Some(_) if self.hands.is_none() => self.hands = (self.make)(),
            Some(_) => {}
        }
    }

    /// What the game gets of a controller, or `None` when no layout runs.
    pub fn drive(&mut self, slot: usize, device: u32, pad: &Pad, cal: &PadCalibration, now: Duration) -> Option<VirtualPadState> {
        let rest = Rest { left: cal.left_deadzone, right: cal.right_deadzone, trigger: cal.trigger_threshold };
        let seat = self.seats.drive(slot, device, rest, now, pad)?;
        let (buttons, [lt, rt], [lx, ly], [rx, ry]) = crate::pads::xinput(&seat.frame.pad);
        Some(VirtualPadState { buttons, lx, ly, rx, ry, lt, rt })
    }

    /// The controller of a seat is gone.
    pub fn leave(&mut self, slot: usize) {
        self.seats.leave(slot);
    }

    /// After all controllers: type and point, while the game has the window in front and no overlay over it.
    /// `feels`: the seats whose controller has actuators under the fingers. On any other one a pulse for every
    /// press would only shake the hands.
    pub fn finish(&mut self, feels: [bool; 4]) {
        if self.seats.layout().is_none() {
            return;
        }
        let front = self.front.load(Ordering::Relaxed) && !COVERED.load(Ordering::Relaxed);
        let mut out = self.seats.take();
        let menus = if front { std::mem::take(&mut out.menus) } else { Vec::new() };
        let old = std::mem::replace(&mut *MENUS.lock().unwrap_or_else(|e| e.into_inner()), menus.clone());
        let shot = front && out.screenshot;
        SHOT.fetch_or(shot, Ordering::Relaxed);
        if (shot || old != menus) && let Some(wake) = WAKE.get() {
            wake();
        }
        for (_, pulse) in out.haptics.iter().filter(|(slot, _)| feels[*slot]) {
            crate::pads::layout_haptic(pulse.source.right(), pulse.strength);
        }
        if let Some(hands) = &mut self.hands {
            self.typist.send(if front { out } else { Outbox::default() }, hands);
        }
    }
}

/// Turns what is held into presses and releases, and pixels into whole ones.
#[derive(Default)]
struct Typist {
    held: BTreeSet<Key>,
    rest: [f32; 2],
}

impl Typist {
    fn send(&mut self, out: Outbox, hands: &mut impl Hands) {
        for key in self.held.difference(&out.held) {
            hands.key(*key, false);
        }
        for key in out.held.difference(&self.held) {
            hands.key(*key, true);
        }
        self.held = out.held;
        let [x, y] = std::array::from_fn(|i| {
            let pixels = out.mouse[i] + self.rest[i];
            self.rest[i] = pixels.fract();
            pixels as i32
        });
        if (x, y, out.wheel) != (0, 0, 0) {
            hands.mouse(x, y, out.wheel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default, Debug, PartialEq)]
    struct Paper(Vec<String>);

    impl Hands for Paper {
        fn key(&mut self, key: Key, down: bool) {
            self.0.push(format!("{key:?} {}", if down { "down" } else { "up" }));
        }
        fn mouse(&mut self, x: i32, y: i32, wheel: i32) {
            self.0.push(format!("{x} {y} {wheel}"));
        }
    }

    const KEYS: &str = r#""controller_mappings" { "group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press W" } "settings" { "toggle" "1" } } } }
            "button_x" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action SCREENSHOT" } } } } } }
        "group" { "id" "1" "mode" "joystick_move" "settings" { "output_joystick" "1" } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" "1" "joystick active" } } }"#;

    static DESKTOP: Mutex<bool> = Mutex::new(true);

    fn front(dir: &Path) -> bool {
        dir.ends_with("mine") && *DESKTOP.lock().unwrap()
    }

    /// Wait for the thread that asks.
    fn until(host: &Host<Paper>, front: bool) {
        let asked = std::time::Instant::now();
        while host.front.load(Ordering::Relaxed) != front {
            assert!(asked.elapsed() < Duration::from_secs(20), "no answer");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The one test that uses the game of this process.
    #[test]
    fn a_game_gets_its_layout_only_while_it_is_in_front_and_nothing_stays_down() {
        set_front_probe(front, || {});
        let cal = PadCalibration::default();
        let ms = Duration::from_millis;
        let mut host: Host<Paper> = Host::with(|| Some(Paper::default()));
        let press = Pad { buttons: 0x1000, left: [0.0, 1.0], ..Pad::default() };
        let shoot = Pad { buttons: 0x4000, ..Pad::default() };
        host.sync();
        assert_eq!(host.drive(0, 1, &press, &cal, ms(0)), None, "no game: the pad stays what it is");

        begin(7, Path::new("/games/mine"));
        assert!(set_layout(7, KEYS) && !set_layout(8, KEYS.replace("key_press W", "game_action Play jump").as_str()), "a game that asks for its actions gets none here");
        host.sync();
        let pad = host.drive(0, 1, &press, &cal, ms(4)).unwrap();
        assert_eq!((pad.buttons, pad.ly, pad.ry), (0, 0, 32767), "A is a key and the left stick is the right one");
        until(&host, true);
        host.finish([false; 4]);
        host.drive(0, 1, &Pad::default(), &cal, ms(8));
        host.finish([false; 4]);
        assert_eq!(host.hands.as_ref().unwrap().0, ["Key(87) down"], "a toggle stays");

        // The overlay opens: it gets the keyboard, and the window in front stays the one of the game.
        set_game_covered(true);
        host.finish([false; 4]);
        host.drive(0, 1, &shoot, &cal, ms(12));
        host.finish([false; 4]);
        assert!(!controller_screenshot());
        assert_eq!(host.hands.as_mut().unwrap().0.split_off(1), ["Key(87) up"], "nothing is typed into a field of the overlay");
        set_game_covered(false);
        for (at, pad) in [(16, Pad::default()), (20, shoot)] {
            host.drive(0, 1, &pad, &cal, ms(at));
            host.finish([false; 4]);
        }
        assert_eq!(host.hands.as_mut().unwrap().0.split_off(1), ["Key(87) down"]);
        assert!(controller_screenshot() && !controller_screenshot(), "once for a press");

        // A desktop that does not answer holds nobody up: the last answer counts.
        let mut slow = DESKTOP.lock().unwrap();
        std::thread::sleep(LOOK * 2);
        host.finish([false; 4]);
        assert_eq!(host.hands.as_ref().unwrap().0.len(), 1);

        // Another window comes to the front.
        *slow = false;
        drop(slow);
        until(&host, false);
        host.finish([false; 4]);
        assert_eq!(host.hands.as_ref().unwrap().0.last().unwrap(), "Key(87) up");

        end(8);
        assert!(plays(7), "the end of another game");
        end(7);
        host.sync();
        assert!(host.hands.is_none() && host.seats.layout().is_none() && !plays(7));
    }

    #[test]
    fn parts_of_a_pixel_are_not_lost() {
        let (mut typist, mut paper) = (Typist::default(), Paper::default());
        for _ in 0..4 {
            typist.send(Outbox { mouse: [0.5, -0.25], ..Outbox::default() }, &mut paper);
        }
        assert_eq!(paper.0, ["1 0 0", "1 -1 0"]);
    }
}
