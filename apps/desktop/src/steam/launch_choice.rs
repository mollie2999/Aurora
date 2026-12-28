//! "Select Launch Option": which of its programs a game starts, asked each time
//! until the player ticks "Always use this option".

use crate::app::SteamApp;
use client::{Command, Event, LaunchArgs};
use egui::{Align, Color32, CornerRadius, Rect, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use i18n::t;
use model::{AppId, LaunchOption};
use std::path::PathBuf;
use ui::steam_style::{self as s, Look, hex};
use ui::widgets as w;

/// A game that waits for the answer.
pub struct Waiting {
    app_id: AppId,
    install_dir: PathBuf,
    args: LaunchArgs,
    entries: Vec<LaunchOption>,
    chosen: usize,
    always: bool,
}

/// What Steam calls an entry, the `place`th in the list of a game.
pub fn label(entry: &LaunchOption, place: usize, game: &str, program: bool) -> String {
    let language = i18n::language().steam_name();
    let own = entry.localized.iter().find(|l| l.0 == language).map_or(entry.description.as_str(), |l| l.1.as_str());
    let or_game = if own.is_empty() { game } else { own };
    let play = |name: &str| if program { t!("Launch {name}", name = name) } else { t!("Play {name}|launch", name = name) };
    match entry.kind.as_str() {
        "" | "none" if place == 0 => play(game),
        "" | "none" if own.is_empty() => client::launch_entry_key(entry),
        "" | "none" => own.to_owned(),
        "default" => play(game),
        "config" | "server" | "editor" if !own.is_empty() => t!("Launch {name}", name = own),
        "config" => t!("Launch Controller Layout Tool").into(),
        "server" => t!("Launch Dedicated Server").into(),
        "editor" => t!("Launch Game Editor").into(),
        "manual" => t!("Show Manual").into(),
        "benchmark" => t!("Launch Benchmark Tool").into(),
        "safemode" => t!("Launch {name} in Safe Mode", name = or_game),
        "multiplayer" => t!("Launch {name} in Multiplayer Mode", name = or_game),
        "vr" => t!("Launch {name} in Steam VR Mode", name = or_game),
        "othervr" => t!("Launch {name} in Oculus VR Mode", name = or_game),
        "osvr" => t!("Launch {name} in OSVR Mode", name = or_game),
        "openxr" => t!("Launch {name} in OpenXR Mode", name = or_game),
        "openvroverlay" => t!("Launch {name} as Steam VR Overlay", name = or_game),
        _ => play(or_game),
    }
}

pub fn on_event(app: &mut SteamApp, event: &Event) {
    let Event::LaunchChoice { app_id, install_dir, args, entries } = event else { return };
    if !ui::steam(&app.prefs.theme) {
        // Aurora's own look picks one by itself, and has the choice in Properties.
        client::choose_launch_entry(*app_id, "");
        app.client.send(Command::Launch { app_id: *app_id, install_dir: install_dir.clone(), args: LaunchArgs { entry_chosen: true, ..args.clone() } });
    } else if !app.steam.launch_choices.iter().any(|w| w.app_id == *app_id) {
        app.steam.launch_choices.push_back(Waiting { app_id: *app_id, install_dir: install_dir.clone(), args: args.clone(), entries: entries.clone(), chosen: 0, always: false });
    }
}

/// The question about the first game that waits. The entry to keep for good, if there is one.
pub fn question(app: &mut SteamApp, ctx: &egui::Context) -> Option<(AppId, String)> {
    let waiting = app.steam.launch_choices.front_mut()?;
    let name = app.state.app_name(waiting.app_id).unwrap_or_default();
    let program = app.state.apps.as_ref().and_then(|a| a.get(&waiting.app_id)).is_some_and(|a| a.kind == "application");
    let play = dialog(ctx, name, program, waiting)?;
    let Waiting { app_id, install_dir, args, entries, chosen, always } = app.steam.launch_choices.pop_front()?;
    crate::launch_popup::answered(&mut app.launch_popup, ctx.input(|i| i.time), app_id, play);
    if !play {
        return None;
    }
    let key = client::launch_entry_key(&entries[chosen]);
    if always {
        client::set_app_launch_entry(app_id, &key);
    } else {
        client::choose_launch_entry(app_id, &key);
    }
    app.client.send(Command::Launch { app_id, install_dir, args: LaunchArgs { entry_chosen: true, ..args } });
    always.then_some((app_id, key))
}

/// Whether to play, once a button was clicked.
fn dialog(ctx: &egui::Context, name: &str, program: bool, waiting: &mut Waiting) -> Option<bool> {
    let modal = w::modal(ctx, egui::Id::unique(("launch-choice", waiting.app_id))).show(ctx, |ui| {
        // Steam opens a window of 476 x 430 for it.
        ui.set_width(s::dialog_width(ctx, 440.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        s::dialog_title(ui, name, false);
        s::gap(ui, 10.0);
        let format = egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(w::font_bold(12.0), s::TEXT) };
        ui.label(egui::text::LayoutJob::single_section(t!("Select Launch Option ({n})", n = waiting.entries.len()).to_uppercase(), format));
        s::gap(ui, 4.0);
        let height = (ctx.content_rect().height() - 330.0).clamp(90.0, 200.0);
        let edge = Stroke::new(1.0, Color32::from_rgba_unmultiplied(0x0e, 0x14, 0x1b, 0x80));
        egui::Frame::new().fill(hex(0x23262e)).stroke(edge).corner_radius(CornerRadius::same(2)).inner_margin(10).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("launch-entries").auto_shrink([false, false]).max_height(height).show(ui, |ui| {
                for (i, entry) in waiting.entries.iter().enumerate() {
                    if row(ui, i, &label(entry, i, name, program), waiting.chosen == i) {
                        waiting.chosen = i;
                    }
                }
            });
        });
        s::gap(ui, 6.0);
        s::check(ui, &mut waiting.always, t!("Always use this option"));
        s::gap(ui, 4.0);
        ui.label(w::text(t!("To see these options or change your choice later, click the gear on this app's page in the library."), 13.0, hex(0xb8bcbf)));
        s::dialog_choice(ui, &[(t!("Play|steam"), Look::Blue, true), (t!("Cancel"), Look::Grey, true)], None).map(|b| b == 0)
    });
    modal.inner.or(modal.should_close().then_some(false))
}

/// One entry: 38 points high, 3 around it. True when it was chosen.
fn row(ui: &mut Ui, place: usize, text: &str, on: bool) -> bool {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let rect = area.shrink(3.0);
    let resp = ui.interact(rect, ui.scope_id().with(("entry", place)), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, text));
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::ZERO, hex(0x3d4450).gamma_multiply(if resp.hovered() { 0.8 } else { 0.5 }));
    let spot = Rect::from_center_size(pos2(rect.left() + 18.5, rect.center().y), egui::Vec2::splat(13.0));
    p.circle(spot.center(), 6.0, Color32::WHITE, Stroke::new(1.0, if on { hex(0x0075ff) } else { hex(0x767676) }));
    if on {
        p.circle_filled(spot.center(), 3.75, hex(0x0075ff));
    }
    let text = s::cut(p, text, w::font(13.0), s::TEXT, rect.right() - spot.right() - 16.0);
    s::galley(p, pos2(spot.right() + 8.0, rect.center().y), Align::Min, text, s::TEXT);
    s::focus(ui, &resp, rect, 0.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &str, description: &str) -> LaunchOption {
        LaunchOption { executable: "bin/game".into(), arguments: "-x".into(), kind: kind.into(), description: description.into(), ..Default::default() }
    }

    #[test]
    fn an_entry_has_the_name_that_steam_gives_it() {
        let name = |kind: &str, description: &str, place| label(&entry(kind, description), place, "Hades", false);
        // The first one without a kind is the game, whatever it is described as.
        assert_eq!(name("", "Default", 0), "Play Hades");
        assert_eq!(name("none", "Launch Map Editor", 1), "Launch Map Editor");
        assert_eq!(name("", "", 1), "bin/game -x");
        assert_eq!(name("default", "Run it", 1), "Play Hades");
        assert_eq!(name("option1", "Hades (DX11)", 0), "Play Hades (DX11)");
        assert_eq!(name("option2", "", 1), "Play Hades");
        assert_eq!(name("editor", "", 1), "Launch Game Editor");
        assert_eq!(name("editor", "Forge", 1), "Launch Forge");
        assert_eq!(name("safemode", "", 1), "Launch Hades in Safe Mode");
        assert_eq!(label(&entry("default", ""), 0, "Paint", true), "Launch Paint");
        let french = LaunchOption { localized: vec![("english".into(), "Tools".into())], ..entry("", "x") };
        assert_eq!(label(&french, 1, "Hades", false), "Tools");
    }

    #[test]
    fn a_click_chooses_and_play_answers() {
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&egui);
        let entries = vec![entry("default", ""), entry("option1", "Hades (Vulkan)")];
        let mut waiting = Waiting { app_id: 1, install_dir: "/none".into(), args: Default::default(), entries, chosen: 0, always: false };
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), vec2(1268.0, 900.0))), events, ..Default::default() };
            let mut answer = None;
            let mut out = egui.run_ui(input, |ui| answer = dialog(ui.ctx(), "Hades", false, &mut waiting));
            out.textures_delta.clear();
            let texts: Vec<_> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.visual_bounding_rect(), t.galley.job.text.clone())) } else { None }).collect();
            (answer, texts, waiting.chosen, waiting.always)
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(vec![]);
        let texts = frame(vec![]).1;
        let at = |what: &str| texts.iter().find(|t| t.1 == what).unwrap_or_else(|| panic!("no {what} in {texts:?}")).0.center();
        let mut click = |what: &str| {
            let pos = at(what);
            frame(vec![egui::Event::PointerMoved(pos)]);
            frame(vec![button(pos, true)]);
            frame(vec![button(pos, false)])
        };
        assert_eq!(click("Play Hades (Vulkan)").2, 1);
        assert!(click("Always use this option").3);
        assert_eq!(click("Play").0, Some(true));
        assert_eq!(click("Cancel").0, Some(false));
    }
}
