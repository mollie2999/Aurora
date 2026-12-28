//! The voice page of the settings, with the microphone test.
//!
//! Steam's three switches for echo, noise and automatic volume are not here:
//! nothing in Aurora does that yet.

use super::*;
use client::Command;
use client::voice::ptt;
use crate::voice_keys::key_name;
use model::voice::{AudioDevice, MOST_VOLUME, MicTest, MicTestOp, TalkKey, TalkMode, Threshold, VoiceOp, VoiceSettings};

/// What this page remembers between frames.
#[derive(Default)]
pub struct State {
    /// When it was drawn last.
    seen: Option<f64>,
    /// The next key or mouse button is the one for the microphone.
    asks: bool,
    /// What was changed here and hasn't come back from the client yet.
    sent: Option<VoiceSettings>,
}

fn send(ctx: &Ctx, op: VoiceOp) {
    ctx.send(Command::Voice(op));
}

impl State {
    /// Another page is open. The client may not have told yet that a test began,
    /// so that doesn't matter here.
    pub fn left(&mut self, ctx: &Ctx) {
        if std::mem::take(self).seen.is_some() {
            send(ctx, VoiceOp::MicTest(MicTestOp::Cancel));
        }
    }
}

pub fn show(ui: &mut Ui, ctx: &mut Ctx, page: &mut State) {
    // Also when it comes back after a while: something may have been plugged in.
    let time = ui.input(|i| i.time);
    if page.seen.replace(time).is_none_or(|last| time - last > 2.0) {
        send(ctx, VoiceOp::ListDevices);
    }
    if page.sent.as_ref() == Some(&ctx.state.voice_settings) {
        page.sent = None;
    }
    let was = page.sent.as_ref().unwrap_or(&ctx.state.voice_settings).clone();
    let mut now = was.clone();
    let (inputs, outputs) = &ctx.state.voice_devices;
    device(ui, t!("Voice Input Device"), inputs, &mut now.input);
    mic_test(ui, ctx);
    device(ui, t!("Voice Output Device"), outputs, &mut now.output);
    volume(ui, t!("Input volume/gain"), t!("(My microphone)"), &mut now.input_volume);
    volume(ui, t!("Output volume/gain"), t!("(My friends)"), &mut now.output_volume);
    let modes = [(TalkMode::Open, t!("Open Microphone"), ""), (TalkMode::PushToTalk, t!("Push-to-Talk"), ""), (TalkMode::PushToMute, t!("Push-to-Mute"), "")];
    s::setting_segments(ui, t!("Voice Transmission Type"), "", &mut now.mode, &modes);
    key(ui, ctx, &mut now, &mut page.asks);
    s::setting_switch(ui, t!("Short sound when the microphone goes on or off"), "", &mut now.toggle_sound);
    let levels = [(Threshold::Off, t!("Off"), ""), (Threshold::Medium, t!("Medium|threshold"), t!("(Recommended)")), (Threshold::High, t!("High|threshold"), "")];
    // The low one is no longer offered, and Steam shows it as off.
    let mut level = if now.threshold == Threshold::Low { Threshold::Off } else { now.threshold };
    if s::setting_segments(ui, t!("Voice Transmission Threshold"), t!("Sounds quieter than this are not sent, even while your microphone is on."), &mut level, &levels) {
        now.threshold = level;
    }
    if now != was {
        page.sent = Some(now.clone());
        send(ctx, VoiceOp::SetSettings(now));
    }
}

fn device(ui: &mut Ui, label: &str, list: &[AudioDevice], chosen: &mut Option<String>) {
    let mut options = vec![(None, t!("Default"))];
    options.extend(list.iter().enumerate().map(|(i, d)| (Some(i), d.name.as_str())));
    // One that isn't plugged in shows as the default one, which stands in for it
    // until a click on that chooses it for good.
    let shown = chosen.as_ref().and_then(|id| list.iter().position(|d| d.id == *id));
    if let Some(pick) = s::setting(ui, label, "", |ui| s::pick(ui, shown, &options, "")) {
        *chosen = pick.map(|i| list[i].id.clone());
    }
}

/// Up to the middle the slider goes from nothing to normal, and from there to
/// four times as loud.
fn to_slider(volume: f32) -> f32 {
    if volume <= 1.0 { volume * 50.0 } else { 50.0 + (volume - 1.0) / (MOST_VOLUME - 1.0) * 50.0 }
}

fn from_slider(at: f32) -> f32 {
    if at <= 50.0 { at / 50.0 } else { 1.0 + (at - 50.0) / 50.0 * (MOST_VOLUME - 1.0) }
}

fn volume(ui: &mut Ui, label: &str, help: &str, volume: &mut f32) {
    let mut at = to_slider(*volume);
    if s::setting_slider(ui, label, help, "", &mut at, 0.0..=100.0, 1.0, None, None).changed() {
        *volume = from_slider(at);
    }
}

// ---------- the microphone test ----------

fn mic_test(ui: &mut Ui, ctx: &Ctx) {
    let (state, level) = ctx.state.mic_test;
    let help = match state {
        MicTest::Off => t!("Record a few seconds to check how your friends hear you."),
        MicTest::Recording => t!("Your microphone is being recorded. Stop when you have said enough."),
        MicTest::Recorded => t!("Play the recording to hear yourself. A new recording replaces this one."),
        MicTest::Playing => t!("This is what your friends would hear."),
    };
    let (record, play) = (state == MicTest::Recording, state == MicTest::Playing);
    // In a window narrower than Steam's the buttons stand one over the other.
    let narrow = ui.available_width() < 540.0;
    s::setting(ui, t!("Microphone Test"), help, |ui| {
        let button = |ui: &mut Ui, can: bool, name: &str, op: MicTestOp| {
            if ui.add_enabled_ui(can, |ui| s::card_button(ui, name).clicked()).inner {
                send(ctx, VoiceOp::MicTest(op));
            }
        };
        let playing = |ui: &mut Ui| {
            let (name, op) = if play { (t!("Stop Playback"), MicTestOp::StopPlaying) } else { (t!("Play Recorded Audio"), MicTestOp::Play) };
            button(ui, matches!(state, MicTest::Recorded | MicTest::Playing), name, op);
        };
        let recording = |ui: &mut Ui| {
            // A call has the microphone.
            let free = record || ctx.state.voice.call.is_none();
            let (name, op) = if record { (t!("Stop Recording"), MicTestOp::StopRecording) } else { (t!("Start Recording"), MicTestOp::Record) };
            button(ui, free, name, op);
        };
        if narrow {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                recording(ui);
                playing(ui);
            });
        } else {
            // From the right.
            ui.spacing_mut().item_spacing.x = 10.0;
            playing(ui);
            recording(ui);
        }
    });
    level_bar(ui, if record { level } else { 0.0 });
}

fn level_bar(ui: &mut Ui, level: f32) {
    s::card(ui, |ui| {
        let (bar, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
        let full = (level * 3.2).clamp(0.0, 1.0);
        resp.widget_info(|| egui::WidgetInfo { value: Some(f64::from(full * 100.0)), ..egui::WidgetInfo::new(egui::Role::ProgressIndicator) });
        ui.painter().rect_filled(bar, 4.0, s::MENU);
        let color = s::hex(if full > 0.9 { 0xe5484d } else if full > 0.6 { 0xffe629 } else { 0x59bf40 });
        let part = bar.with_max_x(bar.left() + bar.width() * full);
        ui.painter().with_clip_rect(part.intersect(ui.clip_rect())).rect_filled(part.with_min_x(bar.left()).with_max_x(part.right().max(bar.left() + 8.0)), 4.0, color);
    });
}

// ---------- the key ----------

fn key(ui: &mut Ui, ctx: &mut Ctx, now: &mut VoiceSettings, asks: &mut bool) {
    let label = match now.mode {
        TalkMode::Open => t!("Hotkey for mute toggle"),
        TalkMode::PushToTalk => t!("Hotkey for push-to-talk"),
        TalkMode::PushToMute => t!("Hotkey for push-to-mute"),
    };
    // Not translated in Steam either.
    let shown = now.key.as_ref().map_or_else(|| "None".into(), key_name);
    let was = *asks;
    let (button, cleared) = s::setting(ui, label, "", |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let cleared = now.mode == TalkMode::Open && s::card_button(ui, "X").clicked();
        let margin = egui::Margin::symmetric(0, 2);
        (egui::Frame::new().inner_margin(margin).show(ui, |ui| s::button_sized(ui, &shown, s::Look::Grey, 34.0, 14.0, 0.0)).inner, cleared)
    });
    if cleared {
        now.key = None;
        *asks = false;
    }
    if was {
        // The arrows and the tab key can be chosen too, and don't lead away.
        let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
        ui.memory_mut(|m| m.set_focus_lock_filter(button.id, filter));
        let light = 0.5 + 0.5 * (ui.input(|i| i.time) * std::f64::consts::TAU).cos() as f32;
        ui.painter().rect_stroke(button.rect.expand(2.0), 2.0, egui::Stroke::new(2.0, w::mix(s::CARD, s::hex(0x14a2ff), light)), egui::StrokeKind::Outside);
        ui.ctx().request_repaint();
        match ui.input(|i| i.events.iter().find_map(pressed)) {
            Some(Pressed::Key(k)) => (now.key, *asks) = (Some(k), false),
            Some(Pressed::Nothing) => *asks = false,
            None => {}
        }
    } else if button.clicked() {
        button.request_focus();
        *asks = true;
    }
    if let Some(key) = &now.key {
        about_wayland(ui, ctx, &key.name);
    }
}

enum Pressed {
    Key(TalkKey),
    /// Escape, or a click somewhere.
    Nothing,
}

fn pressed(event: &egui::Event) -> Option<Pressed> {
    let name = match event {
        egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => return Some(Pressed::Nothing),
        egui::Event::Key { key, physical_key, pressed: true, repeat: false, .. } => {
            let place = physical_key.unwrap_or(*key).name();
            return ptt::known(place).then(|| Pressed::Key(TalkKey { name: place.into(), label: key.name().into() }));
        }
        egui::Event::PointerButton { button, pressed: true, .. } => match crate::voice_keys::button_name(*button) {
            Some(name) => name,
            None => return Some(Pressed::Nothing),
        },
        _ => return None,
    };
    Some(Pressed::Key(TalkKey { name: name.into(), label: name.into() }))
}

/// What the key needs to count while a window of Wayland is in front.
fn about_wayland(ui: &mut Ui, ctx: &mut Ctx, key: &str) {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let label = t!("The key in windows of Wayland");
    if key.starts_with("Mouse") {
        s::setting(ui, label, t!("There, a mouse button does not count. It does in Aurora's own windows and in games on XWayland."), |_| {});
    } else if let Some(line) = ptt::desktop_line(key) {
        let help = format!("{}\n{line}", t!("There, Hyprland decides about the key. It wants this line in its configuration. Aurora's own windows and games on XWayland don't need it."));
        if s::setting(ui, label, &help, |ui| s::card_button(ui, t!("Copy")).clicked()) {
            ui.ctx().copy_text(line);
            ctx.toast(t!("Copied!"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::settings_window as window;
    use egui::{Event, Key, PointerButton};

    /// The page in a window, with what it asks of the client.
    struct Stage {
        egui: egui::Context,
        page: State,
        state: client::State,
        client: client::Client,
        asked: tokio::sync::mpsc::UnboundedReceiver<Command>,
        time: f64,
    }

    impl Stage {
        fn new() -> Self {
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&egui);
            let (tx, asked) = tokio::sync::mpsc::unbounded_channel();
            let device = |id: &str| AudioDevice { id: id.into(), name: format!("The {id}") };
            let state = client::State { voice_devices: (vec![device("headset"), device("webcam")], vec![device("headset")]), ..Default::default() };
            Self { egui, page: State::default(), state, client: client::Client::from_sender(tx), asked, time: 0.0 }
        }

        /// One frame, as wide as the page is in Steam's smallest window. The
        /// settings that it sends come back, as from the client.
        fn frame(&mut self, events: Vec<Event>) -> (Vec<(String, Rect)>, Vec<(Rect, Color32)>) {
            self.time += 0.1;
            let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(602.0, 1000.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let (local, theme) = (local::LocalState::default(), Theme::default());
            let mut out = self.egui.run_ui(input, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
                let mut ctx = Ctx::new(&self.state, &local, &theme, 1.0, &self.client, &mut registry, &mut actions);
                show(ui, &mut ctx, &mut self.page);
            });
            out.textures_delta.clear();
            let rects = out.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None }).collect();
            (window::texts(&out.shapes), rects)
        }

        /// What the page has asked for since the last time, without the devices.
        fn sent(&mut self) -> Vec<VoiceOp> {
            let mut out = Vec::new();
            while let Ok(c) = self.asked.try_recv() {
                match c {
                    Command::Voice(VoiceOp::ListDevices) => {}
                    Command::Voice(op) => out.push(op),
                    other => panic!("{other:?}"),
                }
            }
            out
        }

        /// Another page is chosen.
        fn leave(&mut self) {
            let (local, theme) = (local::LocalState::default(), Theme::default());
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            self.page.left(&Ctx::new(&self.state, &local, &theme, 1.0, &self.client, &mut registry, &mut actions));
        }

        fn click(&mut self, text: &str, button: PointerButton) {
            let at = self.frame(vec![]).0.into_iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1.center();
            self.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() }]);
            }
        }

        /// The settings after what was sent, which must be nothing else.
        fn settings(&mut self) -> VoiceSettings {
            for op in self.sent() {
                let VoiceOp::SetSettings(s) = op else { panic!("{op:?}") };
                self.state.voice_settings = s;
            }
            self.state.voice_settings.clone()
        }
    }

    fn press(pos: egui::Pos2, pressed: bool) -> Vec<Event> {
        vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }]
    }

    #[test]
    fn the_cards_have_steams_heights_and_order() {
        let mut stage = Stage::new();
        let (_, rects) = stage.frame(vec![]);
        let cards: Vec<f32> = rects.iter().filter(|r| r.1 == s::CARD && r.0.width() == 602.0).map(|r| r.0.height()).collect();
        // The height of the second one is that of its text.
        assert_eq!([&cards[..1], &cards[2..]].concat(), [58.0, 32.0, 58.0, 96.0, 96.0, 92.0, 62.0, 46.0, 140.0]);
        let tray = rects.iter().filter(|r| r.1 == s::hex(0x2a2e36) && r.0.width() < 200.0 && r.0.height() == 32.0).count();
        assert_eq!(tray, 2, "the two kinds that are not chosen, as wide as each other");
    }

    #[test]
    fn the_middle_of_a_slider_is_the_usual_volume() {
        for (at, volume) in [(0.0, 0.0), (25.0, 0.5), (50.0, 1.0), (75.0, 2.5), (100.0, 4.0)] {
            assert_eq!((from_slider(at), to_slider(volume)), (volume, at));
        }
    }

    #[test]
    fn a_choice_is_sent_once() {
        let mut stage = Stage::new();
        stage.click("Push-to-Mute", PointerButton::Primary);
        assert_eq!(stage.settings().mode, TalkMode::PushToMute);
        assert!(stage.frame(vec![]).0.iter().any(|t| t.0 == "Hotkey for push-to-mute"));
        stage.click("(Recommended)", PointerButton::Primary);
        assert_eq!(stage.sent(), [], "it was that one already");
        stage.click("High", PointerButton::Primary);
        assert_eq!(stage.settings().threshold, Threshold::High);
        assert!(stage.page.sent.is_some());
        stage.frame(vec![]);
        assert!(stage.page.sent.is_none(), "it has come back");
    }

    #[test]
    fn the_next_key_or_mouse_button_is_taken() {
        let mut stage = Stage::new();
        let key = |key, physical| Event::Key { key, physical_key: Some(physical), pressed: true, repeat: false, modifiers: Default::default() };
        stage.click("None", PointerButton::Primary);
        assert!(stage.page.asks);
        // The A of a French keyboard stands where the American Q does.
        stage.frame(vec![key(Key::A, Key::Q)]);
        assert_eq!(stage.settings().key, Some(TalkKey { name: "Q".into(), label: "A".into() }));

        stage.click("A", PointerButton::Primary);
        stage.click("A", PointerButton::Extra1);
        assert_eq!(stage.settings().key.unwrap().name, "Mouse4");
        stage.click("Mouse button 4", PointerButton::Primary);
        stage.frame(vec![key(Key::Escape, Key::Escape)]);
        assert!(!stage.page.asks);
        assert_eq!(stage.settings().key.unwrap().name, "Mouse4", "Escape leaves it as it was");
        stage.click("X", PointerButton::Primary);
        assert_eq!(stage.settings().key, None);
    }

    #[test]
    fn the_microphone_test_has_two_buttons_and_ends_with_the_page() {
        let mut stage = Stage::new();
        stage.click("Play Recorded Audio", PointerButton::Primary);
        assert_eq!(stage.sent(), [], "there is nothing to play");
        stage.click("Start Recording", PointerButton::Primary);
        assert_eq!(stage.sent(), [VoiceOp::MicTest(MicTestOp::Record)]);
        stage.leave();
        assert_eq!(stage.sent(), [VoiceOp::MicTest(MicTestOp::Cancel)], "before the client has said that it records");
        stage.state.mic_test = (MicTest::Recording, 0.25);
        let (_, rects) = stage.frame(vec![]);
        let bar = rects.iter().find(|r| r.1 == s::hex(0xffe629)).expect("yellow from 60 on").0;
        assert!((bar.width() / 578.0 - 0.8).abs() < 0.01);
        stage.click("Stop Recording", PointerButton::Primary);
        assert_eq!(stage.sent(), [VoiceOp::MicTest(MicTestOp::StopRecording)]);

        stage.leave();
        stage.leave();
        assert_eq!(stage.sent(), [VoiceOp::MicTest(MicTestOp::Cancel)], "once");
    }

    #[test]
    fn the_default_device_can_be_chosen_in_place_of_one_that_is_unplugged() {
        let mut stage = Stage::new();
        stage.state.voice_settings.input = Some("gone".into());
        stage.click("Default", PointerButton::Primary);
        for _ in 0..3 {
            stage.frame(vec![]);
        }
        assert_eq!(stage.sent(), []);
        // The rows are painted after the page.
        let row = stage.frame(vec![]).0.into_iter().filter(|t| t.0 == "Default").last().unwrap().1.center();
        for events in [vec![Event::PointerMoved(row)], press(row, true), press(row, false)] {
            stage.frame(events);
        }
        assert_eq!(stage.settings().input, None);
    }
}
