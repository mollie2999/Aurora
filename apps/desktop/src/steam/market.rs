//! The Community Market in the Steam interface: its front, a search and the
//! page of an item with its prices. Aurora only shows it: buying and selling
//! lead to Steam's own page, where the person does it. The page has the
//! argument "" (front), "search/APP" (0: every game) or "item/APP/NAME".

use super::web_parts as parts;
use super::web_style as web;
use crate::builtin::hub::{page_wanted, rich};
use client::web_pages::{Book, Facet, Front, Good, ItemPage, Offer, Page, Query, Request, Variant};
use client::Command;
use egui::{Align, Align2, Color32, CornerRadius, Id, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use extensions::{Ctx, Extension, Manifest, PageSpec};
use i18n::t;
use model::{AppId, ListingStatus, art};
use ui::steam_style::{self as s, hex};
use ui::widgets as w;
use ui::{Theme, icons};

pub const PAGE: &str = "market";
/// The widest the pages get, and their first column.
const WIDE: f32 = 1200.0;
/// Names, quiet text, the ground of cards and of controls.
const NAME: Color32 = hex(0xf1f2f3);
const TEXT: Color32 = hex(0xacb2b8);
const GREY: Color32 = hex(0x9a9fa5);
const CARD: Color32 = hex(0x23262e);
const FIELD: Color32 = hex(0x3d4450);
const GREEN: Color32 = hex(0x9dc473);
/// Under a search, and under an item.
const GROUND: Color32 = hex(0x262b34);
const DARK: Color32 = hex(0x141a21);
/// The colors of prices and of what is asked for.
const SELL: Color32 = hex(0x80a006);
const BUY: Color32 = hex(0x1a9fff);

/// Steam's own things, which are no game.
const COMMUNITY: AppId = 753;

#[derive(Clone, PartialEq, Debug, Default)]
enum View {
    #[default]
    Front,
    Search,
    Item(AppId, String),
}

/// What a search has found so far, page after page. The memory of the session
/// forgets old pages; here a long list keeps all of its own.
#[derive(Default)]
struct Results {
    query: Query,
    goods: Vec<Good>,
    /// How many pages of thirty that is.
    pages: u32,
    total: u64,
    /// The currency of its prices, 0 before the first answer.
    currency: i32,
}

/// How far back the prices go.
#[derive(Clone, Copy, PartialEq, Default)]
enum Span {
    Week,
    #[default]
    Month,
    Year,
    All,
}

impl Span {
    fn seconds(self) -> u64 {
        match self {
            Span::Week => 7 * 86_400,
            Span::Month => 30 * 86_400,
            Span::Year => 365 * 86_400,
            Span::All => u64::MAX,
        }
    }
}

#[derive(Default)]
pub struct Market {
    view: View,
    /// The words in the field at the top.
    words: String,
    query: Query,
    /// What is written in the fields of the filters.
    filter: String,
    least: String,
    most: String,
    game_words: String,
    /// Groups of tags that are open.
    open: std::collections::BTreeSet<String>,
    /// How many pages of thirty are shown, and what is on them.
    pages: u32,
    found: Results,
    /// The next search was asked for on these pages, so it begins without
    /// filters. Going back to one leaves it as it was.
    fresh: bool,
    /// The first card of each shelf.
    shelves: std::collections::HashMap<AppId, usize>,
    span: Span,
    all_games: bool,
    /// Offers after the first ones of an item.
    more_offers: u32,
    /// The account whose own offers were asked for.
    asked_mine: model::SteamId,
}

impl Extension for Market {
    fn manifest(&self) -> Manifest {
        Manifest { id: "market", name: "Community Market", author: "Aurora", description: "Prices and offers of the Steam Community Market", core: true, ..Manifest::DEFAULT }
    }

    fn pages(&self) -> Vec<PageSpec> {
        vec![PageSpec::new(PAGE, "Community Market", icons::STOREFRONT).hidden().order(955)]
    }

    fn on_navigate(&mut self, _page: &str, arg: Option<&str>) {
        let (view, query) = parse(arg.unwrap_or_default());
        let fresh = std::mem::take(&mut self.fresh) || !query.tags.is_empty();
        if view == View::Search && (fresh || self.pages == 0 || query.app_id != self.query.app_id || query.text != self.query.text) {
            self.words.clone_from(&query.text);
            self.query = query;
            self.pages = 1;
            (self.least, self.most, self.filter) = Default::default();
            self.open = self.query.tags.keys().cloned().collect();
        }
        if view != self.view {
            self.more_offers = 0;
            self.view = view;
        }
    }

    fn page(&mut self, _page: &str, ui: &mut Ui, ctx: &mut Ctx) {
        let t = web::theme(&ctx.theme.clone());
        let view = self.view.clone();
        let salt = format!("steam-market-{view:?}");
        w::page_scroll(ui, egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false])).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let top = ui.cursor().top();
            match view {
                View::Front => self.front(ui, &t, ctx),
                View::Search => self.search(ui, &t, ctx),
                View::Item(app, name) => self.item(ui, &t, ctx, app, &name),
            }
            web::end(ui, top, 30.0);
        });
    }
}

/// What an argument of the page stands for.
fn parse(arg: &str) -> (View, Query) {
    let mut query = Query { language: i18n::language().steam_name().into(), ..Default::default() };
    let mut parts = arg.splitn(3, '/');
    let kind = parts.next().unwrap_or_default();
    let app = parts.next().and_then(|a| a.parse::<AppId>().ok());
    let rest = parts.next().unwrap_or_default();
    match (kind, app) {
        ("item", Some(app)) if !rest.is_empty() => (View::Item(app, rest.to_owned()), query),
        ("search", app) => {
            query.app_id = app.unwrap_or(0);
            let (words, kind) = words_of(rest);
            query.text = words.to_owned();
            query.tags = kind.map(|k| (KIND.to_owned(), vec![k.to_owned()])).into_iter().collect();
            (View::Search, query)
        }
        _ => (View::Front, query),
    }
}

/// The group of tags that says what a thing of the Steam community is.
const KIND: &str = "item_class";

/// The words in the argument of a search, and the kind of things it is for:
/// "blue/?item_class=item_class_2".
pub fn words_of(rest: &str) -> (&str, Option<&str>) {
    rest.split_once("?item_class=").map_or((rest, None), |(words, kind)| (words, Some(kind)))
}

/// The page of a place in the market, as [`parse`] reads it.
pub fn arg_of_url(path: &[&str], query: &str) -> Option<String> {
    let param = |k: &str| reqwest::Url::parse(&format!("https://x/?{query}")).ok().and_then(|u| u.query_pairs().find(|p| p.0 == k).map(|p| p.1.into_owned()));
    match path {
        [] => Some(String::new()),
        ["search", ..] => {
            let kind = param("category_753_item_class[]").map(|k| format!("?item_class={}", k.trim_start_matches("tag_"))).unwrap_or_default();
            Some(format!("search/{}/{}{kind}", param("appid").unwrap_or("0".into()), param("q").unwrap_or_default()))
        }
        ["listings", app, name] => {
            let name = reqwest::Url::parse(&format!("https://x/?n={}", name.replace('+', "%2B"))).ok()?.query_pairs().next()?.1.into_owned();
            Some(format!("item/{}/{name}", app.parse::<AppId>().ok()?))
        }
        _ => None,
    }
}

fn wallet(ctx: &Ctx) -> Option<i32> {
    ctx.state.wallet.map(|w| w.1).filter(|c| *c > 0)
}

/// How Steam's Market writes each currency, by Steam's number from 1 on: its
/// sign, whether that stands after the number (a) or before it (b), with a
/// space (s), and whether whole amounts have no cents (w); the decimal mark
/// and what stands between thousands.
#[rustfmt::skip]
const MONEY: [(&str, &str, &str, &str); 47] = [
    ("$", "b", ".", ","), ("£", "b", ".", ","), ("€", "b", ",", " "), ("CHF", "b", ".", ","), ("руб.", "asw", ",", ""), ("zł", "as", ",", " "),
    ("R$", "bs", ",", "."), ("¥", "bsw", ".", ","), ("kr", "as", ",", "."), ("Rp", "bsw", ".", " "), ("RM", "b", ".", ","), ("P", "b", ".", ","),
    ("S$", "b", ".", ","), ("฿", "b", ".", ","), ("₫", "aw", ",", "."), ("₩", "bsw", ".", ","), ("TL", "as", ",", "."), ("₴", "aw", ",", " "),
    ("Mex$", "bs", ".", ","), ("CDN$", "bs", ".", ","), ("A$", "bs", ".", ","), ("NZ$", "bs", ".", ","), ("¥", "bs", ".", ","), ("₹", "bsw", ".", ","),
    ("CLP$", "bsw", ",", "."), ("S/.", "b", ".", ","), ("COL$", "bsw", ",", "."), ("R", "bs", ".", " "), ("HK$", "bs", ".", ","), ("NT$", "bsw", ".", ","),
    ("SR", "as", ".", ","), ("AED", "as", ".", ","), ("kr", "as", ".", ","), ("ARS$", "bs", ",", "."), ("₪", "b", ".", ","), ("Br", "b", ".", ","),
    ("₸", "aw", ",", " "), ("KD", "as", ".", ","), ("QR", "as", ".", ","), ("₡", "bw", ",", "."), ("$U", "bw", ",", "."), ("лв", "as", ".", ","),
    ("kn", "as", ".", ","), ("Kč", "as", ".", ","), ("kr.", "as", ".", ","), ("Ft", "as", ".", ","), ("lei", "as", ".", ","),
];

/// The sign of a currency on the Market's pages.
fn sign_of(currency: i32) -> &'static str {
    MONEY.get((currency - 1).max(0) as usize).map_or("", |m| m.0)
}

/// An amount as the Market's pages write it, which is not how the store does.
fn money(cents: i64, currency: i32) -> String {
    let (sign, how, mark, gap) = MONEY.get((currency - 1).max(0) as usize).copied().unwrap_or(("", "b", ".", ","));
    let all = cents.unsigned_abs();
    let mut number = (all / 100).to_string();
    for at in (1..number.len()).rev().filter(|i| (number.len() - i) % 3 == 0).collect::<Vec<_>>() {
        number.insert_str(at, gap);
    }
    if !how.contains('w') || all % 100 != 0 {
        number.push_str(&format!("{mark}{:02}", all % 100));
    }
    let (minus, space) = (if cents < 0 { "-" } else { "" }, if how.contains('s') { " " } else { "" });
    if how.starts_with('a') { format!("{minus}{number}{space}{sign}") } else { format!("{minus}{sign}{space}{number}") }
}

/// Ask for a page once, and give what is there.
fn ask<'a>(ctx: &Ctx<'a>, request: Request) -> Option<Result<&'a Page, &'a String>> {
    let got = ctx.state.web_pages.get(&request);
    if got.is_none() && page_wanted(&request) {
        ctx.send(Command::WebPage(request));
    }
    got
}

/// Why a page is not there, with a way to try again.
fn failed(ui: &mut Ui, ctx: &Ctx, request: Request, why: &str) {
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        ui.label(w::text(i18n::tr_dyn(why), 15.0, TEXT));
        ui.add_space(14.0);
        if flat(ui, t!("Try again"), FIELD).clicked() {
            ctx.send(Command::WebPage(request));
        }
    });
}

fn icon_url(icon: &str, size: u32) -> String {
    format!("https://community.akamai.steamstatic.com/economy/image/{icon}/{size}x{size}")
}

fn rarity(color: &str) -> Color32 {
    u32::from_str_radix(color, 16).ok().filter(|_| color.len() == 6).map_or(hex(0x67707b), hex)
}

/// A flat button 36 high.
fn flat(ui: &mut Ui, label: &str, fill: Color32) -> Response {
    let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), Color32::PLACEHOLDER);
    let (rect, _) = ui.allocate_exact_size(vec2((text.size().x + 32.0).round(), 36.0), Sense::hover());
    flat_at(ui, ("flat", label), rect, label, fill)
}

fn flat_at(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, label: &str, fill: Color32) -> Response {
    let resp = web::spot(ui, id, rect, label);
    ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(fill, Color32::WHITE, 0.18 * web::over(ui, &resp)));
    s::galley(ui.painter(), rect.center(), Align::Center, web::cut(ui.painter(), label, w::font(13.0), Color32::WHITE, rect.width() - 8.0), Color32::WHITE);
    resp
}

fn left_of(ui: &Ui, wide: f32) -> f32 {
    let all = ui.max_rect();
    all.center().x - wide.min(all.width() - 24.0) / 2.0
}

impl Market {
    fn go(&mut self, ctx: &mut Ctx, arg: String) {
        self.fresh = arg.starts_with("search/");
        ctx.navigate(PAGE, Some(arg));
    }

    /// The green band with the name of the market and its search, 127 high.
    fn band(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 127.0), Sense::hover());
        let p = ui.painter().clone();
        p.add(s::shaded(rect, 12, 4, 0.0, |at| {
            let (x, y) = ((at.x - rect.left()) / rect.width(), (at.y - rect.top()) / rect.height());
            let base = w::mix(w::mix(hex(0x5b7a40), hex(0x465e3b), (x * 2.6).min(1.0)), hex(0x40593a), (x * 1.6 - 0.8).clamp(0.0, 1.0));
            w::mix(base, hex(0x35502f), 0.25 * (y - 0.4).abs())
        }));
        // Loose squares, lit and dark, as if they floated.
        for (x, y, size, light) in [(0.012, 0.22, 7.0, false), (0.06, 0.3, 6.0, false), (0.02, 0.82, 5.0, true), (0.95, 0.85, 9.0, false), (0.985, 0.15, 2.0, true), (0.52, 0.1, 5.0, false), (0.1, 0.9, 8.0, false), (0.88, 0.08, 2.0, true)] {
            let c = rect.min + vec2(rect.width() * x, rect.height() * y);
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(size)), CornerRadius::ZERO, if light { hex(0xd8f5c2).gamma_multiply(0.35) } else { Color32::from_black_alpha(24) });
        }
        let left = rect.left() + 40.0;
        let field = Rect::from_min_size(pos2(rect.right() - 524.0_f32.min(rect.width() * 0.45), rect.top() + 46.0), vec2(350.0_f32.min(rect.width() * 0.3), 36.0));
        let home = web::spot(ui, "home", Rect::from_min_size(pos2(left, rect.top() + 30.0), vec2(field.left() - left - 30.0, 40.0)), t!("Steam Community Market"));
        s::galley(&p, pos2(left, rect.top() + 50.0), Align::Min, web::cut(&p, t!("Steam Community Market"), w::font_medium(28.0), NAME, field.left() - left - 20.0), NAME);
        s::galley(&p, pos2(left, rect.top() + 83.5), Align::Min, web::cut(&p, t!("Buy and sell items with community members for Steam Wallet funds"), w::font(15.0), GREEN, field.left() - left - 14.0), GREEN);
        if home.clicked() {
            self.go(ctx, String::new());
        }
        p.rect_filled(field, CornerRadius::same(2), hex(0x1d1f23));
        let edit = web::entry(ui, Id::unique("steam-market-search"), field.shrink2(vec2(12.0, 1.0)), &mut self.words, (t!("New search…"), hex(0xafafaf)));
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.go(ctx, format!("search/0/{}", self.words.trim()));
        }
        if web::link_at(ui, "advanced", pos2(field.right() + 16.0, field.center().y), t!("Advanced search"), w::font(13.0), NAME).clicked() {
            self.go(ctx, format!("search/{}/{}", self.query.app_id, self.words.trim()));
        }
    }

    // ---------- the front ----------

    fn front(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let request = Request::MarketFront { language: i18n::language().steam_name().into() };
        let data = ask(ctx, request.clone());
        let me = ctx.state.steam_id;
        if me != 0 && std::mem::replace(&mut self.asked_mine, me) != me && ctx.state.my_listings.is_none() {
            ctx.send(Command::LoadMyListings);
        }
        self.band(ui, ctx);
        let under = ui.painter().add(Shape::Noop);
        let from = ui.cursor().min;
        let wide = ui.available_width();
        ui.add_space(12.0);
        let (row, _) = ui.allocate_exact_size(vec2(wide, 36.0), Sense::hover());
        let left = left_of(ui, WIDE);
        let right = ui.max_rect().right() - (left - ui.max_rect().left());
        feedback(ui, ctx, pos2(right, row.top()));
        ui.add_space(12.0);
        let front = match data {
            None => {
                w::loading(ui, t, t!("Loading…"));
                None
            }
            Some(Err(e)) => {
                failed(ui, ctx, request, e);
                None
            }
            Some(Ok(Page::MarketFront(f))) => Some(f),
            Some(Ok(_)) => None,
        };
        if let Some(front) = front {
            self.games(ui, ctx, front, left, right);
            ui.add_space(24.0);
        }
        self.mine(ui, ctx, left, right);
        ui.add_space(64.0);
        // The night sky behind all of that.
        let sky = Rect::from_min_max(from, pos2(from.x + wide, ui.cursor().top()));
        ui.painter().set(under, s::shaded(sky, 24, 16, 0.0, |at| {
            let (x, y) = ((at.x - sky.center().x) / (sky.width() / 2.0), (at.y - sky.top()) / sky.height());
            let blue = (1.0 - (x * x + (y * 1.7).powi(2)).sqrt()).clamp(0.0, 1.0);
            let green = (1.0 - ((x * 1.5).powi(2) + ((1.0 - y) * 4.0).powi(2)).sqrt()).clamp(0.0, 1.0);
            let base = w::mix(hex(0x1a2c42), hex(0x152434), y);
            w::mix(w::mix(base, hex(0x2c5078), blue), hex(0x33514c), 0.8 * green)
        }));
        let Some(front) = front else { return };
        for (i, shelf) in front.shelves.iter().enumerate() {
            if i == 2 {
                self.community(ui, ctx, front, left, right);
            }
            self.shelf(ui, ctx, i, shelf, left, right);
        }
        if front.shelves.len() < 3 {
            self.community(ui, ctx, front, left, right);
        }
    }

    /// Ten games as covers, or all that the page names.
    fn games(&mut self, ui: &mut Ui, ctx: &mut Ctx, front: &Front, left: f32, right: f32) {
        let columns = 10;
        let step = (right - left - 48.0 + 25.8) / columns as f32;
        let cover = vec2(step - 25.8, ((step - 25.8) * 1.5).round());
        let rows = if self.all_games { front.games.len().div_ceil(columns) } else { 1 };
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 55.0 + rows as f32 * (cover.y + 24.0)), Sense::hover());
        let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
        panel(ui, rect);
        s::line(ui.painter(), rect.min + vec2(24.0, 34.0), Align::Min, t!("Filter by game"), w::font(15.0), NAME);
        let label = t!("Show all games…");
        let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x;
        if web::link_at(ui, "all-games", pos2(rect.right() - 24.0 - wide, rect.top() + 36.0), label, w::font(13.0), NAME).clicked() {
            self.go(ctx, "search/0/".into());
        }
        for (i, game) in front.games.iter().take(rows * columns).enumerate() {
            let at = rect.min + vec2(24.0 + step * (i % columns) as f32, 55.0 + (cover.y + 24.0) * (i / columns) as f32);
            let slot = Rect::from_min_size(at, cover);
            let resp = web::spot(ui, ("game", i), slot, &game.name);
            let slot = slot.expand(2.0 * web::over(ui, &resp));
            if !w::paint_cover_first(ui, slot, &[game.cover.as_deref().unwrap_or(&art::capsule(game.app_id)), &art::header(game.app_id)], CornerRadius::ZERO) {
                ui.painter().rect_filled(slot, CornerRadius::ZERO, FIELD);
                s::galley(ui.painter(), slot.center(), Align::Center, web::cut(ui.painter(), &game.name, w::font(11.0), TEXT, slot.width() - 6.0), TEXT);
            }
            if resp.on_hover_text(&game.name).clicked() {
                self.go(ctx, format!("search/{}/", game.app_id));
            }
        }
    }

    /// The account's own offers and orders, and the ways to sell.
    fn mine(&mut self, ui: &mut Ui, ctx: &mut Ctx, left: f32, right: f32) {
        let me = ctx.state.steam_id;
        if me == 0 {
            return welcome(ui, left, right);
        }
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
        let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
        panel(ui, rect);
        let mut x = rect.left() + 24.0;
        let buttons = [(t!("Sell an item"), SELL), (t!("View my inventory"), FIELD), (t!("View my Market history"), FIELD)];
        for (i, (label, fill)) in buttons.into_iter().enumerate() {
            let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x + 32.0;
            let button = Rect::from_min_size(pos2(x, rect.top() + 24.0), vec2(wide.round(), 36.0));
            if flat_at(ui, ("mine", i), button, label, fill).clicked() {
                match i {
                    2 => {
                        crate::links::open_http("https://steamcommunity.com/market/#myhistory");
                    }
                    _ => ctx.navigate("inventory", None),
                }
            }
            x = button.right() + 8.0;
        }
        let state = ctx.state;
        let mine = match &state.my_listings {
            Some(Ok(l)) => Some(l),
            _ => None,
        };
        let empty = mine.is_some_and(|l| l.listings.is_empty() && l.buy_orders.is_empty());
        let words = match (&state.my_listings, empty) {
            (Some(Err(e)), _) => i18n::tr_dyn(e),
            (_, true) => t!("You have no active buy orders or sell listings").to_owned(),
            (Some(Ok(l)), _) => t!("{n} sell listings, {m} buy orders", n = l.listings.len(), m = l.buy_orders.len()),
            (None, _) => String::new(),
        };
        let mut end = rect.right() - 24.0;
        if matches!(state.my_listings, Some(Err(_))) {
            let label = t!("Try again");
            let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x + 32.0;
            let button = Rect::from_min_size(pos2(end - wide, rect.top() + 24.0), vec2(wide, 36.0));
            if flat_at(ui, "mine-again", button, label, FIELD).clicked() {
                ctx.send(Command::LoadMyListings);
            }
            end = button.left() - 16.0;
        }
        s::galley(ui.painter(), pos2(end, rect.center().y), Align::Max, web::cut(ui.painter(), &words, w::font(15.0), GREY, end - x - 16.0), GREY);
        let Some(mine) = mine.filter(|_| !empty) else { return };

        // The tables, as on Steam's page: what is for sale, then what is asked for.
        for (n, title) in [(mine.listings.len(), t!("My sell listings")), (mine.buy_orders.len(), t!("My buy orders"))] {
            if n == 0 {
                continue;
            }
            let selling = title == t!("My sell listings");
            ui.add_space(24.0);
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 82.0 + 62.0 * n as f32), Sense::hover());
            let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
            panel(ui, rect);
            s::line(ui.painter(), rect.min + vec2(24.0, 27.0), Align::Min, &format!("{title} ({n})"), w::font(15.0), NAME);
            let columns = [(rect.left() + 24.0, Align::Min, t!("Name")), (rect.right() - 330.0, Align::Center, if selling { t!("Listed on") } else { t!("Quantity") }), (rect.right() - 190.0, Align::Center, t!("Price"))];
            for (x, align, label) in columns {
                s::line(ui.painter(), pos2(x, rect.top() + 57.0), align, label, w::font(12.0), hex(0x67707b));
            }
            let mut line = Rect::from_min_size(pos2(rect.left() + 12.0, rect.top() + 72.0), vec2(rect.width() - 24.0, 58.0));
            if selling {
                for l in &mine.listings {
                    let under = match l.status {
                        ListingStatus::Active => l.game.clone(),
                        ListingStatus::NeedsConfirmation => format!("{} · {}", l.game, t!("Waiting for your confirmation")),
                        ListingStatus::OnHold => format!("{} · {}", l.game, t!("On hold")),
                    };
                    let (price, own) = (money(l.buyer_pays as i64, l.currency), format!("({})", money(l.you_receive as i64, l.currency)));
                    let clicked = own_row(ui, ("listing", l.listing_id), line, &l.icon, &l.name, l.name_color.as_deref(), &under, &ui::date(l.created), &price, &own);
                    self.own_click(ctx, clicked, l.app_id, &l.market_hash_name, Command::CancelListing { listing_id: l.listing_id });
                    line = line.translate(vec2(0.0, 62.0));
                }
            } else {
                for o in &mine.buy_orders {
                    let game = ctx.state.app_name(o.app_id).unwrap_or_default().to_owned();
                    let clicked = own_row(ui, ("order", o.order_id), line, &o.icon, &o.name, None, &game, &format!("{} / {}", o.remaining, o.quantity), &money(o.price as i64, o.currency), "");
                    self.own_click(ctx, clicked, o.app_id, &o.market_hash_name, Command::CancelBuyOrder { order_id: o.order_id });
                    line = line.translate(vec2(0.0, 62.0));
                }
            }
        }
    }

    fn own_click(&mut self, ctx: &mut Ctx, clicked: Option<bool>, app: AppId, hash: &str, cancel: Command) {
        match clicked {
            Some(true) => ctx.send(cancel),
            Some(false) if !hash.is_empty() => self.go(ctx, format!("item/{app}/{hash}")),
            _ => {}
        }
    }

    /// The things of a game that sell well: four cards and the way to more.
    fn shelf(&mut self, ui: &mut Ui, ctx: &mut Ctx, i: usize, goods: &[Good], left: f32, right: f32) {
        let Some(first) = goods.first() else { return };
        let app = first.app_id;
        // Names of two lines need their room.
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 461.0), Sense::hover());
        if !ui.is_rect_visible(area) {
            return;
        }
        let p = ui.painter().clone();
        p.rect_filled(area, CornerRadius::ZERO, if i % 2 == 0 { CARD } else { hex(0x1d1f23) });
        // The colors of the game shine through at the left.
        if let Some(blurred) = w::blurred_background_shape(ui, area, area, &art::hero(app)) {
            p.add(blurred);
            let ground = if i % 2 == 0 { CARD } else { hex(0x1d1f23) };
            w::gradient(&p, area.with_max_x(area.left() + 320.0), ground.gamma_multiply(0.8), ground.gamma_multiply(0.97), true);
            p.rect_filled(area.with_min_x(area.left() + 320.0), CornerRadius::ZERO, ground.gamma_multiply(0.97));
        }
        let icon = Rect::from_min_size(pos2(left, area.top() + 32.0), Vec2::splat(28.0));
        if let Some(url) = &first.game_icon {
            w::paint_cover(ui, icon, url, CornerRadius::same(2));
        }
        let title = web::link_at(ui, ("shelf", i), pos2(icon.right() + 8.0, icon.center().y), &first.game, w::font_bold(18.0), NAME);
        let label = t!("View all trending items…");
        let wide = p.layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x;
        let all = web::link_at(ui, ("trending", i), pos2(right - wide, icon.center().y), label, w::font(13.0), NAME);
        if title.clicked() || all.clicked() {
            self.go(ctx, format!("search/{app}/"));
        }
        let at = self.shelves.entry(app).or_default();
        let (step, last) = ((right - left + 12.0) / 4.0, goods.len().saturating_sub(1) / 4 * 4);
        let mut open = None;
        for (c, good) in goods.iter().skip(*at).take(4).enumerate() {
            let rect = Rect::from_min_size(pos2(left + step * c as f32, area.top() + 68.0), vec2(step - 12.0, 317.0));
            if good_card(ui, ("good", i, c), rect, good, true) {
                open = Some(format!("item/{}/{}", good.app_id, good.hash_name));
            }
        }
        arrows(ui, ("shelf-step", i), pos2(right, area.top() + 405.0), at, 4, last);
        if let Some(arg) = open {
            self.go(ctx, arg);
        }
    }

    /// Backgrounds, emoticons and cards of the Steam community.
    fn community(&mut self, ui: &mut Ui, ctx: &mut Ctx, front: &Front, left: f32, right: f32) {
        if front.community.is_empty() {
            return;
        }
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 869.0), Sense::hover());
        let p = ui.painter().clone();
        p.add(s::shaded(area, 8, 8, 0.0, |at| {
            let (x, y) = ((at.x - area.center().x).abs() / area.width() * 2.0, (at.y - area.top()) / area.height());
            w::mix(w::mix(hex(0x203040), hex(0x20313f), x), GROUND, (y * 1.25).min(1.0))
        }));
        s::line(&p, pos2(left, area.top() + 54.5), Align::Min, t!("Steam Community Items"), w::font_medium(22.0), NAME);
        let all = Rect::from_min_max(pos2(left, area.top() + 81.0), pos2(right, area.bottom() - 32.0));
        panel(ui, all);
        // What they are, at the left. Steam shows pictures of its own there.
        let x = all.left() + 40.0;
        for (i, good) in front.community.iter().skip(3).take(3).enumerate() {
            let slot = Rect::from_min_size(pos2(x + 24.0 * i as f32, all.top() + 55.0 + 38.0 * i as f32), vec2(150.0, 94.0));
            w::paint_contain(ui, slot, &icon_url(&good.icon, 360), Align2::CENTER_CENTER);
        }
        s::line(&p, pos2(x, all.top() + 234.0), Align::Min, t!("Profiles and emoticons"), w::font_medium(18.0), NAME);
        let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, all.top() + 257.0), vec2(220.0, 60.0))));
        web::paragraph(&mut text, t!("Show off your favorite games with Steam profile backgrounds and emoticons."), w::font(12.0), 16.0, TEXT, 3);
        let button = Rect::from_min_size(pos2(x, all.top() + 321.0), vec2(220.0, 36.0));
        let mut go = flat_at(ui, "community-all", button, t!("View all items"), FIELD).clicked();
        // Three cards at the right.
        let from = all.left() + 300.0;
        s::line(&p, pos2(from, all.top() + 34.0), Align::Min, t!("Featured items"), w::font(15.0), NAME);
        let label = t!("View all items…");
        let wide = p.layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x;
        go |= web::link_at(ui, "community-more", pos2(all.right() - 24.0 - wide, all.top() + 35.0), label, w::font(13.0), NAME).clicked();
        let step = (all.right() - 24.0 - from + 12.0) / 3.0;
        let at = self.shelves.entry(COMMUNITY).or_default();
        let last = front.community.len().saturating_sub(1) / 3 * 3;
        let mut open = None;
        for (c, good) in front.community.iter().skip(*at).take(3).enumerate() {
            let rect = Rect::from_min_size(pos2(from + step * c as f32, all.top() + 52.0), vec2(step - 12.0, 297.0));
            if good_card(ui, ("community", c), rect, good, true) {
                open = Some(format!("item/{}/{}", good.app_id, good.hash_name));
            }
        }
        arrows(ui, "community-step", pos2(all.right() - 24.0, all.top() + 369.0), at, 3, last);
        p.hline(all.x_range().shrink(24.0), all.top() + 425.5, Stroke::new(1.0, hex(0x2d323d)));
        // Two ways into the rest.
        let sub = Rect::from_min_max(pos2(all.left() + 24.0, all.top() + 458.0), pos2(all.right() - 24.0, all.top() + 731.0));
        panel(ui, sub);
        s::line(&p, sub.min + vec2(24.0, 34.0), Align::Min, t!("Steam Community Items"), w::font(15.0), NAME);
        let half = (sub.width() - 48.0 - 16.0) / 2.0;
        let kinds = [
            (t!("Trading cards and booster packs"), t!("Collect a full set of trading cards to craft game badges and get community items."), "item_class_2"),
            (t!("Profiles and emoticons"), t!("Show off your favorite games with Steam profile backgrounds and emoticons."), "item_class_3"),
        ];
        for (i, (title, words, tag)) in kinds.into_iter().enumerate() {
            let rect = Rect::from_min_size(sub.min + vec2(24.0 + (half + 16.0) * i as f32, 52.0), vec2(half, 197.0));
            let resp = web::spot(ui, ("kind", i), rect, title);
            p.rect_filled(rect, CornerRadius::same(8), w::mix(CARD, hex(0x3d4450), web::over(ui, &resp)));
            let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(rect.min + vec2(16.0, 56.0), vec2(256.0, 130.0))));
            text.spacing_mut().item_spacing = Vec2::ZERO;
            web::paragraph(&mut text, title, w::font_medium(18.0), 24.0, NAME, 2);
            text.add_space(8.0);
            web::paragraph(&mut text, words, w::font(12.0), 16.0, TEXT, 4);
            for (j, good) in front.community.iter().skip(6 + 3 * i).take(3).enumerate() {
                let slot = Rect::from_min_size(pos2(rect.right() - 250.0 + 52.0 * j as f32, rect.top() + 22.0 + 22.0 * j as f32), vec2(120.0, 96.0));
                w::paint_contain(ui, slot, &icon_url(&good.icon, 360), Align2::CENTER_CENTER);
            }
            if resp.clicked() {
                open = Some(format!("search/{COMMUNITY}/?item_class={tag}"));
            }
        }
        if go {
            open = Some(format!("search/{COMMUNITY}/"));
        }
        if let Some(arg) = open {
            self.go(ctx, arg);
        }
    }

    // ---------- a search ----------

    fn search(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        plain_ground(ui);
        // Without a wallet, prices are asked for in the currency of the answers.
        self.query.currency = wallet(ctx).unwrap_or(if self.query.price != (0, 0) && self.found.currency > 0 { self.found.currency } else { self.query.currency });
        self.band(ui, ctx);
        ui.add_space(12.0);
        let left = left_of(ui, WIDE);
        let right = ui.max_rect().right() - (left - ui.max_rect().left());
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        feedback(ui, ctx, pos2(right, row.top()));
        ui.add_space(40.0);
        let (left, right) = (left + 14.0, right - 14.0);
        // Pages of thirty, as many as were scrolled to.
        if self.found.query != self.query {
            self.found = Results { query: self.query.clone(), currency: self.found.currency, ..Default::default() };
        }
        let (mut waiting, mut error, mut first) = (false, None, None);
        while self.found.pages < self.pages.max(1) {
            let request = Request::MarketSearch(Query { start: self.found.pages * 30, ..self.query.clone() });
            match ask(ctx, request.clone()) {
                Some(Ok(Page::MarketSearch(found))) => {
                    first = first.or((self.found.pages == 0).then_some(found));
                    self.found.total = found.total;
                    self.found.currency = found.currency;
                    self.found.goods.extend(found.goods.iter().cloned());
                    self.found.pages += 1;
                }
                Some(Err(e)) => {
                    error = Some((request, e));
                    break;
                }
                _ => {
                    waiting = true;
                    break;
                }
            }
        }
        let all = ui.available_rect_before_wrap();
        let place = |from: f32, to: f32| egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(from, all.top()), pos2(to, f32::INFINITY)));
        let before = self.query.clone();
        let mut side = ui.new_child(place(left, left + 300.0));
        side.spacing_mut().item_spacing = Vec2::ZERO;
        // The groups of tags come with the first page and stay while another search loads.
        let facets_id = Id::unique(("steam-market-facets", self.query.app_id));
        if let Some(found) = first.filter(|f| !f.facets.is_empty()) {
            side.data_mut(|d| d.insert_temp(facets_id, std::sync::Arc::new(found.facets.clone())));
        }
        if let Some(found) = first.filter(|f| !f.games.is_empty()) {
            side.data_mut(|d| d.insert_temp(Id::unique("steam-market-games"), std::sync::Arc::new(found.games.clone())));
        }
        let facets = side.data(|d| d.get_temp::<std::sync::Arc<Vec<Facet>>>(facets_id)).unwrap_or_default();
        self.filters(&mut side, ctx, &facets);

        let mut main = ui.new_child(place(left + 324.0, right));
        main.spacing_mut().item_spacing = Vec2::ZERO;
        let (head, _) = main.allocate_exact_size(vec2(main.available_width(), 44.0), Sense::hover());
        if self.found.pages > 0 {
            s::line(main.painter(), head.min + vec2(0.0, 18.0), Align::Min, &t!("{n} results found:", n = web::count(self.found.total)), w::font(13.0), GREY);
        }
        self.order(&main, head);
        let goods = &self.found.goods;
        let columns = 3;
        let step = (main.available_width() + 16.0) / columns as f32;
        let mut open = None;
        for (r, row) in goods.chunks(columns).enumerate() {
            let two = row.iter().any(|g| two_lines(main.painter(), &g.name, step - 16.0 - 24.0));
            let high = if two { 299.0 } else { 279.0 };
            let (line, _) = main.allocate_exact_size(vec2(main.available_width(), high + 16.0), Sense::hover());
            if !main.is_rect_visible(line.expand(200.0)) {
                continue;
            }
            for (c, good) in row.iter().enumerate() {
                let rect = Rect::from_min_size(line.min + vec2(step * c as f32, 0.0), vec2(step - 16.0, high));
                if good_card(&mut main, ("found", r, c), rect, good, false) {
                    open = Some(format!("item/{}/{}", good.app_id, good.hash_name));
                }
            }
        }
        if waiting {
            w::loading(&mut main, t, t!("Loading…"));
        } else if let Some((request, e)) = error {
            failed(&mut main, ctx, request, e);
        } else if goods.is_empty() {
            main.add_space(40.0);
            web::paragraph(&mut main, t!("There were no items matching your search. Try again with different keywords."), w::font(15.0), 22.0, TEXT, 0);
        } else if (self.found.pages as u64 * 30) < self.found.total && main.cursor().top() < main.clip_rect().bottom() + 600.0 {
            self.pages = self.pages.max(1) + 1;
        }
        let bottom = side.min_rect().bottom().max(main.min_rect().bottom());
        ui.allocate_rect(all.with_max_y(bottom), Sense::hover());
        if self.query != before {
            self.pages = 1;
        }
        if let Some(arg) = open {
            self.go(ctx, arg);
        }
    }

    /// The order of the results, at the right over them.
    fn order(&mut self, ui: &Ui, head: Rect) {
        let orders = [(5, false, t!("Featured|market")), (4, false, t!("Popularity")), (3, true, t!("Price (ascending)")), (3, false, t!("Price (descending)")), (2, true, t!("Quantity (ascending)")), (2, false, t!("Quantity (descending)")), (1, true, t!("Name (A to Z)")), (1, false, t!("Name (Z to A)"))];
        let shown = orders.iter().find(|o| o.0 == self.query.sort && o.1 == self.query.up).map_or("", |o| o.2);
        let text = ui.painter().layout_no_wrap(shown.to_owned(), w::font_medium(13.0), NAME);
        let rect = Rect::from_min_max(pos2(head.right() - text.size().x - 35.0, head.top()), pos2(head.right(), head.top() + 36.0));
        let resp = web::spot(ui, "order", rect, shown);
        ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(FIELD, hex(0x67707b), web::over(ui, &resp)));
        s::galley(ui.painter(), rect.left_center() + vec2(8.0, 0.0), Align::Min, text, NAME);
        s::arrow_down(ui.painter(), rect.right_center() - vec2(13.0, 0.0), NAME);
        s::line(ui.painter(), pos2(rect.left() - 8.0, rect.center().y), Align::Max, t!("Sort by:"), w::font(13.0), GREY);
        s::menu_under(&resp, 0, |ui| {
            for (sort, up, label) in orders {
                if s::menu_check(ui, label, sort == self.query.sort && up == self.query.up).clicked() {
                    (self.query.sort, self.query.up) = (sort, up);
                }
            }
        });
    }

    /// Game, words, price and the tags of the game.
    fn filters(&mut self, ui: &mut Ui, ctx: &mut Ctx, facets: &[Facet]) {
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        s::line(ui.painter(), head.min + vec2(0.0, 16.0), Align::Min, t!("Filters"), w::font_bold(15.0), TEXT);
        // Things of games, or Steam's own.
        let steam = self.query.app_id == COMMUNITY;
        let (pill, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        ui.painter().rect_filled(pill, CornerRadius::same(18), hex(0x1d1f23));
        for (own, label) in [(false, t!("In-Game Items")), (true, t!("Steam Items"))] {
            let half = Rect::from_min_size(pill.min + vec2(if own { 150.0 } else { 4.0 }, 4.0), vec2(146.0, 28.0));
            let resp = web::spot(ui, ("own", own), half, label);
            if own == steam {
                ui.painter().rect_filled(half, CornerRadius::same(14), FIELD);
            }
            let color = if own == steam { hex(0xe3e3e3) } else { w::mix(hex(0xafafaf), Color32::WHITE, web::over(ui, &resp)) };
            s::line(ui.painter(), half.center(), Align::Center, label, w::font(13.0), color);
            if resp.clicked() && own != steam {
                self.go(ctx, format!("search/{}/", if own { COMMUNITY } else { 0 }));
            }
        }
        ui.add_space(16.0);
        if !steam {
            self.pick_game(ui, ctx);
            ui.add_space(8.0);
        }
        // Words.
        let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        ui.painter().rect_filled(field, CornerRadius::same(2), FIELD);
        let edit = web::entry(ui, Id::unique("steam-market-filter"), field.shrink2(vec2(12.0, 1.0)), &mut self.filter, (t!("Filter results…"), hex(0xafafaf)));
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.query.text = self.filter.trim().to_owned();
        }
        ui.add_space(6.0);
        let (line, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, self.query.descriptions, t!("Include descriptions in search")));
        let mark = Rect::from_min_size(line.min + vec2(16.0, 10.0), Vec2::splat(20.0));
        ui.painter().rect_filled(mark, CornerRadius::same(2), FIELD);
        if self.query.descriptions {
            web::tick(ui.painter(), mark.shrink(5.0), 2.0, Color32::WHITE);
        }
        s::galley(ui.painter(), pos2(mark.right() + 8.0, mark.center().y), Align::Min, web::cut(ui.painter(), t!("Include descriptions in search"), w::font(12.0), TEXT, 236.0), TEXT);
        s::focus(ui, &resp, line, CornerRadius::ZERO);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.query.descriptions = !self.query.descriptions;
        }
        ui.add_space(6.0);
        for facet in facets {
            self.facet(ui, facet);
        }
        ui.add_space(8.0);
        ui.painter().hline(ui.cursor().x_range(), ui.cursor().top() + 0.5, Stroke::new(1.0, hex(0x48505e)));
        ui.add_space(17.0);
        // The least and the most it may cost.
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        let sign = sign_of(if self.found.currency > 0 { self.found.currency } else { self.query.currency });
        let mut apply = false;
        for (i, (value, hint)) in [(&mut self.least, t!("Minimum price")), (&mut self.most, t!("Maximum price"))].into_iter().enumerate() {
            let rect = Rect::from_min_size(row.min + vec2(161.5 * i as f32, 0.0), vec2(138.5, 36.0));
            ui.painter().rect_filled(rect, CornerRadius::same(2), FIELD);
            let end = s::line(ui.painter(), rect.left_center() + vec2(12.0, 0.0), Align::Min, sign, w::font(13.0), hex(0xe3e3e3)).right();
            let edit = web::entry(ui, Id::unique(("steam-market-price", i)), Rect::from_min_max(pos2(end + 8.0, rect.top()), rect.max - vec2(6.0, 0.0)), value, (hint, hex(0xafafaf)));
            apply |= edit.lost_focus();
        }
        s::line(ui.painter(), row.min + vec2(150.0, 18.0), Align::Center, "-", w::font(15.0), TEXT);
        if apply {
            self.query.price = (cents(&self.least), cents(&self.most));
        }
        let chosen = !self.query.tags.is_empty() || self.query.price != (0, 0) || !self.query.text.is_empty();
        if chosen {
            ui.add_space(20.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            let label = t!("Clear filters");
            let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x;
            if web::link_at(ui, "clear", pos2(row.center().x - wide / 2.0, row.center().y), label, w::font(13.0), NAME).clicked() {
                self.query = Query { app_id: self.query.app_id, language: self.query.language.clone(), currency: self.query.currency, ..Default::default() };
                (self.filter, self.least, self.most, self.words) = Default::default();
            }
        }
    }

    /// The drop list with every game that has something to sell.
    fn pick_game(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let games = ui.data(|d| d.get_temp::<std::sync::Arc<Vec<client::web_pages::MarketGame>>>(Id::unique("steam-market-games"))).unwrap_or_default();
        let app = self.query.app_id;
        let name = if app == 0 { t!("All games").to_owned() } else { games.iter().find(|g| g.app_id == app).map(|g| g.name.clone()).or_else(|| ctx.state.app_name(app).map(str::to_owned)).unwrap_or_default() };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        let resp = web::spot(ui, "pick-game", rect, &name);
        ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(FIELD, hex(0x67707b), web::over(ui, &resp)));
        let mut x = rect.left() + 12.0;
        if app != 0 {
            let icon = Rect::from_min_size(rect.min + vec2(8.0, 6.0), Vec2::splat(24.0));
            let own = games.iter().find(|g| g.app_id == app).and_then(|g| g.icon.clone()).unwrap_or_else(|| art::header(app));
            w::paint_cover(ui, icon, &own, CornerRadius::same(2));
            x = icon.right() + 8.0;
        }
        s::galley(ui.painter(), pos2(x, rect.center().y), Align::Min, web::cut(ui.painter(), &name, w::font(13.0), NAME, rect.right() - x - 30.0), NAME);
        s::arrow_down(ui.painter(), rect.right_center() - vec2(14.0, 0.0), NAME);
        let mut go = None;
        s::menu_under(&resp, 0, |ui| {
            ui.set_width(300.0);
            let (field, _) = ui.allocate_exact_size(vec2(300.0, 36.0), Sense::hover());
            ui.painter().rect_filled(field, CornerRadius::ZERO, hex(0x23262e));
            web::entry(ui, Id::unique("steam-market-game-words"), field.shrink2(vec2(12.0, 1.0)), &mut self.game_words, (t!("Find a game"), hex(0xafafaf)));
            let words = self.game_words.trim().to_lowercase();
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                if words.is_empty() && s::menu_check(ui, t!("All games"), app == 0).clicked() {
                    go = Some(0);
                }
                for game in games.iter().filter(|g| words.is_empty() || g.name.to_lowercase().contains(&words)) {
                    if s::menu_check(ui, &game.name, game.app_id == app).clicked() {
                        go = Some(game.app_id);
                    }
                }
            });
        });
        if let Some(app) = go {
            self.game_words.clear();
            self.go(ctx, format!("search/{app}/{}", self.query.text));
        }
    }

    /// A group of tags: a dark row that opens, then boxes to tick.
    fn facet(&mut self, ui: &mut Ui, facet: &Facet) {
        let chosen = self.query.tags.get(&facet.name).map_or(0, Vec::len);
        let label = if chosen > 0 { format!("{} ({chosen})", facet.label) } else { facet.label.clone() };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 33.0), Sense::hover());
        let resp = web::spot(ui, ("facet", &facet.name), rect, &label);
        ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(hex(0x323742), hex(0x4a5260), web::over(ui, &resp)));
        s::galley(ui.painter(), rect.left_center() + vec2(12.0, 0.0), Align::Min, web::cut(ui.painter(), label.trim(), w::font_medium(13.0), NAME, rect.width() - 50.0), NAME);
        s::arrow_down(ui.painter(), rect.right_center() - vec2(17.0, 0.0), NAME);
        if resp.clicked() && !self.open.remove(&facet.name) {
            self.open.insert(facet.name.clone());
        }
        ui.add_space(8.0);
        if !self.open.contains(&facet.name) {
            return;
        }
        let mut tags: Vec<_> = facet.tags.iter().collect();
        tags.sort_by_key(|t| std::cmp::Reverse(t.2));
        let high = (tags.len() as f32 * 26.0).min(312.0);
        egui::ScrollArea::vertical().id_salt(("steam-market-facet", &facet.name)).max_height(high).auto_shrink([false, true]).show(ui, |ui| {
            for (tag, name, n) in tags {
                let list = self.query.tags.get(&facet.name);
                let on = list.is_some_and(|l| l.contains(tag));
                let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
                let mark = Rect::from_center_size(row.left_center() + vec2(18.0, 0.0), Vec2::splat(16.0));
                ui.painter().rect_filled(mark, CornerRadius::same(2), if on { BUY } else { FIELD });
                if on {
                    web::tick(ui.painter(), mark.shrink(4.0), 2.0, Color32::WHITE);
                }
                let color = w::mix(TEXT, Color32::WHITE, web::over(ui, &resp));
                let count = s::line(ui.painter(), row.right_center() - vec2(14.0, 0.0), Align::Max, &web::count(*n), w::font(12.0), hex(0x67707b)).left();
                s::galley(ui.painter(), pos2(mark.right() + 8.0, row.center().y), Align::Min, web::cut(ui.painter(), name, w::font(13.0), color, count - mark.right() - 16.0), color);
                s::focus(ui, &resp, row, CornerRadius::ZERO);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    let list = self.query.tags.entry(facet.name.clone()).or_default();
                    if on { list.retain(|x| x != tag) } else { list.push(tag.clone()) }
                    if list.is_empty() {
                        self.query.tags.remove(&facet.name);
                    }
                }
            }
        });
        ui.add_space(8.0);
    }

    // ---------- an item ----------

    fn item(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, app: AppId, name: &str) {
        plain_ground(ui);
        scene(ui, app);
        self.band(ui, ctx);
        ui.add_space(12.0);
        let left = left_of(ui, WIDE);
        let right = ui.max_rect().right() - (left - ui.max_rect().left());
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        feedback(ui, ctx, pos2(right, row.top()));
        let language = i18n::language().steam_name().to_owned();
        let request = Request::MarketItem { app_id: app, name: name.to_owned(), language: language.clone() };
        let item = match ask(ctx, request.clone()) {
            None => return w::loading(ui, t, t!("Loading…")),
            Some(Err(e)) => return failed(ui, ctx, request, e),
            Some(Ok(Page::MarketItem(i))) => i,
            Some(Ok(_)) => return,
        };
        // Market > game > item.
        ui.add_space(4.0);
        let (way, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
        let game = if item.good.game.is_empty() { ctx.state.app_name(app).unwrap_or_default() } else { &item.good.game };
        let mut x = left;
        // A weapon has its kind and its name between them.
        let kinds = if item.variants.iter().any(|v| !v.wear.is_empty()) { &item.tags[..item.tags.len().min(2)] } else { &[] };
        let way_there: Vec<&str> = [t!("Market home"), game].into_iter().chain(kinds.iter().map(|k| k.1.as_str())).chain([item.title.as_str()]).collect();
        let last = way_there.len() - 1;
        for (i, label) in way_there.into_iter().enumerate() {
            if i > 0 {
                x = s::line(ui.painter(), pos2(x + 4.0, way.center().y), Align::Min, ">", w::font(13.0), hex(0x636b74)).right() + 4.0;
            }
            let resp = web::link_at(ui, ("way", i), pos2(x, way.center().y), label, w::font(13.0), TEXT);
            x = resp.rect.right();
            if resp.clicked() && i < last {
                self.go(ctx, if i == 0 { String::new() } else { format!("search/{app}/{}", if i > 1 { label } else { "" }) });
            }
        }
        ui.add_space(13.0);
        hero(ui, item, game, app, left, right);
        if item.commodity {
            ui.add_space(12.0);
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::hover());
            let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
            ui.painter().rect_filled(rect, CornerRadius::same(2), Color32::from_black_alpha(56));
            let words = t!("This item is a commodity: every copy of it is the same. Single offers can't be bought. Instead you place an order to buy at a price, and it is filled by the cheapest offer.");
            let mut job = egui::text::LayoutJob::single_section(words.to_owned(), egui::TextFormat { line_height: Some(17.0), ..egui::TextFormat::simple(w::font(13.0), GREY) });
            job.wrap.max_width = rect.width() - 32.0;
            job.halign = Align::Center;
            let text = ui.painter().layout_job(job);
            ui.painter().galley(pos2(rect.center().x, rect.center().y - text.size().y / 2.0), text, GREY);
        } else if !item.tags.is_empty() {
            tags_line(ui, item, left, right);
        }
        if item.variants.len() > 1 {
            ui.add_space(30.0);
            if let Some(variant) = variants(ui, item, left, right) {
                self.go(ctx, format!("item/{app}/{variant}"));
            }
        } else {
            ui.add_space(32.0);
        }
        // Everything below stands on a darker ground.
        let under = ui.painter().add(Shape::Noop);
        let from = ui.cursor().min;
        ui.add_space(24.0);
        let url = client::market::listing_url(app, &item.good.hash_name);
        // What has states stands on a ground from side to side, the rest on a narrower one.
        let (left, right, out) = if item.commodity { (left + 8.0, right - 8.0, 26.0) } else { (left, right, WIDE) };
        if let Some(book) = item.book.as_ref().filter(|_| item.commodity) {
            orders(ui, book, left, right, &url);
            ui.add_space(32.0);
        }
        if item.history.len() > 1 {
            self.history(ui, item, left, right);
            ui.add_space(32.0);
        }
        if item.commodity {
            if let Some(book) = item.book.as_ref().filter(|b| !(b.sell.is_empty() && b.buy.is_empty())) {
                depth(ui, book, left, right);
                ui.add_space(32.0);
            }
        } else {
            order_bar(ui, item, &url, left, right);
            ui.add_space(40.0);
            self.offers(ui, t, ctx, item, app, &language, &url, left, right);
        }
        ui.add_space(60.0);
        let area = Rect::from_min_max(pos2(left - out, from.y), pos2(right + out, ui.cursor().top())).intersect(ui.max_rect().with_max_y(f32::INFINITY));
        ui.painter().set(under, Shape::rect_filled(area, CornerRadius::ZERO, DARK));
    }

    /// The median prices as a line over bars of how many were sold.
    fn history(&mut self, ui: &mut Ui, item: &ItemPage, left: f32, right: f32) {
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        s::line(ui.painter(), pos2(left, head.top() + 24.0), Align::Min, t!("Median Sale Prices"), w::font(18.0), hex(0xd6d9dc));
        let bar = Rect::from_min_max(pos2(right - 334.0, head.top()), pos2(right, head.top() + 36.0));
        ui.painter().rect_filled(bar, CornerRadius::same(2), CARD);
        for (i, (span, label)) in [(Span::Week, t!("Week")), (Span::Month, t!("Month")), (Span::Year, t!("Year")), (Span::All, t!("Lifetime"))].into_iter().enumerate() {
            let slot = Rect::from_min_size(bar.min + vec2(4.0 + 81.5 * i as f32, 4.0), vec2(81.5, 28.0));
            let resp = web::spot(ui, ("span", i), slot, label);
            let on = self.span == span;
            if on {
                ui.painter().rect_filled(slot, CornerRadius::same(1), FIELD);
            }
            let color = if on { hex(0xe3e3e3) } else { w::mix(hex(0xafafaf), Color32::WHITE, web::over(ui, &resp)) };
            s::line(ui.painter(), slot.center(), Align::Center, label, w::font(13.0), color);
            if resp.clicked() {
                self.span = span;
            }
        }
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 360.0), Sense::hover());
        let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
        ui.painter().rect_filled(rect, CornerRadius::ZERO, CARD);
        let end = item.history.last().map_or(0, |h| h.0);
        let from = end.saturating_sub(self.span.seconds());
        let points = &item.history[item.history.partition_point(|h| h.0 < from)..];
        prices(ui, rect, points, item.currency);
    }

    /// What people sell, one by one. A weapon has its states and its qualities at the left.
    #[allow(clippy::too_many_arguments)]
    fn offers(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, item: &ItemPage, app: AppId, language: &str, url: &str, left: f32, right: f32) {
        let ask_from = |start: u32| Request::MarketOffers { of: item.stall.clone(), start, language: language.to_owned() };
        // The page itself has the offers of an item without states.
        let own = item.stall.filters.is_empty() && !item.listing.offers.is_empty();
        let mut lists = vec![];
        let (mut waiting, mut error) = (false, None);
        if own {
            lists.push(&item.listing);
        }
        for _ in own as u32..=self.more_offers {
            let start = lists.iter().map(|l| l.offers.len() as u32).sum();
            match ask(ctx, ask_from(start)) {
                Some(Ok(Page::MarketOffers(more))) => {
                    lists.push(more);
                    if more.offers.is_empty() {
                        break;
                    }
                }
                Some(Err(e)) => {
                    error = Some((ask_from(start), e));
                    break;
                }
                Some(Ok(_)) => break,
                None => {
                    waiting = true;
                    break;
                }
            }
        }
        let all: Vec<&Offer> = lists.iter().flat_map(|l| &l.offers).collect();
        let total = lists.first().map_or(0, |l| l.total);
        let area = ui.available_rect_before_wrap();
        let states = item.variants.iter().any(|v| !v.wear.is_empty());
        let (left, right) = if states { (left + 14.0, right - 14.0) } else { (left, right) };
        let mut bottom = area.top();
        if states {
            let mut side = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, area.top()), pos2(left + 300.0, f32::INFINITY))));
            side.spacing_mut().item_spacing = Vec2::ZERO;
            if let Some(variant) = narrow(&mut side, item) {
                self.go(ctx, format!("item/{app}/{variant}"));
            }
            bottom = side.min_rect().bottom();
        }
        let (columns, from) = if states { (3, left + 324.0) } else { (4, left) };
        let mut main = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(from, area.top()), pos2(right, f32::INFINITY))));
        main.spacing_mut().item_spacing = Vec2::ZERO;
        let (head, _) = main.allocate_exact_size(vec2(main.available_width(), 44.0), Sense::hover());
        if !lists.is_empty() {
            s::line(main.painter(), head.min + vec2(0.0, 18.0), Align::Min, &t!("{n} results found:", n = web::count(total)), w::font(13.0), GREY);
        }
        let step = (right - from + 16.0) / columns as f32;
        for (r, row) in all.chunks(columns).enumerate() {
            let notes = row.iter().map(|o| o.notes.len().min(2)).max().unwrap_or(0) as f32;
            let high = 278.0 + 24.0 * notes + if states { 73.0 } else { 0.0 };
            let (line, _) = main.allocate_exact_size(vec2(main.available_width(), high + 16.0), Sense::hover());
            if !main.is_rect_visible(line) {
                continue;
            }
            for (c, offer) in row.iter().enumerate() {
                let rect = Rect::from_min_size(pos2(from + step * c as f32, line.top()), vec2(step - 16.0, high));
                if offer_card(&mut main, (r, c), rect, offer, states) {
                    crate::links::open_http(url);
                }
            }
        }
        if waiting {
            w::loading(&mut main, t, t!("Loading…"));
        } else if let Some((request, e)) = error {
            failed(&mut main, ctx, request, e);
        } else if (all.len() as u64) < total && lists.last().is_some_and(|l| !l.offers.is_empty()) && self.more_offers < 20 && main.cursor().top() < main.clip_rect().bottom() + 300.0 {
            self.more_offers += 1;
        }
        let bottom = bottom.max(main.min_rect().bottom());
        ui.allocate_rect(area.with_max_y(bottom), Sense::hover());
    }
}

/// The state and the quality of a weapon, beside its offers. Returns the one that was chosen.
fn narrow(ui: &mut Ui, item: &ItemPage) -> Option<String> {
    let all = &item.variants;
    let now = all.iter().find(|v| v.hash_name == item.good.hash_name)?;
    let mut picked = None;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::hover());
    s::line(ui.painter(), head.min + vec2(0.0, 16.0), Align::Min, t!("Filter offers…"), w::font_bold(15.0), TEXT);
    let title = |ui: &mut Ui, words: &str| {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        s::line(ui.painter(), line.min + vec2(0.0, 8.0), Align::Min, words, w::font_medium(13.0), hex(0xd6d9dc));
    };
    let group = |kind: usize| item.tags.get(kind).map(|t| t.0.trim().to_owned());
    // The state, in the words of the tabs.
    title(ui, &group(item.tags.len().saturating_sub(1)).unwrap_or_default());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let resp = web::spot(ui, "state", rect, &now.label);
    ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(FIELD, hex(0x67707b), web::over(ui, &resp)));
    s::galley(ui.painter(), rect.left_center() + vec2(8.0, 0.0), Align::Min, web::cut(ui.painter(), &now.label, w::font_medium(13.0), NAME, rect.width() - 40.0), NAME);
    s::arrow_down(ui.painter(), rect.right_center() - vec2(14.0, 0.0), NAME);
    s::menu_under(&resp, 0, |ui| {
        for v in all.iter().filter(|v| v.quality == now.quality && !v.hash_name.is_empty()) {
            if s::menu_check(ui, &v.label, v.hash_name == now.hash_name).clicked() {
                picked = Some(v.hash_name.clone());
            }
        }
    });
    let kinds: Vec<_> = QUALITIES.iter().filter(|q| all.iter().any(|v| v.quality == q.0)).collect();
    if kinds.len() < 2 {
        return picked;
    }
    ui.add_space(32.0);
    title(ui, &item.tags.iter().rev().nth(2).map(|t| t.0.trim().to_owned()).unwrap_or_default());
    let (pad, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0 + 40.0 * kinds.len().div_ceil(2) as f32), Sense::hover());
    ui.painter().rect_filled(pad, CornerRadius::same(2), hex(0x0e1318));
    for (i, (quality, label, _)) in kinds.into_iter().enumerate() {
        let label = if label.is_empty() { t!("Normal|quality") } else { label };
        let slot = Rect::from_min_size(pad.min + vec2(4.0 + 148.0 * (i % 2) as f32, 4.0 + 40.0 * (i / 2) as f32), vec2(144.0, 36.0));
        let on = now.quality == *quality;
        if flat_at(ui, ("kind", quality), slot, label, if on { BUY } else { FIELD }).clicked() && !on {
            picked = all.iter().find(|v| v.quality == *quality && v.wear == now.wear).or_else(|| all.iter().find(|v| v.quality == *quality)).map(|v| v.hash_name.clone());
        }
    }
    picked
}

/// The way to order an item at a price, with what others offer for it.
fn order_bar(ui: &mut Ui, item: &ItemPage, url: &str, left: f32, right: f32) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 75.0), Sense::hover());
    s::line(ui.painter(), pos2(left, area.top() - 4.0), Align::Min, t!("Place a buy order:"), w::font(18.0), hex(0xd6d9dc));
    let bar = Rect::from_min_max(pos2(left, area.top() + 15.0), pos2(right, area.bottom()));
    ui.painter().rect_filled(bar, CornerRadius::same(2), CARD);
    let label = t!("Place buy order…");
    let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x + 32.0;
    let button = Rect::from_min_size(pos2(bar.right() - 12.0 - wide, bar.center().y - 18.0), vec2(wide, 36.0));
    if flat_at(ui, "order", button, label, FIELD).on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http(url);
    }
    let hint = s::line(ui.painter(), pos2(button.left() - 8.0, bar.center().y), Align::Max, t!("Don't see the item or the price you want?"), w::font(13.0), GREY);
    if let Some(book) = item.book.as_ref().filter(|b| !b.buy.is_empty()) {
        let words = t!("{n} requests to buy at {price} or lower", n = web::count(book.buyers), price = money(book.buy[0].0 as i64, book.currency));
        s::galley(ui.painter(), pos2(bar.left() + 14.0, bar.center().y), Align::Min, web::cut(ui.painter(), &words, w::font(13.0), GREY, hint.left() - bar.left() - 28.0), GREY);
    }
}

/// "12,50" or "12.5" as cents, 0 when it is no price.
fn cents(text: &str) -> u64 {
    text.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0).map_or(0, |v| (v * 100.0).round() as u64)
}

/// "Give feedback" at the right under the band.
fn feedback(ui: &Ui, ctx: &mut Ctx, corner: Pos2) {
    let label = t!("Give Feedback|market");
    let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), GREY).size().x + 32.0;
    let rect = Rect::from_min_size(pos2(corner.x - wide, corner.y), vec2(wide, 36.0));
    let resp = web::spot(ui, "feedback", rect, label);
    ui.painter().rect_filled(rect, CornerRadius::same(2), Color32::from_black_alpha(56));
    s::line(ui.painter(), rect.center(), Align::Center, label, w::font(13.0), w::mix(hex(0x8b929a), Color32::WHITE, web::over(ui, &resp)));
    if resp.clicked() {
        ctx.navigate("discussions", Some("0/groups/community_market/discussions/".into()));
    }
}

/// The grey ground of a search and of an item, lighter in the corners at the top.
fn plain_ground(ui: &Ui) {
    let from = ui.cursor().min;
    ui.painter().rect_filled(ui.clip_rect(), CornerRadius::ZERO, GROUND);
    let top = Rect::from_min_size(from + vec2(0.0, 127.0), vec2(ui.available_width(), 380.0));
    ui.painter().add(s::shaded(top, 16, 6, 0.0, |at| {
        let x = ((at.x - top.center().x).abs() / (top.width() / 2.0)).powi(2);
        hex(0x3f4249).gamma_multiply(x * (1.0 - (at.y - top.top()) / top.height()))
    }));
}

/// A little of the picture of the game, blurred, behind the top of an item.
fn scene(ui: &Ui, app: AppId) {
    let area = Rect::from_min_size(ui.cursor().min + vec2(0.0, 127.0), vec2(ui.available_width(), 560.0));
    if let Some(shape) = w::blurred_background_shape(ui, area, area, &art::hero(app)) {
        ui.painter().add(shape);
        ui.painter().add(s::shaded(area, 24, 12, 0.0, |at| {
            let end = (1.0 - (at.y - area.top()) / area.height()).max(0.0);
            w::mix(GROUND, hex(0x30343c), end).gamma_multiply(1.0 - 0.12 * end)
        }));
    }
}

/// A box of the front: darker than the sky, a little more so in its middle.
fn panel(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, CornerRadius::same(4), Color32::from_black_alpha(51));
    let inner = rect.shrink(3.0);
    ui.painter().add(s::shaded(inner, 16, 6, 0.0, |at| {
        let d = (((at.x - rect.center().x) / (rect.width() / 2.0)).powi(2) + ((at.y - rect.center().y) / (rect.height() / 2.0)).powi(2)).sqrt();
        Color32::from_black_alpha((80.0 * (1.0 - d).max(0.0)) as u8)
    }));
}

/// The greeting for somebody who is not signed in.
fn welcome(ui: &mut Ui, left: f32, right: f32) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 176.0), Sense::hover());
    let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
    panel(ui, rect);
    s::line(ui.painter(), rect.min + vec2(48.0, 66.0), Align::Min, t!("Welcome|market"), w::font_medium(28.0), NAME);
    s::galley(ui.painter(), rect.min + vec2(48.0, 95.5), Align::Min, web::cut(ui.painter(), t!("to the Steam Community Market"), w::font_medium(18.0), GREEN, 350.0), GREEN);
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(rect.min + vec2(424.0, 48.0), rect.max - vec2(48.0, 0.0))));
    text.spacing_mut().item_spacing = Vec2::ZERO;
    web::paragraph(&mut text, t!("The Community Market works for some kinds of in-game and Steam Community items. They can be sold to other members of the community for Steam Wallet funds, which buy games, in-game items or other things on the Market."), w::font(13.0), 17.0, GREY, 5);
    text.add_space(10.0);
    if web::link(&mut text, t!("Read the Community Market FAQ"), w::font(13.0), GREY).clicked() {
        crate::links::open_http("https://steamcommunity.com/market/faq/");
    }
}

/// The two buttons that go on in a row of cards. `corner`: their right top.
fn arrows(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug + Copy, corner: Pos2, at: &mut usize, step: usize, last: usize) {
    for (forward, x) in [(false, 124.0), (true, 60.0)] {
        let rect = Rect::from_min_size(corner - vec2(x, 0.0), vec2(60.0, 24.0));
        let on = if forward { *at < last } else { *at > 0 };
        let resp = web::spot(ui, (id, forward), rect, if forward { t!("Next") } else { t!("Previous") });
        let k = if on { web::over(ui, &resp) } else { 0.0 };
        let dim = if on { 1.0 } else { 0.35 };
        ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(FIELD, hex(0x67707b), k).gamma_multiply(dim));
        let c = rect.center();
        let x = |v: f32| c.x + if forward { v } else { -v };
        ui.painter().add(Shape::line(vec![pos2(x(-2.5), c.y - 5.0), pos2(x(2.5), c.y), pos2(x(-2.5), c.y + 5.0)], Stroke::new(2.0, Color32::WHITE.gamma_multiply(dim))));
        if resp.clicked() && on {
            *at = if forward { *at + step } else { at.saturating_sub(step) };
        }
    }
}

fn two_lines(p: &Painter, name: &str, width: f32) -> bool {
    p.layout_no_wrap(name.to_owned(), w::font_bold(15.0), NAME).size().x > width
}

/// The ground of a card in the color of its rarity: a thin edge and light at the top.
fn rare(p: &Painter, rect: Rect, color: Color32, k: f32) {
    p.rect_filled(rect, CornerRadius::same(2), CARD);
    let top = rect.with_max_y(rect.top() + rect.height() * 0.15);
    p.add(s::shaded(top.shrink2(vec2(1.0, 0.0)), 8, 4, 0.0, |at| {
        let x = ((at.x - rect.center().x) / rect.width() / 0.959).powi(2);
        let y = ((at.y - rect.top()) / rect.height() + 0.053) / 0.1845;
        color.gamma_multiply(0.42 * (1.0 - (x + y * y).sqrt()).max(0.0) * (1.0 + k))
    }));
    parts::frame(p, rect, w::mix(CARD, color, 0.42 + 0.58 * k), 2);
}

/// A kind of item: what it is, its name, its picture, how many are for sale and
/// the lowest price. `game`: with a line for the game. True when it was clicked.
fn good_card(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, good: &Good, game: bool) -> bool {
    let resp = web::spot(ui, id, rect, &good.name);
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let k = web::over(ui, &resp);
    let p = ui.painter().clone();
    rare(&p, rect, rarity(&good.color), k);
    let (x, room) = (rect.left() + 12.0, rect.width() - 24.0);
    let mut y = rect.top() + 12.0;
    if !good.kind.is_empty() {
        s::galley(&p, pos2(x, y + 8.5), Align::Min, web::cut(&p, &good.kind, w::font(13.0), GREY, room), GREY);
        y += 17.0;
    }
    let mut name = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, y), vec2(room, 44.0))));
    web::paragraph(&mut name, &good.name, w::font_bold(15.0), 20.0, NAME, 2);
    // From the bottom: the price, how many, the game.
    let button = Rect::from_min_max(pos2(x, rect.bottom() - 45.0), pos2(rect.right() - 12.0, rect.bottom() - 12.0));
    p.rect_filled(button, CornerRadius::same(2), w::mix(FIELD, hex(0x67707b), k));
    let price = if good.price.is_empty() { t!("No offers").to_owned() } else { t!("Starting at {price}", price = good.price) };
    s::line(&p, button.center(), Align::Center, &price, w::font(13.0), NAME);
    s::galley(&p, pos2(x, button.top() - 17.0), Align::Min, web::cut(&p, &t!("Quantity for sale: {n}", n = web::count(good.for_sale)), w::font(13.0), GREY, room), GREY);
    let mut bottom = button.top() - 33.0;
    if game {
        let icon = Rect::from_min_size(pos2(x, button.top() - 43.0), Vec2::splat(18.0));
        if let Some(url) = &good.game_icon {
            w::paint_cover(ui, icon, url, CornerRadius::same(2));
        }
        s::galley(&p, pos2(icon.right() + 4.0, icon.center().y), Align::Min, web::cut(&p, &good.game, w::font_medium(13.0), TEXT, room - 24.0), TEXT);
        bottom = icon.top() - 8.0;
    }
    let picture = Rect::from_min_max(pos2(x + 13.0, bottom - 144.0), pos2(rect.right() - 25.0, bottom));
    w::paint_contain(ui, picture, &icon_url(&good.icon, 360), Align2::CENTER_CENTER);
    resp.clicked()
}

/// A long fraction with nine places, as Steam writes it; anything else as it is.
fn fraction(value: &str) -> String {
    let Some(v) = value.parse::<f64>().ok().filter(|_| value.contains('.')) else { return value.to_owned() };
    let text = format!("{v:.9}");
    match i18n::language() {
        i18n::Lang::French | i18n::Lang::Spanish | i18n::Lang::Russian => text.replace('.', ","),
        _ => text,
    }
}

/// One offer with its price and the button to buy, which leads to Steam's page.
/// `worn`: with a bar that shows how worn it is.
fn offer_card(ui: &mut Ui, id: (usize, usize), rect: Rect, offer: &Offer, worn: bool) -> bool {
    let p = ui.painter().clone();
    rare(&p, rect, rarity(&offer.color), 0.0);
    let (x, room) = (rect.left() + 12.0, rect.width() - 24.0);
    s::galley(&p, pos2(x, rect.top() + 20.5), Align::Min, web::cut(&p, &offer.kind, w::font(13.0), GREY, room), GREY);
    let mut name = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, rect.top() + 29.0), vec2(room, 44.0))));
    web::paragraph(&mut name, &offer.name, w::font_bold(15.0), 20.0, NAME, 2);
    let button_wide = p.layout_no_wrap(t!("Buy|market").to_owned(), w::font(12.0), NAME).size().x + 24.0;
    let button = Rect::from_min_size(pos2(rect.right() - 12.0 - button_wide, rect.bottom() - 36.0), vec2(button_wide, 24.0));
    let resp = web::spot(ui, ("buy", id), button, &t!("Buy for {price}", price = offer.price));
    p.rect_filled(button, CornerRadius::same(2), w::mix(SELL, Color32::WHITE, 0.2 * web::over(ui, &resp)));
    s::line(&p, button.center(), Align::Center, t!("Buy|market"), w::font(12.0), Color32::WHITE);
    s::line(&p, pos2(button.left() - 10.0, button.center().y), Align::Max, &offer.price, w::font(13.0), NAME);
    let mut y = button.top() - 18.0;
    if worn {
        // The one note with a fraction is the wear, from 0 to 1.
        let bar = Rect::from_min_size(pos2(x, button.top() - 24.0), vec2(room, 8.0));
        if let Some(wear) = offer.notes.iter().find_map(|n| n.1.contains('.').then(|| n.1.parse::<f32>().ok()).flatten()).filter(|v| (0.0..=1.0).contains(v)) {
            let mut from = 0.0;
            for (color, to) in WEAR.into_iter().zip([0.07, 0.15, 0.38, 0.45, 1.0]) {
                p.rect_filled(Rect::from_min_max(pos2(x + room * from, bar.top()), pos2(x + room * to, bar.bottom())), CornerRadius::same(if from == 0.0 || to == 1.0 { 3 } else { 0 }), color);
                from = to;
            }
            let at = pos2(x + room * wear, bar.bottom() - 3.0);
            p.add(Shape::line(vec![at + vec2(-4.5, 5.0), at, at + vec2(4.5, 5.0)], Stroke::new(2.0, Color32::WHITE)));
        }
        y = bar.top() - 23.0;
    }
    for (label, value) in offer.notes.iter().take(2).rev() {
        s::galley(&p, pos2(x, y), Align::Min, web::cut(&p, &format!("{}: {}", label.trim(), fraction(value)), w::font(12.0), GREY, room), GREY);
        y -= 24.0;
    }
    let picture = Rect::from_min_max(pos2(x + 13.0, rect.top() + 72.0), pos2(rect.right() - 25.0, (y + 6.0).clamp(rect.top() + 160.0, rect.top() + 226.0)));
    w::paint_contain(ui, picture, &icon_url(&offer.icon, 360), Align2::CENTER_CENTER);
    resp.on_hover_text(crate::links::where_it_opens()).clicked()
}

/// One of the account's own offers or orders. `Some(true)`: take it away, `Some(false)`: open the item.
#[allow(clippy::too_many_arguments)]
fn own_row(ui: &mut Ui, id: (&str, u64), rect: Rect, icon: &str, name: &str, color: Option<&str>, under: &str, middle: &str, price: &str, own: &str) -> Option<bool> {
    let open = web::spot(ui, (id, "open"), rect.with_max_x(rect.right() - 120.0), name);
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(2), w::mix(CARD, FIELD, web::over(ui, &open)));
    let picture = Rect::from_min_size(rect.min + vec2(8.0, 8.0), Vec2::splat(42.0));
    p.rect_filled(picture, CornerRadius::ZERO, hex(0x1d1f23));
    w::paint_contain(ui, picture, &icon_url(icon, 96), Align2::CENTER_CENTER);
    let ink = color.map_or(NAME, rarity);
    let room = rect.right() - 420.0 - picture.right();
    s::galley(&p, pos2(picture.right() + 12.0, rect.top() + 21.0), Align::Min, web::cut(&p, name, w::font_medium(14.0), ink, room), ink);
    s::galley(&p, pos2(picture.right() + 12.0, rect.top() + 40.0), Align::Min, web::cut(&p, under, w::font(12.0), GREY, room), GREY);
    s::line(&p, pos2(rect.right() - 318.0, rect.center().y), Align::Center, middle, w::font(13.0), GREY);
    let y = rect.center().y;
    s::line(&p, pos2(rect.right() - 178.0, if own.is_empty() { y } else { y - 8.0 }), Align::Center, price, w::font(13.0), NAME);
    s::line(&p, pos2(rect.right() - 178.0, y + 9.0), Align::Center, own, w::font(12.0), GREY);
    let label = t!("Remove|market");
    let wide = p.layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x + 24.0;
    let button = Rect::from_min_size(pos2(rect.right() - 12.0 - wide, y - 14.0), vec2(wide, 28.0));
    if flat_at(ui, (id, "cancel"), button, label, FIELD).clicked() {
        return Some(true);
    }
    open.clicked().then_some(false)
}

/// The item itself: its picture at the left, what it is at the right. A long
/// text has more room than a short one.
fn hero(ui: &mut Ui, item: &ItemPage, game: &str, app: AppId, left: f32, right: f32) {
    let p = ui.painter().clone();
    let long = item.lines.iter().any(|l| p.layout_no_wrap(l.0.clone(), w::font(13.0), TEXT).size().x > 514.0);
    let (high, text, down) = if long { (342.0, 662.0, 0.0) } else { (354.0, 756.0, 4.0) };
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
    let dark = hex(0x1d1f23);
    p.add(s::shaded(rect, 12, 1, 0.0, |at| dark.gamma_multiply(0.72 + 0.24 * ((at.x - rect.left()) / rect.width() * 1.6).min(1.0))));
    let picture = Rect::from_center_size(pos2(left + text / 2.0 + 6.0, rect.center().y), vec2(360.0, 306.0));
    w::paint_contain(ui, picture, &icon_url(&item.large_icon, 512), Align2::CENTER_CENTER);
    let x = left + text;
    let room = (right - x - 24.0).max(120.0);
    let color = if item.good.color.len() == 6 { rarity(&item.good.color) } else { NAME };
    let mut words = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, rect.top() + 25.0 + down), vec2(room, 320.0))));
    words.spacing_mut().item_spacing = Vec2::ZERO;
    words.set_clip_rect(rect.intersect(ui.clip_rect()));
    web::paragraph(&mut words, &item.title, w::font_bold(22.0), 28.0, color, 2);
    words.add_space(11.0);
    let (kind, _) = words.allocate_exact_size(vec2(room, 40.0), Sense::hover());
    let logo = Rect::from_min_size(kind.min, Vec2::splat(32.0));
    w::paint_cover(&words, logo, item.good.game_icon.as_deref().unwrap_or(&art::header(app)), CornerRadius::same(2));
    s::galley(&p, pos2(logo.right() + 8.0, kind.top() + 7.5), Align::Min, web::cut(&p, game, w::font(13.0), GREY, room - 44.0), GREY);
    s::galley(&p, pos2(logo.right() + 8.0, kind.top() + 24.5), Align::Min, web::cut(&p, &item.good.kind, w::font(13.0), GREY, room - 44.0), GREY);
    let mut blank = true;
    for (line, color) in &item.lines {
        // Empty lines part what is written, one at a time.
        if line.is_empty() {
            if !std::mem::replace(&mut blank, true) {
                words.add_space(17.0);
            }
            continue;
        }
        blank = false;
        let color = if color.len() == 6 { rarity(color) } else { TEXT };
        // Some games write HTML here. Its links lead nowhere in a description.
        let look = Theme { text: color, accent: color, widget_style: ui::WidgetStyle::Steam, ..Default::default() };
        rich::show_as(&mut words, &look, &rich::parse(&line.replace('\n', "<br>")), (13.0, 17.0, 10.0));
        if words.cursor().top() > rect.bottom() - 40.0 {
            break;
        }
    }
}

/// "Type: Rifle   Weapon: AK-47": the tags in one centered line.
fn tags_line(ui: &mut Ui, item: &ItemPage, left: f32, right: f32) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let mut job = egui::text::LayoutJob::default();
    let format = |color| egui::TextFormat::simple(w::font(13.0), color);
    for (i, (group, name)) in item.tags.iter().enumerate() {
        job.append(&format!("{}: ", group.trim()), if i > 0 { 16.0 } else { 0.0 }, format(hex(0x67707b)));
        job.append(name, 0.0, format(hex(0xd6d9dc)));
    }
    s::galley(ui.painter(), pos2((left + right) / 2.0, row.top() + 21.0), Align::Center, s::cut_job(ui.painter(), job, right - left), TEXT);
}

/// The color over a tab, from new to worn.
const WEAR: [Color32; 5] = [hex(0x2f7a1f), hex(0x7bb662), hex(0xe0b050), hex(0xc05a4a), hex(0x8a4038)];

/// Steam's tags for what sets a weapon apart, with the names it keeps in every language.
const QUALITIES: [(&str, &str, Color32); 3] = [("normal", "", TEXT), ("strange", "StatTrak™", hex(0xcf6a32)), ("tournament", "Souvenir", hex(0xffd700))];

/// The states of an item as tabs with their lowest prices. Where a state has
/// several qualities there is one tab for each state, and switches at the right
/// choose the quality. Returns the one that was clicked.
fn variants(ui: &mut Ui, item: &ItemPage, left: f32, right: f32) -> Option<String> {
    let all = &item.variants;
    let mut wears: Vec<&str> = all.iter().map(|v| v.wear.as_str()).collect();
    wears.sort_unstable();
    wears.dedup();
    let now = all.iter().find(|v| v.hash_name == item.good.hash_name);
    let quality = now.map_or("normal", |v| v.quality.as_str());
    let of = |wear: &str, quality: &str| all.iter().find(|v| v.wear == wear && v.quality == quality);
    let by_wear = wears.len() > 1 && !wears.contains(&"") && all.iter().any(|v| v.quality == "normal");
    // The plain one stands for its state; without states every one has its own tab.
    let tabs: Vec<(String, Option<&Variant>, Vec<(&Variant, Color32)>)> = if by_wear {
        wears
            .iter()
            .filter_map(|wear| {
                let label = of(wear, "normal").map(|v| v.label.clone()).or_else(|| all.iter().find(|v| v.wear == *wear).map(|v| v.label.clone()))?;
                let others = QUALITIES[1..].iter().filter(|q| q.0 == "strange" || quality == q.0).filter_map(|(q, _, c)| of(wear, q).map(|v| (v, *c))).take(1).collect();
                Some((label, of(wear, quality).or_else(|| of(wear, "normal")).or_else(|| of(wear, "")), others))
            })
            .collect()
    } else {
        all.iter().map(|v| (v.label.clone(), Some(v), Vec::new())).collect()
    };
    let p = ui.painter().clone();
    let wide = |label: &str| p.layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x.max(40.0) + 32.0;
    // The switches: only for qualities that this item comes in.
    let switches: Vec<(&str, &str, Color32)> = QUALITIES[1..].iter().filter(|q| by_wear && all.iter().any(|v| v.quality == q.0)).copied().collect();
    let switch_wide = |label: &str| p.layout_no_wrap(label.to_owned(), w::font(13.0), NAME).size().x + 58.0;
    let extra: f32 = switches.iter().map(|s| switch_wide(s.1)).sum();
    let high = if by_wear { 75.0 } else { 62.0 };
    let mut picked = None;
    let mut rest = &tabs[..];
    while !rest.is_empty() {
        // As many as fit in a row.
        let mut sum = 0.0;
        let room = right - left - extra;
        let n = rest.iter().take_while(|t| { sum += wide(&t.0) + 12.0; sum - 12.0 <= room }).count().max(1);
        let (row, next) = rest.split_at(n);
        let total: f32 = row.iter().map(|t| wide(&t.0) + 12.0).sum::<f32>();
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
        let mut x = (left + right - total - extra) / 2.0;
        for (i, (label, variant, others)) in row.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(x, line.top()), vec2(wide(label), high));
            let on = variant.is_some_and(|v| v.hash_name == item.good.hash_name);
            // Nobody sells this state: there is nothing to go to.
            let none = variant.is_none_or(|v| v.hash_name.is_empty());
            let resp = web::spot(ui, ("variant", label), rect, label);
            let k = if none { 0.0 } else { web::over(ui, &resp) };
            p.rect_filled(rect, CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 }, if on { DARK } else { w::mix(hex(0x1a1e25), hex(0x2d323d), k) });
            let at = if by_wear { wears.iter().position(|w| variant.is_some_and(|v| v.wear == *w)).unwrap_or(i) } else { i };
            p.rect_filled(rect.with_max_y(rect.top() + 2.0), CornerRadius::ZERO, WEAR[at % 5].gamma_multiply(if on { 1.0 } else { 0.6 }));
            let middle = rect.center().x;
            s::line(&p, pos2(middle, rect.top() + 20.0), Align::Center, label, w::font(13.0), if on { NAME } else if none { hex(0x67707b) } else { w::mix(TEXT, NAME, k) });
            let price = |v: Option<&Variant>| v.map(|v| v.price.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| "--".into());
            s::line(&p, pos2(middle, rect.top() + 41.0), Align::Center, &price(variant.filter(|v| !by_wear || v.quality == quality)), w::font(13.0), if on { NAME } else { GREY });
            if let Some((other, color)) = others.first() {
                s::line(&p, pos2(middle, rect.top() + 57.5), Align::Center, &price(Some(other)), w::font(12.0), *color);
            }
            if resp.clicked() && !on && !none {
                picked = variant.map(|v| v.hash_name.clone());
            }
            x = rect.right() + 12.0;
        }
        rest = next;
        if !rest.is_empty() {
            ui.add_space(8.0);
            continue;
        }
        for (q, label, color) in &switches {
            let on = quality == *q;
            let y = line.center().y;
            let rect = Rect::from_min_size(pos2(x, y - 14.0), vec2(switch_wide(label), 28.0));
            let resp = web::spot(ui, ("quality", q), rect, label);
            let end = s::line(&p, pos2(x, y), Align::Min, label, w::font(13.0), *color).right();
            let bar = Rect::from_min_size(pos2(end + 8.0, y - 10.0), vec2(38.0, 20.0));
            p.rect_filled(bar, CornerRadius::same(10), w::mix(if on { BUY } else { FIELD }, Color32::WHITE, 0.15 * web::over(ui, &resp)));
            p.circle_filled(pos2(if on { bar.right() - 10.0 } else { bar.left() + 10.0 }, y), 10.0, Color32::WHITE);
            if resp.clicked() {
                let to = if on { "normal" } else { q };
                let wear = now.map_or("", |v| v.wear.as_str());
                picked = of(wear, to).or_else(|| all.iter().find(|v| v.quality == to)).map(|v| v.hash_name.clone());
            }
            x = rect.right() + 4.0;
        }
    }
    picked
}

/// What is offered and asked for, as two tables with a button under each.
fn orders(ui: &mut Ui, book: &Book, left: f32, right: f32, url: &str) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 349.0), Sense::hover());
    // The room that is over goes to both in equal parts, and the second table is wider.
    let wide = [(right - left - 12.0 - 83.0) / 2.0, (right - left - 12.0 + 83.0) / 2.0];
    let p = ui.painter().clone();
    for (i, (ladder, total)) in [(&book.sell, book.sellers), (&book.buy, book.buyers)].into_iter().enumerate() {
        let selling = i == 0;
        let half = wide[i];
        let rect = Rect::from_min_size(pos2(left + (wide[0] + 12.0) * i as f32, area.top()), vec2(half, 349.0));
        p.rect_filled(rect, CornerRadius::ZERO, CARD);
        let money = |v: u64| money(v as i64, book.currency);
        let best = ladder.first().map_or(String::new(), |l| money(l.0));
        let words = if selling { t!("{n} for sale starting at {price}", n = web::count(total), price = best) } else { t!("{n} requests to buy at {price} or lower", n = web::count(total), price = best) };
        // The numbers stand out from the words.
        let mut job = egui::text::LayoutJob::default();
        let mut rest = words.as_str();
        for number in [web::count(total), best.clone()] {
            let Some((before, after)) = rest.split_once(number.as_str()).filter(|_| !number.is_empty()) else { continue };
            job.append(before, 0.0, egui::TextFormat::simple(w::font(15.0), TEXT));
            job.append(&number, 0.0, egui::TextFormat::simple(w::font(15.0), Color32::WHITE));
            rest = after;
        }
        job.append(rest, 0.0, egui::TextFormat::simple(w::font(15.0), TEXT));
        s::galley(&p, pos2(rect.center().x, rect.top() + 34.0), Align::Center, s::cut_job(&p, job, half - 24.0), TEXT);
        // Five prices, then the sum of the rest.
        let table = Rect::from_center_size(pos2(rect.center().x, rect.top() + 158.5), vec2(if selling { 236.0 } else { 319.0 }, 213.0));
        parts::frame(&p, table, FIELD, 0);
        let middle = table.left() + table.width() * 0.56;
        let xs = [(table.left() + middle) / 2.0 + 4.0, (middle + table.right()) / 2.0 - 4.0];
        s::line(&p, pos2(xs[0], table.top() + 17.0), Align::Center, t!("Price"), w::font_bold(15.0), TEXT);
        s::line(&p, pos2(xs[1], table.top() + 17.0), Align::Center, t!("Quantity"), w::font_bold(15.0), TEXT);
        for r in 0..6 {
            let line = Rect::from_min_size(pos2(table.left() + 12.0, table.top() + 32.0 + 29.0 * r as f32), vec2(table.width() - 24.0, 27.0));
            let (price, n) = match ladder.get(r) {
                None => break,
                Some(_) if r == 5 => {
                    let rest = total.saturating_sub(ladder.iter().take(5).map(|l| l.1).sum());
                    let last = money(ladder[5].0);
                    (if selling { t!("{price} or more", price = last) } else { t!("{price} or less", price = last) }, rest)
                }
                Some(l) => (money(l.0), l.1),
            };
            if r % 2 == 0 {
                p.rect_filled(line, CornerRadius::ZERO, hex(0x2d323d));
                p.vline(middle - 1.0, line.y_range(), Stroke::new(2.0, CARD));
            }
            s::line(&p, pos2(xs[0], line.center().y), Align::Center, &price, w::font(13.0), TEXT);
            s::line(&p, pos2(xs[1], line.center().y), Align::Center, &web::count(n), w::font(13.0), TEXT);
        }
        let label = if selling { t!("Buy…|market") } else { t!("Sell…|market") };
        let button = Rect::from_center_size(pos2(rect.center().x, rect.top() + 301.0), vec2(150.0, 48.0));
        let resp = web::spot(ui, ("trade", selling), button, label);
        let k = 0.25 * web::over(ui, &resp);
        let (a, b) = if selling { (hex(0x80a006), hex(0x799905)) } else { (hex(0x1a9fff), hex(0x2870bd)) };
        w::gradient_rounded(&p, button, w::mix(a, Color32::WHITE, k), w::mix(b, Color32::WHITE, k), true, CornerRadius::same(2));
        s::line(&p, button.center(), Align::Center, label, w::font(18.0), Color32::WHITE);
        // The person buys or sells on Steam's own page.
        if resp.on_hover_text(crate::links::where_it_opens()).clicked() {
            crate::links::open_http(url);
        }
    }
}

/// Four equal steps from 0 to at least `max`, as the charts of Steam's page have them.
fn scale(max: f64) -> f64 {
    let raw = (max / 4.0).max(1e-9);
    let ten = 10f64.powf(raw.log10().floor() + 1.0);
    (raw / ten / 0.05 - 1e-9).ceil() * 0.05 * ten
}

/// The mean height of a line around each of its points, `reach` to each side.
fn means(line: &[Pos2], reach: usize) -> Vec<f32> {
    let sums: Vec<f64> = std::iter::once(0.0).chain(line.iter().scan(0.0, |sum, p| { *sum += p.y as f64; Some(*sum) })).collect();
    (0..line.len()).map(|i| {
        let (from, to) = (i.saturating_sub(reach), (i + reach + 1).min(line.len()));
        ((sums[to] - sums[from]) / (to - from) as f64) as f32
    }).collect()
}

/// The chart: price at the left, how many were sold at the right, days below.
fn prices(ui: &mut Ui, rect: Rect, points: &[(u64, f64, u32)], currency: i32) {
    let p = ui.painter().clone();
    let plot = Rect::from_min_max(rect.min + vec2(82.0, 24.0), rect.max - vec2(88.0, 46.0));
    p.rect_filled(plot, CornerRadius::ZERO, hex(0x1d1f23));
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
    let (from, to) = (first.0 as f64, (last.0 as f64).max(first.0 as f64 + 1.0));
    let price_step = scale(points.iter().map(|p| p.1).fold(0.0, f64::max));
    let sold_step = scale(points.iter().map(|p| p.2 as f64).fold(4.0, f64::max));
    let (price_max, sold_max) = (price_step * 4.0, sold_step * 4.0);
    let x = |t: u64| plot.left() + plot.width() * ((t as f64 - from) / (to - from)) as f32;
    let y = |v: f64, max: f64| plot.bottom() - plot.height() * (v / max) as f32;
    // Bars, no more than there are points of width.
    let blue = hex(0x1a9fff).gamma_multiply(0.35);
    let mut bars: Vec<f32> = vec![0.0; plot.width() as usize + 1];
    for point in points {
        let at = ((x(point.0) - plot.left()) as usize).min(bars.len() - 1);
        bars[at] = bars[at].max(plot.height() * (point.2 as f64 / sold_max) as f32);
    }
    for (i, high) in bars.iter().enumerate().filter(|b| *b.1 > 0.5) {
        let left = plot.left() + i as f32;
        p.rect_filled(Rect::from_min_max(pos2(left, plot.bottom() - high), pos2(left + 1.0, plot.bottom())), CornerRadius::ZERO, blue);
    }
    // The line with its glow under it. The glow ends 105 points under the price
    // of the days around, not of the one point: each jump of the line would
    // leave a stripe.
    let line: Vec<Pos2> = points.iter().map(|q| pos2(x(q.0), y(q.1, price_max))).collect();
    let mut mesh = egui::Mesh::default();
    for (q, around) in line.iter().zip(means(&line, 20)) {
        let i = mesh.vertices.len() as u32;
        let light = |at: f32| SELL.gamma_multiply(0.42 * (1.0 - (at - around) / 105.0).clamp(0.0, 1.0));
        for at in [q.y, q.y.max(around), (around + 105.0).max(q.y).min(plot.bottom())] {
            mesh.colored_vertex(pos2(q.x, at), light(at));
        }
        if i > 0 {
            for row in [0, 1] {
                mesh.add_triangle(i - 3 + row, i - 2 + row, i + row);
                mesh.add_triangle(i + row, i - 2 + row, i + 1 + row);
            }
        }
    }
    p.add(mesh);
    p.add(Shape::line(line, Stroke::new(1.3, SELL)));
    axes(&p, plot);
    let grey = hex(0x6d747c);
    for i in 0..=4 {
        let v = price_step * i as f64;
        let at = y(v, price_max);
        p.hline(plot.left() - 6.0..=plot.left(), at, Stroke::new(1.0, grey));
        s::line(&p, pos2(plot.left() - 9.0, at.max(plot.top() + 8.0)), Align::Max, &money((v * 100.0).round() as i64, currency), w::font(12.0), grey);
    }
    for i in 0..=4 {
        let v = sold_step * i as f64;
        let at = y(v, sold_max);
        p.hline(plot.right()..=plot.right() + 6.0, at, Stroke::new(1.0, grey));
        s::line(&p, pos2(plot.right() + 9.0, at.max(plot.top() + 8.0)), Align::Min, &web::count(v as u64), w::font(12.0), grey);
    }
    for i in 1..=7 {
        let t = from + (to - from) * i as f64 / 7.0;
        let at = plot.left() + plot.width() * i as f32 / 7.0;
        p.vline(at, plot.bottom()..=plot.bottom() + 6.0, Stroke::new(1.0, grey));
        let words = hour(t as u64);
        s::line(&p, pos2(at, plot.bottom() + 15.0), Align::Center, &words, w::font(12.0), grey);
    }
    sideways(&p, pos2(rect.left() + 26.0, plot.center().y), t!("Price"), SELL, -1.0);
    sideways(&p, pos2(rect.right() - 26.0, plot.center().y), t!("Volume|market"), BUY, 1.0);
    // What a point says under the pointer.
    let resp = ui.interact(plot, ui.scope_id().with("prices"), Sense::hover());
    if let Some(at) = resp.hover_pos() {
        let t = from + (to - from) * ((at.x - plot.left()) / plot.width()) as f64;
        let i = points.partition_point(|q| (q.0 as f64) < t).min(points.len() - 1);
        let near = if i > 0 && (points[i].0 as f64 - t).abs() > (points[i - 1].0 as f64 - t).abs() { points[i - 1] } else { points[i] };
        let c = pos2(x(near.0), y(near.1, price_max));
        p.vline(c.x, plot.y_range(), Stroke::new(1.0, Color32::from_white_alpha(60)));
        p.circle_filled(c, 3.5, SELL);
        resp.on_hover_ui_at_pointer(|ui| {
            ui.label(parts::exact(near.0));
            ui.label(money((near.1 * 100.0).round() as i64, currency));
            ui.label(t!("{n} sold", n = web::count(near.2.into())));
        });
    }
}

/// A day and its hour in figures, as the charts write it.
fn hour(time: u64) -> String {
    let time = time.saturating_add_signed(crate::bigpicture::system::clock_offset(time));
    let (year, month, day) = ui::calendar_date(time);
    let hour = time / 3600 % 24;
    match i18n::language() {
        i18n::Lang::French => format!("{day:02}/{month:02}/{year} {hour:02} h"),
        i18n::Lang::Spanish => format!("{day:02}/{month:02}/{year}, {hour:02}"),
        i18n::Lang::Russian => format!("{day:02}.{month:02}.{year}, {hour:02}"),
        i18n::Lang::Chinese => format!("{year}/{month:02}/{day:02} {hour:02}时"),
        _ => format!("{month:02}/{day:02}/{year}, {:02} {}", (hour + 11) % 12 + 1, if hour < 12 { "AM" } else { "PM" }),
    }
}

fn axes(p: &Painter, plot: Rect) {
    let line = Stroke::new(1.0, hex(0x67707b));
    p.vline(plot.left(), plot.y_range(), line);
    p.vline(plot.right(), plot.y_range(), line);
    p.hline(plot.x_range(), plot.bottom(), line);
}

/// A word that is turned by a quarter. `turn`: 1 clockwise.
fn sideways(p: &Painter, at: Pos2, text: &str, color: Color32, turn: f32) {
    let galley = p.layout_no_wrap(text.to_owned(), w::font(13.0), color);
    let shape = egui::epaint::TextShape::new(at - galley.size() / 2.0, galley, color).with_angle_and_anchor(turn * std::f32::consts::FRAC_PI_2, Align2::CENTER_CENTER);
    p.add(shape);
}

/// How many are asked for and offered up to a price, added up.
fn depth(ui: &mut Ui, book: &Book, left: f32, right: f32) {
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.0), Sense::hover());
    s::line(ui.painter(), pos2(left, head.top() + 11.5), Align::Min, t!("Buy and Sell Orders (cumulative)"), w::font(18.0), hex(0xd6d9dc));
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 360.0), Sense::hover());
    let rect = Rect::from_min_max(pos2(left, area.top()), pos2(right, area.bottom()));
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::ZERO, CARD);
    let plot = Rect::from_min_max(rect.min + vec2(80.0, 28.0), rect.max - vec2(22.0, 52.0));
    p.rect_filled(plot, CornerRadius::ZERO, hex(0x1d1f23));
    // Around the middle, up to twice the lowest offer.
    let middle = book.sell.first().or(book.buy.first()).map_or(1, |l| l.0).max(1);
    let to = middle as f64 * 2.0;
    let sums = |ladder: &[(u64, u64)]| {
        let mut sum = 0;
        ladder.iter().map(|(price, n)| { sum += n; (*price as f64, sum as f64) }).take_while(|l| l.0 <= to).collect::<Vec<_>>()
    };
    let (buy, sell) = (sums(&book.buy), sums(&book.sell));
    let step = scale(buy.iter().chain(&sell).map(|l| l.1).fold(4.0, f64::max));
    let max = step * 4.0;
    let at = |price: f64, n: f64| pos2(plot.left() + plot.width() * (price / to) as f32, plot.bottom() - plot.height() * (n / max) as f32);
    let grey = hex(0x6d747c);
    for i in 0..=4 {
        let v = step * i as f64;
        let y = at(0.0, v).y;
        p.hline(plot.x_range(), y, Stroke::new(1.0, Color32::from_white_alpha(12)));
        s::line(&p, pos2(plot.left() - 9.0, y), Align::Max, &web::count(v as u64), w::font(12.0), grey);
    }
    for i in 0..=4 {
        let v = to * i as f64 / 4.0;
        let x = at(v, 0.0).x;
        p.vline(x, plot.y_range(), Stroke::new(1.0, Color32::from_white_alpha(12)));
        s::line(&p, pos2(x, plot.bottom() + 15.0), Align::Center, &money(v.round() as i64, book.currency), w::font(12.0), grey);
    }
    for (list, color, out) in [(&buy, BUY, 0.0), (&sell, SELL, to)] {
        let Some((_, all)) = list.last() else { continue };
        let mut line: Vec<Pos2> = list.iter().map(|l| at(l.0, l.1)).collect();
        line.insert(0, at(list[0].0, 0.0));
        line.push(at(out, *all));
        let mut mesh = egui::Mesh::default();
        for q in &line {
            let i = mesh.vertices.len() as u32;
            let k = (plot.bottom() - q.y) / plot.height();
            mesh.colored_vertex(*q, color.gamma_multiply(0.25 + 0.45 * k));
            mesh.colored_vertex(pos2(q.x, plot.bottom()), color.gamma_multiply(0.05));
            if i > 0 {
                mesh.add_triangle(i - 2, i - 1, i);
                mesh.add_triangle(i, i - 1, i + 1);
            }
        }
        p.add(mesh);
        p.add(Shape::line(line, Stroke::new(1.3, color)));
    }
    p.vline(plot.left(), plot.y_range(), Stroke::new(1.0, hex(0x67707b)));
    p.hline(plot.x_range(), plot.bottom(), Stroke::new(1.0, hex(0x67707b)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_argument_leads_to_its_page() {
        assert_eq!(parse("").0, View::Front);
        let (view, query) = parse("search/730/blue / red");
        assert_eq!((view, query.app_id, query.text.as_str()), (View::Search, 730, "blue / red"));
        assert_eq!(parse("search/0/").1.app_id, 0);
        assert_eq!(parse("item/730/AK-47 | Redline (Field-Tested)").0, View::Item(730, "AK-47 | Redline (Field-Tested)".into()));
        assert_eq!(parse("item/730/").0, View::Front);
        let kinds = |arg: &str| parse(arg).1.tags.into_iter().collect::<Vec<_>>();
        assert_eq!(kinds("search/753/?item_class=item_class_2"), [("item_class".to_owned(), vec!["item_class_2".to_owned()])]);
        assert!(kinds("search/753/what?").is_empty());
    }

    #[test]
    fn going_back_to_a_search_leaves_its_filters() {
        let mut market = Market::default();
        market.on_navigate(PAGE, Some("search/730/"));
        market.query.tags.insert("Weapon".into(), vec!["ak".into()]);
        market.pages = 5;
        market.on_navigate(PAGE, Some("item/730/Thing"));
        market.on_navigate(PAGE, Some("search/730/"));
        assert_eq!((market.query.tags.len(), market.pages), (1, 5));
        // The same search asked for once more, and another one.
        market.fresh = true;
        market.on_navigate(PAGE, Some("search/730/"));
        assert_eq!((market.query.tags.len(), market.pages), (0, 1));
        market.on_navigate(PAGE, Some("search/753/?item_class=item_class_2"));
        assert_eq!((market.query.app_id, market.query.tags.len()), (753, 1));
    }

    #[test]
    fn addresses_of_the_market_have_a_page_here() {
        assert_eq!(arg_of_url(&[], "").as_deref(), Some(""));
        assert_eq!(arg_of_url(&["search"], "appid=730&q=a%20b").as_deref(), Some("search/730/a b"));
        assert_eq!(arg_of_url(&["listings", "440", "Mann%20Co.%20Key"], "").as_deref(), Some("item/440/Mann Co. Key"));
        assert_eq!(arg_of_url(&["listings", "x", "y"], ""), None);
        assert_eq!(arg_of_url(&["sellitem"], ""), None);
        assert_eq!(arg_of_url(&["search"], "appid=753&category_753_item_class%5B%5D=tag_item_class_2").as_deref(), Some("search/753/?item_class=item_class_2"));
    }

    #[test]
    fn axes_have_round_numbers() {
        // Read off Steam's page: 2.13 goes up to 2.20, 10 600 to 12 000, 231 to 240.
        for (max, step) in [(2.13, 0.55), (10_600.0, 3000.0), (231.0, 60.0), (2.2, 0.55), (20.0, 5.0)] {
            assert!((scale(max) - step).abs() < 1e-6, "{max}: {}", scale(max));
        }
        for max in [0.03, 1.0, 7.0, 99.0, 456_124.0] {
            assert!((max..max * 1.51).contains(&(scale(max) * 4.0 + 1e-9)), "{max}");
        }
    }

    #[test]
    fn the_glow_follows_the_days_around_a_jump() {
        let line = |ys: &[f32]| ys.iter().map(|y| pos2(0.0, *y)).collect::<Vec<_>>();
        assert_eq!(means(&line(&[1.0, 1.0, 10.0, 1.0, 1.0]), 1), [1.0, 4.0, 4.0, 4.0, 1.0]);
        assert_eq!(means(&line(&[3.0]), 20), [3.0]);
    }

    #[test]
    fn a_long_fraction_has_nine_places() {
        assert_eq!((fraction("0.36446958780288696").replace(',', "."), fraction("541")), ("0.364469588".to_owned(), "541".to_owned()));
    }

    #[test]
    fn money_is_written_as_on_the_market() {
        // Read off Steam's page: tables, axes and tabs.
        assert_eq!([(196, 3), (24_000, 3), (2786, 3), (99, 1), (123_456_789, 1)].map(|m| money(m.0, m.1)), ["€1,96", "€240,00", "€27,86", "$0.99", "$1,234,567.89"]);
        assert_eq!([(10_000, 5), (10_050, 5), (150_000, 37), (-1250, 6)].map(|m| money(m.0, m.1)), ["100 руб.", "100,50 руб.", "1 500₸", "-12,50 zł"]);
        assert_eq!((money(5, 0), sign_of(3), sign_of(99)), ("$0.05".to_owned(), "€", ""));
    }

    #[test]
    fn prices_are_read_with_either_mark() {
        assert_eq!([cents("12,50"), cents(" 3.5 "), cents("-1"), cents("x"), cents("")], [1250, 350, 0, 0, 0]);
    }

    #[test]
    fn a_card_is_as_wide_as_steams_with_a_button_of_33() {
        let good = Good { name: "Hat".into(), kind: "Level 5".into(), color: "7D6D00".into(), price: "0,09 €".into(), for_sale: 7, ..Default::default() };
        let rect = Rect::from_min_size(pos2(26.0, 736.0), vec2(291.0, 317.0));
        let found = web::painted(|ui| {
            good_card(ui, "card", rect.translate(vec2(0.0, -700.0)), &good, true);
        });
        let button = found.iter().find(|f| f.1 == FIELD).expect("the price").0;
        assert_eq!((button.width(), button.height(), button.top()), (267.0, 33.0, 1008.0 - 700.0));
    }
}
