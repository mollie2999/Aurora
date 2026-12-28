//! The store page of the settings. A child module of `builtin::store`.

use super::*;
use ui::steam_style as s;

/// The store's page of preferences, which Steam opens at the right place.
const PREFERENCES: &str = "https://store.steampowered.com/account/preferences/";

impl Store {
    pub(super) fn steam_settings(&mut self, ui: &mut Ui) {
        // Aurora filters mature content itself, so this row opens its choices
        // and not the website.
        let id = egui::Id::unique("steam-mature-content");
        let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        let button = |ui: &mut Ui, label: &str, help: &str| s::setting(ui, label, help, |ui| s::card_button(ui, t!("Manage")).clicked());
        if button(ui, t!("Mature Content|steam"), t!("Choose which mature content the Store and the Community show you")) {
            open = !open;
            ui.data_mut(|d| d.insert_temp(id, open));
        }
        if open {
            self.content(ui, DESCRIPTORS);
        }
        let web = [
            (t!("Exclude from My Store"), t!("Name the kinds of products, the tags and the titles that the Store should not show you"), "StoreContentPreferences"),
            (t!("Discovery Queue Content"), t!("Choose which products stay out of your Discovery Queue"), "DiscoveryQueuePreferences"),
            (t!("New On Steam Queue Content"), t!("Choose which products stay out of your New On Steam Queue"), "DiscoveryQueuePreferences"),
            (t!("Platform Preference"), t!("Tick the systems you use, and the Store hides the games that don't run on them"), "PlatformPreferences"),
            (t!("Steam Deck Feedback"), t!("Lets Steam ask you now and then how games run on your Steam Deck"), "Feedback%20Preferences"),
            (t!("Live Broadcasts"), t!("Choose whether store pages show the broadcasts of their developers"), "BroadcastPreferences"),
        ];
        for (label, help, place) in web {
            if button(ui, label, help) {
                crate::links::open_http(&format!("{PREFERENCES}#{place}"));
            }
        }

        s::group_title(ui, t!("AI-generated content"));
        s::note(ui, t!("Choose whether the store shows games that use generative AI. Hidden games don't appear in lists, and opening one asks first."));
        self.content(ui, AI_DESCRIPTORS);
        self.refresh_ai_flagged();
        let status = if self.hidden.contains(&AI_FLAGGED) { self.ai_list_status() } else { String::new() };
        if s::setting(ui, t!("About AI Check"), &status, |ui| s::card_button(ui, t!("Learn More|steam")).clicked()) {
            crate::links::open_http("https://store.steampowered.com/curator/45255963/");
        }

        s::group_title(ui, t!("Price history"));
        s::note(ui, t!("Paste a free IsThereAnyDeal API key to see each game's price history and all-time low on its store page. Get one at isthereanydeal.com/apps/my."));
        let (mut typed, mut get) = (false, false);
        s::setting(ui, t!("API key"), "", |ui| {
            s::centered(ui, 42.0, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                get = s::card_button(ui, t!("Get a key")).clicked();
                let width = ui.available_width().min(180.0);
                typed = s::input(ui, &mut self.itad_key, "", width, true).changed();
            });
        });
        if typed {
            self.history.clear();
        }
        if get {
            crate::links::open_http("https://isthereanydeal.com/apps/my/");
        }
    }

    /// How old the list of AI Check is, in the words of `Store::settings`.
    fn ai_list_status(&self) -> String {
        let f = self.ai_flagged.lock().unwrap();
        let days = unix_now().abs_diff(f.fetched_at) / 86400;
        match (f.busy, f.fetched_at, f.failed) {
            (true, _, _) => t!("Downloading the AI Check list…").to_string(),
            (false, 0, true) => t!("Couldn't download the AI Check list. Trying again in an hour.").to_string(),
            (false, 0, false) => t!("The AI Check list downloads in the background.").to_string(),
            (false, _, true) => t!("{n} games flagged · update failed, trying again in an hour", n = f.ids.len()),
            (false, _, false) if days == 0 => t!("{n} games flagged · list updated today", n = f.ids.len()),
            (false, _, false) => t!("{n} games flagged · list updated {days} day(s) ago", n = f.ids.len(), days = days),
        }
    }

    /// A switch for each kind of content: on while the store shows it.
    fn content(&mut self, ui: &mut Ui, kinds: &[(u32, &str)]) {
        for (id, label) in kinds {
            let mut show = !self.hidden.contains(id);
            if !s::setting_switch(ui, &i18n::tr_dyn(label), "", &mut show) {
                continue;
            }
            if show {
                self.hidden.remove(id);
                continue;
            }
            self.hidden.insert(*id);
            if *id == AI_DISCLOSED {
                // As in `Store::settings`: what is cached does not say it.
                self.ratings = Default::default();
                self.ai_notes = Default::default();
            }
        }
    }
}
