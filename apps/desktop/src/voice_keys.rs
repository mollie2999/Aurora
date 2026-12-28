//! The key for the microphone in Aurora's own windows. On Wayland nobody else
//! sees it there. Other programs are the business of `voice::ptt`.

use client::voice::ptt;
use i18n::t;
use model::voice::TalkKey;
use egui::{Context, Event, PointerButton, RawInput, ViewportId};

/// The name that voice chat has for a mouse button. The left one is none that
/// can be chosen.
pub fn button_name(button: PointerButton) -> Option<&'static str> {
    Some(match button {
        PointerButton::Primary => return None,
        PointerButton::Secondary => "MouseRight",
        PointerButton::Middle => "MouseMiddle",
        PointerButton::Extra1 => "Mouse4",
        PointerButton::Extra2 => "Mouse5",
    })
}

/// The name of a key for the microphone in the language of Aurora.
pub fn key_name(key: &TalkKey) -> String {
    let side = |key: &str, right: bool| if right { t!("Right {key}", key = key) } else { t!("Left {key}", key = key) };
    match key.name.as_str() {
        "MouseMiddle" => t!("Middle mouse button").into(),
        "MouseRight" => t!("Right mouse button").into(),
        "Mouse4" => t!("Mouse button {n}", n = 4),
        "Mouse5" => t!("Mouse button {n}", n = 5),
        "ShiftLeft" | "ShiftRight" => side("Shift", key.name.ends_with("Right")),
        "ControlLeft" | "ControlRight" => side("Ctrl", key.name.ends_with("Right")),
        "AltLeft" | "AltRight" => side("Alt", key.name.ends_with("Right")),
        "SuperLeft" | "SuperRight" => side("Super", key.name.ends_with("Right")),
        _ => key.label.clone(),
    }
}

/// eframe tells `App::raw_input_hook` only about the main window.
#[derive(Default)]
pub struct VoiceKeys {
    focused: Option<ViewportId>,
}

/// Nobody hears that a key is let go once another window has the keyboard. The
/// plugin is told of that only in the next frame of the window that lost it, and
/// one that is covered draws none on Wayland. `App::logic` calls this meanwhile.
pub fn look_at_focus(ctx: &Context) {
    if focus_went(ctx) {
        ptt::window_left();
    }
}

/// Whether the keyboard is with another window than the last time, or with none.
fn focus_went(ctx: &Context) -> bool {
    let now = ctx.input(|i| i.raw.viewports.iter().find(|v| v.1.focused == Some(true)).map(|v| *v.0));
    let before = ctx.with_plugin(|keys: &mut VoiceKeys| std::mem::replace(&mut keys.focused, now)).flatten();
    now.is_none() || now != before
}

impl egui::Plugin for VoiceKeys {
    fn debug_name(&self) -> &'static str {
        "voice-keys"
    }

    fn input_hook(&mut self, _: &Context, input: &mut RawInput) {
        for event in &input.events {
            match event {
                Event::Key { key, physical_key, pressed, .. } => ptt::window_key(physical_key.unwrap_or(*key).name(), *pressed),
                Event::PointerButton { button, pressed, .. } => {
                    if let Some(name) = button_name(*button) {
                        ptt::window_key(name, *pressed);
                    }
                }
                Event::WindowFocused(false) => ptt::window_left(),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_loses_the_keyboard_is_noticed_without_a_frame() {
        let ctx = Context::default();
        ctx.add_plugin(VoiceKeys::default());
        let chat = ViewportId::from_hash_of("chat");
        let went = |focused: Option<ViewportId>| {
            let window = |id| (id, egui::ViewportInfo { focused: Some(focused == Some(id)), ..Default::default() });
            let _ = ctx.run_logic(&RawInput { viewports: [ViewportId::ROOT, chat].map(window).into_iter().collect(), ..Default::default() }, |_| {});
            focus_went(&ctx)
        };
        went(Some(ViewportId::ROOT));
        assert!(!went(Some(ViewportId::ROOT)));
        assert!(went(Some(chat)) && !went(Some(chat)), "another window of Aurora");
        assert!(went(None) && went(None), "another program");
        assert!(went(Some(chat)) && !went(Some(chat)));
    }

    /// Voice chat has its own list of keys, without egui. Whatever it knows has
    /// to be a key of egui, or it could never be chosen.
    #[test]
    fn voice_chat_and_egui_have_the_same_names() {
        let missing: Vec<_> = ptt::names().filter(|name| !name.starts_with("Mouse") && egui::Key::from_name(name).is_none_or(|k| k.name() != *name)).collect();
        assert!(missing.is_empty(), "{missing:?}");
        assert!([PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2].into_iter().all(|b| ptt::known(button_name(b).unwrap())));
    }
}
