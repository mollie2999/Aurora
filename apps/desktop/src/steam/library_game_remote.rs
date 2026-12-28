//! A game on another computer of the account: the arrow beside the main button
//! with its list, what that button does there, and the questions before
//! something is asked of that computer. Playing a game from there is not
//! offered: Aurora can't show the picture of another computer.

use super::*;
use crate::builtin::library::steam::dialogs::product;
use client::client_comm::{Ask, Doing, Pc, RemoteApp};
use std::time::{Duration, Instant};

/// Width of the arrow, and the space between it and the main button.
const ARROW: [f32; 2] = [25.0, 3.0];
/// Letters of the name of a computer on the button.
const NAME: usize = 14;

/// What this view remembers between frames.
#[derive(Default)]
pub(super) struct State {
    /// The computer that was picked for a game, until Aurora ends.
    chosen: HashMap<AppId, u64>,
    /// What waits for the player's yes. The game is named also when all
    /// downloads are meant.
    asked: Option<(u64, Ask, AppId)>,
    /// What Steam has not answered yet.
    sent: Vec<(u64, Ask)>,
    /// When the session was last told that a page with other computers is open.
    looked: Option<Instant>,
}

/// Another computer and a game on it. No game: what is there is not known,
/// for want of a connection or of an answer.
pub(in crate::builtin::library) type There<'a> = (&'a Pc, Option<&'a RemoteApp>);

/// The main button when it is for another computer.
pub(super) struct Far {
    pub pc: u64,
    /// Its name for a screen reader, with the computer.
    pub name: String,
    /// What the button says instead of its label.
    pub lines: Option<Lines>,
}

/// A label with the name of the computer in a small line of its own.
#[derive(Debug, PartialEq)]
pub(super) struct Lines {
    pub label: String,
    pub small: String,
    /// In Chinese the computer comes first.
    pub small_first: bool,
}

/// The two lines of a text like "Install <on {pc}>".
fn lines(text: &str) -> Option<Lines> {
    let small_first = text.starts_with('<');
    let (label, small) = if small_first {
        let (small, label) = text[1..].rsplit_once('>')?;
        (label, small)
    } else {
        let (label, small) = text.split_once('<')?;
        (label, small.strip_suffix('>')?)
    };
    Some(Lines { label: label.trim().into(), small: small.into(), small_first })
}

/// What a game does on the computer `pc`, in Steam's words.
pub(in crate::builtin::library) fn status(app: &RemoteApp, pc: &str) -> String {
    let of = |update: String, download: String| if app.installed { update } else { download };
    match app.doing() {
        Doing::Absent => t!("Install on: {pc}", pc = pc),
        Doing::Unavailable | Doing::Here => t!("Installed on {pc}", pc = pc),
        Doing::Running => t!("Running on {pc}", pc = pc),
        Doing::Loading => of(t!("Updating on {pc}", pc = pc), t!("Downloading on {pc}", pc = pc)),
        Doing::Paused => of(t!("Update Paused on {pc}", pc = pc), t!("Download Paused on {pc}", pc = pc)),
        Doing::Waiting if app.queue == -1 && app.installed => t!("Update Required on {pc}", pc = pc),
        Doing::Waiting => of(t!("Update Queued on {pc}", pc = pc), t!("Download Queued on {pc}", pc = pc)),
        Doing::Leaving => t!("Uninstalling on {pc}", pc = pc),
    }
}

/// Whether `ask` still means something for the game `app` of `pc`.
fn fits(pc: &Pc, app: AppId, ask: Ask) -> bool {
    let doing = pc.apps.as_ref().and_then(|a| a.get(&app)).map(RemoteApp::doing);
    match ask {
        Ask::Install(_) => doing == Some(Doing::Absent),
        Ask::Uninstall(_) => doing.is_some_and(|d| !matches!(d, Doing::Absent | Doing::Unavailable | Doing::Leaving)),
        Ask::Pause(_) => matches!(doing, Some(Doing::Loading | Doing::Waiting)),
        Ask::Downloads(false) => pc.apps.iter().flatten().any(|(_, a)| a.doing() == Doing::Loading),
        Ask::Resume(_) | Ask::Downloads(true) => true,
    }
}

impl Library {
    /// Why the games of a computer are not known.
    pub(crate) fn steam_pc_silent(state: &client::State, pc: &Pc) -> String {
        match &pc.error {
            _ if !state.online() => t!("No Connection").into(),
            Some(why) => t!("{pc} does not answer: {error}", pc = pc.name, error = i18n::tr_dyn(why)),
            None => t!("Asking {pc} for its games…", pc = pc.name),
        }
    }

    /// Every frame of a page with the other computers calls this. The session
    /// knows when each question to Steam is due.
    pub(crate) fn steam_look_at_pcs(&mut self, ui: &Ui, ctx: &Ctx) {
        let last = &mut self.steam.game.remote.looked;
        if !ctx.state.online() {
            return *last = None;
        }
        let moves = |a: &RemoteApp| matches!(a.doing(), Doing::Loading | Doing::Leaving);
        let moving = ctx.state.remote_pcs.iter().filter_map(|pc| pc.apps.as_ref()).any(|apps| apps.values().any(moves));
        let every = Duration::from_secs(if moving { 5 } else { 30 });
        if last.is_none_or(|at| at.elapsed() >= every) {
            ctx.send(Command::LoadRemotePcs);
            *last = Some(Instant::now());
        }
        ui.ctx().request_repaint_after(every);
    }

    /// The other computers on which something can be done with a game.
    fn steam_pcs<'a>(&self, state: &'a client::State, id: AppId) -> impl Iterator<Item = (&'a Pc, &'a RemoteApp)> + use<'a> {
        state.remote_pcs.iter().filter_map(move |pc| Some((pc, pc.apps.as_ref()?.get(&id)?))).filter(|(_, app)| app.doing() != Doing::Unavailable)
    }

    /// Another computer that has a game, for its row in the list: one where it
    /// is installed before one that is still at it. Steam's engine chooses by
    /// rules of its own.
    pub(in crate::builtin::library) fn steam_elsewhere<'a>(&self, state: &'a client::State, id: AppId) -> Option<(&'a Pc, &'a RemoteApp)> {
        self.steam_pcs(state, id).filter(|(_, app)| app.doing() != Doing::Absent).max_by_key(|(_, app)| (app.installed, app.downloading))
    }

    /// The computer `pc` and a game on it, as long as it is there and can do
    /// something with the game.
    pub(in crate::builtin::library) fn steam_there<'a>(&self, state: &'a client::State, id: AppId, pc: u64) -> Option<There<'a>> {
        let pc = state.remote_pcs.iter().find(|p| p.id == pc)?;
        let Some(apps) = &pc.apps else { return Some((pc, None)) };
        apps.get(&id).filter(|app| app.doing() != Doing::Unavailable).map(|app| (pc, Some(app)))
    }

    /// The computer that was picked on the page of a game. Only what stands on
    /// that page is for it: the rows, the covers and the downloads of this
    /// computer are not.
    pub(in crate::builtin::library) fn steam_pc_of(&self, id: AppId) -> Option<u64> {
        self.steam.game.remote.chosen.get(&id).copied()
    }

    /// The main button on the page of a game.
    pub(super) fn steam_page_primary(&mut self, ctx: &Ctx, id: AppId) -> Primary {
        match self.steam_pc_of(id).and_then(|pc| self.steam_there(ctx.state, id, pc)) {
            Some(there) => self.steam_far_primary(ctx, id, there),
            None => self.steam_primary(ctx, id),
        }
    }

    /// What the main button does when it is for another computer.
    pub(in crate::builtin::library) fn steam_far_primary(&self, ctx: &Ctx, id: AppId, (pc, app): There) -> Primary {
        use s::Action as Look;
        let Some(app) = app else {
            // Dead, not the button of this computer: it would start or remove another copy of the game.
            let label = if ctx.state.online() && pc.error.is_none() { t!("Loading…") } else { t!("Offline") };
            let status = Status { text: Self::steam_pc_silent(ctx.state, pc), about: String::new(), part: None };
            let far = Far { pc: pc.id, name: format!("{label} ({})", pc.name), lines: None };
            return Primary { label, look: Look::Install, dead: true, press: Press::Main, status: Some(status), far: Some(far) };
        };
        let name = if pc.name.chars().count() > NAME { pc.name.chars().take(NAME).chain(['…']).collect() } else { pc.name.clone() };
        let on = |text: String| lines(&text);
        let (label, look, ask, lines) = match app.doing() {
            Doing::Absent | Doing::Unavailable => (t!("Install|steam"), Look::Install, Ask::Install(id), on(t!("Install <on {pc}>", pc = name))),
            // Steam has this button for a game that can't be played from there.
            Doing::Here | Doing::Running | Doing::Leaving => (t!("Uninstall|steam"), Look::Stop, Ask::Uninstall(id), on(t!("Uninstall <from {pc}>", pc = name))),
            Doing::Loading => (t!("Pause|steam"), Look::Pause, Ask::Downloads(false), None),
            Doing::Paused => (t!("Resume|steam"), Look::Install, Ask::Resume(id), None),
            Doing::Waiting if app.installed => (t!("Update|steam"), Look::Install, Ask::Resume(id), None),
            Doing::Waiting => (t!("Download"), Look::Install, Ask::Resume(id), on(t!("Download <on {pc}>", pc = name))),
        };
        let part = matches!(app.doing(), Doing::Loading | Doing::Paused).then(|| app.part());
        let quiet = matches!(app.doing(), Doing::Absent | Doing::Unavailable | Doing::Here);
        let spoken = lines.as_ref().map_or_else(|| format!("{label} ({})", pc.name), |l| if l.small_first { format!("{} {}", l.small, l.label) } else { format!("{} {}", l.label, l.small) });
        Primary {
            label,
            look,
            dead: matches!(app.doing(), Doing::Running | Doing::Leaving) || self.steam_pc_is_asked(pc.id, id),
            press: Press::Far(pc.id, ask),
            status: (!quiet).then(|| Status { text: status(app, &pc.name), about: String::new(), part }),
            far: Some(Far { pc: pc.id, name: spoken, lines }),
        }
    }

    /// Something about this game, or about all downloads, is on its way there.
    fn steam_pc_is_asked(&self, pc: u64, id: AppId) -> bool {
        self.steam.game.remote.sent.iter().any(|(to, ask)| {
            *to == pc
                && match ask {
                    Ask::Install(app) | Ask::Uninstall(app) | Ask::Resume(app) | Ask::Pause(app) => *app == id,
                    Ask::Downloads(_) => true,
                }
        })
    }

    /// Ask another computer for something. What installs or ends something
    /// waits for the player's yes. `id`: the game that the question names.
    pub(crate) fn steam_ask_pc(&mut self, ctx: &Ctx, pc: u64, ask: Ask, id: AppId) {
        if self.steam_pc_is_asked(pc, id) {
            return;
        }
        if matches!(ask, Ask::Resume(_) | Ask::Downloads(true)) {
            self.steam_send_to_pc(ctx, pc, ask);
        } else {
            self.steam.game.remote.asked = Some((pc, ask, id));
        }
    }

    /// Pick a computer as the list of the arrow does.
    #[cfg(test)]
    pub(crate) fn steam_pick_pc(&mut self, id: AppId, pc: u64) {
        self.steam.game.remote.chosen.insert(id, pc);
    }

    #[cfg(test)]
    pub(in crate::builtin::library) fn steam_looks_at_pcs(&self) -> bool {
        self.steam.game.remote.looked.is_some()
    }

    /// What the player is asked now.
    #[cfg(test)]
    pub(crate) fn steam_pc_asked(&self) -> Option<(u64, Ask, AppId)> {
        self.steam.game.remote.asked
    }

    fn steam_send_to_pc(&mut self, ctx: &Ctx, pc: u64, ask: Ask) {
        self.steam.game.remote.sent.push((pc, ask));
        ctx.send(Command::AskRemotePc { pc, ask });
    }

    /// An answer about another computer. Nothing is sent a second time by itself.
    pub(crate) fn steam_pc_event(&mut self, event: &client::Event, ctx: &mut Ctx) {
        let far = &mut self.steam.game.remote;
        match event {
            client::Event::RemotePcAsked { pc, ask, result } => {
                let before = far.sent.len();
                far.sent.retain(|s| *s != (*pc, *ask));
                // From before another account signed in when it isn't known here.
                if let Err(e) = result
                    && far.sent.len() < before
                {
                    let name = ctx.state.remote_pcs.iter().find(|p| p.id == *pc).map_or("?", |p| &p.name);
                    ctx.toast(t!("{pc} did not confirm this: {error}", pc = name, error = i18n::tr_dyn(e)));
                }
            }
            client::Event::LoggedIn { .. } => far.looked = None,
            client::Event::LoggedOut { .. } => *far = State { chosen: std::mem::take(&mut far.chosen), ..Default::default() },
            _ => {}
        }
    }

    /// The question before another computer installs, removes or stops something.
    pub(super) fn steam_pc_question(&mut self, ui: &Ui, ctx: &mut Ctx) {
        let Some((pc, ask, id)) = self.steam.game.remote.asked else { return };
        // The computer has gone, or somebody did it there.
        let there = ctx.state.remote_pcs.iter().find(|p| ctx.state.online() && p.id == pc && fits(p, id, ask));
        let Some(there) = there else { return self.steam.game.remote.asked = None };
        let app = there.apps.as_ref().and_then(|a| a.get(&id)).cloned().unwrap_or_default();
        let name = ctx.state.app_name(id).unwrap_or(&app.name).to_owned();
        let on = &there.name;
        let running = app.doing() == Doing::Running;
        let (title, yes, texts) = match ask {
            Ask::Install(_) => (t!("Install on: {pc}", pc = on), t!("Install|steam"), vec![t!("The download starts on {pc}, not on this computer.", pc = on)]),
            Ask::Uninstall(_) => {
                let text = t!("Uninstall {name} from {pc}? You keep the game in your library. To play it there again, you have to download all of it once more.", name = name, pc = on);
                (t!("Uninstall|steam").to_owned(), t!("Uninstall|steam"), vec![text, t!("The files of the game on {pc} are removed.", pc = on)])
            }
            Ask::Pause(_) => (t!("Pause download|steam").to_owned(), t!("Pause|steam"), vec![t!("The download of {name} on {pc} stops until it is resumed.", name = name, pc = on)]),
            Ask::Downloads(_) | Ask::Resume(_) => {
                (t!("Pause downloads").to_owned(), t!("Pause|steam"), vec![t!("All downloads on {pc} stop, {name} among them, until they are resumed.", name = name, pc = on)])
            }
        };
        let modal = w::modal(ui.ctx(), egui::Id::unique("steam-pc-question")).show(ui.ctx(), |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 492.0));
            s::dialog_title(ui, &title, false);
            if let Ask::Install(_) = ask {
                product(ui, id, &name, app.required);
                ui.add_space(12.0);
            }
            for (i, text) in texts.iter().enumerate() {
                if i > 0 {
                    ui.add_space(12.0);
                }
                s::dialog_text(ui, text);
            }
            if running {
                ui.add_space(12.0);
                s::dialog_warning(ui, t!("Close the game first."));
            }
            let button = s::dialog_buttons(ui, &[(yes, s::Look::Blue, !running), (t!("Cancel"), s::Look::Grey, true)]);
            button.map(|b| b == 0).or((!running && enter(ui)).then_some(true))
        });
        let Some(yes) = modal.inner.or(modal.should_close().then_some(false)) else { return };
        self.steam.game.remote.asked = None;
        if yes {
            self.steam_send_to_pc(ctx, pc, ask);
        }
    }

    /// Whether the main button of a game has the arrow at its right.
    pub(super) fn steam_has_arrow(&self, ctx: &Ctx, game: &Shown, primary: &Primary) -> bool {
        game.custom.is_none() && (primary.far.is_some() || self.steam_pcs(ctx.state, game.id).next().is_some())
    }

    /// The arrow beside the main button: which computer the button is for.
    pub(super) fn steam_pc_arrow(&mut self, ui: &mut Ui, ctx: &Ctx, id: AppId, main: Rect, primary: &Primary) {
        let rect = Rect::from_min_size(pos2(main.right() + ARROW[1], main.top()), vec2(ARROW[0], main.height()));
        let resp = spot(ui, "play from", rect, t!("Play from"));
        let k = over(ui, &resp, 0.2);
        let (rest, a, b, glyph) = if primary.look == s::Action::Play { (0x19b14e, 0x70d61d, 0x01a75b, 0xc1ffcb) } else { (0x235ecf, 0x47bfff, 0x1a44c2, 0xcbeeff) };
        let round = CornerRadius { ne: 2, se: 2, ..SQUARE };
        let p = ui.painter();
        let glyph = if primary.dead {
            p.rect_filled(rect, round, hex(0x2e3136));
            white(0x80)
        } else {
            s::sliding(p, rect, w::mix(hex(rest), hex(a), k), w::mix(hex(rest), hex(b), k), 0.0, round);
            w::mix(hex(glyph), Color32::WHITE, k)
        };
        s::arrow_down(p, rect.center(), glyph);
        s::focus(ui, &resp, rect, round);
        let chosen = primary.far.as_ref().map(|far| far.pc);
        let mut pick = None;
        egui::Popup::menu(&resp).anchor(main).align(egui::RectAlign::BOTTOM_START).gap(0.0).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut line = |ui: &mut Ui, label: &str, pc: Option<u64>| {
                if s::menu_check(ui, label, chosen == pc).clicked() {
                    pick = Some(pc);
                    ui.close();
                }
            };
            line(ui, t!("This device|play from"), None);
            // The one that was picked stays in the list while its games are not known.
            if let Some((pc, None)) = chosen.and_then(|pc| self.steam_there(ctx.state, id, pc)) {
                line(ui, &pc.name, Some(pc.id));
            }
            for (pc, app) in self.steam_pcs(ctx.state, id) {
                line(ui, &status(app, &pc.name), Some(pc.id));
            }
        });
        match pick {
            Some(Some(pc)) => _ = self.steam.game.remote.chosen.insert(id, pc),
            Some(None) => _ = self.steam.game.remote.chosen.remove(&id),
            None => {}
        }
    }
}

/// How wide the arrow and the space before it are.
pub(super) fn arrow_width() -> f32 {
    ARROW[0] + ARROW[1]
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Bench, key, texts};
    use super::*;

    const GAME: AppId = 620;

    fn pc(id: u64, name: &str, app: RemoteApp) -> Pc {
        Pc { id, name: name.into(), apps: Some([(GAME, app)].into()), error: None }
    }

    fn there() -> RemoteApp {
        RemoteApp { installed: true, available: true, queue: -1, ..Default::default() }
    }

    fn absent() -> RemoteApp {
        RemoteApp { installed: false, ..there() }
    }

    /// The page after another look at the computers.
    fn page(bench: &mut Bench, pcs: Vec<Pc>) -> Vec<(String, Pos2)> {
        bench.apply(client::Event::RemotePcs(pcs));
        bench.frame(vec![]);
        texts(&bench.frame(vec![]).1)
    }

    fn click(bench: &mut Bench, at: Pos2) -> Vec<(String, Pos2)> {
        for events in [vec![egui::Event::PointerMoved(at)], vec![super::super::tests::button(at, true)], vec![super::super::tests::button(at, false)], vec![]] {
            bench.frame(events);
        }
        texts(&bench.frame(vec![]).1)
    }

    fn has(texts: &[(String, Pos2)], text: &str) -> bool {
        texts.iter().any(|t| t.0 == text)
    }

    fn asks(sent: Vec<String>) -> Vec<String> {
        sent.into_iter().filter(|c| c.starts_with("AskRemotePc")).collect()
    }

    #[test]
    fn the_arrow_shows_where_another_computer_can_do_something() {
        let mut bench = Bench::new(true);
        let main = Rect::from_min_size(pos2(20.0, 330.0), vec2(164.0, 46.0));
        let arrow = pos2(20.0 + 190.0 + 3.0 + 12.0, main.center().y);
        page(&mut bench, vec![]);
        assert!(!has(&click(&mut bench, arrow), "This device"));
        // Not made for the system there, or not in its list.
        page(&mut bench, vec![pc(7, "attic", RemoteApp { available: false, ..absent() }), Pc { apps: Some(Default::default()), ..pc(8, "deck", absent()) }]);
        assert!(!has(&click(&mut bench, arrow), "This device"));
        page(&mut bench, vec![pc(7, "attic", absent()), pc(8, "deck", there())]);
        let menu = click(&mut bench, arrow);
        let at = |word: &str| menu.iter().find(|t| t.0 == word).unwrap_or_else(|| panic!("no {word} in {menu:?}")).1;
        let lines = ["This device", "Install on: attic", "Installed on deck"].map(at);
        assert!(lines[0].y < lines[1].y && lines[1].y < lines[2].y);

        // The button is for that computer now, and asks first.
        let shown = click(&mut bench, lines[1] + vec2(5.0, 5.0));
        assert!(has(&shown, "INSTALL") && has(&shown, "ON ATTIC") && !has(&shown, "PLAY"), "{shown:?}");
        let question = click(&mut bench, main.center());
        assert!(has(&question, "Install on: attic") && has(&question, "Portal 2"), "{question:?}");
        let (sent, _) = bench.frame(vec![key(egui::Key::Enter)]);
        assert_eq!(asks(sent), ["AskRemotePc { pc: 7, ask: Install(620) }"]);
        // While Steam has not answered the button is dead.
        click(&mut bench, main.center());
        assert!(bench.library.steam.game.remote.asked.is_none());
        // When the computer has gone it is for this one again.
        assert!(has(&page(&mut bench, vec![pc(8, "deck", there())]), "PLAY"));
    }

    #[test]
    fn a_short_loss_of_the_connection_keeps_the_computer() {
        let mut bench = Bench::new(true);
        bench.library.steam.game.remote.chosen.insert(GAME, 7);
        let main = pos2(100.0, 353.0);
        let shown = page(&mut bench, vec![pc(7, "attic", there())]);
        assert!(has(&shown, "UNINSTALL") && has(&shown, "FROM ATTIC"), "{shown:?}");
        click(&mut bench, main);
        assert!(bench.library.steam.game.remote.asked.is_some());
        let quiet = |bench: &mut Bench, words: [&str; 2]| {
            let shown = click(bench, main);
            assert!(words.iter().all(|w| has(&shown, w)) && !has(&shown, "PLAY"), "{shown:?}");
            assert!(bench.library.steam.game.remote.asked.is_none());
            let sent = bench.with(|library, cx| {
                let primary = library.steam_page_primary(cx, GAME);
                library.steam_do(cx, GAME, &primary);
            });
            assert!(!sent.iter().any(|c| c.starts_with("Launch") || c.starts_with("AskRemotePc")), "{sent:?}");
        };
        bench.apply(client::Event::Link(client::Link::Reconnecting { attempt: 1, retry_in: 0 }));
        quiet(&mut bench, ["OFFLINE", "NO CONNECTION"]);
        // The way back to this computer is still there.
        let menu = click(&mut bench, pos2(20.0 + 190.0 + 3.0 + 12.0, main.y));
        assert!(has(&menu, "This device") && has(&menu, "attic"), "{menu:?}");
        bench.frame(vec![key(egui::Key::Escape)]);
        // The connection is back: first nothing is known, then the names of the computers, then their games.
        bench.apply(client::Event::Link(client::Link::Online));
        quiet(&mut bench, ["LOADING…", "ASKING ATTIC FOR ITS GAMES…"]);
        bench.apply(client::Event::RemotePcs(vec![Pc { apps: None, ..pc(7, "attic", there()) }]));
        quiet(&mut bench, ["LOADING…", "ASKING ATTIC FOR ITS GAMES…"]);
        assert!(has(&page(&mut bench, vec![pc(7, "attic", there())]), "FROM ATTIC"));
        bench.apply(client::Event::RemotePcs(vec![Pc { apps: None, error: Some("request timed out".into()), ..pc(7, "attic", there()) }]));
        quiet(&mut bench, ["OFFLINE", "ATTIC DOES NOT ANSWER: REQUEST TIMED OUT"]);
    }

    #[test]
    fn what_is_not_on_the_page_of_the_game_is_for_this_computer() {
        let mut bench = Bench::new(true);
        bench.library.steam.game.remote.chosen.insert(GAME, 7);
        for app in [there(), RemoteApp { paused: true, queue: 0, ..there() }] {
            page(&mut bench, vec![pc(7, "attic", app)]);
            // The button of a row of the downloads, and the first line of the menu of a row or a cover.
            bench.with(|library, cx| assert_eq!(library.steam_primary(cx, GAME).label, "Play"));
            let sent = bench.with(|library, cx| library.apply_menu(cx, GAME, MenuAct::Main));
            assert!(sent.iter().any(|c| c.starts_with("Launch")) && !sent.iter().any(|c| c.starts_with("AskRemotePc")), "{sent:?}");
            assert!(bench.library.steam.game.remote.asked.is_none());
        }
    }

    #[test]
    fn the_button_tells_a_screen_reader_which_computer_it_is_for() {
        let mut bench = Bench::new(false);
        let mut name = |app: RemoteApp| {
            bench.library.steam.game.remote.chosen.insert(GAME, 7);
            bench.apply(client::Event::RemotePcs(vec![pc(7, "attic", app)]));
            let mut name = String::new();
            bench.with(|library, cx| name = library.steam_page_primary(cx, GAME).far.map_or(String::new(), |far| far.name));
            name
        };
        assert_eq!(name(there()), "Uninstall from attic");
        assert_eq!(name(absent()), "Install on attic");
        assert_eq!(name(RemoteApp { downloading: true, ..there() }), "Pause (attic)");
    }

    #[test]
    fn each_state_has_its_button_and_its_question() {
        let mut bench = Bench::new(false);
        bench.library.steam.game.remote.chosen.insert(GAME, 7);
        let mut of = |change: fn(&mut RemoteApp)| {
            let mut app = there();
            change(&mut app);
            bench.apply(client::Event::RemotePcs(vec![pc(7, "attic", app)]));
            let mut out = Default::default();
            bench.with(|library, cx| {
                let p = library.steam_page_primary(cx, GAME);
                out = (p.label, p.dead, p.status.map(|s| (s.text, s.part)));
            });
            let sent = asks(bench.with(|library, cx| {
                let primary = library.steam_page_primary(cx, GAME);
                library.steam_do(cx, GAME, &primary);
            }));
            bench.library.steam.game.remote.sent.clear();
            (out, bench.library.steam.game.remote.asked.take().map(|a| a.1), sent.len())
        };
        assert_eq!(of(|a| a.installed = false), (("Install", false, None), Some(Ask::Install(GAME)), 0));
        assert_eq!(of(|_| {}), (("Uninstall", false, None), Some(Ask::Uninstall(GAME)), 0));
        assert_eq!(of(|a| a.running = true), (("Uninstall", true, Some(("Running on attic".into(), None))), None, 0));
        assert_eq!(of(|a| (a.downloading, a.percent) = (true, 40)), (("Pause", false, Some(("Updating on attic".into(), Some(0.4)))), Some(Ask::Downloads(false)), 0));
        assert_eq!(of(|a| (a.paused, a.queue) = (true, 0)), (("Resume", false, Some(("Update Paused on attic".into(), Some(0.0)))), None, 1), "going on asks nothing");
        assert_eq!(of(|a| a.fetched = (0, 9)), (("Update", false, Some(("Update Required on attic".into(), None))), None, 1));
        assert_eq!(of(|a| (a.installed, a.queue, a.fetched) = (false, 1, (0, 9))), (("Download", false, Some(("Download Queued on attic".into(), None))), None, 1));
        assert_eq!(of(|a| a.uninstalling = true), (("Uninstall", true, Some(("Uninstalling on attic".into(), None))), None, 0));
    }

    #[test]
    fn a_question_names_both_and_goes_when_it_has_no_reason_left() {
        let mut bench = Bench::new(false);
        let ask = |bench: &mut Bench, ask| {
            bench.with(|library, cx| library.steam_ask_pc(cx, 7, ask, GAME));
            bench.frame(vec![]);
            texts(&bench.frame(vec![]).1).into_iter().map(|t| t.0).collect::<Vec<_>>().join("\n")
        };
        page(&mut bench, vec![pc(7, "attic", RemoteApp { downloading: true, ..there() })]);
        for what in [Ask::Uninstall(GAME), Ask::Pause(GAME), Ask::Downloads(false)] {
            let text = ask(&mut bench, what);
            let about: Vec<_> = text.lines().filter(|l| l.contains("Portal 2") && l.contains("attic")).collect();
            assert_eq!(about.len(), 1, "{what:?}: {text}");
            // Escape says no, and nothing is sent.
            let (sent, _) = bench.frame(vec![key(egui::Key::Escape)]);
            assert!(asks(sent).is_empty() && bench.library.steam.game.remote.asked.is_none());
        }
        assert!(ask(&mut bench, Ask::Uninstall(GAME)).contains("The files of the game on attic are removed."));
        // Somebody removed it there, then the computer signs out.
        page(&mut bench, vec![pc(7, "attic", absent())]);
        assert!(bench.library.steam.game.remote.asked.is_none());
        ask(&mut bench, Ask::Install(GAME));
        assert!(bench.library.steam.game.remote.asked.is_some());
        page(&mut bench, vec![]);
        assert!(bench.library.steam.game.remote.asked.is_none());
    }

    #[test]
    fn a_failure_is_told_once_and_sends_nothing() {
        let mut bench = Bench::new(false);
        page(&mut bench, vec![pc(7, "attic", RemoteApp { paused: true, queue: 0, ..there() })]);
        let resume = Ask::Resume(GAME);
        assert_eq!(asks(bench.with(|library, cx| library.steam_ask_pc(cx, 7, resume, GAME))).len(), 1);
        assert!(asks(bench.with(|library, cx| library.steam_ask_pc(cx, 7, resume, GAME))).is_empty(), "it is on its way");
        let failed = client::Event::RemotePcAsked { pc: 7, ask: resume, result: Err("request timed out".into()) };
        for _ in 0..2 {
            let sent = bench.with(|library, cx| library.on_event(&failed, cx));
            assert!(asks(sent).is_empty() && bench.library.steam.game.remote.sent.is_empty());
        }
    }

    #[test]
    fn the_session_is_told_while_the_page_is_open() {
        let mut bench = Bench::new(true);
        let looks = |sent: Vec<String>| sent.iter().filter(|c| *c == "LoadRemotePcs").count();
        assert_eq!(looks(bench.frame(vec![]).0), 1);
        assert_eq!(looks(bench.frame(vec![]).0), 0);
        let back = |bench: &mut Bench, seconds| bench.library.steam.game.remote.looked = Instant::now().checked_sub(Duration::from_secs(seconds));
        back(&mut bench, 6);
        assert_eq!(looks(bench.frame(vec![]).0), 0);
        // A download there is looked at more often.
        bench.apply(client::Event::RemotePcs(vec![pc(7, "attic", RemoteApp { downloading: true, ..there() })]));
        back(&mut bench, 6);
        assert_eq!(looks(bench.frame(vec![]).0), 1);
        bench.apply(client::Event::Link(client::Link::Offline));
        assert_eq!(looks(bench.frame(vec![]).0), 0);
    }

    #[test]
    fn a_text_for_the_button_has_two_lines() {
        let of = |label: &str, small: &str, small_first| Some(Lines { label: label.into(), small: small.into(), small_first });
        assert_eq!(lines("Install <on a<b>c>"), of("Install", "on a<b>c", false));
        assert_eq!(lines("Désinstaller de : <attic>"), of("Désinstaller de :", "attic", false));
        assert_eq!(lines("<在 a>b 上>安装"), of("安装", "在 a>b 上", true));
        assert_eq!(lines("Play"), None);
    }
}
