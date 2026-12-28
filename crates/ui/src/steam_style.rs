//! The controls of the Steam desktop client, for themes with
//! `widget_style = "steam"`. Sizes are in points, as Steam's are at scale 1.
//!
//! The functions of [`crate::widgets`] hand over to this file by themselves, so
//! a page that calls `w::button` or `w::check` already gets Steam's controls.
//! A view written for the Steam interface calls this file directly: it has
//! controls that Aurora's own look does not have (setting cards, drop lists,
//! the colored first line of a menu).
//!
//! Tooltips and dialogs need nothing: `on_hover_text`, `on_hover_ui` and
//! `w::modal` come out in Steam's look, see [`Decor`].

use crate::WidgetStyle;
use crate::theme::{bold, light, medium};
use crate::widgets::{EditMenu, font, gradient_rounded, mix, paint_cover};
use egui::containers::menu::{MenuConfig, MenuState, SubMenu};
use egui::emath::easing::back_out;
use egui::{
    Align, Color32, Context, CornerRadius, FontId, Frame, Galley, Id, InnerResponse, Key, Layout, Margin, Mesh, Order, Painter, Popup, Pos2,
    Rect, RectAlign, Response, Role, Sense, SetOpenCommand, Shadow, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, WidgetText, pos2, vec2,
};
use std::sync::Arc;

pub use crate::theme::hex;

// ---------- colors ----------

/// Normal text.
pub const TEXT: Color32 = hex(0xdcdedf);
/// Help under a label, titles at rest.
pub const TEXT_DIM: Color32 = hex(0x8b929a);
/// Text of dead entries, lines in the menus of the title row.
pub const TEXT_DEAD: Color32 = hex(0x67707b);
pub const BLUE: Color32 = hex(0x1a9fff);
/// Menus, buttons, the current entry of a list at the left of a window.
pub const MENU: Color32 = hex(0x3d4450);
/// The entry of a menu under the pointer. Its text takes the color of [`MENU`].
pub const LIT: Color32 = hex(0xdcdedf);
/// Card of one setting.
pub const CARD: Color32 = hex(0x23262e);
pub const DIALOG: Color32 = hex(0x25282e);
const HOVER: Color32 = hex(0x464d58);
const PRESSED: Color32 = hex(0x393f49);
const LABEL: Color32 = hex(0xdfe3e6);
/// Text of a dialog and the title over a field.
const SOFT: Color32 = hex(0xacb2b8);
/// Tooltip with more than one line of help, or with a picture.
const RICH_TIP: Color32 = hex(0x696773);

/// Fill of fields and of buttons on a card. It lets the ground through.
fn sunken() -> Color32 {
    Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x48, 0x80)
}

const RADIUS: CornerRadius = CornerRadius::same(2);

// ---------- text ----------

/// Weight 300: text of fields and dialogs, the word on the Play button.
pub fn font_light(size: f32) -> FontId {
    FontId::new(size, light())
}

/// Steam centers a line on its capital letters: this is where `galley` goes
/// for that, with `y` as the middle of the row.
fn top_of(galley: &Galley, y: f32) -> f32 {
    let Some((row, glyph)) = galley.rows.first().and_then(|r| Some((r, r.glyphs.first()?))) else { return y - galley.size().y / 2.0 };
    // Half the capital height of Noto Sans, 0.357 of the size, as a share of its line.
    (y + glyph.font_height * 0.262).round() - row.pos.y - glyph.pos.y
}

/// Paint a laid out line: `at.x` is its left edge, its middle or its right
/// edge, `at.y` the middle of the row. Returns where it is.
pub fn galley(p: &Painter, at: Pos2, align: Align, galley: Arc<Galley>, color: Color32) -> Rect {
    let x = match align {
        Align::Min => at.x,
        Align::Center => at.x - galley.size().x / 2.0,
        Align::Max => at.x - galley.size().x,
    };
    let rect = Rect::from_min_size(pos2(x, top_of(&galley, at.y)), galley.size());
    p.galley(rect.min, galley, color);
    rect
}

/// Paint one line of text, placed like [`galley`]. For text inside rows and
/// controls; text that wraps or stands alone is a normal label.
pub fn line(p: &Painter, at: Pos2, align: Align, text: &str, font: FontId, color: Color32) -> Rect {
    galley(p, at, align, p.layout_no_wrap(text.to_owned(), font, color), color)
}

/// One line that ends with three dots where it is longer than `width`. Paint it with [`galley`].
pub fn cut(p: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    cut_job(p, egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color), width)
}

/// [`cut`] for a line with parts of different colors.
pub fn cut_job(p: &Painter, mut job: egui::text::LayoutJob, width: f32) -> Arc<Galley> {
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    p.layout_job(job)
}

/// [`cut_job`] for a path or a line that begins with one: it loses its start,
/// because the last folders tell two paths apart.
pub fn cut_path(p: &Painter, path: &str, format: egui::TextFormat, width: f32) -> Arc<Galley> {
    let line = |text: String| p.layout_job(egui::text::LayoutJob::single_section(text, format.clone()));
    let whole = line(path.to_owned());
    if whole.size().x <= width {
        return whole;
    }
    let ends: Vec<&str> = path.char_indices().map(|(at, _)| &path[at..]).collect();
    let first = ends.partition_point(|end| line(format!("…{end}")).size().x > width);
    line(format!("…{}", ends.get(first).unwrap_or(&"")))
}

/// Capitals with space between the letters, for titles of groups and sections
/// and for the Play button. Paint it with [`galley`].
pub fn capitals(p: &Painter, text: &str, font: FontId, spacing: f32, color: Color32) -> Arc<Galley> {
    let format = egui::TextFormat { extra_letter_spacing: spacing, ..egui::TextFormat::simple(font, color) };
    p.layout_job(egui::text::LayoutJob::single_section(text.to_uppercase(), format))
}

/// `text` as [`text`] lays it out in this ui, to know its height before it is painted.
pub fn lines(ui: &Ui, text: &str, size: f32, height: f32, color: Color32) -> Arc<Galley> {
    paragraph(ui, text, font(size), height, color, ui.available_width())
}

/// Text of a page that wraps, with lines `height` apart, placed like [`line`].
pub fn text(ui: &mut Ui, text: &str, size: f32, height: f32, color: Color32) -> Rect {
    let text = lines(ui, text, size, height, color);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y), Sense::hover());
    ui.painter().galley(pos2(rect.left(), rect.top() + top_of(&text, height / 2.0)), text, color);
    rect
}

/// Text that wraps at `width`, with lines `height` apart.
fn paragraph(ui: &Ui, text: &str, font: FontId, height: f32, color: Color32, width: f32) -> Arc<Galley> {
    let format = egui::TextFormat { line_height: Some(height), ..egui::TextFormat::simple(font, color) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = width.max(40.0);
    ui.painter().layout_job(job)
}

/// Title of a page in a window (settings, properties).
pub fn page_title(ui: &mut Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    line(ui.painter(), rect.left_center(), Align::Min, title, FontId::new(22.0, bold()), Color32::WHITE);
    gap(ui, 20.0);
}

/// Title over a group of settings, with the space around it: less of it when
/// the page begins with the group.
pub fn group_title(ui: &mut Ui, title: &str) {
    ui.add_space(if ui.min_rect().height() > 0.0 { 26.0 } else { 8.0 });
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let format = egui::TextFormat { extra_letter_spacing: 0.5, ..egui::TextFormat::simple(FontId::new(15.0, medium()), TEXT) };
    let text = cut_job(ui.painter(), egui::text::LayoutJob::single_section(title.to_owned(), format), rect.width());
    galley(ui.painter(), rect.left_center(), Align::Min, text, TEXT);
    gap(ui, 8.0);
}

/// A text about a whole group, under its [`group_title`] and without a card.
pub fn note(ui: &mut Ui, note: &str) {
    text(ui, note, 13.0, 18.0, TEXT_DIM);
    gap(ui, 12.0);
}

/// Space of exactly `height` before the next widget, whatever the spacing of the ui is.
pub fn gap(ui: &mut Ui, height: f32) {
    ui.add_space(height - ui.spacing().item_spacing.y);
}

// ---------- painting ----------

/// `color` for every corner of a grid over `rect`: for gradients that are
/// slanted, round or stop before the end.
pub fn shaded(rect: Rect, columns: u32, rows: u32, radius: f32, color: impl Fn(Pos2) -> Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for i in 0..=columns {
        let x = rect.left() + rect.width() * i as f32 / columns as f32;
        // Rounded corners: the columns near the sides are shorter.
        let into = (radius - (x - rect.left()).min(rect.right() - x)).max(0.0);
        let cut = radius - (radius * radius - into * into).max(0.0).sqrt();
        for j in 0..=rows {
            let p = pos2(x, egui::lerp(rect.top() + cut..=rect.bottom() - cut, j as f32 / rows as f32));
            mesh.colored_vertex(p, color(p));
        }
    }
    for i in 0..columns {
        for j in 0..rows {
            let a = i * (rows + 1) + j;
            let b = a + rows + 1;
            mesh.add_triangle(a, a + 1, b);
            mesh.add_triangle(b, a + 1, b + 1);
        }
    }
    mesh
}

/// The main buttons: a gradient 3.3 times wider than the button, which `at`
/// (0 to 1) slides along. At rest `at` is 0.25, hovered 0, pressed 0.4.
pub fn sliding(p: &Painter, rect: Rect, a: Color32, b: Color32, at: f32, radius: CornerRadius) {
    let color = |x: f32| mix(a, b, (x + 2.3 * at) / 3.3 / 0.6);
    gradient_rounded(p, rect, color(0.0), color(1.0), true, radius);
}

/// The ring around a control that has the keyboard, for controls that a view
/// paints by itself. The controls of this file have it.
pub fn focus(ui: &Ui, resp: &Response, rect: Rect, radius: impl Into<CornerRadius>) {
    if resp.has_focus() && ui.is_enabled() {
        ui.painter().rect_stroke(rect.expand(1.0), radius, Stroke::new(2.0, Color32::from_white_alpha(200)), StrokeKind::Outside);
    }
}

fn hand(resp: Response) -> Response {
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 0 at rest, 1 under the pointer, 0.2 s from one to the other.
fn hovered(ui: &Ui, resp: &Response) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id.with("steam-hover"), resp.hovered() && ui.is_enabled(), 0.2)
}

fn polyline(p: &Painter, rect: Rect, width: f32, color: Color32, points: &[(f32, f32)]) {
    let points = points.iter().map(|&(x, y)| rect.lerp_inside(vec2(x, y))).collect();
    p.add(Shape::line(points, Stroke::new(width, color)));
}

/// The arrow of a drop list, 9 x 5, around `center`.
pub fn arrow_down(p: &Painter, center: Pos2, color: Color32) {
    polyline(p, Rect::from_center_size(center, vec2(7.0, 3.5)), 1.5, color, &[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]);
}

/// The arrow of an entry that opens a submenu, 5 x 9, around `center`.
pub fn arrow_right(p: &Painter, center: Pos2, color: Color32) {
    polyline(p, Rect::from_center_size(center, vec2(4.5, 8.0)), 1.2, color, &[(0.0, 0.0), (1.0, 0.5), (0.0, 1.0)]);
}

fn cross(p: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = Rect::from_center_size(center, Vec2::splat(size));
    polyline(p, r, 1.2, color, &[(0.0, 0.0), (1.0, 1.0)]);
    polyline(p, r, 1.2, color, &[(1.0, 0.0), (0.0, 1.0)]);
}

/// The mark of something that goes on for an unknown time: a ring in which a
/// brighter quarter turns once in 1.1 s.
pub fn busy_ring(ui: &Ui, center: Pos2, radius: f32, width: f32) {
    let p = ui.painter();
    p.circle_stroke(center, radius, Stroke::new(width, Color32::from_white_alpha(0x33)));
    let from = (ui.input(|i| i.time) / 1.1).fract() as f32 * std::f32::consts::TAU;
    let arc = (0..=16).map(|i| center + radius * Vec2::angled(from + std::f32::consts::FRAC_PI_2 * i as f32 / 16.0)).collect();
    p.add(Shape::line(arc, Stroke::new(width, Color32::WHITE)));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

/// A tick inside `rect`, drawn up to `k` (0 to 1) of its length.
pub fn tick(p: &Painter, rect: Rect, width: f32, color: Color32, k: f32) {
    let (a, b, c) = ((0.0, 0.55), (0.35, 1.0), (1.0, 0.0));
    let to = |a: (f32, f32), b: (f32, f32), k: f32| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
    if k < 0.3 {
        polyline(p, rect, width, color, &[a, to(a, b, k / 0.3)]);
    } else {
        polyline(p, rect, width, color, &[a, b, to(b, c, (k - 0.3) / 0.7)]);
    }
}

/// The painter of a control that has a dead color of its own. egui fades
/// everything in a disabled ui, and would fade that color again.
fn solid(ui: &Ui) -> Painter {
    let mut p = ui.painter().clone();
    if !ui.is_enabled() {
        p.set_opacity(1.0);
    }
    p
}

// ---------- buttons ----------

/// What a button is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// Any button of a page or a dialog.
    Grey,
    /// The main button: install, save, confirm.
    Blue,
    /// Play, and what starts something.
    Green,
    /// The main button of a dialog that destroys something.
    Red,
    /// On the card of a setting, see [`setting`].
    Card,
    /// Text only.
    Bare,
}

/// A button of 32 points, the size in dialogs and on pages.
pub fn button(ui: &mut Ui, label: &str, look: Look) -> Response {
    button_sized(ui, label, look, 32.0, 14.0, 0.0)
}

/// The button of a setting, inside [`setting`]: 34 points high, with 2 over and
/// under it, which makes a card of one line 62 high.
pub fn card_button(ui: &mut Ui, label: &str) -> Response {
    let margin = Margin::symmetric(0, 2);
    Frame::new().inner_margin(margin).show(ui, |ui| button_sized(ui, label, Look::Card, 34.0, 13.0, 0.0)).inner
}

/// [`button`] at another height and text size, at least `width` wide.
pub fn button_sized(ui: &mut Ui, label: &str, look: Look, height: f32, text: f32, width: f32) -> Response {
    let text = ui.painter().layout_no_wrap(label.to_owned(), font(text), Color32::PLACEHOLDER);
    let pad = if look == Look::Card { 14.0 } else { 12.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2((text.size().x + 2.0 * pad).ceil().max(width), height), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let k = hovered(ui, &resp);
        let down = enabled && resp.is_pointer_button_down_on();
        let p = &solid(ui);
        let at = if down { 0.4 } else { 0.25 * (1.0 - k) };
        let flat = |rest: Color32, hover: Color32, pressed: Color32| {
            if k > 0.0 && !down && look != Look::Bare {
                p.add(Shadow { offset: [0, 8], blur: 16, spread: 0, color: Color32::from_black_alpha((77.0 * k) as u8) }.as_shape(rect, RADIUS));
            }
            p.rect_filled(rect, RADIUS, if down { pressed } else { mix(rest, hover, k) });
        };
        match look {
            Look::Bare => {}
            _ if !enabled => {
                p.rect_filled(rect, RADIUS, Color32::from_rgba_unmultiplied(0x3d, 0x43, 0x4d, 0x59));
            }
            Look::Grey => flat(MENU, HOVER, PRESSED),
            Look::Card => flat(sunken(), HOVER, PRESSED),
            Look::Red => flat(hex(0x9a3130), hex(0xd75a5a), hex(0x822827)),
            Look::Blue => sliding(p, rect, hex(0x47bfff), hex(0x1a44c2), at, RADIUS),
            Look::Green => sliding(p, rect, hex(0x70d61d), hex(0x01a75b), at, RADIUS),
        }
        let color = match look {
            _ if !enabled => HOVER,
            Look::Bare => mix(TEXT_DIM, Color32::WHITE, k),
            _ => mix(LABEL, Color32::WHITE, k),
        };
        galley(p, rect.center(), Align::Center, text, color);
        focus(ui, &resp, rect, RADIUS);
    }
    hand(resp)
}

/// A square button with a glyph of [`crate::icons`], and a red number when
/// `badge` is not 0. `on`: what it opens is open.
pub fn icon_button(ui: &mut Ui, icon: &str, tooltip: &str, on: bool, badge: usize, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, tooltip));
    let k = if on { 1.0 } else { hovered(ui, &resp) };
    let p = &solid(ui);
    p.rect_filled(rect, RADIUS, if resp.is_pointer_button_down_on() { PRESSED } else { mix(MENU, HOVER, k) });
    let color = if enabled { mix(TEXT_DIM, Color32::WHITE, k) } else { TEXT_DEAD };
    p.text(rect.center(), egui::Align2::CENTER_CENTER, icon, font((size / 2.0).round()), color);
    if badge > 0 {
        let label = if badge > 99 { "99+".to_owned() } else { badge.to_string() };
        let spot = Rect::from_center_size(rect.right_top() + vec2(-6.0, 7.0), vec2(8.0 + 6.0 * label.len() as f32, 14.0));
        p.rect_filled(spot, RADIUS, hex(0xe22a27));
        line(p, spot.center(), Align::Center, &label, FontId::new(10.0, bold()), Color32::WHITE);
    }
    focus(ui, &resp, rect, RADIUS);
    let resp = hand(resp);
    if tooltip.is_empty() { resp } else { resp.on_hover_text(tooltip) }
}

/// One of several choices as a small button, blue when it is `on`. `dot` is a
/// color shown before the label. Steam has it as the segments of [`segments`].
pub fn chip(ui: &mut Ui, label: &str, dot: Option<Color32>, on: bool, width: Option<f32>) -> Response {
    let text = ui.painter().layout_no_wrap(label.to_owned(), font(13.0), Color32::PLACEHOLDER);
    let lead = if dot.is_some() { 14.0 } else { 0.0 };
    let natural = text.size().x + 24.0 + lead;
    let (rect, resp) = ui.allocate_exact_size(vec2(width.map_or(natural, |w| w.max(natural)), 28.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, label));
    segment(ui, &resp, text, lead, MENU, on);
    if let Some(c) = dot {
        ui.painter().circle_filled(pos2(rect.left() + 16.0, rect.center().y), 4.0, c);
    }
    focus(ui, &resp, rect, RADIUS);
    hand(resp)
}

fn segment(ui: &Ui, resp: &Response, text: Arc<Galley>, lead: f32, rest: Color32, on: bool) {
    let k = hovered(ui, resp);
    let on = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.18);
    let p = ui.painter();
    p.rect_filled(resp.rect, RADIUS, mix(mix(rest, HOVER, k), BLUE, on));
    galley(p, resp.rect.center() + vec2(lead / 2.0, 0.0), Align::Center, text, mix(mix(hex(0xb8bcbf), TEXT, k), Color32::WHITE, on));
}

/// Two or more choices side by side in a tray. True when the choice changed.
pub fn segments<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    segments_on(ui, value, options, hex(0x2a2e36))
}

/// [`segments`] on a tray of another color.
pub fn segments_on<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], tray: Color32) -> bool {
    let mut changed = false;
    Frame::new().fill(tray).corner_radius(RADIUS).inner_margin(6).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for &(option, label) in options {
                let on = *value == option;
                let text = ui.painter().layout_no_wrap(label.to_owned(), font(14.0), Color32::PLACEHOLDER);
                let (rect, resp) = ui.allocate_exact_size(vec2(text.size().x + 20.0, 28.0), Sense::click());
                resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, label));
                segment(ui, &resp, text, 0.0, Color32::TRANSPARENT, on);
                focus(ui, &resp, rect, RADIUS);
                if hand(resp).clicked() && !on {
                    *value = option;
                    changed = true;
                }
            }
        });
    });
    changed
}

// ---------- slider ----------

/// The bar of a slider, 6 points high, as wide as the ui, with a grip of 24.
/// `usual` is a value to mark with a small triangle over the bar.
pub fn slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, step: f32, usual: Option<f32>) -> Response {
    let (low, high) = (*range.start(), *range.end());
    let (rect, mut resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click_and_drag());
    let track = rect.x_range().shrink(12.0);
    let was = *value;
    if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on() || resp.clicked()) {
        *value = egui::remap_clamp(at.x, track, low..=high);
    }
    if resp.has_focus() {
        // The arrows move the grip and not the keyboard to another control.
        let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
        let keys = ui.input(|i| i.num_presses(Key::ArrowRight) as f32 - i.num_presses(Key::ArrowLeft) as f32);
        *value += keys * step;
    }
    if *value != was {
        *value = (low + ((*value - low) / step).round() * step).clamp(low, high);
    }
    if *value != was {
        resp.mark_changed();
    }
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::slider(enabled, *value as f64, ""));
    let p = &solid(ui);
    let place = |v: f32| egui::remap_clamp(v, low..=high, track);
    let grip = pos2(place(*value), rect.center().y);
    let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
    p.rect_filled(bar, CornerRadius::same(3), hex(0x42454c));
    p.rect_filled(bar.with_max_x(grip.x), CornerRadius::same(3), if enabled { BLUE } else { TEXT_DEAD });
    if let Some(usual) = usual {
        let tip = pos2(place(usual), rect.top());
        p.add(Shape::convex_polygon(vec![tip - vec2(7.0, 7.0), tip + vec2(7.0, -7.0), tip], TEXT_DIM, Stroke::NONE));
    }
    p.add(Shadow { offset: [0, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(0x50) }.as_shape(Rect::from_center_size(grip, Vec2::splat(24.0)), CornerRadius::same(12)));
    p.circle_filled(grip, 12.0, if enabled { Color32::WHITE } else { TEXT_DIM });
    focus(ui, &resp, Rect::from_center_size(grip, Vec2::splat(24.0)), CornerRadius::same(13));
    hand(resp)
}

// ---------- fields ----------

/// A text field 42 points high. `password` hides what is typed.
pub fn input(ui: &mut Ui, value: &mut String, hint: &str, width: f32, masked: bool) -> Response {
    entry(ui, vec2(width, 42.0), value, hint, [10.0, 10.0], masked).0
}

/// An [`input`] of this size, for a small bar.
pub fn field_sized(ui: &mut Ui, value: &mut String, size: Vec2) -> Response {
    entry(ui, size, value, "", [8.0, 8.0], false).0
}

/// A field of `size` with its text `sides` points from the left and right edge, and where it is.
fn entry(ui: &mut Ui, size: Vec2, value: &mut String, hint: &str, sides: [f32; 2], masked: bool) -> (Response, Rect) {
    let (rect, spot) = ui.allocate_exact_size(size, Sense::hover());
    let ground = ui.painter().add(Shape::Noop);
    let id = spot.id.with("text");
    // The text steps aside by one point while the field has the focus.
    let left = sides[0] + if ui.memory(|m| m.has_focus(id)) { 1.0 } else { 0.0 };
    let right = sides[1];
    let inner = Rect::from_min_max(pos2(rect.left() + left, rect.top()), pos2((rect.right() - right).max(rect.left() + left), rect.bottom()));
    let hint = egui::RichText::new(hint).font(font_light(14.0)).italics().color(hex(0x969696));
    let resp = ui.new_child(UiBuilder::new().max_rect(inner)).put(
        inner,
        egui::TextEdit::singleline(value)
            .id(id)
            .password(masked)
            .hint_text(hint)
            .font(font_light(14.0))
            .text_color(LABEL)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .align(egui::Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    );
    let focused = resp.has_focus();
    let over = ui.ctx().animate_bool_with_time(resp.id.with("steam-hover"), ui.is_enabled() && ui.rect_contains_pointer(rect), 0.2);
    let radius = CornerRadius::same(3);
    let fill = if focused { CARD } else { mix(sunken(), Color32::from_rgba_unmultiplied(0x43, 0x49, 0x53, 0x99), over) };
    let mut shapes = vec![Shape::rect_filled(rect, radius, fill)];
    if focused {
        // The shadow inside, at the top and at the left.
        for (i, a) in [90u8, 50, 20].into_iter().enumerate() {
            let (i, c) = (i as f32 + 0.5, Color32::from_black_alpha(a));
            shapes.push(Shape::hline(rect.x_range(), rect.top() + i, Stroke::new(1.0, c)));
            shapes.push(Shape::vline(rect.left() + i, rect.y_range(), Stroke::new(1.0, c)));
        }
    }
    ui.painter().set(ground, Shape::Vec(shapes));
    (resp.with_edit_menu(), rect)
}

/// An [`input`] for a value that is kept elsewhere, now `now`. What is typed
/// stays in the field until it is left, also when it is no value yet. Returns
/// the text when it changed.
pub fn input_of(ui: &mut Ui, id: Id, now: &str, hint: &str, width: f32) -> Option<String> {
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| now.to_owned());
    let field = input(ui, &mut text, hint, width, false);
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    field.changed().then_some(text)
}

/// The title over a field: capitals, light, with the space under it.
pub fn field_title(ui: &mut Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::hover());
    line(ui.painter(), rect.left_center(), Align::Min, &title.to_uppercase(), font_light(13.0), SOFT);
    gap(ui, 4.0);
}

/// [`field_title`] and an [`input`] of the full width.
pub fn field(ui: &mut Ui, title: &str, value: &mut String, masked: bool) -> Response {
    field_title(ui, title);
    let width = ui.available_width();
    input(ui, value, "", width, masked)
}

/// A field with a magnifier at the left and, once there is text, a cross that empties it.
pub fn search(ui: &mut Ui, value: &mut String, hint: &str, width: f32, height: f32) -> Response {
    let (mut resp, rect) = entry(ui, vec2(width, height), value, hint, [32.0, 32.0], false);
    let c = pos2(rect.left() + 15.0, rect.center().y - 1.0);
    ui.painter().circle_stroke(c, 5.0, Stroke::new(1.5, TEXT_DIM));
    ui.painter().line_segment([c + vec2(3.6, 3.6), c + vec2(8.0, 8.0)], Stroke::new(1.5, TEXT_DIM));
    if !value.is_empty() {
        let c = pos2(rect.right() - 18.0, rect.center().y);
        let clear = ui.interact(Rect::from_center_size(c, Vec2::splat(24.0)), resp.id.with("clear"), Sense::click());
        cross(ui.painter(), c, 10.0, if clear.hovered() { Color32::WHITE } else { hex(0xaaaaaa) });
        if hand(clear).clicked() {
            value.clear();
            resp.mark_changed();
        }
    }
    resp
}

// ---------- switch, check box, radio ----------

/// The switch of a setting. Inside [`setting`] it stands 4 points from the edge by itself.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    if ui.layout().main_dir() == egui::Direction::RightToLeft {
        ui.add_space(4.0);
    }
    let (rect, mut resp) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, *on, ""));
    let k = ui.ctx().animate_bool_with_time(resp.id, *on, 0.2);
    let ring = ui.ctx().animate_bool_with_time(resp.id.with("ring"), enabled && resp.hovered(), 0.1);
    let p = &solid(ui);
    let round = CornerRadius::same(11);
    if ring > 0.0 {
        p.rect_filled(rect.expand(4.0), CornerRadius::same(15), Color32::from_white_alpha((77.0 * ring) as u8));
    }
    // The ring lies under the track, which lets the card through where it is off.
    p.rect_filled(rect, round, if ring > 0.0 { hex(0x44464d) } else { Color32::from_white_alpha(0x26) });
    // The knob goes past its place and back, in both directions.
    let x = if *on { back_out(k) } else { 1.0 - back_out(1.0 - k) };
    let knob = pos2(rect.left() + 11.0 + 16.0 * x, rect.center().y);
    if !enabled {
        p.rect_filled(rect, round, TEXT_DEAD);
    } else if k > 0.0 {
        // The blue comes in from the left, under the knob.
        p.rect_filled(Rect::from_min_max(rect.min, pos2((knob.x + 11.0).min(rect.right()), rect.bottom())), round, BLUE);
    }
    p.add(Shadow { offset: [0, 0], blur: 5, spread: 0, color: Color32::from_black_alpha(0x59) }.as_shape(Rect::from_center_size(knob, Vec2::splat(22.0)), round));
    p.circle_filled(knob, 11.0, if enabled { Color32::WHITE } else { TEXT_DIM });
    focus(ui, &resp, rect.expand(1.0), CornerRadius::same(13));
    hand(resp)
}

/// Only the box of a check box, for rows that draw their own text. `k` is how
/// far the tick is drawn, 0 to 1.
pub fn check_mark(p: &Painter, rect: Rect, k: f32, hover: bool, enabled: bool) {
    let dim = if enabled { 1.0 } else { 0.5 };
    p.rect_filled(rect, RADIUS, if hover { hex(0x090909).gamma_multiply(dim) } else { Color32::from_black_alpha((68.0 * dim) as u8) });
    let edge = Stroke::new(1.0, Color32::from_black_alpha((60.0 * dim) as u8));
    p.hline(rect.x_range(), rect.top() + 0.5, edge);
    p.vline(rect.left() + 0.5, rect.y_range(), edge);
    if k > 0.0 {
        let s = rect.width() / 16.0;
        let mark = Rect::from_min_size(rect.min + vec2(3.0, 2.0) * s, vec2(11.0, 11.0) * s);
        tick(p, mark, 2.0 * s, BLUE.gamma_multiply(dim), k);
    }
}

fn choice(ui: &mut Ui, role: Role, on: bool, label: WidgetText, mark: f32, row: f32, size: f32, paint: impl FnOnce(&Ui, Rect, &Response)) -> Response {
    let name = label.text().to_owned();
    // One line, unless the ui asks for more: a dialog can be narrower than the label.
    let mode = ui.style().wrap_mode.unwrap_or(egui::TextWrapMode::Extend);
    let text = label.into_galley(ui, Some(mode), ui.available_width() - mark - 8.0, font(size));
    let (rect, resp) = ui.allocate_exact_size(vec2(mark + 8.0 + text.size().x, row.max(text.size().y)), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(role, ui.is_enabled(), on, &name));
    if ui.is_rect_visible(rect) {
        let spot = Rect::from_center_size(pos2(rect.left() + mark / 2.0, rect.center().y), Vec2::splat(mark));
        paint(ui, spot, &resp);
        let place = pos2(rect.left() + mark + 8.0, top_of(&text, rect.center().y));
        // The label may have colors of its own; dead and hovered go over them.
        let mut shape = egui::epaint::TextShape::new(place, text, TEXT);
        shape.override_text_color = if !ui.is_enabled() { Some(TEXT_DEAD) } else { resp.hovered().then_some(Color32::WHITE) };
        solid(ui).add(shape);
        focus(ui, &resp, spot, RADIUS);
    }
    hand(resp)
}

fn check_with(ui: &mut Ui, on: &mut bool, label: WidgetText, mark: f32, row: f32, size: f32) -> Response {
    let state = *on;
    let mut resp = choice(ui, Role::CheckBox, state, label, mark, row, size, |ui, spot, resp| {
        let k = ui.ctx().animate_bool_with_time(resp.id.with("tick"), state, 0.18);
        check_mark(&solid(ui), spot, k, resp.hovered() && ui.is_enabled(), ui.is_enabled());
    });
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp
}

/// A check box of 22 points with its label: dialogs and pages.
pub fn check(ui: &mut Ui, on: &mut bool, label: impl Into<WidgetText>) -> Response {
    check_with(ui, on, label.into(), 22.0, 30.0, 14.0)
}

/// A check box of 16 points in a row of 21: the filter panel of the library
/// and lists of that kind.
pub fn check_small(ui: &mut Ui, on: &mut bool, label: impl Into<WidgetText>) -> Response {
    check_with(ui, on, label.into(), 16.0, 21.0, 12.0)
}

/// One of a list of choices, of which exactly one is `on`.
pub fn radio(ui: &mut Ui, on: bool, label: impl Into<WidgetText>) -> Response {
    choice(ui, Role::RadioButton, on, label.into(), 24.0, 32.0, 14.0, |ui, spot, resp| {
        let p = &solid(ui);
        let k = ui.ctx().animate_bool_with_time(resp.id.with("dot"), on, 0.18);
        let dim = if ui.is_enabled() { 1.0 } else { 0.5 };
        p.circle_filled(spot.center(), 12.0, if resp.hovered() { hex(0x1e1f23) } else { hex(0x24262b) }.gamma_multiply(dim));
        if k > 0.0 {
            let dot = Rect::from_center_size(spot.center(), Vec2::splat(12.0 * k));
            let glow = Color32::from_rgba_unmultiplied(0x1f, 0x8d, 0xfe, (0x80 as f32 * dim) as u8);
            p.add(Shadow { offset: [0, 0], blur: 8, spread: 0, color: glow }.as_shape(dot, CornerRadius::same(6)));
            // A gradient has hard edges: a disc under it, half a point larger, smooths them.
            let [top, bottom] = [hex(0x00ccff), hex(0x2d73ff)].map(|c| c.gamma_multiply(dim));
            p.circle_filled(dot.center(), 6.0 * k, mix(top, bottom, 0.5));
            gradient_rounded(p, dot.shrink(0.5 * k), top, bottom, false, CornerRadius::same((6.0 * k) as u8));
        }
    })
}

// ---------- drop lists ----------

/// The sizes of an open list. The three constants are Steam's; a view may
/// change a field of its copy.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct List {
    pub fill: Color32,
    /// Space between the edge of the list and its rows, sideways and up and down.
    pub pad: [i8; 2],
    pub row: f32,
    /// From the left end of a row to its text.
    pub indent: f32,
    pub text: f32,
}

impl List {
    /// On the pages of settings and properties.
    pub const SETTINGS: List = List { fill: hex(0x373c44), pad: [12, 12], row: 40.0, indent: 15.0, text: 14.0 };
    /// What a shelf of the library shows.
    pub const SHELF: List = List { fill: MENU, pad: [0, 8], row: 31.0, indent: 14.0, text: 13.0 };
    /// The order of the games in the library.
    pub const SORT: List = List { fill: MENU, pad: [0, 8], row: 35.0, indent: 18.0, text: 13.0 };
}

/// The closed drop list of a setting: 34 points high, the choice and an arrow.
/// Open it with [`drop_list`]. For a plain choice take [`choose`].
pub fn drop_field(ui: &mut Ui, shown: &str) -> Response {
    let most = (ui.available_width() - 57.0).max(20.0);
    let text = cut(ui.painter(), shown, font(13.0), Color32::PLACEHOLDER, most);
    let (rect, resp) = ui.allocate_exact_size(vec2((text.size().x + 57.0).ceil(), 34.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, enabled, shown));
    let k = hovered(ui, &resp);
    let p = ui.painter();
    p.rect_filled(rect, RADIUS, mix(sunken(), HOVER, k));
    galley(p, pos2(rect.left() + 14.0, rect.center().y), Align::Min, text, mix(TEXT, Color32::WHITE, k));
    arrow_down(p, pos2(rect.right() - 21.5, rect.center().y + 0.5), hex(0x189cff));
    focus(ui, &resp, rect, RADIUS);
    hand(resp)
}

/// The list that a click on `button` opens: 2 points under it, or over it when
/// there is no room, as wide as its longest row and at least as the button.
/// Fill it with [`drop_row`].
pub fn drop_list<R>(button: &Response, list: List, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>> {
    let shadow = Shadow { offset: [0, 8], blur: 26, spread: 2, color: Color32::from_black_alpha(0x66) };
    let frame = Frame::new().fill(list.fill).corner_radius(RADIUS).inner_margin(Margin::symmetric(list.pad[0], list.pad[1])).shadow(shadow);
    Popup::menu(button).frame(frame).align(RectAlign::BOTTOM_END).gap(2.0).width(button.rect.width()).show(|ui| {
        ui.set_min_width(button.rect.width() - 2.0 * list.pad[0] as f32);
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui)
    })
}

/// A row of a [`drop_list`]. A click closes the list. `current` is the choice as it is.
pub fn drop_row(ui: &mut Ui, list: List, label: &str, current: bool) -> Response {
    let text = ui.painter().layout_no_wrap(label.to_owned(), font(list.text), Color32::PLACEHOLDER);
    let (rect, resp) = full_row(ui, text.size().x + 2.0 * list.indent, list.row);
    resp.widget_info(|| WidgetInfo::selected(Role::MenuItem, ui.is_enabled(), current, label));
    let hover = resp.hovered() || resp.has_focus();
    let p = ui.painter();
    let color = if list.fill != List::SETTINGS.fill {
        // In the menus of the library the current row is lit like the one under the pointer.
        if hover || current {
            p.rect_filled(rect, CornerRadius::ZERO, LIT);
            MENU
        } else {
            TEXT
        }
    } else {
        if hover || current {
            p.rect_filled(rect, RADIUS, if hover { HOVER } else { hex(0x3e444d) });
        }
        if hover { Color32::WHITE } else { TEXT }
    };
    galley(p, pos2(rect.left() + list.indent, rect.center().y), Align::Min, text, color);
    hand(resp)
}

/// A drop list for one of `options`, as settings have it. True when the choice changed.
pub fn choose<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    match pick(ui, *value, options, "") {
        Some(option) if option != *value => {
            *value = option;
            true
        }
        _ => false,
    }
}

/// [`choose`] that gives the row that was clicked, also when it is the one shown.
/// The closed field says `hint` while `value` is none of the options.
pub fn pick<T: PartialEq + Copy>(ui: &mut Ui, value: T, options: &[(T, &str)], hint: &str) -> Option<T> {
    let shown = options.iter().find(|o| o.0 == value).map_or(hint, |o| o.1);
    let field = drop_field(ui, shown);
    // A long list scrolls, ten rows at a time, or as many as fit over or under the field.
    let window = ui.ctx().content_rect();
    let room = (field.rect.top() - window.top()).max(window.bottom() - field.rect.bottom());
    let most = (room - 4.0 - 2.0 * List::SETTINGS.pad[1] as f32).clamp(List::SETTINGS.row, 10.0 * List::SETTINGS.row);
    let long = options.len() as f32 * List::SETTINGS.row > most;
    let mut picked = None;
    drop_list(&field, List::SETTINGS, |ui| {
        let mut rows = |ui: &mut Ui| {
            for &(option, label) in options {
                let on = option == value;
                let row = drop_row(ui, List::SETTINGS, label, on);
                // In a list without a scroll area of its own this would move the page under it.
                if on && long && field.clicked() {
                    row.scroll_to_me(Some(Align::Center));
                }
                if row.clicked() {
                    picked = Some(option);
                    ui.close();
                }
            }
        };
        if long {
            egui::ScrollArea::vertical().max_height(most).show(ui, rows);
        } else {
            rows(ui);
        }
    });
    picked
}

/// A box of [`choose_many`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tick<'a> {
    pub label: &'a str,
    pub on: bool,
    /// Why it cannot be changed. It stands under the label.
    pub locked: Option<&'a str>,
}

/// A drop list of boxes that can be ticked, `width` wide. The closed field
/// says `shown`, or `hint` in grey when that is empty. Returns the box that was
/// clicked; the list stays open.
pub fn choose_many(ui: &mut Ui, shown: &str, hint: &str, width: f32, boxes: &[Tick]) -> Option<usize> {
    let (rect, field) = ui.allocate_exact_size(vec2(width.min(ui.available_width()), 36.0), Sense::click());
    let enabled = ui.is_enabled();
    field.widget_info(|| WidgetInfo::labeled(Role::ComboBox, enabled, if shown.is_empty() { hint } else { shown }));
    let p = ui.painter();
    p.rect_filled(rect, RADIUS, mix(MENU, HOVER, hovered(ui, &field)));
    let (text, font, color) = if shown.is_empty() { (hint, font(13.0), TEXT_DIM) } else { (shown, FontId::new(13.0, medium()), hex(0xf1f2f3)) };
    galley(p, pos2(rect.left() + 8.0, rect.center().y), Align::Min, cut(p, text, font, color, rect.width() - 38.0), color);
    polyline(p, Rect::from_center_size(pos2(rect.right() - 14.5, rect.center().y + 0.5), vec2(8.0, 4.0)), 2.0, Color32::WHITE, &[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]);
    focus(ui, &field, rect, RADIUS);

    let mut clicked = None;
    let shadow = Shadow { offset: [4, 6], blur: 4, spread: 0, color: Color32::from_black_alpha(0x33) };
    let popup = Popup::menu(&field).frame(Frame::new().fill(MENU).corner_radius(RADIUS).shadow(shadow)).align(RectAlign::BOTTOM_END).gap(4.0);
    popup.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).width(rect.width()).show(|ui| {
        ui.set_width(rect.width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, choice) in boxes.iter().enumerate() {
            if tick_row(ui, choice).clicked() {
                clicked = Some(i);
            }
        }
    });
    hand(field);
    clicked
}

fn tick_row(ui: &mut Ui, choice: &Tick) -> Response {
    const LEFT: f32 = 40.0;
    let free = choice.locked.is_none();
    let width = ui.available_width();
    let label = paragraph(ui, choice.label, font(12.0), 16.0, TEXT, width - LEFT - 12.0);
    let why = choice.locked.map(|why| paragraph(ui, why, font(11.0), 14.0, TEXT_DIM, width - LEFT - 12.0));
    let text = label.size().y + why.as_ref().map_or(0.0, |why| why.size().y);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, text.max(20.0) + 16.0), if free { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, free, choice.on, choice.label));
    let lit = free && (resp.hovered() || resp.has_focus());
    let p = ui.painter();
    if lit || !free {
        p.rect_filled(rect, CornerRadius::ZERO, if lit { HOVER } else { List::SETTINGS.fill });
    }
    let k = ui.ctx().animate_bool_with_time(resp.id.with("tick"), choice.on, 0.18);
    check_mark(p, Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), Vec2::splat(20.0)), k, lit, free);
    let top = rect.center().y - text / 2.0;
    let color = if !free { TEXT_DIM } else if lit { Color32::WHITE } else { TEXT };
    let next = top + label.size().y;
    p.galley_with_override_text_color(pos2(rect.left() + LEFT, top), label, color);
    if let Some(why) = why {
        p.galley(pos2(rect.left() + LEFT, next), why, TEXT_DIM);
    }
    if free { hand(resp) } else { resp }
}

/// A row as wide as its menu, or as wide as it needs while egui measures the menu.
fn full_row(ui: &mut Ui, natural: f32, height: f32) -> (Rect, Response) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let natural = natural.ceil();
    let width = if ui.is_sizing_pass() { natural } else { ui.available_width().max(natural) };
    ui.allocate_exact_size(vec2(width, height), Sense::click())
}

// ---------- menus ----------

/// The panel of a menu that hangs under a button. `pad` is 0 for the title
/// row, the tabs and the account button, 4 for "Add a Game". In Steam each is a
/// window of its own and throws no shadow. Right click menus do: egui paints
/// their panel with the style that [`apply`] sets.
pub fn menu_frame(pad: i8) -> Frame {
    Frame::new().fill(MENU).inner_margin(pad)
}

/// The menu that a click on `button` opens under its `rect`. A right click menu
/// is egui's own `Response::context_menu`, which already looks like Steam's.
pub fn menu_under<R>(button: &Response, pad: i8, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>> {
    Popup::menu(button).anchor(button.rect).frame(menu_frame(pad)).width(button.rect.width()).show(add)
}

/// The panel that a click on `button` opens under its `rect`, `width` points
/// wide with its black border and with its right edge under that of the button.
/// It is lit from its top left corner, as dialogs are.
pub fn panel_under<R>(button: &Response, width: f32, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>> {
    let frame = Frame::new().fill(DIALOG).stroke(Stroke::new(1.0, Color32::BLACK)).inner_margin(2);
    let popup = Popup::menu(button).anchor(button.rect).align(RectAlign::BOTTOM_END).gap(0.0).frame(frame);
    popup.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).width(width).show(|ui| {
        let ground = ui.painter().add(Shape::Noop);
        ui.set_width(width - 6.0);
        let out = add(ui);
        let rect = ui.min_rect().expand(2.0);
        let edge = |rect: Rect| Shape::rect_filled(rect, CornerRadius::ZERO, mix(DIALOG, MENU, 0.75));
        let (top, left) = (rect.with_max_y(rect.top() + 1.0), rect.with_max_x(rect.left() + 1.0));
        ui.painter().set(ground, Shape::Vec(vec![Shape::mesh(corner_light(rect)), edge(top), edge(left)]));
        out
    })
}

/// A title of the menu row at the top of the window, `height` high down to the
/// edge where its menu opens. While one menu of the row is open, the pointer
/// opens the others by passing over their titles. All titles have to be added
/// to the same `ui`. `mark` paints a picture of 18 points before the title, in
/// the color of the title.
pub fn title_menu<R>(ui: &mut Ui, title: &str, mark: Option<fn(&Ui, Rect, Color32)>, height: f32, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>> {
    let text = ui.painter().layout_no_wrap(title.to_owned(), font(12.0), Color32::PLACEHOLDER);
    let lead = if mark.is_some() { 22.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(lead + text.size().x + 8.0, height), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::MenuItem, ui.is_enabled(), title));
    let mut menu = Popup::menu(&resp).frame(menu_frame(0));
    let (id, key) = (menu.get_id(), ui.scope_id().with("steam-open-title"));
    let open = ui.data(|d| d.get_temp::<Id>(key)).filter(|open| Popup::is_id_open(ui.ctx(), *open));
    if resp.hovered() && !resp.clicked() && open.is_some_and(|open| open != id) {
        menu = menu.open_memory(Some(SetOpenCommand::Bool(true)));
    }
    let shown = menu.show(add);
    if shown.is_some() {
        ui.data_mut(|d| d.insert_temp(key, id));
    }
    let lit = ui.ctx().animate_bool_with_time(resp.id.with("steam-hover"), resp.hovered() || shown.is_some(), 0.15);
    let color = mix(TEXT_DIM, Color32::WHITE, lit);
    if let Some(mark) = mark {
        mark(ui, Rect::from_center_size(rect.left_center() + vec2(13.0, 1.0), Vec2::splat(18.0)), color);
    }
    galley(ui.painter(), pos2(rect.left() + 4.0 + lead, rect.center().y + 0.5), Align::Min, text, color);
    focus(ui, &resp, rect.shrink2(vec2(0.0, 6.0)), RADIUS);
    shown
}

fn menu_row(ui: &mut Ui, label: &str, value: &str, tick_on: Option<bool>, sub: bool, lit: bool) -> Response {
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_owned(), font(13.0), Color32::PLACEHOLDER);
    if !value.is_empty() {
        job.append(value, 4.0, egui::TextFormat::simple(font(13.0), hex(0x4cb4ff)));
    }
    let text = ui.painter().layout_job(job);
    let left = if tick_on.is_some() { 36.0 } else { 18.0 };
    let (rect, resp) = full_row(ui, left + text.size().x + if sub { 45.0 } else { 18.0 }, if sub { 34.0 } else { 33.0 });
    let enabled = ui.is_enabled();
    resp.widget_info(|| match tick_on {
        Some(on) => WidgetInfo::selected(Role::MenuItemCheckBox, enabled, on, label),
        None => WidgetInfo::labeled(Role::MenuItem, enabled, format!("{label} {value}").trim_end()),
    });
    if ui.is_rect_visible(rect) {
        let open = sub && MenuState::from_ui(ui, |state, _| state.open_item == Some(SubMenu::id_from_widget_id(resp.id)));
        let lit = enabled && (lit || open || resp.hovered() || resp.has_focus());
        let p = &solid(ui);
        if lit {
            p.rect_filled(rect, CornerRadius::ZERO, LIT);
        }
        let color = if !enabled { TEXT_DEAD } else if lit { MENU } else { TEXT };
        let y = rect.center().y;
        // A menu narrower than its entry cuts the text at the edge of the row.
        galley(&p.with_clip_rect(p.clip_rect().intersect(rect)), pos2(rect.left() + left, y), Align::Min, text, color);
        if tick_on == Some(true) {
            tick(p, Rect::from_min_size(pos2(rect.left() + 19.0, y - 4.0), vec2(10.0, 7.5)), 2.0, color, 1.0);
        }
        if sub {
            arrow_right(p, pos2(rect.right() - 29.5, y - 0.5), hex(0x9ca4a7));
        }
    }
    hand(resp)
}

/// An entry of a menu. Close the menu with `ui.close()` when it is clicked.
/// For a dead entry use `ui.add_enabled_ui`.
pub fn menu_item(ui: &mut Ui, label: &str) -> Response {
    menu_row(ui, label, "", None, false, false)
}

/// An entry whose label ends in a value of its own: an account, an amount.
pub fn menu_value(ui: &mut Ui, label: &str, value: &str) -> Response {
    menu_row(ui, label, value, None, false, false)
}

/// An entry with a tick when it is `on`. All entries of such a group use this
/// one, so that their texts stay in line.
pub fn menu_check(ui: &mut Ui, label: &str, on: bool) -> Response {
    menu_row(ui, label, "", Some(on), false, false)
}

/// The entry of a list of choices, lit when it is `current`.
pub(crate) fn menu_choice(ui: &mut Ui, label: &str, current: bool) -> Response {
    menu_row(ui, label, "", None, false, current)
}

/// An entry that opens a submenu, without the submenu. Use [`submenu`], or
/// this one with egui's `SubMenu`.
pub fn submenu_item(ui: &mut Ui, label: &str) -> Response {
    menu_row(ui, label, "", None, true, false)
}

/// An entry that opens the submenu filled by `add` when the pointer is on it.
pub fn submenu<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>> {
    let entry = submenu_item(ui, label);
    // It starts where its entry ends, level with it. egui would move it up by
    // the margin of the menu, to put the two texts side by side.
    let margin = std::mem::take(&mut ui.spacing_mut().menu_margin);
    let shown = SubMenu::new().config(MenuConfig::find(ui).submenu_gap(0.0)).show(ui, &entry, add);
    ui.spacing_mut().menu_margin = margin;
    shown
}

/// The line between two groups of entries. Steam has one grey for it in right
/// click menus and another in what hangs under the title row.
pub fn menu_line(ui: &mut Ui) {
    let padded = ui.stack().iter().find(|s| s.frame().fill == MENU).is_some_and(|s| s.frame().inner_margin != Margin::ZERO);
    ui.spacing_mut().item_spacing.y = 0.0;
    let width = if ui.is_sizing_pass() { 1.0 } else { ui.available_width() };
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, if padded { hex(0x696969) } else { TEXT_DEAD });
}

/// What the colored first line of a game's menu does. Play is green, the
/// others are blue; each has its glyph.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Play, launch, stream, connect.
    Play,
    /// Install, update, download, resume.
    Install,
    Pause,
    /// Stop, cancel.
    Stop,
}

/// The colored first line of a game's menu.
pub fn menu_action(ui: &mut Ui, label: &str, action: Action) -> Response {
    let text = capitals(ui.painter(), label, font(13.0), 1.0, Color32::PLACEHOLDER);
    let (rect, resp) = full_row(ui, 39.0 + text.size().x + 17.0, 33.0);
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::MenuItem, enabled, label));
    // Corner at the bottom right, the rest, where each begins and ends.
    let (dark, bright, from, to) = match (action, resp.hovered() || resp.has_focus()) {
        (Action::Play, false) => (0x236c39, 0x59bf40, 0.0, 0.7),
        (Action::Play, true) => (0x59bf40, 0x5be33a, 0.0, 0.7),
        (_, false) => (0x0056d6, 0x1a9fff, 0.08, 0.9),
        (_, true) => (0x1a9fff, 0x00bbff, 0.08, 0.9),
    };
    let dim = if enabled { 1.0 } else { 0.45 };
    let across = rect.width() + rect.height();
    let mesh = shaded(rect, rect.width().max(1.0) as u32, 1, 3.0, |p| {
        let t = ((rect.right() - p.x) + (rect.bottom() - p.y)) / across;
        mix(hex(dark), hex(bright), (t - from) / (to - from)).gamma_multiply(dim)
    });
    let p = &solid(ui);
    p.add(mesh);
    let white = TEXT.gamma_multiply(dim);
    let spot = Rect::from_center_size(pos2(rect.left() + 25.0, rect.center().y), Vec2::splat(12.0));
    match action {
        Action::Play => play_glyph(p, spot, white),
        Action::Install => {
            polyline(p, spot, 1.5, white, &[(0.5, 0.0), (0.5, 0.65)]);
            polyline(p, spot, 1.5, white, &[(0.27, 0.42), (0.5, 0.67), (0.73, 0.42)]);
            polyline(p, spot, 1.5, white, &[(0.0, 0.7), (0.0, 1.0), (1.0, 1.0), (1.0, 0.7)]);
        }
        Action::Pause => {
            for x in [0.12, 0.62] {
                p.rect_filled(Rect::from_min_size(spot.lerp_inside(vec2(x, 0.05)), vec2(3.0, 11.0)), CornerRadius::ZERO, white);
            }
        }
        Action::Stop => cross(p, spot.center(), 9.0, white),
    }
    galley(p, pos2(rect.left() + 39.0, rect.center().y), Align::Min, text, white);
    hand(resp)
}

/// The filled triangle of Play in `rect`.
pub fn play_glyph(p: &Painter, rect: Rect, color: Color32) {
    let points = [(0.12, -0.02), (0.92, 0.5), (0.12, 1.02)].map(|(x, y)| rect.lerp_inside(vec2(x, y)));
    p.add(Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
}

// ---------- settings ----------

/// Space at the left and right end of a card: more of it in a wide window.
pub fn card_sides(ui: &Ui) -> i8 {
    if ui.ctx().content_rect().width() < 1500.0 { 12 } else { 20 }
}

/// The card of a setting with your own content. The next card comes 6 points
/// lower. A scope around a card (`add_enabled_ui`) adds the spacing of the ui
/// to that, so set `item_spacing.y` to 0 on a page made of cards.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let ground = solid(ui).add(Shape::Noop);
    let inner = Frame::new().inner_margin(Margin::symmetric(card_sides(ui), 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    solid(ui).set(ground, Shape::rect_filled(inner.response.rect, RADIUS, CARD));
    gap(ui, 6.0);
    inner.inner
}

/// One setting: label and help at the left, the controls that `control` adds at
/// the right, the last one first. `help` may be empty.
pub fn setting<R>(ui: &mut Ui, label: &str, help: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    setting_row(ui, label, "", help, control)
}

/// [`setting`] for something that has a value of its own: it stands beside the label.
pub fn setting_value<R>(ui: &mut Ui, label: &str, value: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    setting_row(ui, label, value, "", control)
}

/// [`setting`] with a value beside the label and help under both.
pub fn setting_row<R>(ui: &mut Ui, label: &str, value: &str, help: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    card(ui, |ui| {
        let row = ui.available_rect_before_wrap();
        // The controls first: the text gets the width they leave, at least one half.
        let half = Rect::from_min_max(pos2(row.center().x, row.top()), row.max);
        let mut side = ui.new_child(UiBuilder::new().max_rect(half).layout(Layout::right_to_left(Align::Min)));
        let out = control(&mut side);
        let used = side.min_rect();
        let width = if used.width() > 0.0 { used.left() - 12.0 - row.left() } else { row.width() };
        let (color, dim) = if ui.is_enabled() { (TEXT, TEXT_DIM) } else { (TEXT_DEAD, TEXT_DEAD) };
        let label = if value.is_empty() {
            paragraph(ui, label, font(14.0), 18.0, color, width)
        } else {
            let format = |size, color| egui::TextFormat { line_height: Some(18.0), ..egui::TextFormat::simple(font(size), color) };
            let mut job = egui::text::LayoutJob::single_section(label.to_owned(), format(14.0, color));
            job.append(value, 10.0, format(12.0, dim));
            job.wrap.max_width = width.max(40.0);
            ui.painter().layout_job(job)
        };
        let help = (!help.is_empty()).then(|| paragraph(ui, help, font(13.0), 18.0, dim, width));
        let text = label.size().y + help.as_ref().map_or(0.0, |h| 4.0 + h.size().y);
        let height = text.max(used.height());
        let mut top = row.top() + ((height - text) / 2.0).round();
        for text in std::iter::once(label).chain(help) {
            let next = top + text.size().y + 4.0;
            solid(ui).galley(pos2(row.left(), top + top_of(&text, 9.0)), text, color);
            top = next;
        }
        ui.allocate_space(vec2(row.width(), height));
        out
    })
}

/// The controls of a [`setting`] that are not all of one height: they stand in
/// the middle of `height`, which is 42 with an [`input`] among them.
pub fn centered<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add).inner
}

/// A setting that is a switch: [`setting`] with a [`switch`]. True when it changed.
pub fn setting_switch(ui: &mut Ui, label: &str, help: &str, on: &mut bool) -> bool {
    setting(ui, label, help, |ui| switch(ui, on).changed())
}

/// A setting that is a [`slider`]: the label, `shown` at its right for the
/// value in words, and the slider under them. `ends` are words under both ends
/// of the slider.
#[allow(clippy::too_many_arguments)]
pub fn setting_slider(ui: &mut Ui, label: &str, help: &str, shown: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, step: f32, usual: Option<f32>, ends: Option<[&str; 2]>) -> Response {
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (color, dim) = if ui.is_enabled() { (TEXT, TEXT_DIM) } else { (TEXT_DEAD, TEXT_DEAD) };
        let shown = ui.painter().layout_no_wrap(shown.to_owned(), font(14.0), color);
        let label = paragraph(ui, label, font(14.0), 18.0, color, ui.available_width() - shown.size().x - 12.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), label.size().y), Sense::hover());
        let p = solid(ui);
        p.galley(pos2(row.left(), row.top() + top_of(&label, 9.0)), label, color);
        galley(&p, pos2(row.right(), row.top() + 9.0), Align::Max, shown, color);
        ui.add_space(if usual.is_some() { 10.0 } else { 6.0 });
        let resp = slider(ui, value, range, step, usual);
        if let Some([less, more]) = ends {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 15.0), Sense::hover());
            let at = row.top() + 10.0;
            for (word, x, align) in [(less, row.left(), Align::Min), (more, row.right(), Align::Max)] {
                let word = capitals(&p, word, FontId::new(10.0, bold()), 0.5, dim);
                galley(&p, pos2(x, at), align, word, dim);
            }
        }
        if !help.is_empty() {
            ui.add_space(6.0);
            let help = paragraph(ui, help, font(13.0), 18.0, dim, ui.available_width());
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), help.size().y), Sense::hover());
            p.galley(pos2(row.left(), row.top() + top_of(&help, 9.0)), help, dim);
        }
        resp
    })
}

/// A setting with a few choices side by side, all of one width, on a tray that
/// takes the whole card. Each has a name and maybe a second line. True when the
/// choice changed.
pub fn setting_segments<T: PartialEq + Copy>(ui: &mut Ui, label: &str, help: &str, value: &mut T, options: &[(T, &str, &str)]) -> bool {
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        text(ui, label, 14.0, 18.0, TEXT);
        if !help.is_empty() {
            ui.add_space(10.0);
            text(ui, help, 13.0, 18.0, TEXT_DIM);
        }
        ui.add_space(6.0);
        const GAP: f32 = 6.0;
        const LINE: f32 = 20.0;
        let count = options.len() as f32;
        let width = (ui.available_width() - GAP * (count + 1.0)) / count;
        let lay = |line: &str| {
            let text = paragraph(ui, line, font(14.0), LINE, Color32::PLACEHOLDER, width - 2.0 * GAP);
            (text.rows.len(), text)
        };
        let texts: Vec<Vec<_>> = options.iter().map(|o| [o.1, o.2].into_iter().filter(|line| !line.is_empty()).map(lay).collect()).collect();
        let lines = |texts: &[(usize, Arc<Galley>)]| texts.iter().map(|t| t.0).sum::<usize>() as f32;
        let height = LINE * texts.iter().map(|t| lines(t)).fold(1.0, f32::max) + 2.0 * GAP;
        let (tray, ground) = ui.allocate_exact_size(vec2(ui.available_width(), height + 2.0 * GAP), Sense::hover());
        let rest = hex(0x2a2e36);
        ui.painter().rect_filled(tray, RADIUS, rest);
        let mut picked = None;
        for (i, ((option, name, second), texts)) in options.iter().zip(texts).enumerate() {
            let rect = Rect::from_min_size(tray.min + vec2(GAP + (width + GAP) * i as f32, GAP), vec2(width, height));
            let resp = ui.interact(rect, ground.id.with(i), Sense::click());
            let on = *value == *option;
            resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), on, format!("{name} {second}").trim_end()));
            let p = ui.painter();
            let color = if on {
                // Lighter to the corners.
                let light = |at: Pos2| ((at - rect.center()) / rect.size() * 2.0).length() / std::f32::consts::SQRT_2;
                p.add(shaded(rect, (width / 2.0) as u32, 6, 2.0, |at| mix(mix(rest, BLUE, 0.733), BLUE, light(at))));
                Color32::WHITE
            } else {
                p.rect_filled(rect, RADIUS, mix(rest, HOVER, ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), 0.18)));
                if i > 0 && *value != options[i - 1].0 {
                    let line = Rect::from_center_size(pos2(rect.left() - 2.5, rect.center().y), vec2(1.0, (height * 0.8).round()));
                    p.rect_filled(line, CornerRadius::ZERO, MENU);
                }
                hex(0xb8bcbf)
            };
            let mut top = rect.center().y - LINE * lines(&texts) / 2.0;
            for (rows, text) in texts {
                let at = pos2(rect.center().x - text.size().x / 2.0, top + top_of(&text, LINE / 2.0));
                // The letters have a dark blue shine, blurred by 4 points.
                let shine = Color32::from_rgba_unmultiplied(0x0d, 0x4f, 0x7e, 14);
                p.add(Shape::Vec((0..16).map(|turn| {
                    let far = if turn % 2 == 0 { 1.5 } else { 3.0 };
                    Shape::galley(at + egui::Vec2::angled(turn as f32 * std::f32::consts::TAU / 16.0) * far, text.clone(), shine)
                }).collect()));
                p.galley(at, text, color);
                top += LINE * rows as f32;
            }
            focus(ui, &resp, rect, RADIUS);
            if hand(resp).clicked() && !on {
                picked = Some(*option);
            }
        }
        *value = picked.unwrap_or(*value);
        picked.is_some()
    })
}

// ---------- dialogs ----------

/// A dialog over the page, as [`crate::widgets::modal`] returns it. The line at
/// the top and the light in the corner are added by [`Decor`]. Give the
/// content a width; Steam's are at most 600 wide.
pub(crate) fn dialog(id: Id) -> egui::Modal {
    let shadow = Shadow { offset: [0, 8], blur: 38, spread: 5, color: Color32::from_black_alpha(0xbf) };
    egui::Modal::new(id).frame(Frame::new().fill(DIALOG).inner_margin(24).shadow(shadow)).backdrop_color(Color32::from_black_alpha(204))
}

/// The width for the content of a dialog that wants `width` points: less in a
/// window that is too narrow for it, such as that of Small Mode.
pub fn dialog_width(ctx: &Context, width: f32) -> f32 {
    width.min(ctx.content_rect().width() - 64.0).max(120.0)
}

/// The title and the text of a dialog. They scroll in a window that is too low
/// for the whole dialog, so that what follows them stays in sight. Once per dialog.
/// shortcut: they keep 60 points, so a window lower than that and what follows
/// cuts the dialog. A dialog in a window of its own would not need it.
pub fn dialog_body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.layer_id().id.with("steam-body");
    let window = ui.ctx().content_rect().size();
    // What the last frame had around it, from the height of the whole dialog.
    let last = ui.data(|d| d.get_temp::<(f32, Vec2)>(id));
    let whole = ui.ctx().memory(|m| m.area_rect(ui.layer_id().id)).map(|r| r.height());
    let room = last.zip(whole).map_or(window.y, |((body, _), whole)| (window.y - (whole - body)).max(60.0));
    let out = egui::ScrollArea::vertical().id_salt("steam-body").max_height(room).min_scrolled_height(room).auto_shrink([false, true]).show(ui, add);
    let body = out.content_size.y.min(room);
    if last.is_none_or(|(before, size)| (before - body).abs() > 0.5 || size != window) {
        // What follows can have another height now, which only the next frame knows.
        ui.data_mut(|d| d.insert_temp(id, (body, window)));
        ui.ctx().request_repaint();
    }
    out.inner
}

/// The title of a dialog. `danger` for one that destroys something: its line
/// at the top turns red.
pub fn dialog_title(ui: &mut Ui, title: &str, danger: bool) {
    let id = danger_id(ui.layer_id().id);
    ui.data_mut(|d| d.insert_temp(id, danger));
    let text = paragraph(ui, title, FontId::new(22.0, bold()), 28.0, Color32::WHITE, ui.available_width() - 26.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y), Sense::hover());
    let y = rect.top() + top_of(&text, 14.0);
    ui.painter().galley(pos2(rect.left(), y), text, Color32::WHITE);
    gap(ui, 4.0);
}

fn danger_id(layer: Id) -> Id {
    layer.with("steam-danger")
}

/// The text of a dialog.
pub fn dialog_text(ui: &mut Ui, text: &str) {
    dialog_paragraph(ui, text, font_light(16.0));
}

/// The first part of a dialog's text, when it warns.
pub fn dialog_warning(ui: &mut Ui, text: &str) {
    dialog_paragraph(ui, text, FontId::new(16.0, bold()));
}

fn dialog_paragraph(ui: &mut Ui, text: &str, font: FontId) {
    let text = paragraph(ui, text, font, 22.0, SOFT, ui.available_width());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y), Sense::hover());
    ui.painter().galley(rect.min, text, SOFT);
}

/// The buttons at the bottom right of a dialog, in the order on screen: the
/// main one first. Each has a label, a look and whether it can be clicked.
/// Returns the one that was clicked.
pub fn dialog_buttons(ui: &mut Ui, buttons: &[(&str, Look, bool)]) -> Option<usize> {
    dialog_choice(ui, buttons, None)
}

/// [`dialog_buttons`] that opens with the keyboard on one of them. Buttons that
/// don't fit beside each other stand under each other.
pub fn dialog_choice(ui: &mut Ui, buttons: &[(&str, Look, bool)], focus: Option<usize>) -> Option<usize> {
    gap(ui, 16.0);
    let mut clicked = None;
    let wide = |label: &str| (ui.painter().layout_no_wrap(label.to_owned(), font(14.0), LABEL).size().x + 24.0).ceil().max(124.0);
    let row = buttons.iter().map(|b| wide(b.0) + 14.0).sum::<f32>() - 14.0;
    let (width, layout, least) = match ui.available_width() {
        width if row <= width => (width, Layout::right_to_left(Align::Min), 124.0),
        width => (width, Layout::bottom_up(Align::Min), width),
    };
    let height = if least == width { 32.0 * buttons.len() as f32 + 8.0 * (buttons.len() - 1) as f32 } else { 32.0 };
    ui.allocate_ui_with_layout(vec2(width, height), layout, |ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 8.0);
        for (i, &(label, look, enabled)) in buttons.iter().enumerate().rev() {
            let button = ui.add_enabled_ui(enabled, |ui| button_sized(ui, label, look, 32.0, 14.0, least)).inner;
            crate::widgets::autofocus(&button, focus == Some(i));
            if button.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// Whether the button of something that can't be undone may be pressed: from half
/// a second after it came up. The second click of a double click on what stood
/// there before does nothing. Ask in each frame in which the button shows; `key`
/// tells what it is about.
pub fn settled(ui: &Ui, key: impl std::hash::Hash + std::fmt::Debug) -> bool {
    const WAIT: f64 = 0.5;
    let (id, now, pass) = (egui::Id::unique(("settled", key)), ui.input(|i| i.time), ui.ctx().cumulative_pass_nr());
    let since = ui.data(|d| d.get_temp::<(f64, u64)>(id)).filter(|(_, last)| pass <= last + 1).map_or(now, |(since, _)| since);
    ui.data_mut(|d| d.insert_temp(id, (since, pass)));
    let left = since + WAIT - now;
    if left > 0.0 {
        ui.ctx().request_repaint_after_secs(left as f32);
    }
    left <= 0.0
}

/// The cross at the top right of a dialog or a small window. `corner` is that
/// corner; Escape counts as a click.
pub fn close_cross(ui: &mut Ui, corner: Pos2) -> bool {
    let rect = Rect::from_min_size(corner - vec2(32.0, 0.0), Vec2::splat(32.0));
    let resp = ui.interact(rect, ui.scope_id().with("steam-close"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, i18n::tr("Close")));
    let hover = resp.hovered();
    if hover {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, hex(0xe22a27));
    }
    cross(ui.painter(), rect.center() + vec2(1.0, 2.0), 10.0, if hover { Color32::WHITE } else { TEXT_DIM });
    hand(resp).clicked() || ui.input(|i| i.key_pressed(Key::Escape))
}

// ---------- people ----------

/// A square avatar. `status` is the color of the line at its right.
pub fn avatar(ui: &mut Ui, url: &str, size: f32, status: Option<Color32>) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        avatar_in(ui, rect, url, status);
    }
    resp
}

/// [`avatar`] painted inside a control of its own.
pub fn avatar_in(ui: &Ui, rect: Rect, url: &str, status: Option<Color32>) {
    if !paint_cover(ui, rect, url, CornerRadius::ZERO) {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, MENU);
    }
    ui.painter().rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, hex(0x383c43)), StrokeKind::Inside);
    if let Some(color) = status {
        let edge = Rect::from_min_max(pos2(rect.right() - 2.0, rect.top()), rect.max);
        ui.painter().rect_filled(edge, CornerRadius::ZERO, color);
    }
}

// ---------- scroll bars, tooltips, everything of egui itself ----------

/// The scroll bar of the library: lighter, in a gutter of its own. Call it on
/// the ui that holds the scroll area, before the area is made.
pub fn library_scroll_bar(ui: &mut Ui) {
    let style = ui.style_mut();
    style.visuals.widgets.inactive.bg_fill = hex(0x606774);
    style.visuals.widgets.hovered.bg_fill = hex(0x7b8392);
    style.visuals.widgets.active.bg_fill = hex(0x7b8392);
    style.spacing.scroll.floating_allocated_width = 12.0;
    style.spacing.scroll.bar_outer_margin = 3.0;
}

/// A line of help under the middle of `resp`, 8 points away: the buttons of the
/// title row have it there. `on_hover_text` starts at the left edge.
pub fn tip_under(resp: Response, text: &str) -> Response {
    tip_at(resp, text, RectAlign::BOTTOM)
}

/// [`tip_under`] over it or at one of its sides: `RectAlign::TOP`, `LEFT`.
pub fn tip_at(resp: Response, text: &str, side: RectAlign) -> Response {
    let mut tip = egui::Tooltip::for_enabled(&resp);
    // [`tooltip`] paints the box 1 point higher than egui places it.
    // Near the side of the window it moves in until it fits, as in Steam.
    let font = egui::TextStyle::Body.resolve(&resp.ctx.global_style());
    let wide = resp.ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, TEXT).size().x);
    let out = if side == RectAlign::LEFT { 0.0 } else { resp.rect.center().x + (wide / 2.0).min(142.0) + 8.0 - resp.ctx.content_rect().right() };
    // At a side the box begins with the shadow that egui leaves room for.
    let gap = if side == RectAlign::LEFT { 11.0 } else { 9.0 };
    tip.popup = tip.popup.anchor(resp.rect.translate(vec2(-out.max(0.0), 0.0))).align(side).gap(gap);
    tip.show(|ui| ui.label(text));
    resp
}

/// Steam's look for what egui draws by itself: menus, scroll bars, text
/// fields, plain buttons. Called by `Theme::apply`.
pub(crate) fn apply(ctx: &Context) {
    ctx.global_style_mut(|s| {
        let v = &mut s.visuals;
        v.window_fill = MENU;
        v.window_stroke = Stroke::NONE;
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.popup_shadow = Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(0xab) };
        v.selection.bg_fill = hex(0x54a5d4);
        // The color of selected text. egui also draws it around a focused
        // field, where Steam has nothing: without a width it does not show.
        v.selection.stroke = Stroke::new(0.0, Color32::WHITE);
        v.text_cursor.stroke = Stroke::new(1.0, TEXT);
        let w = &mut v.widgets;
        // `bg_fill` is the thumb of a scroll bar, `weak_bg_fill` a button.
        for (state, thumb, fill, text) in [
            (&mut w.inactive, 0x434953, MENU, TEXT),
            (&mut w.hovered, 0x58606d, HOVER, Color32::WHITE),
            (&mut w.active, 0x58606d, PRESSED, Color32::WHITE),
            (&mut w.open, 0x434953, HOVER, Color32::WHITE),
        ] {
            state.bg_fill = hex(thumb);
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = CornerRadius::same(3);
        }
        let scroll = &mut s.spacing.scroll;
        // Always there, 6 wide, in the middle of 14 points that nothing else uses.
        scroll.floating_width = 6.0;
        scroll.floating_allocated_width = 14.0;
        scroll.bar_outer_margin = 4.0;
        scroll.handle_min_length = 32.0;
        scroll.foreground_color = false;
        (scroll.dormant_handle_opacity, scroll.active_handle_opacity, scroll.interact_handle_opacity) = (1.0, 1.0, 1.0);
        (scroll.dormant_background_opacity, scroll.active_background_opacity, scroll.interact_background_opacity) = (0.0, 0.0, 0.0);
        s.spacing.menu_margin = Margin::same(4);
        s.spacing.tooltip_width = 284.0;
        s.interaction.tooltip_delay = 0.3;
        s.interaction.show_tooltips_only_when_still = false;
        s.text_styles.insert(egui::TextStyle::Body, font(13.0));
        s.text_styles.insert(egui::TextStyle::Button, font(13.0));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::new(22.0, bold()));
    });
    ctx.add_plugin(Decor);
}

/// Gives tooltips and dialogs what a plain egui frame cannot have. It changes
/// their frames at the end of the pass, once they are painted.
///
/// shortcut: it knows them by their layer and fill, because egui paints a
/// tooltip with the frame of a menu and has no setting for it. When egui gets
/// one, use that and keep the dialogs only.
struct Decor;

impl egui::Plugin for Decor {
    fn debug_name(&self) -> &'static str {
        "steam-decor"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if !crate::steam_in(ctx) {
            return;
        }
        let layers: Vec<_> = ctx.memory(|m| m.layer_ids().filter(|l| matches!(l.order, Order::Tooltip | Order::Foreground)).collect());
        for layer in layers {
            let danger = ctx.data(|d| d.get_temp::<bool>(danger_id(layer.id))).unwrap_or(false);
            ctx.graphics_mut(|g| {
                let Some(list) = g.get_mut(layer) else { return };
                if layer.order == Order::Tooltip {
                    tooltip(list);
                } else {
                    // The veil comes first, then the frame of the dialog.
                    for i in 0..list.next_idx().0.min(3) {
                        list.mutate_shape(egui::layers::ShapeIdx(i), |s| dialog_frame(&mut s.shape, danger));
                    }
                }
            });
        }
    }
}

/// The rectangle of a frame that egui painted with `fill` and a shadow.
fn frame_of(shape: &mut Shape, fill: Color32) -> Option<(&mut Vec<Shape>, Rect)> {
    let Shape::Vec(parts) = shape else { return None };
    let rect = match parts.get(1)? {
        Shape::Rect(r) if r.fill == fill && parts.len() == 2 => r.rect,
        _ => return None,
    };
    Some((parts, rect))
}

/// The light over a dialog, from its top left corner to 60 % of the diagonal.
fn corner_light(rect: Rect) -> Mesh {
    let reach = 0.6 * rect.size().length();
    let light = |p: Pos2| Color32::from_rgba_unmultiplied(0x4a, 0x51, 0x5c, (102.0 * (1.0 - p.distance(rect.min) / reach).max(0.0)) as u8);
    shaded(rect, 16, 12, 0.0, light)
}

/// The line at the top of a dialog, 1 point high.
fn top_line(rect: Rect, danger: bool) -> Mesh {
    let (a, b) = if danger { (0xc44848, 0xc44848) } else { (0x00ccff, 0x3366ff) };
    let top = Rect::from_min_size(rect.min, vec2(rect.width(), 1.0));
    shaded(top, 1, 1, 0.0, |p| mix(hex(a), hex(b), (p.x - rect.left()) / rect.width()))
}

/// The ground of a dialog that is a window of its own: `rect` is the whole window.
pub fn dialog_ground(p: &Painter, rect: Rect) {
    p.rect_filled(rect, CornerRadius::ZERO, DIALOG);
    p.add(Shape::mesh(corner_light(rect)));
    p.add(Shape::mesh(top_line(rect, false)));
}

fn dialog_frame(shape: &mut Shape, danger: bool) {
    let Some((parts, rect)) = frame_of(shape, DIALOG) else { return };
    parts.push(Shape::mesh(corner_light(rect)));
    parts.push(Shape::mesh(top_line(rect, danger)));
}

/// One text alone is a line of help, on a light ground. Anything else keeps
/// its own colors on a grey one.
fn tooltip(list: &mut egui::layers::PaintList) {
    use egui::layers::ShapeIdx;
    let texts = list.all_entries().filter(|s| matches!(s.shape, Shape::Text(_))).count();
    let others = list.all_entries().skip(1).filter(|s| !matches!(s.shape, Shape::Text(_) | Shape::Noop)).count();
    let plain = texts == 1 && others == 0;
    let mut framed = false;
    list.mutate_shape(ShapeIdx(0), |s| {
        let Some((parts, rect)) = frame_of(&mut s.shape, MENU) else { return };
        framed = true;
        // Menus have 4 points around their content, tooltips 5 and 8, and one
        // line of help stands 1 point over the middle.
        let mut rect = rect.expand2(vec2(4.0, 1.0));
        rect.max.y += if plain { 1.0 } else { 0.0 };
        let shadow = Shadow { offset: [1, 1], blur: 10, spread: 0, color: Color32::from_black_alpha(0x80) };
        *parts = vec![shadow.as_shape(rect, RADIUS).into(), Shape::rect_filled(rect, RADIUS, if plain { hex(0xb3b8bc) } else { RICH_TIP })];
        if plain {
            // Light from the middle of the bottom edge.
            let glow = |p: Pos2| {
                let d = vec2((p.x - rect.center().x) / (rect.width() / 2.0), (rect.bottom() - p.y) / (rect.height() * 0.6)).length();
                mix(hex(0xcfd1d3), hex(0xb3b8bc), d)
            };
            parts.push(Shape::mesh(shaded(rect, 24, 6, 2.0, glow)));
        }
    });
    if framed && plain {
        for i in 1..list.next_idx().0 {
            list.mutate_shape(ShapeIdx(i), |s| {
                if let Shape::Text(text) = &mut s.shape {
                    text.override_text_color = Some(hex(0x17181c));
                }
            });
        }
    }
}

/// Remember the style of the theme for code that has only the context.
pub(crate) fn remember(ctx: &Context, style: WidgetStyle) {
    ctx.data_mut(|d| d.insert_temp(Id::NULL, style));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Theme, widgets as w};
    use egui::{Event, FullOutput, PointerButton, RawInput};

    fn steam() -> (Context, Theme) {
        let theme = Theme { widget_style: WidgetStyle::Steam, ..Theme::nevko() };
        let ctx = Context::default();
        crate::install_fonts(&ctx);
        theme.apply(&ctx);
        (ctx, theme)
    }

    fn frame(ctx: &Context, time: f64, events: Vec<Event>, mut add: impl FnMut(&mut Ui)) -> FullOutput {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let mut out = ctx.run_ui(RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() }, |ui| {
            egui::CentralPanel::default().frame(Frame::NONE).show(ui, &mut add);
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn a_dialog_keeps_its_buttons_in_a_low_window() {
        let (ctx, _) = steam();
        // The frames that egui asks for after the window got this size: the dialog, its text and its check box in the last one.
        let dialog = |size: Vec2| {
            let mut seen = (Rect::NOTHING, 0.0, Rect::NOTHING);
            for i in 0..100 {
                let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(ctx.input(|i| i.time) + 0.1), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    w::modal(ui.ctx(), Id::unique("dialog")).show(ui.ctx(), |ui| {
                        ui.set_width(dialog_width(ui.ctx(), 480.0));
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        let top = ui.cursor().top();
                        dialog_body(ui, |ui| {
                            dialog_title(ui, "Sign Out", false);
                            dialog_text(ui, &"This will sign you out of Aurora. ".repeat(6));
                        });
                        seen.1 = ui.cursor().top() - top;
                        seen.2 = check(ui, &mut true, "Forget this account on this computer").rect;
                        dialog_buttons(ui, &[("Confirm", Look::Blue, true), ("Cancel", Look::Grey, true)]);
                    });
                });
                out.textures_delta.clear();
                seen.0 = ctx.memory(|m| m.area_rect(Id::unique("dialog"))).unwrap();
                if out.viewport_output[&egui::ViewportId::ROOT].repaint_delay > std::time::Duration::from_millis(50) {
                    return seen;
                }
                assert!(i < 90, "it never rests");
            }
            seen
        };
        let (whole, body, _) = dialog(vec2(800.0, 600.0));
        assert!(body > 80.0 && whole.height() < 300.0, "{body} of {whole:?}");
        for size in [vec2(230.0, 300.0), vec2(800.0, 600.0), vec2(400.0, 300.0), vec2(230.0, 300.0)] {
            let (whole, body, check) = dialog(size);
            assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(whole), "{whole:?} in {size:?}");
            assert!(body > 50.0 && whole.shrink(23.0).contains_rect(check), "{body}, {check:?} in {whole:?}");
        }
    }

    #[test]
    fn a_long_path_keeps_its_end() {
        let (ctx, _) = steam();
        frame(&ctx, 0.0, vec![], |ui| {
            let cut = |width| {
                let galley = cut_path(ui.painter(), "/home/somebody/games/library", egui::TextFormat::simple(font(16.0), TEXT), width);
                assert!(galley.size().x <= width.max(20.0));
                galley.text().to_owned()
            };
            assert_eq!(cut(900.0), "/home/somebody/games/library");
            assert!(cut(120.0).starts_with('…') && cut(120.0).ends_with("s/library"));
            assert_eq!(cut(0.0), "…");
        });
    }

    /// The rectangles of a picture, those inside groups included.
    fn rects(out: &FullOutput) -> Vec<(Rect, Color32)> {
        fn walk(shape: &Shape, found: &mut Vec<(Rect, Color32)>) {
            match shape {
                Shape::Rect(r) => found.push((r.rect, r.fill)),
                Shape::Vec(parts) => parts.iter().for_each(|s| walk(s, found)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
        found
    }

    #[test]
    fn controls_have_the_sizes_of_the_steam_client() {
        let (ctx, _) = steam();
        frame(&ctx, 0.0, vec![], |ui| {
            let (mut on, mut text) = (true, String::new());
            assert_eq!(menu_item(ui, "Settings").rect.height(), 33.0);
            assert_eq!(submenu_item(ui, "Manage").rect.height(), 34.0);
            assert_eq!(menu_action(ui, "Play", Action::Play).rect.height(), 33.0);
            assert_eq!(button(ui, "Cancel", Look::Grey).rect.height(), 32.0);
            assert_eq!(card_button(ui, "Manage").rect.height(), 34.0);
            assert_eq!(switch(ui, &mut on).rect.size(), vec2(38.0, 22.0));
            assert_eq!(drop_field(ui, "English").rect.height(), 34.0);
            let taken = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let top = ui.cursor().top();
                add(ui);
                ui.cursor().top() - top
            };
            assert_eq!(taken(ui, &mut |ui| menu_line(ui)), 1.0);
            assert_eq!(taken(ui, &mut |ui| _ = input(ui, &mut text, "", 200.0, false)), 42.0);
            // Cards: 46, 64 with a line of help, 62 with a button, and the 6 points after them.
            assert_eq!(taken(ui, &mut |ui| _ = setting_switch(ui, "One line", "", &mut on)), 52.0);
            assert_eq!(taken(ui, &mut |ui| _ = setting_switch(ui, "Label", "Help", &mut on)), 70.0);
            assert_eq!(taken(ui, &mut |ui| _ = setting(ui, "Label", "", |ui| card_button(ui, "Manage"))), 68.0);
        });
    }

    #[test]
    fn shared_widgets_hand_over_and_other_themes_keep_theirs() {
        let (ctx, theme) = steam();
        frame(&ctx, 0.0, vec![], |ui| {
            assert_eq!(w::button(ui, &theme, None, "Save", w::Kind::Primary, w::Size::Md).rect.height(), 32.0);
            assert_eq!(w::menu_item(ui, &theme, crate::icons::GEAR, "Manage").rect.height(), 33.0);
            assert_eq!((w::card(&theme).fill, w::card(&theme).inner_margin.left), (theme.surface, 12));
        });
        let (ctx, theme) = (Context::default(), Theme::nevko());
        crate::install_fonts(&ctx);
        theme.apply(&ctx);
        frame(&ctx, 0.0, vec![], |ui| {
            assert_eq!(w::button(ui, &theme, None, "Save", w::Kind::Primary, w::Size::Md).rect.height(), 34.0);
            assert_eq!(w::menu_item(ui, &theme, crate::icons::GEAR, "Manage").rect.height(), 30.0);
            assert_eq!(w::card(&theme).fill, theme.surface);
        });
    }

    #[test]
    fn dead_controls_look_dead() {
        let (ctx, theme) = steam();
        let mut look = |enabled: bool, add: &mut dyn FnMut(&mut Ui)| {
            let paint = |ui: &mut Ui| _ = ui.add_enabled_ui(enabled, |ui| add(ui));
            let mut paint = paint;
            frame(&ctx, 0.0, vec![], &mut paint);
            format!("{:?}", frame(&ctx, 5.0, vec![], paint).shapes)
        };
        let (mut value, mut on, mut text) = (5.0, true, "Text".to_owned());
        let controls: [(&str, &mut dyn FnMut(&mut Ui)); 8] = [
            ("slider", &mut |ui| _ = ui.add(egui::Slider::new(&mut value, 0.0..=10.0))),
            ("field", &mut |ui| _ = ui.add(egui::TextEdit::singleline(&mut text))),
            ("button of egui", &mut |ui| _ = ui.button("Text")),
            ("drop list of egui", &mut |ui| _ = egui::ComboBox::new("box", "").selected_text("Text").show_ui(ui, |_| {})),
            ("button", &mut |ui| _ = button(ui, "Text", Look::Grey)),
            ("switch", &mut |ui| _ = switch(ui, &mut on)),
            ("drop list", &mut |ui| _ = drop_field(ui, "Text")),
            ("entry", &mut |ui| _ = menu_item(ui, "Text")),
        ];
        for (name, control) in controls {
            assert_ne!(look(true, control), look(false, control), "{name}");
        }
        // The dead colors of Steam come out as they are.
        let out = frame(&ctx, 9.0, vec![], |ui| _ = ui.add_enabled_ui(false, |ui| {
            menu_item(ui, "Text");
            setting(ui, "Text", "", |_| {});
        }));
        let texts: Vec<_> = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t) } else { None }).collect();
        assert_eq!(texts[0].fallback_color, TEXT_DEAD);
        assert!(texts.iter().all(|t| t.opacity_factor == 1.0));
        assert!(rects(&out).iter().any(|r| r.1 == CARD));
        assert_eq!(theme.widget_style, WidgetStyle::Steam);
    }

    #[test]
    fn choices_with_and_without_a_tick_stay_in_line() {
        let (ctx, theme) = steam();
        let out = frame(&ctx, 0.0, vec![], |ui| {
            w::menu_item(ui, &theme, crate::icons::CHECK, "Auto");
            w::menu_item(ui, &theme, "", "Official Steam client");
        });
        let lefts: Vec<f32> = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t.pos.x) } else { None }).collect();
        assert_eq!(lefts, [36.0, 36.0]);
    }

    #[test]
    fn only_right_click_menus_throw_a_shadow_and_have_their_own_line() {
        let (ctx, _) = steam();
        assert_eq!(menu_frame(4).shadow, Shadow::NONE);
        assert_ne!(ctx.global_style().visuals.popup_shadow, Shadow::NONE);
        for (pad, grey) in [(0, TEXT_DEAD), (4, hex(0x696969))] {
            let out = frame(&ctx, 0.0, vec![], |ui| _ = menu_frame(pad).show(ui, menu_line));
            assert!(rects(&out).iter().any(|r| r.1 == grey && r.0.height() == 1.0), "{pad}");
        }
    }

    #[test]
    fn the_bar_of_a_page_keeps_away_from_its_ends() {
        let (ctx, _) = steam();
        let mut thumb = |to_end: bool| {
            let area = |ui: &mut Ui| {
                let area = egui::ScrollArea::vertical().auto_shrink(false).vertical_scroll_offset(if to_end { 9000.0 } else { 0.0 });
                w::page_scroll(ui, area).show(ui, |ui| ui.allocate_space(vec2(100.0, 9000.0)));
            };
            frame(&ctx, 0.0, vec![], area);
            let out = frame(&ctx, 1.0, vec![], area);
            rects(&out).into_iter().find(|r| r.1 == hex(0x434953)).expect("a bar").0
        };
        assert_eq!((thumb(false).top(), thumb(true).bottom()), (4.0, 596.0));
    }

    #[test]
    fn dialogs_and_tooltips_are_decorated_at_the_end_of_the_pass() {
        let (ctx, _) = steam();
        let count = |out: &FullOutput| {
            let mut meshes = 0;
            for s in &out.shapes {
                if let Shape::Vec(parts) = &s.shape {
                    meshes += parts.iter().filter(|p| matches!(p, Shape::Mesh(_))).count();
                }
            }
            meshes
        };
        let dialog = |ui: &mut Ui| {
            w::modal(ui.ctx(), Id::unique("dialog")).show(ui.ctx(), |ui| dialog_text(ui, "Text"));
        };
        let tip = |ui: &mut Ui| {
            let r = ui.allocate_response(vec2(20.0, 20.0), Sense::hover());
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), r.id, &r).show(|ui| ui.label("One line"));
        };
        // egui measures a new area on its first pass and shows it on the next.
        frame(&ctx, 0.0, vec![], dialog);
        let out = frame(&ctx, 1.0, vec![], dialog);
        assert_eq!(count(&out), 2, "the light and the line at the top");
        assert!(rects(&out).iter().any(|r| r.1 == DIALOG));

        frame(&ctx, 2.0, vec![], tip);
        let out = frame(&ctx, 3.0, vec![], tip);
        let light = rects(&out).into_iter().find(|r| r.1 == hex(0xb3b8bc)).expect("a light box").0;
        let text = out.shapes.iter().find_map(|s| if let Shape::Text(t) = &s.shape { Some(Rect::from_min_size(t.pos, t.galley.size())) } else { None }).expect("its text");
        assert_eq!((text.top() - light.top(), light.bottom() - text.bottom()), (5.0, 6.0));
        assert!(!rects(&out).iter().any(|r| r.1 == MENU));
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.override_text_color == Some(hex(0x17181c)))));
    }

    #[test]
    fn the_pointer_opens_the_next_menu_of_the_title_row() {
        let (ctx, _) = steam();
        let mut at = [Pos2::ZERO; 2];
        let mut time = 0.0;
        let mut step = |events: Vec<Event>, at: &mut [Pos2; 2]| {
            time += 0.1;
            let mut open = [false; 2];
            frame(&ctx, time, events, |ui| {
                ui.horizontal(|ui| {
                    for (i, title) in ["View", "Friends"].into_iter().enumerate() {
                        at[i] = ui.next_widget_position() + vec2(10.0, 0.0);
                        open[i] = title_menu(ui, title, None, 26.0, |ui| menu_item(ui, "Entry")).is_some();
                    }
                });
            });
            open
        };
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        step(vec![], &mut at);
        // Without an open menu the pointer alone does nothing.
        assert_eq!(step(vec![Event::PointerMoved(at[0])], &mut at), [false, false]);
        assert_eq!(step(vec![], &mut at), [false, false]);
        step(vec![press(at[0], true)], &mut at);
        step(vec![press(at[0], false)], &mut at);
        assert_eq!(step(vec![], &mut at), [true, false]);
        step(vec![Event::PointerMoved(at[1])], &mut at);
        assert_eq!(step(vec![], &mut at), [false, true]);
    }

    #[test]
    fn a_slider_follows_the_pointer_and_the_arrow_keys() {
        let (ctx, _) = steam();
        let mut value = 1.0;
        let mut id = Id::NULL;
        let mut step = |time: f64, events: Vec<Event>, focus: bool| {
            frame(&ctx, time, events, |ui| {
                let resp = ui.allocate_ui(vec2(224.0, 100.0), |ui| slider(ui, &mut value, 0.0..=2.0, 0.1, Some(1.0))).inner;
                id = resp.id;
            });
            if focus {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            value
        };
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        // The grip goes from 12 to 212: 162 is three quarters of the way.
        let at = pos2(162.0, 12.0);
        step(0.0, vec![], false);
        step(0.1, vec![Event::PointerMoved(at)], false);
        assert_eq!(step(0.2, vec![press(at, true)], false), 1.5);
        assert_eq!(step(0.3, vec![Event::PointerMoved(pos2(500.0, 12.0))], false), 2.0, "it stops at the end");
        step(0.4, vec![press(pos2(500.0, 12.0), false)], true);
        step(0.5, vec![], false);
        let key = Event::Key { key: Key::ArrowLeft, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        assert!((step(0.6, vec![key], false) - 1.9).abs() < 1e-5);
    }

    #[test]
    fn a_choice_of_a_drop_list_changes_the_value_and_closes_it() {
        let (ctx, _) = steam();
        let mut value = 0;
        let mut step = |time: f64, events: Vec<Event>| {
            let mut changed = false;
            let out = frame(&ctx, time, events, |ui| changed |= choose(ui, &mut value, &[(0, "First"), (1, "Second")]));
            let list = rects(&out).into_iter().find(|r| r.1 == List::SETTINGS.fill).map(|r| r.0);
            (changed, value, list)
        };
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let field = pos2(20.0, 17.0);
        step(0.0, vec![]);
        step(0.1, vec![Event::PointerMoved(field)]);
        step(0.2, vec![press(field, true)]);
        step(0.3, vec![press(field, false)]);
        step(0.4, vec![]);
        // The list has faded in by now.
        let list = step(2.0, vec![]).2.expect("the list is open");
        assert_eq!((list.top(), list.height()), (34.0 + 2.0, 2.0 * 12.0 + 2.0 * 40.0));
        let second = list.min + vec2(40.0, 12.0 + 40.0 + 20.0);
        step(2.1, vec![Event::PointerMoved(second)]);
        step(2.2, vec![press(second, true)]);
        assert!(step(2.3, vec![press(second, false)]).0);
        step(2.4, vec![]);
        assert_eq!(step(4.0, vec![]), (false, 1, None));
    }

    #[test]
    fn a_long_list_keeps_off_its_field_in_a_low_window() {
        let options: Vec<_> = (0..24).map(|i| (i, "Hour")).collect();
        for field_top in [40.0, 180.0, 340.0] {
            let (ctx, _) = steam();
            let mut value = 12;
            let mut step = |time: f64, events: Vec<Event>| {
                let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))), time: Some(time), events, ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    ui.add_space(field_top);
                    choose(ui, &mut value, &options);
                });
                out.textures_delta.clear();
                rects(&out).into_iter().find(|r| r.1 == List::SETTINGS.fill).map(|r| r.0)
            };
            let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            let field = pos2(20.0, field_top + 17.0);
            step(0.0, vec![]);
            step(0.1, vec![Event::PointerMoved(field)]);
            step(0.2, vec![press(field, true)]);
            step(0.3, vec![press(field, false)]);
            step(0.4, vec![]);
            let list = step(2.0, vec![]).expect("the list is open");
            assert!(list.top() >= field_top + 34.0 || list.bottom() <= field_top, "{field_top}: {list:?}");
            assert!(list.top() >= 0.0 && list.bottom() <= 400.0 && list.height() >= 150.0, "{field_top}: {list:?}");
        }
    }
}
