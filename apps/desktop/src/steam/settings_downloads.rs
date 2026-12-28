//! The downloads page of the settings. A child module of `builtin::downloads`.

use super::*;
use client::SteamSetting;
use ui::steam_style as s;

/// What can be typed as a limit, in KB/s.
const LIMIT: std::ops::RangeInclusive<u32> = 256..=100_000;

const HOURS: [&str; 24] = [
    "00:00", "01:00", "02:00", "03:00", "04:00", "05:00", "06:00", "07:00", "08:00", "09:00", "10:00", "11:00", "12:00", "13:00", "14:00", "15:00",
    "16:00", "17:00", "18:00", "19:00", "20:00", "21:00", "22:00", "23:00",
];

/// A region in the list: its name and what was measured.
fn region_name(r: &model::DownloadRegion) -> String {
    match (r.speed_kbps, r.ping_ms) {
        (Some(0), _) => format!("{} ({})", r.name, t!("didn't download")),
        (Some(kb), _) => format!("{} ({}/s)", r.name, ui::bytes(kb as u64 * 1024)),
        (None, Some(ms)) => format!("{} ({ms} ms)", r.name),
        (None, None) => format!("{} ({})", r.name, t!("unreachable")),
    }
}

/// The limit that a text stands for. `None`: not a number, or one that Aurora cannot keep to.
fn limit(text: &str) -> Option<u32> {
    text.trim().parse().ok().filter(|n| LIMIT.contains(n))
}

impl Downloads {
    pub(super) fn steam_settings(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.steam_region(ui, ctx);
        let probing = self.probing;
        let now = &mut self.settings;
        let help = if now.limit_bandwidth { t!("Unit: kilobytes per second") } else { "" };
        s::setting(ui, t!("Limit download speed"), help, |ui| {
            s::centered(ui, if now.limit_bandwidth { 42.0 } else { 22.0 }, |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                s::switch(ui, &mut now.limit_bandwidth);
                if !now.limit_bandwidth {
                    return;
                }
                // A limit counts while it is typed: a click in the list of pages
                // leaves this one before the field can tell that it lost the focus.
                let width = ui.available_width().min(120.0);
                let typed = s::input_of(ui, egui::Id::unique("steam-download-limit"), &now.limit_kbps.to_string(), t!("Enter number"), width);
                now.limit_kbps = typed.and_then(|text| limit(&text)).unwrap_or(now.limit_kbps);
            });
        });
        s::setting_switch(ui, t!("Download speeds in bits per second"), "", &mut now.show_bits);
        let help = t!("Measured from this PC: each region downloads a piece of a real game, fastest first.");
        let again = s::setting(ui, t!("Speed of the regions"), help, |ui| {
            let label = if probing { t!("Measuring…") } else { t!("Measure again") };
            ui.add_enabled_ui(!probing, |ui| s::card_button(ui, label)).inner.clicked()
        });
        if again {
            self.probing = true;
            ctx.send(client::Command::ProbeRegions);
        }
        let mut connections = now.connections as f32;
        let help = t!("Aurora measures Steam's content servers and uses the fastest one, reuses unchanged parts of games when updating, and checks every piece as it arrives.");
        if s::setting_slider(ui, t!("Parallel connections"), help, &now.connections.to_string(), &mut connections, 4.0..=48.0, 1.0, None, None).changed() {
            now.connections = connections as u32;
        }

        s::group_title(ui, t!("Game Updates"));
        let example = ctx.local.games.first().map(|g| g.name.as_str());
        let help = example.map(|game| t!("A single game, such as {game}, can have its own setting: open it in the library, click the gear icon, then Properties.", game = game));
        let mut auto = self.flags.lock().unwrap().auto_updates;
        s::card(ui, |ui| {
            // Its content is 2 points wider than that of the other cards, on both sides.
            let wide = egui::Margin { left: -2, right: -2, ..egui::Margin::ZERO };
            egui::Frame::new().outer_margin(wide).show(ui, |ui| timing(ui, help.as_deref().unwrap_or(""), &mut auto));
        });
        self.flags.lock().unwrap().auto_updates = auto;
        s::setting_switch(ui, t!("Schedule auto-updates"), "", &mut now.schedule);
        if now.schedule {
            let hours: Vec<(u8, &str)> = (0..24).map(|h| (h, HOURS[h as usize])).collect();
            s::setting(ui, t!("Restrict updates to between"), "", |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.push_id("to", |ui| s::choose(ui, &mut now.schedule_to, &hours));
                let (word, _) = ui.allocate_exact_size(vec2(16.0, 34.0), Sense::hover());
                s::line(ui.painter(), word.center(), Align::Center, t!("and|hours"), w::font(14.0), s::TEXT);
                ui.push_id("from", |ui| s::choose(ui, &mut now.schedule_from, &hours));
            });
        }
        s::setting_switch(ui, t!("Allow downloads during gameplay|steam"), t!("Aurora goes on with its downloads while a game runs. This can make the game slower."), &mut now.while_playing);
        // Aurora's choice, put into Steam's settings before every game.
        let mut also = client::gameplay_downloads();
        let help = t!("Let Steam update other games and download shaders while you play. Off uses less memory while a game runs. Aurora sets this in Steam before every game.");
        if s::setting_switch(ui, t!("Allow downloads of the official client during gameplay"), help, &mut also) {
            client::set_gameplay_downloads(also);
            client::apply_steam_prefs();
        }

        shaders(ui);
    }

    fn steam_region(&mut self, ui: &mut Ui, ctx: &Ctx) {
        if self.regions.is_none() && !self.probing {
            self.probing = true;
            ctx.send(client::Command::ProbeRegions);
        }
        let id = |r: &model::DownloadRegion| if r.cell_id == 0 { format!("host:{}", r.host) } else { r.cell_id.to_string() };
        let mut regions = vec![("auto".to_owned(), t!("Automatic (recommended)").to_owned())];
        regions.extend(self.regions.iter().flatten().map(|r| (id(r), region_name(r))));
        let current = &self.settings.region;
        if let Some(r) = self.regions.iter().flatten().find(|r| id(r) == *current) {
            self.settings.known_region = Some((current.clone(), r.name.clone()));
        } else if !regions.iter().any(|r| r.0 == *current) {
            // Chosen before, and not measured yet or gone.
            let name = self.settings.known_region.iter().find(|r| r.0 == *current).map_or(t!("Saved region"), |r| &r.1);
            regions.push((current.clone(), name.to_owned()));
        }
        let options: Vec<_> = regions.iter().map(|r| (r.0.as_str(), r.1.as_str())).collect();
        let mut pick = self.settings.region.as_str();
        if s::setting(ui, t!("Download region|steam"), "", |ui| s::choose(ui, &mut pick, &options)) {
            self.settings.region = pick.to_owned();
            ctx.send(region_command(&self.settings.region));
        }
    }
}

/// When installed games are updated: a taller card, with its list on a line of its own.
fn timing(ui: &mut Ui, help: &str, auto: &mut bool) {
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.label(egui::RichText::new(t!("Game update timing")).font(w::font(14.0)).color(s::TEXT).line_height(Some(18.0)));
    ui.add_space(6.0);
    if !help.is_empty() {
        ui.add(egui::Label::new(egui::RichText::new(help).font(w::font(13.0)).color(s::TEXT_DIM).line_height(Some(18.0))).wrap());
    }
    ui.add_space(24.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Min), |ui| {
        s::choose(ui, auto, &[(true, t!("Let Steam decide when to update|settings")), (false, t!("Only update at game launch"))])
    });
    ui.add_space(12.0);
}

/// Steam's own shader switches, which the official client and the windowless
/// host follow too, and compiling before a game starts.
fn shaders(ui: &mut Ui) {
    s::group_title(ui, t!("Shader Pre-Caching|steam"));
    s::note(ui, t!("With pre-caching, Steam downloads shaders already compiled for your graphics card. Games that use Vulkan or OpenGL load faster, and their frame rate varies less while you play."));
    let locked = client::steam_settings_locked();
    let switch = |ui: &mut Ui, setting: SteamSetting, label: &str, help: &str| {
        let Some(mut on) = client::steam_setting(setting) else { return };
        let changed = ui.add_enabled_ui(locked.is_none(), |ui| s::setting_switch(ui, label, help, &mut on)).inner;
        if changed && let Err(e) = client::set_steam_setting(setting, on) {
            tracing::warn!("Steam setting {setting:?}: {e}");
        }
    };
    let help = t!("With this on, Steam also collects shaders from your computer when it needs them. That uses a little more disk space and bandwidth.");
    switch(ui, SteamSetting::ShaderPreCaching, t!("Enable Shader Pre-caching|steam"), help);
    let background = |ui: &mut Ui| switch(ui, SteamSetting::ShaderBackgroundProcessing, t!("Process Vulkan shaders in the background|steam"), "");
    #[cfg(not(windows))]
    {
        let mut on = client::shaders::precompile();
        // Compiling before a game turns Steam's background processing off.
        if !on {
            background(ui);
        }
        let help = t!("Like Steam’s “Processing Vulkan shaders”: shaders not compiled yet are compiled when you press Play (you can skip it). While this is on, Steam's own background processing of Vulkan shaders is turned off before every game, so it doesn't do the same work while you play.");
        if s::setting_switch(ui, t!("Compile shaders before a game starts"), help, &mut on) {
            client::shaders::set_precompile(on);
            client::apply_steam_prefs();
        }
    }
    #[cfg(windows)]
    background(ui);
    if let Some(why) = locked {
        s::note(ui, &i18n::tr_dyn(why));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_stays_within_what_aurora_can_do() {
        assert_eq!(limit(" 5000 "), Some(5000));
        assert_eq!(["255", "100001", "", "fast"].map(limit), [None; 4]);
    }

    #[test]
    fn a_chosen_region_keeps_its_name_until_the_regions_are_measured() {
        use crate::steam::settings_window::{painted, with_ctx};
        let shown = |downloads: &mut Downloads| painted(|ui| with_ctx(|ctx| downloads.steam_region(ui, ctx))).0;
        let mut downloads = Downloads::new(Default::default());
        downloads.settings.region = "28".into();
        assert!(shown(&mut downloads).iter().any(|t| t == "Saved region"));
        downloads.regions = Some(vec![model::DownloadRegion { cell_id: 28, name: "Belgium".into(), ping_ms: Some(9), ..Default::default() }]);
        assert!(shown(&mut downloads).iter().any(|t| t == "Belgium (9 ms)"));
        // The next session, before the measurement.
        let mut next = Downloads::new(Default::default());
        next.load(&downloads.save().unwrap());
        assert!(shown(&mut next).iter().any(|t| t == "Belgium"));
        // Another region was picked where its name is not kept.
        next.settings.region = "5".into();
        assert!(shown(&mut next).iter().any(|t| t == "Saved region"));
    }
}
