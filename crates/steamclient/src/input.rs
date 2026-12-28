//! ISteamInput (and the older ISteamController): game actions from Xbox-style
//! pads. The pads are read through XInput (plus, on Windows, the pads
//! XInput can't see, which the app reads with SDL3: see pads.rs); which
//! button does which action comes from the game's Steam Input bindings (a controller_mappings VDF:
//! the player's configuration, the one the game ships, or the game's
//! official one), which Aurora finds like Steam's client does. layout.rs
//! runs it: activators, layers, mode shifts and every mode work the same for
//! a game's own actions and for a layout of keys.
//!
//! Without game actions in the layout no controller is reported, so the game
//! uses its own controller support, as it would without Steam Input. Haptics
//! other than rumble and the binding panel (Steam's overlay configurator)
//! aren't available.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::ifaces::{This, text};
use crate::pads::SteamInputPad;
use crate::pads_shm;
use crate::protocol::{Reply, Request};
use vdf::controller::LayoutDocument;
use vdf::controller::engine::{Engine, Motion};
use vdf::controller::layout::Layout;
use crate::state::{Bytes, lock};
use crate::vt::Fp;
use std::collections::HashMap;
use std::ffi::c_char;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub fn imp(name: &str) -> Option<Fp> {
    macro_rules! f {
        ($f:expr) => {
            Some($f as Fp)
        };
    }
    match name {
        "Init" => f!(init),
        "Shutdown" => f!(shutdown),
        "BNewDataAvailable" | "BWaitForData" => f!(yes),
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

/// The game is done with its own controller calls: nothing that the layout holds may stay down. The layout itself goes
/// on, because a game that found no controller here plays with the keys and the pad that the layout makes.
extern "C" fn shutdown() -> bool {
    crate::layout::release();
    true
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
        ("joystick", "click") => 131,
        ("joystick", "dpad_north") => 132,
        ("joystick", "dpad_south") => 133,
        ("joystick", "dpad_west") => 134,
        ("joystick", "dpad_east") => 135,
        ("joystick", _) => 130,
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
    layout: Option<Arc<Layout>>,
    manifest_layout: Option<Arc<Layout>>,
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
    polled: Option<Instant>,
    /// Directions of this frame: the motion of a pointer is given once, a game may ask twice.
    motions: HashMap<(u64, String), Option<Motion>>,
}

static I: LazyLock<Mutex<Input>> = LazyLock::new(|| Mutex::new(Input::default()));
static LOAD_CV: LazyLock<Condvar> = LazyLock::new(Condvar::new);

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;

fn st() -> MutexGuard<'static, Input> {
    I.lock().unwrap_or_else(|e| e.into_inner())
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

/// A layout that knows actions of the game.
fn native_layout(text: &str) -> Option<Layout> {
    LayoutDocument::parse(text).ok().map(|doc| Layout::read(&doc)).filter(|l| l.native)
}

/// Try to load an Xbox-compatible `controller_mappings` VDF referenced by a
/// game's `SetInputActionManifestFilePath` (either directly or from its
/// `configuration` / `default_bindings` entries in the same directory).
fn load_bindings_from_manifest(manifest_path: &str) -> Option<Layout> {
    let path = std::path::Path::new(manifest_path);
    let text = read_bounded_text(path, MAX_MANIFEST_BYTES)?;
    if let Some(b) = native_layout(&text) {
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
            && let Some(b) = native_layout(&vdf_text)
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

fn replace(text: &str, source: &str) -> bool {
    let layout = LayoutDocument::parse(text).ok().map(|doc| Arc::new(Layout::read(&doc)));
    if let Some(layout) = layout.as_ref().filter(|_| !source.is_empty()) {
        crate::log!("input: loaded controller layout from {source}: {} group(s), {} set(s) and layer(s)", layout.groups.len(), layout.sets.len());
        for name in &layout.unknown {
            crate::log!("input: the layout has something Aurora does not carry out: {name}");
        }
    }
    let mut state = st();
    state.polled = None;
    // Interned handles and game-selected active set/layers survive reloads.
    state.layout = layout.filter(|l| !l.sets.is_empty());
    use_layout(&state);
    has_bindings(&state)
}

/// Run what the player or the game's page chose; without one, what the game's manifest names.
fn use_layout(s: &Input) {
    crate::layout::set(s.layout.clone().or_else(|| s.manifest_layout.clone()));
}

/// The layout in use, when it has actions for the game to ask about.
fn native(s: &Input) -> Option<&Arc<Layout>> {
    s.layout.as_ref().or(s.manifest_layout.as_ref()).filter(|l| l.native)
}

fn has_bindings(s: &Input) -> bool {
    native(s).is_some()
}

/// Read the pads (pads.rs asks empty XInput slots only once a second).
fn poll(s: &mut Input) {
    if !crate::pads::steam_input_enabled() {
        s.pads = [None; 4];
        return;
    }
    if s.polled.is_some_and(|t| t.elapsed() < Duration::from_millis(2)) {
        return;
    }
    s.polled = Some(Instant::now());
    s.motions.clear();
    s.pads = crate::pads::steam_input_pads();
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

/// Ask the engine of a controller, in the set and the layers that the game activated.
fn ask<R>(s: &mut Input, handle: u64, question: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    poll(s);
    native(s)?;
    let slot = slot_for(&s.pads, handle)?;
    let entry = s.pads[slot]?;
    let (set, layers) = s.active.get(&handle).or_else(|| s.active.get(&ALL)).cloned().unwrap_or_default();
    let name = |h: u64| s.sets.get(h.checked_sub(1)? as usize).cloned();
    let wanted = (name(set).unwrap_or_default(), layers.into_iter().filter_map(name).collect());
    crate::layout::actions(slot, &entry, &wanted, question)
}

// ----------------------------------------------------------------- exports

extern "C" fn init(_t: This) -> bool {
    crate::layout::come_back();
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
    if let Some(b) = &parsed {
        crate::log!("input: loaded fallback bindings from manifest {p}: {} group(s), {} set(s)/layer(s)", b.groups.len(), b.sets.len());
    }
    let mut s = st();
    s.manifest_path = Some(p);
    s.manifest_layout = parsed.map(Arc::new);
    s.polled = None;
    if s.layout.is_none() {
        use_layout(&s);
    }
    LOAD_CV.notify_all();
    s.manifest_layout.is_some()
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
    let (state, active) = ask(&mut s, handle, |engine| engine.digital(&name)).unwrap_or_default();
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
    let key = (handle, name);
    if !s.motions.contains_key(&key) {
        let motion = ask(&mut s, handle, |engine| engine.analog(&key.1)).flatten();
        s.motions.insert(key.clone(), motion);
    }
    if let Some(Motion { mode, x, y }) = s.motions[&key] {
        b.i32(0, mode).u32(4, x.to_bits()).u32(8, y.to_bits()).u8(12, 1);
    }
    if !ret.is_null() {
        unsafe { ret.copy_from_nonoverlapping(b.0.as_ptr(), 16) };
    }
    ret
}

/// Origins bound to an action in a set (at most 8, like k_unMaxOrigins).
fn origins(set: u64, action: u64, analog: bool, out: *mut i32) -> i32 {
    let s = st();
    let name = |list: &Vec<String>, handle: u64| list.get(handle.checked_sub(1)? as usize).cloned();
    let (Some(layout), Some(set), Some(action)) = (native(&s), name(&s.sets, set), name(&s.actions, action)) else { return 0 };
    let Some(set) = layout.set_named(&set) else { return 0 };
    let mut list: Vec<i32> = Engine::origins(layout, set, &action, analog).iter().map(|(source, input)| origin(source.name(), input)).collect();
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

    #[test]
    fn an_action_knows_its_buttons() {
        let layout = native_layout(CONFIG).unwrap();
        let of = |set: &str, action: &str, analog| Engine::origins(&layout, layout.set_named(set).unwrap(), action, analog).iter().map(|(s, i)| origin(s.name(), i)).collect::<Vec<_>>();
        assert_eq!(of("InGame", "jump", false), [114]);
        assert_eq!(of("InGame", "fire", false), [129]);
        assert_eq!(of("InGame", "Move", true), [130]);
        assert_eq!(of("Aim", "select", false), [114], "a layer has buttons of its own");
        assert!(of("Menu", "jump", false).is_empty());
        assert!(native_layout(r#""controller_mappings" { "version" "3" }"#).is_none(), "a game without actions keeps its own controller support");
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
        assert_eq!(loaded.sets.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
