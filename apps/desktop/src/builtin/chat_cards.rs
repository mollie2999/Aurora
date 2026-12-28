//! The cards that stand for links in a chat: the store page of a game, another
//! page or a file of the community, and the link where one can offer a trade.
//! Sizes, colors and order come from the files of the Steam client; there is no
//! picture of them.

use super::chat_render::open_link;
use crate::sized_images::inline_url;
use crate::steam::glyphs;
use client::State;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Align, Color32, Context, CornerRadius, CursorIcon, Galley, Id, Pos2, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};
use i18n::t;
use model::chat::{Card, CardOf};
use model::{SteamId, art};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};
use store::{Details, StoreClient};
use ui::steam_style::{self as s, hex};
use ui::{Theme, widgets as w};

/// Steam's 640 points, and 8 around them.
const WIDEST: f32 = 656.0;
const PAD: f32 = 8.0;
/// Height of a store card, of its head, and of the row with its button.
const STORE_HIGH: f32 = 248.0;
const HEAD: f32 = 70.0;
const FOOT: f32 = 32.0;
/// The most cards for links that Steam left among the words.
pub const MOST: usize = 2;

/// The most cards that ask the store at the same time.
const AT_ONCE: usize = 4;
/// When the store did not answer, it is asked again after this time.
const AGAIN: Duration = Duration::from_secs(60);
/// A card asks for its game once it is this close to the part that is on screen.
const NEAR: f32 = 300.0;

/// A question to the store.
struct Asked<T> {
    /// `None` before the first answer, an error when it had none.
    found: Option<Result<T, ()>>,
    /// It is being asked now.
    runs: bool,
    /// When it did not answer, or not in a way that can be read. An app that it does
    /// not have is an answer.
    failed: Option<Instant>,
    /// The last frame in which its card was near.
    near: u64,
}

impl<T> Default for Asked<T> {
    fn default() -> Self {
        Self { found: None, runs: false, failed: None, near: 0 }
    }
}

impl<T> Asked<T> {
    fn answer(answer: Result<Result<T, store::Error>, tokio::time::error::Elapsed>) -> Self {
        let (found, failed) = match answer {
            Ok(Ok(found)) => (Ok(found), None),
            Ok(Err(store::Error::NotFound(_))) => (Err(()), None),
            Ok(Err(e)) => (Err(tracing::debug!("the store, for a chat: {e}")), Some(Instant::now())),
            Err(_) => (Err(()), Some(Instant::now())),
        };
        Self { found: Some(found), failed, ..Default::default() }
    }

    fn is_due(&self) -> bool {
        !self.runs && (self.found.is_none() || self.failed.is_some_and(|at| at.elapsed() >= AGAIN))
    }
}

type Found = Option<Result<Arc<Details>, ()>>;

static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();
/// What the store said about an app, in each language.
static STORE: LazyLock<Mutex<HashMap<(u32, &'static str), Asked<Arc<Details>>>>> = LazyLock::new(Default::default);
/// The kinds of content that the player does not want to see, by Steam's numbers.
/// The store tells them; these are what it hides at first.
static HIDDEN: LazyLock<Mutex<Vec<u32>>> = LazyLock::new(|| Mutex::new(vec![3, 4]));

/// The cards ask the store on `runtime`. Without it they have no details.
pub fn init(runtime: tokio::runtime::Handle) {
    let _ = RUNTIME.set(runtime);
}

/// From now on the cards show no pictures of games with this content.
pub fn hide(content: impl IntoIterator<Item = u32>) {
    *HIDDEN.lock().unwrap() = content.into_iter().collect();
}

/// The store to ask, and what draws its answer: the chat may be in a window of its own.
fn shop(ctx: &Context, state: &State) -> (StoreClient, impl FnOnce() + Send + 'static) {
    let country = state.store_country().unwrap_or_else(|| "us".into()).to_lowercase();
    let (ctx, window) = (ctx.clone(), ctx.viewport_id());
    (StoreClient::new(&country, i18n::language().steam_name()), move || ctx.request_repaint_of(window))
}

/// What the store said about `app`. It is asked when the card is `near` the part of
/// the chat that is on screen, a few apps at a time.
fn details(ctx: &Context, state: &State, app: u32, near: bool) -> Found {
    let key = (app, i18n::language().steam_name());
    let mut all = STORE.lock().unwrap();
    let running = all.values().filter(|asked| asked.runs).count();
    let asked = all.entry(key).or_default();
    // A chat shows its beginning for one frame before it goes to its end.
    let frame = ctx.cumulative_pass_nr();
    let stays = near && std::mem::replace(&mut asked.near, frame) + 1 == frame;
    if near && !stays && asked.is_due() {
        ctx.request_repaint();
    }
    if stays && running < AT_ONCE && asked.is_due() && let Some(runtime) = RUNTIME.get() {
        asked.runs = true;
        let (store, answered) = shop(ctx, state);
        runtime.spawn(async move {
            let answer = tokio::time::timeout(Duration::from_secs(20), store.details(app)).await;
            STORE.lock().unwrap().insert(key, Asked::answer(answer.map(|found| found.map(Arc::new))));
            answered();
        });
    } else if near && let Some(rest) = asked.failed.and_then(|at| AGAIN.checked_sub(at.elapsed())) {
        ctx.request_repaint_after(rest);
    }
    asked.found.clone()
}

/// The games whose name fits a word, by that word and the language.
type Games = HashMap<(String, &'static str), Asked<Vec<(u32, String)>>>;
static GAMES: LazyLock<Mutex<Games>> = LazyLock::new(Default::default);

/// The games of the store that fit `name`, none also when the store does not
/// answer. `None` before that: it is asked after 0.3 seconds without a new letter.
pub fn games(ctx: &Context, state: &State, name: &str) -> Option<Vec<(u32, String)>> {
    const PAUSE: f64 = 0.3;
    let key = (name.trim().to_lowercase(), i18n::language().steam_name());
    if key.0.is_empty() {
        return Some(Vec::new());
    }
    let mut all = GAMES.lock().unwrap();
    if let Some(asked) = all.get(&key).filter(|asked| !asked.is_due()) {
        return asked.found.clone().map(Result::unwrap_or_default);
    }
    let (since, now) = (Id::unique("chat-store-search"), ctx.input(|i| i.time));
    let waited = ctx.data(|d| d.get_temp::<(String, f64)>(since)).filter(|(word, _)| *word == key.0).map(|(_, at)| now - at);
    if waited.is_none_or(|waited| waited < PAUSE) {
        if waited.is_none() {
            ctx.data_mut(|d| d.insert_temp(since, (key.0, now)));
        }
        ctx.request_repaint_after(Duration::from_secs_f64(PAUSE - waited.unwrap_or(0.0) + 0.02));
        return None;
    }
    let Some(runtime) = RUNTIME.get() else { return Some(Vec::new()) };
    all.insert(key.clone(), Asked { runs: true, ..Default::default() });
    let (store, answered) = shop(ctx, state);
    runtime.spawn(async move {
        let found = Asked::answer(Ok(store.suggest(&key.0).await));
        GAMES.lock().unwrap().insert(key, found);
        answered();
    });
    None
}

struct Look {
    steam: bool,
    words: Color32,
    /// Names of people and dates.
    bright: Color32,
    title: Color32,
}

fn look(t: &Theme) -> Look {
    if ui::steam(t) {
        Look { steam: true, words: hex(0xc0c0c0), bright: Color32::from_white_alpha(204), title: hex(0xaad8ec) }
    } else {
        Look { steam: false, words: t.text_dim, bright: t.text, title: t.accent }
    }
}

/// The card of a link, which `from` sent. `None` where the store does not know
/// the app, or for a trade link of somebody else: the address says it all then.
pub fn draw(ui: &mut Ui, t: &Theme, state: &State, from: SteamId, card: &Card) -> Option<Response> {
    match card.of {
        CardOf::Store(app) => store(ui, t, state, &card.url, app),
        CardOf::Trade(partner) => (model::steam_id_to_account(from) == partner).then(|| trade(ui, t, state, from, &card.url)),
        CardOf::Page => Some(page(ui, t, card)),
        CardOf::File => Some(file(ui, t, card)),
    }
}

/// The ground of a card, a little lighter at the left.
fn ground(t: &Theme, rect: Rect, color: u32) -> egui::Shape {
    if !ui::steam(t) {
        return egui::Shape::Vec(vec![
            egui::Shape::rect_filled(rect, t.corner(), t.raised),
            egui::Shape::rect_stroke(rect, t.corner(), Stroke::new(1.0, t.border), StrokeKind::Inside),
        ]);
    }
    let fades = |p: Pos2| hex(color).gamma_multiply(0.3 - 0.25 * (((p.x - rect.left()) / rect.width() - 0.4) / 0.6).clamp(0.0, 1.0));
    egui::Shape::mesh(s::shaded(rect, columns(rect), 1, 8.0, fades))
}

/// Enough columns for round corners.
fn columns(rect: Rect) -> u32 {
    (rect.width() / 2.0) as u32
}

/// A small blurred picture spread over `rect`, whose edges fade on both sides as
/// those of a blur of 12 points do. Steam makes it three times as wide afterwards.
fn glow(ui: &Ui, rect: Rect, texture: egui::load::SizedTexture) {
    let mut mesh = egui::Mesh::with_texture(texture.id);
    let far = vec2(36.0, 12.0);
    let around = rect.expand2(far);
    let stops = |from: f32, to: f32, far: f32| [from, from + 2.0 * far, to - 2.0 * far, to];
    for (i, x) in stops(around.left(), around.right(), far.x).into_iter().enumerate() {
        for (j, y) in stops(around.top(), around.bottom(), far.y).into_iter().enumerate() {
            let uv = pos2((x - around.left()) / around.width(), (y - around.top()) / around.height());
            let inside = (1..3).contains(&i) && (1..3).contains(&j);
            mesh.vertices.push(egui::epaint::Vertex { pos: pos2(x, y), uv, color: if inside { Color32::WHITE } else { Color32::TRANSPARENT } });
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            let a = i * 4 + j;
            mesh.add_triangle(a, a + 1, a + 4);
            mesh.add_triangle(a + 1, a + 4, a + 5);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// The blurred picture of a page behind the left part of its card, which fades to
/// the right.
/// shortcut: Steam also makes its colors twice as strong; the blurred copies of
/// Aurora have the colors of the picture.
fn behind(ui: &Ui, card: Rect, image: &str) {
    let place = Rect::from_min_size(card.min - vec2(64.0, 0.0), vec2(card.width() * 0.7, card.height()));
    let Some(texture) = w::blurred_texture(ui, image, place.size()) else { return };
    let along = |p: Pos2| (p - place.min) / place.size();
    let seen = place.intersect(card);
    let mut mesh = s::shaded(seen, columns(seen), 1, 8.0, |p| Color32::from_white_alpha((204.0 * (1.0 - along(p).x)) as u8));
    mesh.texture_id = texture.id;
    let uv = w::cover_uv(texture.size, place.size());
    mesh.vertices.iter_mut().for_each(|v| v.uv = uv.lerp_inside(along(v.pos)));
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Text that wraps, on at most `rows` lines.
fn words(ui: &Ui, text: &str, (size, line): (f32, f32), color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat { line_height: Some(line), ..TextFormat::simple(w::font(size), color) });
    job.wrap = TextWrapping { max_width: width.max(1.0), max_rows: rows, ..Default::default() };
    ui.painter().layout_job(job)
}

/// Two texts in one line, the second one brighter.
fn pair(ui: &Ui, look: &Look, first: &str, second: &str, size: f32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(&format!("{first} "), 0.0, TextFormat::simple(w::font(size), look.words));
    job.append(second, 0.0, TextFormat::simple(w::font(size), look.bright));
    s::cut_job(ui.painter(), job, width)
}

/// A place in a card that can be pressed.
fn press(ui: &Ui, id: Id, rect: Rect, role: Role, name: &str) -> Response {
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(role, true, name));
    s::focus(ui, &resp, rect, 2);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// The button that copies the address of a card.
fn copy(ui: &Ui, look: &Look, id: Id, at: Pos2, url: &str) {
    let place = Rect::from_min_size(at, Vec2::splat(18.0));
    let resp = press(ui, id.with("copy"), place, Role::Button, t!("Copy Link to Clipboard"));
    glyphs::paint(ui, place, glyphs::COPY_LINK, if resp.hovered() { Color32::WHITE } else { look.words });
    if resp.on_hover_text(t!("Copy Link to Clipboard")).clicked() {
        ui.ctx().copy_text(url.to_owned());
    }
}

/// A picture, as large as `rect` and cut to its shape.
fn picture(ui: &Ui, t: &Theme, rect: Rect, url: &str, radius: impl Into<CornerRadius>) {
    let radius = radius.into();
    ui.painter().rect_filled(rect, radius, Color32::from_black_alpha(68));
    w::paint_cover_or_skeleton(ui, t, rect, url, radius);
}

// ---------- the store ----------

fn store(ui: &mut Ui, t: &Theme, state: &State, url: &str, app: u32) -> Option<Response> {
    let place = Rect::from_min_size(ui.cursor().min, vec2(1.0, STORE_HIGH));
    let found = details(ui.ctx(), state, app, ui.is_rect_visible(place.expand2(vec2(0.0, NEAR))));
    let known = match &found {
        Some(Err(())) => return None,
        Some(Ok(known)) => Some(&**known),
        None => None,
    };
    let look = look(t);
    let hidden = known.is_some_and(|d| HIDDEN.lock().unwrap().iter().any(|kind| d.content_descriptors.contains(kind)));
    let wide = ui.available_width().min(WIDEST).max(120.0);
    // In a narrow chat Steam makes the pictures at the right smaller or leaves
    // them out, and the one of the game stands behind the words.
    let (side, narrow) = if wide < 348.0 { (0.0, true) } else if wide < 484.0 { (135.0, true) } else { (222.0, false) };
    let side = if hidden { 0.0 } else { side };
    let about_wide = wide - 2.0 * PAD - if side > 0.0 { side + 12.0 } else { 0.0 };

    let about = if hidden { t!("This link leads to a Steam product that your content filter hides.") } else { known.map_or("", |d| &d.short_description) };
    let about_color = if hidden { hex(0xa59090) } else { look.words };
    let about = words(ui, about, (13.0, 16.0), about_color, about_wide - if hidden { 12.0 } else { 0.0 }, if hidden { usize::MAX } else { 7 });
    let high = if hidden { PAD + HEAD + PAD + 12.0 + about.size().y + PAD + 16.0 + FOOT + PAD } else { STORE_HIGH };

    ui.add_space(6.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
    ui.add_space(8.0);
    let name = known.map(|d| d.name.clone()).or_else(|| state.app_name(app).map(str::to_owned)).unwrap_or_else(|| t!("App {id}", id = app));
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {url}")));
    if !ui.is_rect_visible(rect) {
        return Some(resp);
    }
    let id = resp.id;
    let mut open = false;

    // The head: picture, name, who made it and when.
    let head = Rect::from_min_size(rect.min + Vec2::splat(PAD), vec2(wide - 2.0 * PAD, HEAD));
    let header = known.map(|d| d.header.clone()).filter(|h| !h.is_empty()).unwrap_or_else(|| art::header(app));
    let place = Rect::from_min_size(head.min, vec2(160.0, HEAD).min(head.size()));
    let light = |p: Pos2| {
        let k = (((p.x - head.left()) / head.width() - 0.6) / 0.4).clamp(0.0, 1.0);
        w::mix(hex(0x001122).gamma_multiply(0.5), hex(0x001122).gamma_multiply(0.2), k)
    };
    let blurred = if look.steam || hidden { w::blurred_texture(ui, &header, vec2(40.0, 18.0)) } else { None };
    if let Some(texture) = blurred.filter(|_| !hidden) {
        // The colors of the picture glow behind the card.
        let mut behind = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        behind.set_clip_rect(rect.intersect(ui.clip_rect()));
        glow(&behind, place.expand2(vec2(place.width(), 0.0)), texture);
    }
    ui.painter().add(ground(t, rect, if hidden { 0x685757 } else { 0x575c68 }));
    let top = CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
    ui.painter().add(if look.steam { egui::Shape::mesh(s::shaded(head, 20, 1, 0.0, light)) } else { egui::Shape::rect_filled(head, top, t.surface) });
    let left = if hidden {
        if let Some(texture) = blurred {
            egui::Image::from_texture(texture).paint_at(ui, place.shrink(3.0));
        }
        ui.painter().rect_filled(place.shrink(3.0), 0, Color32::from_black_alpha(128));
        let word = s::capitals(ui.painter(), t!("Hidden|picture"), w::font(13.0), 1.0, Color32::BLACK);
        let note = Rect::from_center_size(place.center(), vec2(140.0, 18.0));
        ui.painter().rect_filled(note, 3, hex(0x494040).gamma_multiply(0.51));
        s::galley(ui.painter(), note.center(), Align::Center, word, Color32::BLACK);
        place.right()
    } else if narrow {
        if let (_, Some(texture)) = w::first_texture(ui, &[&header], place.size()) {
            egui::Image::from_texture(texture).tint(Color32::from_white_alpha(38)).paint_at(ui, place);
        }
        head.left()
    } else {
        picture(ui, t, place, &header, CornerRadius { nw: 4, ..CornerRadius::ZERO });
        open |= press(ui, id.with("picture"), place, Role::Link, &name).clicked();
        place.right()
    } + PAD;
    let room = head.right() - PAD - left;
    let title = |color| {
        let format = TextFormat { extra_letter_spacing: 1.0, ..TextFormat::simple(w::font(18.0), color) };
        s::cut_job(ui.painter(), LayoutJob::single_section(name.clone(), format), room)
    };
    let title = title(Color32::PLACEHOLDER);
    let title_at = Rect::from_min_size(pos2(left, head.top() + 4.0), vec2(title.size().x, 24.0));
    let lit = !hidden && {
        let link = press(ui, id.with("name"), title_at, Role::Link, &name);
        open |= link.clicked();
        link.hovered()
    };
    let color = if !look.steam { t.text } else if lit { Color32::WHITE } else { hex(0xeeeeee) };
    let under = s::galley(ui.painter(), pos2(left, title_at.center().y), Align::Min, title, color);
    if lit {
        ui.painter().extend(egui::Shape::dotted_line(&[pos2(under.left(), title_at.bottom()), pos2(under.right(), title_at.bottom())], look.words, 3.0, 0.5));
    }
    if let Some(known) = known {
        if let Some(maker) = known.developers.first() {
            let line = pair(ui, &look, t!("from|store card"), maker, 13.0, room);
            s::galley(ui.painter(), pos2(left, head.top() + 38.0), Align::Min, line, look.words);
        }
        if !hidden && !known.release_date.is_empty() {
            let line = pair(ui, &look, t!("Release Date:|store card"), &known.release_date, 12.0, room);
            s::galley(ui.painter(), pos2(left, head.top() + 55.0), Align::Min, line, look.words);
        }
    } else {
        ui.put(Rect::from_center_size(pos2(rect.left() + PAD + about_wide / 2.0, head.bottom() + 40.0), Vec2::splat(24.0)), egui::Spinner::new().size(20.0).color(look.words));
    }

    // What it is about. The line that no longer fits fades away.
    let at = pos2(rect.left() + PAD + if hidden { 6.0 } else { 0.0 }, head.bottom() + PAD + if hidden { 6.0 } else { 0.0 });
    let whole = if hidden { about.rows.len() } else { 6 };
    let cut = at.y + 16.0 * whole as f32;
    let clip = |from: f32, to: f32| ui.painter().with_clip_rect(Rect::from_min_max(pos2(at.x, from), pos2(at.x + about_wide, to)).intersect(ui.clip_rect()));
    clip(at.y, cut).galley(at, about.clone(), about_color);
    if about.rows.len() > whole {
        clip(cut, cut + 12.0).galley_with_override_text_color(at, about, about_color.gamma_multiply(0.4));
    }

    // Price, button and the copy sign.
    let foot = Rect::from_min_size(pos2(rect.left() + PAD, rect.bottom() - PAD - FOOT), vec2(about_wide, FOOT));
    let label = if hidden { t!("Proceed to Store Page Anyway") } else { t!("View Store Page") };
    let end = foot_row(ui, t, &look, foot, known, id, label, &mut open) + 10.0;
    copy(ui, &look, id, pos2(end, foot.top() + 7.0), url);

    if side > 0.0 && let Some(known) = known {
        let place = Rect::from_min_max(pos2(rect.right() - PAD - side, head.bottom() + PAD), rect.max - Vec2::splat(PAD));
        // Where the button reaches under them, the small ones are left out.
        let small = end + 18.0 < place.left();
        pictures(ui, t, id, place, if narrow { 76.0 } else { 108.0 }, small, known, &mut open);
    }
    if open {
        open_link(ui.ctx(), t, url);
    }
    Some(resp)
}

/// The black box with the price and the button. Returns where it ends.
#[allow(clippy::too_many_arguments)]
fn foot_row(ui: &Ui, t: &Theme, look: &Look, foot: Rect, known: Option<&Details>, id: Id, label: &str, open: &mut bool) -> f32 {
    let p = ui.painter();
    let line = |text: &str, size: f32, color| p.layout_no_wrap(text.to_owned(), w::font(size), color);
    let price = known.and_then(|d| d.price.as_ref());
    let now = match known {
        Some(d) => d.price_text.clone().filter(|p| !p.is_empty()).or_else(|| d.is_free.then(|| t!("Free to Play").to_owned())),
        None => None,
    };
    let (blue, button) = if look.steam { (hex(0xacdbf5), hex(0x4b82b8)) } else { (t.text, t.accent) };
    let reduced = price.filter(|p| p.discount > 0);
    let off = reduced.map(|p| line(&format!("-{}%", p.discount), 16.0, hex(0xcffab2)));
    let before = reduced.and_then(|p| p.original_label()).map(|before| {
        let format = TextFormat { strikethrough: Stroke::new(1.0, hex(0x777777)), ..TextFormat::simple(w::font(11.0), hex(0x777777)) };
        p.layout_job(LayoutJob::single_section(before, format))
    });
    let free = price.is_none();
    let now = now.map(|now| line(&now, if free { 13.0 } else if before.is_some() { 14.0 } else { 16.0 }, blue));
    let label_line = line(label, 13.0, Color32::PLACEHOLDER);

    let of = |galley: &Option<Arc<Galley>>| galley.as_ref().map_or(0.0, |g| g.size().x);
    let off_wide = if off.is_some() { of(&off) + 12.0 } else { 0.0 };
    let price_wide = if now.is_some() { of(&now).max(of(&before)) + 16.0 } else { 0.0 };
    let button_wide = label_line.size().x + 20.0;
    let ground = foot.with_max_x(foot.left() + (off_wide + price_wide + button_wide).ceil() + 4.0);
    p.rect_filled(ground, 4, if look.steam { Color32::BLACK } else { t.surface });
    let inside = ground.shrink(2.0);
    let mut x = inside.left();
    if let Some(off) = off {
        let place = Rect::from_min_size(pos2(x, inside.top()), vec2(off_wide, inside.height()));
        w::gradient_rounded(p, place, hex(0x77b84b), hex(0x77b84b).gamma_multiply(0.8), false, CornerRadius::same(2));
        s::galley(p, place.center(), Align::Center, off, hex(0xcffab2));
        x = place.right();
    }
    if let Some(now) = now {
        let right = x + price_wide - 8.0;
        let y = inside.center().y;
        if let Some(before) = before {
            s::galley(p, pos2(right, y - 7.0), Align::Max, before, hex(0x777777));
            s::galley(p, pos2(right, y + 6.0), Align::Max, now, blue);
        } else {
            s::galley(p, pos2(right, y), Align::Max, now, blue);
        }
        x += price_wide;
    }
    let place = inside.with_min_x(x);
    let resp = press(ui, id.with("page"), place, Role::Link, label);
    let (top, foot, color) = match (look.steam, resp.hovered()) {
        (true, true) => (hex(0x6ea3d8), hex(0x5c94cc).gamma_multiply(0.4), Color32::WHITE),
        (true, false) => (button, button.gamma_multiply(0.4), blue),
        (false, over) => (if over { w::mix(button, Color32::WHITE, 0.15) } else { button }, button, t.on_accent),
    };
    w::gradient_rounded(ui.painter(), place, top, foot, false, CornerRadius::same(2));
    s::galley(ui.painter(), place.center(), Align::Center, label_line, color);
    *open |= resp.clicked();
    ground.right()
}

/// The screenshots at the right: a large one, and three small ones that take its
/// place while the pointer is on them.
/// shortcut: Steam plays the trailer there first; the store's answer that Aurora
/// reads has no trailers. When it gets them, put the first one in front.
#[allow(clippy::too_many_arguments)]
fn pictures(ui: &Ui, t: &Theme, id: Id, place: Rect, high: f32, with_small: bool, known: &Details, open: &mut bool) {
    let shots = &known.screenshots[..known.screenshots.len().min(3)];
    if shots.is_empty() {
        return;
    }
    let edge = Stroke::new(1.0, if ui::steam(t) { hex(0x121318) } else { t.border });
    let small = |n: usize| {
        let wide = (place.width() - 6.0 * 2.0) / 3.0;
        Rect::from_min_size(pos2(place.left() + n as f32 * (wide + 6.0), place.top() + high + 4.0), vec2(wide, 37.0))
    };
    let mut front = 0;
    for (n, shot) in shots.iter().enumerate().filter(|_| with_small) {
        let rect = small(n);
        if ui.rect_contains_pointer(rect) {
            front = n;
        }
        picture(ui, t, rect, &shot.thumb, 4);
        ui.painter().rect_stroke(rect, 4, edge, StrokeKind::Inside);
    }
    let main = place.with_max_y(place.top() + high);
    picture(ui, t, main, &shots[front].full, 4);
    ui.painter().rect_stroke(main, 4, edge, StrokeKind::Inside);
    *open |= press(ui, id.with("shot"), main, Role::Link, &known.name).clicked();
}

// ---------- other pages ----------

/// Only pictures from Steam's servers load by themselves: any other server would
/// learn who reads the message.
fn safe(url: &str) -> Option<&str> {
    Some(url).filter(|url| crate::links::validate_http_url(url).is_some() && model::chat::url_host(url).is_some_and(model::chat::is_trusted_media_host))
}

/// A page with its picture, title and first words, and its address under them.
fn page(ui: &mut Ui, t: &Theme, card: &Card) -> Response {
    let look = look(t);
    let wide = ui.available_width().min(WIDEST).max(120.0);
    let inner = wide - 2.0 * PAD;
    let image = safe(&card.image);
    let image_wide = if image.is_some() { (inner * 0.4).min(256.0) } else { 0.0 };
    let image_high = (image_wide * 140.0 / 256.0).round();
    let text_left = PAD + image_wide + if image.is_some() { 16.0 } else { 0.0 };
    let text_wide = wide - text_left - 2.0 * PAD;
    let title = words(ui, &card.title, (14.0, 18.0), Color32::PLACEHOLDER, text_wide, 3);
    let about = words(ui, &card.about, (14.0, 18.0), look.words, text_wide, 6);
    let text_high = 16.0 + if card.title.is_empty() { 0.0 } else { title.size().y } + if card.about.is_empty() { 0.0 } else { 4.0 + about.size().y };
    let high = text_high.max(if image.is_some() { image_high + 12.0 } else { 0.0 });

    ui.add_space(6.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, high + 20.0 + 2.0 * PAD), Sense::click());
    ui.add_space(8.0);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {}", card.title, card.url)));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let id = resp.id;
    ui.painter().add(ground(t, rect, 0x575c68));
    let mut open = false;
    if let Some(image) = image.filter(|_| look.steam) {
        behind(ui, rect, image);
    }
    if let Some(image) = image {
        let place = Rect::from_min_size(rect.min + Vec2::splat(PAD), vec2(image_wide, image_high));
        picture(ui, t, place, &inline_url(image, image_wide, image_high, ui.ctx().pixels_per_point()), 6);
        let link = press(ui, id.with("picture"), place, Role::Link, &card.title);
        if link.hovered() {
            ui.painter().rect_filled(place, 6, Color32::from_white_alpha(20));
        }
        open |= link.clicked();
    }
    let at = rect.min + vec2(text_left + PAD, 2.0 * PAD);
    let place = Rect::from_min_size(at, title.size());
    let link = press(ui, id.with("title"), place, Role::Link, &card.title);
    ui.painter().galley(at, title, if link.hovered() && look.steam { Color32::WHITE } else { look.title });
    open |= link.clicked();
    ui.painter().galley(pos2(at.x, place.bottom() + if card.title.is_empty() { 0.0 } else { 4.0 }), about, look.words);

    // The host of the address, and all of it under the pointer.
    let foot = Rect::from_min_max(pos2(rect.left() + PAD, rect.bottom() - PAD - 20.0), rect.max - Vec2::splat(PAD));
    let place = foot.with_max_x(foot.right() - 24.0);
    let over = ui.rect_contains_pointer(foot);
    if look.steam {
        // Darker at the left, where the picture stands behind it.
        let fades = |p: Pos2| Color32::from_black_alpha((51.0 - 25.0 * ((p.x - place.left()) / place.width() / 0.3).min(1.0)) as u8);
        ui.painter().add(egui::Shape::mesh(s::shaded(place, columns(place), 1, 4.0, fades)));
    } else {
        ui.painter().rect_filled(place, 4, Color32::from_black_alpha(20));
    }
    let color = if !look.steam { t.text_dim } else if over { hex(0xb1e3f7) } else { hex(0x8fc3d8) };
    let line = if over {
        s::cut(ui.painter(), &card.url, w::font(12.0), color, place.width() - 8.0)
    } else {
        s::capitals(ui.painter(), super::chat_render::host(&card.url).as_deref().unwrap_or(&card.url), w::font(12.0), 1.0, color)
    };
    s::galley(&ui.painter().with_clip_rect(place.intersect(ui.clip_rect())), pos2(place.left() + 4.0, place.center().y), Align::Min, line, color);
    copy(ui, &look, id, pos2(foot.right() - 18.0, foot.top() + 1.0), &card.url);
    if open {
        open_link(ui.ctx(), t, &card.url);
    }
    resp
}

/// A file of the community: its picture as wide as the card, title and words.
/// shortcut: Steam also shows the votes there and takes one. Aurora has them on
/// the page of the file, which the card opens.
fn file(ui: &mut Ui, t: &Theme, card: &Card) -> Response {
    let look = look(t);
    let wide = ui.available_width().min(WIDEST).max(120.0);
    let ppp = ui.ctx().pixels_per_point();
    ui.add_space(6.0);
    let below = ui.painter().add(egui::Shape::Noop);
    let mut open = false;
    let inside = egui::Frame::new().inner_margin(PAD as i8).show(ui, |ui| {
        ui.set_width(wide - 2.0 * PAD);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if let Some(image) = safe(&card.image) {
            let wide = ui.available_width();
            open |= w::picture_fit_width(ui, t, &inline_url(image, wide, 480.0, ppp), wide, 480.0, 24.0).on_hover_cursor(CursorIcon::PointingHand).clicked();
        }
        let room = ui.available_width();
        for (text, color, rows, gap) in [(&card.title, Color32::PLACEHOLDER, 3, PAD), (&card.about, look.words, 6, 4.0)] {
            if text.is_empty() {
                continue;
            }
            ui.add_space(gap);
            let galley = words(ui, text, (14.0, 18.0), color, room, rows);
            let is_title = rows == 3;
            let (rect, resp) = ui.allocate_exact_size(galley.size(), if is_title { Sense::click() } else { Sense::hover() });
            let lit = is_title && resp.hovered() && look.steam;
            ui.painter().galley(rect.min, galley, if lit { Color32::WHITE } else { look.title });
            if is_title {
                resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &card.title));
                open |= resp.on_hover_cursor(CursorIcon::PointingHand).clicked();
            }
        }
    });
    let rect = inside.response.rect.with_max_x(inside.response.rect.left() + wide);
    let shape = ground(t, rect, 0x575c68);
    ui.painter().set(below, shape);
    ui.add_space(8.0);
    if open {
        open_link(ui.ctx(), t, &card.url);
    }
    ui.interact(rect, inside.response.id.with("card"), Sense::click())
}

/// Where one can offer a trade to the author of the message.
fn trade(ui: &mut Ui, t: &Theme, state: &State, from: SteamId, url: &str) -> Response {
    let look = look(t);
    let p = state.persona(from);
    let name = p.display_name();
    let mine = from == state.steam_id;
    let face = if mine { 36.0 } else { 66.0 };
    let wide = ui.available_width().min(656.0);
    let label = t!("Send {name} a trade offer", name = name);
    let button = ui.painter().layout_no_wrap(label.clone(), w::font(14.0), Color32::WHITE);
    let button_wide = (button.size().x + 32.0).min(wide - 64.0);
    // In a narrow chat the button goes under the words.
    let left = face + 32.0;
    let beside = wide - left - button_wide - 32.0 > 170.0;
    let high = 32.0 + face.max(40.0) + if beside { 0.0 } else { 40.0 };
    ui.add_space(6.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
    ui.add_space(8.0);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, t!("{name} is accepting trades", name = name)));
    if look.steam {
        let light = rect.lerp_inside(vec2(0.2, 0.2));
        let dim = if mine { 0.5 } else { 1.0 };
        ui.painter().add(s::shaded(rect, columns(rect), 6, 8.0, |at| {
            let d = (at - light).length() / 256.0;
            if d < 0.5 { w::mix(hex(0x3d444e), hex(0x292c33), d * 2.0) } else { w::mix(hex(0x292c33), hex(0x24272e), d * 2.0 - 1.0) }.gamma_multiply(dim)
        }));
    } else {
        ui.painter().add(ground(t, rect, 0));
    }
    let picture_at = Rect::from_min_size(rect.min + Vec2::splat(16.0), Vec2::splat(face));
    picture(ui, t, picture_at, &art::avatar(p.avatar_hash.as_deref()), 4);
    ui.painter().rect_stroke(picture_at, 4, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);
    let badge = picture_at.right_bottom() - Vec2::splat(if mine { 5.0 } else { 8.0 });
    let badge_size = if mine { 9.0 } else { 16.0 };
    ui.painter().circle_filled(badge, badge_size, hex(0x179cfd));
    glyphs::paint(ui, Rect::from_center_size(badge, Vec2::splat(badge_size * 1.25)), glyphs::SWAP, Color32::WHITE);

    let room = rect.right() - 16.0 - rect.left() - left - if beside { button_wide + 16.0 } else { 0.0 };
    let x = rect.left() + left;
    let y = rect.top() + 16.0 + face.max(40.0) / 2.0;
    let color = if look.steam { hex(0xb5bec8) } else { t.text };
    s::galley(ui.painter(), pos2(x, y - 11.0), Align::Min, s::cut(ui.painter(), &t!("{name} is accepting trades", name = name), w::font(14.0), color, room), color);
    let line = s::cut(ui.painter(), &format!("{} {url}", t!("Trade Offer URL:")), w::font(12.0), look.words, room - 22.0);
    let end = s::galley(ui.painter(), pos2(x, y + 10.0), Align::Min, line, look.words).right();
    copy(ui, &look, resp.id, pos2(end + 4.0, y + 1.0), url);

    let corner = if beside { pos2(rect.right() - 16.0 - button_wide, y - 16.0) } else { pos2(rect.right() - 16.0 - button_wide, rect.bottom() - 48.0) };
    let place = Rect::from_min_size(corner, vec2(button_wide, 32.0));
    let send = press(ui, resp.id.with("offer"), place, Role::Button, &label);
    let (a, b) = match (look.steam, send.hovered()) {
        (true, false) => (hex(0x15a2fe), hex(0x3647e9)),
        (true, true) => (hex(0x33c0ff), hex(0x4a91ff)),
        (false, over) => [t.accent; 2].map(|c| if over { w::mix(c, Color32::WHITE, 0.15) } else { c }).into(),
    };
    w::gradient_rounded(ui.painter(), place, a, b, true, CornerRadius::same(3));
    let button = s::cut(ui.painter(), &label, w::font(14.0), Color32::WHITE, button_wide - 16.0);
    s::galley(ui.painter(), place.center(), Align::Center, button, Color32::WHITE);
    if send.on_hover_text(url).clicked() {
        open_link(ui.ctx(), t, url);
    }
    resp
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What the store would have said about `app`, for a test that draws its card.
    pub fn know(app: u32, details: Result<Details, ()>) {
        STORE.lock().unwrap().insert((app, i18n::language().steam_name()), Asked { found: Some(details.map(Arc::new)), ..Default::default() });
    }

    /// The apps that the store is asked about now.
    pub fn asked() -> Vec<u32> {
        STORE.lock().unwrap().iter().filter(|(_, asked)| asked.runs).map(|((app, _), _)| *app).collect()
    }

    #[test]
    fn the_store_is_asked_again_when_it_did_not_answer() {
        let of = |error| Asked::<()>::answer(Ok(Err(error)));
        let long_ago = |asked: Asked<()>| Asked { failed: asked.failed.and_then(|at| at.checked_sub(AGAIN)), ..asked };
        let busy = || of(store::Error::Unexpected("429".into()));
        assert!(!busy().is_due() && long_ago(busy()).is_due());
        assert!(!long_ago(of(store::Error::NotFound(1))).is_due(), "it does not have the app");
        assert!(!Asked { runs: true, ..long_ago(busy()) }.is_due(), "one question at a time");
        assert!(!Asked::answer(Ok(Ok(()))).is_due() && Asked::<()>::default().is_due());
    }

    /// What the store would have found for `name`.
    pub fn know_games(name: &str, games: &[(u32, &str)]) {
        let found = games.iter().map(|(app, name)| (*app, (*name).into())).collect();
        GAMES.lock().unwrap().insert((name.into(), i18n::language().steam_name()), Asked { found: Some(Ok(found)), ..Default::default() });
    }

    /// Draws `add` twice, with the pointer at `at`, pressed in the second frame.
    fn click(at: Option<Pos2>, mut add: impl FnMut(&mut Ui)) -> egui::FullOutput {
        let ctx = Context::default();
        let mut out = egui::FullOutput::default();
        let press = |pressed| egui::Event::PointerButton { pos: at.unwrap_or_default(), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let frames = if let Some(at) = at { vec![vec![egui::Event::PointerMoved(at)], vec![], vec![press(true)], vec![press(false)]] } else { vec![vec![]] };
        for events in frames {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(700.0, 600.0)));
            out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| add(ui));
            out.textures_delta.clear();
        }
        out
    }

    fn texts(out: &egui::FullOutput) -> Vec<String> {
        fn of(shape: &egui::Shape, all: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => all.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| of(s, all)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        out.shapes.iter().for_each(|s| of(&s.shape, &mut all));
        all
    }

    fn game() -> Details {
        Details { name: "Zork".into(), developers: vec!["Infocom".into()], release_date: "1 Jan, 1980".into(), short_description: "Lamp and sword.".into(), price_text: Some("$5.99".into()), ..Default::default() }
    }

    fn steam() -> Theme {
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::default() }
    }

    #[test]
    fn a_store_card_tells_of_the_game_and_opens_its_page() {
        know(900_001, Ok(game()));
        let card = Card::store("https://store.steampowered.com/app/900001/").unwrap();
        for t in [Theme::default(), steam()] {
            let mut size = Vec2::ZERO;
            let mut draw = |ui: &mut Ui| size = super::draw(ui, &t, &State::default(), 1, &card).unwrap().rect.size();
            let seen = texts(&click(None, &mut draw));
            for text in ["Zork", "from Infocom", "Release Date: 1 Jan, 1980", "Lamp and sword.", "$5.99", "View Store Page"] {
                assert!(seen.iter().any(|s| s == text), "{text}: {seen:?}");
            }
            // The name is a link to the page.
            let out = click(Some(pos2(190.0, 40.0)), &mut draw);
            assert!(out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::OpenUrl(url) if url.url == card.url)));
            assert_eq!(size, vec2(WIDEST, STORE_HIGH));
        }
    }

    #[test]
    fn a_game_with_hidden_content_shows_only_its_name() {
        know(900_002, Ok(Details { content_descriptors: vec![1, 3], ..game() }));
        let card = Card::store("https://store.steampowered.com/app/900002/").unwrap();
        let seen = texts(&click(None, |ui| _ = draw(ui, &steam(), &State::default(), 1, &card)));
        assert!(seen.iter().any(|s| s == "Zork") && seen.iter().any(|s| s == "Proceed to Store Page Anyway") && !seen.iter().any(|s| s == "Lamp and sword."), "{seen:?}");
    }

    #[test]
    fn an_unknown_game_or_a_borrowed_trade_link_has_no_card() {
        know(900_003, Err(()));
        let trade = Card { of: CardOf::Trade(5), url: "https://steamcommunity.com/tradeoffer/new/?partner=5&token=a".into(), title: String::new(), about: String::new(), image: String::new() };
        click(None, |ui| {
            let state = State::default();
            assert!(draw(ui, &steam(), &state, 1, &Card::store("https://store.steampowered.com/app/900003/").unwrap()).is_none());
            assert!(draw(ui, &steam(), &state, model::account_to_steam_id(6), &trade).is_none());
            assert!(draw(ui, &steam(), &state, model::account_to_steam_id(5), &trade).is_some());
        });
    }

    #[test]
    fn pictures_of_other_servers_stay_out() {
        assert!(safe("https://images.steamusercontent.com/ugc/1/a.png").is_some());
        for url in ["https://i.example/a.png", "https://steamusercontent.com.evil.example/a.png", "file:///etc/passwd", ""] {
            assert!(safe(url).is_none(), "{url}");
        }
        let of = |of| Card { of, url: "https://example.org/news/1".into(), title: "A page".into(), about: "Its words".into(), image: "https://i.example/a.png".into() };
        for card in [of(CardOf::Page), of(CardOf::File)] {
            let seen = texts(&click(None, |ui| _ = draw(ui, &steam(), &State::default(), 1, &card)));
            assert!(seen.iter().any(|s| s == "A page") && seen.iter().any(|s| s == "Its words"), "{seen:?}");
        }
    }
}
