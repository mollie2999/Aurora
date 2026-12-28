//! A Steam group in the Steam interface: its head with the pictures of members,
//! the front with its parts, the members, the comments, and the announcements
//! on a page of their own. The events of a month stand beside a calendar. What
//! it shows and does is in `builtin/hub/group.rs`.
//!
//! Places and colors were read off public groups at the width they have in the
//! Steam client, 1252 points.

use super::*;
use crate::builtin::hub::group::{self as own, Next, Step};
use crate::bigpicture::system::local_time;
use crate::steam::glyphs;
use client::hub::{Announced, EventLine, Group, GroupPost, Member, Presence, Rank};
use egui::{Margin, Pos2, Response, Shape, Stroke, pos2};
use parts::FAINT;
use store::events::EventKind;

/// The height of the head, with the blue line under its tabs.
const HEAD_HIGH: f32 = 242.0;
/// The words of a group, and its links.
const WORDS: Color32 = hex(0xc1cacf);
const MEMBERS: Color32 = hex(0x9a9a9a);
const IN_GAME: Color32 = hex(0x8bc53f);
const ONLINE: Color32 = hex(0x62a7e3);

/// The group, or what stands there while it is not here.
fn ready<'a>(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io<'a>, key: &str) -> Option<&'a Group> {
    match hv.group(io, key) {
        None => {
            w::loading(ui, t, t!("Loading…"));
            None
        }
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::Group { key: key.to_owned(), language: io.lang() });
            }
            None
        }
        Some(Ok(g)) => Some(g),
    }
}

/// How large the name is: 34 for a short one, less for each letter over 16.
fn name_size(letters: usize) -> f32 {
    (34.0 - (0.4 * letters.saturating_sub(16) as f32).round()).max(18.0)
}

/// The name of the group over the pictures of members, the account's place and
/// the tabs. `None`: a forum or a discussion of the group.
pub(super) fn header(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str, tab: Option<GroupTab>) {
    let group = hv.group(io, key).and_then(|g| g.as_ref().ok());
    w::centered(ui, WIDE, 20.0, |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_HIGH), Sense::hover());
        if let Some(g) = group {
            tiles(ui, head, g);
            name(ui, head, g);
            membership(hv, ui, io, head, g);
            friends(ui, io, head, g);
            hv.leave_question(ui, t, io, g);
        }
        if let Some(view) = tabs(ui, head, group, key, tab) {
            io.go(view);
        }
    });
}

/// Pictures of members under a veil, three rows of eleven.
fn tiles(ui: &mut Ui, head: Rect, g: &Group) {
    const SIZE: f32 = 85.0;
    let area = Rect::from_min_max(head.min + vec2(14.0, 12.0), head.max);
    let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(area));
    clipped.set_clip_rect(area.intersect(ui.clip_rect()));
    for (i, face) in g.faces.iter().take(33).enumerate() {
        let min = area.min + SIZE * vec2((i % 11) as f32, (i / 11) as f32);
        w::paint_cover(&clipped, Rect::from_min_size(min, egui::Vec2::splat(SIZE)), face, CornerRadius::ZERO);
    }
    // The veil closes over the last 60 points.
    let veil = hex(0x17202f);
    let from = area.bottom() - 60.0;
    clipped.painter().rect_filled(area.with_max_y(from), CornerRadius::ZERO, veil.gamma_multiply(0.85));
    w::gradient(clipped.painter(), area.with_min_y(from), veil.gamma_multiply(0.85), veil, false);
}

fn name(ui: &Ui, head: Rect, g: &Group) {
    let p = ui.painter();
    let frame = Rect::from_min_size(head.min, egui::Vec2::splat(192.0));
    p.rect_filled(frame, CornerRadius::ZERO, Color32::from_black_alpha(90));
    let picture = frame.shrink(4.0);
    if !w::paint_cover(ui, picture, &g.avatar, CornerRadius::ZERO) {
        p.rect_filled(picture, CornerRadius::ZERO, hex(0x2a313c));
    }
    let label = p.layout_no_wrap(t!("Steam group").to_uppercase(), w::font(11.0), hex(0x949491));
    let band = Rect::from_min_size(head.min + vec2(188.0, 52.0), vec2(label.size().x + 22.0, 23.0));
    p.rect_filled(band, CornerRadius::ZERO, Color32::BLACK);
    s::galley(p, band.left_center() + vec2(11.0, 0.0), Align::Min, label, hex(0x949491));
    let size = name_size(g.name.chars().count() + g.abbreviation.chars().count());
    let mut job = egui::text::LayoutJob::default();
    job.append(&g.name, 0.0, egui::TextFormat::simple(w::font(size), Color32::WHITE));
    if !g.abbreviation.is_empty() {
        job.append(&g.abbreviation, 9.0, egui::TextFormat::simple(w::font((size * 0.71).round()), hex(0xacacac)));
    }
    let text = s::cut_job(p, job, 458.0);
    let band = Rect::from_min_size(head.min + vec2(188.0, 75.0), vec2(text.size().x + 22.0, 45.0));
    p.rect_filled(band, CornerRadius::ZERO, Color32::from_black_alpha(153));
    s::galley(p, band.left_center() + vec2(11.0, -1.0), Align::Min, text, Color32::WHITE);
}

/// The black frame at the right with what can be done from where the account stands.
fn membership(hv: &mut HubView, ui: &mut Ui, io: &mut Io, head: Rect, g: &Group) {
    if io.state.steam_id == 0 {
        return;
    }
    let (waiting, lost) = own::changing(ui.ctx(), io.state, g.id);
    io.actions.extend(lost.map(|why| Action::Toast(i18n::tr_dyn(why))));
    let step = own::step(own::place(io.state, g.id), &g.join);
    let right = head.right() + 6.0;
    let frame = |top: f32, wide: f32, high: f32| Rect::from_min_size(pos2(right - wide, head.top() + top), vec2(wide, high));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(head.expand(6.0)));
    if waiting {
        inner.disable();
    }
    let ui = &mut inner;
    let black = |ui: &Ui, rect: Rect| _ = ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(51));
    match step {
        Step::Join(words) => {
            let area = frame(75.0, write::green_width(ui, &words) + 12.0, 44.0);
            black(ui, area);
            if write::green(ui, "join", area.shrink(6.0), &words).clicked() {
                own::change(io, g.id, Request::JoinGroup { group: g.id, key: own::key_of(g) });
            }
        }
        Step::Answer => {
            let (yes, no) = (t!("Accept"), t!("Ignore"));
            let (a, b) = (write::green_width(ui, yes), web::button_width(ui, no, Look::Tint));
            let words = ui.painter().layout_no_wrap(t!("You're invited to this group").to_owned(), w::font(11.0), hex(0x9d9d9d));
            let area = frame(54.0, (a + b + 6.0).max(words.size().x) + 12.0, 65.0);
            black(ui, area);
            s::galley(ui.painter(), pos2(area.center().x, area.top() + 13.0), Align::Center, words, hex(0x9d9d9d));
            let from = pos2(area.center().x - (a + b + 6.0) / 2.0, area.bottom() - 38.0);
            let mut choice = None;
            if write::green(ui, "accept", Rect::from_min_size(from, vec2(a, 32.0)), yes).clicked() {
                choice = Some(true);
            }
            if web::button_at(ui, "ignore", Rect::from_min_size(from + vec2(a + 6.0, 0.0), vec2(b, 32.0)), no, Look::Tint).clicked() {
                choice = Some(false);
            }
            if let Some(accept) = choice {
                own::change(io, g.id, Request::AnswerGroupInvite { group: g.id, accept });
            }
        }
        // Members find the way out at the right of the page.
        Step::Leave => {}
        Step::TakeBack => {
            let words = t!("Cancel Request");
            let area = frame(75.0, web::button_width(ui, words, Look::Tint) + 12.0, 44.0);
            black(ui, area);
            if web::button_at(ui, "take-back", area.shrink(6.0), words, Look::Tint).clicked() {
                hv.groups.leave = Some(g.id);
            }
        }
        Step::None(why) => {
            let words = ui.painter().layout_no_wrap(why.to_owned(), w::font(13.0), hex(0x9d9d9d));
            let area = frame(75.0, words.size().x + 12.0, 44.0);
            black(ui, area);
            s::galley(ui.painter(), area.center(), Align::Center, words, hex(0x9d9d9d));
        }
    }
}

/// The friends who are in the group, in a black band at the right.
fn friends(ui: &mut Ui, io: &mut Io, head: Rect, g: &Group) {
    // shortcut: only among the first 1000 members, which Steam lists; the page of a larger group knows more of them.
    let list = own::friends_in(io.state, g);
    if list.is_empty() {
        return;
    }
    let format = |color| egui::TextFormat { line_height: Some(16.0), ..egui::TextFormat::simple(w::font(12.0), color) };
    let mut job = egui::text::LayoutJob::single_section(format!("{}\n{}", t!("{n} friends|group", n = list.len()), t!("in this group|group")), format(hex(0x828282)));
    job.halign = Align::Max;
    let words = ui.painter().layout_job(job);
    let room = ((680.0 - words.size().x - 30.0) / 42.0) as usize;
    let shown = &list[..list.len().min(room)];
    let faces = 42.0 * shown.len() as f32;
    let band = Rect::from_min_max(pos2(head.right() - faces - words.size().x - 24.0, head.top() + 133.0), pos2(head.right() + 6.0, head.top() + 187.0));
    ui.painter().rect_filled(band, CornerRadius::ZERO, Color32::BLACK);
    let edge = head.right() - faces;
    ui.painter().galley(pos2(edge - 9.0, band.top() + 10.0), words, hex(0x828282));
    for (i, id) in shown.iter().enumerate() {
        let rect = Rect::from_min_size(pos2(edge + 42.0 * i as f32, band.top() + 6.0), egui::Vec2::splat(42.0));
        let person = io.state.persona(*id);
        if !w::paint_cover(ui, rect, &art::avatar(person.avatar_hash.as_deref()), CornerRadius::ZERO) {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, hex(0x2a313c));
        }
        let name = person.display_name();
        if web::spot(ui, ("friend", i), rect, &name).on_hover_text(&name).clicked() {
            io.go(View::Page("profile".into(), Some(id.to_string())));
        }
    }
}

/// The tabs at the bottom of the head. Returns the page of one that was clicked.
fn tabs(ui: &Ui, head: Rect, g: Option<&Group>, key: &str, tab: Option<GroupTab>) -> Option<View> {
    let p = ui.painter();
    p.rect_filled(head.with_min_y(head.bottom() - 5.0), CornerRadius::ZERO, hex(0x417b9c));
    let to = |tab| Some(View::Group { key: key.to_owned(), tab });
    let forum = g.map(own::forum_of).or_else(|| Some(View::Forum { app: 0, forum: format!("{}/discussions/", hub::group_path(key)?) }));
    let entries = [
        (t!("Overview|group"), tab == Some(GroupTab::Overview), to(GroupTab::Overview)),
        (t!("Announcements"), tab == Some(GroupTab::Announcements), to(GroupTab::Announcements)),
        (t!("Discussions|group"), tab.is_none(), forum),
        (t!("Events|group"), tab == Some(GroupTab::Events), to(GroupTab::Events)),
        (t!("Members"), tab == Some(GroupTab::Members), to(GroupTab::Members)),
        (t!("Comments"), tab == Some(GroupTab::Comments), to(GroupTab::Comments)),
    ];
    let (mut x, line, mut picked) = (head.left(), head.bottom() - 5.0, None);
    for (i, (label, on, view)) in entries.into_iter().enumerate() {
        let text = p.layout_no_wrap(label.to_owned(), w::font(14.0), Color32::PLACEHOLDER);
        let (pad, high) = if on { (19.0, 34.0) } else { (12.0, 29.0) };
        let rect = Rect::from_min_max(pos2(x, line - high), pos2(x + text.size().x + 2.0 * pad, line));
        let round = CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 };
        let resp = web::spot(ui, ("group-tab", i), rect, label);
        let k = web::over(ui, &resp);
        if on {
            w::gradient_rounded(p, rect, hex(0x5aa9d6), hex(0x417b9c), false, round);
        } else {
            p.rect_filled(rect, round, w::mix(Color32::from_black_alpha(128), hex(0x66c0f4).gamma_multiply(0.8), k));
        }
        let ink = if on { Color32::WHITE } else { w::mix(hex(0xdadada), Color32::WHITE, k) };
        s::galley(p, pos2(rect.left() + pad, line - if on { 17.0 } else { 15.0 }), Align::Min, text, ink);
        // In a discussion the lit tab leads back to the forum.
        if resp.clicked() && (!on || tab.is_none()) {
            picked = view;
        }
        x = rect.right() + 5.0;
    }
    picked
}

pub(super) fn show(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str, tab: GroupTab) {
    let Some(g) = ready(hv, ui, t, io, key) else { return };
    ui.add_space(10.0);
    match tab {
        GroupTab::Members => members(hv, ui, t, io, key),
        GroupTab::Events => events(hv, ui, t, io, key),
        _ => parts::columns(
            ui,
            &mut (hv, io),
            |ui, (hv, io)| {
                if tab == GroupTab::Comments {
                    part(ui, true, |ui| comments(hv, ui, t, io, g, own::COMMENTS));
                } else {
                    overview(hv, ui, t, io, g);
                }
            },
            |ui, (hv, io)| {
                if tab == GroupTab::Overview {
                    side(hv, ui, io, g);
                }
            },
        ),
    }
}

// ---------- the front ----------

/// A part of the front: a line, a light under it, `add`, and a light at its end.
fn part(ui: &mut Ui, light: bool, add: impl FnOnce(&mut Ui)) {
    let top = ui.cursor().top() + 7.0;
    if light {
        parts::part_light(ui, top);
    } else {
        ui.painter().hline(ui.max_rect().x_range(), top + 0.5, Stroke::new(1.0, hex(0x35465e)));
    }
    let under = ui.painter().add(Shape::Noop);
    ui.add_space(18.0);
    egui::Frame::NONE.inner_margin(Margin { left: 5, ..Margin::ZERO }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    let end = ui.cursor().top();
    let glow = Rect::from_min_max(pos2(ui.max_rect().left(), (end - 90.0).max(top)), pos2(ui.max_rect().right(), end));
    let far = glow.width() / 2.0;
    let mesh = s::shaded(glow, 24, 4, 0.0, |at| {
        let x = ((at.x - glow.center().x).abs() / far).min(1.0);
        hex(0x1e3244).gamma_multiply((1.0 - x.powi(6)) * (at.y - glow.top()) / glow.height())
    });
    ui.painter().set(under, mesh);
    ui.add_space(10.0);
}

/// The title of a part in small capitals, with "view all" and a number at its
/// right, 48 high. True when "view all" was clicked.
fn title(ui: &mut Ui, text: &str, all: Option<u32>) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let y = row.top() + 24.0;
    s::line(ui.painter(), pos2(row.left(), y), Align::Min, &text.to_uppercase(), w::font(11.0), FAINT);
    let Some(count) = all else { return false };
    let mut right = row.right();
    if count > 0 {
        right = s::line(ui.painter(), pos2(right, y), Align::Max, &format!("({})", parts::count(count.into())), w::font(11.0), FAINT).left() - 3.0;
    }
    let label = t!("View all|group").to_uppercase();
    let wide = ui.painter().layout_no_wrap(label.clone(), w::font(11.0), FAINT).size().x;
    web::link_at(ui, ("all", text), pos2(right - wide, y), &label, w::font(11.0), parts::HEAD).clicked()
}

fn overview(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group) {
    let key = own::key_of(g);
    let tab = |tab| View::Group { key: key.clone(), tab };
    part(ui, false, |ui| {
        title(ui, &t!("About {name}|group", name = g.name), None);
        web::paragraph(ui, &g.headline, w::font(24.0), 35.0, Color32::WHITE, 0);
        ui.add_space(14.0);
        let rest = Theme { text: WORDS, accent: hex(0xb0becb), ..t.clone() };
        if let Some(click) = rich::show_as(ui, &rest, &rich::parse(&g.summary), (14.0, 20.0, 10.0)) {
            hv.follow(io, click);
        }
        ui.add_space(14.0);
    });
    if !g.topics.is_empty() {
        part(ui, true, |ui| {
            if title(ui, t!("Popular discussions"), Some(0)) {
                io.go(own::forum_of(g));
            }
            for topic in &g.topics {
                if forum::quiet_row(ui, topic).clicked() {
                    io.go(View::Thread(topic.url.clone()));
                }
                ui.add_space(2.0);
            }
            ui.add_space(8.0);
        });
    }
    if !g.news.is_empty() {
        part(ui, true, |ui| {
            if title(ui, t!("Recent announcements"), Some(g.news_total)) {
                io.go(tab(GroupTab::Announcements));
            }
            for (i, news) in g.news.iter().enumerate() {
                ui.add_space(if i > 0 { 40.0 } else { 0.0 });
                if announced(ui, t, i, news) {
                    io.go(tab(GroupTab::Announcements));
                }
            }
            ui.add_space(4.0);
        });
    }
    part(ui, true, |ui| comments(hv, ui, t, io, g, model::COMMENTS_PER_PAGE));
    if !g.people.is_empty() {
        part(ui, true, |ui| {
            if title(ui, t!("Group members|group"), Some(g.members)) {
                io.go(tab(GroupTab::Members));
            }
            for (title, people) in &g.people {
                some_members(ui, io, title, people);
            }
        });
    }
}

/// An announcement cut at 156 points, with "Read more" under a line.
fn announced(ui: &mut Ui, t: &Theme, i: usize, news: &Announced) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 185.0), Sense::hover());
    let shown = rect.with_max_y(rect.top() + 156.0);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(shown.with_max_y(rect.top() + 2000.0)));
    inner.set_clip_rect(shown.intersect(ui.clip_rect()));
    inner.spacing_mut().item_spacing = egui::Vec2::ZERO;
    let title = web::cut(inner.painter(), &news.title, w::font(24.0), Color32::PLACEHOLDER, rect.width()).text().to_owned();
    let mut open = web::link(&mut inner, &title, w::font(24.0), parts::HEAD).clicked();
    let from = pos2(rect.left(), rect.top() + 48.0);
    s::galley(inner.painter(), from, Align::Min, web::cut(inner.painter(), &news.about, w::font(12.0), FAINT, rect.width()), FAINT);
    let mut text = inner.new_child(egui::UiBuilder::new().max_rect(shown.with_min_y(rect.top() + 70.0).with_max_y(rect.top() + 2000.0)));
    text.set_clip_rect(shown.intersect(ui.clip_rect()));
    // Empty paragraphs take no room on this page.
    let doc = rich::parse(&news.html.replace("<p class=\"bb_paragraph\"></p>", ""));
    // A click anywhere in it opens the announcement, where its links work.
    let quiet = rich::Doc { links: vec![String::new(); doc.links.len()], ..doc };
    let rest = Theme { text: hex(0x969696), accent: web::TEXT, ..t.clone() };
    rich::show_as(&mut text, &rest, &quiet, (14.0, 20.0, 14.0));
    open |= web::spot(ui, ("announced", i), shown.with_min_y(rect.top() + 40.0), &news.title).clicked();
    ui.painter().hline(shown.x_range(), shown.bottom() + 8.5, Stroke::new(1.0, hex(0x20364a)));
    let more = t!("Read more|group").to_uppercase();
    open | web::link_at(ui, ("more", i), pos2(rect.left(), rect.top() + 175.0), &more, w::font(11.0), parts::HEAD).clicked()
}

fn frame_of(presence: Presence) -> (bool, bool) {
    (presence != Presence::Offline, presence == Presence::InGame)
}

/// Pictures of members under the title of their part, 48 apart.
fn some_members(ui: &mut Ui, io: &mut Io, title: &str, people: &[Member]) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    s::line(ui.painter(), row.min + vec2(0.0, 7.5), Align::Min, title, w::font(11.0), hex(0x969696));
    let across = ((ui.available_width() + 12.0) / 48.0).floor().max(1.0) as usize;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0 * people.len().div_ceil(across) as f32), Sense::hover());
    for (i, m) in people.iter().enumerate() {
        let rect = Rect::from_min_size(area.min + 48.0 * vec2((i % across) as f32, (i / across) as f32), egui::Vec2::splat(36.0));
        let (online, in_game) = frame_of(m.presence);
        parts::portrait(ui, rect.min, &m.avatar, online, in_game);
        let name = io.state.persona(m.id).display_name();
        if web::spot(ui, ("member", title, i), rect, &name).on_hover_text(&name).clicked() {
            io.go(View::Page("profile".into(), Some(m.id.to_string())));
        }
    }
}

// ---------- comments ----------

/// The number of comments with the pages, the field, and `count` of them.
fn comments(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, g: &Group, count: u32) {
    let to = hub::comments_key(g.id);
    let (start, data) = hv.group_comments(ui.ctx(), io, g.id, count);
    let total = data.and_then(|d| d.as_ref().ok()).map_or(0, |d| d.total);
    let pages = total.div_ceil(count).max(1);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
    let y = head.top() + 22.0;
    glyphs::paint(ui, Rect::from_center_size(pos2(head.left() + 8.0, y), egui::Vec2::splat(16.0)), glyphs::BUBBLES, hex(0xb8c4d0));
    let words = t!("{n} comments", n = parts::count(total.into()));
    let mut go = parts::pages_at(ui, "group-comments", head.left() + 24.0..=head.right(), y, (MEMBERS, FAINT), &words, start / count + 1, pages);
    if count < own::COMMENTS && pages > 1 {
        let all = t!("View all").to_lowercase();
        let wide = ui.painter().layout_no_wrap(all.clone(), w::font(14.0), MEMBERS).size().x;
        let at = pos2(parts::pages_left(ui, head.right(), start / count + 1, pages) - 12.0 - wide, y);
        if web::link_at(ui, "all-comments", at, &all, w::font(14.0), Color32::WHITE).clicked() {
            io.go(View::Group { key: own::key_of(g), tab: GroupTab::Comments });
        }
    }
    if g.may_comment && io.state.steam_id != 0 && write::answer(hv, ui, io, &to, t!("Add a comment|steam"), t!("Post Comment|steam")) {
        let text = hv.drafts.get(&to).map(|d| d.text.trim().to_owned()).unwrap_or_default();
        hv.send_draft(io, &to, Request::GroupComment { group: g.id, text });
    }
    ui.add_space(29.0);
    match data {
        None => w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::GroupComments { group: g.id, start, count });
            }
        }
        Some(Ok(d)) if d.items.is_empty() => web::paragraph(ui, t!("No comments yet."), w::font(13.0), 19.0, web::GREY, 0),
        Some(Ok(d)) => {
            for (i, c) in d.items.iter().enumerate() {
                item::said(hv, ui, t, io, i, c, hex(0x56707f), 32.0);
            }
        }
    }
    let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), if pages > 1 { 49.0 } else { 10.0 }), Sense::hover());
    if pages > 1 {
        go = go.or(parts::pages_at(ui, "group-comments-end", foot.left()..=foot.right(), foot.top() + 22.0, (MEMBERS, FAINT), "", start / count + 1, pages));
    }
    if let Some(page) = go {
        hv.pages.insert(to, (page - 1) * count);
    }
}

// ---------- the right column ----------

fn side(hv: &mut HubView, ui: &mut Ui, io: &mut Io, g: &Group) {
    // Two panels without room between them.
    parts::panel(ui, Margin { left: 14, right: 14, top: 16, bottom: 18 }, |ui| {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 65.0), Sense::hover());
        let mut x = row.left();
        for (i, (wide, n, label, color)) in [(107.0, g.members, t!("Members"), MEMBERS), (80.0, g.in_game, t!("In-Game|group"), IN_GAME), (80.0, g.online, t!("Online|group"), ONLINE)].into_iter().enumerate() {
            let middle = x + wide / 2.0;
            s::line(ui.painter(), pos2(middle, row.top() + 15.0), Align::Center, &parts::count(n.into()), w::font(22.0), color);
            s::line(ui.painter(), pos2(middle, row.top() + 38.5), Align::Center, &label.to_uppercase(), w::font(12.0), color);
            if i == 0 && web::spot(ui, "members", Rect::from_min_size(pos2(x, row.top()), vec2(wide, 47.0)), label).clicked() {
                io.go(View::Group { key: own::key_of(g), tab: GroupTab::Members });
            }
            x += wide;
        }
        if chat(ui, g).clicked() {
            own::enter_chat(io, g);
        }
        ui.add_space(16.0);
        parts::panel_line(ui, 14.0);
        ui.add_space(16.0);
        for (label, value) in &g.facts {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
            let end = s::line(ui.painter(), row.min + vec2(0.0, 16.5), Align::Min, label, w::font(12.0), FAINT).right();
            let from = (end + 8.0).max(row.left() + 70.0);
            s::galley(ui.painter(), pos2(from, row.top() + 16.5), Align::Min, web::cut(ui.painter(), value, w::font(12.0), FAINT, row.right() - from), FAINT);
        }
        let member = own::place(io.state, g.id) == client::community_actions::ClanRelationship::Member;
        if member {
            ui.add_space(12.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            if web::link_at(ui, "leave", row.left_center(), t!("Leave Group|steam"), w::font(14.0), hex(0xe1e1e1)).clicked() {
                hv.groups.leave = Some(g.id);
            }
        }
        if !g.games.is_empty() {
            ui.add_space(if member { 24.0 } else { 37.0 });
            s::line(ui.painter(), ui.cursor().min + vec2(0.0, 7.0), Align::Min, &t!("Associated games").to_uppercase(), w::font(12.0), FAINT);
            ui.add_space(27.0);
            parts::panel_line(ui, 14.0);
            ui.add_space(16.0);
            for (app, name, icon) in &g.games {
                if game(ui, *app, name, icon) {
                    io.go(View::Hub { app: *app, tab: HubTab::All });
                }
                ui.add_space(4.0);
            }
        }
    });
}

/// How many are in the chat, and the way into it.
fn chat(ui: &mut Ui, g: &Group) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(265.0, 50.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), hex(0x1c1f25));
    let count = Rect::from_min_size(rect.min + vec2(8.0, 9.0), vec2(115.0, 32.0));
    w::gradient_rounded(p, count, hex(0xa2a2a2), hex(0xc7c7c7), false, CornerRadius::same(3));
    let mut job = egui::text::LayoutJob::default();
    let ink = hex(0x595959);
    let format = |size: f32| egui::TextFormat { valign: Align::Center, ..egui::TextFormat::simple(w::font(size), ink) };
    job.append(&parts::count(g.in_chat.into()), 0.0, format(24.0));
    job.append(&t!("In Chat|group").to_uppercase(), 5.0, format(11.0));
    // The words go first when there is no room for both.
    let text = p.layout_job(job);
    let text = if text.size().x > 111.0 { web::cut(p, &parts::count(g.in_chat.into()), w::font(24.0), ink, 111.0) } else { text };
    s::galley(p, count.center(), Align::Center, text, ink);
    let button = Rect::from_min_size(rect.min + vec2(128.0, 9.0), vec2(127.0, 32.0));
    let label = t!("Enter chat room");
    let resp = web::spot(ui, "chat", rect, label);
    let k = web::over(ui, &resp);
    // The tip of the button points at the number.
    ui.painter().add(Shape::convex_polygon(vec![button.left_center() - vec2(5.0, 0.0), button.left_center() + vec2(1.0, -6.0), button.left_center() + vec2(1.0, 6.0)], hex(0x5b80b4), Stroke::NONE));
    w::gradient_rounded(ui.painter(), button, w::mix(hex(0x7a9ecf), hex(0x94b6e4), k), w::mix(hex(0x3c6091), hex(0x5078ae), k), false, CornerRadius::same(3));
    s::galley(ui.painter(), button.center(), Align::Center, web::cut(ui.painter(), label, w::font(14.0), Color32::WHITE, button.width() - 4.0), Color32::WHITE);
    resp
}

/// A game that the group is about, 36 high.
fn game(ui: &mut Ui, app: AppId, name: &str, icon: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let resp = web::spot(ui, ("game", app), rect, name);
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, hex(0x5485b7).gamma_multiply(0.2 + 0.1 * k));
    let picture = Rect::from_min_size(rect.min + vec2(1.0, 1.0), egui::Vec2::splat(34.0));
    ui.painter().rect_filled(picture, CornerRadius::ZERO, hex(0x6f7072));
    w::paint_cover(ui, picture.shrink(1.0), icon, CornerRadius::ZERO);
    let ink = w::mix(hex(0xebebeb), web::LINK, k);
    s::galley(ui.painter(), rect.left_center() + vec2(43.0, -0.5), Align::Min, web::cut(ui.painter(), name, w::font(14.0), ink, rect.width() - 50.0), ink);
    resp.clicked()
}

// ---------- members ----------

fn members(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str) {
    let search = hv.groups.members.entry(key.to_owned()).or_default();
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0), Sense::hover());
    let field = Rect::from_min_size(row.min, vec2(594.0, 32.0));
    ui.painter().rect_filled(field, CornerRadius::same(3), Color32::BLACK);
    ui.painter().rect_filled(field.shrink(1.0), CornerRadius::same(2), hex(0x15202c));
    let edit = web::entry(ui, egui::Id::unique(("group-members", key)), field.shrink2(vec2(8.0, 2.0)), &mut search.typed, (t!("Enter a name or friend code to search..."), hex(0x7c7c7c)));
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let label = t!("Search");
    let button = Rect::from_min_size(row.min + vec2(4.0, 38.0), vec2(write::green_width(ui, label), 32.0));
    if write::green(ui, "find-members", button, label).clicked() || enter {
        (search.sent, search.page) = (search.typed.trim().to_owned(), 1);
    }
    if !search.sent.is_empty() {
        let words = t!("Results for \"{words}\"", words = search.sent);
        let resp = web::link_at(ui, "all-members", pos2(button.right() + 14.0, button.center().y), &words, w::font(13.0), web::TEXT);
        glyphs::paint(ui, Rect::from_center_size(pos2(resp.rect.right() + 12.0, button.center().y), egui::Vec2::splat(9.0)), glyphs::CLOSE, web::GREY);
        if resp.clicked() {
            *search = Default::default();
        }
    }
    let (page, words) = (search.page.max(1), search.sent.clone());
    let data = match hv.group_members(io, key) {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, Request::GroupMembers { key: key.to_owned(), page, search: words, language: io.lang() });
            }
            return;
        }
        Some(Ok(data)) => data,
    };
    let mut go = paging(ui, "members-top", &data.shown, page, data.pages);
    ui.add_space(9.0);
    let rows = data.list.len().div_ceil(3);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0 * rows as f32 + 5.0), Sense::hover());
    for (i, m) in data.list.iter().enumerate() {
        let rect = Rect::from_min_size(area.min + vec2(313.0 * (i % 3) as f32, 52.0 * (i / 3) as f32), vec2(309.0, 48.0));
        if member(ui, i, rect, m).clicked() {
            io.go(View::Page("profile".into(), Some(m.id.to_string())));
        }
    }
    go = go.or(paging(ui, "members-end", &data.shown, page, data.pages));
    if let Some(page) = go {
        hv.groups.members.entry(key.to_owned()).or_default().page = page;
        ui.scroll_to_rect(Rect::from_min_size(row.min - vec2(0.0, HEAD_HIGH), vec2(1.0, 1.0)), Some(Align::TOP));
    }
}

/// The band with the pages of the members, 35 high.
fn paging(ui: &mut Ui, id: &str, shown: &str, page: u32, pages: u32) -> Option<u32> {
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), 35.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(band, CornerRadius::same(3), Color32::from_black_alpha(51));
    let (grey, y, mut right, mut to) = (hex(0x747474), band.center().y, band.right() - 12.0, None);
    if pages > 1 {
        // From the right: the label, where it leads, its height and the room at its left.
        let mut entries = vec![(">".to_owned(), (page < pages).then_some(page + 1), 15.0, 11.0)];
        for n in numbers(page, pages).into_iter().rev() {
            entries.push((n.map_or("...".into(), |n| parts::count(n.into())), n.filter(|n| *n != page), 25.0, 4.0));
        }
        entries.last_mut().expect("the first page").3 = 11.0;
        entries.push(("<".into(), page.checked_sub(1).filter(|n| *n > 0), 15.0, 0.0));
        for (i, (label, page, high, room)) in entries.into_iter().enumerate() {
            let text = p.layout_no_wrap(label.clone(), w::font(12.0), Color32::PLACEHOLDER);
            let pad = if label == "..." { 4.0 } else { 16.0 };
            let rect = Rect::from_min_max(pos2(right - text.size().x - 2.0 * pad, y - high / 2.0), pos2(right, y + high / 2.0));
            let mut ink = if high < 20.0 { grey.gamma_multiply(0.5) } else { grey };
            if let Some(page) = page {
                let name = match label.as_str() {
                    ">" => t!("Next"),
                    "<" => t!("Previous"),
                    n => n,
                };
                let resp = web::spot(ui, (id, "page", i), rect, name);
                p.rect_filled(rect, CornerRadius::same(2), w::mix(hex(0x323c46), hex(0x596779), web::over(ui, &resp)));
                ink = Color32::WHITE;
                if resp.clicked() {
                    to = Some(page);
                }
            }
            s::galley(&p, rect.center(), Align::Center, text, ink);
            right = rect.left() - room;
        }
    }
    s::galley(&p, pos2(band.left() + 5.0, y), Align::Min, web::cut(&p, shown, w::font(12.0), grey, right - band.left() - 15.0), grey);
    to
}

/// The pages that can be picked: the first, two on both sides of this one, and
/// the last. `None` stands for what is left out.
fn numbers(page: u32, pages: u32) -> Vec<Option<u32>> {
    let (from, end) = (page.saturating_sub(2).max(1), (page + 2).min(pages));
    let mut out = Vec::new();
    if from > 1 {
        out.push(Some(1));
        out.extend((from > 2).then_some(None));
    }
    out.extend((from..=end).map(Some));
    if end < pages {
        out.extend((end + 1 < pages).then_some(None));
        out.push(Some(pages));
    }
    out
}

fn member(ui: &Ui, i: usize, rect: Rect, m: &Member) -> Response {
    let resp = web::spot(ui, ("member-row", i), rect, &m.name);
    let k = web::over(ui, &resp);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::ZERO, hex(0x5485b7).gamma_multiply(0.2 + 0.1 * k));
    let (online, in_game) = frame_of(m.presence);
    parts::portrait(ui, rect.min + vec2(6.0, 6.0), &m.avatar, online, in_game);
    let ink = match m.presence {
        Presence::InGame => hex(0x90ba3c),
        Presence::Online => hex(0x66c0f4),
        Presence::Offline => hex(0x898989),
    };
    let room = if m.rank.is_some() { 226.0 } else { 250.0 };
    s::galley(p, rect.min + vec2(52.0, 12.0), Align::Min, web::cut(p, &m.name, w::font_bold(11.0), ink, room), ink);
    for (n, line) in m.lines.iter().take(2).enumerate() {
        s::galley(p, rect.min + vec2(52.0, 24.0 + 12.0 * n as f32), Align::Min, web::cut(p, line, w::font(11.0), ink, room), ink);
    }
    let Some((rank, word)) = &m.rank else { return resp };
    let side = rect.with_min_x(rect.right() - 31.0);
    p.rect_filled(side, CornerRadius::ZERO, hex(0x75ccff).gamma_multiply(0.3));
    p.circle_filled(side.center() + vec2(0.0, 1.0), 10.5, Color32::from_black_alpha(102));
    let star = if *rank == Rank::Officer { hex(0xffcc00) } else { hex(0xb8bcbf) };
    glyphs::paint(ui, Rect::from_center_size(side.center() + vec2(0.0, 0.5), egui::Vec2::splat(15.0)), glyphs::STAR, star);
    resp.on_hover_text(word)
}

// ---------- events ----------

const GREY: Color32 = hex(0x959595);

fn events(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str) {
    let (at, data) = hv.group_events(io, key);
    let found = data.and_then(|d| d.as_ref().ok());
    parts::columns(
        ui,
        &mut (hv, io),
        |ui, (hv, io)| {
            let data = match data {
                None => return w::loading(ui, t, t!("Loading…")),
                Some(Err(e)) => {
                    if error(ui, t, e) {
                        hv.retry(io, Request::GroupEvents { key: key.to_owned(), year: at.0, month: at.1, language: io.lang() });
                    }
                    return;
                }
                Some(Ok(data)) => data,
            };
            ui.add_space(21.0);
            let wanted = |e: &&EventLine| at.2.is_none_or(|day| own::day_in(e, (at.0, at.1)) == Some(day));
            for (words, list) in [(format!("{} {}", data.month, at.0), &data.coming), (t!("Past events in {month}", month = data.month), &data.past)] {
                let list: Vec<&EventLine> = list.iter().filter(wanted).collect();
                if list.is_empty() {
                    continue;
                }
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                s::line(ui.painter(), row.min + vec2(10.0, 10.0), Align::Min, &words, w::font_bold(15.0), hex(0x969696));
                list.into_iter().for_each(|e| event(ui, e, (at.0, at.1)));
            }
            if data.coming.iter().chain(&data.past).filter(wanted).count() == 0 {
                web::paragraph(ui, t!("No events in this month"), w::font(14.0), 20.0, web::GREY, 0);
            }
        },
        |ui, (hv, _)| {
            if let Some(to) = calendar(ui, at, found) {
                hv.groups.month.insert(key.to_owned(), to);
            }
        },
    );
}

/// An event, 60 high: day and time, a leaf of a calendar, its title and the
/// number of comments. It leads to Steam's page of it. One that is in another
/// month on the clock of this computer has the month too.
fn event(ui: &mut Ui, e: &EventLine, month: (i64, u32)) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
    let time = local_time(e.time);
    let day = own::day_in(e, month).map_or_else(|| crate::builtin::downloads::far_day(time), |day| format!("{} {day}", crate::steam::chat::weekday(time as i64)));
    let mut letters = day.chars();
    let day: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
    s::line(ui.painter(), row.min + vec2(158.0, 14.5), Align::Min, &day, w::font_bold(15.0), hex(0x878787));
    s::line(ui.painter(), row.min + vec2(158.0, 33.5), Align::Min, &crate::steam::clock(time), w::font(11.0), hex(0x878787));
    let leaf = Rect::from_min_size(row.min + vec2(280.0, 7.0), egui::Vec2::splat(32.0));
    let area = Rect::from_min_max(leaf.min, pos2(row.right(), row.top() + 40.0));
    let resp = web::spot(ui, ("event", e.id), area, &e.title);
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(leaf, CornerRadius::ZERO, hex(0x353b47));
    glyphs::paint(ui, leaf.shrink(5.0), glyphs::CALENDAR, hex(0xbacae4));
    let x = leaf.right() + 14.0;
    for (y, words, font) in [(14.0, &e.title, w::font_bold(14.0)), (30.0, &e.about, w::font(14.0))] {
        let ink = w::mix(hex(0xebebeb), web::LINK, k);
        s::galley(ui.painter(), pos2(x, row.top() + y), Align::Min, web::cut(ui.painter(), words, font, ink, row.right() - x), ink);
    }
    if resp.on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http(&e.url);
    }
}

/// The days of a month in weeks from Sunday on, 212 x 208. A day with an event
/// has a frame and shows its events alone. Returns the month and day to look at.
fn calendar(ui: &mut Ui, (year, month, day): (i64, u32, Option<u32>), events: Option<&hub::Events>) -> Option<(i64, u32, Option<u32>)> {
    let (area, _) = ui.allocate_exact_size(vec2(212.0, 208.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(area, CornerRadius::ZERO, hex(0x313131));
    p.rect_stroke(area, CornerRadius::ZERO, Stroke::new(1.0, hex(0x777777)), egui::StrokeKind::Inside);
    let title = events.map_or_else(|| year.to_string(), |e| format!("{} {year}", e.month));
    s::line(&p, pos2(area.left() + 87.0, area.top() + 18.0), Align::Center, &title, w::font(18.0), hex(0x868686));
    let mut to = None;
    for (later, x) in [(false, 172.0), (true, 193.0)] {
        let at = Rect::from_center_size(area.min + vec2(x, 17.5), egui::Vec2::splat(17.0));
        let resp = web::spot(ui, ("month", later), at, if later { t!("Next") } else { t!("Previous") });
        p.circle_filled(at.center(), 8.5, hex(0x545454));
        let side = if later { 1.0 } else { -1.0 };
        let tip = |x: f32, y: f32| at.center() + vec2(side * x, y);
        p.add(Shape::convex_polygon(vec![tip(4.5, 0.0), tip(-3.0, -4.5), tip(-3.0, 4.5)], w::mix(hex(0x8cc8fb), Color32::WHITE, web::over(ui, &resp)), Stroke::NONE));
        if resp.clicked() {
            let (year, month) = own::month_beside((year, month), later);
            to = Some((year, month, None));
        }
    }
    let column = |i: usize| area.left() + 20.0 + 28.0 * i as f32;
    for (i, name) in t!("S M T W T F S|calendar").split_whitespace().enumerate() {
        s::line(&p, pos2(column(i), area.top() + 45.0), Align::Center, name, w::font(12.0), GREY);
        p.hline(column(i) - 10.0..=column(i) + 10.0, area.top() + 58.5, Stroke::new(1.0, hex(0x626262)));
    }
    let first = hub::day_number(year, month, 1);
    let (next_year, next_month) = own::month_beside((year, month), true);
    let days = hub::day_number(next_year, next_month, 1) - first;
    // 4 January 1970 was a Sunday.
    let start = first - (first - 3).rem_euclid(7);
    let (this_year, this_month, this_day) = own::today();
    let now = hub::day_number(this_year, this_month, this_day);
    let has = |list: &[EventLine], day: u32| list.iter().any(|e| own::day_in(e, (year, month)) == Some(day));
    for i in 0..42 {
        let number = start + i;
        if i >= 35 && number >= first + days {
            break;
        }
        let at = Rect::from_center_size(pos2(column(i as usize % 7), area.top() + 75.0 + 24.0 * (i / 7) as f32), egui::Vec2::splat(20.0));
        let of_month = number - first + 1;
        let inside = (1..=days).contains(&of_month);
        let shown = ui::calendar_date((number * 86_400).max(0) as u64).2;
        let (coming, past) = if inside { events.map_or((false, false), |e| (has(&e.coming, shown), has(&e.past, shown))) } else { (false, false) };
        let chosen = inside && day == Some(shown);
        let (fill, edge, ink) = match () {
            _ if chosen => (Some(hex(0xd05f29)), None, Color32::WHITE),
            _ if number == now => (Some(hex(0x6f9fc8)), None, hex(0x1f1f1f)),
            _ if !inside => (None, None, hex(0x535353)),
            _ => (None, if coming { Some(hex(0x6f9fc8)) } else { past.then_some(hex(0x707070)) }, if number < now { GREY } else { hex(0xd0d0d0) }),
        };
        if let Some(fill) = fill {
            p.rect_filled(at, CornerRadius::ZERO, fill);
        }
        if let Some(edge) = edge {
            p.rect_stroke(at, CornerRadius::ZERO, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        }
        s::line(&p, at.center(), Align::Center, &shown.to_string(), w::font(12.0), ink);
        if (coming || past) && web::spot(ui, ("day", shown), at, &shown.to_string()).clicked() {
            to = Some((year, month, (!chosen).then_some(shown)));
        }
    }
    to
}

// ---------- announcements ----------

const DARK: Color32 = hex(0x24282e);

fn kind_name(kind: EventKind) -> &'static str {
    match kind {
        EventKind::SmallUpdate => t!("Small Update / Patch Notes"),
        EventKind::Update => t!("Regular Update"),
        EventKind::MajorUpdate => t!("Major Update|steam"),
        EventKind::News => t!("News|steam"),
        EventKind::InGameEvent => t!("In-Game Event"),
        EventKind::Other => t!("Other Event"),
    }
}

/// The announcements of a group, on the dark page that Steam has for them.
pub(super) fn announcements(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, key: &str) {
    ui.painter().rect_filled(ui.clip_rect(), CornerRadius::ZERO, DARK);
    let Some(g) = ready(hv, ui, t, io, key) else { return };
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), 86.0), Sense::hover());
    ui.painter().add(s::shaded(band, 8, 3, 0.0, |at| {
        let x = (at.x - band.left()) / band.width();
        w::mix(w::mix(hex(0x33383f), hex(0x3f4349), (1.0 - ((x - 0.68) / 0.5).abs()).max(0.0)), hex(0x464a50), 0.4 * (at.y - band.top()) / band.height())
    }));
    w::gradient(ui.painter(), Rect::from_min_size(band.left_bottom(), vec2(band.width(), 14.0)), Color32::from_black_alpha(120), Color32::TRANSPARENT, false);
    let left = (band.center().x - 424.0).max(band.left() + 12.0);
    let picture = Rect::from_min_size(pos2(left, band.top() + 11.0), egui::Vec2::splat(65.0));
    w::paint_cover(ui, picture, &g.avatar, CornerRadius::ZERO);
    let name = web::cut(ui.painter(), &g.name, s::font_light(26.0), Color32::PLACEHOLDER, 600.0).text().to_owned();
    if web::link_at(ui, "to-group", pos2(left + 80.0, band.top() + 28.0), &name, s::font_light(26.0), hex(0xdcdedf)).clicked() || web::spot(ui, "to-group-picture", picture, &g.name).clicked() {
        io.go(View::Group { key: key.to_owned(), tab: GroupTab::Overview });
    }
    let mut x = left + 80.0;
    for (label, view) in [(t!("Discussions|group"), own::forum_of(g)), (t!("Members"), View::Group { key: key.to_owned(), tab: GroupTab::Members })] {
        let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(12.0), Color32::PLACEHOLDER);
        let rect = Rect::from_min_size(pos2(x, band.top() + 46.0), vec2(text.size().x + 50.0, 30.0));
        let resp = web::spot(ui, ("group-link", label), rect, label);
        let k = web::over(ui, &resp);
        ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(hex(0x32353b), hex(0x464d58), k));
        s::galley(ui.painter(), rect.center(), Align::Center, text, w::mix(hex(0xb8bcbf), Color32::WHITE, k));
        if resp.clicked() {
            io.go(view);
        }
        x = rect.right() + 14.0;
    }
    ui.add_space(57.0);
    w::centered(ui, 848.0, 20.0, |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let (list, next) = hv.group_posts(io, g);
        for (i, post) in list.iter().enumerate() {
            own::in_view(ui, &post.url, |ui| card(hv, ui, t, io, i, post));
            ui.add_space(58.0);
        }
        match next {
            // The next ones are asked for when their place comes into view.
            Next::More => {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                if ui.is_rect_visible(rect) {
                    *hv.groups.posts.entry(g.id).or_default() += 1;
                }
            }
            Next::Loading => w::loading(ui, t, t!("Loading…")),
            Next::End if list.is_empty() => web::paragraph(ui, t!("No announcements yet"), w::font(16.0), 24.0, web::GREY, 0),
            Next::End => {}
            Next::Failed(e, offset) => {
                if error(ui, t, &e) {
                    hv.retry(io, Request::GroupPosts { group: g.id, url: g.url.clone(), offset, language: io.lang() });
                }
            }
        }
    });
}

/// One announcement: its kind and day over the title, the text, and under it
/// how many liked it and wrote about it.
fn card(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, i: usize, post: &GroupPost) {
    let under = ui.painter().add(Shape::Noop);
    let from = ui.cursor().min;
    let title = {
        let mut job = egui::text::LayoutJob::single_section(post.title.clone(), egui::TextFormat { line_height: Some(30.0), ..egui::TextFormat::simple(s::font_light(24.0), hex(0xe4e4e5)) });
        job.wrap.max_width = ui.available_width() - 48.0;
        ui.painter().layout_job(job)
    };
    let head_high = 51.0 + title.size().y;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), head_high), Sense::hover());
    let y = head.top() + 24.5;
    let end = s::line(ui.painter(), pos2(head.left() + 24.0, y), Align::Min, &kind_name(post.kind).to_uppercase(), w::font_bold(12.0), s::BLUE).right();
    // The year stands there only when it is another one.
    let time = local_time(post.time);
    let day = if ui::calendar_date(time).0 == own::today().0 { crate::builtin::downloads::far_day(time) } else { ui::date(time) };
    let end = s::line(ui.painter(), pos2(end + 6.0, y), Align::Min, &t!("Posted|event").to_uppercase(), w::font(12.0), web::GREY).right();
    s::line(ui.painter(), pos2(end + 5.0, y), Align::Min, &day, w::font(12.0), web::GREY);
    ui.painter().galley(head.min + vec2(24.0, 37.0), title, Color32::WHITE);
    ui.add_space(32.0);
    egui::Frame::NONE.inner_margin(Margin::symmetric(24, 0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let rest = Theme { text: hex(0xb8bcbf), accent: Color32::WHITE, ..t.clone() };
        if let Some(click) = rich::show_as(ui, &rest, &rich::parse(&post.body), (14.0, 21.0, 14.0)) {
            hv.follow(io, click);
        }
    });
    ui.add_space(40.0);
    let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 112.0), Sense::hover());
    let boxed = |x: f32, wide: f32| Rect::from_min_size(pos2(x, foot.top() + 24.0), vec2(wide, 64.0));
    let number = |n: u32| ui.painter().layout_no_wrap(parts::count(n.into()), w::font_bold(18.0), s::BLUE);
    let (likes, talk) = (number(post.likes), number(post.comments));
    let label = t!("Read the comments|group");
    let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), s::BLUE).size().x + 50.0;
    let left = boxed(foot.left() + 24.0, likes.size().x + 66.0);
    let right = boxed(left.right() + 10.0, talk.size().x + 81.0 + wide);
    for (area, glyph, text) in [(left, glyphs::THUMB, likes), (right, glyphs::MESSAGE, talk)] {
        ui.painter().rect_filled(area, CornerRadius::same(3), Color32::from_black_alpha(80));
        glyphs::paint(ui, Rect::from_center_size(area.left_center() + vec2(28.0, 0.0), egui::Vec2::splat(20.0)), glyph, s::BLUE);
        s::galley(ui.painter(), area.left_center() + vec2(48.0, 0.0), Align::Min, text, s::BLUE);
    }
    let button = Rect::from_min_size(pos2(right.right() - 15.0 - wide, right.top() + 15.0), vec2(wide, 34.0));
    let resp = web::spot(ui, ("talk", i), button, label);
    ui.painter().rect_filled(button, CornerRadius::same(2), w::mix(hex(0x3d4450), hex(0x596779), web::over(ui, &resp)));
    s::line(ui.painter(), button.center(), Align::Center, label, w::font(14.0), hex(0xdfe3e6));
    let resp = if post.talk.is_none() { resp.on_hover_text(crate::links::where_it_opens()) } else { resp };
    if resp.clicked() {
        own::talk_about(io, post);
    }
    let rect = Rect::from_min_max(from, foot.right_bottom());
    ui.painter().set(under, Shape::Vec(ground(rect, head_high)));
}

/// The grey of a card, light at the top left, with a lighter band for its title
/// and for its foot, and a shadow around it.
fn ground(rect: Rect, head: f32) -> Vec<Shape> {
    let at = |p: Pos2| ((p.x - rect.left()) / rect.width(), ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0));
    let body = |p: Pos2| {
        let (x, y) = at(p);
        w::mix(w::mix(hex(0x3c3f46), hex(0x2d3036), x), w::mix(hex(0x2e3137), hex(0x25282e), x), y)
    };
    let shadow = egui::Shadow { offset: [0, 0], blur: 40, spread: 2, color: Color32::from_black_alpha(120) };
    let mut shapes = vec![shadow.as_shape(rect, CornerRadius::ZERO).into(), s::shaded(rect, 8, 8, 0.0, body).into()];
    for band in [rect.with_max_y(rect.top() + head), rect.with_min_y(rect.bottom() - 112.0)] {
        let light = |p: Pos2| {
            let x = (p.x - rect.left()) / rect.width();
            Color32::from_white_alpha((26.0 * (1.0 - ((x - 0.5) / 0.5).powi(2)) * (1.0 - 0.5 * (p.y - band.top()) / band.height())) as u8)
        };
        shapes.push(s::shaded(band, 12, 2, 0.0, light).into());
    }
    shapes.push(Shape::rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, Color32::from_white_alpha(20)), egui::StrokeKind::Inside));
    shapes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_smaller() {
        // Read off "Steam Universe", "Steam Client Beta" and "Steam Trading Cards Group" with their short names.
        assert_eq!([13, 21, 26, 32, 90].map(name_size), [34.0, 32.0, 30.0, 28.0, 18.0]);
    }

    #[test]
    fn the_lit_tab_is_higher_and_ends_at_the_line() {
        let head = Rect::from_min_size(Pos2::ZERO, vec2(948.0, HEAD_HIGH));
        let found = web::painted(|ui| {
            tabs(ui, head, None, "nightowls", Some(GroupTab::Members));
        });
        let line = found.iter().find(|f| f.1 == hex(0x417b9c)).expect("the line").0;
        assert_eq!((line.top(), line.height(), line.width()), (237.0, 5.0, 948.0));
        let dark: Vec<Rect> = found.iter().filter(|f| f.1 == Color32::from_black_alpha(128)).map(|f| f.0).collect();
        assert_eq!(dark.len(), 5, "the lit one has a gradient");
        assert!(dark.iter().all(|r| (r.height(), r.bottom()) == (29.0, 237.0)));
    }

    #[test]
    fn a_month_begins_under_its_weekday_and_a_day_with_an_event_has_a_frame() {
        let noon = |day: u32| (hub::day_number(2026, 11, day) * 86_400 + 43_200) as u64;
        let line = |day: u32| EventLine { id: day.into(), time: noon(day), ..Default::default() };
        let events = hub::Events { month: "November".into(), coming: vec![line(20)], past: vec![line(3)] };
        // The chosen day, a Friday in the third week, is filled. The first of November was a Sunday.
        let painted = web::painted(|ui| _ = calendar(ui, (2026, 11, Some(20)), Some(&events)));
        assert_eq!(painted.iter().find(|f| f.1 == hex(0x313131)).expect("the ground").0.size(), vec2(212.0, 208.0));
        let chosen = painted.iter().find(|f| f.1 == hex(0xd05f29)).expect("the chosen day").0;
        assert_eq!((chosen.center().x, chosen.center().y), (20.0 + 28.0 * 5.0, 75.0 + 24.0 * 2.0));
        let framed = painted.iter().filter(|f| f.0.size() == vec2(20.0, 20.0) && f.1 == Color32::TRANSPARENT).count();
        assert_eq!(framed, 1, "the day with an event that is over");
    }

    #[test]
    fn the_pages_of_members_are_those_of_steams_page() {
        let shown = |page, pages| numbers(page, pages).iter().map(|n| n.map_or("...".into(), |n| n.to_string())).collect::<Vec<_>>().join(" ");
        assert_eq!([shown(1, 9668), shown(3, 9668), shown(5, 9668), shown(9668, 9668)], ["1 2 3 ... 9668", "1 2 3 4 5 ... 9668", "1 ... 3 4 5 6 7 ... 9668", "1 ... 9666 9667 9668"]);
        assert_eq!([shown(1, 2), shown(4, 5)], ["1 2", "1 2 3 4 5"]);
    }

    #[test]
    fn a_member_is_a_blue_row_of_48_with_its_star() {
        let m = Member { id: 1, name: "Ferris".into(), presence: Presence::Online, rank: Some((Rank::Officer, "Group Owner".into())), lines: vec!["Online".into()], ..Default::default() };
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(309.0, 48.0));
        let found = web::painted(|ui| {
            member(ui, 0, rect, &m);
        });
        assert!(found.iter().any(|f| f.0 == rect));
        assert!(found.iter().any(|f| f.0 == rect.with_min_x(278.0)), "the place of the star is 31 wide");
    }
}
