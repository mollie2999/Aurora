//! The front page of the store: three tall pictures, then the lists of the
//! store and the picks for the account, some in a panel with arrows, and four
//! lists under tabs with the game that is pointed at beside them. While Steam
//! has a sale, its picture and its pattern are behind them.

use super::*;
use crate::steam::friends::follow_keyboard;
use store::sale::{FrontPage, SaleArt};
use store::search::{Order, Search};

/// The tall pictures: 373 x 447 at a width of 1152, 16 apart.
const TALL: f32 = 447.0;
/// The lists under tabs, by the names they have in [`FrontPage`].
const TABS: [&str; 4] = ["new_releases", SELLERS, "coming_soon", "free"];
const SELLERS: &str = "top_sellers";
/// How many games of a list show, each 87 high and one every 97.
const ROWS: usize = 10;
const ROW: f32 = 87.0;
const STEP: f32 = 97.0;
/// After how many seconds the page is asked for again, and after how many when that failed.
const OLD: u64 = 3600;
const AGAIN: u64 = 60;
/// The seconds that the pointer or the keyboard stays on a game before its
/// pictures are asked for. One that was already there shows at once.
const REST: f64 = 0.2;

#[derive(Default)]
pub(in super::super) struct State {
    /// What Steam's own page tells. It is large: see [`Store::steam_renew`].
    page: Option<Shared<Arc<FrontPage>>>,
    next: Option<Shared<Renewal>>,
    /// The picture of the sale cannot be loaded.
    no_art: bool,
    /// The games of the tabs that were opened, and the open one if it is not the top sellers.
    lists: HashMap<&'static str, Shared<Arc<[QueryItem]>>>,
    tab: Option<&'static str>,
    /// The game beside the list, and the one that something points at since a moment.
    picked: Option<AppId>,
    pointed: Option<(AppId, f64)>,
    /// Top sellers without free games, or with those of the library.
    no_free: bool,
    with_owned: bool,
}

/// The whole page asked for again: the lists of the store, what Steam's page
/// tells, and the open tab with its games.
type Renewal = (Arc<StoreFront>, Arc<FrontPage>, &'static str, Arc<[QueryItem]>);

/// What the lists under tabs are painted with, over the plain ground and over the pattern of a sale.
struct Paint {
    /// The top of the whole part and the line over it, which both fade out.
    band: Color32,
    line: Color32,
    row: Color32,
    /// The row that is picked and the box beside it.
    lit: Color32,
    /// The facts in that box and the tags in them.
    facts: Color32,
    tag: Color32,
    /// The bar under the open tab, and a ticked box.
    mark: Color32,
}

const PLAIN: Paint = Paint {
    band: Color32::from_black_alpha(51),
    line: rgba(26, 160, 255, 32),
    row: rgba(179, 218, 255, 20),
    lit: rgba(115, 150, 184, 64),
    facts: Color32::from_black_alpha(51),
    tag: rgba(179, 218, 255, 31),
    mark: s::BLUE,
};
const SALE: Paint = Paint {
    band: rgba(21, 52, 79, 179),
    line: rgba(91, 26, 255, 32),
    row: rgba(43, 64, 101, 205),
    lit: rgba(75, 104, 162, 204),
    facts: rgba(10, 50, 81, 217),
    tag: rgba(75, 104, 162, 204),
    mark: hex(0x62adcf),
};

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

struct List {
    id: String,
    title: String,
    items: Vec<Item>,
}

impl Store {
    /// What Steam's own front page tells. `None`: it is on its way; an empty one when it could not be read.
    fn front_page(&mut self) -> Option<Arc<FrontPage>> {
        if self.steam.home.page.is_none() {
            let api = self.api.clone();
            self.steam.home.page = Some(self.fetch(async move { api.front_page().await.map(Arc::new) }));
        }
        match &*self.steam.home.page.as_ref()?.lock().unwrap() {
            Load::Loading => None,
            Load::Ready(page) => Some(page.clone()),
            Load::Failed(_) => Some(Default::default()),
        }
    }

    /// Prices change and a sale ends while Aurora runs: the page is asked for
    /// again when it is an hour old. It stays until the new one is there.
    pub(super) fn steam_renew(&mut self) {
        let old = unix_now().abs_diff(self.front_asked) >= OLD;
        if self.steam.home.page.is_none() {
            // Nothing of it was shown yet. The lists can be older: other pages ask for them too.
            if old {
                self.front = None;
                self.ask_front();
            }
            return;
        }
        match self.steam.home.next.as_ref().map(lists::snapshot) {
            Some(None) => {}
            Some(Some(answer)) => {
                self.steam.home.next = None;
                let Ok((front, page, tab, games)) = answer else {
                    self.front_asked = unix_now().saturating_sub(OLD - AGAIN);
                    return;
                };
                let before = self.front_page();
                let home = &mut self.steam.home;
                home.no_art &= before.is_some_and(|b| b.art == page.art);
                home.page = Some(loaded(page));
                home.lists = [(tab, loaded(games))].into();
                self.front = Some(loaded(front));
            }
            None if old => {
                let (api, tab) = (self.api.clone(), self.steam.home.tab.unwrap_or(SELLERS));
                self.steam.home.next = Some(self.fetch(async move {
                    let (front, page) = (api.front().await?, api.front_page().await?);
                    let games = tab_list(&api, &tab_ids(&page, &front, tab)).await?;
                    Ok((Arc::new(front), Arc::new(page), tab, games))
                }));
                self.front_asked = unix_now();
            }
            None => {}
        }
    }

    /// The artwork of a sale on the front page, once Steam has named it.
    pub(super) fn sale(&mut self) -> Option<SaleArt> {
        if self.view != View::Home || self.steam.home.no_art {
            return None;
        }
        self.front_page()?.art.clone()
    }

    /// Its picture cannot be loaded: the page stays as on any other day.
    pub(super) fn steam_no_sale(&mut self) {
        self.steam.home.no_art = true;
    }

    pub(super) fn steam_home(&mut self, ui: &mut Ui, signed_in: bool) {
        let sale = self.sale().is_some();
        if sale {
            // What shows of the picture before the first games.
            ui.add_space((ui.available_width() / 2.0).min(450.0) + 15.0);
        }
        let front = match self.front_data() {
            Some(Ok(front)) => front,
            Some(Err(e)) => {
                note(ui, t!("The store didn't load"), &e);
                w::centered(ui, 120.0, 0.0, |ui| {
                    if web::button(ui, t!("Try again"), Look::Tint).clicked() {
                        self.front = None;
                        self.steam.home = Default::default();
                    }
                });
                return;
            }
            None => return waiting(ui, sale),
        };
        // The same choice as on Aurora's own front page: without the games of the
        // account and without what the content filter hides; the picks first.
        let personal = self.personal_sections();
        let mut lists: Vec<List> = Vec::new();
        // The others of the store stand under the tabs.
        let store = front.1.iter().filter(|s| !TABS.contains(&s.id.as_str()));
        for section in personal.as_deref().unwrap_or_default().iter().chain(store) {
            let own = section.id.starts_with("you-");
            let items: Vec<Item> = section.items.iter().filter(|i| !self.owned.contains(&i.app_id) && self.safe(i.app_id) != Some(false)).cloned().collect();
            if items.len() >= if own { 3 } else { 1 } {
                lists.push(List { id: section.id.clone(), title: i18n::tr_dyn(&section.title), items });
            }
        }
        let picks = lists.first().is_some_and(|l| l.id.starts_with("you-")).then(|| lists.remove(0));
        let (title, tall) = match picks {
            Some(list) => (list.title, list.items),
            None => (t!("Featured & Recommended").to_owned(), front.0.iter().filter(|i| self.safe(i.app_id) == Some(true)).cloned().collect()),
        };

        if !sale {
            web::glow(ui.painter(), Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 300.0)), true);
        }
        w::centered(ui, FRONT, 50.0, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if !sale {
                ui.add_space(12.0);
                web::heading(ui, &title, None);
            }
            self.tall(ui, &tall);
            for (i, list) in lists.iter().enumerate() {
                // Panels and plain rows in turn, as on Steam's page.
                match i % 4 {
                    0 => self.panel(ui, list, 3),
                    2 => self.panel(ui, list, 5),
                    _ => self.plain(ui, list),
                }
            }
        });
        self.tabs(ui, &front, signed_in);
    }

    fn tall(&mut self, ui: &mut Ui, items: &[Item]) {
        let shown = 3.min(items.len().max(1));
        let wide = ((ui.available_width() - 32.0) / 3.0).floor();
        let height = (wide * TALL / 373.0).round();
        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let pages = items.len().div_ceil(shown).max(1);
        let now = ui.input(|i| i.time);
        self.hero %= pages;
        // It moves on by itself, but not under the pointer.
        if pages > 1 && !resp.contains_pointer() {
            if now - self.hero_changed >= 8.0 {
                self.hero = (self.hero + 1) % pages;
                self.hero_changed = now;
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((8.0 - (now - self.hero_changed)).max(0.1)));
        }
        for i in 0..3 {
            let rect = Rect::from_min_size(row.min + vec2(i as f32 * (wide + 16.0), 0.0), vec2(wide, height));
            let Some(item) = items.get(self.hero * shown + i).cloned() else {
                if items.is_empty() {
                    ui.painter().rect_filled(rect, web::SQUARE, hex(0x16283a));
                }
                continue;
            };
            let id = item.app_id;
            let resp = web::spot(ui, ("tall", i), rect, &item.name);
            // Steam names the address of the tall picture. Older games have it at a fixed one.
            let own = format!("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{id}/hero_capsule.jpg");
            let pictures = [item.tall.as_deref().unwrap_or(&own), &model::art::capsule(id), item.large.as_deref().unwrap_or(&item.header), &item.header];
            web::pictured(ui, &resp, rect, &item.name, &pictures, self.steam_mark(id));
            // The price stands inside the picture.
            web::price_bar(ui.painter(), rect.right_bottom() - vec2(0.0, 28.0), &item.price);
            if resp.clicked() {
                self.open(View::App(id));
            }
        }
        let (under, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        if let Some(page) = turn(ui, "tall", row, under.top() + 16.0, pages, self.hero) {
            self.hero = page;
            self.hero_changed = now;
        }
    }

    /// A list in a panel, `columns` cards of it at a time.
    fn panel(&mut self, ui: &mut Ui, list: &List, columns: usize) {
        ui.add_space(20.0);
        let size = card_size(ui.available_width() - 32.0, columns);
        let (panel, _) = ui.allocate_exact_size(vec2(ui.available_width(), 79.0 + size.y + 52.0), Sense::hover());
        // The pattern of a sale shows through.
        let (left, right) = match (self.sale().is_some(), columns) {
            (false, _) => (hex(0x163b54), hex(0x233a5c)),
            (true, 3) => (rgba(43, 64, 101, 205), rgba(43, 64, 101, 205)),
            (true, _) => (rgba(28, 76, 101, 166), rgba(40, 77, 131, 128)),
        };
        w::gradient_rounded(ui.painter(), panel, left, right, true, CornerRadius::same(3));
        let mut head = ui.new_child(egui::UiBuilder::new().max_rect(panel.shrink2(vec2(16.0, 0.0)).translate(vec2(0.0, 15.0))));
        if web::heading(&mut head, &list.title, Some(t!("See all|store"))) {
            self.open(View::Section(list.id.clone()));
        }
        let pages = list.items.len().div_ceil(columns);
        let page = self.shelf_page.get(&list.id).copied().unwrap_or(0).min(pages.saturating_sub(1));
        let row = Rect::from_min_size(panel.min + vec2(16.0, 79.0), vec2(panel.width() - 32.0, size.y));
        for (i, item) in list.items.iter().skip(page * columns).take(columns).enumerate() {
            let rect = Rect::from_min_size(row.min + vec2(i as f32 * (size.x + 12.0), 0.0), size);
            self.steam_card(ui, (&list.id, i), rect, item);
        }
        let beside = Rect::from_min_max(pos2(panel.left(), row.top()), pos2(panel.right(), row.bottom() - 28.0));
        if let Some(page) = turn(ui, &list.id, beside, row.bottom() + 16.0, pages, page) {
            self.shelf_page.insert(list.id.clone(), page);
        }
        ui.add_space(20.0);
    }

    /// A list as two rows of four.
    fn plain(&mut self, ui: &mut Ui, list: &List) {
        if web::heading(ui, &list.title, Some(t!("See all|store"))) {
            self.open(View::Section(list.id.clone()));
        }
        self.steam_grid(ui, &list.id, &list.items[..list.items.len().min(8)], 4);
        ui.add_space(12.0);
    }
}

impl Store {
    /// Four lists under tabs over the whole width, and beside the open one the
    /// game that the pointer or the keyboard rests on.
    fn tabs(&mut self, ui: &mut Ui, front: &StoreFront, signed_in: bool) {
        let paint = if self.sale().is_some() { SALE } else { PLAIN };
        let tab = self.steam.home.tab.unwrap_or(SELLERS);
        // Nothing is asked for before the lists come near the window.
        let games = if ui.cursor().top() < ui.clip_rect().bottom() + 600.0 { self.tab_games(tab, front) } else { None };
        // Whether each is fine to show is not known yet (`false`) or it is.
        let mut shown: Vec<(&QueryItem, bool)> = Vec::new();
        for item in games.iter().flatten().flat_map(|g| g.iter()) {
            let sellers = tab == SELLERS;
            let left_out = self.owned.contains(&item.app_id) && !(sellers && self.steam.home.with_owned) || item.is_free && sellers && self.steam.home.no_free;
            if !left_out && let safe @ (Some(true) | None) = self.safe(item.app_id) {
                shown.push((item, safe.is_some()));
            }
            if shown.len() == ROWS {
                break;
            }
        }
        let picked = self.steam.home.picked.and_then(|id| shown.iter().find(|s| s.0.app_id == id)).or(shown.first()).filter(|s| s.1).map(|s| s.0);

        let wide = (ui.available_width() - 100.0).clamp(100.0, FRONT);
        let side = (wide * 0.3).round();
        let beside = picked.map(|item| self.beside(ui, item, side));
        // Two boxes to tick stand over the top sellers.
        let head = if tab == SELLERS { 92.0 } else { 75.0 };
        let rows = if games.is_none() { ROWS } else { shown.len() };
        // Words stand in the place of the first row when there is none.
        let list = rows.max(1) as f32 * STEP - 10.0;
        let high = (list + 26.0).max(beside.as_ref().map_or(0.0, |b| b.height)).max(825.0);
        // What is outside of the window is there for the keyboard, which moves the page to it.
        let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), head + high + 15.0), Sense::hover());
        w::gradient(ui.painter(), band, paint.band, Color32::TRANSPARENT, false);
        let (left, right) = band.with_max_y(band.top() + 2.0).split_left_right_at_fraction(0.5);
        w::gradient(ui.painter(), left, Color32::TRANSPARENT, paint.line, true);
        w::gradient(ui.painter(), right, paint.line, Color32::TRANSPARENT, true);

        let at = pos2((band.center().x - wide / 2.0).floor(), band.top());
        self.tab_names(ui, at, wide, tab, &paint);
        if tab == SELLERS {
            self.seller_boxes(ui, pos2(at.x + wide, at.y + 63.5), signed_in, &paint);
        }
        let place = Rect::from_min_size(at + vec2(0.0, head), vec2(wide - 10.0 - side, high));
        let (mut open, mut on) = (None, None);
        for i in 0..rows {
            let row = Rect::from_min_size(place.min + vec2(0.0, i as f32 * STEP), vec2(place.width(), ROW));
            let Some((item, true)) = shown.get(i).copied() else {
                ui.painter().rect_filled(row, web::SQUARE, paint.row);
                continue;
            };
            let tags: Vec<String> = item.tags.iter().filter_map(|tag| self.tag_name(*tag)).take(4).collect();
            let lit = picked.is_some_and(|p| p.app_id == item.app_id);
            let resp = tab_row(ui, row, item, &tags.join(", "), lit, self.steam_mark(item.app_id), &paint);
            if resp.clicked() {
                open = Some(item.app_id);
            }
            // The pointer goes before the keyboard.
            if resp.hovered() || resp.has_focus() && on.is_none() {
                on = Some(item.app_id);
            }
        }
        self.point(ui, on, picked.map(|p| p.app_id));
        if let (Some(item), Some(beside)) = (picked, beside)
            && ui.is_rect_visible(band)
        {
            // It stays in the window while the list goes by.
            let down = (ui.clip_rect().top() - place.top()).clamp(0.0, high - beside.height);
            let area = Rect::from_min_size(pos2(place.right() + 10.0, place.top() + down), vec2(side, beside.height));
            // Over to the box to look at it: the way between counts too.
            let looked_at = ui.rect_contains_pointer(area.with_min_x(place.right()));
            self.paint_beside(ui, area, item, &beside, looked_at || on == Some(item.app_id), &paint);
        }
        if let (Some(games), true) = (&games, shown.is_empty()) {
            let page = self.steam.home.page.as_ref().and_then(|p| lists::snapshot(p)?.err());
            let why = match games {
                Err(e) => Some(e.clone()),
                // Without Steam's page there is no list to show.
                Ok(games) => page.clone().filter(|_| games.is_empty()),
            };
            let words = why.as_ref().map_or_else(|| t!("No games here").to_owned(), |e| format!("{} ({e})", t!("The store didn't load")));
            let text = web::cut(ui.painter(), &words, w::font(14.0), web::GREY, place.width());
            s::galley(ui.painter(), pos2(place.left(), place.top() + 20.0), Align::Min, text, web::GREY);
            let button = Rect::from_min_size(place.min + vec2(0.0, 40.0), vec2(web::button_width(ui, t!("Try again"), Look::Tint), 32.0));
            if why.is_some() && web::button_at(ui, "tab again", button, t!("Try again"), Look::Tint).clicked() {
                if page.is_some() {
                    self.steam.home.page = None;
                    self.steam.home.lists.clear();
                } else {
                    self.steam.home.lists.remove(tab);
                }
            }
        }
        self.see_more(ui, pos2(place.right(), place.top() + list + 13.0), tab);
        if let Some(id) = open {
            self.open(View::App(id));
        }
    }

    /// The games of a tab in Steam's order, asked for when it is opened.
    fn tab_games(&mut self, tab: &'static str, front: &StoreFront) -> Option<Result<Arc<[QueryItem]>, String>> {
        if !self.steam.home.lists.contains_key(tab) {
            let ids = tab_ids(&*self.front_page()?, front, tab);
            let api = self.api.clone();
            let list = self.fetch(async move { tab_list(&api, &ids).await });
            self.steam.home.lists.insert(tab, list);
        }
        match &*self.steam.home.lists[tab].lock().unwrap() {
            Load::Loading => None,
            Load::Ready(games) => Some(Ok(games.clone())),
            Load::Failed(e) => Some(Err(e.clone())),
        }
    }

    /// The names of the lists, 30 apart. A click opens one.
    fn tab_names(&mut self, ui: &Ui, at: Pos2, wide: f32, open: &str, paint: &Paint) {
        let p = ui.painter();
        let names = TABS.map(|tab| {
            let name = match tab {
                "new_releases" => t!("Popular New Releases"),
                SELLERS => t!("Top Sellers|store"),
                "coming_soon" => t!("Popular Upcoming"),
                _ => t!("Trending Free"),
            };
            (tab, name, p.layout_no_wrap(name.to_owned(), w::font_medium(20.0), Color32::PLACEHOLDER))
        });
        let gap = ((wide - names.iter().map(|n| n.2.size().x).sum::<f32>()) / 3.0).clamp(8.0, 30.0);
        let mut x = at.x;
        for (tab, name, text) in names {
            let rect = Rect::from_min_size(pos2(x, at.y + 17.0), vec2(text.size().x, 32.0));
            x = rect.right() + gap;
            let resp = ui.interact(rect, ui.scope_id().with(("store-tab", tab)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = tab == open;
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
            let color = Color32::WHITE.gamma_multiply(if on { 1.0 } else { 0.7 + 0.3 * web::over(ui, &resp) });
            s::galley(p, pos2(rect.left(), rect.top() + 14.5), Align::Min, text, color);
            if on {
                p.rect_filled(rect.with_min_y(rect.bottom() - 3.0), web::SQUARE, paint.mark);
            }
            s::focus(ui, &resp, rect, web::SQUARE);
            follow_keyboard(ui, &resp);
            if resp.clicked() {
                let home = &mut self.steam.home;
                (home.tab, home.picked) = (Some(tab), None);
                // Another attempt at one that failed.
                if home.lists.get(tab).is_some_and(|l| matches!(&*l.lock().unwrap(), Load::Failed(_))) {
                    home.lists.remove(tab);
                }
            }
        }
    }

    /// What the top sellers include. `end` is the right middle of the line.
    fn seller_boxes(&mut self, ui: &Ui, end: Pos2, signed_in: bool, paint: &Paint) {
        let info = Rect::from_center_size(pos2(end.x - 12.0, end.y), Vec2::splat(14.0));
        glyphs::paint(ui, info, glyphs::INFO, web::TEXT);
        ui.interact(info, ui.scope_id().with("sellers-info"), Sense::hover()).on_hover_text(t!("Top games based on all sources of revenue, including from DLC and in-game purchases."));
        let mut right = end.x - 36.0;
        // shortcut: free games are taken out of the 30 that Steam's page lists. Ask
        // Steam for a list without them if fewer than ten are ever left.
        let (free, owned) = (!self.steam.home.no_free, self.steam.home.with_owned);
        for (name, label, on) in [("owned", t!("Include items in my library"), owned), ("free", t!("Include free to play items"), free)] {
            if name == "owned" && !signed_in {
                continue;
            }
            let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(12.0), web::TEXT);
            let rect = Rect::from_min_max(pos2((right - text.size().x - 18.0).round(), end.y - 9.0), pos2(right, end.y + 9.0));
            right = rect.left() - 12.0;
            let resp = ui.interact(rect, ui.scope_id().with(("sellers", name)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
            let mark = Rect::from_min_size(pos2(rect.left(), end.y - 7.0), Vec2::splat(14.0));
            ui.painter().rect_filled(mark, CornerRadius::same(2), if on { paint.mark } else { Color32::WHITE });
            if on {
                web::tick(ui.painter(), mark.shrink(3.0), 2.0, hex(0x10171f));
            } else {
                ui.painter().rect_stroke(mark, CornerRadius::same(2), Stroke::new(1.0, hex(0x767676)), egui::StrokeKind::Inside);
            }
            s::galley(ui.painter(), pos2(rect.left() + 18.0, end.y), Align::Min, text, web::TEXT);
            s::focus(ui, &resp, rect, web::SQUARE);
            follow_keyboard(ui, &resp);
            if resp.clicked() {
                match name {
                    "free" => self.steam.home.no_free = on,
                    _ => self.steam.home.with_owned = !on,
                }
            }
        }
    }

    /// The game that something points at takes the place beside the list, after
    /// a moment if its pictures are not there yet.
    fn point(&mut self, ui: &Ui, on: Option<AppId>, picked: Option<AppId>) {
        let Some(id) = on.filter(|id| Some(*id) != picked) else {
            self.steam.home.pointed = None;
            return;
        };
        let now = ui.input(|i| i.time);
        let since = self.steam.home.pointed.filter(|p| p.0 == id).map_or(now, |p| p.1);
        self.steam.home.pointed = Some((id, since));
        if self.details.contains_key(&id) || now - since >= REST {
            self.steam.home.picked = Some(id);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((REST - (now - since)).max(0.0)));
    }

    /// Where to go for more of a list. `end` is the right middle of the line.
    fn see_more(&mut self, ui: &Ui, end: Pos2, tab: &str) {
        let links = match tab {
            "new_releases" => vec![t!("Popular New Releases"), t!("All New Releases")],
            SELLERS => vec![t!("Top Sellers|store"), t!("Global Top Sellers")],
            "coming_soon" => vec![t!("Upcoming Releases")],
            _ => vec![t!("Free to Play|store"), t!("Demos|store")],
        };
        let mut x = end.x;
        let mut go = None;
        for (i, label) in links.iter().enumerate().rev() {
            let wide = web::button_width(ui, label, Look::Light);
            let rect = Rect::from_min_size(pos2(x - wide, end.y - 13.0), vec2(wide, 26.0));
            if web::button_at(ui, ("see more", tab, i), rect, label, Look::Light).clicked() {
                go = Some(i);
            }
            let words = if i > 0 { t!("or|store") } else { t!("See more:|store") };
            x = s::line(ui.painter(), pos2(rect.left() - 5.0, end.y), Align::Max, words, w::font(14.0), Color32::WHITE).left() - 5.0;
        }
        match (tab, go) {
            (_, None) => {}
            ("new_releases", Some(1)) => self.steam_find(Search { order: Order::Released, ..Default::default() }),
            (SELLERS, Some(1)) => self.steam_find(Search { list: "globaltopsellers", ..Default::default() }),
            ("free", Some(i)) => {
                self.filters = store::query::Filters { only_free: i == 0, games: i == 0, demos: i == 1, ..Default::default() };
                self.browse_page = 0;
                self.open(View::Browse);
            }
            (id, Some(_)) => self.open(View::Section(id.to_owned())),
        }
    }

    /// Measure the box beside the list, `wide` with 10 at each side.
    fn beside(&mut self, ui: &Ui, item: &QueryItem, wide: f32) -> Beside {
        let tags: Vec<(u32, String)> = item.tags.iter().filter_map(|tag| Some((*tag, self.tag_name(*tag)?))).take(5).collect();
        let widths: Vec<f32> = tags.iter().map(|(_, name)| (ui.painter().layout_no_wrap(name.clone(), w::font(11.0), Color32::WHITE).size().x + 16.0).ceil()).collect();
        let rows = game::rows_of(&widths, 5.0, wide - 36.0);
        // The name, the reviews and the tags, which are 23 high and one every 31.
        let facts = 82.0 + rows.len() as f32 * 31.0 + if rows.is_empty() { 0.0 } else { 3.0 };
        let picture = ((wide - 20.0) * 9.0 / 16.0).round();
        Beside { tags, widths, rows, facts, picture, height: 10.0 + facts + 4.0 * picture + 3.0 * 10.0 + 10.0 }
    }

    /// The name of a game, its reviews, five of its tags and four pictures of
    /// it. While the pointer is `on` the game or the box, its short trailer runs in the first.
    fn paint_beside(&mut self, ui: &mut Ui, area: Rect, item: &QueryItem, size: &Beside, on: bool, paint: &Paint) {
        let p = ui.painter().clone();
        p.rect_filled(area, web::SQUARE, paint.lit);
        let facts = Rect::from_min_size(area.min + vec2(10.0, 10.0), vec2(area.width() - 20.0, size.facts));
        p.rect_filled(facts, web::SQUARE, paint.facts);
        let at = facts.min + vec2(8.0, 8.0);
        let name = web::cut(&p, &item.name, w::font(18.0), Color32::WHITE, facts.width() - 16.0);
        s::galley(&p, at + vec2(0.0, 16.0), Align::Min, name, Color32::WHITE);
        s::line(&p, at + vec2(0.0, 42.5), Align::Min, t!("Overall User Reviews"), w::font(12.0), web::TEXT);
        let words = item.review_label.as_ref().map_or_else(|| t!("No user reviews").to_owned(), |l| i18n::tr_dyn(l));
        let end = s::line(&p, at + vec2(0.0, 59.5), Align::Min, &words, w::font(12.0), game::opinion(item.review_score)).right();
        if item.review_score > 0 {
            s::line(&p, pos2(end + 3.0, at.y + 59.5), Align::Min, &format!("({})", web::count(item.review_count)), w::font(12.0), web::TEXT);
        }
        let mut tag = 0;
        let mut go = None;
        for (i, count) in size.rows.iter().enumerate() {
            let mut x = at.x;
            for _ in 0..*count {
                let (id, name) = &size.tags[tag];
                let rect = Rect::from_min_size(pos2(x, at.y + 74.0 + 31.0 * i as f32), vec2(size.widths[tag], 23.0));
                (x, tag) = (rect.right() + 5.0, tag + 1);
                let resp = web::spot(ui, ("beside", *id), rect, name);
                p.rect_filled(rect, CornerRadius::same(2), w::mix(paint.tag, web::LINK, web::over(ui, &resp)));
                s::line(&p, rect.center(), Align::Center, name, w::font(11.0), Color32::WHITE);
                if resp.clicked() {
                    go = Some(*id);
                }
            }
        }
        let pictures = self.details(item.app_id).map(|d| d.screenshots.iter().take(4).map(|s| s.thumb.clone()).collect::<Vec<_>>());
        for i in 0..4 {
            let rect = Rect::from_min_size(pos2(facts.left(), facts.bottom() + i as f32 * (size.picture + 10.0)), vec2(facts.width(), size.picture));
            let url = pictures.as_ref().map(|p| p.get(i).map_or("", String::as_str));
            if url != Some("") && !w::paint_cover(ui, rect, url.unwrap_or_default(), web::SQUARE) {
                p.rect_filled(rect, web::SQUARE, Color32::from_black_alpha(90));
            }
            if i == 0 {
                self.micro(ui, item.app_id, rect, web::SQUARE, on);
            }
        }
        if let Some(tag) = go {
            self.open_tag(tag);
        }
    }
}

/// The games of a tab as Steam's page has them. When it could not be read, the
/// list of that kind that Steam tells apart from it: there is none of free games.
fn tab_ids(page: &FrontPage, front: &StoreFront, tab: &str) -> Vec<AppId> {
    match page.tab(tab) {
        [] => front.1.iter().filter(|s| s.id == tab).flat_map(|s| s.items.iter().map(|i| i.app_id)).collect(),
        ids => ids.to_vec(),
    }
}

/// These games in this order.
async fn tab_list(api: &StoreClient, ids: &[AppId]) -> store::Result<Arc<[QueryItem]>> {
    let mut found = api.items(ids).await?;
    found.sort_by_key(|i| ids.iter().position(|id| *id == i.app_id));
    Ok(found.into())
}

fn loaded<T>(value: T) -> Shared<T> {
    Arc::new(Mutex::new(Load::Ready(value)))
}

/// What stands in the box beside a list, and how high its parts are.
struct Beside {
    tags: Vec<(u32, String)>,
    /// How wide each tag is, and how many of them stand in each row.
    widths: Vec<f32>,
    rows: Vec<usize>,
    facts: f32,
    picture: f32,
    height: f32,
}

/// A game in a list under a tab: its small picture, its name, tags and day at the left, the price in the lower right corner.
fn tab_row(ui: &Ui, row: Rect, item: &QueryItem, tags: &str, lit: bool, mark: Mark, paint: &Paint) -> Response {
    let resp = web::spot(ui, ("tab game", item.app_id), row, &item.name);
    if !ui.is_rect_visible(row) {
        return resp;
    }
    let p = ui.painter();
    p.rect_filled(row, web::SQUARE, w::mix(paint.row, paint.lit, if lit { 1.0 } else { web::over(ui, &resp) }));
    let picture = row.with_max_x(row.left() + 231.0);
    if !w::paint_cover_first(ui, picture, &[item.small.as_deref().unwrap_or(&item.header), &item.header], web::SQUARE) {
        p.rect_filled(picture, web::SQUARE, hex(0x0f1a26));
    }
    web::mark_strip(ui, picture, mark);
    let mut end = web::price_bar(p, pos2(row.right() - 7.0, row.bottom() - 35.0), &item.price);
    if item.coming_soon && item.price.final_.is_some_and(|p| p > 0) {
        end = end.min(prepurchase(ui, pos2(row.right() - 7.0, row.bottom() - 37.0)));
    }
    let left = picture.right() + 13.0;
    let line = |y: f32, text: &str, size: f32, alpha: f32| {
        let color = Color32::WHITE.gamma_multiply(alpha);
        s::galley(p, pos2(left, row.top() + y), Align::Min, web::cut(p, text, w::font(size), color, end - 2.0 - left), color);
    };
    line(18.5, &item.name, 16.0, 1.0);
    line(40.5, tags, 12.0, 0.8);
    let day = release_day(item);
    if !day.is_empty() {
        let words = if item.coming_soon { t!("Available: {date}|store", date = day) } else { t!("Released: {date}|store", date = day) };
        line(71.5, &words, 12.0, 0.5);
    }
    resp
}

/// The tag over the price of a game that can be bought before it is out, 18
/// high with its lower right corner at `corner`. Returns its left edge.
fn prepurchase(ui: &Ui, corner: Pos2) -> f32 {
    let green = hex(0xb5df20);
    let text = ui.painter().layout_no_wrap(t!("Pre-Purchase").to_uppercase(), w::font(10.0), green);
    let tag = Rect::from_min_max(pos2((corner.x - text.size().x - 22.0).round(), corner.y - 18.0), corner);
    ui.painter().rect_filled(tag, web::SQUARE, hex(0x2c3c49));
    glyphs::paint(ui, Rect::from_min_size(tag.min + vec2(4.0, 4.0), Vec2::splat(10.0)), glyphs::CLOCK, green);
    s::galley(ui.painter(), pos2(tag.left() + 17.0, tag.center().y), Align::Min, text, green);
    tag.left()
}

/// The arrows beside `row` and the dots at the height `y`. Returns the page to show.
fn turn(ui: &Ui, id: &str, row: Rect, y: f32, pages: usize, page: usize) -> Option<usize> {
    if pages < 2 {
        return None;
    }
    let mut to = web::dots(ui, ("dots", id), pos2(row.center().x, y), pages, page);
    for forward in [false, true] {
        let x = if forward { row.right() + 27.5 } else { row.left() - 27.5 };
        if web::arrow(ui, ("arrow", id), pos2(x, row.center().y), forward) {
            to = Some(if forward { (page + 1) % pages } else { (page + pages - 1) % pages });
        }
    }
    to
}

/// The pattern of a sale under the whole page and its picture under the bar.
/// They are loaded while Aurora runs: none of them is part of it.
pub(super) fn sale_ground(ui: &Ui, art: &SaleArt) {
    let page = ui.available_rect_before_wrap().with_max_y(ui.clip_rect().bottom());
    if let Some(pattern) = &art.pattern {
        w::tiled(ui, page, pattern, true);
    }
    // At its own size and cut after 600 points; in a narrow window it shrinks.
    let top = pos2(page.left(), page.top() + bar::HEIGHT);
    if page.width() > 1200.0 {
        w::tiled(ui, Rect::from_min_size(top, vec2(page.width(), 600.0)), &art.banner, false);
    } else {
        w::paint_cover(ui, Rect::from_min_size(top, vec2(page.width(), page.width() / 2.0)), &art.banner, web::SQUARE);
    }
}

/// The ground of the bar during a sale: dark glass over the picture below it,
/// turned upside down and out of focus. Its lower middle is the clearest part.
pub(super) fn sale_bar(ui: &Ui, bar: Rect, art: &SaleArt) {
    let p = ui.painter();
    if let Some(size) = w::own_size(ui, &art.banner).map(|t| t.size)
        && let Some(soft) = w::blurred_texture(ui, &art.banner, size / 2.0)
    {
        let u = |x: f32| (x - bar.center().x) / size.x + 0.5;
        p.add(egui::Shape::image(soft.id, bar, Rect::from_min_max(pos2(u(bar.left()), bar.height() / size.y), pos2(u(bar.right()), 0.0)), Color32::WHITE));
    }
    let reach = vec2(1.09 * bar.width(), 66.0);
    p.add(s::shaded(bar, 32, 46, 0.0, |at| glass(((at - bar.center_bottom()) / reach).length())));
    for (y, alpha) in [48, 35, 16, 3].into_iter().enumerate() {
        p.hline(bar.x_range(), bar.bottom() + y as f32 + 0.5, Stroke::new(1.0, Color32::from_black_alpha(alpha)));
    }
}

/// The color of that glass, 0 at its clearest point and 1 where it ends.
fn glass(at: f32) -> Color32 {
    let stops = [(0.0, 51), (0.05, 133), (0.2, 217), (0.6, 255)].map(|(at, alpha)| (at, rgba(24, 37, 53, alpha)));
    let end = (1.0, hex(0x192330));
    let next = stops.iter().position(|s| s.0 > at).unwrap_or(stops.len());
    let (from, to) = (stops[next.max(1) - 1], stops.get(next).copied().unwrap_or(end));
    w::mix(from.1, to.1, ((at - from.0) / (to.0 - from.0)).clamp(0.0, 1.0))
}

/// The page while the first answer is on its way.
fn waiting(ui: &mut Ui, sale: bool) {
    w::centered(ui, FRONT, 50.0, |ui| {
        ui.add_space(if sale { 0.0 } else { 60.0 });
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
        let wide = ((row.width() - 32.0) / 3.0).floor();
        for i in 0..3 {
            let rect = Rect::from_min_size(row.min + vec2(i as f32 * (wide + 16.0), 0.0), vec2(wide, row.height()));
            ui.painter().rect_filled(rect, web::SQUARE, hex(0x16283a));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready<T>(value: T) -> Option<Shared<T>> {
        Some(loaded(value))
    }

    /// The front page with three games on sale, all fine to show.
    fn page(sale: Option<SaleArt>) -> Bench {
        let mut bench = Bench::new();
        let game = |id: AppId| Item { app_id: id, name: format!("Game {id}"), header: String::new(), large: None, small: None, tall: None, price: Default::default(), windows: true };
        let games: Vec<Item> = (1..=3).map(game).collect();
        bench.store.ratings.lock().unwrap().extend((1..=3).map(|id| (id, Vec::new())));
        bench.store.front = ready(Arc::new((games.clone(), vec![Section { id: "specials".into(), title: "Specials".into(), items: games }])));
        bench.store.steam.home.page = ready(Arc::new(FrontPage { art: sale, tabs: Vec::new() }));
        bench
    }

    /// Where the first tall picture stands, and every text of the page.
    fn drawn(sale: Option<SaleArt>) -> (Rect, Vec<String>) {
        let mut bench = page(sale);
        bench.frame(|store, ui, t, ctx| _ = store.steam_page(ui, t, ctx));
        let (rects, texts) = bench.frame(|store, ui, t, ctx| _ = store.steam_page(ui, t, ctx));
        let tall = rects.iter().find(|r| r.0.size() == vec2(373.0, TALL)).expect("a tall picture").0;
        (tall, texts.into_iter().map(|t| t.1).collect())
    }

    #[test]
    fn the_games_begin_lower_and_without_a_heading_during_a_sale() {
        let heading = t!("Featured & Recommended");
        let (tall, texts) = drawn(None);
        // The bar, 12 and the heading.
        assert_eq!(tall.min, pos2(50.0, 106.0));
        assert!(texts.iter().any(|t| t == heading), "{texts:?}");
        let (tall, texts) = drawn(Some(art()));
        // The bar, 450 of the picture and 15: at 603 in the client, whose page begins at 92.
        assert_eq!(tall.min, pos2(50.0, 511.0));
        assert!(!texts.iter().any(|t| t == heading), "{texts:?}");
    }

    #[test]
    fn a_sale_whose_picture_is_gone_leaves_no_hole() {
        // Nothing is loaded in a test: after a few attempts the picture counts as
        // missing, in all tests. So it is not the one of the others.
        let mut bench = page(Some(SaleArt { banner: "https://a.steamstatic.com/gone.webp".into(), pattern: None }));
        for _ in 0..60 {
            bench.frame(|store, ui, t, ctx| _ = store.steam_page(ui, t, ctx));
        }
        assert!(bench.store.sale().is_none());
    }

    #[test]
    fn the_page_is_asked_for_once_and_on_the_front_page_only() {
        let mut bench = Bench::new();
        bench.store.view = View::Cart;
        assert!(bench.store.sale().is_none() && bench.store.steam.home.page.is_none());
        bench.store.view = View::Home;
        assert!(bench.store.sale().is_none());
        let asked = bench.store.steam.home.page.clone().expect("a question");
        bench.store.sale();
        assert!(Arc::ptr_eq(&asked, bench.store.steam.home.page.as_ref().unwrap()));
        // Again for another country.
        bench.store.sync_locale_to("fr".into());
        assert!(bench.store.steam.home.page.is_none());
    }

    #[test]
    fn an_old_page_is_asked_for_again_and_stays_until_the_new_one_is_there() {
        let mut bench = page(Some(art()));
        bench.store.steam.home.tab = Some("free");
        bench.store.steam.home.lists.insert(SELLERS, loaded(Arc::from([])));
        bench.store.steam_renew();
        assert!(bench.store.steam.home.next.is_none(), "it is new");
        bench.store.front_asked = unix_now() - OLD;
        bench.store.steam_renew();
        let asked = bench.store.steam.home.next.clone().expect("a question");
        bench.store.front_asked = unix_now() - OLD;
        bench.store.steam_renew();
        assert!(Arc::ptr_eq(&asked, bench.store.steam.home.next.as_ref().unwrap()), "one at a time");
        assert!(bench.store.sale().is_some() && bench.store.front_data().is_some());
        // It failed: another attempt a minute later.
        *asked.lock().unwrap() = Load::Failed("no".into());
        bench.store.steam_renew();
        assert!(bench.store.steam.home.next.is_none() && bench.store.sale().is_some());
        assert!((AGAIN - 1..=AGAIN).contains(&(bench.store.front_asked + OLD - unix_now())));
        // The sale is over.
        let game = QueryItem { app_id: 7, ..Default::default() };
        bench.store.steam.home.next = ready((Arc::new((Vec::new(), Vec::new())), Arc::default(), "free", Arc::from([game])));
        bench.store.steam_renew();
        assert!(bench.store.sale().is_none() && bench.store.steam.home.next.is_none());
        assert!(bench.store.front_data().unwrap().unwrap().0.is_empty());
        assert!(bench.store.steam.home.lists.keys().eq([&"free"]), "the prices of the others are old");
        // Lists that another page asked for long before the first visit.
        bench.store.steam.home.page = None;
        bench.store.front_asked = 0;
        bench.store.steam_renew();
        assert!(bench.store.front_data().is_none() && bench.store.steam.home.next.is_none());
    }

    fn art() -> SaleArt {
        SaleArt { banner: "https://a.steamstatic.com/banner.webp".into(), pattern: None }
    }

    /// Twelve games under each tab, all fine to show. Game 3 is free.
    fn tabbed(sale: Option<SaleArt>) -> Bench {
        let mut bench = page(sale);
        bench.store.tags = ready([(1, "Action".to_owned()), (2, "RPG".to_owned())].into());
        bench.store.tags_asked = Some(std::time::Instant::now());
        for (n, tab) in TABS.into_iter().enumerate() {
            let game = |i: u32| QueryItem { app_id: n as u32 * 100 + i, name: format!("{tab} {i}"), tags: vec![1, 2], is_free: i == 3, released: 1_700_000_000, price: store::Price { final_: Some(999), ..Default::default() }, ..Default::default() };
            let games: Arc<[QueryItem]> = (1..=12).map(game).collect();
            bench.store.ratings.lock().unwrap().extend(games.iter().map(|g| (g.app_id, Vec::new())));
            bench.store.steam.home.lists.insert(tab, ready(games).unwrap());
        }
        bench
    }

    fn tabs(store: &mut Store, ui: &mut Ui, _: &Theme, _: &mut Ctx) {
        store.tabs(ui, &Default::default(), true);
    }

    fn names(texts: &[(Rect, String)], tab: &str) -> Vec<String> {
        texts.iter().filter_map(|t| t.1.strip_prefix(tab)).map(|n| n.trim().to_owned()).collect()
    }

    #[test]
    fn the_lists_have_the_places_and_colors_of_steams_page() {
        for (sale, paint) in [(None, PLAIN), (Some(art()), SALE)] {
            let mut bench = tabbed(sale);
            bench.frame(tabs);
            let (rects, texts) = bench.frame(tabs);
            // Ten rows 796 x 87, one every 97, under the names and the boxes to tick.
            let rows: Vec<&(Rect, Color32)> = rects.iter().filter(|r| r.0.size() == vec2(796.0, ROW)).collect();
            assert_eq!(rows.len(), ROWS);
            assert_eq!((rows[0].0.min, rows[1].0.min), (pos2(50.0, 92.0), pos2(50.0, 189.0)));
            assert_eq!((rows[0].1, rows[1].1), (paint.lit, paint.row));
            // The first game stands beside them, with its name, its reviews and one row of tags.
            let beside = rects.iter().find(|r| r.0.min == pos2(856.0, 92.0)).expect("the box").0;
            assert_eq!(beside.size(), vec2(346.0, 10.0 + 116.0 + 4.0 * 183.0 + 30.0 + 10.0));
            assert_eq!(rects.iter().filter(|r| r.0.size() == vec2(326.0, 183.0)).count(), 4);
            let has = |text: &str| texts.iter().any(|t| t.1 == text);
            assert!(has("Action, RPG") && has("Released: 14 Nov 2023") && has("No user reviews") && has("Global Top Sellers"), "{texts:?}");
            // The price ends 7 before the corner of its row.
            let price = rects.iter().find(|r| r.1 == Color32::BLACK && r.0.height() == 28.0).expect("a price").0;
            assert_eq!(price.max, pos2(839.0, 172.0));
        }
    }

    #[test]
    fn a_tab_opens_its_list_and_a_row_its_game() {
        let mut bench = tabbed(None);
        let texts = bench.frame(tabs).1;
        assert_eq!(names(&texts, SELLERS).len(), 11, "ten rows and the box");
        let at = texts.iter().find(|t| t.1 == "Trending Free").expect("the tab").0.center();
        let (rects, texts) = bench.click(at, tabs);
        assert_eq!((names(&texts, SELLERS).len(), names(&texts, "free").len()), (0, 11));
        // Without the boxes to tick the rows begin 17 higher.
        assert_eq!(rects.iter().find(|r| r.0.size() == vec2(796.0, ROW)).unwrap().0.top(), 75.0);
        bench.click(pos2(500.0, 200.0), tabs);
        assert!(bench.store.view == View::App(302));
        // The way to more of it.
        bench.store.view = View::Home;
        let at = texts.iter().find(|t| t.1 == "Demos").expect("the button").0.center();
        bench.click(at, tabs);
        assert!(bench.store.view == View::Browse && bench.store.filters.demos && !bench.store.filters.games);
    }

    #[test]
    fn a_game_comes_beside_the_list_after_a_moment_and_then_at_once() {
        let mut bench = tabbed(None);
        bench.frame(tabs);
        let point = |bench: &mut Bench, y: f32, after: f64| {
            bench.events = vec![egui::Event::PointerMoved(pos2(500.0, y))];
            // A frame of the bench lasts a second.
            bench.time -= 1.0 - after;
            bench.frame(tabs);
            bench.store.steam.home.picked
        };
        assert_eq!(point(&mut bench, 200.0, 0.01), None);
        // Over to the next one: the time begins again.
        for (y, after) in [(200.0, 0.1), (300.0, 0.05), (300.0, 0.1), (300.0, 0.09)] {
            assert_eq!(point(&mut bench, y, after), None);
        }
        assert!(bench.store.details.keys().eq([&101]), "only the first game was asked for");
        assert_eq!(point(&mut bench, 300.0, 0.1), Some(103));
        point(&mut bench, 300.0, 0.01);
        // One that was there before needs no rest.
        point(&mut bench, 100.0, 0.01);
        assert_eq!(point(&mut bench, 100.0, 0.01), Some(101));
        assert_eq!(bench.store.details.len(), 2);
    }

    #[test]
    fn a_game_that_can_be_bought_before_it_is_out_has_the_tag() {
        let mut bench = tabbed(None);
        let price = |cents| store::Price { final_: Some(cents), ..Default::default() };
        let game = |id: u32, coming_soon, cents| QueryItem { app_id: id, name: format!("Game {id}"), coming_soon, price: price(cents), ..Default::default() };
        // Coming with a price, coming for free, out.
        bench.store.steam.home.lists.insert(SELLERS, loaded(Arc::from([game(101, true, 6999), game(102, true, 0), game(103, false, 6999)])));
        let (rects, texts) = bench.frame(tabs);
        assert_eq!(texts.iter().filter(|t| t.1 == "PRE-PURCHASE").count(), 1);
        // 2 over the price, whose lower right corner is 7 from that of the row.
        let tag = rects.iter().find(|r| r.1 == hex(0x2c3c49)).expect("the tag").0;
        assert_eq!((tag.max, tag.height()), (pos2(839.0, 142.0), 18.0));
    }

    #[test]
    fn a_tab_without_games_says_why() {
        let mut bench = tabbed(None);
        bench.store.steam.home.tab = Some("free");
        // All of them are in the library.
        bench.store.owned.extend(301..=312);
        let texts = bench.frame(tabs).1;
        let has = |texts: &[(Rect, String)], text: &str| texts.iter().any(|t| t.1 == text);
        assert!(has(&texts, "No games here") && !has(&texts, "Try again"), "{texts:?}");
        // Steam's page could not be read: no other answer has this list.
        bench.store.steam.home.page = Some(Arc::new(Mutex::new(Load::Failed("busy".into()))));
        bench.store.steam.home.lists.insert("free", loaded(Arc::from([])));
        let texts = bench.frame(tabs).1;
        assert!(has(&texts, "The store didn't load (busy)"), "{texts:?}");
        let at = |text: &str| texts.iter().find(|t| t.1 == text).expect("a button").0.center();
        assert!(at("Free to Play").y > at("Try again").y + 30.0, "the ways to more of it stand below");
        bench.click(at("Try again"), tabs);
        assert!(bench.store.steam.home.page.as_ref().is_some_and(|p| lists::snapshot(p).is_none()), "asked for again");
        assert!(bench.store.steam.home.lists.is_empty());
    }

    #[test]
    fn the_trailer_runs_while_the_box_beside_the_list_is_looked_at() {
        if !video::supported() {
            return;
        }
        let mut bench = tabbed(None);
        // Its address is asked for when it is about to run. Under the lists, then in the box.
        for (at, runs) in [(pos2(500.0, 1200.0), false), (pos2(1000.0, 600.0), true)] {
            bench.events = vec![egui::Event::PointerMoved(at)];
            for _ in 0..3 {
                bench.frame(tabs);
            }
            assert_eq!(bench.store.browse.contains_key(&101), runs);
        }
    }

    #[test]
    fn the_keyboard_shows_a_game_beside_the_list_too() {
        let mut bench = tabbed(None);
        // Four tabs, two boxes to tick, then the second game.
        for _ in 0..8 {
            bench.events = vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
            bench.frame(tabs);
        }
        bench.frame(tabs);
        assert_eq!(bench.store.steam.home.picked, Some(102));
    }

    #[test]
    fn the_keyboard_reaches_every_game_of_a_list_in_a_low_window() {
        // 658 points as in a window of 1280 x 800, with a page above the lists.
        let mut bench = tabbed(None);
        let page = |store: &mut Store, ui: &mut Ui, _: &Theme, _: &mut Ctx| {
            egui::ScrollArea::vertical().max_height(658.0).show(ui, |ui| {
                web::spot(ui, "above", Rect::from_min_size(ui.cursor().min, vec2(100.0, 20.0)), "above");
                ui.add_space(2000.0);
                store.tabs(ui, &Default::default(), true);
            });
        };
        let mut seen = Vec::new();
        for _ in 0..17 {
            bench.events = vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
            bench.frame(page);
            // The page moves to what has the focus.
            for _ in 0..3 {
                bench.frame(page);
            }
            seen.extend(bench.store.steam.home.picked);
        }
        seen.dedup();
        // The one above, four tabs and two boxes to tick, then ten games. The first shows from the start.
        assert_eq!(seen, (102..=110).collect::<Vec<_>>());
    }

    #[test]
    fn a_list_leaves_out_what_the_account_has_and_hides() {
        let mut bench = tabbed(None);
        bench.store.owned.insert(101);
        bench.store.ratings.lock().unwrap().insert(102, vec![3]);
        let texts = bench.frame(tabs).1;
        assert_eq!(names(&texts, SELLERS)[..3], ["3", "4", "5"]);
        let mark = |texts: &[(Rect, String)], label: &str| texts.iter().find(|t| t.1 == label).expect("a box to tick").0.center();
        let texts = bench.click(mark(&texts, "Include free to play items"), tabs).1;
        assert!(!names(&texts, SELLERS).contains(&"3".to_owned()));
        let texts = bench.click(mark(&texts, "Include items in my library"), tabs).1;
        assert!(names(&texts, SELLERS).contains(&"1".to_owned()));
        // Nobody is signed in: there is no library to include.
        let texts = bench.frame(|store, ui, _, _| store.tabs(ui, &Default::default(), false)).1;
        assert!(!texts.iter().any(|t| t.1 == "Include items in my library"));
    }

    #[test]
    fn without_steams_page_the_tabs_have_the_lists_of_the_store() {
        let mut bench = page(None);
        let Some(Ok(front)) = bench.store.front_data() else { unreachable!() };
        let mut front = StoreFront::clone(&front);
        front.1[0].id = SELLERS.into();
        assert_eq!(tab_ids(&FrontPage::default(), &front, SELLERS), [1, 2, 3]);
        assert!(tab_ids(&FrontPage::default(), &front, "free").is_empty());
        let steam = FrontPage { art: None, tabs: vec![(SELLERS, vec![9, 8])] };
        assert_eq!(tab_ids(&steam, &front, SELLERS), [9, 8]);
        // It is asked for only when the tab is near the window.
        bench.frame(|store, ui, _, _| {
            ui.add_space(5000.0);
            store.tabs(ui, &front, false);
        });
        assert!(bench.store.steam.home.lists.is_empty());
        bench.frame(|store, ui, _, _| store.tabs(ui, &front, false));
        assert!(bench.store.steam.home.lists.contains_key(SELLERS));
    }

    #[test]
    fn the_glass_of_the_bar_gets_darker_from_its_lower_middle() {
        assert_eq!([0.0, 0.05, 0.2, 0.6, 1.0, 3.0].map(|at| glass(at).a()), [51, 133, 217, 255, 255, 255]);
        assert_eq!(glass(1.0), hex(0x192330));
    }

    #[test]
    fn a_list_of_one_page_has_no_arrows_and_no_dots() {
        let row = Rect::from_min_size(pos2(50.0, 100.0), vec2(FRONT, 209.0));
        let one = web::painted(|ui| assert_eq!(turn(ui, "one", row, 340.0, 1, 0), None));
        assert!(one.iter().all(|f| f.1 == Color32::TRANSPARENT));
        let dots = web::painted(|ui| assert_eq!(turn(ui, "three", row, 340.0, 3, 1), None));
        let dots: Vec<Rect> = dots.iter().filter(|f| f.0.size() == vec2(15.0, 8.0)).map(|f| f.0).collect();
        assert_eq!(dots.len(), 3);
        // Whole points: at most a half beside the middle.
        assert!((dots[1].center() - pos2(row.center().x, 340.0)).length() <= 0.5);
    }
}
