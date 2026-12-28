//! What a game's page shows beside its news. It lands in
//! [`client::State::game_pages`]; its friends and DLC are read with
//! `State::friends_of_game` and `State::game_dlc`, the achievements are in
//! `State::achievement_list` (see `model::achievements_by_state`).

use super::Library;
use client::{Command, game_page::PlayTime};
use egui::Ui;
use extensions::Ctx;
use i18n::t;
use model::{AppId, SteamId, art};
use std::time::{Duration, Instant};
use ui::{Theme, widgets as w};

/// The page last asked for: game, account, connected, language.
pub(super) type Asked = ((AppId, SteamId, bool, i18n::Lang), Instant);

impl Library {
    /// Every frame of a game's page calls this, in any theme. The session is
    /// told when the page opens, and once a minute after that; it knows what
    /// is still fresh.
    pub(crate) fn load_game_page(&mut self, ui: &Ui, ctx: &Ctx, id: AppId) {
        const EVERY: Duration = Duration::from_secs(60);
        let page = (id, ctx.state.steam_id, ctx.state.online(), i18n::language());
        if self.page_asked.is_none_or(|(last, at)| last != page || at.elapsed() >= EVERY) {
            ctx.send(Command::LoadGamePage { app_id: id, language: page.3.steam_name().into() });
            self.page_asked = Some((page, Instant::now()));
        }
        ui.ctx().request_repaint_after(EVERY);
    }

    /// Friends who played this game, under the ones who are in it now.
    pub(super) fn friends_who_played(&self, ui: &mut Ui, t: &Theme, ctx: &Ctx, id: AppId) {
        /// Faces in one group; the rest is a number.
        const SHOWN: usize = 20;
        let friends = ctx.state.friends_of_game(id);
        let group = |ui: &mut Ui, title: &str, list: &[PlayTime]| {
            if list.is_empty() {
                return;
            }
            ui.add_space(8.0);
            ui.label(w::caption_text(t, title));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for f in list.iter().take(SHOWN) {
                    let p = ctx.state.persona(f.steam_id);
                    let time = t!("{time} on record", time = ui::playtime(f.total.into()));
                    w::avatar(ui, t, &art::avatar(p.avatar_hash.as_deref()), 36.0, None).on_hover_text(format!("{}\n{time}", p.display_name()));
                }
                if list.len() > SHOWN {
                    ui.label(w::text(format!("+{}", list.len() - SHOWN), 13.0, t.text_dim));
                }
            });
        };
        group(ui, t!("PLAYED RECENTLY"), &friends.recent);
        group(ui, t!("PLAYED BEFORE"), &friends.earlier);
    }
}

/// The address to draw a screenshot of `GamePage::screenshots` with.
#[allow(dead_code)] // until a page shows them
pub(super) fn shot_uri(path: &std::path::Path) -> String {
    crate::local_art::picture(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use extensions::Extension;

    #[test]
    fn a_page_is_asked_for_when_it_opens_and_when_something_changed() {
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let client = client::Client::from_sender(tx);
        let (local, theme) = (local::LocalState::default(), Theme::default());
        let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
        let egui = egui::Context::default();
        let mut library = Library::default();
        let mut state = client::State::default();
        let mut frame = |state: &client::State, library: &mut Library, id| {
            let ctx = Ctx::new(state, &local, &theme, 1.0, &client, &mut registry, &mut actions);
            egui.run_ui(egui::RawInput::default(), |ui| library.load_game_page(ui, &ctx, id)).textures_delta.clear();
            std::iter::from_fn(|| commands.try_recv().ok()).filter(|c| matches!(c, Command::LoadGamePage { app_id, .. } if *app_id == id)).count()
        };
        assert_eq!(frame(&state, &mut library, 620), 1);
        assert_eq!(frame(&state, &mut library, 620), 0, "the next frame");
        assert_eq!(frame(&state, &mut library, 440), 1, "another game");
        state.apply(&client::Event::Link(client::Link::Offline));
        assert_eq!(frame(&state, &mut library, 440), 1, "the connection is gone");
        state.apply(&client::Event::LoggedIn { steam_id: 7, account: "a".into() });
        assert_eq!(frame(&state, &mut library, 440), 1, "another account");
        // A minute later. `checked_sub`: the clock may start at boot.
        if let Some(before) = Instant::now().checked_sub(Duration::from_secs(61)) {
            library.page_asked.as_mut().unwrap().1 = before;
            assert_eq!(frame(&state, &mut library, 440), 1, "a minute later");
        }
        // The same account signs in again at once: the state was emptied.
        let login = client::Event::LoggedIn { steam_id: 7, account: "a".into() };
        let country = client::Event::AccountInfo { persona_name: "A".into(), country: "FR".into() };
        let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
        for (event, why) in [(login, "signed in again"), (country, "the prices can be loaded")] {
            library.on_event(&event, &mut Ctx::new(&state, &local, &theme, 1.0, &client, &mut registry, &mut actions));
            assert_eq!(frame(&state, &mut library, 440), 1, "{why}");
        }
    }

    #[test]
    fn only_dlc_in_view_load_their_picture() {
        struct Asked(std::sync::Mutex<std::collections::HashSet<String>>);
        impl egui::load::TextureLoader for Asked {
            fn id(&self) -> &str {
                "asked"
            }
            fn load(&self, _: &egui::Context, uri: &str, _: egui::TextureOptions, _: egui::load::SizeHint) -> egui::load::TextureLoadResult {
                self.0.lock().unwrap().insert(uri.into());
                Ok(egui::load::TexturePoll::Pending { size: None })
            }
            fn forget(&self, _: &str) {}
            fn forget_all(&self) {}
            fn byte_size(&self) -> usize {
                0
            }
        }
        let asked = std::sync::Arc::new(Asked(Default::default()));
        let egui = egui::Context::default();
        egui.add_texture_loader(asked.clone());
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (client, state, local, theme) = (client::Client::from_sender(tx), client::State::default(), local::LocalState::default(), Theme::default());
        let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
        let dlc: Vec<_> = (0..100).map(|i| client::game_page::GameDlc { app_id: i, name: "DLC".into(), picture: format!("https://a/{i}.jpg"), ..Default::default() }).collect();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        for _ in 0..2 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut ctx = Ctx::new(&state, &local, &theme, 1.0, &client, &mut registry, &mut actions);
            egui.run_ui(input, |ui| Library::default().dlc_row(ui, &theme, &mut ctx, 620, "MORE DLC", &dlc)).textures_delta.clear();
        }
        let loaded = asked.0.lock().unwrap().len();
        assert!((5..=6).contains(&loaded), "{loaded} pictures");
    }

    #[test]
    fn only_the_demo_gets_web_addresses() {
        assert_eq!(shot_uri("https://a/b.jpg".as_ref()), "https://a/b.jpg");
        assert!(shot_uri("/home/a/1.jpg".as_ref()).starts_with("file://"));
    }
}
