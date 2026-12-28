//! The discussions of a game or a group in the Steam interface: a forum with
//! its topics, and a thread. The fields to write in are in `hub_write.rs`.

use super::*;
use crate::builtin::hub::{HubView, Io, View, compose, error, rich};
use crate::steam::glyphs;
use client::hub::{Post, Topic};
use egui::{Margin, Pos2, Response, Stroke, pos2};
use parts::{FAINT, HEAD};

/// The green of what a moderator has pinned.
const PINNED: Color32 = hex(0xaedd08);
const NAMES: Color32 = hex(0x8ed1f9);

/// The address of a forum on Steam's website.
fn forum_url(app: AppId, forum: &str) -> String {
    let path = if forum.is_empty() { "discussions/" } else { forum };
    if app == 0 { format!("https://steamcommunity.com/{path}") } else { format!("https://steamcommunity.com/app/{app}/{path}") }
}

/// Where the words of the field at the right are searched for: in all forums of
/// the game or of the group.
fn search_url(app: AppId, view: &View) -> String {
    let group = view.group().and_then(|key| hub::group_path(&key));
    format!("{}search/", forum_url(app, &group.map_or(String::new(), |path| format!("{path}/discussions/"))))
}

pub(super) fn list(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, app: AppId, forum: &str) {
    let draft_for = format!("{app}/{forum}");
    hv.topic_posted(ui.ctx(), io, &draft_for);
    let page_key = format!("forum{app}/{forum}");
    let page = hv.pages.get(&page_key).copied().unwrap_or(1);
    let key = hub::topics_key(app, forum, page);
    let lang = io.lang();
    let req = || Request::Topics { app_id: app, forum: forum.to_owned(), page, language: lang.clone() };
    let have = io.state.hub.topics.contains_key(&key);
    hv.ask(io, key.clone(), have, req);
    let state = io.state;
    let data = match state.hub.topics.get(&key) {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, req());
            }
            return;
        }
        Some(Ok(d)) => d,
    };
    super::learn(app, &data.game);
    data.new_topic.iter().for_each(|form| hv.gather(&draft_for, form));
    let view = View::Forum { app, forum: forum.to_owned() };
    if app == 0 && view.group().is_none() {
        steams_own(ui, io, &data.forum);
    }
    ui.add_space(10.0);
    let pages = (data.total.div_ceil(data.page_size.max(1) as u64) as u32).max(1);
    let from = (page as u64 - 1) * data.page_size as u64 + 1;
    let to = (from + data.topics.len() as u64).saturating_sub(1);
    let shown = t!("Showing {from}-{to} of {total} active topics", from = from, to = to, total = parts::count(data.total));
    parts::columns(
        ui,
        &mut (hv, io),
        |ui, (hv, io)| {
            if let Some(form) = data.new_topic.as_ref().filter(|_| hv.drafts.get(&draft_for).is_some_and(|d| d.open)) {
                match compose::topic_barred(io, form) {
                    Some(why) => write::barred(ui, why),
                    None => write::topic(hv, ui, io, &draft_for, form),
                }
            }
            let mut go = parts::pages(ui, "topics-top", &shown, page, pages);
            ui.add_space(2.0);
            if data.topics.is_empty() {
                let (none, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                s::line(ui.painter(), none.min + vec2(6.0, 24.0), Align::Min, t!("No discussions yet"), w::font(14.0), web::GREY);
            }
            for topic in &data.topics {
                if topic_row(ui, topic).clicked() {
                    io.go(View::Thread(topic.url.clone()));
                }
                ui.add_space(2.0);
            }
            go = go.or(parts::pages(ui, "topics-end", &shown, page, pages));
            if let Some(page) = go {
                hv.pages.insert(page_key.clone(), page);
                ui.scroll_to_rect(Rect::from_min_size(ui.min_rect().min - vec2(0.0, 120.0), vec2(1.0, 1.0)), Some(Align::TOP));
            }
        },
        |ui, (hv, io)| {
            if parts::search_box(ui, "topics", &mut hv.topic_search, t!("Search discussions")) && !hv.topic_search.trim().is_empty() {
                // Aurora has no page for the topics that are found.
                crate::links::open_http(&crate::links::with_query(&search_url(app, &view), &[("q", hv.topic_search.trim())]));
            }
            ui.add_space(10.0);
            parts::panel(ui, Margin { left: 14, right: 14, top: 16, bottom: 16 }, |ui| {
                if data.new_topic.is_none() {
                    // The page does not say how, so Steam's own has to do it.
                    if start_button(ui).on_hover_text(crate::links::where_it_opens()).clicked() {
                        crate::links::open_http(&forum_url(app, forum));
                    }
                } else if start_button(ui).clicked() {
                    let draft = hv.drafts.entry(draft_for.clone()).or_default();
                    draft.open = !draft.open;
                }
            });
            if !data.forums.is_empty() {
                parts::panel(ui, Margin { left: 14, right: 14, top: 16, bottom: 16 }, |ui| {
                    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
                    for (x, align, text) in [(head.left(), Align::Min, t!("Sub forums")), (head.right() - 6.0, Align::Max, t!("Topics|forum"))] {
                        s::line(ui.painter(), pos2(x, head.top() + 8.5), align, &text.to_uppercase(), w::font(12.0), FAINT);
                    }
                    for f in &data.forums {
                        let on = f.name == data.forum || f.path == forum || forum.is_empty() && f.path == "discussions/0/";
                        if parts::option(ui, &f.name, Some(&parts::count(f.threads)), on, 14.0).clicked() && !on {
                            if f.path.starts_with("https:") {
                                crate::links::open_http(&f.path);
                            } else {
                                io.go(View::Forum { app, forum: f.path.clone() });
                            }
                        }
                    }
                });
            }
            rules(ui);
        },
    );
}

/// The head of a forum of Steam itself, which belongs to no game.
fn steams_own(ui: &mut Ui, io: &mut Io, name: &str) {
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 73.0), Sense::hover());
    s::line(ui.painter(), head.min + vec2(0.0, 38.0), Align::Min, t!("Steam Discussions"), w::font(26.0), Color32::WHITE);
    if parts::crumbs(ui, &[(t!("Discussions"), false), (name, true)], web::TEXT) == Some(0) {
        io.go(View::Page(crate::builtin::community_home::PAGE.into(), Some("discussions".into())));
    }
    ui.add_space(10.0);
    parts::page_light(ui);
}

/// "Start a New Discussion", blue from top to bottom.
fn start_button(ui: &mut Ui) -> Response {
    let label = t!("Start a New Discussion");
    let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(15.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2((text.size().x + 30.0).round(), 32.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let k = web::over(ui, &resp);
    w::gradient_rounded(ui.painter(), rect, w::mix(hex(0x216489), web::LINK, 0.5 * k), w::mix(hex(0x17435c), web::LINK, 0.4 * k), false, CornerRadius::same(2));
    s::galley(ui.painter(), rect.center(), Align::Center, text, w::mix(hex(0xa4d7f5), Color32::WHITE, k));
    s::focus(ui, &resp, rect, CornerRadius::same(2));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The panel that leads to the rules of the discussions.
fn rules(ui: &mut Ui) {
    parts::panel(ui, Margin { left: 14, right: 14, top: 16, bottom: 16 }, |ui| {
        let label = t!("Discussions Rules and Guidelines");
        let room = ui.available_width() - 24.0;
        let color = hex(0xe1e1e1);
        let mut job = egui::text::LayoutJob::single_section(label.to_owned(), egui::TextFormat { line_height: Some(24.0), ..egui::TextFormat::simple(w::font(14.0), color) });
        job.wrap.max_width = room;
        let text = ui.painter().layout_job(job);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, label));
        glyphs::paint(ui, Rect::from_min_size(rect.min + vec2(0.0, 5.0), egui::Vec2::splat(13.0)), glyphs::INFO, color);
        ui.painter().galley(rect.min + vec2(20.0, 1.0), text, color);
        s::focus(ui, &resp, rect, CornerRadius::ZERO);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            crate::links::open_http("https://help.steampowered.com/faqs/view/4045-USHJ-3810");
        }
    });
}

/// The awards and the replies of a topic at the right of its row. Returns
/// where they begin.
fn numbers(ui: &Ui, rect: Rect, topic: &Topic) -> f32 {
    let p = ui.painter();
    let (y, color) = (rect.center().y, web::TEXT);
    let left = s::line(p, pos2(rect.right() - 15.0, y), Align::Max, &parts::count(topic.replies.into()), w::font(14.0), color).left();
    glyphs::paint(ui, Rect::from_center_size(pos2(left - 15.0, y), egui::Vec2::splat(17.5)), glyphs::BUBBLES, hex(0xb8c4d0));
    let mut edge = left - 35.0;
    if topic.awards > 0 {
        let left = s::line(p, pos2(edge, y), Align::Max, &parts::count(topic.awards.into()), w::font(14.0), color).left();
        glyphs::paint(ui, Rect::from_center_size(pos2(left - 10.0, y), egui::Vec2::splat(18.0)), glyphs::RIBBON, HEAD);
        edge = left - 28.0;
    } else {
        edge -= 17.0;
    }
    edge
}

/// A topic in a forum: 48 high, its sign, title and author at the left.
pub fn topic_row(ui: &mut Ui, topic: &Topic) -> Response {
    row(ui, topic, parts::row_fill, Color32::WHITE)
}

/// The same on the front of a group, where only the pointer gives it a ground.
pub(super) fn quiet_row(ui: &mut Ui, topic: &Topic) -> Response {
    row(ui, topic, |k| hex(0x75ccff).gamma_multiply(0.3 * k), HEAD)
}

fn row(ui: &mut Ui, topic: &Topic, fill: impl Fn(f32) -> Color32, ink_of_title: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &topic.title));
    let k = web::over(ui, &resp);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::ZERO, fill(k));
    let (glyph, ink, size) = match topic {
        t if t.locked => (glyphs::LOCK, hex(0xb4bec8), 17.0),
        t if t.pinned => (glyphs::PIN, hex(0xb4bec8), 19.0),
        _ => (glyphs::ENVELOPE, HEAD, 15.0),
    };
    glyphs::paint(ui, Rect::from_center_size(rect.min + vec2(21.0, 22.0), egui::Vec2::splat(size)), glyph, ink);
    let edge = numbers(ui, rect, topic);
    let when = if topic.last_post > 0 { s::line(p, pos2(edge, rect.center().y), Align::Max, &parts::stamp(topic.last_post), w::font(11.0), NAMES).left() } else { edge };
    let mut job = egui::text::LayoutJob::default();
    let title = |color| egui::TextFormat::simple(w::font_bold(14.0), color);
    if topic.pinned {
        job.append(&format!("{} ", t!("PINNED:|topic")), 0.0, title(PINNED));
    }
    job.append(&topic.title, 0.0, title(ink_of_title));
    let room = when - rect.left() - 39.0 - 12.0;
    let mut from = 39.0;
    if topic.answered {
        let c = rect.min + vec2(45.0, 14.0);
        p.circle_stroke(c, 5.5, Stroke::new(1.0, hex(0xa7b9cc)));
        web::tick(p, Rect::from_center_size(c, egui::Vec2::splat(5.0)), 1.2, hex(0xa7b9cc));
        from = 55.0;
    }
    s::galley(p, rect.min + vec2(from, 15.5), Align::Min, s::cut_job(p, job, room + 39.0 - from), Color32::WHITE);
    s::galley(p, rect.min + vec2(39.0, 38.5), Align::Min, web::cut(p, &topic.author, w::font(11.0), NAMES, room), NAMES);
    s::focus(ui, &resp, rect, CornerRadius::ZERO);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if topic.preview.is_empty() { resp } else { resp.on_hover_text(&topic.preview) }
}

pub(super) fn thread(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, url: &str) {
    hv.reply_posted(ui.ctx(), io, url);
    let page = hv.pages.get(url).copied().unwrap_or(1);
    let key = hub::thread_key(url, page);
    let lang = io.lang();
    let req = || Request::Thread { url: url.to_owned(), page, language: lang.clone() };
    let have = io.state.hub.threads.contains_key(&key);
    hv.ask(io, key.clone(), have, req);
    let state = io.state;
    let data = match state.hub.threads.get(&key) {
        None => return w::loading(ui, t, t!("Loading…")),
        Some(Err(e)) => {
            if error(ui, t, e) {
                hv.retry(io, req());
            }
            return;
        }
        Some(Ok(d)) => d,
    };
    let app = View::Thread(url.to_owned()).app().unwrap_or(0);
    super::learn(app, &data.game);
    let view = View::Thread(url.to_owned());
    let group = view.group();
    if app == 0 && group.is_none() {
        steams_own(ui, io, &data.forum);
    }
    let answers = data.reply.is_some() && io.state.steam_id != 0;
    ui.add_space(if group.is_some() { 11.5 } else { 19.0 });
    parts::columns(
        ui,
        &mut (hv, io),
        |ui, (hv, io)| {
            let game = if group.is_some() { t!("All Discussions") } else { state.app_name(app).unwrap_or(&data.game) };
            let forum = super::super::route(&data.forum_url);
            let way = [(game, false), (data.forum.as_str(), forum.is_none()), (t!("Topic Details"), true)];
            let way = if app == 0 && group.is_none() { &way[2..] } else { &way[..] };
            match (parts::crumbs(ui, way, web::TEXT), &group) {
                (Some(0), Some(key)) => io.go(View::Forum { app: 0, forum: format!("{}/discussions/", hub::group_path(key).unwrap_or_default()) }),
                (Some(0), None) => io.go(View::Hub { app, tab: HubTab::All }),
                (Some(1), _) => forum.into_iter().for_each(|f| io.go(f)),
                _ => {}
            }
            ui.add_space(13.0);
            if data.pinned {
                notice(ui, glyphs::PIN, t!("This topic has been pinned, so it's probably important"), hex(0x364a2e), PINNED);
            }
            if data.locked {
                notice(ui, glyphs::LOCK, t!("This topic has been locked"), hex(0x4a3a2e), hex(0xd5b28a));
            }
            let rest = Theme { text: hex(0xdbdbdb), accent: hex(0xdbdbdb), ..t.clone() };
            let answer_to = answers.then_some(url);
            opening(hv, ui, &rest, io, &data.title, &data.op, answer_to);
            ui.add_space(8.0);
            let pages = data.total.div_ceil(data.page_size.max(1)).max(1);
            let first = (page - 1) * data.page_size;
            let shown = t!("Showing {from}-{to} of {total} comments", from = (first + 1).min(data.total), to = first + data.posts.len() as u32, total = parts::count(data.total.into()));
            let mut go = parts::pages(ui, "posts-top", &shown, page, pages);
            ui.add_space(12.0);
            let rest = Theme { text: hex(0xacb2b8), accent: hex(0xebebeb), ..t.clone() };
            for (i, post) in data.posts.iter().enumerate() {
                answer(hv, ui, &rest, io, post, first + i as u32 + 1, answer_to);
                ui.add_space(1.5);
            }
            if data.posts.len() > 5 {
                ui.add_space(6.0);
                go = go.or(parts::pages(ui, "posts-end", &shown, page, pages));
            }
            if let Some(page) = go {
                hv.pages.insert(url.to_owned(), page);
            }
            if let Some(target) = data.reply.as_ref().filter(|_| answers) {
                ui.add_space(12.0);
                if write::answer(hv, ui, io, url, t!("Say something…"), t!("Post a reply")) {
                    // The answer will stand at the end.
                    hv.send_reply(io, url, target, (data.total + 1).div_ceil(data.page_size.max(1)));
                }
            } else if !data.locked {
                ui.add_space(12.0);
                if web::button(ui, t!("Post a reply"), Look::Tint).on_hover_text(crate::links::where_it_opens()).clicked() {
                    crate::links::open_http(url);
                }
            }
        },
        |ui, (hv, io)| {
            ui.add_space(20.0);
            parts::panel(ui, Margin { left: 14, right: 14, top: 15, bottom: 17 }, |ui| {
                for (label, value) in [(t!("Date Posted:"), parts::exact(data.op.time)), (t!("Posts:|topic"), parts::count(data.total.into()))] {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                    let end = s::line(ui.painter(), row.left_center(), Align::Min, label, w::font(14.0), FAINT).right();
                    s::line(ui.painter(), pos2(end + 4.0, row.center().y), Align::Min, &value, w::font(14.0), web::GREY);
                }
                if let Some(View::Forum { app, forum }) = super::super::route(&data.forum_url) {
                    ui.add_space(16.0);
                    parts::panel_line(ui, 14.0);
                    ui.add_space(16.0);
                    if start_button(ui).clicked() {
                        hv.drafts.entry(format!("{app}/{forum}")).or_default().open = true;
                        io.go(View::Forum { app, forum });
                    }
                }
            });
            if parts::search_box(ui, "posts", &mut hv.topic_search, t!("Search this topic")) && !hv.topic_search.trim().is_empty() {
                crate::links::open_http(&crate::links::with_query(&search_url(app, &view), &[("q", hv.topic_search.trim())]));
            }
            ui.add_space(10.0);
            rules(ui);
            if !data.more.is_empty() {
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                s::line(ui.painter(), head.min + vec2(0.0, 8.5), Align::Min, t!("More discussions"), w::font(14.0), hex(0x969696));
                for (i, (title, replies, url)) in data.more.iter().enumerate() {
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                    let resp = web::spot(ui, ("more", i), rect, title);
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::ZERO, parts::row_fill(web::over(ui, &resp)));
                    let left = s::line(p, pos2(rect.right() - 15.0, rect.center().y), Align::Max, &replies.to_string(), w::font(14.0), web::TEXT).left();
                    glyphs::paint(ui, Rect::from_center_size(pos2(left - 15.0, rect.center().y), egui::Vec2::splat(17.5)), glyphs::BUBBLES, hex(0xb8c4d0));
                    s::galley(p, rect.left_center() + vec2(5.0, 0.0), Align::Min, web::cut(p, title, w::font_bold(14.0), Color32::WHITE, left - rect.left() - 34.0), Color32::WHITE);
                    if resp.clicked() {
                        io.go(View::Thread(url.clone()));
                    }
                    ui.add_space(2.0);
                }
            }
        },
    );
}

/// What a moderator did to the topic, in a band of 48 with 12 under it.
fn notice(ui: &mut Ui, glyph: glyphs::Glyph, text: &str, fill: Color32, ink: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
    glyphs::paint(ui, Rect::from_center_size(rect.left_center() + vec2(21.0, 0.0), egui::Vec2::splat(15.0)), glyph, hex(0xd8dde2));
    let text = web::cut(ui.painter(), text, w::font(14.0), ink, rect.width() - 50.0);
    s::galley(ui.painter(), rect.left_center() + vec2(35.0, 0.0), Align::Min, text, ink);
    ui.add_space(12.0);
}

/// Who wrote a post and when, at the top left of its box.
fn author(ui: &Ui, io: &mut Io, at: Pos2, post: &Post, name_color: Color32, second: (f32, Color32)) {
    let persona = io.state.personas.get(&post.author);
    let online = persona.is_some_and(|p| !matches!(p.state, model::PersonaState::Offline | model::PersonaState::Invisible));
    let picture = post.avatar.clone().unwrap_or_else(|| art::avatar(persona.and_then(|p| p.avatar_hash.as_deref())));
    parts::portrait(ui, at + vec2(13.0, 13.0), &picture, online, persona.is_some_and(|p| p.in_game()));
    let name = web::link_at(ui, ("author", post.id, post.time), at + vec2(65.0, 26.0), &post.name, w::font_bold(14.0), name_color);
    let mut x = name.rect.right() + 8.0;
    if post.owns {
        ui.painter().text(pos2(x + 8.0, at.y + 26.0), egui::Align2::CENTER_CENTER, ui::icons::BOOKS, w::font(18.0), hex(0x9aa4ae));
        x += 24.0;
    }
    if post.awards > 0 {
        let text = ui.painter().layout_no_wrap(parts::count(post.awards.into()), w::font_bold(13.0), HEAD);
        let badge = Rect::from_min_size(pos2(x, at.y + 11.0), vec2(text.size().x + 25.0, 27.0));
        ui.painter().rect_filled(badge, CornerRadius::same(3), Color32::from_black_alpha(51));
        glyphs::paint(ui, Rect::from_center_size(badge.left_center() + vec2(10.0, 0.0), egui::Vec2::splat(16.0)), glyphs::RIBBON, HEAD);
        s::galley(ui.painter(), badge.left_center() + vec2(20.0, 0.0), Align::Min, text, HEAD);
    }
    s::line(ui.painter(), at + vec2(65.0, 47.0), Align::Min, &parts::stamp(post.time), w::font(second.0), second.1);
    if name.clicked() && post.author != 0 {
        io.go(View::Page("profile".into(), Some(post.author.to_string())));
    }
}

/// A box with a thin edge that is as high as what `add` puts in it.
fn boxed(ui: &mut Ui, fill: Color32, light: bool, add: impl FnOnce(&mut Ui)) -> Rect {
    let under = ui.painter().add(egui::Shape::Noop);
    let from = ui.cursor().min;
    add(ui);
    let rect = Rect::from_min_max(from, pos2(from.x + ui.available_width(), ui.cursor().top()));
    let mut shapes = vec![egui::Shape::rect_filled(rect, CornerRadius::ZERO, fill)];
    if light {
        // The first box is lighter at its top.
        let top = rect.with_max_y(rect.bottom().min(rect.top() + 320.0));
        shapes.push(s::shaded(top, 1, 4, 0.0, |at| hex(0x3b5478).gamma_multiply(1.0 - (at.y - rect.top()) / 320.0)).into());
    }
    shapes.push(egui::Shape::rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, hex(0x26384f)), egui::StrokeKind::Inside));
    ui.painter().set(under, egui::Shape::Vec(shapes));
    rect
}

/// The text of a post, 65 points in, `right` before the end of the box.
fn text(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, post: &Post, size: f32, right: f32) {
    let place = ui.available_rect_before_wrap();
    let inner = Rect::from_min_max(place.min + vec2(65.0, 0.0), pos2(place.right() - right, f32::INFINITY));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    if let Some(click) = rich::show(&mut child, t, &rich::parse(&post.html), size) {
        hv.follow(io, click);
    }
    ui.allocate_rect(Rect::from_min_max(place.min, pos2(place.right(), child.min_rect().bottom())), Sense::hover());
}

/// "Quote" at the top right of a post, while the pointer is over it. `to` is the
/// discussion the answer goes to.
fn quote(hv: &mut HubView, ui: &Ui, rect: Rect, post: &Post, to: Option<&str>) {
    let Some(url) = to.filter(|_| !post.raw.is_empty()) else { return };
    let place = Rect::from_min_size(pos2(rect.right() - 47.0, rect.top() + 14.0), vec2(34.0, 28.0));
    let resp = web::spot(ui, ("quote", post.id), place, t!("Quote"));
    if !(ui.rect_contains_pointer(rect) || resp.has_focus()) {
        return;
    }
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(place, CornerRadius::same(3), Color32::from_black_alpha(51));
    glyphs::paint(ui, Rect::from_center_size(place.center(), egui::Vec2::splat(14.0)), glyphs::QUOTE, w::mix(hex(0x939393), Color32::WHITE, k));
    if resp.on_hover_text(t!("Quote")).clicked() {
        hv.quote(ui.ctx(), url, post, url.trim_end_matches('/').ends_with(&format!("/{}", post.id)));
    }
}

/// The post that opens the topic, under its title.
fn opening(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, title: &str, post: &Post, to: Option<&str>) {
    let rect = boxed(ui, hex(0x212f43), true, |ui| {
        let at = ui.cursor().min;
        author(ui, io, at, post, Color32::WHITE, (11.0, web::GREY));
        ui.add_space(76.5);
        let room = ui.available_width() - 76.0;
        let mut job = egui::text::LayoutJob::single_section(title.to_owned(), egui::TextFormat { line_height: Some(36.0), ..egui::TextFormat::simple(w::font_medium(30.0), Color32::WHITE) });
        job.wrap.max_width = room;
        let galley = ui.painter().layout_job(job);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
        ui.painter().galley(rect.min + vec2(63.0, 0.0), galley, Color32::WHITE);
        ui.add_space(12.0);
        text(hv, ui, t, io, post, 14.0, 13.0);
        match &post.edited {
            Some((who, when)) => {
                let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 45.0), Sense::hover());
                let words = t!("Last edited by {name}; {when}", name = who, when = parts::exact(*when));
                let mut job = egui::text::LayoutJob::default();
                job.append(&words, 0.0, egui::TextFormat { italics: true, ..egui::TextFormat::simple(w::font(11.0), hex(0x56707f)) });
                s::galley(ui.painter(), foot.min + vec2(13.0, 25.0), Align::Min, ui.painter().layout_job(job), hex(0x56707f));
            }
            None => ui.add_space(30.0),
        }
    });
    quote(hv, ui, rect, post, to);
}

/// An answer, 10 points narrower than the opening post.
fn answer(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, post: &Post, number: u32, to: Option<&str>) {
    let wide = ui.available_width() - 10.0;
    ui.scope(|ui| {
        ui.set_max_width(wide);
        let rect = boxed(ui, hex(0x202f43).gamma_multiply(0.8), false, |ui| {
            let at = ui.cursor().min;
            author(ui, io, at, post, hex(0xebebeb), (13.0, hex(0x56707f)));
            ui.add_space(65.5);
            text(hv, ui, t, io, post, 13.0, 13.0);
            ui.add_space(45.0);
        });
        s::line(ui.painter(), rect.max - vec2(14.0, 21.0), Align::Max, &format!("#{number}"), w::font(12.0), hex(0x56707f));
        quote(hv, ui, rect, post, to);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forum_has_an_address_with_and_without_a_game() {
        assert_eq!(forum_url(620, ""), "https://steamcommunity.com/app/620/discussions/");
        assert_eq!(forum_url(620, "tradingforum/"), "https://steamcommunity.com/app/620/tradingforum/");
        assert_eq!(forum_url(0, "discussions/forum/1/"), "https://steamcommunity.com/discussions/forum/1/");
    }

    #[test]
    fn a_topic_is_a_blue_row_of_48() {
        let topic = Topic { title: "Hello".into(), author: "Pixel".into(), replies: 1198, awards: 36, last_post: 1, ..Default::default() };
        let found = web::painted(|ui| {
            topic_row(ui, &topic);
        });
        let row = found.iter().find(|f| f.1 == parts::row_fill(0.0)).expect("the row").0;
        assert_eq!((row.top(), row.height()), (0.0, 48.0));
    }
}
