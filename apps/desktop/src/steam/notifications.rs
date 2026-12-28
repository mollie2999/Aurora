//! The panel of the bell and the toasts. Sizes and colors were read in the css
//! of the Steam client, and compared with a picture of its page of all
//! notifications, whose rows are larger.

use super::glyphs::{self, Glyph};
use super::shell;
use crate::app::{News, SteamApp, Toast};
use crate::bigpicture::system::local_time;
use crate::builtin::group_chat::ChatTarget;
use crate::notify::FriendNews;
use crate::shell::{notification_cover, notification_text, notifications_waiting, open_notification};
use client::Command;
use egui::{Align, Color32, CornerRadius, Galley, Painter, Pos2, Rect, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use extensions::Action;
use i18n::t;
use model::{Persona, PersonaState, SteamId, art};
use serde_json::Value;
use std::sync::Arc;
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {}

const SQUARE: CornerRadius = CornerRadius::ZERO;
/// The second line of text in a toast.
const SOFT: Color32 = hex(0xb8bcbf);

// ---------- what a notification says ----------

/// The small picture before a line: a glyph, or Aurora's mark where Steam has its logo.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sign {
    Glyph(Glyph),
    Mark,
}

/// A line of an entry: its parts with their colors, the size of its letters,
/// how many rows it may take and what stands before it.
struct Line {
    parts: Vec<(String, Color32)>,
    size: f32,
    rows: usize,
    sign: Option<Sign>,
}

impl Line {
    fn new(text: impl Into<String>, size: f32, color: Color32) -> Self {
        Self { parts: vec![(text.into(), color)], size, rows: 1, sign: None }
    }

    fn rows(self, rows: usize) -> Self {
        Self { rows, ..self }
    }

    fn text(&self) -> String {
        self.parts.iter().map(|p| p.0.as_str()).collect()
    }

    fn layout(&self, p: &Painter, width: f32) -> Arc<Galley> {
        let mut job = egui::text::LayoutJob::default();
        job.wrap = egui::text::TextWrapping { max_width: width, max_rows: self.rows, overflow_character: Some('…'), ..Default::default() };
        for (text, color) in &self.parts {
            let text = if self.rows == 1 { text.replace('\n', " ") } else { text.clone() };
            job.append(&text, 0.0, egui::TextFormat { line_height: Some(self.size + 3.0), ..egui::TextFormat::simple(w::font(self.size), *color) });
        }
        p.layout_job(job)
    }
}

/// A notification as Steam writes it: its kind, a title and a note.
#[derive(PartialEq, Debug)]
struct Entry {
    sign: Sign,
    kind: String,
    title: String,
    note: String,
}

impl Entry {
    fn lines(&self) -> Vec<Line> {
        let mut lines = vec![Line::new(self.title.clone(), 12.0, Color32::WHITE).rows(if self.note.is_empty() { 2 } else { 1 })];
        if !self.note.is_empty() {
            lines.push(Line::new(self.note.clone(), 11.0, s::TEXT_DIM));
        }
        lines
    }
}

/// A person in the data of a notification, by an id of 32 or 64 bits.
fn person_in(data: &Value, key: &str) -> Option<SteamId> {
    const BASE: u64 = 76_561_197_960_265_728;
    let id = number(data, key).filter(|id| *id > 0)? as u64;
    Some(if id < 1 << 32 { id + BASE } else { id })
}

/// A number in the data of a notification. Steam writes many of them as texts.
fn number(data: &Value, key: &str) -> Option<i64> {
    let v = data.get(key)?;
    v.as_i64().or_else(|| v.as_bool().map(i64::from)).or_else(|| match v.as_str()?.trim() {
        "true" => Some(1),
        "false" => Some(0),
        n => n.parse().ok(),
    })
}

/// What Steam's client says about `n`. The kinds that it has no words for, and
/// those whose data are missing, get Aurora's sentence.
fn entry(state: &client::State, n: &model::Notification) -> Entry {
    let data: Value = serde_json::from_str(&n.data).unwrap_or_default();
    let known = |id: Option<SteamId>| id.map(|id| state.persona(id).display_name()).filter(|name| !name.is_empty());
    let from = || known(n.from);
    let who = || from().unwrap_or_else(|| t!("Someone").into());
    let game = |id: Option<model::AppId>| id.filter(|a| *a != 0 && *a != 753).and_then(|a| state.app_name(a)).map(String::from);
    let said = |key: &str| data.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let flag = |key: &str| number(&data, key) == Some(1);
    let ours = || notification_text(state, n).1;
    let new = |sign: Sign, kind: &str, title: String, note: String| Entry { sign, kind: kind.to_owned(), title, note };
    let sent_by = |name: Option<String>| name.map(|name| t!("from {name}|gift", name = name)).unwrap_or_default();
    use Sign::{Glyph as G, Mark};
    match n.kind {
        2 => new(G(glyphs::GIFT), t!("Gift|notification"), t!("You received a gift!").into(), sent_by(from())),
        3 => {
            let text = said("text").unwrap_or_default();
            let owner = person_in(&data, "owner_steam_id").or(n.from);
            let forum = number(&data, "type") == Some(7) && flag("bis_forum") && !text.is_empty();
            let picture = data.get("json_data").is_some_and(|d| number(&data, "type") == Some(5) && number(d, "file_type") == Some(5));
            let title = match number(&data, "type") {
                _ if flag("brate_limited") && forum => return new(G(glyphs::COMMENT), t!("Comment|notification"), t!("Many new discussions in '{name}'", name = text), String::new()),
                _ if flag("brate_limited") => return new(G(glyphs::COMMENT), t!("Comment|notification"), t!("Many new comments").into(), String::new()),
                Some(10) if owner == Some(state.steam_id) => t!("Your profile").into(),
                Some(10) => known(owner).map(|name| t!("{name}'s profile", name = name)).unwrap_or_else(|| t!("A profile you subscribed to").into()),
                Some(5) if picture && owner == Some(state.steam_id) => t!("Your screenshot").into(),
                Some(5) if picture => t!("Screenshot|notification").into(),
                _ => said("title").or_else(|| said_in(&data, "json_data", "title")).unwrap_or_else(ours),
            };
            let note = if forum { t!("A new discussion in '{name}'", name = text) } else if text.is_empty() { text } else { format!("\"{text}\"") };
            new(G(glyphs::COMMENT), t!("Comment|notification"), title, note)
        }
        4 => {
            let note = match game(n.source_app).or_else(|| game(n.app_id)) {
                Some(name) if n.app_id == Some(753) => name,
                Some(name) => t!("for {name}|item", name = name),
                None => String::new(),
            };
            new(G(glyphs::LAYERS), t!("New inventory item"), n.text.clone().unwrap_or_else(|| t!("You received an item").into()), note)
        }
        5 => match from() {
            Some(name) => {
                let note = match number(&data, "state") {
                    Some(2) => t!("is awaiting your response"),
                    Some(3) => t!("and you are now friends"),
                    _ => t!("sent you a friend request"),
                };
                new(G(glyphs::ADD_PERSON), t!("Friend Request"), name, note.into())
            }
            None => new(G(glyphs::ADD_PERSON), t!("Friend Request"), t!("You received a friend request").into(), String::new()),
        },
        6 => new(G(glyphs::TAG), t!("Sale|notification"), said("title").unwrap_or_else(ours), said("body").unwrap_or_default()),
        8 => {
            let Some(name) = game(n.app_id).or_else(|| n.text.clone()) else {
                return new(G(glyphs::TAG), t!("Wishlist Sale"), t!("There are discounts on your wishlist!").into(), String::new());
            };
            let note = match number(&data, "count").unwrap_or(1) - 1 {
                // Steam names the price here, which is not in the data.
                ..=0 => t!("is on sale").into(),
                1 => t!("and 1 more game are now cheaper!").into(),
                n => t!("and {n} more games are now cheaper!", n = n),
            };
            new(G(glyphs::TAG), t!("Wishlist Sale"), name, note)
        }
        9 => new(G(glyphs::SWAP), t!("Trade Offer"), t!("You received a trade offer!").into(), sent_by(from())),
        10 => {
            let (title, body) = (said("title"), said("body"));
            let note = if title.is_some() { body.clone().unwrap_or_default() } else { String::new() };
            new(Mark, &said("display_name").unwrap_or_default(), title.or(body).unwrap_or_else(ours), note)
        }
        11 => {
            let note = n.ticket.as_ref().map(|id| t!("Ticket {id}", id = id)).unwrap_or_default();
            new(G(glyphs::INFO), t!("Steam Support|steam"), t!("Support has answered you").into(), note)
        }
        12 => {
            let title = if number(&data, "state") == Some(2) { t!("A game has finished") } else { t!("New turn waiting") };
            new(G(glyphs::CONTROLLER), t!("Game Session"), title.into(), game(n.app_id).unwrap_or_default())
        }
        13 => new(G(glyphs::MESSAGE), t!("Message|notification"), ours(), String::new()),
        14 => new(Mark, "", t!("There is a new message from the community").into(), String::new()),
        15 => new(Mark, t!("Family Request"), t!("{name} asks to use some Steam features", name = who()), String::new()),
        16 => new(Mark, t!("Family Invite"), t!("{name} invites you to a Steam Family", name = who()), String::new()),
        17 => new(Mark, t!("Family Purchase Request"), t!("{name} is requesting a purchase", name = who()), game(n.app_id).unwrap_or_default()),
        18 => new(Mark, t!("Family Request"), t!("{name} is requesting additional playtime", name = who()), String::new()),
        19 if number(&data, "action") == Some(1) => new(Mark, t!("Purchase Declined"), t!("{name} has declined your purchase", name = who()), String::new()),
        19 => new(Mark, t!("Family Purchase Request"), ours(), String::new()),
        20 | 21 if data.get("approved").is_some() => {
            let (features, yes) = (n.kind == 20, flag("approved"));
            let (kind, title) = match (features, yes) {
                (true, true) => (t!("Family Request Approved"), t!("{name} allowed the Steam features you asked for", name = who())),
                (true, false) => (t!("Family Request Declined"), t!("{name} did not allow the Steam features you asked for", name = who())),
                (false, true) => (t!("Playtime Request Approved"), t!("{name} gave you the extra playtime you asked for", name = who())),
                (false, false) => (t!("Playtime Request Declined"), t!("{name} did not give you the extra playtime you asked for", name = who())),
            };
            new(Mark, kind, title, String::new())
        }
        22 => new(Mark, t!("Game added"), game(n.app_id).or_else(|| n.text.clone()).map(|name| t!("You have received {name}", name = name)).unwrap_or_else(ours), String::new()),
        28 if flag("is_limited_launch") => new(Mark, t!("Limited Launch Invite"), t!("A friend sent you an invite to a Limited Launch game!").into(), String::new()),
        28 => new(Mark, t!("Playtest Invite"), t!("A friend sent you an invite to a Steam Playtest!").into(), String::new()),
        29 => new(G(glyphs::SWAP), t!("Trade Protection"), t!("A trade was reversed").into(), t!("The other person took it back.").into()),
        30 => {
            let title = match number(&data, "status") {
                Some(1) => t!("Steam has your content report."),
                Some(2 | 3) => t!("Steam has checked your content report."),
                Some(4) => t!("Steam has your objection to a moderation decision."),
                Some(5 | 6) => t!("Steam has checked your objection to a moderation decision."),
                _ => return new(Mark, "", ours(), String::new()),
            };
            new(Mark, "", title.into(), String::new())
        }
        // Steam's client shows none of the others.
        _ => new(G(glyphs::INFO), t!("Notification"), ours(), String::new()),
    }
}

fn said_in(data: &Value, part: &str, key: &str) -> Option<String> {
    data.get(part)?.get(key)?.as_str().filter(|s| !s.is_empty()).map(String::from)
}

/// The time today, the day otherwise. Both are on the local clock.
fn when(time: u64, now: u64) -> String {
    if time / 86_400 == now / 86_400 {
        return format!("{:02}:{:02}", time / 3600 % 24, time / 60 % 60);
    }
    let (_, month, day) = ui::calendar_date(time);
    let month = [t!("Jan"), t!("Feb"), t!("Mar"), t!("Apr"), t!("May"), t!("Jun"), t!("Jul"), t!("Aug"), t!("Sep"), t!("Oct"), t!("Nov"), t!("Dec")][month as usize - 1];
    match i18n::language() {
        i18n::Lang::English => format!("{month} {day}"),
        i18n::Lang::Chinese => format!("{month}{day}日"),
        _ => format!("{day} {month}"),
    }
}

/// The color of the line beside somebody's picture.
fn state_color(p: &Persona) -> Color32 {
    match p.state {
        _ if p.in_game() => hex(0x59bf40),
        PersonaState::Offline | PersonaState::Invisible => s::TEXT_DEAD,
        _ => hex(0x4cb4ff),
    }
}

// ---------- how it is drawn ----------

/// `lines` under each other around the middle of `rect`, over them the kind and
/// the time. The first line starts at the left edge of `rect`.
fn paint_lines(ui: &Ui, rect: Rect, head: Option<(Option<Sign>, &str, &str)>, lines: &[(Arc<Galley>, Option<Sign>)]) {
    let top = if head.is_some() { 16.0 } else { 0.0 };
    let height = top + lines.iter().map(|l| l.0.size().y).sum::<f32>();
    let mut y = (rect.center().y - height / 2.0).round();
    if let Some((sign, kind, time)) = head {
        let mut x = rect.left();
        if let Some(sign) = sign {
            paint_sign(ui, Rect::from_min_size(pos2(x, y + 1.0), Vec2::splat(13.0)), sign, s::TEXT_DIM);
            x += 18.0;
        }
        let time = ui.painter().layout_no_wrap(time.to_owned(), w::font(11.0), s::TEXT_DIM);
        let (kind, width) = shell::text(ui, kind, w::font_medium(11.0), rect.right() - x - time.size().x - 10.5);
        s::galley(ui.painter(), pos2(x, y + 7.5), Align::Min, kind, s::TEXT_DIM);
        s::galley(ui.painter(), pos2(x + if width > 0.0 { width + 10.5 } else { 5.0 }, y + 7.5), Align::Min, time, s::TEXT_DIM);
        y += top;
    }
    for (galley, sign) in lines {
        let mut x = rect.left();
        if let Some(sign) = sign {
            paint_sign(ui, Rect::from_min_size(pos2(x, y + 1.0), Vec2::splat(13.0)), *sign, s::TEXT_DIM);
            x += 18.0;
        }
        ui.painter().galley(pos2(x, y), galley.clone(), Color32::WHITE);
        y += galley.size().y;
    }
}

fn paint_sign(ui: &Ui, rect: Rect, sign: Sign, color: Color32) {
    match sign {
        Sign::Glyph(glyph) => glyphs::paint(ui, rect, glyph, color),
        Sign::Mark => shell::mark(ui, rect, color),
    }
}

/// The picture at the left, 44 points, and the line of a person beside it.
/// Returns where the text begins.
fn paint_picture(ui: &Ui, row: Rect, person: Option<&Persona>, cover: impl FnOnce(Rect) -> bool) -> f32 {
    let rect = Rect::from_min_size(pos2(row.left() + 10.0, row.top() + ((row.height() - 44.0) / 2.0).min(13.0)), Vec2::splat(44.0));
    if !cover(rect) {
        shell::mark(ui, rect, Color32::WHITE);
    }
    let Some(person) = person else { return rect.right() + 12.0 };
    let line = Rect::from_min_size(rect.right_top(), vec2(3.0, 44.0));
    ui.painter().rect_filled(line.translate(vec2(-1.0, 0.0)).with_max_x(line.left()), SQUARE, Color32::from_black_alpha(0xaa));
    ui.painter().rect_filled(line, SQUARE, state_color(person));
    line.right() + 12.0
}

/// Somebody's picture, or a grey square until it is there.
fn face(ui: &Ui, person: &Persona, rect: Rect) -> bool {
    if !w::paint_cover(ui, rect, &art::avatar(person.avatar_hash.as_deref()), SQUARE) {
        ui.painter().rect_filled(rect, SQUARE, s::MENU);
    }
    true
}

// ---------- the bell ----------

/// The panel under the bell.
pub fn panel(app: &SteamApp, bell: &egui::Response, _t: &Theme, data: &model::Notifications, actions: &mut Vec<Action>) -> bool {
    s::panel_under(bell, 300.0, |ui| {
        if heading(ui) {
            crate::links::open_http(&format!("https://steamcommunity.com/profiles/{}/notifications", app.state.steam_id));
            ui.close();
        }
        list(ui, &app.state, &app.client, data, actions);
    });
    true
}

/// "Notifications" and "View All". True when that was clicked.
fn heading(ui: &mut Ui) -> bool {
    ui.spacing_mut().item_spacing.y = 2.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
    s::line(ui.painter(), pos2(rect.left() + 15.0, rect.top() + 24.0), Align::Min, t!("Notifications"), w::font_bold(16.0), Color32::WHITE);
    let label = t!("View All");
    let word = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), Color32::PLACEHOLDER);
    let size = vec2((word.size().x + 20.0).ceil(), 29.0);
    let button = Rect::from_min_size(pos2(rect.right() - 4.0 - size.x, rect.top() + 10.0), size);
    let resp = ui.interact(button, ui.scope_id().with("view-all"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let k = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.25);
    ui.painter().rect_filled(button, CornerRadius::same(2), w::mix(s::MENU, s::TEXT_DEAD, k));
    s::galley(ui.painter(), button.center(), Align::Center, word, Color32::WHITE);
    s::focus(ui, &resp, button, CornerRadius::same(2));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn list(ui: &mut Ui, state: &client::State, client: &client::Client, data: &model::Notifications, actions: &mut Vec<Action>) {
    let waiting = counted(data);
    if waiting.is_empty() && data.items.is_empty() {
        return empty(ui);
    }
    ui.add_space(4.0);
    let now = local_time(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
        for (sign, text, kind) in waiting {
            if count_row(ui, sign, &text) {
                open_notification(state, &model::Notification { kind, ..Default::default() }, actions);
                ui.close();
            }
        }
        for n in data.items.iter().take(40) {
            if row(ui, state, n, &when(local_time(n.time), now)) {
                if !n.read {
                    client.send(Command::MarkNotificationsRead { ids: vec![n.id] });
                }
                open_notification(state, n, actions);
                ui.close();
            }
        }
    });
    // Steam's panel does not have this one.
    if data.unread > 0 && ui.vertical_centered(|ui| s::button_sized(ui, t!("Mark all as read"), s::Look::Bare, 28.0, 12.0, 0.0)).inner.clicked() {
        client.send(Command::MarkNotificationsRead { ids: vec![] });
    }
}

/// The lines over the list that count what waits. As in Steam, one is left out
/// when the new entries of the list say the same.
fn counted(data: &model::Notifications) -> Vec<(Sign, String, i32)> {
    let new = |kind: i32| data.items.iter().filter(|n| n.kind == kind && !n.read).count() as u32;
    let signs = |kind: i32| match kind {
        2 => (Sign::Glyph(glyphs::GIFT), data.pending_gifts, if data.pending_gifts == 1 { t!("1 New Gift").into() } else { t!("{n} New Gifts", n = data.pending_gifts) }),
        5 => (Sign::Glyph(glyphs::ADD_PERSON), data.pending_friends, if data.pending_friends == 1 { t!("1 New Friend Request").into() } else { t!("{n} New Friend Requests", n = data.pending_friends) }),
        _ => (Sign::Glyph(glyphs::SHIELD), data.confirmations, t!("Mobile confirmations: {n}", n = data.confirmations)),
    };
    let lines = notifications_waiting(data).into_iter().map(|(.., kind)| (kind, signs(kind)));
    lines.filter(|(kind, (_, count, _))| new(*kind) != *count).map(|(kind, (sign, _, text))| (sign, text, kind)).collect()
}

/// "2 New Gifts": 36 points high, over the list.
fn count_row(ui: &mut Ui, sign: Sign, text: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    ui.painter().rect_filled(rect, CornerRadius::same(2), if resp.hovered() { hex(0x474f5c) } else { s::MENU });
    paint_sign(ui, Rect::from_center_size(pos2(rect.left() + 23.0, rect.center().y), Vec2::splat(18.0)), sign, s::TEXT);
    let (word, _) = shell::text(ui, text, w::font(12.0), rect.width() - 52.0);
    s::galley(ui.painter(), pos2(rect.left() + 42.0, rect.center().y), Align::Min, word, s::TEXT);
    s::focus(ui, &resp, rect.shrink(3.0), SQUARE);
    shell::hand(resp).clicked()
}

/// One notification, 70 points high.
fn row(ui: &mut Ui, state: &client::State, n: &model::Notification, time: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let entry = entry(state, n);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {} {}", entry.kind, entry.title, entry.note)));
    let fill = match (n.read, resp.hovered()) {
        (true, false) => Color32::from_rgba_unmultiplied(0x23, 0x26, 0x2e, 0x80),
        (true, true) => Color32::from_rgba_unmultiplied(0x23, 0x26, 0x2e, 0xcc),
        (false, false) => hex(0x323640),
        (false, true) => s::MENU,
    };
    ui.painter().rect_filled(rect, SQUARE, fill);
    let person = n.from.filter(|_| n.kind == 5).map(|id| state.persona(id));
    let left = paint_picture(ui, rect, person.as_ref(), |at| notification_cover(ui, state, n, at, SQUARE));
    let room = Rect::from_min_max(pos2(left, rect.top()), rect.max - vec2(10.0, 0.0));
    let lines: Vec<_> = entry.lines().iter().map(|l| (l.layout(ui.painter(), room.width()), l.sign)).collect();
    paint_lines(ui, room, Some((Some(entry.sign), &entry.kind, time)), &lines);
    if !n.read {
        let dot = pos2(rect.right() - 13.0, rect.top() + 11.0);
        ui.painter().circle_filled(dot, 5.0, hex(0x57a11c).gamma_multiply(0.25));
        ui.painter().circle_filled(dot, 3.0, hex(0x57a11c));
    }
    s::focus(ui, &resp, rect.shrink(3.0), SQUARE);
    shell::hand(resp).clicked()
}

/// What the panel says while there is nothing in it.
fn empty(ui: &mut Ui) {
    egui::Frame::new().inner_margin(20).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 15.0;
            ui.label(w::text(t!("Nothing new at the moment."), 12.0, s::TEXT));
            let more = t!("Steam's notifications about your wishlist, friends, games, inventory and other things appear here.");
            ui.label(w::text(more, 12.0, hex(0xb8bcbf)));
        });
    });
}

// ---------- the toasts ----------

/// The size of a toast, and the seconds in which it comes in and leaves.
const TOAST: Vec2 = vec2(283.0, 70.0);
const SLIDE: f64 = 0.3;

/// A toast, laid out: who it shows and what it says.
struct Card {
    person: Option<Persona>,
    head: Option<(Sign, String)>,
    lines: Vec<(Arc<Galley>, Option<Sign>)>,
    height: f32,
    /// How much of it has come in, 0 to 1.
    k: f32,
}

/// How much of a toast that came up at `since` and stays until `until` shows at `now`.
fn shown(since: f64, until: f64, now: f64) -> f32 {
    ((now - since).min(until + SLIDE - now) / SLIDE).clamp(0.0, 1.0) as f32
}

/// How many of these heights fit into `room`, counted from the last one, which
/// always shows.
fn fitting(heights: impl DoubleEndedIterator<Item = f32>, room: f32) -> usize {
    let mut sum = 0.0;
    heights.rev().take_while(|h| { sum += h; sum <= room }).count().max(1)
}

/// The head and the lines of a toast. Pop-ups that only have a text are
/// Aurora's own; the others look as in Steam.
fn words(state: &client::State, toast: &Toast) -> (Option<(Sign, String)>, Vec<Line>) {
    let name = |id: SteamId| state.persona(id).display_name();
    match &toast.news {
        News::Text if toast.body.is_empty() => (None, vec![Line::new(toast.title.clone(), 12.0, Color32::WHITE).rows(8)]),
        News::Text => (Some((Sign::Glyph(glyphs::INFO), toast.title.clone())), vec![Line::new(toast.body.clone(), 12.0, Color32::WHITE).rows(8)]),
        News::Message { from, to, text } => {
            let mut lines = Vec::new();
            if matches!(to, ChatTarget::Group(_)) {
                lines.push(Line::new(toast.title.clone(), 12.0, SOFT));
            }
            let rows = 2 - lines.len();
            lines.push(Line::new(name(*from), 12.0, Color32::WHITE));
            lines.push(Line { sign: Some(Sign::Glyph(glyphs::MESSAGE)), ..Line::new(text.clone(), 12.0, SOFT).rows(rows) });
            (None, lines)
        }
        News::Friend(id, FriendNews::CameOnline) => {
            let whole = t!("is now {state}", state = "\u{1}");
            let (before, after) = whole.split_once('\u{1}').unwrap_or((&whole, ""));
            let parts = vec![(before.to_owned(), SOFT), (t!("online|toast").to_owned(), hex(0x4c92ae)), (after.to_owned(), SOFT)];
            (None, vec![Line::new(name(*id), 12.0, hex(0x6dcff6)), Line { parts, ..Line::new("", 11.0, SOFT) }])
        }
        News::Friend(id, FriendNews::Plays(app)) => {
            let game = app.and_then(|a| state.app_name(a)).map(String::from).or_else(|| state.persona(*id).game_name).unwrap_or_else(|| t!("a game").into());
            (None, vec![Line::new(name(*id), 12.0, hex(0xe3ffc2)), Line::new(t!("is playing|toast"), 11.0, SOFT), Line::new(game, 11.0, hex(0x91c257))])
        }
        News::Call(id) => {
            let line = Line { sign: Some(Sign::Glyph(glyphs::VOICE)), ..Line::new(t!("Voice Chat Request"), 12.0, SOFT) };
            (None, vec![Line::new(name(*id), 12.0, Color32::WHITE), line])
        }
        News::Steam(n) => {
            let entry = entry(state, n);
            (Some((entry.sign, entry.kind.clone())), entry.lines())
        }
        News::Download(app) => {
            let lines = vec![
                Line::new(state.app_name(*app).unwrap_or(&toast.title), 12.0, Color32::WHITE),
                Line::new(t!("You can start playing now"), 11.0, s::TEXT_DIM),
            ];
            (Some((Sign::Glyph(glyphs::INSTALL), t!("Download Complete").into())), lines)
        }
    }
}

/// `width` is that of the box: a window can be narrower than Steam's 283 points.
fn card(p: &Painter, state: &client::State, toast: &Toast, now: f64, width: f32) -> Card {
    let person = match &toast.news {
        News::Message { from: id, .. } | News::Friend(id, _) | News::Call(id) => Some(state.persona(*id)),
        News::Steam(n) if n.kind == 5 => n.from.map(|id| state.persona(id)),
        _ => None,
    };
    let (head, lines) = words(state, toast);
    let room = width - 10.0 - 44.0 - 12.0 - 10.0 - if person.is_some() { 3.0 } else { 0.0 };
    let lines: Vec<_> = lines.iter().filter(|l| !l.text().trim().is_empty()).map(|l| (l.layout(p, room - if l.sign.is_some() { 18.0 } else { 0.0 }), l.sign)).collect();
    // Steam's texts always fit. Aurora's can be longer, and then the box grows.
    let text = lines.iter().map(|l| l.0.size().y).sum::<f32>() + if head.is_some() { 16.0 } else { 0.0 };
    Card { person, head, lines, height: TOAST.y.max(text + 16.0), k: shown(toast.since, toast.until, now) }
}

/// The boxes that slide in at the lower right. Steam has them in the corner of
/// the screen; a window can't be placed there on Wayland, so they are in the
/// corner of the main window, over its bottom bar.
pub fn toasts(app: &mut SteamApp, ctx: &egui::Context, keyboard_inset: f32) -> bool {
    let now = ctx.input(|i| i.time);
    app.toasts.retain(|t| t.until + SLIDE > now);
    if app.toasts.is_empty() {
        return true;
    }
    let small = app.prefs.small_mode || app.state.phase != client::state::Phase::LoggedIn;
    let screen = ctx.content_rect();
    // Over the bottom bar, or the line of buttons in Big Picture.
    let foot = if app.bigpicture.active { 48.0 } else if small { 0.0 } else { 51.0 };
    let floor = screen.bottom() - keyboard_inset.max(foot);
    let id = egui::Id::unique("steam-toasts");
    let probe = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, id));
    let width = TOAST.x.min(screen.width());
    // The last ones, the newest at the bottom, as many as there is room for under the title row.
    let mut first = app.toasts.len().saturating_sub(Toast::SHOWN);
    let mut cards: Vec<Card> = app.toasts[first..].iter().map(|t| card(&probe, &app.state, t, now, width)).collect();
    let over = cards.len() - fitting(cards.iter().map(|c| c.height), floor - screen.top() - 32.0);
    cards.drain(..over);
    first += over;
    let height: f32 = cards.iter().map(|c| (c.height * c.k).ceil()).sum();
    let corner = pos2(screen.right() - width, floor - height);
    let mut picked = None;
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(corner).constrain(false).show(ctx, |ui| {
        ui.set_clip_rect(screen.with_max_y(floor));
        let (whole, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let mut top = whole.top();
        for (i, card) in cards.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(whole.left(), top), vec2(width, card.height));
            top += (card.height * card.k).ceil();
            let part = match (i, cards.len()) {
                (0, 2..) => -10.0,
                (i, n) if n > 2 && i + 1 == n => -148.0,
                _ => -77.0,
            };
            let resp = paint_card(ui, rect.intersect(ui.clip_rect()), rect, card, &app.state, &app.toasts[first + i], part);
            if resp.clicked() || resp.middle_clicked() {
                picked = Some((first + i, resp.clicked()));
            }
        }
    });
    if cards.iter().any(|c| c.k < 1.0) {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if let Some((i, open)) = picked {
        let toast = app.toasts.remove(i);
        if open {
            open_news(app, ctx, toast.news);
        }
    }
    true
}

/// `part` is where the large pale mark lies: over a pile it goes on from one box to the next.
fn paint_card(ui: &mut Ui, seen: Rect, rect: Rect, card: &Card, state: &client::State, toast: &Toast, part: f32) -> egui::Response {
    let resp = ui.interact(seen, ui.scope_id().with(("toast", toast.serial)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Alert, true, format!("{} {}", toast.title, toast.body)));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &inner;
    let k = shell::over(ui, &resp, 0.3);
    // Light from the top left corner, and more of it under the pointer.
    let glow = |at: Pos2| {
        let d = vec2((at.x - rect.left()) / (1.5542 * rect.width()), (at.y - rect.top()) / rect.height()).length().min(1.0);
        let rest = w::mix(s::CARD, hex(0x0e141b), d);
        w::mix(rest, w::mix(hex(0x1f2a39), w::mix(rest, hex(0x1aa0ff), 0.325), d), 0.5 * k)
    };
    ui.painter().add(s::shaded(rect, 14, 6, 0.0, glow));
    let size = 0.8 * rect.width();
    let mark = Rect::from_min_size(pos2(rect.right() + 75.0 - size, rect.top() + part), Vec2::splat(size));
    shell::mark(ui, mark, w::mix(Color32::WHITE, s::BLUE, k).gamma_multiply(0.05 + 0.05 * k));
    let left = paint_picture(ui, rect, card.person.as_ref(), |at| match (&card.person, &toast.news) {
        (Some(person), _) => face(ui, person, at),
        (None, News::Steam(n)) => notification_cover(ui, state, n, at, SQUARE),
        (None, News::Download(app)) => w::paint_cover(ui, at, &art::capsule(*app), SQUARE) || w::paint_cover(ui, at, &art::header(*app), SQUARE),
        _ => false,
    });
    let room = Rect::from_min_max(pos2(left, rect.top()), rect.max - vec2(10.0, 0.0));
    paint_lines(ui, room, card.head.as_ref().map(|(sign, kind)| (Some(*sign), kind.as_str(), "")), &card.lines);
    shell::hand(resp)
}

/// Where a click on a toast leads.
fn open_news(app: &mut SteamApp, ctx: &egui::Context, news: News) {
    let mut actions = Vec::new();
    match news {
        News::Text => {}
        News::Message { to, .. } if super::chat::open(app, ctx, to) => {}
        News::Message { to, .. } => {
            app.friends_window.open = true;
            app.friends_window.chat = Some(to);
            app.friends_window.group_ui.chat_id = None;
        }
        News::Friend(id, _) | News::Call(id) => actions.push(Action::OpenChat(id)),
        News::Steam(n) => {
            app.client.send(Command::MarkNotificationsRead { ids: vec![n.id] });
            open_notification(&app.state, &n, &mut actions);
        }
        News::Download(id) => actions.push(Action::Navigate { page: "library".into(), arg: Some(id.to_string()) }),
    }
    app.apply_actions(ctx, actions);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Shape;

    const FRIEND: SteamId = 76_561_197_960_265_728 + 101;

    fn state() -> client::State {
        let mut state = client::State { steam_id: 76_561_197_960_265_729, ..Default::default() };
        let ferris = Persona { steam_id: FRIEND, name: "Ferris".into(), state: PersonaState::Online, ..Default::default() };
        state.apply(&client::Event::Personas(vec![ferris]));
        state.apply(&client::Event::Apps(vec![model::OwnedApp { app_id: 620, name: "Portal 2".into(), ..Default::default() }]));
        state
    }

    fn note(kind: i32, data: &str) -> model::Notification {
        let v: Value = serde_json::from_str(data).unwrap();
        let app_id = number(&v, "appid").or_else(|| number(&v, "app_id")).map(|a| a as model::AppId);
        let from = ["requestor_id", "sender", "inviter", "steamid_approver", "owner_steam_id", "gifter_account"].iter().find_map(|k| person_in(&v, k));
        model::Notification { kind, app_id, from, data: data.into(), ..Default::default() }
    }

    #[test]
    fn a_notification_has_steams_words() {
        let state = state();
        let said = |n: &model::Notification| {
            let e = entry(&state, n);
            [e.kind, e.title, e.note].join(" | ")
        };
        for (kind, data, words) in [
            (2, r#"{"gifter_account":101}"#, "Gift | You received a gift! | from Ferris"),
            (3, r#"{"type":"7","bis_forum":"1","title":"Why all the gear?","text":"General Discussions","owner_steam_id":"103582791429521412"}"#, "Comment | Why all the gear? | A new discussion in 'General Discussions'"),
            (3, r#"{"type":10,"text":"+rep","owner_steam_id":"76561197960265729","account_id":101}"#, "Comment | Your profile | \"+rep\""),
            (3, r#"{"type":10,"text":"hi","owner_steam_id":"76561197960265829"}"#, "Comment | Ferris's profile | \"hi\""),
            (4, r#"{"app_id":"620","asset_id":"1"}"#, "New inventory item | You received an item | for Portal 2"),
            (5, r#"{"requestor_id":"101","state":1}"#, "Friend Request | Ferris | sent you a friend request"),
            (5, r#"{"requestor_id":"101","state":3}"#, "Friend Request | Ferris | and you are now friends"),
            (6, r#"{"title":"Winter Sale","body":"Until 5 January"}"#, "Sale | Winter Sale | Until 5 January"),
            (8, r#"{"appid":620,"count":1}"#, "Wishlist Sale | Portal 2 | is on sale"),
            (8, r#"{"appid":620,"count":7}"#, "Wishlist Sale | Portal 2 | and 6 more games are now cheaper!"),
            (9, r#"{"sender":"101"}"#, "Trade Offer | You received a trade offer! | from Ferris"),
            (12, r#"{"appid":"620","state":"1"}"#, "Game Session | New turn waiting | Portal 2"),
            (16, r#"{"inviter":"76561197960265829"}"#, "Family Invite | Ferris invites you to a Steam Family | "),
            (20, r#"{"steamid_approver":"101","approved":true}"#, "Family Request Approved | Ferris allowed the Steam features you asked for | "),
            (21, r#"{"steamid_approver":"101","approved":false}"#, "Playtime Request Declined | Ferris did not give you the extra playtime you asked for | "),
            (28, r#"{"appid":620}"#, "Playtest Invite | A friend sent you an invite to a Steam Playtest! | "),
            (30, r#"{"status":4}"#, " | Steam has your objection to a moderation decision. | "),
            // Steam's client has no words for it.
            (27, r#"{"appid":620}"#, "Notification | Portal 2 has a new event | "),
        ] {
            assert_eq!(said(&note(kind, data)), words, "{kind}");
        }
        // Every kind says something, also without its data.
        for kind in 0..=32 {
            assert!(!entry(&state, &model::Notification { kind, ..Default::default() }).title.is_empty(), "{kind}");
        }
    }

    #[test]
    fn a_notification_has_the_time_today_and_the_day_before() {
        let noon = 1_798_286_400; // 26 December 2026, 12:00 UTC
        assert_eq!(when(noon - 3600, noon), "11:00");
        assert_eq!(when(noon - 86_400, noon), "Dec 25");
        assert_eq!(when(noon - 13 * 3600, noon), "Dec 25", "an hour before midnight");
    }

    /// What `add` paints in the third frame: egui measures a new popup in the first one.
    fn shapes(ctx: &egui::Context, mut add: impl FnMut(&mut Ui)) -> Vec<Shape> {
        let mut out = Vec::new();
        for i in 0..3 {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0));
            let mut full = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(i as f64), ..Default::default() }, |ui| add(ui));
            full.textures_delta.clear();
            out = full.shapes.into_iter().map(|s| s.shape).collect();
        }
        out
    }

    fn steam() -> egui::Context {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        egui_extras::install_image_loaders(&ctx);
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&ctx);
        ctx
    }

    fn rects(shapes: &[Shape], fill: Color32) -> Vec<Rect> {
        shapes.iter().filter_map(|s| if let Shape::Rect(r) = s { (r.fill == fill).then_some(r.rect) } else { None }).collect()
    }

    #[test]
    fn the_panel_is_as_wide_as_steams_and_its_rows_are_70_high() {
        let state = state();
        let client = client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0);
        let gift = |id, read| model::Notification { id, kind: 2, time: 1, read, ..Default::default() };
        let show = |data: &model::Notifications| {
            shapes(&steam(), |ui| {
                let bell = ui.interact(Rect::from_min_max(pos2(907.0, 7.0), pos2(955.0, 30.0)), ui.scope_id().with("bell"), Sense::click());
                egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&bell));
                s::panel_under(&bell, 300.0, |ui| {
                    heading(ui);
                    list(ui, &state, &client, data, &mut Vec::new());
                });
            })
        };
        let mut data = model::Notifications { items: vec![gift(1, false), gift(2, true)], unread: 1, pending_gifts: 2, ..Default::default() };
        let seen = show(&data);
        let frame = rects(&seen, s::DIALOG)[0];
        assert_eq!((frame.left(), frame.right(), frame.top()), (655.0, 955.0, 30.0), "with its border");
        let count: Vec<Rect> = rects(&seen, s::MENU).into_iter().filter(|r| r.width() > 200.0).collect();
        assert_eq!(count.iter().map(|r| (r.top(), r.height())).collect::<Vec<_>>(), [(88.0, 36.0)], "two gifts wait, one is new in the list");
        let (new, old) = (rects(&seen, hex(0x323640)), rects(&seen, Color32::from_rgba_unmultiplied(0x23, 0x26, 0x2e, 0x80)));
        assert_eq!((new[0].top(), new[0].height(), old[0].top(), old[0].height()), (126.0, 70.0, 198.0, 70.0));
        // The list says it all.
        data.pending_gifts = 1;
        assert!(rects(&show(&data), s::MENU).iter().all(|r| r.width() < 200.0));
        assert!(rects(&show(&Default::default()), hex(0x323640)).is_empty());
    }

    #[test]
    fn a_toast_slides_in_stays_and_leaves() {
        let at = |now| shown(100.0, 105.0, now);
        assert_eq!([99.9, 100.0, 100.3, 102.0, 105.0, 105.3, 106.0].map(at), [0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
        assert!((at(100.15) - 0.5).abs() < 0.01 && (at(105.15) - 0.5).abs() < 0.01);
        assert_eq!(shown(100.0, 109.0, 104.0), 1.0, "a second message came at 104: the box stays");
    }

    #[test]
    fn only_as_many_toasts_show_as_there_is_room_for() {
        assert_eq!(fitting([70.0; 4].into_iter(), 700.0), 4);
        // The window of Small Mode, 300 high.
        assert_eq!(fitting([70.0; 4].into_iter(), 268.0), 3);
        assert_eq!(fitting([200.0, 70.0, 70.0].into_iter(), 268.0), 2, "the newest ones");
        assert_eq!(fitting([70.0; 4].into_iter(), 20.0), 1);
    }

    #[test]
    fn a_toast_is_as_large_as_steams_and_grows_for_a_long_text() {
        let state = state();
        let toast = |news, title: &str, body: &str| Toast { title: title.into(), body: body.into(), since: 100.0, until: 105.0, news, serial: 0 };
        let long = "The saved sign-in for this account isn't available on this computer any more. ".repeat(3);
        let ctx = steam();
        let mut heights = Vec::new();
        shapes(&ctx, |ui| {
            heights = [
                toast(News::Text, "SteamID copied", ""),
                toast(News::Text, "Something went wrong", &long),
                toast(News::Friend(FRIEND, FriendNews::Plays(Some(620))), "Ferris", "Playing Portal 2"),
                toast(News::Message { from: FRIEND, to: ChatTarget::Friend(FRIEND), text: long.clone() }, "Ferris", &long),
                toast(News::Download(620), "Portal 2", ""),
            ]
            .map(|t| card(ui.painter(), &state, &t, 102.0, TOAST.x).height)
            .to_vec();
            // In a window of 230 points the words stop at its edge.
            let narrow = card(ui.painter(), &state, &toast(News::Text, &"word ".repeat(30), ""), 102.0, 230.0);
            assert!(narrow.lines.iter().all(|l| l.0.size().x <= 230.0 - 76.0) && narrow.height > 70.0);
        });
        assert_eq!((heights[0], heights[2], heights[3], heights[4]), (70.0, 70.0, 70.0, 70.0));
        assert!(heights[1] > 90.0, "{heights:?}");

        let plays = toast(News::Friend(FRIEND, FriendNews::Plays(Some(620))), "Ferris", "");
        let texts: Vec<String> = words(&state, &plays).1.iter().map(Line::text).collect();
        assert_eq!(texts, ["Ferris", "is playing", "Portal 2"]);
        let online = toast(News::Friend(FRIEND, FriendNews::CameOnline), "Ferris", "");
        assert_eq!(words(&state, &online).1[1].text(), "is now online");
    }
}
