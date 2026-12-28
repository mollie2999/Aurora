//! Sticks, trackpads, triggers and the gyro: what a mode makes of them.
//!
//! Radii in a file are 32767ths. Steam's editor shows the other numbers in
//! units of its own with a range beside them; the numbers in files fit those
//! ranges only as tenths (speeds that push a stick, per cent of the stick,
//! the mix of both axes) or hundredths (gyro sensitivity, the slow gyro
//! speeds, the power of a curve). Where Steam gives no number at all (pixels
//! for a full stick or a swipe, the shape of a named curve) the constant here
//! is Aurora's own and says so.

use super::super::layout::{Mode, Settings, Source};
use super::activator::Reading;
use super::{Menu, Output, Pad, Rest, bit, button, gyro_bit, mask_down};
use std::time::Duration;

/// A trigger counts as pulled through from here. Xbox triggers have no switch at the end.
pub(super) const FULL_PULL: f32 = 0.85;
/// Where the soft pull begins without a number in the layout.
pub(super) const SOFT_PULL: f32 = 0.18;
/// Pixels for a full turn of the camera, until the player sets it for a game.
pub(super) const DOTS_PER_360: f32 = 4000.0;
/// Pixels a second of a stick that is pushed over, at 100 %. Aurora's own.
const STICK_SPEED: f32 = 1500.0;
/// Pixels for a finger that crosses half a trackpad, at 100 %. Aurora's own.
const PAD_SPEED: f32 = 500.0;
/// Radii as Steam's editor starts with them.
const DPAD_REST: f32 = 0.3;
const OUTER_RING: f32 = 25000.0 / 32767.0;
/// A stick this far over touches a menu or a wheel.
const TOUCH: f32 = 0.3;
/// A flick turns the camera over this time.
const FLICK: Duration = Duration::from_millis(100);
/// Trackpad widths a second, and degrees a second, that push the stick of `mouse_joystick` all the way. Aurora's own.
const PAD_FULL: f32 = 6.0;
const GYRO_FULL: f32 = 180.0;

impl Mode {
    /// Steam's `EInputSourceMode`.
    pub(super) fn steam(&self) -> i32 {
        match self {
            Mode::Dpad => 1,
            Mode::FourButtons => 3,
            Mode::AbsoluteMouse | Mode::GyroToMouse | Mode::FlickStick => 4,
            Mode::JoystickMove | Mode::GyroToJoystick | Mode::GyroToDeflection | Mode::Directions => 6,
            Mode::JoystickMouse => 7,
            Mode::JoystickCamera => 8,
            Mode::ScrollWheel | Mode::Swipe => 9,
            Mode::Trigger => 10,
            Mode::TouchMenu => 11,
            Mode::MouseJoystick => 12,
            Mode::MouseRegion => 13,
            Mode::RadialMenu => 14,
            Mode::SingleButton => 15,
            Mode::Switches => 16,
            Mode::Disabled | Mode::Other(_) => 0,
        }
    }

    /// Does the whole source move something, beside its single inputs?
    pub(super) fn moves(&self) -> bool {
        !matches!(self, Mode::Directions | Mode::Dpad | Mode::FourButtons | Mode::SingleButton | Mode::Switches | Mode::Trigger | Mode::Disabled | Mode::Other(_))
    }

    pub(super) fn moves_pointer(&self) -> bool {
        matches!(self, Mode::AbsoluteMouse | Mode::GyroToMouse | Mode::FlickStick | Mode::JoystickMouse | Mode::JoystickCamera)
    }
}

/// A turn of the camera that takes its time.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Turn {
    start: Duration,
    over: Duration,
    /// Degrees to the right and down.
    degrees: [f32; 2],
    sent: f32,
}

impl Turn {
    pub fn of(output: &Output, now: Duration) -> Vec<Self> {
        let turn = |start, over, degrees| Self { start, over, degrees, sent: 0.0 };
        let ms = |n: u32| Duration::from_millis(u64::from(n.min(60_000)));
        match *output {
            Output::Turn(degrees, over) => vec![turn(now, ms(over), [degrees as f32, 0.0])],
            Output::Horizon(down, wait, up) => vec![turn(now, Duration::ZERO, [0.0, down as f32]), turn(now + ms(wait), Duration::ZERO, [0.0, -(up as f32)])],
            _ => Vec::new(),
        }
    }

    pub fn advance(&mut self, now: Duration) -> [f32; 2] {
        let done = if now < self.start {
            0.0
        } else if self.over.is_zero() {
            1.0
        } else {
            ((now - self.start).as_secs_f32() / self.over.as_secs_f32()).min(1.0)
        };
        let part = done - std::mem::replace(&mut self.sent, done);
        self.degrees.map(|d| d * part)
    }

    pub fn done(&self, now: Duration) -> bool {
        now >= self.start + self.over && self.sent >= 1.0
    }
}

/// What the source as a whole gives.
#[derive(Default)]
pub(super) struct Out {
    /// (right stick, its place)
    pub pad: Option<(bool, [f32; 2])>,
    pub trigger: Option<(bool, f32)>,
    /// Pixels to the right and down.
    pub mouse: [f32; 2],
    pub cursor: Option<[f32; 2]>,
    /// For an action of the game: up is positive.
    pub raw: [f32; 2],
}

#[derive(Default)]
pub(super) struct State {
    /// Items of a menu, counted by the engine.
    pub items: usize,
    at: [f32; 2],
    touched: bool,
    clicked: bool,
    last: Option<[f32; 2]>,
    delta: [f32; 2],
    /// Speed of the ball that a finger left rolling, in half pads a second.
    glide: [f32; 2],
    /// Notches of a wheel or swipes in this step: right or forward, left or back, up, down.
    notches: [u32; 4],
    path: [f32; 2],
    gyro_down: bool,
    gyro_on: bool,
    /// Degrees a second to the right and up.
    rate: [f32; 2],
    /// Degrees since the gyro came on.
    lean: [f32; 2],
    up: Option<[f32; 3]>,
    pull: Pull,
    turn: Option<Turn>,
    sweep: f32,
    selected: Option<usize>,
    fired: Option<usize>,
    pulse: f32,
}

/// The two stages of a trigger.
#[derive(Default)]
struct Pull {
    soft: bool,
    full: bool,
    since: Option<Duration>,
    /// The pull went through before the soft stage had its time.
    hip: bool,
    turned: f32,
}

fn length(v: [f32; 2]) -> f32 {
    v[0].hypot(v[1])
}

fn rotated([x, y]: [f32; 2], degrees: f32) -> [f32; 2] {
    if degrees == 0.0 {
        return [x, y];
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    [x * cos + y * sin, y * cos - x * sin]
}

/// Degrees from straight up, clockwise, -180 to 180.
fn heading(v: [f32; 2]) -> f32 {
    v[0].atan2(v[1]).to_degrees()
}

/// The shorter way from one heading to another.
fn between(from: f32, to: f32) -> f32 {
    (to - from + 540.0).rem_euclid(360.0) - 180.0
}

fn vector(up: bool, down: bool, left: bool, right: bool) -> [f32; 2] {
    let axis = |plus: bool, minus: bool| f32::from(i8::from(plus) - i8::from(minus));
    [axis(right, left), axis(up, down)]
}

fn physical(source: Source, pad: &Pad) -> Option<[bool; 4]> {
    let b = |mask: u32| pad.buttons & mask != 0;
    match source {
        Source::Dpad => Some([b(1), b(8), b(2), b(4)]),
        Source::Diamond => Some([b(0x8000), b(0x2000), b(0x1000), b(0x4000)]),
        _ => None,
    }
}

/// `curve_exponent`. Linear and the custom value are Steam's, the four names between them have no number there.
fn curve(settings: &Settings, v: f32) -> f32 {
    let exponent = match settings.or("curve_exponent", 0.0) as i32 {
        1 => 0.6,
        2 => 1.5,
        3 => 2.0,
        4 => 4.0,
        5 => (settings.or("custom_curve_exponent", 100.0) / 100.0).clamp(0.05, 20.0),
        _ => return v,
    };
    v.powf(exponent)
}

fn scales(settings: &Settings) -> [f32; 2] {
    let sign = |key| if settings.on(key, false) { -1.0 } else { 1.0 };
    [sign("invert_x") * settings.or("sensitivity_horiz_scale", 100.0) / 100.0, sign("invert_y") * settings.or("sensitivity_vert_scale", 100.0) / 100.0]
}

/// Where a dead zone comes from: 0 none, 1 the controller, 2 the layout. A file that says nothing leaves it to the controller.
fn deadzone_type(settings: &Settings) -> i32 {
    let own = settings.number("deadzone_inner_radius").is_some() || settings.number("deadzone_outer_radius").is_some();
    settings.or("deadzone_enable_type", if own { 2.0 } else { 1.0 }) as i32
}

/// What is left of a way after its dead zone, 0 to 1.
pub(super) fn beyond(v: f32, from: f32, to: f32) -> f32 {
    if v <= from { 0.0 } else { ((v - from) / (to - from).max(0.01)).min(1.0) }
}

/// A stick with the dead zone of the player, for a layout that leaves it alone.
pub(super) fn rested(at: [f32; 2], rest: f32) -> [f32; 2] {
    let away = length(at);
    if rest > 0.0 && away > 0.0 { at.map(|v| v / away * beyond(away, rest, 1.0)) } else { at }
}

/// The stick that a part pushes when the layout names none.
fn right_stick(source: Source, mode: &Mode) -> bool {
    source.right() || matches!(mode, Mode::GyroToJoystick | Mode::MouseJoystick | Mode::JoystickCamera)
}

/// The settings of a group with those that follow from its part and its mode where the file leaves them out.
pub fn complete(source: Source, mode: &Mode, settings: &Settings) -> Settings {
    let usual = Settings(vec![
        ("output_joystick".into(), u8::from(right_stick(source, mode)).to_string()),
        ("deadzone_enable_type".into(), deadzone_type(settings).to_string()),
    ]);
    usual.under(settings)
}

/// How long a pull has to go through the soft stage for the full one to come alone.
fn hip_fire(style: i32) -> Option<Duration> {
    let ms = match style {
        2 => 75,
        3 | 5 => 150,
        4 => 250,
        _ => return None,
    };
    Some(Duration::from_millis(ms))
}

impl Pull {
    fn read(&mut self, settings: &Settings, now: Duration, v: f32) {
        let from = settings.number("edge_binding_radius").map_or(SOFT_PULL, |n| n / 32767.0);
        let style = settings.or("adaptive_threshold", 0.0) as i32;
        let (deep, through) = (v > from, v >= FULL_PULL);
        if !deep {
            *self = Self::default();
            return;
        }
        let since = *self.since.get_or_insert(now);
        if style == 1 {
            // A hair trigger lets go as soon as the finger does, and fires again on the way in.
            const HAIR: f32 = 0.04;
            if self.turned == 0.0 {
                (self.soft, self.turned) = (true, v);
            } else if self.soft && v < self.turned - HAIR || !self.soft && v > self.turned + HAIR {
                (self.soft, self.turned) = (!self.soft, v);
            } else {
                self.turned = if self.soft { self.turned.max(v) } else { self.turned.min(v) };
            }
            self.full = through;
            return;
        }
        match hip_fire(style) {
            Some(wait) if !self.soft => {
                self.hip |= through && now - since < wait;
                self.soft = !self.hip && now - since >= wait;
                self.full = through && self.hip;
            }
            Some(_) => self.full = through && style != 5,
            None => (self.soft, self.full) = (true, through),
        }
    }
}

impl State {
    pub fn read(&mut self, source: Source, mode: &Mode, settings: &Settings, now: Duration, dt: f32, pad: &Pad) {
        let b = |mask: u32| pad.buttons & mask != 0;
        let finger = |n: usize| pad.pads[n];
        let (at, clicked) = match source {
            Source::LeftStick => (Some(pad.left), b(0x40)),
            Source::RightStick => (Some(pad.right), b(0x80)),
            Source::LeftPad => (finger(0), b(button::LEFT_PAD)),
            Source::RightPad => (finger(1), b(button::RIGHT_PAD)),
            Source::CenterPad => (finger(2), b(button::CENTER_PAD)),
            Source::Dpad | Source::Diamond => {
                let [up, right, down, left] = physical(source, pad).unwrap_or_default();
                (Some(vector(up, down, left, right)), up || right || down || left)
            }
            _ => (None, false),
        };
        let was = (self.touched, self.clicked, self.selected);
        self.clicked = clicked;
        self.touched = if source.pad() { at.is_some() } else { at.is_some_and(|v| length(v) > TOUCH) };
        self.at = rotated(at.unwrap_or_default(), settings.or("rotation", 0.0));
        let before = std::mem::replace(&mut self.last, at.map(|_| self.at));
        self.delta = match (self.last, before) {
            (Some(new), Some(old)) => [new[0] - old[0], new[1] - old[1]],
            _ => [0.0; 2],
        };
        match source {
            Source::LeftTrigger => self.pull.read(settings, now, pad.triggers[0]),
            Source::RightTrigger => self.pull.read(settings, now, pad.triggers[1]),
            Source::Gyro => self.gyro(mode, settings, dt, pad),
            _ => {}
        }
        match mode {
            Mode::AbsoluteMouse if source.pad() => self.ball(settings, dt),
            Mode::ScrollWheel => self.wheel(settings, was.0),
            Mode::Swipe => self.swipe(settings),
            Mode::RadialMenu | Mode::TouchMenu => self.choose(mode, settings, was),
            Mode::Dpad if settings.or("layout", 1.0) as i32 == 2 => self.pulse = now.as_secs_f64().rem_euclid(3600.0) as f32,
            Mode::FlickStick => self.flick(source, settings, now),
            _ => {}
        }
    }

    /// A trackpad ball: it rolls on after the finger left.
    fn ball(&mut self, settings: &Settings, dt: f32) {
        if self.touched {
            // Between two reports of the pad the finger seems to stand still; the speed is smoothed over them.
            let keep = (-dt / 0.03).exp();
            let speed = if dt > 0.0 { self.delta.map(|d| d / dt) } else { self.glide };
            self.glide = std::array::from_fn(|i| self.glide[i] * keep + speed[i] * (1.0 - keep));
        } else if settings.on("trackball", true) && length(self.glide) > 0.05 {
            // Off, low, medium, high, none: how fast it slows down.
            let slows = match settings.or("friction", 2.0) as i32 {
                0 => return self.glide = [0.0; 2],
                1 => 1.5,
                3 => 6.0,
                4 => 0.0,
                _ => 3.0,
            };
            self.delta = self.glide.map(|v| v * dt);
            self.glide = self.glide.map(|v| v * (-slows * dt).exp());
        } else {
            self.glide = [0.0; 2];
        }
    }

    fn wheel(&mut self, settings: &Settings, was_touched: bool) {
        self.notches = [0; 4];
        if !self.touched || !was_touched {
            self.path = [0.0; 2];
            return;
        }
        // `scroll_angle` is the sensitivity on a scale of 180: the more, the less of a turn a notch takes.
        let step = (180.0 - settings.or("scroll_angle", 90.0)).clamp(5.0, 180.0);
        let before = [self.at[0] - self.delta[0], self.at[1] - self.delta[1]];
        self.path[0] += match settings.or("scroll_type", 0.0) as i32 {
            1 => self.delta[0] * 180.0,
            2 => -self.delta[1] * 180.0,
            _ if length(self.at).min(length(before)) > TOUCH / 2.0 => between(heading(before), heading(self.at)),
            _ => 0.0,
        } * if settings.on("scroll_invert", false) { -1.0 } else { 1.0 };
        let notches = (self.path[0] / step).trunc();
        self.path[0] -= notches * step;
        self.notches[usize::from(notches < 0.0)] = notches.abs().min(20.0) as u32;
    }

    fn swipe(&mut self, settings: &Settings) {
        self.notches = [0; 4];
        if !self.touched {
            self.path = [0.0; 2];
            return;
        }
        let step = 0.35 / (settings.or("sensitivity", 100.0) / 100.0).clamp(0.05, 20.0);
        for axis in 0..2 {
            self.path[axis] += self.delta[axis];
            let notches = (self.path[axis] / step).trunc();
            self.path[axis] -= notches * step;
            self.notches[axis * 2 + usize::from(notches < 0.0)] = notches.abs().min(20.0) as u32;
        }
    }

    fn choose(&mut self, mode: &Mode, settings: &Settings, was: (bool, bool, Option<usize>)) {
        self.selected = self.touched.then(|| item(mode, settings, self.items, self.at)).flatten();
        self.fired = match settings.or("touchmenu_button_fire_type", 0.0) as i32 {
            1 if was.1 && !self.clicked => self.selected.or(was.2),
            2 if was.0 && !self.touched => was.2,
            _ => None,
        };
    }

    fn flick(&mut self, source: Source, settings: &Settings, now: Duration) {
        self.sweep = 0.0;
        if !source.stick() && !source.pad() {
            return;
        }
        // The radii of this mode are per cent.
        let from = settings.or("deadzone_inner_radius", 75.0).clamp(1.0, 99.0) / 100.0;
        let out = length(self.at) >= from;
        let facing = heading(self.at);
        let old = std::mem::replace(&mut self.path, [f32::from(out), facing]);
        if out && old[0] == 0.0 {
            let snap = match settings.or("flickstick_snap_mode", 0.0) as i32 {
                1 => 180.0,
                2 => 90.0,
                3 => 60.0,
                4 => 45.0,
                5 if facing.abs() <= settings.or("flickstick_forward_deadzone_angle", 0.0) => 360.0,
                _ => 0.0,
            };
            let turn = if snap > 0.0 { (facing / snap).round() * snap } else { facing };
            self.turn = Some(Turn { start: now, over: FLICK, degrees: [turn, 0.0], sent: 0.0 });
        } else if out {
            self.sweep = between(old[1], facing) * settings.or("flickstick_sweep_sensitivity", 10.0) / 10.0;
        }
        if let Some(turn) = &mut self.turn {
            self.sweep += turn.advance(now)[0];
            if turn.done(now) {
                self.turn = None;
            }
        }
    }

    fn gyro(&mut self, mode: &Mode, settings: &Settings, dt: f32, pad: &Pad) {
        let down = mask_down(settings, pad).or_else(|| match settings.or("gyro_button", 0.0) as u32 {
            0 => None,
            // A button that Aurora does not know is never down: a gyro that is always on would turn the camera.
            n => Some(gyro_bit(n).is_some_and(|n| bit(n, pad))),
        });
        let was = self.gyro_on;
        self.gyro_on = match (down, settings.or("gyro_button_invert", 1.0) as i32) {
            (None, _) => true,
            (Some(down), 0) => !down,
            (Some(down), 2) => was != (down && !self.gyro_down),
            (Some(down), _) => down,
        };
        self.gyro_down = down.unwrap_or(false);
        let Some([pitch, yaw, roll]) = pad.gyro.filter(|_| self.gyro_on) else {
            self.rate = [0.0; 2];
            self.lean = [0.0; 2];
            return;
        };
        if let Some(accel) = pad.accel {
            let size = accel.iter().map(|a| a * a).sum::<f32>().sqrt();
            if size > 0.1 {
                let new = accel.map(|a| a / size);
                // The hand shakes the reading; the ground does not move.
                self.up = Some(self.up.map_or(new, |old| std::array::from_fn(|i| old[i] * 0.98 + new[i] * 0.02)));
            }
        }
        let [gx, gy, gz] = self.up.unwrap_or([0.0, 1.0, 0.0]);
        let part = f32::from(settings.on("gyro_roll_scale", true));
        let old_modes = matches!(mode, Mode::AbsoluteMouse | Mode::MouseJoystick);
        let style = if old_modes { settings.or("gyro_axis", 0.0) } else { settings.or("gyro_to_2d_conversion_style", 2.0) } as i32;
        let (turn, rise) = match style {
            0 | 3 => (yaw, pitch),
            1 => (roll, pitch),
            4 => {
                // Around the pull of the ground, with some room before a lean counts as a turn.
                let around = yaw * gy + roll * gz;
                (around.signum() * (around.abs() * 1.41).min(yaw.hypot(roll)), pitch)
            }
            5 | 6 => {
                let around = pitch * gx + yaw * gy + roll * gz;
                let side = [1.0 - gx * gx, -gx * gy, -gx * gz];
                let size = side.iter().map(|a| a * a).sum::<f32>().sqrt().max(0.05);
                (around, (pitch * side[0] + yaw * side[1] + roll * side[2]) / size)
            }
            _ => (yaw + roll * part, pitch),
        };
        let mut rate = rotated([-turn, rise], settings.or("rotation", 0.0));
        let speed = length(rate);
        let precise = settings.or("gyro_precision_speed", 0.0) / 100.0;
        let slow = if speed <= settings.or("gyro_speed_deadzone", 0.0) / 100.0 { 0.0 } else if speed < precise { speed / precise } else { 1.0 };
        let sign = scales(settings);
        // To the left of the middle the vertical part gets less, to the right the horizontal one.
        let mix = (settings.or("gyro_vertical_horizontal_ratio", 0.0) / 1000.0).clamp(-1.0, 1.0);
        rate = [rate[0] * slow * sign[0] * (1.0 - mix.max(0.0)), rate[1] * slow * sign[1] * (1.0 + mix.min(0.0))];
        self.rate = rate;
        self.lean = if was { [self.lean[0] + rate[0] * dt, self.lean[1] + rate[1] * dt] } else { [0.0; 2] };
    }

    /// The mouse slows down while the trigger is pulled.
    pub fn dampened(&self, settings: &Settings, pad: &Pad) -> f32 {
        let [left, right] = pad.triggers.map(|v| (v > SOFT_PULL, v >= FULL_PULL));
        let soft = |(soft, full): (bool, bool)| soft && !full;
        let now = match settings.or("mouse_dampening_trigger", 0.0) as i32 {
            1 => soft(right),
            2 => soft(left),
            3 => soft(left) || soft(right),
            4 => right.0,
            5 => left.0,
            6 => left.0 || right.0,
            _ => false,
        };
        if now { 1.0 - (settings.or("mouse_trigger_clamp_amount", 50.0) / 100.0).clamp(0.0, 1.0) } else { 1.0 }
    }

    /// North, east, south, west.
    fn directions(&self, source: Source, settings: &Settings) -> [bool; 4] {
        let rest = settings.number("deadzone").map_or(DPAD_REST, |n| n / 32767.0);
        let [x, y] = self.at;
        let away = length(self.at);
        if away <= rest || source.pad() && settings.on("requires_click", true) && !self.clicked {
            return [false; 4];
        }
        let ways = |f: &dyn Fn(f32) -> bool| [0.0, 90.0, 180.0, -90.0].map(f);
        let off = |way: f32| between(way, heading(self.at)).abs();
        match settings.or("layout", 1.0) as i32 {
            // The nearest of the four.
            0 => ways(&|way| off(way) < 45.0 || off(way) == 45.0 && way.rem_euclid(180.0) == 0.0),
            // Pulses: the further over, the closer together.
            2 => {
                let period = settings.or("analog_emulation_period", 60.0).max(4.0) / 1000.0;
                let share = (settings.or("analog_emulation_duty_cycle_pct", 25.0) / 100.0).clamp(0.05, 1.0);
                [y, x, -y, -x].map(|part| {
                    let part = part / 0.95;
                    part >= 1.0 || part > 0.15 && self.pulse.rem_euclid(period / part) < period * share
                })
            }
            // A square of nine fields.
            3 => [y > rest, x > rest, y < -rest, x < -rest],
            // Slices of a pie; where two of them lie over each other both count.
            _ => {
                let over = settings.or("overlap_region", 16384.0) / 32767.0;
                ways(&|way| off(way) < 45.0 + 45.0 * over.clamp(0.0, 1.0))
            }
        }
    }

    pub fn input(&self, source: Source, mode: &Mode, settings: &Settings, name: &str, pad: &Pad) -> Reading {
        let b = |mask: u32| pad.buttons & mask != 0;
        let trigger = |n: usize| pad.triggers[n];
        let pull = match source {
            Source::LeftTrigger => trigger(0),
            Source::RightTrigger => trigger(1),
            _ => length(self.at).min(1.0),
        };
        let taps = |n: usize| Reading { taps: self.notches[n], ..Reading::default() };
        if let Some(item) = name.strip_prefix("touch_menu_button_").and_then(|n| n.parse::<usize>().ok()) {
            let fire = settings.or("touchmenu_button_fire_type", 0.0) as i32;
            let here = self.selected == Some(item) && (fire == 3 || fire == 0 && self.clicked);
            return Reading { taps: u32::from(self.fired == Some(item)), ..Reading::from(here) };
        }
        let pressed = match name {
            "click" if matches!(source, Source::LeftTrigger | Source::RightTrigger) => self.pull.full,
            "click" => self.clicked,
            "touch" => self.touched,
            "edge" if matches!(source, Source::LeftTrigger | Source::RightTrigger) => self.pull.soft,
            "edge" => {
                let ring = if *mode == Mode::FlickStick { settings.or("flickstick_command_binding_radius", 90.0) / 100.0 } else { settings.number("edge_binding_radius").map_or(OUTER_RING, |n| n / 32767.0) };
                let away = length(self.at);
                if settings.on("edge_binding_invert", false) { away < ring && (self.touched || away > 0.1) } else { away >= ring }
            }
            "scroll_clockwise" => return taps(0),
            "scroll_counterclockwise" => return taps(1),
            "dpad_east" if *mode == Mode::Swipe => return taps(0),
            "dpad_west" if *mode == Mode::Swipe => return taps(1),
            "dpad_north" if *mode == Mode::Swipe => return taps(2),
            "dpad_south" if *mode == Mode::Swipe => return taps(3),
            "dpad_north" | "dpad_east" | "dpad_south" | "dpad_west" => {
                let n = ["dpad_north", "dpad_east", "dpad_south", "dpad_west"].iter().position(|d| *d == name).unwrap_or(0);
                if source == Source::Switches {
                    return b([1, 8, 2, 4][n]).into();
                }
                let level = [self.at[1], self.at[0], -self.at[1], -self.at[0]][n].clamp(0.0, 1.0);
                let pressed = match (physical(source, pad), mode) {
                    (Some(held), _) if settings.or("layout", 1.0) != 0.0 => held[n],
                    (_, Mode::Dpad) => self.directions(source, settings)[n],
                    _ => level > 0.5,
                };
                return Reading { pressed, level, taps: 0 };
            }
            "button_a" | "button_b" | "button_x" | "button_y" => {
                let n = ["button_y", "button_b", "button_a", "button_x"].iter().position(|d| *d == name).unwrap_or(0);
                match physical(if source == Source::Switches { Source::Diamond } else { source }, pad) {
                    Some(held) => held[n],
                    None => {
                        let four = Settings(vec![("layout".into(), "0".into()), ("requires_click".into(), u8::from(settings.on("requires_click", true)).to_string())]);
                        self.directions(source, &four)[n]
                    }
                }
            }
            "always_on_action" => true,
            "left_bumper" => b(0x0100),
            "right_bumper" => b(0x0200),
            "button_escape" => b(0x10),
            "button_menu" => b(0x20),
            "button_back_left" => b(button::L5),
            "button_back_right" => b(button::R5),
            "button_back_left_upper" => b(button::L4),
            "button_back_right_upper" => b(button::R4),
            "button_capture" => b(button::CAPTURE),
            "left_click" => b(button::LEFT_PAD),
            "right_click" => b(button::RIGHT_PAD),
            "left_trigger" => return Reading { pressed: trigger(0) >= FULL_PULL, level: trigger(0), taps: 0 },
            "right_trigger" => return Reading { pressed: trigger(1) >= FULL_PULL, level: trigger(1), taps: 0 },
            "left_trigger_threshold" => return Reading { pressed: trigger(0) > SOFT_PULL, level: trigger(0), taps: 0 },
            "right_trigger_threshold" => return Reading { pressed: trigger(1) > SOFT_PULL, level: trigger(1), taps: 0 },
            _ => false,
        };
        Reading { pressed, level: if matches!(name, "edge" | "click") && !source.pad() { pull.max(f32::from(pressed && pull == 0.0)) } else { f32::from(pressed) }, taps: 0 }
    }

    /// The place of a stick or a finger after dead zones and curve.
    fn shaped(&self, source: Source, settings: &Settings, rest: Rest) -> [f32; 2] {
        let [x, y] = self.at;
        if matches!(source, Source::Dpad | Source::Diamond) {
            let size = length(self.at).max(1.0);
            return [x / size, y / size];
        }
        let resting = if source.right() { rest.right } else { rest.left };
        let (inner, outer) = match deadzone_type(settings) {
            0 => (0.0, 1.0),
            1 => (if source.stick() { resting } else { 0.0 }, 1.0),
            _ => (settings.or("deadzone_inner_radius", resting * 32767.0) / 32767.0, settings.or("deadzone_outer_radius", 32767.0) / 32767.0),
        };
        let scaled = |v: f32| beyond(v, inner, outer);
        let shape = settings.or("deadzone_shape", 1.0) as i32;
        let away = length(self.at);
        if away == 0.0 {
            return [0.0; 2];
        }
        let mut out = if shape == 1 {
            let far = curve(settings, scaled(away));
            [x / away * far, y / away * far]
        } else {
            // A square reaches full strength in the corners.
            let wide = if shape == 2 { (away / x.abs().max(y.abs()).max(0.001)).min(std::f32::consts::SQRT_2) } else { 1.0 };
            [x, y].map(|v| v.signum() * curve(settings, scaled((v.abs() * wide).min(1.0))))
        };
        let scale = scales(settings);
        out = [out[0] * scale[0], out[1] * scale[1]];
        // Lift the smallest movement over the dead zone that the game has itself.
        let anti = settings.or("anti_deadzone", 0.0) / 32767.0;
        let size = length(out);
        if anti > 0.0 && size > 0.0 {
            let lifted = if size <= settings.or("anti_deadzone_buffer", 0.0) / 32767.0 { 0.0 } else { anti + (1.0 - anti) * size.min(1.0) };
            out = out.map(|v| v / size * lifted);
        }
        out.map(|v| v.clamp(-1.0, 1.0))
    }

    pub fn output(&mut self, source: Source, mode: &Mode, settings: &Settings, rest: Rest, dt: f32, pad: &Pad) -> Out {
        let mut out = Out::default();
        let per_turn = settings.or("flickstick_rotation_sensitivity", DOTS_PER_360) / 360.0;
        let natural = settings.or("gyro_natural_sensitivity", 100.0) / 100.0;
        let right = settings.number("output_joystick").map_or(right_stick(source, mode), |n| n == 1.0);
        match (mode, source) {
            (Mode::Trigger, Source::LeftTrigger | Source::RightTrigger) => {
                let v = pad.triggers[usize::from(source == Source::RightTrigger)];
                let (from, to) = (settings.number("deadzone_inner_radius").map_or(rest.trigger, |n| n / 32767.0), settings.or("deadzone_outer_radius", 32767.0) / 32767.0);
                let scaled = curve(settings, beyond(v, from, to));
                out.trigger = match settings.or("output_trigger", 0.0) as i32 {
                    1 => Some((false, scaled)),
                    2 => Some((true, scaled)),
                    _ => None,
                };
                out.raw = [scaled, 0.0];
            }
            (Mode::GyroToMouse, Source::Gyro) | (Mode::AbsoluteMouse, Source::Gyro) => {
                out.mouse = [self.rate[0], -self.rate[1]].map(|v| v * dt * per_turn * natural);
            }
            (Mode::GyroToJoystick | Mode::JoystickCamera, Source::Gyro) => {
                let speed = length(self.rate) * natural;
                let (from, to) = (settings.or("gyro_speed_to_joystick_min", 0.0) / 10.0, settings.or("gyro_speed_to_joystick_max", 3600.0) / 10.0);
                out.raw = pushed(self.rate, (speed - from) / (to - from).max(0.1), speed > from, settings);
                out.pad = Some((right, out.raw));
            }
            (Mode::GyroToDeflection | Mode::JoystickMove | Mode::JoystickMouse, Source::Gyro) => {
                let lean = length(self.lean);
                let (from, to) = (settings.or("gyro_deflection_to_joystick_min", 0.0), settings.or("gyro_deflection_to_joystick_max", 45.0));
                out.raw = pushed(self.lean, (lean - from) / (to - from).max(0.1), lean > from, settings);
                out.pad = Some((right, out.raw));
            }
            (Mode::MouseJoystick, _) => {
                let speed = if source == Source::Gyro { self.rate.map(|v| v / GYRO_FULL * natural) } else { self.delta.map(|v| if dt > 0.0 { v / dt / PAD_FULL } else { 0.0 }) };
                let exponent = (settings.or("custom_curve_exponent", 100.0) / 100.0).clamp(0.05, 20.0);
                let least = ["mousejoystick_deadzone_x", "mousejoystick_deadzone_y"].map(|key| settings.or(key, 0.0) / 32767.0);
                let scale = if source == Source::Gyro { [1.0; 2] } else { scales(settings) };
                out.raw = if source.stick() { self.shaped(source, settings, rest) } else {
                    std::array::from_fn(|i| {
                        let v = (speed[i] * scale[i]).clamp(-1.0, 1.0);
                        if v.abs() < 0.002 { 0.0 } else { v.signum() * (least[i] + (1.0 - least[i]) * v.abs().powf(exponent)) }
                    })
                };
                out.pad = Some((right, out.raw));
            }
            (Mode::AbsoluteMouse, s) if s.pad() => {
                let [x, y] = scales(settings);
                let speed = PAD_SPEED * settings.or("sensitivity", 100.0) / 100.0;
                out.mouse = [self.delta[0] * x * speed, -self.delta[1] * y * speed];
            }
            (Mode::FlickStick, _) => out.mouse = [self.sweep * per_turn * if settings.on("invert_x", false) { -1.0 } else { 1.0 }, 0.0],
            (Mode::MouseRegion, _) if self.touched => {
                let at = |i: usize, key: &str| {
                    let middle = settings.or(key, 50.0) / 100.0;
                    let way = if i == 0 { self.at[0] } else { -self.at[1] } * scales(settings)[i];
                    (middle + way * settings.or("scale", 100.0) / 200.0).clamp(0.0, 1.0)
                };
                out.cursor = Some([at(0, "position_x"), at(1, "position_y")]);
            }
            (Mode::JoystickMove | Mode::JoystickMouse | Mode::JoystickCamera | Mode::AbsoluteMouse, _) => {
                let to = settings.number("output_joystick").map(|n| n as i32);
                let mouse = matches!(mode, Mode::JoystickMouse | Mode::AbsoluteMouse) || to == Some(2);
                out.raw = self.shaped(source, settings, rest);
                if mouse {
                    let speed = STICK_SPEED * settings.or("sensitivity", 100.0) / 100.0 * dt;
                    out.mouse = [out.raw[0] * speed, -out.raw[1] * speed];
                } else if to == Some(3) {
                    out.cursor = self.touched.then(|| [0.5 + out.raw[0] / 2.0, 0.5 - out.raw[1] / 2.0]);
                } else {
                    out.pad = Some((right, out.raw));
                }
            }
            (Mode::Dpad, _) => {
                let [up, right, down, left] = physical(source, pad).unwrap_or_else(|| self.directions(source, settings));
                out.raw = vector(up, down, left, right);
            }
            _ => {}
        }
        if *mode == Mode::JoystickCamera && out.pad.is_some() {
            // The game asks for a camera and gets the motion of a mouse.
            let speed = STICK_SPEED * settings.or("sensitivity", 100.0) / 100.0 * dt;
            out.mouse = [out.raw[0] * speed, -out.raw[1] * speed];
        }
        if mode.moves_pointer() {
            out.raw = [0.0; 2];
        }
        out
    }

    pub fn menu(&self, mode: &Mode, settings: &Settings, label: impl Fn(&str) -> Option<String>) -> Option<Menu> {
        if !matches!(mode, Mode::RadialMenu | Mode::TouchMenu) || !self.touched {
            return None;
        }
        let items = (0..places(mode, settings, self.items)).map(|n| label(&format!("touch_menu_button_{n}")).unwrap_or_default()).collect();
        Some(Menu {
            radial: *mode == Mode::RadialMenu,
            items,
            selected: self.selected,
            at: self.at,
            place: [settings.or("touch_menu_position_x", 50.0), settings.or("touch_menu_position_y", 50.0)],
            scale: settings.or("touch_menu_scale", 100.0) / 100.0,
            opacity: settings.or("touch_menu_opacity", 90.0) / 100.0,
            labels: settings.on("touch_menu_show_labels", true),
        })
    }

    /// The item to send when the menu goes with its mode shift.
    pub fn closing_item(&self, mode: &Mode, settings: &Settings) -> Option<String> {
        let releases = matches!(mode, Mode::RadialMenu | Mode::TouchMenu) && settings.or("touchmenu_button_fire_type", 0.0) as i32 == 2;
        self.selected.filter(|_| releases).map(|n| format!("touch_menu_button_{n}"))
    }
}

/// A stick pushed the way of `v`, as far as `far` says, between the least and the most of the layout.
fn pushed(v: [f32; 2], far: f32, moves: bool, settings: &Settings) -> [f32; 2] {
    let size = length(v);
    if !moves || size == 0.0 {
        return [0.0; 2];
    }
    let (least, most) = (settings.or("gyro_to_joystick_out_min", 0.0) / 1000.0, settings.or("gyro_to_joystick_out_max", 1000.0) / 1000.0);
    let exponent = (settings.or("gyro_to_joystick_power_curve", 100.0) / 100.0).clamp(0.05, 20.0);
    let far = (least + (most - least) * far.clamp(0.0, 1.0).powf(exponent)).clamp(0.0, 1.0);
    v.map(|v| v / size * far)
}

/// Rows of a touch menu with this many items.
pub fn menu_rows(count: usize) -> Vec<usize> {
    match count {
        0 => Vec::new(),
        1..=3 => vec![count],
        5 => vec![2, 3],
        7 => vec![2, 3, 2],
        13 => vec![4, 5, 4],
        14 => vec![5, 4, 5],
        n => {
            let wide = (n as f32).sqrt().ceil() as usize;
            (0..n.div_ceil(wide)).map(|row| wide.min(n - row * wide)).collect()
        }
    }
}

/// How many places a menu has. The file can give a touch menu more of them than it has commands.
fn places(mode: &Mode, settings: &Settings, items: usize) -> usize {
    let count = settings.number("touch_menu_button_count").map(|n| n as usize).filter(|n| *mode == Mode::TouchMenu && (1..=64).contains(n));
    count.unwrap_or(items)
}

fn item(mode: &Mode, settings: &Settings, items: usize, at: [f32; 2]) -> Option<usize> {
    if *mode == Mode::RadialMenu {
        // Item 0 is the middle, the others go round from the top.
        let around = items.checked_sub(1).filter(|n| *n > 0)?;
        if length(at) < TOUCH {
            return Some(0);
        }
        let step = 360.0 / around as f32;
        return Some(1 + ((heading(at).rem_euclid(360.0) + step / 2.0) / step) as usize % around);
    }
    let rows = menu_rows(places(mode, settings, items));
    let place = |v: f32, of: usize| (((v + 1.0) / 2.0 * of as f32) as usize).min(of.saturating_sub(1));
    let row = place(-at[1], rows.len());
    let before: usize = rows.iter().take(row).sum();
    Some(before + place(at[0], *rows.get(row)?))
}
