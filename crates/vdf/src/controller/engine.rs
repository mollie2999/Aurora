//! Runs a layout: the state of a controller goes in, keys, mouse and the pad
//! of the game come out. The caller gives the time of each step, so nothing
//! here waits and a test can choose every moment.

mod activator;
mod analog;
mod seats;
#[cfg(test)]
mod tests;

pub use analog::{complete, menu_rows};
pub use seats::{Outbox, Seat, Seats};

use super::layout::{Group, Input, Layout, Mode, Settings, Source};
use super::{Control, Output};
use activator::Machine;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

/// A longer gap between two steps moves nothing further than this: the game was stopped or the computer slept.
const LONGEST_STEP: Duration = Duration::from_millis(100);

/// The buttons of a controller. The first 16 bits are XInput's.
pub mod button {
    pub const GUIDE: u32 = 0x0400;
    pub const L4: u32 = 1 << 16;
    pub const R4: u32 = 1 << 17;
    pub const L5: u32 = 1 << 18;
    pub const R5: u32 = 1 << 19;
    /// Share, capture, mute: the extra button in the middle.
    pub const CAPTURE: u32 = 1 << 20;
    pub const LEFT_PAD: u32 = 1 << 21;
    pub const RIGHT_PAD: u32 = 1 << 22;
    pub const CENTER_PAD: u32 = 1 << 23;
}

/// One reading of a controller. Up and right are positive.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pad {
    pub buttons: u32,
    pub left: [f32; 2],
    pub right: [f32; 2],
    /// Left and right, 0 to 1.
    pub triggers: [f32; 2],
    /// Left, right and centre trackpad, where a finger lies on it.
    pub pads: [Option<[f32; 2]>; 3],
    /// Pitch, yaw and roll in degrees per second, against the clock: nose up, turn left, lean left.
    pub gyro: Option<[f32; 3]>,
    /// The pull of the ground, up when the controller lies flat.
    pub accel: Option<[f32; 3]>,
}

/// The controller that the game sees.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Virtual {
    pub buttons: u16,
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub triggers: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Key(u16),
    Mouse(u8),
}

/// A short pulse in the hand. Strength 1 to 3.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Haptic {
    pub source: Source,
    pub strength: u8,
}

/// A menu on the screen while a finger or a stick is on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub radial: bool,
    pub items: Vec<String>,
    pub selected: Option<usize>,
    /// Where the pointer is on it, -1 to 1.
    pub at: [f32; 2],
    /// Middle of the menu, in hundredths of the screen, and its size.
    pub place: [f32; 2],
    pub scale: f32,
    pub opacity: f32,
    pub labels: bool,
}

/// What a step gives to the game. `held` lasts until a later step leaves it out;
/// the rest happened since the step before.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    pub pad: Virtual,
    pub held: BTreeSet<Key>,
    /// Pixels to the right and down.
    pub mouse: [f32; 2],
    pub wheel: i32,
    /// A place of the screen for the pointer, 0 to 1.
    pub cursor: Option<[f32; 2]>,
    pub haptics: Vec<Haptic>,
    pub menus: Vec<Menu>,
    pub screenshot: bool,
}

/// How far the player lets sticks and triggers rest, where a layout leaves it to the controller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rest {
    pub left: f32,
    pub right: f32,
    pub trigger: f32,
}

impl Default for Rest {
    fn default() -> Self {
        Self { left: 0.15, right: 0.15, trigger: 0.1 }
    }
}

/// An action of the game with a direction. The mode is Steam's `EInputSourceMode`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Motion {
    pub mode: i32,
    pub x: f32,
    pub y: f32,
}

/// Which input of which group.
type InputId = (usize, usize);

/// A source with the group that reads it now.
struct Live {
    source: Source,
    mode: Mode,
    settings: Settings,
    inputs: Vec<InputId>,
    actions: Vec<String>,
    state: analog::State,
}

pub struct Engine {
    layout: Arc<Layout>,
    rest: Rest,
    set: usize,
    /// Layers on top of the set, the last one wins.
    layers: Vec<usize>,
    shifts: Vec<(Source, usize)>,
    live: Vec<Live>,
    /// Groups that are no longer in use but whose held button still holds a layer or a mode shift.
    lingering: Vec<Live>,
    machines: BTreeMap<(Source, InputId), Machine>,
    now: Option<Duration>,
    pad: Pad,
    /// Everything was let go of, and no reading came since.
    released: bool,
    /// Pointer motion of the game's own actions, until the game asks for it.
    moved: BTreeMap<String, [f32; 2]>,
    native: BTreeSet<String>,
    motions: BTreeMap<String, Motion>,
    turns: Vec<analog::Turn>,
    cursor_back: Vec<(Source, InputId)>,
}

impl Engine {
    pub fn new(layout: Arc<Layout>, rest: Rest) -> Self {
        let mut engine = Self {
            layout,
            rest,
            set: 0,
            layers: Vec::new(),
            shifts: Vec::new(),
            live: Vec::new(),
            lingering: Vec::new(),
            machines: BTreeMap::new(),
            now: None,
            pad: Pad::default(),
            released: false,
            moved: BTreeMap::new(),
            native: BTreeSet::new(),
            motions: BTreeMap::new(),
            turns: Vec::new(),
            cursor_back: Vec::new(),
        };
        engine.rebuild();
        engine
    }

    pub fn layout(&self) -> &Arc<Layout> {
        &self.layout
    }

    /// The action set in use, with its layers from the bottom.
    pub fn sets(&self) -> (usize, &[usize]) {
        (self.set, &self.layers)
    }

    /// The game changes its action set. The same set again changes nothing; a new one takes the layers with it.
    pub fn use_set(&mut self, set: usize) {
        if set < self.layout.sets.len() && self.set != set {
            self.set = set;
            self.layers.clear();
            self.shifts.clear();
            self.rebuild();
        }
    }

    pub fn add_layer(&mut self, layer: usize) {
        if self.layout.sets.get(layer).is_some() && !self.layers.contains(&layer) {
            self.layers.push(layer);
            self.rebuild();
        }
    }

    pub fn remove_layer(&mut self, layer: usize) {
        let before = self.layers.len();
        self.layers.retain(|l| *l != layer);
        if self.layers.len() != before {
            self.rebuild();
        }
    }

    /// Let go of everything: the game ended, lost its window or its controller. A button that is down at the
    /// next reading does nothing until it comes up: the press was for something else, such as the overlay.
    pub fn release(&mut self) -> Frame {
        self.machines.clear();
        self.lingering.clear();
        self.layers.clear();
        self.shifts.clear();
        self.turns.clear();
        self.moved.clear();
        self.motions.clear();
        self.native.clear();
        self.cursor_back.clear();
        self.now = None;
        self.pad = Pad::default();
        self.released = true;
        self.live.clear();
        self.rebuild();
        Frame::default()
    }

    /// The controller at a moment. Time never runs back; a step of an earlier moment counts as now.
    pub fn step(&mut self, now: Duration, pad: &Pad) -> Frame {
        let last = self.now.unwrap_or(now);
        let now = now.max(last);
        self.now = Some(now);
        self.pad = *pad;
        if std::mem::take(&mut self.released) {
            self.machines.clear();
            self.live.clear();
            self.rebuild();
        }
        let dt = (now - last).min(LONGEST_STEP).as_secs_f32();

        self.press(now, dt, pad);
        if self.commands() {
            self.rebuild();
        }
        self.outputs(now, dt, pad)
    }

    /// Feed every input to its activators.
    fn press(&mut self, now: Duration, dt: f32, pad: &Pad) {
        let Self { layout, live, lingering, machines, .. } = self;
        lingering.retain_mut(|live| {
            let source = live.source;
            live.inputs.retain(|id| {
                let holds = machines.get(&(source, *id)).is_some_and(|m| m.holds(&layout.groups[id.0].inputs[id.1]));
                if !holds {
                    // Its button may be down again by now. That press is none of a later group that has this input.
                    machines.remove(&(source, *id));
                }
                holds
            });
            !live.inputs.is_empty()
        });
        for live in live.iter_mut().chain(lingering) {
            live.state.read(live.source, &live.mode, &live.settings, now, dt, pad);
            for id in &live.inputs {
                let input = &layout.groups[id.0].inputs[id.1];
                let machine = machines.entry((live.source, *id)).or_default();
                let reading = live.state.input(live.source, &live.mode, &live.settings, &input.name, pad);
                machine.step(input, &live.settings, now, reading, &|settings| chorded(settings, pad));
            }
        }
    }

    /// Carry out what changes the layout itself. True when it changed.
    fn commands(&mut self) -> bool {
        let before = (self.set, self.layers.clone(), self.shifts.clone());
        let layout = self.layout.clone();
        let mut switched = false;
        // Another button can hold the same layer or mode shift: it lasts until the last one comes up.
        let ids = self.live.iter().chain(&self.lingering).flat_map(|live| live.inputs.iter().map(|id| (live.source, *id)));
        let on = ids.filter_map(|key| Some(self.machines.get(&key)?.on(&layout.groups[key.1.0].inputs[key.1.1])));
        let held: Vec<&Output> = on.flatten().filter(|o| matches!(o, Output::HoldLayer(_) | Output::Shift(..))).collect();
        for (n, live) in self.live.iter().chain(&self.lingering).enumerate() {
            let lingers = n >= self.live.len();
            for id in &live.inputs {
                let Some(machine) = self.machines.get(&(live.source, *id)) else { continue };
                let input = &layout.groups[id.0].inputs[id.1];
                for (began, output) in machine.changes(input) {
                    match output {
                        Output::Set(n) if began && !lingers && !switched && *n <= layout.sets.len() && self.set != n - 1 => {
                            self.set = n - 1;
                            self.layers.clear();
                            self.shifts.clear();
                            switched = true;
                        }
                        Output::AddLayer(n) | Output::HoldLayer(n) if began && !switched && !self.layers.contains(&(n - 1)) && *n <= layout.sets.len() => self.layers.push(n - 1),
                        Output::RemoveLayer(n) if began => self.layers.retain(|l| *l != n - 1),
                        Output::HoldLayer(_) | Output::Shift(..) if !began && held.contains(&output) => {}
                        Output::HoldLayer(n) if !began => self.layers.retain(|l| *l != n - 1),
                        Output::Shift(source, group) => {
                            if let Some(group) = layout.group_id(group).and_then(|g| layout.group_at(g)) {
                                self.shifts.retain(|s| *s != (*source, group));
                                if began && !switched {
                                    self.shifts.push((*source, group));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        before != (self.set, self.layers.clone(), self.shifts.clone())
    }

    /// Find the group of every source again after the set, a layer or a mode shift changed.
    fn rebuild(&mut self) {
        let layout = self.layout.clone();
        let mut next: Vec<Live> = Vec::new();
        let base = layout.sets.get(self.set).into_iter().chain(self.layers.iter().filter_map(|l| layout.sets.get(*l)));
        let bound = base.flat_map(|set| set.active.iter().map(|(source, group)| (*source, *group, set.layer)));
        for (source, group, layer) in bound.chain(self.shifts.iter().map(|(source, group)| (*source, *group, false))) {
            let Some(at) = layout.group_at(group) else { continue };
            let group = &layout.groups[at];
            let old = next.iter().position(|l| l.source == source);
            if layer && group.settings.on("layer", false) && let Some(old) = old && next[old].mode == group.mode {
                next[old].overlay(&layout, at, group);
                continue;
            }
            if let Some(old) = old {
                next.remove(old);
            }
            if group.mode != Mode::Disabled {
                next.push(Live {
                    source,
                    mode: group.mode.clone(),
                    settings: group.settings.clone(),
                    inputs: (0..group.inputs.len()).map(|n| (at, n)).collect(),
                    actions: group.actions.clone(),
                    state: analog::State::default(),
                });
            }
        }
        let old = std::mem::take(&mut self.live);
        let (now, pad) = (self.now.unwrap_or_default(), self.pad);
        for mut gone in old {
            match next.iter_mut().find(|l| l.source == gone.source && l.mode == gone.mode) {
                Some(kept) => kept.state = std::mem::take(&mut gone.state),
                None => {
                    // A menu that closes with its mode shift sends the item under the finger.
                    if let Some(name) = gone.state.closing_item(&gone.mode, &gone.settings)
                        && let Some(id) = gone.inputs.iter().find(|id| layout.groups[id.0].inputs[id.1].name == name).copied()
                    {
                        let machine = self.machines.entry((gone.source, id)).or_default();
                        machine.tap(&layout.groups[id.0].inputs[id.1], &gone.settings, now);
                        next.push(Live { source: gone.source, mode: Mode::Disabled, settings: Settings::default(), inputs: vec![id], actions: Vec::new(), state: Default::default() });
                    }
                }
            }
            let left: Vec<InputId> = gone.inputs.iter().filter(|id| !next.iter().any(|l| l.source == gone.source && l.inputs.contains(id))).copied().collect();
            gone.inputs = left.into_iter().filter(|id| {
                let key = (gone.source, *id);
                let input = &layout.groups[id.0].inputs[id.1];
                let holds = self.machines.get(&key).is_some_and(|m| m.holds(input));
                if holds {
                    self.machines.get_mut(&key).unwrap().keep_holds();
                } else {
                    self.machines.remove(&key);
                }
                holds
            }).collect();
            if !gone.inputs.is_empty() {
                self.lingering.push(gone);
            }
        }
        // A button that is down while its meaning changes does nothing until it comes up:
        // the button that changes the set must not change it back.
        for live in &mut next {
            let item = |id: &InputId| layout.groups[id.0].inputs[id.1].name.strip_prefix("touch_menu_button_")?.parse::<usize>().ok();
            let fresh = live.state.items == 0;
            live.state.items = live.inputs.iter().filter_map(item).max().map_or(1, |n| n.min(63) + 1);
            if fresh {
                live.state.read(live.source, &live.mode, &live.settings, now, 0.0, &pad);
            }
            for id in &live.inputs {
                let input = &layout.groups[id.0].inputs[id.1];
                self.machines.entry((live.source, *id)).or_insert_with(|| {
                    let down = live.state.input(live.source, &live.mode, &live.settings, &input.name, &pad);
                    Machine::new(down.pressed && live.waits(&input.name))
                });
            }
        }
        // A group that is back in use steps its inputs itself: twice in a step would lose the end of a press.
        for gone in &mut self.lingering {
            gone.inputs.retain(|id| !next.iter().any(|l| l.source == gone.source && l.inputs.contains(id)));
        }
        self.live = next;
        self.native.clear();
        self.motions.clear();
    }

    fn outputs(&mut self, now: Duration, dt: f32, pad: &Pad) -> Frame {
        let mut frame = Frame::default();
        let layout = self.layout.clone();
        self.native.clear();
        self.motions.clear();
        let mut captured = Vec::new();
        for live in &mut self.live {
            let mut bound = false;
            for id in &live.inputs {
                let input = &layout.groups[id.0].inputs[id.1];
                let Some(machine) = self.machines.get_mut(&(live.source, *id)) else { continue };
                let strength = live.settings.number("haptic_intensity_override").filter(|n| *n < 5.0);
                for active in machine.active(input) {
                    for output in &active.outputs {
                        apply(output, active.level, &mut frame, &mut self.native);
                    }
                    if active.began > 0 {
                        for output in active.outputs {
                            match output {
                                Output::Wheel(n) => frame.wheel += i32::from(*n) * active.began as i32,
                                Output::Screenshot => frame.screenshot = true,
                                Output::Cursor(x, y, _) => frame.cursor = Some([f32::from(*x) / 32767.0, f32::from(*y) / 32767.0]),
                                Output::Turn(..) | Output::Horizon(..) => self.turns.extend(analog::Turn::of(output, now)),
                                _ => {}
                            }
                        }
                        let strength = strength.or(active.haptic).unwrap_or(0.0) as u8;
                        if (1..=3).contains(&strength) {
                            frame.haptics.push(Haptic { source: live.source, strength });
                        }
                    }
                }
                let commands = input.activators.iter().flat_map(|a| &a.bindings);
                if commands.clone().any(|b| !matches!(b.output, Output::Native(..))) {
                    captured.extend(Control::from_steam(live.source.name(), &input.name));
                    bound = true;
                }
            }
            let gated = live.state.dampened(&live.settings, pad);
            let mut out = live.state.output(live.source, &live.mode, &live.settings, self.rest, dt, pad);
            out.mouse = out.mouse.map(|v| v * gated);
            if live.actions.is_empty() {
                if out.pad.is_some() || out.mouse != [0.0; 2] || live.mode.moves() {
                    captured.extend(Control::from_steam(live.source.name(), ""));
                }
                if let Some((right, value)) = out.pad {
                    let stick = if right { &mut frame.pad.right } else { &mut frame.pad.left };
                    *stick = stronger(*stick, value);
                }
                if let Some((right, value)) = out.trigger {
                    let trigger = &mut frame.pad.triggers[usize::from(right)];
                    *trigger = trigger.max(value);
                    bound = true;
                }
                // A camera stick has the motion of a mouse as well, for an action of the game.
                if out.pad.is_none() {
                    frame.mouse = std::array::from_fn(|i| frame.mouse[i] + out.mouse[i]);
                }
                frame.cursor = out.cursor.or(frame.cursor);
            } else {
                for action in &live.actions {
                    if live.mode.moves_pointer() {
                        let sum = self.moved.entry(action.clone()).or_default();
                        *sum = std::array::from_fn(|i| sum[i] + out.mouse[i]);
                    }
                    let [x, y] = out.raw;
                    let motion = Motion { mode: live.mode.steam(), x, y };
                    let best = self.motions.entry(action.clone()).or_insert(motion);
                    if x.abs() + y.abs() > best.x.abs() + best.y.abs() {
                        *best = motion;
                    }
                }
            }
            if bound && matches!(live.source, Source::LeftTrigger | Source::RightTrigger) {
                captured.push(if live.source == Source::LeftTrigger { Control::LT } else { Control::RT });
            }
            frame.menus.extend(live.state.menu(&live.mode, &live.settings, |name| {
                let id = live.inputs.iter().find(|id| layout.groups[id.0].inputs[id.1].name == name)?;
                let binding = layout.groups[id.0].inputs[id.1].activators.iter().flat_map(|a| &a.bindings).find(|b| b.output != Output::Unassigned)?;
                Some(if binding.label.is_empty() { binding.output.display_label() } else { binding.label.clone() })
            }));
        }
        let turned = self.turn(now);
        frame.mouse = std::array::from_fn(|i| frame.mouse[i] + turned[i]);
        self.put_cursor_back(&layout, &mut frame);
        if !layout.says_all() {
            pass(pad, &captured, self.rest, &mut frame.pad);
        }
        frame.pad.buttons |= (pad.buttons & button::GUIDE) as u16;
        frame
    }

    /// Camera turns that are under way, in pixels.
    fn turn(&mut self, now: Duration) -> [f32; 2] {
        let dots = self.live.iter().find_map(|l| l.settings.number("flickstick_rotation_sensitivity")).unwrap_or(analog::DOTS_PER_360);
        let mut sum = [0.0; 2];
        self.turns.retain_mut(|turn| {
            let part = turn.advance(now);
            sum = std::array::from_fn(|i| sum[i] + part[i] * dots / 360.0);
            !turn.done(now)
        });
        sum
    }

    /// `MOUSE_POSITION` with its last number set gives the pointer its old place when it ends.
    /// shortcut: the place is the middle of the screen, since the engine cannot see the pointer; pass it in when a game needs it.
    fn put_cursor_back(&mut self, layout: &Layout, frame: &mut Frame) {
        let on: Vec<_> = self.live.iter().flat_map(|l| l.inputs.iter().map(|id| (l.source, *id))).filter(|key| {
            let input = &layout.groups[key.1.0].inputs[key.1.1];
            self.machines.get(key).is_some_and(|m| m.on(input).any(|o| matches!(o, Output::Cursor(_, _, true))))
        }).collect();
        if self.cursor_back.iter().any(|key| !on.contains(key)) && frame.cursor.is_none() {
            frame.cursor = Some([0.5; 2]);
        }
        self.cursor_back = on;
    }

    /// (state, bound in the set in use) of a digital action of the game.
    pub fn digital(&self, action: &str) -> (bool, bool) {
        (self.native.contains(action), self.binds(action).next().is_some())
    }

    /// Where an action of the game sits in the set and the layers in use: the source and its input.
    fn binds<'a>(&'a self, action: &'a str) -> impl Iterator<Item = (Source, &'a str)> {
        self.live.iter().flat_map(move |live| live.inputs.iter().filter_map(move |id| {
            let input = &self.layout.groups[id.0].inputs[id.1];
            let named = |o: &Output| matches!(o, Output::Native(_, a) if a == action);
            input.activators.iter().flat_map(|a| &a.bindings).any(|b| named(&b.output)).then_some((live.source, input.name.as_str()))
        }))
    }

    /// The direction of an action of the game. Pointer motion is what came since the last call.
    pub fn analog(&mut self, action: &str) -> Option<Motion> {
        let mut motion = self.motions.get(action).copied()?;
        if let Some([x, y]) = self.moved.remove(action) {
            (motion.x, motion.y) = (x, y);
        }
        Some(motion)
    }

    /// The sources and inputs of an action in a set, for the button pictures of a game.
    pub fn origins(layout: &Layout, set: usize, action: &str, analog: bool) -> Vec<(Source, String)> {
        let groups = layout.sets.get(set).into_iter().flat_map(|s| &s.active).filter_map(|(s, g)| Some((*s, &layout.groups[layout.group_at(*g)?])));
        groups.flat_map(|(source, group)| {
            let whole = (analog && group.actions.iter().any(|a| a == action)).then(|| (source, String::new()));
            let named = |i: &&Input| i.activators.iter().flat_map(|a| &a.bindings).any(|b| matches!(&b.output, Output::Native(_, a) if a == action));
            whole.into_iter().chain(group.inputs.iter().filter(move |i| !analog && named(i)).map(move |i| (source, i.name.clone())))
        }).collect()
    }
}

impl Live {
    /// A layer with the same mode changes only what it names.
    fn overlay(&mut self, layout: &Layout, at: usize, group: &Group) {
        self.settings = self.settings.under(&group.settings);
        for (n, input) in group.inputs.iter().enumerate() {
            self.inputs.retain(|id| layout.groups[id.0].inputs[id.1].name != input.name);
            self.inputs.push((at, n));
        }
        if !group.actions.is_empty() {
            self.actions = group.actions.clone();
        }
    }

    /// An input with a button under it. A stick that is pushed over goes on in the new set, and so does what is always on.
    fn waits(&self, input: &str) -> bool {
        input != "always_on_action" && !(self.source.stick() || self.source.pad() || self.source == Source::Gyro) || input == "click"
    }
}

/// What a command holds while it lasts.
fn apply(output: &Output, level: f32, frame: &mut Frame, native: &mut BTreeSet<String>) {
    use Control::*;
    match output {
        Output::Key(vk) => {
            frame.held.insert(Key::Key(*vk));
        }
        Output::MouseButton(n) => {
            frame.held.insert(Key::Mouse(*n));
        }
        Output::Native(_, action) => {
            native.insert(action.clone());
        }
        Output::Pad(control) => {
            let (left, right) = (&mut frame.pad.left, &mut frame.pad.right);
            match control {
                LT => frame.pad.triggers[0] = frame.pad.triggers[0].max(level),
                RT => frame.pad.triggers[1] = frame.pad.triggers[1].max(level),
                LeftStickUp => left[1] += level,
                LeftStickDown => left[1] -= level,
                LeftStickLeft => left[0] -= level,
                LeftStickRight => left[0] += level,
                RightStickUp => right[1] += level,
                RightStickDown => right[1] -= level,
                RightStickLeft => right[0] -= level,
                RightStickRight => right[0] += level,
                button => frame.pad.buttons |= button.button(),
            }
            for stick in [&mut frame.pad.left, &mut frame.pad.right] {
                *stick = stick.map(|v| v.clamp(-1.0, 1.0));
            }
        }
        _ => {}
    }
}

fn stronger(old: [f32; 2], new: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| if new[i].abs() > old[i].abs() { new[i] } else { old[i] })
}

/// Add the parts of the controller that the layout says nothing about, with the player's own dead zones.
fn pass(pad: &Pad, captured: &[Control], rest: Rest, out: &mut Virtual) {
    use Control::*;
    let free = |c: Control| !captured.contains(&c);
    let held = Control::ALL.iter().filter(|c| c.button() != 0 && free(**c)).fold(0, |sum, c| sum | c.button());
    out.buttons |= pad.buttons as u16 & held;
    for (n, trigger) in [LT, RT].into_iter().enumerate() {
        if free(trigger) {
            out.triggers[n] = out.triggers[n].max(analog::beyond(pad.triggers[n], rest.trigger, 1.0));
        }
    }
    let (left, right) = (analog::rested(pad.left, rest.left), analog::rested(pad.right, rest.right));
    let half = |v: f32, plus: Control, minus: Control| if v > 0.0 && free(plus) || v < 0.0 && free(minus) { v } else { 0.0 };
    if free(LeftStick) {
        out.left = stronger(out.left, [half(left[0], LeftStickRight, LeftStickLeft), half(left[1], LeftStickUp, LeftStickDown)]);
    }
    if free(RightStick) {
        out.right = stronger(out.right, [half(right[0], RightStickRight, RightStickLeft), half(right[1], RightStickUp, RightStickDown)]);
    }
}

/// The bits of `gyro_ratchet_button_mask` in Steam's order, each with the way to read it.
fn bit(n: u32, pad: &Pad) -> bool {
    use button::*;
    let b = |mask: u32| pad.buttons & mask != 0;
    let tilted = |v: [f32; 2]| v[0].hypot(v[1]) > 0.25;
    match n {
        0 => pad.triggers[1] >= analog::FULL_PULL,
        1 => pad.triggers[0] >= analog::FULL_PULL,
        2 => b(0x0200),
        3 => b(0x0100),
        4 => b(0x8000),
        5 => b(0x2000),
        6 => b(0x4000),
        7 => b(0x1000),
        8 => b(1),
        9 => b(8),
        10 => b(4),
        11 => b(2),
        12 => b(0x20),
        13 => b(GUIDE),
        14 => b(0x10),
        15 => b(L5),
        16 => b(R5),
        17 => b(LEFT_PAD),
        18 => b(RIGHT_PAD),
        19 => pad.pads[0].is_some(),
        20 => pad.pads[1].is_some(),
        22 => b(0x40),
        24 => pad.triggers[1] > analog::SOFT_PULL,
        25 => pad.triggers[0] > analog::SOFT_PULL,
        26 => b(0x80),
        27 => pad.pads[2].is_some(),
        28 => b(CENTER_PAD),
        29 => b(CAPTURE),
        30 => tilted(pad.left),
        31 => tilted(pad.right),
        41 => b(L4),
        42 => b(R4),
        _ => false,
    }
}

/// The bits that [`bit`] can read. Sensors in the grips and the caps of the sticks (44 to 47) and buttons 32 to 39 have no reader yet.
pub(super) const KNOWN_BITS: u64 = 0x1f_ffff & !(1 << 21) | 1 << 22 | 0xff << 24 | 1 << 41 | 1 << 42;

/// `chord_button` counts the buttons in an order of its own.
pub fn chord_bit(n: u32) -> Option<u32> {
    Some(match n {
        1 => 3,
        2 => 2,
        3 => 15,
        4 => 16,
        5 => 1,
        6 => 0,
        7 => 25,
        8 => 24,
        9 => 22,
        10 => 7,
        11 => 5,
        12 => 6,
        13 => 4,
        14 => 12,
        15 => 14,
        16 => 19,
        17 => 20,
        18 => 17,
        19 => 18,
        20 => 26,
        28 => 8,
        29 => 11,
        30 => 10,
        31 => 9,
        _ => return None,
    })
}

/// `gyro_button` counts them in another one.
pub fn gyro_bit(n: u32) -> Option<u32> {
    Some(match n {
        1 => 20,
        2 => 19,
        3 => 18,
        4 => 17,
        5 => 2,
        6 => 3,
        7 => 16,
        8 => 15,
        9 => 0,
        10 => 1,
        11 => 24,
        12 => 25,
        13 => 7,
        14 => 5,
        15 => 6,
        16 => 4,
        17 => 22,
        18 => 26,
        19 => 29,
        20 => 27,
        24 => 42,
        25 => 41,
        26 => 12,
        27 => 14,
        28 => 8,
        29 => 11,
        30 => 10,
        31 => 9,
        32 => 30,
        33 => 31,
        _ => return None,
    })
}

/// Are the buttons of a setting down: any of them, or all where the layout asks for all?
/// `None` when the setting names no button.
fn mask_down(settings: &Settings, pad: &Pad) -> Option<bool> {
    let mask = settings.mask("gyro_ratchet_button_mask");
    if mask == 0 {
        return None;
    }
    let mut bits = (0..64).filter(|n| mask >> n & 1 == 1);
    Some(if settings.on("gyro_ratchet_button_requireany_or_all", false) { bits.all(|n| bit(n, pad)) } else { bits.any(|n| bit(n, pad)) })
}

fn chorded(settings: &Settings, pad: &Pad) -> bool {
    let single = || settings.number("chord_button").and_then(|n| chord_bit(n as u32)).is_some_and(|n| bit(n, pad));
    mask_down(settings, pad).unwrap_or_else(single)
}
