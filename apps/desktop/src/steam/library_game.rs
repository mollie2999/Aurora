//! The page of a game: picture, play bar, details, links. What is under them
//! is in `library_game_feed.rs` (left) and `library_game_side.rs` (right).
//! Places and colors were read off pictures of the Steam client at scale 1.

use model::parental::Feature;
use super::*;
use crate::steam::glyphs::{self, Glyph};
use egui::epaint::Vertex;
use egui::{AsIdSalt, Mesh, Painter, Pos2, Response, Role, TextureHandle, UiBuilder, Vec2, WidgetInfo};
use ui::steam_style::{self as s, hex};

#[path = "library_game_activity.rs"]
mod activity;
#[path = "library_game_feed.rs"]
mod feed;
#[path = "library_game_logo.rs"]
mod logo;
#[path = "library_game_remote.rs"]
mod remote;
pub(super) use remote::{There, status as pc_status};
#[path = "library_game_side.rs"]
mod side;

/// The right end of the page belongs to the scroll bar.
const GUTTER: f32 = 12.0;
/// The page area is called narrow up to this width, its scroll bar included,
/// and very narrow up to the second one.
const NARROW: f32 = 884.0;
const VERY_NARROW: f32 = 600.0;
/// Height of the play bar: normal, and small or stuck to the top.
const BAR: [f32; 2] = [62.0, 48.0];
/// Space at the left and right of the bar, the details and the links.
const SIDE: f32 = 20.0;
/// The button at the bottom shows once this much is scrolled away.
const TO_TOP: f32 = 386.0;
/// Titles of the sections.
const TITLE: Color32 = hex(0x94a1a6);
/// Links at the bottom of a box.
const LINK: Color32 = hex(0x8c9193);
/// Labels of the details.
const LABEL: Color32 = hex(0x808486);
const SQUARE: CornerRadius = CornerRadius::ZERO;

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    /// Games whose details are open. Steam forgets it when it closes, too.
    details: BTreeSet<AppId>,
    /// Non-Steam games whose details were closed: theirs are open at first.
    closed: BTreeSet<AppId>,
    /// Height of the open details, as the last frame had it.
    details_height: f32,
    /// Go back to the top of the page.
    jump: bool,
    /// What had the keyboard in the last frame.
    focus: Option<egui::Id>,
    /// What the store says about the games opened so far.
    store: HashMap<AppId, StoreSlot>,
    /// The blurred picture behind the page, as it is and with stronger colors.
    glow: Option<(String, [TextureHandle; 2])>,
    /// The Proton line of the details: game, when it was worked out, text.
    proton: Option<(AppId, std::time::Instant, String)>,
    /// The logo that is being placed.
    logo: Option<logo::Edit>,
    feed: feed::State,
    side: side::State,
    remote: remote::State,
}

/// Filled in the background: the answer, or when it failed.
type StoreSlot = Arc<Mutex<Option<Result<Arc<store::Details>, std::time::Instant>>>>;
/// Seconds until the page looks again whether another computer has sent its saves.
const CLOUD_AGAIN: u64 = 300;
/// How long after a failure the store is asked again.
const STORE_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// The game on the page: one of the account or a non-Steam one.
struct Shown {
    id: AppId,
    name: String,
    icon: Option<String>,
    installed: Option<InstalledGame>,
    owned: Option<model::OwnedApp>,
    /// A non-Steam game, `id` is Aurora's own for it.
    custom: Option<CustomGame>,
}

impl Shown {
    fn category(&self, ids: &[u32]) -> bool {
        self.owned.as_ref().is_some_and(|o| ids.iter().any(|c| o.categories.contains(c)))
    }
}

/// What the main button does now. The first line of the game's menu is the
/// same button.
pub(super) struct Primary {
    pub label: &'static str,
    pub look: s::Action,
    /// Nothing can be done: the button is dead.
    pub dead: bool,
    pub press: Press,
    status: Option<Status>,
    /// It is for another computer.
    far: Option<remote::Far>,
}

/// What is going on with the game, beside the main button.
struct Status {
    text: String,
    /// The line under it, when `part` does not stand there.
    about: String,
    /// How much is done.
    part: Option<f32>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Press {
    /// [`Library::run_main_action`].
    Main,
    Install,
    /// End the game, after a question.
    AskStop,
    /// End its start.
    Stop,
    CancelCheck,
    /// Out of the queue, at once.
    First,
    Buy,
    /// Ask this computer for something.
    Far(u64, client::client_comm::Ask),
}

/// A title and a value beside the main button.
struct Field {
    glyph: Option<Glyph>,
    title: String,
    value: String,
    color: Option<Color32>,
    tip: String,
    /// Achievements have a bar after their value.
    part: Option<f32>,
    click: Option<FieldClick>,
}

#[derive(Clone, Copy)]
enum FieldClick {
    SyncCloud,
    CloudElsewhere,
    Properties(props::PropTab),
}

fn white(alpha: u8) -> Color32 {
    Color32::from_white_alpha(alpha)
}

/// 0 at rest, 1 under the pointer or with the keyboard.
fn over(ui: &Ui, resp: &Response, seconds: f32) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered() || resp.has_focus(), seconds)
}

/// Something to click on at `rect`, with its name for screen readers.
fn spot(ui: &Ui, id: impl AsIdSalt, rect: Rect, name: &str) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A number as the language writes it, with at most `places` decimals.
fn number(value: f64, places: usize) -> String {
    use i18n::Lang::*;
    let text = format!("{value:.places$}");
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let (point, group) = match i18n::language() {
        English | Chinese => (".", ","),
        French => (",", "\u{202f}"),
        Russian => (",", "\u{a0}"),
        // Four digits stay together in Spanish.
        Spanish => (",", if whole.len() > 4 { "." } else { "" }),
    };
    let whole = crate::builtin::store::thousands(whole.parse().unwrap_or(0)).replace(',', group);
    let part = part.trim_end_matches('0');
    if part.is_empty() { whole } else { format!("{whole}{point}{part}") }
}

/// Play time as the page has it: minutes up to two hours, then hours.
fn played(minutes: u64) -> String {
    if minutes < 120 { t!("{n} minutes", n = minutes) } else { t!("{n} hours", n = number(minutes as f64 / 60.0, 1)) }
}

/// A size with two decimals, as Steam writes it.
fn size(bytes: u64) -> String {
    let units = [t!("KB"), t!("MB"), t!("GB"), t!("TB")];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{} {}", number(value, 2), units[unit])
}

/// Seconds since 1970.
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The day of `time`: today, yesterday, or the date, without the year if it
/// is this one. `long`: the month in full.
/// shortcut: days begin at midnight UTC, as in `ui::date`; when that one
/// learns the local time, use it here too.
fn day(time: u64, now: u64, long: bool) -> String {
    const DAY: u64 = 86_400;
    match (now / DAY).checked_sub(time / DAY) {
        Some(0) => return t!("Today|steam").to_owned(),
        Some(1) => return t!("Yesterday|steam").to_owned(),
        _ => {}
    }
    let (year, month, day) = ui::calendar_date(time);
    let this_year = year == ui::calendar_date(now).0;
    let long = long && this_year;
    let months = if long {
        // As they stand after a day: Russian has another ending there.
        [
            t!("January|day"), t!("February|day"), t!("March|day"), t!("April|day"), t!("May|day"), t!("June|day"),
            t!("July|day"), t!("August|day"), t!("September|day"), t!("October|day"), t!("November|day"), t!("December|day"),
        ]
    } else {
        [t!("Jan"), t!("Feb"), t!("Mar"), t!("Apr"), t!("May"), t!("Jun"), t!("Jul"), t!("Aug"), t!("Sep"), t!("Oct"), t!("Nov"), t!("Dec")]
    };
    written(i18n::language(), months[month as usize - 1], day, (!this_year).then_some(year), long)
}

/// A day of the month as a language writes it; `long`: `month` is the full name.
fn written(lang: i18n::Lang, month: &str, day: u32, year: Option<i64>, long: bool) -> String {
    use i18n::Lang::*;
    match (lang, year) {
        (English, None) => format!("{month} {day}"),
        (English, Some(year)) => format!("{month} {day}, {year}"),
        (Chinese, None) => format!("{month}{day}日"),
        (Chinese, Some(year)) => format!("{year}年{month}{day}日"),
        (Spanish, None) if long => format!("{day} de {month}"),
        (_, None) => format!("{day} {month}"),
        (_, Some(year)) => format!("{day} {month} {year}"),
    }
}

/// Bands of color from top to bottom: each stop is a distance from the top of
/// `rect` and the color there.
fn bands(p: &Painter, rect: Rect, stops: &[(f32, Color32)]) {
    for pair in stops.windows(2) {
        let band = Rect::from_min_max(pos2(rect.left(), rect.top() + pair[0].0), pos2(rect.right(), rect.top() + pair[1].0));
        w::gradient(p, band, pair[0].1, pair[1].1, false);
    }
}

fn rgba(rgb: u32, alpha: f32) -> Color32 {
    hex(rgb).gamma_multiply(alpha)
}

/// `texture` over `rect`, at each point as strong as `alpha` says; `xs` and
/// `ys` are where that changes, 0 to 1 over the rectangle.
fn faded(p: &Painter, texture: egui::TextureId, rect: Rect, uv: Rect, xs: &[f32], ys: &[f32], alpha: impl Fn(f32, f32) -> f32) {
    let mut mesh = Mesh::with_texture(texture);
    for &y in ys {
        for &x in xs {
            let at = vec2(x, y);
            let color = white((255.0 * alpha(x, y).clamp(0.0, 1.0)).round() as u8);
            mesh.vertices.push(Vertex { pos: rect.lerp_inside(at), uv: uv.lerp_inside(at), color });
        }
    }
    let row = xs.len() as u32;
    for j in 0..ys.len() as u32 - 1 {
        for i in 0..row - 1 {
            let a = j * row + i;
            mesh.add_triangle(a, a + 1, a + row);
            mesh.add_triangle(a + 1, a + row, a + row + 1);
        }
    }
    p.add(mesh);
}

/// The ground of the page: lit a little left of and over its middle. It does
/// not move when the page is scrolled.
fn ground(p: &Painter, area: Rect) {
    let light = area.lerp_inside(vec2(0.45, 0.35));
    p.add(s::shaded(area, 24, 24, 0.0, |at| {
        let d = ((at - light) / area.size()).length();
        w::mix(hex(0x2c323d), hex(0x151616), d)
    }));
}

/// The fill of the boxes: light from their bottom edge, and a thin edge that
/// shines at the top and at the right.
fn glass(rect: Rect, stops: [Color32; 3]) -> egui::Shape {
    let light = rect.lerp_inside(vec2(0.64, 0.95));
    let fill = s::shaded(rect, 16, 16, 0.0, |at| {
        let d = at - light;
        let d = vec2(d.x / rect.width(), d.y / (0.8 * rect.height()).max(1.0)).length();
        if d < 0.4 { w::mix(stops[0], stops[1], d / 0.4) } else { w::mix(stops[1], stops[2], (d - 0.4) / 0.6) }
    });
    let line = |rect: Rect, alpha: u8| egui::Shape::rect_filled(rect, SQUARE, white(alpha));
    egui::Shape::Vec(vec![
        fill.into(),
        line(rect.with_max_y(rect.top() + 1.0), 26),
        line(rect.with_min_x(rect.right() - 1.0), 18),
        line(rect.with_max_x(rect.left() + 1.0), 8),
        line(rect.with_min_y(rect.bottom() - 1.0), 6),
    ])
}

/// [`glass`] of the boxes at the right.
const BOX: [Color32; 3] = [
    Color32::from_rgba_unmultiplied_const(0x99, 0xae, 0xcc, 0x4d),
    Color32::from_rgba_unmultiplied_const(0x7d, 0x96, 0xb8, 0x21),
    Color32::from_rgba_unmultiplied_const(0x53, 0x68, 0x68, 0x1a),
];

/// The title of a section, in lines 20 points high with 6 under them.
fn title(ui: &mut Ui, text: &str) {
    let format = egui::TextFormat { extra_letter_spacing: 1.0, line_height: Some(20.0), ..egui::TextFormat::simple(w::font(14.0), TITLE) };
    let mut job = egui::text::LayoutJob::single_section(text.to_uppercase(), format);
    job.wrap.max_width = ui.available_width();
    let text = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0 * text.rows.len() as f32), Sense::hover());
    s::galley(ui.painter(), rect.min + vec2(0.0, 10.0), Align::Min, text, TITLE);
    ui.add_space(6.0);
}

/// A link of 13 points with a fill under the pointer. `right`: its right edge
/// is at `at`, otherwise its left one; `at.y` is its middle. It wraps where it
/// is wider than `ui`.
fn link(ui: &Ui, id: impl AsIdSalt, at: Pos2, right: bool, label: &str, rest: Color32) -> Response {
    let (text, more) = link_text(ui, label);
    let size = vec2(text.size().x.ceil() + 24.0, 24.0 + more);
    let left = if right { at.x - size.x } else { at.x };
    let rect = Rect::from_min_size(pos2(left, at.y - size.y / 2.0), size);
    let resp = spot(ui, id, rect, label);
    let k = over(ui, &resp, 0.2);
    ui.painter().rect_filled(rect, CornerRadius::same(2), Color32::from_rgba_unmultiplied(0x65, 0x71, 0x80, (0x5b as f32 * k) as u8));
    // Placed by the middle of its first line.
    s::galley(ui.painter(), rect.center() - vec2(0.0, more / 2.0), Align::Center, text, w::mix(rest, Color32::WHITE, k));
    s::focus(ui, &resp, rect, 2);
    resp
}

/// The text of a [`link`], and what it is higher than one line.
fn link_text(ui: &Ui, label: &str) -> (Arc<egui::Galley>, f32) {
    let text = ui.painter().layout(label.to_owned(), w::font(13.0), Color32::PLACEHOLDER, (ui.max_rect().width() - 24.0).max(60.0));
    let rows = text.rows.len().max(1) as f32;
    let more = text.size().y * (rows - 1.0) / rows;
    (text, more)
}

/// One line of text that ends in three dots where `width` does.
fn cut(p: &Painter, text: &str, font: egui::FontId, spacing: f32, width: f32) -> Arc<egui::Galley> {
    let format = egui::TextFormat { extra_letter_spacing: spacing, ..egui::TextFormat::simple(font, Color32::PLACEHOLDER) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    p.layout_job(job)
}

/// A small "?" that explains the title before it.
fn question_mark(ui: &Ui, id: &str, place: Rect, text: &str) {
    let p = ui.painter();
    p.circle_filled(place.center(), 8.0, white(0x40));
    s::line(p, place.center(), Align::Center, "?", w::font_bold(11.0), Color32::WHITE);
    ui.interact(place, ui.scope_id().with(id), Sense::hover()).on_hover_text(text);
}

/// Text of 13 or 14 points that wraps, its lines `height` apart. Returns where it ends.
fn paragraph(p: &Painter, at: Pos2, width: f32, text: &str, font: egui::FontId, height: f32, color: Color32, most: usize) -> f32 {
    let format = egui::TextFormat { line_height: Some(height), ..egui::TextFormat::simple(font, color) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap = egui::text::TextWrapping { max_width: width.max(20.0), max_rows: most, ..Default::default() };
    let galley = p.layout_job(job);
    let end = at.y + galley.size().y;
    p.galley(at, galley, color);
    end
}

/// Where the logo stands in the `room` for it: at the place from the game's
/// app info, else in the lower left quarter.
fn logo_place(room: Rect, place: Option<&model::LogoPlace>) -> (Rect, Align2) {
    let (pin, width, height) = place.map_or(("BottomLeft", 50.0, 50.0), |p| (p.pin.as_str(), p.width, p.height));
    let align = match pin {
        "UpperLeft" => Align2::LEFT_TOP,
        "UpperCenter" => Align2::CENTER_TOP,
        "CenterCenter" => Align2::CENTER_CENTER,
        "BottomCenter" => Align2::CENTER_BOTTOM,
        _ => Align2::LEFT_BOTTOM,
    };
    (align.align_size_within_rect(room.size() * vec2(width, height) / 100.0, room), align)
}

/// How much of the picture is left at `t` of the way over one of its edges.
fn edge(t: f32) -> f32 {
    1.0 - t.clamp(0.0, 1.0).powf(2.2)
}

impl Library {
    /// A game of the account, installed or not.
    pub(crate) fn steam_game_page(&mut self, id: AppId, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        if self.steam_album_page(id, ui, ctx) {
            let name = ctx.state.app_name(id).unwrap_or_default().to_owned();
            if !self.in_background(ui, t) {
                let installed = ctx.local.games.iter().find(|g| g.app_id == id).cloned();
                self.dialogs(ui, t, ctx, id, &name, installed.as_ref());
            }
            return true;
        }
        let owned = ctx.state.apps.as_ref().and_then(|apps| apps.get(&id)).filter(|app| !app.is_dlc());
        let mut installs = ctx.local.games.iter().filter(|game| game.app_id == id);
        // The same copy as `entries()` takes: see `Library::game_page`.
        let installed = if owned.is_some() { installs.next_back() } else { installs.next() };
        let Some(name) = owned.map(|app| &app.name).or_else(|| installed.map(|game| &game.name)) else {
            self.selected = None;
            return true;
        };
        let icon = owned.and_then(|o| o.icon.as_deref()).map(|hash| art::icon(id, hash));
        let game = Shown { id, name: name.clone(), icon, installed: installed.cloned(), owned: owned.cloned(), custom: None };
        self.steam_look_at_pcs(ui, ctx);
        self.steam_page_of(&game, ui, t, ctx);
        if !self.in_background(ui, t) {
            self.dialogs(ui, t, ctx, id, &game.name, game.installed.as_ref());
        }
        true
    }

    /// A non-Steam game, by its place in `Library::custom`.
    pub(crate) fn steam_custom_page(&mut self, index: usize, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        self.backfill_shortcuts(ctx);
        let Some(custom) = self.custom.get(index).cloned() else {
            self.custom_selected = None;
            return true;
        };
        let icon = props::custom_art(custom.id, "icon").or_else(|| props::custom_art(custom.id, "capsule"));
        let game = Shown { id: custom.id, name: custom.name.clone(), icon, installed: None, owned: None, custom: Some(custom) };
        self.steam_page_of(&game, ui, t, ctx);
        true
    }

    /// A post of the activity feed, opened.
    pub(crate) fn steam_reader(&mut self, _ui: &mut Ui, _t: &Theme) -> bool {
        false // no picture of Steam's to follow: the reader of the old page, with Steam's controls
    }

    /// An account signed in: what the session knew is gone, so the pages ask for it again.
    pub(crate) fn steam_signed_in(&mut self) {
        self.cloud_checked.clear();
        self.steam.game.store.retain(|_, slot| !matches!(&*slot.lock().unwrap(), Some(Err(_))));
        self.steam.game.feed.asked.clear();
        self.steam.game.side.asked.clear();
    }

    fn steam_page_of(&mut self, game: &Shown, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let area = ui.available_rect_before_wrap();
        ground(ui.painter(), area);
        ui.painter().rect_filled(area.with_min_x(area.right() - GUTTER), SQUARE, rgba(0x2d3440, 0.3));
        s::library_scroll_bar(ui);
        let scroll = egui::ScrollArea::vertical().id_salt(("steam-game", game.id)).auto_shrink([false, false]);
        let jump = std::mem::take(&mut self.steam.game.jump);
        let shown = scroll.show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // The gutter stays free on a page that is too short to scroll.
            let (top, width) = (ui.cursor().min, area.width() - GUTTER);
            ui.set_max_width(width);
            let narrow = width + GUTTER <= NARROW;
            let hero = Rect::from_min_size(top, vec2(width, ((width + GUTTER) / 3.0).min(320.0).round()));
            let bar = Rect::from_min_size(hero.left_bottom(), vec2(width, BAR[narrow as usize]));
            // First, so that the keyboard comes to it first; in a layer of its
            // own, so that it lies over what is scrolled under it.
            let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("bar"));
            ui.ctx().set_sublayer(ui.layer_id(), layer);
            let mut above = ui.new_child(UiBuilder::new().id_salt("bar").layer_id(layer).max_rect(bar));
            self.steam_bar(&mut above, game, bar, narrow, ctx);
            self.steam_hero(ui, game, hero);
            ui.allocate_space(vec2(width, hero.height() + bar.height()));
            self.steam_details(ui, game, t, ctx);
            if game.custom.is_none() {
                self.family_line(ui, t, ctx, game.id);
                self.steam_links(ui, game, ctx);
            }
            ui.add_space(20.0);
            self.steam_body(ui, game, t, ctx);
            ui.add_space(20.0);
            if jump {
                ui.scroll_to_rect(hero, Some(Align::TOP));
            }
            // What the keyboard comes to on the page is shown, and not under the bar.
            let focus = ui.memory(|m| m.focused());
            if focus != std::mem::replace(&mut self.steam.game.focus, focus)
                && let Some(resp) = focus.and_then(|id| ui.ctx().read_response(id)).filter(|r| r.layer_id == ui.layer_id() && hero.x_range().contains(r.rect.center().x))
            {
                ui.scroll_to_rect(resp.rect.expand2(vec2(0.0, BAR[1] + 12.0)), None);
            }
        });
        self.steam.game.jump |= to_top(ui, area.with_max_x(area.right() - GUTTER), shown.state.clamped_offset().y > TO_TOP);
    }

    /// Two columns, or the right one over the left one when there is no room.
    fn steam_body(&mut self, ui: &mut Ui, game: &Shown, t: &Theme, ctx: &mut Ctx) {
        let row = ui.available_rect_before_wrap();
        let inner = row.width() - 20.0;
        let column = |ui: &mut Ui, id: &str, left: f32, top: f32, width: f32| {
            let rect = Rect::from_min_size(pos2(left, top), vec2(width.max(100.0), f32::INFINITY));
            let mut ui = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
            ui.set_width(rect.width());
            ui
        };
        // Only the right column is there for a non-Steam game.
        let steam = game.custom.is_none();
        let mut end = row.top();
        if row.width() + GUTTER <= VERY_NARROW {
            let mut side = column(ui, "side", row.left() + SIDE, end, row.width() - 2.0 * SIDE);
            self.steam_side(&mut side, game, t, ctx);
            end = side.min_rect().bottom();
            if steam {
                let mut feed = column(ui, "feed", row.left() + SIDE, end, row.width() - 2.0 * SIDE);
                self.steam_feed(&mut feed, game, t, ctx);
                end = feed.min_rect().bottom();
            }
        } else {
            let right = (0.33 * inner).round();
            let gap = if row.width() + GUTTER <= NARROW { 22.0 } else { 32.0 };
            if steam {
                let mut feed = column(ui, "feed", row.left() + SIDE, end, inner - right - gap - 10.0);
                self.steam_feed(&mut feed, game, t, ctx);
                end = feed.min_rect().bottom();
            }
            let mut side = column(ui, "side", row.right() - right, row.top(), right - 20.0);
            self.steam_side(&mut side, game, t, ctx);
            end = end.max(side.min_rect().bottom());
        }
        if steam {
            let mut below = column(ui, "community", row.left() + SIDE, end + 40.0, row.width() - 2.0 * SIDE);
            // Without it, room for the button at the bottom of the window.
            end = if self.steam_community(&mut below, game, ctx) { below.min_rect().bottom() } else { end + 20.0 };
        }
        ui.allocate_space(vec2(row.width(), end - row.top()));
    }

    // ---------- picture ----------

    /// The picture with the logo of the game, and its light on the page below.
    fn steam_hero(&mut self, ui: &mut Ui, game: &Shown, rect: Rect) {
        let web = |url: fn(AppId) -> String| game.custom.is_none().then(|| url(game.id));
        let art = |kind: &str, url| props::custom_art(game.id, kind).or_else(|| web(url)).unwrap_or_default();
        let (hero, logo, header) = (art("hero", art::hero), art("logo", art::logo), web(art::header).unwrap_or_default());
        let urls = [hero.as_str(), header.as_str()];
        let p = ui.painter().clone();
        let has = |url: &str| !url.is_empty() && w::image_state(ui, url) != w::ImageState::Missing;
        let everywhere: &[f32] = &[0.0, 1.0];

        // The light: the blurred picture upside down under the bar, as it is behind the picture.
        match urls.into_iter().find(|u| has(u)) {
            Some(url) => self.steam_glow(ui, url),
            None => self.steam.game.glow = None,
        }
        if let Some((_, [plain, strong])) = &self.steam.game.glow {
            let below = Rect::from_min_size(rect.left_bottom(), vec2(rect.width(), 2.0 * rect.height()));
            let upside_down = Rect::from_min_max(pos2(0.0, 1.0), pos2(1.0, 0.0));
            faded(&p, strong.id(), below, upside_down, everywhere, everywhere, |_, y| 0.2 * (1.0 - y));
            let behind = Rect::from_min_size(rect.min, vec2(rect.width(), 1.3 * rect.height()));
            faded(&p, plain.id(), behind, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), everywhere, everywhere, |_, y| 1.0 - y);
        }

        // The picture goes on under the play bar and fades there. It is wider
        // than the page, so that its sides fade in a very wide window only.
        let place = Rect::from_center_size(pos2(rect.center().x, rect.top() + 0.6 * rect.height()), vec2((rect.width() + 128.0).min(1660.0), 1.2 * rect.height()));
        if let Some(texture) = has(&hero).then(|| w::cover_texture(ui, &[&hero], place.size())).flatten() {
            let (have, want) = (texture.size.x / texture.size.y, place.width() / place.height());
            let shown = vec2((want / have).min(1.0), (have / want).min(1.0));
            let uv = Rect::from_center_size(pos2(0.5, 0.5), shown);
            let xs = [0.0, 0.025, 0.05, 0.075, 0.1, 0.125, 0.875, 0.9, 0.925, 0.95, 0.975, 1.0];
            let ys = [0.0, 0.72, 0.76, 0.8, 0.84, 0.88, 0.92, 0.96, 1.0];
            faded(&p, texture.id, place, uv, &xs, &ys, |x, y| edge(1.0 - x.min(1.0 - x) / 0.125) * edge((y - 0.72) / 0.28));
        }
        let veil = Rect::from_min_size(rect.left_bottom(), vec2(rect.width(), 450.0));
        bands(&p, veil, &[(0.0, rgba(0x272c35, 0.1)), (82.0, rgba(0x272c35, 0.7)), (360.0, rgba(0x272c35, 0.3)), (450.0, Color32::TRANSPARENT)]);

        let room = Rect::from_min_size(rect.min + vec2(26.0, 16.0), vec2(rect.width() - 52.0, 0.85 * (rect.height() - 32.0)));
        let own = self.steam_logo_place(game.id);
        let (place, align) = logo_place(room, own.as_ref().or_else(|| game.owned.as_ref()?.logo.as_ref()));
        if !(has(&logo) && w::paint_contain(ui, place, &logo, align)) && !has(&logo) {
            let text = p.layout(game.name.clone(), w::font_bold(36.0), Color32::WHITE, room.width());
            p.galley(room.left_bottom() - vec2(0.0, text.size().y), text, Color32::WHITE);
        }

        // Only for its menu: the keyboard has nothing to do here.
        let resp = ui.interact(rect, ui.scope_id().with("hero"), Sense::CLICK);
        let logo_shows = has(&logo);
        if self.steam_logo_edited(game.id) {
            self.steam_logo_tools(ui, game.id, rect, room, place);
        } else {
            self.steam_collection_marks(ui, game, rect);
        }
        resp.context_menu(|ui| {
            for (kind, set, clear) in [
                ("hero", t!("Set Custom Background"), t!("Clear Custom Background")),
                ("logo", t!("Set Custom Logo"), t!("Clear Custom Logo")),
            ] {
                let own = props::custom_art(game.id, kind).is_some();
                if s::menu_item(ui, if own { clear } else { set }).clicked() {
                    ui.close();
                    self.menu_request = Some((game.id, MenuAct::Art(kind)));
                }
            }
            if logo_shows {
                self.steam_logo_menu(ui, game);
            }
        });
    }

    /// Ask for a picture of the player's own, or take it away when there is one.
    pub(crate) fn steam_own_art(&mut self, ctx: &mut Ctx, id: AppId, kind: &str) {
        self.steam_replace_art(ctx, id, kind, props::custom_art(id, kind).is_none());
    }

    /// Ask for another picture of a game, or go back to Steam's.
    pub(crate) fn steam_replace_art(&mut self, ctx: &mut Ctx, id: AppId, kind: &str, new: bool) {
        let Some(egui) = &self.egui else { return };
        let file = if !new {
            None
        } else {
            let Some(file) = rfd::FileDialog::new().add_filter("PNG, JPEG, WebP", &["png", "jpg", "jpeg", "webp"]).pick_file() else { return };
            Some(file)
        };
        if let Err(e) = props::change_custom_art(egui, id, kind, file.as_deref()) {
            ctx.toast(i18n::tr_dyn(&e));
        }
    }

    /// Make the two blurred copies of `url`, once it is loaded.
    /// A picture from the player's own files has none: only web pictures are
    /// decoded small.
    fn steam_glow(&mut self, ui: &Ui, url: &str) {
        let mut uri = w::sized_url(url, vec2(128.0, 64.0), true);
        if uri == url {
            self.steam.game.glow = None;
            return;
        }
        uri.push_str(w::BLUR_SUFFIX);
        if self.steam.game.glow.as_ref().is_some_and(|(have, _)| *have == uri) {
            return;
        }
        let Ok(egui::load::ImagePoll::Ready { image }) = ui.ctx().try_load_image(&uri, egui::load::SizeHint::default()) else {
            self.steam.game.glow = None;
            return;
        };
        let plain = egui::ColorImage::clone(&image);
        let mut strong = plain.clone();
        for c in &mut strong.pixels {
            let grey = 0.213 * c.r() as f32 + 0.715 * c.g() as f32 + 0.072 * c.b() as f32;
            let far = |v: u8| (2.0 * v as f32 - grey).clamp(0.0, 255.0) as u8;
            *c = Color32::from_rgb(far(c.r()), far(c.g()), far(c.b()));
        }
        let textures = [("steam-glow", plain), ("steam-glow-strong", strong)].map(|(name, image)| ui.ctx().load_texture(name, image, egui::TextureOptions::LINEAR));
        self.steam.game.glow = Some((uri, textures));
    }

    /// The collections of the game, at the top right of the picture.
    fn steam_collection_marks(&mut self, ui: &mut Ui, game: &Shown, hero: Rect) {
        if self.hide_collections {
            return;
        }
        let mut at = hero.right_top() + vec2(-16.0, 16.0);
        let mut open = None;
        for (i, c) in self.collections.iter().enumerate().filter(|(_, c)| c.games.contains(&game.id)) {
            let text = s::capitals(ui.painter(), &c.name, w::font(12.0), 0.0, Color32::PLACEHOLDER);
            let size = vec2(text.size().x.ceil() + 14.0, 20.0);
            if at.x - size.x < hero.right() - 16.0 - hero.width() / 3.0 && at.x < hero.right() - 16.0 {
                at = pos2(hero.right() - 16.0, at.y + 24.0);
            }
            let rect = Rect::from_min_size(at - vec2(size.x, 0.0), size);
            let resp = spot(ui, ("collection", i), rect, &c.name);
            let k = over(ui, &resp, 0.16);
            ui.painter().rect(rect, SQUARE, Color32::from_black_alpha((26.0 + 51.0 * k) as u8), Stroke::new(1.0, white((26.0 + 51.0 * k) as u8)), egui::StrokeKind::Inside);
            s::galley(ui.painter(), rect.center(), Align::Center, text, white((153.0 + 102.0 * k) as u8));
            if resp.on_hover_text(t!("View this collection")).clicked() {
                open = Some(i);
            }
            at.x = rect.left() - 6.0;
        }
        if let Some(i) = open {
            self.collections_view = Some(CollectionsView::Detail(i));
        }
    }

    // ---------- play bar ----------

    /// What the main button of a game does now, on this computer.
    pub(super) fn steam_primary(&mut self, ctx: &Ctx, id: AppId) -> Primary {
        use s::Action as Look;
        let make = |label, look, press| Primary { label, look, dead: false, press, status: None, far: None };
        let dead = |label, look| Primary { dead: true, ..make(label, look, Press::Main) };
        let with = |p: Primary, text: String, part: Option<f32>| Primary { status: Some(Status { text, about: String::new(), part }), ..p };
        if self.custom_index(id).is_some() {
            return make(t!("Play"), Look::Play, Press::Main);
        }
        let installed = ctx.local.games.iter().any(|g| g.app_id == id);
        let of = |update: &'static str, download: &'static str| if installed { update } else { download }.to_owned();
        match self.main_action(ctx, id) {
            MainAction::Play if is_album(ctx, id) => make(t!("Play Album"), Look::Play, Press::Main),
            MainAction::Play => make(t!("Play"), Look::Play, Press::Main),
            MainAction::Running => make(t!("Stop|steam"), Look::Stop, Press::AskStop),
            MainAction::Update => with(make(t!("Update|steam"), Look::Install, Press::Main), t!("Update Required").into(), None),
            MainAction::Install => make(t!("Install|steam"), Look::Install, Press::Install),
            MainAction::StorePage => make(t!("Purchase|steam"), Look::Install, Press::Buy),
            MainAction::Syncing => with(dead(t!("Play"), Look::Play), t!("Synchronizing with Steam Cloud").into(), None),
            MainAction::Preparing => {
                if let Some(step) = ctx.state.install_script.get(&id) {
                    let status = Status { text: t!("Running install script…").into(), about: step.clone(), part: None };
                    Primary { status: Some(status), ..dead(t!("Play"), Look::Play) }
                } else if let Some(&(done, total)) = ctx.state.shader_compiling.get(&id) {
                    let part = done.min(total) as f32 / total.max(1) as f32;
                    with(dead(t!("Play"), Look::Play), t!("Compiling shaders…").into(), (total > 0).then_some(part))
                } else {
                    with(make(t!("Cancel|steam"), Look::Stop, Press::Stop), t!("Launching").into(), None)
                }
            }
            MainAction::Moving(part) => with(dead(t!("Play"), Look::Play), t!("Moving game…").into(), Some(part)),
            MainAction::BackingUp(part) => with(dead(t!("Play"), Look::Play), t!("Backing up files…").into(), Some(part)),
            MainAction::Uninstalling => {
                let part = self.uninstalling.get(&id).map(|job| job.progress.fraction());
                with(dead(t!("Uninstall|steam"), Look::Stop), t!("Uninstalling|steam").into(), part)
            }
            MainAction::Queued => {
                let label = if installed { t!("Update|steam") } else { t!("Download") };
                with(make(label, Look::Install, Press::First), of(t!("Update Queued"), t!("Download Queued")), None)
            }
            MainAction::Busy { fraction, verifying: true, .. } => with(make(t!("Cancel|steam"), Look::Stop, Press::CancelCheck), t!("Validating").into(), Some(fraction)),
            MainAction::Busy { fraction, paused: true, .. } => with(make(t!("Resume|steam"), Look::Install, Press::Main), of(t!("Update Paused"), t!("Download Paused")), Some(fraction)),
            MainAction::Busy { fraction, .. } => with(make(t!("Pause|steam"), Look::Pause, Press::Main), of(t!("Updating|steam"), t!("Downloading|steam")), Some(fraction)),
        }
    }

    /// Do what the main button says that is for this computer.
    pub(crate) fn steam_press(&mut self, ctx: &mut Ctx, id: AppId) {
        let primary = self.steam_primary(ctx, id);
        self.steam_do(ctx, id, &primary);
    }

    fn steam_do(&mut self, ctx: &mut Ctx, id: AppId, primary: &Primary) {
        if let Some(i) = self.custom_index(id) {
            self.launch_custom(ctx, i);
            return;
        }
        if primary.dead {
            return;
        }
        match primary.press {
            Press::Main => self.run_main_action(ctx, id),
            Press::Install => self.install_dialog = Some(InstallDialog::new(id, ctx)),
            Press::AskStop => self.dialog = Some(Dialog::Stop(id)),
            Press::Stop => ctx.send(Command::StopGame { app_id: id }),
            Press::CancelCheck => ctx.send(Command::CancelVerify { app_id: id }),
            Press::First => ctx.send(Command::StartDownload { app_id: id }),
            Press::Buy => ctx.navigate("store", Some(format!("app:{id}"))),
            Press::Far(pc, ask) => self.steam_ask_pc(ctx, pc, ask, id),
        }
    }

    /// What is asked before something ends or is lost. Drawn whatever page is open.
    pub(crate) fn steam_questions(&mut self, ui: &Ui, ctx: &mut Ctx) {
        self.steam_pc_question(ui, ctx);
        self.steam_give_up_dialog(ui, ctx);
        let (title, text, yes) = match self.dialog {
            Some(Dialog::Stop(id)) if ctx.state.running.contains(&id) => (t!("Exit game?"), t!("You could lose unsaved progress.").to_owned(), t!("OK")),
            Some(Dialog::RemoveCustom(id)) if let Some(i) = self.custom_index(id) => (
                t!("Remove non-Steam game from your library"),
                t!("The pictures and the Proton version that you chose for {name} are lost.", name = self.custom[i].name),
                t!("Remove|steam"),
            ),
            // The game ended by itself, or is off the list already.
            Some(Dialog::Stop(_) | Dialog::RemoveCustom(_)) => return self.dialog = None,
            _ => return,
        };
        let Some(yes) = question(ui, egui::Id::unique("steam-question"), title, &text, yes) else { return };
        match self.dialog.take().filter(|_| yes) {
            Some(Dialog::Stop(id)) => ctx.send(Command::StopGame { app_id: id }),
            Some(Dialog::RemoveCustom(id)) => {
                if let Some(i) = self.custom_index(id) {
                    self.remove_custom(i);
                }
            }
            _ => {}
        }
    }

    /// Steam takes a non-Steam game off the list at once. Aurora forgets the
    /// player's pictures and Proton version with it, and asks when there are any.
    pub(crate) fn steam_remove_custom(&mut self, index: usize) {
        let id = self.custom[index].id;
        if props::ART_KINDS.iter().any(|kind| props::custom_art(id, kind).is_some()) || client::app_proton(id).is_some() {
            self.dialog = Some(Dialog::RemoveCustom(id));
        } else {
            self.remove_custom(index);
        }
    }

    /// The bar with the main button, at `place` in the page or stuck to the
    /// top of the window once that is scrolled away.
    fn steam_bar(&mut self, ui: &mut Ui, game: &Shown, place: Rect, narrow: bool, ctx: &mut Ctx) {
        let top = ui.clip_rect().top();
        let stuck = top > place.top();
        let small = stuck || narrow;
        let rect = if stuck { Rect::from_min_size(pos2(place.left(), top), vec2(place.width(), BAR[1])) } else { place };
        let p = ui.painter().clone();
        if stuck {
            // Nothing under the bar can be clicked or dragged.
            ui.interact(rect, ui.scope_id().with("bar"), Sense::CLICK | Sense::DRAG);
            bands(&p, rect, &[(0.0, hex(0x29353e)), (22.0, hex(0x293139)), (32.0, hex(0x272e37)), (48.0, hex(0x262c35))]);
            let shade = Rect::from_min_size(rect.left_bottom(), vec2(rect.width(), 12.0));
            w::gradient(&p, shade, Color32::from_black_alpha(100), Color32::TRANSPARENT, false);
        } else {
            let ends = if small { 34.0 } else { 40.0 };
            bands(
                &p,
                rect,
                &[
                    (0.0, rgba(0x1d1d1d, 0.3)),
                    (1.0, rgba(0xc1cacf, 0.1)),
                    (2.0, rgba(0x2b3942, 0.82)),
                    (ends / 2.0, rgba(0x29363e, 0.67)),
                    (ends, rgba(0x262d34, 0.62)),
                    (rect.height(), rgba(0x24282f, 0.5)),
                ],
            );
        }
        let high = if small { 32.0 } else { 46.0 };
        let row = Rect::from_min_size(rect.min + vec2(SIDE, 10.0), vec2(rect.width() - 2.0 * SIDE, high));
        let primary = self.steam_page_primary(ctx, game.id);
        let arrow = self.steam_has_arrow(ctx, game, &primary);
        let main = main_button(ui, row, &primary, arrow);
        if main.clicked() {
            self.steam_do(ctx, game.id, &primary);
        }
        let mut end = main.rect.right();
        if arrow {
            self.steam_pc_arrow(ui, ctx, game.id, main.rect, &primary);
            end += remote::arrow_width();
        }

        // Buttons at the right.
        let heart = game.custom.is_none();
        let round = |back: f32| Rect::from_min_size(pos2(row.right() - 32.0 - 42.0 * back, row.center().y - 16.0), Vec2::splat(32.0));
        let last = if heart { 1.0 } else { 0.0 };
        let pad = game.custom.is_none() && super::controller_layout::offered();
        if pad && round_button(ui, "pad", round(last + 2.0), glyphs::PAD, t!("Configure Controller"), false, None).clicked() {
            self.menu_request = Some((game.id, MenuAct::Layout));
        }
        let private = ctx.state.app_private(game.id) == Some(true);
        let place = round(last + 1.0);
        let badge = Rect::from_min_size(place.min - Vec2::splat(8.0), Vec2::splat(17.0));
        let on_badge = private && ui.input(|i| i.pointer.hover_pos()).is_some_and(|at| badge.contains(at));
        let secret = t!("Private game: nobody else can see what you do in it.");
        let cog = round_button(ui, "cog", place, glyphs::COG, if on_badge { secret } else { t!("Manage|steam") }, false, None);
        if private {
            ui.painter().circle_filled(badge.center(), 8.5, hex(0xd94126));
            glyphs::paint(ui, badge.shrink(2.5), glyphs::HIDDEN, Color32::WHITE);
            // Half of it is beside the button.
            let about = ui.interact(badge, ui.scope_id().with("private"), Sense::hover());
            if !cog.hovered() {
                about.on_hover_text(secret);
            }
        }
        self.steam_cog_menu(ctx, &cog, game.id);
        let open = self.steam_details_open(game);
        let (glyph, tip) = match (stuck, open) {
            (true, _) => (glyphs::TO_TOP, t!("Scroll to top")),
            (false, true) => (glyphs::INFO, t!("Hide game details")),
            (false, false) => (glyphs::INFO, t!("Show game details")),
        };
        if round_button(ui, "info", round(last), glyph, tip, open && !stuck, None).clicked() {
            if stuck {
                self.steam.game.jump = true;
            } else {
                self.steam_toggle_details(game);
            }
        }
        if heart {
            let fav = self.favorites.contains(&game.id);
            let tip = if fav { t!("Is in Favorites") } else { t!("Add to Favorites|steam") };
            if round_button(ui, "heart", round(0.0), glyphs::HEART, tip, false, fav.then_some(hex(0x67b3ff))).clicked() {
                self.menu_request = Some((game.id, MenuAct::Favorite));
            }
        }
        let mut right = place.left() - 10.0 - if pad { 42.0 } else { 0.0 };
        // What plugins add to a game.
        let extras = Rect::from_min_max(pos2(end + 26.0, row.top()), pos2(right, row.bottom()));
        let mut child = ui.new_child(UiBuilder::new().id_salt("extras").max_rect(extras).layout(Layout::right_to_left(Align::Center)));
        ctx.game_actions(game.id, &mut child);
        right = right.min(child.min_rect().left());

        // The fields fade into the name of the game when the bar sticks.
        let k = ui.ctx().animate_bool_with_time(ui.scope_id().with("stuck"), stuck, 0.16);
        let room = Rect::from_min_max(pos2(end + 10.0, row.top()), pos2(right - 10.0, row.bottom()));
        let mut child = ui.new_child(UiBuilder::new().id_salt("fields").max_rect(room));
        child.set_clip_rect(room.expand2(vec2(0.0, 10.0)).intersect(rect).intersect(ui.clip_rect()));
        if k > 0.0 {
            child.set_opacity(k);
            let icon = Rect::from_min_size(room.min + vec2(16.0, 0.0), Vec2::splat(32.0));
            let header = art::header(game.id);
            let pictures: Vec<&str> = game.icon.as_deref().into_iter().chain(game.custom.is_none().then_some(header.as_str())).collect();
            if !w::paint_cover_first(&child, icon, &pictures, CornerRadius::same(3)) {
                child.painter().rect_filled(icon, CornerRadius::same(3), s::MENU);
            }
            let name = cut(child.painter(), &game.name, w::font(16.0), 0.0, room.right() - icon.right() - 6.0);
            s::galley(child.painter(), pos2(icon.right() + 6.0, icon.center().y), Align::Min, name, hex(0xb8bcbf));
        }
        if k < 1.0 {
            child.set_opacity(1.0 - k);
            self.steam_fields(&mut child, game, &primary, room.translate(vec2(0.0, -24.0 * k)), narrow, ctx);
        }
    }

    /// What is going on, then the fields, as many as fit.
    fn steam_fields(&mut self, ui: &mut Ui, game: &Shown, primary: &Primary, room: Rect, narrow: bool, ctx: &mut Ctx) {
        // The lines of a field: middle of the title and of the value.
        let lines = if narrow { [8.0, 23.0] } else { [14.0, 31.5] };
        let fonts = if narrow { [13.0, 12.0] } else { [14.0, 13.0] };
        let title = |ui: &Ui, text: &str| s::capitals(ui.painter(), text, w::font(fonts[0]), 1.0, white(0x85));
        let mut x = room.left();
        if let Some(Status { text, about, part }) = &primary.status {
            let compiling = ctx.state.shader_compiling.contains_key(&game.id);
            // It is always there, cut when the room is small; then there is none for "Skip" either.
            let most = (room.width() - 10.0).max(0.0);
            let skip = compiling && most >= 200.0;
            let most = if skip { most - 132.0 } else { most };
            let (bar, thick) = if narrow { (128.0, 2.0) } else { (170.0, 4.0) };
            let bar = if part.is_some() { most.min(bar) } else { 0.0 };
            let head = cut(ui.painter(), &text.to_uppercase(), w::font(fonts[0]), 1.0, most);
            let about = part.map_or_else(|| about.clone(), |part| t!("{n}% Complete|page", n = (part * 100.0) as u32));
            let about = cut(ui.painter(), &about, w::font(fonts[1]), 0.0, most);
            let width = head.size().x.max(about.size().x).max(bar);
            let rect = Rect::from_min_size(pos2(x, room.top()), vec2(width + 10.0, room.height()));
            let (at, p) = (rect.min + vec2(5.0, 0.0), ui.painter());
            s::galley(p, at + vec2(0.0, lines[0]), Align::Min, head, white(0x85));
            s::galley(p, at + vec2(0.0, lines[1] - 1.0), Align::Min, about, white(0x66));
            if let Some(part) = part {
                progress(p, Rect::from_min_size(at + vec2(0.0, room.height() - thick), vec2(bar, thick)), *part);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
            let resp = spot(ui, "status", rect, text);
            s::focus(ui, &resp, rect, 2);
            if compiling {
                if resp.on_hover_text(t!("Start the game now; it compiles what's missing while you play")).clicked() {
                    ctx.send(Command::SkipShaderCompile { app_id: game.id });
                }
            } else if resp.clicked() && part.is_some() {
                // The downloads of the computer that the button is for.
                ctx.navigate("downloads", primary.far.as_ref().map(|far| format!("pc:{}", far.pc)));
            }
            x = rect.right();
            if skip {
                let at = Rect::from_min_size(pos2(x + 6.0, room.center().y - 16.0), vec2(120.0, 32.0));
                let mut child = ui.new_child(UiBuilder::new().id_salt("skip").max_rect(at));
                let skip = s::button(&mut child, t!("Skip"), s::Look::Grey).on_hover_text(t!("Start the game now; it compiles what's missing while you play"));
                if skip.clicked() {
                    ctx.send(Command::SkipShaderCompile { app_id: game.id });
                }
                x = skip.rect.right() + 6.0;
            }
        }
        for (i, field) in self.steam_field_list(game, ctx).into_iter().enumerate() {
            let head = title(ui, &field.title);
            let value = ui.painter().layout_no_wrap(field.value.clone(), w::font(fonts[1]), Color32::PLACEHOLDER);
            // Without its glyph in a narrow window.
            let glyph = field.glyph.filter(|_| !narrow);
            let bar = if field.part.is_some() { 170.0 } else { 0.0 };
            let lead = 11.0 + 5.0 + if glyph.is_some() { 36.0 } else { 0.0 };
            let text = head.size().x.max(value.size().x + if bar > 0.0 { 8.0 + bar } else { 0.0 });
            let rect = Rect::from_min_size(pos2(x, room.top()), vec2(lead + text + 11.0, room.height()));
            if rect.right() > room.right() {
                break;
            }
            let resp = ui.interact(rect.shrink2(vec2(5.0, 0.0)), ui.scope_id().with(("field", i)), if field.click.is_some() { Sense::click() } else { Sense::hover() });
            let p = ui.painter();
            if let Some(glyph) = glyph {
                let spot = Rect::from_min_size(pos2(rect.left() + 16.0, room.center().y - 11.5), Vec2::splat(24.0));
                glyphs::paint(ui, spot, glyph, white(0x66));
            }
            let at = pos2(rect.left() + lead, rect.top());
            s::galley(p, at + vec2(0.0, lines[0]), Align::Min, head, white(0x85));
            let lit = field.click.is_some() && (resp.hovered() || resp.has_focus());
            let drawn = s::galley(p, at + vec2(0.0, lines[1]), Align::Min, value, if lit { Color32::WHITE } else { field.color.unwrap_or(white(0x66)) });
            if let Some(part) = field.part {
                progress(p, Rect::from_min_size(pos2(drawn.right() + 8.0, at.y + lines[1] - 2.0), vec2(bar, 4.0)), part);
            }
            s::focus(ui, &resp, resp.rect, 2);
            if !field.tip.is_empty() {
                let mut tip = egui::Tooltip::for_enabled(&resp);
                tip.popup = tip.popup.align(egui::RectAlign::RIGHT).gap(14.0);
                tip.show(|ui| ui.label(&field.tip));
            }
            if let Some(click) = field.click
                && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
            {
                match (click, &game.installed) {
                    (FieldClick::SyncCloud, Some(g)) => {
                        ctx.send(Command::CloudSync { app_id: game.id, install_dir: g.install_dir.clone(), mode: client::cloud::Mode::Sync, keep: None, then_launch: None });
                    }
                    (FieldClick::CloudElsewhere, _) => self.tell_cloud_elsewhere(ctx, game.id),
                    (FieldClick::Properties(tab), _) => self.props = Some(props::Props { app: game.id, tab, ..Default::default() }),
                    _ => {}
                }
            }
            x = rect.right();
        }
    }

    fn steam_field_list(&mut self, game: &Shown, ctx: &mut Ctx) -> Vec<Field> {
        let mut out = Vec::new();
        let plain = |title: &str, value: String| Field { glyph: None, title: title.into(), value, color: None, tip: String::new(), part: None, click: None };
        let id = game.id;
        if game.custom.is_some() {
            return out;
        }
        if let Some(g) = &game.installed {
            out.extend(self.steam_cloud_field(game, g, ctx));
            let branch = self.games.get(&id).map(|s| s.branch.clone()).filter(|b| !b.is_empty()).or_else(|| self.builds.get(&id).map(|b| b.2.clone())).unwrap_or_default();
            if !branch.is_empty() && branch != "public" {
                let tip = t!("Your selected game version : {branch}", branch = branch.clone());
                out.push(Field { color: Some(hex(0x00bbff)), tip, click: Some(FieldClick::Properties(props::PropTab::Betas)), ..plain(t!("Version|steam"), branch) });
            }
        } else if let Some(o) = &game.owned {
            let needed: u64 = o.depots.iter().filter(|d| d.dlc_app.is_none() && (d.os.is_empty() || d.os.contains("windows"))).filter_map(|d| d.manifest("public").map(|m| m.1)).sum();
            if needed > 0 {
                out.push(plain(t!("Space Required"), size(needed)));
            }
        }
        let mine = match ctx.state.player_games.get(&ctx.state.steam_id) {
            Some(Ok(list)) => list.iter().find(|g| g.app_id == id),
            _ => None,
        };
        let (offline, tip) = crate::offline_ui::offline_play(ctx.state, id);
        let minutes = game.installed.as_ref().and_then(|g| g.playtime_minutes).or(mine.map(|m| m.playtime_minutes)).unwrap_or(0) + offline;
        let last = game.installed.as_ref().and_then(|g| g.last_played).max(mine.and_then(|m| m.last_played));
        if let Some(last) = last.filter(|_| minutes > 0) {
            out.push(plain(t!("Last Played|steam"), day(last, now(), false)));
        }
        if minutes > 0 {
            out.push(Field { glyph: Some(glyphs::CLOCK), tip: tip.unwrap_or_default(), ..plain(t!("Play Time|steam"), played(minutes)) });
        }
        if let Some((got, all)) = side::progress_of(ctx.state, id) {
            out.push(Field { glyph: Some(glyphs::TROPHY), part: Some(got as f32 / all as f32), ..plain(t!("Achievements|steam"), format!("{got}/{all}")) });
        }
        out
    }

    /// Whether the saves are in step with Steam Cloud, for games that use it.
    fn steam_cloud_field(&mut self, game: &Shown, g: &InstalledGame, ctx: &mut Ctx) -> Option<Field> {
        game.owned.as_ref()?.cloud.as_ref()?;
        let id = game.id;
        let everywhere = self.flags.as_ref().is_none_or(|f| f.lock().unwrap().cloud);
        if !everywhere || self.games.get(&id).is_some_and(|s| s.cloud_off) {
            return None;
        }
        let syncing = ctx.state.cloud_syncing.contains(&id);
        let report = ctx.state.cloud.get(&id);
        // The other computer may have sent its saves by now.
        let old = report.is_some_and(|r| !r.elsewhere.is_empty() && now().saturating_sub(r.finished) >= CLOUD_AGAIN);
        if !syncing && ctx.state.online() && (old || report.is_none()) && self.cloud_checked.insert(id) {
            // Only a look, as the Properties do.
            ctx.send(Command::CloudSync { app_id: id, install_dir: g.install_dir.clone(), mode: client::cloud::Mode::Check, keep: None, then_launch: None });
        }
        let full;
        let (glyph, value, tip, click) = if syncing {
            (glyphs::CLOUD, t!("Checking…"), t!("Checking…"), None)
        } else {
            let waits = ctx.state.cloud_pending.contains(&id);
            match report {
                Some(r) if !r.conflicts.is_empty() => {
                    let tip = t!("Some files on this PC differ from those in Steam Cloud. Click to settle it.");
                    (glyphs::CLOUD_WRONG, t!("File conflict"), tip, Some(FieldClick::Properties(props::PropTab::General)))
                }
                Some(r) if !r.errors.is_empty() => (glyphs::CLOUD_WRONG, t!("Unable to sync"), t!("Your files could not be synced. Click to retry."), Some(FieldClick::SyncCloud)),
                _ if waits => (glyphs::CLOUD_WRONG, t!("Out of sync"), t!("Saves changed offline. They upload to Steam Cloud when you're back online."), None),
                Some(r) if let Some(tip) = cloud::waits_for(r) => (glyphs::CLOUD_WRONG, t!("Out of sync"), tip, Some(FieldClick::CloudElsewhere)),
                Some(r) if !r.left_out.is_empty() => {
                    full = t!("Steam Cloud is full for this game. Saves that are only on this PC: {n}. Click to see what is in the cloud.", n = r.left_out.len());
                    (glyphs::CLOUD_WRONG, t!("Cloud full"), full.as_str(), Some(FieldClick::Properties(props::PropTab::General)))
                }
                Some(r) if r.waiting > 0 => (glyphs::CLOUD_WRONG, t!("Out of sync"), t!("Some saves on this PC are not in Steam Cloud yet. Click to upload them."), Some(FieldClick::SyncCloud)),
                None => return None,
                _ => (glyphs::CLOUD_DONE, t!("Up to date|steam"), t!("This app's files are up to date in Steam Cloud"), None),
            }
        };
        Some(Field { glyph: Some(glyph), title: t!("Cloud Status").into(), value: value.into(), color: None, tip: tip.into(), part: None, click })
    }

    // ---------- details ----------

    fn steam_details_open(&self, game: &Shown) -> bool {
        if game.custom.is_some() { !self.steam.game.closed.contains(&game.id) } else { self.steam.game.details.contains(&game.id) }
    }

    fn steam_toggle_details(&mut self, game: &Shown) {
        let set = if game.custom.is_some() { &mut self.steam.game.closed } else { &mut self.steam.game.details };
        if !set.remove(&game.id) {
            set.insert(game.id);
        }
    }

    /// What the store says about the game, asked for until it answers.
    fn steam_store(&mut self, id: AppId) -> Option<Arc<store::Details>> {
        self.steam.game.store.retain(|_, slot| !matches!(&*slot.lock().unwrap(), Some(Err(at)) if at.elapsed() >= STORE_RETRY));
        let slot = self.steam.game.store.entry(id).or_insert_with(|| {
            let slot = StoreSlot::default();
            if let (Some(rt), Some(egui)) = (&self.rt, &self.egui) {
                let (out, egui) = (slot.clone(), egui.clone());
                let api = store::StoreClient::new("us", i18n::language().steam_name());
                rt.spawn(async move {
                    let answer = api.details(id).await.map(Arc::new).map_err(|e| {
                        tracing::debug!("store details of {id}: {e}");
                        std::time::Instant::now()
                    });
                    *out.lock().unwrap() = Some(answer);
                    egui.request_repaint();
                });
            }
            slot
        });
        slot.lock().unwrap().as_ref().and_then(|answer| answer.as_ref().ok().cloned())
    }

    /// The panel of the "i" button. It opens downwards in 0.3 s.
    fn steam_details(&mut self, ui: &mut Ui, game: &Shown, t: &Theme, ctx: &mut Ctx) {
        let k = ui.ctx().animate_bool_with_time(ui.scope_id().with(("details", game.id)), self.steam_details_open(game), 0.3);
        if k == 0.0 {
            return;
        }
        let full = ui.available_rect_before_wrap().shrink2(vec2(SIDE, 0.0));
        let shown = Rect::from_min_size(full.min, vec2(full.width(), (k * self.steam.game.details_height).round()));
        let mut child = ui.new_child(UiBuilder::new().id_salt("details").max_rect(full));
        child.set_clip_rect(shown.intersect(ui.clip_rect()));
        child.painter().rect_filled(shown, SQUARE, Color32::from_black_alpha(0x55));
        let end = self.steam_details_in(&mut child, game, full, t, ctx);
        if end - full.top() != self.steam.game.details_height {
            self.steam.game.details_height = end - full.top();
            ui.ctx().request_repaint();
        }
        ui.allocate_space(vec2(full.width(), shown.height()));
    }

    fn steam_details_in(&mut self, ui: &mut Ui, game: &Shown, full: Rect, t: &Theme, ctx: &mut Ctx) -> f32 {
        let p = ui.painter().clone();
        let inner = full.shrink(9.0);
        let narrow = full.width() + 2.0 * SIDE + GUTTER <= NARROW;
        let cover = if narrow { (0.15 * inner.width()).round().min(107.0) } else { 107.0 };
        let cover = Rect::from_min_size(inner.min, vec2(cover, (cover * 160.0 / 107.0).round()));
        let capsule = props::custom_art(game.id, "capsule").unwrap_or_else(|| if game.custom.is_some() { String::new() } else { art::capsule(game.id) });
        p.add(egui::Shadow { offset: [1, 1], blur: 12, spread: 0, color: Color32::BLACK }.as_shape(cover, SQUARE));
        w::image_or_title(ui, t, cover, &capsule, &game.name, SQUARE);
        let mut end = cover.bottom();

        let features = features(game);
        let wide = features.iter().map(|(_, name)| p.layout_no_wrap((*name).to_owned(), w::font(13.0), LABEL).size().x).fold(0.0, f32::max);
        let column = wide + 34.0 + 12.0;
        let paint = |ui: &Ui, at: Pos2, (glyph, name): (Option<Glyph>, &str)| {
            match glyph {
                Some(glyph) => glyphs::paint(ui, Rect::from_center_size(at + vec2(16.0, 0.0), Vec2::splat(18.0)), glyph, white(0x80)),
                None => {
                    s::line(&p, at + vec2(16.0, 0.0), Align::Center, "HDR", w::font_bold(9.0), white(0x80));
                }
            }
            s::line(&p, at + vec2(37.0, 0.0), Align::Min, name, w::font(13.0), hex(0x919191));
        };
        let left = cover.right() + 9.0;
        // In a narrow window the facts stand under the text, and the features
        // too when they would leave it less than 200 points.
        let below = narrow && inner.right() - column - left - 41.0 < 200.0;
        let last = if features.is_empty() || below { inner.right() } else { inner.right() - column };
        for (i, feature) in features.iter().enumerate().filter(|_| !below) {
            let y = inner.top() + 14.0 + 24.0 * i as f32;
            paint(ui, pos2(last, y), *feature);
            end = end.max(y + 13.0);
        }

        // Elsewhere the text and the facts are two columns of the same width.
        let half = (last - 8.0 - left - 8.0) / 2.0;
        let store = if game.custom.is_some() { None } else { self.steam_store(game.id) };
        let text = match (&game.custom, &store) {
            (Some(g), _) => t!("Some detailed information on {name} is unavailable because it is a non-Steam game or mod. Aurora still starts it for you.", name = g.name),
            (None, Some(d)) => d.short_description.clone(),
            _ => String::new(),
        };
        let width = match (&game.custom, narrow) {
            (Some(_), _) => inner.right() - left - 30.0,
            (None, true) => last - left - 41.0,
            (None, false) => half - 33.0,
        };
        end = end.max(paragraph(&p, pos2(left + 8.0, inner.top() + 5.0), width, &text, w::font(14.0), 18.0, LABEL, usize::MAX) + 12.0);
        if game.custom.is_none() {
            let facts = if narrow {
                Rect::from_min_size(pos2(inner.left(), end + 4.0), vec2(inner.width(), 100.0))
            } else {
                Rect::from_min_max(pos2(left + half + 12.0, inner.top() + 6.0), pos2(last - 10.0, f32::INFINITY))
            };
            end = end.max(self.steam_facts(ui, game, store.as_deref(), facts, ctx));
        }
        if below {
            let columns = ((inner.width() / column.max(1.0)) as usize).max(1);
            for (i, feature) in features.iter().enumerate() {
                paint(ui, pos2(inner.left() - 7.0 + (i % columns) as f32 * column, end + 14.0 + 24.0 * (i / columns) as f32), *feature);
            }
            end += 24.0 * features.len().div_ceil(columns) as f32 + 4.0;
        }

        let foot = self.steam_foot(game);
        end += 7.0;
        for (text, tip) in &foot {
            // The name of the service is bold, as in Steam.
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = inner.width();
            for (i, part) in text.split("Steam Play").enumerate() {
                if i > 0 {
                    job.append("Steam Play", 0.0, egui::TextFormat::simple(w::font_bold(13.0), LABEL));
                }
                job.append(part, 0.0, egui::TextFormat::simple(w::font(13.0), LABEL));
            }
            let galley = p.layout_job(job);
            let rect = Rect::from_min_size(pos2(inner.left(), end), galley.size());
            p.galley(rect.min, galley, LABEL);
            if !tip.is_empty() {
                ui.interact(rect, ui.scope_id().with(text), Sense::hover()).on_hover_text(tip);
            }
            end = rect.bottom() + 2.0;
        }
        (end + 6.0).round()
    }

    /// Developer, publisher and release date, then what Aurora's own page of a
    /// game shows: people playing, build, versions. What is too much for the
    /// height of `place` goes on in a column beside it.
    fn steam_facts(&mut self, ui: &Ui, game: &Shown, store: Option<&store::Details>, place: Rect, ctx: &mut Ctx) -> f32 {
        let mut facts: Vec<(String, Vec<(String, Option<String>)>)> = Vec::new();
        if let Some(d) = store {
            for (label, kind, names) in [(t!("Developer:"), "developer", &d.developers), (t!("Publisher:"), "publisher", &d.publishers)] {
                if !names.is_empty() {
                    facts.push((label.into(), names.iter().map(|n| (n.clone(), Some(format!("{kind}:{n}")))).collect()));
                }
            }
            if !d.release_date.is_empty() {
                facts.push((t!("Release Date:").into(), vec![(d.release_date.clone(), None)]));
            }
        }
        let own = |label: &str, value: String| {
            let colon = match i18n::language() {
                i18n::Lang::French => " :",
                i18n::Lang::Chinese => "：",
                _ => ":",
            };
            (format!("{}{colon}", w::sentence_case(label)), vec![(value, None)])
        };
        if let Some(n) = self.current_players(game.id) {
            facts.push(own(t!("PLAYING NOW"), number(n as f64, 0)));
        }
        facts.push(own(t!("APP ID"), game.id.to_string()));
        if let Some(g) = &game.installed {
            let (build, branch) = self.builds.get(&g.app_id).map(|b| (b.1, b.2.clone())).unwrap_or_else(|| local::manage::installed_build(g));
            facts.push(own(t!("BUILD|panel"), if branch == "public" { build.to_string() } else { format!("{build} ({branch})") }));
            if let Some(time) = g.last_updated {
                facts.push(own(t!("LAST UPDATED"), ui::date(time)));
            }
        }
        if let Some(o) = game.owned.as_ref().filter(|o| !o.branches.is_empty()) {
            facts.push(own(t!("VERSIONS"), o.branches.len().to_string()));
        }
        let p = ui.painter();
        let (mut top, mut left) = (place.top(), place.left());
        let (mut y, mut right, mut low) = (top, left, top);
        for (label, values) in facts {
            let label = p.layout_no_wrap(label, w::font(13.0), LABEL);
            let lead = label.size().x + 5.0;
            let lay = |left: f32| -> Vec<_> {
                values.iter().map(|(value, _)| p.layout(value.clone(), w::font(13.0), Color32::PLACEHOLDER, (place.right() - left - lead).max(40.0))).collect()
            };
            let mut galleys = lay(left);
            let high = |galleys: &[Arc<egui::Galley>]| galleys.iter().map(|g| g.size().y).sum::<f32>();
            if y > top && y + high(&galleys) > top + place.height() {
                let need = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + lead;
                (left, y) = (right + 24.0, top);
                if left + need > place.right() {
                    // No room beside it: go on under it.
                    (left, top, y) = (place.left(), low, low);
                }
                galleys = lay(left);
            }
            let x = left + lead;
            p.galley(pos2(left, y), label, LABEL);
            for ((_, search), galley) in values.into_iter().zip(galleys) {
                let rect = Rect::from_min_size(pos2(x, y), galley.size());
                let mut color = if search.is_some() { hex(0xd3d3d3) } else { Color32::WHITE };
                if let Some(search) = search {
                    let resp = spot(ui, &search, rect, &search);
                    color = if resp.hovered() || resp.has_focus() { Color32::WHITE } else { color };
                    if resp.clicked() {
                        ctx.navigate("store", Some(search));
                    }
                }
                p.galley(rect.min, galley, color);
                (y, right) = (rect.bottom(), right.max(rect.right()));
            }
            y += 7.0;
            low = low.max(y);
        }
        low
    }

    /// The lines at the foot of the details, each with its tooltip: Proton,
    /// and where the Steam features of the game come from.
    fn steam_foot(&mut self, game: &Shown) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(g) = &game.custom {
            out.push((g.exe.clone(), String::new()));
        }
        // It reads the install folder: at most every two seconds.
        if self.steam.game.proton.as_ref().is_none_or(|(id, at, _)| *id != game.id || at.elapsed().as_secs() >= 2) {
            self.steam.game.proton = Some((game.id, std::time::Instant::now(), proton_line(game)));
        }
        if let Some((_, _, line)) = self.steam.game.proton.as_ref().filter(|p| !p.2.is_empty()) {
            out.push((line.clone(), String::new()));
        }
        // Worked out in the background, as on the old page.
        if let (Some(o), Some(g)) = (&game.owned, &game.installed) {
            match client::launch_mode_peek(o, &g.install_dir) {
                Some(mode) => {
                    let (label, why) = steam_features(&mode);
                    out.push((format!("{} · {label}", t!("Steam features")), why));
                }
                None => {
                    if let Some(egui) = &self.egui {
                        egui.request_repaint_after(std::time::Duration::from_millis(50));
                    }
                }
            }
        }
        out
    }

    // ---------- family ----------

    /// Where a game that the Steam family shares comes from, 36 points high.
    /// `copy`: whose is used. True when another copy is to be chosen.
    pub(crate) fn steam_family_row(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, copy: Option<SteamId>, copies: usize) -> bool {
        let me = ctx.state.steam_id;
        let (text, who) = family_words(me, copy, copies, family_player(ctx.state, id, copies));
        let who = who.map(|id| {
            let mut p = ctx.state.persona(id);
            if p.name.is_empty() {
                p.name = id.to_string();
            }
            p
        });
        ui.add_space(10.0);
        let (mut choose, mut open) = (false, None);
        egui::Frame::new().outer_margin(Margin::symmetric(SIDE as i8, 0)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // Every part of the row is centered on this height.
                ui.spacing_mut().interact_size.y = 36.0;
                ui.spacing_mut().item_spacing = vec2(10.0, 0.0);
                let (before, after) = text.split_once("{name}").unwrap_or((&text, ""));
                for (i, part) in [before.trim_end(), after.trim_start()].into_iter().enumerate() {
                    if !part.is_empty() {
                        ui.label(w::text(part, 14.0, hex(0x89959a)));
                    }
                    if let Some(p) = who.as_ref().filter(|_| i == 0) {
                        let state = crate::shell::status_text(ctx.state, p);
                        let wide = |text: String, size: f32| ui.painter().layout_no_wrap(text, w::font(size), LINK).size().x;
                        let width = 50.0 + wide(p.display_name(), 14.0).max(wide(state.clone(), 12.0)).ceil();
                        ui.allocate_ui(vec2(width, 36.0), |ui| {
                            if side::person(ui, p, crate::shell::status_color(ctx.theme, p), &state, false).clicked() {
                                open = Some(p.steam_id);
                            }
                        });
                    }
                }
                if copies > 1 && self.pending_preferred_copy.is_none() {
                    let label = ui.add(egui::Label::new(w::text(t!("Change preferred copy|steam"), 14.0, hex(0x6dcff6))).sense(Sense::click()));
                    s::focus(ui, &label, label.rect, 2);
                    choose = label.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                }
            });
        });
        if let Some(id) = open {
            ctx.navigate("profile", Some(id.to_string()));
        }
        choose
    }

    // ---------- links ----------

    /// The row of links. In a low window what does not fit in one line goes
    /// behind a button with three dots.
    fn steam_links(&mut self, ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
        ui.add_space(10.0);
        let id = game.id;
        let dlc = self.steam_store(id).is_some_and(|d| !d.dlc.is_empty());
        // Steam knows which games sell items; Aurora sees it in the inventory.
        let market = matches!(ctx.state.inventory_apps.get(&ctx.state.steam_id), Some(Ok(apps)) if apps.iter().any(|a| a.app_id == id));
        let game_arg = || Some(id.to_string());
        let links: Vec<(&str, &str, Option<String>)> = [
            (true, t!("Store Page"), "store", Some(format!("app:{id}"))),
            (dlc, t!("DLC|steam"), "dlc", None),
            (true, t!("Community Hub"), "hub", game_arg()),
            (game.category(&[29]), t!("Points Shop|steam"), "store", Some(format!("points:{id}"))),
            (true, t!("Discussions|steam"), "discussions", game_arg()),
            (true, t!("Guides|steam"), "guides", game_arg()),
            (game.category(&[30]), t!("Workshop|steam"), "workshop", game_arg()),
            (market, t!("Market|steam"), "market", None),
            (true, t!("Support|steam"), "support", Some(format!("game:{id}"))),
            // Aurora's own.
            (true, t!("Reviews"), "reviews", None),
        ]
        .into_iter()
        .filter_map(|(show, label, page, arg)| show.then_some((label, page, arg)))
        .collect();

        let full = ui.available_rect_before_wrap().shrink2(vec2(SIDE, 0.0));
        let widths: Vec<f32> = links.iter().map(|l| ui.painter().layout_no_wrap(l.0.to_owned(), w::font(13.0), LINK).size().x.ceil() + 24.0).collect();
        let most = if ui.ctx().content_rect().height() >= 1200.0 { 3 } else { 1 };
        let (places, rows) = flow(&widths, full.width() - 20.0, 44.0, most, 46.0);
        let rect = Rect::from_min_size(full.min, vec2(full.width(), 33.0 * rows as f32 + 6.0));
        let soft = Color32::from_rgba_unmultiplied(0x6c, 0x77, 0x86, 0x1a);
        ui.painter().add(glass(rect, [soft, soft, BOX[2]]));
        // Links into a closed part are dim, and a click asks for it.
        let part = |i: usize| match links[i].1 {
            "dlc" => Some(Feature::Store),
            "market" | "reviews" => Some(Feature::Community),
            page => crate::parental::part_of(page, links[i].2.as_deref(), ctx.state.steam_id),
        };
        let shade = |i: usize| if part(i).is_some_and(|part| ctx.state.closed(part)) { white(0x26) } else { white(0x52) };
        let mut go = None;
        for (i, place) in places.iter().enumerate() {
            if let Some((x, row)) = place {
                let at = pos2(rect.left() + 10.0 + x, rect.top() + 19.0 + 33.0 * *row as f32);
                if link(ui, ("link", i), at, false, links[i].0, shade(i)).clicked() {
                    go = Some(i);
                }
            }
        }
        if places.contains(&None) {
            let dots = Rect::from_center_size(pos2(rect.right() - 33.0, rect.top() + 20.0), Vec2::splat(26.0));
            let resp = spot(ui, "more", dots, t!("More"));
            glyphs::paint(ui, dots.shrink(4.0), glyphs::MORE, if resp.hovered() || resp.has_focus() { Color32::WHITE } else { white(0x52) });
            s::menu_under(&resp, 4, |ui| {
                for i in (0..links.len()).filter(|i| places[*i].is_none()) {
                    if crate::parental::menu_item(ui, part(i), None, |ui| s::menu_item(ui, links[i].0)) {
                        go = Some(i);
                        ui.close();
                    }
                }
            });
        }
        ui.allocate_space(vec2(full.width(), rect.height()));
        match go.map(|i| links[i].clone()) {
            Some((_, "dlc", _)) => {
                crate::links::open_http(&format!("https://store.steampowered.com/dlc/{id}/"));
            }
            Some((_, "market", _)) => {
                ctx.navigate(crate::steam::market::PAGE, Some(format!("search/{id}/")));
            }
            Some((_, "reviews", _)) if !crate::parental::opens(ui.ctx(), Some(Feature::Community), None) => {}
            Some((_, "reviews", _)) => self.reviews = Some(crate::builtin::reviews::ReviewWindow::new(id, &game.name, true, false)),
            Some((_, page, arg)) => ctx.navigate(page, arg),
            None => {}
        }
    }
}

/// A question over the window, and the answer once there is one. Enter says
/// yes, unless a button has the keyboard.
fn question(ui: &Ui, id: egui::Id, title: &str, text: &str, yes: &str) -> Option<bool> {
    let modal = w::modal(ui.ctx(), id).show(ui.ctx(), |ui| {
        ui.set_width(400.0);
        s::dialog_title(ui, title, false);
        s::dialog_text(ui, text);
        let button = s::dialog_buttons(ui, &[(yes, s::Look::Blue, true), (t!("Cancel"), s::Look::Grey, true)]);
        button.map(|b| b == 0).or(enter(ui).then_some(true))
    });
    modal.inner.or(modal.should_close().then_some(false))
}

/// Enter was pressed for the main button of a dialog: no other one has the
/// keyboard, and the key is not still down from the press that asked.
pub(super) fn enter(ui: &Ui) -> bool {
    let press = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. });
    ui.memory(|m| m.focused().is_none()) && ui.input(|i| i.events.iter().any(press))
}

/// Who in the family plays a game that has so many `copies`, once all are in
/// use. Steam says so. Until it has, a friend's own status can tell.
fn family_player(state: &client::State, id: AppId, copies: usize) -> Option<SteamId> {
    let others = || state.family_running.get(&id).into_iter().flatten().copied().filter(|m| *m != state.steam_id);
    if others().count() >= copies.max(1) {
        return others().next();
    }
    let members = &state.family.as_ref()?.as_ref().ok()?.family.as_ref()?.members;
    members.iter().map(|m| m.steam_id).filter(|_| copies == 1).find(|m| *m != state.steam_id && state.persona(*m).game_app_id == Some(id))
}

/// What the line about a shared game says, with "{name}" for the person after
/// it. `copy`: whose is used, of so many `copies`; `player`: who has it now.
fn family_words(me: SteamId, copy: Option<SteamId>, copies: usize, player: Option<SteamId>) -> (String, Option<SteamId>) {
    let name = "{name}";
    match (copy, player) {
        (Some(owner), Some(player)) if owner == me => (t!("Someone in your Steam Family is using your copy: {name}", name = name), Some(player)),
        (_, Some(player)) => (t!("A Steam Family game that {name} is using now", name = name), Some(player)),
        (Some(owner), None) if owner == me => (t!("From your Steam library.").into(), None),
        (Some(owner), None) if copies > 1 => (t!("A Steam Family copy that belongs to {name}", name = name), Some(owner)),
        _ => (t!("From your Steam Family library").into(), None),
    }
}

/// Where links of these `widths` stand in rows `room` wide, `gap` apart: left
/// edge and row, or `None` for those that do not fit in `most` rows. `dots`
/// is the space for the button that holds those. Also the number of rows.
fn flow(widths: &[f32], room: f32, gap: f32, most: usize, dots: f32) -> (Vec<Option<(f32, usize)>>, usize) {
    let run = |keep: f32| {
        let (mut x, mut row, mut out) = (0.0, 0, Vec::new());
        for &w in widths {
            let room = if row + 1 == most { room - keep } else { room };
            if x > 0.0 && x + w > room {
                (x, row) = (0.0, row + 1);
            }
            out.push((row < most).then_some((x, row)));
            x += w + gap;
        }
        out
    };
    let all = run(0.0);
    let out = if all.contains(&None) { run(dots) } else { all };
    let rows = out.iter().flatten().map(|p| p.1 + 1).max().unwrap_or(1);
    (out, rows)
}

/// The large button at the left of the bar. `arrow`: the one for the other
/// computers follows it.
pub(super) fn main_button(ui: &mut Ui, row: Rect, primary: &Primary, arrow: bool) -> Response {
    // For another computer it names that in a second line.
    let two = primary.far.as_ref().and_then(|far| far.lines.as_ref());
    let small = row.height() < 46.0;
    let size = if two.is_some() && small { 18.0 } else { 20.0 };
    let text = s::capitals(ui.painter(), two.map_or(primary.label, |l| &l.label), s::font_light(size), 1.0, Color32::PLACEHOLDER);
    let under = two.map(|l| s::capitals(ui.painter(), &l.small, s::font_light(if small { 10.0 } else { 12.0 }), 0.5, Color32::PLACEHOLDER));
    let text_width = text.size().x.max(under.as_ref().map_or(0.0, |u| u.size().x));
    let wide = (text_width + 28.0 + if two.is_some() { 18.0 } else { 24.0 }).ceil().max(if arrow || two.is_some() { 190.0 } else { 164.0 });
    let rect = Rect::from_min_size(row.min, vec2(wide, row.height()));
    // A dead one keeps the keyboard: it is dead for a moment only.
    let resp = ui.interact(rect, ui.scope_id().with("main"), if primary.dead { Sense::focusable_noninteractive() } else { Sense::click() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, !primary.dead, primary.far.as_ref().map_or(primary.label, |far| &far.name)));
    let k = over(ui, &resp, 0.2);
    let round = if arrow { CornerRadius { nw: 2, sw: 2, ..SQUARE } } else { CornerRadius::same(2) };
    let p = ui.painter();
    let (color, glyph) = if primary.dead {
        p.rect_filled(rect, round, hex(0x2e3136));
        (white(0x80), white(0x80))
    } else {
        let at = if resp.is_pointer_button_down_on() { 0.4 } else { 0.25 * (1.0 - k) };
        let (a, b, glyph) = if primary.look == s::Action::Play { (0x70d61d, 0x01a75b, 0xc1ffcb) } else { (0x47bfff, 0x1a44c2, 0xcbeeff) };
        s::sliding(p, rect, hex(a), hex(b), at, round);
        (Color32::WHITE, w::mix(hex(glyph), Color32::WHITE, k))
    };
    let left = rect.center().x - (28.0 + text_width) / 2.0;
    let place = Rect::from_center_size(pos2(left + 10.0, rect.center().y), Vec2::splat(20.0));
    match primary.look {
        s::Action::Play => s::play_glyph(p, Rect::from_center_size(place.center(), Vec2::splat(15.0)), glyph),
        s::Action::Install => glyphs::paint(ui, place.shrink(1.0), glyphs::INSTALL, glyph),
        s::Action::Pause => {
            for x in [-4.5, 4.5] {
                p.rect_filled(Rect::from_center_size(place.center() + vec2(x, 0.0), vec2(5.0, 16.0)), SQUARE, glyph);
            }
        }
        s::Action::Stop => glyphs::paint(ui, place, glyphs::CLOSE, glyph),
    }
    // Two lines of 24 and 16 points, of 18 and 10 in the small bar.
    let (up, down) = if small { (-5.0, 9.0) } else { (-8.0, 12.0) };
    let turn = if two.is_some_and(|l| l.small_first) { -1.0 } else { 1.0 };
    let at = |y: f32| pos2(left + 28.0, rect.center().y + turn * y);
    s::galley(ui.painter(), at(if two.is_some() { up } else { 0.0 }), Align::Min, text, color);
    if let Some(under) = under {
        s::galley(ui.painter(), at(down), Align::Min, under, color);
    }
    s::focus(ui, &resp, rect, round);
    if primary.dead { resp } else { resp.on_hover_cursor(egui::CursorIcon::PointingHand) }
}

/// A button of 32 points at the right of the bar.
fn round_button(ui: &Ui, id: &str, rect: Rect, glyph: Glyph, tip: &str, on: bool, color: Option<Color32>) -> Response {
    let resp = spot(ui, id, rect, tip);
    let k = over(ui, &resp, 0.12);
    let rest = if on { 0x47 } else { 0x24 };
    let fill = |alpha: u8, c: [u8; 3]| Color32::from_rgba_unmultiplied(c[0], c[1], c[2], alpha);
    ui.painter().rect_filled(rect, CornerRadius::same(4), w::mix(fill(rest, [0xac, 0xb2, 0xc9]), fill(0x42, [0xcd, 0xd5, 0xe2]), k));
    // The drawing of the cog leaves an edge free.
    let size = if glyph == glyphs::INFO {
        18.0
    } else if glyph == glyphs::COG {
        18.5
    } else {
        16.0
    };
    // The "i" and the heart keep their color under the pointer.
    let lit = if glyph == glyphs::INFO || glyph == glyphs::HEART { 0.0 } else { k };
    glyphs::paint(ui, Rect::from_center_size(rect.center(), Vec2::splat(size)), glyph, color.unwrap_or(w::mix(white(0x80), Color32::WHITE, lit)));
    s::focus(ui, &resp, rect, 4);
    s::tip_under(resp, tip)
}

/// The button at the bottom of a long page, which comes up when it is
/// `needed`. True when it was clicked.
fn to_top(ui: &Ui, page: Rect, needed: bool) -> bool {
    let k = ui.ctx().animate_bool_with_time(ui.scope_id().with("to top"), needed, 0.3);
    if k == 0.0 {
        return false;
    }
    let label = t!("Scroll To Top");
    let text = s::capitals(ui.painter(), label, w::font(12.0), 1.0, Color32::PLACEHOLDER);
    let size = vec2(text.size().x.ceil() + 64.0, 24.0);
    // In the middle of the window, not of the page.
    let middle = ui.ctx().content_rect().center().x.max(page.left() + size.x / 2.0);
    let rect = Rect::from_min_size(pos2((middle - size.x / 2.0).round(), page.bottom() - size.y * k), size);
    let resp = spot(ui, "to top", rect, label);
    let lit = over(ui, &resp, 0.12);
    let p = ui.painter().with_clip_rect(page);
    let bright = |c: Color32| w::mix(c, Color32::WHITE, 0.25 * lit);
    p.add(egui::Shadow { offset: [0, 0], blur: 8, spread: 0, color: Color32::from_black_alpha(0x88) }.as_shape(rect, 5));
    w::gradient_rounded(&p, rect, bright(hex(0x1757c4)), bright(hex(0x292d32)), false, CornerRadius { nw: 5, ne: 5, ..CornerRadius::ZERO });
    s::galley(&p, rect.center(), Align::Center, text, w::mix(hex(0x7cc4ff), Color32::WHITE, lit));
    resp.clicked()
}

/// A bar of how much is done.
fn progress(p: &Painter, rect: Rect, part: f32) {
    let round = CornerRadius::same((rect.height() / 2.0) as u8);
    p.rect_filled(rect, round, hex(0x151619));
    p.rect_filled(rect.with_max_x(rect.left() + rect.width() * part.clamp(0.0, 1.0)), round, hex(0x2d73ff));
}

/// The features of a game in Steam's order, by the categories of the store.
fn features(game: &Shown) -> Vec<(Option<Glyph>, &'static str)> {
    let partial = game.category(&[18]) && !game.category(&[28]);
    [
        (game.category(&[2]), Some(glyphs::PERSON), t!("Single-Player|steam")),
        (game.category(&[1, 20, 24, 27, 36, 37]), Some(glyphs::PEOPLE), t!("Multi-Player|steam")),
        (game.category(&[9, 38, 39]), Some(glyphs::PEOPLE), t!("Cooperative Play")),
        (game.category(&[44]), Some(glyphs::SCREEN), t!("Remote Play Together")),
        (game.category(&[22]), Some(glyphs::BURST), t!("Achievements|steam")),
        (game.category(&[23]), Some(glyphs::CLOUD), t!("Cloud Saves")),
        (game.category(&[30]), Some(glyphs::TOOLS), t!("Steam Workshop|steam")),
        (game.category(&[62]), Some(glyphs::PEOPLE), t!("Family Sharing")),
        (game.category(&[28]), Some(glyphs::PAD), t!("Full Controller Support|page")),
        (partial, Some(glyphs::PAD), t!("Partial Controller Support")),
        (game.category(&[55, 56]), Some(glyphs::PAD), t!("DualShock Support")),
        (game.category(&[57, 58]), Some(glyphs::PAD), t!("DualSense Support")),
        (game.category(&[59]), Some(glyphs::PAD), t!("Steam Input API")),
        (game.category(&[31]), Some(glyphs::SCREEN), t!("VR Support")),
        (game.category(&[61]), None, t!("HDR Support")),
    ]
    .into_iter()
    .filter_map(|(has, glyph, name)| has.then_some((glyph, name)))
    .collect()
}

/// "Runs on this computer via Steam Play", for what runs with Proton.
fn proton_line(game: &Shown) -> String {
    let (id, steam_id) = match (&game.custom, &game.installed, &game.owned) {
        (Some(g), ..) if client::non_steam_uses_proton(&g.exe) => (g.id, g.steam_app_id.unwrap_or(g.id)),
        (None, Some(g), Some(o)) if !cfg!(windows) => {
            let native = client::native_build(o, &g.install_dir);
            let choice = client::app_proton(game.id);
            if matches!((native, choice.as_deref()), (Some((true, _)), None) | (Some(_), Some(client::NATIVE)) | (Some((_, false)), _)) {
                return String::new();
            }
            (game.id, game.id)
        }
        _ => return String::new(),
    };
    let chosen = client::app_proton(id).filter(|c| c != client::DEFAULT_PROTON);
    let tool = match chosen {
        Some(name) => {
            let shown = client::proton_builds().into_iter().find(|b| b.0.eq_ignore_ascii_case(&name)).map_or(name, |b| b.1);
            t!("It uses {tool}, which you chose.", tool = shown)
        }
        None => client::default_proton(steam_id).map(|d| t!("Default ({tool})", tool = d)).unwrap_or_default(),
    };
    format!("{} {tool}", t!("Steam Play runs this title on this computer.")).trim_end().to_owned()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::builtin::library::themed_library_tests::with_ctx;
    use egui::Shape;

    /// Everything that `add` paints in a page area as wide as in a window of
    /// 1268 points, in the second of two frames.
    pub(in crate::builtin::library) fn painted(mut add: impl FnMut(&mut Ui)) -> Vec<Shape> {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        steam().apply(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1008.0, 1254.0));
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, &mut add);
            out.textures_delta.clear();
            shapes = out.shapes.into_iter().map(|s| s.shape).collect();
        }
        flat(shapes)
    }

    /// The shapes, and those inside of them.
    fn flat(shapes: Vec<Shape>) -> Vec<Shape> {
        shapes.into_iter().flat_map(|s| if let Shape::Vec(list) = s { flat(list) } else { vec![s] }).collect()
    }

    pub(in crate::builtin::library) fn steam() -> Theme {
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }
    }

    /// The texts among `shapes`, in the order they were painted.
    pub(in crate::builtin::library) fn texts(shapes: &[Shape]) -> Vec<(String, Pos2)> {
        shapes.iter().filter_map(|s| if let Shape::Text(t) = s { Some((t.galley.text().to_owned(), t.pos)) } else { None }).collect()
    }

    /// The page of game 620 from frame to frame, and what it asks for.
    pub(in crate::builtin::library) struct Bench {
        pub state: client::State,
        pub local: local::LocalState,
        pub library: Library,
        pub egui: egui::Context,
        pub registry: extensions::Registry,
        pub size: Vec2,
        time: f64,
    }

    impl Bench {
        /// Signed in, with the game in the account.
        pub fn new(installed: bool) -> Self {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            steam().apply(&egui);
            let local = with_ctx(&steam(), if installed { &[620] } else { &[] }, |cx| cx.local.clone());
            let mut bench = Self { state: client::State::default(), local, library: Library::default(), egui, registry: Default::default(), size: vec2(1008.0, 1254.0), time: 0.0 };
            bench.sign_in(20);
            bench
        }

        pub fn sign_in(&mut self, steam_id: u64) {
            let game = model::OwnedApp { app_id: 620, name: "Portal 2".into(), kind: "game".into(), categories: vec![22], cloud: Some(Default::default()), ..Default::default() };
            for event in [client::Event::LoggedIn { steam_id, account: "a".into() }, client::Event::Link(client::Link::Online), client::Event::Apps(vec![game])] {
                self.apply(event);
            }
        }

        pub fn apply(&mut self, event: client::Event) {
            self.state.apply(&event);
            self.with(|library, cx| library.on_event(&event, cx));
        }

        /// Run `f`, and name the commands it sent and the pages it opened.
        pub fn with(&mut self, f: impl FnOnce(&mut Library, &mut Ctx)) -> Vec<String> {
            let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
            let client = client::Client::from_sender(tx);
            let (theme, mut actions) = (steam(), Vec::new());
            f(&mut self.library, &mut Ctx::new(&self.state, &self.local, &theme, 1.0, &client, &mut self.registry, &mut actions));
            let sent = std::iter::from_fn(|| commands.try_recv().ok()).map(|c| format!("{c:?}"));
            sent.chain(actions.iter().filter_map(|a| if let extensions::Action::Navigate { page, .. } = a { Some(format!("open {page}")) } else { None })).collect()
        }

        /// A frame a tenth of a second after the last one.
        pub fn frame(&mut self, events: Vec<egui::Event>) -> (Vec<String>, Vec<Shape>) {
            self.time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            let (egui, mut shapes) = (self.egui.clone(), Vec::new());
            let sent = self.with(|library, cx| {
                let mut out = egui.run_ui(input, |ui| {
                    library.game_page(620, ui, &steam(), cx);
                    library.steam_questions(ui, cx);
                });
                out.textures_delta.clear();
                shapes = out.shapes.into_iter().map(|s| s.shape).collect();
            });
            (sent, flat(shapes))
        }

        /// The place of what has the keyboard.
        pub fn focused(&self) -> Option<Rect> {
            self.egui.memory(|m| m.focused()).and_then(|id| self.egui.read_response(id)).map(|r| r.rect)
        }
    }

    pub(in crate::builtin::library) fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }

    pub(in crate::builtin::library) fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    #[test]
    fn a_running_game_ends_after_a_question() {
        let mut bench = Bench::new(true);
        let press = |bench: &mut Bench| bench.with(|library, cx| library.steam_press(cx, 620));
        bench.apply(client::Event::GameStarted { app_id: 620 });
        for (answer, sent) in [(egui::Key::Escape, 0), (egui::Key::Enter, 1)] {
            assert!(press(&mut bench).is_empty());
            bench.frame(vec![]);
            let (_, shapes) = bench.frame(vec![]);
            assert!(texts(&shapes).iter().any(|t| t.0 == "Exit game?"));
            let (said, _) = bench.frame(vec![key(answer)]);
            assert_eq!(said.iter().filter(|c| c.starts_with("StopGame")).count(), sent, "{said:?}");
            assert!(bench.library.dialog.is_none());
        }
        // The question goes away with the game.
        press(&mut bench);
        bench.apply(client::Event::GameStopped { app_id: 620 });
        bench.frame(vec![]);
        assert!(bench.library.dialog.is_none());
        // Its start ends at once, as in Steam.
        bench.apply(client::Event::GameLaunching { app_id: 620 });
        assert_eq!(press(&mut bench), ["StopGame { app_id: 620 }"]);
    }

    #[test]
    fn a_connected_controller_brings_the_way_to_the_layout_of_the_game() {
        let mut bench = Bench::new(true);
        bench.state.apps.as_mut().unwrap().get_mut(&620).unwrap().categories = vec![28];
        let at = pos2(834.0, 353.0);
        bench.frame(vec![]);
        for events in [vec![egui::Event::PointerMoved(at)], vec![], vec![button(at, true)], vec![button(at, false)]] {
            bench.frame(events);
        }
        assert!(bench.library.menu_request.is_none(), "Steam shows nothing there without a controller");
        super::super::controller_layout::CONNECTED.set(Some(client::PadParts::ALL));
        bench.frame(vec![]);
        // Left of the cog, and before it for the keyboard too.
        let mut reached = Vec::new();
        for _ in 0..3 {
            bench.frame(vec![key(egui::Key::Tab)]);
            reached.push(bench.focused().expect("a focus").center());
        }
        assert_eq!(reached[1..], [at, pos2(876.0, 353.0)]);
        for events in [vec![egui::Event::PointerMoved(at)], vec![], vec![button(at, true)], vec![button(at, false)]] {
            bench.frame(events);
        }
        assert!(matches!(bench.library.menu_request, Some((620, MenuAct::Layout))));
    }

    #[test]
    fn the_page_has_steams_places() {
        let theme = steam();
        let shapes = with_ctx(&theme, &[620], |cx| {
            let mut library = Library::default();
            painted(|ui| assert!(library.steam_game_page(620, ui, &theme, cx)))
        });
        // The main button: 164 x 46, 10 under a picture of 320, 20 from the left. Its left end is #4fc830.
        let button = shapes.iter().find_map(|s| match s {
            Shape::Mesh(m) if m.calc_bounds() == Rect::from_min_size(pos2(20.0, 330.0), vec2(164.0, 46.0)) => Some(m.vertices.clone()),
            _ => None,
        });
        let button = button.expect("the main button");
        let left = button.iter().find(|v| v.pos.x == 20.0).unwrap().color;
        assert!(left.r().abs_diff(0x4f) <= 4 && left.g().abs_diff(0xc8) <= 4 && left.b().abs_diff(0x30) <= 4, "{left:?}");
        let words = texts(&shapes);
        let at = |word: &str| words.iter().find(|w| w.0 == word).unwrap_or_else(|| panic!("no {word:?} in {words:?}")).1;
        assert_eq!(at("PLAY").y.round(), at("PLAY").y, "on whole points");
        assert!((at("Store Page").x - 42.0).abs() <= 1.0, "{:?}", at("Store Page"));
        assert_eq!(at("ACTIVITY").x, 20.0);
        assert_eq!(at("NOTES").x, 674.0, "the right column");
    }

    fn posts(count: u64) -> Arc<Mutex<Option<Arc<Vec<store::events::GameEvent>>>>> {
        let post = |i: u64| store::events::GameEvent {
            gid: i.to_string(), title: format!("Post {i}"), kind: store::events::EventKind::SmallUpdate, time: now() - 86_400 * i,
            capsule: None, header: None, body: vec![], summary: String::new(), votes_up: 3, comments: 1,
        };
        Arc::new(Mutex::new(Some(Arc::new((0..count).map(post).collect()))))
    }

    #[test]
    fn the_keyboard_starts_at_the_main_button_and_the_page_follows_it() {
        let mut bench = Bench::new(true);
        bench.library.events.insert(620, posts(12));
        let main = Rect::from_min_size(pos2(20.0, 330.0), vec2(164.0, 46.0));
        let mut reached = Vec::new();
        for _ in 0..4 {
            bench.frame(vec![key(egui::Key::Tab)]);
            reached.push(bench.focused().expect("a focus").center());
        }
        assert_eq!(reached, [main.center(), pos2(876.0, 353.0), pos2(918.0, 353.0), pos2(960.0, 353.0)], "main, cog, details, heart");
        // Everything that gets the keyboard comes into view, below the bar.
        for _ in 0..30 {
            bench.frame(vec![key(egui::Key::Tab)]);
            for _ in 0..12 {
                bench.frame(vec![]);
            }
            let at = bench.focused().expect("a focus");
            assert!(at.top() >= 0.0 && at.bottom() <= bench.size.y && (at.top() >= 48.0 || at.height() <= 48.0), "{at:?}");
        }
    }

    #[test]
    fn a_conflict_can_be_solved_while_the_saves_wait() {
        let mut bench = Bench::new(true);
        // What the session tells after a game whose saves have a conflict.
        bench.apply(client::Event::CloudPending(vec![620]));
        let conflicts = vec![model::CloudConflict { name: "a.sav".into(), ..Default::default() }];
        bench.apply(client::Event::CloudReport { report: model::CloudReport { app_id: 620, conflicts, ..Default::default() }, held_launch: None });
        bench.frame(vec![]);
        let words = texts(&bench.frame(vec![]).1);
        let value = &words[words.iter().position(|w| w.0 == "CLOUD STATUS").unwrap() + 1];
        assert_eq!(value.0, "File conflict");
        let spot = value.1 + vec2(5.0, 4.0);
        for event in [egui::Event::PointerMoved(spot), button(spot, true), button(spot, false)] {
            bench.frame(vec![event]);
        }
        assert!(bench.library.props.is_some(), "the choice is there");
    }

    #[test]
    fn saves_that_are_only_here_are_not_up_to_date() {
        let mut bench = Bench::new(true);
        let (left_out, elsewhere) = (vec!["%GameInstall%saves/a.sav".to_owned()], vec![model::CloudElsewhere::default()]);
        let here = || model::CloudReport { app_id: 620, finished: now(), ..Default::default() };
        for (report, says) in [
            (here(), "Up to date"),
            (model::CloudReport { waiting: 1, ..here() }, "Out of sync"),
            (model::CloudReport { waiting: 1, left_out: left_out.clone(), ..here() }, "Cloud full"),
            // The other computer has something newer, which comes first.
            (model::CloudReport { left_out, elsewhere, asked: true, ..here() }, "Out of sync"),
        ] {
            bench.apply(client::Event::CloudReport { report, held_launch: None });
            bench.frame(vec![]);
            let words = texts(&bench.frame(vec![]).1);
            assert_eq!(words[words.iter().position(|w| w.0 == "CLOUD STATUS").unwrap() + 1].0, says);
        }
    }

    #[test]
    fn the_page_looks_again_whether_the_other_computer_is_done() {
        let mut bench = Bench::new(true);
        let looks = |bench: &mut Bench| (0..3).flat_map(|_| bench.frame(vec![]).0).filter(|c| c.starts_with("CloudSync")).count();
        let waits = |finished| {
            let report = model::CloudReport { app_id: 620, finished, asked: true, elsewhere: vec![Default::default()], ..Default::default() };
            client::Event::CloudReport { report, held_launch: None }
        };
        bench.apply(waits(now()));
        assert_eq!(looks(&mut bench), 0);
        bench.apply(waits(now() - CLOUD_AGAIN));
        assert_eq!(looks(&mut bench), 1, "once, until the answer is there");
        bench.apply(waits(now() - CLOUD_AGAIN));
        assert_eq!(looks(&mut bench), 1);
    }

    #[test]
    fn the_main_button_keeps_the_keyboard_while_it_is_dead() {
        let mut bench = Bench::new(true);
        bench.frame(vec![key(egui::Key::Tab)]);
        let main = bench.focused();
        bench.apply(client::Event::CloudSyncing { app_id: 620, sends: false });
        for _ in 0..3 {
            let (said, _) = bench.frame(vec![key(egui::Key::Enter)]);
            assert!(!said.iter().any(|c| c.starts_with("Launch")), "{said:?}");
        }
        assert!(main.is_some());
        assert_eq!(bench.focused(), main);
    }

    #[test]
    fn a_drag_on_the_stuck_bar_does_not_reach_the_page() {
        let mut bench = Bench::new(true);
        bench.library.events.insert(620, posts(12));
        let field = pos2(300.0, 20.0);
        let wheel = |y: f32| egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() };
        bench.frame(vec![]);
        bench.frame(vec![egui::Event::PointerMoved(pos2(500.0, 900.0))]);
        // The wheel works over the bar, too.
        for at in [pos2(500.0, 900.0), field] {
            bench.frame(vec![egui::Event::PointerMoved(at)]);
            bench.frame(vec![wheel(-250.0)]);
            for _ in 0..12 {
                bench.frame(vec![]);
            }
        }
        let shapes = bench.frame(vec![]).1;
        let status = texts(&shapes).into_iter().find(|t| t.0.starts_with("Write to your friends")).expect("the status field").1;
        assert!(status.y < 48.0, "it is under the bar: {status:?}");
        let over = pos2(300.0, status.y.max(2.0) + 6.0);
        bench.frame(vec![egui::Event::PointerMoved(over)]);
        bench.frame(vec![button(over, true)]);
        bench.frame(vec![egui::Event::PointerMoved(over + vec2(80.0, 0.0))]);
        assert_eq!(bench.focused(), None);
        assert_eq!(bench.egui.dragged_id().and_then(|id| bench.egui.read_response(id)).map(|r| r.rect.height()), Some(BAR[1]), "the bar is what is dragged");
        bench.frame(vec![button(over + vec2(80.0, 0.0), false)]);
    }

    #[test]
    fn tab_reaches_the_buttons_and_the_links() {
        let theme = steam();
        with_ctx(&theme, &[620], |cx| {
            let ctx = egui::Context::default();
            ui::install_fonts(&ctx);
            theme.apply(&ctx);
            let (mut library, mut reached) = (Library::default(), Vec::new());
            for _ in 0..24 {
                let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
                let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1008.0, 1254.0)));
                let mut out = ctx.run_ui(egui::RawInput { screen_rect, events: vec![tab], ..Default::default() }, |ui| assert!(library.steam_game_page(620, ui, &theme, cx)));
                out.textures_delta.clear();
                reached.extend(ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).map(|r| r.rect.center()));
            }
            let main = Rect::from_min_size(pos2(20.0, 330.0), vec2(164.0, 46.0));
            for (what, place) in [("main button", main.center()), ("cog", pos2(876.0, 353.0)), ("details", pos2(918.0, 353.0)), ("heart", pos2(960.0, 353.0))] {
                assert!(reached.iter().any(|at| at.distance(place) < 2.0), "{what} at {place:?}: {reached:?}");
            }
            assert!(reached.iter().any(|at| (at.y - 411.0).abs() < 3.0), "the links: {reached:?}");
        });
    }

    #[test]
    fn another_sign_in_asks_for_everything_again() {
        let mut bench = Bench::new(true);
        let first = bench.frame(vec![]).0;
        for command in ["LoadGamePage", "LoadMyReview", "CloudSync", "Hub"] {
            assert!(first.iter().any(|c| c.starts_with(command)), "{command}: {first:?}");
        }
        assert!(bench.frame(vec![]).0.is_empty(), "once");
        bench.apply(client::Event::LoggedOut { reason: String::new() });
        bench.sign_in(30);
        assert_eq!(bench.frame(vec![]).0, first);
    }

    #[test]
    fn a_non_steam_game_with_choices_leaves_after_a_question() {
        const PLAIN: AppId = CUSTOM_ID_BIT | 0x7ff_fff1;
        const CHOSEN: AppId = CUSTOM_ID_BIT | 0x7ff_fff2;
        let mut bench = Bench::new(true);
        bench.library.custom = [PLAIN, CHOSEN].map(|id| CustomGame { id, name: "Tool".into(), exe: "/bin/tool".into(), ..Default::default() }).to_vec();
        client::set_app_proton(CHOSEN, Some("GE-Proton".into()));
        for id in [PLAIN, CHOSEN] {
            bench.with(|library, cx| library.apply_menu(cx, id, MenuAct::Uninstall));
        }
        assert_eq!(bench.library.custom.iter().map(|g| g.id).collect::<Vec<_>>(), [CHOSEN]);
        bench.frame(vec![]);
        bench.frame(vec![key(egui::Key::Enter)]);
        assert!(bench.library.custom.is_empty() && bench.library.dialog.is_none());
        assert_eq!(client::app_proton(CHOSEN), None);
    }

    #[test]
    fn the_store_is_asked_again_a_minute_after_a_failure() {
        let mut library = Library::default();
        let failed = |ago: u64| std::time::Instant::now().checked_sub(std::time::Duration::from_secs(ago)).map(|at| Arc::new(Mutex::new(Some(Err(at)))));
        // `checked_sub`: the clock may start at boot.
        let (Some(old), Some(young)) = (failed(61), failed(5)) else { return };
        library.steam.game.store = [(620, old), (570, young)].into();
        assert!(library.steam_store(620).is_none() && library.steam_store(570).is_none());
        let slot = |library: &Library, id| library.steam.game.store[&id].lock().unwrap().is_none();
        assert!(slot(&library, 620), "a new request");
        assert!(!slot(&library, 570), "not yet");
        *library.steam.game.store[&620].lock().unwrap() = Some(Ok(Default::default()));
        assert!(library.steam_store(620).is_some());
    }

    #[test]
    fn nothing_in_the_details_lies_over_something_else() {
        for width in [1268.0, 1008.0, 884.0, 820.0, 751.0, 600.0, 480.0] {
            let mut bench = Bench::new(true);
            bench.size = vec2(width, 1400.0);
            let categories = vec![2, 1, 9, 22, 23, 28, 30, 62];
            bench.apply(client::Event::Apps(vec![model::OwnedApp { app_id: 620, name: "Portal 2".into(), kind: "game".into(), categories, ..Default::default() }]));
            let story = "A long story about a robot and a potato that go on a journey through the ruins of an old laboratory. ".repeat(2);
            let details = store::Details { short_description: story.clone(), developers: vec!["SHIFT UP Corporation".into()], publishers: vec!["PlayStation Publishing LLC".into()], release_date: "11 June 2025".into(), ..Default::default() };
            bench.library.steam.game.store.insert(620, Arc::new(Mutex::new(Some(Ok(Arc::new(details))))));
            bench.library.steam.game.details.insert(620);
            for _ in 0..6 {
                bench.frame(vec![]);
            }
            let top = ((width / 3.0).min(320.0)).round() + BAR[(width <= NARROW) as usize];
            let bottom = top + bench.library.steam.game.details_height;
            let texts: Vec<(String, Rect)> = bench.frame(vec![]).1.iter().filter_map(|s| if let Shape::Text(t) = s { Some((t.galley.text().to_owned(), t.galley.mesh_bounds.translate(t.pos.to_vec2()))) } else { None }).collect();
            let inside: Vec<_> = texts.iter().filter(|t| t.1.is_positive() && t.1.top() >= top && t.1.bottom() <= bottom).collect();
            for word in [story.as_str(), "SHIFT UP Corporation", "11 June 2025", "Full Controller Support", "Family Sharing", "620"] {
                assert!(inside.iter().any(|t| t.0 == word), "{word} at {width}: {inside:?}");
            }
            let text = inside.iter().find(|t| t.0 == story).unwrap().1;
            assert!(text.width() > 180.0, "{width}: {text:?}");
            for (i, a) in inside.iter().enumerate() {
                assert!(a.1.left() >= SIDE && a.1.right() <= width - GUTTER - SIDE, "{a:?} at {width}");
                for b in &inside[i + 1..] {
                    assert!(!a.1.shrink(0.5).intersects(b.1.shrink(0.5)), "{a:?} and {b:?} at {width}");
                }
            }
        }
    }

    #[test]
    fn the_player_shows_once_every_copy_is_in_use() {
        let member = |steam_id| model::FamilyMember { steam_id, ..Default::default() };
        let family = model::Family { members: vec![member(1), member(2), member(3)], ..Default::default() };
        let mut state = client::State { steam_id: 1, family: Some(Ok(model::FamilyStatus { family: Some(family), ..Default::default() })), ..Default::default() };
        assert_eq!(family_player(&state, 620, 1), None);
        state.apply(&client::Event::Personas(vec![model::Persona { steam_id: 3, game_app_id: Some(620), ..Default::default() }]));
        assert_eq!(family_player(&state, 620, 1), Some(3), "a friend's status");
        state.apply(&client::Event::FamilyRunning([(620, vec![1, 2])].into()));
        assert_eq!((family_player(&state, 620, 1), family_player(&state, 620, 2)), (Some(2), None));
        state.apply(&client::Event::FamilyRunning([(620, vec![2, 3])].into()));
        assert_eq!(family_player(&state, 620, 2), Some(2));
        state.apply(&client::Event::Link(client::Link::Offline));
        assert_eq!(family_player(&state, 620, 2), None);
    }

    #[test]
    fn a_shared_game_says_whose_copy_it_is() {
        let says = |copy, copies, player| family_words(1, copy, copies, player);
        assert_eq!(says(Some(2), 1, None), ("From your Steam Family library".into(), None));
        assert_eq!(says(Some(2), 1, Some(3)), ("A Steam Family game that {name} is using now".into(), Some(3)));
        assert_eq!(says(Some(2), 2, None), ("A Steam Family copy that belongs to {name}".into(), Some(2)));
        assert_eq!(says(Some(1), 2, None), ("From your Steam library.".into(), None));
        assert_eq!(says(Some(1), 1, Some(3)), ("Someone in your Steam Family is using your copy: {name}".into(), Some(3)));
        assert_eq!(says(None, 3, None).1, None, "none was chosen yet");
    }

    #[test]
    fn what_is_going_on_is_shown_in_every_width() {
        let script = client::Event::InstallScript { app_id: 620, step: Some("Microsoft Visual C++ 2019 Redistributable (x64)".into()) };
        let shaders = client::Event::ShaderCompile { app_id: 620, done: 1, total: 2 };
        let download = model::DownloadStatus { app_id: 620, phase: model::DownloadPhase::Downloading, downloaded: 3, download_total: 10, ..Default::default() };
        for (event, head, about) in [(script, "RUNNING", "Microsoft"), (shaders, "COMPILING", "50% Complete"), (client::Event::Download(download), "UPDATING", "30% Complete")] {
            for width in [1008.0, 751.0, 600.0, 480.0] {
                let mut bench = Bench::new(true);
                bench.size = vec2(width, 800.0);
                bench.apply(event.clone());
                bench.frame(vec![]);
                let shapes = bench.frame(vec![]).1;
                for start in [head, about] {
                    let place = shapes.iter().find_map(|s| if let Shape::Text(t) = s && t.galley.text().starts_with(start) { Some(s.visual_bounding_rect()) } else { None });
                    let place = place.unwrap_or_else(|| panic!("no {start} at {width}"));
                    assert!(place.width() > 20.0 && place.left() > 184.0 && place.right() < width - 158.0, "{start} at {width}: {place:?}");
                }
            }
        }
    }

    #[test]
    fn the_logo_stands_where_the_game_wants_it() {
        let room = Rect::from_min_size(pos2(26.0, 16.0), vec2(944.0, 200.0));
        assert_eq!(logo_place(room, None), (Rect::from_min_size(pos2(26.0, 116.0), vec2(472.0, 100.0)), Align2::LEFT_BOTTOM));
        let place = model::LogoPlace { pin: "UpperCenter".into(), width: 25.0, height: 40.0 };
        assert_eq!(logo_place(room, Some(&place)), (Rect::from_min_size(pos2(380.0, 16.0), vec2(236.0, 80.0)), Align2::CENTER_TOP));
    }

    #[test]
    fn links_wrap_and_the_rest_goes_behind_the_dots() {
        let widths = [100.0; 6];
        let (places, rows) = flow(&widths, 936.0, 44.0, 3, 46.0);
        assert_eq!((rows, places[5]), (1, Some((720.0, 0))));
        let (places, rows) = flow(&widths, 500.0, 44.0, 3, 46.0);
        assert_eq!((rows, places[3], places[4]), (2, Some((432.0, 0)).filter(|p: &(f32, usize)| p.0 + 100.0 <= 500.0).or(Some((0.0, 1))), Some((144.0, 1))));
        // One line only: the last ones have no place, and the dots have one.
        let (places, rows) = flow(&widths, 500.0, 44.0, 1, 46.0);
        assert_eq!((rows, places), (1, vec![Some((0.0, 0)), Some((144.0, 0)), Some((288.0, 0)), None, None, None]));
    }

    #[test]
    fn times_and_sizes_read_as_in_steam() {
        assert_eq!((played(119), played(120), played(1410), played(72_270)), ("119 minutes".into(), "2 hours".into(), "23.5 hours".into(), "1,204.5 hours".into()));
        assert_eq!((size(74_018_979), size(16 << 30)), ("70.59 MB".into(), "16 GB".into()));
        let now = 1_798_243_200 + 3600; // 26 December 2026, 01:00
        assert_eq!((day(now - 1800, now, false), day(now - 7200, now, false)), ("Today".into(), "Yesterday".into()));
        assert_eq!((day(now - 86_400 * 21, now, false), day(now - 86_400 * 21, now, true)), ("Dec 5".into(), "December 5".into()));
        assert_eq!(day(1_738_713_600, now, true), "Feb 5, 2025", "with the year of another year");
        assert_eq!(written(i18n::Lang::French, "décembre", 5, None, true), "5 décembre");
        assert_eq!(written(i18n::Lang::Spanish, "diciembre", 5, None, true), "5 de diciembre");
        assert_eq!(written(i18n::Lang::Spanish, "dic", 5, None, false), "5 dic");
        assert_eq!(written(i18n::Lang::Chinese, "12月", 5, Some(2025), false), "2025年12月5日");
    }

    #[test]
    fn the_main_button_follows_the_state_of_the_game() {
        let theme = steam();
        with_ctx(&theme, &[620], |cx| {
            let mut library = Library::default();
            let mut of = |id| library.steam_primary(cx, id);
            let play = of(620);
            assert_eq!((play.label, play.look, play.press, play.dead), ("Play", s::Action::Play, Press::Main, false));
            // A queued one starts at once.
            for (installed, label) in [(true, "Update"), (false, "Download")] {
                let mut bench = Bench::new(installed);
                let press = |bench: &mut Bench| bench.with(|library, cx| {
                    assert_eq!(library.steam_primary(cx, 620).label, label);
                    library.steam_press(cx, 620);
                });
                bench.apply(client::Event::DownloadQueue([570, 440, 620].map(|app_id| client::download::InstallRequest { app_id, ..Default::default() }).into()));
                assert_eq!(press(&mut bench), ["StartDownload { app_id: 620 }"]);
            }
            // Not in the account: only the store has it.
            assert_eq!((of(570).label, of(570).press), ("Purchase", Press::Buy));
        });
    }
}
