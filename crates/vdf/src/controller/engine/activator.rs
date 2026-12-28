//! When a press of an input makes its activators act. Every press becomes a
//! window of time; delays, toggles and repeats change windows, so the moment
//! at which the controller is read does not matter.

use super::super::layout::{Activator, ActivatorKind, Input, Settings};
use super::super::{Control, Output};
use std::time::Duration;

/// How long a press lasts that has no end of its own: a start press, a release press, or a
/// tap that is known as one only after the finger is gone. Steam gives no number; three
/// pictures at 60 a second are enough for a game to see it.
pub(super) const TAP: Duration = Duration::from_millis(50);
/// Times of a layout that names none, as players measured them in Steam.
const LONG_PRESS: f32 = 450.0;
const DOUBLE_TAP: f32 = 190.0;
/// Milliseconds from one repeat to the next. Steam writes this number itself.
const REPEAT: f32 = 99.0;

/// `activator_output_axis` in Steam's order.
const AXES: [Output; 10] = [
    Output::Pad(Control::LT), Output::Pad(Control::RT),
    Output::Pad(Control::LeftStickRight), Output::Pad(Control::LeftStickLeft), Output::Pad(Control::LeftStickUp), Output::Pad(Control::LeftStickDown),
    Output::Pad(Control::RightStickRight), Output::Pad(Control::RightStickLeft), Output::Pad(Control::RightStickUp), Output::Pad(Control::RightStickDown),
];

/// An input as the controller has it now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Reading {
    pub pressed: bool,
    /// How far, 0 to 1.
    pub level: f32,
    /// Short presses since the last step, for a wheel or a swipe.
    pub taps: u32,
}

impl From<bool> for Reading {
    fn from(pressed: bool) -> Self {
        Self { pressed, level: f32::from(pressed), taps: 0 }
    }
}

struct Window {
    start: Duration,
    end: Option<Duration>,
    /// The repeat that was sent last. A window is always sent once, however short it was.
    sent: Option<u32>,
}

#[derive(Default)]
struct Act {
    windows: Vec<Window>,
    toggled: bool,
    /// The press in progress opened a window.
    open: bool,
    /// Nothing more comes from the press in progress.
    spent: bool,
    /// Waits for the moment at which the press counts as a tap.
    tapped: bool,
    /// For an activator with a threshold of its own.
    down: bool,
    presses: usize,
    /// Which press is on, and which was in the step before.
    on: Option<usize>,
    before: Option<usize>,
    began: u32,
}

#[derive(Default)]
pub(super) struct Machine {
    down: bool,
    blocked: bool,
    only_holds: bool,
    since: Duration,
    /// The press before this one, while it can still become a double press.
    prior: Option<Duration>,
    double: bool,
    /// A long, double or chorded press acted, so what can be interrupted stays quiet.
    fired: bool,
    tap_at: Option<Duration>,
    level: f32,
    acts: Vec<Act>,
}

pub(super) struct Active<'a> {
    pub outputs: Vec<&'a Output>,
    pub level: f32,
    /// How many presses began in this step.
    pub began: u32,
    pub haptic: Option<f32>,
}

fn time(settings: &Settings, key: &str, usual: f32) -> Duration {
    Duration::from_micros((settings.or(key, usual).clamp(0.0, 60_000.0) * 1000.0) as u64)
}

impl Activator {
    fn time(&self, key: &str, usual: f32) -> Duration {
        time(&self.settings, key, usual)
    }

    /// Can another activator of the input stop this one? Steam's editor says yes for a plain press and a chord.
    fn yields(&self) -> bool {
        self.settings.on("interruptable", matches!(self.kind, ActivatorKind::Full | ActivatorKind::Chord))
    }

    /// Reads the input by itself instead of by its presses.
    fn own_edge(&self) -> bool {
        match self.kind {
            ActivatorKind::Analog => true,
            ActivatorKind::Soft => self.settings.number("activation_threshold").is_some() || self.settings.on("edge_binding_invert", false),
            ActivatorKind::Chord => self.settings.on("edge_binding_invert", false),
            _ => false,
        }
    }

    fn plain(&self) -> bool {
        !self.own_edge() && matches!(self.kind, ActivatorKind::Full | ActivatorKind::Soft | ActivatorKind::Chord)
    }

    /// The range of an analog activator, scaled to 0 to 1.
    fn range(&self, level: f32) -> f32 {
        let (from, to) = (self.settings.or("deadzone_inner_radius", 0.0) / 32767.0, self.settings.or("deadzone_outer_radius", 32767.0) / 32767.0);
        ((level - from) / (to - from).max(0.01)).clamp(0.0, 1.0)
    }

    fn outputs(&self, press: usize) -> Vec<&Output> {
        // The commands of an analog activator are not used: without the setting it is the first axis, as Steam's editor shows.
        if self.kind == ActivatorKind::Analog && let Some(axis) = AXES.get(self.settings.or("activator_output_axis", 0.0) as usize) {
            return vec![axis];
        }
        let all = self.bindings.iter().map(|b| &b.output);
        if self.settings.on("cycle", false) && !self.bindings.is_empty() { all.skip(press % self.bindings.len()).take(1).collect() } else { all.collect() }
    }
}

impl Act {
    fn open(&mut self, act: &Activator, at: Duration) {
        self.open = true;
        let start = at + act.time("delay_start", 0.0);
        if act.settings.on("toggle", false) {
            self.toggled = !self.toggled;
            if !self.toggled {
                self.end(act, at);
                return;
            }
        }
        self.windows.push(Window { start, end: None, sent: None });
    }

    fn close(&mut self, act: &Activator, at: Duration) {
        self.open = false;
        if !act.settings.on("toggle", false) {
            self.end(act, at);
        }
    }

    fn end(&mut self, act: &Activator, at: Duration) {
        let end = at + act.time("delay_start", 0.0) + act.time("delay_end", 0.0);
        for window in self.windows.iter_mut().filter(|w| w.end.is_none()) {
            window.end = Some(end);
        }
    }

    fn pulse(&mut self, act: &Activator, at: Duration) {
        self.open(act, at);
        self.close(act, at + TAP);
    }

    /// Work out what is on at this moment.
    fn settle(&mut self, act: &Activator, group: &Settings, now: Duration) {
        self.before = self.on.take();
        self.began = 0;
        let by_group = act.kind == ActivatorKind::Full && group.on("hold_repeats", false);
        let repeats = act.settings.on("hold_repeats", by_group);
        let usual = if by_group { group.or("hold_repeat_inverval", REPEAT) } else { REPEAT };
        let period = act.time("repeat_rate", usual).max(Duration::from_millis(2));
        for window in self.windows.iter_mut().filter(|w| w.start <= now) {
            let running = window.end.is_none_or(|end| now < end);
            let age = now - window.start;
            let (n, high) = if repeats { ((age.as_micros() / period.as_micros()) as u32, age.as_micros() % period.as_micros() < period.as_micros() / 2) } else { (0, true) };
            if window.sent.is_none() || running && window.sent != Some(n) {
                window.sent = Some(n);
                self.presses += 1;
                self.began += 1;
                self.on = Some(self.presses - 1);
            } else if running && high {
                self.on = self.on.or(Some(self.presses - 1));
            }
        }
        self.windows.retain(|w| w.sent.is_none() || w.end.is_none_or(|end| now < end));
    }
}

impl Machine {
    /// `blocked`: the button is down already and does nothing until it comes up.
    pub fn new(blocked: bool) -> Self {
        Self { blocked, ..Self::default() }
    }

    pub fn step(&mut self, input: &Input, group: &Settings, now: Duration, reading: Reading, chord: &dyn Fn(&Settings) -> bool) {
        self.acts.resize_with(input.activators.len(), Act::default);
        self.level = reading.level;
        self.blocked &= reading.pressed;
        let reading = if self.blocked { Reading::default() } else { reading };
        self.due(input, now);
        for _ in 0..reading.taps {
            self.pulse(input, now);
        }
        match (reading.pressed, self.down) {
            (true, false) => self.press(input, now, chord),
            (false, true) => self.lift(input, now, chord),
            _ => {}
        }
        if self.down {
            self.hold(input, now, chord);
        }
        for (act, state) in input.activators.iter().zip(&mut self.acts).filter(|(act, _)| act.own_edge()) {
            let invert = act.settings.on("edge_binding_invert", false);
            let down = match act.kind {
                ActivatorKind::Analog => act.range(reading.level) > 0.0,
                ActivatorKind::Chord => !reading.pressed && !chord(&act.settings),
                _ => (reading.level * 32767.0 >= act.settings.or("activation_threshold", 1.0).max(1.0)) != invert,
            };
            let down = down && !self.blocked;
            match (down, state.down) {
                (true, false) => {
                    self.only_holds = false;
                    state.open(act, now);
                }
                (false, true) => state.close(act, now),
                _ => {}
            }
            state.down = down;
        }
        self.settle(input, group, now);
    }

    fn settle(&mut self, input: &Input, group: &Settings, now: Duration) {
        for (act, state) in input.activators.iter().zip(&mut self.acts) {
            state.settle(act, group, now);
        }
    }

    /// One short press at this moment.
    pub fn tap(&mut self, input: &Input, group: &Settings, now: Duration) {
        self.acts.resize_with(input.activators.len(), Act::default);
        self.pulse(input, now);
        self.settle(input, group, now);
    }

    fn pulse(&mut self, input: &Input, now: Duration) {
        self.only_holds = false;
        let short = |act: &Activator| act.plain() || matches!(act.kind, ActivatorKind::Start | ActivatorKind::Release);
        for (act, state) in input.activators.iter().zip(&mut self.acts).filter(|(act, _)| short(act)) {
            state.pulse(act, now);
        }
    }

    /// (longest wait for a second press, shortest long press) among the activators of the input.
    fn waits(input: &Input) -> (Option<Duration>, Option<Duration>) {
        let of = |kind| input.activators.iter().filter(move |a| a.kind == kind);
        (of(ActivatorKind::Double).map(|a| a.time("double_tap_time", DOUBLE_TAP)).max(), of(ActivatorKind::Long).map(|a| a.time("long_press_time", LONG_PRESS)).min())
    }

    /// A tap whose time to become a double press ran out.
    fn due(&mut self, input: &Input, now: Duration) {
        let Some(at) = self.tap_at.filter(|at| *at <= now) else { return };
        self.tap_at = None;
        for (act, state) in input.activators.iter().zip(&mut self.acts) {
            if std::mem::take(&mut state.tapped) {
                state.pulse(act, at);
            }
        }
    }

    fn press(&mut self, input: &Input, now: Duration, chord: &dyn Fn(&Settings) -> bool) {
        let (second, long) = Self::waits(input);
        self.only_holds = false;
        self.double = second.is_some_and(|wait| self.prior.is_some_and(|prior| now - prior < wait));
        self.prior = (!self.double).then_some(now);
        self.down = true;
        self.since = now;
        self.fired = self.double;
        self.tap_at = None;
        let chorded = input.activators.iter().any(|a| a.kind == ActivatorKind::Chord && !a.own_edge() && chord(&a.settings));
        for (act, state) in input.activators.iter().zip(&mut self.acts) {
            (state.open, state.spent, state.tapped) = (false, false, false);
            match act.kind {
                ActivatorKind::Start => state.pulse(act, now),
                ActivatorKind::Double if self.double => state.open(act, now),
                _ if !act.plain() => {}
                _ if act.yields() && (self.double || chorded && act.kind != ActivatorKind::Chord) => state.spent = true,
                _ if act.yields() && (second.is_some() || long.is_some()) => {}
                ActivatorKind::Chord if !chord(&act.settings) => {}
                _ => state.open(act, now),
            }
        }
        self.fired |= chorded;
    }

    fn hold(&mut self, input: &Input, now: Duration, chord: &dyn Fn(&Settings) -> bool) {
        let (second, long) = Self::waits(input);
        // With nothing but a double press to wait for, the wait ends while the button is still down.
        let from = second.map_or(self.since, |wait| self.since + wait);
        for (act, state) in input.activators.iter().zip(&mut self.acts) {
            match act.kind {
                ActivatorKind::Long if !self.double && !state.open && !state.spent => {
                    let at = self.since + act.time("long_press_time", LONG_PRESS);
                    if now >= at {
                        state.open(act, at);
                        state.spent = true;
                        self.fired = true;
                    }
                }
                _ if !act.plain() => {}
                ActivatorKind::Chord if state.open => {
                    if !chord(&act.settings) {
                        state.close(act, now);
                    }
                }
                ActivatorKind::Chord if state.spent || !chord(&act.settings) => {}
                _ if state.open || state.spent => {}
                kind => {
                    let waits = act.yields() && (long.is_some() || now < from);
                    if !waits {
                        // The chord came after the button: it starts now, not when the button did.
                        state.open(act, if kind == ActivatorKind::Chord { now } else { from });
                        self.fired |= kind == ActivatorKind::Chord;
                    }
                }
            }
        }
    }

    fn lift(&mut self, input: &Input, now: Duration, chord: &dyn Fn(&Settings) -> bool) {
        let (second, _) = Self::waits(input);
        self.down = false;
        let at = second.map_or(now, |wait| self.since + wait).max(now);
        for (act, state) in input.activators.iter().zip(&mut self.acts) {
            if state.open && !act.own_edge() && !matches!(act.kind, ActivatorKind::Start | ActivatorKind::Release) {
                state.close(act, now);
                continue;
            }
            let taps = match act.kind {
                ActivatorKind::Release if !act.yields() => {
                    state.pulse(act, now);
                    false
                }
                ActivatorKind::Release => !self.fired,
                ActivatorKind::Chord if !chord(&act.settings) => false,
                _ => act.plain() && act.yields() && !state.spent && !self.fired,
            };
            if taps && at <= now {
                state.pulse(act, now);
            } else if taps {
                state.tapped = true;
                self.tap_at = Some(at);
            }
        }
    }

    pub fn active<'a>(&'a self, input: &'a Input) -> impl Iterator<Item = Active<'a>> {
        input.activators.iter().zip(&self.acts).filter(|_| !self.only_holds).filter_map(|(act, state)| {
            let level = if act.kind == ActivatorKind::Analog { act.range(self.level) } else { 1.0 };
            Some(Active { outputs: act.outputs(state.on?), level, began: state.began, haptic: act.settings.number("haptic_intensity") })
        })
    }

    /// Commands that began (true) or ended (false) in this step.
    pub fn changes<'a>(&'a self, input: &'a Input) -> impl Iterator<Item = (bool, &'a Output)> {
        input.activators.iter().zip(&self.acts).flat_map(move |(act, state)| {
            let ended = state.before.filter(|_| state.on != state.before).into_iter().flat_map(|n| act.outputs(n)).map(|o| (false, o));
            let began = state.on.filter(|_| state.began > 0 && !self.only_holds).into_iter().flat_map(|n| act.outputs(n)).map(|o| (true, o));
            ended.chain(began)
        })
    }

    pub fn on<'a>(&'a self, input: &'a Input) -> impl Iterator<Item = &'a Output> {
        input.activators.iter().zip(&self.acts).filter_map(|(act, state)| Some(act.outputs(state.on?))).flatten()
    }

    /// Does the button hold a layer or a mode shift right now?
    pub fn holds(&self, input: &Input) -> bool {
        self.on(input).any(|o| matches!(o, Output::HoldLayer(_) | Output::Shift(..)))
    }

    /// The input means something else now. What the button holds goes on until it comes up; the next press is a new one.
    pub fn keep_holds(&mut self) {
        self.only_holds = true;
    }
}
