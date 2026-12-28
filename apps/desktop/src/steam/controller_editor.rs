//! The editor of a controller layout: the pages for the parts of a
//! controller, the settings of a part and of a command, and the list of
//! commands. The order of the pages, the settings of each kind and their ranges
//! are those of Steam's editor, as far as Aurora's engine acts on them.

use super::*;
use client::controller::engine::{chord_bit, complete, gyro_bit};
use client::controller::layout::{ActionSet, Activator, ActivatorKind, Binding, Group, Settings};
use client::controller::{Control, all_keys};
use ui::steam_style::Tick;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Part {
    #[default]
    Buttons,
    Dpad,
    Triggers,
    Sticks,
    Pads,
    Gyro,
    Sets,
}

impl Part {
    pub const ALL: [Self; 7] = [Self::Buttons, Self::Dpad, Self::Triggers, Self::Sticks, Self::Pads, Self::Gyro, Self::Sets];

    pub fn name(self) -> &'static str {
        match self {
            Self::Buttons => t!("Buttons|layout"),
            Self::Dpad => t!("DPad|layout"),
            Self::Triggers => t!("Triggers|layout"),
            Self::Sticks => t!("Joysticks|layout"),
            Self::Pads => t!("Trackpads|layout"),
            Self::Gyro => t!("Gyro|layout"),
            Self::Sets => t!("Action Sets"),
        }
    }

    pub fn glyph(self) -> glyphs::Glyph {
        match self {
            Self::Buttons => glyphs::PAD_BUTTONS,
            Self::Dpad => glyphs::PAD_CROSS,
            Self::Triggers => glyphs::PAD_TRIGGER,
            Self::Sticks => glyphs::PAD_STICK,
            Self::Pads => glyphs::PAD_TOUCH,
            Self::Gyro => glyphs::PAD_GYRO,
            Self::Sets => glyphs::LAYERS,
        }
    }

    fn sources(self) -> &'static [Source] {
        match self {
            Self::Buttons => &[Source::Diamond],
            Self::Dpad => &[Source::Dpad],
            Self::Triggers => &[Source::LeftTrigger, Source::RightTrigger],
            Self::Sticks => &[Source::LeftStick, Source::RightStick],
            Self::Pads => &[Source::LeftPad, Source::RightPad, Source::CenterPad],
            Self::Gyro => &[Source::Gyro],
            Self::Sets => &[],
        }
    }
}

/// One command of a layout: which group, which input, which activator, which of its commands.
#[derive(Clone, PartialEq, Debug)]
struct Place {
    source: Source,
    group: String,
    input: String,
    activator: usize,
    binding: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Tab {
    #[default]
    Gamepad,
    Keyboard,
    Mouse,
    Game,
    Sets,
    Camera,
    System,
}

/// What the pages of the editor remember.
#[derive(Default)]
pub(super) struct Editor {
    /// The list of commands is open for this one.
    choose: Option<(Place, Tab)>,
    /// The settings of an activator are open.
    timing: Option<Place>,
    /// The settings of a group are open, with their title.
    tuning: Option<(String, Source, Mode)>,
    rename: Option<Rename>,
    /// The action set or layer that goes, once the player says so.
    remove: Option<usize>,
}

enum Rename {
    Set(usize, String),
    NewSet(String),
    NewLayer(usize, String),
    Command(Place, String),
}

impl Editor {
    pub fn asks(&self) -> bool {
        self.choose.is_some() || self.timing.is_some() || self.tuning.is_some() || self.rename.is_some() || self.remove.is_some()
    }
}

// ---------- names ----------

pub(super) fn source_name(source: Source) -> &'static str {
    match source {
        Source::Switches => t!("Buttons|layout"),
        Source::Diamond => t!("Face Buttons"),
        Source::Dpad => t!("Directional Pad"),
        Source::LeftStick => t!("Left Joystick"),
        Source::RightStick => t!("Right Joystick"),
        Source::LeftPad => t!("Left Trackpad"),
        Source::RightPad => t!("Right Trackpad"),
        Source::CenterPad => t!("Center Trackpad"),
        Source::LeftTrigger => t!("Left Trigger"),
        Source::RightTrigger => t!("Right Trigger"),
        Source::Gyro => t!("Gyro|layout"),
    }
}

pub(super) fn mode_name(mode: &Mode) -> String {
    match mode {
        Mode::Disabled => t!("None|layout"),
        Mode::Dpad => t!("Directional Pad"),
        Mode::FourButtons => t!("Button Pad"),
        Mode::JoystickMove | Mode::Directions => t!("Joystick|layout"),
        Mode::JoystickMouse => t!("Joystick Mouse"),
        Mode::JoystickCamera => t!("Joystick Camera"),
        Mode::AbsoluteMouse => t!("As Mouse"),
        Mode::MouseJoystick => t!("As Joystick"),
        Mode::MouseRegion => t!("Mouse Region"),
        Mode::ScrollWheel => t!("Scroll Wheel"),
        Mode::Swipe => t!("Directional Swipe"),
        Mode::Trigger => t!("Trigger|layout"),
        Mode::Switches => t!("Buttons|layout"),
        Mode::SingleButton => t!("Single Button"),
        Mode::TouchMenu => t!("Touch Menu"),
        Mode::RadialMenu => t!("Radial Menu"),
        Mode::FlickStick => t!("Flick Stick"),
        Mode::GyroToMouse => t!("Gyro To Mouse"),
        Mode::GyroToJoystick => t!("Gyro To Joystick Camera"),
        Mode::GyroToDeflection => t!("Gyro To Joystick Deflection"),
        Mode::Other(name) => return name.clone(),
    }.into()
}

/// A group that moves something as a whole, beside its single inputs.
pub(super) fn does_something(mode: &Mode) -> bool {
    !matches!(mode, Mode::Disabled | Mode::Dpad | Mode::FourButtons | Mode::Switches | Mode::SingleButton | Mode::Trigger | Mode::Directions)
}

pub(super) fn activator_name(kind: ActivatorKind) -> &'static str {
    match kind {
        ActivatorKind::Full => t!("Regular Press"),
        ActivatorKind::Double => t!("Double Press"),
        ActivatorKind::Long => t!("Long Press"),
        ActivatorKind::Start => t!("Start Press"),
        ActivatorKind::Release => t!("Release Press"),
        ActivatorKind::Soft => t!("Soft Press"),
        ActivatorKind::Chord => t!("Button Chord"),
        ActivatorKind::Analog => t!("Analog|layout"),
    }
}

/// Where an analog activator goes to.
pub(super) fn axis_name(act: &Activator) -> String {
    let at = act.settings.or("activator_output_axis", 0.0) as i32;
    AXES.iter().find(|(n, _)| *n == at).map(|(_, name)| i18n::tr_dyn(name)).unwrap_or_default()
}

pub(super) fn input_name(source: Source, mode: &Mode, input: &str) -> String {
    let trigger = matches!(source, Source::LeftTrigger | Source::RightTrigger);
    match input {
        "button_a" => t!("A Button"),
        "button_b" => t!("B Button"),
        "button_x" => t!("X Button"),
        "button_y" => t!("Y Button"),
        "dpad_north" => t!("Up|layout"),
        "dpad_south" => t!("Down|layout"),
        "dpad_west" => t!("Left|layout"),
        "dpad_east" => t!("Right|layout"),
        "left_bumper" => t!("Left Bumper"),
        "right_bumper" => t!("Right Bumper"),
        "button_escape" => t!("Menu Button"),
        "button_menu" => t!("View Button"),
        "button_capture" => t!("Capture Button"),
        "button_back_left" => t!("Left Grip"),
        "button_back_right" => t!("Right Grip"),
        "button_back_left_upper" => t!("Upper Left Grip"),
        "button_back_right_upper" => t!("Upper Right Grip"),
        "always_on_action" => t!("Always On Command"),
        "click" if trigger => t!("Full Pull"),
        "edge" if trigger => t!("Soft Pull"),
        "click" => t!("Click|layout"),
        "touch" => t!("Touch|layout"),
        "edge" => t!("Outer Ring Command"),
        "scroll_clockwise" => t!("Clockwise Command"),
        "scroll_counterclockwise" => t!("Counter Clockwise Command"),
        other => match other.strip_prefix("touch_menu_button_").and_then(|n| n.parse::<usize>().ok()) {
            Some(0) if *mode == Mode::RadialMenu => t!("Radial Menu Center Button"),
            Some(n) => return t!("Menu Button {n}", n = if *mode == Mode::RadialMenu { n } else { n + 1 }),
            None => return other.replace('_', " "),
        },
    }.into()
}

fn control_name(control: Control) -> String {
    match control {
        Control::A => t!("A Button"),
        Control::B => t!("B Button"),
        Control::X => t!("X Button"),
        Control::Y => t!("Y Button"),
        Control::LB => t!("Left Bumper"),
        Control::RB => t!("Right Bumper"),
        Control::LT => t!("Left Trigger"),
        Control::RT => t!("Right Trigger"),
        Control::L3 => t!("Left Stick Click"),
        Control::R3 => t!("Right Stick Click"),
        Control::Start => t!("Start|gamepad"),
        Control::Back => t!("Select|gamepad"),
        Control::Up => t!("DPad Up"),
        Control::Down => t!("DPad Down"),
        Control::Left => t!("DPad Left"),
        Control::Right => t!("DPad Right"),
        Control::LeftStickUp => t!("Left Stick Up"),
        Control::LeftStickDown => t!("Left Stick Down"),
        Control::LeftStickLeft => t!("Left Stick Left"),
        Control::LeftStickRight => t!("Left Stick Right"),
        Control::RightStickUp => t!("Right Stick Up"),
        Control::RightStickDown => t!("Right Stick Down"),
        Control::RightStickLeft => t!("Right Stick Left"),
        Control::RightStickRight => t!("Right Stick Right"),
        other => return other.name().into(),
    }.into()
}

/// The keys that have a name of their own in Steam.
const KEYS: &[(u16, &str)] = &[
    (0x08, "Backspace Key"), (0x09, "Tab Key"), (0x0d, "Enter Key"), (0x13, "Break Key"), (0x14, "Caps Lock Key"), (0x1b, "Escape Key"),
    (0x20, "Space Key"), (0x21, "Page Up Key"), (0x22, "Page Down Key"), (0x23, "End Key"), (0x24, "Home Key"), (0x25, "Left Arrow Key"),
    (0x26, "Up Arrow Key"), (0x27, "Right Arrow Key"), (0x28, "Down Arrow Key"), (0x2c, "Print Screen Key"), (0x2d, "Insert Key"),
    (0x2e, "Delete Key"), (0x5b, "Windows Key"), (0x5c, "Right Windows Key"), (0x90, "Num Lock Key"), (0x91, "Scroll Lock Key"), (0xa0, "Shift Key"),
    (0xa1, "Right Shift Key"), (0xa2, "Control Key"), (0xa3, "Right Control Key"), (0xa4, "Alt Key"), (0xa5, "Right Alt Key"), (0xad, "Mute Key"),
    // Without a side, as Aurora's own templates have them.
    (0x10, "Shift Key"), (0x11, "Control Key"), (0x12, "Alt Key"),
    (0xae, "Volume Down Key"), (0xaf, "Volume Up Key"), (0xb0, "Next Key"), (0xb1, "Prev Key"), (0xb2, "Stop Key"), (0xb3, "Play Key"),
];

fn key_label(vk: u16) -> String {
    if let Some((_, name)) = KEYS.iter().find(|k| k.0 == vk) {
        return i18n::tr_dyn(name);
    }
    let name = key_name(vk);
    match name.strip_prefix("Num ") {
        Some(key) => t!("Keypad {key}", key = key),
        None if name.len() == 1 && !name.starts_with(|c: char| c.is_ascii_digit()) => t!("{key} Key", key = name),
        None => name,
    }
}

/// The title of an action set. One that nobody named has a name in every language.
fn set_name(set: &ActionSet) -> &str {
    if set.title == "Default" { t!("Default") } else { &set.title }
}

/// "Long Press: Jump".
pub(super) fn joined(what: &str, name: &str) -> String {
    t!("{what}: {name}", what = what, name = name)
}

/// What a command does, without the name its author gave it.
fn output_name(output: &Output, layout: &Compiled) -> String {
    let set = |n: usize| layout.sets.get(n - 1).map_or_else(|| n.to_string(), |s| set_name(s).into());
    match output {
        Output::Unassigned => t!("None|layout").into(),
        Output::Pad(control) => control_name(*control),
        Output::Key(vk) => key_label(*vk),
        Output::MouseButton(1) => t!("Left Mouse Click").into(),
        Output::MouseButton(2) => t!("Right Mouse Click").into(),
        Output::MouseButton(3) => t!("Middle Mouse Click").into(),
        Output::MouseButton(4) => t!("Mouse 4 Click").into(),
        Output::MouseButton(_) => t!("Mouse 5 Click").into(),
        Output::Wheel(n) if *n > 0 => t!("Scroll Wheel Up").into(),
        Output::Wheel(_) => t!("Scroll Wheel Down").into(),
        Output::MouseMove => t!("As Mouse").into(),
        Output::Native(_, action) => action.clone(),
        Output::Set(n) => joined(t!("Change Action Set"), &set(*n)),
        Output::AddLayer(n) => joined(t!("Add Action Set Layer"), &set(*n)),
        Output::RemoveLayer(n) => joined(t!("Remove Action Set Layer"), &set(*n)),
        Output::HoldLayer(n) => joined(t!("Hold Action Set Layer"), &set(*n)),
        Output::Shift(source, group) => {
            let mode = layout.group_id(group).map(|at| mode_name(&layout.groups[at].mode)).unwrap_or_default();
            joined(t!("Mode Shift"), &format!("{} ({mode})", source_name(*source)))
        }
        Output::Cursor(..) => t!("Move Cursor").into(),
        Output::Turn(degrees, _) => t!("Turn Camera {n}°", n = degrees),
        Output::Horizon(..) => t!("Reset Camera").into(),
        Output::Screenshot => t!("Take Screenshot").into(),
        Output::Other(command) => command.trim_start_matches("controller_action ").replace('_', " "),
    }
}

pub(super) fn binding_name(binding: &Binding, layout: &Compiled) -> String {
    if binding.label.is_empty() { output_name(&binding.output, layout) } else { binding.label.clone() }
}

// ---------- settings ----------

/// How a setting is shown.
enum Knob {
    Switch(bool),
    Choice(i32, &'static [(i32, &'static str)]),
    /// From, to, step, usual value, how many units of the file make one on the screen, what stands after it.
    Range(f32, f32, f32, f32, f32, &'static str),
    /// Buttons of the controller, one bit each.
    Buttons,
}

struct Setting {
    key: &'static str,
    label: &'static str,
    knob: Knob,
    /// Only while another setting has one of these values.
    when: Option<(&'static str, f32, &'static [f32])>,
}

const fn set(key: &'static str, label: &'static str, knob: Knob) -> Setting {
    Setting { key, label, knob, when: None }
}

const fn when(key: &'static str, usual: f32, values: &'static [f32], mut setting: Setting) -> Setting {
    setting.when = Some((key, usual, values));
    setting
}

use Knob::{Buttons, Choice, Range, Switch};

const CURVES: &[(i32, &str)] = &[(0, "Linear|layout"), (1, "Aggressive|layout"), (2, "Relaxed|layout"), (3, "Wide|layout"), (4, "Extra Wide"), (5, "Custom Curve")];
const HAPTICS: &[(i32, &str)] = &[(0, "Off|layout"), (1, "Low"), (2, "Medium|layout"), (3, "High")];
const STICKS: &[(i32, &str)] = &[(0, "Left Joystick"), (1, "Right Joystick"), (2, "Relative Mouse")];
const AXES: &[(i32, &str)] = &[
    (0, "Left Trigger"), (1, "Right Trigger"), (2, "Left Stick Right"), (3, "Left Stick Left"), (4, "Left Stick Up"), (5, "Left Stick Down"),
    (6, "Right Stick Right"), (7, "Right Stick Left"), (8, "Right Stick Up"), (9, "Right Stick Down"),
];
const DAMPENING: &[(i32, &str)] = &[
    (0, "Off|layout"), (1, "Right Trigger Soft Pull Dampening"), (2, "Left Trigger Soft Pull Dampening"), (3, "Both Trigger Soft Pull Dampening"),
    (4, "Right Trigger Soft/Full Pull Dampening"), (5, "Left Trigger Soft/Full Pull Dampening"), (6, "Both Trigger Soft/Full Pull Dampening"),
];
const RADIUS: Knob = Range(0.0, 32767.0, 327.67, 0.0, 327.67, " %");
const PER_CENT: Knob = Range(1.0, 400.0, 1.0, 100.0, 1.0, " %");

static EDGE: [Setting; 2] = [
    set("edge_binding_radius", "Command Radius", Range(0.0, 32767.0, 327.67, 25000.0, 327.67, " %")),
    set("edge_binding_invert", "Command Invert", Switch(false)),
];
static DAMP: [Setting; 2] = [
    set("mouse_dampening_trigger", "Trigger Press Mouse Dampening", Choice(0, DAMPENING)),
    when("mouse_dampening_trigger", 0.0, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], set("mouse_trigger_clamp_amount", "Trigger Dampening Amount", Range(0.0, 100.0, 1.0, 50.0, 1.0, " %"))),
];
static RESTS: [Setting; 6] = [
    set("deadzone_enable_type", "Deadzone Source", Choice(0, &[(0, "No Deadzone"), (1, "Controller Preference"), (2, "Custom")])),
    when("deadzone_enable_type", 0.0, &[2.0], set("deadzone_inner_radius", "Deadzone Inner", RADIUS)),
    when("deadzone_enable_type", 0.0, &[2.0], set("deadzone_outer_radius", "Deadzone Outer", Range(0.0, 32767.0, 327.67, 32767.0, 327.67, " %"))),
    when("deadzone_enable_type", 0.0, &[2.0], set("deadzone_shape", "Deadzone Shape", Choice(1, &[(0, "Cross|layout"), (1, "Circle|layout"), (2, "Square|layout")]))),
    when("deadzone_enable_type", 0.0, &[2.0], set("anti_deadzone", "Anti-Deadzone|layout", RADIUS)),
    when("deadzone_enable_type", 0.0, &[2.0], set("anti_deadzone_buffer", "Anti-Deadzone Buffer", RADIUS)),
];
static RESPONSE: [Setting; 6] = [
    set("curve_exponent", "Stick Response Curve", Choice(0, CURVES)),
    when("curve_exponent", 0.0, &[5.0], set("custom_curve_exponent", "Custom Response Curve", Range(10.0, 400.0, 5.0, 100.0, 100.0, " ×"))),
    set("sensitivity_horiz_scale", "Horizontal Scale", PER_CENT),
    set("sensitivity_vert_scale", "Vertical Scale", PER_CENT),
    set("invert_x", "Invert Horizontal Axis", Switch(false)),
    set("invert_y", "Invert Vertical Axis", Switch(false)),
];
static GYRO_BUTTONS: [Setting; 3] = [
    set("gyro_ratchet_button_mask", "Choose Gyro Button(s)", Buttons),
    set("gyro_button_invert", "Gyro Enable/Suppress/Toggle", Choice(1, &[(1, "Hold to Enable Gyro"), (0, "Hold to Suppress Gyro"), (2, "Toggle Gyro On/Off")])),
    set("gyro_ratchet_button_requireany_or_all", "Multiple Gyro Button Behavior", Choice(0, &[(0, "Any|buttons"), (1, "All|buttons")])),
];
static GYRO_MOTION: [Setting; 8] = [
    set("gyro_natural_sensitivity", "Gyro ° Sensitivity", Range(0.0, 3000.0, 10.0, 100.0, 100.0, " ×")),
    set("invert_y", "Invert Gyro Y-Axis", Switch(false)),
    set("invert_x", "Invert Gyro X-Axis", Switch(false)),
    set("gyro_vertical_horizontal_ratio", "Vertical/Horizontal Output Mixer", Range(-1000.0, 1000.0, 10.0, 0.0, 10.0, " %")),
    set("gyro_speed_deadzone", "Gyro Speed Deadzone", Range(0.0, 100.0, 1.0, 0.0, 100.0, "°/s")),
    set("gyro_precision_speed", "Gyro Precision Speed", Range(0.0, 1500.0, 10.0, 0.0, 100.0, "°/s")),
    set("gyro_to_2d_conversion_style", "3DOF to 2D Conversion Style", Choice(2, &[(0, "Yaw|layout"), (1, "Roll|layout"), (2, "Yaw + Roll"), (4, "Player Space"), (5, "World Space"), (6, "Laser Pointer")])),
    set("rotation", "Rotation|layout", Range(-180.0, 180.0, 1.0, 0.0, 1.0, "°")),
];
static DOTS: Setting = set("flickstick_rotation_sensitivity", "Dots Per 360°", Range(1.0, 32767.0, 1.0, 4000.0, 1.0, ""));
static MENU_LOOK: [Setting; 6] = [
    set("touchmenu_button_fire_type", "Activation Style", Choice(0, &[(0, "Click|layout"), (1, "Release|layout"), (2, "Touch Release"), (3, "Continuous|layout")])),
    set("touch_menu_show_labels", "Show Labels", Switch(true)),
    set("touch_menu_position_x", "Horizontal Position", Range(0.0, 100.0, 1.0, 50.0, 1.0, " %")),
    set("touch_menu_position_y", "Vertical Position", Range(0.0, 100.0, 1.0, 50.0, 1.0, " %")),
    set("touch_menu_scale", "Menu Size", Range(50.0, 200.0, 5.0, 100.0, 1.0, " %")),
    set("touch_menu_opacity", "Menu Opacity", Range(10.0, 100.0, 5.0, 90.0, 1.0, " %")),
];

static DPAD: [Setting; 6] = [
    set("layout", "Directional Pad Layout", Choice(1, &[(1, "8 Way (Overlap)"), (0, "4 Way (No Overlap)"), (2, "Analog Emulation"), (3, "Cross Gate")])),
    set("requires_click", "Requires Click", Switch(true)),
    when("layout", 1.0, &[1.0], set("overlap_region", "Overlap Region", Range(0.0, 32767.0, 327.67, 16384.0, 327.67, " %"))),
    when("layout", 1.0, &[2.0], set("analog_emulation_duty_cycle_pct", "Analog Emulation Active %", Range(5.0, 100.0, 1.0, 25.0, 1.0, " %"))),
    when("layout", 1.0, &[2.0], set("analog_emulation_period", "Analog Emulation Pulse Time", Range(4.0, 500.0, 1.0, 60.0, 1.0, " ms"))),
    set("deadzone", "Deadzone|layout", Range(0.0, 32767.0, 327.67, 9830.0, 327.67, " %")),
];
static CLICK: Setting = set("requires_click", "Requires Click", Switch(true));
static OUTPUT: Setting = set("output_joystick", "Output Joystick", Choice(0, STICKS));
static SPEED: Setting = set("sensitivity", "Mouse Sensitivity", PER_CENT);
static SPEED_IF: Setting = when("output_joystick", 0.0, &[2.0], set("sensitivity", "Mouse Sensitivity", PER_CENT));
static TURNED: Setting = set("rotation", "Rotation|layout", Range(-180.0, 180.0, 1.0, 0.0, 1.0, "°"));
static BALL: [Setting; 2] = [
    set("trackball", "Trackball Mode", Switch(true)),
    when("trackball", 1.0, &[1.0], set("friction", "Trackball Friction", Choice(2, &[(0, "Off|layout"), (1, "Low"), (2, "Medium|layout"), (3, "High"), (4, "None|layout")]))),
];
static WHEEL: [Setting; 3] = [
    set("scroll_angle", "Sensitivity|layout", Range(1.0, 175.0, 1.0, 90.0, 1.8, " %")),
    set("scroll_type", "Swipe Direction", Choice(0, &[(0, "Circular|layout"), (1, "Horizontal|layout"), (2, "Vertical|layout")])),
    set("scroll_invert", "Invert Swipe Direction", Switch(false)),
];
static TRIGGER: [Setting; 2] = [
    set("adaptive_threshold", "Threshold Trigger Style", Choice(0, &[(0, "Simple Threshold"), (1, "Hair Trigger"), (2, "Hip Fire Aggressive"), (3, "Hip Fire Normal"), (4, "Hip Fire Relaxed"), (5, "Hip Fire Exclusive")])),
    set("edge_binding_radius", "Trigger Threshold Point", Range(0.0, 32767.0, 327.67, 5900.0, 327.67, " %")),
];
static ANALOG: [Setting; 5] = [
    set("output_trigger", "Analog Output Trigger", Choice(0, &[(0, "Analog Off"), (1, "Left Trigger"), (2, "Right Trigger")])),
    when("output_trigger", 0.0, &[1.0, 2.0], set("deadzone_inner_radius", "Trigger Range Start", RADIUS)),
    when("output_trigger", 0.0, &[1.0, 2.0], set("deadzone_outer_radius", "Trigger Range End", Range(0.0, 32767.0, 327.67, 32767.0, 327.67, " %"))),
    when("output_trigger", 0.0, &[1.0, 2.0], set("curve_exponent", "Trigger Response Curve", Choice(0, CURVES))),
    when("curve_exponent", 0.0, &[5.0], set("custom_curve_exponent", "Custom Response Curve", Range(10.0, 400.0, 5.0, 100.0, 100.0, " ×"))),
];
static LEAST: [Setting; 3] = [
    set("custom_curve_exponent", "Custom Response Curve", Range(10.0, 400.0, 5.0, 100.0, 100.0, " ×")),
    set("mousejoystick_deadzone_x", "Minimum Joystick X Output Value", RADIUS),
    set("mousejoystick_deadzone_y", "Minimum Joystick Y Output Value", RADIUS),
];
static REGION: [Setting; 3] = [
    set("position_x", "Horizontal Position", Range(0.0, 100.0, 1.0, 50.0, 1.0, " %")),
    set("position_y", "Vertical Position", Range(0.0, 100.0, 1.0, 50.0, 1.0, " %")),
    set("scale", "Region Size", Range(1.0, 100.0, 1.0, 100.0, 1.0, " %")),
];
static CAMERA: [Setting; 4] = [
    set("gyro_speed_to_joystick_min", "Minimum Gyro Input Speed", Range(0.0, 18000.0, 50.0, 0.0, 10.0, "°/s")),
    set("gyro_speed_to_joystick_max", "Maximum Gyro Input Speed", Range(0.0, 18000.0, 50.0, 3600.0, 10.0, "°/s")),
    set("gyro_to_joystick_out_min", "Minimum Joystick Output", Range(0.0, 1000.0, 10.0, 0.0, 10.0, " %")),
    set("gyro_to_joystick_out_max", "Maximum Joystick Output", Range(0.0, 1000.0, 10.0, 1000.0, 10.0, " %")),
];
static POWER: Setting = set("gyro_to_joystick_power_curve", "Joystick Power Curve", Range(10.0, 400.0, 1.0, 100.0, 100.0, ""));
static TILT: [Setting; 2] = [
    set("gyro_deflection_to_joystick_min", "Minimum Gyro Deflection Angle", Range(0.0, 90.0, 1.0, 0.0, 1.0, "°")),
    set("gyro_deflection_to_joystick_max", "Maximum Gyro Deflection Angle", Range(1.0, 180.0, 1.0, 45.0, 1.0, "°")),
];
static FLICK: [Setting; 6] = [
    set("flickstick_sweep_sensitivity", "Flick Stick ° Sensitivity", Range(0.0, 60.0, 1.0, 10.0, 10.0, " ×")),
    set("flickstick_snap_mode", "Snap Angle", Choice(0, &[(0, "No Snapping"), (1, "180 Degrees"), (2, "90 Degrees"), (3, "Sixths|layout"), (4, "Eighths|layout"), (5, "Forward Only")])),
    when("flickstick_snap_mode", 0.0, &[5.0], set("flickstick_forward_deadzone_angle", "Forward Snap Angle", Range(0.0, 180.0, 1.0, 0.0, 1.0, "°"))),
    set("deadzone_inner_radius", "Inner Deadzone", Range(1.0, 99.0, 1.0, 75.0, 1.0, " %")),
    set("invert_x", "Invert Output", Switch(false)),
    set("flickstick_command_binding_radius", "Command Radius", Range(20.0, 100.0, 1.0, 90.0, 1.0, " %")),
];
static SWIPES: Setting = set("sensitivity", "Sensitivity|layout", PER_CENT);
static COUNT: Setting = set("touch_menu_button_count", "Touch Menu Button Count", Choice(0, &[(0, "Same As Command Count"), (2, "2 Buttons"), (4, "4 Buttons"), (7, "7 Buttons"), (9, "9 Buttons"), (12, "12 Buttons"), (13, "13 Buttons"), (16, "16 Buttons")]));

/// What players look for most, on the first page.
static QUICK: [Setting; 5] = [
    set("sensitivity", "Right Joystick Sensitivity", PER_CENT),
    set("invert_y", "Invert Right Joystick Y-Axis", Switch(false)),
    set("gyro_natural_sensitivity", "Gyro ° Sensitivity", Range(0.0, 3000.0, 10.0, 100.0, 100.0, " ×")),
    set("invert_y", "Invert Gyro Y-Axis", Switch(false)),
    set("flickstick_rotation_sensitivity", "Dots Per 360°", Range(1.0, 32767.0, 1.0, 4000.0, 1.0, "")),
];

/// The settings of a mode, in groups under Steam's headings.
fn mode_settings(mode: &Mode, source: Source) -> Vec<(&'static str, Vec<&'static Setting>)> {
    let all = |list: &'static [Setting]| list.iter().collect::<Vec<_>>();
    let pad = source.pad();
    let analog = pad || source.stick();
    let general = "General";
    let mut out: Vec<(&'static str, Vec<&'static Setting>)> = Vec::new();
    let gyro = source == Source::Gyro;
    if gyro && *mode != Mode::Disabled {
        out.push(("Gyro Buttons", all(&GYRO_BUTTONS)));
    }
    match mode {
        Mode::Dpad => {
            // A pad with real buttons knows only which of them are down.
            let fits = |s: &&Setting| if pad { true } else if analog { s.key != "requires_click" } else { s.key == "layout" };
            out.push((general, DPAD.iter().filter(fits).collect()));
            if analog {
                out.push(("Outer Ring", all(&EDGE)));
            }
        }
        Mode::FourButtons if pad => out.push((general, vec![&CLICK])),
        Mode::JoystickMove | Mode::JoystickMouse | Mode::JoystickCamera if !gyro => {
            if *mode != Mode::JoystickMouse {
                out.push(("Output|layout", vec![&OUTPUT]));
            }
            let speed = if *mode == Mode::JoystickMove { &SPEED_IF } else { &SPEED };
            out.push(("Sensitivity|layout", std::iter::once(speed).chain(&RESPONSE).collect()));
            out.push(("Deadzones|layout", all(&RESTS)));
            out.push(("Outer Ring", all(&EDGE)));
        }
        Mode::AbsoluteMouse if gyro => out.push(("Sensitivity|layout", std::iter::once(&DOTS).chain(&GYRO_MOTION[..3]).collect())),
        Mode::AbsoluteMouse => {
            out.push(("Sensitivity|layout", std::iter::once(&SPEED).chain(&RESPONSE[3..]).chain([&TURNED]).collect()));
            out.push(("Trackpad|layout", all(&BALL)));
            out.push(("Trigger Dampening", all(&DAMP)));
        }
        Mode::MouseJoystick => {
            out.push(("Output|layout", vec![&OUTPUT]));
            out.push(("Sensitivity|layout", LEAST.iter().chain(&RESPONSE[2..]).collect()));
        }
        Mode::MouseRegion => {
            out.push(("Onscreen Display", all(&REGION)));
            out.push(("Outer Ring", all(&EDGE)));
        }
        Mode::ScrollWheel => out.push((general, all(&WHEEL))),
        Mode::Swipe => out.push((general, vec![&SWIPES])),
        Mode::Trigger => {
            out.push((general, all(&TRIGGER)));
            out.push(("Analog Output", all(&ANALOG)));
        }
        Mode::TouchMenu => out.push((general, std::iter::once(&COUNT).chain(&MENU_LOOK).collect())),
        Mode::RadialMenu => out.push((general, all(&MENU_LOOK))),
        Mode::FlickStick => out.push(("Flick Stick Sensitivity", std::iter::once(&DOTS).chain(&FLICK).collect())),
        Mode::GyroToMouse => {
            out.push(("Angle Calibration", vec![&DOTS]));
            out.push(("Gyro Sensitivity", all(&GYRO_MOTION)));
            out.push(("Trigger Dampening", all(&DAMP)));
        }
        Mode::GyroToJoystick | Mode::GyroToDeflection => {
            let range = if *mode == Mode::GyroToJoystick { &CAMERA[..2] } else { &TILT[..] };
            out.push(("Joystick Output", std::iter::once(&OUTPUT).chain(range).chain(&CAMERA[2..]).chain([&POWER]).collect()));
            out.push(("Gyro Sensitivity", all(&GYRO_MOTION)));
        }
        _ => {}
    }
    out
}

/// The settings of an activator, in Steam's order.
fn activator_settings(kind: ActivatorKind) -> Vec<&'static Setting> {
    static ALL: [Setting; 17] = [
        set("long_press_time", "Long Press Time", Range(1.0, 5000.0, 1.0, 450.0, 1.0, " ms")),
        set("double_tap_time", "Double Tap Time", Range(1.0, 1000.0, 1.0, 190.0, 1.0, " ms")),
        set("activation_threshold", "Soft Press Threshold", Range(0.0, 32767.0, 327.67, 5900.0, 327.67, " %")),
        set("gyro_ratchet_button_mask", "Chord Button(s)", Buttons),
        set("gyro_ratchet_button_requireany_or_all", "Require Any/All Chord Buttons", Choice(0, &[(0, "Any|buttons"), (1, "All|buttons")])),
        set("deadzone_inner_radius", "Analog Range Start", RADIUS),
        set("deadzone_outer_radius", "Analog Range End", Range(0.0, 32767.0, 327.67, 32767.0, 327.67, " %")),
        set("activator_output_axis", "Output Axis", Choice(0, AXES)),
        set("delay_start", "Fire Start Delay", Range(0.0, 1000.0, 1.0, 0.0, 1.0, " ms")),
        set("delay_end", "Fire End Delay", Range(0.0, 1000.0, 1.0, 0.0, 1.0, " ms")),
        set("hold_repeats", "Hold to Repeat (Turbo)", Switch(false)),
        when("hold_repeats", 0.0, &[1.0], set("repeat_rate", "Repeat Rate", Range(4.0, 1000.0, 1.0, 99.0, 1.0, " ms"))),
        set("toggle", "Toggle|layout", Switch(false)),
        set("cycle", "Cycle Commands", Switch(false)),
        // A plain press and a chord step back for the others when the file says nothing, the rest does not.
        set("interruptable", "Interruptable|layout", Switch(true)),
        set("interruptable", "Interruptable|layout", Switch(false)),
        set("haptic_intensity", "Haptics Intensity", Choice(0, HAPTICS)),
    ];
    use ActivatorKind::{Analog, Chord, Double, Full, Long, Release, Soft, Start};
    let fits = |setting: &Setting| match setting.key {
        "long_press_time" => kind == Long,
        "double_tap_time" => kind == Double,
        "activation_threshold" => kind == Soft,
        "gyro_ratchet_button_mask" | "gyro_ratchet_button_requireany_or_all" => kind == Chord,
        "deadzone_inner_radius" | "deadzone_outer_radius" | "activator_output_axis" => kind == Analog,
        "haptic_intensity" => true,
        "hold_repeats" | "repeat_rate" => !matches!(kind, Start | Release | Analog),
        "interruptable" => matches!((kind, &setting.knob), (Full | Chord, Switch(true)) | (Release | Soft, Switch(false))),
        _ => kind != Analog,
    };
    ALL.iter().filter(|s| fits(s)).collect()
}

/// The modes of a source in the order of Steam's list.
fn modes_of(source: Source) -> &'static [Mode] {
    match source {
        Source::Switches => &[Mode::Switches],
        Source::Diamond => &[Mode::Disabled, Mode::JoystickMove, Mode::Dpad, Mode::FourButtons],
        Source::Dpad => &[Mode::Disabled, Mode::JoystickMove, Mode::Dpad, Mode::FourButtons],
        Source::LeftTrigger | Source::RightTrigger => &[Mode::Disabled, Mode::Trigger],
        Source::LeftStick | Source::RightStick => &[
            Mode::Disabled, Mode::JoystickMouse, Mode::FlickStick, Mode::MouseRegion, Mode::JoystickMove, Mode::Dpad, Mode::ScrollWheel, Mode::RadialMenu, Mode::TouchMenu,
        ],
        Source::LeftPad | Source::RightPad | Source::CenterPad => &[
            Mode::Disabled, Mode::AbsoluteMouse, Mode::MouseRegion, Mode::JoystickMove, Mode::MouseJoystick, Mode::Dpad, Mode::FourButtons, Mode::SingleButton,
            Mode::ScrollWheel, Mode::Swipe, Mode::RadialMenu, Mode::TouchMenu,
        ],
        Source::Gyro => &[Mode::Disabled, Mode::GyroToMouse, Mode::GyroToJoystick, Mode::GyroToDeflection],
    }
}

/// The inputs that a source has in a mode, beside those the file already names.
fn inputs_of(source: Source, mode: &Mode) -> &'static [&'static str] {
    match mode {
        Mode::Dpad if source.stick() || source.pad() => &["click", "edge", "dpad_north", "dpad_south", "dpad_west", "dpad_east"],
        Mode::Dpad => &["dpad_north", "dpad_south", "dpad_west", "dpad_east"],
        Mode::FourButtons => &["button_a", "button_b", "button_x", "button_y"],
        Mode::Trigger => &["click", "edge"],
        Mode::SingleButton | Mode::AbsoluteMouse if source.pad() => &["click", "touch"],
        Mode::SingleButton => &["click"],
        Mode::JoystickMove | Mode::JoystickMouse | Mode::JoystickCamera | Mode::FlickStick | Mode::MouseRegion if source.stick() || source.pad() => &["click", "edge"],
        Mode::MouseJoystick if source.pad() => &["click", "touch"],
        Mode::ScrollWheel => &["scroll_clockwise", "scroll_counterclockwise", "click"],
        Mode::Swipe => &["dpad_north", "dpad_south", "dpad_west", "dpad_east", "click"],
        _ => &[],
    }
}

const SWITCHES: [(&str, &[&str]); 4] = [
    ("Bumpers|layout", &["left_bumper", "right_bumper"]),
    ("Menu Buttons", &["button_escape", "button_menu", "button_capture"]),
    ("Back Buttons", &["button_back_left_upper", "button_back_right_upper", "button_back_left", "button_back_right"]),
    ("Always On", &["always_on_action"]),
];

/// Where an input stands on the pages of the editor. What they do not list comes after it, in the order of the file.
pub(super) fn place_of(source: Source, mode: &Mode, input: &str) -> usize {
    let listed: Vec<&str> = if source == Source::Switches { SWITCHES.iter().flat_map(|(_, inputs)| *inputs).copied().collect() } else { inputs_of(source, mode).to_vec() };
    listed.iter().position(|name| *name == input).unwrap_or(listed.len())
}

fn group_in(layout: &Compiled, set: usize, source: Source) -> Option<&Group> {
    let (_, at) = layout.sets.get(set)?.active.iter().rfind(|(s, _)| *s == source)?;
    Some(&layout.groups[layout.group_at(*at)?])
}

/// The tabs of the action sets of a layout, with the layers after their sets. Nothing for a single one.
pub(super) fn set_tabs(ui: &mut Ui, layout: &Compiled, set: &mut usize) {
    if layout.sets.len() < 2 {
        return;
    }
    let names: Vec<String> = layout.sets.iter().map(|s| if s.layer { t!("Layer: {name}", name = set_name(s)) } else { set_name(s).into() }).collect();
    let options: Vec<(usize, &str)> = names.iter().enumerate().map(|(n, name)| (n, name.as_str())).collect();
    s::setting(ui, t!("Action Set"), "", |ui| s::choose(ui, set, &options));
    s::gap(ui, 4.0);
}

/// [`s::card_button`] without the room over it: it stands beside a cog, or in rows that wrap.
fn command_button(ui: &mut Ui, label: &str) -> egui::Response {
    s::button_sized(ui, label, Look::Card, 34.0, 13.0, 0.0)
}

/// As much of a name as fits on a button.
fn fitting(ui: &Ui, name: &str, width: f32) -> String {
    let wide = |text: String| ui.painter().layout_no_wrap(text, w::font(13.0), Color32::WHITE).size().x;
    if wide(name.into()) <= width {
        return name.into();
    }
    let starts: Vec<&str> = name.char_indices().map(|(at, _)| &name[..at]).collect();
    let fit = starts.partition_point(|start| wide(format!("{start}…")) <= width);
    format!("{}…", starts[fit.saturating_sub(1)])
}

/// The value of a setting on its card. The new text for the file, when it changed.
fn setting_card(ui: &mut Ui, setting: &Setting, settings: &Settings) -> Option<String> {
    if let Some((key, usual, values)) = setting.when
        && !values.contains(&settings.or(key, usual))
    {
        return None;
    }
    let label = i18n::tr_dyn(setting.label);
    match setting.knob {
        Switch(usual) => {
            let mut on = settings.on(setting.key, usual);
            s::setting_switch(ui, &label, "", &mut on).then(|| u8::from(on).to_string())
        }
        Choice(usual, options) => {
            let mut now = settings.or(setting.key, usual as f32) as i32;
            let names: Vec<(i32, String)> = options.iter().map(|(n, name)| (*n, i18n::tr_dyn(name))).collect();
            let rows: Vec<(i32, &str)> = names.iter().map(|(n, name)| (*n, name.as_str())).collect();
            s::setting(ui, &label, "", |ui| s::choose(ui, &mut now, &rows)).then(|| now.to_string())
        }
        Range(from, to, step, usual, unit, after) => {
            // A slider that is being drawn moves the file only once it stops: each change is written to the disk.
            // Until then its value waits here.
            let id = ui.scope_id().with(("knob", setting.key));
            let old = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or_else(|| settings.or(setting.key, usual).clamp(from, to));
            let mut now = old;
            let digits = if unit >= 100.0 && unit < 327.0 { 2 } else if unit == 10.0 { 1 } else { 0 };
            let shown = format!("{}{after}", i18n::decimal(f64::from(now / unit), digits));
            s::setting_slider(ui, &label, "", &shown, &mut now, from..=to, step, Some(usual), None);
            if now != old {
                ui.data_mut(|d| d.insert_temp(id, now));
                // The number over the slider is painted before it.
                ui.ctx().request_repaint();
            }
            let waiting = ui.data(|d| d.get_temp::<f32>(id));
            waiting.filter(|_| !ui.input(|i| i.pointer.primary_down())).map(|now| {
                ui.data_mut(|d| d.remove::<f32>(id));
                (now.round() as i64).to_string()
            })
        }
        Buttons => {
            let mask = settings.mask(setting.key);
            // An older file names one button by its number.
            let single = match setting.label {
                "Chord Button(s)" => settings.number("chord_button").and_then(|n| chord_bit(n as u32)),
                _ => settings.number("gyro_button").and_then(|n| gyro_bit(n as u32)),
            };
            let mask = if mask == 0 { single.map_or(0, |n| 1 << n) } else { mask };
            let names: Vec<String> = BUTTONS.iter().map(|(_, name)| i18n::tr_dyn(name)).collect();
            let boxes: Vec<Tick> = BUTTONS.iter().zip(&names).map(|((bit, _), name)| Tick { label: name, on: mask >> bit & 1 == 1, locked: None }).collect();
            let shown: Vec<&str> = boxes.iter().filter(|b| b.on).map(|b| b.label).collect();
            let shown = shown.join(", ");
            s::setting(ui, &label, "", |ui| s::choose_many(ui, &shown, t!("No Buttons Selected"), 260.0, &boxes)).map(|n| (mask ^ 1 << BUTTONS[n].0).to_string())
        }
    }
}

/// Buttons that a chord or the gyro can wait for, with their bit in the file.
const BUTTONS: [(u32, &str); 27] = [
    (25, "Left Trigger Soft Pull"), (1, "Left Trigger Full Pull"), (24, "Right Trigger Soft Pull"), (0, "Right Trigger Full Pull"), (3, "Left Bumper"), (2, "Right Bumper"),
    (7, "A Button"), (5, "B Button"), (6, "X Button"), (4, "Y Button"), (8, "DPad Up"), (11, "DPad Down"), (10, "DPad Left"), (9, "DPad Right"),
    (22, "Left Stick Click"), (26, "Right Stick Click"), (30, "Left Stick Deflect"), (31, "Right Stick Deflect"), (14, "Menu Button"), (12, "View Button"),
    (15, "Left Grip"), (16, "Right Grip"), (41, "Upper Left Grip"), (42, "Upper Right Grip"), (19, "Left Pad Touch"), (20, "Right Pad Touch"), (27, "Whole Pad Touch"),
];

impl Open {
    pub(super) fn edit_page(&mut self, ui: &mut Ui, ctx: &mut Ctx, part: Part) {
        let layout = Compiled::read(&self.draft());
        if part == Part::Sets {
            self.sets_page(ui, &layout);
        } else {
            let mut set = self.set.min(layout.sets.len() - 1);
            set_tabs(ui, &layout, &mut set);
            self.set = set;
            for source in part.sources().iter().filter(|source| self.has(**source, "")).collect::<Vec<_>>() {
                self.source_cards(ui, ctx, &layout, *source);
            }
            if part == Part::Buttons {
                self.switch_cards(ui, ctx, &layout);
            }
        }
        self.command_dialog(ui, ctx, &layout);
        self.timing_dialog(ui, ctx, &layout);
        self.tuning_dialog(ui, ctx, &layout);
        self.rename_dialog(ui, ctx, &layout);
        self.remove_dialog(ui, ctx, &layout);
    }

    /// Does a connected controller have this part? Without a controller every part can be set up.
    fn has(&self, source: Source, input: &str) -> bool {
        let PadParts { trackpads: [left, right, center], gyro, capture, grips } = self.parts;
        match (source, input) {
            (Source::LeftPad, _) => left,
            (Source::RightPad, _) => right,
            (Source::CenterPad, _) => center,
            (Source::Gyro, _) => gyro,
            (_, "button_capture") => capture,
            (_, "button_back_right_upper") => grips & 1 != 0,
            (_, "button_back_left_upper") => grips & 2 != 0,
            (_, "button_back_right") => grips & 4 != 0,
            (_, "button_back_left") => grips & 8 != 0,
            _ => true,
        }
    }

    /// Is there anything on this page?
    pub(super) fn shows(&self, part: Part) -> bool {
        part == Part::Sets || part.sources().iter().any(|source| self.has(*source, ""))
    }

    /// The group of a source in the set on the page. A layer shows only what it changes.
    fn group_of<'a>(&self, layout: &'a Compiled, source: Source) -> Option<&'a Group> {
        group_in(layout, self.set, source)
    }

    /// The group that has the click of a stick now: a layer without one leaves it to its set.
    fn click_of(&self, layout: &Compiled, source: Source) -> Option<String> {
        let group = self.group_of(layout, source).or_else(|| group_in(layout, layout.base_of(self.set), source));
        group.filter(|_| source.stick()).map(|group| group.id.clone())
    }

    fn source_cards(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled, source: Source) {
        s::group_title(ui, source_name(source));
        let group = self.group_of(layout, source);
        self.behavior_card(ui, ctx, layout, source, group, false);
        // Also in the frame of a new behavior, with what was there before: a page that is short for one frame loses its place.
        if let Some(group) = group {
            self.group_inputs(ui, ctx, layout, source, group);
        }
        // What the part does while the button of a mode shift is down.
        for id in self.draft().groups_of(self.set, source, true) {
            let Some(group) = layout.group_id(&id).map(|at| &layout.groups[at]) else { continue };
            s::group_title(ui, &t!("Mode Shift - {part}", part = source_name(source)));
            ui.push_id(&id, |ui| {
                self.behavior_card(ui, ctx, layout, source, Some(group), true);
                self.group_inputs(ui, ctx, layout, source, group);
            });
        }
    }

    /// What a part does as a whole, and the way to its settings.
    fn behavior_card(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled, source: Source, group: Option<&Group>, shift: bool) {
        let layer = layout.sets[self.set].layer && !shift;
        let old = group.map_or(Mode::Disabled, |g| g.mode.clone());
        let mut modes: Vec<Mode> = modes_of(source).to_vec();
        if !modes.contains(&old) {
            modes.push(old.clone());
        }
        let names: Vec<String> = modes.iter().map(mode_name).collect();
        let mut rows: Vec<(usize, &str)> = names.iter().enumerate().map(|(n, name)| (n, name.as_str())).collect();
        if layer {
            rows.push((modes.len(), t!("From the action set")));
        }
        let was = if layer && group.is_none() { modes.len() } else { modes.iter().position(|m| *m == old).unwrap_or(0) };
        let mut at = was;
        let tune = group.is_some() && !mode_settings(&old, source).is_empty();
        let clicked = s::setting(ui, &t!("{part} Behavior", part = source_name(source)), "", |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let gear = tune && s::icon_button(ui, icons::GEAR, t!("Settings"), false, 0, 34.0).clicked();
            s::choose(ui, &mut at, &rows);
            gear
        });
        if clicked && let Some(group) = group {
            self.editor.tuning = Some((group.id.clone(), source, old.clone()));
        }
        if at == was {
            return;
        }
        let set = self.set;
        match (modes.get(at).cloned(), group.filter(|_| shift)) {
            (Some(mode), Some(group)) => self.change(ctx, |doc| {
                let click = source.stick().then_some(group.id.as_str());
                new_way(doc, source, &old, &mode, click, |doc| {
                    doc.set_group_mode(&group.id, &mode);
                    group.id.clone()
                });
            }),
            (Some(mode), None) => {
                let click = self.click_of(layout, source);
                self.change(ctx, |doc| _ = new_way(doc, source, &old, &mode, click.as_deref(), |doc| doc.set_mode(set, source, &mode)));
            }
            (None, _) => self.change(ctx, |doc| doc.unbind(set, source)),
        }
    }

    fn group_inputs(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled, source: Source, group: &Group) {
        let mut inputs: Vec<&str> = inputs_of(source, &group.mode).to_vec();
        for input in &group.inputs {
            if !inputs.contains(&input.name.as_str()) {
                inputs.push(&input.name);
            }
        }
        for input in inputs {
            self.input_cards(ui, ctx, layout, source, group, input);
        }
        if matches!(group.mode, Mode::RadialMenu | Mode::TouchMenu) && s::button(ui, t!("Add Virtual Menu Entry"), Look::Grey).clicked() {
            // The entry 0 of a radial menu is its middle.
            let first = usize::from(group.mode == Mode::RadialMenu);
            let next = group.inputs.iter().filter_map(|i| i.name.strip_prefix("touch_menu_button_")?.parse::<usize>().ok()).max().map_or(first, |n| n + 1);
            let place = Place { source, group: group.id.clone(), input: format!("touch_menu_button_{next}"), activator: 0, binding: 0 };
            self.editor.choose = Some((place, Tab::Keyboard));
        }
    }

    fn switch_cards(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled) {
        let empty = Group { id: String::new(), mode: Mode::Switches, settings: Settings::default(), inputs: Vec::new(), actions: Vec::new() };
        let group = self.group_of(layout, Source::Switches).unwrap_or(&empty);
        for (title, inputs) in SWITCHES {
            let inputs: Vec<_> = inputs.iter().filter(|input| self.has(Source::Switches, input)).collect();
            if inputs.is_empty() {
                continue;
            }
            s::group_title(ui, &i18n::tr_dyn(title));
            for input in inputs {
                self.input_cards(ui, ctx, layout, Source::Switches, group, input);
            }
        }
    }

    /// One card for each activator of an input: what it is called, its command, its menu.
    fn input_cards(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled, source: Source, group: &Group, input: &str) {
        let none = Vec::new();
        let activators = group.inputs.iter().find(|i| i.name == input).map_or(&none, |i| &i.activators);
        let name = input_name(source, &group.mode, input);
        let place = |activator, binding| Place { source, group: group.id.clone(), input: input.into(), activator, binding };
        if activators.is_empty() {
            if s::setting(ui, &name, "", |ui| command_button(ui, t!("Add command"))).clicked() {
                self.editor.choose = Some((place(0, 0), Tab::Gamepad));
            }
            return;
        }
        for (n, act) in activators.iter().enumerate() {
            let label = if n == 0 { name.clone() } else { String::from("    ↳  ") + activator_name(act.kind) };
            let kind = if n == 0 && act.kind != ActivatorKind::Full { activator_name(act.kind) } else { "" };
            let mut picked = None;
            let more = s::setting_row(ui, &label, kind, "", |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let more = s::icon_button(ui, icons::GEAR, t!("Settings"), false, 0, 34.0);
                if act.kind == ActivatorKind::Analog {
                    ui.add_enabled_ui(false, |ui| command_button(ui, &axis_name(act)));
                    return more;
                }
                let each = ui.available_width() / act.bindings.len().max(1) as f32 - 28.0 - 8.0;
                for (b, binding) in act.bindings.iter().enumerate().rev() {
                    let name = binding_name(binding, layout);
                    let shown = fitting(ui, &name, each);
                    let resp = command_button(ui, &shown);
                    let resp = if shown == name { resp } else { resp.on_hover_text(name) };
                    if resp.clicked() {
                        picked = Some(b);
                    }
                }
                if act.bindings.is_empty() && command_button(ui, t!("Add command")).clicked() {
                    picked = Some(0);
                }
                more
            });
            if let Some(b) = picked {
                let tab = act.bindings.get(b).map_or(Tab::Gamepad, |b| tab_of(&b.output));
                self.editor.choose = Some((place(n, b), tab));
            }
            let mut new = None;
            s::menu_under(&more, 4, |ui| {
                ui.set_min_width(220.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let line = |ui: &mut Ui, on: bool, label: &str| {
                    let clicked = ui.add_enabled_ui(on, |ui| s::menu_item(ui, label)).inner.clicked();
                    if clicked {
                        ui.close();
                    }
                    clicked
                };
                if line(ui, true, t!("Settings")) {
                    self.editor.timing = Some(place(n, 0));
                }
                if line(ui, act.kind != ActivatorKind::Analog, t!("Add sub command")) {
                    self.editor.choose = Some((place(n, act.bindings.len()), Tab::Gamepad));
                }
                if line(ui, act.bindings.len() == 1, t!("Rename command")) {
                    self.editor.rename = Some(Rename::Command(place(n, 0), act.bindings[0].label.clone()));
                }
                s::menu_line(ui);
                if line(ui, true, t!("Add extra command")) {
                    let has = |kind| activators.iter().any(|a| a.kind == kind);
                    // The next press that the button does not have yet.
                    let kind = [ActivatorKind::Long, ActivatorKind::Double, ActivatorKind::Chord].into_iter().find(|k| !has(*k)).unwrap_or(ActivatorKind::Full);
                    let mut list = activators.clone();
                    list.push(Activator { kind, settings: Settings::default(), bindings: vec![Binding::new(Output::Unassigned, "")] });
                    new = Some(list);
                }
                if line(ui, true, if n == 0 { t!("Remove this command") } else { t!("Delete extra command") }) {
                    let mut list = activators.clone();
                    list.remove(n);
                    new = Some(list);
                }
            });
            if let Some(list) = new {
                self.write(ctx, source, &group.id, input, list);
                return;
            }
        }
    }

    /// Write the activators of an input, in a group that is made when the set has none for the source.
    fn write(&mut self, ctx: &mut Ctx, source: Source, group: &str, input: &str, list: Vec<Activator>) {
        let set = self.set;
        self.change(ctx, |doc| {
            let group = if group.is_empty() { doc.set_mode(set, source, &Mode::usual(source)) } else { group.to_owned() };
            doc.set_activators(&group, input, &list);
        });
    }

    fn activators(&self, layout: &Compiled, place: &Place) -> Vec<Activator> {
        let group = layout.group_id(&place.group).map(|at| &layout.groups[at]);
        group.and_then(|g| g.inputs.iter().find(|i| i.name == place.input)).map(|i| i.activators.clone()).unwrap_or_default()
    }

    fn command_dialog(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled) {
        let Some((place, mut tab)) = self.editor.choose.take() else { return };
        let mode = layout.group_id(&place.group).map_or(Mode::Switches, |at| layout.groups[at].mode.clone());
        let name = input_name(place.source, &mode, &place.input);
        let mut picked: Option<Output> = None;
        let mut shift: Option<(Source, Mode)> = None;
        let modal = w::modal(ui.ctx(), Id::unique("steam-layout-command")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 700.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            s::dialog_title(ui, &t!("Select a command for {input}", input = name), false);
            let mut tabs = vec![(Tab::Gamepad, t!("Gamepad")), (Tab::Keyboard, t!("Keyboard")), (Tab::Mouse, t!("Mouse"))];
            if layout.native {
                tabs.push((Tab::Game, t!("Game Actions")));
            }
            tabs.extend([(Tab::Sets, t!("Action Sets")), (Tab::Camera, t!("Camera|layout")), (Tab::System, t!("System|layout"))]);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (this, label) in tabs {
                    if s::chip(ui, label, None, tab == this, None).clicked() {
                        tab = this;
                    }
                }
            });
            s::gap(ui, 14.0);
            s::dialog_body(ui, |ui| {
                let mut row = |ui: &mut Ui, list: Vec<Output>| {
                    if list.is_empty() {
                        return;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        for output in list {
                            if command_button(ui, &output_name(&output, layout)).clicked() {
                                picked = Some(output);
                            }
                        }
                    });
                    s::gap(ui, 12.0);
                };
                match tab {
                    Tab::Gamepad => {
                        for list in GAMEPAD {
                            row(ui, list.iter().map(|c| Output::Pad(*c)).collect());
                        }
                    }
                    Tab::Keyboard => {
                        let keys: Vec<u16> = all_keys().collect();
                        let of = |wanted: &dyn Fn(u16) -> bool| keys.iter().copied().filter(|vk| wanted(*vk)).map(Output::Key).collect::<Vec<_>>();
                        let letters = |vk: u16| (0x41..=0x5a).contains(&vk);
                        let digits = |vk: u16| (0x30..=0x39).contains(&vk);
                        let functions = |vk: u16| (0x70..=0x87).contains(&vk);
                        let numpad = |vk: u16| (0x60..=0x6f).contains(&vk) || vk == 0x90;
                        let media = |vk: u16| (0xad..=0xb3).contains(&vk);
                        // The three without a side are what an older Aurora wrote.
                        let rest = |vk: u16| !(letters(vk) || digits(vk) || functions(vk) || numpad(vk) || media(vk) || (0x10..=0x12).contains(&vk));
                        for (title, list) in [("", of(&letters)), ("", of(&digits)), ("", of(&rest)), ("", of(&functions)), (t!("Numpad|layout"), of(&numpad)), (t!("Media|layout"), of(&media))] {
                            if !title.is_empty() {
                                s::field_title(ui, title);
                            }
                            row(ui, list);
                        }
                    }
                    Tab::Mouse => {
                        row(ui, (1..=5).map(Output::MouseButton).collect());
                        row(ui, vec![Output::Wheel(1), Output::Wheel(-1)]);
                    }
                    Tab::Game => {
                        let mut list: Vec<Output> = self.document().map(LayoutDocument::native_actions).unwrap_or_default().into_iter().map(|(set, action)| Output::Native(set, action)).collect();
                        list.sort();
                        row(ui, list);
                    }
                    Tab::Sets => {
                        let sets = |layer: bool| layout.sets.iter().enumerate().filter(move |(_, s)| s.layer == layer).map(|(n, _)| n + 1);
                        row(ui, sets(false).map(Output::Set).collect());
                        for make in [Output::HoldLayer as fn(usize) -> Output, Output::AddLayer, Output::RemoveLayer] {
                            row(ui, sets(true).map(make).collect());
                        }
                        s::field_title(ui, t!("Mode Shift"));
                        s::text(ui, t!("While the button is down, another part of the controller works in another way."), 13.0, 18.0, s::TEXT_DIM);
                        s::gap(ui, 8.0);
                        for source in [Source::RightStick, Source::LeftStick, Source::RightPad, Source::LeftPad, Source::Diamond, Source::Dpad, Source::Gyro].into_iter().filter(|s| *s != place.source && self.has(*s, "")) {
                            let modes: Vec<&Mode> = modes_of(source).iter().collect();
                            let names: Vec<String> = modes.iter().map(|m| mode_name(m)).collect();
                            let rows: Vec<(usize, &str)> = names.iter().enumerate().map(|(n, name)| (n, name.as_str())).collect();
                            let now = usize::MAX;
                            if let Some(n) = s::setting(ui, source_name(source), "", |ui| s::pick(ui, now, &rows, t!("Choose…"))) {
                                shift = Some((source, modes[n].clone()));
                            }
                        }
                    }
                    Tab::Camera => row(ui, vec![Output::Turn(360, 1000), Output::Turn(180, 250), Output::Horizon(180, 66, 90)]),
                    Tab::System => row(ui, vec![Output::Screenshot, Output::Unassigned]),
                }
            });
            s::dialog_buttons(ui, &[(t!("Cancel"), Look::Grey, true)])
        });
        if picked.is_none() && shift.is_none() {
            if modal.inner.is_none() && !modal.should_close() {
                self.editor.choose = Some((place, tab));
            }
            return;
        }
        let mut list = self.activators(layout, &place);
        if list.is_empty() {
            list.push(Activator { kind: ActivatorKind::Full, settings: Settings::default(), bindings: Vec::new() });
        }
        let (set, n) = (self.set, place.activator.min(list.len() - 1));
        let click = shift.as_ref().and_then(|(source, _)| self.click_of(layout, *source));
        self.change(ctx, |doc| {
            let output = match shift {
                Some((source, mode)) => {
                    let group = new_way(doc, source, &Mode::Disabled, &mode, click.as_deref(), |doc| doc.shift_group(set, source, &mode));
                    Output::Shift(source, group)
                }
                None => picked.unwrap_or(Output::Unassigned),
            };
            // The menu over the game shows the name of an entry, and would have only the command to show without one.
            let entry = place.input.starts_with("touch_menu_button_") && output != Output::Unassigned;
            let name = if entry { output_name(&output, &Compiled::read(doc)) } else { String::new() };
            let binding = Binding::new(output, &name);
            match list[n].bindings.get_mut(place.binding) {
                Some(old) => *old = binding,
                None => list[n].bindings.push(binding),
            }
            let group = if place.group.is_empty() { doc.set_mode(set, place.source, &Mode::usual(place.source)) } else { place.group.clone() };
            doc.set_activators(&group, &place.input, &list);
        });
    }

    fn timing_dialog(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled) {
        let Some(place) = self.editor.timing.clone() else { return };
        let list = self.activators(layout, &place);
        let Some(act) = list.get(place.activator) else {
            self.editor.timing = None;
            return;
        };
        let mode = layout.group_id(&place.group).map_or(Mode::Switches, |at| layout.groups[at].mode.clone());
        let mut new: Option<Activator> = None;
        let mut edited = act.clone();
        let modal = w::modal(ui.ctx(), Id::unique("steam-layout-activator")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 560.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            s::dialog_title(ui, &t!("{input} Settings", input = input_name(place.source, &mode, &place.input)), false);
            s::gap(ui, 8.0);
            s::dialog_body(ui, |ui| {
                let analog = matches!(place.source, Source::LeftTrigger | Source::RightTrigger) || place.source.stick() || place.source.pad();
                let kinds: Vec<(ActivatorKind, &str)> = ActivatorKind::ALL.iter().map(|(k, _)| *k).filter(|k| analog || !matches!(k, ActivatorKind::Soft | ActivatorKind::Analog)).map(|k| (k, activator_name(k))).collect();
                if s::setting(ui, t!("Activation|layout"), "", |ui| s::choose(ui, &mut edited.kind, &kinds)) {
                    new = Some(edited.clone());
                }
                for setting in activator_settings(act.kind) {
                    if let Some(value) = setting_card(ui, setting, &act.settings) {
                        let mut one = act.clone();
                        put(&mut one.settings, setting, value);
                        new = Some(one);
                    }
                }
            });
            s::dialog_buttons(ui, &[(t!("Close"), Look::Grey, true)])
        });
        if modal.inner.is_some() || modal.should_close() {
            self.editor.timing = None;
        }
        if let Some(act) = new {
            let mut list = list.clone();
            list[place.activator] = act;
            self.write(ctx, place.source, &place.group, &place.input, list);
        }
    }

    fn tuning_dialog(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled) {
        let Some((id, source, mode)) = self.editor.tuning.clone() else { return };
        let Some(group) = layout.group_id(&id).map(|at| &layout.groups[at]) else {
            self.editor.tuning = None;
            return;
        };
        let mut new = None;
        let now = complete(source, &mode, &group.settings);
        let modal = w::modal(ui.ctx(), Id::unique("steam-layout-mode")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 600.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            s::dialog_title(ui, &t!("{input} Settings", input = source_name(source)), false);
            s::dialog_body(ui, |ui| {
                for (title, settings) in mode_settings(&mode, source) {
                    s::group_title(ui, &i18n::tr_dyn(title));
                    for setting in settings {
                        if let Some(value) = setting_card(ui, setting, &now) {
                            new = Some((setting.key, value));
                        }
                    }
                }
            });
            s::dialog_buttons(ui, &[(t!("Close"), Look::Grey, true)])
        });
        if modal.inner.is_some() || modal.should_close() {
            self.editor.tuning = None;
        }
        if let Some((key, value)) = new {
            self.change(ctx, |doc| {
                doc.set_setting(&id, key, Some(&value));
                if key == "gyro_ratchet_button_mask" {
                    doc.set_setting(&id, "gyro_button", None);
                }
            });
        }
    }

    fn rename_dialog(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled) {
        let Some(mut rename) = self.editor.rename.take() else { return };
        let title = match &rename {
            Rename::Set(n, _) if layout.sets.get(*n).is_some_and(|s| s.layer) => t!("Rename Layer").to_string(),
            Rename::Set(..) => t!("Rename Set").into(),
            Rename::NewSet(_) => t!("Add Action Set").into(),
            Rename::NewLayer(n, _) => t!("Add Layer to set {name}", name = layout.sets.get(*n).map_or("", set_name)),
            Rename::Command(..) => t!("Rename command").into(),
        };
        let (Rename::Set(_, name) | Rename::NewSet(name) | Rename::NewLayer(_, name) | Rename::Command(_, name)) = &mut rename;
        let modal = w::modal(ui.ctx(), Id::unique("steam-layout-name")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 460.0));
            s::dialog_title(ui, &title, false);
            let field = s::input(ui, name, "", ui.available_width(), false);
            if w::autofocus(&field, true) {
                // What is typed takes the place of the name that is there.
                let mut state = egui::TextEdit::load_state(ui.ctx(), field.id).unwrap_or_default();
                let end = egui::text::CCursor::new(name.chars().count());
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
                state.store(ui.ctx(), field.id);
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let button = s::dialog_buttons(ui, &[(t!("OK"), Look::Blue, true), (t!("Cancel"), Look::Grey, true)]);
            if entered { Some(0) } else { button }
        });
        // A name that a file cannot hold is none.
        let some = |name: &str| name.chars().any(|c| c != '#' && !c.is_whitespace());
        match modal.inner {
            Some(0) => match rename {
                // The name on the page can be a translation, which must not get into the file.
                Rename::Set(n, name) if layout.sets.get(n).is_some_and(|set| set_name(set) == name) => {}
                Rename::Set(n, name) if some(&name) => self.change(ctx, |doc| doc.rename_set(n, &name)),
                Rename::NewSet(name) if some(&name) => {
                    let copy = layout.base_of(self.set);
                    let mut made = 0;
                    self.change(ctx, |doc| made = doc.add_set(&name, Some(copy)));
                    self.set = made;
                }
                Rename::NewLayer(n, name) if some(&name) => {
                    let mut made = 0;
                    self.change(ctx, |doc| made = doc.add_layer(n, &name));
                    self.set = made;
                }
                Rename::Command(place, name) => {
                    let mut list = self.activators(layout, &place);
                    if let Some(binding) = list.get_mut(place.activator).and_then(|a| a.bindings.get_mut(place.binding)).filter(|b| b.label != name) {
                        *binding = binding.named(&name);
                        self.write(ctx, place.source, &place.group, &place.input, list);
                    }
                }
                _ => {}
            },
            None if !modal.should_close() => self.editor.rename = Some(rename),
            _ => {}
        }
    }

    fn remove_dialog(&mut self, ui: &mut Ui, ctx: &mut Ctx, layout: &Compiled) {
        let Some(n) = self.editor.remove.take() else { return };
        let Some(set) = layout.sets.get(n) else { return };
        let name = set_name(set);
        let (title, question) = if set.layer {
            (t!("Remove Layer: {name}", name = name), t!("Remove the layer {name} from the layout?", name = name))
        } else {
            (t!("Remove Set: {name}", name = name), t!("Remove the set {name} from the layout?", name = name))
        };
        let modal = w::modal(ui.ctx(), Id::unique("steam-layout-remove")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 460.0));
            s::dialog_title(ui, &title, true);
            s::dialog_text(ui, &question);
            s::dialog_buttons(ui, &[(t!("Remove|steam"), Look::Red, true), (t!("Cancel"), Look::Grey, true)])
        });
        match modal.inner {
            Some(0) => {
                self.change(ctx, |doc| doc.remove_set(n));
                self.set = 0;
            }
            None if !modal.should_close() => self.editor.remove = Some(n),
            _ => {}
        }
    }

    fn sets_page(&mut self, ui: &mut Ui, layout: &Compiled) {
        for (n, set) in layout.sets.iter().enumerate() {
            let parent = set.parent.as_ref().and_then(|p| layout.sets.iter().find(|s| s.name == *p)).map(set_name);
            let help = if set.layer { t!("Layer of {set}", set = parent.unwrap_or_default()) } else { String::new() };
            let lone = !set.layer && layout.sets.iter().filter(|s| !s.layer).count() < 2;
            s::setting(ui, set_name(set), &help, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui.add_enabled_ui(!lone, |ui| s::card_button(ui, if set.layer { t!("Remove Layer") } else { t!("Remove Set") })).inner.clicked() {
                    self.editor.remove = Some(n);
                }
                if s::card_button(ui, t!("Rename")).clicked() {
                    self.editor.rename = Some(Rename::Set(n, set_name(set).into()));
                }
                if !set.layer && s::card_button(ui, t!("Add Layer")).clicked() {
                    self.editor.rename = Some(Rename::NewLayer(n, t!("New {name} layer", name = set_name(set))));
                }
            });
        }
        s::gap(ui, 8.0);
        if s::button(ui, t!("Add Action Set"), Look::Blue).clicked() {
            self.editor.rename = Some(Rename::NewSet(t!("New set").into()));
        }
        s::gap(ui, 10.0);
        s::text(ui, t!("A new action set starts as a copy of the one that was on the pages before. A layer starts empty and changes only what you give it."), 13.0, 18.0, s::TEXT_DIM);
    }

    /// The settings that players look for most, without the way through the editor.
    pub(super) fn quick_settings(&mut self, ui: &mut Ui, ctx: &mut Ctx, doc: &LayoutDocument) {
        let layout = Compiled::read(doc);
        let stick = self.group_of(&layout, Source::RightStick).filter(|g| g.actions.is_empty());
        let gyro = self.group_of(&layout, Source::Gyro).filter(|_| self.has(Source::Gyro, ""));
        let mouse = stick.filter(|g| g.mode == Mode::JoystickMouse || g.settings.number("output_joystick") == Some(2.0));
        let turns = gyro.filter(|g| g.mode == Mode::GyroToMouse).or(stick.filter(|g| g.mode == Mode::FlickStick));
        let moves = gyro.filter(|g| matches!(g.mode, Mode::GyroToMouse | Mode::GyroToJoystick));
        let groups = [mouse, stick.filter(|g| matches!(g.mode, Mode::JoystickMove | Mode::JoystickMouse)), moves, moves, turns];
        if groups.iter().all(Option::is_none) {
            return;
        }
        s::group_title(ui, t!("Quick Settings"));
        let mut new = None;
        for (setting, group) in QUICK.iter().zip(groups) {
            let Some(group) = group else { continue };
            if let Some(value) = ui.push_id(setting.label, |ui| setting_card(ui, setting, &group.settings)).inner {
                new = Some((group.id.clone(), setting.key, value));
            }
        }
        if let Some((group, key, value)) = new {
            self.change(ctx, |doc| doc.set_setting(&group, key, Some(&value)));
        }
    }
}

/// Put a value into the settings of an activator. One that names buttons by bits takes the older number away.
fn put(settings: &mut Settings, setting: &Setting, value: String) {
    settings.0.retain(|(key, _)| key != setting.key && !(setting.key == "gyro_ratchet_button_mask" && key == "chord_button"));
    settings.0.push((setting.key.into(), value));
}

const GAMEPAD: [&[Control]; 4] = [
    &[Control::A, Control::B, Control::X, Control::Y, Control::LB, Control::RB, Control::LT, Control::RT],
    &[Control::Start, Control::Back, Control::L3, Control::R3],
    &[Control::Up, Control::Down, Control::Left, Control::Right],
    &[
        Control::LeftStickUp, Control::LeftStickDown, Control::LeftStickLeft, Control::LeftStickRight,
        Control::RightStickUp, Control::RightStickDown, Control::RightStickLeft, Control::RightStickRight,
    ],
];

fn tab_of(output: &Output) -> Tab {
    match output {
        Output::Key(_) => Tab::Keyboard,
        Output::MouseButton(_) | Output::Wheel(_) | Output::MouseMove | Output::Cursor(..) => Tab::Mouse,
        Output::Native(..) => Tab::Game,
        Output::Set(_) | Output::AddLayer(_) | Output::RemoveLayer(_) | Output::HoldLayer(_) | Output::Shift(..) => Tab::Sets,
        Output::Turn(..) | Output::Horizon(..) => Tab::Camera,
        Output::Screenshot | Output::Other(_) => Tab::System,
        Output::Pad(_) | Output::Unassigned => Tab::Gamepad,
    }
}

/// Give a part another way of working. `make` names the group that has it. The click of a stick is a button of its own,
/// which stays as it is in the group `click`.
fn new_way(doc: &mut LayoutDocument, source: Source, old: &Mode, mode: &Mode, click: Option<&str>, make: impl FnOnce(&mut LayoutDocument) -> String) -> String {
    let before = doc.clone();
    let group = make(doc);
    first_commands(doc, &group, source, old, mode);
    if let Some(from) = click.filter(|_| *mode != Mode::Disabled) {
        doc.copy_input("click", &group, &before, from);
    }
    group
}

/// A part that changes its way of working starts with commands that make sense for it, as in Steam:
/// four keys for a direction pad, the click of a stick.
fn first_commands(doc: &mut LayoutDocument, group: &str, source: Source, old: &Mode, mode: &Mode) {
    let layout = Compiled::read(doc);
    let Some(now) = layout.group_id(group).map(|at| &layout.groups[at]) else { return };
    if !now.inputs.is_empty() || old == mode {
        return;
    }
    let one = |output| [Activator { kind: ActivatorKind::Full, settings: Settings::default(), bindings: vec![Binding::new(output, "")] }];
    let mut give = |input: &str, output: Output| doc.set_activators(group, input, &one(output));
    match mode {
        Mode::Dpad => {
            for (input, control) in [("dpad_north", Control::Up), ("dpad_south", Control::Down), ("dpad_west", Control::Left), ("dpad_east", Control::Right)] {
                give(input, Output::Pad(control));
            }
        }
        Mode::FourButtons => {
            for (input, control) in [("button_a", Control::A), ("button_b", Control::B), ("button_x", Control::X), ("button_y", Control::Y)] {
                give(input, Output::Pad(control));
            }
        }
        Mode::ScrollWheel => {
            give("scroll_clockwise", Output::Wheel(-1));
            give("scroll_counterclockwise", Output::Wheel(1));
        }
        Mode::AbsoluteMouse if source.pad() => give("click", Output::MouseButton(1)),
        Mode::Trigger => {
            doc.set_setting(group, "output_trigger", Some(if source == Source::LeftTrigger { "1" } else { "2" }));
            return;
        }
        _ => {}
    }
    let click = match source {
        Source::LeftStick => Control::L3,
        Source::RightStick => Control::R3,
        _ => return,
    };
    if !matches!(mode, Mode::Disabled) {
        give("click", Output::Pad(click));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_settings() -> Vec<(Source, Mode, &'static Setting)> {
        let modes = |source: Source| modes_of(source).iter().map(move |mode| (source, mode));
        let of_modes = Source::ALL.into_iter().flat_map(modes).flat_map(|(source, mode)| {
            mode_settings(mode, source).into_iter().flat_map(|group| group.1).map(move |setting| (source, mode.clone(), setting))
        });
        of_modes.collect()
    }

    #[test]
    fn the_engine_knows_every_setting_that_can_be_changed_here() {
        let read = |doc: &LayoutDocument| Compiled::read(doc).unknown;
        for (source, mode, setting) in all_settings() {
            let mut doc = LayoutDocument::automatic();
            doc.set_binding(Control::A, &Output::Pad(Control::A));
            let group = doc.set_mode(0, source, &mode);
            doc.set_setting(&group, setting.key, Some("1"));
            assert!(read(&doc).is_empty(), "{source:?} {mode:?} {}: {:?}", setting.key, read(&doc));
        }
        for (kind, _) in ActivatorKind::ALL {
            for setting in activator_settings(kind) {
                let mut doc = LayoutDocument::automatic();
                doc.set_binding(Control::A, &Output::Pad(Control::A));
                let (group, _) = doc.active_group(0, Source::Diamond).unwrap();
                let settings = Settings(vec![(setting.key.into(), "1".into())]);
                doc.set_activators(&group, "button_a", &[Activator { kind, settings, bindings: vec![Binding::new(Output::Key(0x20), "")] }]);
                assert!(read(&doc).is_empty(), "{kind:?} {}: {:?}", setting.key, read(&doc));
            }
        }
    }

    /// The test of the translations looks at the `t!` of the code only.
    #[test]
    fn every_name_in_a_table_is_translated() {
        let words = [include_str!("../../../../crates/i18n/locales/zh.toml"), include_str!("../../../../crates/i18n/locales/steam/zh.toml")];
        let mut names: Vec<&str> = KEYS.iter().map(|k| k.1).chain(BUTTONS.iter().map(|b| b.1)).chain(SWITCHES.iter().map(|s| s.0)).collect();
        for source in Source::ALL {
            names.extend(modes_of(source).iter().flat_map(|mode| mode_settings(mode, source)).map(|group| group.0));
        }
        let settings = all_settings().into_iter().map(|s| s.2).chain(ActivatorKind::ALL.iter().flat_map(|(kind, _)| activator_settings(*kind))).chain(&QUICK);
        for setting in settings {
            names.push(setting.label);
            if let Choice(_, options) = setting.knob {
                names.extend(options.iter().map(|o| o.1));
            }
        }
        let own: Vec<String> = client::BuiltInTemplate::ALL.into_iter().map(|template| {
            let choice = BindingChoice::Template(client::TemplateChoice::BuiltIn(template));
            client::binding_document(&choice, std::path::Path::new(""), 0, 0).unwrap().title().unwrap().to_owned()
        }).collect();
        for name in names.into_iter().chain(own.iter().map(String::as_str)) {
            let key = format!("\"{}\" = ", name.replace('\\', "\\\\"));
            assert!(words.iter().any(|file| file.lines().any(|line| line.starts_with(&key))), "{name:?} has no translation");
        }
    }

    #[test]
    fn a_part_that_changes_its_way_gets_commands_that_fit() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::A, &Output::Pad(Control::A));
        let group = doc.set_mode(0, Source::RightStick, &Mode::ScrollWheel);
        first_commands(&mut doc, &group, Source::RightStick, &Mode::JoystickMove, &Mode::ScrollWheel);
        let layout = Compiled::read(&doc);
        let inputs = &layout.groups[layout.group_id(&group).unwrap()].inputs;
        assert_eq!(inputs.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["scroll_clockwise", "scroll_counterclockwise", "click"]);
        assert_eq!(inputs[2].activators[0].bindings[0].output, Output::Pad(Control::R3));
        // One that had commands of its own keeps them.
        doc.set_activators(&group, "click", &[]);
        first_commands(&mut doc, &group, Source::RightStick, &Mode::JoystickMove, &Mode::ScrollWheel);
        assert_eq!(Compiled::read(&doc).groups[layout.group_id(&group).unwrap()].inputs.len(), 2);
    }
}
