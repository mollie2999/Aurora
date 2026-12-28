//! The home of the community in the Steam interface: a child module of
//! `builtin::community_home`. What players share stands on a wall of large and
//! small cards. The activity of friends, a page of its own in Steam, keeps the
//! posts in Aurora's form.

use super::{State as ClientState, *};
use crate::steam::glyphs;
use crate::steam::web_parts as parts;
use crate::steam::web_style as web;
use client::web_pages;
use egui::{Id, Response, Vec2};
use ui::steam_style::{self as s, hex};

/// The widest the page gets, and what stands between two cards.
const WIDE: f32 = 948.0;
const GAP: f32 = 10.0;
/// A small card. A large one is as high as two of them.
const SMALL: Vec2 = Vec2::new(309.0, 356.0);
/// The card over the whole width.
const BROAD: f32 = 498.0;
/// What a card has under its picture.
const FOOT: f32 = 90.0;
/// The black of the cards and their quiet text.
const CARD: Color32 = hex(0x0d131b);
const QUIET: Color32 = hex(0x7a7f85);
/// Blue that stands back, for the line under a name.
const UNDER: Color32 = hex(0x2f89bc);

#[derive(Default)]
pub(super) struct State {
    /// The page shows what friends do, not the wall.
    pub(super) activity: bool,
    people: String,
    /// What is written in the field of the discussions, and their tab.
    topic: String,
    forums: Forums,
    /// Which forums of games, and the words to look for (typed, and used).
    list: usize,
    game: String,
    find: String,
}

/// The tabs of the discussions.
#[derive(Clone, Copy, PartialEq, Default)]
enum Forums {
    #[default]
    Steam,
    Games,
    Tools,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Shared(Section),
    News,
}

impl CommunityHome {
    /// The whole page inside its scroll area. `false`: another theme.
    pub(super) fn steam_page(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        if !ui::steam(t) {
            return false;
        }
        if self.view == View::Discussions {
            self.steam_discussions(ui, t, ctx);
            return true;
        }
        web::ground(ui);
        let top = ui.cursor().top();
        w::centered(ui, WIDE, 20.0, |ui| {
            if self.steam.activity {
                title(ui, t!("Friend Activity"), t!("What your friends have been doing"));
                ui.spacing_mut().item_spacing.y = 16.0;
                self.friends(ui, t, ctx);
            } else {
                self.wall(ui, t, ctx);
            }
            web::end(ui, top, 40.0);
        });
        self.to_top |= to_top(ui, top);
        true
    }

    fn wall(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        title(ui, t!("Community Activity"), t!("Community and official content for all games and software on Steam"));
        self.boxes(ui, t, ctx);
        ui.add_space(29.0);
        // Aurora's news from developers stand where Steam has its tab for news.
        let mut tabs: Vec<(Tab, String)> = Section::ALL.iter().map(|s| (Tab::Shared(*s), match s {
            Section::Artwork => t!("Artwork|steam").to_owned(),
            Section::Workshop => t!("Workshop|steam").to_owned(),
            other => section_label(*other),
        })).collect();
        tabs.insert(6, (Tab::News, t!("News").to_owned()));
        let current = if self.part == Part::Developers { Tab::News } else { Tab::Shared(self.explore_section) };
        match web::word_tabs(ui, current, &tabs) {
            Some(Tab::News) => self.part = Part::Developers,
            Some(Tab::Shared(section)) => {
                self.part = Part::Explore;
                self.explore_section = section;
                self.explore_pages = 1;
            }
            None => {}
        }
        ui.add_space(22.0);
        if self.part == Part::Developers {
            ui.spacing_mut().item_spacing.y = 16.0;
            return self.developers(ui, t, ctx);
        }
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        let mut right = row.right();
        for (recent, label) in [(true, t!("Most Recent")), (false, t!("Most Popular"))] {
            let text = web::cut(ui.painter(), &label.to_uppercase(), w::font(12.0), Color32::PLACEHOLDER, 300.0);
            let rect = Rect::from_min_max(pos2((right - text.size().x - 32.0).round(), row.top()), pos2(right, row.top() + 22.0));
            let resp = web::spot(ui, ("order", recent), rect, label);
            let on = self.explore_recent == recent;
            let (from, to, ink) = if on { (hex(0x21658a), hex(0x17455f), hex(0x9fd3f1)) } else { (hex(0x2d2d2d), hex(0x232323), hex(0xe2e2e2)) };
            ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
            w::gradient(ui.painter(), rect.shrink(if on { 0.0 } else { 1.0 }), from, to, false);
            s::galley(ui.painter(), rect.center(), Align::Center, text, w::mix(ink, Color32::WHITE, web::over(ui, &resp)));
            if resp.clicked() && !on {
                self.explore_recent = recent;
                self.explore_pages = 1;
            }
            right = rect.left() - 4.0;
        }
        s::line(ui.painter(), pos2(right - 9.0, row.top() + 10.0), Align::Max, t!("Viewing"), w::font(14.0), hex(0x969696));
        self.explore(ui, t, ctx);
    }

    /// Games to go on from, and the two fields to look for a hub or a person.
    fn boxes(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 220.0), Sense::hover());
        let k = row.width() / WIDE;
        let left = row.with_max_x(row.left() + (626.0 * k).round());
        let right = row.with_min_x(row.right() - (313.0 * k).round());
        for rect in [left, right] {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(102));
        }
        let caption = |ui: &Ui, x: f32, y: f32, text: &str| s::line(ui.painter(), pos2(x, row.top() + y), Align::Min, &text.to_uppercase(), w::font(11.0), web::GREY);
        let state = ctx.state;
        if state.steam_id != 0 && !state.player_games.contains_key(&state.steam_id) {
            let (me, language) = (state.steam_id, i18n::language().steam_name().to_owned());
            self.send(ctx, "player-games".into(), || Command::LoadPlayerGames { steam_id: me, language });
        }
        let played: Vec<(AppId, String, String)> = my_games(state, ctx.local)
            .into_iter()
            .take(4)
            .map(|(id, name)| {
                let hours = state.player_games.get(&state.steam_id).and_then(|r| r.as_ref().ok()).and_then(|l| l.iter().find(|g| g.app_id == id)).map_or(0, |g| g.playtime_2weeks);
                (id, name.to_owned(), if hours > 0 { t!("{time} past 2 weeks", time = ui::playtime(hours.into())) } else { t!("Community Hub|store").to_owned() })
            })
            .collect();
        let seen: Vec<(AppId, String, String)> = hub::seen().into_iter().filter_map(|id| Some((id, state.app_name(id)?.to_owned(), t!("Community Hub|store").to_owned()))).take(4).collect();
        let mut go = None;
        for (x, name, games) in [(10.0, t!("Your recently played games"), &played), (313.0, t!("Recently viewed hubs"), &seen)] {
            if games.is_empty() {
                continue;
            }
            let x = left.left() + x * k;
            caption(ui, x, 17.5, name);
            for (i, (id, name, under)) in games.iter().enumerate() {
                let slot = Rect::from_min_size(pos2(x, row.top() + 36.0 + 46.0 * i as f32), vec2(292.0 * k, 28.0));
                let resp = web::spot(ui, ("game", x as i32, i), slot, name);
                let icon = slot.with_max_x(slot.left() + 28.0);
                game_icon(ui, t, state, *id, icon);
                let k = web::over(ui, &resp);
                let p = ui.painter();
                let room = slot.width() - 36.0;
                let color = w::mix(hex(0xdadada), Color32::WHITE, k);
                s::galley(p, slot.min + vec2(33.0, 7.0), Align::Min, web::cut(p, name, w::font(13.0), color, room), color);
                let color = w::mix(UNDER, web::LINK, k);
                s::galley(p, slot.min + vec2(33.0, 22.5), Align::Min, web::cut(p, under, w::font(12.0), color, room), color);
                if resp.clicked() {
                    go = Some(*id);
                }
            }
        }
        if let Some(id) = go {
            ctx.navigate("hub", Some(id.to_string()));
        }

        let x = right.left() + 10.0;
        caption(ui, x, 17.5, t!("Find hubs"));
        let resp = field(ui, "steam-community-hubs", pos2(x, row.top() + 36.0), right.width() - 20.0, &mut self.search, t!("Search for products"));
        if !self.search.trim().is_empty() {
            let state = ctx.state;
            let mut matches = game_matches(state, ctx.local, &self.search, 8);
            // Then games that are not in the library, from the store.
            let now = ui.input(|i| i.time);
            let (found, loading) = ctx
                .with_ext::<crate::builtin::store::Store, _>("store", |store, ctx| (store.suggestions_for(ctx, &self.search, now).unwrap_or_default(), store.suggestions_loading(&self.search)))
                .unwrap_or_default();
            // While Steam looks, the store still has the answer to the words before.
            if !loading {
                add_games(&mut matches, &found, 8);
            }
            if resp.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && let Some((app, _)) = matches.first()
            {
                ctx.navigate("hub", Some(app.to_string()));
                self.search.clear();
            }
            if !(loading && matches.is_empty()) {
                egui::Area::new(Id::unique("steam-community-found")).order(egui::Order::Foreground).fixed_pos(resp.rect.left_bottom() + vec2(-6.0, 4.0)).show(ui.ctx(), |ui| {
                    search_menu(ui, t, ctx, &mut self.search, right.width() - 20.0, &matches);
                });
            }
        }
        ui.painter().hline(x..=right.right() - 10.0, row.top() + 100.5, Stroke::new(1.0, Color32::BLACK));
        caption(ui, x, 145.0, t!("Search for people"));
        let resp = field(ui, "steam-community-people", pos2(x, row.top() + 163.0), right.width() - 20.0, &mut self.steam.people, t!("Search for community members"));
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.steam.people.trim().is_empty() {
            // Steam looks for people on its page only.
            crate::links::open_http(&crate::links::with_query("https://steamcommunity.com/search/users/", &[("text", self.steam.people.trim())]).replace('?', "#"));
        }
    }
}

/// Fill `games` up to `max` with those of the store that it does not have.
fn add_games<'a>(games: &mut Vec<(AppId, &'a str)>, found: &'a [store::Item], max: usize) {
    for item in found {
        if games.len() < max && games.iter().all(|g| g.0 != item.app_id) {
            games.push((item.app_id, &item.name));
        }
    }
}

impl CommunityHome {
    /// The front page of the discussions: how to behave, a search, then tabs
    /// with Steam's own forums, those of games and those of tools.
    fn steam_discussions(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) {
        let state = ctx.state;
        if state.steam_id != 0 && !state.player_games.contains_key(&state.steam_id) {
            let (me, language) = (state.steam_id, i18n::language().steam_name().to_owned());
            self.send(ctx, "player-games".into(), || Command::LoadPlayerGames { steam_id: me, language });
        }
        let top = ui.cursor().top();
        w::centered(ui, WIDE, 20.0, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let all = ui.available_rect_before_wrap();
            let k = all.width() / WIDE;
            const BLUE: Color32 = hex(0x66c0f4);

            // How to go about it, at the left.
            let place = Rect::from_min_max(all.min + vec2(5.0, 20.0), pos2(all.left() + (621.0 * k).round(), f32::INFINITY));
            let mut intro = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(Layout::top_down(Align::Min)));
            intro.spacing_mut().item_spacing = Vec2::ZERO;
            web::paragraph(&mut intro, t!("Welcome to the Steam Discussions"), w::font(24.0), 28.0, BLUE, 0);
            intro.add_space(14.0);
            for (head, rest) in [
                (t!("Everyone is invited!|steam"), t!("The Steam discussions are for everyone, new and advanced users alike!")),
                (t!("Searching is key!|steam"), t!("Before you post a question, use the search of the forums to see whether your topic has already been covered.")),
                (t!("Do not start flame wars!"), t!("If someone behaves in a way that hurts the discussion (spamming, harassment, etc.), report the post and it will be looked at.")),
            ] {
                let text = |color| egui::TextFormat { line_height: Some(16.0), ..egui::TextFormat::simple(w::font(14.0), color) };
                let mut job = egui::text::LayoutJob::single_section(format!("{head} "), text(web::TEXT));
                job.append(rest, 0.0, text(web::GREY));
                job.wrap.max_width = intro.available_width();
                let galley = intro.painter().layout_job(job);
                let (rect, _) = intro.allocate_exact_size(galley.size(), Sense::hover());
                intro.painter().galley(rect.min, galley, web::TEXT);
                intro.add_space(14.0);
            }
            let (frame, _) = intro.allocate_exact_size(vec2(296.0, 46.0), Sense::hover());
            let search = parts::search_box_at(&mut intro, "discussions", frame, &mut self.steam.topic, t!("Search discussions"));
            if search && !self.steam.topic.trim().is_empty() {
                // Aurora has no page for the topics that are found.
                crate::links::open_http(&crate::links::with_query("https://steamcommunity.com/discussions/search/", &[("q", self.steam.topic.trim())]));
            }

            let side = Rect::from_min_max(pos2(all.right() - (295.0 * k).round(), all.top() + 10.0), pos2(all.right(), all.top() + 144.0));
            w::gradient(ui.painter(), side, hex(0x121924), hex(0x0b1017), true);
            s::line(ui.painter(), side.min + vec2(14.0, 17.5), Align::Min, &t!("Links & Resources").to_uppercase(), w::font(12.0), hex(0x61696d));
            ui.painter().hline(side.x_range().shrink(5.0), side.top() + 36.5, Stroke::new(1.0, hex(0x1e323f)));
            for (y, sign, label, url) in [
                (66.0, "?", t!("View Discussion Guidelines"), "https://help.steampowered.com/faqs/view/4045-USHJ-3810"),
                (98.0, "i", t!("View Online Conduct Rules"), "https://store.steampowered.com/online_conduct/"),
            ] {
                let at = side.min + vec2(14.0, y);
                ui.painter().circle_stroke(at + vec2(8.0, 0.0), 7.3, Stroke::new(1.3, hex(0xe1e1e1)));
                s::line(ui.painter(), at + vec2(8.0, 0.0), Align::Center, sign, w::font_bold(11.0), hex(0xe1e1e1));
                let text = web::cut(ui.painter(), label, w::font(14.0), Color32::PLACEHOLDER, side.width() - 50.0).text().to_owned();
                if web::link_at(ui, label, at + vec2(22.0, 0.0), &text, w::font(14.0), hex(0xe1e1e1)).clicked() {
                    crate::links::open_http(url);
                }
            }
            ui.allocate_rect(all.with_max_y(intro.min_rect().bottom().max(side.bottom())), Sense::hover());

            ui.add_space(27.0);
            self.forum_tabs(ui);
            let language = i18n::language().steam_name().to_owned();
            let request = match self.steam.forums {
                Forums::Games => web_pages::Request::GameForums { list: LISTS[self.steam.list % LISTS.len()], text: self.steam.find.clone(), language },
                _ => web_pages::Request::Forums { language },
            };
            let page = state.web_pages.get(&request);
            if page.is_none() && hub::page_wanted(&request) {
                ctx.send(Command::WebPage(request.clone()));
            }
            let mut go = None;
            if self.steam.forums == Forums::Steam {
                if recent_forums(ui, t, state, ctx.local, &mut go) {
                    self.steam.forums = Forums::Games;
                }
            }
            if self.steam.forums == Forums::Games {
                self.pick_forums(ui);
            }
            match page {
                None => {
                    ui.add_space(20.0);
                    w::loading(ui, t, t!("Loading…"));
                }
                Some(Err(e)) => {
                    ui.add_space(20.0);
                    web::paragraph(ui, &i18n::tr_dyn(e), w::font(14.0), 22.0, web::GREY, 0);
                    ui.add_space(10.0);
                    if web::button(ui, t!("Try again"), web::Look::Tint).clicked() {
                        ctx.send(Command::WebPage(request));
                    }
                }
                Some(Ok(web_pages::Page::Forums(index))) => {
                    let (title, forums) = if self.steam.forums == Forums::Tools { (t!("Tools & Servers"), &index.tools) } else { (t!("Steam Forums"), &index.steam) };
                    forum_index(ui, title, forums, &index.features, &mut go);
                }
                Some(Ok(web_pages::Page::GameForums(games))) => game_forums(ui, t, games, &mut go),
                Some(Ok(_)) => {}
            }
            if let Some(action) = go.and_then(|url: String| crate::links::web_action(&url)) {
                ctx.act(action);
            }
            web::end(ui, top, 40.0);
        });
    }
}

impl CommunityHome {
    /// The three tabs: the current one is lit and stands on the blue line.
    fn forum_tabs(&mut self, ui: &mut Ui) {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 39.0), Sense::hover());
        let mut x = row.left();
        for (i, (tab, label)) in [(Forums::Steam, t!("Steam Forums")), (Forums::Games, t!("Game Forums")), (Forums::Tools, t!("Tools & Servers"))].into_iter().enumerate() {
            let on = self.steam.forums == tab;
            let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), Color32::PLACEHOLDER);
            let rect = Rect::from_min_max(pos2(x, row.top() + if on { 0.0 } else { 4.0 }), pos2(x + text.size().x.round() + if on { 38.0 } else { 24.0 }, row.top() + if on { 34.0 } else { 33.0 }));
            let resp = web::spot(ui, ("forums", i), rect, label);
            let corners = CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 };
            if on {
                w::gradient_rounded(ui.painter(), rect, hex(0x5aa9d6), hex(0x417b9c), false, corners);
            } else {
                ui.painter().rect_filled(rect, corners, w::mix(hex(0x0e151e), hex(0x35526b), web::over(ui, &resp)));
            }
            s::galley(ui.painter(), pos2(rect.center().x, row.top() + 18.0), Align::Center, text, if on { Color32::WHITE } else { hex(0xdadada) });
            if resp.clicked() {
                self.steam.forums = tab;
            }
            x = rect.right() + if on { 3.5 } else { 4.0 };
        }
        ui.painter().rect_filled(row.with_min_y(row.bottom() - 5.0), CornerRadius::ZERO, hex(0x417b9c));
    }

    /// Which games to list: one of Steam's lists, or a search for a game.
    fn pick_forums(&mut self, ui: &mut Ui) {
        ui.add_space(20.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let names = [t!("Most Popular (this week)"), t!("Your Recently Played Games"), t!("My Games|forums"), t!("Wishlist"), t!("Recommended|forums"), t!("Your Recently Viewed Hubs")];
        let words = ui.painter().layout_no_wrap(t!("Browse Hubs by").to_owned(), w::font(14.0), web::GREY);
        let place = Rect::from_min_size(row.min + vec2(12.0 + words.size().x + 16.0, 8.0), vec2(271.0, 32.0));
        let band = row.with_max_x(place.right() + 7.0);
        ui.painter().rect_filled(band, CornerRadius::ZERO, Color32::from_black_alpha(51));
        s::galley(ui.painter(), pos2(row.left() + 12.0, place.center().y), Align::Min, words, hex(0x8f98a0));
        let shown = names[self.steam.list % names.len()];
        let resp = web::spot(ui, "game-list", place, shown);
        ui.painter().rect_filled(place, CornerRadius::same(3), w::mix(hex(0x424242), hex(0x5a5a5a), web::over(ui, &resp)));
        parts::frame(ui.painter(), place, hex(0x535455), 3);
        let text = web::cut(ui.painter(), &shown.to_uppercase(), w::font(12.0), Color32::WHITE, place.width() - 28.0);
        s::galley(ui.painter(), place.center() - vec2(5.0, 0.0), Align::Center, text, Color32::WHITE);
        s::arrow_down(ui.painter(), place.right_center() - vec2(13.0, 0.0), Color32::WHITE);
        let frame = egui::Frame::NONE.fill(hex(0x3d4450)).inner_margin(egui::Margin::ZERO);
        egui::Popup::menu(&resp).frame(frame).gap(0.0).width(place.width()).show(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for (i, name) in names.iter().enumerate() {
                if parts::select_row(ui, name, i == self.steam.list) {
                    (self.steam.list, self.steam.find) = (i, String::new());
                    self.steam.game.clear();
                }
            }
        });
        let search = Rect::from_min_size(pos2(band.right() + 16.0, row.top()), vec2(296.0, 46.0));
        if parts::search_box_at(ui, "game-forums", search, &mut self.steam.game, t!("Search by game")) {
            self.steam.find = self.steam.game.trim().to_owned();
        }
        ui.add_space(32.0);
    }
}

/// Steam's names for its lists of forums.
const LISTS: [&str; 6] = ["popular", "recent", "allowned", "wishlist", "recommended", "visited"];

/// A forum in a box of 42: picture, name and how many topics it has.
fn forum_box(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, name: &str, topics: Option<u64>, picture: impl FnOnce(&Ui, Rect)) -> bool {
    let resp = web::spot(ui, id, rect, name);
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, w::mix(hex(0x273b52), hex(0x3d5f82), k));
    let frame = Rect::from_min_size(rect.min + vec2(3.0, 3.0), Vec2::splat(36.0));
    w::gradient(ui.painter(), frame, hex(0x6a6a6a), hex(0x555555), false);
    picture(ui, frame.shrink(2.0));
    let color = w::mix(hex(0xe1e1e1), Color32::WHITE, k);
    let room = rect.width() - 60.0;
    let y = if topics.is_some() { rect.top() + 11.5 } else { rect.center().y };
    s::galley(ui.painter(), pos2(rect.left() + 47.0, y), Align::Min, web::cut(ui.painter(), name, w::font_bold(14.0), color, room), color);
    if let Some(n) = topics {
        let grey = hex(0x939393);
        s::galley(ui.painter(), pos2(rect.left() + 47.0, rect.top() + 27.5), Align::Min, web::cut(ui.painter(), &t!("{n} topic(s)", n = parts::count(n)), w::font(14.0), grey, room), grey);
    }
    resp.clicked()
}

/// The forums of the games played last, three to a row. True when the link to
/// more of them was clicked.
fn recent_forums(ui: &mut Ui, t: &Theme, state: &ClientState, local: &local::LocalState, go: &mut Option<String>) -> bool {
    let games = my_games(state, local);
    if games.is_empty() {
        return false;
    }
    ui.add_space(11.0);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
    s::line(ui.painter(), head.min + vec2(0.0, 20.0), Align::Min, t!("Forums for your recent games"), w::font(18.0), parts::HEAD);
    let more = t!("More game forums").to_uppercase();
    let room = ui.painter().layout_no_wrap(more.clone(), w::font(11.0), web::LINK).size().x;
    let more = web::link_at(ui, "more-forums", head.right_top() + vec2(-room, 20.0), &more, w::font(11.0), hex(0x417a9b)).clicked();
    let wide = ((ui.available_width() - 40.0) / 3.0).floor();
    for (r, row) in games.iter().take(6).collect::<Vec<_>>().chunks(3).enumerate() {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        for (i, (app, name)) in row.iter().enumerate() {
            let rect = Rect::from_min_size(line.min + vec2(i as f32 * (wide + 20.0), 0.0), vec2(wide, 42.0));
            if forum_box(ui, ("recent", r, i), rect, name, None, |ui, at| game_icon(ui, t, state, *app, at)) {
                *go = Some(format!("https://steamcommunity.com/app/{app}/discussions/"));
            }
            glyphs::paint(ui, Rect::from_center_size(rect.right_center() - vec2(19.0, 0.0), Vec2::splat(15.0)), glyphs::ENVELOPE, parts::HEAD);
        }
    }
    let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
    ui.painter().hline(rule.x_range(), rule.bottom() - 0.5, Stroke::new(1.0, hex(0x3b4a58)));
    more
}

/// Forums as a table: name, last post and topics. The forums about features of
/// Steam stand in a black column at the right.
fn forum_index(ui: &mut Ui, title: &str, forums: &[web_pages::ForumLine], features: &[web_pages::ForumLine], go: &mut Option<String>) {
    let all = ui.available_rect_before_wrap();
    let k = all.width() / WIDE;
    let right = Rect::from_min_size(all.min + vec2(627.0 * k, 12.0), vec2(321.0 * k, 50.0 + 52.0 * features.len() as f32));
    let table = (608.0 * k).round();
    let (head, _) = ui.allocate_exact_size(vec2(table, 75.0), Sense::hover());
    let p = ui.painter().clone();
    s::line(&p, head.min + vec2(0.0, 23.0), Align::Min, title, w::font(24.0), parts::HEAD);
    let y = head.top() + 62.0;
    let (last, topics) = (head.left() + 452.0 * k, head.left() + 592.0 * k);
    for (x, align, text) in [(head.left(), Align::Min, t!("Forum|column")), (last, Align::Max, t!("Last Post")), (topics, Align::Max, t!("Discussions"))] {
        s::line(&p, pos2(x, y), align, &text.to_uppercase(), w::font(11.0), hex(0xa6a4a1));
    }
    for (i, forum) in forums.iter().enumerate() {
        let (rect, _) = ui.allocate_exact_size(vec2(table, 69.0), Sense::hover());
        let rect = rect.with_max_y(rect.bottom() - 2.0);
        let resp = web::spot(ui, ("forum", i), rect, &forum.name);
        p.rect_filled(rect, CornerRadius::ZERO, w::mix(hex(0x273b52), hex(0x3d5f82), web::over(ui, &resp)));
        glyphs::paint(ui, Rect::from_center_size(rect.left_center() + vec2(22.0, 0.0), Vec2::splat(15.0)), glyphs::ENVELOPE, parts::HEAD);
        let name = hex(0xe1e1e1);
        s::galley(&p, rect.left_center() + vec2(44.0, 0.0), Align::Min, web::cut(&p, &forum.name, w::font_bold(14.0), name, 260.0 * k), name);
        if forum.last_post > 0 {
            s::line(&p, pos2(last, rect.center().y), Align::Max, &parts::stamp(forum.last_post), w::font(14.0), hex(0xd2d2d2));
        }
        s::line(&p, pos2(topics, rect.center().y), Align::Max, &parts::count(forum.topics), w::font(14.0), hex(0xd2d2d2));
        if resp.clicked() {
            *go = Some(forum.url.clone());
        }
    }
    if !features.is_empty() {
        p.rect_filled(right, CornerRadius::ZERO, Color32::from_black_alpha(51));
        s::galley(&p, right.min + vec2(16.0, 21.5), Align::Min, web::cut(&p, &t!("Steam feature discussions").to_uppercase(), w::font(11.0), hex(0xa6a4a1), right.width() - 24.0), hex(0xa6a4a1));
        for (i, forum) in features.iter().enumerate() {
            let rect = Rect::from_min_size(right.min + vec2(16.0, 36.0 + 52.0 * i as f32), vec2(right.width() - 35.0, 42.0));
            let paint = |ui: &Ui, at: Rect| {
                if let Some(url) = &forum.picture {
                    w::paint_cover(ui, at, url, CornerRadius::ZERO);
                }
            };
            if forum_box(ui, ("feature", i), rect, &forum.name, Some(forum.topics), paint) {
                *go = Some(forum.url.clone());
            }
        }
    }
    let bottom = ui.cursor().top().max(right.bottom());
    ui.allocate_rect(all.with_min_y(ui.cursor().top()).with_max_y(bottom), Sense::hover());
}

/// Forums of games one under the other, each with its newest topics.
fn game_forums(ui: &mut Ui, t: &Theme, games: &[web_pages::GameForum], go: &mut Option<String>) {
    let wide = (640.0 * ui.available_width() / WIDE).round();
    let dark = Color32::from_black_alpha(102);
    if games.is_empty() {
        let (none, _) = ui.allocate_exact_size(vec2(wide, 60.0), Sense::hover());
        s::line(ui.painter(), none.left_center(), Align::Min, t!("No forums found"), w::font(14.0), web::GREY);
    }
    for (i, game) in games.iter().enumerate() {
        let url = format!("https://steamcommunity.com/app/{}/discussions/", game.app_id);
        let (head, _) = ui.allocate_exact_size(vec2(wide, 67.0), Sense::hover());
        ui.painter().rect_filled(head, CornerRadius::ZERO, dark);
        let resp = web::spot(ui, ("game", i), head.with_max_x(head.right() - 130.0), &game.name);
        let logo = Rect::from_min_size(head.min + vec2(9.0, 11.0), vec2(120.0, 45.0));
        let header = art::header(game.app_id);
        if !w::paint_cover_first(ui, logo, &[game.picture.as_deref().unwrap_or(&header), &header], CornerRadius::ZERO) {
            ui.painter().rect_filled(logo, CornerRadius::ZERO, t.raised);
        }
        let color = w::mix(hex(0xebebeb), web::LINK, web::over(ui, &resp));
        s::galley(ui.painter(), head.min + vec2(142.0, 33.0), Align::Min, web::cut(ui.painter(), &game.name, w::font(14.0), color, wide - 142.0 - 130.0), color);
        if game.topics > 0 {
            s::line(ui.painter(), head.right_top() + vec2(-9.0, 25.0), Align::Max, &parts::count(game.topics), w::font(14.0), hex(0xe1e1e1));
            s::line(ui.painter(), head.right_top() + vec2(-9.0, 42.0), Align::Max, t!("discussion threads"), w::font(12.0), hex(0x8e8e8e));
        }
        if resp.clicked() {
            *go = Some(url.clone());
        }
        ui.add_space(2.0);
        if game.newest.is_empty() {
            ui.add_space(8.0);
            continue;
        }
        let mut list = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(ui.cursor().min, vec2(wide, 50.0 * game.newest.len() as f32))));
        list.spacing_mut().item_spacing = Vec2::ZERO;
        for topic in &game.newest {
            if hub::topic_row(&mut list, topic).clicked() {
                *go = Some(topic.url.clone());
            }
            list.add_space(2.0);
        }
        ui.allocate_rect(list.min_rect(), Sense::hover());
        let (foot, _) = ui.allocate_exact_size(vec2(wide, 28.0), Sense::hover());
        ui.painter().rect_filled(foot, CornerRadius::ZERO, dark);
        let label = t!("View all").to_uppercase();
        let long = ui.painter().layout_no_wrap(label.clone(), w::font(11.0), Color32::WHITE).size().x;
        if web::link_at(ui, ("all", i), pos2(foot.right() - 10.0 - long, foot.center().y), &label, w::font(11.0), hex(0xebebeb)).clicked() {
            *go = Some(url);
        }
        ui.add_space(32.0);
    }
}

/// The small picture of a game: its icon, else its wide picture.
fn game_icon(ui: &Ui, t: &Theme, state: &ClientState, app: AppId, rect: Rect) {
    let own = state.apps.as_ref().and_then(|a| a.get(&app)).and_then(|a| a.icon.as_ref()).map(|hash| art::icon(app, hash));
    let header = art::header(app);
    if !w::paint_cover_first(ui, rect, &[own.as_deref().unwrap_or(&header), &header], CornerRadius::ZERO) {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, t.raised);
    }
}

/// The title of a community page with a line under it, 97 high.
fn title(ui: &mut Ui, text: &str, under: &str) {
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 97.0), Sense::hover());
    let p = ui.painter();
    s::galley(p, head.min + vec2(0.0, 38.0), Align::Min, web::cut(p, text, w::font(26.0), Color32::WHITE, head.width()), Color32::WHITE);
    s::galley(p, head.min + vec2(0.0, 71.0), Align::Min, web::cut(p, under, w::font(16.0), web::GREY, head.width()), web::GREY);
}

/// A field of 30 with a magnifier at its right end.
fn field(ui: &mut Ui, id: &str, min: egui::Pos2, width: f32, value: &mut String, hint: &str) -> Response {
    let rect = Rect::from_min_size(min, vec2(width, 30.0));
    ui.painter().rect_filled(rect, CornerRadius::same(2), hex(0x0f1c2b));
    ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(2), hex(0x2a3f5a));
    glyphs::paint(ui, Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), Vec2::splat(16.0)), glyphs::SEARCH, hex(0xd6d7d8));
    web::entry(ui, Id::unique(id), rect.shrink2(vec2(6.0, 1.0)).with_max_x(rect.right() - 34.0), value, (hint, web::HINT))
}

/// The button at the lower right corner that leads back to the top. `top`: where the page begins.
fn to_top(ui: &Ui, top: f32) -> bool {
    let window = ui.clip_rect();
    if window.top() - top < 400.0 {
        return false;
    }
    let label = t!("Back to top");
    let text = web::cut(ui.painter(), label, w::font(14.0), Color32::PLACEHOLDER, 300.0);
    let size = vec2((text.size().x + 43.0).round(), 33.0);
    let rect = Rect::from_min_size(window.max - size - vec2(24.0, 0.0), size);
    let resp = web::spot(ui, "top", rect, label);
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, hex(0x57749e));
    w::gradient(ui.painter(), rect.shrink2(vec2(1.0, 0.0)).with_min_y(rect.top() + 1.0), w::mix(hex(0x445b7c), web::LINK, 0.3 * k), w::mix(hex(0x374963), web::LINK, 0.3 * k), false);
    s::galley(ui.painter(), rect.center(), Align::Center, text, w::mix(hex(0xdce0e4), Color32::WHITE, k));
    resp.clicked()
}

/// Where the cards of a wall `wide` points wide go: a large one with two
/// small ones at its right, one over the whole width, then a large one with
/// the small ones at its left, and again. Returns their places and the height.
fn places(count: usize, wide: f32) -> (Vec<Rect>, f32) {
    let small = vec2((SMALL.x * wide / WIDE).floor(), SMALL.y);
    let large = vec2(wide - small.x - GAP, 2.0 * SMALL.y + GAP);
    let mut out = Vec::with_capacity(count);
    let mut y = 0.0;
    let mut turned = false;
    while out.len() < count {
        let left = count - out.len();
        // Fewer than three would leave a hole beside the large card.
        if left >= 3 {
            let (at, beside) = if turned { (small.x + GAP, 0.0) } else { (0.0, large.x + GAP) };
            out.push(Rect::from_min_size(pos2(at, y), large));
            out.push(Rect::from_min_size(pos2(beside, y), small));
            out.push(Rect::from_min_size(pos2(beside, y + small.y + GAP), small));
            y += large.y + GAP;
            turned = !turned;
        }
        if out.len() < count {
            out.push(Rect::from_min_size(pos2(0.0, y), vec2(wide, BROAD)));
            y += BROAD + GAP;
        }
    }
    (out, y)
}

/// What players share, on the wall. Returns what was clicked.
pub(super) fn wall(ui: &mut Ui, t: &Theme, state: &ClientState, posts: &[&Post]) -> Option<post::Click> {
    // A wide picture for the cards that need one: the others are for posts without.
    let posts: Vec<&&Post> = posts.iter().filter(|p| post::showable(p)).collect();
    let (rects, height) = places(posts.len(), ui.available_width());
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let near = ui.clip_rect().expand2(vec2(0.0, 600.0));
    let mut click = None;
    for (i, (rect, post)) in rects.into_iter().zip(posts).enumerate() {
        let rect = rect.translate(area.min.to_vec2());
        if near.intersects(rect)
            && let Some(clicked) = card(ui, t, state, i, rect, post)
        {
            click = Some(clicked);
        }
    }
    click
}

fn card(ui: &mut Ui, t: &Theme, state: &ClientState, i: usize, rect: Rect, post: &Post) -> Option<post::Click> {
    let game = if post.game.is_empty() { state.app_name(post.app_id).unwrap_or_default() } else { &post.game };
    let name = if post.title.is_empty() { game } else { &post.title };
    let resp = web::spot(ui, ("card", i), rect, name);
    let k = web::over(ui, &resp);
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::ZERO, CARD);
    let picture = Rect::from_min_max(rect.min + vec2(6.0, 6.0), pos2(rect.right() - 6.0, rect.bottom() - FOOT));
    let wants_text = matches!(post.kind, PostKind::Review | PostKind::Status | PostKind::Discussion | PostKind::Other);
    match post.images.first().filter(|_| !wants_text) {
        Some(url) => {
            if !w::paint_cover(ui, picture, url, CornerRadius::ZERO) {
                w::skeleton(ui, t, picture, CornerRadius::ZERO);
            }
            p.rect_filled(picture, CornerRadius::ZERO, Color32::from_white_alpha((14.0 * k) as u8));
        }
        None => words(ui, picture, post),
    }
    if matches!(post.kind, PostKind::Video | PostKind::Broadcast) {
        p.circle_filled(picture.center(), 28.0, Color32::from_black_alpha(160));
        s::play_glyph(&p, Rect::from_center_size(picture.center() + vec2(2.0, 0.0), Vec2::splat(24.0)), Color32::WHITE);
    }
    if post.live {
        let badge = Rect::from_min_size(picture.min + vec2(8.0, 8.0), vec2(58.0, 20.0));
        p.rect_filled(badge, CornerRadius::ZERO, Color32::from_black_alpha(220));
        p.circle_filled(badge.left_center() + vec2(10.0, 0.0), 4.0, hex(0xc94a4a));
        s::line(&p, badge.left_center() + vec2(20.0, 0.0), Align::Min, t!("LIVE"), w::font(12.0), Color32::WHITE);
    }
    // The counts at the right, the caption gets what they leave.
    let y = rect.bottom() - 74.0;
    let mut right = rect.right() - 6.0;
    for (n, glyph, color) in [(post.comments, glyphs::BUBBLE, hex(0x9a9ea3)), (post.votes_up, glyphs::THUMB, hex(0x8fc8ec))] {
        if n > 0 {
            let left = s::line(&p, pos2(right, y), Align::Max, &web::count(n.into()), w::font(14.0), color).left();
            glyphs::paint(ui, Rect::from_center_size(pos2(left - 11.0, y), Vec2::splat(14.0)), glyph, color);
            right = left - 26.0;
        }
    }
    let caption = web::cut(&p, &post.title, w::font(12.0), w::mix(QUIET, hex(0xc4c9ce), k), right - rect.left() - 16.0);
    s::galley(&p, pos2(rect.left() + 6.0, y), Align::Min, caption, QUIET);
    p.hline(rect.x_range(), rect.bottom() - 43.5, Stroke::new(1.0, hex(0x272f38)));
    let mut click = None;
    if post.app_id != 0 && !game.is_empty() {
        let text = web::cut(&p, game, w::font(13.0), QUIET, rect.width() - 12.0).text().to_owned();
        if web::link_at(ui, ("card-game", i), pos2(rect.left() + 6.0, rect.bottom() - 21.0), &text, w::font(13.0), QUIET).clicked() {
            click = Some(post::Click::Hub(post.app_id));
        }
    }
    let who = if post.author_name.is_empty() { state.personas.get(&post.author).map_or("", |p| &p.name) } else { &post.author_name };
    let resp = if who.is_empty() { resp } else { resp.on_hover_text(t!("by {name}", name = who)) };
    click.or_else(|| resp.clicked().then(|| post::open_target(post)).flatten())
}

/// A post that is text: the verdict of a review, a title, and as much of the text as fits.
fn words(ui: &mut Ui, area: Rect, post: &Post) {
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(10.0)).layout(Layout::top_down(Align::Min)));
    ui.set_clip_rect(area.intersect(ui.clip_rect()));
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    if post.kind == PostKind::Review {
        let good = post.recommended.unwrap_or(true);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(head, CornerRadius::ZERO, hex(0x111a24));
        let thumb = head.with_max_x(head.left() + 40.0);
        p.rect_filled(thumb, CornerRadius::ZERO, if good { hex(0x174766) } else { hex(0x4a2a24) });
        glyphs::paint(&ui, thumb.shrink(8.0), if good { glyphs::THUMB } else { glyphs::THUMB_DOWN }, if good { hex(0x66c0f4) } else { hex(0xc35c2c) });
        s::line(p, head.min + vec2(48.0, 13.0), Align::Min, if good { t!("Recommended|review") } else { t!("Not Recommended") }, w::font(15.0), hex(0xd6d7d8));
        s::galley(p, head.min + vec2(48.0, 30.0), Align::Min, web::cut(p, &post.hours, w::font(11.0), web::GREY, head.width() - 54.0), web::GREY);
        ui.add_space(12.0);
    } else if !post.title.is_empty() {
        web::paragraph(&mut ui, &post.title, w::font(16.0), 22.0, Color32::WHITE, 2);
        ui.add_space(8.0);
    }
    let rows = (ui.available_height() / 18.0).floor().max(1.0) as usize;
    web::paragraph(&mut ui, &post.text, w::font(13.0), 18.0, hex(0xacb2b8), rows);
}

#[cfg(test)]
mod layout {
    use super::*;

    #[test]
    fn the_wall_has_no_hole_and_no_overlap() {
        let (rects, _) = places(3, WIDE);
        assert_eq!(rects[0], Rect::from_min_size(pos2(0.0, 0.0), vec2(629.0, 722.0)));
        assert_eq!(rects[1], Rect::from_min_size(pos2(639.0, 0.0), SMALL));
        assert_eq!(rects[2].top(), 366.0);
        for count in 0..20 {
            let (rects, height) = places(count, WIDE);
            assert_eq!(rects.len(), count);
            for (i, a) in rects.iter().enumerate() {
                assert!(a.bottom() <= height && a.right() <= WIDE);
                assert!(rects[i + 1..].iter().all(|b| !a.intersects(*b)), "{count}: {a:?}");
            }
        }
    }

    #[test]
    fn games_of_the_store_come_after_those_of_the_library() {
        let item = |id, name: &str| store::Item { app_id: id, name: name.into(), header: String::new(), large: None, small: None, tall: None, price: Default::default(), windows: true };
        let found = [item(620, "Portal 2"), item(400, "Portal"), item(281990, "Stellaris")];
        let mut games = vec![(620, "Portal 2")];
        add_games(&mut games, &found, 2);
        assert_eq!(games, [(620, "Portal 2"), (400, "Portal")]);
    }
}
