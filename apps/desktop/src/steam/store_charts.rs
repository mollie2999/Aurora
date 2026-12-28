//! The charts of the store: the overview, and the lists of what sells and of
//! what is played. The best of a month or a year are pages of their own on
//! Steam's website, with trailers and drawings, and open there.

use super::*;
use store::charts::{Change, Chart, Entry, Index, Online, Span, WEEK};
use store::query::QueryItem;

/// The list of charts at the left.
const SIDE: f32 = 200.0;
/// The widest the rest gets.
const MOST: f32 = 1200.0;
const ROW: f32 = 64.0;
/// A row of something that is not sold in this country.
const LOW: f32 = 30.0;
const GAP: f32 = 3.0;
const GROUND: Color32 = hex(0x0f1924);
const LABEL: Color32 = hex(0xc5cbd8);
const PEAK: Color32 = hex(0x82ff01);
/// The height of a full table has to be known before its games are.
const FULL: usize = 100;

#[derive(Default)]
pub(in super::super) struct State {
    index: Option<Shared<Arc<Index>>>,
    online: Option<Shared<Arc<Online>>>,
    lists: HashMap<String, Shared<Arc<Vec<Entry>>>>,
    /// Games of the newest month, for their pictures.
    month: Option<Shared<Arc<Vec<QueryItem>>>>,
    /// When all of them were asked for.
    asked: Option<std::time::Instant>,
}

/// What a table has beside the games. The numbers are the distances of the
/// right edges of its columns from that of the table, of the 1026 of a page
/// that is as wide as Steam's.
struct Table {
    price: f32,
    /// The name of a column, the help behind its question mark, its place.
    columns: Vec<(&'static str, &'static str, f32)>,
    /// Whether the price has a question mark of its own.
    asks: bool,
}

impl Table {
    fn of(chart: &Chart) -> Self {
        let change = |help: &'static str, at: f32| (t!("Change|charts"), help, at);
        let week = t!("Change in rank compared to previous week");
        match chart {
            Chart::Played { daily } => {
                let first = if *daily { change(week, 147.0) } else { (t!("Current Players|charts"), t!("Players in this game right now. Updated every 15 minutes."), 147.0) };
                let peak = (t!("Peak Today|charts"), t!("Peak number of players simultaneously in this game in the past 24 hours"), 16.0);
                Table { price: if *daily { 268.0 } else { 331.0 }, columns: vec![first, peak], asks: false }
            }
            Chart::Deck(span) => {
                let help = match span {
                    Span::Week => t!("Change in rank compared to previous week."),
                    Span::Month => t!("Change in rank compared to previous month."),
                    Span::Year => t!("Change in rank compared to previous year."),
                };
                Table { price: 249.0, columns: vec![change(help, 127.0), (t!("Verified|charts"), t!("Steam Deck compatibility rating."), 16.0)], asks: false }
            }
            _ => Table { price: 234.0, columns: vec![change(week, 113.0), (t!("Weeks|charts"), t!("Number of weeks in top 100"), 16.0)], asks: true },
        }
    }
}

/// What of an answer is there.
fn ready<T: Clone>(slot: &Option<Shared<T>>) -> Option<Result<T, String>> {
    match &*slot.as_ref()?.lock().unwrap() {
        Load::Ready(v) => Some(Ok(v.clone())),
        Load::Failed(e) => Some(Err(e.clone())),
        Load::Loading => None,
    }
}

fn failed<T: Clone>(slot: &Option<Shared<T>>) -> bool {
    matches!(ready(slot), Some(Err(_)))
}

/// A month with its year, as a language writes them without a day.
fn month(unix: u64) -> String {
    let (year, month, _) = ui::calendar_date(unix);
    let names = [
        t!("January|charts"), t!("February|charts"), t!("March|charts"), t!("April|charts"), t!("May|charts"), t!("June|charts"),
        t!("July|charts"), t!("August|charts"), t!("September|charts"), t!("October|charts"), t!("November|charts"), t!("December|charts"),
    ];
    t!("{month} {year}|charts", month = names[month as usize - 1], year = year)
}

/// The day that a week of the charts begins, which is always a Tuesday.
fn tuesday(unix: u64) -> String {
    let (year, month, day) = ui::calendar_date(unix);
    t!("Tue, {day} {month} {year}|charts", day = day, month = crate::steam::chat::month_name(month), year = year)
}

/// "41M" of 41 510 855.
fn millions(n: f64) -> String {
    format!("{}M", (n / 1e6) as u64)
}

impl Store {
    /// Another chart opens: what is older than Steam keeps it, and what failed, is asked for again.
    pub(in super::super) fn steam_charts_opened(&mut self) {
        let charts = &mut self.steam.charts;
        if charts.asked.is_some_and(|t| t.elapsed().as_secs() > 300) || failed(&charts.index) || failed(&charts.online) {
            *charts = State::default();
        }
        charts.lists.retain(|_, list| !matches!(&*list.lock().unwrap(), Load::Failed(_)));
    }

    fn chart_index(&mut self) -> Option<Arc<Index>> {
        if self.steam.charts.index.is_none() {
            let api = self.api.clone();
            self.steam.charts.asked = Some(std::time::Instant::now());
            self.steam.charts.index = Some(self.fetch(async move { api.chart_index(unix_now()).await.map(Arc::new) }));
        }
        ready(&self.steam.charts.index)?.ok()
    }

    /// The games of a chart, or the first `count` of what sells now.
    fn chart_list(&mut self, chart: &Chart, count: u32) -> Option<Result<Arc<Vec<Entry>>, String>> {
        let key = format!("{} {count}", chart.path());
        if !self.steam.charts.lists.contains_key(&key) {
            let (api, chart) = (self.api.clone(), chart.clone());
            let slot = self.fetch(async move { api.chart(&chart, count).await.map(Arc::new) });
            self.steam.charts.lists.insert(key.clone(), slot);
        }
        ready(&self.steam.charts.lists.get(&key).cloned())
    }

    /// The country of the store when there is a list for it, or else the whole world.
    fn chart_country(&self, index: Option<&Index>) -> String {
        let own = self.locale.0.to_uppercase();
        if index.is_none_or(|i| i.countries.is_empty() || i.countries.iter().any(|c| c.0 == own)) { own } else { String::new() }
    }

    pub(super) fn steam_charts(&mut self, ui: &mut Ui, chart: &Chart) {
        let index = self.chart_index();
        let own = self.chart_country(index.as_deref());
        let page = ui.available_rect_before_wrap();
        let ground = ui.painter().add(egui::Shape::Noop);
        let room = page.width() - SIDE;
        let wide = (0.96 * room).min(MOST);
        let left = page.left() + SIDE + ((room - wide) / 2.0).round();
        let body = Rect::from_min_size(pos2(left, page.top()), vec2(wide, 0.0));
        let mut to = None;
        let end = match chart {
            Chart::Overview => self.chart_overview(ui, body, index.as_deref(), &own, &mut to),
            _ => self.chart_page(ui, page, body, chart, index.as_deref(), &own, &mut to),
        };
        let (side, again) = side_list(ui, page.min, chart, index.as_deref(), failed(&self.steam.charts.index), &own, &mut to);
        let bottom = end.max(side).max(page.top() + 0.8 * ui.clip_rect().height());
        // It goes on behind the space before the links, which have a ground of their own.
        ui.painter().set(ground, egui::Shape::rect_filled(page.with_max_y(bottom + ui.clip_rect().height()), web::SQUARE, GROUND));
        ui.allocate_rect(page.with_max_y(bottom), Sense::hover());
        if again {
            self.steam.charts = State::default();
        }
        if let Some(to) = to {
            self.open(to);
        }
    }

    // ---------- a list ----------

    #[allow(clippy::too_many_arguments)]
    fn chart_page(&mut self, ui: &mut Ui, page: Rect, body: Rect, chart: &Chart, index: Option<&Index>, own: &str, to: &mut Option<View>) -> f32 {
        let list = self.chart_list(chart, 100);
        let entries = list.as_ref().and_then(|l| l.as_ref().ok());
        // The picture of the first one stands behind the head.
        if let Some(first) = entries.and_then(|l| l.first()).filter(|e| !e.hero.is_empty() && self.safe(e.item.app_id) == Some(true)) {
            behind(ui, page, &first.hero);
        }
        let (title, about) = match chart {
            Chart::Selling(_) => (t!("Top Sellers|charts"), t!("Top 100 selling games right now, by revenue")),
            Chart::Weekly(..) => (t!("Weekly Top Sellers"), t!("Top 100 products by revenue")),
            Chart::Played { .. } => (t!("Most Played|charts"), t!("Top 100 played games")),
            Chart::Deck(_) => (t!("Steam Deck Top Played"), t!("Top 100 played games on Steam Deck in the")),
            Chart::Overview => unreachable!("the overview has no list"),
        };
        let p = ui.painter().clone();
        let y = |down: f32| page.top() + down;
        let head = p.layout_no_wrap(title.to_uppercase(), w::font_bold(36.0), Color32::WHITE);
        s::galley(&p, pos2(body.left(), y(50.0)), Align::Min, head, Color32::WHITE);
        let list_beside = matches!(chart, Chart::Played { .. } | Chart::Deck(_));
        let line = if list_beside { 87.0 } else { 83.0 };
        let words = s::line(&p, pos2(body.left(), y(line)), Align::Min, about, s::font_light(18.0), Color32::WHITE);
        match chart {
            Chart::Selling(_) | Chart::Weekly(..) => {
                let shown = match chart {
                    Chart::Weekly(c, _) => c.clone(),
                    Chart::Selling(c) => c.clone().unwrap_or_else(|| own.to_owned()),
                    _ => String::new(),
                };
                let mut places = vec![(String::new(), t!("Global|charts").to_owned())];
                places.extend(index.iter().flat_map(|i| i.countries.iter().cloned()));
                if !places.iter().any(|c| c.0 == shown) {
                    // Nobody has told its name.
                    places.push((shown.clone(), shown.clone()));
                }
                let now = places.iter().position(|c| c.0 == shown);
                let rect = Rect::from_min_size(pos2(body.right() - 250.0, y(34.0)), vec2(250.0, 36.0));
                let names: Vec<&str> = places.iter().map(|c| c.1.as_str()).collect();
                if let Some(i) = select(ui, rect, now, &names) {
                    let place = places[i].0.clone();
                    *to = Some(View::Charts(match chart {
                        Chart::Weekly(_, from) => Chart::Weekly(place, *from),
                        _ => Chart::Selling(Some(place)),
                    }));
                }
            }
            Chart::Played { daily } => {
                let names = [t!("By Current Players"), t!("By Daily Players")];
                let rect = Rect::from_min_size(pos2(words.right() + 6.0, y(70.0)), vec2(select_width(&p, names[*daily as usize]), 36.0));
                if let Some(i) = select(ui, rect, Some(*daily as usize), &names) {
                    *to = Some(View::Charts(Chart::Played { daily: i == 1 }));
                }
            }
            Chart::Deck(span) => {
                let spans = [Span::Week, Span::Month, Span::Year];
                let names = [t!("past week|charts"), t!("past month|charts"), t!("past year|charts")];
                let rect = Rect::from_min_size(pos2(words.right() + 6.0, y(70.0)), vec2(250.0, 36.0));
                if let Some(i) = select(ui, rect, spans.iter().position(|s| s == span), &names) {
                    *to = Some(View::Charts(Chart::Deck(spans[i])));
                }
                let last = unix_now();
                let days = match span {
                    Span::Week => 6,
                    Span::Month => 29,
                    Span::Year => 364,
                };
                s::line(&p, pos2(body.left(), y(116.0)), Align::Min, &format!("{} - {}", ui::date(last - days * 86_400), ui::date(last)), s::font_light(14.0), Color32::WHITE);
            }
            Chart::Overview => {}
        }
        if let Chart::Weekly(country, from) = chart {
            let note = s::cut(&p, t!("published Tuesday 1AM, Pacific Time"), s::font_light(18.0), hex(0x6d7f8c), (body.right() - words.right() - 6.0).max(1.0));
            s::galley(&p, pos2(words.right() + 5.0, y(83.0)), Align::Min, note, hex(0x6d7f8c));
            let newest = index.map_or(*from, |i| i.week);
            if let Some(week) = week_buttons(ui, pos2(body.left(), y(126.0)), body.width(), *from, newest) {
                *to = Some(View::Charts(Chart::Weekly(country.clone(), week)));
            }
        }
        let top = match chart {
            Chart::Weekly(..) => 205.0,
            Chart::Deck(_) => 154.0,
            Chart::Played { daily: false } => 139.0,
            _ => 129.0,
        };
        let table = Table::of(chart);
        let top = table_head(ui, body.translate(vec2(0.0, top)), &table);
        match list {
            Some(Ok(entries)) if !entries.is_empty() => {
                let (end, opened) = self.chart_rows(ui, body.with_min_y(top), chart, &table, &entries);
                if let Some(id) = opened {
                    *to = Some(View::App(id));
                }
                end + 50.0
            }
            None => {
                let middle = pos2(body.center().x, top + 80.0);
                ui.put(Rect::from_center_size(middle, Vec2::splat(40.0)), egui::Spinner::new().size(40.0));
                top + FULL as f32 * (ROW + GAP) + 50.0
            }
            Some(answer) => {
                if not_loaded(ui, "chart-again", pos2(body.center().x, top + 80.0), body.width(), &answer.err().unwrap_or_default()) {
                    self.steam.charts = State::default();
                }
                top + 200.0
            }
        }
    }

    /// The rows from the top of `area` down: where they end and the game that was clicked.
    fn chart_rows(&mut self, ui: &mut Ui, area: Rect, chart: &Chart, table: &Table, entries: &[Entry]) -> (f32, Option<AppId>) {
        let (mut top, mut opened) = (area.top(), None);
        let scale = area.width() / 1026.0;
        for entry in entries {
            let safe = if entry.away { Some(true) } else { self.safe(entry.item.app_id) };
            let low = entry.away || safe == Some(false);
            let row = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), if low { LOW } else { ROW }));
            top = row.bottom() + GAP;
            if !ui.is_rect_visible(row) {
                continue;
            }
            let name = if entry.item.name.is_empty() { t!("Unavailable Game") } else { &entry.item.name };
            let resp = web::spot(ui, ("chart", entry.rank), row, name);
            let k = web::over(ui, &resp);
            let pale = |v: u32| { let [r, g, b, _] = hex(v).to_array(); Color32::from_rgba_unmultiplied(r, g, b, 0x4d) };
            let p = ui.painter().clone();
            w::gradient(&p, row, w::mix(pale(0x565c67), pale(0x828997), k), w::mix(pale(0x5a626c), pale(0xa3aab2), k), true);
            let y = row.center().y;
            let right = |from: f32| row.right() - from * scale;
            s::line(&p, pos2(row.left() + 26.0 * scale, y), Align::Center, &entry.rank.to_string(), w::font_bold(17.0), Color32::WHITE);
            let mut x = row.left() + 52.0 * scale;
            let mut end = right(table.price) - 16.0;
            if low {
                let name = web::cut(&p, name, w::font(15.0), Color32::WHITE, end - x);
                let name = s::galley(&p, pos2(x, y), Align::Min, name, Color32::WHITE);
                let why = if entry.away { t!("(not available in your region)") } else { t!("(hidden by your preferences)") };
                let why = web::cut(&p, why, w::font(12.0), hex(0xa6a6a6), (end - name.right() - 19.0).max(1.0));
                s::galley(&p, pos2(name.right() + 19.0, y), Align::Min, why, hex(0xa6a6a6));
            } else {
                let picture = Rect::from_min_size(pos2(x, row.top() + 6.0), vec2(138.0, 52.0));
                let urls = [entry.item.small.as_deref().unwrap_or(&entry.item.header), entry.item.header.as_str()];
                if safe.is_none() || !w::paint_cover_first(ui, picture, &urls, web::SQUARE) {
                    p.rect_filled(picture, web::SQUARE, hex(0x16283a));
                }
                end = price(&p, pos2(right(table.price), y), entry) - 12.0;
                x = picture.right() + 8.0;
                let name = web::cut(&p, name, w::font(15.0), Color32::WHITE, end - x);
                s::galley(&p, pos2(x, y), Align::Min, name, Color32::WHITE);
            }
            let number = |n: u64, at: f32| s::line(&p, pos2(right(at), y), Align::Max, &web::count(n), w::font(16.0), web::TEXT);
            let changed = |at: f32| change(&p, pos2(right(at), y), entry.change);
            match chart {
                Chart::Played { daily } => {
                    if *daily { changed(table.columns[0].2) } else { _ = number(entry.now, table.columns[0].2) }
                    number(entry.peak, table.columns[1].2);
                }
                Chart::Deck(_) => {
                    changed(table.columns[0].2);
                    fits_deck(ui, pos2(right(16.0) - 9.0, y - 3.0), entry.deck);
                }
                _ => {
                    changed(table.columns[0].2);
                    number(entry.weeks.into(), table.columns[1].2);
                }
            }
            if resp.clicked() && !entry.away {
                opened = Some(entry.item.app_id);
            }
        }
        (top - GAP, opened)
    }

    // ---------- the overview ----------

    fn chart_overview(&mut self, ui: &mut Ui, body: Rect, index: Option<&Index>, own: &str, to: &mut Option<View>) -> f32 {
        let p = ui.painter().clone();
        let y = |down: f32| body.top() + down;
        let head = p.layout_no_wrap(t!("CHARTS OVERVIEW").into(), w::font_bold(36.0), Color32::WHITE);
        s::galley(&p, pos2(body.left(), y(50.0)), Align::Min, head, Color32::WHITE);
        s::line(&p, pos2(body.left(), y(83.0)), Align::Min, t!("Top selling and top played games across Steam"), s::font_light(18.0), Color32::WHITE);
        let label = |x: f32, down: f32, strong: &str, rest: &str| {
            let mut x = x;
            if !strong.is_empty() {
                let words = s::capitals(&p, strong, w::font_medium(16.0), 1.0, Color32::WHITE);
                x = s::galley(&p, pos2(x, y(down)), Align::Min, words, Color32::WHITE).right() + 5.0;
            }
            let format = egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(s::font_light(16.0), LABEL) };
            let words = p.layout_job(egui::text::LayoutJob::single_section(rest.to_owned(), format));
            s::galley(&p, pos2(x, y(down)), Align::Min, words, LABEL);
        };

        if self.steam.charts.online.is_none() {
            let api = self.api.clone();
            self.steam.charts.online = Some(self.fetch(async move { api.online().await.map(Arc::new) }));
        }
        label(body.left(), 157.0, "", t!("PLAYERS ONLINE"));
        let graph = Rect::from_min_size(pos2(body.left(), y(175.0)), vec2(body.width(), 226.0));
        w::gradient(&p, graph, Color32::from_rgba_unmultiplied(0x90, 0x99, 0xa1, 0x1a), Color32::from_black_alpha(0x0f), false);
        match ready(&self.steam.charts.online) {
            Some(Ok(online)) => online_graph(ui, graph, &online),
            Some(Err(e)) if not_loaded(ui, "online-again", graph.center() - vec2(0.0, 33.0), graph.width(), &e) => self.steam.charts.online = None,
            _ => {}
        }

        let half = ((body.width() - 30.0) / 2.0).floor();
        let columns = [body.left(), body.left() + half + 30.0];
        let sells = self.chart_list(&Chart::Selling(Some(own.to_owned())), 5);
        let played = self.chart_list(&Chart::Played { daily: false }, 100);
        let lists = [
            (sells, t!("TOP SELLING GAMES"), t!("TOP SELLING RIGHT NOW"), t!("SEE ALL 100 TOP SELLERS"), Chart::Selling(Some(own.to_owned())), false),
            (played, t!("MOST PLAYED"), t!("MOST PLAYED RIGHT NOW"), t!("SEE ALL 100 MOST PLAYED"), Chart::Played { daily: false }, true),
        ];
        let tall = ((half - 12.0) * 353.0 / 616.0).round() + 283.0;
        for (x, (list, title, first, all, chart, players)) in columns.into_iter().zip(lists) {
            label(x, 460.0, "", title);
            let rect = Rect::from_min_size(pos2(x, y(478.0)), vec2(half, tall));
            let entries = list.and_then(Result::ok).unwrap_or_default();
            if let Some(view) = self.five(ui, rect, &entries[..entries.len().min(5)], first, all, chart, players) {
                *to = Some(view);
            }
        }

        let down = 478.0 + tall;
        if let Some(index) = index {
            let weekly = Chart::Weekly(own.to_owned(), index.week);
            let games: Vec<(AppId, String)> = self.chart_list(&weekly, 100).and_then(Result::ok).map(|l| l.iter().filter(|e| !e.away).take(12).map(|e| (e.item.app_id, e.item.header.clone())).collect()).unwrap_or_default();
            label(columns[0], down + 59.0, t!("WEEKLY|charts"), &ui::date(index.week));
            let tile = |x: f32| Rect::from_min_size(pos2(x, y(down + 77.0)), vec2(half, 192.0));
            if self.tile(ui, tile(columns[0]), t!("Weekly Top Sellers"), &games, false) {
                *to = Some(View::Charts(weekly));
            }
            if let Some((from, path)) = index.months.first() {
                label(columns[1], down + 59.0, t!("MONTHLY|charts"), &month(*from));
                if self.steam.charts.month.is_none() {
                    let (api, ids) = (self.api.clone(), index.month[..index.month.len().min(12)].to_vec());
                    self.steam.charts.month = Some(self.fetch(async move { api.items(&ids).await.map(Arc::new) }));
                }
                let games: Vec<(AppId, String)> = ready(&self.steam.charts.month).and_then(Result::ok).map(|l| l.iter().map(|i| (i.app_id, i.header.clone())).collect()).unwrap_or_default();
                if self.tile(ui, tile(columns[1]), t!("TOP NEW RELEASES"), &games, true) {
                    website(&format!("topnewreleases/{path}"));
                }
            }
            if let Some(year) = index.years.first() {
                label(body.left(), down + 328.0, t!("YEARLY|charts"), &year.to_string());
                let rect = Rect::from_min_size(pos2(body.left(), y(down + 346.0)), vec2(body.width(), 150.0));
                if yearly(ui, rect, *year) {
                    website(&format!("bestofyear/{year}"));
                }
            }
        } else if let Some(Err(e)) = ready(&self.steam.charts.index)
            && not_loaded(ui, "index-again", pos2(body.center().x, y(down + 200.0)), body.width(), &e)
        {
            self.steam.charts = State::default();
        }
        label(body.left(), down + 555.0, t!("MORE STATS"), "");
        let more = [(t!("Steam Hardware & Software Survey"), "https://store.steampowered.com/hwsurvey/"), (t!("Steam Download Stats"), "https://store.steampowered.com/stats/content/"), (t!("Steam Customer Support Stats"), "https://store.steampowered.com/charts/support")];
        for (i, (name, url)) in more.into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(body.left(), y(down + 573.0 + 49.0 * i as f32)), vec2(body.width(), 47.0));
            let resp = web::spot(ui, ("more-stats", i), rect, name);
            soft_box(&p, rect);
            s::line(&p, pos2(rect.left() + 12.0, rect.center().y), Align::Min, name, w::font(16.0), w::mix(hex(0xb8bcbf), Color32::WHITE, web::over(ui, &resp)));
            if resp.clicked() {
                crate::links::open_http(url);
            }
        }
        y(down + 573.0 + 3.0 * 49.0 + 48.0)
    }

    /// The first five of a list, the first one with its picture.
    #[allow(clippy::too_many_arguments)]
    fn five(&mut self, ui: &mut Ui, rect: Rect, entries: &[Entry], first: &str, all: &str, chart: Chart, players: bool) -> Option<View> {
        let p = ui.painter().clone();
        let mut to = None;
        soft_box(&p, rect);
        let inner = rect.shrink(6.0);
        let picture = inner.with_max_y(inner.bottom() - 271.0);
        for (i, entry) in entries.iter().enumerate() {
            let safe = self.safe(entry.item.app_id);
            let below = Rect::from_min_size(pos2(inner.left(), picture.bottom() + if i == 0 { 0.0 } else { 24.0 + 40.0 * i as f32 }), vec2(inner.width(), if i == 0 { 64.0 } else { 40.0 }));
            let resp = web::spot(ui, ("five", players, i), if i == 0 { below.with_min_y(inner.top()) } else { below }, &entry.item.name);
            let color = w::mix(hex(0xc6d4df), Color32::WHITE, web::over(ui, &resp));
            let number = |at: Pos2, size: f32, color| s::line(&p, at, Align::Center, &entry.rank.to_string(), w::font(size), color);
            let players = players.then(|| web::count(entry.now));
            if i == 0 {
                let urls = [entry.item.capsule.as_deref().unwrap_or(&entry.item.header), entry.item.header.as_str()];
                if safe != Some(true) || !w::paint_cover_first(ui, picture, &urls, web::SQUARE) {
                    p.rect_filled(picture, web::SQUARE, hex(0x16283a));
                }
                number(below.min + vec2(15.0, 33.0), 21.0, Color32::WHITE);
                let mut end = below.right() - 12.0;
                if let Some(n) = players {
                    let wide = p.layout_no_wrap(n.clone(), w::font(13.0), color).size().x;
                    let words = s::capitals(&p, t!("IN GAME|charts"), w::font(10.0), 1.0, hex(0xa0aab6));
                    end -= 6.0 + wide.max(words.size().x);
                    s::line(&p, pos2(end + 6.0, below.top() + 27.0), Align::Min, &n, w::font(13.0), color);
                    s::galley(&p, pos2(end + 6.0, below.top() + 43.0), Align::Min, words, hex(0xa0aab6));
                }
                let name = web::cut(&p, &entry.item.name, w::font(13.0), color, end - below.left() - 29.0);
                s::galley(&p, below.min + vec2(29.0, 27.0), Align::Min, name, color);
                s::galley(&p, below.min + vec2(29.0, 43.0), Align::Min, s::capitals(&p, first, w::font(10.0), 1.0, hex(0xa0aab6)), hex(0xa0aab6));
                p.hline(below.x_range(), below.bottom() - 0.5, Stroke::new(1.0, hex(0x1a9fff)));
            } else {
                p.hline(below.x_range(), below.top() + 0.5, Stroke::new(1.0, hex(0x4c5661)));
                let y = below.top() + 20.5;
                number(pos2(below.left() + 13.0, y), 13.0, hex(0xa7a7a7));
                let end = players.map_or(below.right() - 4.0, |n| s::line(&p, pos2(below.right() - 4.0, y), Align::Max, &n, w::font(13.0), color).left());
                let name = web::cut(&p, &entry.item.name, w::font(13.0), color, end - below.left() - 35.0);
                s::galley(&p, pos2(below.left() + 27.0, y), Align::Min, name, color);
            }
            if resp.clicked() {
                to = Some(View::App(entry.item.app_id));
            }
        }
        let button = inner.with_min_y(inner.bottom() - 47.0);
        let resp = web::spot(ui, ("five-all", players), button, all);
        let k = web::over(ui, &resp);
        p.rect_filled(button, CornerRadius::same(3), w::mix(hex(0x1e2834), hex(0x3a4d64), k));
        let words = web::cut(&p, all, w::font(16.0), w::mix(hex(0xb8bcbf), Color32::WHITE, k), button.width() - 24.0);
        s::galley(&p, button.center(), Align::Center, words, w::mix(hex(0xb8bcbf), Color32::WHITE, k));
        if resp.clicked() { Some(View::Charts(chart)) } else { to }
    }

    /// A picture made of the games of a list, slanted, with `label` over it. True when it was clicked.
    fn tile(&mut self, ui: &mut Ui, rect: Rect, label: &str, games: &[(AppId, String)], releases: bool) -> bool {
        let resp = web::spot(ui, ("chart-tile", releases), rect, label);
        let k = web::over(ui, &resp);
        ui.painter().add(egui::Shadow { blur: 10, color: Color32::from_black_alpha(0x80), ..Default::default() }.as_shape(rect, 0.0));
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect_filled(rect, web::SQUARE, hex(0x1c2630));
        let shown: Vec<&str> = games.iter().filter(|g| self.safe(g.0) == Some(true)).take(9).map(|g| g.1.as_str()).collect();
        // Three in a row, turned by 23 degrees. `middle`: which place of these
        // rows is in the middle of the tile, as Steam's style moves them.
        let (middle, scale) = if releases { (vec2(1.79, 1.72), 0.45 + 0.03 * k) } else { (vec2(2.03, 1.4), 0.55 + 0.03 * k) };
        let (sin, cos) = (-23f32).to_radians().sin_cos();
        let size = vec2(1.0, 215.0 / 460.0) * rect.width() * scale;
        let turn = |v: Vec2| vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
        // The last row begins again.
        for (i, url) in (0..9).chain([0, 2, 0]).enumerate().filter_map(|(i, n)| Some((i, *shown.get(n)?))) {
            let at = vec2((i % 3) as f32, (i / 3) as f32) - middle;
            let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0)].map(|c| (rect.center() + turn((at + c) * size), c.to_pos2()));
            let Some(picture) = w::changed_texture(ui, url, vec2(0.25, 0.12) * rect.width(), w::SOFT_SUFFIX) else { continue };
            let mut mesh = egui::Mesh::with_texture(picture.id);
            mesh.vertices.extend(corners.map(|(pos, uv)| egui::epaint::Vertex { pos, uv, color: Color32::WHITE }));
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(mesh);
        }
        // A light that comes in from the edges, half as strong there and gone after 50.
        let glow = w::mix(hex(0x2d333b), Color32::from_white_alpha(0x4d), k);
        let fade = |far: f32| egui::emath::ease_in_ease_out(((far + 50.0) / 100.0).clamp(0.0, 1.0));
        let inside = |at: f32, end: f32| fade(at) * fade(end - at);
        p.add(s::shaded(rect, 40, 16, 0.0, |at| glow.gamma_multiply(1.0 - inside(at.x - rect.left(), rect.width()) * inside(at.y - rect.top(), rect.height()))));
        let words = label.to_uppercase();
        let color = w::mix(hex(0xb8bcbf), Color32::WHITE, k);
        for (off, color) in [(2.0, Color32::from_black_alpha(0xcc)), (0.0, color)] {
            let words = web::cut(&p, &words, w::font_medium(26.0), color, rect.width() - 24.0);
            s::galley(&p, rect.center() + Vec2::splat(off), Align::Center, words, color);
        }
        resp.clicked()
    }
}

/// A chart that only the website has.
fn website(path: &str) {
    crate::links::open_http(&format!("https://store.steampowered.com/charts/{path}"));
}

/// The ground of the boxes: a little lighter than the page.
fn soft_box(p: &egui::Painter, rect: Rect) {
    let grey = |a: u8| Color32::from_rgba_unmultiplied(0x90, 0x99, 0xa1, a);
    p.add(s::shaded(rect, 8, 1, 0.0, |at| w::mix(grey(0x1a), grey(0x0f), (at.x - rect.left()) / rect.width())));
}

/// In place of what the store did not send. True when it is to be asked for again.
fn not_loaded(ui: &Ui, id: &str, middle: Pos2, width: f32, error: &str) -> bool {
    let p = ui.painter();
    s::line(p, middle, Align::Center, t!("There was an error loading the chart."), w::font(16.0), web::TEXT);
    s::galley(p, middle + vec2(0.0, 26.0), Align::Center, web::cut(p, error, w::font(13.0), web::GREY, width), web::GREY);
    let label = t!("Try again");
    let button = Rect::from_center_size(middle + vec2(0.0, 66.0), vec2(web::button_width(ui, label, Look::Tint), 32.0));
    web::button_at(ui, id, button, label, Look::Tint).clicked()
}

/// The names of the charts at the left. Returns where the list ends, and
/// whether the `broken` index is to be asked for again.
fn side_list(ui: &mut Ui, corner: Pos2, chart: &Chart, index: Option<&Index>, broken: bool, own: &str, to: &mut Option<View>) -> (f32, bool) {
    enum Goes {
        To(Chart),
        Web(String),
        Again,
    }
    let mut groups = vec![
        (None, vec![(t!("Charts Overview").to_owned(), glyphs::HOUSE, Goes::To(Chart::Overview))]),
        (
            Some(t!("Live Charts")),
            vec![
                (t!("Top Sellers|charts").to_owned(), glyphs::CURVE, Goes::To(Chart::Selling(None))),
                (t!("Most Played|charts").to_owned(), glyphs::PLAY_ROUND, Goes::To(Chart::Played { daily: false })),
                (t!("Steam Deck|charts").to_owned(), glyphs::HANDHELD, Goes::To(Chart::Deck(Span::Week))),
            ],
        ),
    ];
    if let Some(index) = index {
        let weeks = (0..3).map(|i| index.week.saturating_sub(i * WEEK)).map(|from| (ui::date(from), glyphs::CALENDAR, Goes::To(Chart::Weekly(own.to_owned(), from)))).collect();
        groups.push((Some(t!("Weekly Charts")), weeks));
        let months = index.months.iter().map(|m| (month(m.0), glyphs::CALENDAR, Goes::Web(format!("topnewreleases/{}", m.1)))).collect();
        groups.push((Some(t!("Monthly: Top Releases")), months));
        let years = index.years.iter().map(|y| (y.to_string(), glyphs::CALENDAR, Goes::Web(format!("bestofyear/{y}")))).collect();
        groups.push((Some(t!("Best of Year")), years));
    }
    if broken {
        groups.push((Some(t!("There was an error loading the chart.")), vec![(t!("Try again").to_owned(), glyphs::RELOAD, Goes::Again)]));
    }
    let same = |other: &Chart| match (chart, other) {
        (Chart::Weekly(_, a), Chart::Weekly(_, b)) => a == b,
        _ => std::mem::discriminant(chart) == std::mem::discriminant(other),
    };
    let ground = ui.painter().add(egui::Shape::Noop);
    let p = ui.painter().clone();
    let mut y = corner.y + 16.0;
    let (mut n, mut again) = (0, false);
    for (title, entries) in groups {
        if let Some(title) = title {
            y += 4.0;
            p.rect_filled(Rect::from_min_size(pos2(corner.x, y), vec2(SIDE, 1.0)), web::SQUARE, hex(0x2e3033));
            let format = egui::TextFormat { extra_letter_spacing: 1.0, line_height: Some(17.0), ..egui::TextFormat::simple(w::font_medium(12.0), hex(0x7c8588)) };
            let mut job = egui::text::LayoutJob::single_section(title.to_uppercase(), format);
            job.wrap.max_width = SIDE - 18.0;
            let words = p.layout_job(job);
            let high = words.size().y;
            p.galley(pos2(corner.x + 18.0, y + 13.0), words, hex(0x7c8588));
            y += 13.0 + high;
        }
        for (name, glyph, goes) in entries {
            y += 4.0;
            let rect = Rect::from_min_size(pos2(corner.x, y), vec2(SIDE, 50.0));
            y = rect.bottom();
            let resp = web::spot(ui, ("chart-side", n), rect, &name);
            n += 1;
            let here = matches!(&goes, Goes::To(c) if same(c));
            if here || resp.hovered() {
                p.rect_filled(rect, web::SQUARE, hex(0x414653));
            }
            let color = if here { Color32::WHITE } else { hex(0xc3d3d8) };
            glyphs::paint(ui, Rect::from_center_size(pos2(rect.left() + 31.0, rect.center().y), Vec2::splat(26.0)), glyph, color);
            s::galley(&p, pos2(rect.left() + 58.0, rect.center().y), Align::Min, web::cut(&p, &name, w::font(13.0), hex(0xc3d3d8), SIDE - 62.0), hex(0xc3d3d8));
            if resp.clicked() {
                match goes {
                    Goes::To(chart) => *to = Some(View::Charts(chart)),
                    Goes::Web(path) => website(&path),
                    Goes::Again => again = true,
                }
            }
        }
    }
    y += 4.0;
    let round = CornerRadius { ne: 5, se: 5, ..CornerRadius::ZERO };
    ui.painter().set(ground, egui::Shape::rect_filled(Rect::from_min_max(corner, pos2(corner.x + SIDE, y)), round, hex(0x131f2b)));
    (y, again)
}

/// `url` behind the head of a list, pale, brightest at the top in the middle.
/// It is centred on the whole page, and the list at the left covers its edge.
fn behind(ui: &Ui, page: Rect, url: &str) {
    let wide = (page.width() - SIDE).min(1900.0);
    let rect = Rect::from_min_size(pos2(page.center().x - wide / 2.0, page.top()), vec2(wide, (wide * 620.0 / 1920.0).round()));
    let Some(picture) = w::changed_texture(ui, url, rect.size(), w::PALE_SUFFIX) else { return };
    const STEPS: u32 = 16;
    let mut mesh = egui::Mesh::with_texture(picture.id);
    for i in 0..=STEPS {
        for j in 0..=STEPS {
            let uv = pos2(i as f32, j as f32) / STEPS as f32;
            let d = vec2((uv.x - 0.5) / 0.5131, (uv.y + 0.2175) / 1.4389).length();
            let shown = if d < 0.526 { 1.0 } else if d < 0.8333 { egui::lerp(1.0..=0.18, (d - 0.526) / 0.3073) } else { egui::lerp(0.18..=0.0, ((d - 0.8333) / 0.1198).min(1.0)) };
            mesh.vertices.push(egui::epaint::Vertex { pos: rect.min + uv.to_vec2() * rect.size(), uv, color: Color32::WHITE.gamma_multiply(0.4 * shown) });
            if i < STEPS && j < STEPS {
                let a = i * (STEPS + 1) + j;
                let b = a + STEPS + 1;
                mesh.add_triangle(a, a + 1, b);
                mesh.add_triangle(b, a + 1, b + 1);
            }
        }
    }
    ui.painter().add(mesh);
}

/// How wide a list of choices is that shows this one.
fn select_width(p: &egui::Painter, name: &str) -> f32 {
    p.layout_no_wrap(name.to_owned(), w::font_medium(13.0), Color32::WHITE).size().x.max(212.0).ceil() + 38.0
}

/// A closed list of choices in `rect`. The one that was picked.
fn select(ui: &mut Ui, rect: Rect, now: Option<usize>, names: &[&str]) -> Option<usize> {
    let shown = now.map_or("", |i| names[i]);
    let resp = web::spot(ui, "chart-choice", rect, shown);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(2), w::mix(hex(0x3d4450), hex(0x565d6b), web::over(ui, &resp)));
    s::galley(p, pos2(rect.left() + 8.0, rect.center().y), Align::Min, web::cut(p, shown, w::font_medium(13.0), Color32::WHITE, rect.width() - 36.0), Color32::WHITE);
    let tip = pos2(rect.right() - 14.5, rect.center().y + 2.5);
    p.add(egui::Shape::line(vec![tip - vec2(4.5, 5.0), tip, tip + vec2(4.5, -5.0)], Stroke::new(2.0, Color32::WHITE)));
    let list = s::List { fill: hex(0x3d4450), row: 32.0, indent: 8.0, text: 13.0, pad: [0, 4] };
    let mut picked = None;
    s::drop_list(&resp, list, |ui| {
        let most = (ui.ctx().content_rect().bottom() - rect.bottom() - 20.0).clamp(3.0 * list.row, 12.0 * list.row);
        egui::ScrollArea::vertical().max_height(most).show(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                let row = s::drop_row(ui, list, name, now == Some(i));
                if now == Some(i) && resp.clicked() {
                    row.scroll_to_me(Some(Align::Center));
                }
                if row.clicked() {
                    picked = Some(i);
                    ui.close();
                }
            }
        });
    });
    picked.filter(|i| now != Some(*i))
}

/// The week before, the week after, and which one is shown. The week that was clicked.
fn week_buttons(ui: &mut Ui, corner: Pos2, room: f32, from: u64, newest: u64) -> Option<u64> {
    let p = ui.painter().clone();
    let text = p.layout_no_wrap(t!("For {from} - {to}|charts", from = tuesday(from), to = tuesday(from + WEEK)), s::font_light(22.0), Color32::PLACEHOLDER);
    let text = if text.size().x + 150.0 > room { p.layout_no_wrap(t!("For {day}|charts", day = tuesday(from)), s::font_light(22.0), Color32::PLACEHOLDER) } else { text };
    let bar = Rect::from_min_size(corner, vec2(146.0 + text.size().x, 46.0));
    p.rect_filled(bar, CornerRadius::same(2), Color32::from_black_alpha(0x4d));
    let mut to = None;
    for (i, (name, week)) in [(t!("Previous week"), Some(from - WEEK)), (t!("Next week"), (from < newest).then_some(from + WEEK))].into_iter().enumerate() {
        let rect = Rect::from_min_size(bar.min + vec2(4.0 + 61.0 * i as f32, 4.0), vec2(57.0, 38.0));
        let mut color = Color32::WHITE.gamma_multiply(0.2);
        let mut fill = Color32::from_white_alpha(0x0a);
        if let Some(week) = week {
            let resp = web::spot(ui, ("week", i), rect, name);
            (fill, color) = (w::mix(Color32::from_white_alpha(0x24), Color32::from_white_alpha(0x50), web::over(ui, &resp)), Color32::WHITE);
            if resp.clicked() {
                to = Some(week);
            }
        }
        p.rect_filled(rect, CornerRadius::same(2), fill);
        let side = if i == 0 { -4.5 } else { 4.5 };
        let c = rect.center();
        p.add(egui::Shape::convex_polygon(vec![c + vec2(side, 0.0), c + vec2(-side, -7.0), c + vec2(-side, 7.0)], color, Stroke::NONE));
    }
    s::galley(&p, pos2(bar.left() + 142.0, bar.center().y), Align::Min, text, hex(0xb8bcbf));
    to
}

/// The names of the columns, from the top of `area` down. Returns where the rows begin.
fn table_head(ui: &mut Ui, area: Rect, table: &Table) -> f32 {
    let p = ui.painter().clone();
    let scale = area.width() / 1026.0;
    let mut columns = vec![(t!("Price|charts"), if table.asks { t!("Today's price for this game.") } else { "" }, table.price)];
    columns.extend(table.columns.iter().copied());
    // A name may break into lines when its column is narrow.
    let laid: Vec<_> = columns
        .iter()
        .enumerate()
        .map(|(i, (name, help, at))| {
            let before = if i == 0 { 1026.0 - 700.0 } else { columns[i - 1].2 };
            let format = egui::TextFormat { extra_letter_spacing: 1.0, line_height: Some(16.0), ..egui::TextFormat::simple(s::font_light(11.0), Color32::WHITE) };
            let mut job = egui::text::LayoutJob::single_section(name.to_uppercase(), format);
            job.wrap.max_width = ((before - at) * scale - 16.0 - if help.is_empty() { 0.0 } else { 18.0 }).max(30.0);
            job.halign = Align::RIGHT;
            p.layout_job(job)
        })
        .collect();
    let high = laid.iter().map(|g| g.size().y).fold(16.0, f32::max) + 1.0;
    let middle = area.top() + high / 2.0;
    s::galley(&p, pos2(area.left() + 1.0, middle), Align::Min, s::capitals(&p, t!("Rank|charts"), s::font_light(11.0), 1.0, Color32::WHITE), Color32::WHITE);
    for ((name, help, at), words) in columns.into_iter().zip(laid) {
        let mut right = area.right() - at * scale;
        if !help.is_empty() {
            let mark = pos2(right - 7.5, middle);
            p.circle_stroke(mark, 6.8, Stroke::new(1.2, Color32::WHITE));
            s::line(&p, mark, Align::Center, "?", w::font_bold(10.0), Color32::WHITE);
            let spot = Rect::from_center_size(mark, Vec2::splat(15.0)).with_min_x(right - 18.0 - words.size().x);
            ui.interact(spot, ui.scope_id().with(("chart-help", name)), Sense::hover()).on_hover_text(help);
            right -= 19.0;
        }
        p.galley(pos2(right, middle - words.size().y / 2.0), words, Color32::WHITE);
    }
    area.top() + high + 4.0
}

/// The price of a row in a dark box 38 high that ends at `at`, with the
/// percentage before it. Returns its left edge.
fn price(p: &egui::Painter, at: Pos2, entry: &Entry) -> f32 {
    let price = &entry.item.price;
    let label = if price.final_ == Some(0) || entry.item.is_free {
        t!("Free To Play|charts").to_owned()
    } else if price.final_.is_none() && !entry.item.release_text.is_empty() {
        i18n::tr_dyn(&entry.item.release_text).to_owned()
    } else {
        price.label()
    };
    if label.is_empty() {
        return at.x;
    }
    let dark = |left: f32| p.rect_filled(Rect::from_min_max(pos2(left, at.y - 19.0), pos2(at.x, at.y + 19.0)), CornerRadius { ne: 3, se: 3, ..CornerRadius::ZERO }, Color32::from_black_alpha(0x1a));
    let new = p.layout_no_wrap(label, w::font(15.0), Color32::PLACEHOLDER);
    let wide = new.size().x;
    let Some(old) = web::before(price) else {
        let left = (at.x - wide - 16.0).round();
        dark(left);
        s::galley(p, pos2(at.x - 8.0, at.y), Align::Max, new, web::TEXT);
        if price.lowest.is_none() {
            return left;
        }
        let block = Rect::from_min_size(pos2(left - 36.0, at.y - 19.0), vec2(36.0, 38.0));
        web::sale_tag(p, block, 27.0, web::OFFER, web::OFFER_TEXT);
        return block.left();
    };
    let wide = wide.max(p.layout_no_wrap(old.clone(), w::font(11.0), web::TEXT).size().x);
    let left = (at.x - wide - 16.0).round();
    dark(left);
    web::old_price(p, pos2(at.x - 8.0, at.y - 9.5), &old, 11.0, hex(0x738895));
    s::galley(p, pos2(at.x - 8.0, at.y + 6.5), Align::Max, new, Color32::WHITE);
    let part = p.layout_no_wrap(format!("-{}%", price.discount), w::font_medium(20.0), web::OFFER_TEXT);
    let block = Rect::from_min_max(pos2((left - part.size().x - 16.0).round(), at.y - 19.0), pos2(left, at.y + 19.0));
    p.rect_filled(block, web::SQUARE, web::OFFER);
    s::galley(p, block.center(), Align::Center, part, web::OFFER_TEXT);
    block.left()
}

/// Up or down and by how much, or that the game is new. It ends at `at`.
fn change(p: &egui::Painter, at: Pos2, change: Change) {
    let (label, fill) = match change {
        Change::None | Change::By(0) => return,
        Change::New => (t!("New|charts"), hex(0x76dbfb)),
        Change::Returning => (t!("Returning|charts"), hex(0x41ffcb)),
        Change::By(n) => {
            let color = if n > 0 { hex(0x68bb28) } else { hex(0xec9d0c) };
            let left = s::line(p, at, Align::Max, &n.unsigned_abs().to_string(), w::font(16.0), color).left();
            let (c, up) = (pos2(left - 11.0, at.y + 1.0), if n > 0 { 1.0 } else { -1.0 });
            p.add(egui::Shape::convex_polygon(vec![c - vec2(0.0, 5.0 * up), c + vec2(5.0, 5.0 * up), c + vec2(-5.0, 5.0 * up)], color, Stroke::NONE));
            return;
        }
    };
    let words = p.layout_no_wrap(label.to_uppercase(), w::font_bold(11.0), hex(0x202327));
    let tag = Rect::from_min_max(pos2((at.x - words.size().x - 12.0).round(), at.y - 8.0), pos2(at.x, at.y + 10.0));
    p.rect_filled(tag, CornerRadius::same(2), fill);
    s::galley(p, tag.center(), Align::Center, words, hex(0x202327));
}

/// Steam's category for the Steam Deck. Nothing for a game that was not looked at.
fn fits_deck(ui: &Ui, center: Pos2, category: u32) {
    let (name, color) = match category {
        3 => (t!("Verified"), hex(0x59bf40)),
        2 => (t!("Playable"), hex(0xffc82c)),
        1 => (t!("Unsupported"), hex(0x8b929a)),
        _ => return,
    };
    let p = ui.painter();
    p.circle_filled(center, 9.0, color);
    let ink = |points: Vec<Pos2>| p.add(egui::Shape::line(points, Stroke::new(2.2, hex(0x212b36))));
    let at = |x: f32, y: f32| center + vec2(x, y);
    match category {
        3 => _ = ink(vec![at(-4.2, 0.4), at(-1.2, 3.4), at(4.4, -3.0)]),
        2 => _ = (ink(vec![at(0.0, -5.0), at(0.0, -3.0)]), ink(vec![at(0.0, -1.0), at(0.0, 5.0)])),
        _ => _ = ink(vec![at(-5.5, 5.5), at(5.5, -5.5)]),
    }
    ui.interact(Rect::from_center_size(center, Vec2::splat(18.0)), ui.scope_id().with(("fits-deck", center.y as i32)), Sense::hover()).on_hover_text(name);
}

/// The step between the lines of the graph, of which four reach over `max`.
fn step(max: f64) -> f64 {
    let raw = (max / 4.0).max(1.0);
    let ten = 10f64.powf(raw.log10().floor());
    [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 7.5, 10.0].into_iter().map(|n| n * ten).find(|n| *n >= raw).unwrap_or(raw)
}

/// Who was signed in over two days, and the highest and the last number.
fn online_graph(ui: &Ui, area: Rect, online: &Online) {
    let p = ui.painter();
    let side = 0.25 * (area.width() - 16.0);
    let plot = Rect::from_min_max(pos2(area.left() + 61.0, area.top() + 41.0), pos2(area.right() - 16.0 - side - 34.0, area.top() + 225.0));
    let step = step(online.peak as f64);
    let y = |n: f64| plot.bottom() - plot.height() * (n / (4.0 * step)) as f32;
    let grey = hex(0x4c5661).gamma_multiply(0.7);
    for i in 0..=4 {
        let at = y(i as f64 * step).round() + 0.5;
        let mut x = plot.left();
        while x < plot.right() {
            p.hline(x..=(x + 2.0).min(plot.right()), at, Stroke::new(1.0, grey));
            x += 8.0;
        }
        if i > 0 {
            p.hline(plot.left() - 7.0..=plot.left() - 1.0, at, Stroke::new(1.0, hex(0x666666)));
            s::line(p, pos2(plot.left() - 9.0, at), Align::Max, &millions(i as f64 * step), w::font(16.0), Color32::WHITE);
        }
    }
    // One bar for every half an hour, as on Steam's page.
    let mut bars: Vec<(u64, u64)> = Vec::new();
    for point in &online.history {
        if bars.last().is_none_or(|b| b.0 / 1800 != point.0 / 1800) {
            bars.push(*point);
        }
    }
    let blue = |a: f32| hex(0x1a9fff).gamma_multiply(a);
    let pitch = plot.width() / bars.len().max(1) as f32;
    let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|at| plot.contains(*at) && ui.rect_contains_pointer(plot));
    for (i, (when, n)) in bars.iter().enumerate() {
        let slot = Rect::from_x_y_ranges(plot.left() + pitch * i as f32..=plot.left() + pitch * (i + 1) as f32, plot.y_range());
        let bar = Rect::from_min_max(pos2(slot.center().x - 1.0, y(*n as f64)), pos2(slot.center().x + 1.0, plot.bottom()));
        let middle = bar.with_max_y(egui::lerp(bar.y_range(), 0.6));
        w::gradient(p, middle, blue(0.7), blue(0.2), false);
        w::gradient(p, bar.with_min_y(middle.bottom()), blue(0.2), Color32::TRANSPARENT, false);
        p.rect_filled(bar.with_max_y(bar.top() + 2.0), web::SQUARE, hex(0x8fd3ff));
        if pointer.is_some_and(|at| slot.x_range().contains(at.x)) {
            p.rect_filled(slot, web::SQUARE, Color32::from_white_alpha(0x18));
            let clock = crate::bigpicture::system::local_time(*when);
            let text = t!("{n} online at {time}|charts", n = web::count(*n), time = ui::date_time(clock.max(0) as u64));
            ui.interact(slot, ui.scope_id().with("online"), Sense::hover()).on_hover_text_at_pointer(text);
        }
    }
    let top = y(online.peak as f64);
    let mut x = plot.left();
    while x < plot.right() {
        p.hline(x..=(x + 6.0).min(plot.right()), top, Stroke::new(1.0, PEAK));
        x += 12.0;
    }
    s::line(p, pos2(plot.left() + 4.0, top + 10.0), Align::Min, &millions(online.peak as f64), w::font_bold(11.0), PEAK);
    let x = area.right() - 16.0 - side;
    for (down, n, name, color) in [(54.0, online.peak, t!("PEAK ONLINE"), PEAK), (144.0, online.now, t!("ONLINE NOW"), hex(0x70c3ff))] {
        s::line(p, pos2(x, area.top() + down), Align::Min, &web::count(n), s::font_light(27.0), Color32::WHITE);
        s::galley(p, pos2(x, area.top() + down + 26.0), Align::Min, s::capitals(p, name, w::font_medium(10.0), 1.0, color), color);
    }
}

/// The banner of the best of a year. True when it was clicked.
fn yearly(ui: &mut Ui, rect: Rect, year: u64) -> bool {
    let title = t!("Best of {year}", year = year);
    let resp = web::spot(ui, "chart-year", rect, &title);
    let p = ui.painter();
    // shortcut: the colour that Steam gave the page of 2025. No public address
    // tells it, so a later year looks the same until its own is written here.
    let (dark, tint) = (hex(0x1b3244), hex(0xa62858));
    p.add(s::shaded(rect, 20, 1, 0.0, |at| {
        let x = (at.x - rect.left()) / rect.width();
        w::mix(dark, tint, if x < 0.5 { ((x - 0.05) / 0.9).max(0.0) } else { x })
    }));
    let color = w::mix(hex(0xe5e5e5), Color32::WHITE, web::over(ui, &resp));
    let half = rect.width() * 0.5;
    for (x, text, font) in [(0.03 * rect.width(), title, w::font_bold(60.0)), (half, t!("A look back at the year's top sellers, best new releases, most played games, and more!").to_owned(), w::font_medium(21.0))] {
        let line = font.size * 1.3;
        let format = egui::TextFormat { line_height: Some(line), ..egui::TextFormat::simple(font, color) };
        let mut job = egui::text::LayoutJob::single_section(text, format);
        job.wrap.max_width = half - 0.03 * rect.width();
        let words = p.layout_job(job);
        p.with_clip_rect(rect.intersect(ui.clip_rect())).galley(pos2(rect.left() + x, rect.center().y - words.size().y / 2.0), words, color);
    }
    p.rect_stroke(rect, web::SQUARE, Stroke::new(1.0, Color32::from_white_alpha(0x80).gamma_multiply(web::over(ui, &resp))), egui::StrokeKind::Outside);
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(rank: u32, id: AppId, name: &str) -> Entry {
        let price = store::Price { final_: Some(1839), initial: Some(2299), discount: 20, currency: "EUR".into(), ..Default::default() };
        Entry { rank, item: QueryItem { app_id: id, name: name.into(), price, ..Default::default() }, weeks: 7, now: 754_569, peak: 1_366_514, ..Default::default() }
    }

    /// A store that has its answers already.
    fn bench(chart: &Chart, count: u32, entries: Vec<Entry>) -> Bench {
        let mut bench = Bench::new();
        let slot = Arc::new(Mutex::new(Load::Ready(Arc::new(entries))));
        let index = Index { week: 1_797_292_800, months: vec![(1_793_491_200, "november_2026".into())], month: vec![9], years: vec![2025], countries: vec![("FR".into(), "France".into())] };
        let store = &mut bench.store;
        store.locale.0 = "fr".into();
        store.steam.charts.lists.insert(format!("{} {count}", chart.path()), slot);
        store.steam.charts.index = Some(Arc::new(Mutex::new(Load::Ready(Arc::new(index)))));
        store.steam.charts.online = Some(Arc::new(Mutex::new(Load::Ready(Arc::new(Online { history: vec![(0, 30_000_000), (3600, 41_510_855)], peak: 41_510_855, now: 31_479_854 })))));
        for id in 1..=9 {
            store.ratings.lock().unwrap().insert(id, Vec::new());
        }
        bench
    }

    fn text<'a>(texts: &'a [(Rect, String)], wanted: &str) -> &'a Rect {
        &texts.iter().find(|t| t.1 == wanted).unwrap_or_else(|| panic!("no {wanted:?} in {:?}", texts.iter().map(|t| &t.1).collect::<Vec<_>>())).0
    }

    #[test]
    fn a_table_has_the_places_of_steams_page() {
        let chart = Chart::Weekly("FR".into(), 1_797_292_800);
        let mut second = entry(2, 2, "Second");
        second.change = Change::By(-3);
        let mut away = entry(3, 3, "Away");
        away.away = true;
        let mut fourth = entry(4, 4, "Fourth");
        fourth.change = Change::New;
        let mut bench = bench(&chart, 100, vec![entry(1, 1, "First"), second, away, fourth]);
        let (_, texts) = bench.frame(|store, ui, _, _| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            store.steam_charts(ui, &chart);
        });
        // The page is 1252 wide: 200 for the list, 2 % of the rest at each side.
        let (left, wide) = (221.0, 0.96 * 1052.0);
        let first = text(&texts, "First");
        assert!((first.left() - (left + 52.0 * wide / 1026.0 + 146.0)).abs() < 2.0, "{first:?}");
        assert!((first.center().y - (226.0 + 32.0)).abs() < 2.0, "{first:?}");
        assert!((text(&texts, "Second").center().y - first.center().y - 67.0).abs() < 1.0);
        // A row without a picture is lower.
        assert!((text(&texts, "Fourth").center().y - text(&texts, "Second").center().y - 100.0).abs() < 1.0);
        assert!(text(&texts, "(not available in your region)").left() > text(&texts, "Away").right() + 15.0);
        for shown in ["WEEKLY TOP SELLERS", "For Tue, 15 December 2026 - Tue, 22 December 2026", "France", "-20%", "3", "NEW", "15 Dec 2026", "November 2026", "2025"] {
            text(&texts, shown);
        }
        assert!((text(&texts, "7").right() - (left + wide - 16.0 * wide / 1026.0)).abs() < 1.5);
    }

    #[test]
    fn what_the_store_did_not_send_is_asked_for_again() {
        let mut bench = bench(&Chart::Played { daily: false }, 100, vec![]);
        let page = |store: &mut Store, ui: &mut Ui, _: &Theme, _: &mut Ctx| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            store.steam_charts(ui, &Chart::Overview);
        };
        let said = |texts: &[(Rect, String)]| texts.iter().filter(|t| t.1 == "Try again").count();
        assert_eq!(said(&bench.frame(page).1), 0);
        let fail = |bench: &mut Bench| {
            bench.store.steam.charts.index = Some(Arc::new(Mutex::new(Load::Failed("HTTP 500".into()))));
            bench.store.steam.charts.online = Some(Arc::new(Mutex::new(Load::Failed("HTTP 500".into()))));
        };
        fail(&mut bench);
        // The graph, the list at the left, and the tiles.
        let texts = bench.frame(page).1;
        assert_eq!(said(&texts), 3);
        let first = text(&texts, "Try again").center();
        bench.click(first, page);
        assert!(!failed(&bench.store.steam.charts.online), "asked again");
        fail(&mut bench);
        bench.store.steam_charts_opened();
        assert!(bench.store.steam.charts.index.is_none() && bench.store.steam.charts.online.is_none());
        // Of the lists only the one that failed.
        let mut bench = self::bench(&Chart::Played { daily: false }, 100, vec![]);
        bench.store.steam.charts.lists.insert("x 100".into(), Arc::new(Mutex::new(Load::Failed("HTTP 500".into()))));
        bench.store.steam_charts_opened();
        assert_eq!(bench.store.steam.charts.lists.keys().collect::<Vec<_>>(), ["mostplayed 100"]);
    }

    #[test]
    fn the_list_of_the_daily_players_shows_the_address_that_the_website_has() {
        let mut bench = Bench::new();
        bench.store.open(View::Charts(Chart::Played { daily: true }));
        assert_eq!(bench.store.page_url(1), "https://store.steampowered.com/charts/mostplayed");
        assert_eq!(view_arg(&bench.store.view).as_deref(), Some("charts:mostplayed/daily"));
    }

    #[test]
    fn a_click_opens_the_game_or_another_chart() {
        let chart = Chart::Played { daily: false };
        let mut bench = bench(&chart, 100, vec![entry(1, 1, "First"), entry(2, 2, "Second")]);
        bench.store.view = View::Charts(chart.clone());
        let page = |store: &mut Store, ui: &mut Ui, _: &Theme, _: &mut Ctx| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if let View::Charts(chart) = store.view.clone() {
                store.steam_charts(ui, &chart);
            }
        };
        let (_, texts) = bench.frame(page);
        text(&texts, "754,569");
        let at = text(&texts, "Second").center();
        bench.click(at, page);
        assert!(bench.store.view == View::App(2));
        assert_eq!(bench.store.nav_out, Some(Some("app:2".into())));
        bench.store.view = View::Charts(chart);
        let week = text(&bench.frame(page).1, "8 Dec 2026").center();
        bench.click(week, page);
        assert!(bench.store.view == View::Charts(Chart::Weekly("FR".into(), 1_796_688_000)));
        assert_eq!(view_arg(&bench.store.view).as_deref(), Some("charts:topsellers/FR/2026-12-8"));
    }

    #[test]
    fn the_overview_has_the_first_five_of_two_lists() {
        let chart = Chart::Played { daily: false };
        let mut bench = bench(&chart, 100, (1..=6).map(|i| entry(i, i, &format!("Game {i}"))).collect());
        let (_, texts) = bench.frame(|store, ui, _, _| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            store.steam_charts(ui, &Chart::Overview);
        });
        for shown in ["CHARTS OVERVIEW", "41,510,855", "31,479,854", "60M", "41M", "Game 1", "Game 5", "SEE ALL 100 MOST PLAYED"] {
            text(&texts, shown);
        }
        assert!(texts.iter().all(|t| t.1 != "Game 6"));
        assert!((text(&texts, "Game 3").center().y - text(&texts, "Game 2").center().y - 40.0).abs() < 1.0);
        assert_eq!([41_510_855.0, 12e6, 350.0].map(step), [15e6, 3e6, 100.0]);
    }
}
