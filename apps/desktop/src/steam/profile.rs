//! What the Steam interface changes on a profile: a child module of
//! `builtin::profile`, whose Steam layout has the places already. Here are the
//! light text, the two lights of a profile theme over the page, the head at
//! the right and the links at the end.

use super::*;
use crate::steam::web_style as web;
use egui::{Mesh, Response, RichText, Shape, Vec2};
use ui::steam_style::{self as s, hex};

/// The black over the page in its panels.
const VEIL: u8 = 87;

/// Large text of a profile. Any other theme gets `other` points of its normal weight.
pub(super) fn large(t: &Theme, text: impl Into<String>, size: f32, other: f32, color: Color32) -> RichText {
    if ui::steam(t) { RichText::new(text).font(s::font_light(size)).color(color) } else { w::text(text, other, color) }
}

/// The number beside the name of a list.
pub(super) fn number(t: &Theme, n: u32) -> RichText {
    if ui::steam(t) { large(t, web::count(n.into()), 24.0, 24.0, hex(0x9b9b9b)) } else { w::text(n.to_string(), 22.0, t.text_dim) }
}

/// The color of a state and the darker one inside the edge of a picture. Any other theme has its own.
pub(super) fn status_colors(t: &Theme, status: &str) -> Option<[Color32; 2]> {
    ui::steam(t).then(|| match status {
        "in-game" => [hex(0x90ba3c), hex(0x60792d)],
        "online" => [hex(0x57cbde), hex(0x3f7085)],
        _ => [hex(0x898989), hex(0x4c4c4c)],
    })
}

/// A friend on the profile, 48 from one to the next: picture, name and state, and the level.
pub(super) fn friend(ui: &mut Ui, t: &Theme, ctx: &mut Ctx, f: &model::PageFriend) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0 - ui.spacing().item_spacing.y), Sense::hover());
    let row = row.with_max_y(row.top() + 40.0);
    let resp = web::spot(ui, ("friend", f.steam_id), row, &f.name);
    let [color, dark] = status_colors(t, &f.status).unwrap_or_default();
    let picture = Rect::from_min_size(row.min + vec2(4.0, 0.0), Vec2::splat(36.0));
    ui.painter().rect_filled(picture, CornerRadius::ZERO, color.gamma_multiply(0.7));
    ui.painter().rect_filled(picture.shrink(1.0), CornerRadius::ZERO, dark);
    match &f.avatar {
        Some(url) => w::image_or_skeleton(ui, t, picture.shrink(2.0), url, CornerRadius::ZERO),
        None => w::placeholder(ui, t, picture.shrink(2.0), "", CornerRadius::ZERO),
    }
    let left = picture.right() + 7.0;
    let color = w::mix(color, Color32::WHITE, 0.5 * web::over(ui, &resp));
    for (i, text) in std::iter::once(&f.name).chain(f.lines.iter().take(2)).enumerate() {
        let text = web::cut(ui.painter(), text, w::font(11.0), color, row.right() - 40.0 - left);
        s::galley(ui.painter(), pos2(left, row.top() + 6.0 + 13.0 * i as f32), Align::Min, text, color);
    }
    if f.level > 0 {
        let badge = Rect::from_center_size(pos2(row.right() - 20.0, row.top() + 20.0), Vec2::splat(38.0));
        level_badge(&mut ui.new_child(egui::UiBuilder::new().max_rect(badge)), t, f.level);
    }
    if resp.clicked() {
        ctx.navigate("profile", Some(f.steam_id.to_string()));
    }
}

/// The theme of a profile without one of its own.
pub(super) fn theme_or_default(t: &Theme, theme: Option<themes::SteamTheme>) -> Option<themes::SteamTheme> {
    if ui::steam(t) { theme.or_else(|| themes::get("Default")) } else { theme }
}

/// The panels: black over the page, which shows through.
pub(super) fn panel_look(t: &Theme) -> Option<(Color32, Stroke, CornerRadius)> {
    ui::steam(t).then(|| (Color32::from_black_alpha(VEIL), Stroke::NONE, CornerRadius::same(3)))
}

fn over(base: Color32, top: Color32) -> Color32 {
    let k = 1.0 - top.a() as f32 / 255.0;
    let mix = |a: u8, b: u8| (a as f32 * k + b as f32).round().min(255.0) as u8;
    Color32::from_rgb(mix(base.r(), top.r()), mix(base.g(), top.g()), mix(base.b(), top.b()))
}

/// The color of the page of a theme at `x` and `y` points from its corner:
/// a light from each side that begins under the head and changes towards the end.
fn light(theme: &themes::SteamTheme, size: Vec2, x: f32, y: f32) -> Color32 {
    let base = over(Color32::BLACK, theme.background);
    let begins = ((y - 98.0) / 140.0).clamp(0.0, 1.0);
    let down = ((y - 238.0) / (size.y - 238.0).max(1.0)).clamp(0.0, 1.0);
    let left = w::mix(theme.left, theme.background_left, down).gamma_multiply(begins * (1.0 - x / (0.62 * size.x)).max(0.0));
    let right = w::mix(theme.right, theme.background_right, down).gamma_multiply(begins * (1.0 - (size.x - x) / (0.5 * size.x)).max(0.0));
    over(over(base, left), right)
}

/// The column of the page behind head and panels.
pub(super) fn column(t: &Theme, theme: &themes::SteamTheme, rect: Rect) -> Shape {
    if !ui::steam(t) {
        return Shape::rect_filled(rect, CornerRadius::ZERO, theme.column_fill());
    }
    // Finer where the lights begin than in the long rest of the page.
    let rows: Vec<f32> = (0..=10).map(|i| 98.0 + 14.0 * i as f32).chain((1..=24).map(|i| 238.0 + (rect.height() - 238.0).max(1.0) * i as f32 / 24.0)).collect();
    let mut mesh = Mesh::default();
    const COLUMNS: u32 = 24;
    for y in std::iter::once(0.0).chain(rows.iter().copied()) {
        for i in 0..=COLUMNS {
            let x = rect.width() * i as f32 / COLUMNS as f32;
            mesh.colored_vertex(rect.min + vec2(x, y.min(rect.height())), light(theme, rect.size(), x, y));
        }
    }
    for j in 0..rows.len() as u32 {
        for i in 0..COLUMNS {
            let a = j * (COLUMNS + 1) + i;
            let b = a + COLUMNS + 1;
            mesh.add_triangle(a, a + 1, b);
            mesh.add_triangle(b, a + 1, b + 1);
        }
    }
    Shape::mesh(mesh)
}

/// The links at the end of the page.
pub(super) fn end(ui: &mut Ui, t: &Theme) {
    if ui::steam(t) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // One point more than the window holds, so that the scroll bar stays and with it the middle.
        let room = ui.clip_rect().height() - 281.0 - (ui.cursor().top() - ui.max_rect().top());
        ui.add_space(room.max(60.0));
        web::footer(ui, None);
    }
}

/// The level in its ring of 32 points, from 100 on in a hexagon.
/// shortcut: Steam has another shape for every hundred; they are its pictures.
pub(super) fn level(ui: &Ui, center: egui::Pos2, level: u32, color: Color32) {
    let p = ui.painter();
    let edge = Stroke::new(2.0, color);
    if level < 100 {
        p.circle_stroke(center, 15.0, edge);
    } else {
        let corner = |i: i32| center + 16.0 * Vec2::angled(std::f32::consts::FRAC_PI_3 * i as f32 + std::f32::consts::FRAC_PI_6);
        p.add(Shape::closed_line((0..6).map(corner).collect(), edge));
    }
    s::line(p, center, Align::Center, &level.to_string(), s::font_light(if level < 1000 { 16.0 } else { 13.0 }), hex(0xe5e5e5));
}

/// A button in the color of the profile's theme.
fn button(ui: &mut Ui, label: &str, theme: Option<themes::SteamTheme>) -> Response {
    let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), Color32::PLACEHOLDER);
    let (rect, _) = ui.allocate_exact_size(vec2((text.size().x + 22.0).round(), 32.0), Sense::hover());
    let resp = web::spot(ui, label, rect, label);
    let k = web::over(ui, &resp);
    let fill = theme.map_or(web::TINT, |t| over(Color32::BLACK, t.button));
    ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(fill, Color32::WHITE, 0.12 * k));
    s::galley(ui.painter(), rect.center(), Align::Center, text, w::mix(hex(0xe6e6e6), Color32::WHITE, k));
    resp
}

/// A group of the profile: the first one large, the others small. A click opens its page.
pub(super) fn group(ui: &mut Ui, t: &Theme, ctx: &mut Ctx, group: &model::PageGroup, first: bool) {
    let (size, step, text) = if first { (64.0, 80.0, 80.0) } else { (32.0, 37.0, 42.0) };
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), step - ui.spacing().item_spacing.y), Sense::hover());
    let row = row.with_max_y(row.top() + size);
    let resp = web::spot(ui, &group.name, row, &group.name);
    let picture = row.with_max_x(row.left() + size);
    match &group.avatar {
        Some(url) => w::image_or_skeleton(ui, t, picture, url, CornerRadius::ZERO),
        None => w::placeholder(ui, t, picture, "", CornerRadius::ZERO),
    }
    let k = web::over(ui, &resp);
    let y = if first { 19.5 } else { 10.5 };
    for (y, text_, color) in [(y, &group.name, w::mix(hex(0xebebeb), web::LINK, k)), (y + 19.0, &group.members, hex(0x898989))] {
        let line = web::cut(ui.painter(), text_, w::font(13.0), color, row.width() - text);
        s::galley(ui.painter(), row.min + vec2(text, y), Align::Min, line, color);
    }
    if resp.clicked() && !group.url.is_empty() {
        showcases::follow(ctx, Some(group.url.clone()));
    }
}

/// The pages around `page` (from 0) as Steam names them: the first six, or
/// two at each side, with `None` for a gap.
fn pages(page: u32, count: u32) -> Vec<Option<u32>> {
    let (from, to) = if page < 4 { (0, 6) } else { (page - 2, page + 3) };
    let mut out: Vec<Option<u32>> = Vec::new();
    if from > 0 {
        out.push(Some(0));
        out.push(None);
    }
    out.extend((from..to.min(count)).map(Some));
    if to + 1 < count {
        out.push(None);
    }
    if to < count {
        out.push(Some(count - 1));
    }
    out
}

/// The pages of the comments: over them in large light type, after them smaller and closer.
#[derive(Clone, Copy)]
struct Pager {
    small: bool,
    page: u32,
    count: u32,
}

impl Pager {
    const TURN: Vec2 = Vec2::new(41.0, 16.0);

    /// Type of the numbers, from the arrows to them and from one to the next.
    fn form(self) -> (egui::FontId, f32, f32) {
        if self.small { (w::font(14.0), 12.0, 5.0) } else { (s::font_light(16.0), 16.0, 6.0) }
    }

    fn numbers(self, ui: &Ui) -> Vec<(Option<u32>, String, f32)> {
        let font = self.form().0;
        let text = |p: Option<u32>| p.map_or("…".to_owned(), |p| (p + 1).to_string());
        let wide = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE).size().x;
        pages(self.page, self.count).into_iter().map(|p| (p, text(p), wide(&text(p)))).collect()
    }

    fn width(self, ui: &Ui) -> f32 {
        let (_, gap, step) = self.form();
        2.0 * (Self::TURN.x + gap) - step + self.numbers(ui).iter().map(|n| n.2 + step).sum::<f32>()
    }

    /// Paint them from `left`, the middle of their left edge. Returns the page that was clicked.
    fn show(self, ui: &Ui, id: &str, left: egui::Pos2) -> Option<u32> {
        let (font, gap, step) = self.form();
        let mut to = None;
        let turn = |x: f32, label: &str, open: bool| {
            let rect = Rect::from_min_size(pos2(x, left.y - 8.0), Self::TURN);
            let resp = web::spot(ui, (id, label), rect, if label == "<" { t!("Previous") } else { t!("Next") });
            let alpha = if open { 38 + (40.0 * web::over(ui, &resp)) as u8 } else { 10 };
            ui.painter().rect_filled(rect, CornerRadius::same(2), Color32::from_white_alpha(alpha));
            s::line(ui.painter(), rect.center(), Align::Center, label, w::font(13.0), if open { Color32::WHITE } else { hex(0x6a6a6a) });
            open && resp.clicked()
        };
        if turn(left.x, "<", self.page > 0) {
            to = Some(self.page - 1);
        }
        let mut x = left.x + Self::TURN.x + gap;
        for (page, text, wide) in self.numbers(ui) {
            let color = if page == Some(self.page) || page.is_none() { hex(0x9b9b9b) } else { Color32::WHITE };
            s::line(ui.painter(), pos2(x, left.y), Align::Min, &text, font.clone(), color);
            if let Some(p) = page.filter(|p| *p != self.page) {
                let area = Rect::from_min_max(pos2(x - 3.0, left.y - 11.0), pos2(x + wide + 3.0, left.y + 11.0));
                if web::spot(ui, (id, p), area, &text).clicked() {
                    to = Some(p);
                }
            }
            x += wide + step;
        }
        if turn(x - step + gap, ">", self.page + 1 < self.count) {
            to = Some(self.page + 1);
        }
        to
    }
}

impl Profile {
    /// The comments: how many there are and their pages, the field, then each
    /// with its author.
    pub(super) fn steam_comments(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: SteamId, mine: bool, wall: model::ProfileWall) {
        let data = ctx.state.comments.get(&id).cloned();
        let total = data.as_ref().and_then(|d| d.as_ref().ok()).map_or(0, |d| d.total);
        let per = model::COMMENTS_PER_PAGE;
        let count = total.div_ceil(per).max(1);
        let page = (self.comment_start.get(&id).copied().unwrap_or(0) / per).min(count - 1);
        let mut to = None;
        panel(ui, t, |ui| {
            let spacing = std::mem::take(&mut ui.spacing_mut().item_spacing);
            section_title(ui, t, "");
            // `section_title` leaves its bar over the 40 points before the cursor.
            let bar = Rect::from_min_max(pos2(ui.max_rect().left(), ui.cursor().top() - PANEL_PAD - 40.0), pos2(ui.max_rect().right(), ui.cursor().top() - PANEL_PAD));
            let title = if total > 0 { t!("View all {n} comments", n = web::count(total.into())) } else { t!("Comments").to_owned() };
            s::line(ui.painter(), bar.left_center(), Align::Min, &title, w::font(12.0), Color32::WHITE);
            if count > 1 {
                let pager = Pager { small: false, page, count };
                to = pager.show(ui, "comments-top", bar.right_center() - vec2(pager.width(ui), 0.0));
            }
            let comments = match data {
                None => return w::loading(ui, t, t!("Loading…")),
                Some(Err(e)) => {
                    let why = if e.to_lowercase().contains("private") { t!("This profile's comments are private.").to_owned() } else { t!("Comments aren't available on this profile: {reason}", reason = i18n::tr_dyn(&e)) };
                    return web::paragraph(ui, &why, w::font(13.0), 18.0, hex(0x898989), 0);
                }
                Some(Ok(comments)) => comments,
            };
            if wall != model::ProfileWall::ReadOnly {
                self.steam_composer(ui, ctx, id);
            }
            for comment in comments.items.iter().take(per as usize) {
                ui.add_space(18.0);
                let top = ui.cursor().min;
                let picture = Rect::from_min_size(top + vec2(1.0, 0.0), Vec2::splat(36.0));
                let who = web::spot(ui, ("author", comment.id), picture, &comment.name);
                match &comment.avatar {
                    Some(url) => w::image_or_skeleton(ui, t, picture, url, CornerRadius::ZERO),
                    None => w::placeholder(ui, t, picture, "", CornerRadius::ZERO),
                }
                let x = top.x + 53.0;
                let name = web::link_at(ui, ("name", comment.id), pos2(x, top.y + 8.0), &comment.name, w::font(14.0), hex(0xebebeb));
                if who.clicked() || name.clicked() {
                    ctx.navigate("profile", Some(comment.author.to_string()));
                }
                if comment.time > 0 {
                    s::line(ui.painter(), pos2(x, top.y + 27.0), Align::Min, &ui::date_time(comment.time), w::font(13.0), hex(0x898989));
                }
                // Steam lets you delete any comment on your profile, and your own anywhere.
                if mine || comment.author == ctx.state.steam_id {
                    let cross = Rect::from_center_size(pos2(ui.max_rect().right() - 10.0, top.y + 9.0), Vec2::splat(18.0));
                    let resp = web::spot(ui, ("delete", comment.id), cross, t!("Delete comment"));
                    crate::steam::glyphs::paint(ui, cross.shrink(3.0), crate::steam::glyphs::CLOSE, w::mix(hex(0x6a6a6a), Color32::WHITE, web::over(ui, &resp)));
                    if resp.on_hover_text(t!("Delete comment")).clicked() {
                        ctx.send(Command::DeleteComment { steam_id: id, comment_id: comment.id });
                    }
                }
                let body = Rect::from_min_max(pos2(x, top.y + 36.0), pos2(ui.max_rect().right() - 24.0, f32::INFINITY));
                let mut text = ui.new_child(egui::UiBuilder::new().max_rect(body.with_max_y(top.y + 4000.0)).layout(Layout::top_down(Align::Min)));
                // A line of text is as high as its type, not as a button.
                text.spacing_mut().interact_size.y = 18.0;
                let url = ui::steam_text::show(&mut text, t, comment.html.trim(), ui::steam_text::Mode::Markup, 13.0, hex(0xebebeb));
                showcases::follow(ctx, url);
                let bottom = text.min_rect().bottom().max(picture.bottom());
                ui.add_space(bottom - top.y + 7.0);
            }
            if comments.items.is_empty() {
                ui.add_space(18.0);
                web::paragraph(ui, t!("No comments yet."), w::font(13.0), 18.0, hex(0x898989), 0);
            }
            if count > 1 {
                ui.add_space(12.0);
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
                ui.painter().hline(row.x_range(), row.top() + 0.5, Stroke::new(1.0, Color32::from_white_alpha(28)));
                let pager = Pager { small: true, page, count };
                let left = pos2(row.center().x - pager.width(ui) / 2.0, row.top() + 27.0);
                to = to.or(pager.show(ui, "comments-end", left));
            }
            ui.spacing_mut().item_spacing = spacing;
        });
        if let Some(page) = to {
            self.comment_start.insert(id, page * per);
            ctx.send(Command::LoadComments { steam_id: id, start: page * per });
        }
    }

    /// The field for a new comment, with the button once something is written.
    fn steam_composer(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: SteamId) {
        let written = !self.comment_draft.trim().is_empty();
        let ground = ui.painter().add(Shape::Noop);
        let top = ui.cursor().min;
        let me = ctx.state.persona(ctx.state.steam_id);
        s::avatar_in(ui, Rect::from_min_size(top + vec2(8.0, 8.0), Vec2::splat(36.0)), &art::avatar(me.avatar_hash.as_deref()), None);
        let field = Rect::from_min_size(top + vec2(52.0, 8.0), vec2(ui.available_width() - 60.0, if written { 76.0 } else { 38.0 }));
        ui.painter().rect_filled(field, CornerRadius::same(3), Color32::from_white_alpha(24));
        ui.painter().rect_stroke(field, CornerRadius::same(3), Stroke::new(1.0, Color32::from_white_alpha(40)), egui::StrokeKind::Inside);
        let hint = RichText::new(t!("Add a comment|steam")).font(w::font(13.0)).italics();
        let edit = egui::TextEdit::multiline(&mut self.comment_draft).hint_text(hint).font(w::font(13.0)).text_color(Color32::WHITE).char_limit(1000);
        let edit = edit.frame(egui::Frame::NONE).desired_rows(1).desired_width(field.width() - 18.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field.shrink2(vec2(9.0, 7.0))));
        child.set_clip_rect(field.intersect(ui.clip_rect()));
        child.visuals_mut().weak_text_color = Some(hex(0x9b9b9b));
        egui::ScrollArea::vertical().id_salt("steam-comment").auto_shrink([false, false]).show(&mut child, |ui| ui.add(edit).with_edit_menu());
        let mut bottom = field.bottom() + 14.0;
        if written {
            let label = t!("Post Comment|steam");
            let wide = web::button_width(ui, label, web::Look::Tint);
            let post = Rect::from_min_size(pos2(field.right() - wide, field.bottom() + 8.0), vec2(wide, 32.0));
            if web::button_at(ui, "post", post, label, web::Look::Tint).clicked() {
                ctx.send(Command::PostComment { steam_id: id, text: self.comment_draft.trim().to_owned() });
            }
            bottom = post.bottom() + 8.0;
        }
        let rect = Rect::from_min_max(top, pos2(ui.max_rect().right(), bottom));
        ui.painter().set(ground, Shape::rect_filled(rect, CornerRadius::same(3), Color32::from_black_alpha(45)));
        ui.allocate_rect(rect, Sense::hover());
        ui.add_space(8.0);
    }

    /// Level, the badge to show and what can be done, at the right of the head.
    pub(super) fn steam_head_side(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: SteamId, mine: bool, page: Option<&model::ProfilePage>) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let theme = profile_theme(ui);
        let wide = ui.available_width();
        let (row, _) = ui.allocate_exact_size(vec2(wide, 59.0), Sense::hover());
        let level = page.and_then(|p| p.level).or(if mine { ctx.state.level } else { None });
        if let Some(level) = level {
            let text = ui.painter().layout_no_wrap(t!("Level").to_owned(), s::font_light(24.0), Color32::WHITE);
            let at = row.min + vec2(0.0, 26.0);
            let words = s::galley(ui.painter(), at, Align::Min, text, Color32::WHITE);
            let badge = Rect::from_center_size(pos2(words.right() + 25.0, at.y + 2.0), vec2(38.0, 38.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(badge));
            level_badge(&mut child, t, level);
            let area = Rect::from_min_max(pos2(row.left(), at.y - 18.0), pos2(badge.right(), at.y + 20.0));
            if web::spot(ui, "level", area, t!("Level")).clicked() {
                ctx.navigate("profile", Some(format!("{id}/{}", Section::Badges.slug())));
            }
        }
        if let Some(b) = page.and_then(|p| p.featured_badge.as_ref()) {
            let (rect, _) = ui.allocate_exact_size(vec2(wide, 70.0), Sense::hover());
            let resp = web::spot(ui, "badge", rect, &b.name);
            ui.painter().rect_filled(rect, CornerRadius::same(3), Color32::from_black_alpha(if resp.hovered() { 100 } else { 77 }));
            let icon = Rect::from_min_size(rect.min + vec2(8.0, 8.0), Vec2::splat(54.0));
            if !w::paint_contain(ui, icon, &b.icon, Align2::CENTER_CENTER) {
                w::skeleton(ui, t, icon, CornerRadius::same(4));
            }
            let room = rect.right() - icon.right() - 20.0;
            for (y, text) in [(26.0, &b.name), (43.0, &b.detail)] {
                s::galley(ui.painter(), pos2(icon.right() + 8.0, rect.top() + y), Align::Min, web::cut(ui.painter(), text, w::font(12.0), hex(0xebebeb), room), hex(0xebebeb));
            }
            if resp.clicked() {
                open_badge(ctx, id, &model::Badge { title: b.name.clone(), icon: Some(b.icon.clone()), detail: b.detail.clone(), url: b.url.clone(), ..Default::default() });
            }
            ui.add_space(13.0);
        } else if mine && page.is_some() {
            web::paragraph(ui, t!("You can feature one of your Badges here."), w::font(12.0), 16.0, hex(0x898989), 0);
            if web::link(ui, t!("Select one from your edit profile page."), w::font(12.0), hex(0xebebeb)).clicked() {
                ctx.navigate("profile", Some("edit/badge".into()));
            }
            ui.add_space(13.0);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            if mine {
                if button(ui, t!("Edit Profile"), theme).clicked() {
                    ctx.navigate("profile", Some("edit".into()));
                }
            } else {
                if button(ui, t!("Message|steam"), theme).clicked() {
                    ctx.act(extensions::Action::OpenChat(id));
                }
                if button(ui, t!("View on Steam"), theme).clicked() {
                    crate::links::open_http(&format!("https://steamcommunity.com/profiles/{id}"));
                }
            }
            // The third button of another profile gets a row of its own.
            if !mine {
                ui.end_row();
            }
            if button(ui, t!("Copy SteamID"), theme).clicked() {
                ui.ctx().copy_text(id.to_string());
                ctx.toast(t!("SteamID copied"));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pager_names_the_pages_near_the_current_one() {
        assert_eq!(pages(0, 3), [Some(0), Some(1), Some(2)]);
        // 1 2 3 4 5 6 … 8, as Steam shows the first of eight.
        assert_eq!(pages(0, 8), [Some(0), Some(1), Some(2), Some(3), Some(4), Some(5), None, Some(7)]);
        assert_eq!(pages(5, 9), [Some(0), None, Some(3), Some(4), Some(5), Some(6), Some(7), Some(8)]);
    }

    #[test]
    fn a_theme_lights_the_page_from_both_sides() {
        let theme = themes::get("Cosmic").expect("a theme of Steam");
        let size = vec2(976.0, 2440.0);
        let near = |a: Color32, b: u32| a.to_array().iter().zip(hex(b).to_array()).all(|(a, b)| a.abs_diff(b) <= 5);
        // Read off a picture of the Steam client, a profile with this theme.
        for (x, y, color) in [(6.0, 40.0, 0x2b0c21), (971.0, 238.0, 0x6b1d4c), (971.0, 1008.0, 0x53183e), (6.0, 238.0, 0x254632)] {
            let got = light(&theme, size, x, y);
            assert!(near(got, color), "{x} {y}: {got:?}");
        }
    }

    #[test]
    fn the_pages_stand_in_the_middle_whatever_their_number() {
        for count in [3, 8, 40] {
            let pager = Pager { small: true, page: 0, count };
            let mut wide = 0.0;
            let found = web::painted(|ui| {
                wide = pager.width(ui);
                pager.show(ui, "pages", pos2(477.0 - wide / 2.0, 100.0));
            });
            // The two arrows are the only rectangles of this size.
            let arrows: Vec<Rect> = found.iter().filter(|f| f.0.size() == Pager::TURN).map(|f| f.0).collect();
            assert_eq!(arrows.len(), 2, "{count}");
            assert!((arrows[0].left() + arrows[1].right() - 2.0 * 477.0).abs() < 1.0, "{count}: {arrows:?}");
        }
    }

    /// Account 1 looks at the profile of account 2.
    struct Bench {
        egui: egui::Context,
        theme: Theme,
        profile: Profile,
        state: client::State,
    }

    impl Bench {
        fn new() -> Self {
            let egui = egui::Context::default();
            egui_extras::install_image_loaders(&egui);
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
            theme.apply(&egui);
            let mut still = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(1920, 1200, image::Rgba([10, 200, 120, 255])).write_to(&mut still, image::ImageFormat::Png).unwrap();
            egui.include_bytes("bytes://still.png", still.into_inner());
            let mut state = client::State { steam_id: 1, ..Default::default() };
            state.profiles.insert(2, model::ProfileInfo { steam_id: 2, background: Some("bytes://still.png".into()), ..Default::default() });
            state.comments.insert(2, Ok(model::Comments { items: vec![model::Comment { id: 5, author: 3, name: "Nova".into(), avatar: None, time: 0, html: "+rep".into() }], total: 1 }));
            Self { egui, theme, profile: Profile { viewing: Some(2), ..Default::default() }, state }
        }

        /// The page: where its pictures are, with their textures, and its texts.
        fn draw(&mut self) -> (Vec<(Rect, egui::TextureId)>, Vec<(String, Rect)>) {
            self.frame(vec![])
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> (Vec<(Rect, egui::TextureId)>, Vec<(String, Rect)>) {
            let client = client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0);
            let (local, mut registry, mut actions) = (local::LocalState::default(), extensions::Registry::default(), Vec::new());
            let mut ctx = Ctx::new(&self.state, &local, &self.theme, 1.0, &client, &mut registry, &mut actions);
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1268.0, 1200.0))), events, ..Default::default() };
            let mut out = self.egui.run_ui(input, |ui| self.profile.page("profile", ui, &mut ctx));
            out.textures_delta.clear();
            let picture = |s: &egui::epaint::ClippedShape| match &s.shape {
                Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => Some((m.calc_bounds(), m.texture_id)),
                Shape::Rect(r) => r.brush.as_ref().map(|b| (r.rect, b.fill_texture_id)),
                _ => None,
            };
            (out.shapes.iter().filter_map(picture).collect(), crate::steam::settings_window::texts(&out.shapes))
        }
    }

    #[test]
    fn a_film_plays_over_the_still_background() {
        let mut bench = Bench::new();
        let large = |pictures: Vec<(Rect, egui::TextureId)>| -> Vec<(Rect, egui::TextureId)> { pictures.into_iter().filter(|p| p.0.width() > 1000.0).collect() };
        // The picture is decoded beside the first frames.
        let still = (0..500).find_map(|_| large(bench.draw().0).first().copied().or_else(|| { std::thread::sleep(std::time::Duration::from_millis(5)); None })).expect("the still picture");
        assert_eq!(still.0.size(), vec2(1920.0, 1200.0));
        // Its film has no picture yet, or there is no program to decode it.
        bench.state.profiles.get_mut(&2).unwrap().background_video = Some("https://example.com/film.mp4".into());
        assert_eq!(large(bench.draw().0), [still]);
        let film = bench.egui.load_texture("film", egui::ColorImage::filled([192, 108], Color32::RED), Default::default());
        backdrop::tests::SHOWN.with_borrow_mut(|s| s.insert("https://example.com/film.mp4".into(), (film.id(), vec2(1920.0, 1080.0))));
        // From the same corner and as wide, with its own height.
        assert_eq!(large(bench.draw().0), [still, (Rect::from_min_size(still.0.min, vec2(1920.0, 1080.0)), film.id())]);

        // Scrolled out of sight it plays no more.
        let game = |app_id| model::RecentGame { app_id, name: "Game".into(), ..Default::default() };
        bench.state.profile_pages.insert(2, Ok(model::ProfilePage { recent: (1..=30).map(game).collect(), ..Default::default() }));
        let film_at = |bench: &mut Bench, dy: f32| {
            let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, dy), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() };
            bench.frame(vec![egui::Event::PointerMoved(pos2(600.0, 600.0)), wheel]);
            let pictures = (0..60).map(|_| bench.draw().0).last().unwrap();
            pictures.iter().find(|p| p.1 == film.id()).map(|p| p.0.top())
        };
        bench.draw();
        assert_eq!(film_at(&mut bench, -500.0), Some(still.0.top() - 500.0));
        assert_eq!(film_at(&mut bench, -1000.0), None);
        assert_eq!(film_at(&mut bench, 2000.0), Some(still.0.top()));
    }

    #[test]
    fn the_links_stand_under_the_last_game_on_a_short_page() {
        let mut bench = Bench::new();
        let game = |app_id, name: &str| model::RecentGame { app_id, name: name.into(), details: vec!["61.4 h".into()], ..Default::default() };
        bench.state.profile_pages.insert(2, Ok(model::ProfilePage { recent: vec![game(620, "Portal 2")], ..Default::default() }));
        bench.draw();
        let texts = bench.draw().1;
        let top = |text: &str| texts.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {texts:?}")).1.top();
        assert!((60.0..130.0).contains(&(top("Wishlist") - top("Portal 2"))), "{} {}", top("Portal 2"), top("Wishlist"));
        assert!(top("Nova") - top("Wishlist") < 200.0, "the comments follow");
    }

    #[test]
    fn the_field_for_a_comment_stands_where_steam_takes_one() {
        use model::ProfileWall::*;
        for (wall, field, comments) in [(None, true, true), (Some(Unknown), true, true), (Some(Open), true, true), (Some(ReadOnly), false, true), (Some(Closed), false, false)] {
            for (steam, own_layout) in [(true, false), (false, false), (false, true)] {
                let mut bench = Bench::new();
                if !steam {
                    bench.theme.widget_style = Default::default();
                    bench.profile.flags.lock().unwrap().steam_profile_ui = !own_layout;
                }
                if let Some(wall) = wall {
                    bench.state.profile_pages.insert(2, Ok(model::ProfilePage { wall, ..Default::default() }));
                }
                bench.draw();
                let texts = bench.draw().1;
                let has = |text: &str| texts.iter().any(|t| t.0 == text);
                assert_eq!((has("Add a comment") || has("Add a comment…"), has("Nova")), (field, comments), "{wall:?} {steam} {own_layout} {texts:?}");
            }
        }
    }

    #[test]
    fn friends_stand_48_apart_with_a_picture_of_36() {
        let t = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        let client = client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0);
        let (state, local, mut registry, mut actions) = (client::State::default(), local::LocalState::default(), extensions::Registry::default(), Vec::new());
        let mut ctx = Ctx::new(&state, &local, &t, 1.0, &client, &mut registry, &mut actions);
        let friends = [("in-game", 1), ("offline", 2)].map(|(status, id)| model::PageFriend { steam_id: id, name: "Name".into(), status: status.into(), ..Default::default() });
        let found = web::painted(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            friends.iter().for_each(|f| friend(ui, &t, &mut ctx, f));
        });
        let pictures: Vec<Rect> = found.iter().filter(|f| f.0.size() == Vec2::splat(36.0)).map(|f| f.0).collect();
        assert_eq!(pictures.iter().map(|r| r.min).collect::<Vec<_>>(), [pos2(4.0, 0.0), pos2(4.0, 48.0)]);
    }
}
