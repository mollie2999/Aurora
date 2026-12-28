//! The menu of a game: right click on a row or a cover, and the cog of its page.

use super::game::{Press, There};
use super::*;
use client::client_comm::Ask;
use std::cell::Cell;
use ui::steam_style as s;

/// The rows of the list are lower than this, and covers higher: there the
/// picture can be changed.
const COVER: f32 = 64.0;

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    /// What the last menu was opened on, and its game. Some lists number their
    /// rows: when a game comes or goes above, the row is another game's.
    opened: Option<(egui::Id, AppId)>,
    /// The covers that are being drawn are suggestions of "Play Next".
    pub(super) suggested: bool,
}

/// Something else than a line of the menu that the player picked.
#[derive(Clone, Copy)]
enum Pick {
    Act(MenuAct),
    Route(client::LaunchRoute),
    /// Not to be suggested any more.
    Dismiss,
    CdKeys,
    GiveUp,
    /// Something for this other computer.
    Far(u64, Ask),
}

/// What can be done with several games at once.
#[derive(Clone, Copy, PartialEq, Debug)]
enum ForAll {
    /// Install, update, go on with a download: whatever each one waits for.
    Main,
    Favorite(bool),
    Put(usize),
    Take(usize),
    NewCollection,
    Hide(bool),
    Shortcuts,
    Private(bool),
    RemoveByHand,
    Uninstall,
}

/// Several games, sorted by what can be done with them.
#[derive(Default)]
struct Several {
    /// From Steam, and added by hand.
    steam: Vec<AppId>,
    by_hand: Vec<AppId>,
    /// Installed ones of Steam.
    here: Vec<AppId>,
    install: Vec<AppId>,
    update: Vec<AppId>,
    resume: Vec<AppId>,
    /// Whether all are private, where Steam has said which ones are.
    private: Option<bool>,
}

impl Several {
    fn of(library: &mut Library, ctx: &Ctx, games: &[AppId]) -> Self {
        let mut all = Self::default();
        for &id in games {
            if library.custom_index(id).is_some() {
                all.by_hand.push(id);
                continue;
            }
            all.steam.push(id);
            if ctx.local.games.iter().any(|g| g.app_id == id) {
                all.here.push(id);
            }
            match library.main_action(ctx, id) {
                MainAction::Install => all.install.push(id),
                MainAction::Update => all.update.push(id),
                MainAction::Busy { paused: true, .. } => all.resume.push(id),
                _ => {}
            }
        }
        all.private = all.steam.iter().map(|id| ctx.state.app_private(*id)).reduce(|a, b| Some(a? && b?)).flatten();
        all
    }
}

impl Library {
    /// Opens on a right click on `resp`. The choice goes to `Library::menu_request`.
    pub(crate) fn steam_game_menu(&mut self, _t: &Theme, ctx: &Ctx, resp: &egui::Response, id: AppId, _installed: bool, _running: bool) -> bool {
        let cover = resp.rect.height() > COVER;
        if resp.secondary_clicked() {
            self.steam.game_menu.opened = Some((resp.id, id));
        }
        let id = self.steam.game_menu.opened.filter(|o| o.0 == resp.id).map_or(id, |o| o.1);
        let pick = egui::Popup::context_menu(resp).show(|ui| self.steam_menu_lines(ui, ctx, id, true, cover, None, |_| {})).and_then(|r| r.inner);
        self.steam_pick(ctx, id, pick);
        true
    }

    /// The menu of a game elsewhere, on a right click on `resp`: `more` adds
    /// lines after the first one. `pc`: it is for this other computer.
    pub(super) fn steam_menu_with(&mut self, ctx: &Ctx, resp: &egui::Response, id: AppId, pc: Option<u64>, more: impl FnOnce(&mut Ui)) {
        let lines = |ui: &mut Ui| self.steam_menu_lines(ui, ctx, id, true, false, pc, |ui| {
            more(ui);
            s::menu_line(ui);
        });
        let pick = egui::Popup::context_menu(resp).show(lines).and_then(|r| r.inner);
        self.steam_pick(ctx, id, pick);
    }

    /// The menu of the cog: the same without its first line, for the computer
    /// that the main button is for. Its right edge is under that of the button.
    pub(super) fn steam_cog_menu(&mut self, ctx: &Ctx, cog: &egui::Response, id: AppId) {
        let menu = egui::Popup::menu(cog).align(egui::RectAlign::BOTTOM_END).gap(0.0);
        let pc = self.steam_pc_of(id);
        let pick = menu.show(|ui| self.steam_menu_lines(ui, ctx, id, false, false, pc, |_| {})).and_then(|r| r.inner);
        self.steam_pick(ctx, id, pick);
    }

    fn steam_pick(&mut self, ctx: &Ctx, id: AppId, pick: Option<Pick>) {
        match pick {
            Some(Pick::Act(act)) => self.menu_request = Some((id, act)),
            Some(Pick::Route(route)) => self.set_game_launch_route(id, route),
            Some(Pick::Dismiss) => self.steam.home.saved.dismissed.push(id),
            Some(Pick::CdKeys) => self.steam_ask_keys(ctx, id),
            Some(Pick::GiveUp) => self.steam_ask_to_give_up(id),
            Some(Pick::Far(pc, ask)) => self.steam_ask_pc(ctx, pc, ask, id),
            None => {}
        }
    }

    /// The menu of several games at once. Each line is for those it fits.
    pub(super) fn steam_several_menu(&mut self, ctx: &mut Ctx, resp: &egui::Response, games: &[AppId]) {
        // The games are looked at only while the menu is open: there can be thousands.
        let lines = |ui: &mut Ui| {
            let all = Several::of(self, ctx, games);
            self.steam_several_lines(ui, &all).map(|what| (all, what))
        };
        let pick = egui::Popup::context_menu(resp).show(lines).and_then(|r| r.inner);
        if let Some((all, what)) = pick {
            self.steam_for_several(ctx, all, what);
        }
    }

    fn steam_several_lines(&self, ui: &mut Ui, all: &Several) -> Option<ForAll> {
        let pick = Cell::new(None);
        let line = |ui: &mut Ui, label: &str, what: ForAll| {
            if s::menu_item(ui, label).clicked() {
                pick.set(Some(what));
                ui.close();
            }
        };
        ui.spacing_mut().item_spacing.y = 0.0;
        let main = all.install.len() + all.update.len() + all.resume.len();
        if main > 0 {
            let label = if all.update.len() == main { t!("Update selected") } else if all.resume.len() == main { t!("Resume selected") } else { t!("Install selected") };
            line(ui, label, ForAll::Main);
        }
        if all.steam.iter().any(|id| self.favorites.contains(id)) {
            line(ui, t!("Remove selected from Favorites"), ForAll::Favorite(false));
        }
        if all.steam.iter().any(|id| !self.favorites.contains(id)) {
            line(ui, t!("Add selected to Favorites"), ForAll::Favorite(true));
        }
        if !self.hide_collections && !all.steam.is_empty() {
            s::submenu(ui, t!("Add selected to"), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, c) in self.collections.iter().enumerate() {
                    ui.add_enabled_ui(all.steam.iter().any(|id| !c.games.contains(id)), |ui| line(ui, &c.name, ForAll::Put(i)));
                }
                if !self.collections.is_empty() {
                    s::menu_line(ui);
                }
                line(ui, &format!("+  {}", t!("New collection…|steam")), ForAll::NewCollection);
            });
            let has = |c: &Collection| all.steam.iter().any(|id| c.games.contains(id));
            if self.collections.iter().any(has) {
                s::submenu(ui, t!("Remove selected from"), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, c) in self.collections.iter().enumerate().filter(|(_, c)| has(c)) {
                        line(ui, &c.name, ForAll::Take(i));
                    }
                });
            }
        }
        s::submenu(ui, t!("Manage|steam"), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if all.steam.iter().any(|id| self.hidden.contains(id)) {
                line(ui, t!("Remove selected from Hidden"), ForAll::Hide(false));
            }
            if !all.here.is_empty() {
                line(ui, t!("Add Desktop Shortcuts"), ForAll::Shortcuts);
            }
            if all.steam.iter().any(|id| !self.hidden.contains(id)) {
                line(ui, t!("Hide selected games"), ForAll::Hide(true));
            }
            if let Some(private) = all.private {
                let label = if private { t!("Unmark as Private|several") } else { t!("Mark as Private|several") };
                if all.by_hand.is_empty() {
                    line(ui, label, ForAll::Private(!private));
                } else {
                    let label = format!("{label} {}", t!("(Steam games only)"));
                    ui.add_enabled_ui(false, |ui| s::menu_item(ui, &label));
                }
            }
            if !all.by_hand.is_empty() {
                line(ui, t!("Remove selected non-Steam games from your library"), ForAll::RemoveByHand);
            }
            if !all.here.is_empty() {
                s::menu_line(ui);
                line(ui, t!("Uninstall selected"), ForAll::Uninstall);
            }
        });
        pick.get()
    }

    fn steam_for_several(&mut self, ctx: &mut Ctx, all: Several, what: ForAll) {
        match what {
            ForAll::Main => {
                for id in all.update.iter().chain(&all.resume) {
                    self.run_main_action(ctx, *id);
                }
                if let Some((first, more)) = all.install.split_first() {
                    self.install_dialog = Some(InstallDialog { also: more.to_vec(), ..if more.is_empty() { InstallDialog::new(*first, ctx) } else { InstallDialog::unsearched(*first, ctx) } });
                }
            }
            ForAll::Favorite(true) => self.favorites.extend(all.steam),
            ForAll::Favorite(false) => self.favorites.retain(|id| !all.steam.contains(id)),
            ForAll::Put(i) => self.put_into(Some(i), &all.steam, ctx),
            ForAll::Take(i) => {
                if let Some(c) = self.collections.get_mut(i) {
                    all.steam.iter().filter(|id| c.games.contains(id)).copied().collect::<Vec<_>>().into_iter().for_each(|id| c.take(id));
                }
            }
            ForAll::NewCollection => self.naming = Some(Naming { games: all.steam.into_iter().collect(), ..Default::default() }),
            ForAll::Hide(true) => self.hidden.extend(all.steam),
            ForAll::Hide(false) => self.hidden.retain(|id| !all.steam.contains(id)),
            ForAll::Shortcuts => all.here.into_iter().for_each(|id| self.apply_menu(ctx, id, MenuAct::Shortcut)),
            ForAll::Private(on) => {
                let other: Vec<AppId> = all.steam.into_iter().filter(|id| ctx.state.app_private(*id) != Some(on)).collect();
                props::set_all_private(ctx, &other, on);
            }
            ForAll::RemoveByHand => self.steam.side.leaving = all.by_hand,
            ForAll::Uninstall => self.steam.side.uninstalling = all.here,
        }
    }

    /// The lines of the menu, with or without the first one, the main button.
    /// `more` comes after that one. `pc`: they are for this other computer.
    #[allow(clippy::too_many_arguments)]
    fn steam_menu_lines(&mut self, ui: &mut Ui, ctx: &Ctx, id: AppId, main: bool, cover: bool, pc: Option<u64>, more: impl FnOnce(&mut Ui)) -> Option<Pick> {
        if let Some(i) = self.custom_index(id) {
            return custom_lines(ui, &self.custom[i], main, cover).map(Pick::Act);
        }
        let pick = Cell::new(None);
        let line = |ui: &mut Ui, label: &str, act: MenuAct| entry(ui, label, Pick::Act(act), &pick);
        // Dead lines are in a scope of their own, which would add its space.
        ui.spacing_mut().item_spacing.y = 0.0;
        let far = pc.and_then(|pc| self.steam_there(ctx.state, id, pc));
        if main {
            let primary = match far {
                Some(there) => self.steam_far_primary(ctx, id, there),
                None => self.steam_primary(ctx, id),
            };
            if ui.add_enabled_ui(!primary.dead, |ui| s::menu_action(ui, primary.label, primary.look)).inner.clicked() {
                pick.set(Some(if let Press::Far(pc, ask) = primary.press { Pick::Far(pc, ask) } else { Pick::Act(MenuAct::Main) }));
                ui.close();
            }
        }
        more(ui);
        let fav = self.favorites.contains(&id);
        line(ui, if fav { t!("Remove from Favorites|steam") } else { t!("Add to Favorites|steam") }, MenuAct::Favorite);
        if !self.hide_collections {
            s::submenu(ui, t!("Add to|steam"), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, c) in self.collections.iter().enumerate() {
                    ui.add_enabled_ui(!c.games.contains(&id), |ui| line(ui, &c.name, MenuAct::ToggleCollection(i)));
                }
                if !self.collections.is_empty() {
                    s::menu_line(ui);
                }
                line(ui, &format!("+  {}", t!("New collection…|steam")), MenuAct::NewCollection);
            });
            if self.collections.iter().any(|c| c.games.contains(&id)) {
                s::submenu(ui, t!("Remove from|steam"), |ui| {
                    for (i, c) in self.collections.iter().enumerate().filter(|(_, c)| c.games.contains(&id)) {
                        line(ui, &c.name, MenuAct::ToggleCollection(i));
                    }
                });
            }
        }
        s::submenu(ui, t!("Manage|steam"), |ui| self.steam_manage_lines(ui, ctx, id, cover, far, &pick));
        s::menu_line(ui);
        line(ui, t!("Properties…|steam"), MenuAct::Properties);
        pick.get()
    }

    /// The submenu "Manage". Steam has no submenu for the way a game starts:
    /// that one stands after its own entries. `far`: for a game on another computer.
    fn steam_manage_lines(&self, ui: &mut Ui, ctx: &Ctx, id: AppId, cover: bool, far: Option<There>, pick: &Cell<Option<Pick>>) {
        let line = |ui: &mut Ui, label: &str, act: MenuAct| entry(ui, label, Pick::Act(act), pick);
        let installed = ctx.local.games.iter().find(|g| g.app_id == id);
        let hidden = self.hidden.contains(&id);
        if hidden {
            line(ui, t!("Remove from Hidden"), MenuAct::Hide);
        }
        if installed.is_some() && far.is_none() {
            line(ui, t!("Add desktop shortcut|steam"), MenuAct::Shortcut);
        }
        if super::cd_keys::offered(ctx, id) {
            entry(ui, t!("CD keys|menu"), Pick::CdKeys, pick);
        }
        if super::controller_layout::offered() {
            line(ui, t!("Controller layout"), MenuAct::Layout);
        }
        if self.steam.game_menu.suggested {
            entry(ui, t!("Dismiss from Play Next suggestions"), Pick::Dismiss, pick);
        }
        if cover {
            line(ui, artwork(id), MenuAct::Art("capsule"));
        }
        if installed.is_some() {
            line(ui, t!("Browse local files|steam"), MenuAct::Browse);
        }
        if !hidden {
            line(ui, t!("Hide this game|steam"), MenuAct::Hide);
        }
        if let Some(private) = ctx.state.app_private(id) {
            line(ui, if private { t!("Unmark as Private") } else { t!("Mark as Private") }, MenuAct::Private(!private));
        }
        if super::give_up::offered(ctx.state, id) != model::Removal::No {
            entry(ui, t!("Remove from account"), Pick::GiveUp, pick);
        }
        if let Some((pc, app)) = far {
            if app.is_some_and(|app| app.installed && !app.uninstalling) {
                s::menu_line(ui);
                entry(ui, t!("Uninstall|steam"), Pick::Far(pc.id, Ask::Uninstall(id)), pick);
            }
            return;
        }
        let Some(game) = installed else { return };
        line(ui, t!("Back up game files…|steam"), MenuAct::Backup);
        #[cfg(windows)]
        let _ = game;
        #[cfg(not(windows))]
        if local::compat::prefix_dir(&game.install_dir, id).is_some() {
            line(ui, t!("Browse Proton prefix"), MenuAct::BrowsePrefix);
        }
        s::submenu(ui, t!("Launch route"), |ui| {
            let now = self.games.get(&id).map_or(client::LaunchRoute::Auto, |s| s.launch_route);
            for (route, label) in [
                (client::LaunchRoute::Auto, t!("Auto")),
                (client::LaunchRoute::OfficialSteam, t!("Official Steam client")),
                (client::LaunchRoute::WindowlessHost, t!("Windowless Steam host")),
            ] {
                if s::menu_check(ui, label, now == route).clicked() {
                    pick.set(Some(Pick::Route(route)));
                    ui.close();
                }
            }
        });
        s::menu_line(ui);
        line(ui, t!("Uninstall|steam"), MenuAct::Uninstall);
    }
}

/// A line of the menu that leads to `what`.
fn entry(ui: &mut Ui, label: &str, what: Pick, pick: &Cell<Option<Pick>>) {
    if s::menu_item(ui, label).clicked() {
        pick.set(Some(what));
        ui.close();
    }
}

/// The entry of a cover for a picture of the player's own.
fn artwork(id: AppId) -> &'static str {
    if props::custom_art(id, "capsule").is_some() { t!("Clear custom artwork") } else { t!("Set custom artwork") }
}

/// The lines for a non-Steam game. It has no favorites and no collections in Aurora.
fn custom_lines(ui: &mut Ui, g: &CustomGame, main: bool, cover: bool) -> Option<MenuAct> {
    let pick = Cell::new(None);
    let line = |ui: &mut Ui, label: &str, act: MenuAct| {
        if s::menu_item(ui, label).clicked() {
            pick.set(Some(act));
            ui.close();
        }
    };
    if main && s::menu_action(ui, t!("Play"), s::Action::Play).clicked() {
        pick.set(Some(MenuAct::Main));
        ui.close();
    }
    s::submenu(ui, t!("Manage|steam"), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if cover {
            line(ui, artwork(g.id), MenuAct::Art("capsule"));
        }
        line(ui, t!("Browse local files|steam"), MenuAct::Browse);
        let private = format!("{} {}", t!("Mark as Private"), t!("(Steam games only)"));
        ui.add_enabled_ui(false, |ui| s::menu_item(ui, &private));
        line(ui, t!("Remove non-Steam game from your library"), MenuAct::Uninstall);
        #[cfg(not(windows))]
        if client::non_steam_compat_data(&g.exe, g.steam_app_id).is_some() {
            line(ui, t!("Browse Proton prefix"), MenuAct::BrowsePrefix);
        }
    });
    s::menu_line(ui);
    line(ui, t!("Properties…|steam"), MenuAct::Properties);
    pick.get()
}

/// The menu of a non-Steam game, on a right click on `resp`: the entry that
/// was picked, if any.
pub(crate) fn custom_menu(_t: &Theme, _ctx: &Ctx, resp: &egui::Response, game: &CustomGame) -> Option<Option<MenuAct>> {
    let cover = resp.rect.height() > COVER;
    Some(egui::Popup::context_menu(resp).show(|ui| custom_lines(ui, game, true, cover)).and_then(|r| r.inner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::library::steam::game::tests::{painted, steam, texts};
    use crate::builtin::library::themed_library_tests::with_ctx;
    use egui::{Pos2, Vec2};

    fn lines(library: &mut Library, installed: &[AppId], mut add: impl FnMut(&mut Library, &mut Ui, &Ctx)) -> Vec<String> {
        let shapes = with_ctx(&steam(), installed, |cx| painted(|ui| add(library, ui, cx)));
        texts(&shapes).into_iter().map(|t| t.0).collect()
    }

    fn menu(library: &mut Library, installed: &[AppId], id: AppId, main: bool) -> Vec<String> {
        lines(library, installed, |l, ui, cx| {
            l.steam_menu_lines(ui, cx, id, main, false, None, |_| {});
        })
    }

    fn manage(library: &mut Library, installed: &[AppId], cover: bool) -> Vec<String> {
        lines(library, installed, |l, ui, cx| l.steam_manage_lines(ui, cx, 620, cover, None, &Cell::new(None)))
    }

    #[test]
    fn entries_stand_in_steams_order() {
        let mut library = Library::default();
        assert_eq!(menu(&mut library, &[620], 620, true), ["PLAY", "Add to Favorites", "Add to", "Manage", "Properties…"]);
        assert_eq!(menu(&mut library, &[620], 620, false), ["Add to Favorites", "Add to", "Manage", "Properties…"], "the cog");
        library.favorites.insert(620);
        library.collections.push(Collection { name: "Co-op".into(), games: [620].into(), steam_id: None, ..Default::default() });
        assert_eq!(menu(&mut library, &[], 620, false), ["Remove from Favorites", "Add to", "Remove from", "Manage", "Properties…"]);

        // "Mark as Private" needs Steam's answer, which is not there.
        let installed = ["Add desktop shortcut", "Browse local files", "Hide this game", "Back up game files…", "Launch route", "Uninstall"];
        assert_eq!(manage(&mut library, &[620], false), installed);
        assert_eq!(manage(&mut library, &[], true), ["Set custom artwork", "Hide this game"]);
        let connected = |on: bool| super::super::controller_layout::CONNECTED.set(on.then_some(client::PadParts::ALL));
        connected(true);
        assert_eq!(manage(&mut library, &[], true), ["Controller layout", "Set custom artwork", "Hide this game"]);
        connected(false);
        library.hidden.insert(620);
        assert_eq!(manage(&mut library, &[], false), ["Remove from Hidden"]);
    }

    #[test]
    fn a_free_game_can_be_taken_off_the_account_before_its_files_are_backed_up() {
        let mut bench = super::super::bench::Bench::new(&[(1, 0, 0), (2, 0, 0)], 2);
        bench.state.apps.as_mut().unwrap().get_mut(&1).unwrap().removal = model::Removal::Free;
        let mut lines = |id| bench.with(|l, cx| texts(&painted(|ui| l.steam_manage_lines(ui, cx, id, false, None, &Cell::new(None)))).into_iter().map(|t| t.0).collect::<Vec<_>>());
        assert_eq!(lines(1)[2..5], ["Hide this game", "Remove from account", "Back up game files…"]);
        assert!(!lines(2).contains(&"Remove from account".to_owned()), "a bought one");
    }

    #[test]
    fn several_games_have_a_menu_of_their_own() {
        let mut library = Library::default();
        library.custom = vec![CustomGame { name: "Tool".into(), exe: "/bin/tool".into(), id: CUSTOM_ID_BIT | 7, ..Default::default() }];
        library.collections.push(Collection { name: "Co-op".into(), games: [620].into(), ..Default::default() });
        library.favorites = [620].into();
        let games = [620, 440, CUSTOM_ID_BIT | 7];
        let shown = lines(&mut library, &[620], |l, ui, cx| {
            let all = Several::of(l, cx, &games);
            assert_eq!((all.here.as_slice(), all.by_hand.as_slice(), all.steam.len()), (&[620][..], &[CUSTOM_ID_BIT | 7][..], 2));
            l.steam_several_lines(ui, &all);
        });
        let wanted = ["Remove selected from Favorites", "Add selected to Favorites", "Add selected to", "Remove selected from", "Manage"];
        assert_eq!(shown[shown.len() - 5..], wanted, "{shown:?}");

        let mut apply = |library: &mut Library, what| with_ctx(&steam(), &[620], |cx| {
            let all = Several::of(library, cx, &games);
            library.steam_for_several(cx, all, what);
        });
        apply(&mut library, ForAll::Favorite(true));
        assert_eq!(library.favorites, [440, 620].into(), "not the one that was added by hand");
        apply(&mut library, ForAll::Put(0));
        assert_eq!(library.collections[0].games, [440, 620].into());
        apply(&mut library, ForAll::Take(0));
        assert!(library.collections[0].games.is_empty());
        apply(&mut library, ForAll::Hide(true));
        assert_eq!(library.hidden, [440, 620].into());
        apply(&mut library, ForAll::Hide(false));
        apply(&mut library, ForAll::Favorite(false));
        assert!(library.hidden.is_empty() && library.favorites.is_empty());
        apply(&mut library, ForAll::NewCollection);
        assert_eq!(library.naming.as_ref().unwrap().games, [440, 620].into());
        apply(&mut library, ForAll::Uninstall);
        assert_eq!(library.steam.side.uninstalling, [620], "asked first, and only for what is installed");
        apply(&mut library, ForAll::RemoveByHand);
        assert_eq!((library.steam.side.leaving.as_slice(), library.custom.len()), (&[CUSTOM_ID_BIT | 7][..], 1));
    }

    #[test]
    fn the_menu_stays_with_its_game_when_the_list_moves() {
        let theme = steam();
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        theme.apply(&egui);
        let mut library = Library::default();
        let mut time = 0.0;
        // Rows of 30 points that are known by their place, as in the small mode.
        let mut frame = |games: &[AppId], events| {
            time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))), time: Some(time), events, ..Default::default() };
            with_ctx(&theme, &[], |cx| {
                let mut out = egui.run_ui(input, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for id in games {
                        let row = ui.allocate_exact_size(vec2(300.0, 30.0), Sense::click()).1;
                        library.steam_game_menu(&theme, cx, &row, *id, false, false);
                    }
                });
                out.textures_delta.clear();
            });
            library.menu_request.take().map(|(id, _)| id)
        };
        let click = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let row = pos2(60.0, 45.0);
        frame(&[100, 200, 300], vec![egui::Event::PointerMoved(row)]);
        frame(&[100, 200, 300], vec![click(row, egui::PointerButton::Secondary, true)]);
        frame(&[100, 200, 300], vec![click(row, egui::PointerButton::Secondary, false)]);
        let now = [50, 100, 200, 300];
        let entry = row + vec2(30.0, 49.0);
        for events in [vec![], vec![], vec![egui::Event::PointerMoved(entry)], vec![], vec![click(entry, egui::PointerButton::Primary, true)]] {
            frame(&now, events);
        }
        assert_eq!(frame(&now, vec![click(entry, egui::PointerButton::Primary, false)]), Some(200));
    }

    #[test]
    fn a_non_steam_game_starts_and_has_its_own_entries() {
        let mut library = Library { custom: vec![CustomGame { name: "Tool".into(), exe: "/bin/tool".into(), id: CUSTOM_ID_BIT | 7, ..Default::default() }], ..Default::default() };
        assert_eq!(menu(&mut library, &[], CUSTOM_ID_BIT | 7, true), ["PLAY", "Manage", "Properties…"]);
    }
}
