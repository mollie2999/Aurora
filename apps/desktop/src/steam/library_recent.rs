//! The installed games played last, for the menu of the tray icon.

use super::*;
use std::time::{Duration, Instant};

/// How long the menu goes with the same list when nothing is heard of a change.
///
/// shortcut: a game that was just hidden, or whose disk is gone, stays that
/// long. The look at the folders happens here, so one that hangs would hold up
/// the window; move it to a thread if that is ever seen.
const KEPT: Duration = Duration::from_secs(5);

/// What this view remembers between frames.
#[derive(Default)]
pub(super) struct State {
    /// Games started since the app did, and when (the account's play history
    /// is only read at sign-in).
    started: HashMap<AppId, u64>,
    /// The games marked as private, from the last time that Steam told.
    /// `None`: it never did, so any of them may be.
    private: Option<HashSet<AppId>>,
    listed: Option<(Instant, Vec<(AppId, String)>)>,
}

impl State {
    pub(super) fn on_event(&mut self, event: &client::Event) {
        use client::Event::{Apps, GameStarted, LoggedIn, PlayerGames, PrivateApps, PrivateAppsChanging};
        match event {
            LoggedIn { steam_id, .. } => self.private = client::offline::private_apps(*steam_id).map(HashSet::from_iter),
            PrivateApps(Some(list)) => self.private = Some(list.iter().copied().collect()),
            // Steam can still refuse. It sends its list then, or nothing.
            PrivateAppsChanging { app_ids, private: true } => {
                if let Some(private) = &mut self.private {
                    private.extend(app_ids);
                }
            }
            GameStarted { app_id } => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                self.started.insert(*app_id, now);
            }
            Apps(_) | PlayerGames { .. } => {}
            _ => return,
        }
        self.listed = None;
    }
}

/// The games that were ever played, newest first. Only the official client
/// writes when a game was last played on this PC, so the account's history
/// and the games started just now count too.
fn last_played_first<'a>(games: &'a [InstalledGame], account: &[model::PlayerGame], started: &HashMap<AppId, u64>) -> Vec<&'a InstalledGame> {
    let account: HashMap<AppId, u64> = account.iter().filter_map(|g| Some((g.app_id, g.last_played?))).collect();
    let mut played: Vec<_> = games.iter().filter_map(|g| Some((g.last_played.max(account.get(&g.app_id).copied()).max(started.get(&g.app_id).copied())?, g))).collect();
    played.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    played.into_iter().map(|(_, g)| g).collect()
}

impl Library {
    /// The installed games played last, newest first, with their names. Not
    /// the hidden and the private ones, nor those whose files are gone. Asked
    /// for on every frame, and worked out again only from time to time.
    pub(crate) fn recent_installed(&mut self, ctx: &Ctx, count: usize) -> Vec<(AppId, String)> {
        if let Some((_, list)) = self.steam.recent.listed.as_ref().filter(|(at, _)| at.elapsed() < KEPT) {
            return list.clone();
        }
        let State { started, private, .. } = &self.steam.recent;
        let account = ctx.state.player_games.get(&ctx.state.steam_id).and_then(|r| r.as_ref().ok());
        let public = |id| private.as_ref().is_some_and(|private| !private.contains(&id));
        let list: Vec<_> = last_played_first(&ctx.local.games, account.map_or(&[], |l| l.as_slice()), started)
            .into_iter()
            .filter(|g| !self.hidden.contains(&g.app_id) && public(g.app_id) && g.install_dir.is_dir())
            .take(count)
            .map(|g| (g.app_id, g.name.clone()))
            .collect();
        self.steam.recent.listed = Some((Instant::now(), list.clone()));
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::library::steam::bench::Bench;

    #[test]
    fn the_newest_of_every_source_counts() {
        let game = |app_id, last_played| InstalledGame { app_id, name: String::new(), install_dir: Default::default(), library: Default::default(), size_on_disk: 0, last_updated: None, last_update_bytes: None, last_played, playtime_minutes: None, state: model::InstallState::Installed };
        let account = |app_id, last_played| model::PlayerGame { app_id, name: String::new(), playtime_minutes: 0, playtime_2weeks: 0, last_played, icon: None };
        let games = [game(1, Some(50)), game(2, Some(10)), game(3, None), game(4, None), game(5, Some(20))];
        // 2 was played on another PC since, 3 just now, 4 never.
        let order = last_played_first(&games, &[account(2, Some(80)), account(5, Some(5)), account(4, None), account(9, Some(99))], &HashMap::from([(3, 100)]));
        assert_eq!(order.iter().map(|g| g.app_id).collect::<Vec<_>>(), [3, 2, 1, 5]);
    }

    #[test]
    fn only_games_that_can_be_shown_and_played_are_offered() {
        use client::Event::{Apps, GameStarted, LoggedIn, PlayNext, PrivateApps, PrivateAppsChanging};
        let mut bench = Bench::new(&[(1, 0, 10), (2, 0, 20), (3, 0, 30), (4, 0, 40), (5, 0, 50), (6, 0, 60), (7, 0, 70)], 6);
        bench.local.games.iter_mut().filter(|g| g.app_id != 6).for_each(|g| g.install_dir = std::env::temp_dir());
        bench.library.hidden.insert(5);
        let after = |bench: &mut Bench, event| {
            bench.library.steam.on_event(&event);
            bench.with(|library, ctx| library.recent_installed(ctx, 4)).into_iter().map(|g| g.0).collect::<Vec<_>>()
        };
        // Any of them may be private until Steam has told which.
        assert_eq!(after(&mut bench, Apps(Vec::new())), [0; 0]);
        assert_eq!(after(&mut bench, PrivateApps(None)), [0; 0]);
        // 4 is private, 5 hidden, the folder of 6 is gone, 7 isn't installed.
        assert_eq!(after(&mut bench, PrivateApps(Some(vec![4]))), [3, 2, 1]);
        assert_eq!(after(&mut bench, GameStarted { app_id: 1 }), [1, 3, 2]);
        // Steam doesn't tell any more: what it said still counts.
        assert_eq!(after(&mut bench, PrivateApps(None)), [1, 3, 2]);
        let change = |private| PrivateAppsChanging { app_ids: vec![3], private };
        assert_eq!(after(&mut bench, change(true)), [1, 2]);
        assert_eq!(after(&mut bench, change(false)), [1, 2], "not before Steam agrees");
        assert_eq!(after(&mut bench, PrivateApps(Some(Vec::new()))), [1, 4, 3, 2]);

        // Another frame doesn't work it out again.
        bench.library.hidden.insert(1);
        assert_eq!(after(&mut bench, PlayNext(Err(String::new()))), [1, 4, 3, 2]);
        bench.library.steam.recent.listed.as_mut().unwrap().0 -= KEPT;
        assert_eq!(after(&mut bench, PlayNext(Err(String::new()))), [4, 3, 2]);
        // Somebody else, whose games Steam never told of here.
        assert_eq!(after(&mut bench, LoggedIn { steam_id: 76561198000000127, account: "other".into() }), [0; 0]);
    }
}
