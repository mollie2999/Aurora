//! The key for the microphone: which keys there are, whether the chosen one is
//! held in whatever program is in front, and what it does.
//!
//! It looks only while a call or the microphone test runs, and the key still
//! reaches the program that is in front.

use crate::audio::{Backend, Stream};
use model::voice::TalkMode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod x11;

/// How long the microphone stays as it is after the key was let go.
const RELEASE: Duration = Duration::from_millis(100);
/// A second press within this time doesn't mute or unmute again.
const BOUNCE: Duration = Duration::from_millis(150);

/// One key: the name of its place on an American keyboard, as egui has it, the
/// numbers Linux has for it (two when the number pad has one of the same name),
/// and the name that keyboard maps have for it.
type Key = (&'static str, &'static [u8], &'static str);

#[rustfmt::skip]
const KEYS: &[Key] = &[
    ("A", &[30], "a"), ("B", &[48], "b"), ("C", &[46], "c"), ("D", &[32], "d"), ("E", &[18], "e"), ("F", &[33], "f"), ("G", &[34], "g"),
    ("H", &[35], "h"), ("I", &[23], "i"), ("J", &[36], "j"), ("K", &[37], "k"), ("L", &[38], "l"), ("M", &[50], "m"), ("N", &[49], "n"),
    ("O", &[24], "o"), ("P", &[25], "p"), ("Q", &[16], "q"), ("R", &[19], "r"), ("S", &[31], "s"), ("T", &[20], "t"), ("U", &[22], "u"),
    ("V", &[47], "v"), ("W", &[17], "w"), ("X", &[45], "x"), ("Y", &[21], "y"), ("Z", &[44], "z"),
    ("0", &[11, 82], "0"), ("1", &[2, 79], "1"), ("2", &[3, 80], "2"), ("3", &[4, 81], "3"), ("4", &[5, 75], "4"),
    ("5", &[6, 76], "5"), ("6", &[7, 77], "6"), ("7", &[8, 71], "7"), ("8", &[9, 72], "8"), ("9", &[10, 73], "9"),
    ("F1", &[59], "F1"), ("F2", &[60], "F2"), ("F3", &[61], "F3"), ("F4", &[62], "F4"), ("F5", &[63], "F5"), ("F6", &[64], "F6"),
    ("F7", &[65], "F7"), ("F8", &[66], "F8"), ("F9", &[67], "F9"), ("F10", &[68], "F10"), ("F11", &[87], "F11"), ("F12", &[88], "F12"),
    ("F13", &[183], "F13"), ("F14", &[184], "F14"), ("F15", &[185], "F15"), ("F16", &[186], "F16"), ("F17", &[187], "F17"), ("F18", &[188], "F18"),
    ("F19", &[189], "F19"), ("F20", &[190], "F20"), ("F21", &[191], "F21"), ("F22", &[192], "F22"), ("F23", &[193], "F23"), ("F24", &[194], "F24"),
    ("Space", &[57], "space"), ("Tab", &[15], "Tab"), ("Backspace", &[14], "BackSpace"), ("Enter", &[28, 96], "Return"),
    ("Insert", &[110], "Insert"), ("Delete", &[111], "Delete"), ("Home", &[102], "Home"), ("End", &[107], "End"), ("PageUp", &[104], "Prior"), ("PageDown", &[109], "Next"),
    ("Up", &[103], "Up"), ("Down", &[108], "Down"), ("Left", &[105], "Left"), ("Right", &[106], "Right"),
    ("Backtick", &[41], "grave"), ("Minus", &[12, 74], "minus"), ("Equals", &[13], "equal"), ("Plus", &[78], "KP_Add"), ("OpenBracket", &[26], "bracketleft"), ("CloseBracket", &[27], "bracketright"),
    ("Backslash", &[43], "backslash"), ("IntlBackslash", &[86], "less"), ("Semicolon", &[39], "semicolon"), ("Quote", &[40], "apostrophe"), ("Comma", &[51], "comma"), ("Period", &[52], "period"), ("Slash", &[53, 98], "slash"),
    ("ShiftLeft", &[42], "Shift_L"), ("ShiftRight", &[54], "Shift_R"), ("ControlLeft", &[29], "Control_L"), ("ControlRight", &[97], "Control_R"),
    ("AltLeft", &[56], "Alt_L"), ("AltRight", &[100], "Alt_R"), ("SuperLeft", &[125], "Super_L"), ("SuperRight", &[126], "Super_R"), ("Menu", &[127], "Menu"),
    ("CapsLock", &[58], "Caps_Lock"), ("NumLock", &[69], "Num_Lock"), ("ScrollLock", &[70], "Scroll_Lock"), ("PrintScreen", &[99], "Print"), ("Pause", &[119], "Pause"),
];

/// The mouse buttons, with the numbers X11 has for them.
const BUTTONS: &[(&str, u8)] = &[("MouseMiddle", 2), ("MouseRight", 3), ("Mouse4", 8), ("Mouse5", 9)];

fn find(name: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.0 == name)
}

/// Every key and mouse button that can be chosen.
pub fn names() -> impl Iterator<Item = &'static str> {
    KEYS.iter().map(|k| k.0).chain(BUTTONS.iter().map(|b| b.0))
}

pub fn known(name: &str) -> bool {
    names().any(|n| n == name)
}

/// The line that the person has to add to the configuration of the desktop, so
/// that the key also counts in windows of Wayland: only Hyprland wants one. A
/// mouse button has none.
pub fn desktop_line(name: &str) -> Option<String> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let config = std::env::var_os("XDG_CONFIG_HOME").map(Into::into).or_else(|| Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".config")))?;
    let has = |file: &str| config.join("hypr").join(file).is_file();
    hyprland_line(name, has("hyprland.lua") || !has("hyprland.conf"))
}

/// `lua` for the form that the configuration of Hyprland has now, otherwise the
/// older one.
fn hyprland_line(name: &str, lua: bool) -> Option<String> {
    let (_, codes, symbol) = find(name)?;
    // What a letter or a sign is called depends on the layout, its place doesn't.
    let key = if symbol.len() == 1 || matches!(codes[0], 12 | 13 | 26 | 27 | 39..=41 | 43 | 51..=53 | 86) { format!("code:{}", codes[0] + 8) } else { symbol.to_string() };
    let target = format!("{}:{SHORTCUT}", app_id());
    Some(if lua { format!(r#"hl.bind("{key}", hl.dsp.global("{target}"), {{ non_consuming = true, ignore_mods = true }})"#) } else { format!("bindin = , {key}, global, {target}") })
}

/// The name of the shortcut at the desktop.
const SHORTCUT: &str = "voice-key";

/// The name of Aurora's desktop entry, which differs between its packages. The
/// desktop knows a program that has a window by it.
fn app_id() -> &'static str {
    const IDS: [&str; 2] = ["io.github.mollie2999.Aurora", "aurora"];
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("XDG_DATA_HOME").map(Into::into).or_else(|| Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".local/share"))).into_iter().collect();
    let shared = std::env::var_os("XDG_DATA_DIRS").filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(std::env::split_paths(&shared));
    IDS.into_iter().find(|id| dirs.iter().any(|d| d.join("applications").join(format!("{id}.desktop")).is_file())).unwrap_or(IDS[0])
}

// ---------- whether it is held ----------

/// Who saw the key go down.
#[derive(Debug, Clone, Copy)]
pub enum Seen {
    /// A window of Aurora itself.
    Window = 1,
    /// X11, or XWayland while one of its windows is in front.
    X11 = 2,
    /// The desktop, for windows of Wayland.
    Desktop = 4,
}

struct Held {
    name: String,
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    /// One bit for each [`Seen`].
    by: u8,
    /// Who wants to know of it, with the number of their [`Follow`].
    tell: Vec<(u64, Box<dyn FnMut(bool) + Send>)>,
}

/// Tells whether the key is held. A clone is the same key.
#[derive(Clone)]
pub struct KeyState(Arc<Held>);

impl KeyState {
    pub fn set(&self, seen: Seen, down: bool) {
        let mut now = self.0.now.lock().unwrap();
        let was = now.by;
        now.by = if down { was | seen as u8 } else { was & !(seen as u8) };
        // Two of them can see the same press: it counts until none holds it.
        if (was == 0) != (now.by == 0) {
            let down = now.by != 0;
            now.tell.iter_mut().for_each(|(_, tell)| tell(down));
        }
    }
}

/// A key that somebody follows, with what sees it in other programs.
struct Followed {
    state: KeyState,
    _elsewhere: Mutex<Option<Box<dyn Stream>>>,
}

/// The keys that are followed now.
static FOLLOWED: Mutex<Vec<Weak<Followed>>> = Mutex::new(Vec::new());

fn followed() -> Vec<Arc<Followed>> {
    FOLLOWED.lock().unwrap().iter().filter_map(Weak::upgrade).collect()
}

/// A key or mouse button in a window of Aurora. On Wayland nobody else sees it.
pub fn window_key(name: &str, down: bool) {
    followed().iter().filter(|f| f.state.0.name == name).for_each(|f| f.state.set(Seen::Window, down));
}

/// The window lost the keyboard, and won't hear that a key was let go.
pub fn window_left() {
    followed().iter().for_each(|f| f.state.set(Seen::Window, false));
}

/// Whether the key for the microphone is held now.
pub fn held() -> bool {
    followed().iter().any(|f| f.state.0.now.lock().unwrap().by != 0)
}

/// Follows one key until it is dropped. All who follow the same key at the same
/// time share it, so that the last ones to come know when it is held already.
pub(crate) struct Follow {
    followed: Arc<Followed>,
    id: u64,
    /// Whether it was held at the beginning.
    pub held: bool,
}

impl Follow {
    /// `tell` hears each time it goes down or up from now on.
    pub fn new(name: &str, backend: &dyn Backend, tell: impl FnMut(bool) + Send + 'static) -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let mut all = FOLLOWED.lock().unwrap();
        all.retain(|f| f.strong_count() > 0);
        let known = all.iter().filter_map(Weak::upgrade).find(|f| f.state.0.name == name);
        let followed = known.unwrap_or_else(|| {
            let state = KeyState(Arc::new(Held { name: name.into(), now: Mutex::default() }));
            let new = Arc::new(Followed { _elsewhere: Mutex::new(backend.follow_key(name, state.clone())), state });
            all.push(Arc::downgrade(&new));
            new
        });
        let id = COUNT.fetch_add(1, Ordering::Relaxed);
        let mut now = followed.state.0.now.lock().unwrap();
        now.tell.push((id, Box::new(tell)));
        let held = now.by != 0;
        drop(now);
        Self { followed, id, held }
    }

    pub fn name(&self) -> &str {
        &self.followed.state.0.name
    }
}

impl Drop for Follow {
    fn drop(&mut self) {
        self.followed.state.0.now.lock().unwrap().tell.retain(|t| t.0 != self.id);
    }
}

/// The key during a whole call. The engine does what the key is for, but there
/// is none while the call connects, and each attempt has a new one. This tells
/// of the presses that mute or unmute all along, and lets a new engine know that
/// the key is held.
pub struct CallKey(Follow);

impl CallKey {
    pub fn new(name: &str, backend: &dyn Backend, pressed: impl Fn() + Send + 'static) -> Self {
        let mut talk = Talk::new(TalkMode::Open, false);
        Self(Follow::new(name, backend, move |down| {
            if talk.key(down, Instant::now()) == Does::ToggleMute {
                pressed();
            }
        }))
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }
}

/// Follows a key in the windows of other programs.
#[cfg(target_os = "linux")]
pub(crate) fn follow_elsewhere(name: &str, state: KeyState) -> Option<Box<dyn Stream>> {
    struct Both(#[allow(dead_code)] Option<x11::Watch>, #[allow(dead_code)] Option<portal::Watch>);
    impl Stream for Both {}
    let codes = find(name).map(|k| k.1).unwrap_or_default();
    let button = BUTTONS.iter().find(|b| b.0 == name).map(|b| b.1);
    // Without Wayland X11 sees every window.
    let desktop = find(name).filter(|_| std::env::var_os("WAYLAND_DISPLAY").is_some());
    Some(Box::new(Both(x11::Watch::start(codes, button, state.clone()), desktop.and_then(|k| portal::Watch::start(k.2, state)))))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn follow_elsewhere(_name: &str, _state: KeyState) -> Option<Box<dyn Stream>> {
    None
}

// ---------- what it does ----------

/// What a press or release does besides opening and closing the microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Does {
    Nothing,
    /// The microphone opened or closed, which has a sound.
    Opened,
    Closed,
    /// Mutes, or unmutes when it is muted.
    ToggleMute,
}

/// The key and the microphone.
pub(crate) struct Talk {
    mode: TalkMode,
    down: bool,
    released: Option<Instant>,
    toggled: Option<Instant>,
}

impl Talk {
    /// `down` is whether the key is held already.
    pub fn new(mode: TalkMode, down: bool) -> Self {
        Self { mode, down, released: None, toggled: None }
    }

    pub fn set_mode(&mut self, mode: TalkMode) {
        self.mode = mode;
    }

    pub fn key(&mut self, down: bool, now: Instant) -> Does {
        self.down = down;
        if !down {
            self.released = Some(now);
        }
        match (self.mode, down) {
            (TalkMode::Open, true) if self.toggled.is_none_or(|t| now - t >= BOUNCE) => {
                self.toggled = Some(now);
                Does::ToggleMute
            }
            (TalkMode::Open, _) => Does::Nothing,
            (TalkMode::PushToTalk, true) | (TalkMode::PushToMute, false) => Does::Opened,
            (TalkMode::PushToTalk, false) | (TalkMode::PushToMute, true) => Does::Closed,
        }
    }

    /// Whether the microphone is open. After the key was let go it stays as it
    /// was for a moment, so that the end of a word isn't cut.
    pub fn open(&self, now: Instant) -> bool {
        let held = self.down || self.released.is_some_and(|t| now - t < RELEASE);
        match self.mode {
            TalkMode::Open => true,
            TalkMode::PushToTalk => held,
            TalkMode::PushToMute => !held,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_key_opens_or_closes_the_microphone_and_lets_go_a_little_later() {
        let start = Instant::now();
        let mut talk = Talk::new(TalkMode::PushToTalk, false);
        assert!(!talk.open(start), "closed before the first press");
        assert_eq!(talk.key(true, start), Does::Opened);
        assert!(talk.open(start));
        assert_eq!(talk.key(false, start + ms(500)), Does::Closed);
        assert!(talk.open(start + ms(599)) && !talk.open(start + ms(600)));

        let mut mute = Talk::new(TalkMode::PushToMute, false);
        assert!(mute.open(start));
        assert_eq!(mute.key(true, start), Does::Closed);
        assert!(!mute.open(start));
        assert_eq!(mute.key(false, start + ms(500)), Does::Opened);
        assert!(!mute.open(start + ms(599)) && mute.open(start + ms(600)));
    }

    #[test]
    fn with_an_open_microphone_the_key_mutes() {
        let start = Instant::now();
        let mut talk = Talk::new(TalkMode::Open, false);
        assert_eq!(talk.key(true, start), Does::ToggleMute);
        assert_eq!(talk.key(false, start + ms(20)), Does::Nothing);
        assert_eq!(talk.key(true, start + ms(100)), Does::Nothing, "a key that bounces");
        assert_eq!(talk.key(true, start + ms(400)), Does::ToggleMute);
        assert!(talk.open(start), "muting is not the key's business");
    }

    #[test]
    fn a_key_that_two_see_is_held_until_both_let_go() {
        let (tx, rx) = std::sync::mpsc::channel();
        let f = Follow::new("Pause", &crate::testing::FakeSound::default(), move |down| _ = tx.send(down));
        let changes = || rx.try_iter().collect::<Vec<_>>();
        window_key("Pause", true);
        window_key("Pause", true); // the keyboard repeats it
        f.followed.state.set(Seen::X11, true);
        window_key("ScrollLock", true);
        assert_eq!(changes(), [true]);
        window_key("Pause", false);
        assert!(changes().is_empty());
        f.followed.state.set(Seen::X11, false);
        assert_eq!(changes(), [false]);
        let _alone = crate::testing::KEYBOARD.lock();
        window_key("Pause", true);
        window_left();
        assert_eq!(changes(), [true, false]);
    }

    #[test]
    fn who_comes_later_knows_that_the_key_is_held() {
        /// How many look at the key now.
        struct Looks(Arc<AtomicU64>);
        struct Look(Arc<AtomicU64>);
        impl Stream for Look {}
        impl Drop for Look {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        impl Backend for Looks {
            fn open_input(&self, _: Option<&str>, _: crate::audio::OnFrame, _: crate::audio::OnTrouble) -> Box<dyn Stream> {
                unreachable!()
            }
            fn open_output(&self, _: Option<&str>, _: crate::audio::Pull, _: crate::audio::OnTrouble) -> Box<dyn Stream> {
                unreachable!()
            }
            fn follow_key(&self, _: &str, _: KeyState) -> Option<Box<dyn Stream>> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Some(Box::new(Look(self.0.clone())))
            }
        }
        let backend = Looks(Arc::default());
        let looks = || backend.0.load(Ordering::Relaxed);
        let _alone = crate::testing::KEYBOARD.lock();
        let first = Follow::new("NumLock", &backend, |_| {});
        assert!(!first.held);
        window_key("NumLock", true);
        let second = Follow::new("NumLock", &backend, |_| {});
        assert!(second.held);
        assert_eq!(looks(), 1, "they share it");
        drop(first);
        assert_eq!(looks(), 1);
        drop(second);
        assert_eq!(looks(), 0);
        assert!(!Follow::new("NumLock", &backend, |_| {}).held, "nobody has looked meanwhile");
    }

    #[test]
    fn every_key_is_there_once() {
        let mut codes: Vec<u8> = KEYS.iter().flat_map(|k| k.1).copied().collect();
        let count = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), count);
        assert!(known("Q") && known("Mouse4") && !known("Escape") && !known("Nope"));
    }

    #[test]
    fn the_line_for_hyprland_names_the_place_of_a_letter() {
        let line = |name, lua| hyprland_line(name, lua).unwrap();
        assert!(line("F9", false).starts_with("bindin = , F9, global, ") && line("F9", false).ends_with(":voice-key"));
        assert!(line("Q", false).contains("code:24,"), "it is A on a French keyboard");
        assert!(line("ControlLeft", true).starts_with(r#"hl.bind("Control_L", hl.dsp.global(""#));
        assert_eq!(hyprland_line("Mouse4", true), None);
    }
}
