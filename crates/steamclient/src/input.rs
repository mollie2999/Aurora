//! ISteamInput (and the older ISteamController): game actions from Xbox-style
//! pads. The pads are read through XInput (plus, on Windows, the pads
//! XInput can't see, which the app reads with SDL3: see pads.rs); which
//! button does which action comes from the game's Steam Input bindings (a controller_mappings VDF:
//! the player's configuration, the one the game ships, or the game's
//! official one), which Aurora finds like Steam's client does.
//!
//! Without bindings no controller is reported, so the game uses its own
//! controller support, as it would without Steam Input. Gyro, trackpads,
//! mouse-style modes, haptics other than rumble and the binding panel
//! (Steam's overlay configurator) aren't available.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::ifaces::{This, text};
use crate::pads::{Pad, SteamInputPad};
use crate::pads_shm::{self, PadCalibration};
use crate::protocol::{Reply, Request};
use vdf::controller::{Control, LayoutDocument, Output};
use crate::state::{Bytes, lock};
use crate::vt::Fp;
use std::collections::HashMap;
use std::ffi::c_char;
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub fn imp(name: &str) -> Option<Fp> {
    macro_rules! f {
        ($f:expr) => {
            Some($f as Fp)
        };
    }
    match name {
        "Init" => f!(init),
        "Shutdown" | "BNewDataAvailable" | "BWaitForData" => f!(yes),
        "SetInputActionManifestFilePath" => f!(set_manifest_path),
        "RunFrame" => f!(run_frame),
        "GetConnectedControllers" => f!(connected),
        "GetActionSetHandle" => f!(set_handle),
        "ActivateActionSet" => f!(activate_set),
        "GetCurrentActionSet" => f!(current_set),
        "ActivateActionSetLayer" => f!(activate_layer),
        "DeactivateActionSetLayer" => f!(deactivate_layer),
        "DeactivateAllActionSetLayers" => f!(deactivate_layers),
        "GetActiveActionSetLayers" => f!(active_layers),
        "GetDigitalActionHandle" => f!(digital_handle),
        "GetDigitalActionData" => f!(digital_data),
        "GetDigitalActionOrigins" => f!(digital_origins),
        "GetAnalogActionHandle" => f!(analog_handle),
        "GetAnalogActionData" => f!(analog_data),
        "GetAnalogActionOrigins" => f!(analog_origins),
        "GetStringForDigitalActionName" | "GetStringForAnalogActionName" => f!(action_name),
        "GetStringForActionOrigin" => f!(origin_name),
        "TriggerVibration" => f!(vibrate),
        "TriggerVibrationExtended" => f!(vibrate),
        "GetMotionData" => f!(motion_data),
        "GetInputTypeForHandle" => f!(input_type),
        "GetControllerForGamepadIndex" => f!(for_index),
        "GetGamepadIndexForController" => f!(index_of),
        "GetActionOriginFromXboxOrigin" => f!(from_xbox_origin),
        "TranslateActionOrigin" => f!(translate_origin),
        _ => None,
    }
}

extern "C" fn yes() -> bool {
    true
}

// ------------------------------------------------------------------ XInput

const A: u16 = 0x1000;
const B: u16 = 0x2000;
const X: u16 = 0x4000;
const Y: u16 = 0x8000;
const UP: u16 = 0x0001;
const DOWN: u16 = 0x0002;
const LEFT: u16 = 0x0004;
const RIGHT: u16 = 0x0008;
const START: u16 = 0x0010;
const BACK: u16 = 0x0020;
const LS: u16 = 0x0040;
const RS: u16 = 0x0080;
const LB: u16 = 0x0100;
const RB: u16 = 0x0200;

// ---------------------------------------------------------------- bindings

#[derive(Debug, PartialEq, Eq)]
enum ActivatorKind {
    FullPress,
    StartPress,
    Release,
    LongPress,
}

#[derive(Debug)]
pub(crate) struct ActivatorBinding<T = String> {
    kind: ActivatorKind,
    delay_start: Duration,
    delay_end: Duration,
    actions: Vec<T>,
}

impl<T> ActivatorBinding<T> {
    pub(crate) fn timed(&self) -> bool {
        self.kind != ActivatorKind::FullPress || !self.delay_start.is_zero() || !self.delay_end.is_zero()
    }
}

pub(crate) fn activators<T>(input: &vdf::Obj, select: impl Fn(Output) -> Option<T>) -> Vec<ActivatorBinding<T>> {
    let mut result = Vec::new();
    for (name, value) in input.obj("activators").into_iter().flat_map(vdf::Obj::iter) {
        let Some(act) = value.as_obj() else { continue };
        let actions: Vec<_> = vdf::controller::activator_commands(act)
            .filter_map(Output::parse).filter_map(&select).collect();
        if actions.is_empty() {
            continue;
        }
        let kind = match name.to_ascii_lowercase().as_str() {
            "start_press" => ActivatorKind::StartPress,
            "release" | "release_press" => ActivatorKind::Release,
            "long_press" => ActivatorKind::LongPress,
            // Full_Press and previously supported unrecognized activators.
            _ => ActivatorKind::FullPress,
        };
        let ms = |key| act.obj("settings")?.u64(key).map(Duration::from_millis);
        let delay_start = match kind {
            // Default to a 320 ms hold only when neither threshold is specified.
            ActivatorKind::LongPress => ms("long_press_time")
                .or_else(|| ms("delay_start"))
                .unwrap_or(Duration::from_millis(320)),
            _ => ms("delay_start").unwrap_or_default(),
        };
        result.push(ActivatorBinding { kind, delay_start, delay_end: ms("delay_end").unwrap_or_default(), actions });
    }
    result
}

#[derive(Default, Clone, Copy)]
pub(crate) struct PressState {
    pressed: Option<Instant>,
    released: Option<Instant>,
    previous: Option<Instant>,
    sampled: Option<Instant>,
}

impl PressState {
    pub(crate) fn update(mut self, down: bool, now: Instant) -> Self {
        if self.sampled == Some(now) {
            return self;
        }
        self.previous = self.sampled.replace(now);
        if down && !self.down() {
            self.pressed = Some(now);
        } else if !down && self.down() {
            self.released = Some(now);
        }
        self
    }

    fn down(&self) -> bool {
        self.pressed > self.released
    }

    pub(crate) fn active<'a, T>(&self, binding: &'a ActivatorBinding<T>) -> &'a [T] {
        let Some(now) = self.sampled else { return &[] };
        let start = binding.delay_start;
        let end = binding.delay_end;
        let pulse = |edge: Instant| {
            let elapsed = now.duration_since(edge);
            // Several polls may occur in a frame. Also expose a delayed pulse
            // on the first sample across its threshold at low polling rates.
            let width = if end.is_zero() { Duration::from_millis(16) } else { end };
            elapsed >= start && (elapsed - start < width
                || self.previous.is_none_or(|t| t < edge || t.duration_since(edge) < start))
        };
        let active = match binding.kind {
            ActivatorKind::StartPress => self.pressed.is_some_and(|press| {
                pulse(press) && (self.down()
                    || self.released.is_some_and(|release| release.duration_since(press) >= start))
            }),
            ActivatorKind::Release => self.released.is_some_and(pulse),
            ActivatorKind::FullPress | ActivatorKind::LongPress => self.pressed.is_some_and(|press| {
                if self.down() {
                    now.duration_since(press) >= start
                } else {
                    self.released.is_some_and(|release| {
                        release.duration_since(press) >= start && now.duration_since(release) < end
                    })
                }
            }),
        };
        if active { &binding.actions } else { &[] }
    }
}

#[derive(Debug)]
struct DigitalInput {
    // Unique within the compiled layout, including across groups.
    timing_id: Option<usize>,
    name: String,
    bindings: Vec<ActivatorBinding>,
}

impl DigitalInput {
    fn binds(&self, action: &str) -> bool {
        self.bindings.iter().any(|b| b.actions.iter().any(|a| a == action))
    }
}

/// One group (a source's mode): its digital inputs and analog game actions.
#[derive(Default, Debug)]
struct Group {
    mode: String,
    inputs: Vec<DigitalInput>,
    /// Analog actions the whole group drives.
    analog: Vec<String>,
}

#[derive(Default, Debug)]
pub struct Bindings {
    groups: HashMap<String, Group>,
    timed_inputs: usize,
    /// Action set or layer name → (source, group id) when it's active.
    presets: HashMap<String, Vec<(String, String)>>,
    layers: Vec<String>,
    /// Deterministic default if a game has not activated a set yet.
    first: Option<String>,
    overrides: Vec<(Control, Output)>,
}

impl Bindings {
    pub fn parse(text: &str) -> Option<Bindings> {
        Self::compile(&LayoutDocument::parse(text).ok()?)
    }

    fn compile(doc: &LayoutDocument) -> Option<Bindings> {
        let m = doc.mappings();
        let mut b = Bindings::default();
        for (k, v) in m.iter() {
            let Some(o) = v.as_obj() else { continue };
            match k.to_ascii_lowercase().as_str() {
                "group" => {
                    let id = o.str("id").unwrap_or_default().to_string();
                    let mut g = Group { mode: o.str("mode").unwrap_or_default().to_string(), ..Default::default() };
                    if let Some(inputs) = o.obj("inputs") {
                        for (name, input) in inputs.iter() {
                            if let Some(input) = input.as_obj() {
                                let acts = activators(input, |output| match output {
                                    Output::Native(_, action) => Some(action),
                                    _ => None,
                                });
                                if !acts.is_empty() {
                                    let timing_id = acts.iter().any(ActivatorBinding::timed).then(|| {
                                        b.timed_inputs += 1;
                                        b.timed_inputs
                                    });
                                    g.inputs.push(DigitalInput { timing_id, name: name.to_string(), bindings: acts });
                                }
                            }
                        }
                    }
                    if let Some(ga) = o.obj("gameactions") {
                        g.analog.extend(ga.iter().filter_map(|(_, a)| a.as_str()).map(str::to_string));
                    }
                    b.groups.insert(id, g);
                }
                "preset" => {
                    let name = o.str("name").unwrap_or_default().to_string();
                    let list = o
                        .obj("group_source_bindings")
                        .map(|g| {
                            g.iter()
                                .filter_map(|(gid, v)| {
                                    let mut w = v.as_str()?.split_whitespace();
                                    let source = w.next()?.to_string();
                                    (w.next()?.eq_ignore_ascii_case("active")
                                        && !w.next().is_some_and(|kind| kind.eq_ignore_ascii_case("modeshift")))
                                        .then(|| (source, gid.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    b.first.get_or_insert_with(|| name.clone());
                    b.presets.insert(name, list);
                }
                "action_layers" => b.layers.extend(o.iter().map(|(n, _)| n.to_string())),
                _ => {}
            }
        }
        b.overrides = doc.overrides().collect();
        (!b.presets.is_empty()).then_some(b)
    }

    /// Active (source, group) for a set plus layers (a layer's sources win).
    fn active(&self, set: &str, layers: &[String]) -> Vec<(&str, &Group)> {
        let mut by_source: HashMap<&str, &Group> = HashMap::new();
        let first = self.presets.get(set).or_else(|| self.first.as_ref().and_then(|name| self.presets.get(name)));
        for preset in first.into_iter().chain(layers.iter().filter_map(|l| self.presets.get(l))) {
            for (source, gid) in preset {
                if let Some(g) = self.groups.get(gid) {
                    by_source.insert(source.as_str(), g);
                }
            }
        }
        by_source.into_iter().collect()
    }
}

fn trigger_edge(calibrated: bool, cal: &PadCalibration) -> u8 {
    if calibrated { 0 } else { (cal.trigger_threshold * 255.0).round().max(1.0) as u8 }
}

/// Is `input` of a group on `source` pressed?
fn pressed(p: &Pad, source: &str, mode: &str, input: &str, trigger_edge: u8) -> bool {
    let stick = |x: i16, y: i16| (x as f32 / 32767.0, y as f32 / 32767.0);
    let dir = |(x, y): (f32, f32), input: &str| match input {
        "dpad_north" => y > 0.5,
        "dpad_south" => y < -0.5,
        "dpad_east" => x > 0.5,
        "dpad_west" => x < -0.5,
        "edge" => (x * x + y * y).sqrt() > 0.9,
        _ => false,
    };
    let b = |m: u16| p.buttons & m != 0;
    match (source, input) {
        ("button_diamond", "button_a") => b(A),
        ("button_diamond", "button_b") => b(B),
        ("button_diamond", "button_x") => b(X),
        ("button_diamond", "button_y") => b(Y),
        ("dpad", "dpad_north") => b(UP),
        ("dpad", "dpad_south") => b(DOWN),
        ("dpad", "dpad_east") => b(RIGHT),
        ("dpad", "dpad_west") => b(LEFT),
        ("switch", "button_escape") => b(START),
        ("switch", "button_menu") => b(BACK),
        ("switch", "left_bumper") => b(LB),
        ("switch", "right_bumper") => b(RB),
        ("left_joystick", "click") => b(LS),
        ("right_joystick", "click") => b(RS),
        ("left_joystick", i) if mode != "trigger" => dir(stick(p.lx, p.ly), i),
        ("right_joystick", i) => dir(stick(p.rx, p.ry), i),
        ("left_trigger", "click") => p.lt > 216,
        ("right_trigger", "click") => p.rt > 216,
        ("left_trigger", "edge") => p.lt > trigger_edge,
        ("right_trigger", "edge") => p.rt > trigger_edge,
        _ => false,
    }
}

/// (EInputSourceMode, x, y) of a source driving an analog action.
fn analog_value(p: &Pad, source: &str, mode: &str, cal: &PadCalibration, already_calibrated: bool) -> (i32, f32, f32) {
    let (l_dz, r_dz, trig_th) = if already_calibrated {
        (0.0, 0.0, 0.0)
    } else {
        (cal.left_deadzone, cal.right_deadzone, cal.trigger_threshold)
    };
    let v = |x: i16, y: i16, dz: f32| pads_shm::apply_stick_f32((x as f32 / 32767.0).clamp(-1.0, 1.0), (y as f32 / 32767.0).clamp(-1.0, 1.0), dz);
    let (x, y) = match source {
        "left_joystick" => v(p.lx, p.ly, l_dz),
        "right_joystick" => v(p.rx, p.ry, r_dz),
        "left_trigger" => (pads_shm::apply_trigger_f32(p.lt as f32 / 255.0, trig_th), 0.0),
        "right_trigger" => (pads_shm::apply_trigger_f32(p.rt as f32 / 255.0, trig_th), 0.0),
        "dpad" => (((p.buttons & RIGHT != 0) as i32 - (p.buttons & LEFT != 0) as i32) as f32, ((p.buttons & UP != 0) as i32 - (p.buttons & DOWN != 0) as i32) as f32),
        _ => (0.0, 0.0),
    };
    match mode {
        "trigger" => (10, x, 0.0),
        // Mouse-like deltas, roughly what Steam's camera mode gives per frame.
        "joystick_camera" => (8, x * 12.0, -y * 12.0),
        "dpad" => (1, x, y),
        _ => (6, x, y),
    }
}

/// EInputActionOrigin for an Xbox One pad input (Steam Input's numbering).
fn origin(source: &str, input: &str) -> i32 {
    match (source, input) {
        ("button_diamond", "button_a") => 114,
        ("button_diamond", "button_b") => 115,
        ("button_diamond", "button_x") => 116,
        ("button_diamond", "button_y") => 117,
        ("switch", "left_bumper") => 118,
        ("switch", "right_bumper") => 119,
        ("switch", "button_escape") => 124,
        ("switch", "button_menu") => 125,
        ("left_trigger", "click") => 127,
        ("left_trigger", _) => 126,
        ("right_trigger", "click") => 129,
        ("right_trigger", _) => 128,
        ("left_joystick", "click") => 131,
        ("left_joystick", "dpad_north") => 132,
        ("left_joystick", "dpad_south") => 133,
        ("left_joystick", "dpad_west") => 134,
        ("left_joystick", "dpad_east") => 135,
        ("left_joystick", _) => 130,
        ("right_joystick", "click") => 137,
        ("right_joystick", "dpad_north") => 138,
        ("right_joystick", "dpad_south") => 139,
        ("right_joystick", "dpad_west") => 140,
        ("right_joystick", "dpad_east") => 141,
        ("right_joystick", _) => 136,
        ("dpad", "dpad_north") => 142,
        ("dpad", "dpad_south") => 143,
        ("dpad", "dpad_west") => 144,
        ("dpad", "dpad_east") => 145,
        ("dpad", _) => 146,
        _ => 0,
    }
}

fn origin_text(o: i32) -> &'static str {
    match o {
        114 => "A Button",
        115 => "B Button",
        116 => "X Button",
        117 => "Y Button",
        118 => "Left Bumper",
        119 => "Right Bumper",
        124 => "Menu Button",
        125 => "View Button",
        126 => "Left Trigger",
        127 => "Left Trigger Click",
        128 => "Right Trigger",
        129 => "Right Trigger Click",
        130 => "Left Stick",
        131 => "Left Stick Click",
        136 => "Right Stick",
        137 => "Right Stick Click",
        142 => "D-Pad Up",
        143 => "D-Pad Down",
        144 => "D-Pad Left",
        145 => "D-Pad Right",
        146 => "D-Pad",
        132..=135 | 138..=141 => "Stick Direction",
        _ => "",
    }
}

// ------------------------------------------------------------------- state

#[derive(Default)]
enum LoadState {
    #[default]
    Idle,
    Loading(Instant),
    Loaded,
    Absent,
    TransientError(Instant),
}

#[derive(Default)]
struct Input {
    bindings: Option<Bindings>,
    manifest_bindings: Option<Bindings>,
    manifest_path: Option<String>,
    load_state: LoadState,
    waited_once: bool,
    disabled_logged: bool,
    /// Interned names: handle = index + 1.
    sets: Vec<String>,
    actions: Vec<String>,
    /// Per controller: active set and layers.
    active: HashMap<u64, (u64, Vec<u64>)>,
    pads: [Option<SteamInputPad>; 4],
    presses: HashMap<(u64, usize), PressState>,
    polled: Option<Instant>,
    cal: Option<PadCalibration>,
}

static I: LazyLock<Mutex<Input>> = LazyLock::new(|| Mutex::new(Input::default()));
static LOAD_CV: LazyLock<Condvar> = LazyLock::new(Condvar::new);

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;

fn st() -> MutexGuard<'static, Input> {
    I.lock().unwrap_or_else(|e| e.into_inner())
}

fn cal(s: &mut Input) -> PadCalibration {
    *s.cal.get_or_insert_with(crate::pads::calibration)
}

fn read_bounded_text(path: &std::path::Path, cap: u64) -> Option<String> {
    use std::io::Read;
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(cap + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > cap {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// Resolve a relative VDF path referenced by a manifest strictly inside `dir`.
fn safe_manifest_child(dir: &std::path::Path, rel: &str) -> Option<std::path::PathBuf> {
    use std::path::Component;
    if rel.is_empty() {
        return None;
    }
    let rel_path = std::path::Path::new(rel);
    if rel_path.is_absolute()
        || !rel_path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let canon_dir = std::fs::canonicalize(dir).ok()?;
    let canon_child = std::fs::canonicalize(dir.join(rel_path)).ok()?;
    canon_child.starts_with(&canon_dir).then_some(canon_child)
}

/// Try to load an Xbox-compatible `controller_mappings` VDF referenced by a
/// game's `SetInputActionManifestFilePath` (either directly or from its
/// `configuration` / `default_bindings` entries in the same directory).
fn load_bindings_from_manifest(manifest_path: &str) -> Option<Bindings> {
    let path = std::path::Path::new(manifest_path);
    let text = read_bounded_text(path, MAX_MANIFEST_BYTES)?;
    if let Some(b) = Bindings::parse(&text) {
        return Some(b);
    }
    let dir = path.parent()?;
    let doc = vdf::parse(&text).ok()?;
    let root = doc.obj("In Game Actions").or_else(|| doc.obj("actions"))?;
    let mut candidates: Vec<(usize, std::path::PathBuf)> = Vec::new();
    if let Some(cfg) = root.obj("configuration").or_else(|| root.obj("default_bindings")) {
        for (_, v) in cfg.iter() {
            if let Some(o) = v.as_obj() {
                let ctype = o.str("controller_type").unwrap_or_default();
                let rel = o.str("path").unwrap_or_default();
                let Some(child) = safe_manifest_child(dir, rel) else { continue };
                let rank = match ctype {
                    "controller_xboxone" => 0,
                    "controller_xbox360" => 1,
                    "controller_xboxelite" => 2,
                    "controller_generic" => 3,
                    "controller_ps4" | "controller_ps5" => 4,
                    _ => 5,
                };
                candidates.push((rank, child));
            } else if let Some(rel) = v.as_str()
                && let Some(child) = safe_manifest_child(dir, rel)
            {
                candidates.push((5, child));
            }
        }
    }
    candidates.sort_by_key(|(r, _)| *r);
    for (_, p) in candidates {
        if let Some(vdf_text) = read_bounded_text(&p, MAX_MANIFEST_BYTES)
            && let Some(b) = Bindings::parse(&vdf_text)
        {
            return Some(b);
        }
    }
    None
}

/// Start the launch-scoped refresh worker. IPC and compilation stay off the
/// game's input thread. A loaded layout and an empty layout both carry a revision.
pub(crate) fn load() {
    if !crate::pads::steam_input_enabled() {
        let mut s = st();
        if !s.disabled_logged {
            s.disabled_logged = true;
            crate::log!("input: Steam Input disabled for this game");
        }
        return;
    }
    if crate::ipc::target().is_none() {
        return;
    }
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        {
            let mut s = st();
            s.load_state = LoadState::Loading(Instant::now());
        }
        let spawned = std::thread::Builder::new().name("controller-layout".into()).spawn(|| {
            struct AbortGuard(bool);
            impl Drop for AbortGuard {
                fn drop(&mut self) {
                    if !self.0 {
                        let mut s = st();
                        if matches!(s.load_state, LoadState::Loading(_)) {
                            s.load_state = LoadState::TransientError(Instant::now());
                        }
                        LOAD_CV.notify_all();
                    }
                }
            }
            let mut guard = AbortGuard(false);
            let mut known_revision = None;
            let mut ack = None;
            loop {
                match crate::ipc::request(Request::InputLayout { known_revision }) {
                    Some(Reply::InputLayout { revision, bindings, source }) => {
                        let has = replace(&bindings, &source);
                        let mut s = st();
                        s.load_state = if has { LoadState::Loaded } else { LoadState::Absent };
                        drop(s);
                        LOAD_CV.notify_all();
                        known_revision = Some(revision);
                        ack = Some(revision);
                    }
                    Some(Reply::Ok) => {}
                    _ if known_revision.is_none() => {
                        // Older Aurora builds only answer the legacy request.
                        match crate::ipc::request(Request::InputConfig) {
                            Some(Reply::InputConfig { bindings, source }) => {
                                let has = replace(&bindings, &source);
                                let mut s = st();
                                s.load_state = if has { LoadState::Loaded } else { LoadState::Absent };
                                drop(s);
                                LOAD_CV.notify_all();
                                guard.0 = true;
                                break;
                            }
                            _ => {
                                let mut s = st();
                                s.load_state = LoadState::TransientError(Instant::now());
                                drop(s);
                                LOAD_CV.notify_all();
                            }
                        }
                    }
                    _ => {
                        // Stop keyboard/mouse output if the session disappeared.
                        replace("", "");
                        let mut s = st();
                        s.load_state = LoadState::TransientError(Instant::now());
                        drop(s);
                        LOAD_CV.notify_all();
                        known_revision = None;
                        ack = None;
                    }
                }
                if let Some(revision) = ack
                    && matches!(crate::ipc::request(Request::InputLayoutApplied { revision }), Some(Reply::Ok))
                {
                    ack = None;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        if spawned.is_err() {
            let mut s = st();
            s.load_state = LoadState::TransientError(Instant::now());
            LOAD_CV.notify_all();
        }
    });
}

fn active_bindings(s: &Input) -> Option<&Bindings> {
    s.bindings
        .as_ref()
        .filter(|b| !b.presets.is_empty())
        .or_else(|| s.manifest_bindings.as_ref().filter(|b| !b.presets.is_empty()))
}

fn replace(text: &str, source: &str) -> bool {
    let doc = LayoutDocument::parse(text).ok();
    let bindings = doc.as_ref().and_then(Bindings::compile);
    let has = bindings.as_ref().is_some_and(|b| !b.presets.is_empty());
    crate::pads::set_legacy_map(doc.as_ref());
    let mut state = st();
    state.polled = None;
    state.presses.clear();
    // Interned handles and game-selected active set/layers survive reloads.
    state.bindings = bindings;
    if !source.is_empty() {
        crate::log!("input: loaded controller layout from {source}");
    }
    has
}

fn has_bindings(s: &Input) -> bool {
    active_bindings(s).is_some()
}

/// Read the pads (pads.rs asks empty XInput slots only once a second).
fn poll(s: &mut Input) {
    if !crate::pads::steam_input_enabled() {
        s.pads = [None; 4];
        s.presses.clear();
        return;
    }
    if s.polled.is_some_and(|t| t.elapsed() < Duration::from_millis(2)) {
        return;
    }
    let now = Instant::now();
    s.polled = Some(now);
    s.pads = crate::pads::steam_input_pads();
    if active_bindings(s).is_some_and(|b| b.timed_inputs > 0) {
        sample_inputs(s, now);
    }
}

// Sample every active input even if the game only queries an action after
// release. Reading an action never consumes an edge for another action.
fn sample_inputs(s: &mut Input, now: Instant) {
    let mut presses = std::mem::take(&mut s.presses);
    for (i, entry) in s.pads.into_iter().enumerate() {
        let Some(entry) = entry else { continue };
        let handle = pad_handle(i, entry);
        let Some((pad, calibrated, cal, set, layers)) = pad_context(s, handle) else { continue };
        let Some(b) = active_bindings(s) else { break };
        let edge = trigger_edge(calibrated, &cal);
        for (source, g) in b.active(&set, &layers) {
            for input in &g.inputs {
                let Some(id) = input.timing_id else { continue };
                let down = pressed(&pad, source, &g.mode, &input.name, edge);
                let state = presses.entry((handle, id)).or_default();
                *state = state.update(down, now);
            }
        }
    }
    presses.retain(|_, state| state.sampled == Some(now));
    s.presses = presses;
}

fn intern(list: &mut Vec<String>, name: &str) -> u64 {
    match list.iter().position(|n| n == name) {
        Some(i) => i as u64 + 1,
        None => {
            list.push(name.to_string());
            list.len() as u64
        }
    }
}

fn pad_handle(index: usize, pad: SteamInputPad) -> u64 {
    if pad.device_id == 0 { index as u64 + 1 } else { (1u64 << 32) | u64::from(pad.device_id) }
}

fn slot_for(pads: &[Option<SteamInputPad>; 4], handle: u64) -> Option<usize> {
    pads.iter().enumerate().find_map(|(i, p)| p.filter(|p| pad_handle(i, *p) == handle).map(|_| i))
}

fn current_slot(handle: u64) -> Option<usize> {
    let mut s = st();
    poll(&mut s);
    slot_for(&s.pads, handle)
}

const ALL: u64 = u64::MAX;

/// The pad, the active set's name, active layers, and calibration context for a controller.
fn pad_context(s: &mut Input, handle: u64) -> Option<(Pad, bool, PadCalibration, String, Vec<String>)> {
    let mut entry = s.pads.get(slot_for(&s.pads, handle)?).copied().flatten()?;
    let c = cal(s);
    if !entry.calibrated && c.nintendo_layout {
        entry.pad.buttons = pads_shm::swap_nintendo_buttons(entry.pad.buttons);
    }
    let (set, layers) = s.active.get(&handle).or_else(|| s.active.get(&ALL)).cloned().unwrap_or((1, Vec::new()));
    let name = |h: u64| s.sets.get(h.saturating_sub(1) as usize).cloned().unwrap_or_default();
    Some((entry.pad, entry.calibrated, c, name(set), layers.into_iter().map(name).collect()))
}

// ----------------------------------------------------------------- exports

extern "C" fn init(_t: This) -> bool {
    load();
    true
}

extern "C" fn run_frame(_t: This) {
    poll(&mut st());
}

extern "C" fn set_manifest_path(_t: This, path: *const c_char) -> bool {
    let p = unsafe { text(path) };
    if p.is_empty() {
        return false;
    }
    let parsed = load_bindings_from_manifest(&p);
    let mut s = st();
    if s.bindings.is_none() {
        s.presses.clear();
        s.polled = None;
    }
    if let Some(b) = parsed {
        crate::log!("input: loaded fallback bindings from manifest {p}: {} group(s), {} set(s)/layer(s)", b.groups.len(), b.presets.len());
        s.manifest_path = Some(p);
        s.manifest_bindings = Some(b);
        LOAD_CV.notify_all();
        true
    } else {
        s.manifest_path = Some(p);
        s.manifest_bindings = None;
        false
    }
}

extern "C" fn connected(_t: This, out: *mut u64) -> i32 {
    if !crate::pads::steam_input_enabled() {
        return 0;
    }
    load();
    let mut s = st();
    // Avoid returning 0 on the very first frame right after Init() while the
    // background IPC fetch is still in flight.
    if !has_bindings(&s) && matches!(s.load_state, LoadState::Loading(_)) && !s.waited_once {
        s.waited_once = true;
        let deadline = Instant::now() + Duration::from_millis(400);
        while !has_bindings(&s) && matches!(s.load_state, LoadState::Loading(_)) {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else { break };
            let (guard, timeout) = LOAD_CV.wait_timeout(s, rem).unwrap_or_else(|e| e.into_inner());
            s = guard;
            if timeout.timed_out() {
                break;
            }
        }
    }
    if !has_bindings(&s) {
        return 0;
    }
    poll(&mut s);
    let mut n = 0;
    for (i, p) in s.pads.iter().enumerate() {
        if let Some(p) = p {
            if !out.is_null() {
                unsafe { out.add(n).write_unaligned(pad_handle(i, *p)) };
            }
            n += 1;
        }
    }
    n as i32
}

extern "C" fn set_handle(_t: This, name: *const c_char) -> u64 {
    let n = unsafe { text(name) };
    intern(&mut st().sets, &n)
}

extern "C" fn activate_set(_t: This, handle: u64, set: u64) {
    let mut s = st();
    if handle == ALL {
        s.active.retain(|_, (cur, _)| {
            *cur = set;
            true
        });
    }
    s.active.entry(handle).or_default().0 = set;
}

extern "C" fn current_set(_t: This, handle: u64) -> u64 {
    st().active.get(&handle).map(|a| a.0).unwrap_or(0)
}

extern "C" fn activate_layer(_t: This, handle: u64, layer: u64) {
    let mut s = st();
    let layers = &mut s.active.entry(handle).or_insert((1, Vec::new())).1;
    if !layers.contains(&layer) {
        layers.push(layer);
    }
}

extern "C" fn deactivate_layer(_t: This, handle: u64, layer: u64) {
    if let Some(a) = st().active.get_mut(&handle) {
        a.1.retain(|l| *l != layer);
    }
}

extern "C" fn deactivate_layers(_t: This, handle: u64) {
    if let Some(a) = st().active.get_mut(&handle) {
        a.1.clear();
    }
}

extern "C" fn active_layers(_t: This, handle: u64, out: *mut u64) -> i32 {
    let s = st();
    let layers = s.active.get(&handle).map(|a| a.1.clone()).unwrap_or_default();
    for (i, l) in layers.iter().enumerate() {
        if !out.is_null() {
            unsafe { out.add(i).write_unaligned(*l) };
        }
    }
    layers.len() as i32
}

extern "C" fn digital_handle(_t: This, name: *const c_char) -> u64 {
    let n = unsafe { text(name) };
    intern(&mut st().actions, &n)
}

extern "C" fn analog_handle(_t: This, name: *const c_char) -> u64 {
    let n = unsafe { text(name) };
    intern(&mut st().actions, &n)
}

/// InputDigitalActionData_t: bState, bActive.
extern "C" fn digital_data(_t: This, ret: *mut u8, handle: u64, action: u64) -> *mut u8 {
    let mut s = st();
    let name = s.actions.get(action.saturating_sub(1) as usize).cloned().unwrap_or_default();
    let (mut state, mut active) = (false, false);
    poll(&mut s);
    if let Some((pad, calibrated, cal, set, layers)) = pad_context(&mut s, handle)
        && let Some(b) = active_bindings(&s)
    {
        let edge = trigger_edge(calibrated, &cal);
        for (source, g) in b.active(&set, &layers) {
            for input in g.inputs.iter().filter(|i| i.binds(&name)) {
                active = true;
                state |= match input.timing_id {
                    None => pressed(&pad, source, &g.mode, &input.name, edge),
                    Some(id) => s.presses.get(&(handle, id)).is_some_and(|press| {
                        input.bindings.iter().any(|binding| press.active(binding).contains(&name))
                    }),
                };
            }
        }
    }
    if !ret.is_null() {
        unsafe { ret.copy_from_nonoverlapping([state as u8, active as u8].as_ptr(), 2) };
    }
    ret
}

/// InputAnalogActionData_t: eMode, x, y, bActive.
extern "C" fn analog_data(_t: This, ret: *mut u8, handle: u64, action: u64) -> *mut u8 {
    let mut s = st();
    let name = s.actions.get(action.saturating_sub(1) as usize).cloned().unwrap_or_default();
    let mut b = Bytes::new(16);
    poll(&mut s);
    if let Some((pad, calibrated, cal, set, layers)) = pad_context(&mut s, handle) {
        if let Some(bind) = active_bindings(&s) {
            // The strongest source wins when several drive the action.
            let best = bind
                .active(&set, &layers)
                .into_iter()
                .filter(|(_, g)| g.analog.contains(&name))
                .map(|(src, g)| analog_value(&pad, src, &g.mode, &cal, calibrated))
                .max_by(|a, b| (a.1.abs() + a.2.abs()).total_cmp(&(b.1.abs() + b.2.abs())));
            if let Some((mode, x, y)) = best {
                b.i32(0, mode).u32(4, x.to_bits()).u32(8, y.to_bits()).u8(12, 1);
            }
        }
    }
    if !ret.is_null() {
        unsafe { ret.copy_from_nonoverlapping(b.0.as_ptr(), 16) };
    }
    ret
}

/// Origins bound to an action in a set (at most 8, like k_unMaxOrigins).
fn origins(set: u64, action: u64, analog: bool, out: *mut i32) -> i32 {
    let s = st();
    let (Some(b), Some(set), Some(name)) = (active_bindings(&s), s.sets.get(set.saturating_sub(1) as usize), s.actions.get(action.saturating_sub(1) as usize)) else { return 0 };
    let mut list = Vec::new();
    for (source, g) in b.active(set, &[]) {
        if analog && g.analog.contains(name) {
            list.push(origin(source, ""));
        }
        if !analog {
            list.extend(g.inputs.iter().filter(|i| i.binds(name)).map(|i| origin(source, &i.name)));
        }
    }
    list.retain(|o| *o != 0);
    list.dedup();
    list.truncate(8);
    for (i, o) in list.iter().enumerate() {
        if !out.is_null() {
            unsafe { out.add(i).write_unaligned(*o) };
        }
    }
    list.len() as i32
}

extern "C" fn digital_origins(_t: This, _handle: u64, set: u64, action: u64, out: *mut i32) -> i32 {
    origins(set, action, false, out)
}

extern "C" fn analog_origins(_t: This, _handle: u64, set: u64, action: u64, out: *mut i32) -> i32 {
    origins(set, action, true, out)
}

extern "C" fn action_name(_t: This, action: u64) -> *const c_char {
    let n = st().actions.get(action.saturating_sub(1) as usize).cloned().unwrap_or_default();
    lock().intern(&n)
}

extern "C" fn origin_name(_t: This, o: i32) -> *const c_char {
    lock().intern(origin_text(o))
}

extern "C" fn vibrate(_t: This, handle: u64, left: u16, right: u16) {
    let slots: Vec<usize> = if handle == ALL { (0..4).collect() } else { current_slot(handle).into_iter().collect() };
    for i in slots {
        crate::pads::rumble(i, left, right);
    }
}

/// InputMotionData_t (40 bytes): rotQuat (xyzw), posAccel (xyz in G), rotVel (xyz in deg/s).
extern "C" fn motion_data(_t: This, ret: *mut u8, handle: u64) -> *mut u8 {
    if !ret.is_null() {
        let mut b = Bytes::new(40);
        // Identity orientation quaternion (0, 0, 0, 1).
        b.u32(12, 1.0f32.to_bits());
        if let Some(slot) = current_slot(handle)
            && let Some((accel, gyro)) = crate::pads::motion(slot)
        {
            const G: f32 = 9.80665;
            b.u32(16, (accel[0] / G).to_bits());
            b.u32(20, (accel[1] / G).to_bits());
            b.u32(24, (accel[2] / G).to_bits());
            b.u32(28, gyro[0].to_degrees().to_bits());
            b.u32(32, gyro[1].to_degrees().to_bits());
            b.u32(36, gyro[2].to_degrees().to_bits());
        }
        unsafe { std::ptr::copy_nonoverlapping(b.0.as_ptr(), ret, 40) };
    }
    ret
}

fn family_input_type(family: u8) -> i32 {
    match family {
        pads_shm::SLOT_FAMILY_XBOX => 3,
        pads_shm::SLOT_FAMILY_PLAYSTATION => 5,
        pads_shm::SLOT_FAMILY_SWITCH_PRO => 10,
        pads_shm::SLOT_FAMILY_GENERIC => 4,
        _ => 0,
    }
}

extern "C" fn input_type(_t: This, handle: u64) -> i32 {
    if !crate::pads::steam_input_enabled() {
        return 0;
    }
    let mut s = st();
    poll(&mut s);
    slot_for(&s.pads, handle).and_then(|i| s.pads[i]).map_or(0, |p| family_input_type(p.family))
}

extern "C" fn for_index(_t: This, i: i32) -> u64 {
    let mut s = st();
    poll(&mut s);
    s.pads.get(i as usize).copied().flatten().map_or(0, |p| pad_handle(i as usize, p))
}

extern "C" fn index_of(_t: This, handle: u64) -> i32 {
    current_slot(handle).map_or(-1, |i| i as i32)
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn handle_follows_device_when_seats_move() {
        let p = SteamInputPad { device_id: 1, ..Default::default() };
        let fallback = SteamInputPad::default();
        let handle = pad_handle(2, p);
        assert_eq!(pad_handle(0, fallback), 1);
        assert_eq!(slot_for(&[Some(fallback), None, Some(p), None], handle), Some(2));
        assert_eq!(slot_for(&[Some(p), None, None, None], handle), Some(0));
        assert_eq!(slot_for(&[Some(fallback), None, None, None], handle), None);
    }

    #[test]
    fn steamworks_family_values() {
        use pads_shm::*;
        assert_eq!([SLOT_FAMILY_UNKNOWN, SLOT_FAMILY_XBOX, SLOT_FAMILY_PLAYSTATION, SLOT_FAMILY_SWITCH_PRO, SLOT_FAMILY_GENERIC].map(family_input_type), [0, 3, 5, 10, 4]);
    }
}

/// EXboxOrigin → EInputActionOrigin (A, B, X, Y, LB, RB, Menu, View, LT pull/click, RT…).
extern "C" fn from_xbox_origin(_t: This, _handle: u64, x: i32) -> i32 {
    const MAP: [i32; 33] = [114, 115, 116, 117, 118, 119, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 145, 0, 0, 0, 0, 0];
    MAP.get(x.max(0) as usize).copied().unwrap_or(0)
}

extern "C" fn translate_origin(_t: This, _kind: i32, o: i32) -> i32 {
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r##""controller_mappings"
{
	"version"		"3"
	"controller_type"		"controller_xboxone"
	"actions" { "InGame" { "title" "#Set" } "Menu" { "title" "#Menu" } }
	"action_layers" { "Aim" { "title" "#Aim" } }
	"group" { "id" "0" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "game_action InGame jump, Jump, " } } } } } }
	"group" { "id" "1" "mode" "joystick_move" "gameactions" { "InGame" "Move" } }
	"group" { "id" "2" "mode" "trigger" "inputs" { "click" { "activators" { "Full_Press" { "bindings" { "binding" "game_action InGame fire, , " } } } } } "gameactions" { "InGame" "Throttle" } }
	"group" { "id" "3" "mode" "four_buttons" "inputs" { "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "game_action Menu select, , " } } } } } }
	"preset" { "id" "0" "name" "InGame" "group_source_bindings" { "0" "button_diamond active" "1" "left_joystick active" "2" "right_trigger active" } }
	"preset" { "id" "1" "name" "Menu" "group_source_bindings" { "3" "button_diamond active" } }
	"preset" { "id" "2" "name" "Aim" "group_source_bindings" { "3" "button_diamond active" } }
}"##;

    // Steam Input configuration 3862796659, group 15 and the shifted north binding.
    const DPAD: &str = r#""controller_mappings" {
        "group" { "id" "15" "mode" "dpad" "inputs" {
            "dpad_north" { "activators" {
                "Start_Press" { "bindings" { "binding" "xinput_button SHOULDER_LEFT, , " } "settings" { "delay_end" "181" } }
                "release" { "bindings" { "binding" "xinput_button Y, , " } }
                "Full_Press" { "bindings" { "binding" "xinput_button A, , " } "settings" { "delay_start" "234" } }
            } }
            "dpad_south" { "activators" {
                "Start_Press" { "bindings" { "binding" "xinput_button SHOULDER_LEFT, , " } "settings" { "delay_end" "231" } }
                "release" { "bindings" { "binding" "xinput_button A, , " } }
                "Full_Press" { "bindings" { "binding" "xinput_button A, , " } "settings" { "delay_start" "237" } }
            } }
            "dpad_east" { "activators" {
                "Start_Press" { "bindings" { "binding" "xinput_button SHOULDER_LEFT, , " } "settings" { "delay_end" "182" } }
                "release" { "bindings" { "binding" "xinput_button B, , " } }
                "Full_Press" { "bindings" { "binding" "xinput_button A, , " } "settings" { "delay_start" "234" } }
            } }
            "dpad_west" { "activators" {
                "Start_Press" { "bindings" { "binding" "xinput_button SHOULDER_LEFT, , " } "settings" { "delay_end" "185" } }
                "release" { "bindings" { "binding" "xinput_button X, , " } }
                "Full_Press" { "bindings" { "binding" "xinput_button A, , " } "settings" { "delay_start" "234" } }
            } }
        } }
        "group" { "id" "17" "mode" "dpad" "inputs" { "dpad_north" { "activators" {
            "Full_Press" { "bindings" { "binding" "xinput_button Y, , " } }
        } } } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" {
            "15" "dpad active" "16" "dpad inactive" "17" "dpad active modeshift"
        } }
    }"#;

    #[test]
    fn mixed_case_active_and_modeshift_select_only_the_base_group() {
        let config = DPAD.replace("dpad active", "dpad Active").replace("modeshift", "ModeShift");
        let bindings = Bindings::parse(&config).unwrap();
        assert_eq!(bindings.presets["Default"], [("dpad".to_string(), "15".to_string())]);
        assert_eq!(LayoutDocument::parse(&config).unwrap().legacy_map(),
                   LayoutDocument::parse(DPAD).unwrap().legacy_map());
    }

    #[test]
    fn delayed_start_press_cancels_short_taps() {
        let binding = ActivatorBinding {
            kind: ActivatorKind::StartPress,
            delay_start: Duration::from_millis(40),
            delay_end: Duration::ZERO,
            actions: vec![A],
        };
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let down = PressState::default().update(true, start);
        let tap = down.update(false, at(39));
        assert!(tap.active(&binding).is_empty());
        assert!(tap.update(false, at(40)).active(&binding).is_empty());
        assert_eq!(down.update(true, at(40)).active(&binding), &[A]);
        assert_eq!(down.update(false, at(41)).active(&binding), &[A]);
    }

    #[test]
    fn long_press_without_settings_requires_320_ms() {
        let doc = vdf::parse(r#""activators" {
            "Long_Press" { "bindings" { "binding" "game_action Set hold" } }
        }"#).unwrap();
        let bindings = activators(&doc, Some);
        let start = Instant::now();
        let down = PressState::default().update(true, start);
        assert!(down.update(true, start + Duration::from_millis(319)).active(&bindings[0]).is_empty());
        assert_eq!(down.update(true, start + Duration::from_millis(320)).active(&bindings[0]).len(), 1);
    }

    #[test]
    fn issue_247_dpad_taps_and_holds() {
        use crate::legacy::Sample;
        let mut layout = crate::pads::LegacyState::compile(&LayoutDocument::parse(DPAD).unwrap());
        let start = Instant::now();
        let mut read = |slot, buttons, ms| {
            let sample = Sample { pad: Pad { buttons, ..Default::default() }, ..Default::default() };
            layout.remap(slot, sample, start + Duration::from_millis(ms)).buttons
        };
        for (i, (direction, release, end, delay)) in [
            (UP, Y, 181, 234), (DOWN, A, 231, 237), (RIGHT, B, 182, 234), (LEFT, X, 185, 234),
        ].into_iter().enumerate() {
            let t = i as u64 * 1000;
            assert_eq!(read(0, direction, t), LB);
            assert_eq!(read(1, 0, t + 10), 0);
            assert_eq!(read(0, 0, t + 50), LB | release);
            assert_eq!(read(0, 0, t + 70), LB);
            assert_eq!(read(0, 0, t + 250), 0);

            let t = t + 300;
            assert_eq!(read(0, direction, t), LB);
            assert_eq!(read(0, direction, t + end - 1), LB);
            assert_eq!(read(0, direction, t + end), 0);
            assert_eq!(read(0, direction, t + delay - 1), 0);
            assert_eq!(read(0, direction, t + delay), A);
            assert_eq!(read(0, direction, t + 400), A);
            assert_eq!(read(0, 0, t + 500), release);
            assert_eq!(read(0, 0, t + 550), 0);
        }
    }

    #[test]
    fn native_poll_tracks_each_controller_without_action_reads() {
        let config = DPAD.replace("xinput_button ", "game_action Default ");
        let mut s = Input {
            bindings: Bindings::parse(&config),
            cal: Some(PadCalibration::default()),
            ..Default::default()
        };
        let mut pad = SteamInputPad::default();
        pad.pad.buttons = UP;
        s.pads[0] = Some(pad);
        s.pads[1] = Some(SteamInputPad::default());
        let start = Instant::now();
        sample_inputs(&mut s, start);
        s.pads[0] = Some(SteamInputPad::default());
        s.pads[1] = Some(pad);
        sample_inputs(&mut s, start + Duration::from_millis(200));
        let input = &s.bindings.as_ref().unwrap().groups["15"].inputs[0];
        let actions = |handle| {
            let press = s.presses[&(handle, input.timing_id.unwrap())];
            input.bindings.iter().flat_map(|b| press.active(b)).cloned().collect::<Vec<_>>()
        };
        assert_eq!(actions(1), ["Y"]);
        assert_eq!(actions(2), ["SHOULDER_LEFT"]);
        assert_eq!(actions(1), ["Y"]);
        s.pads[0] = None;
        sample_inputs(&mut s, start + Duration::from_millis(210));
        assert!(s.presses.keys().all(|(handle, _)| *handle == 2));
    }

    #[test]
    fn native_activators_share_edges_and_keep_independent_delays() {
        let doc = vdf::parse(r#""activators" {
            "Start_Press" { "bindings" { "binding" "game_action Set start" "binding" "game_action Set second" } }
            "Release_Press" { "bindings" { "binding" "game_action Set up" } "settings" { "delay_start" "40" } }
            "Long_Press" { "bindings" { "binding" "game_action Set hold" } "settings" { "long_press_time" "100" "delay_start" "20" } }
            "Full_Press" { "bindings" { "binding" "game_action Set regular" } }
            "Full_Press" { "bindings" { "binding" "game_action Set tail" } "settings" { "delay_start" "30" "delay_end" "20" } }
        }"#).unwrap();
        let bindings = activators(&doc, |output| match output {
            Output::Native(_, action) => Some(action),
            _ => None,
        });
        let start = Instant::now();
        let mut press = PressState::default();
        let mut read = |down, ms| {
            press = press.update(down, start + Duration::from_millis(ms));
            bindings.iter().flat_map(|b| press.active(b)).cloned().collect::<Vec<_>>()
        };
        assert!(read(false, 0).is_empty());
        assert_eq!(read(true, 1), ["start", "second", "regular"]);
        assert_eq!(read(true, 21), ["regular"]);
        assert_eq!(read(true, 100), ["regular", "tail"]);
        assert_eq!(read(true, 101), ["hold", "regular", "tail"]);
        assert_eq!(read(false, 110), ["tail"]);
        assert!(read(false, 130).is_empty());
        assert_eq!(read(false, 180), ["up"]);
        assert!(read(false, 181).is_empty());
    }

    #[test]
    fn maps_pad_to_actions() {
        let b = Bindings::parse(CONFIG).unwrap();
        assert_eq!(b.layers, vec!["Aim"]);
        let pad = Pad { buttons: A, rt: 255, lx: 32767, ..Default::default() };
        let cal = PadCalibration::default();
        let act = b.active("InGame", &[]);
        let jump = act.iter().any(|(s, g)| g.inputs.iter().any(|i| i.binds("jump") && pressed(&pad, s, &g.mode, &i.name, 30)));
        let fire = act.iter().any(|(s, g)| g.inputs.iter().any(|i| i.binds("fire") && pressed(&pad, s, &g.mode, &i.name, 30)));
        assert!(jump && fire);
        let (mode, x, _) = act.iter().find(|(_, g)| g.analog.contains(&"Move".to_string())).map(|(s, g)| analog_value(&pad, s, &g.mode, &cal, false)).unwrap();
        assert_eq!(mode, 6);
        assert!(x > 0.99);
        // Deadzone filters small stick movement on uncalibrated pads, skips double-deadzone on calibrated pads.
        let small = Pad { lx: 4000, ..Default::default() };
        assert_eq!(analog_value(&small, "left_joystick", "joystick_move", &cal, false).1, 0.0);
        assert!(analog_value(&small, "left_joystick", "joystick_move", &cal, true).1 > 0.1);
        // The layer replaces button_diamond: A now selects.
        let layered = b.active("InGame", &["Aim".to_string()]);
        assert!(layered.iter().any(|(s, g)| *s == "button_diamond" && g.inputs.iter().any(|i| i.binds("select"))));
        assert_eq!(origin("right_trigger", "click"), 129);
    }

    #[test]
    fn manifest_path_loads_adjacent_xbox_bindings() {
        let dir = std::env::temp_dir().join(format!("aurora-input-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xbox_vdf = dir.join("xbox.vdf");
        std::fs::write(&xbox_vdf, CONFIG).unwrap();
        let manifest = dir.join("game_actions.vdf");
        std::fs::write(
            &manifest,
            r#""In Game Actions"
{
    "configuration"
    {
        "0" { "controller_type" "controller_xboxone" "path" "xbox.vdf" }
    }
}"#,
        )
        .unwrap();
        let loaded = load_bindings_from_manifest(manifest.to_str().unwrap()).expect("should load xbox.vdf from manifest");
        assert!(!loaded.presets.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
