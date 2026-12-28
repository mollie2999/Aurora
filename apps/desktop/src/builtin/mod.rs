//! Built-in extensions. Every page in the app lives here and uses the same
//! public API as third-party extensions. To add your own, write a type that
//! implements `extensions::Extension` and register it below. For scripts that
//! users install themselves, see the `plugins` crate.

pub mod community;
pub mod community_home;
pub(crate) mod chat_cards;
mod chat_image_picker;
pub(crate) mod chat_outgoing;
pub mod chat_render;
#[cfg(test)]
mod community_tests;
pub mod emoticons;
mod friends_add;
pub mod group_chat;
pub(crate) mod downloads;
pub mod hub;
pub mod inventory;
pub mod library;
mod plugins;
pub mod screenshots;
mod servers;
mod support;
pub(crate) mod profile;
mod reviews;
pub mod settings;
mod settings_account;
mod settings_controller;
mod storage_ui;
pub mod store;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) mod tools;
mod workshop;

use extensions::Registry;

pub fn registry(
    rt: tokio::runtime::Handle,
    ctx: egui::Context,
    flags: settings::SharedFlags,
    themes: crate::app::SharedThemeManager,
    library_layout: crate::app::SharedLibraryLayout,
    notes: crate::notes::SharedNotes,
) -> Registry {
    let mut r = Registry::default();
    profile::backdrop::set_runtime(rt.clone());
    r.register(store::Store::new(rt.clone(), ctx.clone()));
    r.register(library::Library::new(rt.clone(), ctx.clone(), flags.clone(), library_layout, notes));
    r.register(community_home::CommunityHome::default());
    r.register(community::Community::default());
    r.register(profile::Profile::new(flags.clone()));
    r.register(downloads::Downloads::new(flags.clone()));
    r.register(workshop::Workshop::default());
    r.register(hub::Hub::default());
    r.register(inventory::Inventory::default());
    r.register(crate::steam::market::Market::default());
    r.register(crate::steam::web_page::WebPage::default());
    r.register(screenshots::Screenshots::new(rt.clone()));
    r.register(servers::Servers::default());
    r.register(support::Support::default());
    r.register(plugins::Plugins::new());
    r.register(settings::Settings::new(flags, themes));
    r
}

/// One row of the library: owned and/or installed.
pub struct Entry<'a> {
    pub app_id: model::AppId,
    pub name: &'a str,
    pub installed: Option<&'a model::InstalledGame>,
    pub owned: Option<&'a model::OwnedApp>,
}

/// Merge owned apps (from Steam) with games found on disk.
pub fn entries<'a>(state: &'a client::State, local: &'a local::LocalState) -> Vec<Entry<'a>> {
    let mut installed: std::collections::HashMap<_, _> = local.games.iter().map(|g| (g.app_id, g)).collect();
    let mut out = Vec::with_capacity(state.apps.as_ref().map_or(0, |apps| apps.len()) + installed.len());
    if let Some(apps) = &state.apps {
        // A free game that every account has shows once it is installed or
        // downloads. Its page can be opened from the store before that.
        for a in apps.values().filter(|a| !a.is_dlc()) {
            let here = installed.remove(&a.app_id);
            if here.is_some() || a.listed() || coming(state, a.app_id) {
                out.push(Entry { app_id: a.app_id, name: &a.name, installed: here, owned: Some(a) });
            }
        }
    }
    for g in &local.games {
        if installed.remove(&g.app_id).is_some() {
            out.push(Entry { app_id: g.app_id, name: &g.name, installed: Some(g), owned: None });
        }
    }
    out
}

/// Whether an app is in the downloads.
pub(crate) fn coming(state: &client::State, id: model::AppId) -> bool {
    use model::DownloadPhase::{Done, Failed};
    state.downloads.get(&id).is_some_and(|d| !matches!(d.phase, Done | Failed)) || state.download_requests.iter().any(|r| r.app_id == id)
}

/// What Steam knows about the owned apps among the [`entries`].
pub fn listed<'a>(state: &'a client::State, local: &'a local::LocalState) -> impl Iterator<Item = &'a model::OwnedApp> {
    entries(state, local).into_iter().filter_map(|e| e.owned)
}

/// An app of the account that the library leaves out: see [`entries`].
pub fn unlisted(state: &client::State, local: &local::LocalState, id: model::AppId) -> bool {
    state.apps.as_ref().and_then(|a| a.get(&id)).is_some_and(|a| !a.listed()) && !coming(state, id) && !local.games.iter().any(|g| g.app_id == id)
}

/// The games whose page data (store details, news…) is kept in memory: the
/// most recently shown ones. Older games' data is dropped; it comes back
/// from the disk cache (`store::disk`) when the game is shown again.
pub(crate) struct RecentApps {
    order: std::collections::VecDeque<model::AppId>,
    cap: usize,
}

impl Default for RecentApps {
    fn default() -> Self {
        Self::new(16)
    }
}

impl RecentApps {
    /// `cap` must be above the number of games one screen shows at once.
    pub fn new(cap: usize) -> Self {
        Self { order: Default::default(), cap }
    }

    /// Mark `id` as just shown; returns the game to forget, if any.
    pub fn touch(&mut self, id: model::AppId) -> Option<model::AppId> {
        if self.order.back() == Some(&id) {
            return None;
        }
        self.order.retain(|x| *x != id);
        self.order.push_back(id);
        if self.order.len() > self.cap { self.order.pop_front() } else { None }
    }

    pub fn clear(&mut self) {
        self.order.clear();
    }
}

#[cfg(test)]
mod listed_tests {
    use super::*;

    #[test]
    fn what_every_account_has_shows_once_it_is_installed() {
        let app = |id, name: &str, kind: &str, everyone| (id, model::OwnedApp { app_id: id, name: name.into(), kind: kind.into(), everyone, ..Default::default() });
        let apps = [app(480, "Spacewar", "game", true), app(219, "A Demo", "demo", true), app(90, "A Server", "tool", true), app(730, "Counter-Strike 2", "game", false), app(5, "Pack", "dlc", false)];
        let state = client::State { apps: Some(apps.into_iter().collect()), ..Default::default() };
        let mut local = local::LocalState::default();
        let ids = |local: &local::LocalState| entries(&state, local).iter().map(|e| e.app_id).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids(&local), [90, 730].into(), "tools stay");
        assert_eq!(listed(&state, &local).count(), 2);
        assert!(unlisted(&state, &local, 480) && !unlisted(&state, &local, 730) && !unlisted(&state, &local, 12345));
        // The store can still open its page.
        let (theme, client) = (ui::Theme::nevko(), client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0));
        let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
        assert!(library::Library::default().has_place(Some("480"), &extensions::Ctx::new(&state, &local, &theme, 1.0, &client, &mut registry, &mut actions)));

        let game = |app_id| model::InstalledGame {
            app_id, name: "Spacewar".into(), install_dir: Default::default(), library: Default::default(), size_on_disk: 0, last_updated: None,
            last_update_bytes: None, last_played: None, playtime_minutes: None, state: model::InstallState::Installed,
        };
        // While it downloads it has a line with its progress.
        let mut installs = client::State { apps: state.apps.clone(), ..Default::default() };
        installs.apply(&client::Event::DownloadQueue(vec![client::download::InstallRequest { app_id: 480, ..Default::default() }]));
        assert!(entries(&installs, &local).iter().any(|e| e.app_id == 480) && !unlisted(&installs, &local, 480) && unlisted(&installs, &local, 219));
        installs.apply(&client::Event::DownloadQueue(vec![]));
        let downloads = |phase| client::Event::Download(model::DownloadStatus { app_id: 480, phase, ..Default::default() });
        installs.apply(&downloads(model::DownloadPhase::Downloading));
        assert!(!unlisted(&installs, &local, 480));
        installs.apply(&downloads(model::DownloadPhase::Failed));
        assert!(unlisted(&installs, &local, 480));
        local.games.push(game(480));
        assert_eq!(ids(&local), [90, 480, 730].into());
        assert!(entries(&state, &local).iter().any(|e| e.app_id == 480 && e.owned.is_some() && e.installed.is_some()) && !unlisted(&state, &local, 480));
    }
}
