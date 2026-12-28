//! The bar of the store: five menus that open a panel over the page, the
//! search field with its suggestions, the cart and the wishlist.

use super::*;
use egui::Order;
use store::query::Filters;
use store::search::Search;

pub(super) const HEIGHT: f32 = 46.0;
/// The field with the button behind it.
const FIELD: f32 = 480.0;

#[derive(Default)]
pub(in super::super) struct State {
    open: Option<Menu>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Menu {
    Browse,
    Picks,
    Categories,
    Hardware,
    More,
}

/// Where an entry of a panel leads.
enum Go {
    To(View),
    /// The page with filters, with these set.
    Only(Filters),
    Tag(u32),
    /// A page of Steam that Aurora does not draw.
    Web(&'static str),
}

/// The genres of the panel, in the columns of Steam's page, by their tag.
/// Steam gives their names in the language of the interface.
const GENRES: [(f32, &[u32]); 7] = [
    (1.0, &[1663, 3814, 1646]),
    (181.0, &[1738, 597, 1628]),
    (312.0, &[4231, 21725, 4434]),
    (492.0, &[1643, 10235, 9551]),
    (672.0, &[1741, 1676, 1645]),
    (852.0, &[701, 699, 1100687]),
    (1033.0, &[1667, 3942, 1755]),
];

/// The address on Steam's website of the page with this argument. The front page
/// stands for lists that have no address of their own.
pub(crate) fn address(arg: Option<&str>, me: model::SteamId) -> String {
    let arg = arg.unwrap_or_default();
    let (kind, about) = arg.split_once(':').unwrap_or((arg, ""));
    let search = |name: &str| crate::links::with_query("https://store.steampowered.com/search/", &[(name, about)]);
    let path = match (kind, about) {
        ("app", id) => format!("app/{id}/"),
        (id, "") if id.parse::<AppId>().is_ok() => format!("app/{id}/"),
        ("section", "specials") => "specials".into(),
        ("section", "top_sellers") => "charts/topselling".into(),
        ("section", "new_releases") => "explore/new/".into(),
        ("section", "coming_soon") => "explore/upcoming/".into(),
        ("search", _) => return search("term"),
        ("developer" | "publisher" | "franchise", _) => return search(kind),
        ("results", query) => format!("search/?{query}"),
        ("tag", _) => return search("tags"),
        ("browse", _) => "search/".into(),
        ("points", "") => "points/shop".into(),
        ("points", id) => format!("points/shop/app/{id}"),
        ("wishlist", _) => format!("wishlist/profiles/{me}/"),
        ("cart", _) => "cart/".into(),
        // The website has no address of its own for the daily players.
        ("charts", path) => format!("charts/{}", path.trim_end_matches("/daily")),
        _ if arg.starts_with("discovery") => "explore/".into(),
        _ if arg.starts_with("wishlist/") => format!("wishlist/profiles/{}/", &arg["wishlist/".len()..]),
        _ => String::new(),
    };
    format!("https://store.steampowered.com/{path}")
}

/// The other way round: the argument for an address of the store. `None`: only
/// Steam has that page.
pub(crate) fn arg_of_url(url: &reqwest::Url, me: model::SteamId) -> Option<Option<String>> {
    let path: Vec<&str> = url.path_segments()?.filter(|part| !part.is_empty()).collect();
    let arg = match path[..] {
        [] => return Some(None),
        // The question for the age comes before the page of the game.
        ["app", id, ..] | ["agecheck", "app", id, ..] => format!("app:{}", id.parse::<AppId>().ok()?),
        ["specials"] => "section:specials".into(),
        ["explore"] => "discovery".into(),
        ["explore", "new"] => "section:new_releases".into(),
        ["explore", "upcoming"] => "section:coming_soon".into(),
        ["wishlist"] => "wishlist".into(),
        ["wishlist", "profiles", id] if me != 0 && id == me.to_string() => "wishlist".into(),
        ["wishlist", "profiles", id] => format!("wishlist/{}", id.parse::<model::SteamId>().ok()?),
        ["cart"] => "cart".into(),
        ["points"] | ["points", "shop"] => "points".into(),
        ["points", "shop", "app", id] => format!("points:{}", id.parse::<AppId>().ok()?),
        ["charts", ref chart @ ..] if crate::links::steam_pages() => format!("charts:{}", store::charts::Chart::from_path(&chart.join("/"))?.path()),
        ["search"] => {
            // These name the language, where the link was and how far somebody has read.
            let asked = url.query_pairs().filter(|(name, value)| !value.is_empty() && !["snr", "l", "cc", "ndl", "page"].contains(&&**name));
            let asked: Vec<_> = asked.map(|(name, value)| (name.into_owned(), value.into_owned())).collect();
            let known = |(name, value): &(String, String)| Search::from_params([(name, value)]).params() == [(name.as_str(), value.clone())];
            match &asked[..] {
                [] => "browse".into(),
                [(name, text)] if name == "term" => format!("search:{text}"),
                [(kind, name)] if matches!(&**kind, "developer" | "publisher" | "franchise") => format!("{kind}:{name}"),
                [(name, tag)] if name == "tags" && tag.parse::<u32>().is_ok() => format!("tag:{tag}"),
                // Only the Steam interface has filters beside the results.
                _ if crate::links::steam_pages() && asked.iter().all(known) => format!("results:{}", search::query(&Search::from_params(asked))),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(Some(arg))
}

impl Store {
    pub(super) fn steam_bar(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
        match self.sale() {
            Some(art) => home::sale_bar(ui, bar, &art),
            None => w::gradient(ui.painter(), bar, hex(0x192330), hex(0x192636), false),
        }
        let wide = (bar.width() - 52.0).min(WIDE);
        let left = (bar.center().x - wide / 2.0).round();
        let y = bar.top() + 23.0;
        let before = self.steam.bar.open;
        let mut x = left + 3.0;
        for (menu, label) in [
            (Menu::Browse, t!("Browse|store")),
            (Menu::Picks, t!("Recommendations|store")),
            (Menu::Categories, t!("Categories|store")),
            (Menu::Hardware, t!("Hardware|store")),
            (Menu::More, t!("More|store")),
        ] {
            let open = self.steam.bar.open == Some(menu);
            let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), Color32::PLACEHOLDER);
            let width = text.size().x;
            let rect = Rect::from_min_max(pos2(x - 8.0, bar.top()), pos2(x + width + 26.0, bar.bottom()));
            let resp = web::spot(ui, label, rect, label);
            let color = w::mix(Color32::WHITE, hex(0x4cb4ff), if open { 1.0 } else { web::over(ui, &resp) });
            s::galley(ui.painter(), pos2(x, y), Align::Min, text, color);
            if open {
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.top() + 33.0), vec2(width, 2.0)), web::SQUARE, s::BLUE);
            }
            let at = pos2(x + width + 12.5, y - 0.5);
            ui.painter().line(vec![at + vec2(-3.7, -2.0), at + vec2(0.0, 1.8), at + vec2(3.7, -2.0)], Stroke::new(2.0, color));
            if resp.clicked() {
                self.steam.bar.open = (!open).then_some(menu);
                self.suggest.open = false;
            }
            x += width + 41.0;
        }

        let mut right = left + wide - 7.0;
        if ctx.state.steam_id != 0 {
            right = self.bar_link(ui, right, y, glyphs::STAR, t!("Wishlist|store"), self.steam.wished.len(), View::Wishlist) - 24.0;
        }
        // Steam shows the cart once there is something in it.
        let cart = ctx.state.cart.as_ref().map_or(0, |c| c.len());
        if cart > 0 {
            right = self.bar_link(ui, right, y, glyphs::CART, t!("Cart"), cart, View::Cart) - 24.0;
        }

        let field = Rect::from_min_max(pos2((right - 2.0 - FIELD).max(x), bar.top() + 6.0), pos2(right - 2.0, bar.top() + 40.0));
        if field.width() > 100.0 {
            let button = field.with_min_x(field.right() - 34.0);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field.with_max_x(button.left())));
            self.search_box(&mut child, t, ctx, button.left() - field.left());
            let resp = web::spot(ui, "search", button, t!("Search the store"));
            ui.painter().rect_filled(button, web::SQUARE, w::mix(s::BLUE, hex(0x4cb4ff), web::over(ui, &resp)));
            glyphs::paint(ui, Rect::from_center_size(button.center(), Vec2::splat(16.0)), glyphs::SEARCH, Color32::WHITE);
            let query = self.bar_query.trim().to_owned();
            if resp.clicked() && !query.is_empty() {
                self.suggest.open = false;
                self.start_search(query);
            }
        }

        if self.suggest.open && self.bar_query.trim().chars().count() >= 2 {
            self.steam.bar.open = None;
            veil(ui, bar, |_| {});
        } else if let Some(menu) = self.steam.bar.open {
            let mut go = None;
            let away = veil(ui, bar, |ui| go = self.menu(ui, menu, pos2(left, bar.bottom()), wide, ctx));
            let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if go.is_some() || escape || away && before == Some(menu) {
                self.steam.bar.open = None;
            }
            match go {
                Some(Go::To(view)) => self.open(view),
                Some(Go::Tag(tag)) => self.open_tag(tag),
                Some(Go::Only(filters)) => {
                    self.filters = filters;
                    self.browse_page = 0;
                    self.open(View::Browse);
                }
                Some(Go::Web(path)) => {
                    crate::links::open_http(&format!("https://store.steampowered.com/{path}"));
                }
                None => {}
            }
        }
    }

    /// Glyph, name and number at the right of the bar, ending at `right`. Returns where it starts.
    #[allow(clippy::too_many_arguments)]
    fn bar_link(&mut self, ui: &Ui, right: f32, y: f32, glyph: glyphs::Glyph, label: &str, count: usize, view: View) -> f32 {
        let p = ui.painter();
        let number = p.layout_no_wrap(count.to_string(), w::font(11.0), Color32::PLACEHOLDER);
        let text = p.layout_no_wrap(label.to_owned(), w::font(13.0), Color32::PLACEHOLDER);
        let left = (right - number.size().x - 5.0 - text.size().x - 19.0).round();
        let rect = Rect::from_min_max(pos2(left - 6.0, y - 17.0), pos2(right + 6.0, y + 17.0));
        let resp = web::spot(ui, label, rect, label);
        let color = w::mix(Color32::WHITE, hex(0x4cb4ff), if self.view == view { 1.0 } else { web::over(ui, &resp) });
        glyphs::paint(ui, Rect::from_center_size(pos2(left + 7.0, y), Vec2::splat(15.0)), glyph, color);
        let end = s::galley(p, pos2(left + 19.0, y), Align::Min, text, color).right();
        s::galley(p, pos2(end + 5.0, y + 0.5), Align::Min, number, color.gamma_multiply(0.85));
        if resp.clicked() {
            self.open(view);
        }
        left
    }

    /// The panel of `menu`. `o` is its corner over the column of the page.
    fn menu(&mut self, ui: &mut Ui, menu: Menu, o: Pos2, wide: f32, ctx: &Ctx) -> Option<Go> {
        let height = if menu == Menu::Categories { 349.0 } else { 257.0 };
        let clip = ui.clip_rect();
        let panel = Rect::from_min_max(pos2(clip.left(), o.y), pos2(clip.right(), o.y + height));
        ui.interact(panel, ui.scope_id().with("ground"), Sense::click());
        w::gradient(ui.painter(), panel, hex(0x192330), hex(0x1c2a3a), false);
        ui.painter().hline(panel.x_range(), panel.bottom(), Stroke::new(1.0, Color32::from_black_alpha(90)));
        let p = Panel { ui, o, k: wide / WIDE };
        match menu {
            Menu::Browse => self.browse_menu(p),
            Menu::Picks => self.picks_menu(p),
            Menu::Categories => self.categories_menu(p, ctx),
            Menu::Hardware => hardware_menu(p),
            Menu::More => more_menu(p),
        }
    }

    fn browse_menu(&mut self, p: Panel) -> Option<Go> {
        let mut go = None;
        let section = |id: &str| Go::To(View::Section(id.into()));
        p.boxed(1.0, 7.0, 780.0, 219.0);
        for (i, (y, label, help)) in [
            (32.0, t!("Home"), ""),
            (72.0, t!("New Releases|store"), t!("Discover new content on Steam")),
            (128.0, t!("Coming Soon|store"), t!("See what is about to come out")),
            (184.0, t!("All charts and stats"), t!("Browse the top games by week, month or year")),
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                p.ui.painter().hline(p.x(1.0)..=p.x(310.0), p.o.y + y - 20.0, Stroke::new(1.0, hex(0x26354a)));
                p.text(17.0, y + 18.0, help, w::font(11.0), web::GREY);
            }
            let area = Rect::from_min_max(p.at(1.0, y - 19.0), p.at(318.0, y + if i > 0 { 35.0 } else { 19.0 }));
            let resp = web::spot(p.ui, ("browse", i), area, label);
            p.text(17.0, y, label, w::font(13.0), w::mix(hex(0xdce0e4), Color32::WHITE, web::over(p.ui, &resp)));
            if resp.clicked() {
                go = Some(match i {
                    0 => Go::To(View::Home),
                    1 => section("new_releases"),
                    2 => section("coming_soon"),
                    _ => Go::To(View::Charts(Default::default())),
                });
            }
        }
        let front = self.front_data().and_then(Result::ok);
        for (y, id, label, tint) in [(23.0, "top_sellers", t!("Top Sellers|store"), hex(0xb05fc4)), (122.0, "specials", t!("Specials & Events"), hex(0x128f80))] {
            let area = Rect::from_min_max(p.at(330.0, y), p.at(765.0, y + 89.0));
            // A strip of pictures from the list it leads to, under its color.
            let list = front.iter().flat_map(|f| &f.1).find(|s| s.id == id);
            let shown: Vec<String> = list.into_iter().flat_map(|s| s.items.iter()).filter(|i| self.safe(i.app_id) == Some(true)).take(3).map(|i| i.header.clone()).collect();
            if p.tile(id, area, label, [tint, w::mix(tint, web::GROUND, 0.25)], &shown, 0.0) {
                go = Some(section(id));
            }
        }
        p.title(811.0, 31.0, t!("Popular pages"));
        let only = |f: fn(&mut Filters)| {
            let mut filters = Filters::default();
            f(&mut filters);
            Go::Only(filters)
        };
        let links = vec![
            (t!("Free to Play|store"), only(|f| f.only_free = true)),
            (t!("Demos|store"), only(|f| (f.demos, f.games) = (true, false))),
            (t!("News & Updates"), Go::Web("news/")),
            (t!("Points Shop|store"), Go::To(View::Points)),
            (t!("Gift Cards"), Go::Web("digitalgiftcards/")),
        ];
        go = p.links(811.0, 64.0, 29.0, links).or(go);
        p.title(1021.0, 31.0, t!("My account"));
        let links = vec![
            (t!("My preferences"), Go::Web("account/preferences/")),
            (t!("My wishlist"), Go::To(View::Wishlist)),
            (t!("My followed games"), Go::Web("explore/followed/")),
            (t!("My subscriptions"), Go::Web("account/subscriptions/")),
            (t!("My family"), Go::Web("account/familymanagement")),
        ];
        p.links(1021.0, 64.0, 29.0, links).or(go)
    }

    fn picks_menu(&mut self, p: Panel) -> Option<Go> {
        let mut go = None;
        p.title(1.0, 21.0, t!("Recommended for you|store"));
        let personal = self.personal_sections();
        let front = self.front_data().and_then(Result::ok);
        let picks = personal.iter().flat_map(|s| s.iter()).next().map(|s| &s.items).or(front.as_ref().map(|f| &f.0));
        let picks: Vec<Item> = picks.into_iter().flatten().filter(|i| self.safe(i.app_id) == Some(true) && !self.owned.contains(&i.app_id)).take(3).cloned().collect();
        for (i, item) in picks.iter().enumerate() {
            let y = 35.0 + 63.0 * i as f32;
            let row = Rect::from_min_max(p.at(1.0, y), p.at(458.0, y + 56.0));
            if row_of(p.ui, ("pick", i), row, item, self.steam_mark(item.app_id), [hex(0x212b37), hex(0x323f4d)], false).clicked() {
                go = Some(Go::To(View::App(item.app_id)));
            }
        }
        let card = Rect::from_min_max(p.at(466.0, 34.0), p.at(940.0, 217.0));
        let paint = p.ui.painter();
        w::gradient(paint, card, hex(0x1a212c), hex(0x282e37), true);
        glyphs::paint(p.ui, Rect::from_center_size(p.at(500.0, 70.0), Vec2::splat(32.0)), glyphs::CALENDAR, Color32::WHITE);
        p.text(536.0, 75.0, t!("Your personal calendar"), w::font_bold(14.0), Color32::WHITE);
        let help = web::cut(paint, t!("A list made for you of games that came out lately or are about to."), w::font(12.0), hex(0xacb2b8), 380.0 * p.k);
        s::galley(paint, p.at(536.0, 100.0), Align::Min, help, hex(0xacb2b8));
        let label = t!("Explore my calendar");
        let button = Rect::from_min_size(p.at(536.0, 138.0), vec2(web::button_width(p.ui, label, Look::Main) + 8.0, 36.0));
        if web::button_at(p.ui, "calendar", button, label, Look::Main).clicked() {
            go = Some(Go::Web("personalcalendar"));
        }
        let links = vec![
            (t!("Your discovery queue|store"), Go::To(View::Discovery(0))),
            (t!("Community recommendations"), Go::Web("communityrecommendations/")),
            (t!("Interactive Recommender"), Go::Web("recommender")),
            (t!("Popular among friends"), Go::Web("recommended/friendactivity/")),
            (t!("Steam Curators"), Go::Web("curators/")),
            (t!("DLC for you"), Go::Web("dlcforyou/")),
        ];
        p.links(960.0, 43.0, 27.0, links).or(go)
    }

    fn categories_menu(&mut self, p: Panel, ctx: &Ctx) -> Option<Go> {
        // The favourite tags of the account; well known ones until Steam has told them.
        let mut tags: Vec<(u32, String)> = ctx.state.store_recs.as_ref().map(|r| r.tags.clone()).unwrap_or_default();
        for tag in [19, 122, 597, 492, 1667, 1716, 3942, 1695, 1662, 1685, 21, 9, 599, 4182, 3859, 1664] {
            if tags.len() >= 16 {
                break;
            }
            if let Some(name) = self.tag_name(tag).filter(|_| tags.iter().all(|t| t.0 != tag)) {
                tags.push((tag, name));
            }
        }
        let mut go = None;
        p.title(1.0, 21.0, t!("Your favorite categories"));
        const TINTS: [u32; 6] = [0x8c1f22, 0x6b4a12, 0x5f8a1e, 0x2c8ba0, 0x74161c, 0x8a5a20];
        for (i, (tag, name)) in tags.iter().take(6).enumerate() {
            let area = Rect::from_min_size(p.at(1.0 + 202.0 * i as f32, 39.0), vec2(190.0 * p.k, 100.0));
            let tint = hex(TINTS[i]);
            if p.tile(tag, area, name, [tint, w::mix(tint, Color32::BLACK, 0.45)], &[], 6.0) {
                go = Some(Go::Tag(*tag));
            }
        }
        let all = t!("Show all tags");
        let end = p.ui.painter().layout_no_wrap(all.to_owned(), w::font_bold(13.0), web::LINK).size().x;
        if web::link_at(p.ui, "all tags", pos2(p.x(1200.0) - end, p.o.y + 157.0), all, w::font_bold(13.0), web::LINK).clicked() {
            go = Some(Go::To(View::Browse));
        }
        let row = Rect::from_min_max(p.at(1.0, 147.0), pos2(p.x(1200.0) - end - 16.0, p.o.y + 167.0));
        let mut chips = p.ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Min)));
        chips.spacing_mut().item_spacing.x = 8.0;
        for (tag, name) in tags.iter().skip(6) {
            let wide = chips.painter().layout_no_wrap(name.clone(), w::font(12.0), web::LINK).size().x + 24.0;
            if wide > chips.available_width() {
                break;
            }
            if web::tag(&mut chips, name, 12.0, 12.0, 20.0).clicked() {
                go = Some(Go::Tag(*tag));
            }
        }
        p.title(1.0, 193.0, t!("All genres and themes"));
        for (x, tags) in GENRES {
            let names: Vec<(String, u32)> = tags.iter().filter_map(|tag| Some((self.tag_name(*tag)?, *tag))).collect();
            let links = names.iter().map(|(name, tag)| (name.as_str(), Go::Tag(*tag))).collect();
            go = p.links(x, 217.0, 27.0, links).or(go);
        }
        go
    }
}

/// Dims the page under `bar` and lets `add` draw over it. True when the dimmed part was clicked.
fn veil(ui: &Ui, bar: Rect, add: impl FnOnce(&mut Ui)) -> bool {
    let clip = ui.clip_rect();
    let area = Rect::from_min_max(pos2(bar.left(), bar.bottom()), clip.max);
    if area.height() <= 0.0 {
        return false;
    }
    let area_id = Id::unique("steam-store-veil");
    let shown = egui::Area::new(area_id).order(Order::Middle).fixed_pos(area.min).constrain(false).show(ui.ctx(), |ui| {
        ui.set_clip_rect(area);
        let resp = ui.allocate_rect(area, Sense::click());
        ui.painter().rect_filled(area, web::SQUARE, Color32::from_rgba_unmultiplied(0x19, 0x1c, 0x25, 153));
        add(ui);
        resp.clicked()
    });
    shown.inner
}

/// Places in an open panel: points from the left edge of the column and from
/// the bottom of the bar, as measured at a width of 1200.
struct Panel<'a> {
    ui: &'a mut Ui,
    o: Pos2,
    k: f32,
}

impl Panel<'_> {
    fn x(&self, x: f32) -> f32 {
        self.o.x + x * self.k
    }

    fn at(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.x(x), self.o.y + y)
    }

    fn text(&self, x: f32, y: f32, text: &str, font: egui::FontId, color: Color32) {
        s::line(self.ui.painter(), self.at(x, y), Align::Min, text, font, color);
    }

    fn title(&self, x: f32, y: f32, text: &str) {
        self.text(x, y, &text.to_uppercase(), w::font_bold(11.0), hex(0x7a828b));
    }

    fn boxed(&self, x: f32, y: f32, wide: f32, high: f32) {
        let rect = Rect::from_min_size(self.at(x, y), vec2(wide * self.k, high));
        w::gradient_rounded(self.ui.painter(), rect, hex(0x222f43), hex(0x27374f), false, CornerRadius::same(2));
    }

    fn links(&self, x: f32, y: f32, step: f32, links: Vec<(&str, Go)>) -> Option<Go> {
        let mut out = None;
        for (i, (label, go)) in links.into_iter().enumerate() {
            let at = self.at(x, y + step * i as f32);
            if web::link_at(self.ui, ("link", label), at, label, w::font(13.0), hex(0xdce0e4)).clicked() {
                out = Some(go);
            }
        }
        out
    }

    /// A tile with its name on a white plate, over `pictures` side by side in `tint`.
    fn tile(&self, id: impl std::hash::Hash + std::fmt::Debug, area: Rect, name: &str, tint: [Color32; 2], pictures: &[String], radius: f32) -> bool {
        let resp = web::spot(self.ui, id, area, name);
        let p = self.ui.painter();
        let radius = CornerRadius::same(radius as u8);
        let share = area.width() / pictures.len().max(1) as f32;
        let mut veil = 1.0;
        for (i, url) in pictures.iter().enumerate() {
            let slot = Rect::from_min_size(area.min + vec2(share * i as f32, 0.0), vec2(share, area.height()));
            if w::paint_cover(self.ui, slot, url, web::SQUARE) {
                veil = 0.72;
            }
        }
        w::gradient_rounded(p, area, tint[0].gamma_multiply(veil), tint[1].gamma_multiply(veil), false, radius);
        let k = web::over(self.ui, &resp);
        p.rect_filled(area, radius, Color32::from_white_alpha((26.0 * k) as u8));
        let small = area.width() < 300.0;
        let text = web::cut(p, &name.to_uppercase(), w::font_bold(13.0), Color32::BLACK, area.width() - 32.0);
        let plate = vec2(text.size().x + if small { 16.0 } else { 30.0 }, if small { 28.0 } else { 40.0 });
        let center = if small { pos2(area.center().x, area.bottom() - 40.0) } else { area.center() };
        let plate = Rect::from_center_size(center, plate);
        p.rect_filled(plate, CornerRadius::same(2), Color32::WHITE);
        s::galley(p, plate.center(), Align::Center, text, Color32::BLACK);
        resp.clicked()
    }
}

/// Steam shows photographs of its hardware here. They are Valve's: the tiles have only their colors.
fn hardware_menu(p: Panel) -> Option<Go> {
    let mut go = None;
    p.title(1.0, 21.0, t!("Hardware|store"));
    for (i, (name, page, top, bottom)) in [
        ("Steam Deck", "steamdeck", 0xffdcdc, 0xff7f7f),
        ("Steam Controller", "sale/steamcontroller", 0xdff3ff, 0x99d6ff),
        ("Steam Machine", "sale/steammachine", 0xf0ffdf, 0xb6dc66),
        ("Steam Frame", "sale/steamframe", 0xf6eaff, 0xcf9ce8),
    ]
    .into_iter()
    .enumerate()
    {
        let area = Rect::from_min_size(p.at(1.0 + 237.5 * i as f32, 39.0), vec2(228.0 * p.k, 178.0));
        let resp = web::spot(p.ui, ("hardware", i), area, name);
        let k = web::over(p.ui, &resp);
        let paint = p.ui.painter();
        w::gradient_rounded(paint, area, w::mix(hex(top), Color32::WHITE, 0.5 * k), w::mix(hex(bottom), Color32::WHITE, 0.3 * k), false, CornerRadius::same(3));
        let text = web::cut(paint, &name.to_uppercase(), w::font_bold(13.0), Color32::BLACK, area.width() - 40.0);
        let plate = Rect::from_center_size(pos2(area.center().x, area.bottom() - 40.0), vec2(text.size().x + 30.0, 40.0));
        paint.rect_filled(plate, CornerRadius::same(2), Color32::WHITE);
        s::galley(paint, plate.center(), Align::Center, text, Color32::BLACK);
        if resp.clicked() {
            go = Some(Go::Web(page));
        }
    }
    let first = vec![(t!("Steam hardware"), Go::Web("hardware")), (t!("Steam Deck Docking Station"), Go::Web("steamdeckdock")), ("Valve Index", Go::Web("valveindex"))];
    go = p.links(961.0, 48.0, 27.0, first).or(go);
    p.ui.painter().hline(p.x(961.0)..=p.x(1172.0), p.o.y + 124.0, Stroke::new(1.0, hex(0x2a3a4c)));
    let second = vec![(t!("Great on Deck"), Go::Web("greatondeck")), ("VR", Go::Web("vr")), (t!("Controller friendly"), Go::Web("controller"))];
    let base = Panel { o: p.o + vec2(0.0, 98.0), k: p.k, ui: p.ui };
    base.links(961.0, 48.0, 27.0, second).or(go)
}

fn more_menu(p: Panel) -> Option<Go> {
    let mut go = None;
    p.boxed(1.0, 7.0, 1199.0, 229.0);
    // The first entry is the one that is open.
    let lit = Rect::from_min_max(p.at(13.0, 19.0), p.at(198.0, 47.0));
    w::gradient_rounded(p.ui.painter(), lit, hex(0x2e455b), hex(0x1d70b0), true, CornerRadius::same(2));
    p.text(21.0, 33.0, t!("Ways to play"), w::font(13.0), Color32::WHITE);
    s::arrow_right(p.ui.painter(), p.at(184.5, 33.0), Color32::WHITE);
    if web::link_at(p.ui, "all", p.at(21.0, 61.0), t!("Show everything"), w::font(13.0), hex(0xdce0e4)).clicked() {
        go = Some(Go::To(View::Browse));
    }
    p.title(221.0, 33.0, t!("Game modes"));
    let tiles = [
        (220.0, 51.0, 247.0, glyphs::HANDHELD, t!("Great on Deck"), Go::Web("greatondeck")),
        (471.0, 51.0, 246.0, glyphs::CAST, "Remote Play", Go::Web("remoteplay_hub")),
        (721.0, 51.0, 247.0, glyphs::HEADSET, "VR", Go::Web("vr")),
        (220.0, 140.0, 372.0, glyphs::PAD, t!("Controller friendly"), Go::Web("controller")),
        (596.0, 140.0, 372.0, glyphs::PEOPLE, t!("Co-operative"), Go::Tag(1685)),
    ];
    for (x, y, wide, glyph, name, to) in tiles {
        let area = Rect::from_min_size(p.at(x, y), vec2(wide * p.k, 85.0));
        let resp = web::spot(p.ui, ("mode", name), area, name);
        let k = web::over(p.ui, &resp);
        let paint = p.ui.painter();
        w::gradient(paint, area, w::mix(hex(0x44a5de), Color32::WHITE, 0.2 * k), w::mix(hex(0x4275d3), Color32::WHITE, 0.2 * k), false);
        let mut job = egui::text::LayoutJob::simple(name.to_uppercase(), w::font_bold(13.0), Color32::WHITE, area.width() - 80.0);
        job.halign = Align::Min;
        let text = paint.layout_job(job);
        let left = area.center().x - (text.size().x + 55.0) / 2.0;
        glyphs::paint(p.ui, Rect::from_center_size(pos2(left + 21.0, area.center().y), Vec2::splat(40.0)), glyph, Color32::WHITE);
        paint.galley(pos2(left + 55.0, area.center().y - text.size().y / 2.0), text, Color32::WHITE);
        if resp.clicked() {
            go = Some(to);
        }
    }
    let links = vec![
        (t!("LAN"), Go::Web("category/multiplayer_lan")),
        (t!("Local & Party"), Go::Tag(7368)),
        ("MMO", Go::Tag(128)),
        (t!("Multiplayer|store"), Go::Tag(3859)),
        (t!("Online Competitive"), Go::Web("category/multiplayer_online_competitive")),
        (t!("Singleplayer|store"), Go::Tag(4182)),
    ];
    p.links(988.0, 60.0, 27.0, links).or(go)
}

// ---------- the search field ----------

/// The search field of the bar: 34 high, its text in italics until something is typed.
pub(in super::super) fn field(ui: &mut Ui, value: &mut String, width: f32) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
    let id = Id::unique("steam-store-search");
    let focused = ui.memory(|m| m.has_focus(id));
    let p = ui.painter();
    if focused {
        p.rect_filled(rect, web::SQUARE, hex(0x1d2127));
    } else {
        w::gradient(p, rect, hex(0x353f4d), hex(0x35414f), false);
    }
    p.rect_stroke(rect, web::SQUARE, Stroke::new(1.0, if focused { s::BLUE } else { hex(0x525c67) }), egui::StrokeKind::Inside);
    let mut resp = web::entry(ui, id, rect.shrink2(vec2(11.0, 1.0)).with_max_x(rect.right() - 32.0), value, (t!("Search the store|steam"), hex(0xdcdedf)));
    if !value.is_empty() {
        let cross = Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), Vec2::splat(20.0));
        let clear = web::spot(ui, "clear", cross, t!("Clear"));
        glyphs::paint(ui, cross.shrink(2.0), glyphs::CLOSE, w::mix(hex(0x67707b), Color32::WHITE, web::over(ui, &clear)));
        if clear.clicked() {
            value.clear();
            resp.mark_changed();
        }
    }
    // What hangs under the field starts at its edge, not at its text.
    resp.rect = rect;
    resp
}

/// A game in a list with a small picture, 56 high: name over price.
fn row_of(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, row: Rect, item: &Item, mark: Mark, fill: [Color32; 2], lit: bool) -> Response {
    let resp = web::spot(ui, id, row, &item.name);
    let k = if lit { 1.0 } else { web::over(ui, &resp) };
    let p = ui.painter();
    w::gradient(p, row, w::mix(fill[0], Color32::WHITE, 0.12 * k), w::mix(fill[1], Color32::WHITE, 0.12 * k), true);
    let picture = Rect::from_min_size(row.min, vec2(148.0, row.height()));
    if !w::paint_cover_first(ui, picture, &[item.small.as_deref().unwrap_or(&item.header), &item.header], web::SQUARE) {
        p.rect_filled(picture, web::SQUARE, hex(0x0f1a26));
    }
    web::mark_square(ui, picture, mark);
    let x = picture.right() + 10.0;
    let priced = !web::price_text(&item.price).is_empty();
    let name = web::cut(p, &item.name, w::font_medium(13.0), Color32::WHITE, row.right() - x - 8.0);
    s::galley(p, pos2(x, row.center().y + if priced { -9.0 } else { 0.0 }), Align::Min, name, Color32::WHITE);
    if priced {
        web::price_line(p, pos2(x, row.center().y + 10.0), &item.price);
    }
    resp
}

/// The suggestions under the field `anchor`: the games, then the entry for the
/// whole search. Returns the row that was clicked, counted with that entry as
/// the last one, and whether there was a click beside them.
pub(super) fn suggestions(ctx: &egui::Context, anchor: Rect, items: &[(Item, Mark)], loading: bool, sel: &mut Option<usize>) -> (Option<usize>, bool) {
    let mut clicked = None;
    let min = pos2(anchor.left() - 27.0, anchor.bottom() + 6.0);
    let size = vec2(anchor.width() + 34.0 + 27.0, 38.0 + 62.0 * items.len().max(1) as f32 + 60.0);
    let area = egui::Area::new(Id::unique("steam-store-suggestions")).order(Order::Foreground).fixed_pos(min).show(ctx, |ui| {
        let (panel, _) = ui.allocate_exact_size(size, Sense::click());
        w::gradient(ui.painter(), panel, hex(0x404655), hex(0x272b34), false);
        let text = |at: Pos2, text: &str| s::line(ui.painter(), at, Align::Min, text, w::font_medium(13.0), hex(0xdce0e4));
        text(panel.min + vec2(11.0, 24.0), t!("Results"));
        let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
        if items.is_empty() {
            text(panel.min + vec2(11.0, 66.0), if loading { t!("Searching…") } else { t!("No games match.") });
        }
        for (i, (item, mark)) in items.iter().enumerate() {
            let row = Rect::from_min_size(panel.min + vec2(10.0, 38.0 + 62.0 * i as f32), vec2(panel.width() - 20.0, 56.0));
            let resp = row_of(ui, ("suggestion", i), row, item, *mark, [hex(0x3c4250), hex(0x505a6a)], *sel == Some(i));
            if resp.hovered() && moved {
                *sel = Some(i);
            }
            if resp.clicked() {
                clicked = Some(i);
            }
        }
        let last = items.len();
        let all = Rect::from_min_size(pos2(panel.left() + 10.0, panel.bottom() - 51.0), vec2(panel.width() - 20.0, 31.0));
        let label = t!("Advanced search");
        let resp = web::spot(ui, "all", all, label);
        let k = if *sel == Some(last) { 1.0 } else { web::over(ui, &resp) };
        ui.painter().rect_filled(all, web::SQUARE, w::mix(hex(0x414854), Color32::WHITE, 0.15 * k));
        s::line(ui.painter(), all.center(), Align::Center, label, w::font(13.0), hex(0xdce0e4));
        if resp.hovered() && moved {
            *sel = Some(last);
        }
        if resp.clicked() {
            clicked = Some(last);
        }
    });
    let outside = ctx.input(|i| i.pointer.any_click()) && !area.response.hovered() && !ctx.pointer_hover_pos().is_some_and(|p| anchor.contains(p));
    (clicked, outside)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_hang_under_the_field_in_rows_of_56() {
        let price = store::Price { final_: Some(1739), currency: "EUR".into(), ..Default::default() };
        let games: Vec<(Item, Mark)> = (1..=4).map(|id| (Item { app_id: id, name: format!("Game {id}"), header: String::new(), large: None, small: None, tall: None, price: price.clone(), windows: true }, Mark::None)).collect();
        // The field of a page 1252 wide, as on a picture of the client.
        let field = Rect::from_min_size(pos2(562.0, 6.0), vec2(446.0, 34.0));
        let found = web::painted(|ui| {
            suggestions(ui.ctx(), field, &games, false, &mut None);
        });
        // The dark places of the missing pictures tell where the rows are.
        let rows: Vec<Rect> = found.iter().filter(|f| f.1 == hex(0x0f1a26)).map(|f| f.0).collect();
        assert_eq!(rows.len(), 4);
        assert_eq!((rows[0].min, rows[0].size()), (pos2(545.0, 84.0), vec2(148.0, 56.0)));
        assert_eq!(rows[1].top() - rows[0].top(), 62.0);
    }

    #[test]
    fn the_field_is_34_high_with_a_thin_edge() {
        let mut text = String::new();
        let found = web::painted(|ui| {
            field(ui, &mut text, 446.0);
        });
        assert!(found.iter().any(|f| f.0.size() == vec2(446.0, 34.0)));
    }
}
