//! The search page of the store: every match of a word, of a maker or of the
//! filters beside it. What is set there stands in the address of the page, so
//! that Back brings it back.

use super::*;
use super::lists::{GAP, SIDE, flip, price_slider, snapshot};
use store::query::{Filters, Sort};
use store::search::{Facts, Group, Order, PAGE, Search};

/// A row of results, and from one to the next.
const ROW: f32 = 72.0;
const STEP: f32 = 77.0;
/// How many languages or tags stand in a block: as long as none is ticked, and then.
const FEW: usize = 5;
/// So many pages of results without a row that may be shown, then the list stops.
const IDLE: u32 = 3;
/// Steam gives a game with fewer reviews than this neither a thumb nor a class.
const JUDGED: u64 = 10;
const MANY: usize = 16;
/// The filters that Steam shows folded, in the order of its page. Those for the
/// Steam Deck, VR and the system come after them.
const FOLDED: [&str; 5] = ["category1", "category3", "category2", "controllersupport", "accessibility"];

#[derive(Default)]
pub(in super::super) struct State {
    found: Found,
    /// What is looked for.
    find: Search,
    /// Nothing was changed since the search began: it looks for the languages of the account.
    fresh: bool,
    /// The filters of Steam's page, and the language they are written in.
    groups: Option<(String, Shared<Vec<Group>>)>,
    /// What is written in the field over the results, and for which search.
    term: (String, String),
    /// The words in the fields that look for more languages and more tags.
    language_words: String,
    tag_words: String,
    /// The highest price while its knob is held.
    knob: Option<Option<u32>>,
    /// The Steam interface is on.
    on: bool,
}

impl State {
    pub(super) fn without_answers(self) -> Self {
        let Self { find, fresh, on, .. } = self;
        Self { find, fresh, on, ..Default::default() }
    }
}

/// The results of a search as far as they were scrolled to.
#[derive(Default)]
struct Found {
    /// What was asked for. `items` are the results of the search before until `total` is known.
    search: Search,
    items: Vec<QueryItem>,
    total: Option<u64>,
    /// Where the next page begins.
    next: u32,
    page: Option<Shared<Answer>>,
    failed: Option<String>,
    facts: Facts,
    /// How many rows were shown when the last page was asked for, and how many
    /// pages in a row have brought none.
    shown: usize,
    idle: u32,
}

type Answer = (Vec<QueryItem>, u64, Option<Facts>);

impl Found {
    /// Another search, from its start.
    fn begin(&mut self, search: Search) {
        if (&search.term, &search.maker) != (&self.search.term, &self.search.maker) {
            self.items.clear();
            self.facts = Facts::default();
        }
        (self.search, self.total, self.next, self.failed) = (search, None, 0, None);
        (self.shown, self.idle) = (0, 0);
    }

    /// The end of the list is in sight with `shown` rows in it: whether to load
    /// the next page. After a few without a row to show, a click decides.
    fn goes_on(&mut self, shown: usize) -> bool {
        self.idle = if shown > self.shown { 0 } else { self.idle + 1 };
        self.shown = shown;
        self.idle < IDLE
    }

    /// Nothing was looked for so far.
    fn unasked(&self) -> bool {
        self.total.is_none() && self.page.is_none() && self.failed.is_none()
    }

    /// A page has arrived.
    fn take(&mut self, answer: Result<Answer, String>) {
        match answer {
            Ok((items, total, facts)) => {
                if self.next == 0 {
                    self.items.clear();
                }
                self.facts = facts.unwrap_or_else(|| std::mem::take(&mut self.facts));
                // The list can move between two pages: no game twice.
                for item in items {
                    if self.items.iter().all(|i| i.app_id != item.app_id) {
                        self.items.push(item);
                    }
                }
                self.next += PAGE;
                self.total = Some(total);
            }
            Err(e) => self.failed = Some(e),
        }
    }

    fn whole(&self) -> bool {
        self.total.is_some_and(|total| u64::from(self.next) >= total)
    }
}

const ORDERS: [(Order, &str); 6] = [
    (Order::Relevance, "Relevance|store"),
    (Order::Released, "Release date|store"),
    (Order::Name, "Name|store"),
    (Order::PriceLow, "Lowest price"),
    (Order::PriceHigh, "Highest price"),
    (Order::Reviews, "User reviews|store"),
];

/// The search that a link into the page with filters of the other themes stands for.
fn from_filters(f: &Filters) -> Search {
    let list = match f.sort {
        _ if f.coming_soon => "comingsoon",
        Sort::TopSellers => "topsellers",
        Sort::NewAndTrending => "popularnew",
        _ => "",
    };
    let max_price = if f.only_free { Some(0) } else { f.max_price };
    let mut search = Search { list, max_price, on_sale: f.only_discounted, tags: f.tags.clone(), not_tags: f.exclude_tags.clone(), ..Default::default() };
    // Games alone are what those pages show unless they are told otherwise.
    let kinds = [(f.games && (f.only_free || f.demos || f.dlc || f.software || f.soundtracks), "998"), (f.software, "994"), (f.dlc, "21"), (f.demos, "10"), (f.soundtracks, "990")];
    for (_, kind) in kinds.into_iter().filter(|k| k.0) {
        search.pick("category1", kind, true);
    }
    search
}

/// The part of an address behind the question mark.
pub(super) fn query(search: &Search) -> String {
    let params = search.params();
    let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
    if pairs.is_empty() {
        return String::new();
    }
    crate::links::with_query("https://store.steampowered.com/search/", &pairs).split_once('?').map(|q| q.1.to_owned()).unwrap_or_default()
}

/// What stands at the top of the results and goes with a click.
#[derive(Clone, Copy)]
enum Chip {
    Term,
    Maker,
    Tag(u32),
    NotTag(u32),
}

impl Store {
    // ---------- the address ----------

    /// The Steam interface draws the store, or another theme.
    pub(in super::super) fn steam_is_on(&mut self, on: bool) {
        self.steam.search.on = on;
        // A tag or a list was opened by a part that all themes share.
        if on && self.view == View::Browse && self.filters != Filters::default() {
            let search = from_filters(&std::mem::take(&mut self.filters));
            let arg = format!("results:{}", query(&search));
            self.steam_show(search);
            if self.nav_out.is_some() {
                self.nav_out = Some(Some(arg));
            }
        }
    }

    /// A search begins without the filters of the one before.
    pub(in super::super) fn steam_fresh_search(&mut self) {
        self.steam.search.find = Search::default();
        self.steam.search.fresh = true;
    }

    /// The results behind an address of [`query`].
    pub(in super::super) fn steam_results_at(&mut self, query: &str) {
        let Ok(url) = reqwest::Url::parse(&format!("https://store.steampowered.com/search/?{query}")) else { return };
        self.steam_show(Search::from_params(url.query_pairs()));
    }

    /// The address of the results on Steam's own site.
    pub(in super::super) fn steam_results_url(&self) -> Option<String> {
        self.steam.search.on.then(|| {
            // Steam does not write the languages of the account.
            let query = query(&self.steam.search.find);
            let mark = if query.is_empty() { "" } else { "?" };
            format!("https://store.steampowered.com/search/{mark}{query}")
        })
    }

    fn steam_show(&mut self, search: Search) {
        let view = match (&search.maker, search.term.is_empty()) {
            (Some((kind, name)), _) => View::Creator(kind.clone(), name.clone()),
            (None, false) => View::Search(search.term.clone()),
            (None, true) => View::Browse,
        };
        // What the other themes show for the same page.
        self.search = match &view {
            View::Search(term) => Some((term.clone(), None)),
            View::Creator(kind, name) => Some((format!("{kind}:{name}"), None)),
            _ => None,
        };
        self.steam.search.find = search;
        self.steam.search.fresh = false;
        self.open(view);
    }

    /// Look for something else. Back returns to what is shown now.
    pub(super) fn steam_find(&mut self, search: Search) {
        let arg = format!("results:{}", query(&search));
        self.steam_show(search);
        self.nav_out = Some(Some(arg));
    }

    // ---------- the page ----------

    /// The results of a search with its filters.
    pub(super) fn steam_results(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let state = &mut self.steam.search;
        // The page can be opened by a part that knows its view only.
        let (term, maker) = match &self.view {
            View::Creator(kind, name) => (String::new(), Some((kind.clone(), name.clone()))),
            View::Search(term) => (term.clone(), None),
            _ => (String::new(), None),
        };
        if state.find.maker != maker || maker.is_none() && state.find.term != term {
            (state.find, state.fresh) = (Search { term, maker, ..Default::default() }, true);
        }
        let adult = self.adult();
        let mut want = Search { adult, ..self.steam.search.find.clone() };
        if self.steam.search.fresh {
            for language in &self.steam.languages {
                want.pick("supportedlang", language, true);
            }
        }
        let key = format!("{}|{:?}", want.term, want.maker);
        if self.steam.search.term.1 != key {
            self.steam.search.term = (want.term.clone(), key);
        }
        if self.steam.search.groups.as_ref().is_none_or(|g| g.0 != self.api.language) {
            let api = self.api.clone();
            self.steam.search.groups = Some((api.language.clone(), self.fetch(async move { api.search_groups().await })));
        }
        let groups = self.steam.search.groups.as_ref().and_then(|g| snapshot(&g.1)).and_then(Result::ok).unwrap_or_default();

        let mut next = want.clone();
        let chips = self.chips_of(&want);
        if let Some(chip) = self.chips(ui, &chips) {
            match chip {
                Chip::Term => next.term.clear(),
                Chip::Maker => next.maker = None,
                Chip::Tag(tag) => next.tags.retain(|t| *t != tag),
                Chip::NotTag(tag) => next.not_tags.retain(|t| *t != tag),
            }
        }
        if self.steam.search.found.search != want || self.steam.search.found.unasked() {
            self.steam.search.found.begin(want.clone());
            self.next_results();
        }
        let found = &mut self.steam.search.found;
        if let Some(answer) = found.page.as_ref().and_then(snapshot) {
            found.page = None;
            found.take(answer);
        }

        // Taken out for as long as the rows are drawn from it.
        let items = std::mem::take(&mut self.steam.search.found.items);
        let (mut rows, mut left_out, mut waiting) = (Vec::new(), 0, false);
        for item in &items {
            let mark = self.steam_mark(item.app_id);
            match self.safe(item.app_id) {
                // Shown once its content is known.
                None => waiting = true,
                Some(false) => left_out += 1,
                // Steam's page hides these rows too and counts them all the same.
                Some(true) if self.steam.hide.owned && mark == Mark::Owned || self.steam.hide.wished && mark == Mark::Wished => {}
                Some(true) if self.steam.hide.ignored && self.is_ignored(ctx, item.app_id) => {}
                Some(true) => rows.push(item),
            }
        }
        let mut settings = false;
        let mut side = next.clone();
        w::centered(ui, WIDE, 26.0, |ui| {
            self.split(
                ui,
                |store, ui| {
                    store.form(ui, &mut next);
                    let found = &store.steam.search.found;
                    let line = match found.total {
                        Some(total) => results_line(total, left_out + found.facts.left_out),
                        None if found.failed.is_some() => t!("Search failed").to_owned(),
                        None => t!("Searching…").to_owned(),
                    };
                    settings = count_line(ui, &line);
                    store.rows(ui, &rows);
                    store.more_results(ui, rows.len(), waiting);
                },
                |store, ui| store.narrow_blocks(ui, &mut side, &groups),
            )
        });
        self.steam.search.found.items = items;
        if side != want {
            next = Search { term: next.term, order: next.order, ..side };
        }
        if next != want {
            self.steam_find(Search { adult: false, ..next });
        } else if settings {
            ctx.navigate("settings", Some("store".into()));
        }
    }

    /// Steam hides descriptors 3 and 4 from everybody without an account. Somebody who
    /// lets Aurora show one of them gets all, and Aurora's own filter leaves out the rest.
    pub(in super::super) fn adult(&self) -> bool {
        !(self.hidden.contains(&3) && self.hidden.contains(&4))
    }

    fn next_results(&mut self) {
        let (api, search, start) = (self.api.clone(), self.steam.search.found.search.clone(), self.steam.search.found.next);
        self.steam.search.found.page = Some(self.fetch(async move { api.results(&search, start).await }));
    }

    /// The end of the results: Steam loads the next ones when it comes near.
    /// `shown`: the rows over it. `waiting`: it is not known of all whether they may be shown.
    fn more_results(&mut self, ui: &mut Ui, shown: usize, waiting: bool) {
        let found = &mut self.steam.search.found;
        if let Some(why) = found.failed.clone() {
            note(ui, t!("Search failed"), &i18n::tr_dyn(&why));
            let again = w::centered(ui, 120.0, 0.0, |ui| web::button(ui, t!("Try again"), Look::Tint).clicked());
            if again {
                found.failed = None;
                self.next_results();
            }
        } else if found.page.is_none() && !found.whole() && !waiting && found.idle >= IDLE {
            // Most of what is found is hidden, and Steam refuses who asks too often.
            ui.add_space(12.0);
            if w::centered(ui, 140.0, 0.0, |ui| web::button(ui, t!("Load more"), Look::Tint).clicked()) {
                found.idle = 0;
                self.next_results();
            }
        } else if found.page.is_none() && !found.whole() && !waiting && ui.cursor().top() < ui.clip_rect().bottom() + 600.0 && found.goes_on(shown) {
            self.next_results();
        }
        if (self.steam.search.found.page.is_some() || waiting) && self.steam.search.found.total.is_some() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            s::line(ui.painter(), row.center(), Align::Center, t!("Loading…"), w::font(13.0), web::GREY);
        }
    }

    /// The filters over the results of a search, in the order of Steam's page.
    fn narrow_blocks(&mut self, ui: &mut Ui, n: &mut Search, groups: &[Group]) {
        let currency = self.currency();
        let block = |param: &str| groups.iter().find(|g| g.param == param);
        web::filter_block(ui, t!("Narrow by price"), true, |ui| {
            // A knob that is held passes amounts that nobody asks for.
            let mut max = self.steam.search.knob.unwrap_or(n.max_price);
            price_slider(ui, &mut max, &currency);
            self.steam.search.knob = (max != n.max_price && ui.input(|i| i.pointer.any_down())).then_some(max);
            if self.steam.search.knob.is_none() {
                n.max_price = max;
            }
            flip(ui, t!("Special offers"), None, &mut n.on_sale);
            flip(ui, t!("Hide free to play items"), None, &mut n.no_free);
        });
        if let Some(languages) = block("supportedlang") {
            let any = n.picks.iter().any(|p| p.0 == languages.param);
            web::filter_block(ui, &languages.title, any, |ui| {
                // The ticked ones first, then those of the account, then Steam's order.
                let own = &self.steam.languages;
                let mut list: Vec<&(String, String)> = languages.choices.iter().collect();
                list.sort_by_key(|c| (!n.is_picked(languages.param, &c.0), !own.contains(&c.0)));
                let words = self.steam.search.language_words.trim().to_lowercase();
                let shown = matching(list, &words, |c| &c.1, any);
                pick_rows(ui, n, languages.param, shown.into_iter(), &[]);
                more_field(ui, "steam-store-languages", &mut self.steam.search.language_words, t!("Search for more languages"));
                ui.add_space(4.0);
                if small_link(ui, t!("Manage language preferences"), 15.0, 28.0) {
                    crate::links::open_http("https://store.steampowered.com/account/languagepreferences");
                }
            });
        }
        web::filter_block(ui, t!("Narrow by preferences"), true, |ui| {
            flip(ui, t!("Hide ignored items"), None, &mut self.steam.hide.ignored);
            flip(ui, t!("Hide items in my library"), None, &mut self.steam.hide.owned);
            flip(ui, t!("Hide items on my wishlist"), None, &mut self.steam.hide.wished);
        });
        web::filter_block(ui, t!("Narrow by tag"), true, |ui| self.tag_block(ui, n));
        for param in FOLDED {
            if let Some(group) = block(param) {
                pick_block(ui, n, group, false, &[]);
            }
        }
        if let Some(deck) = block("deck_compatibility") {
            let counts = self.steam.search.found.facts.deck.clone();
            let counts: Vec<(String, u64)> = counts.into_iter().map(|(class, count)| (class.to_string(), count)).collect();
            web::filter_block(ui, &deck.title, true, |ui| {
                pick_rows(ui, n, deck.param, deck.choices.iter(), &counts);
                if small_link(ui, t!("Learn more|deck"), 5.0, 14.0) {
                    crate::links::open_http("https://www.steamdeck.com/verified");
                }
            });
        }
        for (param, open) in [("vrsupport", false), ("os", true)] {
            if let Some(group) = block(param) {
                pick_block(ui, n, group, open, &[]);
            }
        }
    }

    /// The most frequent tags of the results with their numbers. The mark at the
    /// right of one leaves out what has the tag.
    fn tag_block(&mut self, ui: &mut Ui, n: &mut Search) {
        let words = self.steam.search.tag_words.trim().to_lowercase();
        let facts = self.steam.search.found.facts.tags.clone();
        let mut ids: Vec<(u32, u64)> = n.tags.iter().chain(&n.not_tags).map(|tag| (*tag, facts.iter().find(|f| f.0 == *tag).map_or(0, |f| f.1))).collect();
        for tag in facts {
            if ids.iter().all(|t| t.0 != tag.0) {
                ids.push(tag);
            }
        }
        if words.chars().count() >= 2 {
            for (tag, _) in self.find_tags(&words) {
                if ids.iter().all(|t| t.0 != tag) {
                    ids.push((tag, 0));
                }
            }
        }
        let any = !n.tags.is_empty() || !n.not_tags.is_empty();
        let named: Vec<(u32, u64, String)> = ids.into_iter().filter_map(|(tag, count)| Some((tag, count, self.tag_name(tag)?))).collect();
        for (tag, count, name) in matching(named, &words, |t| &t.2, any) {
            let mut on = n.tags.contains(&tag);
            let row = web::filter_row(ui, &name, (count > 0).then_some(count), on);
            let place = Rect::from_center_size(pos2(row.rect.right() - 17.0, row.rect.center().y - 1.0), Vec2::splat(20.0));
            let without = n.not_tags.contains(&tag);
            let not = web::spot(ui, ("without", tag), place, &t!("Leave out results with the tag {name}", name = name));
            let mark = place.shrink(3.0);
            let k = web::over(ui, &not);
            ui.painter().rect_filled(mark, CornerRadius::same(2), if without { hex(0xa34c25) } else { w::mix(hex(0x323e4c), hex(0x67707b), k) });
            ui.painter().rect_filled(Rect::from_center_size(mark.center(), vec2(8.0, 2.0)), web::SQUARE, if without { Color32::WHITE } else { web::GROUND });
            if not.on_hover_text(t!("Leave out results with this tag")).clicked() {
                n.not_tags.retain(|t| *t != tag);
                n.tags.retain(|t| *t != tag);
                if !without {
                    n.not_tags.push(tag);
                }
            } else if row.clicked() {
                on = !on;
                n.not_tags.retain(|t| *t != tag);
                n.tags.retain(|t| *t != tag);
                if on {
                    n.tags.push(tag);
                }
            }
        }
        more_field(ui, "steam-store-tags", &mut self.steam.search.tag_words, t!("Search for more tags"));
        ui.add_space(4.0);
    }

    // ---------- parts ----------

    fn chips_of(&mut self, search: &Search) -> Vec<(Chip, String)> {
        let mut out = Vec::new();
        if !search.term.is_empty() {
            out.push((Chip::Term, format!("\"{}\"", search.term)));
        }
        if let Some((kind, name)) = &search.maker {
            let label = match kind.as_str() {
                "publisher" => t!("Publisher:|store"),
                "franchise" => t!("Franchise:|store"),
                _ => t!("Developer:|store"),
            };
            out.push((Chip::Maker, format!("{label} {name}")));
        }
        for tag in &search.tags {
            out.extend(self.tag_name(*tag).map(|name| (Chip::Tag(*tag), name)));
        }
        for tag in &search.not_tags {
            out.extend(self.tag_name(*tag).map(|name| (Chip::NotTag(*tag), format!("– {name}"))));
        }
        out
    }

    /// The light at the top of a list with what it is narrowed to. Returns the one that was taken away.
    fn chips(&mut self, ui: &mut Ui, chips: &[(Chip, String)]) -> Option<Chip> {
        const DOWN: f32 = 36.0;
        let texts: Vec<_> = chips.iter().map(|(_, name)| web::cut(ui.painter(), name, w::font(12.0), web::LINK, 300.0)).collect();
        let wide: Vec<f32> = texts.iter().map(|text| (text.size().x + 45.0).round()).collect();
        let side = ((ui.available_width() - WIDE) / 2.0).max(26.0);
        let rows = game::rows_of(&wide, 6.0, ui.available_width() - 2.0 * side);
        let further = DOWN * rows.len().saturating_sub(1) as f32;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 106.0 + further), Sense::hover());
        web::glow(ui.painter(), head.with_max_y(head.bottom() - 20.0), false);
        let mut gone = None;
        // The first of each row but the first one.
        let turns: Vec<usize> = rows.iter().scan(0, |at, row| { *at += row; Some(*at) }).collect();
        let mut at = head.min + vec2(side, 36.0);
        for (i, ((chip, name), text)) in chips.iter().zip(texts).enumerate() {
            if turns.contains(&i) {
                at = pos2(head.left() + side, at.y + DOWN);
            }
            let place = Rect::from_min_size(at, vec2(wide[i], 30.0));
            let resp = web::spot(ui, ("chip", i), place, &t!("Remove {name}", name = name));
            ui.painter().rect_filled(place, web::SQUARE, web::ROW);
            s::galley(ui.painter(), place.left_center() + vec2(10.0, 0.0), Align::Min, text, web::LINK);
            let cross = pos2(place.right() - 16.0, place.center().y);
            ui.painter().circle_filled(cross, 6.0, w::mix(hex(0x56606b), Color32::WHITE, web::over(ui, &resp)));
            glyphs::paint(ui, Rect::from_center_size(cross, Vec2::splat(8.0)), glyphs::CLOSE, web::ROW);
            if resp.clicked() {
                gone = Some(*chip);
            }
            at.x += place.width() + 6.0;
        }
        gone
    }

    pub(super) fn split(&mut self, ui: &mut Ui, main: impl FnOnce(&mut Self, &mut Ui), side: impl FnOnce(&mut Self, &mut Ui)) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let all = ui.available_rect_before_wrap();
        let build = |rect: Rect| egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min));
        let mut right = ui.new_child(build(all.with_min_x(all.right() - SIDE)));
        side(self, &mut right);
        let mut left = ui.new_child(build(all.with_max_x(all.right() - SIDE - GAP)));
        main(self, &mut left);
        let bottom = right.min_rect().bottom().max(left.min_rect().bottom());
        ui.allocate_rect(all.with_max_y(bottom), Sense::hover());
    }

    /// The field and the order over the results.
    fn form(&mut self, ui: &mut Ui, n: &mut Search) {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        let row = row.with_max_y(row.bottom() - 4.0);
        ui.painter().rect_filled(row, web::SQUARE, hex(0x101822));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(row.min + vec2(6.0, 6.0), vec2(312.0, 27.0))));
        let resp = web::field(&mut child, Id::unique("steam-store-term"), &mut self.steam.search.term.0, t!("enter search term or tag"), vec2(312.0, 27.0));
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let label = t!("Search|store");
        let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(12.0), web::LINK).size().x + 32.0;
        let button = Rect::from_min_size(row.min + vec2(326.0, 8.0), vec2(wide.round(), 25.0));
        let go = web::spot(ui, "go", button, label);
        let k = web::over(ui, &go);
        ui.painter().rect_filled(button, web::SQUARE, w::mix(web::TINT, web::LINK, k));
        s::line(ui.painter(), button.center(), Align::Center, label, w::font(12.0), w::mix(web::LINK, Color32::WHITE, k));
        let term = self.steam.search.term.0.trim().to_owned();
        if enter || go.clicked() {
            n.term = term;
        }

        let current = ORDERS.iter().position(|o| o.0 == n.order).unwrap_or(0);
        let shown = i18n::tr_dyn(ORDERS[current].1);
        let text = web::cut(ui.painter(), &shown, w::font(12.0), web::LINK, 180.0);
        let drop = Rect::from_min_max(pos2((row.right() - 29.0 - text.size().x - 40.0).round(), row.top() + 10.0), pos2(row.right() - 29.0, row.top() + 31.0));
        let resp = web::spot(ui, "order", drop, &shown);
        ui.painter().rect_filled(drop, web::SQUARE, w::mix(hex(0x192a38), web::TINT, web::over(ui, &resp)));
        s::galley(ui.painter(), drop.left_center() + vec2(8.0, 0.0), Align::Min, text, web::LINK);
        let at = pos2(drop.right() - 14.0, drop.center().y);
        ui.painter().add(egui::Shape::convex_polygon(vec![at + vec2(-5.0, -2.0), at + vec2(5.0, -2.0), at + vec2(0.0, 3.0)], Color32::WHITE, Stroke::NONE));
        s::line(ui.painter(), pos2(drop.left() - 7.0, drop.center().y), Align::Max, t!("Sort by"), w::font(12.0), hex(0x4b6b8a));
        let list = s::List { fill: hex(0x2b4a5f), pad: [0, 0], row: 24.0, indent: 8.0, text: 12.0 };
        s::drop_list(&resp, list, |ui| {
            for (i, (order, name)) in ORDERS.into_iter().enumerate() {
                if s::drop_row(ui, list, &i18n::tr_dyn(name), i == current).clicked() {
                    n.order = order;
                    ui.close();
                }
            }
        });
    }

    /// The rows of results. A click opens the game.
    fn rows(&mut self, ui: &mut Ui, items: &[&QueryItem]) {
        for item in items {
            let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), STEP), Sense::hover());
            if !ui.is_rect_visible(space) {
                continue;
            }
            let row = space.with_max_y(space.top() + ROW);
            let mark = self.steam_mark(item.app_id);
            if result(ui, row, item, mark).clicked() {
                self.open(View::App(item.app_id));
            }
        }
    }
}

/// One game in a list of results.
fn result(ui: &Ui, row: Rect, item: &QueryItem, mark: Mark) -> Response {
    let resp = web::spot(ui, ("result", item.app_id), row, &item.name);
    let k = web::over(ui, &resp);
    let p = ui.painter();
    if k > 0.0 {
        w::gradient(p, row, w::mix(web::ROW, hex(0x2f5d7c), k), w::mix(web::ROW, hex(0x1f3a50), k), true);
    } else {
        p.rect_filled(row, web::SQUARE, web::ROW);
    }
    let picture = Rect::from_min_size(row.min + vec2(1.0, 1.0), vec2(186.0, 70.0));
    if !w::paint_cover_first(ui, picture, &[item.small.as_deref().unwrap_or(&item.header), &item.header], web::SQUARE) {
        p.rect_filled(picture, web::SQUARE, hex(0x0f1a26));
    }
    kind_flag(ui, picture, item.kind);
    // A game of the account stands back.
    let owned = mark == Mark::Owned;
    if owned {
        p.rect_filled(picture, web::SQUARE, web::ROW.gamma_multiply(0.6));
    }
    web::mark_square(ui, picture, mark);
    let x = row.left() + 197.0;
    let prices = web::price_stack(p, pos2(row.right() - 9.0, row.center().y), &item.price);
    let color = w::mix(if owned { hex(0x707b86) } else { hex(0xc7d5e0) }, Color32::WHITE, k);
    let name = web::cut(p, &item.name, s::font_light(16.0), color, prices.min(row.right() - 120.0) - x - 16.0);
    s::galley(p, pos2(x, row.top() + 24.0), Align::Min, name, color);
    let grey = hex(0x5c636c);
    if item.kind == MUSIC {
        glyphs::paint(ui, Rect::from_min_size(pos2(x, row.top() + 46.0), Vec2::splat(16.0)), glyphs::NOTE, grey);
    } else {
        let end = web::platforms(ui, pos2(x, row.top() + 54.0), item.platforms, 16.0, grey);
        if let Some(only) = item.vr {
            p.vline(end + 5.0, row.top() + 45.0..=row.top() + 61.0, Stroke::new(1.0, grey));
            s::line(p, pos2(end + 16.0, row.top() + 54.0), Align::Min, if only { t!("VR Only") } else { t!("VR Supported") }, w::font(11.0), grey);
        }
    }
    let y = row.top() + 53.5;
    let judged = item.review_count >= JUDGED;
    if judged {
        web::verdict(ui, Rect::from_min_size(pos2(row.right() - 201.0, row.top() + 45.0), Vec2::splat(16.0)), item.review_percent);
    }
    let date = release_day(item);
    s::line(p, pos2(row.right() - 209.0, y), Align::Max, &date, w::font(12.0), hex(0x4c6c8c));
    if judged {
        let words = item.review_label.clone().map(|l| i18n::tr_dyn(&l)).unwrap_or_default();
        return resp.on_hover_text(t!("{words}: {percent}% of the {count} user reviews are positive.", words = words, percent = item.review_percent, count = web::count(item.review_count)));
    }
    resp
}

/// Steam's numbers for a demo, an add-on and a soundtrack.
const DEMO: u32 = 1;
const ADDON: u32 = 4;
const MUSIC: u32 = 11;

/// The colored corner on the picture of what is no game of its own.
fn kind_flag(ui: &Ui, picture: Rect, kind: u32) {
    let (light, dark, glyph) = match kind {
        DEMO => (hex(0x8fbe5a), hex(0x6f9a3f), glyphs::READY),
        ADDON => (hex(0xb16bc1), hex(0x984ba1), glyphs::INSTALL),
        MUSIC => (hex(0xc16881), hex(0xa2425f), glyphs::NOTE),
        _ => return,
    };
    let mut mesh = egui::Mesh::default();
    for (corner, color) in [(vec2(0.0, 0.0), light), (vec2(42.0, 0.0), light), (vec2(0.0, 42.0), dark)] {
        mesh.colored_vertex(picture.min + corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    ui.painter().add(mesh);
    glyphs::paint_turned(ui, Rect::from_center_size(picture.min + Vec2::splat(14.0), Vec2::splat(13.0)), glyph, Color32::WHITE, -std::f32::consts::FRAC_PI_4);
}

fn results_line(total: u64, left_out: u64) -> String {
    let line = t!("{n} results match your search.", n = web::count(total));
    if left_out == 0 {
        return line;
    }
    format!("{line} {}", t!("{n} titles have been excluded based on your preferences.", n = web::count(left_out)))
}

/// The line that says how many results there are, 38 high, and at its right the
/// way to what is left out of them. True when that was clicked.
fn count_line(ui: &mut Ui, text: &str) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 39.0), Sense::hover());
    let row = row.with_max_y(row.bottom() - 5.0);
    let cog = row.with_min_x(row.right() - 61.0);
    ui.painter().rect_filled(row.with_max_x(cog.left() - 2.0), web::SQUARE, web::ROW);
    let text = web::cut(ui.painter(), text, w::font(12.0), hex(0xd1d3b4), row.width() - 80.0);
    s::galley(ui.painter(), row.left_center() + vec2(10.0, 0.0), Align::Min, text, hex(0xd1d3b4));
    let resp = web::spot(ui, "preferences", cog, t!("Store preferences"));
    ui.painter().rect_filled(cog, web::SQUARE, w::mix(web::ROW, web::TINT, web::over(ui, &resp)));
    glyphs::paint(ui, Rect::from_center_size(cog.center(), Vec2::splat(16.0)), glyphs::COG, Color32::WHITE);
    resp.on_hover_text(t!("Store preferences")).clicked()
}

/// Those that are shown of a list: the first ones, or those with the words in
/// their names. `any`: some are ticked, and the block is longer.
fn matching<T>(list: Vec<T>, words: &str, name: impl Fn(&T) -> &String, any: bool) -> Vec<T> {
    let most = if any || !words.is_empty() { MANY } else { FEW };
    list.into_iter().filter(|x| words.is_empty() || name(x).to_lowercase().contains(words)).take(most).collect()
}

fn pick_rows<'a>(ui: &mut Ui, n: &mut Search, param: &'static str, choices: impl Iterator<Item = &'a (String, String)>, counts: &[(String, u64)]) {
    for (value, name) in choices {
        let mut on = n.is_picked(param, value);
        let count = counts.iter().find(|c| c.0 == *value).map(|c| c.1);
        if flip(ui, name, count, &mut on) {
            n.pick(param, value, on);
        }
    }
}

/// A block with the choices of a filter. One with a tick in it is open.
fn pick_block(ui: &mut Ui, n: &mut Search, group: &Group, open: bool, counts: &[(String, u64)]) {
    let any = n.picks.iter().any(|p| p.0 == group.param);
    web::filter_block(ui, &group.title, open || any, |ui| pick_rows(ui, n, group.param, group.choices.iter(), counts));
}

/// The field at the end of a block that looks for more of its rows: darker than
/// the others, with a light edge under it.
fn more_field(ui: &mut Ui, id: &str, words: &mut String, hint: &str) {
    ui.add_space(5.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let field = Rect::from_min_size(row.min + vec2(10.0, 0.0), vec2(213.0, 28.0));
    let round = CornerRadius::same(3);
    ui.painter().rect_filled(field, round, hex(0x495360));
    ui.painter().rect_filled(Rect::from_min_max(field.min, field.max - Vec2::splat(1.0)), round, hex(0x0f161f));
    ui.painter().rect_filled(field.shrink(1.0), round, hex(0x16202d));
    web::entry(ui, Id::unique(id), field.shrink2(vec2(6.0, 1.0)), words, (hint, hex(0x7092a5)));
}

/// A line of small text at the end of a block, `high` with the space around it.
fn small_link(ui: &mut Ui, text: &str, left: f32, high: f32) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    web::link_at(ui, ("small", text), row.left_center() + vec2(left, 0.0), text, w::font(12.0), Color32::WHITE).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(ids: std::ops::Range<u32>) -> Vec<QueryItem> {
        ids.map(|app_id| QueryItem { app_id, ..Default::default() }).collect()
    }

    #[test]
    fn pages_of_results_follow_each_other_and_another_search_starts_again() {
        let mut found = Found::default();
        let hades = Search { term: "hades".into(), ..Default::default() };
        found.begin(hades.clone());
        assert!(!found.whole());
        let facts = Facts { left_out: 12, ..Default::default() };
        found.take(Ok((page(0..50), 70, Some(facts.clone()))));
        assert_eq!((found.items.len(), found.next, found.whole()), (50, 50, false));
        // Two games have moved to the second page meanwhile.
        found.take(Ok((page(48..70), 70, None)));
        assert_eq!((found.items.len(), found.whole(), &found.facts), (70, true, &facts));
        // Another order: the rows stay until the new ones are there.
        found.begin(Search { order: Order::Name, ..hades.clone() });
        assert_eq!((found.items.len(), found.total, found.next), (70, None, 0));
        found.take(Err("network error".into()));
        assert_eq!((found.items.len(), found.failed.is_some()), (70, true));
        found.failed = None;
        found.take(Ok((page(10..12), 2, Some(facts))));
        assert_eq!((found.items.len(), found.whole()), (2, true));
        // Another word: nothing of the old search stays.
        found.begin(Search { term: "portal".into(), ..hades });
        assert!(found.items.is_empty() && found.facts == Facts::default());
    }

    /// Give the page that is asked for the next 50 of 10000 games. Their ratings follow: `None` never,
    /// else what the games contain. Returns how many pages were asked for until the list rests.
    fn answer(bench: &mut Bench, rating: Option<u32>) -> usize {
        let mut asked = 0;
        bench.frame(draw);
        while let Some(slot) = bench.store.steam.search.found.page.clone().filter(|_| asked < 20) {
            let first = 1 + bench.store.steam.search.found.next;
            *slot.lock().unwrap() = Load::Ready((page(first..first + PAGE), 10_000, (first == 1).then(Facts::default)));
            asked += 1;
            bench.frame(draw);
            // They come one round later than the rows.
            for id in first..first + PAGE {
                bench.store.ratings.lock().unwrap().extend(rating.map(|r| (id, vec![r])));
            }
            bench.frame(draw);
        }
        asked
    }

    #[test]
    fn a_search_and_every_filter_cost_one_request() {
        let mut bench = bench("hades");
        assert_eq!(answer(&mut bench, Some(1)), 1);
        assert_eq!(bench.store.steam.search.found.items.len(), 50);
        let texts = bench.frame(draw).1;
        bench.click(text(&texts, "Verified").center(), draw);
        assert_eq!(answer(&mut bench, Some(1)), 1);
        // While the ratings are on their way the list is empty and asks for no more.
        bench.store.ratings.lock().unwrap().clear();
        let texts = bench.frame(draw).1;
        bench.click(text(&texts, "Playable").center(), draw);
        assert_eq!(answer(&mut bench, None), 1);
        assert!(bench.frame(draw).1.iter().any(|t| t.1 == "Loading…"));
    }

    #[test]
    fn a_list_of_hidden_games_stops_until_a_click() {
        let mut bench = bench("game");
        bench.store.hidden.insert(5);
        assert_eq!(answer(&mut bench, Some(5)), IDLE as usize);
        let texts = bench.frame(draw).1;
        bench.click(text(&texts, "Load more").center(), draw);
        assert_eq!(answer(&mut bench, Some(5)), IDLE as usize);
        assert_eq!(bench.store.steam.search.found.next, 2 * IDLE * PAGE);
        // There are games to show again: the list goes on by itself.
        let texts = bench.frame(draw).1;
        bench.click(text(&texts, "Load more").center(), draw);
        assert_eq!(answer(&mut bench, Some(1)), 1);
        assert_eq!(bench.store.steam.search.found.idle, 0);
    }

    #[test]
    fn many_tags_stand_in_further_rows() {
        let mut bench = bench("hades");
        let names: Vec<(u32, String)> = (1..=14).map(|tag| (tag, format!("A tag with number {tag}"))).collect();
        bench.store.tags = Some(Arc::new(Mutex::new(Load::Ready(names.into_iter().collect()))));
        let one = bench.frame(draw).1;
        bench.store.steam.search.find.tags = (1..=14).collect();
        let texts = bench.frame(draw).1;
        // Those over the field are the chips; the same names stand in the column below.
        let field = text(&texts, "Search").top();
        let chips: Vec<Rect> = texts.iter().filter(|t| t.1.starts_with("A tag") && t.0.top() < field).map(|t| t.0).collect();
        assert_eq!(chips.len(), 14);
        assert!(chips.iter().all(|c| c.right() < 1252.0 - 26.0), "{chips:?}");
        let rows: HashSet<i32> = chips.iter().map(|c| c.top().round() as i32).collect();
        assert_eq!(field - text(&one, "Search").top(), 36.0 * (rows.len() - 1) as f32);
        assert!(rows.len() > 1);
    }

    #[test]
    fn a_game_with_few_reviews_has_no_thumb() {
        let drawn = |count: u64| {
            let game = QueryItem { app_id: 1, review_count: count, review_percent: 90, ..Default::default() };
            Bench::new().frame(|_, ui, _, _| _ = result(ui, Rect::from_min_size(Pos2::ZERO, vec2(800.0, ROW)), &game, Mark::None)).0
        };
        assert!(drawn(9).len() < drawn(10).len());
        assert_eq!(drawn(9).len(), drawn(0).len());
    }

    fn text<'a>(texts: &'a [(Rect, String)], text: &str) -> &'a Rect {
        &texts.iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("no {text:?} in {texts:?}")).0
    }

    /// A store on the results of `term`, with the filters of Steam's page there.
    fn bench(term: &str) -> Bench {
        let mut bench = Bench::new();
        let choices = |list: &[(&str, &str)]| list.iter().map(|(v, w)| (v.to_string(), w.to_string())).collect();
        let languages: Vec<(String, String)> = [("schinese", "Simplified Chinese"), ("french", "French"), ("english", "English"), ("spanish", "Spanish"), ("latam", "Latin American Spanish"), ("thai", "Thai"), ("czech", "Czech")].map(|(v, w)| (v.into(), w.into())).into();
        let groups = vec![
            Group { param: "supportedlang", title: "Languages".into(), choices: languages },
            Group { param: "category2", title: "Narrow by feature".into(), choices: choices(&[("22", "Steam Achievements"), ("23", "Steam Cloud")]) },
            Group { param: "deck_compatibility", title: "Steam Deck".into(), choices: choices(&[("3", "Verified"), ("2", "Playable")]) },
            Group { param: "os", title: "System".into(), choices: choices(&[("win", "Windows"), ("linux", "SteamOS + Linux")]) },
        ];
        let done = |groups: &Vec<Group>| Arc::new(Mutex::new(Load::Ready(groups.clone())));
        bench.store.steam.search.groups = Some((bench.store.api.language.clone(), done(&groups)));
        bench.store.steam.search.on = true;
        bench.store.steam.languages = vec!["english".into()];
        bench.store.tags = Some(Arc::new(Mutex::new(Load::Ready([(19, "Action".to_owned()), (21, "Adventure".to_owned())].into()))));
        bench.store.start_search(term.into());
        bench.store.nav_out = None;
        bench
    }

    fn draw(store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx) {
        store.steam_results(ui, ctx);
    }

    #[test]
    fn every_filter_goes_into_the_address_and_back_brings_the_one_before() {
        let mut bench = bench("hades");
        bench.frame(draw);
        // Steam looks for the languages of the account and does not say so in the address.
        assert!(bench.store.steam.search.found.search.is_picked("supportedlang", "english"));
        assert_eq!(bench.store.steam_results_url().as_deref(), Some("https://store.steampowered.com/search/?term=hades"));
        let facts = Facts { tags: vec![(19, 156), (21, 90)], left_out: 12, deck: vec![(3, 17), (2, 26)] };
        (bench.store.steam.search.found.facts, bench.store.steam.search.found.total) = (facts, Some(332));
        let texts = bench.frame(draw).1;
        let line = &texts.iter().find(|t| t.1.starts_with("332 results")).expect("the count").1;
        assert!(line.contains("12 titles"), "{line}");
        assert!(texts.iter().any(|t| t.1 == "156") && texts.iter().any(|t| t.1 == "17") && texts.iter().any(|t| t.1 == "26"), "{texts:?}");

        bench.click(text(&texts, "Verified").center(), draw);
        assert_eq!(bench.store.nav_out.take(), Some(Some("results:term=hades&supportedlang=english&deck_compatibility=3".into())));
        assert!(bench.store.view == View::Search("hades".into()));
        // A folded block opens with a click on its title.
        let texts = bench.frame(draw).1;
        assert!(!texts.iter().any(|t| t.1 == "Steam Cloud"));
        let texts = bench.click(text(&texts, "Narrow by feature").center(), draw).1;
        bench.click(text(&texts, "Steam Cloud").center(), draw);
        let address = bench.store.nav_out.take().flatten().unwrap();
        assert_eq!(address, "results:term=hades&supportedlang=english&category2=23&deck_compatibility=3");
        assert!(bench.store.steam_results_url().unwrap().ends_with("&category2=23&deck_compatibility=3"));

        // Back: the address of the search as it began. Forward: that with the filters.
        extensions::Extension::on_navigate(&mut bench.store, "store", Some("search:hades"));
        assert!(bench.store.steam.search.find.picks.is_empty() && bench.store.nav_out.is_none());
        extensions::Extension::on_navigate(&mut bench.store, "store", Some(&address));
        let found = |bench: &Bench| bench.store.steam.search.find.clone();
        assert!(found(&bench).is_picked("category2", "23") && found(&bench).is_picked("deck_compatibility", "3") && found(&bench).term == "hades");
        // Another word begins without them.
        bench.store.start_search("portal".into());
        assert!(found(&bench).picks.is_empty() && bench.store.steam.search.fresh);
    }

    #[test]
    fn the_page_asks_again_for_the_same_search() {
        let mut bench = bench("hades");
        bench.frame(draw);
        bench.store.steam.search.find.on_sale = true;
        bench.frame(draw);
        bench.store.ask_front();
        assert!(bench.store.front.is_some() && !bench.store.steam.search.found.unasked());
        bench.frame(|store, _, _, ctx| store.reload(ctx));
        assert!(bench.store.front.is_none() && bench.store.steam.search.found.unasked());
        assert_eq!(bench.store.steam_results_url().as_deref(), Some("https://store.steampowered.com/search/?term=hades&specials=1"));
        assert!(matches!(&bench.store.search, Some((words, None)) if words == "hades"));
    }

    #[test]
    fn an_address_with_filters_can_be_the_first_page() {
        let mut bench = Bench::new();
        let address = "results:term=hades&untags=21&supportedlang=french,english&category2=22&deck_compatibility=3";
        extensions::Extension::on_navigate(&mut bench.store, "store", Some(address));
        // The country of the account is known a little later.
        for country in ["us", "fr"] {
            assert!(bench.store.sync_locale_to(country.into()));
            bench.store.steam_is_on(true);
            bench.frame(draw);
        }
        assert_eq!(bench.store.steam_results_url().as_deref(), Some("https://store.steampowered.com/search/?term=hades&untags=21&supportedlang=french%2Cenglish&category2=22&deck_compatibility=3"));
        // A search for everything has tags with numbers too.
        let mut bench = Bench::new();
        extensions::Extension::on_navigate(&mut bench.store, "store", Some("results:"));
        bench.frame(draw);
        assert!(bench.store.steam.search.found.search == Search { adult: bench.store.adult(), ..Default::default() } && bench.store.steam.search.found.page.is_some());
    }

    #[test]
    fn a_tag_can_be_wanted_or_left_out() {
        let mut bench = bench("hades");
        bench.frame(draw);
        bench.store.steam.search.found.facts.tags = vec![(19, 156), (21, 90)];
        let texts = bench.frame(draw).1;
        let row = *text(&texts, "Action");
        // The mark at the right end of the row. Then its name stands at the top, where a click takes it away.
        bench.click(pos2(1252.0 - 26.0 - 17.0, row.center().y), draw);
        assert_eq!(bench.store.nav_out.take(), Some(Some("results:term=hades&untags=19&supportedlang=english".into())));
        let texts = bench.frame(draw).1;
        bench.click(text(&texts, "– Action").center(), draw);
        assert_eq!(bench.store.nav_out.take(), Some(Some("results:term=hades&supportedlang=english".into())));
        let texts = bench.frame(draw).1;
        bench.click(text(&texts, "Adventure").center(), draw);
        assert_eq!(bench.store.steam.search.find.tags, [21]);
        // Without the word all of it goes on.
        bench.store.nav_out = None;
        let texts = bench.frame(draw).1;
        bench.click(text(&texts, "\"hades\"").center(), draw);
        assert_eq!(bench.store.nav_out.take(), Some(Some("results:tags=21&supportedlang=english".into())));
        assert!(bench.store.view == View::Browse);
    }

    #[test]
    fn rows_are_hidden_by_what_the_account_has_wants_or_ignores() {
        let mut bench = bench("game");
        bench.frame(draw);
        let items: Vec<QueryItem> = (1..=4).map(|id| QueryItem { app_id: id, name: format!("Game {id}"), ..Default::default() }).collect();
        for id in 1..=4 {
            bench.store.ratings.lock().unwrap().insert(id, Vec::new());
        }
        bench.store.owned.insert(1);
        bench.store.steam.wished.insert(2);
        bench.state.ignored_apps.insert(3);
        let shown = |bench: &mut Bench| -> Vec<String> {
            let found = &mut bench.store.steam.search.found;
            (found.items, found.total, found.page) = (items.clone(), Some(4), None);
            bench.frame(draw).1.into_iter().map(|t| t.1).filter(|t| t.starts_with("Game ") || t.starts_with("4 ")).collect()
        };
        assert_eq!(shown(&mut bench), ["4 results match your search.", "Game 1", "Game 2", "Game 3", "Game 4"]);
        (bench.store.steam.hide.owned, bench.store.steam.hide.ignored) = (true, true);
        // Steam counts them all the same.
        assert_eq!(shown(&mut bench), ["4 results match your search.", "Game 2", "Game 4"]);
        bench.store.steam.hide.wished = true;
        assert_eq!(shown(&mut bench), ["4 results match your search.", "Game 4"]);
        // The next start and another country keep that.
        let saved = extensions::Extension::save(&bench.store).unwrap();
        bench.store.steam.hide = Default::default();
        extensions::Extension::load(&mut bench.store, &saved);
        bench.store.sync_locale_to("fr".into());
        assert!(bench.store.steam.hide.owned && bench.store.steam.hide.ignored && bench.store.steam.hide.wished);
    }

    #[test]
    fn a_list_of_another_theme_becomes_a_search() {
        let mut bench = Bench::new();
        bench.store.filters = Filters { only_free: true, demos: true, games: false, ..Default::default() };
        bench.store.open(View::Browse);
        bench.store.steam_is_on(true);
        assert_eq!(bench.store.nav_out, Some(Some("results:maxprice=free&category1=10".into())));
        assert!(bench.store.filters == Filters::default());
        // A tag from outside: the address stays what it was.
        extensions::Extension::on_navigate(&mut bench.store, "store", Some("tag:19"));
        bench.store.steam_is_on(true);
        assert_eq!((&bench.store.steam.search.find.tags, &bench.store.nav_out), (&vec![19], &None));
        // The other themes keep their page.
        bench.store.filters.tags = vec![21];
        bench.store.steam_is_on(false);
        assert!(bench.store.filters.tags == [21] && bench.store.steam_results_url().is_none());
    }

    #[test]
    fn many_languages_are_found_by_a_word() {
        let list: Vec<String> = ["French", "German", "Greek", "Thai", "Czech", "Danish", "Latin American Spanish"].map(String::from).into();
        let find = |words: &str, any| matching(list.iter().collect::<Vec<_>>(), words, |l| l, any);
        assert_eq!((find("", false).len(), find("", true).len()), (5, 7));
        assert_eq!(find("span", false), ["Latin American Spanish"]);
    }
}
