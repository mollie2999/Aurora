//! What the community pages share besides `web_style`: the black panels at the
//! right, the line of page numbers, the search box in its blue frame, stars,
//! the buttons under a shared file and the way back at the top.
//!
//! Places and colors were read off the public pages at the width they have in
//! the Steam client, 1252 points.

use super::glyphs::{self, Glyph};
use super::web_style as web;
use egui::{Align, Color32, CornerRadius, Id, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};
use i18n::t;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// Between the main column and the panels, and how wide those are.
const GAP: f32 = 13.0;
pub const SIDE: f32 = 295.0;
/// Text that stands back, and the green of stars.
/// The words beside the numbers of the pages, and the current one.
pub const QUIET: (Color32, Color32) = (hex(0x56707f), hex(0x56707f));
pub const FAINT: Color32 = hex(0x61686d);
pub const STARS: Color32 = hex(0x9ad43f);
/// Titles inside a text that somebody wrote.
pub const TITLE: Color32 = hex(0x5aa9d6);
/// The titles of these pages.
pub const HEAD: Color32 = hex(0x66c0f4);

/// The blue rows of a list, `k` lit.
pub fn row_fill(k: f32) -> Color32 {
    w::mix(hex(0x5485b7), hex(0x8fc0ee), 0.4 * k).gamma_multiply(0.4)
}

/// Light at the top of a page or of a part of it: brightest in the middle, gone
/// at the sides and at the end.
pub fn light(p: &Painter, rect: Rect, color: Color32) {
    let far = rect.width() / 2.0;
    p.add(s::shaded(rect, 24, 6, 0.0, |at| {
        let x = ((at.x - rect.center().x).abs() / far).min(1.0);
        color.gamma_multiply((1.0 - x.powi(4)) * (rect.bottom() - at.y) / rect.height())
    }));
}

/// The light that every page of a hub has under its tabs.
pub fn page_light(ui: &Ui) {
    let from = ui.cursor().min;
    light(ui.painter(), Rect::from_min_size(from, vec2(ui.available_width(), 239.0)), hex(0x243448));
}

/// The start of a part of a page: a thin line and light under it.
pub fn part_light(ui: &Ui, top: f32) {
    let all = Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(ui.available_width(), 220.0));
    light(ui.painter(), all, hex(0x21384c));
    ui.painter().hline(all.x_range(), top + 0.5, Stroke::new(1.0, hex(0x35465e)));
}

/// The main column beside the panels. Both get a ui of their own.
pub fn columns<C>(ui: &mut Ui, cx: &mut C, main: impl FnOnce(&mut Ui, &mut C), side: impl FnOnce(&mut Ui, &mut C)) {
    let all = ui.available_rect_before_wrap();
    let edge = all.right() - SIDE;
    let mut bottom = all.top();
    let place = |from: f32, to: f32| egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(from, all.top()), pos2(to, f32::INFINITY))).layout(egui::Layout::top_down(Align::Min));
    let mut left = ui.new_child(place(all.left(), edge - GAP));
    left.spacing_mut().item_spacing = Vec2::ZERO;
    main(&mut left, cx);
    bottom = bottom.max(left.min_rect().bottom());
    let mut right = ui.new_child(place(edge, all.right()));
    right.spacing_mut().item_spacing = Vec2::ZERO;
    side(&mut right, cx);
    bottom = bottom.max(right.min_rect().bottom());
    ui.allocate_rect(Rect::from_min_max(all.min, pos2(all.right(), bottom)), Sense::hover());
}

/// A black panel, darker towards the right, with 10 points after it.
pub fn panel<R>(ui: &mut Ui, pad: egui::Margin, add: impl FnOnce(&mut Ui) -> R) -> R {
    let under = ui.painter().add(Shape::Noop);
    let out = egui::Frame::NONE.inner_margin(pad).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let rect = out.response.rect;
    ui.painter().set(under, s::shaded(rect, 1, 1, 0.0, |at| Color32::from_black_alpha(if at.x < rect.center().x { 51 } else { 128 })));
    ui.add_space(10.0);
    out.inner
}

/// The title of a panel, 21 high.
pub fn panel_title(ui: &mut Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
    s::line(ui.painter(), pos2(rect.left(), rect.top() + 9.0), Align::Min, &title.to_uppercase(), w::font(11.0), web::GREY);
}

/// The line that parts a panel, over its whole width.
pub fn panel_line(ui: &mut Ui, pad: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0), Sense::hover());
    let x = rect.left() - pad..=rect.right() + pad;
    ui.painter().hline(x.clone(), rect.top() + 0.5, Stroke::new(1.0, Color32::BLACK));
    ui.painter().hline(x, rect.top() + 1.5, Stroke::new(1.0, hex(0x17212e)));
}

/// An entry of a list in a panel, 37 high: the current one is a blue arrow that
/// reaches out of the panel at its left. `count` stands at the right.
pub fn option(ui: &mut Ui, label: &str, count: Option<&str>, on: bool, out: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, on, label));
    let p = ui.painter();
    if on {
        let body = Rect::from_min_max(pos2(rect.left() - out + 6.0, rect.top()), rect.max);
        let (from, to) = (Color32::from_rgba_unmultiplied(16, 106, 158, 89), Color32::from_rgba_unmultiplied(0, 92, 138, 89));
        w::gradient(p, body, from, to, false);
        p.add(Shape::convex_polygon(vec![body.left_top(), body.left_bottom(), pos2(body.left() - 18.0, body.center().y)], w::mix(from, to, 0.5), Stroke::NONE));
    }
    let color = w::mix(hex(0xebebeb), web::LINK, if on { 0.0 } else { web::over(ui, &resp) });
    let mut room = rect.width();
    if let Some(count) = count {
        room = s::line(p, pos2(rect.right() - 6.0, rect.center().y + 1.0), Align::Max, count, w::font(14.0), if on { Color32::WHITE } else { hex(0xc6c6c6) }).left() - rect.left() - 10.0;
    }
    s::galley(p, rect.left_center() + vec2(0.0, 1.0), Align::Min, web::cut(p, label, w::font(14.0), color, room), color);
    s::focus(ui, &resp, rect, CornerRadius::ZERO);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A box to tick in a panel, 24 high. True when it was clicked.
pub fn tick_row(ui: &mut Ui, label: &str, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, label));
    let p = ui.painter();
    let mark = Rect::from_center_size(pos2(rect.left() + 10.5, rect.center().y), Vec2::splat(13.0));
    p.rect_filled(mark, CornerRadius::same(2), hex(0x1d1d1d));
    p.rect_stroke(mark, CornerRadius::same(2), Stroke::new(1.0, hex(0x777777)), StrokeKind::Inside);
    if on {
        web::tick(p, mark.shrink(3.0), 2.0, web::LINK);
    }
    let color = w::mix(Color32::WHITE, web::LINK, if on { 1.0 } else { web::over(ui, &resp) });
    s::galley(p, pos2(rect.left() + 24.0, rect.center().y), Align::Min, web::cut(p, label, w::font(13.0), color, rect.width() - 30.0), color);
    s::focus(ui, &resp, rect, CornerRadius::ZERO);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A field in the blue frame of these pages, 46 high with what is around it.
/// True when the words are to be searched for: Enter, or a click on the glass.
pub fn search_box(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug + Copy, value: &mut String, hint: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    search_box_at(ui, id, rect, value, hint)
}

pub fn search_box_at(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug + Copy, rect: Rect, value: &mut String, hint: &str) -> bool {
    let frame = rect.shrink(1.0);
    w::gradient_rounded(ui.painter(), frame, hex(0x225069), hex(0x084c71), false, CornerRadius::same(3));
    let dark = frame.shrink(7.0);
    ui.painter().rect_filled(dark, CornerRadius::ZERO, Color32::BLACK);
    w::gradient(ui.painter(), dark.shrink(1.0), hex(0x141a22), hex(0x1c232c), false);
    let glass = Rect::from_min_max(pos2(dark.right() - 30.0, dark.top() + 1.0), dark.max - vec2(1.0, 1.0));
    let resp = web::spot(ui, ("search", id), glass, t!("Search"));
    let k = web::over(ui, &resp);
    w::gradient(ui.painter(), glass, w::mix(hex(0x2b7ba6), web::LINK, 0.4 * k), w::mix(hex(0x185272), web::LINK, 0.4 * k), false);
    glyphs::paint(ui, Rect::from_center_size(glass.center(), Vec2::splat(17.0)), glyphs::SEARCH, hex(0xd6d7d8));
    let edit = web::entry(ui, Id::unique(("steam-web-search", id)), dark.shrink2(vec2(5.0, 1.0)).with_max_x(glass.left() - 6.0), value, (hint, hex(0x6c6c69)));
    resp.clicked() || edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// What the numbers under a list say: the first page, those around the
/// current one and the last, with `None` where some are left out.
fn page_numbers(page: u32, pages: u32) -> Vec<Option<u32>> {
    let (from, to) = match page {
        ..=4 => (1, 6),
        _ if page + 4 > pages => (pages.saturating_sub(5), pages),
        _ => (page - 2, page + 2),
    };
    let mut out = Vec::new();
    if from > 1 {
        out.push(Some(1));
        out.extend((from > 2).then_some(None));
    }
    out.extend((from.max(1)..=to.min(pages)).map(Some));
    if to < pages {
        out.extend((to + 1 < pages).then_some(None));
        out.push(Some(pages));
    }
    // One number that is left out takes no less room than its dots.
    for i in 1..out.len().saturating_sub(1) {
        if let (Some(a), None, Some(b)) = (out[i - 1], out[i], out[i + 1])
            && b == a + 2
        {
            out[i] = Some(a + 1);
        }
    }
    out
}

/// "Showing 1 to 15 of 270" and the pages, 20 high around `y` between `left`
/// and `right`. Returns the page that was clicked.
pub fn pages_at(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug + Copy, x: std::ops::RangeInclusive<f32>, y: f32, (words, current): (Color32, Color32), text: &str, page: u32, pages: u32) -> Option<u32> {
    let p = ui.painter().clone();
    let mut to = None;
    let mut right = *x.end();
    if pages > 1 {
        let arrow = |right: f32, forward: bool| {
            let rect = Rect::from_min_size(pos2(right - 40.5, y - 10.0), vec2(40.5, 20.0));
            let on = if forward { page < pages } else { page > 1 };
            let resp = on.then(|| web::spot(ui, (id, "step", forward), rect, if forward { t!("Next") } else { t!("Previous") }));
            let k = resp.as_ref().map_or(0.0, |r| web::over(ui, r));
            let faded = if on { 1.0 } else { 0.2 };
            p.rect_filled(rect, CornerRadius::same(3), Color32::from_white_alpha(((32.0 + 40.0 * k) * faded) as u8));
            s::line(&p, rect.center(), Align::Center, if forward { ">" } else { "<" }, w::font(14.0), Color32::WHITE.gamma_multiply(faded));
            resp.is_some_and(|r| r.clicked())
        };
        if arrow(right, true) {
            to = Some(page + 1);
        }
        right -= 40.5 + 16.0;
        for n in page_numbers(page, pages).into_iter().rev() {
            let label = n.map_or("...".to_owned(), |n| n.to_string());
            let on = n == Some(page) || n.is_none();
            let text = p.layout_no_wrap(label.clone(), w::font(14.0), Color32::PLACEHOLDER);
            let rect = Rect::from_min_max(pos2(right - text.size().x, y - 10.0), pos2(right, y + 10.0));
            let resp = (!on).then(|| web::spot(ui, (id, "page", n), rect, &label));
            let color = if n.is_none() { words } else if on { current } else { w::mix(Color32::WHITE, web::LINK, resp.as_ref().map_or(0.0, |r| web::over(ui, r))) };
            s::galley(&p, pos2(rect.left(), y), Align::Min, text, color);
            if resp.is_some_and(|r| r.clicked()) {
                to = n;
            }
            right = rect.left() - 9.0;
        }
        right -= 9.0;
        if arrow(right, false) {
            to = Some(page - 1);
        }
        right -= 50.0;
    }
    s::galley(&p, pos2(*x.start(), y), Align::Min, web::cut(&p, text, w::font(14.0), words, right - x.start()), words);
    to
}

/// Where the pages of [`pages_at`] begin when they end at `right`.
pub fn pages_left(ui: &Ui, right: f32, page: u32, pages: u32) -> f32 {
    let wide = |n: Option<u32>| ui.painter().layout_no_wrap(n.map_or("...".into(), |n| n.to_string()), w::font(14.0), Color32::PLACEHOLDER).size().x + 9.0;
    right - 2.0 * 40.5 - 25.0 - page_numbers(page, pages).into_iter().map(wide).sum::<f32>()
}

/// [`pages_at`] on a black band 32 high, as over and under a list of topics.
pub fn pages(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug + Copy, text: &str, page: u32, pages: u32) -> Option<u32> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(3), hex(0x151f2c).gamma_multiply(0.7));
    pages_at(ui, id, rect.left() + 6.0..=rect.right() - 6.0, rect.center().y, QUIET, text, page, pages)
}

/// Five stars from `at`, their top left. `n` of them have the color, the
/// others stand back. Nothing is drawn while too few people have voted.
pub fn stars(ui: &Ui, at: Pos2, n: Option<u8>, size: f32, step: f32, color: Color32) {
    for i in 0..5u8 {
        let rect = Rect::from_min_size(at + vec2(step * i as f32, 0.0), Vec2::splat(size));
        let on = n.is_some_and(|n| i < n);
        glyphs::paint(ui, rect, glyphs::STAR, if on { color } else { Color32::from_black_alpha(60) });
    }
}

/// A button under a shared file, 30 high: black, with a grey glyph and words.
/// `on`: chosen, then both are lit.
pub fn act(ui: &mut Ui, glyph: Option<Glyph>, label: &str, words: bool, on: bool) -> Response {
    let text = words.then(|| ui.painter().layout_no_wrap(label.to_owned(), w::font(12.0), Color32::PLACEHOLDER));
    let width = match (&glyph, &text) {
        (Some(_), None) => 34.0,
        (Some(_), Some(text)) => text.size().x + 44.0,
        (None, text) => text.as_ref().map_or(0.0, |t| t.size().x) + 22.0,
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width.round(), 30.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, label));
    let k = web::over(ui, &resp);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), Color32::from_black_alpha(102));
    let ink = if on { web::LINK } else { w::mix(hex(0x939393), Color32::WHITE, k) };
    if on || k > 0.0 {
        p.rect_filled(rect, CornerRadius::same(3), web::LINK.gamma_multiply(if on { 0.12 } else { 0.12 * k }));
    }
    let mut x = rect.left() + 11.0;
    if let Some(glyph) = glyph {
        let middle = if text.is_some() { rect.left() + 17.0 } else { rect.center().x };
        // An award is golden.
        let ink = if glyph.0 == glyphs::RIBBON.0 { hex(0xffc82c) } else { ink };
        glyphs::paint(ui, Rect::from_center_size(pos2(middle, rect.center().y), Vec2::splat(16.0)), glyph, ink);
        x = rect.left() + 33.0;
    }
    if let Some(text) = text {
        s::galley(p, pos2(x, rect.center().y), Align::Min, text, ink);
    }
    s::focus(ui, &resp, rect, CornerRadius::same(3));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if words { resp } else { resp.on_hover_text(label) }
}

/// The way back from a page: links with ">" between them, 15 high. `true` in
/// an entry: it is the page itself. Returns the one that was clicked.
pub fn crumbs(ui: &mut Ui, way: &[(&str, bool)], color: Color32) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 15.0), Sense::hover());
    let (mut x, y) = (rect.left(), rect.center().y);
    let mut picked = None;
    for (i, (label, last)) in way.iter().enumerate() {
        if i > 0 {
            x = s::line(ui.painter(), pos2(x + 3.5, y), Align::Min, ">", w::font(12.0), web::GREY).right() + 3.5;
        }
        let label = web::cut(ui.painter(), label, w::font(12.0), color, rect.right() - x).text().to_owned();
        if *last {
            x = s::line(ui.painter(), pos2(x, y), Align::Min, &label, w::font(12.0), web::GREY).right();
        } else {
            let resp = web::link_at(ui, ("way", i), pos2(x, y), &label, w::font(12.0), color);
            if resp.clicked() {
                picked = Some(i);
            }
            x = resp.rect.right();
        }
    }
    picked
}

/// Somebody's picture in the frame of these pages: 36 points, lit when online.
pub fn portrait(ui: &Ui, min: Pos2, url: &str, online: bool, in_game: bool) {
    let rect = Rect::from_min_size(min, Vec2::splat(36.0));
    let (a, b) = match (in_game, online) {
        (true, _) => (hex(0x90ba3c), hex(0x6d9235)),
        (_, true) => (hex(0x53a4c4), hex(0x458097)),
        _ => (hex(0x6a6a6a), hex(0x555555)),
    };
    w::gradient(ui.painter(), rect, a, b, false);
    ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::ZERO, hex(0x1b2838));
    if !w::paint_cover(ui, rect.shrink(2.0), url, CornerRadius::ZERO) {
        ui.painter().rect_filled(rect.shrink(2.0), CornerRadius::ZERO, hex(0x515151));
    }
}

/// A drop list of these pages: blue capitals on a blue veil, 26 high.
/// `shown` is the choice; `add` draws the list. Returns what it returns.
pub fn select<R>(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, shown: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let resp = web::spot(ui, id, rect, shown);
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::same(2), web::LINK.gamma_multiply(0.2 + 0.1 * k));
    let text = web::cut(ui.painter(), &shown.to_uppercase(), w::font(12.0), HEAD, rect.width() - 34.0);
    s::galley(ui.painter(), rect.left_center() + vec2(7.0, 0.0), Align::Min, text, HEAD);
    s::arrow_down(ui.painter(), rect.right_center() - vec2(9.0, 0.0), Color32::WHITE);
    let frame = egui::Frame::NONE.fill(hex(0x3d4450)).inner_margin(egui::Margin::ZERO);
    egui::Popup::menu(&resp).frame(frame).gap(0.0).width(rect.width()).show(add).map(|r| r.inner)
}

/// An entry of [`select`], 24 high.
pub fn select_row(ui: &mut Ui, label: &str, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, on, label));
    let lit = resp.hovered() || resp.has_focus();
    if lit {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, hex(0xdcdedf));
    }
    let color = if lit { hex(0x3d4450) } else if on { Color32::WHITE } else { hex(0xdcdedf) };
    s::line(ui.painter(), rect.left_center() + vec2(7.0, 0.0), Align::Min, &label.to_uppercase(), w::font(12.0), color);
    let clicked = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A dotted line, as under the titles of guides.
pub fn dotted(p: &Painter, x: std::ops::RangeInclusive<f32>, y: f32, color: Color32) {
    // Every other point, sharp: rounded dots so close run into one line.
    let (from, top) = (x.start().round(), (y - 0.5).round());
    let mut mesh = egui::Mesh::default();
    for i in 0..((x.end() - from) / 2.0).max(0.0) as usize {
        mesh.add_colored_rect(Rect::from_min_size(pos2(from + 2.0 * i as f32, top), Vec2::splat(1.0)), color);
    }
    p.add(mesh);
}

/// A number as the older pages write it, with commas in every language.
pub fn count(n: u64) -> String {
    web::grouped(n, ',')
}

/// The question before the account leaves `n` items of a Workshop, which have
/// `bytes` in all. `Some(0)`: yes.
pub fn leave_question(ui: &mut Ui, n: usize, bytes: u64) -> Option<usize> {
    ui.set_width(s::dialog_width(ui.ctx(), 480.0));
    let title = if n == 1 { t!("Unsubscribe from this item?").to_owned() } else { t!("Unsubscribe from {n} items?|steam", n = n) };
    s::dialog_title(ui, &title, true);
    s::dialog_text(ui, &t!("Items: {n}. Size: {size}.", n = n, size = ui::bytes_short(bytes, 2)));
    s::dialog_text(ui, t!("The files on this computer are deleted too. You can subscribe again later in the Workshop."));
    s::dialog_buttons(ui, &[(t!("Unsubscribe"), s::Look::Red, true), (t!("Cancel"), s::Look::Grey, true)])
}

/// The size of a file as the older pages write it: "0.281 MB" in every language.
pub fn megabytes(bytes: u64) -> String {
    let whole = (bytes as f64 / 1024.0 / 1024.0 * 1000.0).round() as u64;
    format!("{}.{:03} MB", web::grouped(whole / 1000, ','), whole % 1000)
}

/// How long ago something was, on the same day.
fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => t!("Just now|web").to_owned(),
        60..120 => t!("1 minute ago|web").to_owned(),
        120..3600 => t!("{n} minutes ago|web", n = seconds / 60),
        3600..7200 => t!("1 hour ago|web").to_owned(),
        _ => t!("{n} hours ago|web", n = seconds / 3600),
    }
}

/// A time as these pages write it: "3 hours ago" on the same day, then the
/// day and the time, with the year when it is another one.
pub fn stamp(time: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if now.saturating_sub(time) < 86_400 { ago(now.saturating_sub(time)) } else { exact(time) }
}

/// [`stamp`] without words for today.
pub fn exact(time: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let ahead = crate::bigpicture::system::clock_offset(now);
    written(time.saturating_add_signed(ahead), now.saturating_add_signed(ahead))
}

/// Both times on the local clock.
fn written(time: u64, now: u64) -> String {
    let day = ui::date(time);
    let (year, this_year) = (ui::calendar_date(time).0, ui::calendar_date(now).0);
    let day = if year == this_year { day.replace(&format!(" {year}"), "").replace(&format!("{year}年"), "") } else { day };
    let clock = super::clock(time);
    let clock = if i18n::language() == i18n::Lang::French { clock.replace(':', "h") } else { clock };
    t!("{day} @ {time}", day = day, time = clock)
}

/// A heading with a rule, for the frame of a list.
pub fn frame(p: &Painter, rect: Rect, color: Color32, radius: u8) {
    p.rect_stroke(rect, CornerRadius::same(radius), Stroke::new(1.0, color), StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_of_the_pages_show_the_ends_and_the_current_one() {
        let at = |page, pages| page_numbers(page, pages).iter().map(|n| n.map_or("..".to_owned(), |n| n.to_string())).collect::<Vec<_>>().join(" ");
        assert_eq!(at(1, 18), "1 2 3 4 5 6 .. 18");
        assert_eq!(at(9, 18), "1 .. 7 8 9 10 11 .. 18");
        assert_eq!(at(17, 18), "1 .. 13 14 15 16 17 18");
        assert_eq!(at(2, 3), "1 2 3");
        assert_eq!(at(1, 7), "1 2 3 4 5 6 7");
        assert_eq!(at(1, 1), "1");
        // Every page can be reached from the first one, step by step.
        for pages in 1..30 {
            for page in 1..=pages {
                let numbers = page_numbers(page, pages);
                assert!(numbers.contains(&Some(page)) && numbers.contains(&Some(1)) && numbers.contains(&Some(pages)), "{page} of {pages}");
                assert!(numbers.windows(2).all(|n| n[0].zip(n[1]).is_none_or(|(a, b)| b == a + 1)), "{page} of {pages}: {numbers:?}");
            }
        }
    }

    #[test]
    fn sizes_are_in_megabytes_with_three_places() {
        assert_eq!([294_912, 144_638_978, 5_000_000_000].map(megabytes), ["0.281 MB", "137.938 MB", "4,768.372 MB"]);
    }

    #[test]
    fn the_year_stands_only_in_another_year() {
        let day = 1_798_000_000; // 23 December 2026
        assert_eq!(written(day, day + 86_400), "23 Dec @ 4:26 AM");
        assert_eq!(written(day - 400 * 86_400, day), "18 Nov 2025 @ 4:26 AM");
    }

    #[test]
    fn a_panel_and_its_lit_entry_have_steams_heights() {
        let found = web::painted(|ui| {
            pages(ui, "topics", "Showing", 1, 18);
            option(ui, "General", Some("81"), true, 14.0);
        });
        let band = found.iter().find(|f| f.0.height() == 32.0).expect("the band of the pages").0;
        assert_eq!(band.top(), 0.0);
        // The step back is there on the first page too, but faint.
        assert_eq!(found.iter().filter(|f| f.0.size() == vec2(40.5, 20.0)).count(), 2);
    }
}
