//! The cover of a game as the library's shelves and grids show it: the
//! portrait one, the wide one at the start of a shelf, and the card that comes
//! up beside them. These functions paint and report clicks; what a click does
//! is up to the page.

use super::glyphs;
use egui::epaint::Shadow;
use egui::load::SizedTexture;
use egui::{Align, Color32, CornerRadius, Mesh, Painter, Pos2, Rect, RectAlign, Response, Role, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};
use i18n::t;
use model::{AppId, art};
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

const SQUARE: CornerRadius = CornerRadius::ZERO;

/// The sizes of the library. Steam goes by the room beside its column.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub fn of(page: Vec2) -> Self {
        if page.x <= 884.0 || page.y <= 600.0 {
            Self::Small
        } else if page.x >= 1500.0 {
            Self::Large
        } else {
            Self::Medium
        }
    }

    /// A cover in a grid.
    pub fn cover(self) -> Vec2 {
        match self {
            Self::Small => vec2(110.0, 165.0),
            Self::Medium => vec2(154.0, 231.0),
            Self::Large => vec2(220.0, 330.0),
        }
    }

    /// A cover in a shelf of one row, which does not grow as far.
    pub fn row(self) -> Vec2 {
        self.cover().min(vec2(175.0, 262.5))
    }

    /// The wide cover at the start of such a shelf.
    pub fn wide(self) -> Vec2 {
        vec2((self.row().x * 2.108).round(), self.row().y)
    }

    /// The part of the wide cover with the button and the play time.
    fn foot(self) -> f32 {
        match self {
            Self::Small => 57.0,
            Self::Medium => 76.0,
            Self::Large => 90.0,
        }
    }
}

/// What a cover shows.
#[derive(Default)]
pub struct Cover<'a> {
    pub id: AppId,
    pub name: &'a str,
    /// The portrait picture.
    pub picture: &'a str,
    /// The word on the mark at the top, if there is one.
    pub mark: Option<&'a str>,
    /// The glyph of a game that is not installed, and what a click on it does.
    pub get: Option<&'a str>,
    /// Avatars of the friends who play it, and the color of each one's state.
    pub friends: &'a [(String, Color32)],
    /// Copies in the family, shown from two on.
    pub copies: usize,
    /// What the games are sorted by, under the cover. A score has a color.
    pub note: Option<(String, Option<Color32>)>,
    /// How far its download is, 0 to 1.
    pub progress: Option<f32>,
}

/// What happened to a cover.
pub struct Shown {
    pub resp: Response,
    /// Its own button was clicked: the glyph of a game that is not installed,
    /// or the big button of the wide cover.
    pub button: bool,
}

// ---------- pictures that are not flat ----------

/// Where a point goes when its picture is turned around the origin, by `turn`
/// degrees around the x, y and z axis one after the other, and seen from `far`
/// points away. `near` brings the picture that much closer before the turn.
pub fn turned(p: Vec2, turn: [f32; 3], near: f32, far: f32) -> Vec2 {
    let [(sx, cx), (sy, cy), (sz, cz)] = turn.map(|a| a.to_radians().sin_cos());
    let (x, y, z) = (p.x, p.y * cx - near * sx, p.y * sx + near * cx);
    let (x, z) = (x * cy + z * sy, z * cy - x * sy);
    vec2(x * cz - y * sz, x * sz + y * cz) * (far / (far - z))
}

/// `texture` over `rect`, cut like a cover, with every point of `rect` moved by
/// `at` and tinted by `tint`. The picture is cut in `cells` columns and rows.
pub fn bent(texture: SizedTexture, uv: Rect, rect: Rect, cells: [u32; 2], at: impl Fn(Pos2) -> Pos2, tint: impl Fn(Pos2) -> Color32) -> Mesh {
    let mut mesh = Mesh::with_texture(texture.id);
    let [columns, rows] = cells;
    for j in 0..=rows {
        for i in 0..=columns {
            let k = vec2(i as f32 / columns as f32, j as f32 / rows as f32);
            let pos = at(rect.lerp_inside(k));
            mesh.vertices.push(egui::epaint::Vertex { pos, uv: uv.lerp_inside(k), color: tint(pos) });
        }
    }
    for j in 0..rows {
        for i in 0..columns {
            let a = j * (columns + 1) + i;
            let b = a + columns + 1;
            mesh.add_triangle(a, a + 1, b);
            mesh.add_triangle(b, a + 1, b + 1);
        }
    }
    mesh
}

/// A cover under the pointer: it comes closer and its top leans back.
#[derive(Clone, Copy)]
struct Lean {
    center: Pos2,
    /// 0 at rest, 1 when it is there.
    k: f32,
}

impl Lean {
    fn at(self, p: Pos2) -> Pos2 {
        self.center + turned(p - self.center, [3.0 * self.k, 0.0, 0.0], 15.0 * self.k, 300.0)
    }

    fn rect(self, r: Rect) -> Rect {
        Rect::from_points(&[self.at(r.left_top()), self.at(r.right_top()), self.at(r.left_bottom()), self.at(r.right_bottom())])
    }

    fn fill(self, p: &Painter, r: Rect, color: Color32) {
        let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|c| self.at(c));
        p.add(Shape::convex_polygon(corners.to_vec(), color, Stroke::NONE));
    }
}

/// `color` for each point of a mesh over `rect`, for round gradients.
fn shaded(p: &Painter, rect: Rect, at: impl Fn(Pos2) -> Pos2, color: impl Fn(Pos2) -> Color32) {
    const N: u32 = 12;
    let mut mesh = Mesh::default();
    for j in 0..=N {
        for i in 0..=N {
            let q = rect.lerp_inside(vec2(i as f32, j as f32) / N as f32);
            mesh.colored_vertex(at(q), color(q));
        }
    }
    for j in 0..N {
        for i in 0..N {
            let a = j * (N + 1) + i;
            let b = a + N + 1;
            mesh.add_triangle(a, a + 1, b);
            mesh.add_triangle(b, a + 1, b + 1);
        }
    }
    p.add(mesh);
}

/// A game that was added by hand has only the picture the player gave it.
fn not_from_steam(id: AppId) -> bool {
    id & 0x8000_0000 != 0
}

// ---------- the portrait cover ----------

/// A portrait cover in `rect`. `lively`: the pointer lifts it, which it does
/// not while a game is dragged.
pub fn show(ui: &mut Ui, rect: Rect, c: &Cover, lively: bool) -> Shown {
    let resp = ui.interact(rect, ui.scope_id().with(("cover", c.id)), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, c.name));
    let mut button = false;
    if !ui.is_rect_visible(rect.expand(20.0)) {
        return Shown { resp, button };
    }
    // The glyph is a button of its own, over the cover and above the bar of a download.
    let foot = rect.bottom() - if c.progress.is_some() { 8.0 } else { 0.0 };
    let glyph = Rect::from_min_size(pos2(rect.left() + 4.0, foot - 36.0), Vec2::splat(32.0));
    let get = c.get.map(|label| (ui.interact(glyph, resp.id.with("get"), Sense::click()), label));
    let on_glyph = get.as_ref().is_some_and(|g| g.0.hovered());
    let over = lively && (resp.hovered() || on_glyph);
    let k = egui::emath::easing::cubic_out(ui.ctx().animate_bool_with_time(resp.id, over, 0.4));
    let lean = Lean { center: rect.center(), k };
    let p = &ui.painter().clone();

    let (dy, blur) = (4.0 + 10.0 * k, 8.0 + 4.0 * k);
    let dark = Color32::from_black_alpha((128.0 - 51.0 * k) as u8);
    p.add(Shadow { offset: [0, dy as i8], blur: blur as u8, spread: 0, color: dark }.as_shape(lean.rect(rect), SQUARE));
    picture(ui, p, rect, c, lean);
    if resp.is_pointer_button_down_on() && !on_glyph {
        lean.fill(p, rect, Color32::from_black_alpha(46));
    }
    // One line of light over it, one of shadow under it.
    lean.fill(p, rect.with_min_y(rect.top() - 1.0).with_max_y(rect.top()), Color32::from_rgba_unmultiplied(0xc9, 0xc9, 0xc9, 15));
    lean.fill(p, rect.with_min_y(rect.bottom()).with_max_y(rect.bottom() + 1.0), Color32::from_black_alpha(128));

    if let Some((get, label)) = get {
        let lit = ui.ctx().animate_bool_with_time(get.id, on_glyph, 0.3);
        // It goes away under the pointer, unless the pointer is on it.
        let there = (0.2 * (1.0 - k)).max(lit);
        p.rect_filled(glyph, CornerRadius::same(4), Color32::from_black_alpha((170.0 * lit) as u8));
        glyphs::paint(ui, glyph.shrink(4.0), glyphs::INSTALL, Color32::WHITE.gamma_multiply(there));
        get.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
        button = get.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label).clicked();
    }
    if c.copies > 1 {
        let at = pos2(rect.left() + 16.0, foot - 17.0);
        p.circle(at, 11.5, Color32::from_black_alpha(77), Stroke::new(1.0, hex(0xdcdedf)));
        s::line(p, at, Align::Center, &c.copies.to_string(), w::font(14.0), hex(0xdcdedf));
    }
    if let Some(done) = c.progress {
        bar(p, rect, done);
    }
    if let Some(word) = c.mark {
        mark(p, rect, word);
    }
    let small = rect.width() < 154.0;
    people(ui, rect, c.friends, small, 4.0, if small { 2 } else { 4 });
    if let Some((words, score)) = &c.note {
        let (font, pad, height, radius, ink) = match score {
            Some(_) => (w::font_medium(16.0), 8.0, 26.0, 13, s::CARD),
            None => (w::font(if small { 10.0 } else { 12.0 }), 13.0, 20.0, 3, Color32::WHITE),
        };
        let text = p.layout_no_wrap(words.clone(), font, ink);
        let top = rect.bottom() - 16.0 + 6.0 * k;
        let spot = Rect::from_x_y_ranges(rect.center().x - text.size().x / 2.0 - pad..=rect.center().x + text.size().x / 2.0 + pad, top..=top + height);
        p.add(Shadow { offset: [0, 0], blur: 5, spread: 0, color: Color32::from_black_alpha(153) }.as_shape(spot, CornerRadius::same(radius)));
        p.rect_filled(spot, CornerRadius::same(radius), score.unwrap_or(s::MENU));
        s::galley(p, spot.center(), Align::Center, text, ink);
    }
    s::focus(ui, &resp, rect, SQUARE);
    Shown { resp: resp.on_hover_cursor(egui::CursorIcon::PointingHand), button }
}

/// Whether a picture is too wide for a portrait or square cover, which would cut
/// the name off at both sides.
fn too_wide(picture: Vec2, slot: Vec2) -> bool {
    picture.x > 1.15 * picture.y && slot.x <= slot.y
}

/// The picture of a cover: the portrait one, or else the wide one over a
/// blurred copy of itself, or else the name.
fn picture(ui: &Ui, p: &Painter, rect: Rect, c: &Cover, lean: Lean) {
    let at = |q: Pos2| lean.at(q);
    // Under the pointer: 1.1 times as bright with a little less contrast. Both
    // only add light, which an opaque tint cannot do.
    let light = (0.045 * 255.0 * lean.k) as u8;
    let add = |v: u8| Color32::from_rgba_premultiplied(v, v, v, 0);
    let paint = |texture: SizedTexture, slot: Rect| {
        let uv = w::cover_uv(texture.size, slot.size());
        p.add(bent(texture, uv, slot, [1, 16], at, |_| Color32::WHITE));
        if light > 0 {
            p.add(bent(texture, uv, slot, [1, 16], at, |_| add(light)));
        }
    };
    let header = art::header(c.id);
    let own = not_from_steam(c.id);
    let urls = [c.picture, header.as_str()];
    match w::first_texture(ui, if own { &urls[..1] } else { &urls }, rect.size()) {
        (_, Some(texture)) if too_wide(texture.size, rect.size()) => {
            if let Some(soft) = w::blurred_texture(ui, &header, rect.size() * 0.5) {
                paint(soft, rect);
            } else {
                lean.fill(p, rect, hex(0x1e2229));
            }
            paint(texture, w::capsule_fallback_banner_rect(texture.size, rect));
        }
        (_, Some(texture)) => paint(texture, rect),
        (w::ImageState::Missing, _) => name_panel(ui, p, rect, c.name, lean),
        _ => lean.fill(p, rect, hex(0x1e2229)),
    }
    if light > 0 {
        lean.fill(p, rect, add((0.025 * 255.0 * lean.k) as u8));
    }
}

/// What stands for a game without any picture.
fn name_panel(ui: &Ui, p: &Painter, rect: Rect, name: &str, lean: Lean) {
    let size = rect.size();
    // Light from above. Colors by the distance from its middle, over the width of the cover.
    let steps = [(0.0, hex(0x164873)), (0.26, hex(0x13436a)), (0.52, hex(0x0f385b)), (0.84, hex(0x092946)), (1.3, hex(0x06203a))];
    shaded(p, rect, |q| lean.at(q), |q| {
        let d = (q - (rect.min + vec2(size.x * 0.57, size.y * 0.1))).length() / size.x;
        let i = steps.iter().rposition(|st| st.0 <= d).unwrap_or(0).min(steps.len() - 2);
        let (a, b) = (steps[i], steps[i + 1]);
        w::mix(a.1, b.1, (d - a.0) / (b.0 - a.0))
    });
    let font = w::font(if rect.width() < 154.0 { 14.0 } else { 20.0 } * if name.chars().count() > 25 { 0.75 } else { 1.0 });
    let mut job = egui::text::LayoutJob::simple(name.to_owned(), font.clone(), s::TEXT, size.x * 0.8);
    job.halign = Align::Center;
    job.sections[0].format.line_height = Some(font.size * 1.5);
    let text = ui.painter().layout_job(job);
    p.with_clip_rect(p.clip_rect().intersect(rect)).galley(pos2(rect.center().x, rect.top() + size.y * 0.1), text, s::TEXT);
}

/// The bar of a download along the foot of a cover.
fn bar(p: &Painter, rect: Rect, done: f32) {
    let track = Rect::from_min_max(pos2(rect.left() + 4.0, rect.bottom() - 8.0), pos2(rect.right() - 4.0, rect.bottom() - 4.0));
    p.rect_filled(track, CornerRadius::same(2), Color32::from_black_alpha(179));
    p.rect_filled(track.with_max_x(egui::lerp(track.x_range(), done.clamp(0.0, 1.0))), CornerRadius::same(2), hex(0x20aaeb));
}

/// "NEW TO LIBRARY" over the top edge.
fn mark(p: &Painter, rect: Rect, word: &str) {
    let text = s::capitals(p, word, w::font_bold(10.0), 0.5, Color32::WHITE);
    let width = (text.size().x + 24.0).min(rect.width() * 0.9).round();
    let spot = Rect::from_center_size(pos2(rect.center().x, rect.top() + 9.0), vec2(width, 24.0));
    p.add(Shadow { offset: [0, 1], blur: 8, spread: 0, color: Color32::from_black_alpha(128) }.as_shape(spot, SQUARE));
    p.rect_filled(spot, SQUARE, s::BLUE);
    s::galley(&p.with_clip_rect(p.clip_rect().intersect(spot)), spot.center(), Align::Center, text, Color32::WHITE);
}

/// The friends in the game over the lower edge of a cover, up to `end` points
/// before its right one.
fn people(ui: &Ui, rect: Rect, friends: &[(String, Color32)], small: bool, end: f32, most: usize) {
    let (step, side) = if small { (28.0, 24.0) } else { (36.0, 32.0) };
    let left = rect.right() - end - step * friends.len().min(most) as f32 + step / 2.0;
    let y = if small { rect.top() + 136.0 + step / 2.0 } else { rect.bottom() - 1.0 };
    crowd(ui, pos2(left, y), step, side, friends, most);
}

/// Avatars side by side, the first one around `at`. If there are more than
/// `most`, the last place has the number of the others.
fn crowd(ui: &Ui, at: Pos2, step: f32, side: f32, friends: &[(String, Color32)], most: usize) {
    let shown = if friends.len() <= most { friends.len() } else { most - 1 };
    let spot = |i: usize| Rect::from_center_size(at + vec2(step * i as f32, 0.0), Vec2::splat(side));
    for (i, (url, color)) in friends[..shown].iter().enumerate() {
        person(ui, spot(i), url, *color);
    }
    if friends.len() > shown {
        let more = format!("+{}", friends.len() - shown);
        ui.painter().rect_filled(spot(shown).shrink(2.0), SQUARE, hex(0x292929));
        let size = if side < 30.0 { 12.0 } else { 13.0 } - if more.len() > 2 { 2.0 } else { 0.0 };
        s::line(ui.painter(), spot(shown).center(), Align::Center, &more, w::font(size), hex(0x88bb46));
    }
}

/// An avatar with the line of its state along the foot.
fn person(ui: &Ui, spot: Rect, url: &str, color: Color32) {
    let p = ui.painter();
    p.add(Shadow { offset: [2, 2], blur: 8, spread: 1, color: Color32::from_black_alpha(77) }.as_shape(spot, SQUARE));
    s::avatar_in(ui, spot, url, None);
    p.rect_filled(spot.with_min_y(spot.bottom() - 2.0), SQUARE, color);
}

// ---------- the wide cover ----------

/// What the big button of the wide cover does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Big {
    Play,
    Install,
    Stop,
    Pause,
    /// Nothing for now: the game is being prepared, moved, removed.
    Wait,
}

/// The wide cover in `rect`: the picture, and under it a button with `head`
/// and `lines` beside it. A single one goes on in a second line.
pub fn wide(ui: &mut Ui, rect: Rect, c: &Cover, size: Size, big: Big, label: &str, head: &str, lines: &[&str]) -> Shown {
    let resp = ui.interact(rect, ui.scope_id().with(("cover", c.id)), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, c.name));
    let foot = rect.with_min_y(rect.bottom() - size.foot());
    let small = size == Size::Small;
    let side = if small { 40.0 } else { 60.0 };
    let bottom = if size == Size::Large { 16.0 } else { 8.0 };
    let spot = Rect::from_min_size(pos2(rect.left() + 8.0, rect.bottom() - bottom - side), Vec2::splat(side));
    let button = ui.interact(spot, resp.id.with("big"), if big == Big::Wait { Sense::hover() } else { Sense::click() });
    button.widget_info(|| WidgetInfo::labeled(Role::Button, big != Big::Wait, label));
    if !ui.is_rect_visible(rect.expand(20.0)) {
        return Shown { button: button.clicked(), resp };
    }
    let k = egui::emath::easing::cubic_out(ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || button.hovered(), 0.32));
    let p = &ui.painter_at(rect);
    let art_rect = Rect::from_min_size(rect.min, vec2(rect.width(), (rect.width() * 215.0 / 460.0).round()));
    ui.painter().add(Shadow { offset: [0, 4], blur: 8, spread: 0, color: Color32::from_black_alpha(128) }.as_shape(foot, SQUARE));
    let custom = not_from_steam(c.id);
    let own = crate::builtin::library::custom_art(c.id, "header");
    // Only pictures from the web are made small enough to blur.
    let blurred = !custom && own.is_none();
    let urls: Vec<String> = own.into_iter().chain((!custom).then(|| [art::header(c.id), art::hero(c.id)]).into_iter().flatten()).collect();
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    match w::first_texture(ui, &urls, art_rect.size()) {
        (_, Some(texture)) => {
            // It grows inside its frame, and gets a little brighter.
            let grown = Rect::from_center_size(art_rect.center(), art_rect.size() * (1.0 + 0.06 * k));
            let uv = w::cover_uv(texture.size, art_rect.size());
            p.add(bent(texture, uv, grown, [1, 1], |q| q, |_| Color32::WHITE));
            let v = (0.07 * 255.0 * k) as u8;
            if v > 0 {
                p.add(bent(texture, uv, grown, [1, 1], |q| q, |_| Color32::from_rgba_premultiplied(v, v, v, 0)));
            }
        }
        (w::ImageState::Missing, _) => name_panel(ui, p, art_rect, c.name, Lean { center: art_rect.center(), k: 0.0 }),
        _ => {
            p.rect_filled(art_rect, SQUARE, hex(0x1e2229));
        }
    }
    if resp.is_pointer_button_down_on() {
        p.rect_filled(art_rect, SQUARE, Color32::from_black_alpha(46));
    }

    // The foot lies over a blurred copy, twice as wide and moved to its lower
    // half. Towards the edges the blur lets the grey through.
    p.rect_filled(foot, SQUARE, hex(0x686868));
    let copy = Rect::from_min_size(foot.min - vec2(246.0, 206.0), art_rect.size() * 2.0);
    if blurred && let Some(soft) = w::blurred_texture(ui, &art::header(c.id), copy.size()) {
        let copy = Rect::from_center_size(copy.center(), copy.size() * (1.0 + 0.06 * k));
        let part = |q: Pos2| ((q - copy.min) / copy.size()).clamp(Vec2::ZERO, Vec2::splat(1.0)).to_pos2();
        let edge = |d: f32| egui::lerp(0.5..=1.0, (d / 24.0).clamp(0.0, 1.0));
        let near = |q: Pos2| edge((q.x - foot.left()).min(foot.right() - q.x)) * edge((q.y - foot.top()).min(foot.bottom() - q.y));
        p.add(bent(soft, Rect::from_min_max(part(foot.min), part(foot.max)), foot, [28, 7], |q| q, |q| Color32::WHITE.gamma_multiply(0.8 * near(q))));
    }
    let left = rect.left() + if small { 64.0 } else { 84.0 };
    let top = foot.top() + if small { 12.0 } else { 18.0 };
    let words = p.with_clip_rect(foot.shrink2(vec2(8.0, 0.0)).intersect(p.clip_rect()));
    let heading = s::capitals(&words, head, w::font(12.0), 1.0, Color32::from_white_alpha(204));
    s::galley(&words, pos2(left, top), Align::Min, heading, Color32::from_white_alpha(204));
    let soft = Color32::from_white_alpha(130);
    if let [line] = lines {
        let format = egui::TextFormat { line_height: Some(15.0), ..egui::TextFormat::simple(w::font(12.0), soft) };
        let mut job = egui::text::LayoutJob::single_section((*line).to_owned(), format);
        job.wrap.max_width = foot.right() - 8.0 - left;
        s::galley(&words, pos2(left, top + 20.0), Align::Min, words.layout_job(job), soft);
    } else {
        for (i, line) in lines.iter().enumerate() {
            s::line(&words, pos2(left, top + 18.0 * (i + 1) as f32), Align::Min, line, w::font(12.0), soft);
        }
    }
    big_button(ui, &button, big);
    if let Some(done) = c.progress {
        bar(p, art_rect, done);
    }
    if let Some(word) = c.mark {
        mark(ui.painter(), rect, word);
    }
    people(ui, rect, c.friends, small, 16.0, if small { 3 } else { 4 });
    s::focus(ui, &resp, rect, SQUARE);
    let hand = egui::CursorIcon::PointingHand;
    Shown { button: button.on_hover_cursor(hand).clicked(), resp: resp.on_hover_cursor(hand) }
}

fn big_button(ui: &Ui, resp: &Response, big: Big) {
    let rect = resp.rect;
    let p = ui.painter();
    let k = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.21);
    p.add(Shadow { offset: [1, 1], blur: 4, spread: 1, color: Color32::from_black_alpha(128) }.as_shape(rect, CornerRadius::same(2)));
    // Light in the middle, the darker color at the corners.
    let (bright, dark, y) = match big {
        Big::Wait => (s::MENU, s::MENU, 0.5),
        Big::Play => (hex(0x70d61d), hex(0x01a75b), 0.5),
        _ => (w::mix(hex(0x35b2ec), hex(0x66cfff), k), w::mix(hex(0x11668a), hex(0x1883b1), k), 0.4),
    };
    let from = rect.lerp_inside(vec2(0.5, y));
    let reach = (rect.left_bottom() - from).length();
    shaded(p, rect, |q| q, |q| w::mix(bright, dark, (q - from).length() / reach));
    let color = match big {
        Big::Wait => s::TEXT_DEAD,
        Big::Play => w::mix(hex(0xc1ffcb), Color32::WHITE, k),
        _ => w::mix(hex(0xc1ebff), Color32::WHITE, k),
    };
    let side = rect.width() * 0.5625 * (1.0 + 0.08 * k);
    let spot = Rect::from_center_size(rect.center(), Vec2::splat(side));
    match big {
        Big::Play => s::play_glyph(p, spot.shrink(side * 0.14).translate(vec2(side * 0.08, 0.0)), color),
        Big::Pause => {
            for x in [0.2, 0.6] {
                p.rect_filled(Rect::from_min_size(spot.lerp_inside(vec2(x, 0.12)), vec2(0.2, 0.76) * side), SQUARE, color);
            }
        }
        Big::Stop => glyphs::paint(ui, spot.shrink(side * 0.05), glyphs::CLOSE, color),
        Big::Install | Big::Wait => glyphs::paint(ui, spot.shrink(side * 0.1), glyphs::INSTALL, color),
    }
    if resp.is_pointer_button_down_on() {
        p.rect_filled(rect, CornerRadius::same(2), Color32::from_black_alpha(40));
    }
    s::focus(ui, resp, rect, CornerRadius::same(2));
}

/// The frame of a place where a dragged game can be dropped.
pub fn drop_frame(rect: Rect, over: bool, radius: f32) -> Shape {
    if !over {
        let blue = Stroke::new(2.0, hex(0x1e90ff));
        let r = rect.shrink(1.0);
        let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        return Shape::Vec(Shape::dashed_line(&corners, blue, 6.0, 5.0));
    }
    let radius = CornerRadius::same(radius as u8);
    Shape::Vec(vec![
        Shape::rect_filled(rect, radius, w::mix(hex(0x115994), hex(0x08253d), 0.5)),
        Shape::rect_stroke(rect, radius, Stroke::new(2.0, hex(0x6eb6ff)), egui::StrokeKind::Inside),
    ])
}

// ---------- the card beside a cover ----------

/// What the card beside a cover tells.
#[derive(Default)]
pub struct Facts<'a> {
    pub friends: &'a [(String, Color32)],
    /// The state of a download and how far it is.
    pub download: Option<(String, f32)>,
    /// The title over the lines, and the lines.
    pub lines: Vec<String>,
}

const CARD: f32 = 220.0;

/// Where the card has the picture of the game: over its whole width. Steam's
/// wide pictures are not as high as the place for them, which is for screenshots.
fn card_picture(picture: Vec2, slot: Rect) -> Rect {
    slot.with_max_y(slot.top() + (slot.width() * picture.y / picture.x).round().min(slot.height()))
}

/// The card that comes up after the pointer has rested on a cover, beside it
/// and level with its middle. `facts` is asked only once it shows.
pub fn card<'a>(resp: &Response, c: &Cover, leaning: bool, facts: impl FnOnce() -> Facts<'a>) {
    let mut tip = egui::Tooltip::for_enabled(resp);
    let beside = if leaning { Lean { center: resp.rect.center(), k: 1.0 }.rect(resp.rect) } else { resp.rect };
    let sides = [RectAlign::LEFT];
    tip.popup = tip.popup.anchor(beside).align(RectAlign::RIGHT).align_alternatives(&sides).gap(8.0).frame(egui::Frame::NONE).width(CARD);
    tip.show(|ui| card_ui(ui, c, facts()));
}

fn card_ui(ui: &mut Ui, c: &Cover, facts: Facts) {
    const GROUND: Color32 = hex(0x363c45);
    let p = ui.painter().clone();
    let mut texts = Vec::new();
    let mut y = 0.0;
    let place = |texts: &mut Vec<(Vec2, std::sync::Arc<egui::Galley>)>, text: &str, format: egui::TextFormat, at: Vec2, room: f32| {
        let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
        job.wrap.max_width = room;
        let galley = p.layout_job(job);
        let height = galley.size().y;
        texts.push((at, galley));
        height
    };
    let name = egui::TextFormat { line_height: Some(22.0), ..egui::TextFormat::simple(w::font(15.0), Color32::WHITE) };
    y += place(&mut texts, c.name, name, vec2(10.0, 7.0), CARD - 20.0) + 16.0;
    let friends = y;
    if !facts.friends.is_empty() {
        y += 62.0;
    }
    let picture = y;
    y += 122.0;
    let below = y;
    y += if facts.download.is_some() { 74.0 } else { 0.0 };
    if facts.download.is_none() && !facts.lines.is_empty() {
        let soft = |v: u32| egui::TextFormat { line_height: Some(16.0), extra_letter_spacing: 0.5, ..egui::TextFormat::simple(s::font_light(12.0), hex(v).gamma_multiply(0.58)) };
        y += 12.0;
        y += place(&mut texts, &t!("Time played|steam").to_uppercase(), soft(0xffffff), vec2(9.0, y), 187.0) + 2.0;
        for line in &facts.lines {
            y += place(&mut texts, line, soft(0xf7f7f7), vec2(9.0, y), 187.0);
        }
        y += 15.0;
    }

    let (rect, _) = ui.allocate_exact_size(vec2(CARD, y.round()), Sense::hover());
    p.add(Shadow { offset: [4, 4], blur: 18, spread: 0, color: Color32::from_black_alpha(128) }.as_shape(rect, SQUARE));
    p.rect_filled(rect, SQUARE, GROUND);
    // The cover itself, blurred, a little larger than the card.
    let inside = p.with_clip_rect(rect);
    let header = art::header(c.id);
    let own = not_from_steam(c.id);
    let wide = rect.expand2(rect.size() * 0.1);
    let soft = w::blurred_texture(ui, c.picture, wide.size()).or_else(|| if own { None } else { w::blurred_texture(ui, &header, wide.size()) });
    if let Some(soft) = soft {
        inside.add(bent(soft, w::cover_uv(soft.size, wide.size()), wide, [1, 1], |q| q, |_| Color32::WHITE.gamma_multiply(0.5)));
    }
    if !facts.friends.is_empty() {
        let row = Rect::from_min_size(rect.min + vec2(0.0, friends), vec2(CARD, 62.0));
        inside.rect_filled(row, SQUARE, Color32::from_rgba_unmultiplied(0x36, 0x3c, 0x45, 0x30));
        let dot = row.min + vec2(11.0, 11.0);
        let green = |a: u8| Color32::from_rgba_unmultiplied(0xa8, 0xff, 0, a);
        for (radius, alpha) in [(9.0, 30), (7.0, 60), (5.0, 110)] {
            inside.circle_filled(dot, radius, green(alpha));
        }
        inside.circle_filled(dot, 3.0, hex(0xa8ff00));
        let n = facts.friends.len();
        let words = if n == 1 { t!("{n} Friend Playing", n = n) } else { t!("{n} Friends Playing", n = n) };
        s::line(&inside, row.min + vec2(20.0, 11.0), Align::Min, &words.to_uppercase(), w::font(10.0), hex(0xa1f410));
        crowd(ui, row.min + vec2(26.0, 36.0), 36.0, 32.0, facts.friends, 5);
    }
    // The wide picture fades out at its foot.
    let slot = Rect::from_min_size(rect.min + vec2(0.0, picture), vec2(CARD, 122.0));
    let urls = [c.picture, header.as_str()];
    let (state, texture) = w::first_texture(ui, if own { &urls[..1] } else { &urls[1..] }, slot.size());
    if state == w::ImageState::Missing {
        name_panel(ui, &inside, slot, c.name, Lean { center: slot.center(), k: 0.0 });
    } else if let Some(texture) = texture {
        let at = card_picture(texture.size, slot);
        let uv = w::cover_uv(texture.size, at.size());
        let fade = slot.top() + 122.0 * 0.7;
        inside.add(bent(texture, uv, at, [1, 10], |q| q, |q| Color32::WHITE.gamma_multiply(((slot.bottom() - q.y) / (slot.bottom() - fade)).clamp(0.0, 1.0))));
    }
    for (at, galley) in texts {
        inside.galley(rect.min + at, galley, Color32::WHITE);
    }
    if let Some((state, done)) = facts.download {
        let panel = Rect::from_min_size(rect.min + vec2(15.0, below + 8.0), vec2(190.0, 50.0));
        inside.rect_filled(panel, CornerRadius::same(4), Color32::from_rgba_unmultiplied(0x23, 0x26, 0x29, 0x80));
        s::line(&inside, panel.min + vec2(15.0, 14.0), Align::Min, &state, w::font(12.0), hex(0x64c5f2));
        let track = Rect::from_min_size(panel.min + vec2(15.0, 32.0), vec2(160.0, 4.0));
        inside.rect_filled(track, CornerRadius::same(2), Color32::from_black_alpha(128));
        inside.rect_filled(track.with_max_x(egui::lerp(track.x_range(), done.clamp(0.0, 1.0))), CornerRadius::same(2), hex(0x20aaeb));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_have_the_sizes_of_the_steam_client() {
        assert_eq!(Size::of(vec2(1008.0, 1254.0)), Size::Medium);
        assert_eq!(Size::of(vec2(1020.0, 600.0)), Size::Small, "a low window has small covers whatever its width");
        assert_eq!(Size::of(vec2(884.0, 900.0)), Size::Small);
        assert_eq!(Size::of(vec2(1500.0, 900.0)), Size::Large);
        assert_eq!(Size::Medium.wide(), vec2(325.0, 231.0));
        assert_eq!(Size::Large.row(), vec2(175.0, 262.5), "a shelf of one row stops growing earlier than a grid");
        assert_eq!(Size::Small.wide(), vec2(232.0, 165.0));
    }

    #[test]
    fn no_side_of_a_wide_picture_is_cut_off() {
        let header = vec2(460.0, 215.0);
        assert!(too_wide(header, vec2(154.0, 154.0)), "the cover of a soundtrack");
        assert!(too_wide(header, Size::Medium.cover()));
        assert!(!too_wide(vec2(600.0, 900.0), Size::Medium.cover()));
        assert!(!too_wide(vec2(600.0, 600.0), vec2(154.0, 154.0)));
        // In the card of 220 it is 103 high, like Steam's.
        let slot = Rect::from_min_size(pos2(10.0, 38.0), vec2(220.0, 122.0));
        assert_eq!(card_picture(header, slot).size(), vec2(220.0, 103.0));
        assert_eq!(card_picture(vec2(600.0, 900.0), slot), slot);
    }

    /// Measured on Steam's own: a cover of 154 x 231 under the pointer.
    #[test]
    fn a_cover_under_the_pointer_leans_back() {
        let rest = Rect::from_min_size(pos2(624.0, 470.0), vec2(154.0, 231.0));
        let lean = Lean { center: rest.center(), k: 1.0 };
        let near = |a: Pos2, b: Pos2| assert!((a - b).length() < 1.5, "{a:?} is not {b:?}");
        near(lean.at(rest.left_top()), pos2(621.0, 465.0));
        near(lean.at(rest.right_top()), pos2(781.0, 465.0));
        near(lean.at(rest.left_bottom()), pos2(618.0, 709.0));
        near(lean.at(rest.right_bottom()), pos2(784.0, 709.0));
        assert_eq!(Lean { k: 0.0, ..lean }.at(rest.left_top()), rest.left_top());
    }
}
