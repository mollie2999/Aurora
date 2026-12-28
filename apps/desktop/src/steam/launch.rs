//! Small windows of the client: a game that starts, a product key, the
//! question before exiting.

use super::cover::{self, Cover};
use super::shell;
use crate::app::{Activate, ExitAnswer, SteamApp};
use crate::launch_popup::{self, Stage};
use client::Command;
use egui::{Align, Color32, Context, Key, Rect, Ui, UiBuilder, ViewportBuilder, pos2, vec2};
use extensions::Action;
use i18n::t;
use model::{AppId, art};
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// The window of a game that starts.
const SIZE: [f32; 2] = [600.0, 286.0];

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {}

// ---------- a game that starts ----------

/// What goes on with the game, and how far it is if that is known.
fn progress(state: &client::State, id: AppId, stage: &Stage) -> (String, Option<f32>) {
    let text = match stage {
        Stage::Running(_) => t!("Running").into(),
        Stage::Failed(e) => i18n::tr_dyn(e.as_str()),
        Stage::Launching if state.cloud_syncing.contains(&id) => t!("Synchronizing with Steam Cloud").into(),
        Stage::Launching => match (state.install_script.get(&id), state.shader_compiling.get(&id)) {
            (Some(step), _) => format!("{} {step}", t!("Running install script…")),
            (_, Some((done, total))) if *total > 0 => return (t!("Compiling shaders…").into(), Some((*done).min(*total) as f32 / *total as f32)),
            _ => t!("Preparing to launch…").into(),
        },
    };
    (text, None)
}

/// "Launching…", in place of `launch_popup::show`.
pub fn popup(app: &mut SteamApp, ctx: &Context) -> bool {
    let now = ctx.input(|i| i.time);
    if app.launch_popup.as_ref().is_some_and(|p| p.is_over(now)) {
        app.launch_popup = None;
    }
    let Some(p) = &app.launch_popup else { return true };
    let id = p.app_id;
    let status = progress(&app.state, id, &p.stage);
    let builder = ViewportBuilder::default()
        .with_title(t!("Launching…"))
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(crate::chrome::system_frame(ctx))
        .with_always_on_top()
        .with_icon(std::sync::Arc::new(ui::brand::window_icon(64)));
    let mut pick = None;
    ctx.show_viewport_immediate(launch_popup::window_id(), builder, |ui, _| {
        let all = ui.max_rect();
        s::dialog_ground(ui.painter(), all);
        crate::chrome::drag_area(ui, all, false);
        pick = starting(ui, all, id, &p.name, &status, &p.stage);
        let crossed = !crate::chrome::system_frame(ui.ctx()) && shell::close_button(ui, all.right_top());
        if crossed || ui.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
            pick = Some(Pick::Close);
        }
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(250));
    match pick {
        None => return true,
        Some(Pick::Close) => {}
        Some(Pick::Stop) => app.client.send(Command::StopGame { app_id: id }),
        Some(Pick::Open) => {
            app.apply_actions(ctx, vec![Action::Navigate { page: "library".into(), arg: Some(id.to_string()) }]);
            app.steam.settings.to_main = true;
        }
    }
    app.launch_popup = None;
    true
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pick {
    Open,
    Stop,
    Close,
}

/// What is in the window: the cover at the left, the words and the buttons beside it.
fn starting(ui: &mut Ui, all: Rect, id: AppId, name: &str, status: &(String, Option<f32>), stage: &Stage) -> Option<Pick> {
    let failed = matches!(stage, Stage::Failed(_));
    let picture = Rect::from_min_size(all.min + vec2(28.0, 42.0), vec2(148.0, 222.0));
    let capsule = art::capsule(id);
    cover::show(ui, picture, &Cover { id, name, picture: &capsule, ..Default::default() }, false);

    let room = Rect::from_min_max(pos2(picture.right() + 20.0, picture.top() + 8.0), all.right_bottom() - vec2(28.0, 42.0));
    let head = if failed { t!("Something went wrong") } else { t!("Starting game") };
    s::line(ui.painter(), pos2(room.left(), room.top() + 10.0), Align::Min, head, w::font(16.0), s::TEXT);
    let (title, _) = shell::text(ui, name, w::font_bold(28.0), room.width());
    s::galley(ui.painter(), pos2(room.left(), room.top() + 38.0), Align::Min, title, Color32::WHITE);

    let row = room.with_min_y(room.bottom() - 32.0);
    let mut words = room.with_min_y(room.top() + 70.0).with_max_y(row.top() - 8.0);
    if !failed && status.1.is_none() {
        s::busy_ring(ui, pos2(words.left() + 8.0, words.top() + 9.0), 6.5, 2.0);
        words.min.x += 24.0;
    }
    // An error can be longer than the room for it.
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-launch-words").max_rect(words));
    egui::ScrollArea::vertical().auto_shrink(false).show(&mut inner, |ui| {
        ui.add(egui::Label::new(w::text(&status.0, 14.0, if failed { hex(0xd75a5a) } else { s::TEXT_DIM })).wrap());
    });
    if let Some(part) = status.1 {
        let bar = Rect::from_min_size(pos2(room.left(), room.top() + 98.0), vec2(room.width(), 6.0));
        ui.painter().rect_filled(bar, 3, s::MENU);
        ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * part.clamp(0.0, 1.0)), 3, s::BLUE);
    }

    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-launch-buttons").max_rect(row).layout(egui::Layout::left_to_right(Align::Min)));
    inner.spacing_mut().item_spacing.x = 14.0;
    let open = s::button_sized(&mut inner, t!("Open Aurora"), s::Look::Grey, 32.0, 14.0, 140.0).clicked();
    // Steam has no way to stop the start here. A game that is up is not ended
    // from this window: its page asks first.
    let (other, does) = if matches!(stage, Stage::Launching) { (t!("Cancel"), Pick::Stop) } else { (t!("Close"), Pick::Close) };
    let left = s::button_sized(&mut inner, other, s::Look::Grey, 32.0, 14.0, 100.0).clicked();
    if open { Some(Pick::Open) } else { left.then_some(does) }
}

// ---------- a product key ----------

/// "Activate a Product on Steam". Steam draws it outside of the files that were
/// read, so only its words are Steam's; the rest is that of its other dialogs.
pub fn activate_dialog(app: &mut SteamApp, ctx: &Context) -> bool {
    let Some(dialog) = &mut app.activate else { return true };
    let mut send = None;
    let modal = w::modal(ctx, egui::Id::unique("steam-activate")).show(ctx, |ui| key_dialog(ui, dialog, &mut send));
    let close = modal.inner || modal.should_close() && !dialog.busy;
    if let Some(key) = send {
        app.client.send(Command::ActivateKey { key });
    }
    if close {
        app.activate = None;
    }
    true
}

/// Steam's title for a refusal, and what it says about it where that helps more
/// than Aurora's own sentence.
fn refusal(error: &str) -> (&'static str, Option<&'static str>) {
    match error {
        "That key isn't valid" => (
            t!("Invalid Product Code"),
            Some(t!("Steam doesn't recognize this product code. Compare it with what you typed: I, L and 1 are easy to confuse, and so are V and Y, or 0 and O.")),
        ),
        "That key has already been used" => (t!("Duplicate Product Code"), None),
        "You already own this product" => (t!("Product Already In Library"), None),
        "This product isn't available in your region" => (t!("Not Available|steam"), None),
        "This needs a game you don't own (for example, the base game)" => (t!("This Product Needs the Base Game"), None),
        "Too many attempts. Try again in an hour" => (t!("Too Many Activation Attempts"), None),
        _ => (t!("Purchase Error"), None),
    }
}

/// Whether it is to be closed. `send`: the key that is to be activated.
fn key_dialog(ui: &mut Ui, dialog: &mut Activate, send: &mut Option<String>) -> bool {
    ui.set_width(s::dialog_width(ui.ctx(), 480.0));
    match &dialog.result {
        Some(Ok(items)) => {
            s::dialog_body(ui, |ui| {
                s::dialog_title(ui, t!("Activation Successful!"), false);
                s::dialog_text(ui, t!("Your product activation code has successfully been activated. This product or products are now permanently associated with your Steam account."));
                ui.add_space(8.0);
                for item in items {
                    ui.add(egui::Label::new(w::text(item, 14.0, Color32::WHITE)).wrap());
                }
            });
            s::dialog_buttons(ui, &[(t!("Close"), s::Look::Blue, true)]).is_some()
        }
        Some(Err(e)) => {
            let (title, text) = refusal(e);
            s::dialog_body(ui, |ui| {
                s::dialog_title(ui, title, true);
                s::dialog_text(ui, &text.map_or_else(|| i18n::tr_dyn(e), String::from));
            });
            match s::dialog_buttons(ui, &[(t!("Try again"), s::Look::Blue, true), (t!("Cancel"), s::Look::Grey, true)]) {
                Some(0) => {
                    dialog.result = None;
                    false
                }
                picked => picked.is_some(),
            }
        }
        None => {
            s::dialog_body(ui, |ui| {
                s::dialog_title(ui, t!("Activate a product on Steam|title"), false);
                s::dialog_text(ui, t!("Enter a product key from a retail box, a bundle or a gift email."));
            });
            ui.add_space(12.0);
            let width = ui.available_width();
            let field = ui.add_enabled_ui(!dialog.busy, |ui| s::input(ui, &mut dialog.key, "XXXXX-XXXXX-XXXXX", width, false)).inner;
            w::autofocus(&field, dialog.key.is_empty());
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let ready = dialog.key.trim().len() >= 5 && !dialog.busy;
            let label = if dialog.busy { t!("Activating…") } else { t!("Activate") };
            let picked = s::dialog_buttons(ui, &[(label, s::Look::Blue, ready), (t!("Cancel"), s::Look::Grey, !dialog.busy)]);
            if ready && (picked == Some(0) || enter) {
                dialog.busy = true;
                *send = Some(dialog.key.trim().to_owned());
            }
            picked == Some(1)
        }
    }
}

// ---------- before exiting ----------

/// The question before exiting while something downloads or a game runs whose
/// saves Aurora sends, then what the exit waits for. Steam stops the download
/// and exits; Aurora can go on without its window.
pub fn exit_dialog(app: &mut SteamApp, ctx: &Context) -> bool {
    if let Some(wait) = &app.exit_wait {
        if app.exit_wait_hidden(wait) {
            return true;
        }
        let text = app.exit_waits_for(wait);
        let couch = app.bigpicture.active;
        let modal = w::modal(ctx, egui::Id::unique("steam-exit-wait")).show(ctx, |ui| exit_wait(ui, wait.title(), &text, wait.skip(), couch));
        match modal.inner {
            Some(0) => app.end_wait(ctx),
            Some(_) => app.exit_wait = None,
            None if modal.should_close() => app.exit_wait = None,
            None => {}
        }
        return true;
    }
    if !app.confirm_exit {
        return true;
    }
    let (reasons, tray) = (app.exit_reasons(), app.tray.available());
    let modal = w::modal(ctx, egui::Id::unique("steam-confirm-exit")).show(ctx, |ui| exit_question(ui, &reasons, tray));
    let answer = match modal.inner {
        Some(0) => Some(ExitAnswer::Exit),
        Some(1) => Some(ExitAnswer::Tray),
        Some(_) => Some(ExitAnswer::Stay),
        None => modal.should_close().then_some(ExitAnswer::Stay),
    };
    if let Some(answer) = answer {
        app.answer_exit(ctx, answer);
    }
    true
}

/// Steam's window "Shutdown". Its text names only what goes on; which saves
/// these are, and what happens to them otherwise, is Aurora's. `couch`: it opens
/// with the keyboard on "Cancel", for a controller.
fn exit_wait(ui: &mut Ui, title: &str, text: &str, skip: &str, couch: bool) -> Option<usize> {
    ui.set_width(s::dialog_width(ui.ctx(), 552.0));
    s::dialog_body(ui, |ui| {
        s::dialog_title(ui, title, false);
        ui.horizontal(|ui| {
            let (ring, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
            s::busy_ring(ui, ring.center(), 8.0, 2.0);
            s::dialog_text(ui, t!("Finishing Steam Cloud sync…"));
        });
        ui.add_space(8.0);
        ui.add(egui::Label::new(w::text(text, 14.0, s::TEXT_DIM)).wrap());
    });
    s::dialog_choice(ui, &[(skip, s::Look::Blue, true), (t!("Cancel"), s::Look::Grey, true)], couch.then_some(1))
}

fn exit_question(ui: &mut Ui, reasons: &[String], tray: bool) -> Option<usize> {
    ui.set_width(s::dialog_width(ui.ctx(), 600.0));
    s::dialog_body(ui, |ui| {
        s::dialog_title(ui, t!("Exit Aurora"), false);
        for (i, text) in reasons.iter().enumerate() {
            if i > 0 {
                ui.add_space(12.0);
            }
            s::dialog_text(ui, text);
        }
    });
    // Without a tray icon the window is minimized instead.
    let on = if tray { t!("Continue in the tray") } else { t!("Minimize and continue") };
    s::dialog_buttons(ui, &[(t!("Exit"), s::Look::Blue, true), (on, s::Look::Grey, true), (t!("Cancel"), s::Look::Grey, true)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Shape;

    /// The texts and the rectangles of the second frame of a window of `size`.
    fn painted(size: [f32; 2], mut add: impl FnMut(&mut Ui)) -> (Vec<String>, Vec<Rect>) {
        let ctx = Context::default();
        ui::install_fonts(&ctx);
        ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
        let (mut texts, mut rects) = (Vec::new(), Vec::new());
        for i in 0..2 {
            let screen = Rect::from_min_size(egui::Pos2::ZERO, size.into());
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(i as f64), ..Default::default() }, |ui| add(ui));
            out.textures_delta.clear();
            (texts, rects) = (Vec::new(), Vec::new());
            for shape in out.shapes {
                match shape.shape {
                    Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                    Shape::Rect(r) => rects.push(r.rect),
                    _ => {}
                }
            }
        }
        (texts, rects)
    }

    #[test]
    fn a_start_tells_what_goes_on() {
        let mut state = client::State::default();
        let said = |state: &client::State, stage: Stage| progress(state, 620, &stage);
        assert_eq!(said(&state, Stage::Launching), ("Preparing to launch…".into(), None));
        state.shader_compiling.insert(620, (20, 80));
        assert_eq!(said(&state, Stage::Launching), ("Compiling shaders…".into(), Some(0.25)));
        state.install_script.insert(620, "DirectX".into());
        assert_eq!(said(&state, Stage::Launching), ("Running install script… DirectX".into(), None));
        state.cloud_syncing.insert(620);
        assert_eq!(said(&state, Stage::Launching).0, "Synchronizing with Steam Cloud");
        assert_eq!(said(&state, Stage::Running(0.0)).0, "Running");
        assert_eq!(said(&state, Stage::Failed("No".into())).0, "No");
    }

    #[test]
    fn the_window_of_a_start_has_steams_places() {
        let all = Rect::from_min_size(egui::Pos2::ZERO, SIZE.into());
        let (texts, rects) = painted(SIZE, |ui| {
            s::dialog_ground(ui.painter(), all);
            assert_eq!(starting(ui, all, 620, "Portal 2", &("Preparing to launch…".into(), None), &Stage::Launching), None);
        });
        assert!(["Starting game", "Portal 2", "Preparing to launch…", "Open Aurora", "Cancel"].iter().all(|t| texts.iter().any(|s| s == t)), "{texts:?}");
        assert!(rects.contains(&all));
        assert!(rects.iter().any(|r| r.left_bottom() == pos2(196.0, 244.0) && r.height() == 32.0), "{rects:?}");
    }

    #[test]
    fn a_game_that_runs_is_not_ended_from_here() {
        let all = Rect::from_min_size(egui::Pos2::ZERO, SIZE.into());
        let at = pos2(390.0, 228.0);
        for (stage, label, pick) in [(Stage::Launching, "Cancel", Pick::Stop), (Stage::Running(0.0), "Close", Pick::Close), (Stage::Failed("No".into()), "Close", Pick::Close)] {
            let ctx = Context::default();
            ui::install_fonts(&ctx);
            ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
            let status = progress(&client::State::default(), 620, &stage);
            let mut got = None;
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for (i, events) in [vec![], vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)]].into_iter().enumerate() {
                let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(all), time: Some(i as f64 * 0.1), events, ..Default::default() }, |ui| {
                    got = got.or(starting(ui, all, 620, "Portal 2", &status, &stage));
                });
                out.textures_delta.clear();
                assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == label)), "{label}");
            }
            assert_eq!(got, Some(pick), "{label}");
        }
    }

    #[test]
    fn a_long_error_can_be_read_to_its_end() {
        let all = Rect::from_min_size(egui::Pos2::ZERO, SIZE.into());
        let error = "Steam Cloud couldn't be reached and the saves of this game may be older. ".repeat(6) + "The end.";
        let (texts, rects) = painted(SIZE, |ui| _ = starting(ui, all, 620, "Portal 2", &(error.clone(), None), &Stage::Failed(error.clone())));
        assert!(texts.contains(&error), "not cut: {texts:?}");
        // The bar beside it, over the buttons.
        assert!(rects.iter().any(|r| r.right() > 555.0 && r.top() >= 120.0 && r.bottom() <= 205.0 && r.height() > 20.0 && r.width() < 15.0), "{rects:?}");
    }

    #[test]
    fn a_refused_key_has_steams_title() {
        let said = |result| {
            let mut dialog = Activate { key: "AAAAA-BBBBB-CCCCC".into(), result, ..Default::default() };
            painted([700.0, 600.0], |ui| assert!(!key_dialog(ui, &mut dialog, &mut None))).0
        };
        assert_eq!(said(Some(Err("That key isn't valid".into())))[0], "Invalid Product Code");
        assert_eq!(said(Some(Err("something else".into())))[..2], ["Purchase Error", "something else"]);
        let done = said(Some(Ok(vec!["Portal 2".into()])));
        assert!(done[0] == "Activation Successful!" && done.contains(&"Portal 2".into()), "{done:?}");
        assert!(said(None).contains(&"AAAAA-BBBBB-CCCCC".into()));
    }

    #[test]
    fn an_exit_that_waits_can_be_ended_or_called_off() {
        let (texts, _) = painted([800.0, 600.0], |ui| assert_eq!(exit_wait(ui, "Shutdown", "The saves of Portal 2", "Exit Now", false), None));
        assert_eq!(texts[..3], ["Shutdown", "Finishing Steam Cloud sync…", "The saves of Portal 2"]);
        assert!(["Exit Now", "Cancel"].iter().all(|label| texts[3..].iter().any(|t| t == label)), "{texts:?}");
        let reasons = ["Hades is still downloading.".to_owned(), "Portal 2 is still running.".to_owned()];
        let (texts, _) = painted([800.0, 600.0], |ui| assert_eq!(exit_question(ui, &reasons, true), None));
        assert!(texts[1..3] == reasons, "{texts:?}");
    }

    #[test]
    fn in_big_picture_the_wait_opens_on_cancel() {
        let answer = |couch, keys: &[egui::Key]| {
            let (ctx, mut got) = (Context::default(), None);
            ui::install_fonts(&ctx);
            ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
            for key in [None, None].into_iter().chain(keys.iter().flat_map(|key| [Some(*key), None])) {
                let events = [true, false].map(|pressed| key.map(|key| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }));
                let input = egui::RawInput { events: events.into_iter().flatten().collect(), ..Default::default() };
                ctx.run_ui(input, |ui| got = got.or(exit_wait(ui, "Turn Off System", "The saves of Portal 2", "Turn Off System", couch))).textures_delta.clear();
            }
            got
        };
        assert_eq!(answer(true, &[egui::Key::Enter]), Some(1));
        assert_eq!(answer(true, &[egui::Key::Tab, egui::Key::Enter]), Some(0));
        assert_eq!(answer(false, &[egui::Key::Enter]), None);
    }

    #[test]
    fn the_buttons_stand_under_each_other_in_a_narrow_window() {
        // The grey ones: the blue one is a gradient, not a rectangle.
        let buttons = |width: f32| {
            let (_, rects) = painted([width, 600.0], |ui| _ = exit_question(ui, &["Portal 2 is still downloading.".into()], true));
            rects.into_iter().filter(|r| r.height() == 32.0).collect::<Vec<_>>()
        };
        let wide = buttons(700.0);
        assert!(wide.len() == 2 && wide[0].top() == wide[1].top(), "{wide:?}");
        let narrow = buttons(400.0);
        assert!(narrow.len() == 2 && narrow.iter().all(|r| r.width() == 336.0) && narrow[0].left() == narrow[1].left(), "{narrow:?}");
    }
}
