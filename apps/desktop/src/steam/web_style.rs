//! The pages that are web pages in Steam: store, community, profile, inventory.
//! Aurora draws them itself. Their palette, buttons, prices and cards in
//! Steam's form are here. They differ from the controls of the client, which
//! are in `ui::steam_style`: a web page has its own.
//!
//! Places and colors were read off pictures of the Steam client at scale 1.

use super::glyphs::{self, Glyph};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Galley, Id, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use i18n::t;
use std::sync::Arc;
use store::Price;
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// Under every page.
pub const GROUND: Color32 = hex(0x1b2838);
/// A row of a list, the boxes of a page.
pub const ROW: Color32 = hex(0x16202d);
pub const LINK: Color32 = hex(0x67c1f5);
/// Normal text, and text that stands back.
pub const TEXT: Color32 = hex(0xc6d4df);
pub const GREY: Color32 = hex(0x8f98a0);
/// Titles inside a description.
pub const TITLE: Color32 = hex(0x2f89bc);
/// Blue-grey of labels in a list of filters.
pub const LABEL: Color32 = hex(0x9fbbcb);
/// The fill behind a control that is blue: fields and quiet buttons.
pub const TINT: Color32 = hex(0x223a4c);
pub const OFFER: Color32 = hex(0x4c6b22);
pub const OFFER_TEXT: Color32 = hex(0xbeee11);
const OLD_PRICE: Color32 = hex(0x738895);

pub const SQUARE: CornerRadius = CornerRadius::ZERO;
const ROUND: CornerRadius = CornerRadius::same(2);

/// The palette of these pages, so that the parts Aurora draws in its own form
/// sit on the same ground as the rest. Any other theme comes back as it is.
pub fn theme(t: &Theme) -> Theme {
    if !ui::steam(t) {
        return t.clone();
    }
    Theme {
        bg: GROUND,
        surface: ROW,
        surface_hover: hex(0x1f3346),
        raised: TINT,
        border: hex(0x2a3b4d),
        text: TEXT,
        text_dim: GREY,
        text_faint: hex(0x56707f),
        accent: LINK,
        discount: OFFER,
        ..t.clone()
    }
}

/// `font` at weight 700, for headings.
fn bold(size: f32) -> FontId {
    w::font_bold(size)
}

fn laid(p: &Painter, text: &str, font: FontId, color: Color32) -> Arc<Galley> {
    p.layout_no_wrap(text.to_owned(), font, color)
}

/// One line of at most `width`, cut with dots.
pub fn cut(p: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    p.layout_job(job)
}

/// Text that wraps, its lines `height` apart, at most `rows` of them (0: all).
pub fn paragraph(ui: &mut Ui, text: &str, font: FontId, height: f32, color: Color32, rows: usize) {
    let format = egui::TextFormat { line_height: Some(height), ..egui::TextFormat::simple(font, color) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = ui.available_width();
    if rows > 0 {
        job.wrap.max_rows = rows;
        job.wrap.overflow_character = Some('…');
    }
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
}

/// Something to click on, with its name for screen readers and a hand.
pub fn spot(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, name: &str) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(("steam-web", id)), Sense::click());
    named(ui, resp, Role::Button, name)
}

fn named(ui: &Ui, resp: Response, role: Role, name: &str) -> Response {
    resp.widget_info(|| WidgetInfo::labeled(role, ui.is_enabled(), name));
    s::focus(ui, &resp, resp.rect, ROUND);
    super::friends::follow_keyboard(ui, &resp);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 0 at rest, 1 under the pointer.
pub fn over(ui: &Ui, resp: &Response) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered() || resp.has_focus(), 0.12)
}

/// A link: `color` at rest, white under the pointer.
pub fn link(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> Response {
    let galley = laid(ui.painter(), text, font, Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    let k = over(ui, &resp);
    ui.painter().galley(rect.min, galley, w::mix(color, Color32::WHITE, k));
    named(ui, resp, Role::Link, text)
}

/// A link painted at `at`, the middle of its left edge.
pub fn link_at(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, at: Pos2, text: &str, font: FontId, color: Color32) -> Response {
    let galley = laid(ui.painter(), text, font, Color32::PLACEHOLDER);
    let rect = Rect::from_min_size(pos2(at.x, at.y - 11.0), vec2(galley.size().x, 22.0));
    let resp = spot(ui, id, rect, text);
    let k = over(ui, &resp);
    s::galley(ui.painter(), at, Align::Min, galley, w::mix(color, Color32::WHITE, k));
    resp
}

/// A number with its thousands apart, as the language of the interface writes it.
pub fn count(n: u64) -> String {
    let gap = match i18n::language() {
        i18n::Lang::French | i18n::Lang::Russian => '\u{a0}',
        i18n::Lang::Spanish => '.',
        _ => ',',
    };
    grouped(n, gap)
}

pub fn grouped(n: u64, gap: char) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * 2);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(gap);
        }
        out.push(digit);
    }
    out
}

// ---------- buttons ----------

/// What a button of these pages looks like.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// "See all" beside a heading: light grey, black bold text, 22 high.
    Light,
    /// Blue text on a blue veil, 32 high: follow, community hub.
    Tint,
    /// The same, switched on: on the wishlist.
    On,
    /// Green: what puts a game in the cart or in the library.
    Buy,
    /// A thin outline, 22 high.
    Line,
    /// Blue from left to right: the one thing to do.
    Main,
    /// Blue in the black frame of a purchase: what is in a bundle.
    Info,
}

impl Look {
    fn size(self) -> (f32, FontId, f32) {
        match self {
            Look::Light => (22.0, bold(13.0), 16.0),
            Look::Tint | Look::On | Look::Buy | Look::Info => (32.0, w::font(15.0), 16.0),
            Look::Line => (22.0, w::font(12.0), 15.0),
            Look::Main => (32.0, w::font(15.0), 16.0),
        }
    }
}

pub fn button_width(ui: &Ui, label: &str, look: Look) -> f32 {
    let (_, font, pad) = look.size();
    (laid(ui.painter(), label, font, GREY).size().x + 2.0 * pad).ceil()
}

pub fn button(ui: &mut Ui, label: &str, look: Look) -> Response {
    // egui's own id: it stays when the page is scrolled and when the label changes.
    let (_, resp) = ui.allocate_exact_size(vec2(button_width(ui, label, look), look.size().0), Sense::click());
    dress(ui, named(ui, resp, Role::Button, label), label, look)
}

/// A button painted over `rect`.
pub fn button_at(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, label: &str, look: Look) -> Response {
    dress(ui, spot(ui, id, rect, label), label, look)
}

fn dress(ui: &Ui, resp: Response, label: &str, look: Look) -> Response {
    let rect = resp.rect;
    let k = over(ui, &resp) * if ui.is_enabled() { 1.0 } else { 0.0 };
    let p = ui.painter();
    let color = match look {
        Look::Light => {
            p.rect_filled(rect, ROUND, w::mix(hex(0xcccccc), Color32::WHITE, k));
            Color32::BLACK
        }
        Look::Tint | Look::On => {
            let rest = if look == Look::On { hex(0x4883a9) } else { hex(0x29475d) };
            let lit = [w::mix(rest, LINK, k), w::mix(rest, hex(0x417a9b), k)];
            w::gradient_rounded(p, rect, lit[0], lit[1], false, ROUND);
            w::mix(LINK, Color32::WHITE, if look == Look::On { 0.2 + 0.8 * k } else { k })
        }
        Look::Buy => {
            let (a, b) = (w::mix(hex(0x75b022), hex(0x8ed629), k), w::mix(hex(0x588a1b), hex(0x6aa621), k));
            w::gradient_rounded(p, rect, a, b, true, ROUND);
            w::mix(hex(0xd2efa9), Color32::WHITE, k)
        }
        Look::Line => {
            p.rect_filled(rect, SQUARE, Color32::from_white_alpha((230.0 * k) as u8));
            p.rect_stroke(rect, SQUARE, Stroke::new(1.0, hex(0x6e7681)), StrokeKind::Inside);
            w::mix(Color32::WHITE, GROUND, k)
        }
        Look::Main => {
            let (a, b) = (w::mix(hex(0x06beff), hex(0x47d0ff), k), w::mix(hex(0x2d73ff), hex(0x5c93ff), k));
            w::gradient_rounded(p, rect, a, b, true, ROUND);
            Color32::WHITE
        }
        Look::Info => {
            let (a, b) = (w::mix(hex(0x3da3f1), hex(0x47bfff), k), w::mix(hex(0x2460cf), hex(0x3286e3), k));
            w::gradient_rounded(p, rect, a, b, true, ROUND);
            w::mix(hex(0xc3e1f8), Color32::WHITE, k)
        }
    };
    let color = if ui.is_enabled() { color } else { color.gamma_multiply(0.45) };
    let text = cut(p, label, look.size().1, color, rect.width() - 8.0);
    s::galley(p, rect.center(), Align::Center, text, color);
    resp
}

// ---------- prices ----------

/// The last day of a sale as Steam writes it: "4 January" in full. The year
/// stands there only when the day is further away than a year.
pub fn last_day(unix: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    day_after(unix, now)
}

fn day_after(unix: u64, now: u64) -> String {
    if unix > now + 364 * 86_400 {
        return ui::date(unix);
    }
    let (_, month, day) = ui::calendar_date(unix);
    // As they stand after a day: Russian has another ending there.
    let months = [
        t!("January|day"), t!("February|day"), t!("March|day"), t!("April|day"), t!("May|day"), t!("June|day"),
        t!("July|day"), t!("August|day"), t!("September|day"), t!("October|day"), t!("November|day"), t!("December|day"),
    ];
    let month = months[month as usize - 1];
    match i18n::language() {
        i18n::Lang::English => format!("{month} {day}"),
        i18n::Lang::Spanish => format!("{day} de {month}"),
        i18n::Lang::Chinese => format!("{month}{day}日"),
        _ => format!("{day} {month}"),
    }
}

/// The price as a card writes it, "" when there is none.
pub fn price_text(price: &Price) -> String {
    if price.final_ == Some(0) { t!("Free").to_owned() } else { price.label() }
}

/// The price before a sale, where Steam shows it beside the new one.
pub fn before(price: &Price) -> Option<String> {
    price.original_label().filter(|_| price.discount > 0 && price.lowest.is_none())
}

/// What stands for the percentage where Steam shows none (see [`Price::lowest`]):
/// a price tag of `size` points on `ground`.
pub fn sale_tag(p: &Painter, block: Rect, size: f32, ground: Color32, ink: Color32) {
    p.rect_filled(block, SQUARE, ground);
    let at = |x: f32, y: f32| block.center() + size * vec2(x, y);
    p.add(egui::Shape::convex_polygon(vec![at(-0.5, 0.04), at(0.04, -0.5), at(0.46, -0.46), at(0.5, -0.04), at(-0.04, 0.5)], ink, Stroke::NONE));
    for (x, y) in [(0.28, -0.28), (-0.2, 0.0), (0.04, 0.16)] {
        p.circle_filled(at(x, y), 0.075 * size, ground);
    }
    p.line_segment([at(0.02, -0.1), at(-0.18, 0.26)], Stroke::new(0.07 * size, ground));
}

/// Paint a price that is struck out, its right edge and middle at `at`. Returns its left edge.
pub fn old_price(p: &Painter, at: Pos2, text: &str, size: f32, color: Color32) -> f32 {
    let rect = s::line(p, at, Align::Max, text, w::font(size), color);
    p.hline(rect.x_range(), at.y + 0.5, Stroke::new(1.0, color));
    rect.left()
}

/// The price under a card: a black bar 28 high that ends at `corner`, its
/// right top, with the discount in black on green before it. Returns its left edge.
pub fn price_bar(p: &Painter, corner: Pos2, price: &Price) -> f32 {
    let label = price_text(price);
    if label.is_empty() {
        return corner.x;
    }
    let new = laid(p, &label, w::font(14.0), Color32::WHITE);
    let old = before(price).map(|o| laid(p, &o, w::font(12.0), GREY).size().x);
    let width = 16.0 + new.size().x + old.map_or(0.0, |o| o + 4.0);
    let bar = Rect::from_min_max(pos2((corner.x - width).round(), corner.y), pos2(corner.x, corner.y + 28.0));
    p.rect_filled(bar, SQUARE, Color32::BLACK);
    let y = bar.center().y;
    let left = bar.right() - 8.0 - new.size().x;
    s::galley(p, pos2(bar.right() - 8.0, y), Align::Max, new, Color32::WHITE);
    if let Some(text) = before(price) {
        old_price(p, pos2(left - 4.0, y), &text, 12.0, hex(0x777d84));
    }
    if price.lowest.is_some() {
        let block = Rect::from_min_size(bar.min - vec2(26.0, 0.0), vec2(26.0, 28.0));
        sale_tag(p, block, 20.0, OFFER, hex(0xa4d007));
        return block.left();
    }
    if price.discount > 0 {
        let text = laid(p, &format!("-{}%", price.discount), bold(14.0), Color32::BLACK);
        let block = Rect::from_min_max(pos2((bar.left() - text.size().x - 6.0).round(), bar.top()), bar.left_bottom());
        p.rect_filled(block, SQUARE, hex(0xa1cd44));
        s::galley(p, block.center(), Align::Center, text, Color32::BLACK);
        return block.left();
    }
    bar.left()
}

/// The price in a row of a list, right aligned with its middle at `at`: a green
/// block 32 high, then the old price over the new one. Returns its left edge.
pub fn price_stack(p: &Painter, at: Pos2, price: &Price) -> f32 {
    let label = price_text(price);
    let Some(old) = before(price) else {
        let left = s::line(p, at, Align::Max, &label, w::font(14.0), TEXT).left();
        if price.lowest.is_none() {
            return left;
        }
        let block = Rect::from_min_size(pos2(left.round() - 42.0, at.y - 16.0), vec2(36.0, 32.0));
        sale_tag(p, block, 22.0, OFFER, OFFER_TEXT);
        return block.left();
    };
    let right = at.x - 7.0;
    let old = old_price(p, pos2(right, at.y - 7.5), &old, 11.0, OLD_PRICE);
    let new = s::line(p, pos2(right, at.y + 6.5), Align::Max, &label, w::font(14.0), TEXT).left();
    let text = laid(p, &format!("-{}%", price.discount), w::font_medium(14.0), OFFER_TEXT);
    let edge = old.min(new).round() - 6.0;
    let block = Rect::from_min_max(pos2((edge - text.size().x - 12.0).round(), at.y - 16.0), pos2(edge, at.y + 16.0));
    p.rect_filled(block, SQUARE, OFFER);
    s::galley(p, block.center(), Align::Center, text, OFFER_TEXT);
    block.left()
}

/// The price on one line for narrow places, its left middle at `at`: "-40%",
/// the old and the new price. Returns its right edge.
pub fn price_line(p: &Painter, at: Pos2, price: &Price) -> f32 {
    let label = price_text(price);
    let mut x = at.x;
    if price.lowest.is_some() {
        let block = Rect::from_min_size(pos2(x, at.y - 9.0), Vec2::splat(18.0));
        sale_tag(p, block, 14.0, OFFER, OFFER_TEXT);
        x = block.right() + 4.0;
    } else if price.discount > 0 {
        let text = laid(p, &format!("-{}%", price.discount), w::font(12.0), OFFER_TEXT);
        let block = Rect::from_min_size(pos2(x, at.y - 9.0), vec2((text.size().x + 10.0).round(), 18.0));
        p.rect_filled(block, SQUARE, OFFER);
        s::galley(p, block.center(), Align::Center, text, OFFER_TEXT);
        x = block.right() + 4.0;
        if let Some(old) = price.original_label() {
            let wide = laid(p, &old, w::font(11.0), GREY).size().x;
            old_price(p, pos2(x + wide, at.y), &old, 11.0, OLD_PRICE);
            x += wide + 4.0;
        }
    }
    s::line(p, pos2(x, at.y), Align::Min, &label, w::font_medium(12.0), TEXT).right()
}

/// The price and the button of a purchase box: a black frame 36 high that ends
/// at `corner`, its right bottom. `label` is the button. Returns the button.
pub fn purchase(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, corner: Pos2, price: Option<&Price>, label: &str, look: Look) -> Response {
    purchase_beside(ui, id, corner, price, 0, label, look, |_| ()).0
}

/// The same for a bundle, whose own discount of `bundle` percent stands over the
/// one of a sale, or alone in grey. `beside` puts something at the left of the
/// frame and gets the corner for it: that comes first for the keyboard too.
#[allow(clippy::too_many_arguments)]
pub fn purchase_beside<R>(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, corner: Pos2, price: Option<&Price>, bundle: u32, label: &str, look: Look, beside: impl FnOnce(Pos2) -> R) -> (Response, R) {
    let p = ui.painter();
    let button = button_width(ui, label, look);
    let price = price.map(|price| (price, price_text(price))).filter(|(_, label)| !label.is_empty());
    let new = price.as_ref().map(|(_, label)| laid(p, label, w::font(14.0), Color32::WHITE));
    let old = price.as_ref().and_then(|(price, _)| before(price));
    let tag = price.as_ref().is_some_and(|x| x.0.lowest.is_some());
    let alone = price.as_ref().is_some_and(|x| u32::from(x.0.discount) == bundle);
    let ink = if alone { hex(0xb8bcbf) } else { OFFER_TEXT };
    let text = price.as_ref().filter(|x| x.0.discount > 0 && !tag).map(|x| laid(p, &format!("-{}%", x.0.discount), w::font_medium(18.0), ink));
    let mid = new.as_ref().map_or(0.0, |g| {
        let old = old.as_ref().map_or(0.0, |o| laid(p, o, w::font(11.0), GREY).size().x);
        (g.size().x.max(old) + if old > 0.0 { 20.0 } else { 26.0 }).ceil()
    });
    let left = text.as_ref().map_or(if tag { 32.0 } else { 0.0 }, |g| (g.size().x + 14.0).ceil());
    let frame = Rect::from_min_max(corner - vec2(button + mid + left + 4.0, 36.0), corner);
    p.rect_filled(frame, ROUND, Color32::BLACK);
    let inner = frame.shrink(2.0);
    if tag {
        sale_tag(p, inner.with_max_x(inner.left() + left), 22.0, OFFER, OFFER_TEXT);
    }
    if let Some(text) = text {
        let block = inner.with_max_x(inner.left() + left);
        if alone {
            p.vline(block.right() - 0.5, block.y_range(), Stroke::new(1.0, hex(0x626366)));
        } else {
            p.rect_filled(block, SQUARE, OFFER);
        }
        let both = bundle > 0 && !alone;
        if both {
            old_price(p, pos2(block.right() - 6.0, block.top() + 7.5), &format!("-{bundle}%"), 11.0, w::mix(OFFER, OFFER_TEXT, 0.5));
        }
        s::galley(p, block.center() + vec2(0.0, if both { 5.0 } else { 0.0 }), Align::Center, text, ink);
    }
    if let Some(new) = new {
        let right = inner.right() - button - 8.0;
        match old {
            Some(old) => {
                old_price(p, pos2(right, inner.center().y - 7.5), &old, 11.0, OLD_PRICE);
                s::galley(p, pos2(right, inner.center().y + 5.5), Align::Max, new, Color32::WHITE);
            }
            None => {
                s::galley(p, pos2(inner.left() + left + mid / 2.0, inner.center().y), Align::Center, new, Color32::WHITE);
            }
        }
    }
    let beside = beside(frame.left_bottom() - vec2(4.0, 0.0));
    (button_at(ui, id, inner.with_min_x(inner.right() - button), label, look), beside)
}

// ---------- cards ----------

/// What the account has to do with a game. It shows on its picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    None,
    Wished,
    Owned,
}

impl Mark {
    fn glyph(self) -> Option<(Glyph, &'static str)> {
        match self {
            Mark::None => None,
            Mark::Wished => Some((glyphs::STAR, t!("On Wishlist|store"))),
            Mark::Owned => Some((glyphs::LINES, t!("In library|store"))),
        }
    }
}

/// The mark in words on a card: a blue strip 18 high, 5 points under its top.
/// A card narrower than 250 has only the glyph.
pub fn mark_strip(ui: &Ui, card: Rect, mark: Mark) {
    let Some((glyph, words)) = mark.glyph() else { return };
    let p = ui.painter();
    let at = card.min + vec2(0.0, 5.0);
    let blue = if mark == Mark::Owned { hex(0x4f95bd) } else { hex(0x03628b) };
    let ink = if mark == Mark::Owned { hex(0x111111) } else { Color32::WHITE };
    let text = (card.width() >= 250.0).then(|| laid(p, &words.to_uppercase(), w::font(11.0), ink));
    let width = text.as_ref().map_or(18.0, |g| g.size().x + 25.0);
    let strip = Rect::from_min_size(at, vec2(width.round(), 18.0));
    p.rect_filled(strip, SQUARE, blue);
    glyphs::paint(ui, Rect::from_center_size(strip.left_center() + vec2(9.0, 0.0), Vec2::splat(11.0)), glyph, ink);
    if let Some(text) = text {
        s::galley(p, strip.left_center() + vec2(19.0, 0.0), Align::Min, text, ink);
    }
}

/// The mark on the small picture of a row: a square of 18, 12 points down.
pub fn mark_square(ui: &Ui, picture: Rect, mark: Mark) {
    let Some((glyph, _)) = mark.glyph() else { return };
    let square = Rect::from_min_size(picture.min + vec2(0.0, 12.0), Vec2::splat(18.0));
    ui.painter().rect_filled(square, SQUARE, if mark == Mark::Owned { hex(0x4f95bd) } else { hex(0xd3deea) });
    glyphs::paint(ui, square.shrink(3.5), glyph, hex(0x111111));
}

/// The height of a [`card`]: its picture and the price under it.
pub fn card_height(width: f32) -> f32 {
    picture_height(width) + 28.0
}

pub fn picture_height(width: f32) -> f32 {
    (width * 353.0 / 616.0).round()
}

/// A game on the front page: its wide picture and, under the right corner, the price.
pub fn card(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, name: &str, pictures: &[&str], price: &Price, mark: Mark) -> (Response, Rect) {
    let resp = spot(ui, id, rect, name);
    let picture = rect.with_max_y(rect.top() + picture_height(rect.width()));
    if !ui.is_rect_visible(rect) {
        return (resp, picture);
    }
    pictured(ui, &resp, picture, name, pictures, mark);
    if mark != Mark::Owned {
        price_bar(ui.painter(), picture.right_bottom(), price);
    }
    (resp, picture)
}

/// The picture of a card with its mark, lit under the pointer.
pub fn pictured(ui: &Ui, resp: &Response, picture: Rect, name: &str, pictures: &[&str], mark: Mark) {
    if !w::paint_cover_first(ui, picture, pictures, SQUARE) {
        ui.painter().rect_filled(picture, SQUARE, hex(0x0f1a26));
        let text = cut(ui.painter(), name, w::font(13.0), GREY, picture.width() - 20.0);
        s::galley(ui.painter(), picture.center(), Align::Center, text, GREY);
    }
    let k = over(ui, resp);
    if k > 0.0 {
        ui.painter().rect_filled(picture, SQUARE, Color32::from_white_alpha((18.0 * k) as u8));
    }
    mark_strip(ui, picture, mark);
}

/// A heading of the front page with an optional light button at its right.
/// True when the button was clicked. It is 48 high, its text 24 over its end.
pub fn heading(ui: &mut Ui, title: &str, action: Option<&str>) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let y = rect.bottom() - 24.0;
    let mut clicked = false;
    let mut right = rect.right();
    if let Some(label) = action {
        let wide = button_width(ui, label, Look::Light);
        let at = Rect::from_min_size(pos2(rect.right() - wide, y - 11.0), vec2(wide, 22.0));
        clicked = button_at(ui, ("heading", title), at, label, Look::Light).clicked();
        right = at.left() - 16.0;
    }
    let text = cut(ui.painter(), title, bold(20.0), Color32::WHITE, right - rect.left());
    s::galley(ui.painter(), pos2(rect.left(), y), Align::Min, text, Color32::WHITE);
    clicked
}

/// An arrow beside a row of cards, 24 x 48 around `center`. True when clicked.
pub fn arrow(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, center: Pos2, forward: bool) -> bool {
    let rect = Rect::from_center_size(center, vec2(34.0, 76.0));
    let resp = spot(ui, (id, forward), rect, if forward { t!("Next") } else { t!("Previous") });
    let color = w::mix(hex(0xb8bcbf), Color32::WHITE, over(ui, &resp));
    let x = |v: f32| center.x + if forward { v } else { -v };
    let y = |v: f32| center.y + v;
    // Two bands that meet at the tip.
    for side in [-1.0, 1.0] {
        let band = vec![pos2(x(12.0), y(0.0)), pos2(x(-11.0), y(23.0 * side)), pos2(x(-11.0), y(9.0 * side)), pos2(x(-0.5), y(0.0))];
        ui.painter().add(Shape::convex_polygon(band, color, Stroke::NONE));
    }
    resp.clicked()
}

/// The pages of a row of cards as dots 15 x 8, around `center`. Returns the one that was clicked.
pub fn dots(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug + Copy, center: Pos2, count: usize, current: usize) -> Option<usize> {
    let left = center.x - (19.0 * count as f32 - 4.0) / 2.0;
    let mut picked = None;
    for i in 0..count {
        let rect = Rect::from_min_size(pos2((left + 19.0 * i as f32).round(), center.y - 4.0), vec2(15.0, 8.0));
        let resp = spot(ui, (id, i), rect.expand2(vec2(2.0, 5.0)), &t!("Page {page} of {pages}", page = i + 1, pages = count));
        let alpha = if i == current { 255 } else { 51 + (80.0 * over(ui, &resp)) as u8 };
        ui.painter().rect_filled(rect, CornerRadius::same(4), Color32::from_white_alpha(alpha));
        if resp.clicked() {
            picked = Some(i);
        }
    }
    picked
}

// ---------- small things ----------

/// A tag: blue on a blue veil, 19 high (22 in the bar of the store).
pub fn tag(ui: &mut Ui, name: &str, size: f32, pad: f32, height: f32) -> Response {
    let text = laid(ui.painter(), name, w::font(size), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2((text.size().x + 2.0 * pad).round(), height), Sense::click());
    let k = over(ui, &resp);
    ui.painter().rect_filled(rect, ROUND, w::mix(hex(0x21394a), LINK, k));
    s::galley(ui.painter(), rect.center(), Align::Center, text, w::mix(LINK, Color32::WHITE, k));
    named(ui, resp, Role::Button, name)
}

/// The systems a game runs on, 16 points each. Returns where they end.
pub fn platforms(ui: &Ui, at: Pos2, (windows, mac, linux): (bool, bool, bool), size: f32, color: Color32) -> f32 {
    let p = ui.painter();
    let mut x = at.x;
    if windows {
        let half = (size / 2.0 - 0.5).floor();
        for (i, j) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let min = pos2(x + i * (half + 1.0), at.y - half - 0.5 + j * (half + 1.0));
            p.rect_filled(Rect::from_min_size(min, Vec2::splat(half)), SQUARE, color);
        }
        x += size + 4.0;
    }
    for (on, icon) in [(mac, ui::icons::APPLE), (linux, ui::icons::LINUX)] {
        if on {
            p.text(pos2(x + size / 2.0, at.y), Align2::CENTER_CENTER, icon, w::font(size + 1.0), color);
            x += size + 4.0;
        }
    }
    x
}

/// The round-up of a game's reviews as a square of 16: a thumb on blue, a line
/// on brown for mixed ones, a thumb down on red.
pub fn verdict(ui: &Ui, rect: Rect, percent: u32) {
    let (ground, ink) = match percent {
        70.. => (hex(0x2b5066), hex(0x66c0f4)),
        40..70 => (hex(0x756448), hex(0xd6b27a)),
        _ => (hex(0x5c2f2a), hex(0xc35c2c)),
    };
    ui.painter().rect_filled(rect, SQUARE, ground);
    let inner = rect.shrink(rect.width() * 0.14);
    match percent {
        70.. => glyphs::paint(ui, inner, glyphs::THUMB, ink),
        40..70 => {
            ui.painter().hline(inner.shrink(1.0).x_range(), rect.center().y, Stroke::new(1.5, ink));
        }
        _ => glyphs::paint(ui, inner, glyphs::THUMB_DOWN, ink),
    }
}

/// A box to tick in a column of filters, 30 high over the whole width. A
/// ticked one is a blue band. `count` stands behind the label in italics.
pub fn filter_row(ui: &mut Ui, label: &str, count: Option<u64>, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), on, label));
    let p = ui.painter();
    let y = rect.center().y - 1.0;
    if on {
        w::gradient(p, rect.shrink2(vec2(4.0, 0.0)), hex(0x62b9ea), hex(0x3d7596), true);
    }
    let mark = Rect::from_center_size(pos2(rect.left() + 21.0, y), Vec2::splat(14.0));
    if on {
        p.rect_filled(mark, SQUARE, Color32::WHITE);
        tick(p, mark.shrink(3.0), 2.0, hex(0x3d7596));
    } else {
        p.rect_stroke(mark, SQUARE, Stroke::new(1.0, hex(0x858c94)), StrokeKind::Inside);
    }
    let color = if on || resp.hovered() { Color32::WHITE } else { LABEL };
    let end = s::galley(p, pos2(rect.left() + 41.0, y), Align::Min, cut(p, label, w::font(13.0), color, rect.width() - 90.0), color).right();
    if let Some(n) = count {
        let mut job = egui::text::LayoutJob::default();
        let grey = if on { hex(0xd5e4ee) } else { hex(0x8d949c) };
        job.append(&n.to_string(), 0.0, egui::TextFormat { italics: true, ..egui::TextFormat::simple(w::font(13.0), grey) });
        s::galley(p, pos2(end + 3.0, y), Align::Min, p.layout_job(job), grey);
    }
    s::focus(ui, &resp, mark, SQUARE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A tick inside `rect`.
pub fn tick(p: &Painter, rect: Rect, width: f32, color: Color32) {
    let at = |x: f32, y: f32| rect.lerp_inside(vec2(x, y));
    p.add(Shape::line(vec![at(0.0, 0.5), at(0.35, 0.95), at(1.0, 0.05)], Stroke::new(width, color)));
}

/// A block of the column of filters: a title 25 high, 26 over its content in a thin
/// frame. A click on the title folds the block.
pub fn filter_block(ui: &mut Ui, title: &str, open: bool, add: impl FnOnce(&mut Ui)) {
    let id = ui.scope_id().with(("steam-filter", title));
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(open);
    let (head, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if open { 26.0 } else { 25.0 }), Sense::click());
    ui.painter().rect_filled(head, SQUARE, hex(0x323e4c));
    let color = w::mix(hex(0xb4c1cc), Color32::WHITE, over(ui, &resp));
    s::line(ui.painter(), pos2(head.left() + 6.0, head.top() + 13.0), Align::Min, title, w::font(12.0), color);
    if named(ui, resp, Role::Button, title).clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    if open {
        let top = ui.cursor().top();
        ui.add_space(4.0);
        add(ui);
        ui.add_space(5.0);
        let frame = Rect::from_min_max(pos2(head.left(), top), pos2(head.right(), ui.cursor().top()));
        ui.painter().rect_stroke(frame, SQUARE, Stroke::new(1.0, hex(0x303c4b)), StrokeKind::Inside);
    }
    ui.add_space(16.0);
}

/// A field of these pages: `height` high, blue, with a dark edge.
pub fn field(ui: &mut Ui, id: Id, value: &mut String, hint: &str, size: Vec2) -> Response {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, ROUND, hex(0x010203));
    ui.painter().rect_filled(rect.shrink(1.0), ROUND, TINT);
    entry(ui, id, rect.shrink2(vec2(6.0, 1.0)), value, (hint, HINT))
}

/// The words in an empty field.
pub const HINT: Color32 = hex(0x979fa4);

/// Only the text of a field, over a ground that the caller has painted.
/// `hint`: the words that stand in it while it is empty, and their color.
pub fn entry(ui: &mut Ui, id: Id, rect: Rect, value: &mut String, hint: (&str, Color32)) -> Response {
    use w::EditMenu;
    let size = 13.0;
    let words = egui::RichText::new(hint.0).font(w::font(size)).italics();
    let edit = egui::TextEdit::singleline(value).id(id).hint_text(words).font(w::font(size)).text_color(Color32::WHITE);
    let edit = edit.frame(egui::Frame::NONE).margin(egui::Margin::ZERO).align(Align2::LEFT_CENTER).desired_width(rect.width());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    // Without this the field is at least as high as a button and hangs down.
    child.spacing_mut().interact_size.y = 0.0;
    // egui paints a hint in this color, whatever its text says.
    child.visuals_mut().weak_text_color = Some(hint.1);
    child.put(rect, edit).with_edit_menu()
}

/// Titles of the parts of a page, with a thin line under them that fades out.
/// 34 high. `action` is a button with an outline at the right.
pub fn section(ui: &mut Ui, title: &str, action: Option<&str>) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let p = ui.painter();
    s::line(p, pos2(rect.left(), rect.top() + 11.0), Align::Min, title, w::font(14.0), Color32::WHITE);
    let line = Rect::from_min_size(pos2(rect.left(), rect.top() + 23.0), vec2(rect.width(), 1.0));
    w::gradient(p, line, hex(0x3a6e8b), GROUND, true);
    action.is_some_and(|label| {
        let wide = button_width(ui, label, Look::Line);
        let at = Rect::from_min_size(pos2(rect.right() - wide, rect.top()), vec2(wide, 22.0));
        button_at(ui, ("section", title), at, label, Look::Line).clicked()
    })
}

/// Tabs of a community page as words 18 apart, the current one white with a
/// blue bar under it. Returns the one that was clicked.
pub fn word_tabs<T: PartialEq + Copy>(ui: &mut Ui, current: T, tabs: &[(T, String)]) -> Option<T> {
    let mut picked = None;
    // The row is as high as the words, not as a button.
    let button = std::mem::take(&mut ui.spacing_mut().interact_size.y);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(18.0, 4.0);
        for (value, label) in tabs {
            let on = *value == current;
            let text = laid(ui.painter(), label, w::font_medium(14.0), Color32::PLACEHOLDER);
            let (rect, resp) = ui.allocate_exact_size(vec2(text.size().x, 24.0), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, label));
            let color = if on { Color32::WHITE } else { w::mix(hex(0xbfcbd6), Color32::WHITE, over(ui, &resp)) };
            s::galley(ui.painter(), pos2(rect.left(), rect.top() + 11.0), Align::Min, text, color);
            if on {
                ui.painter().rect_filled(rect.with_min_y(rect.bottom() - 3.0), SQUARE, s::BLUE);
            }
            s::focus(ui, &resp, rect, ROUND);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                picked = Some(*value);
            }
        }
    });
    ui.spacing_mut().interact_size.y = button;
    picked
}

/// The links at the end of a store page or a profile, 282 high, on `fill`.
/// Steam's logos and notice, which stand before them, are Valve's and stay out.
pub fn footer(ui: &mut Ui, fill: Option<Color32>) {
    const STORE: &str = "https://store.steampowered.com";
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 282.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, SQUARE, fill);
    }
    let web = |path: &str| format!("{STORE}/{path}");
    let columns: [(&str, f32, Vec<(&str, String)>); 4] = [
        (
            t!("Steam|footer"),
            338.0,
            vec![
                (t!("About Steam"), web("about/")),
                (t!("Subscriber Agreement|footer"), web("subscriber_agreement/")),
                (t!("Steamworks|footer"), "https://partner.steamgames.com/".into()),
                (t!("Steam Distribution"), "https://partner.steamgames.com/steamdirect".into()),
                (t!("Gift Cards"), web("digitalgiftcards/")),
            ],
        ),
        (
            t!("Valve|footer"),
            582.0,
            vec![
                (t!("About Valve"), "https://www.valvesoftware.com/about".into()),
                // It leads to Valve's front page, which has the list of open jobs.
                (t!("Jobs|footer"), "https://www.valvesoftware.com/jobs".into()),
                (t!("Hardware|store"), web("hardware")),
                (t!("Recycling|footer"), web("hardware_recycling/")),
            ],
        ),
        (
            t!("Legal|footer"),
            756.0,
            vec![
                (t!("Privacy Policy|footer"), web("privacy_agreement/")),
                (t!("Accessibility|footer"), "https://help.steampowered.com/faqs/view/10BB-D27A-6378-4436".into()),
                (t!("Legal|store"), web("legal/")),
                (t!("Cookies|footer"), web("account/cookiepreferences/")),
                (t!("Refunds"), web("steam_refunds/")),
            ],
        ),
        (
            t!("More|store"),
            978.0,
            vec![(t!("Get Steam"), web("about/")), (t!("Get the mobile apps"), web("mobile")), (t!("Steam Support|footer"), "https://help.steampowered.com/".into()), (t!("My account"), web("account/"))],
        ),
    ];
    let wide = rect.width().min(1200.0);
    let left = rect.center().x - wide / 2.0;
    for (title, x, links) in columns {
        let x = left + x * wide / 1200.0;
        s::galley(ui.painter(), pos2(x, rect.top() + 48.5), Align::Min, laid(ui.painter(), &title.to_uppercase(), bold(13.0), hex(0xb8bcbf)), hex(0xb8bcbf));
        for (i, (label, url)) in links.iter().enumerate() {
            if link_at(ui, ("footer", title, i), pos2(x, rect.top() + 81.5 + 33.0 * i as f32), label, w::font(13.0), GREY).clicked() {
                crate::links::open_link(url);
            }
        }
    }
}

/// The light behind the head of a list, brightest in the middle. `fade`: it
/// goes out towards the bottom instead of ending there.
pub fn glow(p: &Painter, rect: Rect, fade: bool) {
    let far = rect.width() * 0.44;
    let mesh = s::shaded(rect, 32, 1, 0.0, |at| {
        let x = ((at.x - rect.center().x).abs() / far).min(1.0);
        let y = if fade { (rect.bottom() - at.y) / rect.height() } else { 1.0 };
        hex(0x223e5b).gamma_multiply((1.0 - x.powi(4)) * y)
    });
    p.add(mesh);
}

/// The light behind the community pages: blue at the top, the ground further down.
pub fn ground(ui: &Ui) {
    let from = ui.cursor().min;
    let rect = Rect::from_min_size(from, vec2(ui.available_width(), 1240.0));
    let mesh = s::shaded(rect, 8, 8, 0.0, |p| {
        let (x, y) = ((p.x - rect.left()) / rect.width(), (p.y - rect.top()) / rect.height());
        let top = w::mix(hex(0x183e55), hex(0x223752), (x * 1.6).min(1.0));
        let middle = w::mix(hex(0x1c3750), hex(0x25344f), x);
        if y < 0.55 { w::mix(top, middle, y / 0.55) } else { w::mix(middle, GROUND, (y - 0.55) / 0.45) }
    });
    ui.painter().add(mesh);
}

/// The end of a page that began at `top`: `least` points, or as many as it takes
/// for the page to need its scroll bar. Without one its middle would lie elsewhere.
pub fn end(ui: &mut Ui, top: f32, least: f32) {
    let short = ui.clip_rect().height() + 1.0 - (ui.cursor().top() - top);
    ui.add_space(short.max(least));
}

/// For the tests of these pages: the rectangles that `add` paints in a frame
/// of the Steam theme, on a page of the width of Steam's.
#[cfg(test)]
pub(crate) fn painted(mut add: impl FnMut(&mut Ui)) -> Vec<(Rect, Color32)> {
    let ctx = egui::Context::default();
    ui::install_fonts(&ctx);
    Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&ctx);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1252.0, 900.0));
    // egui only measures an area in the first frame it is there, then it comes in slowly.
    let mut frame = |time: f64| {
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(time), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, &mut add);
        });
        out.textures_delta.clear();
        out
    };
    frame(0.0);
    frame(1.0);
    let out = frame(2.0);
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

#[cfg(test)]
mod tests {
    use super::*;
    use super::painted as frame;
    use ui::WidgetStyle;

    fn steam() -> Theme {
        Theme { widget_style: WidgetStyle::Steam, ..Theme::nevko() }
    }

    fn sale() -> Price {
        Price { initial: Some(2899), final_: Some(1449), discount: 50, currency: "EUR".into(), ..Default::default() }
    }

    #[test]
    fn only_the_steam_theme_gets_the_palette_of_the_web_pages() {
        let other = Theme::nevko();
        assert_eq!(theme(&other).bg, other.bg);
        assert_eq!(theme(&steam()).bg, GROUND);
        assert_eq!(theme(&steam()).surface, ROW);
    }

    #[test]
    fn a_card_has_its_price_in_a_bar_of_28_under_the_right_corner() {
        let rect = Rect::from_min_size(pos2(51.0, 100.0), vec2(279.0, card_height(279.0)));
        assert_eq!(rect.height(), 188.0);
        let found = frame(|ui| {
            card(ui, "game", rect, "Game", &[], &sale(), Mark::None);
        });
        let black = found.iter().find(|f| f.1 == Color32::BLACK).expect("the price").0;
        assert_eq!((black.right(), black.top(), black.height()), (330.0, 260.0, 28.0));
        let green = found.iter().find(|f| f.1 == hex(0xa1cd44)).expect("the discount").0;
        assert_eq!((green.right(), green.height()), (black.left(), 28.0));
        // Where the percentage is hidden: a tag on darker green, 26 wide.
        let found = frame(|ui| {
            card(ui, "game", rect, "Game", &[], &Price { lowest: Some("9,99€".into()), ..sale() }, Mark::None);
        });
        assert_eq!(found.iter().find(|f| f.1 == OFFER).expect("the tag").0.size(), vec2(26.0, 28.0));
        // A game that you own shows no price.
        let found = frame(|ui| {
            card(ui, "game", rect, "Game", &[], &sale(), Mark::Owned);
        });
        assert!(found.iter().all(|f| f.1 != Color32::BLACK));
    }

    #[test]
    fn thousands_stand_apart() {
        assert_eq!([7, 4688, 1234567].map(|n| grouped(n, '.')), ["7", "4.688", "1.234.567"]);
    }

    #[test]
    fn a_purchase_box_ends_where_it_is_told() {
        let found = frame(|ui| {
            purchase(ui, "buy", pos2(796.0, 300.0), Some(&sale()), "Add to Cart", Look::Buy);
        });
        let black = found.iter().find(|f| f.1 == Color32::BLACK).expect("the frame").0;
        assert_eq!((black.right_bottom(), black.height()), (pos2(796.0, 300.0), 36.0));
        assert_eq!(found.iter().find(|f| f.1 == OFFER).expect("the discount").0.height(), 32.0);
        // Without a sale the discount of a bundle stands on black.
        let found = frame(|ui| {
            let corner = purchase_beside(ui, "buy", pos2(796.0, 300.0), Some(&sale()), 50, "Add to Cart", Look::Buy, |corner| corner).1;
            assert_eq!(corner, black.left_bottom() - vec2(4.0, 0.0));
        });
        assert!(found.iter().all(|f| f.1 != OFFER));
        // Where the percentage is hidden a tag stands on the green, 32 wide.
        let found = frame(|ui| {
            purchase(ui, "buy", pos2(796.0, 300.0), Some(&Price { lowest: Some("9,99€".into()), ..sale() }), "Add to Cart", Look::Buy);
        });
        assert_eq!(found.iter().find(|f| f.1 == OFFER).expect("the tag").0.size(), vec2(32.0, 32.0));
    }

    #[test]
    fn a_hidden_percentage_is_nowhere_on_a_card() {
        let price = Price { lowest: Some("9,99€".into()), ..sale() };
        let texts = |price: &Price| -> Vec<String> {
            let mut texts = Vec::new();
            let egui = egui::Context::default();
            steam().apply(&egui);
            let mut out = egui.run_ui(Default::default(), |ui| {
                price_bar(ui.painter(), pos2(300.0, 10.0), price);
                price_stack(ui.painter(), pos2(300.0, 100.0), price);
                price_line(ui.painter(), pos2(20.0, 200.0), price);
            });
            out.textures_delta.clear();
            for s in out.shapes {
                if let egui::Shape::Text(t) = s.shape {
                    texts.push(t.galley.text().to_owned());
                }
            }
            texts
        };
        assert_eq!(texts(&sale()).iter().filter(|t| *t == "-50%").count(), 3);
        assert_eq!(texts(&price), ["14,49€"; 3]);
    }

    #[test]
    fn the_last_day_of_a_sale_has_a_year_only_when_it_is_far() {
        // 4 January 2027, seen from 27 December 2026.
        let (end, now) = (1_799_085_600, 1_798_340_000);
        assert_eq!(day_after(end, now), "January 4");
        assert_eq!(day_after(end + 370 * 86_400, now), "9 Jan 2028");
    }

    #[test]
    fn a_button_keeps_focus_and_clicks_while_the_page_moves() {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        steam().apply(&ctx);
        let mut time = 0.0;
        // The button starts `down` points from the top, as on a page that is scrolled.
        let mut frame = |down: f32, label: &str, events: Vec<egui::Event>| {
            time += 0.02;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))), time: Some(time), events, ..Default::default() };
            let mut got = None;
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                    ui.add_space(down);
                    got = Some(button(ui, label, Look::Tint));
                });
            });
            out.textures_delta.clear();
            got.unwrap()
        };
        let press = |pressed| egui::Event::PointerButton { pos: pos2(20.0, 100.0), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(90.0, "Follow", vec![egui::Event::PointerMoved(pos2(20.0, 100.0))]).request_focus();
        assert!(frame(60.0, "Follow", vec![]).has_focus());
        assert!(frame(60.0, "Following", vec![]).has_focus());
        // Pressed, moved by the end of a smooth scroll, released.
        frame(90.0, "Follow", vec![]);
        frame(88.0, "Follow", vec![press(true)]);
        frame(86.0, "Follow", vec![]);
        assert!(frame(85.0, "Follow", vec![press(false)]).clicked());
    }
}
