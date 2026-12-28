//! The fields to write in on the community pages of the Steam interface: an
//! answer or a comment, and the form for a new discussion. What is written, and
//! when it goes out, is in `builtin/hub/compose.rs`.
//!
//! Steam shows these only to those who are signed in. Their sizes and colors
//! come from the style sheets of its public pages, not from a picture.

use super::*;
use crate::builtin::hub::compose::{Draft, field_id};
use client::community_actions::NewTopicForm;
use egui::{Response, Shape, Stroke, StrokeKind, pos2};
use ui::widgets::EditMenu;

const INK: Color32 = hex(0xbfbfbf);
const REFUSED: Color32 = hex(0xff0000);

/// A button of Steam's older pages, 32 high: green for what sends something.
pub(super) fn green(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, label: &str) -> Response {
    let resp = web::spot(ui, id, rect, label);
    let on = ui.is_enabled();
    let k = if on { web::over(ui, &resp) } else { 0.0 };
    let (edge, top, end) = (w::mix(hex(0xa4d007), hex(0xb6d908), k), w::mix(hex(0x799905), hex(0xa1bf07), k), w::mix(hex(0x536904), hex(0x80a006), k));
    let fade = |c: Color32| if on { c } else { c.gamma_multiply(0.45) };
    w::gradient_rounded(ui.painter(), rect, fade(edge), fade(end), false, CornerRadius::same(2));
    w::gradient_rounded(ui.painter(), rect.shrink(1.0), fade(top), fade(end), false, CornerRadius::same(2));
    let ink = fade(w::mix(hex(0xd2e885), Color32::WHITE, k));
    s::galley(ui.painter(), rect.center(), Align::Center, web::cut(ui.painter(), label, w::font(15.0), ink, rect.width() - 8.0), ink);
    resp
}

/// How wide [`green`] is for its words.
pub(super) fn green_width(ui: &Ui, label: &str) -> f32 {
    (ui.painter().layout_no_wrap(label.to_owned(), w::font(15.0), INK).size().x + 32.0).round()
}

/// A dark field with a black edge that grows with its text.
fn field(ui: &mut Ui, id: egui::Id, value: &mut String, hint: &str, rows: usize, enabled: bool) -> Response {
    let ground = ui.painter().add(Shape::Noop);
    let from = ui.cursor().min;
    let hint = egui::RichText::new(hint).font(w::font(13.0)).italics();
    let edit = if rows == 1 { egui::TextEdit::singleline(value) } else { egui::TextEdit::multiline(value).desired_rows(rows) };
    let edit = edit.id(id).hint_text(hint).font(w::font(13.0)).text_color(web::TEXT).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(ui.available_width() - 14.0);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(from + vec2(7.0, 6.0), pos2(ui.max_rect().right() - 7.0, f32::INFINITY))));
    inner.visuals_mut().weak_text_color = Some(hex(0x7c7c7c));
    inner.spacing_mut().interact_size.y = 0.0;
    let resp = inner.add_enabled(enabled, edit).with_edit_menu();
    let rect = Rect::from_min_max(from, pos2(ui.max_rect().right(), resp.rect.bottom() + 6.0));
    let edge = if resp.has_focus() { web::LINK.gamma_multiply(0.6) } else { Color32::BLACK };
    ui.painter().set(ground, Shape::Vec(vec![Shape::rect_filled(rect, CornerRadius::same(3), Color32::from_black_alpha(102)), Shape::rect_stroke(rect, CornerRadius::same(3), Stroke::new(1.0, edge), StrokeKind::Inside)]));
    ui.allocate_rect(rect, Sense::hover());
    resp
}

/// The picture of the account at the left of a field.
fn myself(ui: &Ui, io: &Io, min: egui::Pos2) {
    let me = io.state.persona(io.state.steam_id);
    parts::portrait(ui, min, &art::avatar(me.avatar_hash.as_deref()), true, me.in_game());
}

/// A box in the black of these pages around what `add` puts in it.
fn boxed(ui: &mut Ui, pad: egui::Margin, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.fill(Color32::from_black_alpha(51)).inner_margin(pad).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        add(ui);
    });
}

fn refusal(ui: &mut Ui, draft: &Draft) {
    if let Some(e) = &draft.error {
        ui.add_space(6.0);
        web::paragraph(ui, &i18n::tr_dyn(e), w::font(13.0), 18.0, REFUSED, 0);
    }
}

/// The way to Steam's page about bold text, links and the like, and the button
/// at the right. True when it was pressed.
fn send_row(ui: &mut Ui, draft: &Draft, label: &str, ready: bool) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let help = t!("Formatting help");
    if web::link_at(ui, "formatting", row.left_center(), help, w::font(12.0), web::GREY).on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http("https://steamcommunity.com/comment/ForumTopic/formattinghelp");
    }
    let label = if draft.sending() { t!("Posting…") } else { label };
    let wide = green_width(ui, label);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(row));
    if !ready || draft.sending() {
        inner.disable();
    }
    green(&inner, "send", row.with_min_x(row.right() - wide), label).clicked() && ready && !draft.sending()
}

/// The box for an answer or a comment. The button comes with the first letter.
/// True when the text is to be sent.
pub(super) fn answer(hv: &mut HubView, ui: &mut Ui, io: &Io, to: &str, hint: &str, label: &str) -> bool {
    let draft = hv.drafts.entry(to.to_owned()).or_default();
    let mut send = false;
    boxed(ui, egui::Margin::same(8), |ui| {
        let from = ui.cursor().min;
        myself(ui, io, from);
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(from + vec2(44.0, 0.0), pos2(ui.max_rect().right(), f32::INFINITY))));
        right.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let enabled = !draft.sending();
        let resp = field(&mut right, field_id(to), &mut draft.text, hint, 2, enabled);
        if draft.take_show() {
            resp.scroll_to_me(Some(Align::Center));
        }
        refusal(&mut right, draft);
        if !draft.text.trim().is_empty() {
            right.add_space(8.0);
            send = send_row(&mut right, draft, label, true);
        }
        let bottom = right.min_rect().bottom().max(from.y + 36.0);
        ui.allocate_rect(Rect::from_min_max(from, pos2(ui.max_rect().right(), bottom)), Sense::hover());
    });
    send
}

/// Why there is no form, in its place.
pub(super) fn barred(ui: &mut Ui, why: &str) {
    ui.add_space(8.0);
    boxed(ui, egui::Margin { left: 11, right: 11, top: 14, bottom: 14 }, |ui| web::paragraph(ui, why, w::font(14.0), 20.0, INK, 0));
    ui.add_space(14.0);
}

/// The form for a new discussion, over the topics of its forum.
pub(super) fn topic(hv: &mut HubView, ui: &mut Ui, io: &mut Io, to: &str, form: &NewTopicForm) {
    let Some(mut draft) = hv.drafts.remove(to) else { return };
    let mut send = false;
    ui.add_space(8.0);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
    ui.painter().rect_filled(head, CornerRadius::ZERO, Color32::from_black_alpha(51));
    s::line(ui.painter(), head.left_center() + vec2(8.0, 0.0), Align::Min, &t!("Start a New Discussion").to_uppercase(), w::font(11.0), web::GREY);
    let cross = Rect::from_center_size(head.right_center() - vec2(14.0, 0.0), egui::Vec2::splat(18.0));
    let close = web::spot(ui, "close-topic", cross, t!("Close"));
    crate::steam::glyphs::paint(ui, cross.shrink(3.0), crate::steam::glyphs::CLOSE, w::mix(web::GREY, Color32::WHITE, web::over(ui, &close)));
    draft.open &= !close.clicked();
    ui.add_space(1.0);
    boxed(ui, egui::Margin { left: 11, right: 11, top: 14, bottom: 14 }, |ui| {
        let from = ui.cursor().min;
        myself(ui, io, from);
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(from + vec2(44.0, 0.0), pos2(ui.max_rect().right(), f32::INFINITY))));
        right.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let enabled = !draft.sending();
        field(&mut right, field_id(to).with("title"), &mut draft.title, t!("Enter a title"), 1, enabled);
        right.add_space(6.0);
        field(&mut right, field_id(to), &mut draft.text, t!("Say something…"), 6, enabled);
        right.add_space(6.0);
        if form.subforums.len() > 1 {
            choice(&mut right, to, form, &mut draft);
            right.add_space(13.0);
        }
        send = send_row(&mut right, &draft, t!("Post discussion"), !draft.title.trim().is_empty() && !draft.text.trim().is_empty());
        refusal(&mut right, &draft);
        ui.allocate_rect(Rect::from_min_max(from, pos2(ui.max_rect().right(), right.min_rect().bottom())), Sense::hover());
    });
    ui.add_space(14.0);
    hv.drafts.insert(to.to_owned(), draft);
    if send {
        hv.send_topic(io, to, form);
    }
}

/// "Post in:" and the list of forums, at the right of a black band.
fn choice(ui: &mut Ui, to: &str, form: &NewTopicForm, draft: &mut Draft) {
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    ui.painter().rect_filled(band, CornerRadius::same(3), Color32::from_black_alpha(102));
    let now = draft.forum.as_deref().and_then(|v| form.subforums.iter().find(|s| s.value == v)).or_else(|| form.default_subforum());
    let list = Rect::from_min_size(pos2(band.right() - 248.0, band.top() + 8.0), vec2(240.0, 26.0));
    s::line(ui.painter(), pos2(list.left() - 10.0, band.center().y), Align::Max, t!("Post in:|forum"), w::font(14.0), INK);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(band));
    if draft.sending() {
        inner.disable();
    }
    let picked = parts::select(&inner, ("forum", to), list, now.map_or("", |s| &s.name), |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        form.subforums.iter().filter(|f| parts::select_row(ui, &f.name, now == Some(*f))).map(|f| f.value.clone()).last()
    });
    if let Some(value) = picked.flatten() {
        draft.forum = Some(value);
    }
}
