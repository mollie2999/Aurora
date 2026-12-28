//! "Remove from account": what Steam offers for a game that was added for free
//! or that came with a subscription. The question, the wait, and what follows
//! once Steam has said yes. One click sends one request.

use super::*;
use client::once::Miss;
use model::Removal;
use ui::steam_style::{self as s, Look};

/// The client gives up on an answer after 30 seconds. This is for a connection
/// that went away with the request.
const LONGEST: f64 = 45.0;

/// What this view remembers between frames.
#[derive(Default)]
pub(super) struct State {
    asked: Option<(AppId, Step)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Question,
    /// Sent at this time of egui's clock.
    Sent(f64),
    Failed(Miss),
    /// Steam has taken it off.
    Done,
}

/// How the account may give this game up, where Steam's menu says so. Steam
/// leaves out demos, which its library doesn't list either once they are gone.
pub(crate) fn offered(state: &client::State, id: AppId) -> Removal {
    let app = state.apps.as_ref().and_then(|a| a.get(&id)).filter(|_| state.link == client::Link::Online);
    app.filter(|a| a.kind != "demo" || a.removal != Removal::Free).map_or(Removal::No, |a| a.removal)
}

/// Whether a download of this game runs, waits, or has left files when it failed.
fn fetched(state: &client::State, id: AppId) -> bool {
    let left = |d: &model::DownloadStatus| match d.phase {
        model::DownloadPhase::Done => false,
        model::DownloadPhase::Failed => d.error.as_deref() != Some("cancelled"),
        _ => true,
    };
    state.download_queue.contains(&id) || state.downloads.get(&id).is_some_and(left)
}

impl Library {
    pub(crate) fn steam_ask_to_give_up(&mut self, id: AppId) {
        self.steam.give_up.asked = Some((id, Step::Question));
    }

    /// Steam's answer.
    pub(crate) fn steam_given_up(&mut self, event: &client::Event) {
        if let client::Event::GameGivenUp { app_id, result } = event
            && let Some((id, step @ Step::Sent(_))) = &mut self.steam.give_up.asked
            && id == app_id
        {
            *step = result.map_or_else(Step::Failed, |()| Step::Done);
        }
    }

    pub(super) fn steam_give_up_dialog(&mut self, ui: &Ui, ctx: &mut Ctx) {
        let Some((id, step)) = self.steam.give_up.asked else { return };
        let installed = ctx.local.installed(id).cloned();
        let name = ctx.state.app_name(id).map(str::to_owned).or_else(|| installed.as_ref().map(|g| g.name.clone())).unwrap_or_default();
        let how = offered(ctx.state, id);
        let step = match step {
            Step::Done => {
                self.steam.give_up.asked = None;
                return self.forget_game(ui, ctx, id, installed);
            }
            // Bought meanwhile, or the connection is gone.
            Step::Question if how == Removal::No => return self.steam.give_up.asked = None,
            Step::Sent(at) if ui.input(|i| i.time) > at + LONGEST => Step::Failed(Miss::Unknown),
            step => step,
        };
        // The first download of a game ends with its license.
        let first = installed.is_none() && fetched(ctx.state, id);
        let wait = if ctx.state.playing == Some(id) {
            Some(t!("Close the game first."))
        } else {
            (!first && self.is_app_busy(ctx, id)).then_some(t!("Wait for the file operation to finish first."))
        };
        let modal = w::modal(ui.ctx(), egui::Id::unique("steam-give-up")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 632.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            s::dialog_title(ui, t!("Remove from your account"), false);
            match step {
                Step::Question => {
                    s::dialog_text(ui, &match how {
                        Removal::Subscription(from) => t!("{name} came to your account with {subscription}. Once it is removed, it is no longer in your Steam library or among the games you own.", name = name, subscription = ctx.state.app_name(from).unwrap_or("Steam")),
                        _ => t!("{name} came to your account for free. Once it is removed, it is no longer in your Steam library or among the games you own.", name = name),
                    });
                    ui.add_space(16.0);
                    s::dialog_text(ui, t!("This can't be undone. You can add the game again only for as long as Steam gives it away."));
                    if installed.is_some() || first {
                        ui.add_space(16.0);
                        s::dialog_text(ui, if first { t!("Its download is stopped, and what it has brought so far is deleted.") } else { t!("The game is uninstalled from this computer too. Saves kept inside its folder are deleted with it.") });
                    }
                    if let Some(wait) = wait {
                        ui.add_space(16.0);
                        ui.label(egui::RichText::new(wait).font(w::font(14.0)).color(crate::builtin::storage_ui::YELLOW));
                    }
                    ui.add_space(40.0);
                    s::dialog_text(ui, &t!("Remove {name} from your account?", name = name));
                    // Steam's Enter removes it at once. Here it is the button that keeps it.
                    let ready = wait.is_none() && s::settled(ui, ("give-up", id));
                    s::dialog_choice(ui, &[(t!("Remove|steam"), Look::Blue, ready), (t!("Cancel"), Look::Grey, true)], Some(1))
                }
                Step::Sent(_) | Step::Done => {
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 110.0), Sense::hover());
                    s::line(ui.painter(), pos2(rect.center().x, rect.top() + 11.0), Align::Center, &t!("Removing {name}", name = name), s::font_light(16.0), s::hex(0xb8bcbf));
                    s::busy_ring(ui, pos2(rect.center().x, rect.bottom() - 32.0), 24.0, 4.0);
                    None
                }
                Step::Failed(why) => {
                    s::dialog_text(ui, &t!("{name} could not be removed.", name = name));
                    let more = match why {
                        Miss::Refused(_) => t!("Steam didn't agree. Its Support page for this game says what can be done."),
                        Miss::Nothing | Miss::Unknown => t!("Steam didn't answer, so the game may be gone all the same. Look whether it is still in your library before you try again."),
                    };
                    ui.add_space(16.0);
                    s::dialog_text(ui, more);
                    s::dialog_choice(ui, &[(t!("Steam Support"), Look::Grey, true), (t!("Close"), Look::Grey, true)], Some(1)).map(|b| b + 2)
                }
            }
        });
        let closed = modal.should_close() && !matches!(step, Step::Sent(_));
        self.steam.give_up.asked = match modal.inner {
            // In Family View the PIN comes first. The question waits behind it.
            Some(0) if !crate::parental::opens(ui.ctx(), Some(model::parental::Feature::Settings), None) => Some((id, step)),
            Some(0) => {
                ctx.send(Command::GiveUpGame { app_id: id });
                Some((id, Step::Sent(ui.input(|i| i.time))))
            }
            Some(2) => {
                crate::links::open_http(&format!("https://help.steampowered.com/wizard/HelpWithGame/?appid={id}"));
                None
            }
            Some(_) => None,
            None => (!closed).then_some((id, step)),
        };
    }

    /// As in Steam, a game that is off the account leaves the player's lists and
    /// this computer.
    fn forget_game(&mut self, ui: &Ui, ctx: &mut Ctx, id: AppId, installed: Option<InstalledGame>) {
        self.favorites.remove(&id);
        self.hidden.remove(&id);
        self.collections.iter_mut().filter(|c| c.games.contains(&id)).for_each(|c| c.take(id));
        self.steam.refill();
        if let Some(game) = installed {
            let name = game.name.clone();
            // An update can have begun meanwhile. The files stay, and can be taken off later.
            if !self.start_uninstall_bg(ctx, ui.ctx().clone(), game, name) {
                ctx.toast(t!("Wait for the file operation to finish first."));
            }
            return;
        }
        if fetched(ctx.state, id) {
            ctx.send(Command::CancelDownload { app_id: id });
        }
        if self.selected == Some(id) {
            self.selected = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::bench::{Bench, Painted, press};
    use super::*;
    use egui::{Event, Key, Pos2};

    fn draw(bench: &mut Bench, events: Vec<Event>) -> Painted {
        draw_after(bench, 0.25, events)
    }

    /// Two frames so many seconds apart.
    fn draw_after(bench: &mut Bench, predicted_dt: f32, events: Vec<Event>) -> Painted {
        let egui = bench.egui.clone();
        let mut painted = Painted::default();
        for events in [vec![], events] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, bench.size)), predicted_dt, events, ..Default::default() };
            let mut out = bench.with(|library, ctx| egui.run_ui(input, |ui| library.steam_give_up_dialog(ui, ctx)));
            out.textures_delta.clear();
            painted = Painted::default();
            out.shapes.iter().for_each(|s| painted.walk(&s.shape));
        }
        painted
    }

    fn click(bench: &mut Bench, at: Pos2) {
        for events in [vec![Event::PointerMoved(at)], vec![press(egui::PointerButton::Primary, at, true)], vec![press(egui::PointerButton::Primary, at, false)]] {
            draw(bench, events);
        }
    }

    fn asked(bench: &mut Bench, id: AppId) -> Painted {
        bench.library.steam_ask_to_give_up(id);
        draw(bench, vec![]);
        draw(bench, vec![])
    }

    fn bench() -> Bench {
        let mut bench = Bench::new(&[(1, 0, 0), (2, 0, 0), (3, 0, 0)], 0);
        let apps = bench.state.apps.as_mut().unwrap();
        apps.get_mut(&1).unwrap().removal = Removal::Free;
        apps.get_mut(&3).unwrap().removal = Removal::Subscription(2);
        bench
    }

    #[test]
    fn only_a_free_game_or_one_of_a_subscription_is_offered() {
        let mut bench = bench();
        assert_eq!([1, 2, 3, 4].map(|id| offered(&bench.state, id)), [Removal::Free, Removal::No, Removal::Subscription(2), Removal::No]);
        assert!(asked(&mut bench, 2).texts.is_empty(), "a bought game");
        assert!(bench.library.steam.give_up.asked.is_none());
        let painted = asked(&mut bench, 3);
        assert!(painted.texts.iter().any(|t| t.1.contains("with Game 2.")));
        bench.state.apps.as_mut().unwrap().get_mut(&1).unwrap().kind = "demo".into();
        assert_eq!(offered(&bench.state, 1), Removal::No);
    }

    #[test]
    fn in_family_view_nothing_is_sent_before_the_pin() {
        let mut bench = bench();
        let settings = model::parental::Settings { pin: true, ..Default::default() };
        bench.state.parental = model::parental::Parental { settings: Some(settings.into()), ..Default::default() };
        crate::parental::share(&bench.state, &bench.egui);
        let at = asked(&mut bench, 1).text("Remove").center();
        click(&mut bench, at);
        // The question for the PIN is over this one, which waits.
        assert!(bench.sent.is_empty() && bench.library.steam.give_up.asked == Some((1, Step::Question)), "{:?}", bench.sent);
        bench.state.parental.unlocked = true;
        crate::parental::share(&bench.state, &bench.egui);
        click(&mut bench, at);
        assert!(matches!(bench.sent[..], [Command::GiveUpGame { app_id: 1 }]), "{:?}", bench.sent);
    }

    #[test]
    fn enter_keeps_the_game_and_one_click_sends_one_request() {
        let mut bench = bench();
        let painted = asked(&mut bench, 1);
        assert!(painted.has("Remove Game 1 from your account?"));
        let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        draw(&mut bench, vec![enter(true)]);
        draw(&mut bench, vec![enter(false)]);
        assert!(bench.library.steam.give_up.asked.is_none() && bench.sent.is_empty());

        bench.library.favorites = [1, 2].into();
        bench.library.collections.push(Collection { name: "Co-op".into(), games: [1, 2].into(), ..Default::default() });
        let button = asked(&mut bench, 1).text("Remove").center();
        // Twice, as an impatient hand does.
        click(&mut bench, button);
        click(&mut bench, button);
        assert!(matches!(bench.sent[..], [Command::GiveUpGame { app_id: 1 }]), "{:?}", bench.sent);
        assert!(draw(&mut bench, vec![]).has("Removing Game 1"));
        assert!(bench.state.apps.as_ref().unwrap().contains_key(&1) && bench.library.favorites.contains(&1), "not before Steam has said yes");
        // Another game's answer is not ours.
        for app_id in [2, 1] {
            let answer = client::Event::GameGivenUp { app_id, result: Ok(()) };
            bench.library.steam_given_up(&answer);
            if app_id == 1 {
                bench.state.apply(&answer);
            }
            draw(&mut bench, vec![]);
            assert_eq!(bench.library.steam.give_up.asked.is_none(), app_id == 1);
        }
        assert!(!bench.state.apps.as_ref().unwrap().contains_key(&1));
        assert_eq!((&bench.library.favorites, &bench.library.collections[0].games), (&[2].into(), &[2].into()));
    }

    #[test]
    fn the_second_click_of_a_double_click_removes_nothing() {
        let mut bench = bench();
        let at = asked(&mut bench, 1).text("Remove").center();
        let mouse = |bench: &mut Bench, dt, pressed| _ = draw_after(bench, dt, vec![press(egui::PointerButton::Primary, at, pressed)]);
        // The button comes up under the pointer. The last press begins too early and ends late.
        for (down, up) in [(0.06, 0.03), (0.06, 0.3)] {
            bench.library.steam.give_up.asked = None;
            draw(&mut bench, vec![Event::PointerMoved(at)]);
            bench.library.steam_ask_to_give_up(1);
            mouse(&mut bench, down, true);
            mouse(&mut bench, up, false);
            assert!(bench.sent.is_empty(), "{:?}", bench.sent);
            assert_eq!(bench.library.steam.give_up.asked, Some((1, Step::Question)));
        }
        click(&mut bench, at);
        assert!(matches!(bench.sent[..], [Command::GiveUpGame { app_id: 1 }]), "{:?}", bench.sent);
    }

    #[test]
    fn the_first_download_ends_with_the_license() {
        let mut bench = bench();
        let status = |phase, error: Option<&str>| model::DownloadStatus { app_id: 1, phase, error: error.map(Into::into), ..Default::default() };
        bench.state.downloads.insert(1, status(model::DownloadPhase::Downloading, None));
        let painted = asked(&mut bench, 1);
        assert!(painted.has("Its download is stopped, and what it has brought so far is deleted."));
        click(&mut bench, painted.text("Remove").center());
        let answer = client::Event::GameGivenUp { app_id: 1, result: Ok(()) };
        bench.library.steam_given_up(&answer);
        bench.state.apply(&answer);
        draw(&mut bench, vec![]);
        assert!(matches!(bench.sent[..], [Command::GiveUpGame { app_id: 1 }, Command::CancelDownload { app_id: 1 }]), "{:?}", bench.sent);
        for (phase, error, left) in [(model::DownloadPhase::Failed, Some("no content servers available"), true), (model::DownloadPhase::Failed, Some("cancelled"), false), (model::DownloadPhase::Done, None, false)] {
            bench.state.downloads.insert(1, status(phase, error));
            assert_eq!(fetched(&bench.state, 1), left, "{error:?}");
        }
    }

    #[test]
    fn a_refusal_leaves_the_game_where_it_is() {
        let mut bench = bench();
        for miss in [Miss::Refused(15), Miss::Unknown] {
            bench.library.steam.give_up.asked = Some((1, Step::Sent(0.0)));
            bench.library.steam_given_up(&client::Event::GameGivenUp { app_id: 1, result: Err(miss) });
            draw(&mut bench, vec![]);
            assert!(draw(&mut bench, vec![]).has("Game 1 could not be removed."));
            assert!(bench.sent.is_empty() && bench.state.apps.as_ref().unwrap().contains_key(&1));
        }
    }
}
