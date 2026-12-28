//! Steam's questions about the saves of a game that is about to start:
//! another computer isn't done with them, or they couldn't be synced.

use super::*;
use crate::steam::glyphs;
use model::{CloudElsewhere, CloudReport, CloudSession};
use ui::steam_style as s;

pub(super) struct Question {
    app: AppId,
    /// `None`: the saves couldn't be synced.
    elsewhere: Option<CloudElsewhere>,
    /// The start that waits for the answer. Without one the dialog only tells.
    args: Option<client::LaunchArgs>,
}

impl Question {
    /// For a start that the session held back, if its saves have no conflict.
    pub(super) fn about(report: &CloudReport, args: &client::LaunchArgs) -> Option<Self> {
        let elsewhere = report.errors.is_empty().then(|| report.elsewhere.first().cloned().unwrap_or_default());
        report.conflicts.is_empty().then(|| Self { app: report.app_id, elsewhere, args: Some(args.clone()) })
    }

    fn words(&self, name: &str) -> [String; 3] {
        let Some(other) = &self.elsewhere else {
            return [
                t!("Unable to Sync").into(),
                t!("Warning: syncing your {name} saves with the Steam Cloud has failed.", name = name),
                t!("If you start the game now, your earlier progress may be missing, or even lost for good.").into(),
            ];
        };
        let state = match other.state {
            CloudSession::Unknown => t!("unknown state"),
            CloudSession::Running => t!("app running"),
            CloudSession::Uploading => t!("upload in progress"),
            CloudSession::NotUploaded => t!("upload not started"),
            CloudSession::Suspended => t!("app suspended"),
        };
        if other.here {
            return [
                t!("Cloud Out of Date").into(),
                t!("Steam on this computer isn't done with {name} yet. ({state})", name = name, state = state),
                t!("Both would write to the same saves. Close the game in Steam and wait until its saves are in the cloud, or play anyway.").into(),
            ];
        }
        let machine = if other.machine.is_empty() { "?" } else { &other.machine };
        // shortcut: Steam gives the hour of the day here, which needs the local time; use it once `ui` has that.
        let when = if other.time == 0 { "?".into() } else { ui::ago(other.time) };
        // Steam's numbers for kinds of devices (`EGamingDeviceType`).
        let warning = match other.device {
            1 => t!("The last save of {name}, made on the PC \"{machine}\" ({when}), has not reached the cloud. ({state})", name = name, machine = machine, when = when, state = state),
            320 => t!("The last save of {name}, made in the car \"{machine}\" ({when}), has not reached the cloud. ({state})", name = name, machine = machine, when = when, state = state),
            528 => t!("The last save of {name}, made on the mobile device \"{machine}\" ({when}), has not reached the cloud. ({state})", name = name, machine = machine, when = when, state = state),
            544 => t!("The last save of {name}, made on the Steam Deck \"{machine}\" ({when}), has not reached the cloud. ({state})", name = name, machine = machine, when = when, state = state),
            _ => t!("The last save of {name}, made on \"{machine}\" ({when}), has not reached the cloud. ({state})", name = name, machine = machine, when = when, state = state),
        };
        [
            t!("Cloud Out of Date").into(),
            warning,
            t!("You can play anyway, but the two saves may clash once the earlier one arrives in the cloud.").into(),
        ]
    }
}

/// Why a sync failed, and for which file, if it is about one.
pub(super) fn error_text(name: &str, error: &str) -> String {
    if let Some(why) = error.strip_prefix("Couldn't reach Steam Cloud: ") {
        return t!("Couldn't reach Steam Cloud: {error}", error = i18n::tr_dyn(why));
    }
    let why = i18n::tr_dyn(error);
    t!("Steam Cloud: {error}", error = if name.is_empty() { why } else { format!("{}: {why}", file_name(name)) })
}

fn file_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Which saves found no room in the cloud, and why.
pub(crate) fn full(r: &CloudReport) -> Option<String> {
    let mut files = r.left_out.iter().take(3).map(|name| file_name(name)).collect::<Vec<_>>().join(", ");
    let n = r.left_out.len();
    if n > 3 {
        files.push_str(", …");
    }
    Some(match n {
        0 => return None,
        _ if r.max_files > 0 && r.cloud_files >= r.max_files => {
            t!("Steam Cloud is full for this game: {used} of {most} files. Only on this PC ({n}): {files}", used = r.cloud_files, most = r.max_files, n = n, files = files)
        }
        _ => t!("Steam Cloud is full for this game. Only on this PC ({n}): {files}", n = n, files = files),
    })
}

/// Where the newest saves of a game still are, if Steam Cloud waits for them.
pub(crate) fn waits_for(report: &CloudReport) -> Option<&'static str> {
    report.elsewhere.first().map(|other| match other.here {
        true => t!("Steam on this computer has not yet uploaded its changes to the Steam Cloud"),
        false => t!("Another device has not sent its changes to the Steam Cloud yet"),
    })
}

impl Library {
    /// What Steam last said about another computer, without a start that waits.
    pub(super) fn tell_cloud_elsewhere(&mut self, ctx: &Ctx, app: AppId) {
        let elsewhere = ctx.state.cloud.get(&app).and_then(|r| r.elsewhere.first().cloned());
        self.cloud_question = elsewhere.map(|other| Question { app, elsewhere: Some(other), args: None });
    }

    pub(super) fn cloud_question(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let Some(question) = &self.cloud_question else { return };
        let name = ctx.state.app_name(question.app).unwrap_or_default();
        let [title, warning, more] = question.words(name);
        let play = question.args.is_some();
        let (yes, no) = (t!("Play anyway"), if play { t!("Cancel") } else { t!("OK") });
        let mut answer = ui.input(|i| i.key_pressed(egui::Key::Escape)).then_some(false);
        w::modal(ui.ctx(), egui::Id::unique(("cloud-question", question.app))).show(ui.ctx(), |ui| {
            if ui::steam(t) {
                ui.set_width(s::dialog_width(ui.ctx(), 600.0));
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (mark, _) = ui.allocate_exact_size(egui::Vec2::splat(30.0), Sense::hover());
                    glyphs::paint(ui, mark, glyphs::NOTICE, Color32::WHITE);
                    ui.vertical(|ui| {
                        ui.add_space(1.0); // its line is 28 high, in the middle of the mark
                        s::dialog_title(ui, &title, false);
                    });
                });
                s::gap(ui, 4.0);
                s::dialog_warning(ui, &warning);
                s::gap(ui, 32.0);
                s::dialog_text(ui, &more);
                s::gap(ui, 32.0);
                // The keyboard opens on "Cancel", so that a second Enter of the start doesn't answer.
                let all = [(yes, s::Look::Blue, true), (no, if play { s::Look::Grey } else { s::Look::Blue }, true)];
                let shown = if play { &all[..] } else { &all[1..] };
                if let Some(i) = s::dialog_choice(ui, shown, Some(shown.len() - 1)) {
                    answer = Some(i + 1 < shown.len());
                }
            } else {
                ui.set_width(s::dialog_width(ui.ctx(), 520.0));
                ui.horizontal(|ui| {
                    ui.label(w::text(icons::WARNING, 26.0, t.away));
                    ui.label(w::text_bold(&title, 19.0, t.text));
                });
                ui.add_space(6.0);
                ui.add(egui::Label::new(w::text_semibold(&warning, 14.0, t.text)).wrap());
                ui.add_space(6.0);
                ui.add(egui::Label::new(w::text(&more, 13.5, t.text_dim)).wrap());
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    if play && w::button(ui, t, Some(icons::PLAY), yes, w::Kind::Secondary, w::Size::Md).clicked() {
                        answer = Some(true);
                    }
                    let button = w::button(ui, t, None, no, if play { w::Kind::Ghost } else { w::Kind::Primary }, w::Size::Md);
                    w::autofocus(&button, true);
                    if button.clicked() {
                        answer = Some(false);
                    }
                });
            }
        });
        let Some(answer) = answer else { return };
        let Some(Question { app, elsewhere, args: Some(args) }) = self.cloud_question.take() else { return };
        let install_dir = ctx.local.games.iter().find(|g| g.app_id == app).map(|g| g.install_dir.clone()).filter(|_| answer);
        self.launch_answer = Some((app, install_dir.is_some()));
        let Some(install_dir) = install_dir else { return };
        ctx.send(match elsewhere {
            // All of it again: the saves may have arrived by now.
            Some(_) => Command::Launch { app_id: app, install_dir, args: client::LaunchArgs { cloud_anyway: true, ..args } },
            None => Command::LaunchWithoutCloud { app_id: app, install_dir, args },
        });
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui::{Event, Key, Pos2, Shape};

    pub(in super::super) struct Bench {
        egui: egui::Context,
        theme: Theme,
        pub state: client::State,
        pub local: local::LocalState,
        pub library: Library,
        size: egui::Vec2,
        toasts: Vec<String>,
    }

    impl Bench {
        pub fn new(theme: Theme) -> Self {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            theme.apply(&egui);
            let app = model::OwnedApp { app_id: 292030, name: "The Witcher 3".into(), kind: "game".into(), ..Default::default() };
            let state = client::State { apps: Some([(292030, app)].into_iter().collect()), ..Default::default() };
            let game = InstalledGame {
                app_id: 292030, name: "The Witcher 3".into(), install_dir: "/games/witcher".into(), library: PathBuf::new(), size_on_disk: 0, last_updated: None, last_update_bytes: None,
                last_played: None, playtime_minutes: None, state: model::InstallState::Installed,
            };
            let local = local::LocalState { games: vec![game], ..Default::default() };
            Self { library: Library { egui: Some(egui.clone()), ..Default::default() }, egui, theme, state, local, size: vec2(1268.0, 1384.0), toasts: Vec::new() }
        }

        pub fn with(&mut self, f: impl FnOnce(&mut Library, &mut Ctx)) -> Vec<Command> {
            let (sender, mut sent) = tokio::sync::mpsc::unbounded_channel();
            let client = client::Client::from_sender(sender);
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            f(&mut self.library, &mut Ctx::new(&self.state, &self.local, &self.theme, 1.0, &client, &mut registry, &mut actions));
            self.toasts.extend(actions.into_iter().filter_map(|a| if let extensions::Action::Toast(text) = a { Some(text) } else { None }));
            std::iter::from_fn(|| sent.try_recv().ok()).collect()
        }

        /// The session has held a start back.
        fn hold(&mut self, report: CloudReport) {
            self.report(report, Some(client::LaunchArgs::user("-novid")));
        }

        fn report(&mut self, report: CloudReport, held_launch: Option<client::LaunchArgs>) {
            let event = client::Event::CloudReport { report, held_launch };
            self.state.apply(&event);
            self.with(|library, ctx| extensions::Extension::on_event(library, &event, ctx));
        }

        /// A frame: its texts with their places, and what the client was asked for.
        fn frame(&mut self, events: Vec<Event>) -> (Vec<(String, egui::Rect)>, Vec<Command>) {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)), events, ..Default::default() };
            let (egui, mut texts) = (self.egui.clone(), Vec::new());
            let sent = self.with(|library, ctx| {
                let mut out = egui.run_ui(input, |ui| library.background_dialogs(ui, ctx, false));
                out.textures_delta.clear();
                for s in &out.shapes {
                    if let Shape::Text(t) = &s.shape {
                        let seen = t.visual_bounding_rect().intersect(s.clip_rect);
                        if seen.is_positive() {
                            texts.push((t.galley.text().to_string(), seen));
                        }
                    }
                }
            });
            (texts, sent)
        }

        pub fn press(&mut self, label: &str) -> Vec<Command> {
            self.frame(vec![]);
            let at = self.frame(vec![]).0.into_iter().find(|t| t.0.ends_with(label)).unwrap_or_else(|| panic!("no {label}")).1.center();
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)]].map(|events| self.frame(events).1).into_iter().flatten().collect()
        }
    }

    fn elsewhere() -> CloudReport {
        let other = CloudElsewhere { machine: "attic".into(), state: CloudSession::Running, time: 0, device: 544, here: false };
        CloudReport { app_id: 292030, elsewhere: vec![other], ..Default::default() }
    }

    pub(in super::super) fn steam() -> Theme {
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }
    }

    #[test]
    fn another_computer_is_named_and_the_player_decides() {
        for theme in [steam(), Theme::default()] {
            let mut bench = Bench::new(theme);
            bench.hold(elsewhere());
            assert!(bench.library.launch_dialog_pending());
            bench.frame(vec![]);
            let texts: Vec<_> = bench.frame(vec![]).0.into_iter().map(|t| t.0).collect();
            assert!(texts.iter().any(|t| t == "Cloud Out of Date"));
            let line = "The last save of The Witcher 3, made on the Steam Deck \"attic\" (?), has not reached the cloud. (app running)";
            assert!(texts.iter().any(|t| t == line), "{texts:?}");
            let sent = bench.press("Play anyway");
            assert!(matches!(&sent[..], [Command::Launch { app_id: 292030, args, .. }] if args.cloud_anyway && args.user == "-novid"));
            assert!(!bench.library.launch_dialog_pending());
            assert_eq!(bench.library.launch_answer.take(), Some((292030, true)));

            bench.hold(elsewhere());
            assert!(bench.press("Cancel").is_empty() && !bench.library.launch_dialog_pending());
            assert_eq!(bench.library.launch_answer.take(), Some((292030, false)), "the small window about the start closes");
        }
    }

    #[test]
    fn the_notice_about_steam_drm_ends_a_start_too() {
        let mut bench = Bench::new(steam());
        let escape = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        for escaped in [false, true] {
            bench.library.dialog = Some(Dialog::DrmNotice { id: 292030, install_dir: PathBuf::new(), args: Default::default() });
            assert!(bench.frame(vec![]).1.is_empty() && bench.library.launch_answer.is_none());
            let sent = if escaped { bench.frame(vec![escape.clone()]).1 } else { bench.press("Cancel") };
            assert!(sent.is_empty() && !bench.library.launch_dialog_pending());
            assert_eq!(bench.library.launch_answer.take(), Some((292030, false)));
        }
    }

    #[test]
    fn a_second_enter_does_not_start_the_game() {
        let mut bench = Bench::new(steam());
        bench.hold(elsewhere());
        bench.frame(vec![]);
        bench.frame(vec![]);
        let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let sent: Vec<_> = [enter(true), enter(false)].map(|e| bench.frame(vec![e]).1).into_iter().flatten().collect();
        assert!(sent.is_empty() && !bench.library.launch_dialog_pending(), "Cancel had the keyboard");
        bench.hold(elsewhere());
        bench.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        assert!(!bench.library.launch_dialog_pending());
    }

    #[test]
    fn saves_that_could_not_be_synced_have_their_own_question() {
        let mut bench = Bench::new(steam());
        bench.hold(CloudReport { app_id: 292030, errors: vec![(String::new(), "busy".into())], ..Default::default() });
        let sent = bench.press("Play anyway");
        assert!(matches!(&sent[..], [Command::LaunchWithoutCloud { app_id: 292030, .. }]));

        // A conflict keeps the question it had.
        let conflicts = vec![model::CloudConflict::default()];
        bench.hold(CloudReport { app_id: 292030, conflicts, errors: vec![(String::new(), "busy".into())], ..Default::default() });
        assert!(bench.library.cloud_question.is_none() && bench.library.cloud_hold.is_some());
        assert!(bench.toasts.is_empty(), "the question says it");
    }

    #[test]
    fn the_answer_to_a_conflict_is_about_the_saves_that_were_shown() {
        for (choice, keep) in [(1, client::cloud::Keep::Cloud), (2, client::cloud::Keep::Here(7))] {
            let mut bench = Bench::new(steam());
            let report = |change| CloudReport { app_id: 292030, change, conflicts: vec![Default::default()], ..Default::default() };
            bench.hold(report(7));
            // Aurora looks again while the dialog is open.
            bench.report(report(8), None);
            let sent = bench.with(|library, ctx| library.settle_saves(ctx, choice));
            assert!(matches!(&sent[..], [Command::CloudSync { keep: Some(answer), then_launch: Some(_), .. }] if *answer == keep), "{sent:?}");
            assert_eq!(bench.library.launch_answer, Some((292030, true)));
        }
    }

    #[test]
    fn a_conflict_after_a_game_is_told_once() {
        let mut bench = Bench::new(steam());
        let conflict = || CloudReport { app_id: 292030, conflicts: vec![Default::default()], ..Default::default() };
        // The end of the game, and two tries by Aurora itself.
        for _ in 0..3 {
            bench.report(conflict(), None);
        }
        assert!(matches!(&bench.toasts[..], [one] if one.starts_with("The Witcher 3: ")), "{:?}", bench.toasts);
        bench.report(CloudReport { app_id: 292030, ..Default::default() }, None);
        bench.report(conflict(), None);
        assert_eq!(bench.toasts.len(), 2, "a new one");
    }

    #[test]
    fn an_error_names_its_file() {
        let mut bench = Bench::new(steam());
        for (name, error) in [("%GameInstall%saves/a.sav", "Steam didn't accept the file"), ("", "completing cloud batch: busy")] {
            bench.report(CloudReport { app_id: 292030, errors: vec![(name.into(), error.into())], ..Default::default() }, None);
        }
        assert_eq!(bench.toasts, ["Steam Cloud: a.sav: Steam didn't accept the file", "Steam Cloud: completing cloud batch: busy"]);
    }

    #[test]
    fn a_full_cloud_is_told_in_one_line() {
        let report = |n: u32, cloud_files, max_files| CloudReport { left_out: (1..=n).map(|n| format!("%GameInstall%saves/{n}.sav")).collect(), cloud_files, max_files, ..Default::default() };
        assert_eq!(full(&report(0, 20, 20)), None);
        assert_eq!(full(&report(300, 20, 20)).unwrap(), "Steam Cloud is full for this game: 20 of 20 files. Only on this PC (300): 1.sav, 2.sav, 3.sav, …");
        // There are places left, so the bytes are used up. Or nobody knows how many there are.
        for (there, most) in [(4, 20), (4, 0)] {
            assert_eq!(full(&report(1, there, most)).unwrap(), "Steam Cloud is full for this game. Only on this PC (1): 1.sav");
        }
    }

    #[test]
    fn steam_on_this_computer_is_not_called_another_one() {
        let mut bench = Bench::new(steam());
        let mut report = elsewhere();
        report.elsewhere[0].here = true;
        bench.hold(report);
        bench.frame(vec![]);
        let texts = bench.frame(vec![]).0;
        assert!(texts.iter().any(|t| t.0 == "Steam on this computer isn't done with The Witcher 3 yet. (app running)"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.0.contains("attic")));
    }

    #[test]
    fn a_question_fits_into_a_small_window() {
        for (theme, size) in [steam(), Theme::default()].into_iter().flat_map(|t| [vec2(400.0, 800.0), vec2(300.0, 460.0)].map(|size| (t.clone(), size))) {
            for conflict in [false, true] {
                let mut bench = Bench::new(theme.clone());
                bench.size = size;
                let mut report = elsewhere();
                if conflict {
                    report.conflicts = vec![model::CloudConflict { name: "a.sav".into(), ..Default::default() }];
                }
                bench.hold(report);
                bench.frame(vec![]);
                let texts = bench.frame(vec![]).0;
                assert!(texts.iter().any(|t| t.0 == "Cancel"));
                let window = egui::Rect::from_min_size(Pos2::ZERO, size);
                for (text, place) in texts {
                    assert!(window.contains_rect(place), "{text:?} at {place:?} in {size:?}");
                }
            }
        }
    }

    #[test]
    fn without_a_start_the_dialog_only_tells() {
        let mut bench = Bench::new(steam());
        bench.state.cloud.insert(292030, elsewhere());
        bench.with(|library, ctx| library.tell_cloud_elsewhere(ctx, 292030));
        bench.frame(vec![]);
        assert!(!bench.frame(vec![]).0.iter().any(|t| t.0 == "Play anyway"));
        assert!(bench.press("OK").is_empty() && bench.library.cloud_question.is_none());
    }

    #[test]
    fn the_dialog_has_the_places_of_steams() {
        let mut bench = Bench::new(steam());
        bench.hold(elsewhere());
        bench.frame(vec![]);
        let texts = bench.frame(vec![]).0;
        let left = |start: &str| texts.iter().find(|t| t.0.starts_with(start)).unwrap().1.left().round();
        // 600 wide with 24 around it, in the middle of the window; the title after a mark of 30 and a gap of 8.
        let edge = (1268.0 - 648.0) / 2.0 + 24.0;
        let wide = bench.egui.memory(|m| m.area_rect(egui::Id::unique(("cloud-question", 292030u32)))).unwrap().width();
        assert_eq!(wide, 648.0);
        // The box around a text reaches a little over its first letter.
        let near = |start: &str, at: f32| assert!((left(start) - edge - at).abs() <= 3.0, "{start}: {}", left(start) - edge);
        near("The last save", 0.0);
        near("You can play anyway", 0.0);
        near("Cloud Out", 38.0);
        let right = texts.iter().find(|t| t.0 == "Cancel").unwrap().1.center().x;
        assert!(right > edge + 500.0, "the buttons stand at the right");
    }
}
