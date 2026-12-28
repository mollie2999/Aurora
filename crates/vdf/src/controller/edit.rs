//! Changes to a layout, written the way Steam's own editor writes them. What
//! the file holds beside the change stays as it is.

use super::layout::{Activator, ActivatorKind, Binding, Layout, Mode, Settings, Source, objects};
use super::{Control, LayoutDocument, Output, plain_text};
use crate::{Obj, Value};
use std::collections::{BTreeMap, BTreeSet};

impl Obj {
    /// Write, replace or remove a value. A replaced one keeps its place.
    pub(super) fn put(&mut self, key: &str, value: Option<Value>) {
        let at = self.0.iter().position(|(k, _)| k.eq_ignore_ascii_case(key));
        self.0.retain({
            let mut n = 0;
            move |(k, _)| {
                n += 1;
                !k.eq_ignore_ascii_case(key) || Some(n - 1) == at
            }
        });
        match (at, value) {
            (Some(at), Some(value)) => self.0[at].1 = value,
            (Some(at), None) => drop(self.0.remove(at)),
            (None, Some(value)) => self.0.push((key.into(), value)),
            (None, None) => {}
        }
    }

    fn take(&mut self, key: &str) -> Option<Value> {
        let at = self.0.iter().position(|(k, _)| k.eq_ignore_ascii_case(key))?;
        Some(self.0.remove(at).1)
    }

    pub(super) fn child(&mut self, key: &str) -> &mut Obj {
        if self.obj(key).is_none() {
            self.put(key, Some(Value::Obj(Obj::default())));
        }
        self.0.iter_mut().find_map(|(k, v)| match v {
            Value::Obj(o) if k.eq_ignore_ascii_case(key) => Some(o),
            _ => None,
        }).expect("just made")
    }
}

fn settings_obj(settings: &Settings) -> Obj {
    settings.0.iter().fold(Obj::default(), |o, (k, v)| o.with(k, v.clone()))
}

fn input_obj(activators: &[Activator]) -> Obj {
    activators.iter().fold(Obj::default(), |all, act| {
        let bindings = act.bindings.iter().fold(Obj::default(), |o, b| o.with("binding", b.text.clone()));
        let mut one = Obj::default().with_obj("bindings", bindings);
        if !act.settings.0.is_empty() {
            one = one.with_obj("settings", settings_obj(&act.settings));
        }
        all.with_obj(act.kind.name(), one)
    })
}

fn plain(output: Output) -> Vec<Activator> {
    vec![Activator { kind: ActivatorKind::Full, settings: Settings::default(), bindings: vec![Binding::new(output, "")] }]
}

/// Every command of a file.
fn commands_mut(o: &mut Obj, change: &mut impl FnMut(&mut String)) {
    for (key, value) in &mut o.0 {
        match value {
            Value::Obj(inner) => commands_mut(inner, change),
            Value::Str(text) if key.eq_ignore_ascii_case("binding") => change(text),
            Value::Str(_) => {}
        }
    }
}

/// The groups that the mode shifts among these commands lead to.
fn shifts_in(o: &mut Obj) -> Vec<String> {
    let mut found = Vec::new();
    commands_mut(o, &mut |text| {
        if let Some(Output::Shift(_, group)) = Output::parse(text) {
            found.push(group);
        }
    });
    found
}

impl LayoutDocument {
    /// What a plain press of each part does in the first action set.
    pub fn simple(&self) -> BTreeMap<Control, Vec<Output>> {
        use Control::{LT, LeftStick, RT, RightStick};
        let layout = Layout::read(self);
        let mut out = BTreeMap::new();
        for (source, at) in layout.sets.first().into_iter().flat_map(|s| &s.active) {
            let Some(group) = layout.group_at(*at).map(|at| &layout.groups[at]) else { continue };
            let to = group.settings.number("output_joystick").map(|n| n as i32);
            let whole = match group.mode {
                _ if !group.actions.is_empty() => None,
                Mode::JoystickMouse | Mode::AbsoluteMouse | Mode::GyroToMouse => Some(Output::MouseMove),
                Mode::JoystickMove | Mode::GyroToJoystick if to == Some(2) => Some(Output::MouseMove),
                Mode::JoystickMove | Mode::GyroToJoystick | Mode::JoystickCamera => {
                    let right = to.map_or(source.right() || group.mode != Mode::JoystickMove, |n| n == 1);
                    Some(Output::Pad(if right { RightStick } else { LeftStick }))
                }
                Mode::Disabled | Mode::SingleButton if !source.pad() => Some(Output::Unassigned),
                _ => None,
            };
            if let Some((control, output)) = Control::from_steam(source.name(), "").zip(whole) {
                out.insert(control, vec![output]);
            }
            let trigger = match group.settings.number("output_trigger").map(|n| n as i32) {
                Some(1) => Some(LT),
                Some(2) => Some(RT),
                _ => None,
            };
            let edge = Control::from_steam(source.name(), "edge");
            if let Some((control, to)) = edge.zip(trigger) {
                out.insert(control, vec![Output::Pad(to)]);
            }
            for input in &group.inputs {
                let full = input.activators.iter().filter(|a| a.kind == ActivatorKind::Full).flat_map(|a| &a.bindings);
                let outputs: Vec<_> = full.map(|b| b.output.clone()).filter(|o| !matches!(o, Output::Native(..))).collect();
                let through = input.name == "click" && edge.is_some();
                if let Some(control) = if through { edge } else { Control::from_steam(source.name(), &input.name) }
                    && !outputs.is_empty()
                    && !(through && out.contains_key(&control))
                {
                    out.insert(control, outputs);
                }
            }
        }
        out
    }

    /// Give one part of the controller a single command in the first action set.
    pub fn set_binding(&mut self, control: Control, output: &Output) {
        self.modernize();
        self.bind(control, output);
    }

    /// The part does what it does without a layout.
    pub fn clear_binding(&mut self, control: Control) {
        let own = match control {
            Control::Gyro | Control::L4 | Control::R4 | Control::L5 | Control::R5 => Output::Unassigned,
            other => Output::Pad(other),
        };
        self.set_binding(control, &own);
    }

    fn bind(&mut self, control: Control, output: &Output) {
        let (source, input) = control.steam();
        let source = Source::parse(source).expect("a control names a source");
        let now = self.active_group(0, source);
        // The click of a stick is a button of its own: it stays as it is when the stick gets another group.
        let click = now.as_ref().filter(|(_, mode)| source.stick() && *mode != Mode::Disabled).and_then(|(id, _)| self.input_of(id, "click"));
        let mode = now.map_or(Mode::Disabled, |(_, mode)| mode);
        if input.is_empty() {
            let (mode, to) = match output {
                Output::MouseMove if control == Control::Gyro => (Mode::GyroToMouse, None),
                Output::MouseMove => (Mode::JoystickMouse, None),
                Output::Pad(stick @ (Control::LeftStick | Control::RightStick)) => {
                    let mode = if control == Control::Gyro { Mode::GyroToJoystick } else { Mode::JoystickMove };
                    (mode, Some(if *stick == Control::RightStick { "1" } else { "0" }))
                }
                _ if click.is_some() => (Mode::SingleButton, None),
                _ => (Mode::Disabled, None),
            };
            let group = self.set_mode(0, source, &mode);
            self.set_setting(&group, "output_joystick", to);
            if source.stick() {
                self.put_input(&group, "click", click);
            }
            return;
        }
        let direction = input.starts_with("dpad_") && source.stick();
        let wanted = match source {
            _ if direction => Mode::Dpad,
            Source::LeftStick | Source::RightStick if mode == Mode::Disabled => Mode::SingleButton,
            Source::LeftStick | Source::RightStick => mode.clone(),
            other => Mode::usual(other),
        };
        let group = if mode == wanted { self.active_group(0, source).map(|(id, _)| id) } else { None };
        let group = group.unwrap_or_else(|| {
            let moved = (mode == Mode::JoystickMove).then(|| self.simple());
            let group = self.set_mode(0, source, &wanted);
            if source.stick() {
                self.put_input(&group, "click", click);
            }
            // One direction gets a command. The others go on moving the stick, as far as the finger pushes.
            if let Some(Output::Pad(stick)) = moved.and_then(|m| m.get(&if source == Source::LeftStick { Control::LeftStick } else { Control::RightStick })?.first().cloned()) {
                let first = if stick == Control::RightStick { 6 } else { 2 };
                for (n, way) in ["dpad_east", "dpad_west", "dpad_north", "dpad_south"].into_iter().enumerate() {
                    let settings = Settings(vec![("activator_output_axis".into(), (first + n).to_string())]);
                    self.set_activators(&group, way, &[Activator { kind: ActivatorKind::Analog, settings, bindings: Vec::new() }]);
                }
            }
            group
        });
        if matches!(source, Source::LeftTrigger | Source::RightTrigger) {
            // The trigger keeps its way only as a trigger.
            let analog = match output {
                Output::Pad(Control::LT) => Some("1"),
                Output::Pad(Control::RT) => Some("2"),
                _ => None,
            };
            self.set_setting(&group, "output_trigger", analog);
            self.set_activators(&group, "click", &[]);
            self.set_activators(&group, "edge", &if analog.is_some() { Vec::new() } else { plain(output.clone()) });
            return;
        }
        self.set_activators(&group, input, &plain(output.clone()));
    }

    fn input_of(&self, group: &str, input: &str) -> Option<Obj> {
        let (_, group) = objects(self.mappings(), "group").filter(|(_, g)| g.str("id") == Some(group)).last()?;
        group.obj("inputs")?.obj(input).cloned()
    }

    fn put_input(&mut self, group: &str, input: &str, what: Option<Obj>) {
        if let Some(group) = self.group_mut(group) {
            group.child("inputs").put(input, what.map(Value::Obj));
        }
    }

    /// Give an input of a group all that it has in a group of another version of this layout, if it has something there.
    pub fn copy_input(&mut self, input: &str, to: &str, of: &Self, from: &str) {
        if let what @ Some(_) = of.input_of(from, input) {
            self.put_input(to, input, what);
        }
    }

    /// Write Steam's first format in its present one: commands without activators, the buttons beside the
    /// groups of a set, and a single set that stands at the top of the file.
    fn first_format(&mut self) {
        let root = self.mappings_mut();
        if objects(root, "preset").next().is_none() && root.obj("group_source_bindings").is_some() {
            let of_set = |(key, _): &(String, Value)| ["group_source_bindings", "switch_bindings"].iter().any(|k| key.eq_ignore_ascii_case(k));
            let (set, rest) = std::mem::take(&mut root.0).into_iter().partition(of_set);
            root.0 = rest;
            let mut preset = Obj::default().with("id", "0").with("name", "Default");
            preset.0.extend::<Vec<_>>(set);
            root.0.push(("preset".into(), Value::Obj(preset)));
        }
        for set in 0..objects(self.mappings(), "preset").count() {
            let Some(Value::Obj(switches)) = self.preset_mut(set).and_then(|p| p.take("switch_bindings")) else { continue };
            let id = self.new_group(&Mode::Switches);
            let group = self.group_mut(&id).expect("just made");
            switches.0.into_iter().for_each(|(key, value)| group.put(&key, Some(value)));
            let list = self.preset_mut(set).expect("a set has a preset").child("group_source_bindings");
            list.put(&id, Some(Value::Str(format!("{} active", Source::Switches.name()))));
        }
        let mut changed = false;
        for (key, value) in &mut self.mappings_mut().0 {
            let Value::Obj(group) = value else { continue };
            if !key.eq_ignore_ascii_case("group") {
                continue;
            }
            let Some(Value::Obj(commands)) = group.take("bindings") else { continue };
            changed = true;
            for (input, command) in commands.0 {
                let press = Obj::default().with_obj("bindings", Obj(vec![("binding".into(), command)]));
                group.child("inputs").child(&input).child("activators").0.push((ActivatorKind::Full.name().into(), Value::Obj(press)));
            }
        }
        if changed {
            self.mappings_mut().put("version", Some(Value::Str("3".into())));
        }
    }

    /// Write the single bindings of an older Aurora and Steam's first format as the groups of today, and give an
    /// empty layout what a gamepad does. The groups of such a layout can be changed only after this.
    pub fn modernize(&mut self) {
        let older: Vec<_> = self.overrides().collect();
        self.mappings_mut().put("aurora_bindings", None);
        self.first_format();
        if objects(self.mappings(), "preset").next().is_none() {
            self.add_set("Default", None);
            // The sticks come first: their clicks go into the groups that they have then.
            for stick in [Control::LeftStick, Control::RightStick] {
                self.bind(stick, &Output::Pad(stick));
            }
            for control in Control::ALL.iter().copied().filter(|c| c.pad_output() && !(c.vector() || c.steam().1.starts_with("dpad_") && c.steam().0 != "dpad")) {
                self.bind(control, &Output::Pad(control));
            }
        }
        for (control, output) in older {
            self.bind(control, &output);
        }
    }

    fn group_mut(&mut self, id: &str) -> Option<&mut Obj> {
        self.mappings_mut().0.iter_mut().rev().find_map(|(k, v)| match v {
            Value::Obj(o) if k.eq_ignore_ascii_case("group") && o.str("id") == Some(id) => Some(o),
            _ => None,
        })
    }

    fn preset_mut(&mut self, set: usize) -> Option<&mut Obj> {
        self.mappings_mut().0.iter_mut().filter_map(|(k, v)| match v {
            Value::Obj(o) if k.eq_ignore_ascii_case("preset") => Some(o),
            _ => None,
        }).nth(set)
    }

    /// The group that a source uses in a set: its number and mode.
    pub fn active_group(&self, set: usize, source: Source) -> Option<(String, Mode)> {
        let layout = Layout::read(self);
        let (_, at) = layout.sets.get(set)?.active.iter().rfind(|(s, _)| *s == source)?;
        let group = &layout.groups[layout.group_at(*at)?];
        Some((group.id.clone(), group.mode.clone()))
    }

    /// The groups that belong to a source in a set: those of its mode shifts, or all others.
    pub fn groups_of(&self, set: usize, source: Source, shifts: bool) -> Vec<String> {
        let bound = objects(self.mappings(), "preset").nth(set).and_then(|(_, p)| p.obj("group_source_bindings"));
        bound.into_iter().flat_map(Obj::iter).filter_map(|(id, text)| {
            let mut words = text.as_str()?.split_whitespace();
            (Source::parse(words.next()?) == Some(source) && words.any(|w| w == "modeshift") == shifts).then(|| id.to_string())
        }).collect()
    }

    /// The set says nothing about a source any more: a layer lets it work as under it.
    pub fn unbind(&mut self, set: usize, source: Source) {
        let own = self.groups_of(set, source, false);
        if let Some(preset) = self.preset_mut(set) {
            let list = preset.child("group_source_bindings");
            for id in own {
                list.put(&id, Some(Value::Str(format!("{} inactive", source.name()))));
            }
        }
    }

    /// Let the group of a mode shift work in another mode. What it had does not fit any more.
    pub fn set_group_mode(&mut self, group: &str, mode: &Mode) {
        if let Some(group) = self.group_mut(group) {
            group.put("mode", Some(Value::Str(mode.name().into())));
            group.put("inputs", Some(Value::Obj(Obj::default())));
            group.put("settings", None);
        }
    }

    fn new_group(&mut self, mode: &Mode) -> String {
        let taken: BTreeSet<u32> = objects(self.mappings(), "group").filter_map(|(_, g)| g.str("id")?.parse().ok()).collect();
        let id = (0..).find(|n| !taken.contains(n)).expect("a file has fewer groups than numbers").to_string();
        let group = Obj::default().with("id", id.clone()).with("mode", mode.name()).with("name", "").with("description", "").with_obj("inputs", Obj::default());
        let root = self.mappings_mut();
        // Groups stand before the sets that use them.
        let at = root.0.iter().position(|(k, _)| k.eq_ignore_ascii_case("preset")).unwrap_or(root.0.len());
        root.0.insert(at, ("group".into(), Value::Obj(group)));
        id
    }

    /// Let a source work in another mode. The group it had stays in the file, inactive, as Steam keeps it;
    /// one that already has the mode is taken again.
    pub fn set_mode(&mut self, set: usize, source: Source, mode: &Mode) -> String {
        let layout = Layout::read(self);
        if let Some((id, now)) = self.active_group(set, source) && now == *mode {
            return id;
        }
        let own = self.groups_of(set, source, false);
        let again = own.iter().find(|id| layout.group_id(id).is_some_and(|at| layout.groups[at].mode == *mode)).cloned();
        let is_layer = layout.sets.get(set).is_some_and(|s| s.layer);
        let id = again.unwrap_or_else(|| self.new_group(mode));
        if is_layer {
            self.set_setting(&id, "layer", Some("1"));
        }
        if let Some(preset) = self.preset_mut(set) {
            let list = preset.child("group_source_bindings");
            for other in &own {
                list.put(other, Some(Value::Str(format!("{} inactive", source.name()))));
            }
            list.put(&id, Some(Value::Str(format!("{} active", source.name()))));
        }
        id
    }

    /// The group that a mode shift of a source uses in a set, made when there is none.
    pub fn shift_group(&mut self, set: usize, source: Source, mode: &Mode) -> String {
        let id = self.new_group(mode);
        if let Some(preset) = self.preset_mut(set) {
            preset.child("group_source_bindings").put(&id, Some(Value::Str(format!("{} active modeshift", source.name()))));
        }
        id
    }

    /// The group of a mode shift goes with the last command that leads to it.
    fn drop_shifts(&mut self, mut left: Vec<String>) {
        while let Some(id) = left.pop() {
            let root = self.mappings_mut();
            if shifts_in(root).contains(&id) {
                continue;
            }
            let mut bound = false;
            for (_, preset) in root.0.iter_mut().filter(|(k, _)| k.eq_ignore_ascii_case("preset")) {
                let Value::Obj(preset) = preset else { continue };
                for (_, list) in preset.0.iter_mut().filter(|(k, _)| k.eq_ignore_ascii_case("group_source_bindings")) {
                    let Value::Obj(list) = list else { continue };
                    let shift = |text: &Value| text.as_str().is_some_and(|text| text.split_whitespace().any(|w| w == "modeshift"));
                    list.0.retain(|(group, text)| *group != id || !shift(text));
                    bound |= list.0.iter().any(|(group, _)| *group == id);
                }
            }
            if bound {
                continue;
            }
            root.0.retain_mut(|(key, value)| match value {
                Value::Obj(group) if key.eq_ignore_ascii_case("group") && group.str("id") == Some(&id) => {
                    left.extend(shifts_in(group));
                    false
                }
                _ => true,
            });
        }
    }

    pub fn set_setting(&mut self, group: &str, key: &str, value: Option<&str>) {
        if let Some(group) = self.group_mut(group) {
            if value.is_some() || group.obj("settings").is_some() {
                group.child("settings").put(key, value.map(|v| Value::Str(v.into())));
            }
        }
    }

    /// Replace what an input does. Activators that the player switched off or that Aurora does not know stay in the file.
    pub fn set_activators(&mut self, group: &str, input: &str, activators: &[Activator]) {
        let Some(group) = self.group_mut(group) else { return };
        let inputs = group.child("inputs");
        let one = inputs.child(input);
        let left = shifts_in(one);
        let mut list = input_obj(activators);
        list.0.extend(one.obj("activators").into_iter().flat_map(|old| &old.0).filter(|(name, _)| ActivatorKind::parse(name).is_none()).cloned());
        one.put("activators", (!list.0.is_empty()).then_some(Value::Obj(list)));
        if one.0.is_empty() {
            inputs.put(input, None);
        }
        self.drop_shifts(left);
    }

    /// Add an action set, empty or with a copy of another one. Its number is the result.
    pub fn add_set(&mut self, title: &str, copy: Option<usize>) -> usize {
        self.insert_set(title, None, copy)
    }

    /// Add a layer to an action set.
    pub fn add_layer(&mut self, set: usize, title: &str) -> usize {
        self.insert_set(title, Some(set), None)
    }

    fn insert_set(&mut self, title: &str, parent: Option<usize>, copy: Option<usize>) -> usize {
        let layout = Layout::read(self);
        let taken = |name: &String| layout.sets.iter().any(|s| s.name == *name);
        let name = if layout.sets.is_empty() { "Default".to_string() } else { (1_000_001..).map(|n| format!("Preset_{n}")).find(|n| !taken(n)).expect("a free name") };
        // Commands count sets first and layers after them.
        let at = if parent.is_some() { layout.sets.len() } else { layout.sets.iter().take_while(|s| !s.layer).count() };
        self.renumber(|n| Some(if n > at { n + 1 } else { n }));
        let mut about = Obj::default().with("title", plain_text(title)).with("legacy_set", if layout.native { "0" } else { "1" });
        if let Some(parent) = parent.and_then(|p| layout.sets.get(p)) {
            about = about.with("set_layer", "1").with("parent_set_name", parent.name.clone());
        }
        let list = if parent.is_some() { "action_layers" } else { "actions" };
        self.mappings_mut().child(list).put(&name, Some(Value::Obj(about)));
        let (mut groups, mut copied) = (Obj::default(), Vec::new());
        let source = copy.and_then(|n| objects(self.mappings(), "preset").nth(n)).and_then(|(_, p)| p.obj("group_source_bindings")).cloned().unwrap_or_default();
        for (id, bound) in source.0 {
            let old = objects(self.mappings(), "group").find(|(_, g)| g.str("id") == Some(&id)).map(|(_, g)| g.clone());
            if let Some(mut group) = old {
                let new = self.new_group(&Mode::Disabled);
                group.put("id", Some(Value::Str(new.clone())));
                *self.group_mut(&new).expect("just made") = group;
                groups.0.push((new, bound));
                copied.push(id);
            }
        }
        // The mode shifts of the copy lead to its own groups.
        for (new, _) in &groups.0 {
            let Some(group) = self.group_mut(new) else { continue };
            commands_mut(group, &mut |text| {
                let (command, rest) = text.split_at(text.find(',').unwrap_or(text.len()));
                if let Some(Output::Shift(source, old)) = Output::parse(command)
                    && let Some(at) = copied.iter().position(|id| *id == old)
                {
                    *text = Output::Shift(source, groups.0[at].0.clone()).encode() + rest;
                }
            });
        }
        let preset = Obj::default().with("id", at.to_string()).with("name", name).with_obj("group_source_bindings", groups);
        let root = self.mappings_mut();
        let places: Vec<usize> = root.0.iter().enumerate().filter(|(_, (k, _))| k.eq_ignore_ascii_case("preset")).map(|(n, _)| n).collect();
        let place = places.get(at).copied().or(places.last().map(|n| n + 1)).unwrap_or(root.0.len());
        root.0.insert(place, ("preset".into(), Value::Obj(preset)));
        self.number_presets();
        at
    }

    pub fn rename_set(&mut self, set: usize, title: &str) {
        let Some(set) = Layout::read(self).sets.into_iter().nth(set) else { return };
        let list = if set.layer { "action_layers" } else { "actions" };
        self.mappings_mut().child(list).child(&set.name).put("title", Some(Value::Str(plain_text(title).into())));
    }

    /// Remove an action set with its layers, or a layer. The last set stays. Commands that led there go.
    pub fn remove_set(&mut self, set: usize) {
        let layout = Layout::read(self);
        let Some(gone) = layout.sets.get(set) else { return };
        if !gone.layer && layout.sets.iter().filter(|s| !s.layer).count() < 2 {
            return;
        }
        let child = |s: &super::layout::ActionSet| s.layer && !gone.layer && s.parent.as_deref() == Some(&gone.name);
        for n in (0..layout.sets.len()).rev().filter(|n| *n == set || child(&layout.sets[*n])) {
            let name = &layout.sets[n].name;
            let root = self.mappings_mut();
            for list in ["actions", "action_layers"] {
                if root.obj(list).is_some() {
                    root.child(list).put(name, None);
                }
            }
            let place = root.0.iter().enumerate().filter(|(_, (k, _))| k.eq_ignore_ascii_case("preset")).map(|(at, _)| at).nth(n);
            root.0.remove(place.expect("a set has a preset"));
            self.renumber(|m| match m.cmp(&(n + 1)) {
                std::cmp::Ordering::Less => Some(m),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(m - 1),
            });
        }
        self.number_presets();
    }

    fn number_presets(&mut self) {
        let presets = self.mappings_mut().0.iter_mut().filter(|(k, _)| k.eq_ignore_ascii_case("preset"));
        for (n, (_, preset)) in presets.enumerate() {
            if let Value::Obj(preset) = preset {
                preset.put("id", Some(Value::Str(n.to_string())));
            }
        }
    }

    /// Give the sets and layers that commands name their new numbers; without one the command does nothing.
    fn renumber(&mut self, new: impl Fn(usize) -> Option<usize>) {
        commands_mut(self.mappings_mut(), &mut |text| {
            let mut fields = text.splitn(2, ',');
            let command = fields.next().unwrap_or_default().to_string();
            let Some(Output::Set(n) | Output::AddLayer(n) | Output::RemoveLayer(n) | Output::HoldLayer(n)) = Output::parse(&command) else { return };
            if new(n) == Some(n) {
                return;
            }
            let words: Vec<&str> = command.split_whitespace().collect();
            let command = match new(n) {
                Some(n) => [&words[..2], &[n.to_string().as_str()], &words[3..]].concat().join(" "),
                None => Output::Unassigned.encode(),
            };
            *text = match fields.next() {
                Some(rest) => format!("{command},{rest}"),
                None => command,
            };
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(doc: &LayoutDocument) -> LayoutDocument {
        LayoutDocument::parse(&doc.write()).expect("what the editor writes can be read")
    }

    #[test]
    fn a_first_change_starts_from_a_gamepad_and_is_written_in_steams_form() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::A, &Output::Key(0x20));
        doc.set_binding(Control::RightStick, &Output::MouseMove);
        let doc = read(&doc);
        let text = doc.write();
        assert!(text.contains("\"key_press SPACE, , , \"") && !text.contains("aurora_bindings"), "{text}");
        let simple = doc.simple();
        assert_eq!(simple[&Control::A], [Output::Key(0x20)]);
        assert_eq!(simple[&Control::B], [Output::Pad(Control::B)]);
        assert_eq!(simple[&Control::LT], [Output::Pad(Control::LT)]);
        assert_eq!(simple[&Control::RightStick], [Output::MouseMove]);
        assert_eq!(simple[&Control::LeftStick], [Output::Pad(Control::LeftStick)]);
    }

    #[test]
    fn the_layout_of_an_older_aurora_is_carried_over_with_the_next_change() {
        let older = r#""controller_mappings" { "version" "3" "aurora_bindings" { "Gyroscope" "pad Right stick" "LS ↑" "key_press W" } }"#;
        let mut doc = LayoutDocument::parse(older).unwrap();
        doc.set_binding(Control::Y, &Output::MouseButton(1));
        let doc = read(&doc);
        let simple = doc.simple();
        assert_eq!(simple[&Control::Gyro], [Output::Pad(Control::RightStick)]);
        assert_eq!(simple[&Control::LeftStickUp], [Output::Key(0x57)]);
        assert_eq!(doc.overrides().count(), 0);
        let layout = Layout::read(&doc);
        let left = &layout.groups[layout.sets[0].active.iter().rfind(|(s, _)| *s == Source::LeftStick).unwrap().1];
        assert_eq!(left.inputs.iter().filter(|i| i.activators[0].kind == ActivatorKind::Analog).count(), 3, "the other ways still move the stick");
    }

    #[test]
    fn the_click_of_a_stick_stays_when_the_stick_changes() {
        use Control::{L3, LeftStick, LeftStickUp, R3, RightStick};
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::A, &Output::Pad(Control::A));
        assert_eq!((&doc.simple()[&L3][..], &doc.simple()[&R3][..]), (&[Output::Pad(L3)][..], &[Output::Pad(R3)][..]));
        doc.set_binding(L3, &Output::Key(0x43));
        for output in [Output::MouseMove, Output::Unassigned, Output::Pad(RightStick)] {
            doc.set_binding(LeftStick, &output);
            let simple = read(&doc).simple();
            assert_eq!((&simple[&LeftStick], &simple[&L3]), (&vec![output], &vec![Output::Key(0x43)]));
        }
        doc.set_binding(LeftStickUp, &Output::Key(0x57));
        assert_eq!(doc.simple()[&L3], [Output::Key(0x43)], "one way of the stick is a key");
        // The group of the mouse is taken again, but not the click that it had then.
        doc.set_binding(L3, &Output::Key(0x58));
        doc.set_binding(LeftStick, &Output::MouseMove);
        assert_eq!(doc.simple()[&L3], [Output::Key(0x58)]);
    }

    /// Steam's first format, as its own templates have it: made up, with one set at the top or in a preset.
    #[test]
    fn a_file_of_steams_first_format_is_written_in_the_present_one() {
        let groups = r#""group" { "id" "0" "mode" "four_buttons" "bindings" { "button_a" "key_press ENTER, Use" "button_b" "key_press ESCAPE" } "settings" { "button_size" "17994" } }
            "group" { "id" "1" "mode" "joystick_mouse" "bindings" { "click" "mouse_button LEFT" } }"#;
        let set = r#""group_source_bindings" { "0" "button_diamond" "1" "right_joystick active" } "switch_bindings" { "bindings" { "left_bumper" "key_press LEFT_CONTROL" "button_menu" "key_press TAB" } }"#;
        for set in [set.to_string(), format!(r#""preset" {{ "id" "0" "name" "Default" {set} }}"#)] {
            let mut doc = LayoutDocument::parse(&format!(r#""controller_mappings" {{ "version" "2" {groups} {set} }}"#)).unwrap();
            let before = doc.simple();
            assert_eq!(before.len(), 6, "{before:?}");
            doc.modernize();
            let mut doc = read(&doc);
            assert_eq!(doc.simple(), before);
            let layout = Layout::read(&doc);
            assert_eq!((layout.sets.len(), layout.sets[0].title.as_str(), doc.mappings().str("version")), (1, "Default", Some("3")));
            assert_eq!(layout.groups[0].inputs[0].activators[0].bindings[0].label, "Use");
            doc.modernize();
            assert_eq!(Layout::read(&doc), layout, "once is enough");
            // What an editor changes takes the place of the old command.
            let tab = plain(Output::Key(0x09));
            for (source, input) in [(Source::Diamond, "button_a"), (Source::Switches, "left_bumper")] {
                let (group, _) = doc.active_group(0, source).unwrap();
                doc.set_activators(&group, input, &tab);
            }
            let after = read(&doc);
            assert_eq!((&after.simple()[&Control::A][..], &after.simple()[&Control::LB][..]), (&[Output::Key(0x09)][..], &[Output::Key(0x09)][..]));
            assert!(!after.write().contains("ENTER") && !after.write().contains("LEFT_CONTROL"), "{}", after.write());
        }
    }

    #[test]
    fn sets_and_layers_keep_the_commands_that_lead_to_them_right() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::Back, &Output::Unassigned);
        let layer = doc.add_layer(0, "Aim");
        assert_eq!(layer, 1);
        doc.set_binding(Control::LB, &Output::HoldLayer(2));
        let menu = doc.add_set("Menu", Some(0));
        assert_eq!(menu, 1, "a set stands before the layers");
        assert_eq!(doc.simple()[&Control::LB], [Output::HoldLayer(3)]);
        doc.set_binding(Control::RB, &Output::Set(2));
        let doc2 = read(&doc);
        let layout = Layout::read(&doc2);
        assert_eq!(layout.sets.iter().map(|s| (s.title.as_str(), s.layer)).collect::<Vec<_>>(), [("Default", false), ("Menu", false), ("Aim", true)]);
        assert_eq!(layout.sets[1].active.len(), layout.sets[0].active.len(), "a copy");
        doc.remove_set(1);
        assert_eq!(doc.simple()[&Control::LB], [Output::HoldLayer(2)]);
        assert_eq!(doc.simple()[&Control::RB], [Output::Unassigned], "the way to a set that is gone");
        doc.remove_set(0);
        assert_eq!(Layout::read(&doc).sets.len(), 2, "one set always stays");
    }

    #[test]
    fn a_change_leaves_the_rest_of_the_file_alone() {
        let text = r#""controller_mappings" { "version" "3" "progenitor" "x" "group" { "id" "4" "mode" "four_buttons" "inputs" {
            "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action set_led 1 2 3, Red, icon.png #fff" } } "Triple_Press" { "bindings" { "binding" "key_press W" } } } "disabled_activators" { "Long_Press" { "bindings" { } } } } }
            "settings" { "sparkle" "1" } } "preset" { "id" "0" "name" "Default" "group_source_bindings" { "4" "button_diamond active" } } }"#;
        let mut doc = LayoutDocument::parse(text).unwrap();
        let mut acts = Layout::read(&doc).groups[0].inputs[0].activators.clone();
        acts.push(Activator { kind: ActivatorKind::Long, settings: Settings(vec![("long_press_time".into(), "300".into())]), bindings: vec![Binding::new(Output::Wheel(1), "Zoom, in")] });
        doc.set_activators("4", "button_a", &acts);
        doc.set_setting("4", "requires_click", Some("0"));
        let written = read(&doc).write();
        for kept in ["\"progenitor\"", "set_led 1 2 3, Red, icon.png #fff", "\"disabled_activators\"", "\"sparkle\"", "\"long_press_time\"\t\t\"300\"", "mouse_wheel SCROLL_UP, Zoom  in, , ", "\"Triple_Press\""] {
            assert!(written.contains(kept), "{kept} is missing in {written}");
        }
        doc.set_activators("4", "button_a", &[]);
        let written = read(&doc).write();
        assert!(written.contains("\"disabled_activators\"") && !written.contains("Full_Press"), "{written}");
    }

    #[test]
    fn a_source_that_goes_back_to_a_mode_finds_its_old_group() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::RightStick, &Output::Pad(Control::RightStick));
        let stick = doc.active_group(0, Source::RightStick).unwrap().0;
        let mouse = doc.set_mode(0, Source::RightStick, &Mode::JoystickMouse);
        assert_ne!(stick, mouse);
        assert_eq!(doc.set_mode(0, Source::RightStick, &Mode::JoystickMove), stick);
        let shift = doc.shift_group(0, Source::RightStick, &Mode::ScrollWheel);
        doc.set_binding(Control::LB, &Output::Shift(Source::RightStick, shift.clone()));
        assert_eq!(doc.active_group(0, Source::RightStick).unwrap().0, stick, "a mode shift waits for its button");
        assert!(read(&doc).write().contains(&format!("\"mode_shift right_joystick {shift}, , , \"")));
        let copy = doc.add_set("Copy", Some(0));
        let own = doc.groups_of(copy, Source::RightStick, true);
        assert_ne!(own, [shift.clone()], "the copy has a group of its own");
        assert!(doc.write().contains(&format!("\"mode_shift right_joystick {}, , , \"", own[0])), "and its button leads there");
        doc.set_group_mode(&shift, &Mode::Dpad);
        assert_eq!(doc.groups_of(0, Source::RightStick, true), [shift]);
    }

    #[test]
    fn the_group_of_a_mode_shift_goes_with_its_last_command() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::RightStick, &Output::Pad(Control::RightStick));
        let before = objects(doc.mappings(), "group").count();
        let outer = doc.shift_group(0, Source::RightStick, &Mode::JoystickMouse);
        let inner = doc.shift_group(0, Source::Dpad, &Mode::Dpad);
        doc.set_activators(&outer, "click", &plain(Output::Shift(Source::Dpad, inner.clone())));
        for control in [Control::LB, Control::RB] {
            doc.set_binding(control, &Output::Shift(Source::RightStick, outer.clone()));
        }
        doc.set_binding(Control::LB, &Output::Key(0x20));
        assert_eq!(doc.groups_of(0, Source::RightStick, true), [outer], "the other button still leads there");
        doc.set_binding(Control::RB, &Output::Unassigned);
        let doc = read(&doc);
        assert_eq!((doc.groups_of(0, Source::RightStick, true).len(), doc.groups_of(0, Source::Dpad, true).len()), (0, 0));
        assert_eq!(objects(doc.mappings(), "group").count(), before, "nor what only its own buttons led to");
        assert_eq!(doc.active_group(0, Source::RightStick).unwrap().1, Mode::JoystickMove);
    }

    #[test]
    fn a_name_that_starts_with_a_hash_is_shown() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::A, &Output::Pad(Control::A));
        doc.rename_set(0, "#1 foot");
        doc.add_set("#2 car", Some(0));
        assert_eq!(Layout::read(&read(&doc)).sets.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["1 foot", "2 car"]);
    }

    #[test]
    fn a_layer_can_leave_a_part_alone_again() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::RightStick, &Output::Pad(Control::RightStick));
        let layer = doc.add_layer(0, "Aim");
        doc.set_mode(layer, Source::RightStick, &Mode::JoystickMouse);
        assert_eq!(doc.active_group(layer, Source::RightStick).unwrap().1, Mode::JoystickMouse);
        doc.unbind(layer, Source::RightStick);
        assert_eq!(doc.active_group(layer, Source::RightStick), None);
        assert!(doc.active_group(0, Source::RightStick).is_some(), "the set keeps it");
    }
}
