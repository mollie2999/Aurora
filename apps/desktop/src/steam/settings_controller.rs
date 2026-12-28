//! The controller page of the settings. A child module of
//! `builtin::settings_controller`. The test of the inputs and the editor of
//! the layouts have no page in Steam's settings: they are Aurora's own.

use super::*;
use ui::steam_style as s;

impl ControllerPage {
    pub(crate) fn steam_show(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let mut cfg = client::controller_settings();
        let before = cfg.clone();
        let snapshot = client::poll_controllers();
        let pause = if snapshot.controllers.is_empty() { 500 } else { 33 };
        ui.ctx().request_repaint_after(Duration::from_millis(pause));

        s::group_title(ui, t!("Connected Controllers"));
        self.steam_controllers(ui, &snapshot, &cfg);
        if !snapshot.controllers.is_empty() {
            own_spacing(ui, |ui| self.test_inputs_ui(ui, t, &snapshot, &cfg.calibration));
            s::gap(ui, 6.0);
        }

        s::group_title(ui, t!("External Gamepad Settings"));
        let families = &mut cfg.families;
        for (label, help, on) in [
            (t!("Handle Xbox controllers with Steam Input|steam"), t!("Use Aurora's Steam Input action mapping for Xbox controllers when a game uses Steam Input."), &mut families.xbox),
            (t!("Enable Steam Input for PlayStation controllers"), t!("Read DualShock and DualSense controllers (including gyro) and expose them to games."), &mut families.playstation),
            (t!("Handle Switch Pro controllers with Steam Input|steam"), t!("Read Nintendo Switch Pro and Joy-Con controllers and expose them to games."), &mut families.switch_pro),
            (t!("Handle generic controllers with Steam Input|steam"), t!("Read DirectInput and third-party gamepads as Xbox-style controllers."), &mut families.generic),
        ] {
            s::setting_switch(ui, label, help, on);
        }

        s::group_title(ui, t!("Calibration & Advanced Settings"));
        calibration(ui, &mut cfg.calibration);
        if cfg != before {
            client::set_controller_settings(cfg);
        }

        ui.add_space(26.0);
        own_spacing(ui, |ui| self.bindings_inspector_ui(ui, t, ctx));
    }

    /// One card for each controller. The one that is tested below is chosen here.
    fn steam_controllers(&mut self, ui: &mut Ui, snapshot: &client::DetectionSnapshot, cfg: &ControllerSettings) {
        if !snapshot.controllers.iter().any(|c| Some(&c.id) == self.selected_controller.as_ref()) {
            self.selected_controller = snapshot.controllers.first().map(|c| c.id.clone());
        }
        for c in &snapshot.controllers {
            let chosen = self.selected_controller.as_ref() == Some(&c.id);
            let input = if cfg.families.is_enabled(c.family) { t!("Steam Input") } else { t!("Off globally") };
            s::setting_row(ui, &c.name, &format!("{} · {input}", family_label(c.family)), &controller_status_line(c), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if !chosen && s::card_button(ui, t!("Test")).clicked() {
                    self.selected_controller = Some(c.id.clone());
                }
                if c.has_rumble && cfg.calibration.rumble_enabled && s::card_button(ui, t!("Vibrate")).clicked() {
                    client::trigger_test_rumble(&c.id);
                }
            });
        }
        let backend = client::virtual_pad_backend();
        let state = match (backend, client::virtual_pad_available()) {
            ("unsupported", _) => snapshot.backend.to_owned(),
            (_, true) => format!("{} · {}", snapshot.backend, t!("Virtual controller: {name}", name = backend)),
            (_, false) => format!("{} · {}", snapshot.backend, t!("No virtual controller ({name})", name = backend)),
        };
        let (label, help) = if snapshot.controllers.is_empty() {
            (t!("No controllers detected"), t!("Connect an Xbox, PlayStation, Switch Pro or generic gamepad via USB or Bluetooth."))
        } else {
            (t!("Look for controllers again"), "")
        };
        let help = [help, state.trim_start_matches(" · ")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        if s::setting(ui, label, &help, |ui| s::card_button(ui, t!("Refresh")).clicked()) {
            client::refresh_controllers();
        }
        if let Some(note) = &snapshot.note {
            s::note(ui, &i18n::tr_dyn(note));
        }
    }
}

/// Part of Aurora's own page: it counts on the space between widgets that a
/// page of cards has not.
fn own_spacing(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = ui.ctx().global_style().spacing.item_spacing;
        add(ui);
    });
}

fn calibration(ui: &mut Ui, cal: &mut PadCalibration) {
    let usual = PadCalibration::default();
    for (label, value, usual) in [
        (t!("Left stick deadzone"), &mut cal.left_deadzone, usual.left_deadzone),
        (t!("Right stick deadzone"), &mut cal.right_deadzone, usual.right_deadzone),
        (t!("Trigger threshold"), &mut cal.trigger_threshold, usual.trigger_threshold),
    ] {
        let shown = format!("{:.0} %", *value * 100.0);
        s::setting_slider(ui, label, "", &shown, value, 0.0..=0.5, 0.01, Some(usual), None);
    }
    s::setting_switch(ui, t!("Enable gyroscope & motion sensors"), t!("Forward controller gyro and accelerometer data to games that request motion."), &mut cal.gyro_enabled);
    ui.add_enabled_ui(cal.gyro_enabled, |ui| {
        let shown = format!("{} ×", i18n::decimal(cal.gyro_sensitivity as f64, 2));
        s::setting_slider(ui, t!("Gyro sensitivity"), "", &shown, &mut cal.gyro_sensitivity, 0.1..=4.0, 0.05, Some(usual.gyro_sensitivity), None);
    });
    s::setting_switch(ui, t!("Game rumble"), t!("Allow games and input tests to trigger controller vibration motors."), &mut cal.rumble_enabled);
    s::setting_switch(ui, t!("Use Nintendo Button Layout|steam"), t!("Swap A/B and X/Y face buttons to match Nintendo Switch controller labels."), &mut cal.nintendo_layout);
    if s::setting(ui, t!("Reset to defaults"), "", |ui| s::card_button(ui, t!("Reset")).clicked()) {
        *cal = usual;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calibration_has_four_sliders_that_say_their_value() {
        let mut cal = PadCalibration { left_deadzone: 0.2, gyro_sensitivity: 1.5, ..Default::default() };
        let before = cal.clone();
        let (texts, rects) = crate::steam::settings_window::painted(|ui| calibration(ui, &mut cal));
        assert!(texts.iter().any(|t| t == "20 %") && texts.iter().any(|t| t == "1.50 ×"), "{texts:?}");
        assert_eq!(rects.iter().filter(|r| r.0.height() == 6.0 && r.0.width() == 578.0).count(), 4, "the bars");
        assert!(cal == before, "drawing changes nothing");
    }
}
