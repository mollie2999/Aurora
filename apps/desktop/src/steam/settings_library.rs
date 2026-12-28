//! The library page of the settings. A child module of `builtin::library`.

use super::*;
use crate::steam::settings_window;
use ui::steam_style as s;

impl Library {
    pub(crate) fn steam_settings(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let mut show = !self.hide_collections;
        s::setting_switch(ui, t!("Show collections"), t!("Collection groups and the new collection button in the library sidebar, and the Add to collection menu on games."), &mut show);
        self.hide_collections = !show;
        if let Some(flags) = &self.flags {
            let mut f = *flags.lock().unwrap();
            s::setting_switch(ui, t!("Show What's new"), t!("Show recent news from the games you play on the library home."), &mut f.show_whats_new);
            s::setting_switch(ui, t!("Steam-style profile page"), t!("Use the new Steam-style profile layout instead of Aurora's classic profile view."), &mut f.steam_profile_ui);
            *flags.lock().unwrap() = f;
        }
        if !cfg!(windows) {
            let help = t!("Aurora uses the windowless Steam host by default, and the official client for games with anti-cheat. Turn this on to use the official client for every game.");
            if s::setting_switch(ui, t!("Start games through the official Steam client"), help, &mut self.through_steam) {
                client::launch_through_steam(self.through_steam);
            }
        }
        let help = t!("Adds the non-Steam games you added in the official Steam client (shortcuts.vdf) to Aurora's library.");
        if s::setting(ui, t!("Non-Steam games from Steam"), help, |ui| s::card_button(ui, t!("Import")).clicked()) {
            let picks: Vec<_> = self.steam_shortcuts(ctx).into_iter().filter(|(s, new)| *new && !s.hidden).map(|(s, _)| s).collect();
            let n = picks.len();
            self.import_shortcuts(picks);
            ctx.toast(if n == 0 { t!("No new non-Steam games in Steam").to_string() } else { t!("Imported {n} non-Steam games from Steam", n = n).to_string() });
        }

        // Three buttons of the same width, without a card. Where the words of a
        // language need more, the last one goes under the others.
        ui.add_space(20.0);
        let own_window = settings_window::is_own(ui);
        let mut buttons = vec![(t!("Add a Non-Steam Game"), "library", Some("add")), (t!("Browse the Steam Store"), "store", None)];
        if own_window {
            buttons.insert(1, (t!("Activate a Product"), settings_window::ACTIVATE, None));
        }
        let width = ((ui.available_width() - 4.0 * (buttons.len() - 1) as f32) / buttons.len() as f32).floor();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for (label, page, arg) in buttons {
                if s::button_sized(ui, label, s::Look::Card, 34.0, 13.0, width).clicked() {
                    ctx.navigate(page, arg.map(String::from));
                }
            }
        });
    }
}
