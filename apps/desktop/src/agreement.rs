//! The license agreements of a game, before its first install or before it
//! starts. The client holds the command back and tells what has to be accepted.

use crate::app::SteamApp;
use client::agreements::Text;
use client::{Command, Event};
use egui::{Align, Color32, CornerRadius, Margin, Stroke, Ui, vec2};
use i18n::t;
use model::{Agreement, AppId};
use std::collections::VecDeque;
use ui::steam_style::{self as s, Look, hex};
use ui::steam_text::{self, Mode, Piece};
use ui::{Theme, widgets as w};

/// A game that waits for an answer.
pub(crate) struct Waiting {
    app_id: AppId,
    /// The one on show comes first.
    agreements: VecDeque<Agreement>,
    /// What goes on once all of them are accepted.
    then: Command,
    /// The language it is read in, as Steam writes it.
    language: String,
    /// Its text and the languages there are, once the store has answered.
    page: Option<Result<Page, ()>>,
    asked: bool,
}

struct Page {
    text: Vec<Piece>,
    languages: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    Accept,
    Cancel,
    Retry,
}

fn page(text: &Text) -> Page {
    Page { text: steam_text::parse(&text.content.replace("\r\n", "\n"), Mode::Markup), languages: text.rg_languages.clone() }
}

pub(crate) fn on_event(app: &mut SteamApp, event: &Event) {
    match event {
        Event::AgreementsWait { app_id, agreements, then } if !app.agreements.iter().any(|w| w.app_id == *app_id) => {
            // The page said this when the button was pressed, and it is not true yet.
            app.toasts.retain(|t| t.title != t!("Added to downloads"));
            app.agreements.push_back(Waiting {
                app_id: *app_id,
                agreements: agreements.clone().into(),
                then: (**then).clone(),
                language: i18n::language().steam_name().into(),
                page: None,
                asked: false,
            });
        }
        Event::AgreementText { url, language, result } => {
            for waiting in &mut app.agreements {
                if waiting.agreements.front().is_some_and(|a| a.url == *url) && waiting.language == *language {
                    waiting.page = Some(result.as_ref().map(page).map_err(|_| ()));
                    if let Ok(text) = result {
                        // The one that Steam had instead.
                        waiting.language.clone_from(&text.eula_lang);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Show the first agreement of the first game that waits.
pub(crate) fn question(app: &mut SteamApp, ctx: &egui::Context) {
    let Some(waiting) = app.agreements.front_mut() else { return };
    let Some(shown) = waiting.agreements.front().cloned() else { return };
    if !std::mem::replace(&mut waiting.asked, true) {
        app.client.send(Command::LoadAgreement { url: shown.url.clone(), language: waiting.language.clone() });
    }
    let name = app.state.app_name(waiting.app_id).unwrap_or_default();
    let before = waiting.language.clone();
    let answer = dialog(ctx, &app.prefs.theme, &shown.id, name, &mut waiting.language, waiting.page.as_ref());
    if waiting.language != before || answer == Some(Answer::Retry) {
        (waiting.page, waiting.asked) = (None, false);
    }
    match answer {
        Some(Answer::Accept) => {
            app.client.send(Command::AcceptAgreement { id: shown.id, version: shown.version });
            waiting.agreements.pop_front();
            (waiting.page, waiting.asked, waiting.language) = (None, false, i18n::language().steam_name().into());
            if !waiting.agreements.is_empty() {
                return;
            }
        }
        Some(Answer::Cancel) => {}
        _ => return,
    }
    let Waiting { app_id, then, .. } = app.agreements.pop_front().unwrap();
    crate::launch_popup::answered(&mut app.launch_popup, ctx.input(|i| i.time), app_id, answer == Some(Answer::Accept));
    if answer == Some(Answer::Accept) {
        let install = matches!(then, Command::Install(_));
        app.client.send(then);
        if install {
            // What the player asks for comes before the updates in the queue.
            app.client.send(Command::StartDownload { app_id });
        }
    }
}

fn dialog(ctx: &egui::Context, t: &Theme, id: &str, name: &str, language: &mut String, page: Option<&Result<Page, ()>>) -> Option<Answer> {
    let steam = ui::steam(t);
    let mut answer = None;
    let modal = w::modal(ctx, egui::Id::unique(("agreement", id))).show(ctx, |ui| {
        ui.set_width(s::dialog_width(ctx, 640.0));
        let title = t!("EULA");
        let text = t!("You have to accept this EULA before you can play {name}. Read it to the end first.", name = name);
        if steam {
            s::dialog_title(ui, title, false);
            ui.label(w::text(text, 14.0, hex(0xb8bcbf)));
            s::gap(ui, 12.0);
        } else {
            ui.label(w::text_bold(title, 20.0, t.text));
            ui.add_space(8.0);
            ui.label(w::text(text, 14.0, t.text_dim));
            ui.add_space(10.0);
        }
        let read = page.and_then(|p| p.as_ref().ok());
        if let Some(page) = read.filter(|p| p.languages.len() > 1) {
            language_row(ui, t, language, &page.languages);
        }
        // Steam gives the whole dialog 76 % of the window, 400 to 700 points.
        let height = ((ctx.content_rect().height() * 0.76).clamp(400.0, 700.0) - 250.0).max(120.0);
        let ground = if steam { hex(0x23262e) } else { t.surface };
        let edge = if steam { Stroke::new(1.0, Color32::from_rgba_unmultiplied(0x0e, 0x14, 0x1b, 0x80)) } else { Stroke::new(1.0, t.border) };
        egui::Frame::new().fill(ground).stroke(edge).corner_radius(CornerRadius::same(2)).inner_margin(Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(height);
            match page {
                None => {
                    ui.centered_and_justified(|ui| ui.spinner());
                }
                Some(Err(())) => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(height * 0.35);
                        ui.label(w::text(t!("This EULA could not be shown. Give it another try."), 14.0, if steam { s::TEXT } else { t.text }));
                        ui.add_space(12.0);
                        if w::button(ui, t, None, t!("Try again"), w::Kind::Secondary, w::Size::Md).clicked() {
                            answer = Some(Answer::Retry);
                        }
                    });
                }
                Some(Ok(page)) => {
                    // Another language begins at the top again.
                    egui::ScrollArea::vertical().id_salt((id, &*language)).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                        // Or the first line would be as high as a button.
                        ui.spacing_mut().interact_size.y = 0.0;
                        if let Some(url) = steam_text::show_pieces(ui, t, &page.text, 14.0, if steam { hex(0xb8bcbf) } else { t.text }) {
                            crate::links::open_http(&url);
                        }
                    });
                }
            }
        });
        let buttons = [(t!("Accept"), Look::Blue, read.is_some()), (t!("Cancel"), Look::Grey, true)];
        // The keyboard stands on Cancel, as in Steam: Enter from the click on Play accepts nothing.
        let pressed = if steam {
            s::dialog_choice(ui, &buttons, Some(1))
        } else {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let accept = ui.add_enabled_ui(buttons[0].2, |ui| w::button(ui, t, None, buttons[0].0, w::Kind::Primary, w::Size::Md)).inner;
                let cancel = w::button(ui, t, None, buttons[1].0, w::Kind::Secondary, w::Size::Md);
                w::autofocus(&cancel, true);
                accept.clicked().then_some(0).or(cancel.clicked().then_some(1))
            })
            .inner
        };
        answer = answer.or(pressed.map(|i| if i == 0 { Answer::Accept } else { Answer::Cancel }));
    });
    answer.or_else(|| modal.should_close().then_some(Answer::Cancel))
}

fn language_row(ui: &mut Ui, t: &Theme, language: &mut String, all: &[String]) {
    let names = crate::builtin::library::steam_languages();
    let named = |code: &str| names.iter().find(|n| n.0 == code).map_or(code.to_owned(), |n| n.1.to_owned());
    let rows: Vec<(usize, String)> = all.iter().map(|code| named(code)).enumerate().collect();
    let mut chosen = all.iter().position(|code| code == language).unwrap_or(usize::MAX);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::left_to_right(Align::Center), |ui| {
        ui.label(w::text(t!("Language"), 14.0, if ui::steam(t) { s::TEXT } else { t.text }));
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui::steam(t) {
                s::choose(ui, &mut chosen, &rows.iter().map(|(i, name)| (*i, name.as_str())).collect::<Vec<_>>());
            } else {
                egui::ComboBox::from_id_salt("agreement-language").selected_text(rows.get(chosen).map_or("", |r| r.1.as_str())).show_ui(ui, |ui| {
                    for (i, name) in &rows {
                        ui.selectable_value(&mut chosen, *i, name);
                    }
                });
            }
        });
    });
    ui.add_space(12.0);
    if let Some(code) = all.get(chosen) {
        language.clone_from(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(content: &str, languages: &[&str]) -> Text {
        Text { content: content.into(), eula_lang: "french".into(), rg_languages: languages.iter().map(|l| l.to_string()).collect() }
    }

    #[test]
    fn the_paragraphs_of_a_long_agreement_stand_at_even_distances() {
        let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::default() };
        let egui = egui::Context::default();
        ui::install_fonts(&egui);
        theme.apply(&egui);
        let long = (0..20).map(|i| format!("[b]{i}. Terms[/b]\r\n\r\nBe kind.")).collect::<Vec<_>>().join("\r\n\r\n");
        let page = Ok(page(&text(&long, &[])));
        let mut texts = Vec::new();
        for _ in 0..2 {
            texts.clear();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), vec2(1268.0, 1384.0))), ..Default::default() };
            let mut out = egui.run_ui(input, |ui| _ = dialog(ui.ctx(), &theme, "1_eula_0", "Hades", &mut "french".to_owned(), Some(&page)));
            out.textures_delta.clear();
            out.shapes.iter().for_each(|shape| collect(&shape.shape, &mut texts));
        }
        let tops: Vec<f32> = texts.iter().filter(|t| t.1.ends_with("Terms")).map(|t| t.0.top()).collect();
        assert!(tops.len() > 5 && tops.windows(2).all(|w| ((w[1] - w[0]) - (tops[1] - tops[0])).abs() < 1.1), "{tops:?}");
    }

    #[test]
    fn it_is_accepted_only_once_it_can_be_read() {
        for theme in [Theme::default(), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::default() }] {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            theme.apply(&egui);
            let mut language = "french".to_owned();
            let mut frame = |page: Option<&Result<Page, ()>>, events: Vec<egui::Event>| {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), vec2(1268.0, 1000.0))), events, ..Default::default() };
                let (mut answer, mut texts) = (None, Vec::new());
                let mut out = egui.run_ui(input, |ui| answer = dialog(ui.ctx(), &theme, "1_eula_0", "Hades", &mut language, page));
                out.textures_delta.clear();
                for shape in &out.shapes {
                    collect(&shape.shape, &mut texts);
                }
                (answer, texts)
            };
            let at = |texts: &[(egui::Rect, String)], what: &str| texts.iter().find(|t| t.1 == what).unwrap_or_else(|| panic!("no {what}: {texts:?}")).0.center();
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let mut click = |page: Option<&Result<Page, ()>>, what: &str| {
                frame(page, vec![]);
                let pos = at(&frame(page, vec![]).1, what);
                frame(page, vec![egui::Event::PointerMoved(pos)]);
                frame(page, vec![button(pos, true)]);
                frame(page, vec![button(pos, false)]).0
            };
            assert_eq!(click(None, "Accept"), None);
            assert_eq!(click(None, "Cancel"), Some(Answer::Cancel));
            assert_eq!(click(Some(&Err(())), "Try again"), Some(Answer::Retry));
            let page = Ok(page(&text("Be kind.", &["english", "french"])));
            assert_eq!(click(Some(&page), "Accept"), Some(Answer::Accept));
        }
    }

    fn collect(shape: &egui::Shape, into: &mut Vec<(egui::Rect, String)>) {
        match shape {
            egui::Shape::Text(t) => into.push((t.visual_bounding_rect(), t.galley.job.text.clone())),
            egui::Shape::Vec(all) => all.iter().for_each(|s| collect(s, into)),
            _ => {}
        }
    }
}
