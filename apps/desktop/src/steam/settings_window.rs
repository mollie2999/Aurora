//! The settings in a window of their own, and the frame of such a window: a
//! list of pages at the left and the page at the right. The properties of a
//! game have the same frame. `settings_pages.rs` draws what is in the settings.
//!
//! A window is [`window`] around one call of [`list`] and one of [`page`], both
//! with the ui that the window gives. The cards of a page are
//! `ui::steam_style::card`, `setting` and what follows them there.

use super::glyphs::{self, Glyph};
use super::shell;
use crate::app::SteamApp;
use egui::{Align, Color32, Context, CornerRadius, Rect, Role, ScrollArea, Sense, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportId, WidgetInfo, pos2, vec2};
use extensions::{Action, Env};
use i18n::t;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

const LIST: Color32 = hex(0x2a2d34);
const PAGE: Color32 = hex(0x171d25);
/// Text and glyphs of the list at rest.
const SOFT: Color32 = hex(0xb8bcbf);
const SQUARE: CornerRadius = CornerRadius::ZERO;

/// Size of the settings window at first, and the smallest one.
const SIZE: [f32; 2] = [850.0, 722.0];
/// Where the page begins to scroll, under its title.
const SCROLL_TOP: f32 = 68.0;

/// The page that the settings ask for to open the dialog for product keys. No
/// page has this name: [`show`] opens the dialog instead.
pub const ACTIVATE: &str = "activate-product";

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {
    pub open: bool,
    /// The window was asked for: it comes to the front, also when it is open.
    asked: bool,
    /// It is on screen.
    seen: bool,
    /// The settings were on screen in the last frame, here or over a game.
    shown: bool,
    /// A button here opened something in the main window, which has to come to
    /// the front, or out of the tray.
    pub to_main: bool,
}

impl State {
    /// Opens the window. `arg` is the page that a link names. True when it has
    /// to begin at the first page, as a new window of Steam does.
    pub fn show(&mut self, arg: Option<&str>) -> bool {
        self.asked = true;
        !std::mem::replace(&mut self.open, true) && arg.is_none()
    }

    /// Whether the settings went since the last frame, in whatever way.
    pub fn went(&mut self, shown: bool) -> bool {
        std::mem::replace(&mut self.shown, shown) && !shown
    }

    /// Nobody is signed in: the window goes with the account it was about, and
    /// then this is true. One that was asked for before the sign-in stays.
    pub fn signed_out(&mut self) -> bool {
        let gone = std::mem::take(&mut self.seen) && self.open;
        self.open &= !gone;
        gone
    }
}

pub fn window_id() -> ViewportId {
    ViewportId::from_hash_of("settings-window")
}

/// Whether the settings are drawn in their window. The overlay of a game draws
/// them too.
pub fn is_own(ui: &Ui) -> bool {
    ui.ctx().viewport_id() == window_id()
}

/// Called on every frame, see [`super::windows`].
pub fn show(app: &mut SteamApp, ctx: &Context, actions: &mut Vec<Action>) {
    // The settings were a page of the main window when this theme was chosen there.
    if app.prefs.page == "settings" {
        app.prefs.page = "library".into();
        app.current_arg = None;
        app.steam.settings.open = true;
    }
    // And they were a step of its history, which leads to pages only.
    app.back.retain(|step| step.0 != "settings");
    app.forward.retain(|step| step.0 != "settings");
    // Big Picture has settings of its own and covers the screen.
    if !app.steam.settings.open || app.bigpicture.active {
        return;
    }
    let title = t!("Aurora Settings");
    if std::mem::take(&mut app.steam.settings.asked) && app.steam.settings.seen && raise(ctx, app.tray.wayland(), window_id(), title) {
        return;
    }
    let mut asked = Vec::new();
    let open = window(ctx, window_id(), title, SIZE, |ui| {
        let env = Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions: &mut asked };
        app.registry.show_page("settings", ui, env);
        super::menus::leaving(app, ui.ctx());
        crate::parental::show(app, ui.ctx(), crate::parental::Place::Settings, &mut asked);
    });
    (app.steam.settings.open, app.steam.settings.seen) = (open, open);
    for action in asked {
        // What opens in the main window brings it to the front.
        if let Action::Navigate { page, .. } = &action {
            app.steam.settings.to_main = true;
            ctx.request_repaint_of(ViewportId::ROOT);
            if page == ACTIVATE {
                app.activate = Some(Default::default());
                continue;
            }
        }
        actions.push(action);
    }
}

/// The wheel and the middle button in the windows of [`window`]. eframe calls
/// `App::raw_input_hook` for the main window only, because these are drawn
/// within its frame.
pub struct Wheel {
    flags: crate::builtin::settings::SharedFlags,
    windows: std::collections::HashMap<ViewportId, crate::autoscroll::AutoScroll>,
}

impl Wheel {
    pub fn new(flags: crate::builtin::settings::SharedFlags) -> Self {
        Self { flags, windows: Default::default() }
    }
}

impl egui::Plugin for Wheel {
    fn debug_name(&self) -> &'static str {
        "steam-wheel"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        if let Some(autoscroll) = self.windows.get_mut(&input.viewport_id) {
            let (speed, smooth) = {
                let flags = self.flags.lock().unwrap();
                (flags.scroll_speed, flags.smooth_scroll)
            };
            crate::app::scroll_input(ctx, input, Some(autoscroll), speed, smooth);
        }
    }
}

/// What [`window`] remembers while a window is open.
#[derive(Clone, Copy)]
struct Place {
    /// The size it opened with.
    first: Vec2,
    /// Its size now, in points of `zoom`.
    size: Vec2,
    zoom: f32,
}

fn place_id(id: ViewportId) -> egui::Id {
    egui::Id::unique(("steam-window", id))
}

/// Brings an open window to the front. Where the desktop does not let a program
/// do that, the window has to close for the length of a frame, because a new one
/// opens in front: then this is true, and it is not to be drawn now.
pub fn raise(ctx: &Context, wayland: bool, id: ViewportId, title: &str) -> bool {
    let close = !crate::chrome::to_front(ctx, wayland, id, title);
    if close {
        reopen(ctx, id);
    }
    close
}

/// Lets a window that is not drawn in this frame open again with the size it has.
fn reopen(ctx: &Context, id: ViewportId) {
    ctx.data_mut(|d| {
        if let Some(mut place) = d.get_temp::<Place>(place_id(id)) {
            place.first = place.size;
            d.insert_temp(place_id(id), place);
        }
    });
    ctx.request_repaint();
}

/// A window of the Steam interface: the light at its top edge, the three
/// buttons, the edges to resize it by. `size` is the first size and the
/// smallest one. False once it has been closed.
pub fn window(ctx: &Context, id: ViewportId, title: &str, size: [f32; 2], add: impl FnMut(&mut Ui)) -> bool {
    window_from(ctx, id, title, size, size, add)
}

/// [`window`] that can be made smaller than it opens, down to `least`.
pub fn window_from(ctx: &Context, id: ViewportId, title: &str, size: [f32; 2], least: [f32; 2], add: impl FnMut(&mut Ui)) -> bool {
    window_with(ctx, id, title, size, least, shell::window_buttons, add)
}

/// [`window`] with only the cross in its corner, as Steam has small windows.
pub fn dialog(ctx: &Context, id: ViewportId, title: &str, size: [f32; 2], add: impl FnMut(&mut Ui)) -> bool {
    window_with(ctx, id, title, size, size, shell::window_cross, add)
}

fn window_with(ctx: &Context, id: ViewportId, title: &str, size: [f32; 2], least: [f32; 2], buttons: fn(&Ui, egui::Pos2), mut add: impl FnMut(&mut Ui)) -> bool {
    ctx.with_plugin(|wheel: &mut Wheel| _ = wheel.windows.entry(id).or_default());
    let mut open = true;
    ctx.show_viewport_immediate(id, builder(ctx, id, title, size, least), |ui, _| {
        open &= framed_with(ui, id, least, 1.0, buttons, |ui| {
            crate::chrome::drag_area(ui, ui.max_rect().with_max_y(32.0), true);
            add(ui);
        });
    });
    if !open {
        closed(ctx, id);
    }
    open
}

/// What a window of the Steam interface asks the system for. `first` is its
/// size when it opens, which does not follow it while it is open.
pub fn builder(ctx: &Context, id: ViewportId, title: &str, first: [f32; 2], least: [f32; 2]) -> ViewportBuilder {
    let new = Place { first: first.into(), size: first.into(), zoom: ctx.zoom_factor() };
    let first = ctx.data_mut(|d| d.get_temp_mut_or(place_id(id), new).first);
    ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(first)
        .with_min_inner_size(least)
        .with_decorations(crate::chrome::system_frame(ctx))
        .with_icon(std::sync::Arc::new(ui::brand::window_icon(64)))
}

/// The inside of a window made with [`builder`]: `add`, and over it the light,
/// the buttons and the edges. `light` is how strong the light of the top edge
/// is, 0 to 1. False once it has been closed.
pub fn framed(ui: &mut Ui, id: ViewportId, least: [f32; 2], light: f32, add: impl FnOnce(&mut Ui)) -> bool {
    framed_with(ui, id, least, light, shell::window_buttons, add)
}

fn framed_with(ui: &mut Ui, id: ViewportId, least: [f32; 2], light: f32, buttons: fn(&Ui, egui::Pos2), add: impl FnOnce(&mut Ui)) -> bool {
    let open = !ui.input(|i| i.viewport().close_requested());
    let all = ui.max_rect();
    let first = ui.data(|d| d.get_temp::<Place>(place_id(id))).map_or(all.size(), |place| place.first);
    keep_size(ui.ctx(), place_id(id), Place { first, size: all.size(), zoom: ui.ctx().zoom_factor() }, least.into());
    add(ui);
    ui.ctx().with_plugin(|wheel: &mut Wheel| wheel.windows.get(&id).inspect(|scroll| scroll.paint(ui.ctx(), s::BLUE)).is_some());
    let p = ui.painter();
    // Steam has a shadow inside the window along its top edge.
    w::gradient(p, all.with_max_y(all.top() + 8.0), Color32::from_black_alpha(24), Color32::TRANSPARENT, false);
    if ui.input(|i| i.viewport().focused != Some(false)) {
        let color = |c: u32| w::mix(Color32::BLACK, hex(c), light);
        w::gradient(p, all.with_max_y(all.top() + 1.0), color(0x00b5e4), color(0x2d5be4), true);
    }
    if crate::chrome::system_frame(ui.ctx()) {
        return open;
    }
    buttons(ui, all.right_top());
    if !crate::chrome::fills_screen(ui.ctx()) {
        shell::grip(ui.painter(), all.right_bottom());
    }
    crate::chrome::resize_edges(ui);
    open
}

/// Forgets a window that is not drawn any more. The next one opens anew.
pub fn closed(ctx: &Context, id: ViewportId) {
    ctx.data_mut(|d| d.remove::<Place>(place_id(id)));
    ctx.with_plugin(|wheel: &mut Wheel| _ = wheel.windows.remove(&id));
}

/// With another scale of the interface a window keeps its pixels, so the pages
/// would get less room. It takes the size it had in points, as far as the
/// monitor allows.
fn keep_size(ctx: &Context, key: egui::Id, now: Place, least: Vec2) {
    let last = ctx.data_mut(|d| {
        let last = d.get_temp::<Place>(key);
        d.insert_temp(key, now);
        last
    });
    if let Some(last) = last.filter(|last| last.zoom != now.zoom) {
        let most = ctx.input(|i| i.viewport().monitor_size).unwrap_or(Vec2::INFINITY);
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(least.min(most)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(last.size.min(most)));
    }
}

/// One line of the list.
pub enum Entry<'a, T> {
    /// A page, its name, and its glyph in the settings.
    Page(T, &'a str, Option<Glyph>),
    /// The line between two groups.
    Line,
}

/// The list and the page, side by side.
fn split(all: Rect) -> (Rect, Rect) {
    all.split_left_right_at_x(all.left() + ((all.width() - 58.0) / 4.0).round().clamp(160.0, 220.0))
}

/// Which way the next page comes in: 1 from below, -1 from above.
fn way() -> egui::Id {
    egui::Id::unique("steam-page-way")
}

/// The list at the left, under `heading`. Returns the page that was clicked,
/// also when it is the current one: it goes back to its beginning.
pub fn list<T: Copy + PartialEq>(ui: &mut Ui, heading: &str, entries: &[Entry<T>], current: T) -> Option<T> {
    let (all, _) = split(ui.max_rect());
    ui.painter().rect_filled(all, SQUARE, LIST);
    let format = egui::TextFormat { line_height: Some(24.0), ..egui::TextFormat::simple(w::font_bold(17.0), s::BLUE) };
    let mut job = egui::text::LayoutJob::single_section(heading.to_uppercase(), format);
    job.wrap.max_width = all.width() - 28.0;
    let text = ui.painter().layout_job(job);
    let top = all.top() + 36.0;
    let under = top + text.size().y + 20.0;
    ui.painter().galley(pos2(all.left() + 24.0, top), text, s::BLUE);

    let mut picked = None;
    let rest = all.with_min_y(under.min(all.bottom()));
    let mut ui = ui.new_child(UiBuilder::new().id_salt("steam-pages").max_rect(rest));
    let area = ScrollArea::vertical().auto_shrink(false);
    w::page_scroll(&ui, area).show(&mut ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let lit = |i: usize| matches!(entries.get(i), Some(Entry::Page(page, ..)) if *page == current);
        for (i, entry) in entries.iter().enumerate() {
            let Entry::Page(page, name, glyph) = entry else {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                // Beside the current page there is only its place.
                if !lit(i + 1) && !lit(i.wrapping_sub(1)) {
                    ui.painter().rect_filled(line.shrink2(vec2(12.0, 0.0)), SQUARE, s::MENU);
                }
                continue;
            };
            let side = if glyph.is_some() { 56.0 } else { 24.0 };
            // A name that is too long for one line gets a second one.
            let format = egui::TextFormat { line_height: Some(18.0), ..egui::TextFormat::simple(w::font(14.0), Color32::PLACEHOLDER) };
            let mut job = egui::text::LayoutJob::single_section(name.to_string(), format);
            (job.wrap.max_width, job.wrap.max_rows) = (ui.available_width() - 8.0 - side, 2);
            let name_lines = ui.painter().layout_job(job);
            let more = 18.0 * (name_lines.rows.len() as f32 - 1.0);
            let height = if glyph.is_some() { 40.0 } else { 36.0 } + more;
            let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
            let on = *page == current;
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, name));
            let (fill, color) = if on {
                (s::MENU, Color32::WHITE)
            } else if resp.hovered() {
                (s::LIT, s::MENU)
            } else {
                (LIST, SOFT)
            };
            let p = ui.painter();
            p.rect_filled(row, SQUARE, fill);
            if let Some(glyph) = glyph {
                glyphs::paint(ui, Rect::from_min_size(pos2(row.left() + 24.0, row.center().y - 10.0), Vec2::splat(20.0)), *glyph, color);
            }
            s::galley(p, pos2(row.left() + side, row.center().y - more / 2.0), Align::Min, name_lines, color);
            s::focus(ui, &resp, row.shrink(3.0), SQUARE);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                picked = Some(*page);
                let up = on || (i + 1..entries.len()).any(lit);
                ui.data_mut(|d| d.insert_temp(way(), if up { -1.0f32 } else { 1.0 }));
            }
        }
        ui.add_space(8.0);
    });
    picked
}

/// The page at the right. `title` stays while the rest scrolls under it; a page
/// with another title slides in, from the side of the list where it stands.
/// With `back` there is an arrow before the title, named by it; true when it
/// was clicked.
pub fn page(ui: &mut Ui, title: &str, back: Option<&str>, add: impl FnOnce(&mut Ui)) -> bool {
    page_with(ui, title, back, Body::Faded, add)
}

/// The page of a game's properties. It begins 2 points higher than one of the
/// settings, and what scrolls away is cut off there.
pub fn plain_page(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    page_with(ui, title, None, Body::Plain, add);
}

/// A page that does not scroll as a whole: `add` gets the space from under the
/// title to the edge of the window and scrolls a part of it.
pub fn fixed_page(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    page_with(ui, title, None, Body::Fixed, add);
}

/// What is under the title of a page.
#[derive(PartialEq)]
enum Body {
    /// It scrolls, and fades out under the title.
    Faded,
    /// It scrolls.
    Plain,
    /// It scrolls a part of itself.
    Fixed,
}

fn page_with(ui: &mut Ui, title: &str, back: Option<&str>, kind: Body, add: impl FnOnce(&mut Ui)) -> bool {
    let (_, all) = split(ui.max_rect());
    ui.painter().rect_filled(all, SQUARE, PAGE);
    let key = egui::Id::unique(title);
    let store = ui.scope_id().with("steam-page");
    let now = ui.input(|i| i.time);
    let (last, since) = ui.data(|d| d.get_temp::<(egui::Id, f64)>(store)).unwrap_or((key, f64::MIN));
    let new = last != key;
    let since = if new { now } else { since };
    ui.data_mut(|d| d.insert_temp(store, (key, since)));
    // Nothing for 0.08 s, then the page comes in within 0.32 s.
    let k = egui::emath::easing::cubic_out((((now - since) as f32 - 0.08) / 0.32).clamp(0.0, 1.0));
    if k < 1.0 {
        ui.ctx().request_repaint();
    }

    let mut ui = ui.new_child(UiBuilder::new().id_salt(("steam-page", key)).max_rect(all));
    ui.set_clip_rect(all.intersect(ui.clip_rect()));
    ui.set_opacity(k);
    let from = ui.data(|d| d.get_temp::<f32>(way())).unwrap_or(1.0);
    let shift = vec2(0.0, (from * 0.12 * all.height() * (1.0 - k)).round());
    let scrolls = kind != Body::Fixed;
    let body = all.with_min_y(all.top() + if kind == Body::Plain { SCROLL_TOP + 10.0 } else { SCROLL_TOP }).translate(shift);
    // The cards keep the place of the scroll bar free, also without one.
    let sides = (all.left() + 24.0)..=(all.right() - 26.0);
    let inside = body.with_min_y(body.top() + if scrolls { 0.0 } else { 10.0 });
    let mut inner = ui.new_child(UiBuilder::new().max_rect(if scrolls { body } else { Rect::from_x_y_ranges(sides.clone(), inside.y_range()) }));
    inner.set_clip_rect(body.intersect(all).intersect(ui.clip_rect()));
    inner.spacing_mut().item_spacing.y = 0.0;
    if !scrolls {
        add(&mut inner);
    } else {
        let mut area = ScrollArea::vertical().auto_shrink(false);
        if new {
            area = area.vertical_scroll_offset(0.0);
        }
        w::page_scroll(&inner, area).show(&mut inner, |ui| {
            if kind == Body::Faded {
                ui.add_space(12.0);
            }
            let content = Rect::from_x_y_ranges(sides, ui.cursor().top()..=f32::INFINITY);
            let cards = ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
                add(ui);
            });
            ui.advance_cursor_after_rect(cards.response.rect);
            ui.add_space(24.0);
        });
        if kind == Body::Faded {
            let fade = Rect::from_min_max(body.min, pos2(all.right() - 14.0, body.top() + 24.0));
            w::gradient(ui.painter(), fade, PAGE, Color32::TRANSPARENT, false);
        }
    }

    let mut at = pos2(all.left() + 24.0, all.top() + 46.0) + shift;
    let mut clicked = false;
    if let Some(back) = back {
        let spot = Rect::from_min_size(pos2(at.x, at.y - 14.0), Vec2::splat(28.0));
        let resp = ui.interact(spot, ui.scope_id().with("back"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, back));
        let color = if resp.hovered() { Color32::WHITE } else { SOFT };
        glyphs::paint(&ui, Rect::from_center_size(spot.center() - vec2(6.0, 0.0), Vec2::splat(16.0)), glyphs::BACK, color);
        s::focus(&ui, &resp, spot.translate(vec2(-6.0, 0.0)), CornerRadius::same(2));
        clicked = resp.on_hover_text(back).clicked();
        at.x += 28.0;
    }
    s::line(ui.painter(), at, Align::Min, title, w::font_bold(22.0), Color32::WHITE);
    clicked
}

/// What `add` paints on a page of 602 points, as wide as in the smallest window: the texts and the filled rectangles.
#[cfg(test)]
pub fn painted(add: impl FnMut(&mut Ui)) -> (Vec<String>, Vec<(Rect, Color32)>) {
    let shapes = shapes(add);
    (texts(&shapes).into_iter().map(|t| t.0).collect(), rects(&shapes))
}

/// The texts of [`painted`] with their places.
#[cfg(test)]
pub fn placed(add: impl FnMut(&mut Ui)) -> Vec<(String, Rect)> {
    texts(&shapes(add))
}

#[cfg(test)]
pub fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
    shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.visual_bounding_rect())) } else { None }).collect()
}

#[cfg(test)]
pub fn rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(Rect, Color32)> {
    shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None }).collect()
}

#[cfg(test)]
fn shapes(add: impl FnMut(&mut Ui)) -> Vec<egui::epaint::ClippedShape> {
    let ctx = Context::default();
    egui_extras::install_image_loaders(&ctx);
    ui::install_fonts(&ctx);
    ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(602.0, 3000.0));
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, add);
    out.textures_delta.clear();
    out.shapes
}

/// The context of a page that needs one, without an account or games.
#[cfg(test)]
pub fn with_ctx<R>(add: impl FnOnce(&mut extensions::Ctx) -> R) -> R {
    let client = client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0);
    let (state, local, theme) = (client::State::default(), local::LocalState::default(), ui::Theme::default());
    let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
    add(&mut extensions::Ctx::new(&state, &local, &theme, 1.0, &client, &mut registry, &mut actions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};

    #[test]
    fn a_window_asked_for_before_the_sign_in_waits_for_it() {
        let mut state = State::default();
        assert!(state.show(None), "a new window begins at the first page");
        assert!(!state.show(None), "one that is open stays where it is");
        assert!(!state.signed_out() && state.open);
        state.seen = true;
        assert!(state.signed_out() && !state.open);
        assert!(!state.signed_out(), "only once");
        assert!(!state.show(Some("family")), "a link names the page");
    }

    #[test]
    fn the_settings_go_once() {
        let mut state = State::default();
        assert_eq!([false, true, true, false, false, true].map(|shown| state.went(shown)), [false, false, false, true, false, false]);
    }

    #[test]
    fn a_window_keeps_its_size_in_points_when_the_scale_changes() {
        let ctx = Context::default();
        let mut sizes = |zoom: f32, pixels: Vec2| {
            ctx.set_zoom_factor(zoom);
            let mut out = Vec::new();
            // A new scale counts from the next frame on.
            for _ in 0..2 {
                let input = RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, pixels / zoom)), ..Default::default() };
                let mut frame = ctx.run_ui(input, |ui| {
                    let now = Place { first: vec2(850.0, 722.0), size: ui.ctx().content_rect().size(), zoom: ui.ctx().zoom_factor() };
                    keep_size(ui.ctx(), egui::Id::unique("place"), now, vec2(850.0, 722.0));
                });
                frame.textures_delta.clear();
                out.extend(frame.viewport_output.into_values().flat_map(|v| v.commands));
            }
            out.into_iter().filter_map(|c| if let egui::ViewportCommand::InnerSize(size) = c { Some(size) } else { None }).collect::<Vec<_>>()
        };
        assert_eq!(sizes(1.0, vec2(900.0, 800.0)), []);
        assert_eq!(sizes(1.6, vec2(900.0, 800.0)), [vec2(900.0, 800.0)]);
        assert_eq!(sizes(1.6, vec2(1440.0, 1280.0)), []);
        assert_eq!(sizes(1.0, vec2(1440.0, 1280.0)), [vec2(900.0, 800.0)]);
    }

    #[test]
    fn the_wheel_follows_the_settings_in_a_window_of_its_own() {
        let flags = crate::builtin::settings::SharedFlags::default();
        (flags.lock().unwrap().scroll_speed, flags.lock().unwrap().smooth_scroll) = (3.0, true);
        let ctx = Context::default();
        ctx.add_plugin(Wheel::new(flags));
        ctx.with_plugin(|wheel: &mut Wheel| _ = wheel.windows.entry(window_id()).or_default());
        for (id, turned) in [(window_id(), -30.0), (ViewportId::ROOT, -10.0)] {
            let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -10.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() };
            let viewports = std::iter::once((id, Default::default())).collect();
            let mut seen = Vec::new();
            ctx.run_ui(RawInput { viewport_id: id, viewports, events: vec![wheel], ..Default::default() }, |ui| {
                seen = ui.input(|i| i.events.iter().filter_map(|e| if let Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).collect());
            }).textures_delta.clear();
            assert_eq!(seen, [turned]);
        }
    }

    const PAGES: [Entry<u8>; 4] = [
        Entry::Page(1, "Account", Some(glyphs::ACCOUNT)),
        Entry::Page(2, "Friends & Chat", Some(glyphs::CONTACTS)),
        Entry::Line,
        Entry::Page(3, "Without a glyph", None),
    ];

    /// What one frame paints, and what was clicked in the list.
    fn frame(ctx: &Context, size: Vec2, time: f64, events: Vec<Event>, current: u8) -> (Vec<(Rect, Color32)>, Option<u8>) {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut picked = None;
        let mut out = ctx.run_ui(RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() }, |ui| {
            picked = list(ui, "Aurora", &PAGES, current).or(picked);
            page(ui, "Account", None, |ui| s::setting(ui, "A setting", "", |_| {}));
        });
        out.textures_delta.clear();
        (rects(&out.shapes), picked)
    }

    fn steam() -> Context {
        let ctx = Context::default();
        egui_extras::install_image_loaders(&ctx);
        ui::install_fonts(&ctx);
        ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
        ctx
    }

    fn find(rects: &[(Rect, Color32)], fill: Color32) -> Vec<Rect> {
        rects.iter().filter(|r| r.1 == fill).map(|r| r.0).collect()
    }

    #[test]
    fn the_list_and_the_cards_are_as_wide_as_steams() {
        for (width, column) in [(842.0, 196.0), (850.0, 198.0), (2548.0, 220.0)] {
            let ctx = steam();
            let (rects, _) = frame(&ctx, vec2(width, 722.0), 0.0, vec![], 1);
            assert_eq!(find(&rects, LIST)[0].width(), column, "{width}");
            let card = find(&rects, s::CARD)[0];
            assert_eq!((card.left(), card.right(), card.top()), (column + 24.0, width - 26.0, 80.0), "{width}");
            assert_eq!(card.height(), 18.0 + 24.0);
        }
    }

    #[test]
    fn a_long_name_gets_a_second_line_in_a_higher_entry() {
        let ctx = steam();
        let input = RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(850.0, 722.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            list(ui, "Aurora", &[Entry::Page(1, "Current layout of all buttons of the controller", None), Entry::Page(2, "Short", None)], 1);
        });
        out.textures_delta.clear();
        let entry = find(&rects(&out.shapes), s::MENU)[0];
        assert_eq!((entry.top(), entry.height()), (80.0, 54.0));
        let texts = texts(&out.shapes);
        let place = |text: &str| texts.iter().find(|t| t.0.starts_with(text)).unwrap().1;
        assert!(place("Current").height() > 20.0 && (place("Current").center().y - entry.center().y).abs() < 1.0, "{:?} in {entry:?}", place("Current"));
        assert!(place("Short").center().y > 134.0);
    }

    #[test]
    fn entries_have_steams_heights_and_a_click_picks_one() {
        let ctx = steam();
        let size = vec2(850.0, 722.0);
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let (rects, _) = frame(&ctx, size, 0.0, vec![], 1);
        // The heading takes one line of 24 between 36 points over it and 20 under it.
        let current = find(&rects, s::MENU);
        assert_eq!((current[0].top(), current[0].height(), current[0].left()), (80.0, 40.0, 0.0));
        assert_eq!((current[1].top(), current[1].height(), current[1].left()), (160.0, 1.0, 12.0), "the line");
        let friends = pos2(60.0, 140.0);
        frame(&ctx, size, 0.1, vec![Event::PointerMoved(friends)], 1);
        let (rects, _) = frame(&ctx, size, 0.2, vec![press(friends, true)], 1);
        assert_eq!(find(&rects, s::LIT)[0].top(), 120.0, "the entry under the pointer is lit");
        assert_eq!(frame(&ctx, size, 0.3, vec![press(friends, false)], 1).1, Some(2));
        // Beside the current page the line is not drawn, and its place stays.
        let (rects, _) = frame(&ctx, size, 0.4, vec![], 3);
        let mut current = find(&rects, s::MENU);
        current.retain(|r| r.width() > 20.0); // the glyph under the pointer has this color too
        assert_eq!((current.len(), current[0].top(), current[0].height()), (1, 161.0, 36.0));
    }
}
