//! The dialog that reports a message of a chat to Steam's moderators, for every
//! theme. Steps, reasons and sizes come from the files of the Steam client.

use super::glyphs;
use crate::builtin::community::Sender;
use client::{ChatRecipient, Command, State as Steam};
use egui::{Align, Color32, Context, CursorIcon, Id, Rect, Response, Role, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};
use i18n::t;
use model::{Relationship, SteamId};
use std::sync::atomic::{AtomicU64, Ordering};
use ui::steam_style::{self as s, hex};
use ui::widgets::{self as w, EditMenu};
use ui::{Theme, icons};

/// The most that Steam takes of what somebody writes about a message.
const LONGEST: usize = 1024;
/// Steam's answer to somebody who may not report for a while.
const COOLDOWN: i32 = 116;

/// What a step of the dialog offers.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Choice {
    /// More choices behind it.
    Group(&'static str, &'static str, &'static [i32]),
    Inappropriate,
    /// One of Steam's reasons, by its number.
    Reason(i32),
}

/// What Steam offers for a message, in its order.
fn choices(at: Option<Choice>) -> Vec<Choice> {
    match at {
        None => vec![Choice::Group(t!("Suspicious Content"), t!("Phishing, fraud, or someone posing as a friend or as Steam Support"), &[16]), Choice::Inappropriate],
        Some(Choice::Inappropriate) => vec![
            Choice::Group(t!("Harassment"), "", &[3, 4, 5, 6, 7]),
            Choice::Group(t!("Violence and self harm"), "", &[8, 9, 10, 11, 63]),
            Choice::Group(t!("Terrorism"), "", &[17, 18, 19]),
            Choice::Group(t!("Abusive"), "", &[20, 21, 22, 23]),
            Choice::Group(t!("Exploiting a minor"), "", &[32, 33, 34]),
            Choice::Reason(35),
            Choice::Reason(36),
            Choice::Group(t!("Commercial activity"), "", &[37, 38, 39, 40, 41]),
        ],
        Some(Choice::Group(_, _, reasons)) => reasons.iter().copied().map(Choice::Reason).collect(),
        Some(Choice::Reason(_)) => Vec::new(),
    }
}

fn reason(code: i32) -> &'static str {
    match code {
        3 => t!("Harassment"),
        4 => t!("Bullying and intimidation"),
        5 => t!("Stalking"),
        6 => t!("Doxxing"),
        7 => t!("Other harassment"),
        8 => t!("Encouraging violence"),
        9 => t!("Discussing or encouraging self harm"),
        10 => t!("Discussing or encouraging suicide"),
        11 => t!("Other violence or self harm"),
        63 => t!("Credible threat of violence"),
        16 => t!("Other scam or theft"),
        17 => t!("Encouraging terrorism"),
        18 => t!("Organizing terrorism"),
        19 => t!("Other terrorism related"),
        20 => t!("Targeted abuse"),
        21 => t!("Naming and shaming"),
        22 => t!("Discrimination"),
        23 => t!("Other abuse"),
        32 => t!("Sexual content of a minor"),
        33 => t!("Grooming or enticement of a minor"),
        34 => t!("Other exploitation of a minor"),
        35 => t!("Nudity or sexual content"),
        36 => t!("Nonconsensual material"),
        37 => t!("Advertising"),
        38 => t!("Referral links"),
        39 => t!("Gambling"),
        40 => t!("Raffles"),
        _ => t!("Other commercial activity"),
    }
}

/// The report that is being written, one in each window.
#[derive(Clone, Debug)]
struct Report {
    to: ChatRecipient,
    from: SteamId,
    /// Time and ordinal of the message.
    message: (u32, u32),
    /// The choices so far.
    path: Vec<Choice>,
    details: String,
    /// The name that somebody signs with, if they like.
    signed: String,
    /// The number under which it was sent.
    sent: Option<u64>,
    /// Steam blocks who was reported, unless one takes it back.
    block: bool,
    removed: bool,
}

/// Each account `me` has its own, so that nothing begun in one goes out from another.
fn key(ctx: &Context, me: SteamId) -> Id {
    Id::unique(("chat-report", ctx.viewport_id(), me))
}

/// Opens the dialog for a message that `from` wrote.
pub fn ask(ctx: &Context, me: SteamId, to: ChatRecipient, from: SteamId, message: (u32, u32)) {
    let report = Report { to, from, message, path: Vec::new(), details: String::new(), signed: String::new(), sent: None, block: true, removed: false };
    let key = key(ctx, me);
    ctx.data_mut(|d| d.insert_temp(key, report));
}

/// Drops the report that is being written in a window that closes.
pub fn forget(ctx: &Context, me: SteamId) {
    let key = key(ctx, me);
    ctx.data_mut(|d| d.remove::<Report>(key));
}

/// What was pressed at the foot of the dialog.
#[derive(PartialEq)]
enum End {
    Stay,
    Close,
    Send,
}

/// The dialog, if a message is being reported. Call it on every frame: with the
/// chat `to` where each chat stands for itself, and with `None` in a window whose
/// chats have tabs, since the menu of a tab reports without going to it.
pub fn show(ctx: &Context, t: &Theme, state: &Steam, client: &impl Sender, to: Option<ChatRecipient>) {
    let key = key(ctx, state.steam_id);
    let Some(mut report) = ctx.data(|d| d.get_temp::<Report>(key)).filter(|r| to.is_none_or(|to| r.to == to)) else { return };
    let answer = report.sent.and_then(|id| state.chat_reports.get(&id).copied());
    let shown = w::modal(ctx, key.with("dialog")).show(ctx, |ui| {
        ui.set_width(s::dialog_width(ui.ctx(), 442.0));
        ui.spacing_mut().item_spacing.y = 8.0;
        match answer {
            Some(Ok(())) => thanks(ui, t, state, client, &mut report),
            Some(Err(code)) => {
                title(ui, t, t!("Error submitting report"));
                paragraph(ui, t, if code == COOLDOWN { t!("Steam has blocked you from reporting content for a while.") } else { t!("Your report did not go through. Try again in a while.") });
                foot(ui, t, &[(t!("Close"), false, true)]).map_or(End::Stay, |_| End::Close)
            }
            None => step(ui, t, &mut report),
        }
    });
    let closed = shown.inner == End::Close || shown.should_close();
    if shown.inner == End::Send && let Some(Choice::Reason(code)) = report.path.last() {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        report.sent = Some(id);
        let signed = report.signed.trim();
        let text = if signed.is_empty() { report.details.clone() } else { format!("{} - {signed}", report.details) };
        client.send(Command::ReportMessage { id, to: report.to, from: report.from, timestamp: report.message.0, ordinal: report.message.1, reason: *code, text, language: i18n::language().steam_name().into() });
    }
    if closed {
        if answer == Some(Ok(())) && report.block && !state.is_blocked(report.from) {
            client.send(Command::BlockFriend { steam_id: report.from, block: true });
        }
        ctx.data_mut(|d| d.remove::<Report>(key));
    } else {
        ctx.data_mut(|d| d.insert_temp(key, report));
    }
}

/// The choices, and at their end the words that go with the report.
fn step(ui: &mut Ui, t: &Theme, report: &mut Report) -> End {
    title(ui, t, t!("Report content"));
    if report.path.is_empty() {
        notice(ui, t);
    }
    if let Some(Choice::Reason(code)) = report.path.last() {
        paragraph(ui, t, t!("Add whatever else helps to judge your report. By sending it, you confirm that, as far as you know, everything in it is true and accurate."));
        paragraph(ui, t, &t!("Reporting content for: {reason}", reason = reason(*code)));
        let waits = report.sent.is_some();
        ui.add_enabled_ui(!waits, |ui| {
            field(ui, t, &mut report.details, t!("Add any additional information here."), 100.0);
            paragraph(ui, t, t!("Your name (optional)"));
            field(ui, t, &mut report.signed, "", 28.0);
        });
        return match ends(ui, t, t!("Submit Report"), t!("« Back|report"), !waits) {
            Some(0) => End::Send,
            Some(_) => {
                report.path.pop();
                End::Stay
            }
            None => End::Stay,
        };
    }
    paragraph(ui, t, t!("What is your report about?"));
    let mut chosen = None;
    let room = (ui.ctx().content_rect().height() * 0.6).min(ui.ctx().content_rect().height() - 220.0).max(80.0);
    egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(room).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 13.0;
        for choice in choices(report.path.last().copied()) {
            let (name, about, more) = match choice {
                Choice::Group(name, about, _) => (name, about, true),
                Choice::Inappropriate => (t!("Inappropriate Content"), t!("Harassment, spam, inappropriate images"), true),
                Choice::Reason(code) => (reason(code), "", false),
            };
            if row(ui, t, name, about, more).clicked() {
                chosen = Some(choice);
            }
        }
    });
    if let Some(choice) = chosen {
        // Steam goes past a step with one choice.
        report.path.push(match choice {
            Choice::Group(_, _, [only]) => Choice::Reason(*only),
            other => other,
        });
    }
    let first = report.path.is_empty();
    match foot(ui, t, &[(if first { t!("Cancel") } else { t!("« Back|report") }, false, true)]) {
        Some(_) if first => End::Close,
        Some(_) if chosen.is_none() => {
            report.path.pop();
            End::Stay
        }
        _ => End::Stay,
    }
}

/// What Steam says after a report, with what else one can do.
fn thanks(ui: &mut Ui, t: &Theme, state: &Steam, client: &impl Sender, report: &mut Report) -> End {
    title(ui, t, t!("Report submitted"));
    paragraph(ui, t, t!("Thanks for the report. A short part of the chat went to Steam's moderators with it. There is nothing else you need to do."));
    if report.block && !state.is_blocked(report.from) {
        paragraph(ui, t, t!("With your report this user was blocked too, and their messages no longer reach you."));
        if link(ui, t, t!("Undo the block"), 14.0).clicked() {
            report.block = false;
        }
    }
    let friend = state.friends.get(&report.from) == Some(&Relationship::Friend);
    if friend || report.removed {
        paragraph(ui, t, t!("You are still friends with this user. If you unfriend them, you also vanish from their Friends List, and they are not told."));
    }
    if link(ui, t, t!("What you can do about misconduct on Steam"), 14.0).clicked() {
        crate::links::open_http("https://help.steampowered.com/faqs/view/4F8E-AE41-B6B1-F836");
    }
    let close = (t!("Close"), !friend && !report.removed, true);
    if !friend && !report.removed {
        return foot(ui, t, &[close]).map_or(End::Stay, |_| End::Close);
    }
    let unfriend = if report.removed { t!("Unfriended") } else { t!("Unfriend") };
    match foot(ui, t, &[(unfriend, true, !report.removed), close]) {
        Some(0) => {
            client.send(Command::RemoveFriend { steam_id: report.from });
            report.removed = true;
            End::Stay
        }
        Some(_) => End::Close,
        None => End::Stay,
    }
}

// ---------- the parts, in Steam's look or that of the theme ----------

fn title(ui: &mut Ui, t: &Theme, text: &str) {
    if ui::steam(t) {
        s::dialog_title(ui, text, false);
    } else {
        ui.label(w::text_bold(text, 18.0, t.text));
    }
}

fn paragraph(ui: &mut Ui, t: &Theme, text: &str) {
    if ui::steam(t) {
        s::dialog_text(ui, text);
    } else {
        ui.add(egui::Label::new(w::text(text, 14.0, t.text_dim)).wrap());
    }
}

fn link(ui: &mut Ui, t: &Theme, text: &str, size: f32) -> Response {
    let color = if ui::steam(t) { s::TEXT_DIM } else { t.accent };
    let resp = ui.add(egui::Label::new(w::text(text, size, color).underline()).sense(Sense::click()));
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, text));
    s::focus(ui, &resp, resp.rect, 2);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// The buttons at the foot, the main one first. Returns the one that was pressed.
fn foot(ui: &mut Ui, t: &Theme, buttons: &[(&str, bool, bool)]) -> Option<usize> {
    if ui::steam(t) {
        let buttons: Vec<_> = buttons.iter().map(|(label, main, on)| (*label, if *main { s::Look::Blue } else { s::Look::Grey }, *on)).collect();
        return s::dialog_buttons(ui, &buttons);
    }
    ui.add_space(8.0);
    let mut pressed = None;
    ui.horizontal(|ui| {
        for (n, (label, main, on)) in buttons.iter().enumerate() {
            let kind = if *main { w::Kind::Primary } else { w::Kind::Ghost };
            if ui.add_enabled_ui(*on, |ui| w::button(ui, t, None, label, kind, w::Size::Md)).inner.clicked() {
                pressed = Some(n);
            }
        }
    });
    pressed
}

/// [`foot`] with the way back at the left end and the main button at the right one,
/// as Steam's last step has them.
fn ends(ui: &mut Ui, t: &Theme, main: &str, back: &str, on: bool) -> Option<usize> {
    let wide = |label: &str| (ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), Color32::WHITE).size().x + 24.0).ceil().max(124.0);
    let (left, right) = (wide(back), wide(main));
    let between = ui.available_width() - left - right;
    if !ui::steam(t) || between < 14.0 {
        return foot(ui, t, &[(main, true, on), (back, false, on)]);
    }
    s::gap(ui, 16.0);
    let pressed = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut button = |ui: &mut Ui, label, look, wide| ui.add_enabled_ui(on, |ui| s::button_sized(ui, label, look, 32.0, 14.0, wide)).inner.clicked();
        let back = button(ui, back, s::Look::Grey, left);
        ui.add_space(between);
        (button(ui, main, s::Look::Blue, right), back)
    });
    match pressed.inner {
        (true, _) => Some(0),
        (_, true) => Some(1),
        _ => None,
    }
}

fn field(ui: &mut Ui, t: &Theme, value: &mut String, hint: &str, high: f32) {
    let steam = ui::steam(t);
    let (ground, edge, words) = if steam { (Color32::from_black_alpha(102), Color32::BLACK, Color32::WHITE) } else { (t.surface, t.border, t.text) };
    let frame = egui::Frame::new().fill(ground).stroke(Stroke::new(1.0, edge)).corner_radius(3).inner_margin(5);
    frame.show(ui, |ui| {
        let many = high > 50.0;
        let edit = if many { egui::TextEdit::multiline(value) } else { egui::TextEdit::singleline(value) };
        let edit = edit.hint_text(hint).font(w::font(13.0)).text_color(words).frame(egui::Frame::NONE).margin(0).desired_width(f32::INFINITY).min_size(vec2(0.0, high - 12.0)).char_limit(LONGEST);
        egui::ScrollArea::vertical().id_salt(many).auto_shrink([false, true]).max_height(high - 12.0).show(ui, |ui| w::autofocus(&ui.add(edit).with_edit_menu(), many));
    });
}

/// One choice, with an arrow when there are more behind it.
fn row(ui: &mut Ui, t: &Theme, name: &str, about: &str, more: bool) -> Response {
    let steam = ui::steam(t);
    let wide = ui.available_width();
    let room = wide - 32.0 - if more { 26.0 } else { 0.0 };
    let (bright, dim, ground, lit) = if steam { (Color32::WHITE, hex(0xb8bcbf), s::MENU, hex(0x4c5461)) } else { (t.text, t.text_dim, t.surface, t.surface_hover) };
    let layout = |text: &str, size, color| ui.painter().layout(text.to_owned(), w::font(size), color, room);
    let (first, second) = (layout(name, 15.0, bright), layout(about, 12.0, dim));
    let high = 20.0 + first.size().y + if about.is_empty() { 0.0 } else { second.size().y };
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.15);
    ui.painter().rect_filled(rect, 2, w::mix(ground, lit, k));
    let at = rect.min + vec2(16.0, 10.0);
    let below = at + vec2(0.0, first.size().y);
    ui.painter().galley(at, first, bright);
    if !about.is_empty() {
        ui.painter().galley(below, second, dim);
    }
    if more {
        let middle = pos2(rect.right() - 25.0, rect.center().y);
        let half = 5.4;
        ui.painter().add(egui::Shape::line(vec![middle + vec2(-half / 2.0, -half), middle + vec2(half / 2.0, 0.0), middle + vec2(-half / 2.0, half)], Stroke::new(1.8, bright)));
    }
    s::focus(ui, &resp, rect, 2);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Steam's reminder that its people never write in a chat.
fn notice(ui: &mut Ui, t: &Theme) {
    let steam = ui::steam(t);
    let (bright, words, more) = if steam { (hex(0xffc82c), hex(0xbbaa73), hex(0xe0d4aa)) } else { (t.away, t.text_dim, t.accent) };
    egui::Frame::new().fill(if steam { Color32::from_black_alpha(77) } else { t.surface }).inner_margin(egui::Margin { left: 46, right: 8, top: 12, bottom: 12 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 5.0;
        let sign = Rect::from_min_size(ui.cursor().min + vec2(-38.0, 1.0), Vec2::splat(30.0));
        if steam {
            glyphs::paint(ui, sign, glyphs::ALERT, bright);
        } else {
            ui.painter().text(sign.center(), egui::Align2::CENTER_CENTER, icons::WARNING, w::font(26.0), bright);
        }
        ui.label(w::text(t!("Keep Your Account Safe"), 14.0, bright));
        ui.add(egui::Label::new(w::text(t!("Valve and Steam staff NEVER write to players in chat."), 13.0, words)).wrap());
        let label = t!("More Information").to_uppercase();
        let (rect, resp) = ui.allocate_exact_size(ui.painter().layout_no_wrap(label.clone(), w::font(10.0), more).size(), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &label));
        s::line(ui.painter(), rect.left_center(), Align::Min, &label, w::font(10.0), more);
        ui.painter().extend(egui::Shape::dotted_line(&[rect.left_bottom() + vec2(0.0, 1.0), rect.right_bottom() + vec2(0.0, 1.0)], more, 3.0, 0.5));
        s::focus(ui, &resp, rect, 2);
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            crate::links::open_http("https://help.steampowered.com/faqs/view/6639-EB3C-EC79-FF60");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Sent(RefCell<Vec<Command>>);
    impl Sender for Sent {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(cmd);
        }
    }

    const CHAT: ChatRecipient = ChatRecipient::Friend(2);

    struct Bench {
        ctx: Context,
        theme: Theme,
        state: Steam,
        sent: Sent,
        /// The chat that is drawn, `None` for a window with tabs.
        chat: Option<ChatRecipient>,
    }

    impl Bench {
        fn new(theme: Theme) -> Self {
            let state = Steam { steam_id: 1, friends: [(2, Relationship::Friend)].into(), ..Default::default() };
            Self { ctx: Context::default(), theme, state, sent: Sent::default(), chat: Some(CHAT) }
        }

        fn frame(&self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(740.0, 900.0)));
            let mut out = self.ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| show(ui.ctx(), &self.theme, &self.state, &self.sent, self.chat));
            out.textures_delta.clear();
            let text = |s: &egui::epaint::ClippedShape| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.visual_bounding_rect())) } else { None };
            out.shapes.iter().filter_map(text).collect()
        }

        fn click(&self, label: &str) {
            // The dialog takes some frames to find its place after a step.
            let mut texts = self.frame(vec![]);
            for _ in 0..12 {
                texts = self.frame(vec![]);
            }
            let at = texts.iter().find(|(text, _)| text == label).unwrap_or_else(|| panic!("{label}: {texts:?}")).1.center();
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)]] {
                self.frame(events);
            }
        }
    }

    #[test]
    fn a_report_goes_out_after_its_last_step_only() {
        for theme in [Theme::default(), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::default() }] {
            let mut b = Bench::new(theme);
            assert!(b.frame(vec![]).is_empty());
            ask(&b.ctx, 1, CHAT, 2, (77, 1));
            b.click("Inappropriate Content");
            b.click("Abusive");
            b.click("« Back");
            b.click("Harassment");
            b.click("Doxxing");
            b.click("Add any additional information here.");
            b.frame(vec![egui::Event::Text("my address".into())]);
            assert!(b.sent.0.borrow().is_empty());
            if ui::steam(&b.theme) {
                let texts = b.frame(vec![]);
                let at = |label: &str| texts.iter().find(|(text, _)| text == label).unwrap().1.center().x;
                assert!(at("« Back") < 370.0 - 90.0 && at("Submit Report") > 370.0 + 90.0, "one at each end: {texts:?}");
            }
            b.click("Submit Report");
            let sent = b.sent.0.take();
            let [Command::ReportMessage { id, to: CHAT, from: 2, timestamp: 77, ordinal: 1, reason: 6, text, .. }] = &sent[..] else { panic!("{sent:?}") };
            assert_eq!(text, "my address");
            // It cannot go out twice while Steam has not answered.
            b.frame(vec![]);
            b.click("Submit Report");
            assert!(b.sent.0.take().is_empty());

            b.state.chat_reports.insert(*id, Ok(()));
            b.click("Unfriend");
            assert!(matches!(b.sent.0.take()[..], [Command::RemoveFriend { steam_id: 2 }]));
            b.click("Close");
            assert!(matches!(b.sent.0.take()[..], [Command::BlockFriend { steam_id: 2, block: true }]));
            assert!(b.frame(vec![]).is_empty());
        }
    }

    #[test]
    fn a_step_with_one_choice_is_left_out_and_the_block_can_be_undone() {
        let mut b = Bench::new(Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::default() });
        ask(&b.ctx, 1, CHAT, 2, (77, 1));
        b.click("Suspicious Content");
        b.click("Submit Report");
        let sent = b.sent.0.take();
        let [Command::ReportMessage { id, reason: 16, .. }] = &sent[..] else { panic!("{sent:?}") };
        b.state.chat_reports.insert(*id, Ok(()));
        b.click("Undo the block");
        b.click("Close");
        assert!(b.sent.0.take().is_empty());
    }

    #[test]
    fn nothing_is_sent_when_the_dialog_is_left() {
        let mut b = Bench::new(Theme::default());
        ask(&b.ctx, 1, CHAT, 2, (77, 1));
        b.click("Cancel");
        assert!(b.frame(vec![]).is_empty() && b.sent.0.take().is_empty());
        // The dialog belongs to one chat.
        ask(&b.ctx, 1, ChatRecipient::Friend(3), 3, (77, 1));
        assert!(b.frame(vec![]).is_empty());
        // In a window with tabs it opens over any of them, for the account that began it.
        b.chat = None;
        b.state.steam_id = 9;
        assert!(b.frame(vec![]).is_empty());
        b.state.steam_id = 1;
        b.click("Suspicious Content");
        b.click("Submit Report");
        assert!(matches!(b.sent.0.take()[..], [Command::ReportMessage { to: ChatRecipient::Friend(3), from: 3, .. }]));
        forget(&b.ctx, 1);
        assert!(b.frame(vec![]).is_empty());
    }

    #[test]
    fn every_reason_has_its_own_name() {
        let mut names = Vec::new();
        for group in choices(None).into_iter().chain(choices(Some(Choice::Inappropriate))) {
            for choice in choices(Some(group)) {
                if let Choice::Reason(code) = choice {
                    names.push((reason(code), code));
                }
            }
        }
        names.sort_unstable();
        let all = names.len();
        names.dedup_by_key(|(name, _)| *name);
        assert!(all > 20 && names.len() == all, "{names:?}");
    }
}
