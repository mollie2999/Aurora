//! Steam's controller layouts: the document with its limits, what a command
//! does, the layout ready to run ([`layout`]), the engine that runs it
//! ([`engine`]) and the changes an editor makes ([`edit`]).
use crate::{Obj, Value};
use std::collections::HashMap;

mod edit;
pub mod engine;
mod keys;
pub mod layout;

pub use keys::{all_keys, key_code, key_linux, key_name, key_steam};

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SETS: usize = 64;
pub const MAX_BINDINGS_PER_SET: usize = 256;
pub const MAX_BINDINGS: usize = 2048;
pub const MAX_ACTIONS: usize = 4096;
pub const MAX_ACTIONS_PER_INPUT: usize = 64;
/// Groups, activators and their settings of a file, all together. The largest of Steam's own files has 269.
pub const MAX_PARTS: usize = 16_384;

#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
    #[error(transparent)]
    Vdf(#[from] crate::Error),
    #[error("missing controller_mappings object")]
    MissingMappings,
    #[error("controller layout exceeds its size or binding limits")]
    Limit,
    #[error("invalid Aurora controller binding")]
    InvalidBinding,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutDocument {
    root: Obj,
    /// Steam's name of the language that texts of the file are wanted in.
    language: &'static str,
}

#[derive(Default, Clone, Copy)]
struct Count {
    bindings: usize,
    actions: usize,
}

impl Count {
    fn add(&mut self, rhs: Self) {
        self.bindings += rhs.bindings;
        self.actions += rhs.actions;
    }

    fn check(self, max_bindings: usize) -> Result<(), LayoutError> {
        if self.bindings > max_bindings || self.actions > MAX_ACTIONS {
            return Err(LayoutError::Limit);
        }
        Ok(())
    }
}

/// A text as a file can hold it: one that starts like a `#token` would be looked up in the texts of the file.
fn plain_text(text: &str) -> &str {
    text.trim().trim_start_matches('#').trim_start()
}

/// Every command of an input, whatever makes it act.
fn commands(input: &Obj) -> impl Iterator<Item = &str> {
    input.obj("activators").into_iter().flat_map(Obj::iter).filter_map(|(_, act)| {
        act.as_obj()?.obj("bindings")
    }).flat_map(Obj::iter).filter_map(|(key, value)| {
        key.eq_ignore_ascii_case("binding").then(|| value.as_str()).flatten()
    })
}

impl LayoutDocument {
    pub fn parse(text: &str) -> Result<Self, LayoutError> {
        if text.len() > MAX_BYTES {
            return Err(LayoutError::Limit);
        }
        let root = crate::parse(text.strip_prefix('\u{feff}').unwrap_or(text))?;
        root.obj("controller_mappings").ok_or(LayoutError::MissingMappings)?;
        let doc = Self::of(root);
        doc.validate(doc.mappings())?;
        // The canonical encoding must fit the same on-disk limit.
        if doc.write().len() > MAX_BYTES {
            return Err(LayoutError::Limit);
        }
        Ok(doc)
    }

    fn of(root: Obj) -> Self {
        Self { root, language: "english" }
    }

    /// Take the texts of the file in this language where it has them.
    pub fn speak(&mut self, language: &'static str) {
        self.language = language;
    }

    pub fn automatic() -> Self {
        Self::of(Obj::default().with_obj("controller_mappings", Obj::default()
            .with("version", "3").with("controller_type", "controller_xboxone")))
    }

    pub fn write(&self) -> String {
        crate::write(&self.root)
    }

    pub fn mappings(&self) -> &Obj {
        self.root.obj("controller_mappings").expect("validated layout root")
    }

    /// A text of the file, or what stands behind its `#token`: in the wanted language, in English, in any other.
    pub fn said<'a>(&'a self, text: &'a str) -> Option<&'a str> {
        let Some(token) = text.strip_prefix('#') else { return Some(text) };
        let texts = self.mappings().obj("localization")?;
        let named = [self.language, "english"].into_iter().filter_map(|lang| texts.obj(lang));
        named.chain(texts.iter().filter_map(|(_, lang)| lang.as_obj())).find_map(|lang| lang.str(token).filter(|s| !s.is_empty()))
    }

    /// A text of the mappings such as `title` or `description`.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.said(self.mappings().str(key).filter(|text| !text.is_empty())?)
    }

    pub fn title(&self) -> Option<&str> {
        self.text("title")
    }

    fn mappings_mut(&mut self) -> &mut Obj {
        let mut entries = self.root.0.iter_mut();
        entries.find_map(|(k, v)| match v {
            Value::Obj(o) if k.eq_ignore_ascii_case("controller_mappings") => Some(o),
            _ => None,
        }).expect("validated layout root")
    }

    pub fn set_title(&mut self, title: &str) {
        self.set_text("title", title, 128);
    }

    /// Write a text of the mappings. An empty one goes.
    pub fn set_text(&mut self, key: &str, text: &str, most: usize) {
        let clean: String = text.chars().filter(|c| !c.is_control()).take(most).collect();
        let clean = plain_text(&clean);
        self.mappings_mut().put(key, (!clean.is_empty()).then(|| Value::Str(clean.into())));
    }

    /// Collect all distinct `(action_set, action_name)` pairs defined or
    /// referenced by a native Steam Input document.
    pub fn native_actions(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let m = self.mappings();
        for (_, value) in m.iter().filter(|(k, _)| k.eq_ignore_ascii_case("group")) {
            let Some(group) = value.as_obj() else { continue };
            for (_, raw) in group.obj("inputs").into_iter().flat_map(Obj::iter) {
                let Some(inp) = raw.as_obj() else { continue };
                for cmd in commands(inp) {
                    if let Some(Output::Native(set, act)) = Output::parse(cmd) {
                        if !out.iter().any(|(s, a)| s == &set && a == &act) {
                            out.push((set, act));
                        }
                    }
                }
            }
            if let Some(ga) = group.obj("gameactions") {
                for (set, act) in ga.iter() {
                    if let Some(act_name) = act.as_str() {
                        if !out.iter().any(|(s, a)| s == set && a == act_name) {
                            out.push((set.to_string(), act_name.to_string()));
                        }
                    }
                }
            }
        }
        out
    }

    fn validate(&self, m: &Obj) -> Result<(), LayoutError> {
        let mut groups = HashMap::new();
        let mut definitions = Count::default();
        let mut parts = 0;
        let mut sets = 0;
        let mut references = 0;
        let mut expanded = Count::default();
        for (_, value) in m.iter().filter(|(k, _)| k.eq_ignore_ascii_case("group")) {
            let Some(group) = value.as_obj() else { continue };
            let mut count = Count::default();
            let size = |o: &Obj, key: &str| o.obj(key).map_or(0, |o| o.0.len());
            parts += 1 + size(group, "settings") + size(group, "bindings");
            for (_, input) in group.obj("inputs").into_iter().flat_map(Obj::iter) {
                let actions = input.as_obj().map_or(0, |input| commands(input).count());
                let activators = input.as_obj().and_then(|input| input.obj("activators")).into_iter().flat_map(Obj::iter);
                parts += activators.map(|(_, act)| 1 + act.as_obj().map_or(0, |act| size(act, "settings"))).sum::<usize>();
                if actions > MAX_ACTIONS_PER_INPUT {
                    return Err(LayoutError::Limit);
                }
                count.add(Count { bindings: 1, actions });
            }
            if let Some(analog) = group.obj("gameactions") {
                if analog.0.len() > MAX_ACTIONS_PER_INPUT {
                    return Err(LayoutError::Limit);
                }
                count.add(Count { bindings: 1, actions: analog.0.len() });
            }
            definitions.add(count);
            definitions.check(MAX_BINDINGS)?;
            if parts > MAX_PARTS {
                return Err(LayoutError::Limit);
            }
            if let Some(id) = group.str("id") {
                groups.insert(id, count);
            }
        }
        for (_, value) in m.iter().filter(|(k, _)| k.eq_ignore_ascii_case("preset")) {
            sets += 1;
            let mut count = Count::default();
            let mut seen = std::collections::HashSet::new();
            for (id, source) in value.as_obj().and_then(|p| p.obj("group_source_bindings")).into_iter().flat_map(Obj::iter) {
                references += 1;
                if references > MAX_BINDINGS {
                    return Err(LayoutError::Limit);
                }
                let mut words = source.as_str().unwrap_or_default().split_whitespace();
                if words.next().is_some() && words.next() == Some("active") {
                    if !seen.insert(id) {
                        return Err(LayoutError::InvalidBinding);
                    }
                    if let Some(group) = groups.get(id) {
                        count.add(*group);
                    }
                }
            }
            count.check(MAX_BINDINGS_PER_SET)?;
            expanded.add(count);
        }
        for key in ["actions", "action_layers"] {
            if m.obj(key).is_some_and(|sets| sets.0.len() > MAX_SETS) {
                return Err(LayoutError::Limit);
            }
        }
        let overrides = self.overrides().count();
        if sets > MAX_SETS || overrides > MAX_BINDINGS_PER_SET {
            return Err(LayoutError::Limit);
        }
        let overrides = Count { bindings: overrides, actions: overrides };
        definitions.add(overrides);
        expanded.add(overrides);
        definitions.check(MAX_BINDINGS)?;
        expanded.check(MAX_BINDINGS)
    }

    pub fn overrides(&self) -> impl Iterator<Item = (Control, Output)> + '_ {
        self.mappings().obj("aurora_bindings").into_iter().flat_map(Obj::iter).filter_map(|(name, value)| {
            Some((Control::named(name)?, Output::parse(value.as_str()?)?))
        })
    }
}

macro_rules! controls {
    ($($id:ident => ($name:literal, $source:literal, $input:literal)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Control { $($id),+ }
        impl Control {
            pub const ALL: &[Self] = &[$(Self::$id),+];
            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name),+ }
            }
            pub fn from_steam(source: &str, input: &str) -> Option<Self> {
                match (source, input) { $(($source, $input) => Some(Self::$id),)+ _ => None }
            }
            pub fn steam(self) -> (&'static str, &'static str) {
                match self { $(Self::$id => ($source, $input)),+ }
            }
        }
    };
}

controls! {
    A => ("A", "button_diamond", "button_a"),
    B => ("B", "button_diamond", "button_b"),
    X => ("X", "button_diamond", "button_x"),
    Y => ("Y", "button_diamond", "button_y"),
    LB => ("LB", "switch", "left_bumper"),
    RB => ("RB", "switch", "right_bumper"),
    LT => ("LT", "left_trigger", "edge"),
    RT => ("RT", "right_trigger", "edge"),
    L3 => ("L3", "joystick", "click"),
    R3 => ("R3", "right_joystick", "click"),
    Start => ("Start", "switch", "button_escape"),
    Back => ("Back", "switch", "button_menu"),
    Up => ("D-pad ↑", "dpad", "dpad_north"),
    Down => ("D-pad ↓", "dpad", "dpad_south"),
    Left => ("D-pad ←", "dpad", "dpad_west"),
    Right => ("D-pad →", "dpad", "dpad_east"),
    L4 => ("L4", "switch", "button_back_left_upper"),
    R4 => ("R4", "switch", "button_back_right_upper"),
    L5 => ("L5", "switch", "button_back_left"),
    R5 => ("R5", "switch", "button_back_right"),
    LeftStick => ("Left stick", "joystick", ""),
    RightStick => ("Right stick", "right_joystick", ""),
    LeftStickUp => ("LS ↑", "joystick", "dpad_north"),
    LeftStickDown => ("LS ↓", "joystick", "dpad_south"),
    LeftStickLeft => ("LS ←", "joystick", "dpad_west"),
    LeftStickRight => ("LS →", "joystick", "dpad_east"),
    RightStickUp => ("RS ↑", "right_joystick", "dpad_north"),
    RightStickDown => ("RS ↓", "right_joystick", "dpad_south"),
    RightStickLeft => ("RS ←", "right_joystick", "dpad_west"),
    RightStickRight => ("RS →", "right_joystick", "dpad_east"),
    Gyro => ("Gyroscope", "gyro", ""),
}

impl Control {
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.name().eq_ignore_ascii_case(name)).or_else(|| match name.to_ascii_uppercase().as_str() {
            "LEFT_BUMPER" => Some(Self::LB), "RIGHT_BUMPER" => Some(Self::RB),
            "LEFT_TRIGGER" => Some(Self::LT), "RIGHT_TRIGGER" => Some(Self::RT),
            "LEFT_STICK" => Some(Self::L3), "RIGHT_STICK" => Some(Self::R3),
            "DPAD_UP" => Some(Self::Up), "DPAD_DOWN" => Some(Self::Down),
            "DPAD_LEFT" => Some(Self::Left), "DPAD_RIGHT" => Some(Self::Right),
            other => Self::ALL.iter().copied().find(|c| c.xinput() == Some(other)),
        })
    }

    /// Steam's name of the button of an Xbox controller.
    fn xinput(self) -> Option<&'static str> {
        Some(match self {
            Self::A => "A", Self::B => "B", Self::X => "X", Self::Y => "Y",
            Self::LB => "SHOULDER_LEFT", Self::RB => "SHOULDER_RIGHT", Self::LT => "TRIGGER_LEFT", Self::RT => "TRIGGER_RIGHT",
            Self::L3 => "JOYSTICK_LEFT", Self::R3 => "JOYSTICK_RIGHT", Self::Start => "START", Self::Back => "SELECT",
            Self::Up => "DPAD_UP", Self::Down => "DPAD_DOWN", Self::Left => "DPAD_LEFT", Self::Right => "DPAD_RIGHT",
            Self::LeftStickUp => "LSTICK_UP", Self::LeftStickDown => "LSTICK_DOWN",
            Self::LeftStickLeft => "LSTICK_LEFT", Self::LeftStickRight => "LSTICK_RIGHT",
            Self::RightStickUp => "RSTICK_UP", Self::RightStickDown => "RSTICK_DOWN",
            Self::RightStickLeft => "RSTICK_LEFT", Self::RightStickRight => "RSTICK_RIGHT",
            Self::LeftStick | Self::RightStick | Self::Gyro | Self::L4 | Self::R4 | Self::L5 | Self::R5 => return None,
        })
    }

    pub fn button(self) -> u16 {
        match self {
            Self::A => 0x1000, Self::B => 0x2000, Self::X => 0x4000, Self::Y => 0x8000,
            Self::LB => 0x0100, Self::RB => 0x0200, Self::L3 => 0x0040, Self::R3 => 0x0080,
            Self::Start => 0x0010, Self::Back => 0x0020, Self::Up => 1, Self::Down => 2,
            Self::Left => 4, Self::Right => 8, _ => 0,
        }
    }

    pub fn pad_output(self) -> bool {
        self.xinput().is_some() || matches!(self, Self::LeftStick | Self::RightStick)
    }

    pub fn vector(self) -> bool {
        matches!(self, Self::LeftStick | Self::RightStick | Self::Gyro)
    }
}

/// What a command does.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Output {
    Unassigned,
    Pad(Control),
    Key(u16),
    MouseButton(u8),
    Wheel(i8),
    MouseMove,
    Native(String, String),
    /// Change to an action set. Sets and layers are counted from 1, in the order of the file.
    Set(usize),
    AddLayer(usize),
    RemoveLayer(usize),
    HoldLayer(usize),
    /// Another group for a source while the command lasts.
    Shift(layout::Source, String),
    /// Move the pointer to a place of the screen, in 32767ths, and back when it ends.
    Cursor(u16, u16, bool),
    /// Turn the camera by degrees over milliseconds.
    Turn(i32, u32),
    /// Look down by the first angle, wait the milliseconds, look up by the second.
    Horizon(i32, u32, i32),
    Screenshot,
    /// A command that Aurora does not carry out, as the file has it.
    Other(String),
}

const MOUSE_BUTTONS: [(u8, &str); 5] = [(1, "LEFT"), (2, "RIGHT"), (3, "MIDDLE"), (4, "BACK"), (5, "FORWARD")];

impl Output {
    pub fn parse(command: &str) -> Option<Self> {
        let raw = command.split(',').next()?.trim();
        let mut words = raw.splitn(2, char::is_whitespace);
        let kind = words.next()?;
        let value = words.next().unwrap_or_default().trim();
        match kind.to_ascii_lowercase().as_str() {
            "unassigned" if value.is_empty() => Some(Self::Unassigned),
            "pad" | "xinput_button" | "gamepad_button" => {
                let control = Control::named(value)?;
                control.pad_output().then_some(Self::Pad(control))
            }
            "key_press" => key_code(value).map(Self::Key),
            "mouse_button" => match value.to_ascii_uppercase().as_str() {
                "WHEEL_UP" => Some(Self::Wheel(1)),
                "WHEEL_DOWN" => Some(Self::Wheel(-1)),
                name => {
                    let named = MOUSE_BUTTONS.iter().find(|(n, s)| *s == name || n.to_string() == name);
                    named.map(|(n, _)| Self::MouseButton(*n))
                }
            },
            "mouse_wheel" => match value.to_ascii_uppercase().as_str() {
                "SCROLL_UP" => Some(Self::Wheel(1)),
                "SCROLL_DOWN" => Some(Self::Wheel(-1)),
                _ => None,
            },
            "mouse_move" if value.is_empty() => Some(Self::MouseMove),
            "game_action" => {
                let mut names = value.split_whitespace();
                Some(Self::Native(names.next()?.into(), names.next()?.into()))
            }
            "mode_shift" => {
                let mut words = value.split_whitespace();
                Some(Self::Shift(layout::Source::parse(words.next()?)?, words.next()?.into()))
            }
            "controller_action" => Self::controller_action(value),
            _ => None,
        }
    }

    fn controller_action(value: &str) -> Option<Self> {
        let mut words = value.split_whitespace();
        let action = words.next()?.to_ascii_lowercase();
        let mut number = || words.next()?.parse::<i32>().ok();
        let mut place = || number().and_then(|n| usize::try_from(n).ok()).filter(|n| (1..=MAX_SETS).contains(n));
        Some(match action.as_str() {
            "empty_binding" | "empty_sub_command" => Self::Unassigned,
            "change_preset" => Self::Set(place()?),
            "add_layer" => Self::AddLayer(place()?),
            "remove_layer" => Self::RemoveLayer(place()?),
            "hold_layer" => Self::HoldLayer(place()?),
            "mouse_position" => {
                let mut axis = || Some(number()?.clamp(0, 32767) as u16);
                Self::Cursor(axis()?, axis()?, number().unwrap_or(0) != 0)
            }
            "dots_per_360_calibration_spin" => Self::Turn(number()?, number()?.max(0) as u32),
            "camera_reset" => Self::Horizon(number()?, number()?.max(0) as u32, number()?),
            "screenshot" => Self::Screenshot,
            _ => return None,
        })
    }

    /// Any command: one that Aurora does not know stays as it is written.
    pub fn read(command: &str) -> Self {
        Self::parse(command).unwrap_or_else(|| Self::Other(command.trim().into()))
    }

    /// The command in Steam's own form.
    pub fn encode(&self) -> String {
        match self {
            Self::Unassigned => "controller_action empty_binding".into(),
            Self::Pad(c) => c.xinput().map_or_else(|| format!("pad {}", c.name()), |name| format!("xinput_button {name}")),
            Self::Key(k) => key_steam(*k).map_or_else(|| format!("key_press VK_{k:02X}"), |name| format!("key_press {name}")),
            Self::MouseButton(b) => {
                let name = MOUSE_BUTTONS.iter().find(|(n, _)| n == b).map_or("LEFT", |(_, name)| name);
                format!("mouse_button {name}")
            }
            Self::Wheel(n) => format!("mouse_wheel SCROLL_{}", if *n > 0 { "UP" } else { "DOWN" }),
            Self::MouseMove => "mouse_move".into(),
            Self::Native(set, action) => format!("game_action {set} {action}"),
            Self::Set(n) => format!("controller_action CHANGE_PRESET {n} 1 1"),
            Self::AddLayer(n) => format!("controller_action add_layer {n} 0 0"),
            Self::RemoveLayer(n) => format!("controller_action remove_layer {n} 0 0"),
            Self::HoldLayer(n) => format!("controller_action hold_layer {n} 0 0"),
            Self::Shift(source, group) => format!("mode_shift {} {group}", source.name()),
            Self::Cursor(x, y, back) => format!("controller_action MOUSE_POSITION {x} {y} {}", u8::from(*back)),
            Self::Turn(degrees, ms) => format!("controller_action dots_per_360_calibration_spin {degrees} {ms}"),
            Self::Horizon(down, ms, up) => format!("controller_action camera_reset {down} {ms} {up}"),
            Self::Screenshot => "controller_action SCREENSHOT".into(),
            Self::Other(command) => command.clone(),
        }
    }

    pub fn display_label(&self) -> String {
        match self {
            Self::Unassigned => "Unassigned".into(),
            Self::Pad(c) => format!("Pad: {}", c.name()),
            Self::Key(k) => format!("Key: {}", key_name(*k)),
            Self::MouseButton(1) => "Mouse: Left".into(),
            Self::MouseButton(2) => "Mouse: Right".into(),
            Self::MouseButton(3) => "Mouse: Middle".into(),
            Self::MouseButton(n) => format!("Mouse: Button {n}"),
            Self::Wheel(n) if *n > 0 => "Mouse: Wheel Up".into(),
            Self::Wheel(_) => "Mouse: Wheel Down".into(),
            Self::MouseMove => "Relative Mouse".into(),
            Self::Native(set, action) => format!("{set} · {action}"),
            other => other.encode(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steams_commands_come_back_as_they_were_written() {
        for command in [
            "xinput_button SHOULDER_LEFT", "xinput_button LSTICK_UP", "key_press LEFT_CONTROL", "mouse_button FORWARD", "mouse_wheel SCROLL_DOWN",
            "game_action InGame jump", "mode_shift right_joystick 59", "controller_action CHANGE_PRESET 2 1 1", "controller_action hold_layer 3 0 0",
            "controller_action MOUSE_POSITION 16360 303 1", "controller_action camera_reset 180 66 90", "controller_action SCREENSHOT",
        ] {
            assert_eq!(Output::parse(command).map(|o| o.encode()).as_deref(), Some(command));
        }
        assert_eq!(Output::parse("xinput_button select"), Some(Output::Pad(Control::Back)), "Steam writes both cases");
        assert_eq!(Output::parse("mouse_button 4"), Output::parse("mouse_button BACK"), "an older Aurora counted them");
        assert_eq!(Output::read("controller_action set_led 1 2 3, , "), Output::Other("controller_action set_led 1 2 3, ,".into()));
        assert_eq!(Output::parse("controller_action CHANGE_PRESET 999999"), None);
    }
}
