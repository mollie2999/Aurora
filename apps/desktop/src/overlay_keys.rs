//! The keys that open the overlay in a game and that take a screenshot there:
//! what can be chosen, how it is written, and the dialog that asks for them.
//! `overlay.rs` and the overlays inside of the games listen for them.

use crate::ingame::key_from_vk;
use client::ingame::wire::{MOD_ALT, MOD_CTRL, MOD_SHIFT};
use egui::{Event, Key, Sense, Ui, vec2};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use i18n::t;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use ui::{Theme, widgets as w};

/// A key with what is held down with it, in the numbers that the overlays in
/// the games understand: the bits `MOD_*` and the key code of Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chord {
    pub mods: u8,
    pub vk: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayKeys {
    pub overlay: Chord,
    pub screenshot: Chord,
}

impl Default for OverlayKeys {
    /// Steam's: Shift+Tab and F12.
    fn default() -> Self {
        Self { overlay: Chord { mods: MOD_SHIFT, vk: 0x09 }, screenshot: Chord { mods: 0, vk: 0x7B } }
    }
}

static NOW: Mutex<Option<OverlayKeys>> = Mutex::new(None);

/// The keys in use, for the texts that name them.
pub fn current() -> OverlayKeys {
    NOW.lock().unwrap().unwrap_or_default()
}

/// Use these keys, also in the games that start from now on.
pub fn set(keys: OverlayKeys) {
    *NOW.lock().unwrap() = Some(keys);
    client::set_overlay_hotkeys(keys.overlay.mods, keys.overlay.vk, keys.screenshot.mods, keys.screenshot.vk);
}

impl OverlayKeys {
    /// "Shift+Tab, F12"
    pub fn names(self) -> String {
        format!("{}, {}", self.overlay.label(), self.screenshot.label())
    }

    /// The saved keys, or the usual ones when the file has some that no game
    /// could work with.
    pub fn checked(self) -> Self {
        let fine = self.overlay.refusal(self.screenshot).is_none() && self.screenshot.refusal(self.overlay).is_none();
        if fine { self } else { Self::default() }
    }
}

impl Chord {
    /// "Shift+Tab". The names of the keys are the same in every language, as in Steam.
    pub fn label(self) -> String {
        let held = [(MOD_CTRL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")];
        let key = key_from_vk(self.vk).map_or("…", |key| key.name());
        held.iter().filter(|m| self.mods & m.0 != 0).map(|m| m.1).chain([key]).collect::<Vec<_>>().join("+")
    }

    /// For the overlay in a window of its own, whose keys the desktop reports.
    pub fn hotkey(self) -> HotKey {
        let held = [(MOD_CTRL, Modifiers::CONTROL), (MOD_ALT, Modifiers::ALT), (MOD_SHIFT, Modifiers::SHIFT)];
        let mods = held.iter().filter(|m| self.mods & m.0 != 0).map(|m| m.1).collect();
        let name = key_from_vk(self.vk).map_or("Tab", |key| key.name());
        let code = match self.vk {
            0x30..=0x39 => format!("Digit{name}"),
            0x41..=0x5A => format!("Key{name}"),
            0x25..=0x28 => format!("Arrow{name}"),
            _ => name.into(),
        };
        HotKey::new(Some(mods), code.parse().unwrap_or(Code::Tab))
    }

    /// Why this cannot be chosen beside `other`, the keys of the other action.
    pub fn refusal(self, other: Chord) -> Option<&'static str> {
        // Those that both overlays find on a keyboard; the shorter list is
        // `vk_to_keysym` in crates/vk_overlay/src/input.rs. The key left of 1
        // is not among them: egui calls it Backtick on every keyboard, but only
        // a few, such as the American one, have that character there.
        let known = matches!(self.vk, 0x08 | 0x09 | 0x0D | 0x20..=0x28 | 0x2D | 0x2E | 0x30..=0x39 | 0x41..=0x5A | 0x70..=0x7B);
        // Written in a chat or held to run: Backspace, Enter, Space, arrows, digits, letters.
        let played = matches!(self.vk, 0x08 | 0x0D | 0x20 | 0x25..=0x28 | 0x30..=0x39 | 0x41..=0x5A);
        let (ctrl, alt) = (self.mods & MOD_CTRL != 0, self.mods & MOD_ALT != 0);
        let bare = !ctrl && !alt;
        // Alt+Tab, Alt+F4, Ctrl+Alt+Delete, Ctrl+Alt+F1 to F12.
        let system = alt && (matches!(self.vk, 0x09 | 0x73) || ctrl && matches!(self.vk, 0x2E | 0x70..=0x7B));
        if self.vk == 0x1B {
            Some(t!("Esc already closes the overlay."))
        } else if !known {
            Some(t!("Aurora can't notice this key in every game. Take a letter, a digit or a key like F10, Insert or Home."))
        } else if bare && played {
            Some(t!("Games need this key all the time. Hold Ctrl or Alt with it."))
        } else if self.mods == 0 && self.vk == 0x09 {
            Some(t!("Many games show the score with Tab. Hold Shift or Ctrl with it."))
        } else if system {
            Some(t!("The system keeps these keys for itself. Take others."))
        } else if self == other {
            Some(t!("The overlay and the screenshot need different keys."))
        } else {
            None
        }
    }
}

/// The last keys pressed in this frame. As in Steam, Shift, Ctrl, Alt and the
/// system key count only with another one.
///
/// shortcut: Ctrl with C, X or V arrives as Copy, Cut or Paste and is not seen
/// here, and a digit of the numpad arrives as the one over the letters. The
/// overlays inside of the games take either of them, the one in a window of
/// its own does not hear the numpad. To know better, the window would have to
/// report the keys itself.
fn pressed(events: &[Event]) -> Option<Chord> {
    events.iter().rev().find_map(|event| {
        let Event::Key { key, pressed: true, modifiers, .. } = event else { return None };
        if matches!(key, Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight) {
            return None;
        }
        let bit = |on: bool, bit| if on { bit } else { 0 };
        let mods = bit(modifiers.shift, MOD_SHIFT) | bit(modifiers.ctrl, MOD_CTRL) | bit(modifiers.alt, MOD_ALT);
        // A key without a number of its own counts as one that is not known.
        let vk = (1..0xFF).find(|vk| key_from_vk(*vk) == Some(*key)).unwrap_or(0xFF);
        Some(Chord { mods, vk })
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Overlay,
    Screenshot,
}

/// The dialog that waits for the keys of one action.
pub struct Ask {
    which: Which,
    chord: Chord,
    /// It takes the next keys. Esc ends that, a click on the field begins it again.
    listening: bool,
}

impl Ask {
    pub fn new(which: Which, keys: OverlayKeys) -> Self {
        let chord = if which == Which::Overlay { keys.overlay } else { keys.screenshot };
        Self { which, chord, listening: true }
    }

    fn listen(&mut self, ui: &Ui) {
        if !self.listening {
            return;
        }
        // The keys are for this field only: no button is pressed with Space, and Esc closes nothing.
        let events: Vec<_> = ui.input_mut(|i| i.events.extract_if(.., |e| matches!(e, Event::Key { .. })).collect());
        let Some(chord) = pressed(&events) else { return };
        if chord == (Chord { mods: 0, vk: 0x1B }) {
            self.listening = false;
        } else {
            self.chord = chord;
        }
    }
}

/// The dialog in `ask`, if it is open. What is confirmed goes into `keys`.
pub fn ask(ctx: &egui::Context, t: &Theme, ask: &mut Option<Ask>, keys: &mut OverlayKeys) {
    let Some(open) = ask else { return };
    let modal = w::modal(ctx, egui::Id::unique("overlay-keys")).show(ctx, |ui| contents(ui, t, open, keys));
    let done = match modal.inner {
        Some(chord) => {
            match (chord, open.which) {
                (Some(chord), Which::Overlay) => keys.overlay = chord,
                (Some(chord), Which::Screenshot) => keys.screenshot = chord,
                (None, _) => {}
            }
            true
        }
        None => modal.should_close(),
    };
    if done {
        *ask = None;
    }
}

/// `Some`: answered, with the keys when they were confirmed.
fn contents(ui: &mut Ui, t: &Theme, ask: &mut Ask, keys: &OverlayKeys) -> Option<Option<Chord>> {
    ask.listen(ui);
    ui.set_width(440.0f32.min(ui.ctx().content_rect().width() - 64.0));
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.label(w::text_bold(t!("Set Hotkey"), 22.0, if ui::steam(t) { egui::Color32::WHITE } else { t.text }));
    ui.add_space(2.0);
    ui.label(w::text(t!("Press the new key, or several keys together."), 15.0, t.text_dim));
    ui.add_space(26.0);
    let (title, other) = match ask.which {
        Which::Overlay => (t!("Overlay shortcut key(s)"), keys.screenshot),
        Which::Screenshot => (t!("Take a screenshot"), keys.overlay),
    };
    let refusal = ask.chord.refusal(other);
    ui.vertical_centered(|ui| {
        ui.label(w::text_medium(title, 14.0, t.text));
        ui.add_space(12.0);
        let (rect, field) = ui.allocate_exact_size(vec2(200.0, 42.0), Sense::click());
        let shown = ask.chord.label();
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{title}: {shown}")));
        if field.clicked() {
            ask.listening = true;
        }
        let all = ask.listening;
        if all {
            field.request_focus();
        }
        // Tab and the arrows are keys to choose here, and lead to the buttons again after that.
        ui.memory_mut(|m| m.set_focus_lock_filter(field.id, egui::EventFilter { tab: all, horizontal_arrows: all, vertical_arrows: all, escape: all }));
        let edge = egui::Stroke::new(if all { 2.0 } else { 1.0 }, if field.has_focus() { t.accent } else { t.border });
        ui.painter().rect(rect, 3.0, t.surface, edge, egui::StrokeKind::Outside);
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, shown, w::font(14.0), t.text);
        ui.add_space(10.0);
        // Its place is kept, so that the buttons do not move.
        ui.allocate_ui(vec2(ui.available_width(), 38.0), |ui| {
            ui.set_min_height(38.0);
            ui.add(egui::Label::new(w::text(refusal.unwrap_or_default(), 13.0, t.danger)).wrap());
        });
    });
    ui.add_space(16.0);
    let mut answer = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if w::button(ui, t, None, t!("Cancel"), w::Kind::Secondary, w::Size::Md).clicked() {
            answer = Some(None);
        }
        ui.add_enabled_ui(refusal.is_none(), |ui| {
            if w::button(ui, t, None, t!("Confirm"), w::Kind::Secondary, w::Size::Md).clicked() {
                answer = Some(Some(ask.chord));
            }
        });
    });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(mods: u8, vk: u32) -> Chord {
        Chord { mods, vk }
    }

    #[test]
    fn each_choice_that_cannot_work_is_refused() {
        let usual = OverlayKeys::default();
        let why = |mods, vk| chord(mods, vk).refusal(usual.screenshot).unwrap_or("");
        assert!(why(MOD_SHIFT, 0).starts_with("Aurora can't notice"), "Shift alone, in a broken file");
        assert!(why(0, 0x1B).starts_with("Esc already"));
        assert!(why(MOD_CTRL, 0xBC).starts_with("Aurora can't notice"), "a comma");
        assert!(why(MOD_CTRL, 0xFF).starts_with("Aurora can't notice"), "a key without a number");
        assert!(why(0, 0xC0).starts_with("Aurora can't notice"), "the key left of 1");
        let system = [(MOD_ALT, 0x09), (MOD_ALT | MOD_SHIFT, 0x09), (MOD_ALT, 0x73), (MOD_CTRL | MOD_ALT, 0x2E), (MOD_CTRL | MOD_ALT, 0x70), (MOD_CTRL | MOD_ALT, 0x7B)];
        for (mods, vk) in system {
            assert!(why(mods, vk).starts_with("The system keeps"), "{}", chord(mods, vk).label());
        }
        for vk in [0x57, 0x31, 0x20, 0x26, 0x0D, 0x08] {
            assert!(why(0, vk).starts_with("Games need"), "{vk:#x}");
            assert!(why(MOD_SHIFT, vk).starts_with("Games need"), "Shift and {vk:#x}");
            assert_eq!(why(MOD_CTRL, vk), "", "Ctrl and {vk:#x}");
        }
        assert!(why(0, 0x09).starts_with("Many games"));
        assert!(why(0, 0x7B).starts_with("The overlay and the screenshot"));
        assert_eq!((why(MOD_SHIFT, 0x7B), why(0, 0x79), why(0, 0x24), why(MOD_CTRL, 0x09)), ("", "", "", ""));
        assert_eq!((why(MOD_ALT, 0x70), why(MOD_CTRL, 0x73), why(MOD_ALT, 0x2E), why(MOD_CTRL | MOD_ALT, 0x4F)), ("", "", "", ""));
        // The usual keys pass their own test, and a broken file gives them back.
        assert_eq!(usual.checked(), usual);
        let own = OverlayKeys { overlay: chord(MOD_CTRL, 0x4F), ..usual };
        assert_eq!(own.checked(), own);
        for broken in [OverlayKeys { overlay: chord(0, 0x57), ..usual }, OverlayKeys { screenshot: usual.overlay, ..usual }] {
            assert_eq!(broken.checked(), usual);
        }
    }

    #[test]
    fn every_key_that_can_be_chosen_has_a_name_and_a_code() {
        assert_eq!(OverlayKeys::default().overlay.label(), "Shift+Tab");
        assert_eq!(chord(MOD_CTRL | MOD_ALT | MOD_SHIFT, 0x4F).label(), "Ctrl+Alt+Shift+O");
        assert_eq!(OverlayKeys::default().overlay.hotkey(), HotKey::new(Some(Modifiers::SHIFT), Code::Tab));
        let mut codes = std::collections::HashSet::new();
        for vk in (1..0xFF).filter(|vk| chord(MOD_CTRL, *vk).refusal(chord(0, 0)).is_none()) {
            let hotkey = chord(MOD_CTRL, vk).hotkey();
            assert!(codes.insert(hotkey.key), "{vk:#x} is {} like another one", hotkey.key);
            assert!(key_from_vk(vk).is_some(), "{vk:#x}");
        }
        assert_eq!(codes.len(), 62);
    }

    /// The dialog about the overlay with a keyboard. Each call is one frame with
    /// at most one key, and gives the texts that it shows.
    fn dialog(theme: Theme) -> impl FnMut(Option<(Key, egui::Modifiers)>, &mut Option<Ask>, &mut OverlayKeys) -> String {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        let mut time = 0.0;
        move |key, open, keys| {
            time += 0.1;
            let events = key.into_iter().map(|(key, modifiers)| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }).collect();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(850.0, 700.0));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() }, |ui| ask(ui.ctx(), &theme, open, keys));
            out.textures_delta.clear();
            crate::steam::settings_window::texts(&out.shapes).into_iter().map(|t| t.0).collect::<Vec<_>>().join(" | ")
        }
    }

    #[test]
    fn the_dialog_takes_the_keys_for_itself() {
        let (mut frame, mut keys) = (dialog(Theme::default()), OverlayKeys::default());
        let mut open = Some(Ask::new(Which::Overlay, keys));
        frame(None, &mut open, &mut keys);
        assert!(frame(None, &mut open, &mut keys).contains("Shift+Tab"));
        // Space is a key like others and presses no button.
        let shown = frame(Some((Key::Space, egui::Modifiers::CTRL)), &mut open, &mut keys);
        assert!(open.is_some() && shown.contains("Ctrl+Space") && !shown.contains("Games need"), "{shown}");
        // Shift, Ctrl, Alt and the system key alone leave the choice as it is.
        for (key, held) in [(Key::ShiftLeft, egui::Modifiers::SHIFT), (Key::ControlRight, egui::Modifiers::CTRL), (Key::AltLeft, egui::Modifiers::ALT), (Key::SuperLeft, egui::Modifiers::NONE)] {
            let shown = frame(Some((key, held)), &mut open, &mut keys);
            assert!(shown.contains("Ctrl+Space"), "{key:?}: {shown}");
        }
        // The first Esc ends the listening, the next one closes without a change.
        frame(Some((Key::Escape, egui::Modifiers::NONE)), &mut open, &mut keys);
        assert!(open.as_ref().is_some_and(|ask| !ask.listening && ask.chord == chord(MOD_CTRL, 0x20)));
        frame(Some((Key::Escape, egui::Modifiers::NONE)), &mut open, &mut keys);
        assert!(open.is_none());
        assert_eq!(keys, OverlayKeys::default());
    }

    #[test]
    fn a_keyboard_alone_chooses_the_keys_and_confirms_them() {
        for theme in [Theme::default(), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }] {
            let (mut frame, mut keys) = (dialog(theme), OverlayKeys::default());
            let mut open = Some(Ask::new(Which::Overlay, keys));
            for _ in 0..2 {
                frame(None, &mut open, &mut keys);
            }
            // Esc, then Enter on the field: it listens again.
            for key in [Key::F9, Key::Escape, Key::Enter, Key::F10, Key::Escape, Key::Tab, Key::Tab, Key::Enter] {
                assert!(open.is_some(), "closed before {key:?}");
                frame(Some((key, egui::Modifiers::NONE)), &mut open, &mut keys);
                frame(None, &mut open, &mut keys);
            }
            assert!(open.is_none());
            assert_eq!(keys.overlay, chord(0, 0x79));
        }
    }
}
