//! A game on a private version, which was unlocked with a code in the official
//! client. Aurora can't get its files: any download would make it the public
//! version, so it is left alone unless the player says otherwise.

use super::*;
use crate::builtin::tools::{Look, question};

/// A change of a game that waits for an answer.
pub(super) struct Question {
    app: AppId,
    version: String,
    library: Option<PathBuf>,
    platform: String,
    /// The choices for the game before the one that led to the question.
    before: Option<GameSettings>,
}

/// Why a private version isn't updated.
pub(crate) fn why() -> &'static str {
    t!("This version was unlocked with a code in Steam. Aurora can't download it, so it only updates there.")
}

impl Library {
    /// The private version that a game is on, or that was chosen for it. `None`
    /// once the player has picked another one in place of this very version: a
    /// choice from before the game was on it says nothing.
    pub(crate) fn private_version(&self, ctx: &Ctx, id: AppId) -> Option<String> {
        let app = ctx.state.apps.as_ref()?.get(&id)?;
        let private = |version: &String| app.branches.iter().any(|b| b.password && b.name == *version);
        if !app.branches.iter().any(|b| b.password) {
            return None;
        }
        let choice = self.games.get(&id).filter(|s| !s.branch.is_empty());
        let installed = ctx.local.games.iter().find(|g| g.app_id == id).map(|g| local::manage::installed_build(g).1);
        let left = |version: &String| choice.is_some_and(|s| s.left == *version && s.branch != *version);
        installed.filter(|v| private(v) && !left(v)).or_else(|| choice.map(|s| s.branch.clone()).filter(private))
    }

    /// The choices for this game were others `before` the one that asks now, if
    /// anything does. They come back when the answer is no.
    pub(super) fn private_before(&mut self, id: AppId, before: GameSettings) {
        if let Some(asked) = self.private_question.as_mut().filter(|q| q.app == id) {
            asked.before = Some(before);
        }
    }

    /// Whether a download of this game has to wait for an answer. One that
    /// nobody asked for isn't made at all.
    pub(super) fn holds_private(&mut self, ctx: &Ctx, app: AppId, library: &Option<PathBuf>, platform: &str, auto: bool) -> bool {
        let Some(version) = self.private_version(ctx, app) else { return false };
        if auto {
            tracing::info!("{app} is on the private version {version} and isn't updated");
        } else {
            self.private_question = Some(Question { app, version, library: library.clone(), platform: platform.into(), before: None });
        }
        true
    }

    pub(super) fn ask_private(&mut self, ui: &Ui, t: &Theme, ctx: &mut Ctx) {
        let Some(asked) = &self.private_question else { return };
        let title = t!("Replace the private version of {name}?", name = ctx.state.app_name(asked.app).unwrap_or_default());
        let text = [
            t!("The version “{version}” was unlocked with a code in Steam. Aurora can't download it. If you go on, the default public version takes its place.", version = asked.version),
            t!("To keep this version, change or update the game in Steam.").to_owned(),
        ];
        let buttons = [(t!("Get the public version"), Look::Main), (t!("Cancel"), Look::Other)];
        let Some(answer) = question(ui.ctx(), t, "private-version", &title, &text, &buttons) else { return };
        if answer != 0 {
            return self.keep_private();
        }
        let Some(Question { app, version, library, platform, .. }) = self.private_question.take() else { return };
        self.set_game_branch(app, "public".into(), &version);
        self.queue_install_as(ctx, app, library, platform);
    }

    /// The answer is no: nothing was fetched or removed, so what was picked goes back too.
    pub(super) fn keep_private(&mut self) {
        let Some(Question { app, before: Some(before), .. }) = self.private_question.take() else { return };
        let s = self.games.entry(app).or_default();
        (s.language, s.enabled_dlc, s.disabled_dlc) = (before.language, before.enabled_dlc, before.disabled_dlc);
    }
}

#[cfg(test)]
mod tests {
    use super::super::cloud::tests::{Bench, steam};
    use super::*;

    const APP: AppId = 292030;

    #[test]
    fn a_private_version_is_only_replaced_when_the_player_agrees() {
        let top = std::env::temp_dir().join(format!("sir-private-{}", std::process::id()));
        std::fs::create_dir_all(top.join("steamapps")).unwrap();
        let record = format!(r#""AppState" {{ "appid" "{APP}" "buildid" "5" "StateFlags" "6" "UserConfig" {{ "BetaKey" "secret" }} }}"#);
        std::fs::write(top.join(format!("steamapps/appmanifest_{APP}.acf")), &record).unwrap();
        for theme in [steam(), Theme::default()] {
            let mut bench = Bench::new(theme);
            let branch = |name: &str, password| model::Branch { name: name.into(), build_id: 6, password, ..Default::default() };
            bench.state.apps.as_mut().unwrap().get_mut(&APP).unwrap().branches = vec![branch("public", false), branch("secret", true)];
            (bench.local.games[0].library, bench.local.games[0].state) = (top.clone(), model::InstallState::UpdateRequired);
            bench.library.flags = Some(crate::builtin::settings::SharedFlags::default());
            bench.library.flags.as_ref().unwrap().lock().unwrap().auto_updates = true;

            // By itself nothing happens. The game can be played, and the page says why.
            assert!(bench.with(|library, ctx| library.auto_update(ctx)).is_empty() && !bench.library.launch_dialog_pending());
            let mut now = None;
            bench.with(|library, ctx| now = Some((library.main_action(ctx, APP), library.steam_updates(ctx).iter().map(|u| (u.private, u.by_itself)).collect::<Vec<_>>())));
            assert_eq!(now, Some((MainAction::Play, vec![(true, false)])));

            let change = |bench: &mut Bench| bench.with(|library, ctx| library.apply_game_changes(ctx, APP, top.clone()));
            assert!(change(&mut bench).is_empty() && bench.library.launch_dialog_pending());
            assert!(bench.press("Cancel").is_empty() && !bench.library.launch_dialog_pending());
            assert!(change(&mut bench).is_empty());
            let public = |sent: &[Command]| matches!(sent, [Command::Install(r)] if r.branch == "public" && r.library == top);
            assert!(public(&bench.press("Get the public version")) && !bench.library.launch_dialog_pending());
            assert!(public(&change(&mut bench)), "asked once");
            assert_eq!(bench.with(|library, ctx| library.auto_update(ctx)).len(), 1, "and it goes on by itself");

            // Once the public version is there, the answer is used up. Later Steam
            // puts the game on the private one again.
            bench.library.auto_queued.clear();
            for (version, state) in [("public", model::InstallState::Installed), ("secret", model::InstallState::UpdateRequired)] {
                // Of another length each time: on Windows two files written at once can have the same time.
                let record = record.replace("secret", version) + if version == "public" { "\n" } else { "" };
                std::fs::write(top.join(format!("steamapps/appmanifest_{APP}.acf")), record).unwrap();
                bench.local.games[0].state = state;
                bench.library.builds.clear();
                bench.with(|library, ctx| _ = library.steam_updates(ctx));
            }
            assert!(bench.with(|library, ctx| library.auto_update(ctx)).is_empty() && !bench.library.launch_dialog_pending());
            // Nor does it count that the public version was chosen when the game was on another one.
            for before in ["", "beta"] {
                bench.library.set_game_branch(APP, "public".into(), before);
                assert!(bench.with(|library, ctx| library.auto_update(ctx)).is_empty(), "{before}");
                assert!(change(&mut bench).is_empty() && bench.library.launch_dialog_pending());
                bench.press("Cancel");
            }
        }
        let _ = std::fs::remove_dir_all(&top);
    }
}
