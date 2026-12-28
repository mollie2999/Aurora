//! The page of a game in the store: pictures and facts at the top, the bar for
//! the wishlist, then what can be bought, news, the description and the
//! reviews at the left and small boxes at the right.

use super::*;
use crate::builtin::reviews::{Ballots, ask_friends, helped, votable, votes};
use client::Command;
use model::ReviewVote;
use std::time::{Duration, Instant};
use store::events::GameEvent;
use store::offers::{Offer, OfferPart, Offers, YourPrice};
use store::page::{Around, Page};
use store::query::QueryItem;
use store::{Requirements, System};

#[path = "store_around.rs"]
mod around;
#[path = "store_facts.rs"]
mod facts;
#[path = "store_text.rs"]
mod text;

/// Steam's two columns under the bar, and the grey of labels.
const LEFT: f32 = 780.0;
const RIGHT: f32 = 396.0;
const FAINT: Color32 = hex(0x556772);
/// The labels of the facts and the number of reviews behind one.
const LABEL: Color32 = hex(0x798a95);
const SOFT: Color32 = hex(0xacb2b8);
/// The strip of small pictures: each 116 x 65, one every 120.
const SHOT: Vec2 = Vec2::new(116.0, 65.0);
const SHOT_STEP: f32 = 120.0;
/// A box with something to buy, from left to right.
const BOX: [Color32; 2] = [hex(0x2e3f4c), hex(0x5a6979)];
/// The space between the last of them and what follows.
const GAP: f32 = 64.0;
/// The tag "+" that opens the rest of the tags.
const PLUS: f32 = 21.0;
/// Two rows with the price before a sale, the lowest of 30 days and the one of today.
const TABLE: f32 = 41.0;
/// A list of what is in a box ends after this many letters, until its "Show more" is clicked.
const NAMES: usize = 150;
/// As many add-ons are asked for with the page, the others once their list is opened.
const ADDONS: usize = 30;
/// Steam's number for an article that is software.
const SOFTWARE: u32 = 6;
/// The answers about this many games stay, so that Back finds a page as high as it was.
const KEPT: usize = 8;
/// What could not be had is asked for again after this long.
const RETRY: Duration = Duration::from_secs(30);
/// The library can take a while to list a demo after Steam gave the license.
const DEMO_WAIT: Duration = Duration::from_secs(60);

type Slot<T> = Option<(AppId, Shared<Arc<T>>)>;

/// What Steam says about one game, as far as it was asked for.
#[derive(Default)]
struct Answers {
    /// When it was asked for the last time.
    asked: Option<Instant>,
    /// The game and its add-ons as Steam sells them: when an offer ends, prices of add-ons.
    items: Slot<[QueryItem]>,
    /// Its editions and the bundles it is in.
    offers: Slot<Offers>,
    news: Slot<[GameEvent]>,
    /// Up and down votes of the last 30 days.
    recent: Slot<(u64, u64)>,
    /// All add-ons of the game, once they were asked for.
    addons: Slot<[QueryItem]>,
    /// What Steam's page has beside the details, and around the game.
    page: Slot<Page>,
    around: Slot<Around>,
    /// The games in the rows under the page, and the first one that each row shows.
    others: Slot<[QueryItem]>,
    places: Vec<usize>,
    texts: Option<around::Texts>,
}

#[derive(Default)]
pub(in super::super) struct State {
    now: Answers,
    /// Those about the games before, the last one at the end.
    before: Vec<Answers>,
    /// The game whose reviews were asked for.
    reviews: Option<AppId>,
    votes: Ballots,
    /// The game whose whole list of languages is open.
    languages: Option<AppId>,
    /// The game whose tags are all shown.
    tags: Option<AppId>,
    /// The announcement that is open over the page.
    post: Option<GameEvent>,
    /// The system that was chosen for the requirements of a game.
    system: Option<(AppId, System)>,
    /// The demo to install as soon as its free license is in the library, and
    /// when to stop waiting for that.
    demo: Option<(AppId, Instant)>,
    /// The editions and bundles whose whole contents are shown.
    whole: HashSet<Article>,
    films: text::Films,
    /// The long texts that were opened.
    unfolded: HashSet<(AppId, &'static str)>,
    /// The game whose features for accessibility are shown.
    access: Option<AppId>,
    /// The window about the Steam Deck is open.
    deck: bool,
    /// The games that are played most on Steam Decks.
    favorites: Option<Shared<Vec<AppId>>>,
}

impl State {
    /// The page is gone: nothing plays on it.
    pub(in super::super) fn stop_films(&mut self) {
        self.films.stop();
    }

    /// The page of `id` is drawn from here on. True when it was another one until now.
    fn turn_to(&mut self, id: AppId) -> bool {
        let of = |answers: &Answers| answers.items.as_ref().map(|i| i.0);
        if of(&self.now) == Some(id) {
            return false;
        }
        let found = self.before.iter().position(|a| of(a) == Some(id)).map(|at| self.before.remove(at)).unwrap_or_default();
        let last = std::mem::replace(&mut self.now, found);
        if last.items.is_some() {
            self.before.push(last);
            self.before.drain(..self.before.len().saturating_sub(KEPT));
        }
        (self.post, self.deck) = (None, false);
        true
    }
}

/// Nobody has asked for it, or it could not be had.
fn missing<T: ?Sized>(slot: &Slot<T>) -> bool {
    slot.as_ref().is_none_or(|(_, slot)| matches!(*slot.lock().unwrap(), Load::Failed(_)))
}

fn ready<T: ?Sized>(slot: &Slot<T>, id: AppId) -> Option<Arc<T>> {
    let (of, slot) = slot.as_ref()?;
    match &*slot.lock().unwrap() {
        Load::Ready(v) if *of == id => Some(v.clone()),
        _ => None,
    }
}

fn in_cart(ctx: &Ctx, article: Article) -> bool {
    ctx.state.cart.as_ref().is_some_and(|c| c.iter().any(|l| l.article() == article))
}

/// The languages of a game and whether each is spoken: Steam marks those with a star.
fn languages(text: &str) -> Vec<(String, bool)> {
    let end = text.match_indices('*').filter(|(i, _)| text[i + 1..].starts_with(|c: char| c.is_alphabetic())).map(|(i, _)| i).last();
    let list = &text[..end.unwrap_or(text.len())];
    list.split(',').map(|l| (l.trim().trim_end_matches('*').trim().to_owned(), l.contains('*'))).filter(|l| !l.0.is_empty()).collect()
}

/// The glyph of a feature of a game, by Steam's number for it.
fn feature(id: u32) -> glyphs::Glyph {
    match id {
        2 => glyphs::PERSON,
        // Players together, against each other, in one room or on several systems; family sharing.
        1 | 9 | 20 | 24 | 27 | 36..=39 | 47..=49 | 62 => glyphs::PEOPLE,
        18 | 28 | 55..=60 => glyphs::PAD,
        41..=44 => glyphs::CAST,
        31 | 52..=54 => glyphs::HEADSET,
        22 => glyphs::BURST,
        29 | 40 => glyphs::CARDS,
        23 => glyphs::CLOUD,
        35 => glyphs::CART,
        16 | 17 | 19 | 30 | 51 => glyphs::TOOLS,
        15 | 25 => glyphs::TROPHY,
        32 | 63 => glyphs::CLOCK,
        8 => glyphs::LOCK,
        13 | 14 => glyphs::BUBBLE,
        _ => glyphs::INFO,
    }
}

/// The color of a round-up of reviews, by Steam's score from 1 to 9; 0 is none.
pub(super) fn opinion(score: u32) -> Color32 {
    match score {
        0 => hex(0x929396),
        1..=4 => hex(0xa34c25),
        5 => hex(0xb9a074),
        _ => web::LINK,
    }
}

/// The same on the page of a game, which has another red.
fn class_color(score: u32) -> Color32 {
    if (1..=4).contains(&score) { hex(0xc85e2d) } else { opinion(score) }
}

/// The [`sign`] for such a score. Too few reviews for one are neither good nor bad.
fn mood(score: u32) -> i8 {
    match score {
        0 | 5 => 0,
        1..=4 => -1,
        _ => 1,
    }
}

/// The reviews of the last 30 days, where they tell more than `all` of them: at
/// least ten, and not every one there is. The name of their class is written as in `all`.
fn lately((up, down): (u64, u64), all: &store::browse::Reviews) -> Option<store::browse::Reviews> {
    let mut recent = store::browse::Reviews::of(up, down);
    if recent.score == 0 || recent.count >= all.count {
        return None;
    }
    recent.label = if recent.score == all.score {
        all.label.clone()
    } else {
        let own = i18n::tr_dyn(&recent.label);
        // Steam begins it with a small letter in some languages.
        if all.label.starts_with(char::is_lowercase) { own.to_lowercase() } else { own }
    };
    Some(recent)
}

/// A round-up of reviews among the facts: its class and the number of reviews.
fn round_up(ui: &mut Ui, label: &str, reviews: &store::browse::Reviews) -> Response {
    fact(ui, label, |ui, at| {
        let end = s::line(ui.painter(), at, Align::Min, &i18n::tr_dyn(&reviews.label), w::font(13.0), class_color(reviews.score)).right();
        let count = web::cut(ui.painter(), &format!("({})", web::count(reviews.count)), w::font(12.0), LABEL, 200.0);
        // A class without a score is the number of reviews itself.
        if reviews.score > 0 && end + 4.0 + count.size().x <= ui.max_rect().right() {
            s::galley(ui.painter(), pos2(end + 4.0, at.y), Align::Min, count, LABEL);
        }
    })
}

/// How many of these widths, `gap` apart, stand in each row of `room`.
pub(super) fn rows_of(widths: &[f32], gap: f32, room: f32) -> Vec<usize> {
    let (mut rows, mut end) = (Vec::new(), f32::INFINITY);
    for wide in widths {
        if end + gap + wide > room {
            rows.push(0);
            end = -gap;
        }
        end += gap + wide;
        *rows.last_mut().unwrap() += 1;
    }
    rows
}

/// Names as links from `at` on, in further rows 18 apart when they do not fit. Returns the one that was clicked.
fn names(ui: &mut Ui, kind: &str, at: Pos2, size: f32, names: &[String]) -> Option<usize> {
    let (mut x, mut y, mut clicked) = (at.x, at.y, None);
    for (i, name) in names.iter().enumerate() {
        let wide = ui.painter().layout_no_wrap(name.clone(), w::font(size), web::LINK).size().x;
        if x > at.x && x + wide > ui.max_rect().right() {
            y = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover()).0.center().y;
            x = at.x;
        }
        let resp = web::link_at(ui, (kind, i), pos2(x, y), name, w::font(size), web::LINK);
        x = resp.rect.right();
        if resp.clicked() {
            clicked = Some(i);
        }
        if i + 1 < names.len() {
            x = s::line(ui.painter(), pos2(x, y), Align::Min, ",", w::font(size), web::GREY).right() + 4.0;
        }
    }
    clicked
}

/// A notice over what can be bought, in a color that runs from left to right.
/// `text` comes with the name in it that is a link. True when that was clicked.
fn notice(ui: &mut Ui, colors: [Color32; 2], title: &str, text: Option<(String, &str)>) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), if text.is_some() { 68.0 } else { 62.0 }), Sense::hover());
    w::gradient_rounded(ui.painter(), rect, colors[0], colors[1], true, CornerRadius::same(4));
    let ink = hex(0xd5d6d8);
    let title = web::cut(ui.painter(), title, s::font_light(24.0), ink, rect.width() - 32.0);
    s::galley(ui.painter(), pos2(rect.left() + 16.0, if text.is_some() { rect.top() + 23.0 } else { rect.center().y }), Align::Min, title, ink);
    let Some((text, name)) = text else { return false };
    let resp = web::spot(ui, "notice", Rect::from_min_max(rect.min + vec2(16.0, 38.0), rect.max - vec2(16.0, 8.0)), &text);
    let mut job = egui::text::LayoutJob::default();
    let plain = egui::TextFormat::simple(s::font_light(13.0), ink);
    let color = w::mix(hex(0xc3c1c0), Color32::WHITE, web::over(ui, &resp));
    let (before, after) = text.split_once(name).unwrap_or((&text, ""));
    job.append(before, 0.0, plain.clone());
    job.append(name, 0.0, egui::TextFormat { underline: Stroke::new(1.0, color), ..egui::TextFormat::simple(s::font_light(13.0), color) });
    job.append(after, 0.0, plain);
    job.wrap = egui::text::TextWrapping::truncate_at_width(resp.rect.width());
    s::galley(ui.painter(), resp.rect.left_center(), Align::Min, ui.painter().layout_job(job), ink);
    resp.clicked()
}

/// The top of a box with something to get.
#[derive(Default)]
struct Ware<'a> {
    name: &'a str,
    /// Windows, macOS, Linux.
    systems: (bool, bool, bool),
    /// There is a soundtrack in it.
    music: bool,
    /// A bundle that can be completed.
    bundle: bool,
    /// Some of the bundle is in the library already.
    started: bool,
}

/// A box with something to get, `gap` over what follows: its name and the
/// systems it runs on. The button hangs 17 under it. A long name goes on in
/// further lines, 23 each, which come on top of `height`: the rectangle that
/// this returns begins below them.
fn ware(ui: &mut Ui, colors: [Color32; 2], height: f32, gap: f32, ware: &Ware) -> Rect {
    let (win, mac, linux) = ware.systems;
    let signs = 28.0 * [win, mac, linux, ware.music].iter().filter(|p| **p).count() as f32;
    let room = ui.available_width() - 32.0 - signs;
    let p = ui.painter();
    let name = p.layout(ware.name.to_owned(), w::font(20.0), Color32::WHITE, room);
    let lines: Vec<String> = name.rows.iter().map(|r| r.text().trim_end().to_owned()).collect();
    let word = p.layout_no_wrap(t!("BUNDLE").to_owned(), s::font_light(18.0), hex(0xa4d7f5));
    let help = p.layout_no_wrap("(?)".to_owned(), w::font(12.0), web::GREY);
    // The word goes to a line of its own when it does not fit behind the name.
    let label = 11.0 + word.size().x + help.size().x;
    let alone = ware.bundle && name.rows.last().is_some_and(|r| r.rect().width() + label > room);
    let further = 23.0 * (lines.len() + usize::from(alone)).saturating_sub(1) as f32;

    let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), height + further + gap), Sense::hover());
    let rect = space.with_max_y(space.top() + height + further);
    w::gradient_rounded(ui.painter(), rect, colors[0], colors[1], true, CornerRadius::same(4));
    let p = ui.painter();
    let mut end = pos2(rect.left() + 10.0, rect.top() + 4.0);
    for line in lines {
        end.y += 23.0;
        end.x = s::line(p, pos2(rect.left() + 16.0, end.y), Align::Min, &line, w::font(20.0), Color32::WHITE).right();
    }
    if ware.bundle {
        if alone {
            end = pos2(rect.left() + 10.0, end.y + 23.0);
        }
        let label = s::galley(p, end + vec2(6.0, 1.0), Align::Min, word, hex(0xa4d7f5));
        let sign = s::galley(p, pos2(label.right() + 5.0, end.y + 3.0), Align::Min, help, web::GREY);
        ui.interact(label.union(sign), ui.scope_id().with(("bundle", ware.name)), Sense::hover()).on_hover_text(t!(
            "A bundle is a discount on several products together. If you own some of them already, you pay only for the others and still get the discount of the bundle on each."
        ));
    }
    if ware.started {
        let text = p.layout_no_wrap(t!("COMPLETE YOUR COLLECTION!").to_owned(), w::font(11.0), hex(0x111111));
        let flag = Rect::from_min_size(rect.min + vec2(18.0, -4.0), vec2(text.size().x + 16.0, 18.0));
        p.rect_filled(flag, web::SQUARE, hex(0x4f95bd));
        s::galley(p, flag.center(), Align::Center, text, hex(0x111111));
    }
    let mut x = rect.right() - 6.0 - signs;
    for system in [(win, false, false), (false, mac, false), (false, false, linux)] {
        if system.0 || system.1 || system.2 {
            web::platforms(ui, pos2(x, rect.top() + 26.0), system, 20.0, hex(0xe6eaee));
            x += 28.0;
        }
    }
    if ware.music {
        glyphs::paint(ui, Rect::from_min_size(pos2(x, rect.top() + 18.0), Vec2::splat(16.0)), glyphs::NOTE, hex(0xe6eaee));
    }
    rect.with_min_y(rect.top() + further)
}

/// A price for the window after adding: like the box, it has no percentage where Steam hides that.
fn shown(price: &store::Price) -> (String, Option<String>, u8) {
    (price.label(), web::before(price), if price.lowest.is_some() { 0 } else { price.discount })
}

/// How far a box reaches down with the lines of a lower price, whose first one has its middle at `y`.
fn sale_end(y: f32, price: &store::Price) -> f32 {
    y + 10.0 + if price.lowest.is_some() { TABLE } else { 0.0 }
}

/// The line of a lower price, with its last day when Steam names one. Where
/// Steam shows no percentage, a table under it has the prices.
fn sale(ui: &Ui, at: Pos2, price: &store::Price, ends: u64) {
    let line = match ends {
        0 => t!("SPECIAL PROMOTION!").to_owned(),
        ends => t!("SPECIAL PROMOTION! Offer ends {date}", date = web::last_day(ends)),
    };
    let p = ui.painter();
    s::line(p, at, Align::Min, &line, w::font(13.0), web::LINK);
    let Some(lowest) = &price.lowest else { return };
    let green = hex(0xa1cc08);
    let columns = [
        (t!("Normally|store"), price.original_label().unwrap_or_default(), Color32::WHITE),
        (t!("30-Day Low|store"), lowest.clone(), green),
        (t!("Now|store"), price.label(), green),
    ];
    let mut min = pos2(at.x + 1.0, at.y + 11.0);
    let last = columns.len() - 1;
    for (i, (head, value, color)) in columns.into_iter().enumerate() {
        let format = egui::TextFormat { extra_letter_spacing: 0.5, ..egui::TextFormat::simple(w::font_medium(12.0), hex(0xb4bdc9)) };
        let head = p.layout_job(egui::text::LayoutJob::single_section(head.to_uppercase(), format));
        let value = p.layout_no_wrap(value, w::font(13.0), color);
        let wide = (head.size().x.max(value.size().x) + 26.0).round();
        let round = |on: bool| if on { 6 } else { 0 };
        let (first, end) = (round(i == 0), round(i == last));
        for (text, high, corners) in [(head, 18.0, CornerRadius { nw: first, ne: end, sw: 0, se: 0 }), (value, 20.0, CornerRadius { nw: 0, ne: 0, sw: first, se: end })] {
            let cell = Rect::from_min_size(min, vec2(wide, high));
            p.rect_filled(cell, corners, hex(0x677889).gamma_multiply(0.5));
            s::galley(p, cell.left_center() + vec2(6.0, 0.0), Align::Min, text, color);
            min.y = cell.bottom() + 1.0;
        }
        min = pos2(min.x + wide + 1.0, at.y + 11.0);
    }
}

/// A text with links in it: each piece of it, and the number of its link.
type Linked = Vec<(String, Option<usize>)>;

/// "Includes 2 items:" and their names, each a link with the number of its
/// part. A long list is cut until it is `whole`; the link after the last part
/// shows the rest or hides it again.
fn contents(parts: &[OfferPart], whole: bool) -> Linked {
    let mut text: Linked = vec![(format!("{} ", t!("Includes {n} items:", n = parts.len())), None)];
    let mut room = NAMES;
    let long = parts.iter().map(|p| p.name.chars().count()).sum::<usize>() > NAMES;
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            text.push((", ".to_owned(), None));
        }
        let length = part.name.chars().count();
        if !whole && length > room {
            text.push((part.name.chars().take(room).collect(), Some(i)));
            text.push(("… ".to_owned(), None));
            break;
        }
        room = room.saturating_sub(length);
        text.push((part.name.clone(), Some(i)));
    }
    if long {
        text.push((if whole { "  " } else { "" }.to_owned(), None));
        text.push((if whole { t!("Show less|store") } else { t!("Show more|store") }.to_owned(), Some(parts.len())));
    }
    text
}

/// [`contents`] in lines of `width`, 19 high. The link `lit` is white, and so is `more`.
fn flow(p: &egui::Painter, text: &Linked, more: usize, lit: Option<usize>, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob { wrap: egui::text::TextWrapping::wrap_at_width(width), ..Default::default() };
    for (i, (piece, link)) in text.iter().enumerate() {
        let color = match link {
            None if i == 0 => hex(0x8bc53f),
            None => hex(0x8f98a0),
            Some(link) if *link == more || lit == Some(*link) => Color32::WHITE,
            Some(_) => hex(0xb0aeac),
        };
        job.append(piece, 0.0, egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(w::font(13.0), color) });
    }
    p.layout_job(job)
}

/// Paint [`contents`] from `at` on, the middle of the left edge of its first line. Returns the link that was clicked.
fn linked(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug + Copy, at: Pos2, text: &Linked, more: usize, width: f32) -> Option<usize> {
    let galley = flow(ui.painter(), text, more, None, width);
    let origin = s::galley(ui.painter(), at, Align::Min, galley.clone(), Color32::WHITE).min.to_vec2();
    // Where each piece stands: a rectangle in each of its lines.
    let mut places: Vec<Vec<Rect>> = vec![Vec::new(); text.len()];
    let mut pieces = text.iter().enumerate().flat_map(|(i, (piece, _))| std::iter::repeat_n(i, piece.chars().count()));
    for row in &galley.rows {
        let mut last = None;
        for (glyph, piece) in row.glyphs.iter().zip(&mut pieces) {
            let x = row.pos.x + glyph.pos.x;
            let rect = Rect::from_x_y_ranges(x..=x + glyph.advance_width, row.rect().y_range()).translate(origin);
            match places[piece].last_mut() {
                Some(place) if last == Some(piece) => *place = place.union(rect),
                _ => places[piece].push(rect),
            }
            last = Some(piece);
        }
    }
    let (mut lit, mut clicked) = (None, None);
    for ((piece, link), places) in text.iter().zip(places) {
        let (Some(link), [first, rest @ ..]) = (link, &places[..]) else { continue };
        let mut resp = web::spot(ui, (id, *link), *first, piece);
        for (i, place) in rest.iter().enumerate() {
            // One stop for the keyboard is enough.
            resp |= ui.interact(*place, resp.id.with(i), Sense::CLICK).on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        if resp.hovered() || resp.has_focus() {
            lit = Some(*link);
        }
        if resp.clicked() {
            clicked = Some(*link);
        }
    }
    if lit.is_some() {
        s::galley(ui.painter(), at, Align::Min, flow(ui.painter(), text, more, lit, width), Color32::WHITE);
    }
    clicked
}

/// A dark box of the right column; its content is 16 points in.
fn dark<R>(ui: &mut Ui, pad: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let ground = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    let whole = ui.available_rect_before_wrap();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(whole.shrink2(vec2(16.0, pad))).layout(Layout::top_down(Align::Min)));
    child.spacing_mut().item_spacing = Vec2::ZERO;
    let out = add(&mut child);
    let rect = whole.with_max_y(child.min_rect().bottom().max(top) + pad);
    ui.painter().set(ground, egui::Shape::mesh(s::shaded(rect, 8, 1, 0.0, |p| w::mix(hex(0x0d141c), hex(0x090e13), (p.x - rect.left()) / rect.width()))));
    ui.allocate_rect(rect, Sense::hover());
    ui.add_space(8.0);
    out
}

/// The day of an announcement as Steam writes it.
fn day_in_words(unix: u64) -> String {
    let (year, month, day) = ui::calendar_date(unix);
    let month = crate::steam::chat::month_name(month);
    // 1 January 1970 was a Thursday.
    let name = [t!("Thu"), t!("Fri"), t!("Sat"), t!("Sun"), t!("Mon"), t!("Tue"), t!("Wed")][(unix / 86_400 % 7) as usize];
    match i18n::language() {
        i18n::Lang::English => format!("{name}, {month} {day}, {year}"),
        i18n::Lang::Spanish => format!("{name}, {day} de {month} de {year}"),
        i18n::Lang::Russian => format!("{name}, {day} {month} {year} г."),
        i18n::Lang::Chinese => format!("{year}年{month}{day}日{name}"),
        _ => format!("{name} {day} {month} {year}"),
    }
}

/// A day without its year, when that is this one.
fn day_month(unix: u64) -> String {
    let date = ui::date(unix);
    let year = ui::calendar_date(unix).0;
    if year != ui::calendar_date(unix_now()).0 {
        return date;
    }
    date.trim_start_matches(&format!("{year}年")).trim_end_matches(&format!(" {year}")).to_owned()
}

impl Store {
    pub(in super::super) fn steam_game(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: AppId, d: &Details) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if self.steam.game.turn_to(id) && ctx.state.steam_id != 0 {
            ctx.send(Command::LoadFriendsOfGame { app_id: id });
            if ctx.state.player_games.get(&ctx.state.steam_id).is_none() {
                ctx.send(Command::LoadPlayerGames { steam_id: ctx.state.steam_id, language: i18n::language().steam_name().into() });
            }
        }
        self.ask_about(id, d);
        let page = ready(&self.steam.game.now.page, id);
        self.read_texts(id, d, page.as_deref());
        let (page, around) = (page.unwrap_or_default(), ready(&self.steam.game.now.around, id).unwrap_or_default());
        let full = ui.available_rect_before_wrap();
        w::centered(ui, WIDE, 26.0, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            self.game_head(ui, ctx, id, d);
            self.game_media(ui, t, id, d, &around);
            // The page gets lighter from the bar on.
            let band = Rect::from_min_size(pos2(full.left(), ui.cursor().top()), vec2(full.width(), 140.0));
            w::gradient(ui.painter(), band, hex(0x202f42), web::GROUND, false);
            self.game_bar(ui, ctx, id, d);
            ui.add_space(32.0);
            let all = ui.available_rect_before_wrap();
            let k = all.width() / WIDE;
            let build = |rect: Rect| egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min));
            let mut left = ui.new_child(build(Rect::from_min_size(all.min + vec2(5.0, 0.0), vec2(LEFT * k, all.height()))));
            left.spacing_mut().item_spacing = Vec2::ZERO;
            self.game_main(&mut left, t, ctx, id, d, &page, &around);
            let mut right = ui.new_child(build(all.with_min_x(all.right() - RIGHT * k)));
            right.spacing_mut().item_spacing = Vec2::ZERO;
            self.game_side(&mut right, t, ctx, id, d, &page, &around);
            let bottom = left.min_rect().bottom().max(right.min_rect().bottom());
            ui.allocate_rect(all.with_max_y(bottom), Sense::hover());
            self.others(ui, id, &around, full);
            let all = ui.available_rect_before_wrap();
            let mut left = ui.new_child(build(all.with_max_x(all.left() + (LEFT * k).round())));
            left.spacing_mut().item_spacing = Vec2::ZERO;
            self.game_reviews(&mut left, ctx, id, d);
            ui.allocate_rect(all.with_max_y(left.min_rect().bottom()), Sense::hover());
        });
        self.steam.game.films.end_frame();
    }

    /// Ask Steam for everything on the page of `id`, and later once more for what could not be had.
    fn ask_about(&mut self, id: AppId, d: &Details) {
        let now = &self.steam.game.now;
        // The games under the page are asked for as soon as their row is known.
        let others = now.others.is_some() && missing(&now.others);
        let gone = [missing(&now.items), missing(&now.offers), missing(&now.news), missing(&now.page), missing(&now.around), missing(&now.recent), others];
        if !gone.contains(&true) {
            return;
        }
        if let Some(left) = now.asked.and_then(|asked| RETRY.checked_sub(asked.elapsed())) {
            self.egui.request_repaint_after(left);
            return;
        }
        self.steam.game.now.asked = Some(Instant::now());
        let [items, offers, news, page, around, recent, others] = gone;
        if others {
            self.steam.game.now.others = None;
        }
        if items {
            let (api, ids) = (self.api.clone(), std::iter::once(id).chain(d.demo).chain(d.dlc.iter().copied().take(ADDONS)).collect::<Vec<_>>());
            self.steam.game.now.items = Some((id, self.fetch(async move { api.items(&ids).await.map(Arc::from) })));
        }
        if offers {
            let (api, main, editions) = (self.api.clone(), d.package_id.filter(|_| !d.is_free), d.editions.clone());
            self.steam.game.now.offers = Some((id, self.fetch(async move { api.offers(id, main, &editions).await.map(Arc::new) })));
        }
        if news {
            let api = self.api.clone();
            self.steam.game.now.news = Some((id, self.fetch(async move { api.events(id, 20).await.map(Arc::from) })));
        }
        if page {
            let api = self.api.clone();
            self.steam.game.now.page = Some((id, self.fetch(async move { api.page(id).await.map(Arc::new) })));
        }
        if around {
            let api = self.api.clone();
            self.steam.game.now.around = Some((id, self.fetch(async move { api.around(id).await.map(Arc::new) })));
        }
        if recent {
            let api = self.api.clone();
            self.steam.game.now.recent = Some((id, self.fetch(async move { api.recent_votes(id).await.map(Arc::new) })));
        }
    }

    /// Where the game stands in the store, its name and the way to its hub.
    fn game_head(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, d: &Details) {
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 83.0), Sense::hover());
        let mut at = head.min + vec2(0.0, 28.0);
        let mut go = None;
        let genre = d.genres.first().cloned();
        let crumbs: Vec<(String, Option<View>)> = std::iter::once((t!("All Games|store").to_owned(), Some(View::Browse)))
            .chain(genre.clone().map(|g| (g, None)))
            .chain(std::iter::once((d.name.clone(), Some(View::App(id)))))
            .collect();
        for (i, (name, view)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                at.x = s::line(ui.painter(), pos2(at.x + 4.0, at.y), Align::Min, ">", w::font(12.0), FAINT).right() + 4.0;
            }
            let resp = web::link_at(ui, ("crumb", i), at, &name, w::font(12.0), web::GREY);
            at.x = resp.rect.right();
            if resp.clicked() {
                go = Some(view);
            }
        }
        let label = t!("Community Hub|store");
        let wide = web::button_width(ui, label, Look::Tint);
        let button = Rect::from_min_size(pos2(head.right() - wide, head.top() + 37.0), vec2(wide, 32.0));
        if web::button_at(ui, "hub", button, label, Look::Tint).clicked() {
            ctx.navigate("hub", Some(id.to_string()));
        }
        let name = web::cut(ui.painter(), &d.name, w::font(26.0), Color32::WHITE, button.left() - head.left() - 20.0);
        s::galley(ui.painter(), head.min + vec2(0.0, 53.0), Align::Min, name, Color32::WHITE);
        match go {
            Some(Some(view)) => {
                if view == View::Browse {
                    self.filters = Default::default();
                }
                self.open(view);
            }
            Some(None) => {
                if let Some(tag) = genre.and_then(|g| self.tag_by_name(&g)) {
                    self.open_tag(tag);
                }
            }
            None => {}
        }
    }

    /// Trailers and pictures at the left, facts at the right, on dark ground.
    fn game_media(&mut self, ui: &mut Ui, t: &Theme, id: AppId, d: &Details, around: &Around) {
        let all = ui.available_rect_before_wrap();
        let k = all.width() / WIDE;
        let ground = ui.painter().add(egui::Shape::Noop);
        let build = |rect: Rect| egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min));
        let mut left = ui.new_child(build(Rect::from_min_size(all.min + vec2(1.0, 0.0), vec2((808.0 * k).round(), all.height()))));
        left.spacing_mut().item_spacing = Vec2::ZERO;
        let info = self.browse_info(id);
        let trailers = info.as_ref().map(|b| b.trailers.clone()).unwrap_or_default();
        let wide = left.available_width();
        self.media(&mut left, t, d, &trailers, wide);

        let side = Rect::from_min_max(pos2(all.right() - (375.0 * k).round(), all.top()), all.max);
        let mut right = ui.new_child(build(side));
        let r = &mut right;
        r.spacing_mut().item_spacing = Vec2::ZERO;
        let (picture, _) = r.allocate_exact_size(vec2(side.width(), (side.width() * 215.0 / 460.0).round()), Sense::hover());
        w::image_or_skeleton(r, t, picture, &d.header, web::SQUARE);
        r.add_space(14.0);
        web::paragraph(r, &d.short_description, w::font(13.0), 19.0, web::TEXT, 0);
        r.add_space(31.0);
        if !around.opinions.is_empty() {
            // Steam's own lines, which tell apart what the players of a language think.
            for line in around.opinions.iter().take(2) {
                let resp = fact(r, &line.label, |ui, at| {
                    let end = s::line(ui.painter(), at, Align::Min, &line.class, w::font(13.0), class_color(line.score)).right();
                    if !line.count.is_empty() {
                        s::line(ui.painter(), pos2(end + 4.0, at.y), Align::Min, &format!("({})", line.count), w::font(12.0), LABEL);
                    }
                });
                if !line.tip.is_empty() {
                    resp.on_hover_text(&line.tip);
                }
            }
        } else if let Some(reviews) = info.as_ref().and_then(|i| i.reviews.as_ref()) {
            if let Some(recent) = ready(&self.steam.game.now.recent, id).and_then(|votes| lately(*votes, reviews)) {
                let tip = t!("{percent}% of the {count} user reviews in the last 30 days are positive.", percent = recent.percent_positive, count = web::count(recent.count));
                round_up(r, t!("Recent reviews:"), &recent).on_hover_text(tip);
            }
            let tip = t!("Players wrote {count} reviews of this game, {percent}% of them positive.", percent = reviews.percent_positive, count = web::count(reviews.count));
            round_up(r, t!("All reviews:"), reviews).on_hover_text(tip);
        }
        r.add_space(9.0);
        fact(r, t!("Release date:"), |ui, at| {
            s::line(ui.painter(), at, Align::Min, &d.release_date, w::font(13.0), web::GREY);
        });
        r.add_space(13.0);
        self.makers(r, d);
        // Not on Steam's page, so it stands after what is. Steam counts who
        // plays a game, not who has an add-on in it.
        if d.kind != "dlc"
            && let Some(n) = self.current_players(id)
        {
            r.add_space(9.0);
            fact(r, t!("Playing now:"), |ui, at| {
                s::line(ui.painter(), at, Align::Min, &web::count(n.into()), w::font(13.0), SOFT);
            });
        }
        let tags: Vec<(u32, String)> = info.iter().flat_map(|i| i.tags.iter()).filter_map(|tag| Some((*tag, self.tag_name(*tag)?))).collect();
        if !tags.is_empty() {
            // The tags stand at the foot of the column: one row, and all of them after a click on "+".
            let room = r.available_width();
            let widths: Vec<f32> = tags.iter().map(|(_, name)| (r.painter().layout_no_wrap(name.clone(), w::font(11.0), web::LINK).size().x + 14.0).round()).collect();
            let mut rows = rows_of(&widths, 3.0, room);
            let folded = rows.len() > 1 && self.steam.game.tags != Some(id);
            if folded {
                rows.truncate(1);
                while rows[0] > 1 && widths[..rows[0]].iter().map(|w| w + 3.0).sum::<f32>() + PLUS > room {
                    rows[0] -= 1;
                }
            }
            let foot = left.min_rect().bottom() - 70.0 - 22.0 * (rows.len() - 1) as f32;
            r.add_space((foot - r.cursor().top()).max(12.0));
            let (line, _) = r.allocate_exact_size(vec2(r.available_width(), 17.0), Sense::hover());
            s::line(r.painter(), line.left_center(), Align::Min, t!("Popular user-defined tags for this product:"), w::font(12.0), FAINT);
            r.add_space(1.0);
            // The rows are as high as the tags, not as a button.
            r.spacing_mut().interact_size.y = 0.0;
            let mut picked = None;
            let mut rest = &tags[..];
            for row in rows {
                let (now, next) = rest.split_at(row);
                rest = next;
                r.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for (tag, name) in now {
                        if web::tag(ui, name, 11.0, 7.0, 19.0).clicked() {
                            picked = Some(*tag);
                        }
                    }
                    if folded && web::tag(ui, "+", 11.0, 7.0, 19.0).on_hover_text(t!("More tags")).clicked() {
                        self.steam.game.tags = Some(id);
                    }
                });
                r.add_space(3.0);
            }
            if let Some(tag) = picked {
                self.open_tag(tag);
            }
        }
        let bottom = left.min_rect().bottom().max(right.min_rect().bottom()) + 13.0;
        let area = all.with_max_y(bottom);
        ui.painter().set(ground, egui::Shape::rect_filled(area, web::SQUARE, Color32::from_black_alpha(100)));
        ui.allocate_rect(area, Sense::hover());
    }

    /// Developer and publisher as facts. A click shows their games.
    fn makers(&mut self, ui: &mut Ui, d: &Details) {
        let mut go = None;
        for (label, kind, names) in [(t!("Developer:|store"), "developer", &d.developers), (t!("Publisher:|store"), "publisher", &d.publishers)] {
            if names.is_empty() {
                continue;
            }
            fact(ui, label, |ui, at| {
                if let Some(i) = self::names(ui, kind, at, 13.0, names) {
                    go = Some((kind, names[i].clone()));
                }
            });
        }
        if let Some((kind, name)) = go {
            self.open_creator(kind, &name);
        }
    }

    /// The small pictures under the large one, with the slider under them. Steam
    /// puts the third trailer and those after it behind the pictures.
    pub(in super::super) fn steam_strip(&mut self, ui: &mut Ui, t: &Theme, d: &Details, trailers: &[store::browse::Trailer], width: f32) {
        ui.add_space(-5.0);
        let (n_tr, total) = (trailers.len(), trailers.len() + d.screenshots.len());
        let (strip, _) = ui.allocate_exact_size(vec2(width, 71.0), Sense::hover());
        let whole = SHOT_STEP * total as f32 - 4.0;
        let first = n_tr.min(2);
        // The number that the rest of the page has for what stands at `place`, and back.
        let shot = |place: usize| if place < first { place } else if place < first + d.screenshots.len() { place - first + n_tr } else { place - d.screenshots.len() };
        let place = (0..total).find(|p| shot(*p) == self.shot).unwrap_or(0);
        let most = (whole - width).max(0.0);
        // The chosen picture moves to the middle.
        let want = (SHOT_STEP * place as f32 - (width - SHOT.x) / 2.0).clamp(0.0, most);
        let offset = ui.ctx().animate_value_with_time(ui.scope_id().with("steam-strip"), want, 0.2);
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(strip));
        inside.set_clip_rect(strip.intersect(ui.clip_rect()));
        for (at, i) in (0..total).map(|at| (at, shot(at))) {
            let min = strip.min + vec2(SHOT_STEP * at as f32 - offset, 3.0);
            let rect = Rect::from_min_size(min, SHOT);
            if !rect.intersects(strip) {
                continue;
            }
            let name = if i < n_tr { trailers[i].name.clone() } else { t!("Screenshot {n}", n = i - n_tr + 1) };
            let resp = web::spot(&inside, ("shot", i), rect, &name);
            let picture = if i < n_tr { &trailers[i].thumbnail } else { &d.screenshots[i - n_tr].thumb };
            w::image_or_skeleton(&inside, t, rect, picture, web::SQUARE);
            if i < n_tr {
                inside.painter().circle_filled(rect.center(), 16.0, Color32::from_black_alpha(150));
                s::play_glyph(inside.painter(), Rect::from_center_size(rect.center() + vec2(1.0, 0.0), Vec2::splat(15.0)), Color32::from_gray(220));
            }
            if i == self.shot {
                inside.painter().rect_stroke(rect.expand2(vec2(0.0, 3.0)), web::SQUARE, Stroke::new(3.0, hex(0xd6d7d8)), egui::StrokeKind::Inside);
            }
            if resp.clicked() {
                self.shot = i;
            }
        }
        ui.add_space(3.0);
        let (bar, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        let track = bar.shrink2(vec2(39.0, 0.0));
        ui.painter().rect_filled(track, web::SQUARE, Color32::from_black_alpha(70));
        // As wide as on Steam, however many there are.
        let thumb = 60.0;
        let at = if most > 0.0 { offset / most } else { 0.0 };
        let grip = Rect::from_min_size(track.min + vec2((track.width() - thumb) * at, 0.0), vec2(thumb, 18.0));
        let drag = ui.interact(track, ui.scope_id().with("steam-strip-bar"), Sense::click_and_drag());
        let color = |on: bool| if on { hex(0x3a6a88) } else { hex(0x21374b) };
        ui.painter().rect_filled(grip, CornerRadius::same(2), color(drag.hovered()));
        if let Some(p) = drag.interact_pointer_pos().filter(|_| total > 0) {
            self.shot = shot(((p.x - track.left()) / track.width() * total as f32).clamp(0.0, total as f32 - 1.0) as usize);
        }
        for (dir, rect) in [(-1, bar.with_max_x(bar.left() + 38.0)), (1, bar.with_min_x(bar.right() - 38.0))] {
            let resp = web::spot(ui, ("step", dir), rect, if dir < 0 { t!("Previous") } else { t!("Next") });
            ui.painter().rect_filled(rect, CornerRadius::same(2), color(resp.hovered()));
            let c = rect.center();
            let x = 2.5 * dir as f32;
            ui.painter().line(vec![c + vec2(-x, -5.0), c + vec2(x, 0.0), c + vec2(-x, 5.0)], Stroke::new(1.6, Color32::WHITE));
            if resp.clicked() && total > 0 {
                self.shot = shot((place as i32 + dir).rem_euclid(total as i32) as usize);
            }
        }
    }

    /// Wishlist, follow, ignore, and the way to the discovery queue.
    fn game_bar(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, d: &Details) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
        ui.painter().rect_filled(bar, web::SQUARE, Color32::from_black_alpha(48));
        if ctx.state.steam_id == 0 {
            return;
        }
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink(16.0)).layout(Layout::left_to_right(Align::Min)));
        row.spacing_mut().item_spacing.x = 6.0;
        let demo = ctx.state.account == "demo";
        if !self.owned.contains(&id) {
            let wished = self.steam.wished.contains(&id);
            let label = if wished { format!("✓ {}", t!("On wishlist")) } else { t!("Add to your wishlist").to_owned() };
            if web::button(&mut row, &label, if wished { Look::On } else { Look::Tint }).clicked() {
                self.toggle_wishlist(ctx, id, wished);
            }
        }
        let followed = self.is_followed(ctx, id);
        if web::button(&mut row, if followed { t!("Following") } else { t!("Follow|store") }, if followed { Look::On } else { Look::Tint }).clicked() {
            if demo {
                self.demo_followed.insert(id, !followed);
            } else {
                ctx.send(Command::FollowApp { app_id: id, follow: !followed });
            }
        }
        let ignored = self.is_ignored(ctx, id);
        if web::button(&mut row, if ignored { t!("Ignored|store") } else { t!("Ignore|store") }, if ignored { Look::On } else { Look::Tint }).clicked() {
            if demo {
                self.demo_ignored.insert(id, !ignored);
            } else {
                ctx.send(Command::IgnoreApp { app_id: id, ignore: !ignored });
            }
        }
        let label = t!("View your queue");
        let wide = web::button_width(ui, label, Look::Tint) + 29.0;
        let queue = Rect::from_min_size(pos2(bar.right() - 16.0 - wide, bar.top() + 16.0), vec2(wide, 32.0));
        if !matches!(self.view, View::Discovery(_)) && d.kind != "dlc" {
            let resp = web::button_at(ui, "queue", queue, "", Look::Tint);
            let color = w::mix(web::LINK, Color32::WHITE, web::over(ui, &resp));
            s::line(ui.painter(), queue.left_center() + vec2(16.0, 0.0), Align::Min, label, w::font(15.0), color);
            // An arrow with a hollow shaft.
            let at = pos2(queue.right() - 24.0, queue.center().y);
            let shape = [(-8.0, -2.5), (0.5, -2.5), (0.5, -5.5), (8.0, 0.0), (0.5, 5.5), (0.5, 2.5), (-8.0, 2.5)].map(|(x, y)| at + vec2(x, y));
            ui.painter().add(egui::Shape::closed_line(shape.to_vec(), Stroke::new(1.2, color)));
            if resp.clicked() {
                self.open(View::Discovery(0));
            }
        }
    }

    // ---------- left column ----------

    #[allow(clippy::too_many_arguments)]
    fn game_main(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: AppId, d: &Details, page: &Page, around: &Around) {
        let items = ready(&self.steam.game.now.items, id);
        let item = |id| items.as_ref().and_then(|i| i.iter().find(|i| i.app_id == id));
        let offers = ready(&self.steam.game.now.offers, id).unwrap_or_default();
        if page.early.is_some() {
            self.early_access(ui, t, id, d);
        }
        let gap = self.offer(ui, ctx, id, d, offers.main.as_ref(), item(id).map_or(0, |i| i.discount_ends), d.demo.and_then(item), page.unlocks);
        let (upgrades, editions): (Vec<&Offer>, Vec<&Offer>) = offers.list.iter().partition(|o| o.addon);
        if !editions.is_empty() {
            // The boxes follow each other more closely than the rest of the page does.
            ui.add_space(28.0 - gap);
            self.offers(ui, ctx, id, &editions, offers.bundles);
        }
        let addons = items.as_ref().is_some_and(|items| self.addons(ui, ctx, id, d.demo, items, d.dlc.len(), page, around.addon.as_ref()));
        if !upgrades.is_empty() {
            self.offers(ui, ctx, id, &upgrades, 0);
        }
        // Steam says nothing of the kind about games in early access.
        if page.early.is_none() && self.deck_favorite(id) {
            ui.add_space(if addons && upgrades.is_empty() { -40.0 } else { -16.0 });
            deck_banner(ui, &d.name);
        }
        self.game_news(ui, t, ctx, id);
        if page.early.is_some() {
            self.early_talk(ui, ctx, id);
        }
        self.press(ui, page);
        self.long_texts(ui, t, id, page);
        self.folded(ui, (id, "needs"), 300.0, web::GROUND, |store, ui| store.requirements(ui, t, id, &d.requirements));
        self.legal(ui, t, id);
        if !d.is_free {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            self.price_history(ui, t, id);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.add_space(12.0);
        }
    }

    fn deck_favorite(&mut self, id: AppId) -> bool {
        if self.steam.game.favorites.is_none() {
            let api = self.api.clone();
            self.steam.game.favorites = Some(self.fetch(async move { api.deck_favorites().await }));
        }
        self.steam.game.favorites.as_ref().is_some_and(|f| matches!(&*f.lock().unwrap(), Load::Ready(list) if list.contains(&id)))
    }

    /// What the computer needs. Tabs choose the system of a game with several.
    fn requirements(&mut self, ui: &mut Ui, t: &Theme, id: AppId, list: &[Requirements]) {
        let wanted = self.steam.game.system.filter(|s| s.0 == id).map_or(System::HERE, |s| s.1);
        let Some(shown) = list.iter().find(|r| r.system == wanted).or(list.first()) else { return };
        web::section(ui, t!("System requirements|store"), None);
        if list.len() > 1 {
            // The band hangs on the line under the heading.
            ui.add_space(-10.0);
            let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            w::gradient(ui.painter(), band, hex(0x213649), web::GROUND, true);
            let mut x = band.left() + 5.0;
            for r in list {
                let name = match r.system {
                    System::Windows => "Windows",
                    System::Mac => "macOS",
                    System::Linux => "SteamOS + Linux",
                };
                let wide = ui.painter().layout_no_wrap(name.to_owned(), w::font(12.0), web::LINK).size().x + 20.0;
                let tab = Rect::from_min_size(pos2(x, band.top() + 8.0), vec2(wide.round(), 20.0));
                let resp = web::spot(ui, ("system", name), tab, name);
                let color = if r.system == shown.system {
                    ui.painter().rect_filled(tab, web::SQUARE, hex(0x18222e));
                    web::LINK
                } else {
                    w::mix(hex(0x3b6e8c), Color32::WHITE, web::over(ui, &resp))
                };
                s::line(ui.painter(), tab.center(), Align::Center, name, w::font(12.0), color);
                if resp.clicked() {
                    self.steam.game.system = Some((id, r.system));
                }
                x = tab.right() + 10.0;
            }
            ui.add_space(15.0);
        }
        // Two columns of 300, or one over the whole width.
        let all = ui.available_rect_before_wrap();
        let lists = [(t!("Minimum:|store"), &shown.minimum), (t!("Recommended:|store"), &shown.recommended)];
        let both = lists.iter().all(|l| !l.1.is_empty());
        let mut bottom = all.top();
        for (i, (title, list)) in lists.into_iter().filter(|l| !l.1.is_empty()).enumerate() {
            let rect = if both { Rect::from_min_size(all.min + vec2(308.0 * i as f32, 0.0), vec2(300.0, all.height())) } else { all };
            let mut column = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
            needs(&mut column, t, title, list);
            bottom = bottom.max(column.min_rect().bottom());
        }
        ui.allocate_rect(all.with_max_y(bottom), Sense::hover());
        ui.add_space(28.0);
    }

    /// The green box of a demo. Its name stands where a price would.
    fn demo(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, name: &str, systems: (bool, bool, bool)) {
        let colors = [hex(0x5a8729), hex(0x406327)];
        let rect = ware(ui, colors, 65.0, 50.0, &Ware { name: &t!("Download {name}|store", name = name), systems, ..Default::default() });
        let there = ctx.local.games.iter().any(|g| g.app_id == id);
        let waits = self.steam.game.demo.is_some_and(|d| d.0 == id);
        let label = match () {
            _ if there => t!("View in library|store"),
            _ if waits => t!("Adding…"),
            _ => t!("Download"),
        };
        let name = store::Price { final_: Some(1), formatted: Some(name.to_owned()), ..Default::default() };
        if !web::purchase(ui, "demo", pos2(rect.right() - 16.0, rect.bottom() + 17.0), Some(&name), label, Look::Buy).clicked() {
            return;
        }
        if there {
            ctx.navigate("library", Some(id.to_string()));
        } else if !waits {
            self.steam.game.demo = Some((id, Instant::now() + DEMO_WAIT));
            self.egui.request_repaint_after(DEMO_WAIT);
            if !self.owned.contains(&id) {
                // The account has no license of the demo yet.
                ctx.send(Command::RequestFreeLicense { app_id: id });
            }
        }
    }

    /// The install window of a demo opens once the library has the demo.
    pub(in super::super) fn steam_demo(&mut self, ctx: &mut Ctx) {
        let Some((id, until)) = self.steam.game.demo else { return };
        if ctx.state.apps.as_ref().is_some_and(|a| a.contains_key(&id)) {
            self.steam.game.demo = None;
            ctx.with_ext("library", |lib: &mut crate::builtin::library::Library, ctx| lib.steam_fetch(ctx, id, false));
        } else if Instant::now() >= until {
            self.steam.game.demo = None;
            ctx.toast(t!("Steam hasn't put the demo in your library yet. Look for it there in a few minutes."));
        }
    }

    /// Steam has answered to a vote.
    pub(in super::super) fn steam_voted(&mut self, event: &client::Event) {
        self.steam.game.votes.answered(event);
    }

    /// A new sign-in ends the wait: the one who asked may be gone.
    pub(in super::super) fn steam_forget_demo(&mut self) {
        self.steam.game.demo = None;
    }

    /// Steam has answered for the free license of `id`. True for the demo that is
    /// to be installed: its window is the answer.
    pub(in super::super) fn steam_demo_license(&mut self, id: AppId, granted: bool) -> bool {
        let mine = self.steam.game.demo.is_some_and(|d| d.0 == id);
        if mine && !granted {
            self.steam.game.demo = None;
        }
        mine && granted
    }

    /// The box with the name, the price and the button. It hangs half over the lower edge.
    /// `main`: the name and the price of the package in it. Returns the space it leaves over what follows.
    #[allow(clippy::too_many_arguments)]
    fn offer(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, d: &Details, main: Option<&(String, store::Price)>, ends: u64, demo: Option<&QueryItem>, until: Option<u64>) -> f32 {
        let owned = self.owned.contains(&id);
        if owned {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            let row = row.with_max_y(row.bottom() - 12.0);
            w::gradient_rounded(ui.painter(), row, hex(0x4f95bd), hex(0x25455b), true, CornerRadius::same(4));
            let label = t!("View in library|store");
            let wide = web::button_width(ui, label, Look::Buy);
            let button = Rect::from_min_size(pos2(row.right() - wide - 8.0, row.top() + 8.0), vec2(wide, 32.0));
            let text = web::cut(ui.painter(), &t!("{name} is already in your Steam library", name = d.name), w::font(16.0), Color32::WHITE, button.left() - row.left() - 32.0);
            s::galley(ui.painter(), row.left_center() + vec2(16.0, 0.0), Align::Min, text, Color32::WHITE);
            if web::button_at(ui, "library", button, label, Look::Buy).clicked() {
                ctx.navigate("library", Some(id.to_string()));
            }
        }
        if let Some(demo_id) = d.demo.filter(|_| !owned) {
            let (name, systems) = demo.map_or_else(|| (format!("{} Demo", d.name), d.platforms), |i| (i.name.clone(), i.platforms));
            self.demo(ui, ctx, demo_id, &name, systems);
        }
        // Nothing is left to buy or to add.
        if owned && d.is_free {
            ui.add_space(20.0);
            return 32.0;
        }
        // Demos and soundtracks name a game too, but do without it.
        if let Some((base, name)) = d.base_game.as_ref().filter(|_| d.kind == "dlc") {
            let text = t!("This content requires the base game {name} on Steam in order to play.", name = name);
            let colors = [0x481746, 0xa554b1].map(|c| hex(c).gamma_multiply(0.8));
            if notice(ui, colors, t!("Downloadable Content|store"), Some((text, name))) {
                self.open(View::App(*base));
            }
            ui.add_space(2.0);
        }
        let presale = d.coming_soon && !d.is_free && d.package_id.is_some();
        if d.coming_soon {
            self.release_box(ui, ctx, id, d, until, presale);
            if !presale {
                return 28.0;
            }
        }
        let free = d.is_free && !d.coming_soon;
        let name = main.map_or(&d.name, |m| &m.0);
        let title = match () {
            _ if free => t!("Play {name}", name = d.name),
            _ if presale => t!("Pre-Purchase {name}", name = name),
            _ if d.package_id.is_none() => d.name.clone(),
            _ => t!("Buy {name}", name = name),
        };
        let price = main.map(|m| &m.1).or(d.price.as_ref());
        let reduced = price.filter(|p| p.discount > 0);
        let under = if reduced.is_none() && d.package_id.is_none() && !free { t!("Unavailable in your Region") } else { "" };
        let height = 34.0 + reduced.map_or(if under.is_empty() { 31.0 } else { 58.0 }, |p| sale_end(48.0, p));
        let rect = ware(ui, BOX, height, GAP, &Ware { name: &title, systems: d.platforms, ..Default::default() });
        if let Some(price) = reduced {
            sale(ui, rect.min + vec2(16.0, 48.0), price, ends);
        }
        let under = web::cut(ui.painter(), under, w::font(13.0), web::LINK, rect.width() - 32.0);
        s::galley(ui.painter(), rect.min + vec2(16.0, 48.0), Align::Min, under, web::LINK);
        let corner = pos2(rect.right() - 16.0, rect.bottom() + 17.0);
        if free {
            let pending = self.free_pending == Some(id);
            let price = store::Price { final_: Some(0), ..Default::default() };
            let label = if pending { t!("Adding…") } else { t!("Add to library") };
            if web::purchase(ui, "free", corner, Some(&price), label, Look::Buy).clicked() && !pending {
                self.free_pending = Some(id);
                ctx.send(Command::RequestFreeLicense { app_id: id });
            }
            return GAP;
        }
        let Some(package) = d.package_id.filter(|_| !d.is_free) else { return GAP };
        if let Some(cents) = d.price.as_ref().and_then(|p| p.final_) {
            self.log_price(id, cents);
        }
        let article = Article::Package(package);
        // Having the game does not mean having the edition that is sold in its place.
        // "Civilization® VI" and "Civilization VI" are the same, though.
        let plain = |name: &str| name.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "");
        let owned = if plain(name) == plain(&d.name) { owned } else { self.owns(ctx.state, article, &[]) };
        let there = in_cart(ctx, article);
        let label = if there { t!("In cart|steam") } else { t!("Add to cart|steam") };
        if web::purchase(ui, "buy", corner, price, label, Look::Buy).clicked() {
            let price = price.map(shown);
            let popup = more::CartPopup { app: id, article, name: name.clone(), art: d.header.clone(), price, owned, waiting: true };
            self.buy(ctx, popup, there);
        }
        GAP
    }

    /// A box for each edition and bundle, 28 apart, and the way to the rest of the `bundles`.
    fn offers(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, list: &[&Offer], bundles: usize) {
        for offer in list {
            self.offer_box(ui, ctx, offer);
        }
        let shown = list.iter().filter(|o| matches!(o.article, Article::Bundle(_))).count();
        if bundles > shown {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            if web::link_at(ui, "bundles", row.left_center(), &t!("See all {n} bundles", n = bundles), w::font(13.0), Color32::WHITE).clicked() {
                crate::links::open_http(&format!("https://store.steampowered.com/bundlelist/{id}"));
            }
        }
        ui.add_space(GAP - 28.0);
    }

    /// One of them: what it holds, what of it is in the library, and the price of the rest.
    fn offer_box(&mut self, ui: &mut Ui, ctx: &mut Ctx, o: &Offer) {
        let owned = |app: AppId| self.owned.contains(&app);
        let your = o.your_price(owned);
        let (have, missing): (Vec<&OfferPart>, Vec<&OfferPart>) = o.parts.iter().partition(|p| p.is_owned(owned));
        let count = o.parts.len();
        let bundle = matches!(o.article, Article::Bundle(_));
        // Steam counts for the bundles that can be completed. The others name what they hold, when that is more than one thing.
        let counts = bundle && !o.as_set && count > 0;
        let names = !counts && count > 1;
        let reduced = o.price.as_ref().filter(|p| p.discount > 0 && !bundle);
        let pct = o.bundle_pct;
        let lines = match &your {
            _ if !counts => Vec::new(),
            YourPrice::OwnAll => vec![format!("{} {}", t!("Collection Complete!"), t!("You own {n} of the {total} items in this collection.", n = count, total = count))],
            YourPrice::Complete { missing, .. } | YourPrice::InCart { missing } => {
                let mut lines = vec![
                    t!("You already own {n} of the {total} items in this bundle.", n = count - missing, total = count),
                    t!("Buy this bundle to save {percent}% off the {n} items you don't yet have!", percent = pct, n = missing),
                ];
                if matches!(your, YourPrice::InCart { .. }) {
                    lines.push(t!("Steam works out the price of the other items in your cart.").to_owned());
                }
                lines
            }
            _ if pct == 0 => vec![t!("Buy this bundle to get all {n} items!", n = count)],
            _ => vec![t!("All {n} items cost {percent}% less in this bundle!", percent = pct, n = count)],
        };
        let whole = self.steam.game.whole.contains(&o.article);
        let width = ui.available_width() - 32.0;
        let text = if names { contents(&o.parts, whole) } else { Linked::new() };
        let rows = if names { flow(ui.painter(), &text, count, None, width).rows.len() } else { lines.len() };
        let pictures = counts || names && !bundle;
        let text_end = 42.0 + 19.0 * rows as f32;
        let bottom = if pictures { text_end + 65.0 } else if rows > 0 { text_end } else { 31.0 };
        // A lower price is told under what is in the box.
        let told = if names { bottom + 11.0 } else { 48.0 };
        let height = reduced.map_or(bottom, |p| sale_end(told, p)) + 34.0;
        let title = if o.presale { t!("Pre-Purchase {name}", name = o.name) } else { t!("Buy {name}", name = o.name) };
        let started = counts && !have.is_empty() && !missing.is_empty();
        let rect = ware(ui, BOX, height, 28.0, &Ware { name: &title, systems: o.platforms, music: o.music, bundle: counts, started });
        for (i, line) in lines.iter().enumerate() {
            let text = web::cut(ui.painter(), line, w::font(13.0), web::GREY, width);
            s::galley(ui.painter(), rect.min + vec2(16.0, 51.5 + 19.0 * i as f32), Align::Min, text, web::GREY);
        }
        let mut open = None;
        if names && let Some(link) = linked(ui, ("holds", o.article), rect.min + vec2(16.0, 51.5), &text, count, width) {
            match o.parts.get(link) {
                Some(part) => open = part.apps.first().copied(),
                None if whole => _ = self.steam.game.whole.remove(&o.article),
                None => _ = self.steam.game.whole.insert(o.article),
            }
        }
        if pictures {
            // Only the strip of a bundle reaches over both edges of the text.
            let strip = Rect::from_min_size(rect.min + vec2(10.0, text_end + 8.0), vec2(rect.width() - if bundle { 20.0 } else { 26.0 }, 57.0));
            open = self.capsules(ui, o.article, strip, missing.into_iter().chain(have)).or(open);
        }
        if let Some(price) = reduced {
            sale(ui, rect.min + vec2(16.0, told), price, o.ends);
        }
        if let Some(app) = open {
            self.open(View::App(app));
        }

        // What the account has already can only be given away, and so can a set that it has a part of.
        let give = match o.article {
            Article::Package(_) => self.owns(ctx.state, o.article, &[]),
            Article::Bundle(_) => matches!(your, YourPrice::OwnAll | YourPrice::WholeSet),
        };
        let refused = give && !o.giftable;
        let price = match &your {
            YourPrice::Complete { price, .. } => Some(price),
            YourPrice::InCart { .. } => None,
            _ => o.price.as_ref().filter(|_| !refused),
        };
        let there = in_cart(ctx, o.article);
        let label = match () {
            _ if there => t!("In cart|steam"),
            _ if give && !refused => t!("Purchase as a gift|store"),
            _ => t!("Add to cart|steam"),
        };
        let mut place = ui.new_child(egui::UiBuilder::new().id_salt(("offer", o.article)));
        if refused && !there {
            place.disable();
        }
        let corner = pos2(rect.right() - 16.0, rect.bottom() + 17.0);
        let (resp, more) = web::purchase_beside(&place, "buy", corner, price, pct, label, Look::Buy, |corner| {
            let (label, page) = match o.article {
                Article::Bundle(id) => (t!("Bundle info"), format!("https://store.steampowered.com/bundle/{id}/")),
                Article::Package(id) => (t!("View info|store"), format!("https://store.steampowered.com/sub/{id}/")),
            };
            // An edition of one thing has nothing more to tell.
            (bundle || count != 1).then(|| (web::purchase(ui, ("offer-info", o.article), corner, None, label, Look::Info), page))
        });
        if let Some((resp, page)) = more
            && resp.clicked()
        {
            crate::links::open_http(&page);
        }
        let resp = match &your {
            _ if refused => resp.on_disabled_hover_text(t!("Your account can't buy this: some or all of it is in your library, and Steam doesn't sell it as a gift.")),
            _ if give => resp.on_hover_text(t!("Your account can't buy this for itself: some or all of it is in your library. You can buy it as a gift for a friend.")),
            YourPrice::Complete { .. } => resp.on_hover_text(t!("Estimated price. Steam sets the final one in your cart.")),
            _ => resp,
        };
        if resp.clicked() {
            // The estimate stays on this page: the cart has Steam's own price.
            let price = price.filter(|_| !matches!(your, YourPrice::Complete { .. })).map(shown);
            let app = o.parts.first().and_then(|p| p.apps.first()).map_or(0, |app| more::one_app(o.article, &[*app]));
            self.buy(ctx, more::CartPopup { app, article: o.article, name: o.name.clone(), art: o.art.clone(), price, owned: give, waiting: true }, there);
        }
    }

    /// The small pictures of what an offer holds: of a bundle at most nine, of
    /// an edition six. Many lie over each other. Returns the game that was clicked.
    fn capsules<'a>(&mut self, ui: &mut Ui, article: Article, strip: Rect, parts: impl Iterator<Item = &'a OfferPart>) -> Option<AppId> {
        ui.painter().rect_filled(strip, web::SQUARE, Color32::from_black_alpha(128));
        let strip = strip.shrink(6.0);
        let bundle = matches!(article, Article::Bundle(_));
        let parts: Vec<&OfferPart> = parts.take(if bundle { 9 } else { 6 }).collect();
        let step = match parts.len() {
            n @ 6.. if bundle => strip.width() / n as f32,
            5.. if !bundle => 90.0,
            _ if bundle => 125.0,
            _ => 124.0,
        };
        let size = vec2(120.0, 45.0);
        let place = |i: usize| Rect::from_min_size(strip.min + vec2((step * i as f32).round(), 0.0), size);
        // What does not fit is cut at the edge of the strip.
        let mut inside = ui.new_child(egui::UiBuilder::new().id_salt(("strip", article)).max_rect(strip));
        inside.set_clip_rect(strip.intersect(ui.clip_rect()));
        // From left to right for the keyboard. A picture takes the clicks where the one before it does not cover it.
        let spots: Vec<Response> = parts
            .iter()
            .enumerate()
            .map(|(i, part)| {
                let covered = if i > 0 { place(i - 1).right() } else { strip.left() };
                web::spot(&inside, ("capsule", article, i), place(i).with_min_x(place(i).left().max(covered)), &part.name)
            })
            .collect();
        // The first one lies on top, and the one under the pointer over all of them.
        let lifted = spots.iter().position(|r| r.hovered() || r.has_focus());
        for i in (0..parts.len()).rev().filter(|i| Some(*i) != lifted).chain(lifted) {
            let (part, resp) = (parts[i], &spots[i]);
            let mut rect = place(i);
            if step < size.x {
                let up = lifted == Some(i);
                if up && bundle && i > 0 {
                    rect = rect.translate(vec2(if i + 1 == parts.len() { -25.0 } else { 5.0 }, 0.0));
                }
                let (offset, blur) = if up { ([0, 4], 10) } else { ([2, 0], 5) };
                inside.painter().add(egui::Shadow { offset, blur, spread: 0, color: Color32::BLACK }.as_shape(rect, web::SQUARE));
            }
            let app = part.apps.first().copied().unwrap_or(0);
            let have = part.is_owned(|app| self.owned.contains(&app));
            let shown = app != 0 && self.safe(app) == Some(true) && !part.art.is_empty() && w::paint_cover(&inside, rect, &part.art, web::SQUARE);
            let p = inside.painter();
            if !shown {
                p.rect_filled(rect, web::SQUARE, hex(0x0f1a26));
                let name = web::cut(p, &part.name, w::font(11.0), web::GREY, rect.width() - 12.0);
                s::galley(p, rect.center(), Align::Center, name, web::GREY);
            }
            if have {
                p.rect_filled(rect, web::SQUARE, Color32::from_black_alpha((153.0 - 102.0 * web::over(&inside, resp)) as u8));
            }
            web::mark_square(&inside, rect.translate(vec2(0.0, 8.0)), if have { Mark::Owned } else { self.steam_mark(app) });
            s::focus(ui, resp, rect.intersect(strip), web::SQUARE);
        }
        let mut open = None;
        for (part, resp) in parts.iter().zip(spots) {
            if resp.on_hover_text(&part.name).clicked() {
                open = part.apps.first().copied();
            }
        }
        open
    }

    /// Add a copy to the cart, or show those that are `there`.
    fn buy(&mut self, ctx: &mut Ctx, popup: more::CartPopup, there: bool) {
        if there {
            self.cart_popup = Some(more::CartPopup { waiting: false, ..popup });
        } else {
            self.add_to_cart(ctx, popup);
        }
    }

    /// The add-ons of the game with their prices: five, or all once they were asked for.
    /// False when there are none.
    #[allow(clippy::too_many_arguments)]
    fn addons(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, demo: Option<AppId>, items: &[QueryItem], total: usize, page: &Page, first: Option<&(AppId, String)>) -> bool {
        const FOLDED: usize = 5;
        let all = ready(&self.steam.game.now.addons, id);
        let mut list: Vec<&QueryItem> = all.as_deref().unwrap_or(items).iter().filter(|i| i.app_id != id && Some(i.app_id) != demo && self.shown_now(i.app_id)).collect();
        if list.is_empty() {
            return false;
        }
        // The one that Steam puts first has a picture, and mostly a word that says why.
        if let Some(at) = first.and_then(|f| list.iter().position(|i| i.app_id == f.0)) {
            list[..=at].rotate_right(1);
        }
        let folded = all.is_none() && total > FOLDED;
        if folded {
            list.truncate(FOLDED);
        }
        let more = t!("Browse all ({n})", n = web::count(total as u64));
        ui.add_space(-2.0);
        let title = if page.kind == SOFTWARE { t!("Content for this software") } else { t!("Content for this game") };
        if web::section(ui, title, Some(more.as_str())) {
            crate::links::open_http(&format!("https://store.steampowered.com/dlc/{id}/"));
        }
        // Its rows begin right under the line.
        ui.add_space(-7.0);
        let shown = list.len();
        // Steam can name an add-on twice, so its place is a part of the id.
        for (place, item) in list.into_iter().enumerate() {
            let big = first.filter(|f| place == 0 && f.0 == item.app_id);
            // A row is as high as its price, with 4 above and below.
            let cut = !self.owned.contains(&item.app_id) && item.package_id.is_some() && item.price.discount > 0 && item.price.lowest.is_none();
            let high = if big.is_some() { 77.0 } else if cut { 23.0 } else { 25.0 };
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), high + 1.0), Sense::hover());
            if !ui.is_rect_visible(row) {
                continue;
            }
            let row = row.with_max_y(row.bottom() - 1.0);
            let resp = web::spot(ui, ("addon", place, item.app_id), row, &item.name);
            let k = web::over(ui, &resp);
            let p = ui.painter();
            w::gradient(p, row, w::mix(hex(0x3e4a57), web::LINK, 0.4 * k), w::mix(hex(0x576573), web::LINK, 0.4 * k), true);
            let label = web::price_text(&item.price);
            let mut edge = row.right() - 9.0;
            if self.owned.contains(&item.app_id) {
                edge = s::line(p, pos2(edge, row.center().y), Align::Max, t!("In library"), w::font(12.0), web::LINK).left();
            } else if label.is_empty() || (item.package_id.is_none() && !item.is_free) {
                // What is sold in a bundle only has no price of its own.
                edge = s::line(p, pos2(edge, row.center().y), Align::Max, t!("N/A"), w::font(12.0), Color32::WHITE).left();
            } else if item.price.discount == 0 {
                edge = s::line(p, pos2(edge, row.center().y), Align::Max, &label, w::font(12.0), Color32::WHITE).left();
            } else {
                let old = web::before(&item.price);
                let size = |text: &str| p.layout_no_wrap(text.to_owned(), w::font(11.0), Color32::WHITE).size().x;
                let wide = size(&label) + old.as_deref().map_or(0.0, |old| size(old) + 4.0) + 10.0;
                let block = Rect::from_center_size(row.center(), vec2(0.0, if cut { 15.0 } else { 17.0 }));
                let block = Rect::from_x_y_ranges((edge - wide).round()..=edge, block.y_range());
                p.rect_filled(block, web::SQUARE, Color32::BLACK);
                let left = s::line(p, block.right_center() - vec2(5.0, 0.0), Align::Max, &label, w::font(11.0), Color32::WHITE).left();
                if let Some(old) = old {
                    web::old_price(p, pos2(left - 4.0, block.center().y), &old, 11.0, hex(0x8b929a));
                }
                edge = block.left();
                if item.price.lowest.is_some() {
                    let green = Rect::from_min_max(pos2(edge - 17.0, block.top()), block.left_bottom());
                    web::sale_tag(p, green, 15.0, web::OFFER, web::OFFER_TEXT);
                    edge = green.left();
                } else {
                    let text = p.layout_no_wrap(format!("-{}%", item.price.discount), w::font_medium(12.0), hex(0xbeee11));
                    let green = Rect::from_min_max(pos2((edge - text.size().x - 8.0).round(), block.top()), block.left_bottom());
                    p.rect_filled(green, web::SQUARE, hex(0x4c6b22));
                    s::galley(p, green.center(), Align::Center, text, hex(0xbeee11));
                    edge = green.left();
                }
            }
            let mut at = row.left_center() + vec2(12.0, 0.0);
            if let Some((_, word)) = big {
                let picture = Rect::from_min_size(row.min + Vec2::splat(4.0), vec2(184.0, 69.0));
                w::paint_cover_first(ui, picture, &[item.small.as_deref().unwrap_or(&item.header), &item.header], web::SQUARE);
                at.x = picture.right() + 8.0;
                if !word.is_empty() {
                    let words = s::capitals(p, word, w::font(11.0), 1.0, Color32::WHITE);
                    let flag = Rect::from_min_size(pos2(at.x, row.top() + 22.0), vec2(words.size().x + 8.0, 16.0));
                    p.rect_filled(flag, CornerRadius::same(3), hex(0x417a9b));
                    s::galley(p, flag.left_center() + vec2(4.0, 0.0), Align::Min, words, Color32::WHITE);
                    at.y = row.top() + 49.0;
                }
            }
            let color = w::mix(hex(0xa8b2ba), Color32::WHITE, k);
            let name = web::cut(p, &item.name, w::font(12.0), color, edge - at.x - 12.0);
            s::galley(p, at, Align::Min, name, color);
            if resp.clicked() {
                self.open(View::App(item.app_id));
            }
        }
        let asking = matches!(&self.steam.game.now.addons, Some((of, slot)) if *of == id && matches!(*slot.lock().unwrap(), Load::Loading));
        if !folded {
            self.all_addons(ui, ctx, page);
        } else if self.unfold_addons(ui, shown, total) && !asking {
            self.steam.game.now.addons = if total <= ADDONS {
                self.steam.game.now.items.clone()
            } else {
                let (api, ids) = (self.api.clone(), self.details(id).map(|d| d.dlc.clone()).unwrap_or_default());
                Some((id, self.fetch(async move { api.items(&ids).await.map(Arc::from) })))
            };
        }
        ui.add_space(52.0);
        true
    }

    /// The line under the first add-ons: how many there are, and a button for the rest.
    fn unfold_addons(&mut self, ui: &mut Ui, shown: usize, total: usize) -> bool {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
        let words = s::capitals(ui.painter(), t!("See All|addons"), w::font(10.0), 0.0, Color32::PLACEHOLDER);
        let button = row.with_min_x(row.right() - words.size().x - 44.0);
        let resp = web::spot(ui, "all add-ons", button, t!("See All|addons"));
        let k = web::over(ui, &resp);
        let p = ui.painter();
        let ground = |to: u32| w::mix(web::LINK.gamma_multiply(0.1), hex(to), k);
        w::gradient(p, button, ground(0x67c1f5), ground(0x417a9b), true);
        let color = w::mix(hex(0xc5c3c2), Color32::WHITE, k);
        s::galley(p, button.left_center() + vec2(13.0, 0.0), Align::Min, words, color);
        let tip = pos2(button.right() - 20.0, button.center().y + 2.0);
        p.add(egui::Shape::convex_polygon(vec![tip - vec2(4.0, 4.0), tip + vec2(4.0, -4.0), tip], color, Stroke::NONE));
        let count = s::capitals(p, &t!("showing 1 - {shown} of {all}", shown = shown, all = web::count(total as u64)), w::font(10.0), 0.0, hex(0x3c6180));
        s::galley(p, pos2(button.left() - 9.0, row.center().y), Align::Max, count, hex(0x3c6180));
        resp.clicked()
    }

    /// The button that puts every add-on in the cart that the account does not have.
    fn all_addons(&mut self, ui: &mut Ui, ctx: &mut Ctx, page: &Page) {
        let missing: Vec<u32> = page.addons.iter().copied().filter(|p| !ctx.state.packages.contains(p)).collect();
        if missing.is_empty() || ctx.state.steam_id == 0 {
            return;
        }
        // Steam sends the price of all of them only.
        let price = page.addons_price.clone().filter(|_| missing.len() == page.addons.len());
        let price = price.map(|text| store::Price { final_: Some(1), formatted: Some(text), ..Default::default() });
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let corner = pos2(row.right(), row.bottom() - 2.0);
        if web::purchase(ui, "all addons", corner, price.as_ref(), t!("Add all DLC to Cart"), Look::Buy).clicked() {
            let there = |package: u32| in_cart(ctx, Article::Package(package));
            let ask: Vec<u32> = missing.into_iter().filter(|p| !there(*p)).collect();
            for package in ask {
                ctx.send(Command::CartAdd { article: Article::Package(package), gift: false, gift_to: None });
            }
            self.open(View::Cart);
        }
    }

    /// Whether the content filter lets `id` through as far as is known.
    fn shown_now(&mut self, id: AppId) -> bool {
        self.safe(id) != Some(false)
    }

    /// The last two announcements as cards. A click opens one over the page, as Steam does.
    fn game_news(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: AppId) {
        let Some(news) = ready(&self.steam.game.now.news, id).filter(|n| !n.is_empty()) else { return };
        let all = |ctx: &mut Ctx| ctx.navigate("hub", Some(format!("{id}/news")));
        if web::section(ui, t!("Recent events & announcements"), Some(t!("View all|store"))) {
            all(ctx);
        }
        let wide = ((ui.available_width() - 8.0) / 2.0).floor();
        let high = (wide * 0.5622).round();
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), high + 109.0), Sense::hover());
        for (i, event) in news.iter().take(2).enumerate() {
            let card = Rect::from_min_size(row.min + vec2((wide + 8.0) * i as f32, 0.0), vec2(wide, row.height()));
            let resp = web::spot(ui, ("news", i), card, &event.title);
            let k = web::over(ui, &resp);
            let p = ui.painter();
            // The shadow falls to the right and down, and ends with the row.
            let seen = p.with_clip_rect(ui.clip_rect().intersect(Rect::from_min_max(row.min, row.max + vec2(0.0, 12.0))));
            seen.add(egui::Shadow { offset: [4, 4], blur: 10, spread: 0, color: Color32::from_black_alpha(80) }.as_shape(card, CornerRadius::same(4)));
            p.rect_filled(card, CornerRadius::same(4), w::mix(hex(0x25272c), hex(0x363940), k));
            let picture = card.with_max_y(card.top() + high);
            let own = model::art::header(id);
            let pictures: Vec<&str> = [event.capsule.as_deref(), event.header.as_deref(), Some(own.as_str())].into_iter().flatten().collect();
            // A little of the picture's colors lies under the words.
            // It is blurred at twice its size, which halves the blur.
            if let Some(soft) = w::blurred_texture(ui, pictures[0], 2.0 * card.size()) {
                let shade = egui::epaint::RectShape::filled(card, CornerRadius::same(4), Color32::WHITE.gamma_multiply(0.18));
                p.add(shade.with_texture(soft.id, w::cover_uv(soft.size, card.size())));
            }
            let top = CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
            if !w::paint_cover_first(ui, picture, &pictures, top) {
                w::skeleton(ui, t, picture, top);
            }
            let title = web::cut(p, &event.title, w::font(15.0), Color32::WHITE, wide - 24.0);
            s::galley(p, pos2(card.left() + 12.0, picture.bottom() + 23.0), Align::Min, title, Color32::WHITE);
            if event.time > 0 {
                s::line(p, pos2(card.left() + 12.0, card.bottom() - 21.0), Align::Min, &day_in_words(event.time), w::font(13.0), web::GREY);
            }
            if resp.clicked() {
                self.steam.game.post = Some(event.clone());
            }
        }
        // The last one that changed the game can be older than those two.
        let update = news.iter().find(|n| n.kind.is_update());
        if let Some(update) = update {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
            glyphs::paint(ui, Rect::from_center_size(row.min + vec2(10.0, 23.0), Vec2::splat(16.0)), glyphs::RELOAD, Color32::WHITE);
            let label = t!("See all updates (Latest: {date})", date = day_month(update.time));
            let wide = ui.painter().layout_no_wrap(label.clone(), w::font(12.0), Color32::WHITE).size().x + 32.0;
            let button = Rect::from_min_size(row.min + vec2(30.0, 8.0), vec2(wide.round(), 29.0));
            if web::button_at(ui, "updates", button, &label, Look::Line).clicked() {
                all(ctx);
            }
        }
        ui.add_space(if update.is_some() { 34.0 } else { 37.0 });
        if let Some(post) = &self.steam.game.post
            && show_post(ui.ctx(), t, id, post)
        {
            self.steam.game.post = None;
        }
    }

    /// The round-up of the reviews and the first of them. The whole list is a window.
    fn game_reviews(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, d: &Details) {
        let owned = self.owned.contains(&id);
        let filter = model::ReviewFilter::default();
        if self.steam.game.reviews != Some(id) {
            self.steam.game.reviews = Some(id);
            ask_friends(ctx, id);
            if ctx.state.account != "demo" && !ctx.state.app_reviews.contains_key(&(id, filter)) {
                ctx.send(Command::LoadAppReviews { app_id: id, language: i18n::language().steam_name().into(), cursor: None, filter });
            }
        }
        web::section(ui, &t!("User reviews for {name}", name = d.name), None);
        let info = self.browse_info(id);
        let mut open = None;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::hover());
        let head = head.with_max_y(head.bottom() - 16.0);
        ui.painter().rect_filled(head, web::SQUARE, Color32::from_black_alpha(50));
        if let Some(r) = info.as_ref().and_then(|i| i.reviews.as_ref()) {
            let p = ui.painter();
            s::line(p, head.min + vec2(12.0, 19.0), Align::Min, t!("Overall reviews:"), w::font(12.0), web::GREY);
            let end = s::line(p, head.min + vec2(12.0, 41.0), Align::Min, &i18n::tr_dyn(&r.label), w::font_medium(16.0), class_color(r.score)).right();
            s::line(p, pos2(end + 6.0, head.top() + 41.0), Align::Min, &t!("({n} reviews)", n = web::count(r.count)), w::font(12.0), web::GREY);
        }
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(head.shrink2(vec2(12.0, 14.0))).layout(Layout::right_to_left(Align::Min)));
        right.spacing_mut().item_spacing.x = 8.0;
        if web::button(&mut right, t!("Read reviews"), Look::Tint).clicked() {
            open = Some(false);
        }
        if owned && web::button(&mut right, t!("Write a review"), Look::Buy).clicked() {
            open = Some(true);
        }
        if let Some(Ok(reviews)) = ctx.state.app_reviews.get(&(id, filter)) {
            for review in reviews.items.iter().take(4) {
                let author = ctx.state.persona(review.author);
                let number = votable(review, ctx.state.steam_id);
                let mine = number.and_then(|n| ctx.state.review_votes.get(&n).copied());
                let waits = number.is_some_and(|n| self.steam.game.votes.waits(n));
                if let (Some(number), Some(vote)) = (number, review_box(ui, &author, review, number.is_some(), mine, waits)) {
                    self.steam.game.votes.cast(ctx, number, vote);
                }
            }
            let words = t!("Browse all {n} reviews", n = web::count(info.as_ref().and_then(|i| i.reviews.as_ref()).map_or(reviews.total.into(), |r| r.count)));
            if !reviews.items.is_empty() {
                let wide = ui.painter().layout_no_wrap(words.clone(), w::font(12.0), Color32::WHITE).size().x;
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                if web::link_at(ui, "all reviews", row.center() - vec2(wide / 2.0, 0.0), &words, w::font(12.0), Color32::WHITE).clicked() {
                    open = Some(false);
                }
            }
        }
        if let Some(write) = open {
            self.reviews = Some(crate::builtin::reviews::ReviewWindow::new(id, &d.name, owned, write));
        }
    }

    // ---------- right column ----------

    #[allow(clippy::too_many_arguments)]
    fn game_side(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: AppId, d: &Details, page: &Page, around: &Around) {
        self.interest(ui, t, ctx, id, d, around);
        self.features(ui, id, d, page, around);
        self.language_table(ui, id, &languages(&d.languages), page);
        self.deck_box(ui, t, &d.name, page);
        self.rating_box(ui, page);
        self.achievement_box(ui, id, d);
        self.points_items(ui, id, around);
        self.about(ui, ctx, id, d, page);
        self.embed_box(ui, ctx, id);
        if let Some(score) = d.metacritic {
            self.metacritic_box(ui, score, page.metacritic.as_deref());
        }
        self.awards_box(ui, t, id, around);
    }

    /// Four items of the game in the Points Shop, and the way to all of them.
    fn points_items(&mut self, ui: &mut Ui, id: AppId, around: &Around) {
        if around.rewards.is_empty() {
            return;
        }
        let mut open = false;
        dark(ui, 16.0, |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
            s::line(ui.painter(), head.min + vec2(0.0, 7.0), Align::Min, t!("Points Shop Items Available"), w::font(12.0), web::GREY);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 78.0), Sense::hover());
            let side = (row.width() / 5.0 - 4.0).round();
            let tile = |i: usize| Rect::from_min_size(pos2((row.left() + (row.width() - side) / 4.0 * i as f32).round(), row.top()), Vec2::splat(side));
            for (i, (name, picture)) in around.rewards.iter().take(4).enumerate() {
                let resp = web::spot(ui, ("points", i), tile(i), name);
                ui.painter().rect_filled(tile(i), web::SQUARE, Color32::BLACK);
                w::paint_cover(ui, tile(i), picture, web::SQUARE);
                open |= resp.on_hover_text(name).clicked();
            }
            if around.rewards_total > 4 {
                let label = t!("View all ({n})|store", n = web::count(around.rewards_total));
                open |= facts::all_tile(ui, "points-all", tile(4), &label);
            }
        });
        if open {
            self.open_points_game(id);
        }
    }

    /// Why the game could be of interest: what Steam knows from the account.
    fn interest(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, id: AppId, d: &Details, around: &Around) {
        let info = self.browse_info(id);
        let front = self.front_data().and_then(Result::ok);
        let seller = front.iter().flat_map(|f| &f.1).any(|s| s.id == "top_sellers" && s.items.iter().any(|i| i.app_id == id));
        let minutes = ctx.local.games.iter().find(|g| g.app_id == id).and_then(|g| g.playtime_minutes).filter(|m| *m > 0);
        // A tick, a warning or a note; the text; its end in blue with the page behind it.
        let mut rows: Vec<(i8, String, Option<(String, bool)>)> = Vec::new();
        // Two games like this one with the time that was spent in them.
        let account = ctx.state.player_games.get(&ctx.state.steam_id).and_then(|g| g.as_ref().ok());
        let played = |app: AppId| {
            let here = ctx.local.games.iter().find(|g| g.app_id == app).and_then(|g| g.playtime_minutes);
            here.or_else(|| Some(account?.iter().find(|g| g.app_id == app)?.playtime_minutes))
        };
        let similar: Vec<(AppId, u64)> = around.similar.iter().flat_map(|row| &row.apps).filter_map(|app| Some((*app, played(*app).filter(|m| *m >= 60)?))).take(2).collect();
        if let Some(minutes) = minutes {
            rows.push((0, t!("You've played {time}", time = ui::playtime(minutes)), None));
        }
        if let Some(r) = info.as_ref().and_then(|i| i.reviews.as_ref()) {
            rows.push((mood(r.score), t!("User reviews:|store").to_owned(), Some((i18n::tr_dyn(&r.label), false))));
        }
        if self.steam.wished.contains(&id) {
            rows.push((1, t!("Already on").to_owned(), Some((t!("your wishlist").to_owned(), true))));
        }
        if seller {
            rows.push((1, t!("In the Top Sellers").to_owned(), None));
        }
        if d.coming_soon {
            rows.push((0, t!("Not released yet").to_owned(), None));
        }
        // Friends under a line of text: who recommends the game, then who is in it.
        let liked = ctx.state.friend_reviews.get(&id).and_then(|r| r.as_ref().ok()).into_iter().flatten().filter(|r| r.recommended);
        let liked: Vec<model::Persona> = liked.map(|r| ctx.state.persona(r.author)).collect();
        let playing: Vec<model::Persona> = ctx.state.friends_playing(id).into_iter().cloned().collect();
        let words = if liked.len() == 1 { t!("Recommended by 1 friend").to_owned() } else { t!("Recommended by {n} friends", n = liked.len()) };
        let of = ctx.state.friends_of_game(id);
        let persons = |list: Vec<client::game_page::PlayTime>| -> Vec<model::Persona> { list.into_iter().map(|t| ctx.state.persona(t.steam_id)).collect() };
        let want = persons(of.wishlist);
        let own = persons([of.playing, of.recent, of.earlier, of.own].concat());
        let some = |n: usize, one: &'static str, many: String| if n == 1 { one.to_owned() } else { many };
        let people = [
            (1, words, &liked),
            (0, t!("Friends playing right now: {n}", n = playing.len()), &playing),
            (2, some(want.len(), t!("<1 friend> wants this game:"), t!("<{n} friends> want this game:", n = want.len())), &want),
            (3, some(own.len(), t!("<1 friend> already owns this game:"), t!("<{n} friends> already own this game:", n = own.len())), &own),
        ];
        let groups = people.iter().filter(|g| !g.2.is_empty()).count();
        if rows.is_empty() && groups == 0 && similar.is_empty() {
            return;
        }
        // The wishlist, else the reviews.
        let mut view = None;
        let mut go = None;
        let known = ready(&self.steam.game.now.others, id);
        dark(ui, 0.0, |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
            s::line(ui.painter(), head.min + vec2(2.0, 18.0), Align::Min, t!("Is this a game for you?|store"), w::font(16.0), Color32::WHITE);
            let line = |ui: &Ui, y: f32| {
                let x = ui.max_rect().left() + 12.0;
                ui.painter().hline(x..=ui.max_rect().right(), y, Stroke::new(1.0, hex(0x20384a)));
            };
            let count = rows.len() + groups;
            if !similar.is_empty() {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 106.0), Sense::hover());
                sign(ui, Rect::from_center_size(pos2(row.left(), row.top() + 17.0), Vec2::splat(12.0)), 1);
                s::line(ui.painter(), row.min + vec2(12.0, 17.0), Align::Min, t!("You have played games like this one:"), w::font(13.0), web::GREY);
                for (i, (app, minutes)) in similar.iter().enumerate() {
                    let rect = Rect::from_min_size(row.min + vec2(12.0 + 131.0 * i as f32, 28.0), vec2(130.0, 49.0));
                    let name = ctx.state.apps.as_ref().and_then(|a| a.get(app)).map(|a| a.name.clone()).unwrap_or_default();
                    let resp = web::spot(ui, ("similar", *app), rect, &name);
                    // The small picture has the whole name in it.
                    let small = known.as_ref().and_then(|k| k.iter().find(|i| i.app_id == *app)?.small.as_deref());
                    let header = model::art::header(*app);
                    if !w::paint_cover_first(ui, rect, &[small.unwrap_or(&header), &header], web::SQUARE) {
                        w::skeleton(ui, t, rect, web::SQUARE);
                    }
                    s::line(ui.painter(), pos2(rect.left(), rect.bottom() + 10.0), Align::Min, &t!("{time} on record|store", time = ui::playtime(*minutes)), w::font(12.0), hex(0x5b6e7d));
                    if resp.on_hover_text(&name).clicked() {
                        go = Some(View::App(*app));
                    }
                }
                if count > 0 {
                    line(ui, row.bottom() - 1.0);
                }
            }
            for (i, (kind, text, link)) in rows.into_iter().enumerate() {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
                let at = Rect::from_center_size(pos2(row.left(), row.top() + 17.0), Vec2::splat(12.0));
                sign(ui, at, kind);
                let end = s::line(ui.painter(), pos2(row.left() + 12.0, row.top() + 17.0), Align::Min, &text, w::font(13.0), web::GREY).right();
                if let Some((blue, wishlist)) = link {
                    let resp = web::link_at(ui, ("why", i), pos2(end + 4.0, row.top() + 17.0), &blue, w::font(13.0), web::LINK);
                    if resp.clicked() {
                        view = Some(wishlist);
                    }
                }
                if i + 1 < count {
                    line(ui, row.bottom() - 1.0);
                }
            }
            for (i, (kind, text, people)) in people.iter().filter(|g| !g.2.is_empty()).enumerate() {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 82.0), Sense::hover());
                sign(ui, Rect::from_center_size(pos2(row.left(), row.top() + 17.0), Vec2::splat(12.0)), i8::from(*kind == 1));
                // What stands between the marks is blue.
                let mut x = row.left() + 12.0;
                for (i, part) in text.split(['<', '>']).enumerate() {
                    x = s::line(ui.painter(), pos2(x, row.top() + 17.0), Align::Min, part, w::font(13.0), if i % 2 == 1 { web::LINK } else { web::GREY }).right();
                }
                for (i, p) in people.iter().take(7).enumerate() {
                    let rect = Rect::from_min_size(row.min + vec2(12.0 + 44.0 * i as f32, 29.0), Vec2::splat(36.0));
                    let resp = web::spot(ui, ("friend", kind, p.steam_id), rect, &p.name);
                    ui.painter().rect_filled(rect, web::SQUARE, crate::shell::status_color(t, p));
                    w::image_or_skeleton(ui, t, rect.shrink(2.0), &model::art::avatar(p.avatar_hash.as_deref()), web::SQUARE);
                    if resp.on_hover_text(&p.name).clicked() {
                        match kind {
                            // Steam goes to the review; ours stand first in the list.
                            1 => view = Some(false),
                            _ => ctx.navigate("profile", Some(p.steam_id.to_string())),
                        }
                    }
                }
                if i + 1 < groups {
                    line(ui, row.bottom() - 1.0);
                }
            }
            ui.add_space(8.0);
        });
        match view {
            Some(true) => self.open(View::Wishlist),
            Some(false) => self.reviews = Some(crate::builtin::reviews::ReviewWindow::new(id, &d.name, self.owned.contains(&id), false)),
            None => {}
        }
        if let Some(view) = go {
            self.open(view);
        }
    }

    /// Title, genre and makers, then the links to other pages about the game.
    fn about(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, d: &Details, page: &Page) {
        let mut go: Option<(&str, String)> = None;
        dark(ui, 16.0, |ui| {
            let label = |ui: &mut Ui, label: &str| {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                pos2(s::line(ui.painter(), row.left_center(), Align::Min, &label.to_uppercase(), w::font(11.0), LABEL).right() + 4.0, row.center().y)
            };
            let plain = |ui: &mut Ui, name: &str, value: &str| {
                let at = label(ui, name);
                let text = web::cut(ui.painter(), value, w::font(12.0), web::GREY, ui.max_rect().right() - at.x);
                s::galley(ui.painter(), at, Align::Min, text, web::GREY);
            };
            plain(ui, t!("Title:|store"), &d.name);
            for (name, kind, list) in [(t!("Genre:"), "genre", &d.genres), (t!("Developer:|store"), "developer", &d.developers), (t!("Publisher:|store"), "publisher", &d.publishers)] {
                if !list.is_empty() {
                    let at = label(ui, name);
                    if let Some(i) = ui.push_id("side", |ui| names(ui, kind, at, 12.0, list)).inner {
                        go = Some((kind, list[i].clone()));
                    }
                }
            }
            if !page.franchises.is_empty() {
                let at = label(ui, t!("Franchise:|store"));
                if let Some(i) = ui.push_id("series", |ui| names(ui, "franchise", at, 12.0, &page.franchises)).inner {
                    go = Some(("franchise", page.franchises[i].clone()));
                }
            }
            plain(ui, t!("Release date:"), &d.release_date);
            if page.early_since > 0 {
                plain(ui, t!("Early Access Release Date:"), &ui::date(page.early_since));
            }
            ui.add_space(14.0);
            self.game_links(ui, ctx, id, d, page);
        });
        match go {
            Some(("genre", name)) => {
                if let Some(tag) = self.tag_by_name(&name) {
                    self.open_tag(tag);
                }
            }
            Some((kind, name)) => self.open_creator(kind, &name),
            None => {}
        }
    }
}

/// The banner of a game that is played much on Steam Decks: a night outdoors, drawn by us.
fn deck_banner(ui: &mut Ui, name: &str) {
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::hover());
    glyphs::paint(ui, Rect::from_center_size(head.min + vec2(8.0, 12.0), Vec2::splat(15.0)), glyphs::HANDHELD, Color32::WHITE);
    let title = s::capitals(ui.painter(), t!("Popular on Steam Deck"), w::font(14.0), 0.42, Color32::WHITE);
    s::galley(ui.painter(), head.min + vec2(20.0, 12.0), Align::Min, title, Color32::WHITE);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 125.0), Sense::hover());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    w::gradient(&p, rect, hex(0x14143a), hex(0x23204f), false);
    for i in 0..26 {
        // Stars anywhere, the same ones each time.
        let (x, y) = ((i * 133 % 372) as f32, (i * 17 % 68) as f32);
        p.circle_filled(rect.min + vec2(8.0 + x, 6.0 + y), if i % 4 == 0 { 1.4 } else { 0.8 }, hex(0xb7b4e6));
    }
    let hill = |x: f32, wide: f32, high: f32, color: Color32| {
        p.add(egui::Shape::convex_polygon(vec![pos2(rect.left() + x, rect.bottom()), pos2(rect.left() + x + wide / 2.0, rect.bottom() - high), pos2(rect.left() + x + wide, rect.bottom())], color, Stroke::NONE));
    };
    hill(-60.0, 260.0, 70.0, hex(0x1b1a46));
    hill(120.0, 330.0, 88.0, hex(0x201e50));
    // A tent, a fire before it.
    hill(215.0, 150.0, 72.0, hex(0x4b4796));
    hill(268.0, 44.0, 54.0, hex(0x17163f));
    for (wide, high, color) in [(30.0, 34.0, 0xe8622d), (19.0, 24.0, 0xf6a03a), (9.0, 13.0, 0xffe9a0)] {
        hill(150.0 - wide / 2.0, wide, high, hex(color));
    }
    glyphs::paint(ui, Rect::from_center_size(rect.left_center() + vec2(70.0, 12.0), Vec2::splat(56.0)), glyphs::HANDHELD, hex(0xfff0ad));
    let sand = hex(0xfff0ad);
    let place = Rect::from_min_max(pos2(rect.left() + rect.width() / 2.0, rect.top() + 14.0), pos2(rect.right() - 2.0, rect.top() + 53.0));
    p.rect_filled(place, web::SQUARE, sand);
    let words = web::cut(&p, t!("Play this game anywhere!"), w::font_bold(22.0), hex(0x18183e), place.width() - 12.0);
    s::galley(&p, place.center(), Align::Center, words, hex(0x18183e));
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = place.width() - 24.0;
    let text = t!("<{name}> is one of the most played games on Steam Deck!", name = name);
    for (i, part) in text.split(['<', '>']).enumerate() {
        let font = if i == 1 { w::font_bold(17.0) } else { w::font_medium(17.0) };
        job.append(part, 0.0, egui::TextFormat { line_height: Some(20.0), ..egui::TextFormat::simple(font, sand) });
    }
    let text = p.layout_job(job);
    p.galley(pos2(place.left() + 10.0, place.bottom() + 10.0), text, sand);
    p.rect_stroke(rect, web::SQUARE, Stroke::new(2.0, hex(0x2f4a5e)), egui::StrokeKind::Inside);
    ui.add_space(40.0);
}

/// An announcement in a window of its own over the page. True when it was closed.
fn show_post(ctx: &egui::Context, t: &Theme, id: AppId, post: &GameEvent) -> bool {
    let room = ctx.content_rect().size() - vec2(120.0, 160.0);
    let mut close = false;
    let shown = w::modal(ctx, egui::Id::unique("steam-store-post")).show(ctx, |ui| {
        let wide = room.x.min(780.0);
        ui.set_width(wide);
        s::dialog_title(ui, &post.title, false);
        if post.time > 0 {
            ui.label(w::text(ui::date(post.time), 13.0, web::GREY));
            ui.add_space(8.0);
        }
        egui::ScrollArea::vertical().id_salt(&post.gid).max_height(room.y - 120.0).show(ui, |ui| {
            let wide = wide - 20.0;
            if let Some(url) = &post.header {
                let (picture, _) = ui.allocate_exact_size(vec2(wide, (wide * 0.3).round()), Sense::hover());
                w::image_or_skeleton(ui, t, picture, url, web::SQUARE);
                ui.add_space(12.0);
            }
            blocks(ui, &reading(t), &post.body, wide);
        });
        let web = format!("https://store.steampowered.com/news/app/{id}/view/{}", post.gid);
        match s::dialog_buttons(ui, &[(t!("Close"), s::Look::Blue, true), (t!("View on Steam"), s::Look::Grey, true)]) {
            Some(0) => close = true,
            Some(_) => _ = crate::links::open_http(&web),
            None => {}
        }
    });
    close || shown.should_close()
}

/// One list of requirements. What is bold in it is the name of a line; Steam
/// writes that in a darker grey.
fn needs(ui: &mut Ui, t: &Theme, title: &str, list: &[Block]) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    s::line(ui.painter(), head.left_center(), Align::Min, &title.to_uppercase(), w::font(10.0), hex(0xbcc6cd));
    for block in list {
        let (Block::Bullet(runs) | Block::Paragraph(runs)) = block else {
            let wide = ui.available_width();
            blocks(ui, &reading(t), std::slice::from_ref(block), wide);
            continue;
        };
        let mut line = egui::text::LayoutJob::default();
        for (i, (text, bold)) in runs.iter().enumerate() {
            let format = egui::TextFormat { line_height: Some(18.0), ..egui::TextFormat::simple(w::font(12.0), if *bold { hex(0x61686d) } else { SOFT }) };
            line.append(text, if i > 0 { 4.0 } else { 0.0 }, format);
        }
        ui.add(egui::Label::new(line).wrap());
        ui.add_space(2.0);
    }
}

/// `t` with the lighter grey that Steam has for long texts.
fn reading(t: &Theme) -> Theme {
    Theme { text_dim: SOFT, ..t.clone() }
}

/// A label in small capitals and its value at a fixed distance, 18 high.
fn fact(ui: &mut Ui, label: &str, value: impl FnOnce(&mut Ui, Pos2)) -> Response {
    let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let end = s::line(ui.painter(), row.left_center(), Align::Min, &label.to_uppercase(), w::font(11.0), LABEL).right();
    value(ui, pos2((row.left() + 142.0).max(end + 10.0), row.center().y));
    resp
}

/// A green tick (1), a red cross (-1) or a yellow note (0).
fn sign(ui: &Ui, at: Rect, kind: i8) {
    match kind {
        1 => web::tick(ui.painter(), at, 2.2, hex(0x8bc53f)),
        -1 => glyphs::paint(ui, at.expand(1.0), glyphs::CLOSE, hex(0xc35c2c)),
        _ => glyphs::paint(ui, at.expand(1.0), glyphs::INFO, hex(0xf5c83c)),
    }
}

/// One review: who wrote it at the left, the verdict and the text at the right.
/// Returns the vote that was clicked, if you can vote on it. `mine` is the one you gave.
fn review_box(ui: &mut Ui, author: &model::Persona, review: &model::AppReview, voting: bool, mine: Option<ReviewVote>, waits: bool) -> Option<ReviewVote> {
    let whole = ui.available_rect_before_wrap();
    let ground = ui.painter().add(egui::Shape::Noop);
    let text = whole.with_min_x(whole.left() + 238.0).with_max_x(whole.right() - 9.0);
    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(text.translate(vec2(0.0, 9.0))).layout(Layout::top_down(Align::Min)));
    body.spacing_mut().item_spacing = Vec2::ZERO;
    let (head, _) = body.allocate_exact_size(vec2(body.available_width(), 40.0), Sense::hover());
    let p = body.painter();
    p.rect_filled(head, web::SQUARE, hex(0x111a24));
    let block = Rect::from_min_size(head.min, Vec2::splat(40.0));
    p.rect_filled(block, web::SQUARE, if review.recommended { hex(0x174766) } else { hex(0x4a2a24) });
    glyphs::paint(&body, block.shrink(8.0), if review.recommended { glyphs::THUMB } else { glyphs::THUMB_DOWN }, if review.recommended { hex(0x66c0f4) } else { hex(0xc35c2c) });
    let words = if review.recommended { t!("Recommended|review") } else { t!("Not Recommended") };
    s::line(p, head.min + vec2(44.0, 13.0), Align::Min, words, w::font(16.0), hex(0xd6d7d8));
    let (time, then) = (ui::playtime(review.minutes_played), ui::playtime(review.minutes_at_review));
    let time = if review.minutes_at_review > 0 && then != time { t!("{time} on record ({then} at review time)", time = time, then = then) } else { t!("{time} on record|store", time = time) };
    s::line(p, head.min + vec2(44.0, 30.0), Align::Min, &time, w::font(11.0), web::GREY);
    body.add_space(10.0);
    let (line, _) = body.allocate_exact_size(vec2(body.available_width(), 16.0), Sense::hover());
    s::line(body.painter(), line.left_center(), Align::Min, &t!("Posted: {date}", date = ui::date(review.created)).to_uppercase(), w::font(10.0), FAINT);
    body.add_space(6.0);
    web::paragraph(&mut body, &review.text, w::font(13.0), 17.0, SOFT, 12);
    body.add_space(9.0);
    let (line, _) = body.allocate_exact_size(vec2(body.available_width(), 1.0), Sense::hover());
    body.painter().rect_filled(line, web::SQUARE, hex(0x363f4c));
    body.add_space(7.0);
    let mut vote = None;
    if voting {
        let (question, _) = body.allocate_exact_size(vec2(body.available_width(), 50.0), Sense::hover());
        s::line(body.painter(), question.min + vec2(0.0, 8.0), Align::Min, t!("Was this review helpful?"), w::font(12.0), FAINT);
        let mut at = question.min + vec2(0.0, 26.0);
        let opacity = body.opacity();
        body.set_opacity(if waits { 0.5 * opacity } else { opacity });
        // The place and size of the glyph, and where the words begin.
        let glyphs = [(glyphs::THUMB, 14.5, 13.0, 24.0), (glyphs::THUMB_DOWN, 14.5, 13.0, 24.0), (glyphs::SMILE, 16.0, 18.0, 30.0)];
        for ((label, sent, lit), (glyph, middle, size, words)) in votes(mine).into_iter().zip(glyphs) {
            let text = body.painter().layout_no_wrap(label.to_owned(), w::font(12.0), Color32::PLACEHOLDER);
            let rect = Rect::from_min_size(at, vec2((words + text.size().x + 4.0).round(), 24.0));
            at.x = rect.right() + 4.0;
            let resp = web::spot(&body, ("vote", &review.id, label), rect, label);
            let k = if lit { 1.0 } else { web::over(&body, &resp) };
            w::gradient_rounded(body.painter(), rect, w::mix(hex(0x212c3d), web::LINK, k), w::mix(hex(0x212c3d), hex(0x417a9b), k), false, CornerRadius::same(2));
            let ink = w::mix(web::LINK, Color32::WHITE, k);
            glyphs::paint(&body, Rect::from_center_size(rect.left_center() + vec2(middle, 0.0), Vec2::splat(size)), glyph, ink.gamma_multiply(0.7 + 0.3 * k));
            s::galley(body.painter(), rect.left_center() + vec2(words, 0.0), Align::Min, text, ink);
            if resp.clicked() {
                vote = Some(sent);
            }
        }
        body.set_opacity(opacity);
        body.add_space(8.0);
    }
    if !voting || review.helpful > 0 {
        let (line, _) = body.allocate_exact_size(vec2(body.available_width(), 16.0), Sense::hover());
        s::line(body.painter(), line.left_center(), Align::Min, &helped(review.helpful), w::font(12.0), FAINT);
    }

    let rect = whole.with_max_y(body.min_rect().bottom() + 8.0);
    ui.painter().set(ground, egui::Shape::rect_filled(rect, web::SQUARE, web::ROW));
    let picture = Rect::from_min_size(rect.min + vec2(9.0, 9.0), Vec2::splat(34.0));
    s::avatar_in(ui, picture, &model::art::avatar(author.avatar_hash.as_deref()), None);
    let name = web::cut(ui.painter(), &author.name, w::font_medium(13.0), hex(0x8ba3b8), 170.0);
    s::galley(ui.painter(), pos2(picture.right() + 9.0, rect.top() + 17.0), Align::Min, name, hex(0x8ba3b8));
    ui.allocate_rect(rect, Sense::hover());
    ui.add_space(20.0);
    vote
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_with_a_star_are_spoken() {
        let list = languages("English*, French, German*, Simplified Chinese*languages with full audio support");
        let list: Vec<(&str, bool)> = list.iter().map(|l| (l.0.as_str(), l.1)).collect();
        assert_eq!(list, [("English", true), ("French", false), ("German", true), ("Simplified Chinese", false)]);
        assert_eq!(languages("Français, Anglais"), [("Français".to_owned(), false), ("Anglais".to_owned(), false)]);
        assert!(languages("").is_empty());
    }

    #[test]
    fn features_have_the_glyph_of_what_they_are() {
        // Single-player, surround sound, VR only, Remote Play on TV, online PvP, DualSense.
        let glyphs = [2, 70, 54, 43, 36, 57].map(|id| feature(id).0);
        assert_eq!(glyphs, [glyphs::PERSON, glyphs::INFO, glyphs::HEADSET, glyphs::CAST, glyphs::PEOPLE, glyphs::PAD].map(|g| g.0));
    }

    #[test]
    fn the_requirements_start_with_the_system_of_this_computer() {
        let needs = |system, name: &str| Requirements { system, minimum: vec![Block::Bullet(vec![("OS:".into(), true), (name.into(), false)])], recommended: vec![] };
        let draw = |bench: &mut Bench, list: &[Requirements]| -> Vec<String> {
            bench.frame(|store, ui, t, _| store.requirements(ui, t, 1, list)).1.into_iter().map(|t| t.1).collect()
        };
        let has = |texts: &[String], text: &str| texts.iter().any(|t| t.contains(text));
        let all = [needs(System::Windows, "Windows Vista"), needs(System::Mac, "OSX 10.10"), needs(System::Linux, "Ubuntu 12.04")];

        let mut bench = Bench::new();
        let texts = draw(&mut bench, &all);
        assert!(has(&texts, "SteamOS + Linux") && has(&texts, "macOS") && has(&texts, "MINIMUM:") && !has(&texts, "RECOMMENDED:"), "{texts:?}");
        let here = all.iter().find(|r| r.system == System::HERE).unwrap();
        let Block::Bullet(runs) = &here.minimum[0] else { unreachable!() };
        assert!(has(&texts, &runs[1].0), "{texts:?}");
        // The choice holds for this game.
        bench.store.steam.game.system = Some((1, System::Mac));
        assert!(has(&draw(&mut bench, &all), "OSX 10.10"));
        // Without a Linux build: what there is, and no tabs for a single system.
        let texts = draw(&mut Bench::new(), &all[..1]);
        assert!(has(&texts, "Windows Vista") && !texts.iter().any(|t| t == "Windows"), "{texts:?}");
        assert!(draw(&mut Bench::new(), &[]).is_empty());
    }

    #[test]
    fn the_last_30_days_stand_apart_only_when_they_tell_more() {
        let all = store::browse::Reviews { label: "extrêmement positives".into(), percent_positive: 97, count: 5000, score: 9 };
        let same = lately((960, 20), &all).unwrap();
        assert_eq!((same.label.as_str(), same.count, same.percent_positive), ("extrêmement positives", 980, 97));
        // Another class has its own name, written as the one below it.
        assert_eq!(lately((60, 40), &all).unwrap().label, "mixed");
        assert_eq!(lately((60, 40), &store::browse::Reviews { label: "Overwhelmingly Positive".into(), ..all.clone() }).unwrap().label, "Mixed");
        // Fewer than ten, or a game that came out this month.
        assert!(lately((9, 0), &all).is_none() && lately((4900, 100), &all).is_none());
    }

    /// A slot with an answer in it.
    fn there<T: ?Sized>(id: AppId, answer: Arc<T>) -> Slot<T> {
        Some((id, Arc::new(Mutex::new(Load::Ready(answer)))))
    }

    #[test]
    fn back_finds_the_page_where_it_was_left() {
        let mut bench = Bench::new();
        for id in 3000..3020 {
            bench.store.ratings.lock().unwrap().insert(id, Vec::new());
        }
        let game = Details { name: "Game".into(), about_html: "Line<br>".repeat(30), ..Default::default() };
        // How far the page is scrolled and how high it is.
        let show = |bench: &mut Bench, id: AppId, to: Option<f32>| {
            let mut out = (0.0, 0.0);
            bench.frame(|store, ui, t, ctx| {
                let area = egui::ScrollArea::vertical().id_salt(("store", id)).auto_shrink([false, false]);
                let area = if let Some(to) = to { area.vertical_scroll_offset(to) } else { area };
                let drawn = area.show(ui, |ui| store.steam_game(ui, t, ctx, id, &game));
                out = (drawn.state.offset().y, drawn.content_size.y);
            });
            out
        };
        show(&mut bench, 1, None);
        let row = |title: &str| store::page::Row { title: title.into(), more: String::new(), apps: (3000..3020).collect() };
        let now = &mut bench.store.steam.game.now;
        now.around = there(1, Arc::new(Around { makers: vec![row("a")], similar: Some(row("b")), curators: 5, ..Default::default() }));
        now.others = there(1, Arc::from((3000..3020).map(|app_id| QueryItem { app_id, ..Default::default() }).collect::<Vec<_>>()));
        now.page = there(1, Arc::new(Page { mature: "Much of it.".into(), ..Default::default() }));
        for _ in 0..3 {
            show(&mut bench, 1, None);
        }
        let (_, high) = show(&mut bench, 1, None);
        show(&mut bench, 1, Some(high - 1100.0));
        let left = show(&mut bench, 1, None);
        // Another game, as with a click on one in the rows, then back.
        for _ in 0..3 {
            show(&mut bench, 2, None);
        }
        assert_eq!(show(&mut bench, 1, None), left);
        assert_eq!((left.1, bench.store.steam.game.before.len()), (high, 1));
        // The answers about the games before those are gone.
        for id in 2..20 {
            show(&mut bench, id, None);
        }
        assert_eq!(bench.store.steam.game.before.len(), KEPT);
        assert!(bench.store.steam.game.before.iter().all(|a| a.items.as_ref().unwrap().0 > 10));
    }

    #[test]
    fn what_could_not_be_had_is_asked_for_again_after_a_while() {
        let mut bench = Bench::new();
        let game = Details { name: "Game".into(), ..Default::default() };
        let draw = |store: &mut Store, ui: &mut Ui, t: &Theme, ctx: &mut Ctx| store.steam_game(ui, t, ctx, 1, &game);
        bench.frame(draw);
        let slot = |bench: &Bench| bench.store.steam.game.now.page.as_ref().unwrap().1.clone();
        let (page, around) = (slot(&bench), bench.store.steam.game.now.around.as_ref().unwrap().1.clone());
        *page.lock().unwrap() = Load::Failed("no".into());
        *around.lock().unwrap() = Load::Ready(Arc::default());
        bench.frame(draw);
        assert!(Arc::ptr_eq(&page, &slot(&bench)), "not at once");
        bench.store.steam.game.now.asked = Instant::now().checked_sub(RETRY);
        bench.frame(draw);
        assert!(!Arc::ptr_eq(&page, &slot(&bench)));
        assert!(Arc::ptr_eq(&around, &bench.store.steam.game.now.around.as_ref().unwrap().1), "that one is there");
    }

    #[test]
    fn a_game_with_few_reviews_is_neither_good_nor_bad() {
        assert_eq!([0, 1, 4, 5, 6, 9].map(mood), [0, -1, -1, 0, 1, 1]);
    }

    #[test]
    fn a_vote_goes_out_after_a_click_only() {
        const ME: model::SteamId = 1;
        let review = |id: &str, author| model::AppReview { id: id.into(), author, recommended: true, helpful: 2, minutes_played: 408, minutes_at_review: 294, text: "Good.".into(), ..Default::default() };
        let mut bench = Bench::new();
        bench.state.link = client::Link::Online;
        bench.state.apply(&client::Event::AppReviews { app_id: 5, filter: Default::default(), more: false, result: Ok(model::AppReviews { items: vec![review("77", 9), review("78", ME)], ..Default::default() }) });
        let game = Details { name: "Game".into(), ..Default::default() };
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx| store.game_reviews(ui, ctx, 5, &game);
        let (rects, texts) = bench.frame(draw);
        let count = |texts: &[(Rect, String)], text: &str| texts.iter().filter(|t| t.1 == text).count();
        // Your own review has no votes.
        assert_eq!([count(&texts, "Was this review helpful?"), count(&texts, "Funny"), count(&texts, "6.8 hrs on record (4.9 hrs at review time)")], [1, 1, 2], "{texts:?}");
        assert_eq!(rects.iter().filter(|r| r.1 == web::ROW).map(|r| r.0.height()).collect::<Vec<_>>().len(), 2);
        bench.frame(draw);
        assert!(matches!(bench.sent[..], [Command::LoadFriendReviews { app_id: 5 }]), "{:?}", bench.sent);
        bench.sent.clear();

        let at = |text: &str| texts.iter().find(|t| t.1 == text).unwrap().0.center();
        // One vote at a time: the other clicks come before the answer.
        for text in ["Funny", "Funny", "No"] {
            bench.click(at(text), draw);
        }
        assert!(matches!(bench.sent[..], [Command::VoteReview { review: 77, vote: ReviewVote::Funny(true) }]), "{:?}", bench.sent);
        // Steam took it: another click takes it back.
        let answer = |bench: &mut Bench, vote| {
            bench.sent.clear();
            let event = client::Event::ReviewVoted { review: 77, vote, result: Ok(()) };
            bench.state.apply(&event);
            bench.frame(|store, _, _, ctx| extensions::Extension::on_event(store, &event, ctx));
        };
        answer(&mut bench, ReviewVote::Funny(true));
        bench.click(at("Funny"), draw);
        assert!(matches!(bench.sent[..], [Command::VoteReview { vote: ReviewVote::Funny(false), .. }]), "{:?}", bench.sent);
        answer(&mut bench, ReviewVote::Funny(false));
        bench.click(at("No"), draw);
        assert!(matches!(bench.sent[..], [Command::VoteReview { review: 77, vote: ReviewVote::NotHelpful }]), "{:?}", bench.sent);
        // The one that is lit already is not sent again.
        answer(&mut bench, ReviewVote::NotHelpful);
        bench.click(at("No"), draw);
        assert!(bench.sent.is_empty(), "{:?}", bench.sent);
    }

    #[test]
    fn a_refused_vote_is_said() {
        let mut bench = Bench::new();
        let refused = client::Event::ReviewVoted { review: 77, vote: ReviewVote::Helpful, result: Err("Steam didn't take the vote".into()) };
        bench.frame(|store, _, _, ctx| extensions::Extension::on_event(store, &refused, ctx));
        assert_eq!(bench.toasts, ["Steam didn't take the vote"]);
    }

    #[test]
    fn friends_who_recommend_a_game_stand_in_its_box() {
        let mut bench = Bench::new();
        let review = |author: model::SteamId, recommended| model::AppReview { id: author.to_string(), author, recommended, ..Default::default() };
        bench.state.apply(&client::Event::FriendReviews { steam_id: 1, app_id: 5, result: Ok(vec![review(8, true), review(9, true), review(10, false)]) });
        bench.state.personas.insert(8, model::Persona { steam_id: 8, name: "Ann".into(), ..Default::default() });
        let game = Details { name: "Game".into(), ..Default::default() };
        let draw = |store: &mut Store, ui: &mut Ui, t: &Theme, ctx: &mut Ctx| store.interest(ui, t, ctx, 5, &game, &Default::default());
        let (rects, texts) = bench.frame(draw);
        assert!(texts.iter().any(|t| t.1 == "Recommended by 2 friends"), "{texts:?}");
        // Their pictures lead to what they wrote.
        let frame = rects.iter().find(|r| r.0.size() == Vec2::splat(36.0)).expect("a picture").0;
        bench.click(frame.center(), draw);
        assert!(bench.store.reviews.is_some());
        bench.state.friend_reviews.clear();
        assert!(bench.frame(draw).1.is_empty());
    }

    #[test]
    fn tags_fill_their_rows() {
        assert_eq!(rows_of(&[50.0, 40.0, 30.0, 100.0], 3.0, 100.0), [2, 1, 1]);
        assert_eq!(rows_of(&[], 3.0, 100.0), Vec::<usize>::new());
    }

    #[test]
    fn a_demo_asks_for_its_license_after_a_click_only() {
        let game = Details { name: "Game".into(), demo: Some(5), platforms: (true, false, false), ..Default::default() };
        let mut bench = Bench::new();
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx| _ = store.offer(ui, ctx, 1, &game, None, 0, None, None);
        let (rects, texts) = bench.frame(draw);
        let has = |texts: &[(Rect, String)], text: &str| texts.iter().any(|t| t.1 == text);
        // The green box is 65 high, the button hangs 17 under it, and the box to buy begins 50 further down.
        let frame = rects.iter().find(|r| r.1 == Color32::BLACK && r.0.height() == 36.0).expect("the frame of the button").0;
        assert_eq!((frame.right(), frame.bottom()), (1236.0, 82.0));
        assert!(has(&texts, "Download Game Demo") && has(&texts, "Game Demo") && has(&texts, "Game"), "{texts:?}");
        assert!(bench.sent.is_empty());

        let at = texts.iter().find(|t| t.1 == "Download").expect("the button").0.center();
        bench.click(at, draw);
        assert!(matches!(bench.sent[..], [Command::RequestFreeLicense { app_id: 5 }]), "{:?}", bench.sent);
        // Once is enough, until Steam says no.
        let texts = bench.click(at, draw).1;
        assert!(has(&texts, "Adding…") && bench.sent.len() == 1, "{texts:?}");
        assert!(!bench.store.steam_demo_license(5, false) && bench.store.steam.game.demo.is_none());
        // Steam agrees: the wait ends when the library has the demo.
        bench.click(at, draw);
        assert!(bench.store.steam_demo_license(5, true) && !bench.store.steam_demo_license(6, true));
        bench.frame(|store, _, _, ctx| store.steam_demo(ctx));
        assert_eq!(bench.store.steam.game.demo.map(|d| d.0), Some(5));
        bench.state.apps = Some([(5, model::OwnedApp { app_id: 5, ..Default::default() })].into());
        bench.frame(|store, _, _, ctx| store.steam_demo(ctx));
        assert_eq!(bench.store.steam.game.demo, None);
        // A library that never lists it ends the wait too, and so does another account.
        bench.state.apps = None;
        bench.store.steam.game.demo = Some((5, Instant::now()));
        bench.frame(|store, _, _, ctx| store.steam_demo(ctx));
        assert_eq!(bench.store.steam.game.demo, None);
        bench.store.steam.game.demo = Some((5, Instant::now() + DEMO_WAIT));
        bench.frame(|store, _, _, ctx| extensions::Extension::on_event(store, &client::Event::LoggedIn { steam_id: 2, account: "b".into() }, ctx));
        assert_eq!(bench.store.steam.game.demo, None);
        // A game in the library needs no demo.
        bench.store.owned.insert(1);
        assert!(!has(&bench.frame(draw).1, "Game Demo"));
    }

    fn price(usual: u64, cents: u64, discount: u8) -> store::Price {
        let text = |cents: u64| Some(format!("${}.{:02}", cents / 100, cents % 100));
        store::Price { initial: Some(usual), final_: Some(cents), discount, currency: String::new(), formatted: text(cents), formatted_initial: text(usual), lowest: None }
    }

    /// Four games of 10 dollars, 10 % off together.
    fn four(article: Article) -> Offer {
        let part = |app: AppId| OfferPart { apps: vec![app], name: format!("Game {app}"), art: String::new(), cents: Some(1000), usual: Some(1000) };
        Offer { article, name: "All Four".into(), art: String::new(), platforms: (true, false, false), music: false, addon: false, parts: (1..=4).map(part).collect(), price: Some(price(4000, 3600, 10)), giftable: true, bundle_pct: 10, as_set: false, ends: 0, presale: false }
    }

    /// What the box of `offer` says and how high it is, for an account with the games `owned`; then what a click on its green button asks for.
    fn offered(offer: &Offer, owned: &[AppId], button: &str) -> (Vec<String>, f32, Vec<Command>) {
        let mut bench = Bench::new();
        bench.store.owned.extend(owned);
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx| {
            ui.add_space(20.0);
            store.offer_box(ui, ctx, offer);
        };
        let (rects, texts) = bench.frame(draw);
        let at = texts.iter().find(|t| t.1 == button).unwrap_or_else(|| panic!("no {button} in {texts:?}")).0.center();
        // The frames of the buttons end 17 under the box, which begins at 20.
        let bottom = rects.iter().filter(|r| r.1 == Color32::BLACK && r.0.height() == 36.0).map(|r| r.0.bottom()).fold(0.0, f32::max);
        bench.click(at, draw);
        (texts.into_iter().map(|t| t.1).collect(), bottom - 37.0, bench.sent)
    }

    #[test]
    fn a_bundle_says_what_is_left_to_buy() {
        let has = |texts: &[String], text: &str| texts.iter().any(|t| t == text);
        let bundle = four(Article::Bundle(7));
        let added = |sent: &[Command], as_gift: bool| matches!(sent, [Command::CartAdd { article: Article::Bundle(7), gift, gift_to: None }] if *gift == as_gift);

        let (texts, height, sent) = offered(&bundle, &[], "Add to cart");
        assert!(has(&texts, "Buy All Four") && has(&texts, "BUNDLE") && has(&texts, "Bundle info") && has(&texts, "All 4 items cost 10% less in this bundle!"), "{texts:?}");
        assert!(has(&texts, "$36.00") && has(&texts, "$40.00") && has(&texts, "-10%") && has(&texts, "Game 4"), "{texts:?}");
        assert!(height == 160.0 && added(&sent, false), "{height} {sent:?}");

        // Some of it is owned: the price of the rest, and that it is an estimate.
        let (texts, height, sent) = offered(&bundle, &[1], "Add to cart");
        for text in ["COMPLETE YOUR COLLECTION!", "You already own 1 of the 4 items in this bundle.", "Buy this bundle to save 10% off the 3 items you don't yet have!", "$27.00", "$30.00"] {
            assert!(has(&texts, text), "{text}: {texts:?}");
        }
        assert!(height == 179.0 && added(&sent, false) && !has(&texts, "$36.00"), "{height} {sent:?}");
        // Without the price of every part there is none for the rest.
        let mut unknown = bundle.clone();
        unknown.parts[3].cents = None;
        let (texts, _, _) = offered(&unknown, &[1], "Add to cart");
        assert!(has(&texts, "Steam works out the price of the other items in your cart.") && !texts.iter().any(|t| t.contains('$')), "{texts:?}");

        // All of it is owned, or a part of what is only sold whole: a gift.
        let (texts, _, sent) = offered(&bundle, &[1, 2, 3, 4], "Purchase as a gift");
        assert!(texts.iter().any(|t| t.starts_with("Collection Complete! You own 4 of the 4")) && has(&texts, "$36.00") && added(&sent, true), "{texts:?} {sent:?}");
        // Steam does not sell every bundle as a gift: then nothing is left to do, and there is no price.
        let kept = Offer { giftable: false, ..bundle.clone() };
        let (texts, _, sent) = offered(&kept, &[1, 2, 3, 4], "Add to cart");
        assert!(sent.is_empty() && !texts.iter().any(|t| t.contains('$')), "{texts:?} {sent:?}");
        assert!(added(&offered(&kept, &[1], "Add to cart").2, false));
        let set = Offer { as_set: true, ..bundle };
        let (texts, height, sent) = offered(&set, &[1], "Purchase as a gift");
        assert!(!has(&texts, "BUNDLE") && has(&texts, "Includes 4 items: Game 1, Game 2, Game 3, Game 4") && has(&texts, "$36.00"), "{texts:?}");
        assert!(height == 95.0 && added(&sent, true), "{height} {sent:?}");
        assert!(added(&offered(&set, &[], "Add to cart").2, false));
    }

    #[test]
    fn an_edition_names_what_it_holds() {
        let has = |texts: &[String], text: &str| texts.iter().any(|t| t == text);
        let edition = Offer { bundle_pct: 0, price: Some(price(4000, 4000, 0)), ..four(Article::Package(7)) };
        let (texts, height, sent) = offered(&edition, &[1], "Add to cart");
        assert!(has(&texts, "Includes 4 items: Game 1, Game 2, Game 3, Game 4") && has(&texts, "View info") && has(&texts, "$40.00") && !has(&texts, "BUNDLE"), "{texts:?}");
        assert!(height == 160.0 && matches!(sent[..], [Command::CartAdd { article: Article::Package(7), gift: false, .. }]), "{height} {sent:?}");
        // One thing alone needs no list, and a lower price has a line.
        let one = Offer { parts: edition.parts[..1].to_vec(), price: Some(price(4000, 2000, 50)), ..edition };
        let (texts, height, sent) = offered(&one, &[1], "Add to cart");
        assert!(has(&texts, "SPECIAL PROMOTION!") && has(&texts, "-50%") && !texts.iter().any(|t| t.starts_with("Includes")) && !has(&texts, "View info"), "{texts:?}");
        // The account has the game, and the edition still is for the account.
        assert!(height == 92.0 && matches!(sent[..], [Command::CartAdd { gift: false, .. }]), "{height} {sent:?}");
        // Steam does not always say what is in one: its own page does.
        let (texts, _, _) = offered(&Offer { parts: vec![], ..one.clone() }, &[], "Add to cart");
        assert!(has(&texts, "View info"), "{texts:?}");
        // Without a percentage a table has the prices.
        let told = Offer { price: Some(store::Price { lowest: Some("$18.00".into()), ..price(4000, 2000, 50) }), ..one };
        let (texts, height, _) = offered(&told, &[], "Add to cart");
        assert!(["NORMALLY", "$40.00", "30-DAY LOW", "$18.00", "NOW", "$20.00"].iter().all(|text| has(&texts, text)) && !has(&texts, "-50%"), "{texts:?}");
        assert_eq!(height, 92.0 + TABLE);
    }

    #[test]
    fn an_edition_that_is_owned_is_a_gift() {
        let edition = four(Article::Package(7));
        let mut bench = Bench::new();
        bench.state.packages.insert(7);
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx| store.offer_box(ui, ctx, &edition);
        let texts = bench.frame(draw).1;
        bench.click(texts.iter().find(|t| t.1 == "Purchase as a gift").expect("the button").0.center(), draw);
        assert!(matches!(bench.sent[..], [Command::CartAdd { article: Article::Package(7), gift: true, .. }]), "{:?}", bench.sent);
    }

    #[test]
    fn a_long_name_makes_the_box_higher() {
        let offer = four(Article::Bundle(7));
        let long = Offer { name: "Monster Hunter World: Iceborne Master Edition Digital Deluxe, With Another Forty Letters and Then Some More of Them, for a Line That Is Really Too Long".into(), ..offer.clone() };
        let ((_, one, _), (texts, two, _)) = (offered(&offer, &[], "Add to cart"), offered(&long, &[], "Add to cart"));
        assert_eq!(two, one + 23.0);
        assert!(texts.iter().any(|t| t.starts_with("Buy Monster")) && !texts.iter().any(|t| t.contains('…')), "{texts:?}");
    }

    #[test]
    fn a_long_list_of_contents_opens_and_closes() {
        let mut edition = Offer { bundle_pct: 0, ..four(Article::Package(7)) };
        edition.parts.iter_mut().for_each(|p| p.name = format!("{} {}", p.name, "long ".repeat(9).trim_end()));
        let mut bench = Bench::new();
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx| {
            let mut left = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(LEFT, 1000.0))));
            store.offer_box(&mut left, ctx, &edition);
        };
        let list = |texts: &[(Rect, String)]| texts.iter().find(|t| t.1.starts_with("Includes 4 items: Game 1")).expect("the list").clone();
        let texts = bench.frame(draw).1;
        let (rect, text) = list(&texts);
        assert!(text.ends_with("… Show more") && !text.contains("Game 4 long"), "{text}");
        // The link is the last word of the last line.
        let texts = bench.click(end_of(&bench, &rect, &text), draw).1;
        let (rect, text) = list(&texts);
        assert!(text.contains("Game 4 long") && text.ends_with("Show less"), "{text}");
        let texts = bench.click(end_of(&bench, &rect, &text), draw).1;
        assert!(list(&texts).1.ends_with("… Show more"));
        // A name leads to its game.
        bench.click(rect.left_top() + vec2(140.0, 9.0), draw);
        assert!(bench.store.view == View::App(1));
    }

    #[test]
    fn the_third_trailer_stands_behind_the_pictures() {
        let trailers: Vec<store::browse::Trailer> = (1..=3).map(|n| store::browse::Trailer { name: format!("Trailer {n}"), thumbnail: String::new(), micro_mp4: None, hls: None }).collect();
        let game = Details { screenshots: vec![store::Screenshot { thumb: String::new(), full: String::new() }; 3], ..Default::default() };
        let draw = |store: &mut Store, ui: &mut Ui, t: &Theme, _: &mut Ctx| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            store.steam_strip(ui, t, &game, &trailers, 808.0);
        };
        // `shot` counts the trailers first, as the large picture does. One stands every 120.
        let picked = [0, 1, 2, 3, 4, 5].map(|place| {
            let mut bench = Bench::new();
            bench.click(pos2(120.0 * place as f32 + 50.0, 30.0), draw);
            bench.store.shot
        });
        assert_eq!(picked, [0, 1, 3, 4, 5, 2]);
        // The arrow at the right goes to the first picture after the second trailer.
        let mut bench = Bench::new();
        bench.store.shot = 1;
        bench.click(pos2(790.0, 77.0), draw);
        assert_eq!(bench.store.shot, 3);
    }

    #[test]
    fn the_day_of_an_announcement_has_its_name() {
        assert_eq!(day_in_words(1_797_811_200), "Mon, December 21, 2026");
    }

    /// A place on the last letters of a text that fills `rect`, laid out as [`flow`] does.
    fn end_of(bench: &Bench, rect: &Rect, text: &str) -> Pos2 {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), w::font(13.0), Color32::WHITE, 748.0);
        job.sections[0].format.line_height = Some(19.0);
        let last = bench.egui.fonts_mut(|f| f.layout_job(job)).rows.last().unwrap().rect();
        rect.min + last.right_center().to_vec2() - vec2(6.0, 0.0)
    }

    #[test]
    fn the_strip_ends_with_its_box() {
        let part = |app: AppId| OfferPart { apps: vec![app], name: format!("Game {app}"), ..Default::default() };
        let parts: Vec<OfferPart> = (1..=9).map(part).collect();
        let strip = Rect::from_min_size(pos2(10.0, 50.0), vec2(760.0, 57.0));
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, _: &mut Ctx| {
            if let Some(app) = store.capsules(ui, Article::Bundle(7), strip, parts.iter()) {
                store.view = View::App(app);
            }
        };
        let click = |x: f32| {
            let mut bench = Bench::new();
            bench.click(pos2(x, 78.0), draw);
            bench.store.view
        };
        // The ninth begins at 681 and would end at 801. What is past 764 is cut.
        assert!(click(758.0) == View::App(9));
        assert!(click(775.0) == View::Home && click(790.0) == View::Home);
        // The first covers the second up to 136.
        assert!(click(134.0) == View::App(1) && click(138.0) == View::App(2));
        // The keyboard goes from left to right.
        let mut bench = Bench::new();
        let mut stops = Vec::new();
        for _ in 0..3 {
            bench.events = vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
            bench.frame(draw);
            bench.frame(draw);
            let id = bench.egui.memory(|m| m.focused()).expect("a stop");
            stops.push(bench.egui.read_response(id).expect("a picture").rect.left());
        }
        assert!(stops[0] == 16.0 && stops.is_sorted() && stops[0] < stops[1] && stops[1] < stops[2], "{stops:?}");
    }

    #[test]
    fn an_edition_of_a_game_that_is_not_out_is_bought_in_advance() {
        let mut deluxe = Offer { presale: true, price: Some(price(8999, 8999, 0)), ..four(Article::Package(7)) };
        deluxe.parts.truncate(1);
        let (texts, height, _) = offered(&deluxe, &[], "Add to cart");
        assert!(height == 65.0 && texts.iter().any(|t| t == "Pre-Purchase All Four"), "{height} {texts:?}");
    }

    #[test]
    fn an_upgrade_stands_under_the_add_ons() {
        fn shared<T: ?Sized>(v: Arc<T>) -> Shared<Arc<T>> {
            Arc::new(std::sync::Mutex::new(Load::Ready(v)))
        }
        let named = |article, name: &str, addon| Offer { name: name.into(), addon, ..four(article) };
        let list = vec![named(Article::Package(7), "Deluxe", false), named(Article::Package(8), "Upgrade", true)];
        let game = Details { name: "Game".into(), package_id: Some(6), price: Some(price(1000, 1000, 0)), dlc: vec![2], ..Default::default() };
        let mut offers = Offers { main: Some(("Game: Starter Edition".to_owned(), price(1000, 800, 20))), list, bundles: 0 };
        let mut bench = Bench::new();
        bench.store.owned.insert(1);
        bench.store.steam.game.now.offers = Some((1, shared(Arc::new(offers.clone()))));
        bench.store.steam.game.now.items = Some((1, shared(Arc::from([QueryItem { app_id: 2, name: "Map".into(), ..Default::default() }]))));
        let draw = |store: &mut Store, ui: &mut Ui, t: &Theme, ctx: &mut Ctx| store.game_main(ui, t, ctx, 1, &game, &Page::default(), &Around::default());
        let texts = bench.frame(draw).1;
        let y = |text: &str| texts.iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("no {text} in {texts:?}")).0.top();
        let order = ["Buy Game: Starter Edition", "Buy Deluxe", "Content for this game", "Buy Upgrade"].map(y);
        assert!(order.is_sorted(), "{order:?}");
        assert!(texts.iter().any(|t| t.1 == "Browse all (1)"), "{texts:?}");
        // The game is in the library, the edition in the first box is not.
        bench.click(texts.iter().find(|t| t.1 == "Add to cart").unwrap().0.center(), draw);
        assert!(bench.sent.iter().any(|c| matches!(c, Command::CartAdd { article: Article::Package(6), gift: false, .. })), "{:?}", bench.sent);
        // Another spelling of the game is still the game.
        offers.main = Some(("GAME™".to_owned(), price(1000, 800, 20)));
        bench.store.steam.game.now.offers = Some((1, shared(Arc::new(offers))));
        bench.sent.clear();
        let texts = bench.frame(draw).1;
        bench.click(texts.iter().find(|t| t.1 == "Add to cart").unwrap().0.center(), draw);
        assert!(bench.sent.iter().any(|c| matches!(c, Command::CartAdd { article: Article::Package(6), gift: true, .. })), "{:?}", bench.sent);
    }

    #[test]
    fn five_add_ons_stand_there_before_the_rest_is_asked_for() {
        let addon = |app_id| QueryItem { app_id, name: format!("Map {app_id}"), price: price(500, 500, 0), package_id: Some(app_id), ..Default::default() };
        let mut items: Vec<QueryItem> = (2..=8).map(addon).collect();
        // One is in a bundle only, one is cheaper, and Steam names one twice.
        items[1].package_id = None;
        items[2].price = price(500, 400, 20);
        items[6] = addon(7);
        let mut bench = Bench::new();
        bench.state.steam_id = 1;
        bench.store.steam.game.now.items = Some((1, Arc::new(std::sync::Mutex::new(Load::Ready(Arc::from(items.clone()))))));
        let page = Page { addons: vec![2, 4], addons_price: Some("$10.00".into()), ..Default::default() };
        let first = (7, "Coming Soon".to_owned());
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            store.addons(ui, ctx, 1, None, &items, 7, &page, Some(&first));
        };
        let texts = bench.frame(draw).1;
        let count = |texts: &[(Rect, String)], text: &str| texts.iter().filter(|t| t.1 == text).count();
        let first = texts.iter().find(|t| t.1.starts_with("Map")).unwrap();
        assert_eq!((first.1.as_str(), count(&texts, "COMING SOON"), count(&texts, "N/A"), count(&texts, "SHOWING 1 - 5 OF 7")), ("Map 7", 1, 1, 1), "{texts:?}");
        assert_eq!((count(&texts, "Map 7"), count(&texts, "Map 5"), count(&texts, "Map 6"), count(&texts, "Add all DLC to Cart")), (1, 1, 0, 0));
        // One with a percentage is 23 high instead of 25, and 1 stands between two of them.
        let y = |text: &str| texts.iter().find(|t| t.1 == text).unwrap().0.center().y;
        assert_eq!([y("Map 3") - y("Map 2"), y("Map 5") - y("Map 4")].map(f32::round), [26.0, 25.0], "{texts:?}");
        bench.click(texts.iter().find(|t| t.1 == "SEE ALL").unwrap().0.center(), draw);
        let texts = bench.frame(draw).1;
        assert_eq!((count(&texts, "Map 7"), count(&texts, "SEE ALL"), count(&texts, "Add all DLC to Cart")), (2, 0, 1), "{texts:?}");
    }

    #[test]
    fn items_of_the_points_shop_lead_there() {
        let mut page = Around { rewards: ["Frame", "Avatar", "Sticker", "Backdrop"].map(|name| (name.to_owned(), String::new())).into(), rewards_total: 39, ..Default::default() };
        let mut bench = Bench::new();
        let (rects, texts) = bench.frame(|store, ui, _, _| store.points_items(ui, 1, &page));
        // Four pictures and the tile beside them, all of one size.
        let tiles: Vec<Rect> = rects.iter().filter(|r| r.1 == Color32::BLACK || r.1 == hex(0x1d1f23)).map(|r| r.0).collect();
        assert!(tiles.len() == 5 && tiles.iter().all(|t| t.size() == tiles[0].size() && t.top() == 36.0), "{tiles:?}");
        assert!(texts.iter().any(|t| t.1 == "Points Shop Items Available") && texts.iter().any(|t| t.1 == "View all (39)"), "{texts:?}");
        bench.click(tiles[4].center(), |store, ui, _, _| store.points_items(ui, 1, &page));
        assert!(bench.store.view == View::Points && bench.store.points.shelf == crate::builtin::store::points::Shelf::Game(1));
        // The items of a game are a place of their own, which Back leaves.
        assert_eq!((bench.store.nav_out.take(), bench.store.page_url(1).as_str()), (Some(Some("points:1".into())), "https://store.steampowered.com/points/shop/app/1"));
        extensions::Extension::on_navigate(&mut bench.store, "store", Some("points:1"));
        assert!(bench.store.nav_out.is_none() && bench.store.points.shelf == crate::builtin::store::points::Shelf::Game(1));
        extensions::Extension::on_navigate(&mut bench.store, "store", Some("points"));
        assert_eq!(bench.store.page_url(1), "https://store.steampowered.com/points/shop");
        // No more than these, and none at all.
        page.rewards_total = 4;
        assert!(!bench.frame(|store, ui, _, _| store.points_items(ui, 1, &page)).1.iter().any(|t| t.1.starts_with("View all")));
        page.rewards.clear();
        assert!(bench.frame(|store, ui, _, _| store.points_items(ui, 1, &page)).1.is_empty());
    }

    #[test]
    fn the_rest_of_the_bundles_is_a_link() {
        let offer = four(Article::Bundle(7));
        let link = |bundles| Bench::new().frame(|store, ui, _, ctx| store.offers(ui, ctx, 1, &[&offer], bundles)).1.iter().any(|t| t.1.contains("bundles"));
        assert!(!link(1) && link(20));
    }

    /// The texts of the box to buy `d`, and whether something in it looks like the green button.
    fn offer(owned: bool, d: Details) -> (Vec<String>, bool) {
        let mut bench = Bench::new();
        if owned {
            bench.store.owned.insert(1);
        }
        let (rects, texts) = bench.frame(|store, ui, _, ctx| _ = store.offer(ui, ctx, 1, &d, None, 0, None, None));
        // The black frame of the price with its button.
        (texts.into_iter().map(|t| t.1).collect(), rects.iter().any(|r| r.1 == Color32::BLACK && r.0.height() == 36.0))
    }

    #[test]
    fn the_box_to_buy_says_what_can_be_done() {
        let price = |discount| Some(store::Price { initial: Some(5999), final_: Some(4999), discount, currency: "EUR".into(), ..Default::default() });
        let game = Details { name: "Game".into(), release_date: "13 Jan, 2027".into(), platforms: (true, false, false), ..Default::default() };
        let has = |texts: &[String], text: &str| texts.iter().any(|t| t == text);

        let (texts, button) = offer(false, Details { package_id: Some(7), price: price(0), ..game.clone() });
        assert!(button && has(&texts, "Buy Game") && has(&texts, "49,99€"), "{texts:?}");
        // Free and in the library: only the way there.
        let (texts, button) = offer(true, Details { is_free: true, package_id: Some(7), ..game.clone() });
        assert!(!button && !has(&texts, "Play Game") && has(&texts, "View in library"), "{texts:?}");
        // Not sold: no word of buying, and the reason.
        let (texts, button) = offer(false, game.clone());
        assert!(!button && has(&texts, "Game") && has(&texts, "Unavailable in your Region"), "{texts:?}");
        // Sold before it is out: the date and the price, also with a discount.
        for discount in [0, 10] {
            let (texts, button) = offer(false, Details { package_id: Some(7), price: price(discount), coming_soon: true, ..game.clone() });
            assert!(button && has(&texts, "Pre-Purchase Game") && has(&texts, "Coming 13 Jan, 2027") && has(&texts, "49,99€"), "{texts:?}");
        }
        // Announced only.
        let (texts, button) = offer(false, Details { coming_soon: true, ..game.clone() });
        assert!(!button && has(&texts, "Planned Release Date: 13 Jan, 2027") && has(&texts, "This game is not yet available on Steam") && has(&texts, "Add to your wishlist"), "{texts:?}");
        // An add-on names its game.
        let addon = Details { package_id: Some(7), price: price(0), base_game: Some((2, "Base".into())), ..game };
        let needs = "This content requires the base game Base on Steam in order to play.";
        assert!(has(&offer(false, Details { kind: "dlc".into(), ..addon.clone() }).0, needs));
        assert!(!has(&offer(false, Details { kind: "music".into(), ..addon }).0, needs));
    }
}
