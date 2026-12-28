//! The left column of a game's page: what is featured and the activity, day by
//! day. Under both columns: what the community has shared.

use super::*;
use client::game_page::More;
use client::hub::{FileEntry, FileKind, FileQuery, Request};
use store::events::{EventKind, GameEvent};

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    /// A status being written, and its game.
    draft: (AppId, String),
    /// Since when a status is on its way.
    sending: Option<std::time::Instant>,
    /// Games whose community content was asked for.
    pub(super) asked: BTreeSet<AppId>,
    /// Which of the pictures of an entry are shown.
    picked: activity::Picked,
}

/// Something of the feed, by its place in its list.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    /// News of the developers.
    Post(usize),
    /// What a friend did.
    Entry(usize),
}

/// News this young stand over the activity as "Featured".
/// Steam's servers choose that post; Aurora takes the last major update or
/// news of these days.
const FEATURED_FOR: u64 = 14 * 86_400;
/// How many posts `Library::events` asks for.
const POSTS: usize = 12;
/// Under each post: likes and comments, shown under the pointer.
const FOOT: f32 = 29.0;
const GREY: Color32 = hex(0x929799);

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

/// The post for the "Featured" box, if there is one.
fn featured(events: &[GameEvent], now: u64) -> Option<usize> {
    events.iter().position(|e| matches!(e.kind, EventKind::MajorUpdate | EventKind::News) && now.saturating_sub(e.time) <= FEATURED_FOR)
}

/// What happened on each day, newest first.
fn by_day(mut items: Vec<(u64, Item)>) -> Vec<(u64, Vec<Item>)> {
    items.sort_by_key(|i| std::cmp::Reverse(i.0));
    let mut days: Vec<(u64, Vec<Item>)> = Vec::new();
    for (time, item) in items {
        match days.last_mut().filter(|d| d.0 / 86_400 == time / 86_400) {
            Some(day) => day.1.push(item),
            None => days.push((time, vec![item])),
        }
    }
    days
}

impl Library {
    pub(super) fn steam_feed(&mut self, ui: &mut Ui, game: &Shown, t: &Theme, ctx: &mut Ctx) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let events = self.events(game.id);
        let mut open = None;
        let top = events.as_ref().and_then(|e| featured(e, now()));
        if let (Some(events), Some(i)) = (&events, top) {
            ui.add_space(6.0);
            let head = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 28.0));
            if post(ui, t, &events[i], true, i) {
                open = Some(i);
            }
            stripes(ui.painter(), head, [(0.0, 0x199fff, 1.0), (0.18, 0x199fff, 0.5), (0.5, 0x135787, 1.0), (1.0, 0x0a71bc, 0.5)]);
            let text = s::capitals(ui.painter(), t!("Featured|steam"), w::font(14.0), 1.0, Color32::WHITE);
            s::galley(ui.painter(), head.left_center() + vec2(13.0, 1.0), Align::Min, text, Color32::WHITE);
            ui.add_space(38.0 - FOOT);
        }
        title(ui, t!("Activity|steam"));
        let friends = !ctx.state.closed(model::parental::Feature::Friends);
        if ctx.state.online() && game.owned.is_some() && friends {
            self.steam_status_field(ui, game, ctx);
        }
        let entries = ctx.state.game_pages.get(&game.id).filter(|_| friends).and_then(|p| p.activity.as_ref()).map_or(&[][..], |a| &a.entries);
        match &events {
            None => {
                for _ in 0..3 {
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
                    w::skeleton(ui, t, rect, SQUARE);
                    ui.add_space(16.0);
                }
            }
            Some(events) if events.is_empty() && entries.is_empty() => {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
                let line = Stroke::new(2.0, rgba(0x616970, 0.6));
                ui.painter().extend(corners.windows(2).flat_map(|p| egui::Shape::dashed_line(p, line, 6.0, 6.0)));
                let text = t!("Nothing new lately, from your friends or from the developers of this game.");
                let text = ui.painter().layout(text.to_owned(), w::font(13.0), hex(0x616970), rect.width() - 20.0);
                ui.painter().galley(rect.center() - text.size() / 2.0, text, hex(0x616970));
            }
            Some(events) => {
                let posts = events.iter().enumerate().filter(|(i, _)| Some(*i) != top).map(|(i, e)| (e.time, Item::Post(i)));
                let entered = entries.iter().enumerate().map(|(i, e)| (e.time, Item::Entry(i)));
                for (time, items) in by_day(posts.chain(entered).collect()) {
                    day_line(ui, &day(time, now(), true));
                    for (n, item) in items.into_iter().enumerate() {
                        ui.add_space(if n > 0 { 14.0 } else { 0.0 });
                        match item {
                            Item::Post(i) if post(ui, t, &events[i], false, i) => open = Some(i),
                            Item::Post(_) => {}
                            Item::Entry(i) => {
                                let picked = &mut self.steam.game.feed.picked;
                                ui.push_id(("entry", entries[i].person, entries[i].time, i), |ui| activity::entry(ui, game, &entries[i], t, picked, ctx));
                            }
                        }
                    }
                    ui.add_space(17.0);
                }
                self.steam_feed_end(ui, events.len(), game, ctx);
            }
        }
        if let Some(index) = open {
            self.reader = Some(Reader { app: game.id, index });
        }
    }

    /// The end of the activity, or the way to what is older.
    fn steam_feed_end(&mut self, ui: &mut Ui, posts: usize, game: &Shown, ctx: &mut Ctx) {
        let page = ctx.state.game_pages.get(&game.id);
        let older = page.and_then(|p| p.activity.as_ref()?.older).filter(|_| ctx.state.online());
        if let Some(why) = page.and_then(|p| if let More::Failed(why) = &p.more { Some(why) } else { None }) {
            let text = i18n::tr_dyn(why);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
            s::galley(ui.painter(), row.center(), Align::Center, cut(ui.painter(), &text, w::font(13.0), 0.0, row.width()), LINK);
        }
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
        let label = match older {
            Some(_) if page.is_some_and(|p| p.more == More::Loading) => {
                egui::Spinner::new().size(18.0).color(LINK).paint_at(ui, Rect::from_center_size(row.center(), Vec2::splat(18.0)));
                return;
            }
            Some(_) => t!("Load More Activity"),
            None if posts >= POSTS => t!("View All Updates"),
            None => "",
        };
        if !label.is_empty() {
            let width = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), LINK).size().x.ceil() + 24.0;
            let left = (row.center().x - width / 2.0).round();
            ui.painter().rect_filled(Rect::from_center_size(pos2(left + width / 2.0, row.center().y), vec2(width, 24.0)), 2, Color32::from_rgba_unmultiplied(0x65, 0x71, 0x80, 0x1a));
            if link(ui, "older", pos2(left, row.center().y), false, label, LINK).clicked() {
                match older {
                    Some(before) => ctx.send(Command::LoadGameActivity { app_id: game.id, language: i18n::language().steam_name().into(), before }),
                    None => ctx.navigate("hub", Some(format!("{}/news", game.id))),
                }
            }
            return;
        }
        let text = s::line(ui.painter(), row.center(), Align::Center, t!("End of Activity"), w::font(13.0), LINK);
        for side in [row.x_range().min..=text.left() - 20.0, text.right() + 20.0..=row.x_range().max] {
            ui.painter().rect_filled(Rect::from_x_y_ranges(side, row.center().y - 1.0..=row.center().y + 1.0), SQUARE, white(0x0d));
        }
    }

    /// "Say something about this game to your friends…". It is sent with the
    /// button only.
    fn steam_status_field(&mut self, ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
        let feed = &mut self.steam.game.feed;
        if feed.draft.0 != game.id {
            feed.draft = (game.id, String::new());
        }
        // Steam may never answer: the button comes back after a while.
        let sending = feed.sending.is_some_and(|since| since.elapsed().as_secs() < 30);
        let ground = ui.painter().add(egui::Shape::Noop);
        let id = ui.scope_id().with("status text");
        let active = ui.memory(|m| m.has_focus(id)) || !feed.draft.1.is_empty();
        let frame = egui::Frame::new().inner_margin(9).show(ui, |ui| {
            // The theme makes fields higher than one line of text.
            ui.spacing_mut().interact_size.y = 0.0;
            // A color of the text itself would be ignored.
            ui.visuals_mut().weak_text_color = Some(hex(0x616a70));
            let hint = egui::RichText::new(t!("Write to your friends about this game…")).font(w::font(14.0)).italics();
            let edit = egui::TextEdit::multiline(&mut feed.draft.1)
                .id(id)
                .font(w::font(14.0))
                .text_color(hex(0xb1b0b0))
                .hint_text(hint)
                .frame(egui::Frame::NONE)
                .margin(Margin::ZERO)
                .desired_rows(if active { 2 } else { 1 })
                .desired_width(f32::INFINITY);
            ui.add_enabled(!sending, edit).with_edit_menu();
            let rest = if active { 40.0 } else { 20.0 } - ui.min_rect().height();
            ui.add_space(rest.max(0.0));
        });
        let fill = Color32::from_rgba_unmultiplied(0x1d, 0x22, 0x27, if active { 0xcc } else { 0x99 });
        ui.painter().set(ground, egui::Shape::rect_filled(frame.response.rect, CornerRadius::same(4), fill));
        ui.add_space(8.0);
        if active {
            let ready = !sending && !feed.draft.1.trim().is_empty();
            let look = if ready { s::Look::Blue } else { s::Look::Grey };
            let mut post = false;
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 37.0), Layout::right_to_left(Align::Min), |ui| {
                post = ui.add_enabled_ui(ready, |ui| s::button_sized(ui, t!("Post|steam"), look, 37.0, 14.0, 120.0)).inner.clicked();
            });
            ui.add_space(8.0);
            if post {
                feed.sending = Some(std::time::Instant::now());
                ctx.send(Command::Hub(Request::PostStatus { text: feed.draft.1.trim().to_owned(), app_id: game.id }));
            }
        }
        ui.add_space(6.0);
    }

    /// Steam answered a status. The community page says so when it is posted.
    pub(crate) fn steam_status_posted(&mut self, ctx: &mut Ctx, result: &Result<(), String>) {
        let feed = &mut self.steam.game.feed;
        if feed.sending.take().is_none() {
            return;
        }
        match result {
            Ok(()) => feed.draft.1.clear(),
            Err(e) => ctx.toast(t!("Couldn't post your status: {error}", error = i18n::tr_dyn(e))),
        }
    }

    /// Screenshots and artwork of the game's community. False when there is
    /// nothing to show.
    pub(super) fn steam_community(&mut self, ui: &mut Ui, game: &Shown, ctx: &mut Ctx) -> bool {
        if ctx.state.closed(model::parental::Feature::Community) {
            return false;
        }
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let ask = |kind, per_page| FileQuery { app_id: game.id, kind, sort: 3, days: 7, page: 1, per_page, language: i18n::language().steam_name().into(), ..Default::default() };
        // The same lists as on the front of the hub, so that both share them.
        let lists = [ask(FileKind::Screenshots, 12), ask(FileKind::Art, 8)];
        if ctx.state.online() && self.steam.game.feed.asked.insert(game.id) {
            for q in lists.iter().filter(|q| ctx.state.hub.files.get(&q.key()).is_none()) {
                ctx.send(Command::Hub(Request::Files(q.clone())));
            }
        }
        let have = |q: &FileQuery| match ctx.state.hub.files.get(&q.key()) {
            Some(Ok(page)) => page.items.clone(),
            _ => Vec::new(),
        };
        let [shots, art] = [&lists[0], &lists[1]].map(have);
        // Two screenshots, then a piece of artwork.
        let mut mixed: Vec<FileEntry> = Vec::new();
        let (mut shots, mut art) = (shots.into_iter(), art.into_iter());
        loop {
            let before = mixed.len();
            mixed.extend(shots.by_ref().take(2).chain(art.by_ref().take(1)));
            if mixed.len() == before {
                break;
            }
        }
        if mixed.is_empty() {
            return false;
        }

        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let p = ui.painter().clone();
        w::gradient(&p, head, Color32::from_rgba_unmultiplied(0x40, 0x60, 0xa0, 0x70), Color32::from_rgba_unmultiplied(0x30, 0x40, 0x60, 0x10), false);
        p.rect_filled(head.with_max_y(head.top() + 1.0), SQUARE, hex(0x4071c6));
        let text = s::capitals(&p, t!("Community Content"), w::font(14.0), 1.0, Color32::WHITE);
        let text = s::galley(&p, head.left_center() + vec2(10.0, -1.0), Align::Min, text, Color32::WHITE);
        let mark = Rect::from_center_size(pos2(text.right() + 14.0, head.center().y), Vec2::splat(16.0));
        question_mark(ui, "about", mark, t!("Screenshots, artwork, videos, guides and other things that players have shared."));
        ui.add_space(7.0);

        let columns = if ui.available_width() >= 700.0 { 3 } else { 2 };
        let wide = (ui.available_width() - 24.0 * (columns - 1) as f32) / columns as f32;
        let picture = (wide * 9.0 / 16.0).round();
        for row in mixed.chunks(columns) {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), picture + 56.0), Sense::hover());
            for (i, e) in row.iter().enumerate() {
                let rect = Rect::from_min_size(line.min + vec2((i as f32 * (wide + 24.0)).round(), 0.0), vec2(wide.round(), line.height()));
                if ui.is_rect_visible(rect) && shared(ui, rect, picture, e, &ctx.state.persona(e.creator)).clicked() {
                    ctx.navigate("workshop_item", Some(e.id.to_string()));
                }
            }
            ui.add_space(32.0);
        }
        true
    }
}

/// The name of a day and a line that fills the row, 28 points high.
fn day_line(ui: &mut Ui, name: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let text = s::capitals(ui.painter(), name, w::font(14.0), 1.0, hex(0x8a8a8a));
    let text = s::galley(ui.painter(), pos2(rect.left() + 1.0, rect.top() + 14.0), Align::Min, text, hex(0x8a8a8a));
    let line = Rect::from_min_max(pos2(text.right() + 7.0, rect.top() + 14.0), pos2(rect.right(), rect.top() + 15.0));
    if line.width() > 0.0 {
        w::gradient(ui.painter(), line, white(0x08), white(0x26), true);
    }
}

/// Bands of color from left to right, at parts of the width.
fn stripes<const N: usize>(p: &Painter, rect: Rect, stops: [(f32, u32, f32); N]) {
    for pair in stops.windows(2) {
        let x = |i: usize| egui::lerp(rect.x_range(), pair[i].0);
        let band = Rect::from_x_y_ranges(x(0)..=x(1), rect.y_range());
        w::gradient(p, band, rgba(pair[0].1, pair[0].2), rgba(pair[1].1, pair[1].2), true);
    }
}

/// A post of the developers. `top`: it stands in the "Featured" box, whose
/// title takes the first 28 points. True when it was clicked.
fn post(ui: &mut Ui, t: &Theme, e: &GameEvent, top: bool, index: usize) -> bool {
    let major = e.kind == EventKind::MajorUpdate;
    let small = e.kind == EventKind::SmallUpdate;
    let width = ui.available_width();
    let picture = if small { None } else { news::pick_visible_thumb(&news::thumb_candidates(e.capsule.as_deref(), e.header.as_deref()), |u| w::image_state(ui, u) != w::ImageState::Missing) };
    let lead = if top { 28.0 } else { 0.0 };
    // Smaller in a narrow window, where Steam puts the picture over the text.
    let image = if major { (0.3 * width).clamp(305.0, 375.0) } else { 275.0 };
    let image = vec2(image.min(0.45 * width), 0.0);
    let image = vec2(image.x, (image.x * 9.0 / 16.0).round());
    let height = match (small, major) {
        (true, _) => 77.0,
        (_, true) => image.y.max(130.0),
        _ => 180.0,
    } + lead;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    // A day has an edge of one point that does not show.
    let rect = if top { rect } else { rect.shrink2(vec2(1.0, 0.0)) };
    let resp = spot(ui, ("post", index), rect, &e.title);
    let foot = Rect::from_min_size(rect.left_bottom(), vec2(width, FOOT));
    ui.allocate_space(foot.size());
    if !ui.is_rect_visible(rect.union(foot)) {
        return resp.clicked();
    }
    let k = over(ui, &resp, 0.2);
    let p = ui.painter().clone();
    let framed = top || major;
    let shade = egui::Shadow { offset: [0, 0], blur: 12, spread: 0, color: Color32::from_black_alpha(if framed { 0xac } else { 0x25 }) };
    p.add(shade.as_shape(rect, SQUARE));
    if framed {
        p.rect_filled(rect, SQUARE, hex(0x24282f));
        stripes(&p, rect, [(0.0, 0x199fff, 0.25), (0.25, 0x199fff, 0.125), (0.5, 0x135787, 0.125), (1.0, 0x199fff, 0.13)]);
    }
    let calm = [Color32::from_rgba_unmultiplied(0x6b, 0x73, 0x7f, 0x4d), Color32::from_rgba_unmultiplied(0x3e, 0x46, 0x50, 0x80), Color32::from_rgba_unmultiplied(0x24, 0x28, 0x2f, 0x80)];
    p.add(glass(rect, std::array::from_fn(|i| w::mix(calm[i], BOX[i], k))));
    if framed {
        let blue = [(0.0, 0x199fff, 1.0), (0.03, 0x199fff, 0.5), (0.5, 0x135787, 1.0), (1.0, 0x199fff, 0.5)];
        stripes(&p, rect.with_max_y(rect.top() + 1.0), blue);
        stripes(&p, rect.with_min_y(rect.bottom() - 1.0), blue);
        p.rect_filled(rect.with_max_x(rect.left() + 1.0), SQUARE, hex(0x199fff));
        p.rect_filled(rect.with_min_x(rect.right() - 1.0), SQUARE, rgba(0x199fff, 0.5));
    }

    let inner = rect.with_min_y(rect.top() + lead);
    let bright = w::mix(hex(0xcccccc), Color32::WHITE, k);
    let clear = |rect: Rect| p.with_clip_rect(p.clip_rect().intersect(rect));
    if small {
        glyphs::paint(ui, Rect::from_center_size(pos2(inner.left() + 36.0, inner.center().y - 2.0), Vec2::splat(46.0)), glyphs::TOOLS, hex(0x86878a));
        let at = pos2(inner.left() + 75.0, inner.top());
        s::line(&p, at + vec2(0.0, 22.0), Align::Min, &kind_name(e.kind).to_uppercase(), w::font(13.0), GREY);
        let room = inner.right() - at.x - 18.0;
        paragraph(&clear(rect), at + vec2(0.0, 39.0), room, &e.title, s::font_light(18.0), 24.0, bright, 1);
    } else {
        let pad = if major { Vec2::ZERO } else { Vec2::splat(13.0) };
        let mut left = inner.left() + 13.0;
        if let Some(url) = picture {
            let spot = Rect::from_min_size(inner.min + if major { vec2(1.0, 0.0) } else { pad - vec2(0.0, 1.0) }, image);
            let spot = if major { spot.with_max_y(inner.bottom()) } else { spot };
            w::paint_cover_or_skeleton(ui, t, spot, url, SQUARE);
            left = spot.right() + 15.0;
        }
        let room = Rect::from_min_max(pos2(left, inner.top() + 12.0), pos2(inner.right() - 18.0, inner.bottom() - 12.0));
        let p = clear(room.expand(2.0));
        let kind = kind_name(e.kind).to_uppercase();
        let kind = if major {
            s::line(&p, room.min + vec2(0.0, 10.0), Align::Min, &kind, w::font_medium(16.0), hex(0x289cff))
        } else {
            s::line(&p, room.min + vec2(0.0, 10.0), Align::Min, &kind, w::font(13.0), GREY)
        };
        if top {
            let when = format!(" - {}", day(e.time, now(), true).to_uppercase());
            s::line(&p, pos2(kind.right(), room.top() + 10.0), Align::Min, &when, w::font(12.0), GREY);
        }
        let end = paragraph(&p, room.min + vec2(0.0, 20.0), room.width(), &e.title, s::font_light(18.0), 26.0, bright, 2);
        let rows = (((room.bottom() - end - 8.0) / 19.0) as usize).clamp(1, if major { 3 } else { 6 });
        paragraph(&p, pos2(room.left(), end + 8.0), room.width(), &e.summary, w::font(13.0), 19.0, if major { hex(0x92a3b7) } else { GREY }, rows);
    }

    let show = ui.ctx().animate_bool_with_time(resp.id.with("foot"), ui.rect_contains_pointer(rect.union(foot)), 0.2);
    if show > 0.0 {
        let p = ui.painter();
        let color = LINK.gamma_multiply(show);
        let mut x = foot.right() - 8.0;
        for (icon, n) in [(icons::CHAT, e.comments), (icons::THUMBS_UP, e.votes_up)] {
            let text = s::line(p, pos2(x, foot.center().y), Align::Max, &n.to_string(), w::font(13.0), color);
            let icon = p.text(pos2(text.left() - 5.0, foot.center().y), Align2::RIGHT_CENTER, icon, w::font(14.0), color);
            x = icon.left() - 14.0;
        }
    }
    s::focus(ui, &resp, rect, 0);
    resp.clicked()
}

/// A picture that somebody shared, with its caption and who made it.
fn shared(ui: &Ui, rect: Rect, picture: f32, e: &FileEntry, who: &model::Persona) -> Response {
    let resp = spot(ui, ("shared", e.id), rect, &e.title);
    let k = over(ui, &resp, 0.2);
    let round = CornerRadius::same(6);
    let p = ui.painter();
    let shade = egui::Shadow { offset: [0, 2], blur: 12, spread: 0, color: Color32::from_black_alpha(0x60) };
    p.add(shade.as_shape(rect, round));
    let (top, foot) = rect.split_top_bottom_at_y(rect.top() + picture);
    let rounded = CornerRadius { nw: 6, ne: 6, ..CornerRadius::ZERO };
    p.rect_filled(top, rounded, Color32::BLACK);
    let url = e.preview.as_deref().or(e.image.as_deref()).filter(|u| crate::links::validate_http_url(u).is_some());
    if let Some(url) = url.filter(|_| !e.spoiler) {
        w::paint_cover(ui, top, url, rounded);
    }
    if e.spoiler {
        s::line(p, top.center(), Align::Center, t!("Spoiler"), w::font(15.0), LINK);
    }
    w::gradient_rounded(p, foot, w::mix(hex(0x3a3e45), hex(0x464b54), k), w::mix(hex(0x474b51), hex(0x545a63), k), false, CornerRadius { sw: 6, se: 6, ..CornerRadius::ZERO });
    if !e.title.trim().is_empty() {
        let mut job = egui::text::LayoutJob::simple(e.title.clone(), w::font(14.0), hex(0xdcdedf), top.width() - 16.0);
        job.wrap.max_rows = 2;
        let text = p.layout_job(job);
        let chip = Rect::from_min_max(pos2(top.left(), top.bottom() - text.size().y - 11.0), pos2(top.left() + text.size().x + 16.0, top.bottom()));
        p.rect_filled(chip, CornerRadius { ne: 3, ..CornerRadius::ZERO }, Color32::from_rgba_unmultiplied(0x2b, 0x2e, 0x34, 0xe6));
        p.galley(chip.min + vec2(8.0, 5.0), text, hex(0xdcdedf));
    }
    let avatar = Rect::from_min_size(foot.min + vec2(13.0, 12.0), Vec2::splat(31.0));
    s::avatar_in(ui, avatar, &art::avatar(who.avatar_hash.as_deref()), None);
    if !who.name.is_empty() {
        s::line(&p.with_clip_rect(p.clip_rect().intersect(foot)), pos2(avatar.right() + 12.0, avatar.center().y), Align::Min, &who.name, w::font(13.0), hex(0x8a8c90));
    }
    s::focus(ui, &resp, rect, round);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: EventKind, time: u64) -> GameEvent {
        GameEvent { gid: String::new(), title: "Patch".into(), kind, time, capsule: None, header: None, body: vec![], summary: String::new(), votes_up: 3, comments: 1 }
    }

    #[test]
    fn posts_stand_by_day_and_a_young_one_is_featured() {
        let now = 1_798_243_200;
        let events = [
            event(EventKind::SmallUpdate, now - 3600),
            event(EventKind::News, now - 86_400 * 4),
            event(EventKind::Update, now - 7200),
            event(EventKind::MajorUpdate, now - 86_400 * 40),
        ];
        assert_eq!(featured(&events, now), Some(1));
        assert_eq!(featured(&events[2..], now), None, "too old");
        let friend = [(now - 5400, Item::Entry(0)), (now - 86_400 * 40 + 60, Item::Entry(1))];
        let posts = [0, 2, 3].map(|i| (events[i].time, Item::Post(i)));
        let days: Vec<Vec<Item>> = by_day(posts.into_iter().chain(friend).collect()).into_iter().map(|d| d.1).collect();
        assert_eq!(days, [vec![Item::Post(0), Item::Entry(0), Item::Post(2)], vec![Item::Entry(1), Item::Post(3)]]);
    }

    #[test]
    fn a_small_update_is_a_low_card_in_steams_colors() {
        use crate::builtin::library::steam::game::tests::{painted, steam, texts};
        let theme = steam();
        let mut clicked = true;
        let shapes = painted(|ui| {
            ui.set_max_width(612.0);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let top = ui.cursor().top();
            clicked = post(ui, &theme, &event(EventKind::SmallUpdate, 5), false, 0);
            assert_eq!(ui.cursor().top() - top, 77.0 + FOOT);
        });
        assert!(!clicked);
        // Before them the place of the glyph, which has no loader in a test.
        let words = texts(&shapes);
        assert_eq!(words[1].0, "SMALL UPDATE / PATCH NOTES");
        assert_eq!((words[2].0.as_str(), words[2].1.x), ("Patch", 76.0));
    }
}
