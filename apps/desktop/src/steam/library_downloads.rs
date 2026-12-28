//! What the downloads page needs of the library: the games that wait for an
//! update, and the picture, the button, the menu and the patch notes of a game.

use super::game::main_button;
use super::*;
use crate::steam::cover::{self, Cover, Facts};
use egui::Role;
use store::events::EventKind;

/// A game with a newer build that is not in the queue.
pub(crate) struct WaitingUpdate {
    pub id: AppId,
    pub name: String,
    /// 0 with the others, 1 at its next start, 2 before the others.
    pub rule: u8,
    /// What the update has fetched and what it fetches in all, where Steam has
    /// worked it out.
    pub size: Option<(u64, u64)>,
    /// It is downloaded without being asked for, as soon as updates may run.
    pub by_itself: bool,
    /// Not before this time, in seconds since 1970: Steam has planned it so.
    pub at: Option<u64>,
    /// Only the official client can fetch it.
    pub private: bool,
}

impl Library {
    /// The games that wait for an update, by name.
    pub(crate) fn steam_updates(&mut self, ctx: &Ctx) -> Vec<WaitingUpdate> {
        let mut newer: BTreeSet<AppId> = self.games_needing_update(ctx).into_iter().map(|g| g.0).collect();
        newer.extend(ctx.local.games.iter().filter(|g| self.outdated(ctx, g)).map(|g| g.app_id));
        let due = |g: &&InstalledGame| {
            let begun = matches!(g.state, model::InstallState::UpdateRequired | model::InstallState::Downloading);
            (begun || newer.contains(&g.app_id)) && matches!(setup_state(ctx, g.app_id, true), Setup::Installed)
        };
        // An update that has begun, but now waits for its hours or for the player.
        let waits = |id: AppId| ctx.state.download_requests.iter().any(|r| r.app_id == id && r.waits);
        let tools = old_tools(ctx).filter(|t| matches!(setup_state(ctx, t.app_id, true), Setup::Installed));
        let mut list: Vec<WaitingUpdate> = ctx.local.games.iter().filter(due).chain(tools).map(|g| WaitingUpdate {
            id: g.app_id,
            name: ctx.state.app_name(g.app_id).unwrap_or(&g.name).to_owned(),
            rule: self.update_rule(g.app_id),
            size: ctx.state.download_requests.iter().find(|r| r.app_id == g.app_id).map(|r| r.fetched).filter(|f| f.1 > 0).or_else(|| local::manage::pending_update(g)),
            at: self.planned(g),
            by_itself: self.update_rule(g.app_id) != 1 && (waits(g.app_id) || g.state == model::InstallState::UpdateRequired && self.updates_by_itself(ctx, g.app_id)),
            private: self.private_version(ctx, g.app_id).is_some(),
        }).collect();
        list.sort_by(|a, b| model::cmp_ignore_case(&a.name, &b.name));
        list
    }

    /// Whether the time for which Steam has planned an update has come.
    pub(crate) fn steam_planned_due(&self) -> bool {
        self.next_planned.is_some_and(|at| at <= unix_now())
    }

    /// Leave an update that waits for its time to the player.
    pub(crate) fn steam_leave_out(&mut self, id: AppId) {
        self.auto_queued.insert(id);
    }

    /// Download the update of an installed game. For another one the player is
    /// asked where to install it; `now`: it then goes before the others.
    /// Returns whether it is in the queue already.
    pub(crate) fn steam_fetch(&mut self, ctx: &mut Ctx, id: AppId, now: bool) -> bool {
        let library = ctx.local.installed(id).map(|g| g.library.clone());
        let there = library.is_some();
        if there {
            self.queue_install(ctx, id, library);
        } else {
            self.install_dialog = Some(InstallDialog { now, ..InstallDialog::new(id, ctx) });
        }
        there
    }

    /// Start a game whose download has just ended. False while the library
    /// does not know yet that it is installed.
    pub(crate) fn steam_start(&mut self, ctx: &mut Ctx, id: AppId) -> bool {
        let there = ctx.local.games.iter().any(|g| g.app_id == id && g.state == model::InstallState::Installed);
        if there {
            self.apply_menu(ctx, id, MenuAct::Play);
        }
        there
    }

    /// The wide picture of a game with the card beside it. A click opens the page of the game.
    pub(crate) fn steam_download_picture(&mut self, ui: &mut Ui, ctx: &mut Ctx, rect: Rect, id: AppId, name: &str) -> egui::Response {
        let resp = ui.interact(rect, ui.scope_id().with(("download-picture", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, name));
        let header = art::header(id);
        if !w::paint_cover(ui, rect, &header, CornerRadius::ZERO) {
            ui.painter().rect_filled(rect, 0.0, ui::steam_style::MENU);
        }
        ui::steam_style::focus(ui, &resp, rect, 0.0);
        if resp.clicked() {
            ctx.navigate("library", Some(id.to_string()));
        }
        let picture = props::capsule_for(id, &ctx.local.steam_root, ctx.state.steam_id, &ctx.local.accounts);
        let c = Cover { id, name, picture: &picture, ..Default::default() };
        // The whole library is gone through for this one game, but only while its card is up.
        let mut known = None;
        cover::card(&resp, &c, false, || {
            let game = known.insert(self.steam_stock(ctx).into_iter().find(|g| g.id == id));
            game.as_ref().map_or(Facts::default(), |g| g.facts(None))
        });
        resp
    }

    /// The main button of a game at the right end of its row.
    pub(crate) fn steam_download_play(&mut self, ui: &mut Ui, ctx: &mut Ctx, row: Rect, id: AppId) {
        let primary = self.steam_primary(ctx, id);
        if ui.push_id(id, |ui| main_button(ui, row, &primary, false)).inner.clicked() {
            self.steam_press(ctx, id);
        }
    }

    /// The menu of a game with `more` lines after its first one. `pc`: the
    /// other computer whose downloads the page shows.
    pub(crate) fn steam_download_menu(&mut self, ctx: &mut Ctx, resp: &egui::Response, id: AppId, pc: Option<u64>, more: impl FnOnce(&mut Ui)) {
        self.steam_menu_with(ctx, resp, id, pc, more);
        // The page that takes the choices of the menus is not open here.
        if let Some((id, act)) = self.menu_request.take() {
            self.apply_menu(ctx, id, act);
        }
    }

    /// The newest post about an update of the game after `since`, by its place
    /// in the list. `None` also while the posts are loading.
    pub(crate) fn steam_patch_notes(&mut self, id: AppId, since: u64) -> Option<usize> {
        let update = |k| matches!(k, EventKind::SmallUpdate | EventKind::Update | EventKind::MajorUpdate);
        self.events(id)?.iter().position(|e| update(e.kind) && e.time > since)
    }

    pub(crate) fn steam_read_notes(&mut self, id: AppId, index: usize) {
        self.reader = Some(Reader { app: id, index });
    }
}

#[cfg(test)]
mod tests {
    use super::super::bench::Bench;
    use super::*;

    #[test]
    fn updates_wait_by_the_choice_for_each_game() {
        let mut bench = Bench::new(&[(4, 0, 0), (2, 0, 0), (3, 0, 0), (1, 0, 0)], 4);
        for game in &mut bench.local.games {
            if game.app_id != 1 {
                game.state = model::InstallState::UpdateRequired;
            }
        }
        bench.library.games.entry(2).or_default().auto_update = 1;
        bench.library.games.entry(3).or_default().auto_update = 2;
        let list = |bench: &mut Bench| bench.with(|library, ctx| library.steam_updates(ctx).iter().map(|u| (u.id, u.rule, u.by_itself)).collect::<Vec<_>>());
        assert_eq!(list(&mut bench), [(2, 1, false), (3, 2, true), (4, 0, true)], "by name, without the game that is up to date");
        bench.library.steam_leave_out(4);
        assert_eq!(list(&mut bench)[2], (4, 0, false));

        // Not twice, and a game that is not here asks where to go.
        assert!(bench.with(|library, ctx| library.steam_fetch(ctx, 3, true)));
        assert!(matches!(&bench.sent[..], [Command::Install(r)] if r.app_id == 3 && !r.auto));
        // With automatic updates off each of them waits for its start.
        let flags = crate::builtin::settings::SharedFlags::default();
        flags.lock().unwrap().auto_updates = false;
        bench.library.flags = Some(flags);
        assert_eq!(list(&mut bench).iter().map(|u| u.1).collect::<Vec<_>>(), [1, 2, 1]);
        bench.library.games.entry(4).or_default().auto_update = 3;
        assert_eq!(list(&mut bench)[2].1, 0, "its own choice counts");
        // The one before the others first, and not the one that waits.
        bench.library.auto_queued.clear();
        bench.sent.clear();
        bench.with(|library, ctx| library.auto_update(ctx));
        let queued = bench.sent.drain(..).filter_map(|c| if let Command::Install(r) = c { Some((r.app_id, r.auto)) } else { None });
        assert_eq!(queued.collect::<Vec<_>>(), [(3, true), (4, true)]);

        bench.local.games.clear();
        assert!(!bench.with(|library, ctx| library.steam_fetch(ctx, 3, true)));
        assert!(bench.sent.is_empty() && bench.library.install_dialog.as_ref().is_some_and(|d| d.now));
    }

    /// An invented library with an update for each of the games.
    fn outdated(name: &str, bench: &mut Bench) -> PathBuf {
        let top = std::env::temp_dir().join(format!("sir-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("steamapps")).unwrap();
        for game in &mut bench.local.games {
            (game.state, game.library) = (model::InstallState::UpdateRequired, top.clone());
        }
        bench.library.flags = Some(crate::builtin::settings::SharedFlags::default());
        bench.library.flags.as_ref().unwrap().lock().unwrap().auto_updates = true;
        top
    }

    /// The updates that are asked for without the player.
    fn by_themselves(bench: &mut Bench) -> Vec<AppId> {
        bench.with(|library, ctx| library.auto_update(ctx));
        bench.sent.drain(..).filter_map(|c| if let Command::Install(r) = c { r.auto.then_some(r.app_id) } else { None }).collect()
    }

    #[test]
    fn a_game_that_runs_is_updated_after_it() {
        let mut bench = Bench::new(&[(2, 0, 0), (3, 0, 0)], 2);
        outdated("runs", &mut bench);
        bench.state.apply(&client::Event::GameStarted { app_id: 2 });
        assert_eq!(by_themselves(&mut bench), [3]);
        // One that was in the queue before doesn't take the place of its button.
        let queue = |ids: &[AppId]| client::Event::DownloadQueue(ids.iter().map(|id| client::download::InstallRequest { app_id: *id, auto: true, ..Default::default() }).collect());
        bench.state.apply(&queue(&[2, 3]));
        assert_eq!([2, 3].map(|id| bench.with(|library, ctx| library.main_action(ctx, id))), [MainAction::Running, MainAction::Queued]);
        bench.state.apply(&queue(&[]));
        bench.state.apply(&client::Event::GameStopped { app_id: 2 });
        assert_eq!(by_themselves(&mut bench), [2]);
    }

    #[test]
    fn an_update_that_waits_follows_the_choice_for_its_game() {
        let mut bench = Bench::new(&[(2, 0, 0), (3, 0, 0), (4, 0, 0)], 3);
        outdated("choice", &mut bench);
        bench.state.apply(&client::Event::DownloadQueue([2, 3].map(|app_id| client::download::InstallRequest { app_id, auto: true, waits: true, fetched: (3, 4), ..Default::default() }).into()));
        let list = |bench: &mut Bench| bench.with(|library, ctx| library.steam_updates(ctx).iter().map(|u| (u.id, u.rule, u.by_itself, u.size)).collect::<Vec<_>>());
        assert_eq!(list(&mut bench), [(2, 0, true, Some((3, 4))), (3, 0, true, Some((3, 4))), (4, 0, true, None)]);
        // Game 2 waits for its start from now on, and then all but game 3 do.
        bench.library.games.entry(2).or_default().auto_update = 1;
        assert_eq!(list(&mut bench)[0], (2, 1, false, Some((3, 4))));
        bench.library.games.entry(3).or_default().auto_update = 3;
        bench.library.games.entry(4).or_default().background = 1;
        bench.library.flags.as_ref().unwrap().lock().unwrap().auto_updates = false;
        assert_eq!(list(&mut bench).iter().map(|u| (u.0, u.2)).collect::<Vec<_>>(), [(2, false), (3, true), (4, false)]);
        assert_eq!(bench.library.own_rules(), ([(2, false), (3, true)].into(), [(4, true)].into()));
        // Its files are of two builds: Play goes on with the update.
        bench.with(|library, ctx| library.apply_menu(ctx, 2, MenuAct::Play));
        assert!(matches!(&bench.sent.drain(..).collect::<Vec<_>>()[..], [Command::Install(r)] if r.app_id == 2 && !r.auto));
        bench.with(|library, ctx| library.apply_menu(ctx, 4, MenuAct::Play));
        assert!(matches!(&bench.sent[..], [Command::Launch { app_id: 4, .. }]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tool_is_updated_like_a_game() {
        const PROTON: AppId = 1493710;
        let mut bench = Bench::new(&[(2, 0, 0)], 0);
        let top = outdated("tool", &mut bench);
        let write = |at: u64| {
            let record = format!(r#""AppState" {{ "appid" "{PROTON}" "name" "Proton Experimental" "installdir" "Proton - Experimental" "StateFlags" "6" "buildid" "5" "BytesToDownload" "9" "ScheduledAutoUpdate" "{at}" }}"#);
            std::fs::write(top.join(format!("steamapps/appmanifest_{PROTON}.acf")), record).unwrap();
        };
        let far = unix_now() + 9 * 86_400;
        write(far);
        (bench.local.steam_root, bench.local.tools) = (top.clone(), local::installed_tools(std::slice::from_ref(&top)));
        let list = bench.with(|library, ctx| library.steam_updates(ctx).into_iter().map(|u| (u.id, u.name, u.size, u.by_itself, u.at)).collect::<Vec<_>>());
        assert_eq!(list, [(PROTON, "Proton Experimental".into(), Some((0, 9)), true, Some(far))]);
        assert!(by_themselves(&mut bench).is_empty() && bench.library.next_planned == Some(far));
        // The button in its row, and that of its page.
        assert!(bench.with(|library, ctx| library.main_action(ctx, PROTON) == MainAction::Update && library.steam_fetch(ctx, PROTON, true)));
        assert!(matches!(&bench.sent.drain(..).collect::<Vec<_>>()[..], [Command::Install(r)] if r.app_id == PROTON && !r.auto && r.library == top && r.language == "english"));
        // The time comes. One for which Aurora knows an older build only is left alone.
        write(unix_now() - 1);
        let branch = |build_id| vec![model::Branch { name: "public".into(), build_id, ..Default::default() }];
        let proton = |build_id| model::OwnedApp { app_id: PROTON, name: "Proton Experimental".into(), kind: "tool".into(), branches: branch(build_id), ..Default::default() };
        bench.state.apps.as_mut().unwrap().insert(PROTON, proton(4));
        assert!(by_themselves(&mut bench).is_empty());
        bench.state.apps.as_mut().unwrap().insert(PROTON, proton(6));
        assert_eq!(by_themselves(&mut bench), [PROTON]);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn an_update_is_left_until_the_time_that_steam_has_planned() {
        let mut bench = Bench::new(&[(2, 0, 0), (3, 0, 0), (4, 0, 0)], 3);
        let top = outdated("planned", &mut bench);
        let plan = |id: AppId, at: u64| std::fs::write(top.join(format!("steamapps/appmanifest_{id}.acf")), format!(r#""AppState" {{ "ScheduledAutoUpdate" "{at}" }}"#)).unwrap();
        let far = unix_now() + 9 * 86_400;
        (plan(2, far), plan(3, far + 60), plan(4, 1_700_000_000));
        bench.library.games.entry(3).or_default().auto_update = 2;
        let list = bench.with(|library, ctx| library.steam_updates(ctx).iter().map(|u| (u.id, u.at)).collect::<Vec<_>>());
        assert_eq!(list, [(2, Some(far)), (3, None), (4, None)], "high priority doesn't wait, and the time of game 4 has come");
        assert_eq!(by_themselves(&mut bench), [3, 4]);
        assert!(bench.library.next_planned == Some(far) && !bench.library.steam_planned_due());
        // By hand at any time.
        assert!(bench.with(|library, ctx| library.steam_fetch(ctx, 2, false)));
        assert!(matches!(&bench.sent.drain(..).collect::<Vec<_>>()[..], [Command::Install(r)] if r.app_id == 2 && !r.auto));
        // The time comes.
        plan(2, 1_700_000_000);
        bench.library.next_planned = Some(unix_now());
        assert!(bench.library.steam_planned_due());
        assert_eq!(by_themselves(&mut bench), [2]);
        assert!(!bench.library.steam_planned_due());
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_game_starts_once_it_is_installed() {
        let mut bench = Bench::new(&[(1, 0, 0)], 1);
        bench.local.games[0].state = model::InstallState::Downloading;
        assert!(!bench.with(|library, ctx| library.steam_start(ctx, 1)));
        assert!(bench.sent.is_empty());
        bench.local.games[0].state = model::InstallState::Installed;
        assert!(bench.with(|library, ctx| library.steam_start(ctx, 1)));
    }
}
