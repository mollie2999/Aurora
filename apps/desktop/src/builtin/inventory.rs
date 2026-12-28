//! Steam inventory, native: your own over the Steam connection
//! (Econ.GetInventoryItemsWithDescriptions), other people's from Steam's website.
//! Open with `ctx.navigate("inventory", Some("<steamid>"))` or
//! `"<steamid>/<appid>"` to jump to one game.

use client::{Command, Event, market::{INVENTORY_BUSY, INVENTORY_SIGN_IN, PRICES_BUSY}};
use egui::{Align, Align2, Color32, CornerRadius, Layout, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};
use extensions::{Ctx, Extension, Manifest, PageSpec};
use i18n::t;
use model::{AppId, InventoryItem, Relationship, SteamId, art};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use ui::{Theme, icons, widgets as w};

#[path = "inventory_market.rs"]
mod market;
#[path = "inventory_trade.rs"]
mod trade;
#[path = "../steam/inventory.rs"]
mod steam;

/// How long to ask for no price after Steam has refused one: the message says a minute.
const PRICE_PAUSE: Duration = Duration::from_secs(60);

/// Games with community inventories: (app, context, name). 753/6 is Steam's
/// own inventory (trading cards, backgrounds, emoticons, boosters).
const KNOWN: &[(AppId, u64, &str)] = &[
    (753, 6, "Steam"),
    (730, 2, "Counter-Strike 2"),
    (570, 2, "Dota 2"),
    (440, 2, "Team Fortress 2"),
    (252490, 2, "Rust"),
    (578080, 2, "PUBG: BATTLEGROUNDS"),
    (218620, 2, "PAYDAY 2"),
    (304930, 2, "Unturned"),
    (232090, 2, "Killing Floor 2"),
    (322330, 1, "Don't Starve Together"),
    (2923300, 2, "Banana"),
];

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Sort {
    #[default]
    Newest,
    Name,
    Kind,
    Price,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum View {
    #[default]
    Items,
    Listings,
}

#[derive(Default)]
pub struct Inventory {
    owner: Option<SteamId>,
    app: Option<(AppId, u64)>,
    selected: Option<u64>,
    search: String,
    tradable_only: bool,
    marketable_only: bool,
    sort: Sort,
    /// Inventories that Steam has not answered yet.
    requested: HashSet<(SteamId, AppId, u64)>,
    games_requested: HashSet<SteamId>,
    apps_requested: HashSet<SteamId>,
    /// Game asked for by a link, resolved once the list of games is known.
    want_app: Option<AppId>,
    view: View,
    /// Tag filters: category -> chosen values (any value in a category,
    /// every category must match), like Steam's advanced filters.
    tags: BTreeMap<String, HashSet<String>>,
    group: bool,
    show_prices: bool,
    /// What the prices asked for below are in.
    price_currency: i32,
    /// When Steam last refused to tell a price.
    price_refused: Option<Instant>,
    /// The items that a search of the Market is looking for now.
    price_search: Vec<String>,
    price_queue: VecDeque<(AppId, String)>,
    price_asked: HashSet<(AppId, String)>,
    full_asked: HashSet<(AppId, String)>,
    next_price_at: f64,
    sell: Option<market::SellDialog>,
    /// The trade offer being put together.
    trade: Option<trade::TradeDialog>,
    listings_requested: bool,
    /// Steam has not answered yet.
    listings_loading: bool,
}

impl Extension for Inventory {
    fn manifest(&self) -> Manifest {
        Manifest { id: "inventory", name: "Inventory", author: "Aurora", description: "Steam inventory", core: true, ..Manifest::DEFAULT }
    }

    fn pages(&self) -> Vec<PageSpec> {
        vec![PageSpec::new("inventory", "Inventory", icons::BACKPACK).hidden().order(960)]
    }

    fn on_navigate(&mut self, _page: &str, arg: Option<&str>) {
        if arg == Some("listings") {
            self.owner = None;
            self.view = View::Listings;
            return;
        }
        let mut parts = arg.unwrap_or_default().split('/');
        let owner = parts.next().and_then(|s| s.parse().ok());
        let app = parts.next().and_then(|s| s.parse::<AppId>().ok());
        if owner != self.owner {
            self.owner = owner;
            self.app = None;
            self.selected = None;
            self.search.clear();
            self.tags.clear();
            self.view = View::Items;
        }
        if let Some(app) = app {
            self.want_app = Some(app);
            self.app = None;
            self.selected = None;
        }
    }

    fn page(&mut self, _page: &str, ui: &mut Ui, ctx: &mut Ctx) {
        let (t, state) = (ctx.theme.clone(), ctx.state);
        if ui::steam(&t) {
            crate::steam::web_style::ground(ui);
        }
        let currency = ctx.state.wallet_currency();
        if std::mem::replace(&mut self.price_currency, currency) != currency {
            // The prices are gone with the currency before, and so is a sale at one of them.
            self.price_search.clear();
            self.price_queue.clear();
            self.price_asked.clear();
            self.full_asked.clear();
            self.sell = None;
        }
        let owner = self.owner.filter(|o| *o != 0).unwrap_or(ctx.state.steam_id);
        let mine = owner == ctx.state.steam_id;
        if owner == 0 {
            w::empty(ui, &t, icons::BACKPACK, t!("Sign in to see your inventory"), "");
            return;
        }
        if !mine && self.games_requested.insert(owner) {
            ctx.send(Command::LoadPlayerGames { steam_id: owner, language: i18n::language().steam_name().to_string() });
        }

        if self.apps_requested.insert(owner) {
            ctx.send(Command::LoadInventoryApps { steam_id: owner });
        }
        // One tab per inventory section, from Steam's own list of games with
        // items. Only if that list can't be read, probe well-known games.
        let listed = state.inventory_apps.get(&owner);
        if !mine && matches!(listed, Some(Err(why)) if why == "private") {
            // Every game would get the same answer.
            egui::Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                self.header(ui, &t, ctx, owner, mine, &[]);
                private(ui, &t);
            });
            return;
        }
        let fallback = matches!(listed, Some(Err(_)));
        let tabs: Vec<(AppId, u64, String, Option<u32>)> = match listed {
            None => {
                egui::Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                    self.header(ui, &t, ctx, owner, mine, &[]);
                    skeleton_grid(ui, &t);
                });
                return;
            }
            Some(Ok(apps)) => apps
                .iter()
                .flat_map(|a| {
                    let sections: Vec<_> = a.contexts.iter().filter(|c| c.2 > 0).collect();
                    let sections = if sections.is_empty() { a.contexts.iter().take(1).collect() } else { sections };
                    let multi = sections.len() > 1;
                    sections.into_iter().map(move |c| {
                        let title = if multi && !c.1.is_empty() { format!("{} · {}", a.name, c.1) } else { a.name.clone() };
                        (a.app_id, c.0, title, Some(c.2))
                    })
                })
                .collect(),
            Some(Err(_)) => KNOWN
                .iter()
                .filter(|(app, _, _)| {
                    *app == 753
                        || if mine {
                            ctx.state.apps.as_ref().is_none_or(|a| a.contains_key(app))
                        } else {
                            match ctx.state.player_games.get(&owner) {
                                Some(Ok(g)) => g.iter().any(|g| g.app_id == *app),
                                _ => true,
                            }
                        }
                })
                .map(|(app, cx, name)| (*app, *cx, ctx.state.app_name(*app).map(String::from).unwrap_or_else(|| name.to_string()), None))
                .collect(),
        };
        // The next one to probe. Some answers hold for all that are left.
        let given_up = |why: &str| matches!(why, "private" | INVENTORY_BUSY | INVENTORY_SIGN_IN);
        let probe = if fallback && !tabs.iter().any(|(a, c, _, _)| state.inventories.get(&(owner, *a, *c)).and_then(|i| i.error.as_deref()).is_some_and(given_up)) {
            tabs.iter().map(|(a, c, _, _)| (owner, *a, *c)).find(|key| !state.inventories.contains_key(key))
        } else {
            None
        };
        // A game asked for by link, then the biggest inventory first.
        if let Some(want) = self.want_app.take() {
            if let Some(tab) = tabs.iter().find(|x| x.0 == want) {
                self.app = Some((tab.0, tab.1));
            } else {
                self.app = Some((want, KNOWN.iter().find(|k| k.0 == want).map(|k| k.1).unwrap_or(2)));
            }
        }
        if self.app.is_none() {
            if !fallback {
                self.app = tabs.first().map(|x| (x.0, x.1));
            } else if probe.is_none() {
                let best = tabs.iter().filter_map(|(a, c, _, _)| state.inventories.get(&(owner, *a, *c)).map(|i| (*a, *c, i.items.len()))).filter(|x| x.2 > 0).max_by_key(|x| x.2);
                self.app = Some(best.map(|b| (b.0, b.1)).unwrap_or((753, 6)));
            }
        }
        if tabs.is_empty() && !fallback {
            egui::Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                self.header(ui, &t, ctx, owner, mine, &tabs);
                w::empty(ui, &t, icons::BACKPACK, t!("No items here"), t!("This inventory is empty."));
            });
            return;
        }
        let (app, cx) = self.app.unwrap_or((753, 6));
        if !state.inventories.contains_key(&(owner, app, cx)) {
            self.load(ctx, (owner, app, cx));
        }
        // One after the other: Steam's website soon refuses who asks for much.
        if let Some(key) = probe
            && !self.requested.iter().any(|open| open.0 == owner)
        {
            self.load(ctx, key);
        }

        egui::Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
            self.header(ui, &t, ctx, owner, mine, &tabs);
            // Game tabs with counts.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for (a, c, title, listed) in &tabs {
                    let inv = state.inventories.get(&(owner, *a, *c));
                    let count = match (listed, inv) {
                        (Some(n), _) => n.to_string(),
                        (None, Some(i)) if i.error.is_some() => "—".to_string(),
                        (None, Some(i)) => i.total.to_string(),
                        (None, None) if probe.is_none() => "—".to_string(),
                        (None, None) => "…".to_string(),
                    };
                    // Steam's own icon for the game, else its header art.
                    let icon = match ctx.state.inventory_apps.get(&owner) {
                        Some(Ok(list)) => list.iter().find(|x| x.app_id == *a).and_then(|x| x.icon.clone()),
                        _ => None,
                    }
                    .unwrap_or_else(|| art::header(*a));
                    if w::image_chip(ui, &t, Some(&icon), &format!("{title}  {count}"), self.view == View::Items && (*a, *c) == (app, cx)).clicked() {
                        if (*a, *c) != (app, cx) {
                            self.tags.clear();
                        }
                        self.app = Some((*a, *c));
                        self.selected = None;
                        self.view = View::Items;
                    }
                }
                if mine {
                    let n = match &ctx.state.my_listings {
                        Some(Ok(l)) => format!("  {}", l.listings.len() + l.buy_orders.len()),
                        _ => String::new(),
                    };
                    if w::chip(ui, &t, &format!("{}  {}{n}", icons::STOREFRONT, t!("My listings")), self.view == View::Listings).clicked() {
                        self.view = View::Listings;
                        self.load_listings(ctx);
                    }
                }
            });
            if mine && !self.listings_requested {
                self.listings_requested = true;
                self.load_listings(ctx);
            }
            if self.view == View::Listings {
                ui.add_space(12.0);
                self.listings_page(ui, &t, ctx);
                return;
            }
            ui.add_space(18.0);

            let Some(inv) = state.inventories.get(&(owner, app, cx)) else {
                skeleton_grid(ui, &t);
                return;
            };
            let loading = self.requested.contains(&(owner, app, cx));
            if let Some(err) = &inv.error {
                if inv.items.is_empty() && err == "private" {
                    private(ui, &t);
                    return;
                }
                let again = if inv.items.is_empty() {
                    failed(ui, &t, t!("Couldn't load this inventory"), err, loading)
                } else {
                    incomplete(ui, &t, &t!("Only {n} of {all} items were loaded", n = inv.items.len(), all = inv.total), err, loading)
                };
                if again {
                    self.load(ctx, (owner, app, cx));
                }
                if inv.items.is_empty() {
                    return;
                }
            } else if inv.items.is_empty() {
                w::empty(ui, &t, icons::BACKPACK, t!("No items here"), t!("Items from this game will show up here."));
                return;
            }

            // Toolbar in its own panel (apart from the game buttons above):
            // search | quick filters | tags and prices | sort.
            let divider = |ui: &mut Ui| {
                let (r, _) = ui.allocate_exact_size(vec2(1.0, 22.0), Sense::hover());
                ui.painter().vline(r.center().x, r.y_range(), egui::Stroke::new(1.0, t.surface_hover));
            };
            egui::Frame::new().fill(t.surface).corner_radius(t.corner()).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                w::search(ui, &t, &mut self.search, &t!("Search items"), 240.0);
                divider(ui);
                w::toggle_chip(ui, &t, t!("Tradable"), &mut self.tradable_only);
                w::toggle_chip(ui, &t, t!("Marketable"), &mut self.marketable_only);
                w::toggle_chip(ui, &t, t!("Group duplicates"), &mut self.group);
                divider(ui);
                let active: usize = self.tags.values().map(|v| v.len()).sum();
                let label = if active > 0 { format!("{}  {} ({active})", icons::FUNNEL, t!("Filters")) } else { format!("{}  {}", icons::FUNNEL, t!("Filters")) };
                let r = w::chip(ui, &t, &label, active > 0).on_hover_text(t!("Filter by this game's own item tags"));
                egui::Popup::from_toggle_button_response(&r)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .width(520.0)
                    .show(|ui| self.tag_filters(ui, &t, &inv.items));
                if w::chip(ui, &t, &format!("{}  {}", icons::COINS, t!("Show prices")), self.show_prices).on_hover_text(t!("Look up each item's market price (a few per second, so Steam doesn't block it)")).clicked() {
                    self.show_prices = !self.show_prices;
                }
                divider(ui);
                ui.label(w::text(t!("Sort"), 13.0, t.text_faint));
                let choose = if ui::steam(&t) { steam::choose } else { w::segmented };
                choose(ui, &t, &mut self.sort, &[(Sort::Newest, &t!("Newest")), (Sort::Name, &t!("Name")), (Sort::Kind, &t!("Type")), (Sort::Price, &t!("Price"))]);
            });
            });
            if self.sort == Sort::Price {
                self.show_prices = true;
            }
            ui.add_space(16.0);

            let q = self.search.trim().to_lowercase();
            let prices = &ctx.state.market_prices;
            let price_of = |i: &InventoryItem| -> Option<u64> {
                match prices.get(&(app, i.market_hash_name.clone())) {
                    Some(Ok(p)) => p.lowest_sell.or_else(|| p.lowest.as_deref().and_then(model::parse_money)),
                    _ => None,
                }
            };
            let filtered: Vec<&InventoryItem> = inv
                .items
                .iter()
                .filter(|i| !self.tradable_only || i.tradable)
                .filter(|i| !self.marketable_only || i.marketable)
                .filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q) || i.kind.to_lowercase().contains(&q))
                .filter(|i| self.tags.iter().all(|(cat, vals)| vals.is_empty() || i.tags.iter().any(|(c, v, _)| c == cat && vals.contains(v))))
                .collect();
            // Optionally stack identical items into one tile with a count.
            let mut items: Vec<(&InventoryItem, u64)> = Vec::new();
            if self.group {
                let mut index: std::collections::HashMap<(u64, &str), usize> = Default::default();
                for i in filtered {
                    match index.get(&(i.class_id, i.name.as_str())) {
                        Some(&k) => items[k].1 += i.amount,
                        None => {
                            index.insert((i.class_id, i.name.as_str()), items.len());
                            items.push((i, i.amount));
                        }
                    }
                }
            } else {
                items = filtered.into_iter().map(|i| (i, i.amount)).collect();
            }
            match self.sort {
                Sort::Newest => {}
                Sort::Name => items.sort_by(|a, b| model::cmp_ignore_case(&a.0.name, &b.0.name)),
                Sort::Kind => items.sort_by(|a, b| a.0.kind.cmp(&b.0.kind).then_with(|| a.0.name.cmp(&b.0.name))),
                Sort::Price => items.sort_by_key(|(i, n)| std::cmp::Reverse(price_of(i).map(|p| p * n))),
            }
            if self.selected.is_none_or(|s| !items.iter().any(|(i, _)| i.asset_id == s)) {
                self.selected = items.first().map(|(i, _)| i.asset_id);
            }

            if self.show_prices {
                self.ask_prices(ui, ctx, app, items.iter().map(|i| i.0));
                let (mut total, mut priced, mut marketable) = (0u64, 0usize, 0usize);
                for (i, n) in &items {
                    if i.marketable {
                        marketable += 1;
                        if let Some(p) = price_of(i) {
                            total += p * n;
                            priced += 1;
                        }
                    }
                }
                ui.label(w::text(
                    t!("Estimated value: {value} (priced {done} of {all})", value = model::format_money(total as i64, currency), done = priced, all = marketable),
                    13.0,
                    t.text_dim,
                ));
                ui.add_space(6.0);
            }

            let side = 360.0_f32.min(ui.available_width() * 0.42);
            let grid_w = (ui.available_width() - side - 18.0).max(0.0);
            let height = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(grid_w, height), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(grid_w);
                    if items.is_empty() {
                        ui.label(w::text(t!("No items match your filters."), 13.5, t.text_faint));
                        return;
                    }
                    // Few, large tiles: 6 per row (5 when narrower).
                    let gap = 12.0;
                    let cols = if grid_w >= 900.0 { 6 } else if grid_w >= 520.0 { 5 } else { 3 };
                    let tile = ((grid_w - gap * (cols - 1) as f32) / cols as f32).floor();
                    let rows = items.len().div_ceil(cols);
                    egui::ScrollArea::vertical().id_salt(("inv", owner, app)).auto_shrink([false, false]).show_rows(ui, tile + gap, rows, |ui, range| {
                        for row in range {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (item, count) in items.iter().skip(row * cols).take(cols) {
                                    let price = if self.show_prices { price_of(item).map(|p| model::format_money(p as i64, currency)) } else { None };
                                    if item_tile(ui, &t, item, *count, price, tile, self.selected == Some(item.asset_id)).clicked() {
                                        self.selected = Some(item.asset_id);
                                    }
                                }
                            });
                            ui.add_space(gap - ui.spacing().item_spacing.y);
                        }
                    });
                });
                ui.add_space(18.0);
                ui.allocate_ui_with_layout(vec2(side, height), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(side);
                    if let Some((item, count)) = items.iter().find(|(i, _)| Some(i.asset_id) == self.selected) {
                        let (item, count) = ((*item).clone(), *count);
                        egui::ScrollArea::vertical().id_salt("inv-detail").auto_shrink([false, false]).show(ui, |ui| self.detail(ui, &t, ctx, &item, count, app, mine));
                    }
                });
            });
            self.sell_dialog(ui, &t, ctx);
            self.trade_dialog(ui, &t, ctx);
        });
    }

    fn on_event(&mut self, event: &Event, ctx: &mut Ctx) {
        match event {
            // What came in is gone with the account, so it has to be asked for again.
            Event::LoggedOut { .. } => *self = Self { owner: self.owner, view: self.view, ..Self::default() },
            Event::Inventory(inv) => _ = self.requested.remove(&(inv.steam_id, inv.app_id, inv.context_id)),
            Event::MyListings(_) => self.listings_loading = false,
            // It is no answer: asked for again when Steam takes questions again.
            Event::MarketPrice { app_id, hash_name, result: Err(e) } if e == PRICES_BUSY => {
                self.price_refused = Some(Instant::now());
                self.price_asked.remove(&(*app_id, hash_name.clone()));
            }
            Event::MarketPricesDone { app_id, busy } => {
                if *busy {
                    self.price_refused = Some(Instant::now());
                }
                let missed = std::mem::take(&mut self.price_search).into_iter().map(|name| (*app_id, name));
                self.price_queue.extend(missed.filter(|key| !ctx.state.market_prices.contains_key(key)));
            }
            Event::TradeOfferSent { result, .. } => self.trade_sent(ctx, result),
            Event::ItemListed { result, .. } => {
                match result {
                    Ok(true) => ctx.toast(t!("Listed. Confirm the sale in the Steam Mobile app to put it on the market.")),
                    Ok(false) => ctx.toast(t!("Your item is on the Community Market")),
                    Err(e) => ctx.toast(t!("Couldn't list the item: {error}", error = i18n::tr_dyn(e))),
                }
                // Also while an older request is open: it may have missed this item.
                self.listings_loading = false;
                self.load_listings(ctx);
            }
            Event::ListingCancelled { result, .. } => match result {
                Ok(()) => ctx.toast(t!("Listing removed. The item is back in your inventory.")),
                Err(e) => ctx.toast(t!("Couldn't remove the listing: {error}", error = i18n::tr_dyn(e))),
            },
            Event::BuyOrderCancelled { result, .. } => match result {
                Ok(()) => ctx.toast(t!("Buy order cancelled")),
                Err(e) => ctx.toast(t!("Couldn't cancel the buy order: {error}", error = i18n::tr_dyn(e))),
            },
            _ => {}
        }
    }
}

impl Inventory {
    /// Ask for an inventory, unless that has been done and Steam has not answered yet.
    fn load(&mut self, ctx: &Ctx, key: (SteamId, AppId, u64)) {
        if self.requested.insert(key) {
            let (steam_id, app_id, context_id) = key;
            ctx.send(Command::LoadInventory { steam_id, app_id, context_id, language: i18n::language().steam_name().to_string() });
        }
    }

    /// Asks for the prices of `items` that are not known: together, and one by one
    /// for what the search did not find. Steam blocks fast repeated requests.
    fn ask_prices<'a>(&mut self, ui: &Ui, ctx: &Ctx, app: AppId, items: impl Iterator<Item = &'a InventoryItem>) {
        if let Some(left) = self.price_refused.and_then(|at| PRICE_PAUSE.checked_sub(at.elapsed())) {
            ui.ctx().request_repaint_after(left);
            return;
        }
        let known = |key: &(AppId, String)| ctx.state.market_prices.get(key).is_some_and(|p| !matches!(p, Err(e) if e == PRICES_BUSY));
        // One search after the other. What is new meanwhile waits for its end.
        if self.price_search.is_empty() {
            let mut new = Vec::new();
            for i in items.filter(|i| i.marketable && !i.market_hash_name.is_empty()) {
                let key = (app, i.market_hash_name.clone());
                if !known(&key) && self.price_asked.insert(key) {
                    new.push(i.market_hash_name.clone());
                }
            }
            // A search takes up to 13 s, as long as four questions. For items of Steam
            // it is a page for each of their games.
            if app == 753 && !new.is_empty() || new.len() > 4 {
                ctx.send(Command::MarketPrices { app_id: app, names: new.clone(), currency: self.price_currency });
                self.price_search = new;
            } else {
                self.price_queue.extend(new.into_iter().map(|name| (app, name)));
            }
        }
        let now = ui.input(|i| i.time);
        if now >= self.next_price_at {
            while let Some(key) = self.price_queue.pop_front() {
                if known(&key) {
                    continue;
                }
                ctx.send(Command::MarketPrice { app_id: key.0, hash_name: key.1, currency: self.price_currency, country: ctx.state.country.clone(), full: false });
                self.next_price_at = now + 3.2;
                break;
            }
        }
        if !self.price_queue.is_empty() {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }

    fn load_listings(&mut self, ctx: &Ctx) {
        if !std::mem::replace(&mut self.listings_loading, true) {
            ctx.send(Command::LoadMyListings);
        }
    }

    /// Filters built from the tags this game puts on its items (hero, rarity,
    /// exterior, card set, ...), so every game gets its own.
    fn tag_filters(&mut self, ui: &mut Ui, t: &Theme, items: &[InventoryItem]) {
        let mut cats: BTreeMap<&str, BTreeMap<&str, (usize, Option<&str>)>> = BTreeMap::new();
        for i in items {
            for (c, v, color) in &i.tags {
                if c.is_empty() || v.is_empty() {
                    continue;
                }
                let e = cats.entry(c.as_str()).or_default().entry(v.as_str()).or_insert((0, color.as_deref()));
                e.0 += 1;
            }
        }
        egui::Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(w::text_bold(t!("Filters for this game"), 14.0, t.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !self.tags.is_empty() && ui.link(w::text(t!("Clear all"), 12.5, t.accent)).clicked() {
                        self.tags.clear();
                    }
                });
            });
            if cats.is_empty() {
                ui.label(w::text(t!("This game doesn't tag its items."), 13.0, t.text_faint));
                return;
            }
            // Categories with a single value don't filter anything.
            for (cat, values) in cats.iter().filter(|(_, v)| v.len() > 1) {
                let chosen = self.tags.get(*cat).map(|s| s.len()).unwrap_or(0);
                let title = if chosen > 0 { format!("{cat} ({chosen})") } else { cat.to_string() };
                egui::CollapsingHeader::new(w::text_semibold(title, 13.0, t.text_dim)).id_salt(("tagcat", *cat)).default_open(values.len() <= 12).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        let mut list: Vec<_> = values.iter().collect();
                        list.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(b.0)));
                        for (value, (n, color)) in list {
                            let on = self.tags.get(*cat).is_some_and(|s| s.contains(*value));
                            // Steam colors some tags (rarity, quality, card border); keep them.
                            if w::tinted_chip(ui, t, &format!("{value}  {n}"), hex(*color), on).clicked() {
                                let set = self.tags.entry(cat.to_string()).or_default();
                                if on {
                                    set.remove(*value);
                                } else {
                                    set.insert(value.to_string());
                                }
                                if set.is_empty() {
                                    self.tags.remove(*cat);
                                }
                            }
                        }
                    });
                });
            }
        });
    }

    fn header(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, owner: SteamId, mine: bool, tabs: &[(AppId, u64, String, Option<u32>)]) {
        if ui::steam(t) {
            return steam::header(ui, ctx, owner, mine, tabs);
        }
        let t = t.clone();
        let persona = ctx.state.persona(owner);
        let name = if mine && !ctx.state.persona_name.is_empty() { ctx.state.persona_name.clone() } else { persona.name.clone() };
        ui.horizontal(|ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
            if !w::paint_cover(ui, r, &art::avatar_full(persona.avatar_hash.as_deref()), CornerRadius::same(6)) {
                w::skeleton(ui, &t, r, CornerRadius::same(6));
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                ctx.navigate("profile", Some(owner.to_string()));
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(w::text_bold(if mine { t!("Your inventory").to_string() } else { t!("{name}'s inventory", name = name) }, 22.0, t.text));
                let total: u64 = tabs.iter().map(|(a, c, _, n)| n.map(u64::from).or_else(|| ctx.state.inventories.get(&(owner, *a, *c)).map(|i| i.total as u64)).unwrap_or(0)).sum();
                let games = tabs.iter().map(|x| x.0).collect::<HashSet<_>>().len();
                ui.label(w::text(t!("{n} items in {games} games", n = total, games = games), 13.0, t.text_dim));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let market = w::button(ui, &t, Some(icons::STOREFRONT), t!("Community Market"), w::Kind::Secondary, w::Size::Sm);
                let url = "https://steamcommunity.com/market/";
                if crate::links::hint(market, url).clicked()
                    && let Some(action) = crate::links::web_action(url)
                {
                    ctx.act(action);
                }
                if mine {
                    if w::button(ui, &t, Some(icons::SWAP), t!("Trade offers"), w::Kind::Secondary, w::Size::Sm).on_hover_text(crate::links::where_it_opens()).clicked() {
                        crate::links::open_http(&format!("https://steamcommunity.com/profiles/{owner}/tradeoffers/"));
                    }
                } else if ctx.state.friends.get(&owner) == Some(&Relationship::Friend)
                    && w::button(ui, &t, Some(icons::SWAP), t!("Offer a trade"), w::Kind::Secondary, w::Size::Sm).on_hover_text(crate::links::where_it_opens()).clicked()
                {
                    let account = owner & 0xFFFF_FFFF;
                    crate::links::open_http(&format!("https://steamcommunity.com/tradeoffer/new/?partner={account}"));
                }
                if !mine && w::button(ui, &t, Some(icons::USER_CIRCLE), t!("Profile"), w::Kind::Ghost, w::Size::Sm).clicked() {
                    ctx.navigate("profile", Some(owner.to_string()));
                }
            });
        });
        ui.add_space(14.0);
    }
}

fn private(ui: &mut Ui, t: &Theme) {
    w::empty(ui, t, icons::LOCK_SIMPLE, t!("This inventory is private"), t!("Its owner has chosen not to show it."));
}

/// Why there is nothing to show, over the button that asks again. True when it is pressed.
fn failed(ui: &mut Ui, t: &Theme, title: &str, why: &str, loading: bool) -> bool {
    w::empty(ui, t, icons::WARNING, title, &i18n::tr_dyn(why));
    ui.add_space(12.0);
    ui.vertical_centered(|ui| retry(ui, t, loading)).inner
}

/// The same as a line above what there is.
fn incomplete(ui: &mut Ui, t: &Theme, title: &str, why: &str, loading: bool) -> bool {
    let why = if why == "private" { t!("This inventory is private").to_string() } else { i18n::tr_dyn(why) };
    let again = ui.horizontal_wrapped(|ui| {
        ui.label(w::text(format!("{title}  ·  {why}"), 13.0, t.danger));
        retry(ui, t, loading)
    });
    ui.add_space(8.0);
    again.inner
}

/// The button is dead until Steam has answered.
fn retry(ui: &mut Ui, t: &Theme, loading: bool) -> bool {
    ui.add_enabled_ui(!loading, |ui| w::button(ui, t, Some(icons::REFRESH), t!("Retry"), w::Kind::Secondary, w::Size::Sm).clicked()).inner
}

/// The item's rarity color, like Steam's colored tile edges: the most vivid
/// of its name color and tag colors (games put rarity in different places).
pub(crate) fn rarity_color(item: &InventoryItem) -> Option<Color32> {
    let vivid = |c: &Color32| {
        let (r, g, b) = (c.r() as i32, c.g() as i32, c.b() as i32);
        r.max(g).max(b) - r.min(g).min(b)
    };
    std::iter::once(item.name_color.as_deref())
        .chain(item.tags.iter().map(|t| t.2.as_deref()))
        .filter_map(hex)
        .max_by_key(vivid)
        .filter(|c| vivid(c) > 40)
        .or_else(|| hex(item.name_color.as_deref()))
}

pub(crate) fn hex(c: Option<&str>) -> Option<Color32> {
    let c = c?;
    let v = u32::from_str_radix(c.get(..6)?, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn item_tile(ui: &mut Ui, t: &Theme, item: &InventoryItem, count: u64, price: Option<String>, size: f32, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.1);
    let p = ui.painter();
    let base = hex(item.background.as_deref()).map(|c| w::mix(t.surface, c, 0.35)).unwrap_or(t.surface);
    let base = if selected { w::mix(base, t.accent, 0.12) } else { base };
    p.rect_filled(rect, t.corner_small(), w::mix(base, t.surface_hover, hover * 0.6));
    // The picture fills the tile (above the rarity bar), sharp on high-DPI screens.
    let img = Rect::from_min_max(rect.min + vec2(5.0, 5.0), rect.max - vec2(5.0, 10.0));
    if !w::paint_contain(ui, img, &art::econ(&item.icon, 192), Align2::CENTER_CENTER) {
        w::skeleton(ui, t, img, CornerRadius::same(4));
    }
    let p = ui.painter();
    if let Some(c) = rarity_color(item) {
        // Inside the border, so the selection outline stays unbroken.
        let bar = Rect::from_min_max(pos2(rect.left() + 8.0, rect.bottom() - 6.0), pos2(rect.right() - 8.0, rect.bottom() - 3.5));
        p.rect_filled(bar, CornerRadius::same(2), c);
    }
    let badge = |text: String, top: bool| {
        let g = p.layout_no_wrap(text, w::font_bold(10.5), t.text);
        let pos = if top { pos2(rect.right() - g.size().x - 10.0, rect.top() + 4.0) } else { pos2(rect.left() + 4.0, rect.bottom() - g.size().y - 8.0) };
        let r = Rect::from_min_size(pos, g.size() + vec2(6.0, 2.0));
        p.rect_filled(r, CornerRadius::same(3), Color32::from_black_alpha(170));
        p.galley(r.min + vec2(3.0, 1.0), g, t.text);
    };
    if count > 1 {
        badge(format!("×{count}"), true);
    }
    if let Some(price) = price {
        badge(price, false);
    }
    if !item.tradable {
        p.text(pos2(rect.left() + 8.0, rect.top() + 10.0), Align2::LEFT_CENTER, icons::LOCK_SIMPLE, w::font(11.0), t.text_faint);
    }
    let stroke = if selected { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, w::mix(t.border, t.text_faint, hover)) };
    p.rect_stroke(rect, t.corner_small(), stroke, egui::StrokeKind::Inside);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&item.name)
}

fn skeleton_grid(ui: &mut Ui, t: &Theme) {
    // Same layout as the real grid: 6 large tiles per row.
    let (gap, cols) = (12.0, 6usize);
    let tile = ((ui.available_width() * 0.75 - gap * (cols - 1) as f32) / cols as f32).floor().max(60.0);
    for _ in 0..2 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for _ in 0..cols {
                let (r, _) = ui.allocate_exact_size(vec2(tile, tile), Sense::hover());
                w::skeleton(ui, t, r, t.corner_small());
            }
        });
        ui.add_space(4.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Shape};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    /// The inventory page of account 1, which looks at account 2.
    struct Bench {
        egui: egui::Context,
        theme: Theme,
        page: Inventory,
        state: client::State,
        client: client::Client,
        sent: UnboundedReceiver<Command>,
    }

    impl Bench {
        fn new(theme: Theme, listed: Result<Vec<model::InventoryApp>, String>) -> Self {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            theme.apply(&egui);
            let (tx, sent) = unbounded_channel();
            let mut state = client::State { steam_id: 1, ..Default::default() };
            state.inventory_apps.insert(2, listed);
            Self { egui, theme, page: Inventory { owner: Some(2), ..Default::default() }, state, client: client::Client::from_sender(tx), sent }
        }

        fn draw(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            let (local, mut registry, mut actions) = (local::LocalState::default(), extensions::Registry::default(), Vec::new());
            let ctx = &mut Ctx::new(&self.state, &local, &self.theme, 1.0, &self.client, &mut registry, &mut actions);
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 800.0))), events, ..Default::default() };
            let mut out = self.egui.run_ui(input, |ui| self.page.page("inventory", ui, ctx));
            out.textures_delta.clear();
            let text = |s: &egui::epaint::ClippedShape| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.visual_bounding_rect())) } else { None };
            out.shapes.iter().filter_map(text).collect()
        }

        fn event(&mut self, event: Event) {
            self.state.apply(&event);
            let (local, mut registry, mut actions) = (local::LocalState::default(), extensions::Registry::default(), Vec::new());
            self.page.on_event(&event, &mut Ctx::new(&self.state, &local, &self.theme, 1.0, &self.client, &mut registry, &mut actions));
        }

        /// Steam's answer: `count` items of a game, of `total`.
        fn answer(&mut self, app_id: AppId, count: u64, total: u32, error: Option<&str>) {
            let item = |n| InventoryItem { asset_id: n, class_id: n, name: format!("Pen {n}"), context_id: 2, ..Default::default() };
            let context_id = KNOWN.iter().find(|k| k.0 == app_id).unwrap().1;
            self.event(Event::Inventory(model::Inventory { steam_id: 2, app_id, context_id, total, items: (1..=count).map(item).collect(), error: error.map(String::from) }));
        }

        /// The games whose items the page has asked for since the last call.
        fn asked(&mut self) -> Vec<AppId> {
            for _ in 0..3 {
                self.draw(vec![]);
            }
            std::iter::from_fn(|| self.sent.try_recv().ok()).filter_map(|c| if let Command::LoadInventory { app_id, .. } = c { Some(app_id) } else { None }).collect()
        }

        /// The inventory on show has the pens 1 to `count`. All but the seventh can be sold.
        fn for_sale(&mut self, count: u64) {
            let item = |n: u64| InventoryItem { asset_id: n, class_id: n, amount: 1, name: format!("Pen {n}"), market_hash_name: format!("Pen {n}"), marketable: n != 7, context_id: 2, ..Default::default() };
            let steam_id = self.page.owner.unwrap_or(self.state.steam_id);
            self.event(Event::Inventory(model::Inventory { steam_id, app_id: 730, context_id: 2, total: count as u32, items: (1..=count).map(item).collect(), error: None }));
        }

        fn wallet(&mut self, currency: i32) {
            self.event(Event::Wallet { balance: 0, currency, pending: 0 });
        }

        fn price(&mut self, pen: u64, cents: u64, currency: i32) {
            let price = model::MarketPrice { lowest_sell: Some(cents), currency, ..Default::default() };
            self.event(Event::MarketPrice { app_id: 730, hash_name: format!("Pen {pen}"), result: Ok(price) });
        }

        /// What the list has asked the Market for since the last call.
        fn prices_asked(&mut self) -> Vec<String> {
            self.draw(vec![]);
            let of_market = |c| match c {
                Command::MarketPrices { app_id, names, currency } => Some(format!("{app_id} {currency}: {}", names.join(", "))),
                Command::MarketPrice { hash_name, full: false, .. } => Some(hash_name),
                _ => None,
            };
            std::iter::from_fn(|| self.sent.try_recv().ok()).filter_map(of_market).collect()
        }

        fn has(&mut self, text: &str) -> bool {
            self.draw(vec![]).iter().any(|t| t.0.contains(text))
        }

        fn press(&mut self, label: &str) {
            let at = self.draw(vec![]).into_iter().find(|t| t.0.ends_with(label)).unwrap_or_else(|| panic!("no {label}")).1.center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
                self.draw(vec![event]);
            }
        }
    }

    fn themes() -> [Theme; 2] {
        [Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }, Theme::default()]
    }

    fn pens(count: u32) -> Result<Vec<model::InventoryApp>, String> {
        Ok(vec![model::InventoryApp { app_id: 730, name: "Pens".into(), icon: None, contexts: vec![(2, "Items".into(), count)] }])
    }

    #[test]
    fn prices_come_from_one_search_and_the_rest_one_by_one() {
        let mut bench = Bench::new(Theme::default(), pens(7));
        bench.for_sale(7);
        bench.wallet(3);
        assert!(bench.prices_asked().is_empty());
        bench.press("Show prices");
        assert_eq!(bench.prices_asked(), ["730 3: Pen 1, Pen 2, Pen 3, Pen 4, Pen 5, Pen 6"]);
        for n in [1, 2, 4, 6] {
            bench.price(n, 100 * n, 3);
        }
        assert!(bench.prices_asked().is_empty(), "nothing else while the search runs");
        assert!(bench.has("priced 4 of 6"));
        bench.event(Event::MarketPricesDone { app_id: 730, busy: false });
        assert_eq!(bench.prices_asked(), ["Pen 3"]);
        assert!(bench.prices_asked().is_empty(), "the next one after 3.2 s");
        bench.page.next_price_at = 0.0;
        assert_eq!(bench.prices_asked(), ["Pen 5"]);
        bench.page.next_price_at = 0.0;
        assert!(bench.prices_asked().is_empty(), "each once");
    }

    #[test]
    fn a_market_that_is_busy_is_asked_again_a_minute_later() {
        let mut bench = Bench::new(Theme::default(), pens(7));
        bench.for_sale(7);
        bench.press("Show prices");
        assert_eq!(bench.prices_asked().len(), 1);
        bench.price(1, 100, 1);
        let minute = |bench: &mut Bench| {
            assert!(bench.prices_asked().is_empty());
            bench.page.price_refused = Some(Instant::now().checked_sub(PRICE_PAUSE).unwrap());
            bench.page.next_price_at = 0.0;
        };
        bench.event(Event::MarketPricesDone { app_id: 730, busy: true });
        minute(&mut bench);
        assert_eq!(bench.prices_asked(), ["Pen 2"]);
        // Refused as well: it is asked for again after the others.
        bench.event(Event::MarketPrice { app_id: 730, hash_name: "Pen 2".into(), result: Err(PRICES_BUSY.into()) });
        minute(&mut bench);
        for n in [3, 4, 5, 6, 2] {
            assert_eq!(bench.prices_asked(), [format!("Pen {n}")]);
            bench.price(n, 100, 1);
            bench.page.next_price_at = 0.0;
        }
        assert!(bench.prices_asked().is_empty() && bench.has("$6.00 (priced 6 of 6)"));
    }

    #[test]
    fn the_next_account_sees_no_price_of_the_one_before() {
        let mut bench = Bench::new(Theme::default(), pens(2));
        bench.page.owner = None;
        let sign_in = |bench: &mut Bench, steam_id, currency| {
            bench.event(Event::LoggedIn { steam_id, account: "a".into() });
            bench.wallet(currency);
            bench.state.inventory_apps.insert(steam_id, pens(2));
            bench.for_sale(2);
            bench.press("Show prices");
        };
        sign_in(&mut bench, 1, 3);
        assert_eq!(bench.prices_asked(), ["Pen 1"]);
        bench.price(1, 1000, 3);
        assert!(bench.has("Quick sell · 9,99€"));

        bench.event(Event::LoggedOut { reason: String::new() });
        sign_in(&mut bench, 2, 5);
        assert_eq!(bench.prices_asked(), ["Pen 1"]);
        // Late answers to the first one.
        bench.price(1, 1000, 3);
        bench.price(2, 1000, 3);
        assert!(bench.has("(priced 0 of 2)") && !bench.has("Quick sell"));
        bench.page.next_price_at = 0.0;
        assert_eq!(bench.prices_asked(), ["Pen 2"]);
        bench.price(1, 90_000, 5);
        bench.price(2, 90_000, 5);
        assert!(bench.has("(priced 2 of 2)") && bench.has("Quick sell"));

        // The wallet has another currency now: everything is asked for again.
        bench.wallet(1);
        bench.page.next_price_at = 0.0;
        assert!(bench.has("(priced 0 of 2)") && !bench.has("Quick sell"));
        assert_eq!(bench.prices_asked(), ["Pen 1"]);
    }

    #[test]
    fn a_private_inventory_is_not_asked_for_game_by_game() {
        let mut bench = Bench::new(Theme::default(), Err("private".into()));
        assert!(bench.asked().is_empty() && bench.has("This inventory is private"));
        // Your own comes over the connection: only the website can call it private.
        bench.page.owner = None;
        bench.state.inventory_apps.insert(1, Err("private".into()));
        assert_eq!(bench.asked(), [753]);
    }

    #[test]
    fn without_the_list_the_known_games_are_asked_for_one_after_the_other() {
        let mut bench = Bench::new(Theme::default(), Err("unavailable".into()));
        for (app, ..) in KNOWN {
            assert_eq!(bench.asked(), [*app]);
            // One game that fails says nothing about the others.
            bench.answer(*app, u64::from(*app == 570), 1, (*app == 730).then_some("Steam answered 500"));
        }
        assert!(bench.asked().is_empty());
        assert_eq!(bench.page.app, Some((570, 2)), "the one with items opens");

        for why in [INVENTORY_BUSY, INVENTORY_SIGN_IN, "private"] {
            let mut bench = Bench::new(Theme::default(), Err("unavailable".into()));
            assert_eq!(bench.asked(), [753]);
            bench.answer(753, 0, 0, None);
            assert_eq!(bench.asked(), [730]);
            bench.answer(730, 0, 0, Some(why));
            assert!(bench.asked().is_empty(), "{why}");
        }
    }

    #[test]
    fn retry_asks_once_until_steam_answers() {
        for theme in themes() {
            let mut bench = Bench::new(theme, pens(5));
            assert_eq!(bench.asked(), [730]);
            for _ in 0..2 {
                bench.answer(730, 0, 0, Some(INVENTORY_BUSY));
                assert!(bench.has(INVENTORY_BUSY));
                for _ in 0..5 {
                    bench.press("Retry");
                }
                assert_eq!(bench.asked(), [730]);
            }
            bench.event(Event::LoggedOut { reason: String::new() });
            bench.state.steam_id = 1;
            bench.state.inventory_apps.insert(2, pens(5));
            assert_eq!(bench.asked(), [730], "the next account asks for itself");
        }
    }

    #[test]
    fn an_inventory_that_broke_off_shows_what_there_is() {
        for theme in themes() {
            let mut bench = Bench::new(theme, pens(4100));
            bench.asked();
            bench.answer(730, 3, 4100, Some(INVENTORY_BUSY));
            assert!(bench.has("Only 3 of 4100 items were loaded") && bench.has(INVENTORY_BUSY) && bench.has("Pen 1"));
            bench.press("Retry");
            assert_eq!(bench.asked(), [730]);
            assert!(bench.has("Pen 1"));
            bench.answer(730, 4, 4, None);
            assert!(!bench.has("items were loaded") && !bench.has("Retry"));
        }
    }

    #[test]
    fn a_busy_market_keeps_the_list_and_can_be_asked_again() {
        for theme in themes() {
            let mut bench = Bench::new(theme, pens(1));
            (bench.page.owner, bench.page.view) = (None, View::Listings);
            bench.state.inventory_apps.insert(1, pens(1));
            let loads = |bench: &mut Bench| {
                bench.draw(vec![]);
                std::iter::from_fn(|| bench.sent.try_recv().ok()).filter(|c| matches!(c, Command::LoadMyListings)).count()
            };
            assert_eq!(loads(&mut bench), 1);
            let busy = "The Market is busy. Try again in a minute.";
            bench.event(Event::MyListings(Err(busy.into())));
            assert!(bench.has("Couldn't load your listings") && bench.has(busy));
            for _ in 0..3 {
                bench.press("Retry");
            }
            assert_eq!(loads(&mut bench), 1);

            let listing = |n| model::MyListing { listing_id: n, name: format!("Pen {n}"), amount: 1, buyer_pays: 115, you_receive: 100, currency: 3, ..Default::default() };
            let mut list = model::MyListings { listings: (0..2000).map(listing).collect(), ..Default::default() };
            list.listings[0].name.clear();
            bench.event(Event::MyListings(Ok(list)));
            assert!(!bench.has("Retry") && bench.has("Unknown"));
            let drawn = bench.draw(vec![]).iter().filter(|t| t.0.starts_with("Pen ")).count();
            assert!((5..20).contains(&drawn), "only what can be seen is drawn: {drawn}");
            bench.press("Refresh");
            bench.event(Event::MyListings(Err(busy.into())));
            assert!(bench.has("Couldn't load your listings") && bench.has(busy) && bench.has("Pen 1"));
            assert_eq!(loads(&mut bench), 1);
            // An item was put on sale while a reload is open: that one may have missed it.
            bench.press("Retry");
            bench.event(Event::ItemListed { asset_id: 1, result: Ok(false) });
            assert_eq!(loads(&mut bench), 2);
        }
    }
}
