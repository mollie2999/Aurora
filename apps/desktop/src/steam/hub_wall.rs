//! What players share about a game, in the Steam interface: rows of black
//! cards under the tabs of the hub. One card shows a picture, a video, an
//! announcement, a topic, a guide or a review.

use super::*;
use crate::builtin::hub::{HubView, Io, View, error, post, rich};
use crate::steam::glyphs;
use client::feed::{ExploreQuery, Post, PostKind};
use super::rows::{self, GAP, Shape};
use client::web_pages;
use egui::{Id, Response, Stroke, pos2};
use parts::HEAD;

/// What a card has under its picture.
const FOOT: f32 = 101.0;
const CARD: Color32 = hex(0x0d131b);
const LINE: Color32 = hex(0x272f38);
const QUIET: Color32 = hex(0x636363);
const WORDS: Color32 = hex(0x8c8b8a);
const LIKED: Color32 = hex(0x7cc5fb);

/// What the pages remember of a tab.
#[derive(Clone, Default)]
struct Choice {
    order: &'static str,
    pages: u32,
    search: String,
    typed: String,
    rating: u8,
    all_languages: bool,
}

/// The cards of the tab that is open. The memory of the session forgets old
/// pages; here a long wall keeps all of its own.
#[derive(Default)]
pub(in crate::builtin::hub) struct Wall {
    /// The question that they answer.
    key: String,
    pages: Vec<Vec<Post>>,
    seen: HashSet<(String, u64)>,
    /// There was nothing on the last page.
    end: bool,
    /// How large pictures are that the page does not give a size for.
    sizes: HashMap<String, (f32, f32)>,
    /// Since when a page waits for such pictures.
    waits: Option<f64>,
}

impl Wall {
    fn add(&mut self, posts: &[Post]) {
        self.end = posts.is_empty();
        // The same post can come back on the next page.
        let seen = &mut self.seen;
        self.pages.push(posts.iter().filter(|p| post::showable(p) && seen.insert((p.url.clone(), p.file_id))).cloned().collect());
    }
}

/// How long a page waits for the sizes of its pictures, in seconds.
const PATIENCE: f64 = 6.0;

/// The width and height of a card's picture as Steam's page counts them.
/// `None`: it is still on its way.
fn size_of(ui: &Ui, post: &Post, sizes: &mut HashMap<String, (f32, f32)>, late: bool) -> Option<(f32, f32)> {
    let Some(url) = post.images.first() else { return Some((313.0, 176.0)) };
    if post.kind == PostKind::Video {
        // YouTube's picture without its black bars.
        return Some((480.0, 270.0));
    }
    let (width, height) = (post.shape.0 as f32, post.shape.1 as f32);
    if width > 0.0 && height > 0.0 {
        return Some((width, height));
    }
    if let Some(size) = sizes.get(url) {
        return Some(*size);
    }
    // Pictures of items are at most 512 wide, and come as they are at this size.
    let size = match w::first_texture(ui, &[url], egui::Vec2::splat(512.0)) {
        (_, Some(tex)) => (if width > 0.0 { width } else { tex.size.x }, tex.size.y),
        (state, None) if late || state == w::ImageState::Missing => (width.max(1.0), 0.0),
        _ => return None,
    };
    sizes.insert(url.clone(), size);
    Some(size)
}

fn shape_of(post: &Post, size: Option<(f32, f32)>) -> Shape {
    match size {
        Some(size) => Shape::picture(size),
        None => Shape::text(post.markup, post.pictured, post.kind == PostKind::Announcement),
    }
}

/// The section of Steam's feed that a tab shows.
fn section(tab: HubTab, rating: u8) -> Section {
    match tab {
        HubTab::Screenshots => Section::Screenshots,
        HubTab::Artwork => Section::Artwork,
        HubTab::Broadcasts => Section::Broadcasts,
        HubTab::Videos => Section::Videos,
        HubTab::News if rating == 1 => Section::Announcements,
        HubTab::News => Section::News,
        HubTab::Reviews => [Section::Reviews, Section::Praise, Section::Blame][rating as usize % 3],
        _ => Section::All,
    }
}

/// The orders of a tab: Steam's name, ours, and the time it looks at.
fn orders(tab: HubTab) -> Vec<(&'static str, &'static str, &'static str)> {
    let best = if tab == HubTab::Reviews { t!("Most helpful|hub") } else { t!("Most popular|hub") };
    let mut out = vec![
        ("toprated", best, t!("All time")),
        ("trendday", best, t!("Today")),
        ("trendweek", best, t!("Week")),
        ("trendthreemonths", best, t!("Three months")),
        ("trendsixmonths", best, t!("Six months")),
        ("trendyear", best, t!("Year")),
        ("mostrecent", t!("Most recent"), ""),
    ];
    if tab == HubTab::Reviews {
        out.extend([("recentlyupdated", t!("Recently updated"), ""), ("funny", t!("Funny|reviews"), "")]);
    }
    out
}

pub(super) fn show(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, app: AppId, tab: HubTab) {
    if let Some(post) = hv.article.take() {
        return article(hv, ui, t, io, post, app, tab);
    }
    let id = Id::unique(("steam-hub-tab", app, tab));
    let mut choice = ui.data(|d| d.get_temp::<Choice>(id)).unwrap_or(Choice { order: "trendweek", pages: 1, ..Default::default() });
    match tab {
        HubTab::All => head(ui, io, app),
        _ => {
            if filters(ui, app, tab, &mut choice) {
                choice.pages = 1;
            }
            ui.add_space(8.0);
        }
    }
    let state = io.state;
    let language = io.lang();
    let query = |page: u32| ExploreQuery {
        section: section(tab, choice.rating),
        page,
        language: language.clone(),
        app,
        search: choice.search.clone(),
        order: if matches!(tab, HubTab::All | HubTab::News) { String::new() } else { choice.order.into() },
        all_languages: choice.all_languages,
        ..Default::default()
    };
    let key = query(0).key();
    if hv.wall.key != key {
        hv.wall = Wall { key, ..Default::default() };
    }
    let (mut loading, mut failed) = (false, None);
    while !hv.wall.end && hv.wall.pages.len() < choice.pages as usize {
        let page = hv.wall.pages.len() as u32 + 1;
        // The hub itself has the first posts of its front, in the order Steam gives them.
        if tab == HubTab::All && page == 1 {
            match state.web_pages.get(&head_request(io, app)) {
                None => {
                    loading = true;
                    break;
                }
                Some(Ok(web_pages::Page::HubHead(h))) if !h.posts.is_empty() => {
                    hv.wall.add(&h.posts);
                    continue;
                }
                Some(_) => {}
            }
        }
        let q = query(page);
        match state.hub.explore.get(&q.key()) {
            None => {
                hv.ask(io, q.key(), false, || Request::Explore(q));
                loading = true;
                break;
            }
            Some(Err(e)) => {
                failed = Some((q, e));
                break;
            }
            Some(Ok(feed)) => hv.wall.add(&feed.posts),
        }
    }
    let Wall { pages, sizes, waits, .. } = &mut hv.wall;
    let mut click = None;
    let now = ui.input(|i| i.time);
    let late = waits.is_some_and(|since| now - since > PATIENCE);
    let mut waiting = false;
    for (n, posts) in pages.iter().enumerate() {
        // As on Steam's page, cards show once their shapes are known. All of them are asked for.
        let known: Vec<_> = posts.iter().map(|p| if is_text(p) { Some(None) } else { size_of(ui, p, sizes, late).map(Some) }).collect();
        let Some(known) = known.into_iter().collect::<Option<Vec<_>>>() else {
            waiting = true;
            break;
        };
        click = cards(ui, t, io, n + 1, posts, &known).or(click);
    }
    *waits = waiting.then(|| waits.unwrap_or(now));
    if waiting {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
    if pages.iter().all(|p| p.is_empty()) {
        match failed {
            Some((q, e)) => {
                if error(ui, t, e) {
                    hv.retry(io, Request::Explore(q));
                }
            }
            None if loading => w::loading(ui, t, t!("Loading…")),
            None => {
                let (none, _) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
                s::line(ui.painter(), none.center(), Align::Center, t!("Nothing here yet"), w::font(16.0), web::GREY);
            }
        }
        ui.data_mut(|d| d.insert_temp(id, choice));
        return;
    }
    if let Some(click) = click {
        match click {
            Click::File(id) => io.go(View::Item(id)),
            Click::Article(post) => hv.article = Some(*post),
            Click::Web(url) => match super::super::view_of(&url) {
                Some(view) => io.go(view),
                None => {
                    crate::links::open_http(&url);
                }
            },
            Click::Person(id) => io.go(View::Page("profile".into(), Some(id.to_string()))),
            Click::Files(user, kind) => io.go(View::UserFiles { user, kind, app: 0 }),
            Click::Vote(file_id, up) => io.send(Command::Hub(Request::Vote { file_id, up })),
        }
    }
    // The next page comes when the end is near, as on Steam's.
    if loading || waiting {
        ui.add_space(20.0);
        w::loading(ui, t, t!("Loading…"));
    } else if let Some((q, e)) = failed {
        if error(ui, t, e) {
            hv.retry(io, Request::Explore(q));
        }
    } else if !hv.wall.end && ui.cursor().top() < ui.clip_rect().bottom() + 700.0 {
        choice.pages += 1;
    }
    ui.data_mut(|d| d.insert_temp(id, choice));
}

fn head_request(io: &Io, app: AppId) -> web_pages::Request {
    web_pages::Request::HubHead { app_id: app, language: io.lang() }
}

/// Who plays, and the game with its price: 283 high, then the line over the cards.
fn head(ui: &mut Ui, io: &mut Io, app: AppId) {
    let req = head_request(io, app);
    let state = io.state;
    let data = match state.web_pages.get(&req) {
        Some(Ok(web_pages::Page::HubHead(h))) => Some(h),
        // Also after an error: it asks again from time to time.
        _ => {
            io.ask_page(req);
            None
        }
    };
    if let Some(data) = data {
        super::learn(app, &data.name);
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 283.0), Sense::hover());
    let p = ui.painter().clone();
    let (stats, game) = (rect.with_max_y(rect.top() + 70.0), rect.with_min_y(rect.top() + 70.0));
    p.rect_filled(stats, CornerRadius::ZERO, Color32::from_black_alpha(102));
    p.rect_filled(game, CornerRadius::ZERO, Color32::from_black_alpha(204));
    p.hline(game.x_range(), game.top() + 0.5, Stroke::new(1.0, LINE));
    let y = stats.top() + 35.5;
    // From the right: the achievements, the chat, the players.
    let label = t!("View stats");
    let wide = p.layout_no_wrap(label.to_owned(), w::font(12.0), HEAD).size().x;
    let mut x = stats.right() - 20.0 - wide;
    if web::link_at(ui, "stats", pos2(x, y), label, w::font(12.0), Color32::WHITE).clicked() {
        io.go(View::Achievements { app, friend: None });
    }
    p.hline(x..=x + wide, y + 7.5, Stroke::new(1.0, Color32::WHITE));
    for i in 0..3 {
        let high = [6.0, 9.0, 12.0][i];
        p.rect_filled(Rect::from_min_max(pos2(x - 17.0 + 5.0 * i as f32, y + 6.0 - high), pos2(x - 14.0 + 5.0 * i as f32, y + 6.0)), CornerRadius::ZERO, hex(0x9a9a9a));
    }
    x -= 30.0;
    if let Some(data) = data {
        for (text, color) in [(&data.chatting, Color32::WHITE), (&data.playing, hex(0x7cc53f))] {
            if text.is_empty() {
                continue;
            }
            s::line(&p, pos2(x, y), Align::Max, "|", w::font(12.0), hex(0x434344));
            let words = if color == Color32::WHITE { t!("{count} in group chat", count = text) } else { t!("{count} in-game", count = text) };
            x = s::line(&p, pos2(x - 12.0, y), Align::Max, &words, w::font(12.0), color).left() - 8.0;
        }
    }
    let picture = Rect::from_min_size(game.min + vec2(22.0, 16.0), vec2(374.0, 175.0));
    let header = art::header(app);
    let own = data.and_then(|d| d.picture.as_deref()).unwrap_or(&header);
    if !w::paint_cover_first(ui, picture, &[own, &header], CornerRadius::ZERO) {
        p.rect_filled(picture, CornerRadius::ZERO, CARD);
    }
    let left = game.left() + 414.0;
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, game.top() + 16.0), pos2(game.right() - 22.0, game.top() + 96.0))));
    web::paragraph(&mut text, data.map_or("", |d| &d.text), w::font(14.0), 20.0, WORDS, 4);
    let mut x = left;
    let y = game.top() + 131.5;
    if let Some(data) = data.filter(|d| !d.price.is_empty()) {
        let price = p.layout_no_wrap(data.price.clone(), w::font(12.0), Color32::WHITE);
        let frame = Rect::from_min_size(pos2(x, y - 16.0), vec2(if data.discount.is_empty() { price.size().x + 24.0 } else { 102.0 }, 32.0));
        p.rect_filled(frame, CornerRadius::ZERO, Color32::BLACK);
        parts::frame(&p, frame, hex(0x4e4c4a), 0);
        if data.discount.is_empty() {
            s::galley(&p, frame.center(), Align::Center, price, Color32::WHITE);
        } else {
            let green = Rect::from_min_size(frame.min + vec2(1.0, 1.0), vec2(40.0, 30.0));
            p.rect_filled(green, CornerRadius::ZERO, hex(0x4c6b22));
            s::line(&p, green.center(), Align::Center, &data.discount, w::font(14.0), Color32::WHITE);
            web::old_price(&p, pos2(frame.right() - 13.0, y - 7.0), &data.before, 11.0, hex(0x676767));
            s::galley(&p, pos2(frame.right() - 13.0, y + 7.0), Align::Max, price, Color32::WHITE);
        }
        x = frame.right() + 6.0;
    }
    let label = t!("Visit the Store Page");
    let rect = Rect::from_min_size(pos2(x, y - 16.0), vec2(web::button_width(ui, label, Look::Tint), 32.0));
    if web::button_at(ui, "visit", rect, label, Look::Tint).clicked() {
        io.go(View::Page("store".into(), Some(format!("app:{app}"))));
    }
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    s::line(ui.painter(), line.center() + vec2(0.0, 2.0), Align::Center, t!("Most popular community and official content for the past week."), w::font(12.0), hex(0xd1d1d1));
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    ui.painter().rect_filled(bar, CornerRadius::ZERO, hex(0x3b6e8c));
    ui.add_space(8.0);
}

/// The black band with the order, the languages and a search. True when something was chosen.
fn filters(ui: &mut Ui, app: AppId, tab: HubTab, choice: &mut Choice) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), match tab { HubTab::News | HubTab::Artwork => 46.0, HubTab::Reviews => 100.0, _ => 54.0 }), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(102));
    let y = if tab == HubTab::Reviews { rect.top() + 23.0 } else { rect.center().y };
    let label = |x: f32, text: &str| s::line(ui.painter(), pos2(x, y), Align::Min, &text.to_uppercase(), w::font(11.0), hex(0x2f89bc)).right();
    let mut changed = false;
    let mut x = label(rect.left() + 17.0, t!("Showing|filter")) + 20.0;
    if tab == HubTab::News {
        let kinds = [t!("All News|hub"), t!("Official Announcements"), t!("Syndicated News")];
        let place = Rect::from_min_size(pos2(x, y - 14.0), vec2(215.0, 26.0));
        parts::select(ui, "news", place, kinds[choice.rating as usize % 2], |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            for i in [0, 2, 1] {
                if parts::select_row(ui, kinds[i], choice.rating as usize == i) {
                    if i == 2 {
                        // What other sites wrote: only Steam's page has it.
                        crate::links::open_http(&format!("https://steamcommunity.com/app/{app}/news/"));
                        continue;
                    }
                    choice.rating = i as u8;
                    changed = true;
                }
            }
        });
        return changed;
    }
    let list = orders(tab);
    let name = |o: &(&str, &str, &str)| if o.2.is_empty() { o.1.to_owned() } else { format!("{} ({})", o.1, o.2) };
    let shown = list.iter().find(|o| o.0 == choice.order).map(name).unwrap_or_default();
    let place = Rect::from_min_size(pos2(x, y - 14.0), vec2(215.0, 26.0));
    parts::select(ui, "order", place, &shown, |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        for order in &list {
            if parts::select_row(ui, &name(order), order.0 == choice.order) {
                choice.order = order.0;
                changed = true;
            }
        }
    });
    x = place.right() + 20.0;
    if tab == HubTab::Reviews {
        let ratings = [t!("All|reviews"), t!("Positive only"), t!("Negative only")];
        x += 22.0;
        let place = Rect::from_min_size(pos2(x, y - 14.0), vec2(150.0, 26.0));
        parts::select(ui, "rating", place, ratings[choice.rating as usize % 3], |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            for (i, rating) in ratings.iter().enumerate() {
                if parts::select_row(ui, rating, choice.rating as usize == i) {
                    choice.rating = i as u8;
                    changed = true;
                }
            }
        });
        x = label(place.right() + 30.0, t!("Language|filter")) + 20.0;
        let own = if i18n::language() == i18n::Lang::English { t!("English|language").to_owned() } else { t!("My language and English").to_owned() };
        let languages = [own, t!("All languages").to_owned()];
        let place = Rect::from_min_max(pos2(x, y - 14.0), pos2((x + 215.0).min(rect.right() - 10.0), y + 12.0));
        parts::select(ui, "language", place, &languages[choice.all_languages as usize], |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            for (i, language) in languages.iter().enumerate() {
                if parts::select_row(ui, language, choice.all_languages == (i == 1)) {
                    choice.all_languages = i == 1;
                    changed = true;
                }
            }
        });
        about(ui, pos2(rect.left() + 17.0, rect.top() + 62.0), t!("About Reviews"), "https://store.steampowered.com/reviews/");
        return changed;
    }
    // What the order means, then the search.
    let hint = web::spot(ui, "order-means", Rect::from_center_size(pos2(x + 1.0, y), vec2(18.0, 20.0)), t!("What does popular mean?"));
    s::line(ui.painter(), pos2(x - 5.0, y), Align::Min, "(?)", w::font(12.0), hex(0x5aa9d6));
    hint.on_hover_ui(|ui| {
        ui.set_max_width(280.0);
        ui.label(egui::RichText::new(t!("What does popular mean?")).strong());
        ui.label(t!("What you see was rated up more often than down in the time that is chosen."));
    });
    let place = Rect::from_min_size(pos2(x + 32.0, y - 14.0), vec2(242.0, 28.0));
    ui.painter().rect_filled(place, CornerRadius::same(3), Color32::from_black_alpha(51));
    parts::frame(ui.painter(), place, Color32::BLACK, 3);
    let glass = Rect::from_center_size(place.right_center() - vec2(14.0, 0.0), vec2(26.0, 26.0));
    let find = web::spot(ui, "find", glass, t!("Search"));
    glyphs::paint(ui, glass.shrink(5.0), glyphs::SEARCH, w::mix(hex(0xd6d7d8), Color32::WHITE, web::over(ui, &find)));
    let edit = web::entry(ui, Id::unique(("steam-hub-search", tab)), place.shrink2(vec2(6.0, 1.0)).with_max_x(glass.left() - 2.0), &mut choice.typed, ("", web::HINT));
    if (find.clicked() || edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) && choice.typed.trim() != choice.search {
        choice.search = choice.typed.trim().to_owned();
        changed = true;
    }
    let after = pos2(place.right() + 26.0, y - 11.0);
    match tab {
        HubTab::Screenshots => about(ui, after, t!("How do I share a screenshot?"), "https://steamcommunity.com/sharedfiles/filedetails/?id=181142704"),
        HubTab::Videos => about(ui, after, t!("Upload a video"), "https://steamcommunity.com/my/videos"),
        _ => {}
    }
    changed
}

/// A small blue button to a page of Steam, 22 high.
fn about(ui: &Ui, at: egui::Pos2, label: &str, url: &str) {
    let text = ui.painter().layout_no_wrap(label.to_owned(), w::font(12.0), Color32::PLACEHOLDER);
    let rect = Rect::from_min_size(at, vec2(text.size().x + 12.0, 22.0));
    let resp = web::spot(ui, label, rect, label);
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(web::LINK.gamma_multiply(0.2), hex(0x417a9b), k));
    s::galley(ui.painter(), rect.center(), Align::Center, text, w::mix(HEAD, Color32::WHITE, k));
    if resp.on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http(url);
    }
}

/// What was clicked on a card.
enum Click {
    File(u64),
    Article(Box<Post>),
    Web(String),
    Person(SteamId),
    Files(SteamId, client::hub::FileKind),
    Vote(u64, bool),
}

fn is_text(post: &Post) -> bool {
    // A broadcast keeps its frame while it has no picture yet.
    post.images.is_empty() && post.kind != PostKind::Broadcast || matches!(post.kind, PostKind::Announcement | PostKind::Discussion | PostKind::Guide | PostKind::Review | PostKind::Status | PostKind::Other)
}

/// A page of cards in rows. `sizes`: of their pictures, `None` for a text.
fn cards(ui: &mut Ui, t: &Theme, io: &mut Io, page: usize, posts: &[Post], sizes: &[Option<(f32, f32)>]) -> Option<Click> {
    let shapes: Vec<Shape> = posts.iter().zip(sizes).map(|(p, size)| shape_of(p, *size)).collect();
    let ratio = |i: usize| sizes[i].map(|(width, height)| if height > 0.0 { height / width } else { 1.0 });
    let mut click = None;
    for (row, group) in rows::lay(page, &shapes) {
        let ratios: Vec<Option<f32>> = group.iter().map(|i| ratio(*i)).collect();
        let (rects, height) = rows::places(row, ui.available_width(), &ratios);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height + GAP), Sense::hover());
        if ui.clip_rect().expand2(vec2(0.0, 600.0)).intersects(area) {
            for ((rect, ratio), i) in rects.into_iter().zip(ratios).zip(group) {
                click = card(ui, t, io, (page, i), rect.translate(area.min.to_vec2()), &posts[i], ratio.unwrap_or(1.0), rows::cut_in_the_middle(row)).or(click);
            }
        }
    }
    click
}

/// A number behind its glyph that ends at `right`. Returns where it begins.
fn number(ui: &Ui, right: f32, y: f32, n: u32, glyph: glyphs::Glyph, color: Color32) -> f32 {
    let left = s::line(ui.painter(), pos2(right, y), Align::Max, &parts::count(n.into()), w::font(14.0), color).left();
    // Speech bubbles are drawn a little larger than the other signs.
    let size = if glyph.0 == glyphs::BUBBLES.0 { 17.5 } else { 15.0 };
    glyphs::paint(ui, Rect::from_center_size(pos2(left - 3.0 - size / 2.0, y), egui::Vec2::splat(size)), glyph, color);
    left - 18.0
}

/// A black button of 28 x 22 with a thumb, blue when that is your vote.
fn thumb(ui: &Ui, id: impl std::hash::Hash + std::fmt::Debug, min: egui::Pos2, up: bool, on: bool) -> Response {
    let rect = Rect::from_min_size(min, vec2(28.0, 22.0));
    let resp = web::spot(ui, (id, up), rect, if up { t!("Rate up") } else { t!("Rate down") });
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::same(2), w::mix(hex(0x080b10), hex(0x3d4450), k));
    let ink = if on { web::LINK } else { w::mix(hex(0x9a9ea3), Color32::WHITE, k) };
    glyphs::paint(ui, Rect::from_center_size(rect.center(), egui::Vec2::splat(14.0)), if up { glyphs::THUMB } else { glyphs::THUMB_DOWN }, ink);
    resp
}

/// Your vote on a file now, and how many voted for it with that.
fn votes(state: &State, post: &Post) -> (Option<bool>, u32) {
    let now = state.hub.marks.get(&post.file_id).and_then(|m| m.vote).or(post.my_vote);
    let before = (post.my_vote == Some(true)) as u32;
    (now, (post.votes_up + (now == Some(true)) as u32).saturating_sub(before))
}

/// `ratio`: the height of its picture over the width. `middle`: a picture that
/// is too high shows its middle, else its top.
#[allow(clippy::too_many_arguments)]
fn card(ui: &mut Ui, t: &Theme, io: &mut Io, i: (usize, usize), rect: Rect, post: &Post, ratio: f32, middle: bool) -> Option<Click> {
    let name = if post.title.is_empty() { post::kind_label(post.kind) } else { post.title.clone() };
    let resp = web::spot(ui, ("hub-card", i), rect, &name);
    let k = web::over(ui, &resp);
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::ZERO, CARD);
    if k > 0.0 {
        parts::frame(&p, rect, w::mix(CARD, hex(0x67c1f5), 0.6 * k), 0);
    }
    let foot = rect.bottom() - 45.0;
    let mut click = None;
    if is_text(post) {
        let area = Rect::from_min_max(rect.min + vec2(1.0, 1.0), pos2(rect.right() - 1.0, foot));
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink2(vec2(15.0, 0.0))).layout(Layout::top_down(Align::Min)));
        inner.set_clip_rect(area.intersect(ui.clip_rect()));
        inner.spacing_mut().item_spacing = egui::Vec2::ZERO;
        match post.kind {
            PostKind::Guide => guide(&mut inner, area, post),
            PostKind::Review => review(&mut inner, area, post),
            PostKind::Discussion => topic(&mut inner, area, post),
            _ => announcement(&mut inner, t, area, post),
        }
    } else {
        let picture = Rect::from_min_max(rect.min + vec2(6.0, 6.0), pos2(rect.right() - 6.0, rect.bottom() - FOOT));
        let high = rows::picture(rect.width(), ratio);
        let whole = Rect::from_min_size(picture.min - vec2(0.0, if middle { ((high - picture.height()) / 2.0).floor().max(0.0) } else { 0.0 }), vec2(picture.width(), high));
        if matches!(post.kind, PostKind::Video | PostKind::Broadcast) {
            p.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
        }
        if let Some(url) = post.images.first() {
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(picture));
            inside.set_clip_rect(picture.intersect(ui.clip_rect()));
            if !w::paint_cover(&inside, whole, url, CornerRadius::ZERO) {
                w::skeleton(&mut inside, t, whole.intersect(picture), CornerRadius::ZERO);
            }
        }
        let video = post.kind == PostKind::Video;
        // Under the picture of a video stays a strip of black.
        let screen = if video { picture.with_max_y(picture.bottom() + 9.0) } else { picture };
        p.rect_filled(screen.with_min_y(picture.bottom()), CornerRadius::ZERO, Color32::BLACK);
        if matches!(post.kind, PostKind::Video | PostKind::Broadcast) {
            let box_ = Rect::from_center_size(screen.center(), vec2(78.0, 54.0));
            p.rect_filled(box_, CornerRadius::same(12), hex(0x171a21).gamma_multiply(0.85 + 0.15 * k));
            s::play_glyph(&p, Rect::from_center_size(box_.center() + vec2(1.0, 0.0), egui::Vec2::splat(24.0)), Color32::from_gray(220));
        }
        let y = picture.bottom() + 23.5;
        // A video has only its title there.
        if !video {
            let mut right = number(ui, rect.right() - 7.0, y, post.comments, glyphs::BUBBLES, QUIET) - 8.0;
            if post.live {
                s::line(&p, pos2(right, y), Align::Max, &t!("{n} viewers", n = parts::count(post.views.into())), w::font(14.0), LIKED);
            } else {
                right = number(ui, right, y, post.awards, glyphs::RIBBON, LIKED) - 3.0;
                number(ui, right, y, votes(io.state, post).1, glyphs::THUMB, LIKED);
            }
        }
        if post.file_id != 0 && !video {
            for (x, up) in [(6.0, true), (38.0, false)] {
                let on = votes(io.state, post).0 == Some(up);
                if thumb(ui, ("rate", i), pos2(rect.left() + x, y - 11.0), up, on).clicked() && !on {
                    click = Some(Click::Vote(post.file_id, up));
                }
            }
        }
        if post.file_id != 0 && !video && !post.live {
            let label = t!("Award");
            let text = p.layout_no_wrap(label.to_owned(), w::font(12.0), Color32::PLACEHOLDER);
            let button = Rect::from_min_size(pos2(rect.left() + 70.0, y - 11.0), vec2(text.size().x + 30.0, 22.0));
            let give = web::spot(ui, ("award", i), button, label);
            let k = web::over(ui, &give);
            p.rect_filled(button, CornerRadius::same(2), w::mix(hex(0x080b10), hex(0x3d4450), k));
            glyphs::paint(ui, Rect::from_center_size(button.left_center() + vec2(12.0, 0.0), egui::Vec2::splat(18.0)), glyphs::RIBBON, hex(0xffc82c));
            s::galley(&p, button.left_center() + vec2(24.0, 0.0), Align::Min, text, Color32::WHITE);
            if give.on_hover_text(crate::links::where_it_opens()).clicked() {
                crate::links::open_http(&format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", post.file_id));
            }
        }
        let title = web::cut(&p, &post.title, w::font(12.0), QUIET, rect.width() - 12.0);
        s::galley(&p, pos2(rect.left() + 6.0, picture.bottom() + if video { 26.5 } else { 48.5 }), Align::Min, title, QUIET);
    }
    p.hline(rect.x_range().shrink(1.0), foot + 0.5, Stroke::new(1.0, LINE));
    by(ui, io, i, rect.with_min_y(foot + 1.0), post).or(click).or_else(|| {
        resp.clicked().then(|| match post.kind {
            _ if post.file_id != 0 => Click::File(post.file_id),
            PostKind::Announcement if !post.html.is_empty() => Click::Article(Box::new(post.clone())),
            _ => Click::Web(post.url.clone()),
        })
    })
}

/// Who shared it, with the way to more of the same; the game for an announcement.
fn by(ui: &mut Ui, io: &mut Io, i: (usize, usize), rect: Rect, post: &Post) -> Option<Click> {
    let p = ui.painter().clone();
    if matches!(post.kind, PostKind::Announcement | PostKind::Discussion | PostKind::Review | PostKind::Guide) {
        let y = rect.top() + 18.0;
        if post.kind == PostKind::Discussion {
            // How many answered stands beside the author.
            s::galley(&p, rect.left_top() + vec2(8.0, 22.0), Align::Min, web::cut(&p, &post.action, w::font(13.0), QUIET, rect.width() - 16.0), QUIET);
            return None;
        }
        let review = post.kind == PostKind::Review;
        let (end, down) = if review { (12.0, 4.0) } else { (7.0, 0.0) };
        let right = number(ui, rect.right() - end, y + down, post.comments, glyphs::BUBBLES, QUIET) - 10.0;
        match post.kind {
            PostKind::Announcement => {
                number(ui, right, y, post.votes_up, glyphs::THUMB, LIKED);
                let game = if post.game.is_empty() { io.state.app_name(post.app_id).map(str::to_owned).or_else(|| super::learned(post.app_id)).unwrap_or_default() } else { post.game.clone() };
                let icon = Rect::from_min_size(rect.min + vec2(5.0, 6.0), vec2(69.0, 26.0));
                w::paint_cover(ui, icon, &art::header(post.app_id), CornerRadius::ZERO);
                s::galley(&p, pos2(icon.right() + 6.0, rect.top() + 22.0), Align::Min, web::cut(&p, &game, w::font(13.0), hex(0x898989), right - icon.right() - 70.0), hex(0x898989));
                return None;
            }
            _ => {}
        }
    }
    let persona = io.state.personas.get(&post.author);
    let name = [&post.author_name, persona.map_or(&post.author_name, |p| &p.name)].into_iter().find(|n| !n.is_empty())?.clone();
    let picture = post.avatar.clone().unwrap_or_else(|| art::avatar(persona.and_then(|p| p.avatar_hash.as_deref())));
    let face = Rect::from_min_size(rect.min + vec2(6.0, 8.0), egui::Vec2::splat(26.0));
    s::avatar_in(ui, face, &picture, None);
    // Under a grey veil until the pointer is on it.
    let person = web::link_at(ui, ("by", i), rect.min + vec2(38.0, 15.0), &name, w::font(13.0), QUIET);
    if !person.hovered() {
        p.rect_filled(face, CornerRadius::ZERO, hex(0x3a3a3a).gamma_multiply(0.78));
    }
    if person.clicked() && post.author != 0 {
        return Some(Click::Person(post.author));
    }
    use client::hub::FileKind;
    let (label, kind) = match post.kind {
        PostKind::Screenshot => (t!("View screenshots"), FileKind::Screenshots),
        PostKind::Artwork => (t!("View artwork"), FileKind::Art),
        PostKind::Video => (t!("View videos"), FileKind::Videos),
        PostKind::Workshop => (t!("View Workshop items"), FileKind::Items),
        PostKind::Guide => (t!("View all guides"), FileKind::Guides),
        PostKind::Review => {
            s::line(&p, rect.min + vec2(38.0, 32.0), Align::Min, &post.about_author, w::font(10.0), hex(0x555454));
            return None;
        }
        _ => return None,
    };
    let more = web::link_at(ui, ("more-by", i), rect.min + vec2(38.0, 32.0), label, w::font(10.0), hex(0x555454));
    (more.clicked() && post.author != 0).then_some(Click::Files(post.author, kind))
}

/// A guide: its picture and title in a grey box, what it is about, its stars.
fn guide(ui: &mut Ui, area: Rect, post: &Post) {
    let p = ui.painter().clone();
    s::line(&p, area.min + vec2(15.0, 25.0), Align::Min, t!("Guide"), w::font(18.0), Color32::WHITE);
    let head = Rect::from_min_size(area.min + vec2(14.0, 46.0), vec2(area.width() - 28.0, 90.0));
    p.rect_filled(head, CornerRadius::ZERO, LINE);
    let picture = Rect::from_min_size(head.min + vec2(10.0, 12.0), egui::Vec2::splat(64.0));
    if let Some(url) = post.images.first() {
        w::paint_cover(ui, picture, url, CornerRadius::ZERO);
    }
    let mut title = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(picture.right() + 10.0, head.top() + 10.0), head.max - vec2(8.0, 4.0))));
    web::paragraph(&mut title, &post.title, w::font(14.0), 20.0, Color32::WHITE, 3);
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(area.left() + 14.0, head.bottom() + 12.0), pos2(area.right() - 14.0, area.bottom() - 48.0))));
    let rows = (text.available_height() / 20.0).floor().max(1.0) as usize;
    web::paragraph(&mut text, &post.text, w::font(13.0), 20.0, WORDS, rows);
    let y = area.bottom() - 25.0;
    parts::stars(ui, pos2(area.left() + 5.0, y - 8.0), (post.stars > 0).then_some(post.stars), 15.0, 17.0, parts::STARS);
    number(ui, area.right() - 8.0, y, post.awards, glyphs::RIBBON, LIKED);
}

/// A review: how many it has helped, the verdict and the text, which fades out.
fn review(ui: &mut Ui, area: Rect, post: &Post) {
    let p = ui.painter().clone();
    let mut y = area.top() + 20.0;
    let mut x = area.left() + 10.0;
    if post.votes_up > 0 {
        let text = t!("{n} people found this review helpful", n = parts::count(post.votes_up.into()));
        x = s::galley(&p, pos2(x, y), Align::Min, web::cut(&p, &text, w::font(12.0), QUIET, area.width() - 80.0), QUIET).right() + 13.0;
    }
    glyphs::paint(ui, Rect::from_center_size(pos2(x + 6.0, y), egui::Vec2::splat(15.0)), glyphs::RIBBON, LIKED);
    s::line(&p, pos2(x + 16.0, y), Align::Min, &parts::count(post.awards.into()), w::font(14.0), LIKED);
    y += 24.0;
    let good = post.recommended.unwrap_or(true);
    let thumb = Rect::from_min_size(pos2(area.left() + 10.0, y), egui::Vec2::splat(44.0));
    let (top, end) = if good { (hex(0x1f5476), hex(0x123c58)) } else { (hex(0x5e2c31), hex(0x49181d)) };
    w::gradient(&p, thumb, top, end, false);
    glyphs::paint(ui, thumb.shrink(6.0), if good { glyphs::THUMB } else { glyphs::THUMB_DOWN }, if good { HEAD } else { hex(0xdf6262) });
    s::line(&p, pos2(thumb.right() + 10.0, y + 15.0), Align::Min, if good { t!("Recommended|review") } else { t!("Not Recommended") }, w::font(16.0), hex(0xd6d7d8));
    s::line(&p, pos2(thumb.right() + 10.0, y + 36.0), Align::Min, &post.hours, w::font(12.0), hex(0xd6d7d8));
    let top = y + 62.0;
    if !post.when.is_empty() {
        s::line(&p, pos2(area.left() + 10.0, top + 11.0), Align::Min, &post.when, w::font(11.0), hex(0xa0a08b));
    }
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(area.left() + 10.0, top + 22.0), pos2(area.right() - 10.0, f32::INFINITY))));
    text.set_clip_rect(area.with_max_y(area.bottom() - 14.0).intersect(ui.clip_rect()));
    web::paragraph(&mut text, &post.text, w::font(14.0), 22.0, WORDS, 0);
    fade(&p, Rect::from_min_max(pos2(area.left(), area.bottom() - 64.0), pos2(area.right(), area.bottom() - 13.0)));
}

/// Text that goes on under the edge of a card.
fn fade(p: &egui::Painter, rect: Rect) {
    w::gradient(p, rect, CARD.gamma_multiply(0.0), CARD, false);
}

/// A topic: its title and the first words of it in a speech bubble.
fn topic(ui: &mut Ui, area: Rect, post: &Post) {
    let p = ui.painter().clone();
    s::galley(&p, area.min + vec2(15.0, 28.0), Align::Min, web::cut(&p, &post.title, w::font(18.0), Color32::WHITE, area.width() - 30.0), Color32::WHITE);
    let rows = ((area.height() - 185.0) / 22.0).floor().max(2.0) as usize;
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(area.min + vec2(24.0, 64.0), pos2(area.right() - 24.0, area.bottom()))));
    web::paragraph(&mut text, &post.text, w::font(14.0), 22.0, WORDS, rows);
    let bubble = Rect::from_min_max(area.min + vec2(15.0, 55.0), pos2(area.right() - 15.0, text.min_rect().bottom() + 14.0));
    let edge = hex(0x3b3c3d);
    parts::frame(&p, bubble, edge, 3);
    let x = bubble.left() + 28.0;
    p.line_segment([pos2(x, bubble.bottom() - 0.5), pos2(x + 16.0, bubble.bottom() - 0.5)], Stroke::new(1.5, CARD));
    p.add(egui::Shape::line(vec![pos2(x, bubble.bottom() - 0.5), pos2(x, bubble.bottom() + 15.0), pos2(x + 16.0, bubble.bottom() - 0.5)], Stroke::new(1.0, edge)));
    let face = Rect::from_min_size(pos2(area.left() + 15.0, bubble.bottom() + 20.0), egui::Vec2::splat(34.0));
    if let Some(url) = &post.avatar {
        s::avatar_in(ui, face, url, None);
    }
    s::line(&p, face.right_top() + vec2(10.0, 9.0), Align::Min, &post.author_name, w::font(13.0), QUIET);
    s::line(&p, face.right_top() + vec2(10.0, 28.0), Align::Min, &post.when, w::font(13.0), hex(0x5c5b5b));
    number(ui, area.right() - 6.0, face.top() + 32.0, post.comments, glyphs::BUBBLES, QUIET);
}

/// Blue light with rings in the corner of an announcement, and a megaphone in it.
fn call(ui: &Ui, corner: egui::Pos2) {
    let p = ui.painter();
    let middle = corner + vec2(12.0, 11.0);
    let light = hex(0x2c5188);
    p.add(s::shaded(Rect::from_min_size(corner, vec2(80.0, 80.0)), 16, 16, 0.0, |at| light.gamma_multiply(0.9 * (1.0 - ((at - middle).length() - 10.0).max(0.0) / 45.0).max(0.0).powf(1.3))));
    for i in 0..5 {
        let far = 23.0 + 9.0 * i as f32;
        p.circle_stroke(middle + vec2(6.0, 0.0), far, Stroke::new(1.0, hex(0x5f8fd6).gamma_multiply(0.5 - 0.1 * i as f32)));
    }
    glyphs::paint(ui, Rect::from_min_size(corner + vec2(4.0, 3.0), egui::Vec2::splat(20.0)), glyphs::NEWS, hex(0x8fb0dd).gamma_multiply(0.35));
}

/// An announcement: title, day, and as much of it as the card holds.
fn announcement(ui: &mut Ui, t: &Theme, area: Rect, post: &Post) {
    call(ui, area.min);
    if post.pinned {
        glyphs::paint(ui, Rect::from_center_size(area.right_top() + vec2(-17.0, 17.0), egui::Vec2::splat(20.0)), glyphs::PIN_ASLANT, hex(0x46618a));
    }
    ui.add_space(20.0);
    web::paragraph(ui, &post.title, w::font(18.0), 26.0, Color32::WHITE, 3);
    ui.add_space(14.0);
    web::paragraph(ui, &post.when, w::font(11.0), 15.0, hex(0x737271), 1);
    ui.add_space(10.0);
    let rest = Theme { text: WORDS, accent: web::LINK, ..t.clone() };
    if post.html.is_empty() {
        web::paragraph(ui, &post.text, w::font(14.0), 22.0, WORDS, 0);
    } else {
        // Its links and pictures belong to the card here: a click opens it. Text
        // without links leaves the click to the card.
        let doc = rich::parse(&post.html);
        let quiet = |blocks: &[rich::Block]| rich::Doc { blocks: blocks.to_vec(), links: vec![String::new(); doc.links.len()], sizes: doc.sizes.clone() };
        for (i, block) in doc.blocks.iter().take(12).enumerate() {
            if ui.cursor().top() > area.bottom() {
                break;
            }
            match block {
                rich::Block::Image(url) | rich::Block::Video(url) => {
                    let url = if matches!(block, rich::Block::Video(_)) { format!("https://img.youtube.com/vi/{url}/hqdefault.jpg") } else { url.clone() };
                    let ratio = w::first_texture(ui, &[&url], vec2(280.0, 92.0)).1.map_or(0.33, |tex| tex.size.y / tex.size.x);
                    let (rect, _) = ui.allocate_exact_size(vec2(280.0, (280.0 * ratio).round()), Sense::hover());
                    w::paint_cover(ui, rect, &url, CornerRadius::ZERO);
                    // A title keeps more room over it.
                    let title = matches!(doc.blocks.get(i + 1), Some(rich::Block::Para(p)) if p.first().is_some_and(|s| s.style.heading > 0));
                    ui.add_space(if title { 12.0 } else { 5.0 });
                }
                other => {
                    rich::show_as(ui, &rest, &quiet(std::slice::from_ref(other)), (14.0, 22.0, 10.0));
                }
            }
            ui.add_space(10.0);
        }
    }
    fade(&ui.painter().clone(), Rect::from_min_max(pos2(area.left(), area.bottom() - 30.0), pos2(area.right(), area.bottom() - 12.0)));
    ui.painter().rect_filled(area.with_min_y(area.bottom() - 12.0), CornerRadius::ZERO, CARD);
}

/// An announcement by itself, over the tab that it was opened from.
fn article(hv: &mut HubView, ui: &mut Ui, t: &Theme, io: &mut Io, post: Post, app: AppId, tab: HubTab) {
    ui.add_space(19.0);
    if parts::crumbs(ui, &[(t!("News"), false), (&post.title, true)], web::TEXT) == Some(0) {
        if tab != HubTab::News {
            io.go(View::Hub { app, tab: HubTab::News });
        }
        return;
    }
    ui.add_space(20.0);
    egui::Frame::NONE.fill(CARD).inner_margin(egui::Margin { left: 30, right: 30, top: 26, bottom: 30 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        web::paragraph(ui, &post.title, w::font(30.0), 38.0, Color32::WHITE, 0);
        ui.add_space(8.0);
        web::paragraph(ui, &post.when, w::font(12.0), 16.0, web::GREY, 1);
        ui.add_space(22.0);
        let rest = Theme { text: hex(0xacb2b8), accent: web::LINK, ..t.clone() };
        if let Some(click) = rich::show(ui, &rest, &rich::parse(&post.html), 14.0) {
            hv.follow(io, click);
        }
        ui.add_space(24.0);
        if web::button(ui, t!("Read the comments ({n})", n = parts::count(post.comments.into())).as_str(), Look::Tint).on_hover_text(crate::links::where_it_opens()).clicked() {
            crate::links::open_http(&post.url);
        }
    });
    hv.article = Some(post);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vote_counts_once() {
        let post = Post { file_id: 5, votes_up: 10, ..Default::default() };
        let mine = Post { my_vote: Some(true), ..post.clone() };
        let mut state = State::default();
        assert_eq!((votes(&state, &post), votes(&state, &mine)), ((None, 10), (Some(true), 10)));
        state.hub.apply(&client::hub::Response::Voted { file_id: 5, up: true, result: Ok(()) });
        assert_eq!((votes(&state, &post), votes(&state, &mine)), ((Some(true), 11), (Some(true), 10)));
        state.hub.apply(&client::hub::Response::Voted { file_id: 5, up: false, result: Ok(()) });
        assert_eq!((votes(&state, &post), votes(&state, &mine)), ((Some(false), 10), (Some(false), 9)));
    }

    #[test]
    fn a_wall_has_each_post_once_and_ends_at_an_empty_page() {
        let post = |id: u64| Post { file_id: id, title: "x".into(), ..Default::default() };
        let mut wall = Wall::default();
        wall.add(&[post(1), post(2)]);
        wall.add(&[post(2), post(3)]);
        assert_eq!((wall.pages[1].len(), wall.end), (1, false));
        wall.add(&[]);
        assert!(wall.end);
    }

    #[test]
    fn every_tab_asks_for_its_own_section() {
        let mut seen = HashSet::new();
        for tab in [HubTab::All, HubTab::Screenshots, HubTab::Artwork, HubTab::Broadcasts, HubTab::Videos, HubTab::News, HubTab::Reviews] {
            assert!(seen.insert(section(tab, 0)), "{tab:?}");
        }
        assert_eq!([1, 2].map(|r| section(HubTab::Reviews, r)), [Section::Praise, Section::Blame]);
        for tab in [HubTab::Screenshots, HubTab::Reviews] {
            assert!(orders(tab).iter().any(|o| o.0 == "trendweek"));
        }
    }
}
