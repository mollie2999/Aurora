//! A layout ready to run: action sets, layers, groups, inputs and activators
//! with their settings, read from Steam's document. Names and values are those
//! of Steam's own files and of the settings its editor shows.

use super::{LayoutDocument, Output};
use crate::Obj;
use std::collections::{BTreeSet, HashMap};

/// A physical part of the controller that a group is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Switches,
    Diamond,
    Dpad,
    LeftStick,
    RightStick,
    LeftPad,
    RightPad,
    CenterPad,
    LeftTrigger,
    RightTrigger,
    Gyro,
}

const SOURCES: &[(&str, Source)] = &[
    ("switch", Source::Switches),
    ("button_diamond", Source::Diamond),
    ("dpad", Source::Dpad),
    ("joystick", Source::LeftStick),
    ("left_joystick", Source::LeftStick),
    ("right_joystick", Source::RightStick),
    ("left_trackpad", Source::LeftPad),
    ("right_trackpad", Source::RightPad),
    ("center_trackpad", Source::CenterPad),
    ("left_trigger", Source::LeftTrigger),
    ("right_trigger", Source::RightTrigger),
    ("gyro", Source::Gyro),
];

impl Source {
    pub const ALL: [Self; 11] = [
        Self::Diamond, Self::Dpad, Self::LeftStick, Self::RightStick, Self::LeftTrigger, Self::RightTrigger, Self::Switches,
        Self::LeftPad, Self::RightPad, Self::CenterPad, Self::Gyro,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        SOURCES.iter().find(|(n, _)| name.eq_ignore_ascii_case(n)).map(|(_, s)| *s)
    }

    pub fn name(self) -> &'static str {
        SOURCES.iter().find(|(_, s)| *s == self).map_or("", |(n, _)| n)
    }

    pub fn stick(self) -> bool {
        matches!(self, Self::LeftStick | Self::RightStick)
    }

    pub fn pad(self) -> bool {
        matches!(self, Self::LeftPad | Self::RightPad | Self::CenterPad)
    }

    /// The part on the right hand, which drives the right stick when a layout names none.
    pub fn right(self) -> bool {
        matches!(self, Self::RightStick | Self::RightPad)
    }
}

macro_rules! modes {
    ($($id:ident => $name:literal),+ $(,)?) => {
        /// How a group reads its source.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum Mode { $($id),+, Other(String) }
        impl Mode {
            pub fn parse(name: &str) -> Self {
                match name.to_ascii_lowercase().as_str() {
                    $($name => Self::$id,)+
                    "none" => Self::Disabled,
                    "relative_mouse" => Self::AbsoluteMouse,
                    other => Self::Other(other.into()),
                }
            }
            pub fn name(&self) -> &str {
                match self { $(Self::$id => $name,)+ Self::Other(name) => name }
            }
        }
    };
}

modes! {
    Disabled => "disabled",
    Dpad => "dpad",
    FourButtons => "four_buttons",
    JoystickMove => "joystick_move",
    JoystickMouse => "joystick_mouse",
    JoystickCamera => "joystick_camera",
    AbsoluteMouse => "absolute_mouse",
    MouseJoystick => "mouse_joystick",
    MouseRegion => "mouse_region",
    ScrollWheel => "scrollwheel",
    Swipe => "2dscroll",
    Trigger => "trigger",
    Switches => "switches",
    SingleButton => "single_button",
    TouchMenu => "touch_menu",
    RadialMenu => "radial_menu",
    FlickStick => "flickstick",
    GyroToMouse => "gyro_to_mouse",
    GyroToJoystick => "gyro_to_joystick",
    GyroToDeflection => "gyro_to_joystick_deflection",
    // Single directions of a stick beside its own movement: the layouts of an older Aurora.
    Directions => "aurora_directions",
}

impl Mode {
    /// What a part is by nature.
    pub fn usual(source: Source) -> Self {
        match source {
            Source::Switches => Self::Switches,
            Source::Diamond => Self::FourButtons,
            Source::Dpad => Self::Dpad,
            Source::LeftStick | Source::RightStick => Self::Directions,
            Source::LeftTrigger | Source::RightTrigger => Self::Trigger,
            Source::LeftPad | Source::RightPad | Source::CenterPad => Self::SingleButton,
            Source::Gyro => Self::Disabled,
        }
    }
}

/// The settings of a group or an activator, in the order of the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings(pub Vec<(String, String)>);

impl Settings {
    fn read(obj: Option<&Obj>) -> Self {
        Self(obj.into_iter().flat_map(Obj::iter).filter_map(|(k, v)| Some((k.to_ascii_lowercase(), v.as_str()?.trim().to_string()))).collect())
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// A number of the file. One far beyond every range of Steam's editor counts as none: a sum with it would leave the
    /// range of a float.
    pub fn number(&self, key: &str) -> Option<f32> {
        match self.text(key)? {
            "true" => Some(1.0),
            "false" => Some(0.0),
            value => value.parse::<f32>().ok().filter(|n| n.abs() <= 1e6),
        }
    }

    pub fn or(&self, key: &str, usual: f32) -> f32 {
        self.number(key).unwrap_or(usual)
    }

    pub fn on(&self, key: &str, usual: bool) -> bool {
        self.number(key).map_or(usual, |n| n != 0.0)
    }

    /// A set of buttons, one bit each. It does not fit a float.
    pub fn mask(&self, key: &str) -> u64 {
        self.text(key).and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    /// These settings with those of `top` in place where both have one.
    pub fn under(&self, top: &Self) -> Self {
        let kept = self.0.iter().filter(|(k, _)| top.text(k).is_none());
        Self(kept.chain(&top.0).cloned().collect())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivatorKind {
    Full,
    Soft,
    Long,
    Double,
    Start,
    Release,
    Chord,
    Analog,
}

impl ActivatorKind {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Full, "Full_Press"), (Self::Double, "Double_Press"), (Self::Long, "Long_Press"), (Self::Start, "Start_Press"),
        (Self::Release, "release"), (Self::Soft, "Soft_Press"), (Self::Chord, "chord"), (Self::Analog, "analog"),
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(kind, _)| *kind)
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(kind, _)| *kind == self).map_or("", |(_, n)| n)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub output: Output,
    /// The name its author gave the command, empty without one.
    pub label: String,
    /// As the file has it: the command, its name, its picture.
    pub text: String,
}

impl Binding {
    pub fn new(output: Output, label: &str) -> Self {
        Self { text: format!("{}, , , ", output.encode()), label: String::new(), output }.named(label)
    }

    /// The same command under another name. The command itself and its picture stay as they are written.
    pub fn named(&self, label: &str) -> Self {
        // A comma ends a field of the file.
        let label = super::plain_text(&label.replace(',', " ")).to_owned();
        let mut fields = self.text.splitn(3, ',');
        let (command, _, picture) = (fields.next().unwrap_or_default(), fields.next(), fields.next().unwrap_or(" , "));
        Self { text: format!("{command}, {label},{picture}"), label, output: self.output.clone() }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Activator {
    pub kind: ActivatorKind,
    pub settings: Settings,
    pub bindings: Vec<Binding>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub name: String,
    pub activators: Vec<Activator>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub id: String,
    pub mode: Mode,
    pub settings: Settings,
    pub inputs: Vec<Input>,
    /// Analog actions of the game that the whole group drives.
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionSet {
    pub name: String,
    pub title: String,
    pub layer: bool,
    /// The set a layer belongs to.
    pub parent: Option<String>,
    /// (source, number of the group), as the layout starts.
    pub active: Vec<(Source, usize)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub groups: Vec<Group>,
    /// Action sets and layers in the order of the file. Commands count them from 1.
    pub sets: Vec<ActionSet>,
    /// The game reads actions of its own. What the layout does not bind reaches it as it is.
    pub native: bool,
    /// What the file holds and Aurora does not carry out, each name once.
    pub unknown: BTreeSet<String>,
}

/// Settings that the engine acts on.
const APPLIED: &[&str] = &[
    "activation_threshold", "activator_output_axis", "analog_emulation_duty_cycle_pct", "analog_emulation_period", "anti_deadzone",
    "anti_deadzone_buffer", "adaptive_threshold", "chord_button", "curve_exponent", "custom_curve_exponent", "cycle", "deadzone",
    "deadzone_enable_type", "deadzone_inner_radius", "deadzone_outer_radius", "deadzone_shape", "delay_end", "delay_start", "double_tap_time",
    "edge_binding_invert", "edge_binding_radius", "flickstick_command_binding_radius", "flickstick_forward_deadzone_angle",
    "flickstick_rotation_sensitivity", "flickstick_snap_mode", "flickstick_sweep_sensitivity", "friction", "gyro_axis", "gyro_button",
    "gyro_button_invert", "gyro_deflection_to_joystick_max", "gyro_deflection_to_joystick_min", "gyro_natural_sensitivity",
    "gyro_precision_speed", "gyro_ratchet_button_mask", "gyro_ratchet_button_requireany_or_all", "gyro_roll_scale", "gyro_speed_deadzone",
    "gyro_speed_to_joystick_max", "gyro_speed_to_joystick_min", "gyro_to_2d_conversion_style", "gyro_to_joystick_out_max",
    "gyro_to_joystick_out_min", "gyro_to_joystick_power_curve", "gyro_vertical_horizontal_ratio", "haptic_intensity", "haptic_intensity_override", "hold_repeat_inverval",
    "hold_repeats", "interruptable", "invert_x", "invert_y", "layer", "layout", "long_press_time", "mouse_dampening_trigger",
    "mouse_trigger_clamp_amount", "mousejoystick_deadzone_x", "mousejoystick_deadzone_y", "output_joystick", "output_trigger", "overlap_region",
    "position_x", "position_y", "referenced_mode", "repeat_rate", "requires_click", "rotation", "scale", "scroll_angle", "scroll_invert",
    "scroll_type", "sensitivity", "sensitivity_horiz_scale", "sensitivity_vert_scale", "toggle", "touch_menu_button_count", "touch_menu_opacity",
    "touch_menu_position_x", "touch_menu_position_y", "touch_menu_scale", "touch_menu_show_labels", "touchmenu_button_fire_type", "trackball",
    // Marks of Steam's editor, without a meaning at run time.
    "deadzone_adv_settings", "virtual_mode",
];

impl Layout {
    pub fn read(doc: &LayoutDocument) -> Self {
        let m = doc.mappings();
        let mut out = Self::default();
        let mut by_id = HashMap::new();
        for (_, group) in objects(m, "group") {
            let group = out.group(doc, group);
            // A later group with the same number wins, as it does in Steam's own list.
            by_id.insert(group.id.clone(), out.groups.len());
            out.groups.push(group);
        }
        for (_, preset) in objects(m, "preset") {
            out.preset(doc, preset, &by_id);
        }
        if out.sets.is_empty() && m.obj("group_source_bindings").is_some() {
            out.preset(doc, m, &by_id);
        }
        out.overrides(doc);
        let commands = || out.groups.iter().flat_map(|g| &g.inputs).flat_map(|i| &i.activators).flat_map(|a| &a.bindings);
        out.native = out.groups.iter().any(|g| !g.actions.is_empty()) || commands().any(|b| matches!(b.output, Output::Native(..)));
        out
    }

    /// The set that a layer lies on, or the set itself.
    pub fn base_of(&self, set: usize) -> usize {
        match self.sets.get(set).filter(|s| s.layer) {
            Some(layer) => self.sets.iter().position(|s| !s.layer && Some(&s.name) == layer.parent.as_ref()).unwrap_or(0),
            None => set,
        }
    }

    fn group(&mut self, doc: &LayoutDocument, o: &Obj) -> Group {
        let mode = Mode::parse(o.str("mode").unwrap_or("disabled"));
        let settings = Settings::read(o.obj("settings"));
        if let Mode::Other(name) = &mode && name != "reference" {
            self.unknown.insert(format!("mode {name}"));
        }
        self.settings(&settings);
        let mut inputs: Vec<Input> = Vec::new();
        for (name, input) in o.obj("inputs").into_iter().flat_map(Obj::iter) {
            let Some(input) = input.as_obj() else { continue };
            let mut activators = Vec::new();
            for (name, act) in input.obj("activators").into_iter().flat_map(Obj::iter) {
                let Some(act) = act.as_obj() else { continue };
                let Some(kind) = ActivatorKind::parse(name) else {
                    self.unknown.insert(format!("activator {name}"));
                    continue;
                };
                let settings = Settings::read(act.obj("settings"));
                self.settings(&settings);
                let texts = act.obj("bindings").into_iter().flat_map(Obj::iter).filter(|(k, _)| k.eq_ignore_ascii_case("binding"));
                let bindings = texts.filter_map(|(_, text)| Some(self.binding(doc, text.as_str()?))).collect();
                activators.push(Activator { kind, settings, bindings });
            }
            inputs.push(Input { name: name.to_ascii_lowercase(), activators });
        }
        for (name, text) in o.obj("bindings").into_iter().flat_map(Obj::iter) {
            let Some(binding) = text.as_str().map(|text| self.binding(doc, text)) else { continue };
            let act = Activator { kind: ActivatorKind::Full, settings: Settings::default(), bindings: vec![binding] };
            inputs.push(Input { name: name.to_ascii_lowercase(), activators: vec![act] });
        }
        let actions = o.obj("gameactions").into_iter().flat_map(Obj::iter).filter_map(|(_, a)| Some(a.as_str()?.to_string())).collect();
        Group { id: o.str("id").unwrap_or_default().into(), mode, settings, inputs, actions }
    }

    fn settings(&mut self, settings: &Settings) {
        for (key, _) in settings.0.iter().filter(|(k, _)| !APPLIED.contains(&k.as_str())) {
            self.unknown.insert(format!("setting {key}"));
        }
        let button = settings.number("chord_button").map(|n| n as u32);
        if let Some(n) = button.filter(|n| super::engine::chord_bit(*n).is_none()) {
            self.unknown.insert(format!("chord_button {n}"));
        }
        let button = settings.number("gyro_button").map(|n| n as u32).filter(|n| *n != 0);
        if let Some(n) = button.filter(|n| super::engine::gyro_bit(*n).is_none()) {
            self.unknown.insert(format!("gyro_button {n}"));
        }
        // On or off is clear; no layout says on which scale the numbers between them stand.
        if let Some(n) = settings.number("gyro_roll_scale").filter(|n| *n != 0.0) {
            self.unknown.insert(format!("gyro_roll_scale {n}"));
        }
        let mask = settings.mask("gyro_ratchet_button_mask") & !super::engine::KNOWN_BITS;
        if mask != 0 {
            self.unknown.insert(format!("gyro_ratchet_button_mask {mask:#x}"));
        }
    }

    fn binding(&mut self, doc: &LayoutDocument, text: &str) -> Binding {
        let mut fields = text.split(',').map(str::trim);
        let command = fields.next().unwrap_or_default();
        let label = fields.next().unwrap_or_default();
        let label = doc.said(label).unwrap_or_default();
        let output = Output::read(command);
        if let Output::Other(command) = &output {
            let name: Vec<&str> = command.split_whitespace().take(2).collect();
            self.unknown.insert(format!("command {}", name.join(" ")));
        }
        Binding { output, label: label.into(), text: text.into() }
    }

    fn preset(&mut self, doc: &LayoutDocument, preset: &Obj, by_id: &HashMap<String, usize>) {
        let m = doc.mappings();
        let name = preset.str("name").unwrap_or("Default").to_string();
        let layer = m.obj("action_layers").and_then(|l| l.obj(&name));
        let about = layer.or_else(|| m.obj("actions").and_then(|a| a.obj(&name)));
        let mut active: Vec<(Source, usize)> = Vec::new();
        for (id, bound) in preset.obj("group_source_bindings").into_iter().flat_map(Obj::iter) {
            let mut words = bound.as_str().unwrap_or_default().split_whitespace();
            let source = words.next().unwrap_or_default();
            // Without a word after it the source is active: Steam's first format.
            let on = matches!((words.next(), words.next()), (None | Some("active"), None));
            let Some(source) = Source::parse(source) else {
                self.unknown.insert(format!("source {source}"));
                continue;
            };
            if on && let Some(group) = by_id.get(id) {
                active.push((source, *group));
            }
        }
        self.sets.push(ActionSet {
            title: about.and_then(|a| doc.said(a.str("title")?)).filter(|t| !t.is_empty()).unwrap_or(&name).into(),
            parent: about.and_then(|a| a.str("parent_set_name")).map(str::to_string),
            layer: layer.is_some(),
            name,
            active,
        });
        // Steam's first format has the buttons of a set beside its groups.
        if let Some(switches) = preset.obj("switch_bindings") {
            let group = self.group(doc, &Obj(switches.0.clone()).with("id", format!("switches {}", self.sets.len())).with("mode", "switches"));
            if let Some(set) = self.sets.last_mut() {
                set.active.push((Source::Switches, self.groups.len()));
            }
            self.groups.push(group);
        }
    }

    /// The single bindings of an older Aurora: each takes the place of what the first set has on that part.
    fn overrides(&mut self, doc: &LayoutDocument) {
        use super::Control::{LeftStick, RightStick};
        for (control, output) in doc.overrides() {
            let (source, input) = control.steam();
            let Some(source) = Source::parse(source) else { continue };
            if self.sets.is_empty() {
                self.sets.push(ActionSet { name: "Default".into(), title: "Default".into(), layer: false, parent: None, active: Vec::new() });
            }
            let old = self.sets[0].active.iter().position(|(s, _)| *s == source);
            let mut group = match old {
                Some(at) => self.groups[self.sets[0].active[at].1].clone(),
                None => Group { id: String::new(), mode: Mode::usual(source), settings: Settings::default(), inputs: Vec::new(), actions: Vec::new() },
            };
            group.id = format!("aurora {}", source.name());
            if input.is_empty() {
                let stick = |right: bool| Settings(vec![("output_joystick".into(), u8::from(right).to_string())]);
                (group.mode, group.settings) = match output {
                    Output::MouseMove if source == Source::Gyro => (Mode::GyroToMouse, Settings::default()),
                    Output::MouseMove => (Mode::JoystickMouse, Settings::default()),
                    Output::Pad(LeftStick | RightStick) if source == Source::Gyro => (Mode::GyroToJoystick, stick(output == Output::Pad(RightStick))),
                    Output::Pad(LeftStick | RightStick) => (Mode::JoystickMove, stick(output == Output::Pad(RightStick))),
                    _ => (Mode::Disabled, Settings::default()),
                };
                group.actions.clear();
            } else {
                if group.mode == Mode::Disabled {
                    // The stick itself does nothing, its four ways do.
                    group.mode = Mode::Dpad;
                }
                group.inputs.retain(|i| i.name != input);
                let bindings = vec![Binding::new(output, "")];
                let act = Activator { kind: ActivatorKind::Full, settings: Settings::default(), bindings };
                group.inputs.push(Input { name: input.into(), activators: vec![act] });
            }
            let at = self.groups.len();
            self.groups.push(group);
            match old {
                Some(old) => self.sets[0].active[old].1 = at,
                None => self.sets[0].active.push((source, at)),
            }
        }
    }

    /// A layout of Steam says everything the game gets. Actions of the game's own and the single
    /// bindings of an older Aurora leave the rest of the controller as it is.
    pub fn says_all(&self) -> bool {
        !self.native && self.sets.iter().any(|s| s.active.iter().any(|(_, g)| !self.groups[*g].id.starts_with("aurora ")))
    }

    /// The number of the action set or layer with this name.
    pub fn set_named(&self, name: &str) -> Option<usize> {
        self.sets.iter().position(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// The group behind a number of the file; a reference leads to the group it names.
    pub fn group_at(&self, mut at: usize) -> Option<usize> {
        for _ in 0..4 {
            let group = self.groups.get(at)?;
            if group.mode.name() != "reference" {
                return Some(at);
            }
            at = self.group_id(group.settings.text("referenced_mode")?)?;
        }
        None
    }

    pub fn group_id(&self, id: &str) -> Option<usize> {
        self.groups.iter().rposition(|g| g.id == id)
    }
}

pub(super) fn objects<'a>(m: &'a Obj, key: &'a str) -> impl Iterator<Item = (usize, &'a Obj)> {
    m.iter().enumerate().filter(move |(_, (k, _))| k.eq_ignore_ascii_case(key)).filter_map(|(n, (_, v))| Some((n, v.as_obj()?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(text: &str) -> Layout {
        Layout::read(&LayoutDocument::parse(&format!("\"controller_mappings\" {{ {text} }}")).unwrap())
    }

    #[test]
    fn reads_activators_apart_with_their_settings_and_names() {
        let l = layout(r##""localization" { "english" { "jump" "Jump" } }
            "group" { "id" "7" "mode" "four_buttons" "inputs" { "button_A" { "activators" {
                "Full_Press" { "bindings" { "binding" "key_press SPACE, #jump, , " "binding" "xinput_button SHOULDER_LEFT" } "settings" { "interruptable" "0" } }
                "Long_Press" { "bindings" { "binding" "mouse_button LEFT, Fire" } "settings" { "long_press_time" "300" "sparkle" "1" } } } } } }
            "preset" { "id" "0" "name" "Default" "group_source_bindings" { "7" "button_diamond active" "8" "joystick inactive" } }"##);
        let input = &l.groups[0].inputs[0];
        assert_eq!(input.name, "button_a");
        assert_eq!(input.activators.iter().map(|a| a.kind).collect::<Vec<_>>(), [ActivatorKind::Full, ActivatorKind::Long]);
        let [jump, bumper] = &input.activators[0].bindings[..] else { panic!("two bindings") };
        assert_eq!((&jump.output, jump.label.as_str()), (&Output::Key(0x20), "Jump"));
        assert_eq!(bumper.output, Output::Pad(super::super::Control::LB));
        assert_eq!(input.activators[1].settings.number("long_press_time"), Some(300.0));
        assert_eq!(l.sets[0].active, [(Source::Diamond, 0)]);
        assert_eq!(l.unknown.iter().map(String::as_str).collect::<Vec<_>>(), ["setting sparkle"], "named once, not guessed");
        assert!(!l.native);
    }

    #[test]
    fn a_new_name_leaves_the_command_and_its_picture_as_they_are_written() {
        let l = layout(r#""group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" {
            "binding" "key_press KEYPAD_ENTER, Go, ico.png #fff #000, " "binding" "controller_action CHANGE_PRESET 2 0 0" "binding" "controller_action hold_layer 2 1 0, , " } } } } } }"#);
        let named = |n: usize, name: &str| l.groups[0].inputs[0].activators[0].bindings[n].named(name);
        assert_eq!(named(0, "Stop, now").text, "key_press KEYPAD_ENTER, Stop  now, ico.png #fff #000, ");
        assert_eq!(named(0, "").text, "key_press KEYPAD_ENTER, , ico.png #fff #000, ");
        assert_eq!((named(1, "Drive").text.as_str(), named(2, "Aim").text.as_str()), ("controller_action CHANGE_PRESET 2 0 0, Drive, , ", "controller_action hold_layer 2 1 0, Aim, "));
        let first = named(0, "#1 weapon");
        assert_eq!((first.label.as_str(), &first.output), ("1 weapon", &Output::Key(0x0d)), "not a token of the texts of the file");
    }

    #[test]
    fn texts_come_in_the_language_of_the_player() {
        let mut doc = LayoutDocument::parse(r##""controller_mappings" { "title" "#Title" "actions" { "Default" { "title" "#Foot" } "Menu" { "title" "#Nowhere" } }
            "localization" { "french" { "title" "Manette" } "english" { "title" "Gamepad" "foot" "On foot" } }
            "preset" { "id" "0" "name" "Default" } "preset" { "id" "1" "name" "Menu" } }"##).unwrap();
        assert_eq!(doc.title(), Some("Gamepad"));
        doc.speak("french");
        let sets = Layout::read(&doc).sets;
        assert_eq!((doc.title(), sets[0].title.as_str(), sets[1].title.as_str()), (Some("Manette"), "On foot", "Menu"), "English where the language has nothing");
    }

    #[test]
    fn sets_come_with_their_layers_and_references_lead_on() {
        let l = layout(r#""actions" { "Default" { "title" "On foot" } } "action_layers" { "L1" { "title" "Aim" "parent_set_name" "Default" } }
            "group" { "id" "0" "mode" "joystick_move" } "group" { "id" "1" "mode" "reference" "settings" { "referenced_mode" "0" } }
            "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "joystick active" "1" "joystick active modeshift" } }
            "preset" { "id" "1" "name" "L1" "group_source_bindings" { "1" "joystick active" } }"#);
        assert_eq!((l.sets[0].title.as_str(), l.sets[0].layer), ("On foot", false));
        assert_eq!((l.sets[1].title.as_str(), l.sets[1].layer, l.sets[1].parent.as_deref()), ("Aim", true, Some("Default")));
        assert_eq!(l.sets[0].active, [(Source::LeftStick, 0)], "a mode shift waits for its button");
        assert_eq!(l.group_at(1), Some(0));
    }

    #[test]
    fn steams_first_format_has_its_buttons_beside_the_groups() {
        let l = layout(r#""version" "2" "group" { "id" "0" "mode" "four_buttons" "bindings" { "button_a" "key_press ENTER" } }
            "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond" }
                "switch_bindings" { "bindings" { "left_bumper" "key_press LEFT_CONTROL" } } }"#);
        assert_eq!(l.sets[0].active, [(Source::Diamond, 0), (Source::Switches, 1)]);
        assert_eq!(l.groups[1].inputs[0].activators[0].bindings[0].output, Output::Key(0xa2));
    }

    #[test]
    fn the_layouts_of_an_older_aurora_still_bind_their_parts() {
        let bound = r#"{ "A" "key_press VK_57" "Right stick" "mouse_move" "LS ↑" "key_press W" }"#;
        let l = layout(&format!("\"aurora_bindings\" {bound}"));
        assert_eq!(l.sets[0].active.iter().map(|(s, _)| *s).collect::<Vec<_>>(), [Source::Diamond, Source::RightStick, Source::LeftStick]);
        assert_eq!(l.groups[1].mode, Mode::JoystickMouse);
        assert_eq!(l.groups[2].inputs[0].name, "dpad_north");
    }
}
