//! The home page of the library: what's new, the shelves and all games.
//!
//! Sizes and colors are Steam's at scale 1. The page is painted at fixed
//! places inside blocks of a known height, so rows out of view cost nothing.

use super::side::Kind;
use super::*;
use crate::bigpicture::system::local_time;
use crate::steam::cover::{self, Big, Cover, Facts, Size};
use crate::steam::glyphs;
use egui::emath::easing::cubic_in_out;
use egui::{Id, Mesh, Painter, Popup, Pos2, RectAlign, Role, Shape, Vec2, WidgetInfo};
use store::events::{EventKind, GameEvent};
use ui::steam_style::{self as s, hex};

const SQUARE: CornerRadius = CornerRadius::ZERO;
const DAY: u64 = 86_400;
/// Steam's own limit.
const MOST_SHELVES: usize = 20;
/// Games in "Recent Games". Steam's list ends too; where was not found out.
const MOST_RECENT: usize = 30;
/// Cards in "What's New", as in Steam.
const MOST_NEWS: usize = 18;

// ---------- what is kept ----------

/// How the games of a shelf or of a collection are sorted, in the order of Steam's list.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) enum Order {
    #[default]
    Name,
    Friends,
    Achievements,
    Hours,
    Played,
    Released,
    Added,
    Size,
    Metacritic,
    Reviews,
}

impl Order {
    pub(super) const ALL: [Self; 10] = [
        Self::Name,
        Self::Friends,
        Self::Achievements,
        Self::Hours,
        Self::Played,
        Self::Released,
        Self::Added,
        Self::Size,
        Self::Metacritic,
        Self::Reviews,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Name => t!("Alphabetical"),
            Self::Friends => t!("Friends Playing"),
            Self::Achievements => t!("% of Achievements Complete"),
            Self::Hours => t!("Hours Played"),
            Self::Played => t!("Last Played"),
            Self::Released => t!("Release Date|steam"),
            Self::Added => t!("Date Added to Library"),
            Self::Size => t!("Size on Disk"),
            Self::Metacritic => t!("Metacritic Score"),
            Self::Reviews => t!("Steam Review"),
        }
    }

    /// Games that are equal in this order stay by name.
    pub(super) fn sort(self, games: &mut [&Game]) {
        use std::cmp::Reverse;
        games.sort_by(|a, b| model::cmp_ignore_case(a.sorts_as(), b.sorts_as()));
        match self {
            Self::Name => {}
            Self::Friends => games.sort_by_key(|g| Reverse(g.friends.len())),
            Self::Achievements => games.sort_by_key(|g| Reverse(g.complete().map_or(-1, |n| n as i32))),
            Self::Hours => games.sort_by_key(|g| Reverse(g.minutes)),
            Self::Played => games.sort_by_key(|g| Reverse(g.played)),
            Self::Released => games.sort_by_key(|g| Reverse(g.released)),
            Self::Added => games.sort_by_key(|g| Reverse(g.added)),
            Self::Metacritic => games.sort_by_key(|g| Reverse(g.metacritic)),
            Self::Reviews => games.sort_by_key(|g| Reverse(g.reviews)),
            Self::Size => games.sort_by_key(|g| (!g.installed, Reverse(g.size))),
        }
    }
}

/// What a shelf shows.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
enum Show {
    Favorites,
    /// One of the player's collections, by [`collection_key`].
    Collection(String),
    /// The player's own games, and those of the rest of the family.
    Mine,
    Family,
    Uncategorized,
    All,
    Recent,
    /// Games that Steam suggests.
    PlayNext,
    /// The collections themselves.
    Collections,
    Soundtracks,
    /// Of a newer version of Aurora. The shelf is kept, but not shown.
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Shelf {
    /// Different for every shelf; two shelves may show the same.
    id: u32,
    /// Nothing until the player has chosen.
    show: Option<Show>,
    #[serde(deserialize_with = "lenient")]
    order: Order,
    /// All rows, not only the first one.
    open: bool,
}

/// What these views keep between two starts. It is read with [`lenient`].
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::builtin::library) struct Saved {
    shelves: Vec<Shelf>,
    /// No events and announcements in "What's New".
    updates_only: bool,
    /// How much news of a game the player wants, from -2 to 2. Not in the list: 0.
    interest: BTreeMap<AppId, i8>,
    /// Posts the player took away, by their id.
    removed: BTreeSet<String>,
    /// The order of the page of a collection. Steam has one for all of them.
    pub(super) order: Order,
    /// The last suggestions for "Play Next", for the time before the next answer.
    play_next: Vec<AppId>,
    /// Games that the player does not want to see there, the last one at the end.
    pub(super) dismissed: Vec<AppId>,
}

impl Default for Saved {
    /// Steam's own shelves.
    fn default() -> Self {
        let shelf = |id, show, open| Shelf { id, show: Some(show), open, ..Default::default() };
        let shelves = vec![shelf(1, Show::Recent, false), shelf(3, Show::PlayNext, false), shelf(2, Show::All, true)];
        Self { shelves, updates_only: false, interest: BTreeMap::new(), removed: BTreeSet::new(), order: Order::Name, play_next: Vec::new(), dismissed: Vec::new() }
    }
}

impl Saved {
    /// A collection was deleted, and its shelves with it.
    pub(in crate::builtin::library) fn forget_collection(&mut self, key: &str) {
        self.shelves.retain(|s| !matches!(&s.show, Some(Show::Collection(k)) if k == key));
    }

    /// The collection `old` goes by another key from now on.
    pub(in crate::builtin::library) fn rekey_collection(&mut self, old: &str, key: &str) {
        for shelf in &mut self.shelves {
            if let Some(Show::Collection(k)) = &mut shelf.show && k == old {
                *k = key.to_owned();
            }
        }
    }
}

/// What these views remember between frames.
#[derive(Default)]
pub(in crate::builtin::library) struct State {
    pub(in crate::builtin::library) saved: Saved,
    /// Height of all shelves in the last frame: their gradient goes by it.
    height: f32,
    /// The shelves are being put in order.
    moving: Option<Moving>,
    /// The settings of "What's New" are open.
    news_settings: bool,
    /// The game whose news were just raised (true) or lowered, and when.
    changed: Option<(AppId, bool, f64)>,
    /// The account for which the progress in all achievements was asked, and when.
    achievements_of: Option<(SteamId, std::time::Instant)>,
    /// The last question for games of "Play Next".
    asked: Option<Asked>,
    /// The shelf that something was chosen for last: it shows also when it is empty.
    chosen: Option<u32>,
    /// The shelf that the keyboard has just moved, to be scrolled into view.
    stepped: Option<u32>,
}

/// A question for the games of "Play Next".
struct Asked {
    who: SteamId,
    /// The games that Steam was to leave out.
    without: BTreeSet<AppId>,
    since: std::time::Instant,
    /// Whether Steam had an answer.
    answered: Option<bool>,
}

impl State {
    /// Steam's answer for "Play Next".
    pub(super) fn suggest(&mut self, answer: &Result<Vec<AppId>, String>) {
        if let Ok(games) = answer {
            self.saved.play_next = games.clone();
        }
        if let Some(asked) = &mut self.asked {
            asked.answered = Some(answer.is_ok());
        }
    }
}

/// While shelves are put in order each one is only its title.
#[derive(Default)]
struct Moving {
    held: Option<Held>,
}

/// The shelf that goes with the pointer. It moves as far as the pointer has
/// moved: the list folds up when a shelf is taken, so what lies under the
/// pointer then is another one.
#[derive(Clone, Copy)]
struct Held {
    /// Its place in the list, now and when it was taken.
    place: usize,
    from: usize,
    /// The height of the pointer when it was taken.
    at: f32,
}

// ---------- the games ----------

/// A game as the shelves and grids need it.
#[derive(Default)]
pub(super) struct Game {
    pub(super) id: AppId,
    pub(super) name: String,
    /// Another name to sort it by.
    sort_name: Option<String>,
    pub(super) kind: Kind,
    /// Not from Steam.
    custom: bool,
    pub(super) installed: bool,
    /// It passes the filters of the column.
    pub(super) listed: bool,
    /// The same without the list of types: "All Games" does not go by that.
    fits: bool,
    /// In a family: whether the player owns it, and all copies.
    borrowed: bool,
    copies: usize,
    pub(super) minutes: u64,
    /// Minutes in the last two weeks.
    lately: u64,
    pub(super) played: u64,
    added: u64,
    pub(super) released: u64,
    pub(super) metacritic: Option<u8>,
    /// The class of its Steam reviews and the percentage of positive ones.
    pub(super) reviews: (u8, u8),
    pub(super) size: u64,
    /// Unlocked and all achievements, where they are known.
    achievements: Option<(u32, u32)>,
    /// Avatars and state colors of the friends who play it now.
    friends: Vec<(String, Color32)>,
}

impl Game {
    fn sorts_as(&self) -> &str {
        self.sort_name.as_deref().unwrap_or(&self.name)
    }

    /// When something last happened with it.
    fn active(&self) -> u64 {
        self.played.max(self.added)
    }

    /// Got in the last 30 days, never played and not installed.
    fn is_new(&self, now: u64) -> bool {
        self.played == 0 && self.minutes == 0 && !self.installed && self.added + 30 * DAY > now
    }

    fn complete(&self) -> Option<u32> {
        self.achievements.filter(|a| a.1 > 0).map(|(done, all)| done * 100 / all)
    }

    /// The line under its cover in an order other than by name, and the color
    /// of a score. Steam writes nothing for its own reviews.
    fn note(&self, order: Order) -> Option<(String, Option<Color32>)> {
        let date = |t: u64| (t > 0).then(|| ui::date(t));
        let text = match order {
            Order::Name | Order::Friends | Order::Reviews => None,
            Order::Hours if self.minutes >= 120 => Some(t!("{n} hours|steam", n = hours(self.minutes))),
            Order::Hours => (self.minutes > 0).then(|| t!("{n} minutes|steam", n = self.minutes)),
            Order::Played => date(self.played),
            Order::Released => date(self.released),
            Order::Added => date(self.added),
            Order::Size => self.installed.then(|| ui::bytes(self.size)),
            // Nothing while Steam has not said how many there are.
            Order::Achievements => self.achievements.map(|_| self.complete().map_or_else(|| t!("No Achievements").to_string(), |n| t!("{n}% Complete", n = n))),
            Order::Metacritic => {
                let color = |n| if n >= 70 { hex(0x00ce7a) } else if n >= 50 { hex(0xffbd3f) } else { hex(0xff6874) };
                return self.metacritic.map(|n| (n.to_string(), Some(color(n))));
            }
        };
        text.map(|text| (text, None))
    }

    /// What the card beside its cover tells.
    pub(super) fn facts(&self, download: Option<(String, f32)>) -> Facts<'_> {
        // Aurora does not count how long a game added by hand is played.
        // Steam says nothing of the kind about a soundtrack.
        let lines = if self.custom || self.kind == Kind::Soundtracks { Vec::new() } else { self.play_time().into() };
        Facts { friends: &self.friends, download, lines }
    }

    /// The two lines under "Time played".
    fn play_time(&self) -> [String; 2] {
        [
            if self.lately >= 120 { t!("Last two weeks: {n} hrs", n = hours(self.lately)) } else { t!("Last two weeks: {n} min", n = self.lately) },
            if self.minutes >= 120 { t!("Total: {n} hrs", n = hours(self.minutes)) } else { t!("Total: {n} min", n = self.minutes) },
        ]
    }
}

/// Hours with at most one decimal: "7.8", "120".
fn hours(minutes: u64) -> String {
    let n = (minutes as f64 / 6.0).round() / 10.0;
    let text = if n.fract() == 0.0 { format!("{n:.0}") } else { format!("{n:.1}") };
    match i18n::language().code() {
        "fr" | "es" | "ru" => text.replace('.', ","),
        _ => text,
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A day in Steam's words: today, yesterday, this week, some weeks ago, a month.
/// Both times are of the same clock.
fn day_name(time: u64, now: u64) -> String {
    let ((year, month, _), (this_year, this_month, _)) = (ui::calendar_date(time), ui::calendar_date(now));
    match (now / DAY).saturating_sub(time / DAY) {
        0 => t!("Today|steam").to_string(),
        1 => t!("Yesterday|steam").to_string(),
        2..=6 => t!("This week|steam").to_string(),
        days if (year, month) == (this_year, this_month) => match (days - 7) / 7 + 1 {
            1 => t!("1 week ago").to_string(),
            n => t!("{n} weeks ago", n = n),
        },
        _ => {
            let name = ActivityGroup::Month(std::cmp::Reverse((year, month))).label(this_year);
            if i18n::language() == i18n::Lang::English { name } else { name.to_lowercase() }
        }
    }
}

/// The title over the games last played in the same month.
pub(super) fn played_group(time: u64) -> String {
    let (there, now) = (local_time(time), local_time(now()));
    match (ui::calendar_date(now).0 - ui::calendar_date(there).0, time) {
        (_, 0) => t!("Never|steam").into(),
        (11.., _) => t!("10+ years ago").into(),
        _ => day_name(there, now),
    }
}

// ---------- rows that page sideways ----------

/// A movement of half a second from one place to another.
#[derive(Clone, Copy, Default)]
struct Slide {
    from: f32,
    to: f32,
    since: f64,
}

fn slide_to(ui: &Ui, id: Id, from: f32, to: f32) {
    let since = ui.input(|i| i.time);
    ui.data_mut(|d| d.insert_temp(id, Slide { from, to, since }));
    ui.ctx().request_repaint();
}

/// Where a movement is now, until it has ended.
fn sliding(ui: &Ui, id: Id) -> Option<f32> {
    let slide = ui.data(|d| d.get_temp::<Slide>(id))?;
    let k = (ui.input(|i| i.time) - slide.since) as f32 / 0.5;
    if k >= 1.0 {
        ui.data_mut(|d| d.remove_temp::<Slide>(id));
        return Some(slide.to);
    }
    ui.ctx().request_repaint();
    Some(egui::lerp(slide.from..=slide.to, cubic_in_out(k)))
}

/// Things side by side that only the arrows of their heading and a sideways
/// wheel move. They show a little beyond their column, and fade there.
struct Strip {
    id: Id,
    /// The column they stand in.
    view: Rect,
    /// Where each thing starts and ends, from the start of the first one.
    spans: Vec<(f32, f32)>,
    offset: f32,
}

impl Strip {
    const BESIDE: f32 = 24.0;

    fn new(ui: &Ui, id: Id, view: Rect, spans: Vec<(f32, f32)>) -> Self {
        let mut offset = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
        if ui.rect_contains_pointer(view) {
            let by = ui.input(|i| i.smooth_scroll_delta().x);
            if by != 0.0 {
                offset -= by;
                ui.data_mut(|d| d.remove_temp::<Slide>(id.with("slide")));
            }
        }
        if let Some(at) = sliding(ui, id.with("slide")) {
            offset = at;
        }
        let mut strip = Self { id, view, spans, offset };
        strip.offset = offset.clamp(0.0, strip.last());
        ui.data_mut(|d| d.insert_temp(id, strip.offset));
        strip
    }

    /// The furthest it goes: the last thing ends with the column.
    fn last(&self) -> f32 {
        (self.spans.last().map_or(0.0, |s| s.1) - self.view.width()).max(0.0)
    }

    /// Whether there is more at the left and at the right.
    fn more(&self) -> [bool; 2] {
        [self.offset >= 1.0, self.offset < self.last() - 0.5]
    }

    /// Where an arrow leads. Right: the first thing that is cut comes to the
    /// start. Left: what was first is the first one out of view.
    fn page(&self, right: bool) -> f32 {
        let room = self.view.width() + Self::BESIDE;
        let first = self.spans.iter().position(|s| s.0 >= self.offset - 0.5).unwrap_or(0);
        let to = if right {
            self.spans[first..].iter().find(|s| s.1 > self.offset + room).map(|s| s.0)
        } else {
            let end = self.spans.get(first).map_or(0.0, |s| s.1);
            self.spans[..first].iter().rev().find(|s| end - s.0 > room).map(|s| s.0)
        };
        to.unwrap_or(if right { self.last() } else { 0.0 }).min(self.last())
    }

    fn go(&self, ui: &Ui, right: bool) {
        slide_to(ui, self.id.with("slide"), self.offset, self.page(right));
    }

    /// Call `add` with the place of every thing that shows, and fade the ends
    /// into `ground`, the color of the page at a height.
    fn show(&self, ui: &mut Ui, ground: impl Fn(f32) -> Color32, mut add: impl FnMut(&mut Ui, usize, f32)) {
        let seen = self.view.expand2(vec2(Self::BESIDE, 0.0)).intersect(ui.clip_rect());
        let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(self.id).max_rect(self.view));
        inner.set_clip_rect(seen);
        for (i, &(from, to)) in self.spans.iter().enumerate() {
            let x = self.view.left() + from - self.offset;
            if x < seen.right() && x + to - from > seen.left() {
                add(&mut inner, i, x.round());
            }
        }
        let [left, right] = self.more();
        let (p, from, to) = (inner.painter(), self.view.left(), self.view.right());
        let part = |a: f32, b: f32| Rect::from_x_y_ranges(a..=b, self.view.y_range());
        if left {
            veil(p, part(from - 24.0, from - 12.0), &ground, [1.0, 1.0]);
            veil(p, part(from - 12.0, from), &ground, [1.0, 0.0]);
        }
        if right {
            veil(p, part(to, to + 18.0), &ground, [0.0, 1.0]);
            veil(p, part(to + 18.0, to + 24.0), &ground, [1.0, 1.0]);
        }
    }
}

/// `ground` over `rect`, as strong as `sides` says at its left and right edge.
fn veil(p: &Painter, rect: Rect, ground: &impl Fn(f32) -> Color32, sides: [f32; 2]) {
    const N: u32 = 16;
    let mut mesh = Mesh::default();
    for j in 0..=N {
        let y = egui::lerp(rect.y_range(), j as f32 / N as f32);
        for (x, strength) in [rect.left(), rect.right()].into_iter().zip(sides) {
            mesh.colored_vertex(pos2(x, y), ground(y).gamma_multiply(strength));
        }
    }
    for j in 0..N {
        mesh.add_triangle(2 * j, 2 * j + 1, 2 * j + 2);
        mesh.add_triangle(2 * j + 2, 2 * j + 1, 2 * j + 3);
    }
    p.add(mesh);
}

// ---------- small things of the page ----------

/// A gradient from top to bottom through the colors of `stops`, which stand at
/// 0 to 1 of the height. The last color goes on to the end.
fn down(rect: Rect, stops: &[(f32, Color32)]) -> Mesh {
    let mut mesh = Mesh::default();
    let end = stops.last().filter(|s| s.0 < 1.0).map(|s| (1.0, s.1));
    for (i, (k, color)) in stops.iter().copied().chain(end).enumerate() {
        let (y, i) = (egui::lerp(rect.y_range(), k), 2 * i as u32);
        mesh.colored_vertex(pos2(rect.left(), y), color);
        mesh.colored_vertex(pos2(rect.right(), y), color);
        if i > 0 {
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i, i - 1, i + 1);
        }
    }
    mesh
}

/// The color of that gradient at `k` of its height.
fn down_at(stops: &[(f32, Color32)], k: f32) -> Color32 {
    match stops.windows(2).find(|p| k <= p[1].0) {
        Some(p) => w::mix(p[0].1, p[1].1, (k - p[0].0) / (p[1].0 - p[0].0)),
        None => stops.last().map_or(Color32::BLACK, |s| s.1),
    }
}

/// A page of the library that scrolls: its bar in a gutter of its own and,
/// once it is more than `far` down, the tab that leads back to the top.
pub(super) fn scroll_page(ui: &mut Ui, id: &str, far: f32, add: impl FnOnce(&mut Ui)) {
    let page = ui.max_rect();
    let key = ui.scope_id().with((id, "to-top"));
    let gutter = ui.painter().add(Shape::Noop);
    s::library_scroll_bar(ui);
    let mut area = w::page_scroll(ui, egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]));
    if let Some(y) = sliding(ui, key) {
        area = area.vertical_scroll_offset(y);
    }
    let out = area.show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        add(ui);
    });
    if out.content_size.y > out.inner_rect.height() {
        let rect = page.with_min_x(page.right() - 12.0);
        ui.painter().set(gutter, Shape::rect_filled(rect, SQUARE, Color32::from_rgba_unmultiplied(0x20, 0x22, 0x24, 0x33)));
    }
    let at = out.state.clamped_offset().y;
    let k = ui.ctx().animate_bool_with_time(key.with("tab"), at > far, 0.3);
    if k == 0.0 {
        return;
    }
    let p = ui.painter_at(page);
    let text = s::capitals(&p, t!("Scroll To Top"), w::font(12.0), 1.0, hex(0x7cc4ff));
    // Steam centers it in the window, not in the page.
    let middle = ui.ctx().content_rect().center().x.max(page.left() + text.size().x / 2.0 + 40.0);
    let tab = Rect::from_min_size(pos2((middle - text.size().x / 2.0 - 32.0).round(), page.bottom() - 24.0 + 30.0 * (1.0 - k)), vec2(text.size().x + 64.0, 24.0));
    let resp = ui.interact(tab, key.with("button"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Scroll To Top")));
    let radius = CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 };
    let bright = if resp.hovered() { 2.0 } else { 1.0 };
    let lit = |c: Color32| Color32::from_rgb((c.r() as f32 * bright) as u8, (c.g() as f32 * bright) as u8, (c.b() as f32 * bright) as u8);
    p.add(egui::epaint::Shadow { offset: [0, 0], blur: 8, spread: 0, color: Color32::from_black_alpha(136) }.as_shape(tab, radius));
    w::gradient_rounded(&p, tab, lit(hex(0x1657c7)), lit(hex(0x292d32)), false, radius);
    s::galley(&p, tab.center(), Align::Center, text, lit(hex(0x7cc4ff)));
    s::focus(ui, &resp, tab.shrink(2.0), SQUARE);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        slide_to(ui, key, at, 0.0);
    }
}

/// The two arrows of a row that pages, from `x` on. Which one was clicked.
fn arrows(ui: &Ui, id: Id, x: f32, y: f32, more: [bool; 2]) -> Option<bool> {
    let mut clicked = None;
    for (i, on) in more.into_iter().enumerate() {
        let right = i == 1;
        let spot = Rect::from_center_size(pos2(x + 10.0 + 30.0 * i as f32, y), Vec2::splat(20.0));
        let resp = ui.interact(spot, id.with(("arrow", i)), if on { Sense::click() } else { Sense::hover() });
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, if right { t!("Next") } else { t!("Previous") }));
        let color = Color32::WHITE.gamma_multiply(if !on { 0.2 } else if resp.hovered() { 1.0 } else { 0.8 });
        let (tip, back) = if right { (spot.right() - 2.0, -8.5) } else { (spot.left() + 2.5, 8.5) };
        let points = vec![pos2(tip + back, y - 8.0), pos2(tip, y), pos2(tip + back, y + 8.0)];
        ui.painter().add(Shape::line(points, Stroke::new(1.6, color)));
        s::focus(ui, &resp, spot, CornerRadius::same(2));
        if on && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(right);
        }
    }
    clicked
}

/// The frame of the two lists of a shelf heading, at `corner` or, without room
/// below, over `above`.
fn list_under<R>(resp: &egui::Response, corner: Pos2, above: f32, width: f32, add: impl FnOnce(&mut Ui) -> R) {
    let shadow = resp.ctx.global_style().visuals.popup_shadow;
    let frame = s::menu_frame(0).inner_margin(Margin::symmetric(0, 8)).shadow(shadow);
    let anchor = Rect::from_min_max(pos2(corner.x, above), pos2(corner.x + width, corner.y));
    Popup::menu(resp).anchor(anchor).align(RectAlign::BOTTOM_START).gap(0.0).frame(frame).width(width).show(|ui| {
        ui.set_min_width(width);
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui)
    });
}

/// One line of text that ends in three dots where it is wider than `width`.
pub(super) fn cut(p: &Painter, text: &str, format: egui::TextFormat, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(40.0));
    p.layout_job(job)
}

/// "SORT BY" and the chosen order.
fn sort_words(p: &Painter, order: Order) -> [Arc<egui::Galley>; 2] {
    [s::capitals(p, t!("Sort By|steam"), s::font_light(14.0), 1.0, hex(0xa0a1a5)), p.layout_no_wrap(order.label().to_owned(), w::font(12.0), Color32::PLACEHOLDER)]
}

/// "SORT BY" and the list of orders, from `at` on. The end of it, and the choice.
pub(super) fn sort_by(ui: &Ui, id: Id, at: Pos2, order: Order) -> (f32, Option<Order>) {
    let p = ui.painter();
    let [title, text] = sort_words(p, order);
    let end = s::galley(p, at + vec2(0.0, 1.5), Align::Min, title, hex(0xa0a1a5)).right();
    let label = order.label();
    let button = Rect::from_min_size(pos2((end + 8.0).round(), at.y - 10.0), vec2((text.size().x + 29.0).round(), 21.0));
    let resp = ui.interact(button, id.with("sort"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{} {label}", t!("Sort By|steam"))));
    let lit = resp.hovered() || Popup::is_id_open(ui.ctx(), Popup::default_response_id(&resp));
    p.rect_filled(button, CornerRadius::same(3), Color32::from_white_alpha(26));
    s::galley(p, pos2(button.left() + 6.0, button.center().y - 0.5), Align::Min, text, if lit { Color32::WHITE } else { hex(0xcccccc) });
    chevron(p, pos2(button.right() - 10.5, button.center().y + 0.5), hex(0x969696));
    s::focus(ui, &resp, button, CornerRadius::same(3));
    let mut picked = None;
    list_under(&resp, pos2(button.left() - 70.0, button.bottom() + 2.0), button.top() + 2.0, 230.0, |ui| {
        for choice in Order::ALL {
            if s::drop_row(ui, s::List::SORT, choice.label(), choice == order).clicked() {
                picked = Some(choice);
                ui.close();
            }
        }
    });
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    (button.right(), picked)
}

// ---------- the page ----------

/// Behind the page, where nothing covers it.
const BEHIND: [(f32, Color32); 3] = [(0.0, hex(0x2d333c)), (0.2, hex(0x23272d)), (0.6, hex(0x171d25))];
/// Behind "What's New".
const NEWS: [(f32, Color32); 3] = [(0.0, hex(0x2d333c)), (0.2, hex(0x2d333c)), (1.0, hex(0x171d25))];
/// Behind the shelves.
const SHELVES: [(f32, Color32); 2] = [(0.0, hex(0x2d333c)), (0.2, hex(0x24282f))];

impl Library {
    /// The home page.
    pub(crate) fn steam_home(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        let page = ui.max_rect();
        let size = Size::of(page.size());
        if ctx.state.online() && ctx.state.family.is_none() {
            self.load_family(ctx); // for the family's shelf and the number of copies
        }
        self.steam_ask_play_next(ctx);
        let stock = self.steam_stock(ctx);
        ui.painter().add(down(page, &BEHIND));
        scroll_page(ui, "steam-home", 1000.0, |ui| {
            if self.whats_new_enabled() {
                self.steam_whats_new(ui, ctx, size, &stock);
            }
            if stock.is_empty() {
                if ctx.state.apps.is_none() {
                    ui.add_space(60.0);
                    w::loading(ui, t, t!("Loading your library…"));
                } else {
                    empty_library(ui, ctx);
                }
                return;
            }
            self.steam_shelves(ui, t, ctx, size, &stock);
        });
        self.steam_news_settings(ui, &stock);
        true
    }

    /// "Update News" of the View menu.
    pub(crate) fn steam_news(&mut self, _ui: &mut Ui, _t: &Theme, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Every game of the page that is open: all that are not hidden on the home
    /// page, the hidden ones, or the soundtracks.
    pub(super) fn steam_stock(&mut self, ctx: &Ctx) -> Vec<Game> {
        let kept = &self.steam.kept;
        // A collection may have been opened from one of these two pages.
        let page = self.collections_view.is_none();
        let (hidden, music) = (page && self.hidden_only, page && self.soundtracks_only);
        // The hidden page has all types, so that everything can be shown again there.
        let kind_on = |kind| kept.kinds.is_empty() || kept.kinds.contains(&kind) || hidden || music;
        let mut rows = self.rows(ctx);
        rows.retain(|row| {
            // Tools are only counted where they can be listed.
            let tool = row.kind == Kind::Tools && !kind_on(Kind::Tools);
            !tool && self.hidden.contains(&row.id) == hidden && (row.kind == Kind::Soundtracks || !music)
        });

        let mine: HashMap<AppId, &model::PlayerGame> =
            ctx.state.player_games.get(&ctx.state.steam_id).and_then(|r| r.as_ref().ok()).into_iter().flatten().map(|g| (g.app_id, g)).collect();
        let shared: HashMap<AppId, &[SteamId]> =
            family(ctx.state).into_iter().flat_map(|f| &f.shared).filter(|a| !a.excluded).map(|a| (a.app_id, a.owners.as_slice())).collect();
        let mut players: HashMap<AppId, Vec<(String, Color32)>> = HashMap::new();
        for p in ctx.state.friends.iter().filter(|f| *f.1 == model::Relationship::Friend).filter_map(|f| ctx.state.personas.get(f.0)) {
            if let Some(game) = p.game_app_id {
                let away = matches!(p.state, model::PersonaState::Away | model::PersonaState::Snooze);
                let color = if away { hex(0x7ab70e) } else { hex(0xa1f410) };
                players.entry(game).or_default().push((art::avatar(p.avatar_hash.as_deref()), color));
            }
        }
        let names = self.sort_names();
        rows.iter()
            .map(|e| {
                let (own, here) = (mine.get(&e.id), e.installed);
                let owners = shared.get(&e.id).copied().unwrap_or_default();
                let fits = (!kept.linux || e.runs_on_linux()) && (!kept.ready || e.here());
                Game {
                    id: e.id,
                    name: e.name.to_string(),
                    sort_name: names.get(&e.id).map(|n| n.to_string()),
                    kind: e.kind,
                    custom: e.custom.is_some(),
                    installed: e.here(),
                    listed: fits && kind_on(e.kind),
                    fits,
                    borrowed: !owners.is_empty() && !owners.contains(&ctx.state.steam_id),
                    copies: owners.len(),
                    minutes: here.and_then(|g| g.playtime_minutes).max(own.map(|g| g.playtime_minutes)).unwrap_or(0),
                    lately: own.map_or(0, |g| g.playtime_2weeks),
                    played: here.and_then(|g| g.last_played).max(own.and_then(|g| g.last_played)).unwrap_or(0),
                    added: e.owned.and_then(|o| o.acquired_at).unwrap_or(0),
                    released: e.owned.and_then(|o| o.released).unwrap_or(0),
                    metacritic: e.owned.and_then(|o| o.metacritic),
                    reviews: e.owned.map_or((0, 0), |o| o.reviews),
                    size: here.map_or(0, |g| g.size_on_disk),
                    achievements: ctx.state.achievements.get(&e.id).copied(),
                    friends: players.remove(&e.id).unwrap_or_default(),
                }
            })
            .collect()
    }

    /// A cover in `rect` with everything the library does with one. `recent`:
    /// it shows whether the game is installed. `order`: what its shelf is sorted by.
    pub(super) fn steam_cover(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, rect: Rect, game: &Game, recent: bool, order: Order) {
        let picture = self.steam_picture(ctx, game);
        let small = rect.width() < 154.0;
        // Where covers are portraits, the one of a soundtrack is a square in their middle.
        let square = Rect::from_min_size(rect.min + vec2(0.0, rect.width() / 4.0), Vec2::splat(rect.width()));
        let rect = if game.kind == Kind::Soundtracks && rect.height() > rect.width() { square } else { rect };
        let download = self.steam_download(ctx, game.id);
        // The glyph stays during a download, and a click then pauses it.
        let setup = setup_state(ctx, game.id, game.installed);
        let get = match &setup {
            Setup::NotInstalled => Some(t!("Install")),
            Setup::Downloading(d) if !game.installed && !d.paused => Some(t!("Pause download")),
            _ => None,
        };
        let friends: &[_] = if matches!(order, Order::Name | Order::Friends) { &game.friends } else { &[] };
        let c = Cover {
            id: game.id,
            name: &game.name,
            picture: &picture,
            mark: game.is_new(now()).then(|| if small { t!("New|steam") } else { t!("New to library") }),
            get: get.filter(|_| recent),
            friends,
            copies: game.copies,
            note: game.note(order),
            progress: download.as_ref().map(|d| d.1),
        };
        let shown = cover::show(ui, rect, &c, self.dragging_game.is_none());
        match setup {
            Setup::NotInstalled if shown.button => self.install_dialog = Some(InstallDialog::new(game.id, ctx)),
            _ if shown.button => self.run_main_action(ctx, game.id),
            _ => {}
        }
        self.steam_cover_input(t, ctx, &shown.resp, game, &c, true, download);
    }

    /// The portrait picture of a game: the player's own, or the one of Steam.
    fn steam_picture(&self, ctx: &Ctx, game: &Game) -> String {
        match self.custom_index(game.id) {
            Some(i) => self.custom_capsule(i).unwrap_or_default(),
            // A soundtrack has the picture on the front of the album.
            None if let Some(cover) = ctx.state.apps.as_ref().and_then(|a| a.get(&game.id)?.album.as_ref()?.cover.as_deref())
                && props::custom_art(game.id, "capsule").is_none() =>
            {
                art::icon(game.id, cover)
            }
            None => props::capsule_for(game.id, &ctx.local.steam_root, ctx.state.steam_id, &ctx.local.accounts),
        }
    }

    /// Clicks, drags, the menu and the card of a cover.
    fn steam_cover_input(&mut self, t: &Theme, ctx: &mut Ctx, resp: &egui::Response, game: &Game, c: &Cover, leaning: bool, download: Option<(String, f32)>) {
        if self.dragging_game.is_none() {
            cover::card(resp, c, leaning, || game.facts(download));
        }
        // Collections go to Steam, which does not know a game added by hand.
        if !game.custom && resp.drag_started_by(egui::PointerButton::Primary) && !self.hide_collections {
            self.dragging_game = Some((game.id, game.name.clone()));
            self.drag_alone();
        }
        if game.custom {
            let Some(i) = self.custom_index(game.id) else { return };
            if let Some(act) = super::super::custom_menu(t, ctx, resp, &self.custom[i]) {
                self.menu_request = Some((game.id, act));
            }
            if resp.clicked() {
                (self.selected, self.custom_selected, self.collections_view) = (None, Some(i), None);
            }
        } else {
            self.game_menu(t, ctx, resp, game.id, game.installed, ctx.state.playing == Some(game.id));
            if resp.clicked() {
                (self.selected, self.custom_selected, self.collections_view) = (Some(game.id), None, None);
            }
        }
    }

    /// A download in words and how far it is.
    fn steam_download(&self, ctx: &Ctx, id: AppId) -> Option<(String, f32)> {
        match setup_state(ctx, id, true) {
            Setup::Downloading(d) => Some((t!("Downloading|steam").to_string(), d.fraction())),
            _ => None,
        }
    }

    /// Covers in rows over the width of `column`, at most `rows` of them, with 8
    /// points over the first one. Steam does not count these 8 for the height.
    pub(super) fn steam_grid(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, cell: Vec2, column: egui::Rangef, games: &[&Game], rows: usize, order: Order) {
        let (columns, step) = tracks(column.span(), cell.x);
        let rows = rows.min(games.len().div_ceil(columns));
        ui.add_space(8.0);
        for (i, row) in games.chunks(columns).take(rows).enumerate() {
            let height = cell.y + if i + 1 == rows { 16.0 } else { 24.0 };
            if w::skip_offscreen_row(ui, height) {
                continue;
            }
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            for (i, game) in row.iter().enumerate() {
                let rect = Rect::from_min_size(pos2((column.min + step * i as f32).round(), line.top() + 1.0), cell);
                self.steam_cover(ui, t, ctx, rect, game, false, order);
            }
        }
    }
}

/// How many covers of a width stand beside each other with at least 16 points
/// between them, and how far apart they start when they fill the whole width.
fn tracks(width: f32, cover: f32) -> (usize, f32) {
    let n = ((width + 16.0) / (cover + 16.0)).floor().max(1.0);
    (n as usize, if n > 1.0 { (width - cover) / (n - 1.0) } else { cover })
}

/// The player's family, if there is one that shares games.
pub(super) fn family(state: &client::State) -> Option<&model::Family> {
    state.family.as_ref()?.as_ref().ok()?.family.as_ref().filter(|f| f.shared_available)
}

/// The library of an account without any game.
fn empty_library(ui: &mut Ui, ctx: &mut Ctx) {
    ui.add_space(100.0);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
    let p = ui.painter();
    let soft = Color32::from_white_alpha(204);
    s::line(p, pos2(rect.center().x, rect.top() + 14.0), Align::Center, t!("There are no games in your library."), w::font(24.0), soft);
    let visit = t!("Look for games in the {store}:", store = t!("Steam Store|steam"));
    s::line(p, pos2(rect.center().x, rect.top() + 72.0), Align::Center, &visit, w::font(18.0), soft);
    let row = |ui: &mut Ui, labels: &[&str]| {
        let mut clicked = None;
        let each = ((width.min(1200.0) - 80.0) / labels.len() as f32 - 20.0).min(340.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            ui.add_space(((width - (each + 20.0) * labels.len() as f32 + 20.0) / 2.0).max(0.0));
            for (i, label) in labels.iter().enumerate() {
                if s::button_sized(ui, &label.to_uppercase(), s::Look::Grey, 42.0, 16.0, each).clicked() {
                    clicked = Some(i);
                }
            }
        });
        ui.add_space(20.0);
        clicked
    };
    let web = |path: &str| {
        crate::links::open_http(&format!("https://store.steampowered.com/{path}"));
    };
    match row(ui, &[t!("Free to Play Games"), t!("Games on Sale Now"), t!("New Releases|steam")]) {
        Some(0) => web("genre/Free%20to%20Play/"),
        Some(1) => ctx.navigate("store", Some("section:specials".into())),
        Some(_) => ctx.navigate("store", Some("section:new_releases".into())),
        None => {}
    }
    match row(ui, &[t!("Activate a Product"), t!("Redeem a Wallet Code")]) {
        Some(0) => web("account/registerkey"),
        Some(_) => web("account/redeemwalletcode"),
        None => {}
    }
}

// ---------- what's new ----------

/// What a card of "What's New" was asked for.
#[derive(Clone, Copy, PartialEq)]
enum NewsAct {
    Read,
    Game,
    Remove,
    Less,
    More,
}

/// The word for the kind of a post, in Steam's words where it has one.
fn kind_name(kind: EventKind) -> &'static str {
    match kind {
        EventKind::SmallUpdate => t!("Small update|steam"),
        EventKind::Update => t!("Regular update|steam"),
        EventKind::MajorUpdate => t!("Major update|steam"),
        EventKind::News => t!("News|steam"),
        EventKind::InGameEvent => t!("In-game event"),
        EventKind::Other => t!("Announcement"),
    }
}

/// A post: its game, the posts of that game, and which one it is.
type Post = (AppId, Arc<Vec<GameEvent>>, usize);

/// The posts of one game that the player wants to see: three of them, more or
/// fewer after "Show More" and "Show Less", and only major updates after a
/// second "Show Less".
fn wanted<'a>(posts: &'a [GameEvent], saved: &'a Saved, interest: i8, now: u64) -> impl Iterator<Item = usize> + 'a {
    let most = match interest {
        ..=-1 => 1,
        0 => 3,
        1 => 6,
        _ => 12,
    };
    let fits = move |e: &GameEvent| {
        now.saturating_sub(e.time) < 45 * DAY && (!saved.updates_only || e.kind.is_update()) && (interest > -2 || e.kind == EventKind::MajorUpdate)
    };
    posts.iter().enumerate().filter(move |(_, e)| fits(e) && !saved.removed.contains(&e.gid)).map(|(i, _)| i).take(most)
}

impl Library {
    /// The posts of "What's New", newest first, and whether some still load.
    fn steam_posts(&mut self, stock: &[Game]) -> (Vec<Post>, bool) {
        let mut played: Vec<&Game> = stock.iter().filter(|g| g.played > 0 && !g.custom).collect();
        played.sort_by_key(|g| std::cmp::Reverse(g.played));
        let mut ids: Vec<AppId> = played.iter().take(10).map(|g| g.id).collect();
        // A game the player wants more of is asked for however long ago it was
        // played. The library keeps the news of 16 games.
        let raised = self.steam.home.saved.interest.iter().filter(|i| *i.1 > 0).map(|i| *i.0);
        let more: Vec<AppId> = raised.filter(|id| !ids.contains(id) && stock.iter().any(|g| g.id == *id)).take(5).collect();
        ids.extend(more);
        let (mut posts, mut loading, now) = (Vec::new(), false, now());
        for id in ids {
            let Some(list) = self.events(id) else {
                loading = true;
                continue;
            };
            let saved = &self.steam.home.saved;
            let interest = saved.interest.get(&id).copied().unwrap_or(0);
            posts.extend(wanted(&list, saved, interest, now).map(|i| (id, list.clone(), i)));
        }
        posts.sort_by_key(|(_, list, i)| std::cmp::Reverse(list[*i].time));
        posts.truncate(MOST_NEWS);
        (posts, loading)
    }

    fn steam_whats_new(&mut self, ui: &mut Ui, ctx: &mut Ctx, size: Size, stock: &[Game]) {
        let (posts, loading) = self.steam_posts(stock);
        if posts.is_empty() && !loading {
            return;
        }
        let (height, card) = match size {
            Size::Small => (283.0, 240.0),
            Size::Medium => (300.0, 280.0),
            Size::Large => (324.0, 312.0),
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().add(down(rect, &NEWS));
        let id = ui.scope_id().with("steam-whats-new");
        let view = Rect::from_min_max(pos2(rect.left() + 24.0, rect.top() + 41.0), pos2(rect.right() - 16.0, rect.bottom()));
        let many = if posts.is_empty() { 5 } else { posts.len() };
        let strip = Strip::new(ui, id, view, (0..many).map(|i| i as f32 * (card + 16.0)).map(|x| (x, x + card)).collect());

        let y = rect.top() + 27.0;
        let title = s::line(ui.painter(), pos2(view.left(), y), Align::Min, t!("What's New|steam"), w::font(16.0), Color32::from_white_alpha(204));
        let cog = Rect::from_min_size(pos2(title.right() + 5.0, y - 8.0), Vec2::splat(16.0));
        let resp = ui.interact(cog.expand(2.0), id.with("settings"), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("What's New Settings")));
        let k = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
        glyphs::paint(ui, cog, glyphs::COG, Color32::from_white_alpha((128.0 + 127.0 * k) as u8));
        s::focus(ui, &resp, cog, SQUARE);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.steam.home.news_settings = true;
        }
        self.steam_news_changed(ui, ctx, pos2(cog.right() + 14.0, y));
        if let Some(right) = arrows(ui, id, rect.right() - 76.0, y + 1.0, strip.more()) {
            strip.go(ui, right);
        }

        let now = local_time(now());
        let mut act = None;
        strip.show(ui, |y| down_at(&NEWS, (y - rect.top()) / rect.height()), |ui, i, x| {
            let spot = Rect::from_min_size(pos2(x, view.top()), vec2(card, view.height()));
            let Some((app, list, index)) = posts.get(i) else {
                let picture = Rect::from_min_size(spot.min + vec2(0.0, 19.0), vec2(card, card * 9.0 / 16.0));
                ui.painter().rect_filled(picture, CornerRadius::same(6), Color32::from_black_alpha(170));
                return;
            };
            let event = &list[*index];
            let Some(game) = stock.iter().find(|g| g.id == *app) else { return };
            let icon = ctx.state.apps.as_ref().and_then(|a| a.get(app)).and_then(|o| o.icon.as_deref()).map(|h| art::icon(*app, h));
            let interest = self.steam.home.saved.interest.get(app).copied().unwrap_or(0);
            let day = day_name(local_time(event.time), now);
            let header = art::header(*app);
            let icons: Vec<&str> = icon.as_deref().into_iter().chain([header.as_str()]).collect();
            if let Some(what) = news_card(ui, spot, event, &day, &game.name, &icons, interest, size) {
                act = Some((*app, *index, what));
            }
        });
        let Some((app, index, what)) = act else { return };
        let home = &mut self.steam.home;
        match what {
            NewsAct::Read => self.reader = Some(Reader { app, index }),
            NewsAct::Game => self.selected = Some(app),
            NewsAct::Remove => {
                if let Some((_, list, _)) = posts.iter().find(|p| p.0 == app && p.2 == index) {
                    home.saved.removed.insert(list[index].gid.clone());
                }
            }
            NewsAct::Less | NewsAct::More => {
                let up = what == NewsAct::More;
                raise(&mut home.saved.interest, app, up);
                home.changed = Some((app, up, ui.input(|i| i.time)));
            }
        }
    }

    /// "Now showing more updates for ...", with a way back, for half a minute.
    fn steam_news_changed(&mut self, ui: &mut Ui, ctx: &Ctx, at: Pos2) {
        let Some((app, up, since)) = self.steam.home.changed else { return };
        let left = since + 29.0 - ui.input(|i| i.time);
        if left <= 0.0 {
            self.steam.home.changed = None;
            return;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(if left > 1.0 { left - 1.0 } else { 0.03 }));
        let dim = (left as f32).min(1.0);
        let game = ctx.state.app_name(app).unwrap_or_default().to_string();
        let words = if up { t!("More updates for {game} from now on.", game = game) } else { t!("Fewer updates for {game} from now on.", game = game) };
        let color = Color32::from_white_alpha(128).gamma_multiply(dim);
        let end = s::line(ui.painter(), at, Align::Min, &words, s::font_light(15.0), color).right();
        let label = t!("Undo|steam");
        let text = ui.painter().layout_no_wrap(label.to_owned(), s::font_light(15.0), Color32::PLACEHOLDER);
        let button = Rect::from_min_size(pos2(end + 10.0, at.y - 13.0), vec2(text.size().x + 14.0, 26.0));
        let resp = ui.interact(button, ui.scope_id().with("steam-news-undo"), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
        ui.painter().rect_filled(button, CornerRadius::same(4), Color32::from_rgba_unmultiplied(0xd3, 0xd8, 0xe0, if resp.hovered() { 66 } else { 36 }).gamma_multiply(dim));
        s::galley(ui.painter(), button.center(), Align::Center, text, color);
        s::focus(ui, &resp, button, CornerRadius::same(4));
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            raise(&mut self.steam.home.saved.interest, app, !up);
            self.steam.home.changed = None;
        }
    }

    /// The settings behind the cog. A window of its own in Steam.
    fn steam_news_settings(&mut self, ui: &mut Ui, stock: &[Game]) {
        if !self.steam.home.news_settings {
            return;
        }
        let hidden = self.hidden.len();
        let saved = &mut self.steam.home.saved;
        let mut close = false;
        let room = ui.ctx().content_rect().size() - vec2(48.0, 48.0);
        let modal = w::modal(ui.ctx(), Id::unique("steam-news-settings")).show(ui.ctx(), |ui| {
            let size = vec2(842.0, 720.0).min(room) - vec2(48.0, 48.0);
            ui.set_width(size.x);
            ui.set_min_height(size.y);
            ui.spacing_mut().item_spacing.y = 0.0;
            close = s::close_cross(ui, ui.max_rect().right_top() + vec2(24.0, -24.0));
            ui.set_max_width(size.x - 14.0); // where a scroll bar would be
            s::dialog_title(ui, t!("What's New|steam"), false);
            let dim = Color32::from_white_alpha(102);
            let about = t!("Developers write here about updates, events and other news of your games. Aurora shows the posts of the last 45 days from the games you played last.");
            ui.add(egui::Label::new(egui::RichText::new(about).font(s::font_light(13.0)).line_height(Some(19.0)).color(dim)).wrap());
            ui.add_space(20.0);
            s::field_title(ui, t!("Visibility Settings"));
            let line = |words: &str, size: f32, color: u32| egui::Label::new(egui::RichText::new(words).font(w::font(size)).line_height(Some(18.0)).color(hex(color))).wrap();
            let frame = egui::Frame::new().fill(Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x48, 0x80)).corner_radius(3);
            frame.inner_margin(Margin { left: 12, right: 12, top: 6, bottom: 7 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let row = ui.available_rect_before_wrap();
                ui.allocate_ui_with_layout(vec2(row.width() - 60.0, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.add(line(t!("Product updates only, without events or other news"), 14.0, 0xdfe3e6));
                    ui.add_space(8.0);
                    ui.add(line(t!("(To see more or less of one game, right-click one of its news items.)"), 13.0, 0xacb2b8));
                });
                let spot = Rect::from_min_size(pos2(row.right() - 34.0, row.top() + 4.0), vec2(38.0, 22.0));
                s::switch(&mut ui.new_child(egui::UiBuilder::new().max_rect(spot)), &mut saved.updates_only);
            });
            ui.add_space(22.0);
            frame.inner_margin(12).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let words = if hidden == 1 {
                    t!("What's New leaves out {n} game that you hid in your library.", n = hidden)
                } else {
                    t!("What's New leaves out {n} games that you hid in your library.", n = hidden)
                };
                ui.add(line(&words, 14.0, 0xdfe3e6));
            });
            ui.add_space(22.0);
            if !saved.removed.is_empty() {
                if s::button(ui, t!("Show All Updates Again"), s::Look::Grey).clicked() {
                    saved.removed.clear();
                }
                ui.add_space(22.0);
            }
            s::field_title(ui, t!("Priority Settings"));
            for (up, some, none) in [
                (false, t!("Games you want to see less of:"), t!("So far there is no game you want to see less of.")),
                (true, t!("Games you want to see more of:"), t!("So far there is no game you want to see more of.")),
            ] {
                let games: Vec<&Game> = stock.iter().filter(|g| saved.interest.get(&g.id).is_some_and(|n| (*n > 0) == up)).collect();
                egui::Frame::new().fill(Color32::from_black_alpha(68)).corner_radius(4).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new(if games.is_empty() { none } else { some }).font(s::font_light(13.0)).color(dim));
                    if games.is_empty() {
                        return;
                    }
                    egui::ScrollArea::vertical().id_salt(("steam-interest", up)).max_height(75.0).show(ui, |ui| {
                        for game in games {
                            ui.horizontal(|ui| {
                                ui.label(w::text(&game.name, 13.0, hex(0xacb2b8)));
                                if s::button_sized(ui, "×", s::Look::Grey, 19.0, 13.0, 18.0).on_hover_text(t!("Remove|steam")).clicked() {
                                    saved.interest.remove(&game.id);
                                }
                            });
                        }
                    });
                });
                ui.add_space(22.0);
            }
        });
        if close || modal.should_close() {
            self.steam.home.news_settings = false;
        }
    }
}

/// One step more or less of a game's news. In the middle it leaves the list.
fn raise(interest: &mut BTreeMap<AppId, i8>, app: AppId, up: bool) {
    let n = (interest.get(&app).copied().unwrap_or(0) + if up { 1 } else { -1 }).clamp(-2, 2);
    if n == 0 {
        interest.remove(&app);
    } else {
        interest.insert(app, n);
    }
}

/// A post as a card: the day, the picture, the title and the game. The last of
/// `icons` is the wide picture of the game, for a post without one.
fn news_card(ui: &mut Ui, spot: Rect, event: &GameEvent, day: &str, game: &str, icons: &[&str], interest: i8, size: Size) -> Option<NewsAct> {
    let mut act = None;
    let id = ui.scope_id().with(("news", &event.gid));
    let small = size == Size::Small;
    let p = ui.painter().clone();
    s::line(&p, pos2(spot.left(), spot.top() + 8.5), Align::Min, day, s::font_light(12.0), Color32::from_white_alpha(102));

    let picture = Rect::from_min_size(spot.min + vec2(0.0, 19.0), vec2(spot.width(), spot.width() * 9.0 / 16.0));
    let radius = CornerRadius::same(6);
    let mut job = egui::text::LayoutJob::simple(event.title.clone(), s::font_light(if small { 13.0 } else { 15.0 }), Color32::from_white_alpha(179), spot.width());
    job.sections[0].format.line_height = Some(18.0);
    job.wrap.max_rows = 2;
    job.wrap.overflow_character = Some('…');
    let title = p.layout_job(job);
    let title_at = pos2(spot.left(), (picture.bottom() + 1.0).round());

    let whole = picture.with_max_y(title_at.y + title.size().y);
    let resp = ui.interact(whole, id, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &event.title));
    let corner = Rect::from_min_size(picture.right_top() + vec2(-25.0, 0.0), Vec2::splat(25.0));
    let options = ui.interact(corner, id.with("options"), Sense::click());
    options.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Options|steam")));
    let menu_open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&options));
    let over = ui.ctx().animate_bool_with_time(id.with("over"), picture.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(Pos2::ZERO)) && resp.contains_pointer() || resp.has_focus() || menu_open, 0.24);

    p.rect_filled(picture, radius, Color32::from_black_alpha(170));
    let urls: Vec<&str> = [event.capsule.as_deref(), event.header.as_deref()].into_iter().flatten().chain(icons.last().copied()).collect();
    w::paint_cover_first(ui, picture, &urls, radius);
    if over > 0.0 {
        // Steam darkens the picture by a third, then lays its blue over it.
        p.rect_filled(picture, SQUARE, Color32::from_black_alpha((77.0 * over) as u8));
        p.rect_filled(picture, SQUARE, Color32::from_rgba_unmultiplied(0, 0x22, 0x41, (179.0 * over) as u8));
        let inside = p.with_clip_rect(picture.intersect(p.clip_rect()));
        let blue = hex(0x289cff).gamma_multiply(over);
        s::line(&inside, picture.min + vec2(20.0, 28.5), Align::Min, &kind_name(event.kind).to_uppercase(), w::font_medium(12.0), blue);
        let (text, rows) = match size {
            Size::Small => (13.0, 3),
            Size::Medium => (14.0, 4),
            Size::Large => (15.0, 4),
        };
        let mut job = egui::text::LayoutJob::simple(event.summary.clone(), s::font_light(text), Color32::WHITE, picture.width() - 40.0);
        job.sections[0].format.line_height = Some(20.0);
        job.wrap.max_rows = rows;
        job.wrap.overflow_character = Some('…');
        inside.galley(picture.min + vec2(20.0, 45.0), p.layout_job(job), Color32::WHITE.gamma_multiply(over));
        let button = Rect::from_min_size(corner.min + vec2(5.0 + 5.0 * (1.0 - over), 5.0), Vec2::splat(15.0));
        inside.rect_filled(button, CornerRadius::same(3), if options.hovered() { hex(0x67c1f5) } else { hex(0xe5e5e5) }.gamma_multiply(over));
        glyphs::paint(ui, button.shrink(3.0), glyphs::UNFOLD, if options.hovered() { Color32::WHITE } else { hex(0x1d2228) }.gamma_multiply(over));
    }
    p.galley(title_at, title.clone(), Color32::WHITE);
    s::focus(ui, &resp, picture.shrink(2.0), radius);

    // The game, as a button under the title.
    let name = p.layout_no_wrap(game.to_owned(), s::font_light(13.0), Color32::PLACEHOLDER);
    let line = Rect::from_min_size(title_at + vec2(0.0, title.size().y + 5.0), vec2((name.size().x + 34.0).min(spot.width()), 20.0));
    let to_game = ui.interact(line, id.with("game"), Sense::click());
    to_game.widget_info(|| WidgetInfo::labeled(Role::Link, true, game));
    let lit = to_game.hovered();
    p.rect_filled(line, CornerRadius::same(2), if lit { hex(0x5f656b) } else { Color32::from_rgba_unmultiplied(0x5f, 0x65, 0x6b, 0x33) });
    w::paint_cover_first(ui, Rect::from_min_size(line.min, Vec2::splat(20.0)), icons, CornerRadius::same(2));
    let color = if lit { Color32::WHITE } else { Color32::from_white_alpha(102) };
    s::galley(&p.with_clip_rect(line.intersect(p.clip_rect())), pos2(line.left() + 26.0, line.center().y), Align::Min, name, color);
    s::focus(ui, &to_game, line, CornerRadius::same(2));

    let mut choices = |ui: &mut Ui| {
        let mut entry = |ui: &mut Ui, label: &str, what: NewsAct| {
            if s::menu_item(ui, label).clicked() {
                act = Some(what);
                ui.close();
            }
        };
        entry(ui, t!("Remove This Update"), NewsAct::Remove);
        if interest > -2 {
            entry(ui, &t!("Show Less From {game}", game = game), NewsAct::Less);
        }
        if interest < 2 {
            entry(ui, &t!("Show More From {game}", game = game), NewsAct::More);
        }
    };
    resp.context_menu(&mut choices);
    Popup::menu(&options).frame(s::menu_frame(4)).show(&mut choices);
    let hand = egui::CursorIcon::PointingHand;
    let _ = options.on_hover_cursor(hand);
    if to_game.on_hover_text(t!("View Game in Library")).on_hover_cursor(hand).clicked() {
        act = Some(NewsAct::Game);
    }
    if resp.on_hover_cursor(hand).clicked() {
        act = Some(NewsAct::Read);
    }
    act
}

// ---------- shelves ----------

/// What the heading of a shelf was asked for.
enum HeadAct {
    Show(Option<Show>),
    Delete,
    Sort(Order),
    Fold,
    Page(bool),
    /// The page of what the shelf shows.
    Open,
    /// The heading is held, with the pointer at this height: the shelves are to
    /// be put in order.
    Move(f32),
    /// Suggest this game again, or all.
    Unhide(Option<AppId>),
    /// One place down (true) or up, by the keyboard.
    Step(bool),
}

/// What stands at the end of a heading.
#[derive(Clone, Copy)]
enum Tail {
    Nothing,
    /// There is more at the left, at the right.
    Arrows([bool; 2]),
    /// All rows show.
    Fold(bool),
}

struct Head<'a> {
    title: String,
    count: String,
    /// About the games that the filters of the column hide.
    hint: Option<String>,
    /// Only games that are ready to play.
    ready: bool,
    order: Option<Order>,
    tail: Tail,
    show: &'a Option<Show>,
    /// The page of what it shows, as an entry of the menu, if Aurora has one.
    page: Option<&'static str>,
    /// Games that are no longer suggested, with their names.
    hidden: Vec<(AppId, String)>,
    /// With one shelf there is nothing to put in order.
    fixed: bool,
}

/// Height of a shelf while shelves are put in order.
const FOLDED: f32 = 56.0;
/// What a shelf is held by. The keyboard cannot do anything with it, so it does
/// not stop there.
const HOLD: Sense = Sense::CLICK.union(Sense::DRAG);

impl Library {
    fn steam_shelves(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, size: Size, stock: &[Game]) {
        let slot = ui.painter().add(Shape::Noop);
        let top = ui.cursor().top();
        let width = ui.available_width();
        let left = ui.cursor().left();
        // The gradient goes by the height of the whole, which is known at the end.
        let height = self.steam.home.height.max(1.0);
        let ground = move |y: f32| down_at(&SHELVES, (y - top) / height);

        // Shelves of collections that are not here stay in the list, unseen:
        // they may belong to another account.
        let seen: Vec<usize> = (0..self.steam.home.saved.shelves.len()).filter(|i| self.steam_shelf_title(ctx, &self.steam.home.saved.shelves[*i].show).is_some()).collect();
        ui.add_space(8.0);
        if self.steam.home.moving.is_some() {
            self.steam_move_shelves(ui, ctx, stock, &seen);
        } else {
            let mut add = false;
            if seen.len() < MOST_SHELVES {
                let empty = self.steam.home.saved.shelves.iter().any(|s| s.show.is_none());
                let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
                add = add_shelf(ui, rect.shrink2(vec2(24.0, 0.0)), !empty);
            }
            let column = Rect::from_x_y_ranges(left + 16.0..=left + width - 16.0, 0.0..=0.0);
            // Without a suggestion that shelf is away, unless it was just chosen.
            let home = &self.steam.home;
            let away = |s: &Shelf| s.show == Some(Show::PlayNext) && home.chosen != Some(s.id) && self.steam_shelf_games(&Show::PlayNext, stock).is_empty();
            let seen: Vec<usize> = seen.into_iter().filter(|i| !away(&home.saved.shelves[*i])).collect();
            let mut act = None;
            for &i in &seen {
                let shelf = self.steam.home.saved.shelves[i].clone();
                // The same game can stand on several shelves.
                let asked = ui.push_id(shelf.id, |ui| self.steam_shelf(ui, t, ctx, size, stock, &shelf, column, &ground)).inner;
                if let Some(asked) = asked {
                    act = Some((i, asked));
                }
            }
            if let Some((i, HeadAct::Step(down))) = act {
                let place = seen.iter().position(|s| *s == i).unwrap_or(0);
                if let Some(other) = if down { seen.get(place + 1) } else { place.checked_sub(1).and_then(|p| seen.get(p)) } {
                    self.steam.home.saved.shelves.swap(i, *other);
                    self.steam.home.stepped = Some(self.steam.home.saved.shelves[*other].id);
                    ui.ctx().request_repaint();
                }
            } else if let Some((i, act)) = act {
                self.steam_shelf_act(i, act, ctx, ui);
            }
            if add {
                let shelves = &mut self.steam.home.saved.shelves;
                let id = shelves.iter().map(|s| s.id).max().unwrap_or(0) + 1;
                shelves.insert(0, Shelf { id, ..Default::default() });
                ui.ctx().request_repaint();
            }
        }
        ui.add_space(14.0);
        let area = Rect::from_min_max(pos2(left, top), pos2(left + width, ui.cursor().top()));
        if (area.height() - self.steam.home.height).abs() > 0.5 {
            self.steam.home.height = area.height();
            ui.ctx().request_repaint();
        }
        ui.painter().set(slot, down(area, &SHELVES));
    }

    fn steam_shelf_act(&mut self, i: usize, act: HeadAct, ctx: &Ctx, ui: &Ui) {
        ui.ctx().request_repaint();
        let shelf = &mut self.steam.home.saved.shelves[i];
        match act {
            HeadAct::Show(show) => {
                shelf.show = show;
                self.steam.home.chosen = Some(shelf.id);
            }
            HeadAct::Unhide(game) => self.steam.home.saved.dismissed.retain(|id| game.is_some_and(|game| *id != game)),
            HeadAct::Delete => {
                self.steam.home.saved.shelves.remove(i);
            }
            HeadAct::Sort(order) => shelf.order = order,
            HeadAct::Fold => shelf.open = !shelf.open,
            HeadAct::Page(_) | HeadAct::Step(_) => {} // the shelf, and all of them, have done it
            HeadAct::Open => match shelf.show.clone() {
                Some(Show::Collection(key)) => {
                    let index = self.collections.iter().position(|c| collection_key(c) == key);
                    self.collections_view = index.map(CollectionsView::Detail);
                }
                Some(Show::Collections) => self.collections_view = Some(CollectionsView::Overview),
                Some(Show::Soundtracks) => self.soundtracks_only = true,
                _ => {}
            },
            HeadAct::Move(at) => {
                // Among the shelves that show.
                let place = self.steam.home.saved.shelves[..i].iter().filter(|s| self.steam_shelf_title(ctx, &s.show).is_some()).count();
                self.steam.home.moving = Some(Moving { held: Some(Held { place, from: place, at }) });
            }
        }
    }

    /// Ask Steam for what an order needs: once for each account, and again half
    /// a minute after a request that failed.
    pub(super) fn steam_know(&mut self, order: Order, ctx: &Ctx) {
        let me = ctx.state.steam_id;
        let again = |since: std::time::Instant| ctx.state.achievement_progress_failed && since.elapsed().as_secs() >= 30;
        let asked = self.steam.home.achievements_of.is_some_and(|(who, since)| who == me && !again(since));
        if order == Order::Achievements && !asked && ctx.state.online() && let Some(apps) = &ctx.state.apps {
            self.steam.home.achievements_of = Some((me, std::time::Instant::now()));
            ctx.send(Command::LoadAchievementProgress { app_ids: apps.values().filter(|a| is_game_kind(&a.kind)).map(|a| a.app_id).collect() });
        }
    }

    /// The name of what a shelf shows. `None`: it cannot be shown now.
    fn steam_shelf_title(&self, ctx: &Ctx, show: &Option<Show>) -> Option<String> {
        let Some(show) = show else { return Some(t!("Choose a shelf").into()) };
        let shared = family(ctx.state).is_some();
        Some(match show {
            Show::Favorites => t!("Favorites|steam").into(),
            Show::Collection(key) => self.collections.iter().find(|c| !self.hide_collections && collection_key(c) == *key)?.name.clone(),
            Show::Mine if shared => t!("My games").into(),
            Show::Family if shared => t!("Steam Family|steam").into(),
            Show::Mine | Show::Family => return None,
            Show::Uncategorized => t!("Uncategorized|steam").into(),
            Show::All => t!("All Games|steam").into(),
            Show::Recent => t!("Recent Games|steam").into(),
            Show::PlayNext => t!("Play Next").into(),
            Show::Collections if self.hide_collections => return None,
            Show::Collections => t!("Collections View").into(),
            Show::Soundtracks => t!("Soundtracks|steam").into(),
            Show::Unknown(_) => return None,
        })
    }

    /// Everything a shelf can show, in groups.
    fn steam_shelf_choices(&self, ctx: &Ctx) -> [Vec<Show>; 3] {
        let mut order: Vec<&Collection> = self.collections.iter().collect();
        order.sort_by(|a, b| model::cmp_ignore_case(&a.name, &b.name));
        let own = order.into_iter().map(|c| Show::Collection(collection_key(c)));
        let rest = [Show::Uncategorized, Show::All, Show::Recent, Show::Collections, Show::PlayNext, Show::Soundtracks];
        [std::iter::once(Show::Favorites).chain(own).collect(), vec![Show::Mine, Show::Family], rest.into()]
            .map(|group| group.into_iter().filter(|show| self.steam_shelf_title(ctx, &Some(show.clone())).is_some()).collect())
    }

    /// The games of a shelf, before the filters of the column.
    fn steam_shelf_games<'a>(&self, show: &Show, stock: &'a [Game]) -> Vec<&'a Game> {
        let among = |games: &BTreeSet<AppId>| stock.iter().filter(|g| games.contains(&g.id)).collect();
        match show {
            Show::Favorites => among(&self.favorites),
            Show::Collection(key) => self.collections.iter().find(|c| collection_key(c) == *key).map(|c| among(&c.games)).unwrap_or_default(),
            Show::All => stock.iter().filter(|g| g.kind == Kind::Games).collect(),
            Show::Soundtracks => stock.iter().collect(),
            Show::Mine => stock.iter().filter(|g| g.kind == Kind::Games && !g.borrowed).collect(),
            Show::Family => stock.iter().filter(|g| g.borrowed).collect(),
            Show::Uncategorized => stock.iter().filter(|g| g.kind != Kind::Soundtracks && !self.favorites.contains(&g.id) && !self.collections.iter().any(|c| c.games.contains(&g.id))).collect(),
            Show::Recent => {
                let mut games: Vec<&Game> = stock.iter().filter(|g| g.active() > 0).collect();
                games.sort_by_key(|g| (std::cmp::Reverse(g.active()), g.id));
                games.truncate(MOST_RECENT);
                games
            }
            Show::PlayNext => {
                let (saved, fortnight) = (&self.steam.home.saved, now().saturating_sub(14 * DAY));
                let wanted = saved.play_next.iter().filter(|id| !saved.dismissed.contains(id));
                wanted.filter_map(|id| stock.iter().find(|g| g.id == *id)).filter(|g| g.played < fortnight).collect()
            }
            Show::Collections | Show::Unknown(_) => Vec::new(),
        }
    }

    /// Asks Steam for the games of "Play Next" once a day, at once when others
    /// are to be left out, and an hour after a failure.
    fn steam_ask_play_next(&mut self, ctx: &Ctx) {
        let home = &self.steam.home;
        if !ctx.state.online() || !home.saved.shelves.iter().any(|s| s.show == Some(Show::PlayNext)) {
            return;
        }
        let without: BTreeSet<AppId> = home.saved.dismissed.iter().chain(&self.hidden).copied().collect();
        let known = home.asked.as_ref().is_some_and(|asked| {
            let wait = match asked.answered {
                None => 60, // it may have been lost with the connection
                Some(true) => DAY,
                Some(false) => 3600,
            };
            asked.who == ctx.state.steam_id && asked.without == without && asked.since.elapsed().as_secs() < wait
        });
        if !known {
            ctx.send(Command::LoadPlayNext { ignore: without.iter().copied().collect() });
            self.steam.home.asked = Some(Asked { who: ctx.state.steam_id, without, since: std::time::Instant::now(), answered: None });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn steam_shelf(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, size: Size, stock: &[Game], shelf: &Shelf, column: Rect, ground: &impl Fn(f32) -> Color32) -> Option<HeadAct> {
        let id = ui.scope_id().with(("steam-shelf", shelf.id));
        let title = self.steam_shelf_title(ctx, &shelf.show)?;
        // A game that is dragged can be dropped on a shelf that is a collection.
        let border = ui.painter().add(Shape::Noop);
        // The heading is 22 high, and one more with the list of orders. It has the
        // border and 5 points of space over it, and 5 under it.
        let sorted = !matches!(shelf.show, None | Some(Show::Recent | Show::PlayNext | Show::Collections));
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), if sorted { 35.0 } else { 34.0 }), Sense::hover());
        let row = Rect::from_x_y_ranges(column.left()..=column.right(), head.top() + 7.0..=head.bottom() - 5.0);
        let content = Rect::from_x_y_ranges(column.left() + 8.0..=column.right() - 8.0, head.bottom()..=head.bottom());
        let fixed = self.steam.home.saved.shelves.len() < 2 || shelf.show.is_none();
        if self.steam.home.stepped.take_if(|id| *id == shelf.id).is_some() {
            ui.scroll_to_rect(head.expand2(vec2(0.0, 40.0)), None);
        }
        let ready = self.steam.kept.ready;
        let blank = Head { title, count: String::new(), hint: None, ready: false, order: None, tail: Tail::Nothing, show: &shelf.show, page: None, hidden: Vec::new(), fixed };
        let act;
        match &shelf.show {
            None => {
                act = self.steam_shelf_head(ui, ctx, id, row, blank);
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.cover().y + 24.0), Sense::hover());
                empty_shelf(ui, rect.with_min_x(column.left()).with_max_x(column.right()));
            }
            Some(show @ (Show::Recent | Show::PlayNext)) => {
                let suggested = *show == Show::PlayNext;
                let games = self.steam_shelf_games(show, stock);
                let (cover, wide) = (size.row(), size.wide());
                // The covers stand under a line of text.
                let (over, height) = if suggested { (25.0, cover.y + 94.0) } else { (21.0, if games.is_empty() { 0.0 } else { cover.y + 58.0 }) };
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                let view = content.with_max_y(rect.bottom());
                let start = |i: usize| if i == 0 { 0.0 } else { wide.x + 16.0 + (i - 1) as f32 * (cover.x + 16.0) };
                let spans = (0..games.len()).map(|i| (start(i), start(i) + if i == 0 { wide.x } else { cover.x })).collect();
                let strip = Strip::new(ui, id.with("strip"), view, spans);
                let dismissed = if suggested { self.steam.home.saved.dismissed.as_slice() } else { &[] };
                let hidden = dismissed.iter().rev().take(5).map(|id| (*id, ctx.state.app_name(*id).unwrap_or_default().to_owned())).collect();
                act = self.steam_shelf_head(ui, ctx, id, row, Head { tail: Tail::Arrows(strip.more()), hidden, ..blank });
                if let Some(HeadAct::Page(right)) = act {
                    strip.go(ui, right);
                }
                let now = local_time(now());
                let day = |g: &Game| day_name(local_time(g.active()), now);
                if suggested {
                    let soft = Color32::from_white_alpha(102);
                    let format = egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(s::font_light(12.0), soft) };
                    let about = cut(ui.painter(), t!("You haven't played these yet, and similar players love them"), format, view.width());
                    s::galley(ui.painter(), pos2(content.left(), view.top() + 7.0), Align::Min, about, soft);
                    if games.is_empty() {
                        nothing_to_suggest(ui, rect, self.steam.home.asked.as_ref().is_some_and(|a| a.answered.is_none()));
                    }
                }
                self.steam.game_menu.suggested = suggested;
                strip.show(ui, ground, |ui, i, x| {
                    let game = games[i];
                    // The day stands over the first game of that day only.
                    let name = day(game);
                    if !suggested && (i == 0 || day(games[i - 1]) != name) {
                        s::line(ui.painter(), pos2(x, view.top() + 7.0), Align::Min, &name, s::font_light(12.0), Color32::from_white_alpha(102));
                    }
                    let rect = Rect::from_min_size(pos2(x, view.top() + over), if i == 0 { wide } else { cover });
                    if i == 0 {
                        self.steam_wide(ui, t, ctx, rect, game, size, suggested);
                    } else {
                        self.steam_cover(ui, t, ctx, rect, game, true, Order::Name);
                    }
                });
                self.steam.game_menu.suggested = false;
            }
            Some(Show::Collections) => {
                let mut order: Vec<usize> = (0..self.collections.len()).collect();
                order.sort_by(|a, b| model::cmp_ignore_case(&self.collections[*a].name, &self.collections[*b].name));
                let side = size.cover().x;
                let (columns, step) = tracks(content.width(), side);
                let rows = if shelf.open { usize::MAX } else { 1 };
                let shown = order.len().min(columns.saturating_mul(rows));
                let count = if shown == order.len() { format!("({shown})") } else { format!("({shown}/{})", order.len()) };
                let tail = if shelf.open || shown < order.len() { Tail::Fold(shelf.open) } else { Tail::Nothing };
                act = self.steam_shelf_head(ui, ctx, id, row, Head { count, tail, page: Some(t!("Go to all collections")), ..blank });
                ui.add_space(8.0);
                for (i, line) in order[..shown].chunks(columns).enumerate() {
                    let last = (i + 1) * columns >= shown;
                    let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), side + if last { 16.0 } else { 24.0 }), Sense::hover());
                    for (i, index) in line.iter().enumerate() {
                        let rect = Rect::from_min_size(pos2((content.left() + step * i as f32).round(), space.top()), Vec2::splat(side));
                        self.steam_collection_tile(ui, ctx, rect, *index, stock, size, true);
                    }
                }
            }
            Some(show) => {
                let music = *show == Show::Soundtracks;
                let own;
                let stock = if music {
                    let was = std::mem::replace(&mut self.soundtracks_only, true);
                    own = self.steam_stock(ctx);
                    self.soundtracks_only = was;
                    &own
                } else {
                    stock
                };
                let games = self.steam_shelf_games(show, stock);
                let all = games.len();
                let mut games: Vec<&Game> = games.into_iter().filter(|g| if music || *show == Show::All { g.fits } else { g.listed }).collect();
                self.steam_know(shelf.order, ctx);
                shelf.order.sort(&mut games);
                let cover = size.cover();
                let cell = if music { Vec2::splat(cover.x) } else { cover };
                let (columns, _) = tracks(content.width(), cell.x);
                let rows = if shelf.open { usize::MAX } else { 1 };
                let shown = games.len().min(columns.saturating_mul(rows));
                let count = if shown == all { format!("({shown})") } else { format!("({shown}/{all})") };
                let hint = match all - games.len() {
                    0 if shelf.open || shown == all => None,
                    0 => Some(t!("Open the shelf to see every row").to_string()),
                    _ if games.is_empty() => Some(t!("Your view filter hides everything").to_string()),
                    n if shelf.open => Some(t!("Your view filter hides {n}", n = n)),
                    n => Some(t!("Open the shelf to see every row (your view filter hides {n} items)", n = n)),
                };
                let page = match show {
                    Show::Collection(_) | Show::Soundtracks => Some(t!("Go to collection")),
                    _ => None,
                };
                let tail = if shelf.open || shown < games.len() { Tail::Fold(shelf.open) } else { Tail::Nothing };
                act = self.steam_shelf_head(ui, ctx, id, row, Head { count, hint, ready, order: Some(shelf.order), tail, page, ..blank });
                if games.is_empty() {
                    ui.add_space(cell.y + 24.0); // Steam keeps the room of one row
                }
                self.steam_grid(ui, t, ctx, cell, content.x_range(), &games, rows, shelf.order);
            }
        }
        ui.add_space(2.0);
        let whole = Rect::from_min_max(pos2(column.left() - 2.0, head.top()), pos2(column.right() + 2.0, ui.cursor().top()));
        self.steam_drop(ui, border, whole, &shelf.show, ctx);
        act
    }

    /// The frame that shows where a dragged game can go, and the drop itself.
    fn steam_drop(&mut self, ui: &Ui, border: egui::layers::ShapeIdx, rect: Rect, show: &Option<Show>, ctx: &mut Ctx) {
        let index = match show {
            Some(Show::Favorites) => None,
            Some(Show::Collection(key)) => self.collections.iter().position(|c| collection_key(c) == *key),
            _ => return,
        };
        if !self.takes_dragged(index) {
            return;
        }
        let (over, dropped) = self.check_drop_on_rect(ui, rect);
        ui.painter().set(border, cover::drop_frame(rect, over, 8.0));
        if let Some(game) = dropped {
            self.drop_into(index, game, ctx);
        }
    }

    /// The wide cover of the game that was played last, or that is suggested first.
    #[allow(clippy::too_many_arguments)]
    fn steam_wide(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, rect: Rect, game: &Game, size: Size, suggested: bool) {
        let action = if game.custom { MainAction::Play } else { self.main_action(ctx, game.id) };
        let (big, label) = match action {
            MainAction::Play => (Big::Play, t!("Play")),
            MainAction::Running => (Big::Stop, t!("Stop")),
            MainAction::Update => (Big::Install, t!("Update")),
            MainAction::Install => (Big::Install, t!("Install")),
            MainAction::StorePage => (Big::Install, t!("Store page")),
            MainAction::Busy { paused: true, .. } => (Big::Install, t!("Resume download")),
            MainAction::Busy { verifying: false, .. } => (Big::Pause, t!("Pause download")),
            _ => (Big::Wait, t!("Play")),
        };
        let small = size == Size::Small;
        let download = self.steam_download(ctx, game.id);
        let [lately, total] = game.play_time();
        let c = Cover {
            id: game.id,
            name: &game.name,
            mark: game.is_new(now()).then(|| if small { t!("New|steam") } else { t!("New to library") }),
            friends: &game.friends,
            progress: download.as_ref().map(|d| d.1),
            ..Default::default()
        };
        let shown = if suggested {
            cover::wide(ui, rect, &c, size, big, label, t!("Most popular|steam"), &[t!("among players like you")])
        } else {
            cover::wide(ui, rect, &c, size, big, label, t!("Time played|steam"), &[&lately, &total])
        };
        if shown.button {
            match action {
                MainAction::Play if game.custom => {
                    if let Some(i) = self.custom_index(game.id) {
                        self.launch_custom(ctx, i);
                    }
                }
                MainAction::Install => self.install_dialog = Some(InstallDialog::new(game.id, ctx)),
                MainAction::StorePage => ctx.navigate("store", Some(format!("app:{}", game.id))),
                _ => self.run_main_action(ctx, game.id),
            }
        }
        // The card shows the cover of the game, not its wide picture.
        let picture = self.steam_picture(ctx, game);
        let c = Cover { picture: &picture, ..c };
        self.steam_cover_input(t, ctx, &shown.resp, game, &c, false, download);
    }

    /// The heading of a shelf in `row`: what it shows, how it is sorted, a line
    /// to hold it by, and what moves its content.
    fn steam_shelf_head(&self, ui: &mut Ui, ctx: &Ctx, id: Id, row: Rect, head: Head) -> Option<HeadAct> {
        let mut act = None;
        let y = row.center().y;
        let p = ui.painter().clone();
        let bar = ui.interact(row, id.with("bar"), if head.fixed { Sense::CLICK } else { HOLD });
        let over = !head.fixed && ui.rect_contains_pointer(row);
        let k = ui.ctx().animate_bool_with_time(bar.id, over, 0.21);

        // What it shows. A long name leaves room for the rest of the row.
        let count = p.layout_no_wrap(head.count.clone(), w::font(14.0), Color32::PLACEHOLDER);
        let after = if head.count.is_empty() { 0.0 } else { 6.0 + count.size().x };
        let sort = head.order.map_or(0.0, |order| 59.0 + sort_words(&p, order).iter().map(|g| g.size().x).sum::<f32>());
        let tail = match head.tail {
            Tail::Nothing => 0.0,
            Tail::Arrows(_) => 77.0,
            Tail::Fold(_) => 31.0,
        };
        let x = row.left() + 10.0;
        let room = row.right() - x - after - 32.0 - if head.ready { 21.0 } else { 0.0 } - sort - tail;
        let text = cut(&p, &head.title, egui::TextFormat::simple(w::font(16.0), Color32::PLACEHOLDER), room);
        let tip: Vec<String> = text.elided.then(|| head.title.clone()).into_iter().chain(head.hint).collect();
        let words = text.size().x + after;
        let name = Rect::from_x_y_ranges(x..=x + words + 20.0, row.y_range());
        let resp = ui.interact(name, id.with("show"), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{} {}", head.title, head.count).trim_end()));
        let lit = resp.hovered() || Popup::is_id_open(ui.ctx(), Popup::default_response_id(&resp));
        let end = s::galley(&p, pos2(x, y), Align::Min, text, if lit { Color32::WHITE } else { hex(0xcccccc) }).right();
        s::galley(&p, pos2(end + 6.0, y), Align::Min, count, hex(0x999999));
        chevron(&p, pos2(name.right() - 6.0, y), hex(0x969696));
        s::focus(ui, &resp, name.expand2(vec2(3.0, 0.0)), CornerRadius::same(2));
        // Steam moves shelves with the mouse only. Here Alt and an arrow do it as well.
        if !head.fixed && resp.has_focus() && ui.input(|i| i.modifiers.alt) {
            let arrows = egui::EventFilter { vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, arrows));
            for (key, down) in [(egui::Key::ArrowUp, false), (egui::Key::ArrowDown, true)] {
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, key)) {
                    act = Some(HeadAct::Step(down));
                }
            }
        }
        let rows = s::List { indent: 15.0, ..s::List::SHELF };
        list_under(&resp, pos2(name.left() - 13.0, row.bottom()), row.top(), 200.0, |ui| {
            let mut first = true;
            for group in self.steam_shelf_choices(ctx).into_iter().filter(|g| !g.is_empty()) {
                if !first {
                    list_line(ui);
                }
                first = false;
                for show in group {
                    let current = head.show.as_ref() == Some(&show);
                    let label = self.steam_shelf_title(ctx, &Some(show.clone())).unwrap_or_default();
                    if s::drop_row(ui, rows, &label, current).clicked() {
                        act = Some(HeadAct::Show(Some(show)));
                        ui.close();
                    }
                }
            }
            list_line(ui);
            if s::drop_row(ui, rows, t!("Delete this shelf"), false).clicked() {
                act = Some(HeadAct::Delete);
                ui.close();
            }
        });
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip.join("\n")) };
        let mut x = name.right() + 12.0;

        if head.ready {
            glyphs::paint(ui, Rect::from_center_size(pos2(x + 9.0, y), Vec2::splat(16.0)), glyphs::READY, hex(0x09b9ff));
            x += 21.0;
        }
        if let Some(order) = head.order {
            let (end, picked) = sort_by(ui, id, pos2(x + 15.0, y), order);
            act = picked.map(HeadAct::Sort).or(act);
            x = end + 7.0;
        }

        // What moves its content.
        let right = match head.tail {
            Tail::Nothing => row.right() - 1.0,
            Tail::Arrows(more) => {
                let from = row.right() - 61.0;
                act = arrows(ui, id, from, y, more).map(HeadAct::Page).or(act);
                from - 16.0
            }
            Tail::Fold(open) => {
                let spot = Rect::from_center_size(pos2(row.right() - 12.0, y), Vec2::splat(22.0));
                let resp = ui.interact(spot, id.with("fold"), Sense::click());
                let hint = t!("Open the shelf to see every row");
                resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, hint));
                let lit = resp.hovered();
                p.circle_filled(spot.center(), 11.0, Color32::from_white_alpha(if lit { 34 } else { 17 }));
                glyphs::paint(ui, spot.shrink(3.0), if open { glyphs::FOLD } else { glyphs::UNFOLD }, if lit { Color32::WHITE } else { hex(0x969696) });
                s::focus(ui, &resp, spot, CornerRadius::same(11));
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    act = Some(HeadAct::Fold);
                }
                spot.left() - 8.0
            }
        };

        // The line. Under the pointer it grows, with a grip in the middle of the row.
        if right > x {
            let line = Rect::from_x_y_ranges(x..=right, y - 1.0 - 7.5 * k..=y + 1.0 + 7.5 * k);
            p.rect_filled(line, SQUARE, Color32::from_white_alpha(13));
            if k > 0.0 {
                glyphs::paint(ui, Rect::from_center_size(row.center(), Vec2::splat(16.0)), glyphs::GRIP, Color32::from_white_alpha((128.0 * k) as u8));
            }
        }
        if head.page.is_some() || !head.hidden.is_empty() {
            for part in [&bar, &resp] {
                // The list of the name has the id that egui would give to its menu.
                Popup::context_menu(part).id(part.id.with("menu")).show(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let mut line = |label: &str, what: HeadAct| {
                        if s::menu_item(ui, label).clicked() {
                            act = Some(what);
                            ui.close();
                        }
                    };
                    if let Some(label) = head.page {
                        line(label, HeadAct::Open);
                    }
                    if !head.hidden.is_empty() {
                        line(t!("Bring back all Play Next suggestions"), HeadAct::Unhide(None));
                    }
                    for (id, name) in &head.hidden {
                        line(&t!("Unhide {game}", game = name), HeadAct::Unhide(Some(*id)));
                    }
                });
            }
        }
        if !head.fixed && bar.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()) {
            let (now, since, at) = ui.input(|i| (i.time, i.pointer.press_start_time(), i.pointer.latest_pos()));
            match (since, at) {
                (Some(since), Some(at)) if now - since >= 0.2 => act = Some(HeadAct::Move(at.y)),
                _ => ui.ctx().request_repaint_after(std::time::Duration::from_millis(50)),
            }
        }
        act
    }

    /// The shelves as titles, to be put in order by hand.
    fn steam_move_shelves(&mut self, ui: &mut Ui, ctx: &Ctx, stock: &[Game], seen: &[usize]) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let middle = Rect::from_center_size(pos2(rect.center().x, rect.top() + 16.0), vec2(rect.width(), 32.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(middle).layout(Layout::top_down(Align::Center)));
        let mut done = s::button_sized(&mut child, t!("Done|steam"), s::Look::Grey, 32.0, 14.0, 64.0).clicked();
        done |= ui.input(|i| i.key_pressed(egui::Key::Escape));

        let (list, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOLDED * seen.len() as f32), Sense::hover());
        let mut held = self.steam.home.moving.as_ref().and_then(|m| m.held);
        let (pointer, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        held = held.filter(|_| down);
        // Where the held shelf is, from the top of the list. The others make room.
        let mut top_of_held = 0.0;
        if let (Some(held), Some(at)) = (&mut held, pointer) {
            top_of_held = (FOLDED * held.from as f32 + at.y - held.at).clamp(0.0, (list.height() - FOLDED).max(0.0));
            let to = (top_of_held / FOLDED).round() as usize;
            // Step by step, so that shelves that are not seen keep their places.
            while held.place != to {
                let next = if to > held.place { held.place + 1 } else { held.place - 1 };
                self.steam.home.saved.shelves.swap(seen[held.place], seen[next]);
                held.place = next;
            }
        }
        let mut delete = None;
        let mut late = None;
        for (place, &i) in seen.iter().enumerate() {
            let shelf = self.steam.home.saved.shelves[i].clone();
            let id = ui.scope_id().with(("steam-shelf", shelf.id, "folded"));
            let rest = list.top() + FOLDED * place as f32;
            let on_pointer = held.is_some_and(|h| h.place == place);
            let top = if on_pointer {
                list.top() + top_of_held
            } else {
                list.top() + ui.ctx().animate_value_with_time(id, rest - list.top(), if held.is_some() { 0.2 } else { 0.0 })
            };
            let row = Rect::from_x_y_ranges(list.left() + 24.0..=list.right() - 24.0, top + 7.0..=top + 49.0);
            let resp = ui.interact(row, id.with("row"), HOLD);
            if resp.is_pointer_button_down_on() && down && held.is_none() && let Some(at) = pointer {
                held = Some(Held { place, from: place, at: at.y });
                ui.ctx().request_repaint();
            }
            let title = self.steam_shelf_title(ctx, &shelf.show).unwrap_or_default();
            let count = shelf.show.as_ref().filter(|show| !matches!(show, Show::Recent | Show::PlayNext | Show::Soundtracks | Show::Collections));
            let count = count.map(|show| format!("({})", self.steam_shelf_games(show, stock).len())).unwrap_or_default();
            let over = held.is_none() && resp.contains_pointer();
            if on_pointer {
                ui.scroll_to_rect(row, None); // there may be more shelves than fit
                late = Some((row, title, count));
            } else if folded_shelf(ui, row, id, &title, &count, over, false) {
                delete = Some(i);
            }
        }
        // Over the others.
        if let Some((row, title, count)) = late {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            folded_shelf(ui, row, ui.scope_id(), &title, &count, true, true);
        }
        if let Some(i) = delete {
            self.steam.home.saved.shelves.remove(i);
        }
        self.steam.home.moving = (!done).then_some(Moving { held });
    }
}

/// In the place of the covers of "Play Next", when there are none.
fn nothing_to_suggest(ui: &mut Ui, room: Rect, waiting: bool) {
    let room = room.shrink2(vec2(room.width() / 4.0, 0.0));
    if waiting {
        ui.put(Rect::from_center_size(room.center(), Vec2::splat(32.0)), egui::Spinner::new().size(32.0));
        return;
    }
    let color = Color32::from_white_alpha(204);
    let mut job = egui::text::LayoutJob::simple(t!("Of the library games you haven't played yet, none is strongly recommended for you").into(), s::font_light(16.0), color, room.width());
    job.halign = Align::Center;
    let text = ui.painter().layout_job(job);
    ui.painter().galley(pos2(room.center().x, room.center().y - text.size().y / 2.0), text, color);
}

/// A shelf that is only its title. True when its cross was clicked.
fn folded_shelf(ui: &Ui, row: Rect, id: Id, title: &str, count: &str, over: bool, held: bool) -> bool {
    let p = ui.painter();
    let radius = CornerRadius::same(2);
    if held {
        p.add(egui::epaint::Shadow { offset: [0, 4], blur: 8, spread: 0, color: Color32::from_black_alpha(128) }.as_shape(row, radius));
        p.rect(row, radius, hex(0x64666e), Stroke::new(1.0, hex(0x1e90ff)), egui::StrokeKind::Inside);
    } else {
        p.rect_filled(row, radius, Color32::from_rgba_unmultiplied(0x3e, 0x40, 0x47, 0x66));
    }
    let end = s::line(p, pos2(row.left() + 11.0, row.center().y), Align::Min, title, w::font(16.0), hex(0xcccccc)).right();
    s::line(p, pos2(end + 6.0, row.center().y), Align::Min, count, w::font(14.0), hex(0x999999));
    if !over {
        return false;
    }
    glyphs::paint(ui, Rect::from_center_size(row.center(), Vec2::splat(16.0)), glyphs::GRIP, Color32::from_white_alpha(128));
    if held {
        return false;
    }
    let spot = Rect::from_center_size(pos2(row.right() - 20.0, row.center().y), Vec2::splat(18.0));
    let resp = ui.interact(spot, id.with("delete"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Delete this shelf")));
    glyphs::paint(ui, spot, glyphs::CLOSE, if resp.hovered() { Color32::WHITE } else { hex(0xa0a1a5) });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// "Add shelf" with the two bars that grow beside it. True when it was clicked.
fn add_shelf(ui: &Ui, rect: Rect, on: bool) -> bool {
    let p = ui.painter();
    let text = p.layout_no_wrap(t!("Add shelf").to_owned(), w::font(14.0), Color32::PLACEHOLDER);
    let button = Rect::from_center_size(rect.center(), vec2(text.size().x + 42.0, 28.0));
    let resp = ui.interact(button, ui.scope_id().with("steam-add-shelf"), if on { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, t!("Add shelf")));
    let k = ui.ctx().animate_bool_with_time(resp.id, on && resp.hovered(), 0.21);
    let dim = egui::lerp(if on { 0.5..=1.0 } else { 0.25..=0.25 }, k);
    glyphs::paint(ui, Rect::from_center_size(pos2(button.left() + 18.0, button.center().y), Vec2::splat(17.0)), glyphs::ADD_ROUND, w::mix(hex(0xa9a9a9), hex(0xeeeeee), k).gamma_multiply(dim));
    let color = w::mix(hex(0xa9a9a9), Color32::WHITE, k).gamma_multiply(dim);
    s::galley(p, pos2(button.left() + 34.0, button.center().y), Align::Min, text, color);
    if k > 0.0 {
        let (y, half) = (rect.center().y, 8.5 * k);
        let bar = Color32::from_white_alpha((13.0 * k) as u8);
        w::gradient(p, Rect::from_x_y_ranges(rect.left()..=button.left() - 5.0, y - half..=y + half), Color32::TRANSPARENT, bar, true);
        w::gradient(p, Rect::from_x_y_ranges(button.right() + 5.0..=rect.right(), y - half..=y + half), bar, Color32::TRANSPARENT, true);
    }
    s::focus(ui, &resp, button, CornerRadius::same(2));
    on && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// What stands on a shelf before anything was chosen for it, with an arrow that
/// leads up to its list.
fn empty_shelf(ui: &Ui, rect: Rect) {
    let mut job = egui::text::LayoutJob::simple(t!("Pick what goes on this shelf. The same list lets you change or remove it!").into(), s::font_light(16.0), Color32::from_white_alpha(204), 380.0);
    job.halign = Align::Center;
    let text = ui.painter().layout_job(job);
    let y = rect.top() + rect.height() * 0.4;
    ui.painter().galley(pos2(rect.left() + 247.0 + 190.0, y - text.size().y / 2.0), text, Color32::WHITE);
    let stroke = Stroke::new(3.0, Color32::from_rgba_unmultiplied(0xc9, 0xc9, 0xc9, 0x50));
    let (from, tip) = (pos2(rect.left() + 225.0, y), pos2(rect.left() + 60.0, rect.top() + 6.0));
    let curve: Vec<Pos2> = (0..=24)
        .map(|i| i as f32 / 24.0)
        .map(|k| from + (pos2(tip.x, y) - from) * (2.0 * k * (1.0 - k)) + (tip - from) * (k * k))
        .collect();
    let mut shapes = Shape::dashed_line(&curve, stroke, 6.0, 6.0);
    shapes.push(Shape::line(vec![tip + vec2(-12.0, 14.0), tip, tip + vec2(12.0, 14.0)], stroke));
    ui.painter().extend(shapes);
}

/// The arrow of a list in a heading, 10 wide.
fn chevron(p: &Painter, c: Pos2, color: Color32) {
    p.add(Shape::line(vec![c + vec2(-4.5, -2.0), c + vec2(0.0, 2.7), c + vec2(4.5, -2.0)], Stroke::new(1.5, color)));
}

/// The line between two groups of the list of a shelf.
fn list_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
    ui.painter().rect_filled(rect.with_min_y(rect.bottom() - 1.0), SQUARE, hex(0x6e737c));
}

#[cfg(test)]
mod tests {
    use super::super::bench::{Bench, press};
    use super::*;

    fn shelf(id: u32, show: Show) -> Shelf {
        Shelf { id, show: Some(show), ..Default::default() }
    }

    /// Twelve games that were all played, the last one first, six of them here.
    fn bench() -> Bench {
        let now = now();
        let games: Vec<_> = (1..=12).map(|i| (i, 60 * u64::from(i), now - 40 * DAY * u64::from(i))).collect();
        let mut bench = Bench::new(&games, 12);
        // Without "Play Next", which goes by what Steam says.
        bench.library.steam.home.saved.shelves = vec![shelf(1, Show::Recent), Shelf { open: true, ..shelf(2, Show::All) }];
        bench
    }

    #[test]
    fn the_home_page_has_the_places_of_the_steam_client() {
        let mut bench = bench();
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        // The news are 300 high, with pictures of 280 x 157.5 every 296 points.
        for i in 0..3 {
            let picture = Rect::from_min_size(pos2(24.0 + 296.0 * i as f32, 60.0), vec2(280.0, 157.5));
            assert!(page.rects.iter().any(|r| r.0 == picture), "{:?}", page.rects);
        }
        let title = page.text("Recent Games");
        assert!((title.center().y - 354.0).abs() < 2.0 && (title.left() - 26.0).abs() < 1.5, "{title:?}");
        // A shelf of one row is 325 high.
        let all = page.text("All Games");
        assert!((all.center().y - title.center().y - 325.0).abs() < 1.5, "{all:?}");
        assert!(page.has("(12)") && page.has("SORT BY") && page.has("Alphabetical"));
        // Five covers in a row, 198.5 apart.
        assert_eq!(tracks(948.0, 154.0), (5, 198.5));
        assert_eq!(tracks(1500.0 - 48.0 - 12.0, 220.0).0, 6);
        assert_eq!(tracks(100.0, 154.0).0, 1, "a cover that does not fit still shows");
        assert_eq!(down_at(&SHELVES, 0.0), hex(0x2d333c));
        assert_eq!(down_at(&SHELVES, 0.5), hex(0x24282f));
    }

    #[test]
    fn a_month_begins_on_the_clock_of_its_own_day() {
        // Half an hour into 1 August 2026 and 1 February 2026, wherever this
        // runs. One of them has the other offset where there is summer time.
        for (clock, month) in [(1_785_544_200u64, "August"), (1_769_905_800, "February")] {
            let there = clock.saturating_add_signed(clock as i64 - local_time(clock) as i64);
            assert_eq!(local_time(there), clock);
            assert!(played_group(there).starts_with(month), "{}", played_group(there));
        }
    }

    #[test]
    fn an_arrow_pages_to_the_first_thing_that_is_cut() {
        let spans: Vec<(f32, f32)> = std::iter::once((0.0, 325.0)).chain((0..11).map(|i| 341.0 + 170.0 * i as f32).map(|x| (x, x + 154.0))).collect();
        let view = Rect::from_min_size(pos2(24.0, 0.0), vec2(948.0, 200.0));
        let strip = |offset| Strip { id: Id::unique("strip"), view, spans: spans.clone(), offset };
        assert_eq!(strip(0.0).more(), [false, true]);
        assert_eq!(strip(0.0).page(true), 851.0, "the fifth game was cut");
        assert_eq!(strip(851.0).page(true), strip(0.0).last(), "the last page ends with the last game");
        assert_eq!(strip(strip(0.0).last()).more(), [true, false]);
        assert_eq!(strip(851.0).page(false), 0.0);
    }

    #[test]
    fn shelves_are_added_chosen_folded_and_deleted() {
        let mut bench = bench();
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let page = bench.click(page.text("Add shelf").center());
        assert_eq!(bench.library.steam.home.saved.shelves.len(), 3);
        assert_eq!(bench.library.steam.home.saved.shelves[0].show, None);
        // A second empty one is not added.
        bench.click(page.text("Add shelf").center());
        assert_eq!(bench.library.steam.home.saved.shelves.len(), 3);

        let page = bench.frame(vec![]);
        let list = bench.click(page.text("Choose a shelf").center());
        assert!(!list.has("My games"), "there is no family");
        bench.click(list.text("Favorites").center());
        assert_eq!(bench.library.steam.home.saved.shelves[0].show, Some(Show::Favorites));

        let page = bench.frame(vec![]);
        let list = bench.click(page.text("Favorites").center());
        bench.click(list.text("Delete this shelf").center());
        let left: Vec<_> = bench.library.steam.home.saved.shelves.iter().map(|s| s.show.clone()).collect();
        assert_eq!(left, [Some(Show::Recent), Some(Show::All)]);
    }

    #[test]
    fn covers_open_install_and_can_be_dropped_on_a_shelf() {
        use egui::{Event, PointerButton};
        // Nothing is installed: the big button offers to do that.
        let played = now() - DAY;
        let mut bench = Bench::new(&[(1, 60, played), (2, 60, played - DAY)], 0);
        bench.library.steam.home.saved.shelves[1].show = Some(Show::Favorites);
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let title = page.text("Recent Games").center().y;
        bench.click(pos2(24.0 + 38.0, title + 37.0 + 231.0 - 38.0));
        assert_eq!(bench.library.install_dialog.as_ref().map(|d| d.app), Some(1));
        assert_eq!(bench.library.selected, None);

        // The second game, pulled down to the favorites.
        let (from, to) = (pos2(24.0 + 325.0 + 16.0 + 77.0, title + 140.0), pos2(400.0, title + 325.0 + 100.0));
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![Event::PointerMoved(from)], vec![press(from, true)], vec![Event::PointerMoved(from + vec2(0.0, 40.0))], vec![Event::PointerMoved(to)]] {
            bench.frame(events);
        }
        assert_eq!(bench.library.dragging_game.as_ref().map(|d| d.0), Some(2));
        bench.frame(vec![press(to, false)]);
        assert!(bench.library.favorites.contains(&2) && bench.library.dragging_game.is_none());

        bench.click(from);
        assert_eq!(bench.library.selected, Some(2));
    }

    #[test]
    fn the_glyph_of_a_game_that_is_downloading_pauses_it() {
        let mut bench = Bench::new(&[(1, 60, now() - DAY), (2, 0, now() - 2 * DAY)], 1);
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let glyph = pos2(24.0 + 325.0 + 16.0 + 20.0, page.text("Recent Games").center().y + 37.0 + 231.0 - 28.0);
        bench.click(glyph);
        assert_eq!(bench.library.install_dialog.take().map(|d| d.app), Some(2));

        let mut download = model::DownloadStatus {
            app_id: 2, phase: model::DownloadPhase::Downloading, downloaded: 40, download_total: 100, disk_done: 40, disk_total: 100, speed: 9, paused: false, error: None, reused: 0,
            notes: vec![], install_dir: None, disk_speed: 0, ended: None, from_cache: false,
        };
        bench.state.downloads.insert(2, download.clone());
        bench.sent.clear();
        bench.click(glyph);
        assert!(bench.library.install_dialog.is_none());
        assert_eq!(bench.sent.iter().filter(|c| matches!(c, Command::PauseDownload { app_id: 2 })).count(), 1);
        // Once it is paused the cover is only a cover.
        download.paused = true;
        bench.state.downloads.insert(2, download);
        bench.click(glyph);
        assert_eq!(bench.library.selected, Some(2));
    }

    #[test]
    fn a_game_added_by_hand_is_not_dragged_into_the_collections_of_steam() {
        let mut bench = Bench::new(&[(1, 60, now() - DAY)], 1);
        bench.library.custom.push(CustomGame { name: "By hand".into(), exe: "/x/game".into(), id: 0x8123_4567, ..Default::default() });
        bench.library.steam.home.saved.shelves = vec![shelf(1, Show::All), shelf(2, Show::Favorites)];
        bench.library.steam.home.saved.shelves[0].open = true;
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        // By name it stands before "Game 1".
        let (first, favorites) = (pos2(24.0 + 60.0, page.text("All Games").center().y + 130.0), page.text("Favorites").center() + vec2(100.0, 100.0));
        bench.drag(first, favorites);
        assert!(bench.library.favorites.is_empty());
        bench.drag(first + vec2(198.5, 0.0), favorites);
        assert_eq!(bench.library.favorites, [1].into(), "one of Steam is");
    }

    #[test]
    fn a_shelf_that_is_held_goes_where_the_pointer_goes() {
        use egui::{Event, PointerButton};
        let mut bench = bench();
        let shelves = &mut bench.library.steam.home.saved.shelves;
        shelves.insert(1, Shelf { id: 8, show: Some(Show::Collection("col:elsewhere".into())), ..Default::default() });
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let grip = pos2(600.0, page.text("Recent Games").center().y);
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        bench.frame(vec![Event::PointerMoved(grip)]);
        bench.frame(vec![press(grip, true)]);
        for _ in 0..4 {
            bench.frame(vec![]);
        }
        assert!(bench.library.steam.home.moving.is_some());
        let below = grip + vec2(0.0, 200.0);
        bench.frame(vec![Event::PointerMoved(below)]);
        bench.frame(vec![press(below, false)]);
        let order: Vec<_> = bench.library.steam.home.saved.shelves.iter().map(|s| s.show.clone().unwrap()).collect();
        assert_eq!(order, [Show::All, Show::Collection("col:elsewhere".into()), Show::Recent]);
        let page = bench.frame(vec![]);
        assert!(page.has("(12)") && !page.has("SORT BY"), "only titles until the button is pressed");
        bench.click(page.text("Done").center());
        assert!(bench.library.steam.home.moving.is_none());
    }

    /// Three shelves and, unseen between them, one of a collection that is not here.
    fn three_shelves() -> Bench {
        let mut bench = bench();
        bench.library.steam.home.saved.shelves = vec![shelf(1, Show::Recent), shelf(2, Show::Collection("col:elsewhere".into())), shelf(3, Show::All), shelf(4, Show::Uncategorized)];
        bench.frame(vec![]);
        bench
    }

    fn order(bench: &Bench) -> Vec<u32> {
        bench.library.steam.home.saved.shelves.iter().map(|s| s.id).collect()
    }

    /// Holds the heading "All Games", in the middle of three, for 0.4 seconds.
    fn hold(bench: &mut Bench, button: egui::PointerButton) -> Pos2 {
        let page = bench.frame(vec![]);
        let at = pos2(600.0, page.text("All Games").center().y);
        bench.frame(vec![egui::Event::PointerMoved(at)]);
        bench.frame(vec![press(button, at, true)]);
        for _ in 0..4 {
            bench.frame(vec![]);
        }
        at
    }

    #[test]
    fn a_shelf_stays_in_its_place_until_the_pointer_moves() {
        use egui::{Event, PointerButton::Primary};
        let mut bench = three_shelves();
        let at = hold(&mut bench, Primary);
        assert!(bench.library.steam.home.moving.is_some());
        bench.frame(vec![Event::PointerMoved(at + vec2(0.0, 20.0))]);
        assert_eq!(order(&bench), [1, 2, 3, 4], "less than half a shelf is not a place");
        bench.frame(vec![Event::PointerMoved(at + vec2(0.0, 40.0))]);
        assert_eq!(order(&bench), [1, 2, 4, 3]);
        bench.frame(vec![Event::PointerMoved(at - vec2(0.0, 50.0))]);
        assert_eq!(order(&bench), [3, 2, 1, 4]);
        bench.frame(vec![press(Primary, at - vec2(0.0, 50.0), false)]);
        // Once they are folded, a shelf is taken by its row.
        let page = bench.frame(vec![]);
        let row = pos2(600.0, page.text("Uncategorized").center().y);
        bench.drag(row, row - vec2(0.0, 56.0));
        assert_eq!(order(&bench), [3, 2, 4, 1]);
    }

    #[test]
    fn alt_and_an_arrow_move_the_shelf_that_has_the_keyboard() {
        let mut bench = three_shelves();
        // The one that belongs to another account and one without games are not in the way.
        bench.library.steam.home.saved.shelves.insert(2, shelf(9, Show::PlayNext));
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let name = page.text("Recent Games").center();
        let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let there = (0..40).any(|_| {
            bench.frame(vec![tab(true)]);
            bench.frame(vec![tab(false)]);
            let resp = bench.egui.memory(|m| m.focused()).and_then(|id| bench.egui.read_response(id));
            resp.is_some_and(|r| r.rect.contains(name) && r.rect.height() < 40.0)
        });
        assert!(there, "the keyboard reaches the name");
        let before = order(&bench);
        let alt = egui::Modifiers::ALT;
        let mut step = |bench: &mut Bench, key| {
            bench.frame(vec![egui::Event::ModifiersChanged(alt)]);
            bench.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: alt }]);
            bench.frame(vec![egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: alt }]);
            order(bench)
        };
        let recent = |order: &[u32]| order.iter().filter(|id| ![2, 9].contains(id)).position(|id| *id == before[0]);
        assert_eq!(recent(&step(&mut bench, egui::Key::ArrowDown)), Some(1));
        assert_eq!(recent(&step(&mut bench, egui::Key::ArrowDown)), Some(2));
        assert_eq!(recent(&step(&mut bench, egui::Key::ArrowDown)), Some(2), "it is the last one");
        assert_eq!(recent(&step(&mut bench, egui::Key::ArrowUp)), Some(1), "the keyboard stays with the shelf");
        assert_eq!(order(&bench)[1..3], [2, 9]);
    }

    #[test]
    fn a_slow_right_click_opens_the_menu_of_a_heading() {
        use egui::PointerButton::Secondary;
        let mut bench = three_shelves();
        bench.library.collections.push(Collection { name: "RPG".into(), games: [1].into(), steam_id: Some("elsewhere".into()), ..Default::default() });
        bench.library.steam.home.saved.shelves[2].show = Some(Show::Uncategorized);
        bench.library.steam.home.saved.shelves[1].show = Some(Show::Collection("col:elsewhere".into()));
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        let at = pos2(700.0, page.text("RPG").center().y);
        bench.frame(vec![egui::Event::PointerMoved(at)]);
        bench.frame(vec![press(Secondary, at, true)]);
        for _ in 0..4 {
            bench.frame(vec![]);
        }
        assert!(bench.library.steam.home.moving.is_none());
        bench.frame(vec![press(Secondary, at, false)]);
        assert!(bench.frame(vec![]).has("Go to collection"));
    }

    #[test]
    fn a_long_name_leaves_the_sort_list_and_the_arrow_in_the_heading() {
        let mut bench = bench();
        let name = "The games that I want to finish before the end of this year ".repeat(3);
        bench.library.collections.push(Collection { name: name.clone(), games: (1..=12).collect(), steam_id: Some("uc-1".into()), ..Default::default() });
        bench.library.steam.home.saved.shelves = vec![shelf(1, Show::Collection("col:uc-1".into()))];
        bench.size = vec2(760.0, 700.0);
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        assert!(page.text(&name).right() < page.text("SORT BY").left());
        assert!(page.text("Alphabetical").right() < 760.0 - 16.0 - 23.0);
        let y = page.text(&name).center().y;
        bench.click(pos2(760.0 - 16.0 - 12.0, y));
        assert!(bench.library.steam.home.saved.shelves[0].open, "the button at the end is in its place");
        // The page of the collection cuts it as well.
        bench.library.collections_view = Some(CollectionsView::Detail(0));
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        assert!(page.text("(12)").right() < 760.0 - 26.0);
    }

    #[test]
    fn the_keyboard_does_not_stop_at_what_a_shelf_is_held_by() {
        let mut bench = bench();
        bench.frame(vec![]);
        let key = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let mut stops = 0;
        for _ in 0..20 {
            bench.frame(vec![key(true)]);
            bench.frame(vec![key(false)]);
            if let Some(resp) = bench.egui.memory(|m| m.focused()).and_then(|id| bench.egui.read_response(id)) {
                assert!(resp.rect.width() < 500.0, "{:?} is a whole heading", resp.rect);
                stops += 1;
            }
        }
        assert!(stops > 10);
    }

    #[test]
    fn play_next_shows_what_steam_suggests() {
        let mut bench = bench();
        bench.library.steam.home.saved.shelves.insert(1, shelf(3, Show::PlayNext));
        bench.library.hidden = [9].into();
        bench.state.link = client::Link::Online;
        let shown = |bench: &mut Bench| {
            bench.frame(vec![]);
            bench.frame(vec![])
        };
        assert!(!shown(&mut bench).has("Play Next"), "nothing is suggested yet");
        let asked = |bench: &mut Bench| -> Vec<Vec<AppId>> {
            std::mem::take(&mut bench.sent).into_iter().filter_map(|c| if let Command::LoadPlayNext { ignore } = c { Some(ignore) } else { None }).collect()
        };
        assert_eq!(asked(&mut bench), [[9]], "once");

        // Game 1 was played 40 days ago, game 2 is said to be played today, 99 is not in the library.
        bench.state.player_games.get_mut(&0).unwrap().as_mut().unwrap()[1].last_played = Some(now());
        bench.library.steam.on_event(&client::Event::PlayNext(Ok(vec![5, 2, 9, 99, 4])));
        let page = shown(&mut bench);
        assert!(page.has("Most popular".to_uppercase().as_str()) && page.has("among players like you"));
        let (recent, next, all) = (page.text("Recent Games").center().y, page.text("Play Next").center().y, page.text("All Games").center().y);
        assert!((next - recent - 325.0).abs() < 1.5 && (all - next - 361.0).abs() < 1.5, "{recent} {next} {all}");
        let games = |bench: &mut Bench| {
            let stock = bench.with(|library, ctx| library.steam_stock(ctx));
            bench.library.steam_shelf_games(&Show::PlayNext, &stock).iter().map(|g| g.id).collect::<Vec<_>>()
        };
        assert_eq!(games(&mut bench), [5, 4]);

        // The menu of a cover takes the game away, and Steam is asked again without it.
        let cover = pos2(page.text("Play Next").left() + 420.0, next + 150.0);
        let menu = bench.click_with(egui::PointerButton::Secondary, cover);
        let menu = bench.click(menu.text("Manage").center());
        bench.click(menu.text("Dismiss from Play Next suggestions").center());
        assert_eq!((bench.library.steam.home.saved.dismissed.clone(), games(&mut bench)), (vec![4], vec![5]));
        assert_eq!(asked(&mut bench), [[4, 9]]);
        // The menu of the heading brings it back.
        let page = shown(&mut bench);
        let menu = bench.click_with(egui::PointerButton::Secondary, page.text("Play Next").center());
        assert!(menu.has("Bring back all Play Next suggestions") && menu.has("Unhide Game 4") && !menu.has("Go to collection"));
        assert!(!menu.has("Delete this shelf"), "not the list of the name");
        bench.click(menu.text("Unhide Game 4").center());
        assert!(bench.library.steam.home.saved.dismissed.is_empty());
    }

    #[test]
    fn play_next_is_asked_again_after_a_while() {
        let mut bench = bench();
        bench.library.steam.home.saved.shelves.push(shelf(3, Show::PlayNext));
        bench.state.link = client::Link::Online;
        let mut asked = |answer: Option<bool>, hours: u64| {
            let past = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(hours * 3600)).unwrap();
            bench.library.steam.home.asked = Some(Asked { who: 0, without: BTreeSet::new(), since: past, answered: answer });
            bench.sent.clear();
            bench.with(|library, ctx| library.steam_ask_play_next(ctx));
            bench.sent.len()
        };
        assert_eq!((asked(Some(true), 0), asked(Some(false), 0), asked(None, 0)), (0, 0, 0));
        assert_eq!((asked(Some(false), 2), asked(None, 1)), (1, 1));
        assert_eq!(asked(Some(true), 2), 0, "good for a day");
    }

    #[test]
    fn a_play_next_shelf_that_was_just_chosen_says_that_there_is_nothing() {
        let mut bench = bench();
        bench.library.steam.home.saved.shelves = vec![shelf(3, Show::PlayNext)];
        let words = "Of the library games you haven't played yet, none is strongly recommended for you";
        bench.frame(vec![]);
        assert!(!bench.frame(vec![]).has(words));
        bench.library.steam.home.chosen = Some(3);
        bench.library.steam.on_event(&client::Event::PlayNext(Ok(vec![])));
        bench.frame(vec![]).text(words);
    }

    #[test]
    fn a_shelf_of_a_collection_goes_with_it() {
        let mut bench = bench();
        bench.library.collections.push(Collection { name: "RPG".into(), games: [3, 4].into(), steam_id: Some("uc-1".into()), ..Default::default() });
        let shelf = |key: &str| Shelf { id: 9, show: Some(Show::Collection(key.into())), ..Default::default() };
        bench.library.steam.home.saved.shelves = vec![shelf("col:uc-1"), shelf("col:uc-2")];
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        assert!(page.has("RPG") && page.has("(2)"));
        // The one of another account is kept, but not shown.
        assert_eq!(page.texts.iter().filter(|t| t.1 == "SORT BY").count(), 1);
        bench.library.delete_collection(0);
        assert_eq!(bench.library.steam.home.saved.shelves, [shelf("col:uc-2")]);
    }

    #[test]
    fn a_collection_from_before_the_synchronisation_keeps_its_shelf() {
        use extensions::Extension as _;
        let mut old = Library::default();
        old.collections.push(Collection { name: "RPG".into(), games: [1].into(), steam_id: None, ..Default::default() });
        old.collapsed_groups.insert("col-name:RPG".into());
        old.steam.home.saved.shelves = vec![shelf(9, Show::Collection("col-name:RPG".into()))];
        let mut bench = bench();
        bench.library.load(&old.save().unwrap());
        bench.frame(vec![]);
        assert!(bench.frame(vec![]).has("RPG"));
        // Neither the first exchange with Steam nor a new name costs the shelf.
        bench.library.collections_local();
        bench.library.collections[0].name = "Role playing".into();
        assert!(bench.frame(vec![]).has("Role playing"));
        assert_eq!(bench.library.collapsed_groups, [collection_key(&bench.library.collections[0])].into());
    }

    #[test]
    fn orders_put_the_most_first_and_then_go_by_name() {
        let game = |name: &str, minutes, size, installed| Game { name: name.into(), minutes, size, installed, ..Default::default() };
        let stock = [game("b", 5, 0, true), game("A", 5, 9, false), game("c", 70, 1, true)];
        let names = |order: Order| {
            let mut games: Vec<&Game> = stock.iter().collect();
            order.sort(&mut games);
            games.iter().map(|g| g.name.as_str()).collect::<String>()
        };
        assert_eq!(names(Order::Name), "Abc");
        assert_eq!(names(Order::Hours), "cAb");
        assert_eq!(names(Order::Size), "cbA", "what is not installed takes no room, whatever is known about it");
    }

    #[test]
    fn a_game_stands_where_its_sort_name_belongs() {
        let mut bench = Bench::new(&[(1, 0, 0), (2, 0, 0), (3, 0, 0)], 3);
        bench.library.games.entry(3).or_default().sort_name = "a".into();
        // The next session, and the lists of the other themes. Without `load`,
        // which would disturb the tests of what the client is told.
        let saved: super::super::super::Saved = serde_json::from_str(&bench.library.save().unwrap()).unwrap();
        bench.library = Library { games: saved.games, ..Default::default() };
        let ids = bench.with(|library, ctx| (library.rows(ctx).iter().map(|r| r.id).collect::<Vec<_>>(), library.filtered(ctx).iter().map(|e| e.app_id).collect::<Vec<_>>()));
        assert_eq!(ids, (vec![3, 1, 2], vec![3, 1, 2]));
        bench.library.steam.home.saved.shelves = vec![shelf(1, Show::All)];
        bench.frame(vec![]);
        let page = bench.with(|library, ctx| library.steam_stock(ctx));
        let mut games: Vec<&Game> = page.iter().rev().collect();
        Order::Name.sort(&mut games);
        assert_eq!(games.iter().map(|g| g.id).collect::<Vec<_>>(), [3, 1, 2]);
        assert_eq!(games[0].name, "Game 3", "its own name is what shows");
    }

    #[test]
    fn the_progress_is_asked_again_after_a_failure() {
        let game = |achievements| Game { achievements, ..Default::default() }.note(Order::Achievements).map(|n| n.0);
        assert_eq!(game(None), None, "not known is not none");
        assert_eq!(game(Some((0, 0))).as_deref(), Some("No Achievements"));
        assert_eq!(game(Some((1, 4))).as_deref(), Some("25% Complete"));

        let mut bench = bench();
        bench.state.link = client::Link::Online;
        bench.library.steam.home.saved.shelves[1].order = Order::Achievements;
        let asked = |bench: &mut Bench| {
            bench.sent.clear();
            bench.frame(vec![]);
            bench.frame(vec![]);
            bench.sent.iter().filter(|c| matches!(c, Command::LoadAchievementProgress { app_ids } if app_ids.len() == 12)).count()
        };
        assert_eq!(asked(&mut bench), 1);
        bench.state.apply(&client::Event::AchievementProgress { steam_id: 0, result: Err("timeout".into()) });
        assert_eq!(asked(&mut bench), 0, "not at once");
        let past = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(31)).unwrap();
        bench.library.steam.home.achievements_of = Some((0, past));
        assert_eq!(asked(&mut bench), 1);
        bench.state.apply(&client::Event::AchievementProgress { steam_id: 0, result: Ok(vec![(3, 1, 4)]) });
        bench.library.steam.home.achievements_of = Some((0, past));
        assert_eq!(asked(&mut bench), 0);
        assert!(bench.frame(vec![]).has("25% Complete"));
    }

    #[test]
    fn days_have_the_words_of_the_steam_client() {
        let now = 1_798_243_200 + 7 * 3600; // 26 December 2026
        let name = |days: u64| day_name(now - days * DAY, now);
        assert_eq!([name(0), name(1), name(2), name(6)], ["Today", "Yesterday", "This week", "This week"]);
        assert_eq!([name(7), name(13), name(14)], ["1 week ago", "1 week ago", "2 weeks ago"]);
        assert_eq!([name(26), name(400)], ["November", "November 2025"]);
        // Before midnight is yesterday, however short ago.
        assert_eq!(day_name(now - 8 * 3600, now), "Yesterday");
        assert_eq!([hours(468), hours(7200), hours(7203)], ["7.8", "120", "120.1"]);
    }

    #[test]
    fn show_less_and_show_more_change_the_number_of_posts() {
        let now = 100 * DAY;
        let post = |i: u64, kind| GameEvent {
            gid: i.to_string(), title: String::new(), kind, time: now - i * DAY, capsule: None, header: None, body: vec![], summary: String::new(), votes_up: 0, comments: 0,
        };
        let posts: Vec<GameEvent> = (0..60).map(|i| post(i, if i == 5 { EventKind::MajorUpdate } else { EventKind::News })).collect();
        let count = |saved: &Saved, interest| wanted(&posts, saved, interest, now).collect::<Vec<_>>();
        let mut saved = Saved::default();
        assert_eq!(count(&saved, 0), [0, 1, 2]);
        assert_eq!(count(&saved, 1).len(), 6);
        assert_eq!(count(&saved, -1), [0]);
        assert_eq!(count(&saved, -2), [5]);
        saved.removed.insert("1".into());
        assert_eq!(count(&saved, 0), [0, 2, 3]);
        saved.updates_only = true;
        assert_eq!(count(&saved, 0), [5]);
        let mut interest = BTreeMap::new();
        raise(&mut interest, 620, true);
        raise(&mut interest, 620, true);
        raise(&mut interest, 620, true);
        assert_eq!(interest.get(&620), Some(&2));
        raise(&mut interest, 620, false);
        raise(&mut interest, 620, false);
        assert!(interest.is_empty(), "in the middle it is like any other game");
    }

    #[test]
    fn posts_that_were_removed_come_back_from_the_settings() {
        let mut bench = bench();
        bench.library.steam.home.news_settings = true;
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        assert!(page.has("What's New") && !page.has("Show All Updates Again"));
        bench.library.steam.home.saved.removed.insert("9".into());
        bench.frame(vec![]);
        let page = bench.frame(vec![]);
        bench.click(page.text("Show All Updates Again").center());
        assert!(bench.library.steam.home.saved.removed.is_empty());
    }

    #[test]
    fn the_home_page_is_kept_and_a_file_of_another_version_does_no_harm() {
        use extensions::Extension as _;
        let mut library = Library::default();
        library.favorites.insert(620);
        let saved = &mut library.steam.home.saved;
        saved.shelves[0].show = Some(Show::Family);
        saved.shelves[1].order = Order::Hours;
        saved.updates_only = true;
        saved.interest.insert(620, -2);
        saved.removed.insert("9".into());
        let file = library.save().unwrap();
        let mut again = Library::default();
        again.load(&file);
        assert_eq!(again.steam.home.saved, library.steam.home.saved);
        // A kind of shelf and an order that this version does not know cost
        // neither the other shelves nor the choices about news.
        let newer = file.replace("\"Family\"", "\"Moods\"").replace("\"Hours\"", "\"Mood\"").replace("\"updates_only\":true", "\"updates_only\":\"some\"");
        again.load(&newer);
        let (saved, before) = (&again.steam.home.saved, &library.steam.home.saved);
        assert_eq!(saved.shelves[1], Shelf { order: Order::Name, ..before.shelves[1].clone() });
        assert_eq!((&saved.interest, &saved.removed, saved.updates_only), (&before.interest, &before.removed, false));
        assert!(again.favorites.contains(&620), "the rest is read");
        // The unknown shelf waits, unseen, for the version that knows it.
        assert!(again.save().unwrap().contains("\"Moods\""));
        assert_eq!(bench().with(|_, ctx| again.steam_shelf_title(ctx, &again.steam.home.saved.shelves[0].show)), None);
        again.load(r#"{"favorites":[7]}"#);
        assert_eq!(again.steam.home.saved.shelves.len(), 3, "a file from before the Steam interface");
    }
}
