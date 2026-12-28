//! The left column of the library, and the split between it and the page.
//! Places and colors were read off pictures of the Steam client at scale 1.

use super::filter::{self, Rules, Sieve};
use super::*;
use crate::steam::glyphs;
use client::client_comm::Doing;
use egui::{Id, Key, Painter, Pos2, RectAlign, Response, Role, UiBuilder, Vec2, WidgetInfo};
use std::borrow::Cow;
use std::cmp::Reverse;
use std::f32::consts::{FRAC_PI_2, TAU};
use ui::steam_style::{self as s, hex};

/// Height of a group title and of a game with the gap under it.
const LINE: f32 = 26.0;
/// Width of the column until the grip is moved, and the least one.
const WIDTH: f32 = 272.0;
const LEAST: f32 = 256.0;
/// The page keeps at least this much.
const PAGE: f32 = 400.0;

const BUTTON: Color32 = hex(0x25272d);
const BUTTON_LIT: Color32 = hex(0x3e4047);
const SOFT: Color32 = hex(0xaeaeaf);
const GREY: Color32 = hex(0xa9a9a9);
const IDLE: Color32 = hex(0x808080);
const DEAD: Color32 = hex(0x696969);
/// A row of the list: the open page, under the pointer, both, with its menu open.
const OPEN: Color32 = hex(0x3e4e69);
const LIT: Color32 = hex(0x323a4b);
const OPEN_LIT: Color32 = hex(0x586f96);
const MENU_FILL: Color32 = hex(0x293344);
const MENU_EDGE: Color32 = hex(0x506588);
const TITLE: Color32 = hex(0xcae4fb);
/// What goes on with a game: its name and the word after it.
const BUSY: Color32 = hex(0x26b7ff);
const BUSY_WORD: Color32 = hex(0x74d1ff);

const FAVORITES: &str = "sys:favorites";
const UNCATEGORIZED: &str = "sys:uncategorized";
const HIDDEN: &str = "sys:hidden";

/// The types of the list at the top of the column, in its order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Debug, Serialize, Deserialize)]
pub(super) enum Kind {
    #[default]
    Games,
    Soundtracks,
    Software,
    Videos,
    Tools,
}

impl Kind {
    const ALL: [Kind; 5] = [Kind::Games, Kind::Soundtracks, Kind::Software, Kind::Videos, Kind::Tools];

    fn of(app: Option<&model::OwnedApp>) -> Self {
        match app.map_or("", |a| a.kind.as_str()) {
            "music" => Kind::Soundtracks,
            "application" => Kind::Software,
            "video" => Kind::Videos,
            "tool" => Kind::Tools,
            _ => Kind::Games,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Games => t!("Games"),
            Kind::Soundtracks => t!("Soundtracks"),
            Kind::Software => t!("Software"),
            Kind::Videos => t!("Videos"),
            Kind::Tools => t!("Tools"),
        }
    }
}

/// What the column keeps across restarts.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(in super::super) struct Kept {
    /// Its width as a part of the page's, 0 until the grip is moved.
    share: f32,
    /// The types that are listed. None is the same as all.
    #[serde(deserialize_with = "known_kinds")]
    pub(super) kinds: BTreeSet<Kind>,
    /// Only games that run on Linux, only games that are ready to play.
    pub(super) linux: bool,
    pub(super) ready: bool,
    /// Sorted by recent activity. The two groupings rest meanwhile.
    recent: bool,
    grouped: bool,
    /// The games that the Steam Family shares are a group of their own.
    family: bool,
    /// The explanation of tools was shown.
    tools_explained: bool,
}

impl Default for Kept {
    fn default() -> Self {
        let kinds = [Kind::Games, Kind::Software].into();
        Self { share: 0.0, kinds, linux: false, ready: false, recent: false, grouped: true, family: false, tools_explained: false }
    }
}

/// Without the types that only a later version of Aurora has. If it listed
/// nothing else, those of the start are listed.
fn known_kinds<'de, D: serde::Deserializer<'de>>(from: D) -> Result<BTreeSet<Kind>, D::Error> {
    let saved = Vec::<serde_json::Value>::deserialize(from)?;
    let known: BTreeSet<Kind> = saved.iter().filter_map(|k| serde_json::from_value(k.clone()).ok()).collect();
    Ok(if known.is_empty() && !saved.is_empty() { Kept::default().kinds } else { known })
}

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    /// Drawn in the window of Small Mode, see `library_small_mode.rs`.
    pub(super) small: bool,
    search: String,
    /// The order of [`Library::rows`] the last time.
    order: std::cell::RefCell<Vec<AppId>>,
    /// The key of the one group that is listed.
    only: Option<String>,
    /// The page of the hidden games was open in the last frame.
    hidden_page: bool,
    /// The hidden games that a search found are folded until they are opened.
    hidden_open: bool,
    /// Where the open game was picked: it may be in several groups.
    from: Option<Spot>,
    /// The page that the list has followed to its line, see `Library::place`.
    followed: Option<String>,
    /// What the list showed in the last frame.
    view: Option<View>,
    /// How far the list is scrolled, and where it has to go.
    offset: f32,
    goal: Option<f32>,
    /// The line that the keys are on, and when it opens.
    cursor: Option<(Spot, Option<f64>)>,
    /// The letters typed to jump to a name, and when the last one was.
    letters: (String, f64),
    /// The keyboard came to the list by itself, not by a click.
    tabbed: bool,
    /// The key of the collection that is about to be removed.
    pub(super) removing: Option<String>,
    /// The pointer holds a game over the card that leads to the collections since then.
    held: Option<f64>,
    /// It holds one over a group that takes it.
    on_target: bool,
    /// The games that were picked with Ctrl or Shift, by their lines.
    several: Vec<Spot>,
    /// The line that was picked last: a range begins there.
    anchor: Option<Spot>,
    /// The end of a range that is to be picked, and that of the last one.
    range: Option<Spot>,
    range_end: Option<Spot>,
    /// The games that are dragged together. Empty: only the one under the pointer.
    dragged: Vec<AppId>,
    /// The picked games that are about to be uninstalled, and those added by
    /// hand that are about to leave the library.
    pub(super) uninstalling: Vec<AppId>,
    pub(super) leaving: Vec<AppId>,
}

/// A line of the list: the key of its group, and the game if it is one.
type Spot = (String, Option<AppId>);

/// What moves the list to the open page or to its top when it changes. The
/// types and the Linux filter leave it where it is, as in Steam.
#[derive(Clone, PartialEq)]
struct View {
    searching: bool,
    recent: bool,
    grouped: bool,
    family: bool,
    ready: bool,
    only: Option<String>,
}

/// A game, soundtrack, program, video or tool, owned, installed or added by hand.
#[derive(Default)]
pub(super) struct Row<'a> {
    pub(super) id: AppId,
    pub(super) name: Cow<'a, str>,
    pub(super) owned: Option<&'a model::OwnedApp>,
    pub(super) installed: Option<&'a InstalledGame>,
    /// Its place in `Library::custom`.
    pub(super) custom: Option<usize>,
    pub(super) kind: Kind,
}

impl Row<'_> {
    /// Ready to play on this computer.
    pub(super) fn here(&self) -> bool {
        self.installed.is_some() || self.custom.is_some()
    }

    /// Steam lists what has a Linux build, and what it has not found to fail on SteamOS.
    pub(super) fn runs_on_linux(&self) -> bool {
        self.owned.is_none_or(|a| a.steam_os != 1 || a.launch.iter().any(|l| l.os_list.split(',').any(|os| os.trim() == "linux")))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Of {
    Favorites,
    Collection(usize),
    Soundtracks,
    Hidden,
    /// Without a page of its own: uncategorized, a month, a type.
    Rest,
}

struct Group<'a> {
    key: String,
    label: String,
    of: Of,
    /// How many there are without the filters.
    total: usize,
    rows: Vec<&'a Row<'a>>,
}

#[derive(Clone, Copy)]
enum Line {
    Title(usize),
    Game(usize, usize),
}

/// How a game stands, for its row.
#[derive(Default, PartialEq, Debug)]
struct Standing {
    word: String,
    tint: Tint,
    /// Progress around the icon.
    ring: Option<f32>,
    alert: bool,
    /// For a screen reader instead of the word: it names the other computer
    /// that this is about. The row itself does not, as in Steam.
    about: String,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Tint {
    #[default]
    Absent,
    Here,
    Busy,
    Running,
}

fn column_width(share: f32, whole: f32) -> f32 {
    let most = (whole / 2.0).min(whole - PAGE).max(LEAST);
    (if share > 0.0 { share * whole } else { WIDTH }).clamp(LEAST, most).round()
}

/// The group of a time in the list by recent activity: this month (until its
/// 15th day also the last one), a month, a year. Steam has no group for ten years ago and before.
fn era(time: u64, now: u64) -> ActivityGroup {
    let (year, month, day) = ui::calendar_date(now);
    let (y, m, _) = ui::calendar_date(time);
    let recent = year * 12 + i64::from(month) - i64::from(day < 15);
    if time == 0 || y < year - 10 {
        ActivityGroup::NoActivity
    } else if y * 12 + i64::from(m) >= recent {
        ActivityGroup::Recent
    } else if y == year || y == year - 1 && month < 7 {
        ActivityGroup::Month(Reverse((y, m)))
    } else {
        ActivityGroup::Year(Reverse(y))
    }
}

fn era_label(era: ActivityGroup, now: u64) -> String {
    match era {
        ActivityGroup::Recent => t!("Recent|month").to_owned(),
        ActivityGroup::NoActivity => t!("No recorded activity|steam").to_owned(),
        era => era.label(ui::calendar_date(now).0),
    }
}

/// "Games, Software and Tools".
pub(super) fn listing(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first, last] => t!("{first} and {last}", first = first, last = last),
        [list @ .., last] => {
            let comma = if i18n::language() == i18n::Lang::Chinese { "、" } else { ", " };
            t!("{list}, and {last}", list = list.join(comma), last = last)
        }
    }
}

fn button(ui: &Ui, id: &str, rect: Rect, name: &str) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(("steam-side", id)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 0 at rest, 1 under the pointer or while `on`.
fn over(ui: &Ui, resp: &Response, on: bool, seconds: f32) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id.with("over"), on || resp.hovered(), seconds)
}

/// A line of help beside `resp`.
pub(super) fn tip(resp: Response, align: RectAlign, text: &str) -> Response {
    let mut tip = egui::Tooltip::for_enabled(&resp);
    tip.popup = tip.popup.align(align).gap(if align == RectAlign::RIGHT { 12.0 } else { 10.0 });
    tip.show(|ui| ui.label(text));
    resp
}

fn arc(center: Pos2, radius: f32, from: f32, angle: f32) -> Vec<Pos2> {
    let steps = (angle.abs() * radius).ceil().max(2.0) as usize;
    (0..=steps).map(|i| center + radius * Vec2::angled(from + angle * i as f32 / steps as f32)).collect()
}

/// The darkness at the inner edge of a field: `top` and `left` from outside to inside.
fn sunk(p: &Painter, rect: Rect) {
    for (i, (top, left)) in [(74, 51), (70, 48), (46, 33), (33, 25), (25, 10), (10, 0)].into_iter().enumerate() {
        let at = i as f32 + 0.5;
        p.hline(rect.x_range(), rect.top() + at, Stroke::new(1.0, Color32::from_black_alpha(top)));
        p.vline(rect.left() + at, rect.y_range(), Stroke::new(1.0, Color32::from_black_alpha(left)));
    }
}

/// A line of the list under the type button: a box, a text that wraps at `width`, and how many there are.
fn option(ui: &mut Ui, width: f32, label: &str, count: Option<usize>, on: bool) -> Response {
    let enabled = ui.is_enabled();
    let color = |hover: bool| if !enabled { DEAD } else if hover { hex(0xd3d3d3) } else { GREY };
    let format = |color| egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(w::font(13.0), color) };
    let mut job = egui::text::LayoutJob::single_section(label.to_owned(), format(Color32::PLACEHOLDER));
    if let Some(n) = count {
        job.append(&format!("({n})"), 6.0, format(color(false).gamma_multiply(0.5)));
    }
    job.wrap.max_width = width - 36.0;
    let text = ui.painter().layout_job(job);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, text.size().y.round() + 6.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::MenuItemCheckBox, enabled, on, label));
    let mark = Rect::from_min_size(rect.min + vec2(4.0, 4.0), Vec2::splat(16.0));
    let mut p = ui.painter().clone();
    p.set_opacity(1.0);
    let k = ui.ctx().animate_bool_with_time(resp.id.with("tick"), on, 0.18);
    s::check_mark(&p, mark, k, resp.hovered(), enabled);
    let lit = resp.hovered() || resp.has_focus();
    p.galley(rect.min + vec2(28.0, 2.0), text, color(lit));
    s::focus(ui, &resp, mark, 2);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl Library {
    /// The column and the page beside it, in place of the two panels of
    /// `Library::page`. The first point of `ui` is the line over the page,
    /// #24282f, which the column does not have.
    pub(crate) fn steam_page(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        use crate::theme_renderer::LibraryHost as _;
        let whole = ui.max_rect();
        let width = column_width(self.steam.kept.share, whole.width());
        let (column, rest) = whole.split_left_right_at_x(whole.left() + width);
        let (grip, page) = rest.split_left_right_at_x(rest.left() + 2.0);

        let mut inner = |id: &str, rect: Rect| {
            let mut inner = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
            inner.set_clip_rect(rect.intersect(ui.clip_rect()));
            inner
        };
        inner("steam-line", page).painter().rect_filled(page.with_max_y(page.top() + 1.0), 0, hex(0x24282f));
        let mut page_ui = inner("steam-library-page", page.with_min_y(page.top() + 1.0));
        let mut side = inner("steam-library-side", column);
        if self.is_detail_open() {
            self.render_detail(&mut page_ui, t, ctx);
        } else {
            self.home(&mut page_ui, t, ctx);
        }
        self.steam.side.on_target = false;
        self.steam_sidebar(&mut side, t, ctx);
        self.all_collections_card(ui, page);

        let resp = ui.interact(grip.expand2(vec2(2.0, 0.0)), ui.scope_id().with("steam-grip"), Sense::drag());
        let resp = resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
            let whole = whole.width();
            self.steam.kept.share = column_width(((at.x - ui.max_rect().left()) / whole).max(0.01), whole) / whole;
        }
        let color = if resp.dragged() { 0x5c606d } else if resp.hovered() { 0x333741 } else { 0x17191b };
        ui.painter().rect_filled(grip, 0, hex(color));
        true
    }

    /// What is in the column.
    pub(crate) fn steam_sidebar(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        self.steam_look_at_pcs(ui, ctx);
        let column = ui.max_rect();
        let p = ui.painter();
        let (top, low) = (hex(0x2d333c), hex(0x24282f));
        p.rect_filled(column, 0, low);
        w::gradient(p, column.with_max_y(column.top() + 0.3 * column.height()), top, low, false);

        let page_of_hidden = self.collections_view.is_none() && self.place().as_deref() == Some("hidden");
        if page_of_hidden && !self.steam.side.hidden_page {
            self.steam.side.only = Some(HIDDEN.into());
        }
        self.steam.side.hidden_page = page_of_hidden;

        let mut head = column.top();
        if !self.steam.side.small {
            head += 42.0;
            self.pages(ui, t, column.with_max_y(head));
        }
        self.types(ui, ctx, column.with_min_y(head + 8.0));
        let mut y = head + 46.0 + self.search_box(ui, t, ctx, column.with_min_y(head + 46.0)) + 10.0;
        if self.steam.side.only.is_some() && !self.searching() {
            let text = ui.painter().layout_no_wrap(t!("Show all collections").to_owned(), w::font(13.0), Color32::WHITE);
            let rect = Rect::from_min_size(pos2(column.left() + 32.0, y + 6.0), vec2(text.size().x.ceil() + 12.0, 22.0));
            let all = button(ui, "all", rect, t!("Show all collections"));
            ui.painter().rect_filled(rect, 3, if all.hovered() { hex(0x545763) } else { hex(0x3d3f47) });
            s::galley(ui.painter(), rect.center(), Align::Center, text, Color32::WHITE);
            s::focus(ui, &all, rect, 3);
            if all.clicked() {
                self.steam.side.only = None;
            }
            y += 34.0;
        }
        if ctx.state.apps.is_none() && ctx.state.steam_id != 0 {
            let time = ui.input(|i| i.time);
            let word = t!("Syncing library").to_uppercase();
            let text = ui.painter().layout_no_wrap(word.clone(), w::font(12.0), s::TEXT_DIM);
            let rect = Rect::from_center_size(pos2(column.center().x, y + 13.0), vec2(text.size().x + 12.0, 26.0));
            let dots = ".".repeat(1 + (time * 2.0) as usize % 3);
            s::line(ui.painter(), rect.left_center(), Align::Min, &format!("{word}{dots}"), w::font(12.0), s::TEXT_DIM);
            tip(ui.interact(rect, ui.scope_id().with("steam-sync"), Sense::hover()), RectAlign::BOTTOM, t!("Steam is still sending data about some games. Until that is done, games may be missing from your library…"));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            y += 26.0;
        }
        self.list(ui, t, ctx, column.with_min_y(y));
        self.remove_collection_dialog(ui, t);
        self.steam_uninstall_several(ui, ctx);
        // One after the other: a game with pictures or a Proton of its own is asked about.
        if self.dialog.is_none()
            && let Some(id) = self.steam.side.leaving.pop()
            && let Some(i) = self.custom_index(id)
        {
            self.steam_remove_custom(i);
        }
        self.tools_dialog(ui);
        true
    }

    fn searching(&self) -> bool {
        !self.steam.side.search.is_empty() || !self.steam.filter.choices.is_empty()
    }

    pub(super) fn exit_search(&mut self) {
        self.steam.side.search.clear();
        self.steam.side.hidden_open = false;
        self.steam.filter.choices.clear();
        self.steam.filter.open = false;
    }

    /// The buttons that lead to the home page and to the collections.
    fn pages(&mut self, ui: &mut Ui, t: &Theme, row: Rect) {
        let p = ui.painter();
        p.rect_filled(row, 0, t.chrome);
        for (i, dark) in [46, 38, 28, 18, 6].into_iter().enumerate() {
            p.hline(row.x_range(), row.bottom() + 0.5 + i as f32, Stroke::new(1.0, Color32::from_black_alpha(dark)));
        }
        p.hline(row.x_range(), row.bottom() - 0.5, Stroke::new(1.0, w::mix(t.chrome, hex(0x262d38), 0.42)));
        if !crate::chrome::fills_screen(ui.ctx()) {
            p.vline(row.left() + 0.5, row.y_range(), Stroke::new(1.0, w::mix(t.chrome, s::MENU, 0.75)));
        }
        let collections = Rect::from_min_size(pos2(row.right() - 38.0, row.top() + 4.0), Vec2::splat(32.0));
        let mut home = Rect::from_min_max(row.min + vec2(6.0, 4.0), pos2(collections.left() - 4.0, collections.bottom()));
        if self.hide_collections {
            home.max.x = collections.right();
        }

        let resp = button(ui, "home", home, t!("Home|steam"));
        let k = over(ui, &resp, self.place().is_none(), 0.16);
        ui.painter().rect_filled(home, 2, w::mix(BUTTON, BUTTON_LIT, k));
        s::line(ui.painter(), pos2(home.left() + 7.0, home.center().y), Align::Min, t!("Home|steam"), w::font(13.0), w::mix(SOFT, Color32::WHITE, k));
        s::focus(ui, &resp, home, 2);
        if resp.clicked() {
            self.return_home();
        }
        if self.hide_collections {
            return;
        }

        let resp = button(ui, "collections", collections, t!("Your collections|steam"));
        let k = over(ui, &resp, self.collections_view == Some(CollectionsView::Overview), 0.16);
        ui.painter().rect_filled(collections, 2, w::mix(BUTTON, BUTTON_LIT, k));
        for at in [vec2(5.0, 5.0), vec2(18.0, 5.0), vec2(5.0, 18.0), vec2(18.0, 18.0)] {
            ui.painter().rect_filled(Rect::from_min_size(collections.min + at, Vec2::splat(9.0)), 0, w::mix(hex(0x4c4d50), Color32::WHITE, k));
        }
        s::focus(ui, &resp, collections, 2);
        if tip(resp, RectAlign::RIGHT, t!("Your collections|steam")).clicked() && self.collections_view != Some(CollectionsView::Overview) {
            self.toggle_collections_overview();
        }
    }

    /// The type button, the way back to the top of the list, and the three filters.
    fn types(&mut self, ui: &mut Ui, ctx: &mut Ctx, room: Rect) {
        let searching = self.searching();
        let scrolled = ui.ctx().animate_bool_with_time(ui.scope_id().with("steam-scrolled"), self.steam.side.offset > 0.0, 0.21);
        let whole = Rect::from_min_size(room.min + vec2(6.0, 0.0), vec2(room.width() - 84.0, 32.0));

        let rect = whole.with_max_x(whole.right() - 36.0 * scrolled);
        let label = if searching {
            t!("Search results").to_owned()
        } else {
            let (have, on): (Vec<Kind>, Vec<Kind>) = {
                let have = self.kinds_there(ctx);
                let on = have.iter().copied().filter(|k| self.steam.kept.kinds.contains(k)).collect();
                (have, on)
            };
            if on.is_empty() || on.len() == have.len() { t!("All").to_owned() } else { listing(&on.iter().map(|k| k.label()).collect::<Vec<_>>()) }
        };
        let resp = button(ui, "types", rect, &label);
        let k = over(ui, &resp, false, 0.12);
        ui.painter().rect_filled(rect, 3, w::mix(Color32::from_rgba_unmultiplied(0x21, 0x21, 0x24, 0x99), BUTTON_LIT, k));
        let mut job = egui::text::LayoutJob::simple_singleline(label, w::font(13.0), Color32::PLACEHOLDER);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 28.0);
        let text = ui.painter().layout_job(job);
        s::galley(ui.painter(), pos2(rect.left() + 8.0, rect.center().y), Align::Min, text, w::mix(SOFT, Color32::WHITE, k));
        s::arrow_down(ui.painter(), pos2(rect.right() - 14.0, rect.center().y - 1.0), w::mix(GREY, Color32::WHITE, k));
        s::focus(ui, &resp, rect, 3);
        self.type_list(ui, ctx, &resp, searching);

        if scrolled > 0.0 {
            let full = Rect::from_min_size(pos2(whole.right() - 32.0 * scrolled, whole.top()), Vec2::splat(32.0));
            let seen = full.with_max_x(whole.right());
            let mut slot = ui.new_child(UiBuilder::new().id_salt("steam-top").max_rect(seen));
            slot.set_clip_rect(seen.intersect(ui.clip_rect()));
            let resp = button(&slot, "top", seen, t!("Scroll To Top"));
            let k = over(ui, &resp, false, 0.2);
            slot.painter().rect_filled(full, 4, w::mix(Color32::from_rgba_unmultiplied(0x3e, 0x40, 0x47, 0x66), BUTTON_LIT, k));
            slot.painter().rect_stroke(full, 4, Stroke::new(1.0, hex(0x36383e)), egui::StrokeKind::Inside);
            let points = [vec2(-6.0, 3.0), vec2(0.0, -3.0), vec2(6.0, 3.0)].map(|d| full.center() + d);
            slot.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.5, w::mix(GREY, Color32::WHITE, k))));
            s::focus(&slot, &resp, full.shrink(2.0), 4);
            if tip(resp, RectAlign::TOP, t!("Scroll To Top")).clicked() {
                self.steam.side.goal = Some(0.0);
            }
        }

        // A filter does nothing in a search or while one group is listed, the order nothing in one group.
        let single = self.steam.side.only.is_some() && !searching;
        let kept = self.steam.kept.clone();
        let filters = [
            ("linux", t!("Hide games that don't run on Linux"), kept.linux, searching || single),
            ("recent", t!("Sort by recent activity|steam"), kept.recent, single),
            ("ready", t!("Only games you can play right now:"), kept.ready, searching || single),
        ];
        for (i, (id, help, on, dead)) in filters.into_iter().enumerate() {
            if id == "linux" && !cfg!(target_os = "linux") {
                continue;
            }
            let rect = Rect::from_min_size(pos2(room.right() - 70.0 + 24.0 * i as f32, room.top() + 6.0), Vec2::splat(20.0));
            let resp = ui.interact(rect, ui.scope_id().with(("steam-filter", id)), if dead { Sense::hover() } else { Sense::click() });
            resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, !dead, on, help));
            let color = match (dead, on, resp.hovered()) {
                (true, ..) => DEAD,
                (_, true, false) => hex(0x09b9ff),
                (_, true, true) => hex(0xa2e5ff),
                (_, false, hover) => if hover { GREY } else { IDLE },
            };
            let c = rect.center();
            let p = ui.painter();
            match id {
                "linux" => glyphs::paint(ui, Rect::from_center_size(c, Vec2::splat(14.0)), glyphs::PENGUIN, color),
                "recent" => {
                    let c = c + vec2(-1.5, 0.0);
                    p.circle_stroke(c, 5.9, Stroke::new(1.2, color));
                    p.add(egui::Shape::line(vec![c + vec2(0.0, -4.0), c, c + vec2(2.8, 2.8)], Stroke::new(1.2, color)));
                }
                _ => {
                    let c = c + vec2(0.0, -0.4);
                    p.circle_stroke(c, 6.1, Stroke::new(1.2, color));
                    let points = [vec2(-2.4, -3.6), vec2(4.0, 0.0), vec2(-2.4, 3.6)].map(|d| c + d);
                    p.add(egui::Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
                }
            }
            s::focus(ui, &resp, rect, 2);
            let resp = if dead { resp } else { resp.on_hover_cursor(egui::CursorIcon::PointingHand) };
            let resp = if id == "ready" {
                let mut tip = egui::Tooltip::for_enabled(&resp);
                tip.popup = tip.popup.align(RectAlign::RIGHT).gap(12.0);
                tip.show(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(w::text(help, 13.0, hex(0xe0e1e6)));
                    ui.label(w::text(t!("• Installed on this computer"), 13.0, hex(0xb9b9c1)));
                });
                resp
            } else {
                tip(resp, RectAlign::TOP, help)
            };
            if resp.clicked() {
                let kept = &mut self.steam.kept;
                let flag = match id {
                    "linux" => &mut kept.linux,
                    "recent" => &mut kept.recent,
                    _ => &mut kept.ready,
                };
                *flag = !*flag;
            }
        }
    }

    /// The types of which the library has something. Games are always there.
    fn kinds_there(&self, ctx: &Ctx) -> Vec<Kind> {
        let have: HashSet<u8> = crate::builtin::listed(ctx.state, ctx.local).map(|a| Kind::of(Some(a)) as u8).collect();
        Kind::ALL.into_iter().filter(|k| *k == Kind::Games || have.contains(&(*k as u8))).collect()
    }

    fn type_list(&mut self, ui: &Ui, ctx: &mut Ctx, resp: &Response, searching: bool) {
        let shadow = ui.visuals().popup_shadow;
        let popup = egui::Popup::from_toggle_button_response(resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        popup.frame(s::menu_frame(4).shadow(shadow)).gap(0.0).width(resp.rect.width()).show(|ui| {
            let width = resp.rect.width() - 8.0;
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if searching {
                let (rect, exit) = ui.allocate_exact_size(vec2(width, 25.0), Sense::click());
                exit.widget_info(|| WidgetInfo::labeled(Role::MenuItem, true, t!("Exit search")));
                let color = if exit.hovered() || exit.has_focus() { hex(0xd3d3d3) } else { GREY };
                s::line(ui.painter(), rect.left_center() + vec2(28.0, 0.0), Align::Min, t!("Exit search"), w::font(13.0), color);
                if exit.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.exit_search();
                    ui.close();
                }
                return;
            }
            let mut count = [0; Kind::ALL.len()];
            self.rows(ctx).iter().filter(|r| !self.hidden.contains(&r.id)).for_each(|r| count[r.kind as usize] += 1);
            for kind in self.kinds_there(ctx) {
                let on = self.steam.kept.kinds.contains(&kind);
                if option(ui, width, kind.label(), Some(count[kind as usize]), on).clicked() && !self.steam.kept.kinds.remove(&kind) {
                    self.steam.kept.kinds.insert(kind);
                }
            }
            let family = self.borrowed(ctx).is_some_and(|b| !b.is_empty());
            if self.hide_collections && !family {
                return;
            }
            let (rect, _) = ui.allocate_exact_size(vec2(width, 5.0), Sense::hover());
            ui.painter().rect_filled(rect.shrink2(vec2(4.0, 2.0)), 0, hex(0x696969));
            let free = !self.steam.kept.recent && self.steam.side.only.is_none();
            let choice = |ui: &mut Ui, label: &str, on: &mut bool| {
                let resp = ui.add_enabled_ui(free, |ui| option(ui, width, label, None, *on)).inner;
                if resp.on_disabled_hover_text(t!("You can't group games in this view")).clicked() {
                    *on = !*on;
                    ui.close();
                }
            };
            if !self.hide_collections {
                choice(ui, t!("Group by Collection"), &mut self.steam.kept.grouped);
            }
            if family {
                choice(ui, t!("Group by Library"), &mut self.steam.kept.family);
            }
        });
        if ctx.state.family.is_none() && (self.steam.kept.family || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(resp))) && ctx.state.online() {
            self.load_family(ctx);
        }
    }

    /// The search field, or the filters that are on, and the filter button. Returns its height.
    fn search_box(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, room: Rect) -> f32 {
        let line = Rect::from_min_size(room.min + vec2(6.0, 0.0), vec2(room.width() - 12.0, 32.0));
        let (field, knob) = line.split_left_right_at_x(line.right() - if self.steam.side.small { 0.0 } else { 32.0 });
        let id = Id::unique("steam-library-search");
        let (writing, filtering) = (!self.steam.side.search.is_empty(), !self.steam.filter.choices.is_empty());
        let mut height = line.height();
        // No dialog over the library.
        let alone = ui.memory(|m| m.top_modal_layer().is_none());
        if alone && !filtering && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::F)) {
            self.steam.filter.open = false;
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let end = egui::text::CCursor::new(self.steam.side.search.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
        }
        if filtering || self.steam.filter.open {
            if filtering {
                height = self.chips(ui, ctx, field.with_max_x(field.right() - 24.0), |_| true);
            } else {
                s::line(ui.painter(), field.left_center() + vec2(9.0, -1.0), Align::Min, t!("Search by type"), w::font(13.0), Color32::WHITE);
            }
            let exit = filter::cross(ui, pos2(field.right() - 14.5, field.center().y), id.with("exit"), t!("Exit search"), Color32::WHITE);
            let escape = alone && self.steam.filter.open && !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(Key::Escape));
            if exit.clicked() || escape {
                self.exit_search();
            }
        } else {
            ui.painter().rect_filled(line, 4, Color32::from_rgba_unmultiplied(0x21, 0x21, 0x24, 0x99));
            let focused = ui.memory(|m| m.has_focus(id));
            let hover = ui.rect_contains_pointer(field);
            if hover {
                ui.painter().rect_filled(field, 4, hex(0x1d2026));
            }
            if hover || focused {
                sunk(ui.painter(), field);
            }
            let c = field.min + vec2(14.5, 13.5);
            ui.painter().circle_stroke(c, 4.7, Stroke::new(1.7, IDLE));
            ui.painter().line_segment([c + vec2(4.0, 4.0), c + vec2(8.6, 8.6)], Stroke::new(1.7, IDLE));
            let hint = ui.ctx().animate_value_with_time(id.with("hint"), if focused { 0.5 } else if hover { 0.25 } else { 0.0 }, 0.21);
            let hint = (t!("Search by Name"), Color32::from_white_alpha((255.0 * hint) as u8));
            let text = Rect::from_min_max(field.min + vec2(32.0, 0.0), field.max - vec2(26.0, 0.0));
            let resp = filter::field(ui, text, id, &mut self.steam.side.search, hint, 13.0);
            let left = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            let empty = self.steam.side.search.is_empty();
            let cleared = (focused || !empty) && filter::cross(ui, pos2(field.right() - 14.5, field.center().y), id.with("clear"), t!("Clear"), hex(0xaaaaaa)).clicked();
            if left || cleared || writing && empty {
                self.exit_search();
            }
        }

        // Small Mode has no room for the panel of filters.
        if self.steam.side.small {
            return height;
        }
        // The knob: dead while a name is searched.
        let open = self.steam.filter.open;
        let resp = ui.interact(knob, id.with("knob"), if writing { Sense::hover() } else { Sense::click() });
        resp.widget_info(|| WidgetInfo::selected(Role::Button, !writing, open, t!("Library Filters")));
        let (fill, color) = match (writing, filtering, open || resp.hovered()) {
            (true, ..) => (hex(0x2d2f36), hex(0x424242)),
            (_, true, lit) => (filter::ON, if lit { Color32::WHITE } else { Color32::from_white_alpha(0xcc) }),
            (_, _, true) => (BUTTON_LIT, hex(0xd3d3d3)),
            _ => (Color32::TRANSPARENT, IDLE),
        };
        let round = if open { CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 } } else { CornerRadius::same(if filtering { 2 } else { 4 }) };
        ui.painter().rect_filled(knob, round, fill);
        for (y, half) in [(-6.0, 9.0), (-1.0, 6.5), (4.0, 4.5)] {
            let bar = Rect::from_min_max(knob.center() + vec2(-half, y), knob.center() + vec2(half, y + 2.0));
            ui.painter().rect_filled(bar, 0, color);
        }
        s::focus(ui, &resp, knob, round);
        let resp = if writing { resp } else { resp.on_hover_cursor(egui::CursorIcon::PointingHand) };
        if tip(resp, RectAlign::RIGHT, t!("More filters for your game list: genre, game features, etc.")).clicked() {
            self.steam.filter.open = true;
        }
        self.filter_panel(ui, t, ctx, knob);
        height
    }

    // ---------- the groups ----------

    /// Everything that can be listed, by name.
    pub(super) fn rows<'a>(&self, ctx: &Ctx<'a>) -> Vec<Row<'a>> {
        let mut rows = self.unsorted_rows(ctx);
        // The column and the page ask for them for every picture. Put in the
        // order of the last time first, nearly every name is in its place.
        let mut order = self.steam.side.order.borrow_mut();
        let place: HashMap<AppId, usize> = order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        rows.sort_by_cached_key(|r| place.get(&r.id).copied().unwrap_or(usize::MAX));
        let names = self.sort_names();
        rows.sort_by(|a, b| model::cmp_ignore_case(sort_name(&names, a.id, &a.name), sort_name(&names, b.id, &b.name)));
        *order = rows.iter().map(|r| r.id).collect();
        rows
    }

    pub(super) fn unsorted_rows<'a>(&self, ctx: &Ctx<'a>) -> Vec<Row<'a>> {
        let owned = super::super::entries(ctx.state, ctx.local).into_iter();
        let mut rows: Vec<Row> = owned.map(|e| Row { id: e.app_id, name: Cow::Borrowed(e.name), owned: e.owned, installed: e.installed, custom: None, kind: Kind::of(e.owned) }).collect();
        rows.extend(self.custom.iter().enumerate().map(|(i, g)| Row { id: g.id, name: Cow::Owned(g.name.clone()), owned: None, installed: None, custom: Some(i), kind: Kind::Games }));
        rows
    }

    /// Games that only other members of the Steam Family own.
    fn borrowed(&self, ctx: &Ctx) -> Option<HashSet<AppId>> {
        let family = home::family(ctx.state)?;
        Some(family.shared.iter().filter(|a| !a.owners.is_empty() && !a.owners.contains(&ctx.state.steam_id)).map(|a| a.app_id).collect())
    }

    /// The groups of the list in their order, also those that the filters empty.
    fn groups<'a>(&self, ctx: &Ctx, rows: &'a [Row<'a>], now: u64) -> Vec<Group<'a>> {
        let (kept, side) = (&self.steam.kept, &self.steam.side);
        let searching = self.searching();
        let rules = Rules::all(&side.search, &self.steam.filter.choices);
        let sieve = searching.then(|| Sieve::new(&rules, ctx.state, ctx.local));
        let kind_on = |kind| kept.kinds.is_empty() || kept.kinds.contains(&kind) || kind == Kind::Soundtracks && self.soundtracks_only;
        let listed = |row: &Row| match &sieve {
            Some(sieve) => sieve.passes(row),
            None => kind_on(row.kind) && (!kept.linux || row.runs_on_linux()) && (!kept.ready || row.here()),
        };
        // Tools are only counted where they can be listed.
        let tools = searching || kind_on(Kind::Tools);
        let group = |key: &str, label: &str, of: Of, members: Vec<usize>| {
            let mut group = Group { key: key.into(), label: label.into(), of, total: 0, rows: Vec::new() };
            for row in members.into_iter().map(|i| &rows[i]).filter(|r| self.hidden.contains(&r.id) == (of == Of::Hidden)) {
                group.total += usize::from(tools || row.kind != Kind::Tools || of == Of::Hidden);
                if listed(row) {
                    group.rows.push(row);
                }
            }
            group
        };
        let all = |member: &dyn Fn(&Row) -> bool| (0..rows.len()).filter(|i| member(&rows[*i])).collect::<Vec<usize>>();
        let hidden = || group(HIDDEN, t!("Hidden|steam"), Of::Hidden, all(&|_| true));
        if !searching && side.only.as_deref() == Some(HIDDEN) {
            return vec![hidden()];
        }

        let mut groups = Vec::new();
        if kept.recent {
            let times = library_activity_times(ctx);
            let time = |row: &Row| times.get(&row.id).copied().unwrap_or(0);
            let mut eras: BTreeMap<ActivityGroup, Vec<usize>> = BTreeMap::new();
            rows.iter().enumerate().for_each(|(i, r)| eras.entry(era(time(r), now)).or_default().push(i));
            for (era, members) in eras {
                let label = era_label(era, now);
                let mut group = group(&format!("activity:{label}"), &label, Of::Rest, members);
                group.rows.sort_by_key(|r| (Reverse(time(r)), Reverse(r.id)));
                groups.push(group);
            }
        } else if searching {
            for (key, kind) in [("type:games", Kind::Games), ("type:software", Kind::Software), ("type:music", Kind::Soundtracks), ("type:videos", Kind::Videos), ("type:tools", Kind::Tools)] {
                groups.push(group(key, kind.label(), Of::Rest, all(&|r| r.kind == kind)));
            }
        } else {
            let borrowed = kept.family.then(|| self.borrowed(ctx)).flatten().filter(|b| !b.is_empty());
            let lent = |r: &Row| borrowed.as_ref().is_some_and(|b| b.contains(&r.id));
            if kept.grouped && !self.hide_collections {
                // By number, because there can be thousands of games and a hundred collections.
                let at: HashMap<AppId, usize> = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
                let some = |ids: &BTreeSet<AppId>| {
                    let mut members: Vec<usize> = ids.iter().filter_map(|id| at.get(id).copied()).collect();
                    members.sort_unstable();
                    members
                };
                if !self.favorites.is_empty() {
                    groups.push(group(FAVORITES, t!("Favorites|steam"), Of::Favorites, some(&self.favorites)));
                }
                let mut order: Vec<usize> = (0..self.collections.len()).collect();
                order.sort_by(|a, b| model::cmp_ignore_case(&self.collections[*a].name, &self.collections[*b].name));
                for i in order {
                    let c = &self.collections[i];
                    groups.push(group(&collection_key(c), &c.name, Of::Collection(i), some(&c.games)));
                }
                if rows.iter().any(|r| r.kind == Kind::Soundtracks) {
                    groups.push(group("sys:soundtracks", t!("Soundtracks"), Of::Soundtracks, all(&|r| r.kind == Kind::Soundtracks)));
                }
                // While nothing is sorted into a group, all games are the one group there is.
                let label = if groups.is_empty() && borrowed.is_none() { t!("All") } else { t!("Uncategorized|steam") };
                let sorted: HashSet<AppId> = self.collections.iter().map(|c| &c.games).chain([&self.favorites]).flatten().copied().collect();
                groups.push(group(UNCATEGORIZED, label, Of::Rest, all(&|r| r.kind != Kind::Soundtracks && !lent(r) && !sorted.contains(&r.id))));
            } else {
                groups.push(group("sys:all", if borrowed.is_some() { t!("My games") } else { t!("All") }, Of::Rest, all(&|r| !lent(r))));
            }
            if borrowed.is_some() {
                groups.push(group("sys:family", t!("Steam Family|steam"), Of::Rest, all(&lent)));
            }
        }
        if searching {
            groups.push(hidden());
        } else if let Some(only) = &side.only {
            groups.retain(|g| g.key == *only);
        }
        groups
    }

    fn folded(&self, group: &Group) -> bool {
        if group.of == Of::Hidden && self.searching() { !self.steam.side.hidden_open } else { self.collapsed_groups.contains(&group.key) }
    }

    fn fold(&mut self, group: &Group, fold: bool) {
        if group.of == Of::Hidden && self.searching() {
            self.steam.side.hidden_open = !fold;
        } else if fold {
            self.collapsed_groups.insert(group.key.clone());
        } else {
            self.collapsed_groups.remove(&group.key);
        }
    }

    /// Opens the page of a group, if it has one.
    fn open_group(&mut self, of: Of) {
        match of {
            Of::Collection(i) if !self.hide_collections => {
                self.selected = None;
                self.custom_selected = None;
                self.collections_view = Some(CollectionsView::Detail(i));
            }
            Of::Soundtracks => {
                self.return_home();
                self.soundtracks_only = true;
            }
            Of::Hidden => {
                self.return_home();
                self.hidden_only = true;
                // The list stays as it is.
                self.steam.side.hidden_page = true;
            }
            _ => {}
        }
    }

    fn group_is_open(&self, of: Of) -> bool {
        match of {
            Of::Collection(i) => self.collections_view == Some(CollectionsView::Detail(i)),
            Of::Soundtracks => self.place().as_deref() == Some("soundtracks"),
            Of::Hidden => self.place().as_deref() == Some("hidden"),
            _ => false,
        }
    }

    fn open_row(&mut self, key: &str, row: &Row) {
        self.pick_none();
        self.steam.side.from = Some((key.to_owned(), Some(row.id)));
        self.steam.side.cursor = None;
        self.custom_selected = row.custom;
        self.selected = row.custom.is_none().then_some(row.id);
        self.collections_view = None;
        self.steam.side.followed = self.place();
    }

    /// The game whose page is open.
    fn open_game(&self) -> Option<AppId> {
        let custom = self.custom_selected.and_then(|i| self.custom.get(i)).map(|g| g.id);
        custom.or(self.selected).filter(|_| self.collections_view.is_none())
    }

    /// What a double click or Enter does: play, install, update, go on with a download.
    fn start_row(&mut self, ctx: &mut Ctx, row: &Row) {
        if row.custom.is_some() {
            self.menu_request = Some((row.id, MenuAct::Play));
            return;
        }
        match self.main_action(ctx, row.id) {
            MainAction::Install => self.menu_request = Some((row.id, MenuAct::Install)),
            MainAction::Play | MainAction::Update | MainAction::Busy { paused: true, .. } => self.run_main_action(ctx, row.id),
            _ => {}
        }
    }

    // ---------- several games ----------

    /// The games that were picked, each once.
    pub(super) fn picked(&self) -> Vec<AppId> {
        let mut seen = HashSet::new();
        self.steam.side.several.iter().filter_map(|s| s.1).filter(|id| seen.insert(*id)).collect()
    }

    fn pick_none(&mut self) {
        let side = &mut self.steam.side;
        side.several.clear();
        (side.anchor, side.range, side.range_end) = (None, None, None);
    }

    /// Lets go of the games that the list does not show any more, folded away,
    /// hidden or filtered out: what is done with all of them would reach games
    /// that nobody sees. Returns the lines that are picked.
    fn pick_listed(&mut self, groups: &[Group], lines: &[Line]) -> HashSet<usize> {
        let mut picked = HashSet::new();
        let side = &mut self.steam.side;
        if side.several.is_empty() && side.anchor.is_none() {
            return picked;
        }
        let games = lines.iter().enumerate().filter_map(|(i, l)| match *l {
            Line::Game(g, r) => Some(((groups[g].key.as_str(), Some(groups[g].rows[r].id)), i)),
            Line::Title(_) => None,
        });
        let games: HashMap<(&str, Option<AppId>), usize> = games.collect();
        let line = |spot: &Spot| games.get(&(spot.0.as_str(), spot.1)).copied();
        side.several.retain(|spot| line(spot).inspect(|i| _ = picked.insert(*i)).is_some());
        side.anchor.take_if(|spot| line(spot).is_none());
        side.range_end.take_if(|spot| line(spot).is_none());
        picked
    }

    /// The line of the game whose page is open: the first one that is picked goes with it.
    fn open_spot(&self) -> Option<Spot> {
        let open = self.open_game()?;
        self.steam.side.from.clone().filter(|f| f.1 == Some(open))
    }

    /// Ctrl and a click: one more game, or one less.
    fn pick_one(&mut self, spot: Spot) {
        let open = self.open_spot();
        let side = &mut self.steam.side;
        if let Some(i) = side.several.iter().position(|s| *s == spot) {
            side.several.remove(i);
        } else {
            if side.several.is_empty() && side.anchor.is_none() {
                side.several.extend(open.filter(|o| *o != spot));
            }
            side.several.push(spot.clone());
        }
        (side.anchor, side.range_end) = (Some(spot.clone()), Some(spot));
        self.leave_page_of_one();
    }

    /// Shift and a click: every game from the last one that was picked to `end`.
    /// `lines`: those that the list shows.
    fn pick_range(&mut self, end: Spot, lines: &[Spot]) {
        let from = self.steam.side.anchor.clone().or_else(|| self.open_spot());
        let at = |spot: &Spot| lines.iter().position(|l| l == spot);
        let ends = from.as_ref().and_then(at).zip(at(&end));
        let side = &mut self.steam.side;
        match ends {
            Some((a, b)) => {
                side.several = lines[a.min(b)..=a.max(b)].iter().filter(|l| l.1.is_some()).cloned().collect();
                side.anchor = from;
            }
            None => (side.several, side.anchor) = (vec![end.clone()], Some(end.clone())),
        }
        side.range_end = Some(end);
        self.leave_page_of_one();
    }

    /// Steam leaves the page of a game when another one is picked too, for the
    /// page of the collections: the games can be dragged there.
    fn leave_page_of_one(&mut self) {
        let Some(open) = self.open_game() else { return };
        if self.steam.side.several.iter().any(|s| s.1 != Some(open)) {
            (self.selected, self.custom_selected) = (None, None);
            self.collections_view = (!self.hide_collections).then_some(CollectionsView::Overview);
        }
    }

    /// The game that is dragged now goes without those that were picked.
    pub(super) fn drag_alone(&mut self) {
        self.steam.side.dragged.clear();
    }

    /// The games that are being dragged.
    pub(super) fn dragged(&self) -> Vec<AppId> {
        let Some((id, _)) = &self.dragging_game else { return Vec::new() };
        self.dropped(*id)
    }

    /// The games that were dropped with `id`.
    pub(super) fn dropped(&self, id: AppId) -> Vec<AppId> {
        let all = &self.steam.side.dragged;
        if all.contains(&id) { all.clone() } else { vec![id] }
    }

    /// Whether one of the games that are being dragged is not yet in the
    /// collection at `index`, or in the favorites.
    pub(super) fn takes_dragged(&self, index: Option<usize>) -> bool {
        let there = index.map_or(&self.favorites, |i| &self.collections[i].games);
        self.dragged().iter().any(|id| !there.contains(id))
    }

    /// Puts the games that were dropped with `id` into a collection, or into the favorites.
    pub(super) fn drop_into(&mut self, index: Option<usize>, id: AppId, ctx: &mut Ctx) {
        self.put_into(index, &self.dropped(id), ctx);
    }

    pub(super) fn put_into(&mut self, index: Option<usize>, games: &[AppId], ctx: &mut Ctx) {
        let Some(i) = index else { return self.favorites.extend(games) };
        let Some(c) = self.collections.get_mut(i) else { return };
        let new: Vec<AppId> = games.iter().copied().filter(|id| !c.games.contains(id)).collect();
        new.iter().for_each(|id| c.put(*id));
        if !new.is_empty() {
            ctx.toast(t!("Added to {name}", name = c.name));
        }
    }

    // ---------- the list ----------

    fn list(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, room: Rect) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let rows = self.rows(ctx);
        let mut groups = self.groups(ctx, &rows, now);
        if groups.is_empty() && self.steam.side.only.is_some() {
            // The one group is gone: a collection that was removed, a month in another order.
            self.steam.side.only = None;
            groups = self.groups(ctx, &rows, now);
        }
        let kept = &self.steam.kept;
        let view = View { searching: self.searching(), recent: kept.recent, grouped: kept.grouped, family: kept.family, ready: kept.ready, only: self.steam.side.only.clone() };
        let before = self.steam.side.view.replace(view.clone());
        // Steam starts at the top there, also when the open game is in the list.
        let top = before.as_ref().is_some_and(|b| view.searching && !b.searching || view.recent && !b.recent);
        let moved = before.is_some_and(|b| b != view);
        groups.retain(|g| !g.rows.is_empty());
        let groups = groups;
        if groups.is_empty() {
            self.pick_none();
            self.steam.side.offset = 0.0;
            if ctx.state.apps.is_some() || !ctx.local.games.is_empty() || self.searching() {
                self.nothing(ui, ctx, room);
            }
            return;
        }
        let (open, place) = (self.open_game(), self.place());
        let arrived = self.steam.side.followed != place;
        self.steam.side.followed = place;
        if moved || arrived && open.is_some() {
            self.pick_none();
        }
        if (arrived || moved) && !top && open.is_some() {
            // The group it was picked in, or the first one that has it.
            let from = self.steam.side.from.as_ref().filter(|f| f.1 == open).map(|f| f.0.clone());
            let has = |g: &&Group| g.rows.iter().any(|r| Some(r.id) == open);
            let known = groups.iter().filter(has).find(|g| from.as_ref() == Some(&g.key));
            if let Some(group) = known.or_else(|| groups.iter().find(has)).filter(|_| arrived || known.is_none()) {
                self.fold(group, false);
                self.steam.side.from = Some((group.key.clone(), open));
            }
        }
        let mut lines = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            lines.push(Line::Title(g));
            if !self.folded(group) {
                lines.extend((0..group.rows.len()).map(|r| Line::Game(g, r)));
            }
        }
        let picked = self.pick_listed(&groups, &lines);
        let spot = |line: Line| match line {
            Line::Title(g) => (groups[g].key.clone(), None),
            Line::Game(g, r) => (groups[g].key.clone(), Some(groups[g].rows[r].id)),
        };

        // The line that is lit: under the keys, or that of the open page.
        let id = Id::unique("steam-library-list");
        if arrived || !ui.memory(|m| m.has_focus(id)) {
            self.steam.side.cursor = None;
        }
        let from = self.steam.side.from.clone().filter(|f| f.1 == open);
        let lit = match &self.steam.side.cursor {
            Some((at, _)) => lines.iter().position(|l| spot(*l) == *at),
            None => {
                let game = |key: Option<&str>| lines.iter().position(|l| matches!(l, Line::Game(g, r) if Some(groups[*g].rows[*r].id) == open && key.is_none_or(|k| groups[*g].key == k)));
                let group = || lines.iter().position(|l| matches!(l, Line::Title(g) if self.group_is_open(groups[*g].of)));
                if open.is_some() { from.and_then(|f| game(Some(&f.0))).or_else(|| game(None)) } else { group() }
            }
        };
        if arrived || moved {
            match lit.filter(|_| !top) {
                Some(i) => self.reveal(i, room.height()),
                None if moved => self.steam.side.goal = Some(0.0),
                None => {}
            }
        }

        let list = ui.interact(room, id, Sense::focusable_noninteractive());
        list.widget_info(|| WidgetInfo::labeled(Role::List, true, t!("Games")));
        self.list_keys(ui, ctx, &list, room.height(), &groups, &lines, lit);
        // The arrows go on from the open page, unless the keys have a place already.
        let taken = self.steam.filter.open || egui::Popup::is_any_open(ui.ctx()) || ui.memory(|m| m.focused().is_some() || m.top_modal_layer().is_some());
        if (arrived || moved) && !taken {
            ui.memory_mut(|m| m.request_focus(id));
            self.steam.side.tabbed = false;
        }

        let mut area = ui.new_child(UiBuilder::new().id_salt("steam-list").max_rect(room));
        area.set_clip_rect(room.intersect(ui.clip_rect()));
        s::library_scroll_bar(&mut area);
        if !ui.rect_contains_pointer(ui.max_rect()) {
            area.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt("steam-list").auto_shrink(false);
        if let Some(goal) = self.steam.side.goal.take() {
            scroll = scroll.vertical_scroll_offset(goal);
        }
        let friends = players(ctx.state);
        let several = self.picked();
        let out = scroll.show_viewport(&mut area, |ui, view| {
            let origin = ui.max_rect().min;
            let width = ui.available_width();
            ui.allocate_space(vec2(width, LINE * lines.len() as f32));
            let place = |i: usize, height: f32| Rect::from_min_size(origin + vec2(0.0, LINE * i as f32), vec2(width, height));
            let first = (view.top() / LINE).max(0.0) as usize;
            let last = ((view.bottom() / LINE).ceil().max(0.0) as usize).min(lines.len());
            if let Some(i) = lit.filter(|i| (first..last).contains(i)) {
                let rect = place(i, if matches!(lines[i], Line::Title(_)) { LINE } else { LINE - 2.0 });
                for (blur, dark) in [(16, 0x44), (2, 0x55)] {
                    ui.painter().add(egui::Shadow { offset: [0, 0], blur, spread: 0, color: Color32::from_black_alpha(dark) }.as_shape(rect, 0));
                }
            }
            self.drop_targets(ui, ctx, &groups, &lines, &place);
            for i in first..last {
                match lines[i] {
                    Line::Title(g) => self.title_line(ui, ctx, &groups, g, place(i, LINE), lit == Some(i)),
                    Line::Game(g, r) => {
                        let picked = picked.contains(&i);
                        let several = if picked && several.len() > 1 { &several[..] } else { &[] };
                        self.game_line(ui, t, ctx, &groups[g], groups[g].rows[r], place(i, LINE - 2.0), lit == Some(i) || picked, several, &friends)
                    }
                }
            }
        });
        if let Some(end) = self.steam.side.range.take() {
            self.pick_range(end, &lines.iter().map(|l| spot(*l)).collect::<Vec<_>>());
            ui.ctx().request_repaint();
        }
        self.steam.side.offset = out.state.clamped_offset().y;
        if list.has_focus() && self.steam.side.tabbed {
            ui.painter().rect_stroke(room.shrink(1.0), 0, Stroke::new(2.0, Color32::from_white_alpha(200)), egui::StrokeKind::Inside);
        }
    }

    /// Scrolls the list so that line `i` shows: by as little as it takes when
    /// it is next to the edge, else to the middle.
    fn reveal(&mut self, i: usize, height: f32) {
        let (at, top) = (LINE * i as f32, self.steam.side.offset);
        let missing = if at < top { at - top } else { (at + LINE - top - height).max(0.0) };
        if missing != 0.0 {
            let goal = if missing.abs() <= LINE { top + missing } else { at - (height - LINE) / 2.0 };
            self.steam.side.goal = Some(goal.max(0.0));
        }
    }

    /// The keys of Steam's list: arrows and pages move, left and right fold a
    /// group, letters jump to a name, Enter starts. A line opens a quarter of
    /// a second after the last key is up.
    #[allow(clippy::too_many_arguments)]
    fn list_keys(&mut self, ui: &Ui, ctx: &mut Ctx, list: &Response, height: f32, groups: &[Group], lines: &[Line], lit: Option<usize>) {
        if list.gained_focus() {
            self.steam.side.tabbed = !ui.input(|i| i.pointer.any_down() || i.pointer.any_released());
        }
        let time = ui.input(|i| i.time);
        let line = |at: &Spot| lines.iter().position(|l| match *l {
            Line::Title(g) => at.1.is_none() && groups[g].key == at.0,
            Line::Game(g, r) => at.1 == Some(groups[g].rows[r].id) && groups[g].key == at.0,
        });
        if let Some((at, Some(due))) = self.steam.side.cursor.clone() {
            if ui.input(|i| !i.keys_down.is_empty()) {
                self.steam.side.cursor = Some((at, Some(time + 0.25)));
            } else if time < due {
                ui.ctx().request_repaint_after_secs((due - time) as f32);
            } else {
                self.steam.side.cursor = Some((at.clone(), None));
                match line(&at).map(|i| lines[i]) {
                    Some(Line::Title(g)) => self.open_group(groups[g].of),
                    Some(Line::Game(g, r)) => self.open_row(&groups[g].key, groups[g].rows[r]),
                    None => self.steam.side.cursor = None,
                }
            }
        }
        // The keys belong to a menu or a dialog as long as there is one.
        if !list.has_focus() || egui::Popup::is_any_open(ui.ctx()) || ui.memory(|m| m.top_modal_layer().is_some()) {
            return;
        }
        let arrows = egui::EventFilter { vertical_arrows: true, horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(list.id, arrows));
        let page = (height / LINE).ceil() as isize;
        let end = lines.len() as isize - 1;
        let now = lit.map_or(-1, |i| i as isize);
        for event in ui.input(|i| i.events.clone()) {
            // With Shift the arrows pick a range. Titles are passed over.
            if let egui::Event::Key { key: key @ (Key::ArrowUp | Key::ArrowDown), pressed: true, modifiers, .. } = event
                && modifiers.shift_only()
            {
                let side = &self.steam.side;
                let last = side.range_end.clone().or_else(|| side.anchor.clone()).or_else(|| self.open_spot());
                let last = last.and_then(|spot| line(&spot));
                let game = |i: &usize| matches!(lines[*i], Line::Game(..));
                let next = if key == Key::ArrowUp { (0..last.unwrap_or(lines.len())).rev().find(game) } else { (last.map_or(0, |i| i + 1)..lines.len()).find(game) };
                if let Some(i) = next
                    && let Line::Game(g, r) = lines[i]
                {
                    self.steam.side.range = Some((groups[g].key.clone(), Some(groups[g].rows[r].id)));
                    self.reveal(i, height);
                }
                continue;
            }
            let goal = match event {
                egui::Event::Key { key, pressed: true, modifiers, .. } if modifiers.is_none() => match key {
                    Key::ArrowUp => now - 1,
                    Key::ArrowDown => now + 1,
                    Key::PageUp => (now - page).max(0),
                    Key::PageDown => (now + page).min(end),
                    Key::Home => 0,
                    Key::End => end,
                    Key::ArrowLeft | Key::ArrowRight => {
                        if let Some(Line::Title(g)) = lit.map(|i| lines[i]) {
                            self.fold(&groups[g], key == Key::ArrowLeft);
                        }
                        continue;
                    }
                    Key::Enter => {
                        if let Some(Line::Game(g, r)) = lit.map(|i| lines[i]) {
                            self.start_row(ctx, groups[g].rows[r]);
                        }
                        continue;
                    }
                    _ => continue,
                },
                egui::Event::Text(text) => {
                    let (typed, last) = &mut self.steam.side.letters;
                    if *last + 1.0 < time {
                        typed.clear();
                    }
                    *last = time;
                    typed.push_str(&text.to_lowercase());
                    let typed = typed.clone();
                    let name = |l: Line| match l {
                        Line::Title(g) => &groups[g].label,
                        Line::Game(g, r) => &*groups[g].rows[r].name,
                    };
                    let n = lines.len();
                    let found = (0..n).map(|i| (now.max(0) as usize + i) % n).find(|i| name(lines[*i]).to_lowercase().starts_with(&typed));
                    found.map_or(-1, |i| i as isize)
                }
                _ => continue,
            };
            if (0..=end).contains(&goal) {
                let at = match lines[goal as usize] {
                    Line::Title(g) => (groups[g].key.clone(), None),
                    Line::Game(g, r) => (groups[g].key.clone(), Some(groups[g].rows[r].id)),
                };
                self.steam.side.tabbed = false;
                self.steam.side.cursor = Some((at, Some(time + 0.25)));
                self.reveal(goal as usize, height);
                ui.ctx().request_repaint();
            }
        }
    }

    /// Nothing to list: a search leads to the store, the filters to the games.
    fn nothing(&mut self, ui: &mut Ui, ctx: &mut Ctx, room: Rect) {
        let (searching, single) = (self.searching(), self.steam.side.only.is_some());
        let text = if searching { t!("Is your game not in this list?") } else { t!("Nothing matches this view filter.") };
        let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-nothing").max_rect(room.shrink(8.0)).layout(Layout::top_down(Align::Center)));
        inner.spacing_mut().item_spacing = Vec2::ZERO;
        inner.add_space(12.0);
        inner.label(w::text(text, 13.0, s::TEXT));
        let games = self.steam.kept.kinds.is_empty() || self.steam.kept.kinds.contains(&Kind::Games);
        if !searching && (games || single) {
            return;
        }
        let label = if searching { t!("Search the Steam store") } else { t!("Show games") };
        let link = |color| egui::RichText::new(label).font(egui::FontId::new(13.0, ui::theme::bold())).color(color).underline();
        let id = inner.next_auto_id();
        let hover = inner.ctx().read_response(id).is_some_and(|r| r.hovered());
        let resp = inner.add(egui::Label::new(link(if hover { Color32::WHITE } else { s::TEXT })).sense(Sense::click()));
        s::focus(&inner, &resp, resp.rect, 2);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if searching {
                ctx.navigate("store", Some(format!("search:{}", self.steam.side.search.trim())));
            } else {
                self.steam.kept.kinds.insert(Kind::Games);
            }
        }
    }

    fn title_line(&mut self, ui: &mut Ui, ctx: &Ctx, groups: &[Group], g: usize, rect: Rect, open: bool) {
        let group = &groups[g];
        let id = ui.scope_id().with(("steam-group", &group.key));
        let resp = ui.interact(rect, id, Sense::CLICK);
        let folded = self.folded(group);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, !folded, &group.label));
        let menu = resp.context_menu_opened();
        let hover = resp.hovered();
        let target = self.takes(group) && ui.rect_contains_pointer(self.steam_block(groups, g, rect));
        let p = &ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if open || hover && !menu {
            p.rect_filled(rect, 0, OPEN);
        } else {
            if menu {
                p.rect_filled(rect, 0, MENU_FILL);
            }
            let (solid, fading) = rect.split_left_right_at_fraction(0.4);
            p.rect_filled(solid, 0, hex(0x292f3b));
            w::gradient(p, fading, hex(0x292f3b), Color32::TRANSPARENT, true);
            if menu {
                p.rect_stroke(rect.with_max_x(rect.right() + 1.0), 0, Stroke::new(1.0, MENU_EDGE), egui::StrokeKind::Inside);
            }
        }
        if target {
            p.rect_filled(rect, 0, Color32::from_rgba_unmultiplied(0x1e, 0x90, 0xff, 0x4d));
        }

        let sign = rect.with_max_x(rect.left() + 22.0);
        let at = resp.hover_pos().is_some_and(|at| sign.contains(at));
        let c = pos2(rect.left() + 13.0, rect.top() + 13.0);
        let color = if at { Color32::WHITE } else { Color32::from_rgba_unmultiplied(0xca, 0xe4, 0xfb, 0x80) };
        p.rect_filled(Rect::from_center_size(c, vec2(10.0, 2.0)), 0, color);
        let up = ui.ctx().animate_bool_with_time(id.with("sign"), folded, 0.21);
        if up > 0.0 {
            let half = 5.0 * up;
            p.rect_filled(Rect::from_min_max(c - vec2(1.0, half), c - vec2(-1.0, 1.0)), 0, color);
            p.rect_filled(Rect::from_min_max(c + vec2(-1.0, 1.0), c + vec2(1.0, half)), 0, color);
        }

        let dynamic = matches!(group.of, Of::Collection(i) if self.collections[i].dynamic.is_some());
        let count = if group.rows.len() == group.total { format!("({})", group.total) } else { format!("({}/{})", group.rows.len(), group.total) };
        let count = p.layout_no_wrap(count, w::font(12.0), Color32::PLACEHOLDER);
        let format = egui::TextFormat { extra_letter_spacing: 1.0, ..egui::TextFormat::simple(w::font(12.0), Color32::PLACEHOLDER) };
        let mut job = egui::text::LayoutJob::single_section(group.label.to_uppercase(), format);
        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 23.0 - 7.0 - count.size().x - 13.0 - if dynamic { 20.0 } else { 0.0 }).max(20.0));
        let title = p.layout_job(job);
        let y = rect.top() + 12.0;
        let color = if open || menu || hover && !at { Color32::WHITE } else { TITLE };
        let title = s::galley(p, pos2(rect.left() + 23.0, y + 1.0), Align::Min, title, color);
        let count = s::galley(p, pos2(title.right() + 6.0, y), Align::Min, count, Color32::from_white_alpha(0x33));
        if dynamic {
            let mark = Rect::from_center_size(pos2(count.right() + 10.0, rect.center().y), Vec2::splat(16.0));
            glyphs::paint(ui, mark, glyphs::DYNAMIC, hex(0xa2a2a3));
            tip(ui.interact(mark, id.with("dynamic"), Sense::hover()), RectAlign::BOTTOM, t!("Dynamic Collection"));
        }
        if group.rows.len() < group.total {
            let filters = self.filters_on(ctx);
            ui.interact(count, id.with("count"), Sense::hover()).on_hover_ui(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(w::text(t!("Your view filter hides {n}", n = group.total - group.rows.len()), 13.0, hex(0xe0e1e6)));
                for filter in filters {
                    ui.label(w::text(filter, 13.0, hex(0xb9b9c1)));
                }
            });
        }

        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let paged = matches!(group.of, Of::Collection(_) | Of::Soundtracks | Of::Hidden);
        if resp.clicked() {
            ui.memory_mut(|m| m.request_focus(Id::unique("steam-library-list")));
            self.steam.side.cursor = None;
            if !ui.input(|i| i.modifiers.command || i.modifiers.shift) {
                self.pick_none();
            }
            // Without a page to open, the whole title folds the group.
            if at || !paged {
                // The second click of a double click would undo the first.
                if at || !resp.double_clicked() {
                    self.fold(group, !folded);
                }
            } else {
                self.open_group(group.of);
                if resp.double_clicked() {
                    self.fold(group, !folded);
                }
            }
        }
        self.group_menu(&resp, groups, g);
    }

    /// The names of the filters that shorten the list, one line per kind of filter.
    fn filters_on(&self, ctx: &Ctx) -> Vec<String> {
        let mut on = Vec::new();
        if self.searching() {
            let text = self.steam.side.search.trim();
            if !text.is_empty() {
                on.push(t!("Contains “{text}”", text = text));
            }
            on.extend(self.steam.filter.choices.iter().map(|c| self.choice_name(*c, ctx.state)));
            return on;
        }
        let kept = &self.steam.kept;
        if !kept.kinds.is_empty() && kept.kinds.len() < Kind::ALL.len() {
            on.push(kept.kinds.iter().map(|k| k.label()).collect::<Vec<_>>().join(", "));
        }
        let flags = [(kept.linux, t!("Runs on Linux")), (kept.ready, t!("Ready to play|steam"))];
        let flags: Vec<&str> = flags.into_iter().filter(|f| f.0).map(|f| f.1).collect();
        if !flags.is_empty() {
            on.push(flags.join(", "));
        }
        on
    }

    /// The menu of a group title.
    fn group_menu(&mut self, resp: &Response, groups: &[Group], g: usize) {
        let group = &groups[g];
        let searching = self.searching();
        let single = self.steam.side.only.is_some() && !searching;
        resp.context_menu(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let item = |ui: &mut Ui, label: &str| {
                let clicked = s::menu_item(ui, label).clicked();
                if clicked {
                    ui.close();
                }
                clicked
            };
            let view = match group.key.as_str() {
                _ if single => t!("Show all collections"),
                FAVORITES => t!("View only Favorites"),
                UNCATEGORIZED => t!("View only Uncategorized"),
                _ => t!("View only this collection"),
            };
            if ui.add_enabled_ui(!searching, |ui| item(ui, view)).inner {
                self.steam.side.only = (!single).then(|| group.key.clone());
                if !single {
                    self.fold(group, false);
                    self.open_group(group.of);
                }
            }
            if let Of::Collection(i) = group.of
                && self.collections[i].dynamic.is_some()
                && item(ui, t!("Edit collection filters"))
            {
                self.open_group(group.of);
                self.steam.collections.editing = true;
            }
            if let Of::Collection(i) = group.of
                && item(ui, t!("Rename collection|steam"))
            {
                self.naming = Some(Naming { index: Some(i), name: self.collections[i].name.clone(), ..Default::default() });
            }
            let folded = self.folded(group);
            if item(ui, if folded { t!("Expand") } else { t!("Collapse") }) {
                self.fold(group, !folded);
            }
            if matches!(group.of, Of::Collection(_)) && item(ui, t!("Remove collection")) {
                self.steam.side.removing = Some(group.key.clone());
            }
            if groups.len() > 1 {
                let words = if searching {
                    [(t!("Expand all|steam"), false), (t!("Collapse all|steam"), true)]
                } else {
                    [(t!("Expand all collections"), false), (t!("Collapse all collections"), true)]
                };
                for (label, fold) in words {
                    if item(ui, label) {
                        groups.iter().for_each(|g| self.fold(g, fold));
                    }
                }
            }
        });
    }

    /// The row of a game. `several`: all games that are picked, when it is one of them.
    #[allow(clippy::too_many_arguments)]
    fn game_line(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, group: &Group, row: &Row, rect: Rect, open: bool, several: &[AppId], friends: &HashMap<AppId, Vec<&model::Persona>>) {
        let id = ui.scope_id().with(("steam-row", &group.key, row.id));
        // The list has the keyboard, not each row.
        let resp = ui.interact(rect, id, Sense::CLICK | Sense::DRAG);
        let standing = self.standing(ctx, row);
        resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, open, format!("{} {}", row.name, if standing.about.is_empty() { &standing.word } else { &standing.about }).trim_end()));
        let playing = friends.get(&row.id);
        let menu = resp.context_menu_opened();
        let hover = resp.hovered() && self.dragging_game.is_none();
        let fill = match (menu, open, hover) {
            (true, _, true) | (_, true, true) => OPEN_LIT,
            (true, ..) => MENU_FILL,
            (_, true, _) => OPEN,
            (_, _, true) => LIT,
            _ => Color32::TRANSPARENT,
        };
        let dragged = self.dragged().contains(&row.id);
        let opacity = ui.opacity();
        ui.set_opacity(if dragged { 0.5 * opacity } else { opacity });
        let needs = self.paint_row(ui, row, rect, fill, open, hover, &standing, playing.is_some());
        ui.set_opacity(opacity);
        if menu {
            ui.painter().rect_stroke(rect, 0, Stroke::new(1.0, MENU_EDGE), egui::StrokeKind::Inside);
        } else if hover && needs > rect.width() {
            // The whole row over its neighbors and the page.
            let over = egui::Area::new(id.with("whole")).order(egui::Order::Foreground).interactable(false).constrain(false).fixed_pos(rect.min);
            over.show(ui.ctx(), |ui| {
                let (whole, _) = ui.allocate_exact_size(vec2(needs, rect.height()), Sense::hover());
                ui.painter().rect_filled(whole, 3, LIT);
                self.paint_row(ui, row, whole, fill, open, true, &standing, playing.is_some());
            });
        }

        let mark = Rect::from_min_size(rect.min + vec2(5.0, 2.0), Vec2::splat(16.0));
        if let Some(playing) = playing {
            ui.interact(mark, id.with("mark"), Sense::hover()).on_hover_ui(|ui| {
                for p in playing {
                    ui.horizontal(|ui| {
                        s::avatar(ui, &art::avatar(p.avatar_hash.as_deref()), 24.0, Some(hex(0xa1f410)));
                        let name = p.nickname.as_deref().filter(|n| !n.is_empty()).unwrap_or(&p.name);
                        ui.label(w::text(name, 13.0, hex(0xe0e1e6)));
                    });
                }
            });
        } else if row.kind == Kind::Tools && !standing.alert {
            ui.interact(mark, id.with("mark"), Sense::hover()).on_hover_text(t!("Tools are free applications that go with a game on Steam. This one is in the list because “Tools” is ticked in the menu above."));
        }

        let spot = (group.key.clone(), Some(row.id));
        match row.custom {
            _ if !several.is_empty() => self.steam_several_menu(ctx, &resp, several),
            Some(i) => {
                if let Some(act) = super::super::custom_menu(t, ctx, &resp, &self.custom[i]) {
                    self.menu_request = Some((row.id, act));
                }
            }
            None => self.game_menu(t, ctx, &resp, row.id, row.installed.is_some(), ctx.state.playing == Some(row.id)),
        }
        // Not a non-Steam game: collections go to Steam, which does not know its number.
        if row.custom.is_none() && resp.drag_started_by(egui::PointerButton::Primary) {
            self.dragging_game = Some((row.id, row.name.to_string()));
            self.steam.side.dragged = several.iter().copied().filter(|id| self.custom_index(*id).is_none()).collect();
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            ui.memory_mut(|m| m.request_focus(Id::unique("steam-library-list")));
            let keys = ui.input(|i| i.modifiers);
            if keys.shift {
                self.steam.side.range = Some(spot);
            } else if keys.command {
                self.pick_one(spot);
            } else {
                self.open_row(&group.key, row);
                if resp.double_clicked() {
                    self.start_row(ctx, row);
                }
            }
        }
    }

    /// Paints a game in `rect` and returns the width it would need.
    #[allow(clippy::too_many_arguments)]
    fn paint_row(&self, ui: &Ui, row: &Row, rect: Rect, fill: Color32, open: bool, hover: bool, standing: &Standing, friends: bool) -> f32 {
        let p = &ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect_filled(rect, 0, fill);
        if standing.alert {
            glyphs::paint(ui, Rect::from_min_size(rect.min + vec2(5.0, 4.0), Vec2::splat(16.0)), glyphs::ALERT, hex(0xd75a5a));
        } else if friends {
            glyphs::paint(ui, Rect::from_center_size(rect.min + vec2(12.5, 11.5), Vec2::splat(11.0)), glyphs::PLAYER, Color32::from_rgba_unmultiplied(0xa1, 0xf4, 0x10, 0xb3));
        } else if row.kind == Kind::Tools {
            glyphs::paint(ui, Rect::from_min_size(rect.min + vec2(5.0, 4.0), Vec2::splat(16.0)), glyphs::TOOL, GREY);
        }

        let icon = Rect::from_min_size(rect.min + vec2(25.0, 2.0), Vec2::splat(20.0));
        let round = CornerRadius::same(if standing.ring.is_some() { 10 } else { 2 });
        let url = match row.custom {
            Some(_) => props::custom_art(row.id, "icon"),
            None => row.owned.and_then(|o| o.icon.as_deref()).map(|h| art::icon(row.id, h)),
        };
        // The big header only when the game has no icon at all.
        let header = row.custom.is_none().then(|| art::header(row.id));
        let urls: Vec<&str> = url.as_deref().into_iter().chain(header.as_deref()).collect();
        if !w::paint_cover_first(ui, icon, &urls, round) {
            p.rect_filled(icon, round, hex(0x2f3239));
        }
        if let Some(done) = standing.ring {
            p.circle_filled(icon.center(), 10.0, Color32::from_black_alpha(153));
            if done > 0.0 {
                p.add(egui::Shape::line(arc(icon.center(), 8.8, -FRAC_PI_2, TAU * done.min(1.0)), Stroke::new(2.4, BUSY_WORD)));
            }
        }

        let color = match (standing.tint, open, hover) {
            (Tint::Absent, true, _) => hex(0xc3c9d8),
            (Tint::Absent, _, true) => hex(0xc8d0dc),
            (Tint::Absent, ..) => hex(0xa3aab9),
            (Tint::Here, true, _) => Color32::WHITE,
            (Tint::Here, ..) => hex(0xf1f7ff),
            (Tint::Busy, true, _) => BUSY_WORD,
            (Tint::Busy, ..) => BUSY,
            (Tint::Running, ..) => hex(0xadff2f),
        };
        let font = if standing.tint == Tint::Busy { s::font_light(13.0) } else { w::font(13.0) };
        let mut name = row.name.to_string();
        if let Some((_, _, branch)) = self.builds.get(&row.id).filter(|b| row.installed.is_some() && !b.2.is_empty() && b.2 != "public") {
            name = format!("{name} [{branch}]");
        }
        let left = rect.left() + 50.0;
        let y = rect.center().y;
        let mut job = egui::text::LayoutJob::simple_singleline(name, font.clone(), Color32::PLACEHOLDER);
        if standing.word.is_empty() {
            let text = p.layout_job(job);
            let needs = text.size().x + 50.0 + 5.0;
            s::galley(p, pos2(left, y), Align::Min, text, color);
            return needs.ceil();
        }
        // The word stays whole, the name gives way.
        let word = p.layout_no_wrap(standing.word.clone(), font.clone(), Color32::PLACEHOLDER);
        let dash = p.layout_no_wrap("-".to_owned(), font, Color32::PLACEHOLDER);
        let after = 4.0 + dash.size().x + 4.0 + word.size().x;
        let natural = p.layout_job(job.clone()).size().x;
        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - 5.0 - left - after).clamp(0.0, natural.ceil()).max(12.0));
        let name = s::galley(p, pos2(left, y), Align::Min, p.layout_job(job), color);
        let dash = s::galley(p, pos2(name.right() + 4.0, y), Align::Min, dash, GREY);
        s::galley(p, pos2(dash.right() + 4.0, y), Align::Min, word, if standing.tint == Tint::Running { hex(0x81c221) } else { BUSY_WORD });
        (50.0 + natural + after + 5.0).ceil()
    }

    /// What the row of a game says about it.
    fn standing(&mut self, ctx: &Ctx, row: &Row) -> Standing {
        let (id, here) = (row.id, row.here());
        let rest = if here { Tint::Here } else { Tint::Absent };
        let says = |word: &str, tint: Tint, ring: Option<f32>| Standing { word: word.to_owned(), tint, ring, ..Default::default() };
        let percent = |part: f32, speed: u64| {
            let mut word = t!("{n}%", n = (part * 100.0) as u32);
            if speed > 0 {
                // shortcut: always bytes, the setting for bits is private to the downloads page.
                word += &format!(" ({}/s)", ui::bytes(speed));
            }
            says(&word, Tint::Busy, Some(part))
        };
        if ctx.state.playing == Some(id) {
            return says(t!("Running|steam"), Tint::Running, None);
        }
        if ctx.state.launching == Some(id) {
            return says(t!("Launching"), rest, None);
        }
        if self.uninstalling.contains_key(&id) {
            return says(t!("Uninstalling"), rest, Some(0.0));
        }
        if let Some(d) = ctx.state.downloads.get(&id).filter(|d| d.phase != model::DownloadPhase::Done) {
            let ring = Some(d.fraction());
            return match d.phase {
                model::DownloadPhase::Failed => says(if here { t!("Update Failed") } else { t!("Download Failed") }, Tint::Busy, None),
                _ if d.paused => says(if here { t!("Update Paused") } else { t!("Download Paused") }, Tint::Busy, ring),
                model::DownloadPhase::Verifying => says(t!("Validating"), rest, ring),
                _ => percent(d.fraction(), d.speed),
            };
        }
        if ctx.state.download_queue.contains(&id) {
            return says(if here { t!("Update Queued") } else { t!("Download Queued") }, Tint::Busy, Some(0.0));
        }
        let Some(game) = row.installed else {
            let Some((pc, app)) = self.steam_elsewhere(ctx.state, id).filter(|_| row.custom.is_none()) else { return says("", rest, None) };
            let of = |update: &'static str, download: &'static str| if app.installed { update } else { download };
            let there = match app.doing() {
                Doing::Running => says(t!("Running|steam"), Tint::Running, None),
                Doing::Loading => percent(app.part(), app.speed),
                Doing::Paused => says(of(t!("Update Paused"), t!("Download Paused")), Tint::Busy, Some(app.part())),
                Doing::Waiting if app.queue == -1 && app.installed => says(t!("Update Required"), Tint::Busy, Some(0.0)),
                Doing::Waiting => says(of(t!("Update Queued"), t!("Download Queued")), Tint::Busy, Some(0.0)),
                Doing::Leaving => says(t!("Uninstalling"), Tint::Here, Some(0.0)),
                Doing::Here | Doing::Absent | Doing::Unavailable => says("", Tint::Here, None),
            };
            return Standing { about: super::game::pc_status(app, &pc.name), ..there };
        };
        if self.needs_update(ctx, game) {
            return says(t!("Update Required"), Tint::Busy, Some(0.0));
        }
        if ctx.state.cloud_syncing.contains(&id) {
            return says(t!("Synchronizing with Steam Cloud"), Tint::Busy, Some(0.0));
        }
        if let Some(report) = ctx.state.cloud.get(&id) {
            if !report.errors.is_empty() || !report.conflicts.is_empty() {
                return Standing { alert: true, ..says(t!("Steam Cloud Error"), Tint::Busy, None) };
            }
            if !report.elsewhere.is_empty() {
                return Standing { alert: true, ..says(t!("Steam Cloud Out of Date"), Tint::Busy, None) };
            }
        }
        says("", rest, None)
    }

    // ---------- moving a game into a collection ----------

    /// Whether the game that is being dragged can go into this group.
    fn takes(&self, group: &Group) -> bool {
        match group.of {
            Of::Favorites => self.takes_dragged(None),
            Of::Collection(i) => self.takes_dragged(Some(i)),
            _ => false,
        }
    }

    /// The title of a group and the games under it, when `title` is where the title is.
    fn steam_block(&self, groups: &[Group], g: usize, title: Rect) -> Rect {
        let rows = if self.folded(&groups[g]) { 0 } else { groups[g].rows.len() };
        title.with_max_y(title.bottom() + LINE * rows as f32)
    }

    /// Marks the groups that take the dragged game, and drops it into the one under the pointer.
    fn drop_targets(&mut self, ui: &Ui, ctx: &mut Ctx, groups: &[Group], lines: &[Line], place: &dyn Fn(usize, f32) -> Rect) {
        for (i, line) in lines.iter().enumerate() {
            let Line::Title(g) = *line else { continue };
            if !self.takes(&groups[g]) {
                continue;
            }
            let block = self.steam_block(groups, g, place(i, LINE));
            let (hover, dropped) = self.check_drop_on_rect(ui, block.intersect(ui.clip_rect()));
            self.steam.side.on_target |= hover;
            if hover {
                ui.painter().rect_filled(block.with_min_y(block.top() + LINE), 0, hex(0x003b75));
                ui.painter().rect_stroke(block, 8, Stroke::new(1.0, filter::ON), egui::StrokeKind::Inside);
            } else {
                let r = block.shrink(0.5);
                let mut path = Vec::new();
                for (corner, from) in [(r.right_top() + vec2(-8.0, 8.0), -FRAC_PI_2), (r.right_bottom() - vec2(8.0, 8.0), 0.0), (r.left_bottom() + vec2(8.0, -8.0), FRAC_PI_2), (r.left_top() + vec2(8.0, 8.0), 2.0 * FRAC_PI_2)] {
                    path.extend(arc(corner, 8.0, from, FRAC_PI_2));
                }
                path.push(path[0]);
                ui.painter().extend(egui::Shape::dashed_line(&path, Stroke::new(1.0, filter::ON), 3.0, 3.0));
            }
            if let Some(id) = dropped {
                match groups[g].of {
                    Of::Favorites => self.drop_into(None, id, ctx),
                    Of::Collection(index) => self.drop_into(Some(index), id, ctx),
                    _ => {}
                }
            }
        }
    }

    /// The cover of the dragged game under the pointer, smaller over a group that takes it.
    pub(crate) fn steam_drag_preview(&self, ui: &Ui, id: AppId, at: Pos2) {
        let k = ui.ctx().animate_bool_with_time(Id::unique("steam-drag-small"), self.steam.side.on_target, 0.16);
        // Up to twelve games in a fan, the first one in front.
        let games: Vec<AppId> = self.dropped(id).into_iter().take(12).collect();
        let beside = games.len() as f32 - 1.0;
        let rect = Rect::from_min_size(at - vec2(40.0 + 11.0 * beside, 40.0), vec2(80.0 + 22.0 * beside, 120.0));
        let small = 1.0 - 0.2 * k;
        let rect = Rect::from_center_size(rect.center(), rect.size() * small);
        let area = egui::Area::new(Id::unique("steam-drag")).order(egui::Order::Tooltip).interactable(false).constrain(false).fixed_pos(rect.min);
        area.show(ui.ctx(), |ui| {
            let (rect, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
            for (i, id) in games.iter().enumerate().rev() {
                let i = i as f32;
                let cover = Rect::from_min_size(rect.min + vec2(22.0 * i, -6.0 * (beside - i)) * small, vec2(80.0, 120.0) * small);
                let ui = &mut ui.new_child(UiBuilder::new().max_rect(cover));
                ui.set_clip_rect(ui.ctx().content_rect());
                ui.painter().add(egui::Shadow { offset: [1, 2], blur: 9, spread: 1, color: Color32::BLACK }.as_shape(cover, 0));
                if !w::paint_capsule_first(ui, cover, &[&art::capsule(*id), &art::header(*id)], CornerRadius::ZERO) {
                    ui.painter().rect_filled(cover, 0, hex(0x2f3239));
                }
            }
        });
    }

    /// The card at the corner of the page while a game is dragged: held over
    /// it for a moment, the game takes the page of all collections to the front.
    fn all_collections_card(&mut self, ui: &Ui, page: Rect) {
        let id = Id::unique("steam-all-collections");
        let wanted = self.dragging_game.is_some() && !self.hide_collections && self.collections_view != Some(CollectionsView::Overview);
        let k = ui.ctx().animate_bool_with_time(id, wanted, 0.21);
        if k == 0.0 {
            return;
        }
        let rect = Rect::from_min_size(page.min + vec2(0.0, 3.0), vec2(166.0, 80.0));
        let time = ui.input(|i| i.time);
        let over = wanted && ui.ctx().pointer_latest_pos().is_some_and(|at| rect.contains(at));
        self.steam.side.held = over.then(|| self.steam.side.held.unwrap_or(time));
        let held = self.steam.side.held.map_or(0.0, |since| ((time - since) / 0.6) as f32);
        let area = egui::Area::new(id).order(egui::Order::Foreground).interactable(false).fixed_pos(rect.min);
        let shown = area.show(ui.ctx(), |ui| {
            ui.set_opacity(k);
            let (rect, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
            let shadow = egui::Shadow { offset: [0, 0], blur: 13, spread: 1, color: Color32::from_black_alpha(0xa1) };
            ui.painter().add(shadow.as_shape(rect, 0));
            ui.painter().rect_filled(rect, 0, Color32::from_rgba_unmultiplied(0x2c, 0x37, 0x4a, 0xf2));
            if held > 0.0 {
                ui.painter().add(egui::Shape::line(arc(rect.center(), 34.0, -FRAC_PI_2, TAU * held.min(1.0)), Stroke::new(1.0, BUSY_WORD)));
                ui.ctx().request_repaint();
            } else {
                let mut job = egui::text::LayoutJob::simple(t!("BRING a game HERE and WAIT to see all collections").to_owned(), w::font(13.0), Color32::WHITE, rect.width() - 16.0);
                job.halign = Align::Center;
                let text = ui.painter().layout_job(job);
                ui.painter().galley(pos2(rect.center().x, rect.center().y - text.size().y / 2.0), text, Color32::WHITE);
            }
        });
        let from = egui::emath::TSTransform::from_scaling(0.3 + 0.7 * k);
        let to = egui::emath::TSTransform::from_translation(rect.min.to_vec2() * 0.7 * (1.0 - k)) * from;
        ui.ctx().set_transform_layer(shown.response.layer_id, to);
        if held >= 1.0 {
            self.steam.side.held = None;
            self.toggle_collections_overview();
        }
    }

    // ---------- questions ----------

    fn remove_collection_dialog(&mut self, ui: &Ui, t: &Theme) {
        let Some(key) = &self.steam.side.removing else { return };
        let Some(index) = self.collections.iter().position(|c| collection_key(c) == *key) else {
            self.steam.side.removing = None;
            return;
        };
        let collection = &self.collections[index];
        let modal = w::modal(ui.ctx(), Id::unique("steam-remove-collection")).show(ui.ctx(), |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.horizontal_top(|ui| {
                let (room, _) = ui.allocate_exact_size(vec2(212.0, 192.0), Sense::hover());
                let tile = Rect::from_min_size(room.min + vec2(0.0, 6.0), Vec2::splat(180.0));
                let games: Vec<AppId> = collection.games.iter().copied().take(4).collect();
                super::super::paint_collection_collage(ui, t, tile, &games, CornerRadius::same(5));
                let c = tile.center() - vec2(0.0, 24.0);
                for (width, color) in [(7.5, Color32::BLACK), (2.0, hex(0xff0000))] {
                    for d in [vec2(21.0, 21.0), vec2(21.0, -21.0)] {
                        ui.painter().line_segment([c - d, c + d], Stroke::new(width, color));
                        for end in [c - d, c + d] {
                            ui.painter().circle_filled(end, width / 2.0, color);
                        }
                    }
                }
                ui.vertical(|ui| {
                    ui.set_width(388.0);
                    s::dialog_title(ui, t!("Remove collection"), true);
                    let text = t!("Remove the collection “{name}”? This can't be undone.", name = "\0");
                    let (before, after) = text.split_once('\0').unwrap_or((&text, ""));
                    let soft = hex(0xacb2b8);
                    let mut job = egui::text::LayoutJob::default();
                    job.wrap.max_width = ui.available_width();
                    for (part, color) in [(before, soft), (&collection.name.to_uppercase(), Color32::WHITE), (after, soft)] {
                        job.append(part, 0.0, egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(s::font_light(16.0), color) });
                    }
                    ui.label(job);
                    // The buttons end where the picture does, or lower under a long name.
                    ui.add_space((room.bottom() - 48.0 - ui.cursor().top()).max(0.0));
                    s::dialog_buttons(ui, &[(t!("Remove|steam"), s::Look::Red, true), (t!("Cancel"), s::Look::Grey, true)])
                }).inner
            }).inner
        });
        if modal.inner == Some(0) {
            self.delete_collection(index);
        }
        if modal.inner.is_some() || modal.should_close() {
            self.steam.side.removing = None;
        }
    }

    /// Shown the first time that tools are listed.
    fn tools_dialog(&mut self, ui: &Ui) {
        if self.steam.kept.tools_explained || !self.steam.kept.kinds.contains(&Kind::Tools) || egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let modal = w::modal(ui.ctx(), Id::unique("steam-tools")).show(ui.ctx(), |ui| {
            ui.set_width(500.0);
            s::dialog_title(ui, t!("What are Tools?"), false);
            s::dialog_text(ui, t!("“Tools” is ticked in your filter. These are game servers, SDKs and helper programs for games, for example. Some are free for everyone, so tools of games you don't own may show up too."));
            ui.add_space(12.0);
            s::dialog_text(ui, t!("Few people need to run a tool. To hide them, untick “Tools” in the filter."));
            s::dialog_buttons(ui, &[(t!("OK"), s::Look::Blue, true)])
        });
        if modal.inner.is_some() || modal.should_close() {
            self.steam.kept.tools_explained = true;
        }
    }
}

/// The friends in each game.
fn players(state: &client::State) -> HashMap<AppId, Vec<&model::Persona>> {
    let mut games: HashMap<AppId, Vec<&model::Persona>> = HashMap::new();
    for (_, persona) in state.friend_refs() {
        if let Some((game, p)) = persona.and_then(|p| Some((p.game_app_id?, p))) {
            games.entry(game).or_default().push(p);
        }
    }
    games
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};

    /// A main window of 1268 x 1384 with the library in it, whose column is 256 wide.
    pub(in super::super) struct Bench {
        pub library: Library,
        pub state: client::State,
        local: local::LocalState,
        theme: Theme,
        egui: egui::Context,
        time: f64,
    }

    impl Bench {
        /// With a game for each of these ids, the first one installed.
        pub fn new(ids: &[AppId]) -> Self {
            let egui = egui::Context::default();
            ui::install_fonts(&egui);
            let theme = Theme { widget_style: ui::WidgetStyle::Steam, chrome: hex(0x171d25), ..Theme::nevko() };
            theme.apply(&egui);
            let mut state = client::State { steam_id: 1, ..Default::default() };
            state.apps = Some(ids.iter().map(|id| (*id, model::OwnedApp { app_id: *id, name: format!("Game {id:07}"), kind: "game".into(), ..Default::default() })).collect());
            let game = |id: &AppId| InstalledGame {
                app_id: *id, name: format!("Game {id:07}"), install_dir: PathBuf::new(), library: PathBuf::new(), size_on_disk: 1, last_updated: None,
                last_update_bytes: None, last_played: None, playtime_minutes: None, state: model::InstallState::Installed,
            };
            let local = local::LocalState { games: ids.first().map(game).into_iter().collect(), ..Default::default() };
            let mut library = Library::default();
            library.steam.kept.share = 0.1;
            Self { library, state, local, theme, egui, time: 0.0 }
        }

        fn with_ctx<R>(&mut self, f: impl FnOnce(&mut Library, &mut Ctx) -> R) -> R {
            let client = client::Client::from_sender(tokio::sync::mpsc::unbounded_channel().0);
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            f(&mut self.library, &mut Ctx::new(&self.state, &self.local, &self.theme, 1.0, &client, &mut registry, &mut actions))
        }

        /// The next picture, `after` seconds later: its rectangles and their colors.
        pub fn frame(&mut self, after: f64, events: Vec<Event>) -> Vec<(Rect, Color32)> {
            let page = Rect::from_min_max(pos2(1.0, 78.0), pos2(1267.0, 1334.0));
            self.paint(after, events, page, Library::steam_page)
        }

        /// The same for the list of Small Mode in a window of its own.
        pub fn small(&mut self, list: Rect) -> Vec<(Rect, Color32)> {
            self.paint(0.1, vec![], list, Library::steam_small_mode)
        }

        fn paint(&mut self, after: f64, events: Vec<Event>, page: Rect, view: fn(&mut Library, &mut Ui, &Theme, &mut Ctx) -> bool) -> Vec<(Rect, Color32)> {
            fn walk(shape: &egui::Shape, found: &mut Vec<(Rect, Color32)>) {
                match shape {
                    egui::Shape::Rect(r) => found.push((r.rect, r.fill)),
                    egui::Shape::Vec(parts) => parts.iter().for_each(|s| walk(s, found)),
                    _ => {}
                }
            }
            self.time += after;
            let (egui, theme) = (self.egui.clone(), self.theme.clone());
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0));
            let input = RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let mut out = egui.run_ui(input, |ui| {
                let mut page = ui.new_child(UiBuilder::new().max_rect(page));
                self.with_ctx(|library, ctx| assert!(view(library, &mut page, &theme, ctx)));
            });
            out.textures_delta.clear();
            let mut found = Vec::new();
            out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
            found
        }

        pub fn click(&mut self, at: Pos2) {
            let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(1.0, vec![Event::PointerMoved(at)]);
            self.frame(0.05, vec![press(true)]);
            self.frame(0.05, vec![press(false)]);
        }

        /// Lets the pictures pass that a change needs to show.
        fn rest(&mut self) {
            (0..4).for_each(|_| _ = self.frame(0.3, vec![]));
        }

        /// Where the lit lines are.
        fn lit(&mut self) -> Vec<f32> {
            let shapes = self.frame(0.3, vec![Event::PointerMoved(pos2(700.0, 900.0))]);
            shapes.iter().filter(|s| s.1 == OPEN && s.0.width() > 200.0).map(|s| s.0.top()).collect()
        }

        fn press(&mut self, key: Key) {
            for pressed in [true, false] {
                self.frame(0.05, vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
            }
        }

        fn click_with(&mut self, keys: Modifiers, at: Pos2) {
            self.frame(0.3, vec![Event::ModifiersChanged(keys)]);
            self.click(at);
            self.frame(0.3, vec![Event::ModifiersChanged(Modifiers::NONE)]);
        }

        fn group_names(&mut self) -> Vec<(String, usize, usize)> {
            self.with_ctx(|library, ctx| {
                let rows = library.rows(ctx);
                library.groups(ctx, &rows, 1_795_132_800).iter().map(|g| (g.label.clone(), g.rows.len(), g.total)).collect()
            })
        }
    }

    fn collection(name: &str, games: &[AppId]) -> Collection {
        Collection { name: name.into(), games: games.iter().copied().collect(), steam_id: None, ..Default::default() }
    }

    #[test]
    fn the_column_has_the_places_and_colors_of_the_client() {
        let mut bench = Bench::new(&[1, 2, 3]);
        bench.frame(0.0, vec![]);
        bench.click(pos2(120.0, 272.0));
        let shapes = bench.frame(1.0, vec![Event::PointerMoved(pos2(120.0, 298.0))]);
        let mut has = |x: f32, y: f32, width: f32, height: f32, color: Color32| {
            let rect = Rect::from_min_size(pos2(x, y), vec2(width, height));
            assert!(shapes.contains(&(rect, color)), "{rect:?} {color:?}");
        };
        has(259.0, 78.0, 1008.0, 1.0, hex(0x24282f));
        has(257.0, 78.0, 2.0, 1256.0, hex(0x17191b));
        has(7.0, 82.0, 208.0, 32.0, BUTTON);
        has(219.0, 82.0, 32.0, 32.0, BUTTON);
        has(7.0, 128.0, 172.0, 32.0, Color32::from_rgba_unmultiplied(0x21, 0x21, 0x24, 0x99));
        has(7.0, 166.0, 244.0, 32.0, Color32::from_rgba_unmultiplied(0x21, 0x21, 0x24, 0x99));
        // The title of the group at 208, then a game every 26 points: the open one and the one under the pointer.
        has(1.0, 260.0, 256.0, 24.0, OPEN);
        has(1.0, 286.0, 256.0, 24.0, LIT);
        assert_eq!(bench.library.selected, Some(2));
    }

    #[test]
    fn the_rows_follow_a_new_name_and_a_new_game() {
        let mut bench = Bench::new(&[1, 2, 3]);
        let ids = |bench: &mut Bench| bench.with_ctx(|library, ctx| library.rows(ctx).iter().map(|r| r.id).collect::<Vec<_>>());
        assert_eq!(ids(&mut bench), [1, 2, 3]);
        let apps = bench.state.apps.as_mut().unwrap();
        apps.get_mut(&1).unwrap().name = "Zelda".into();
        apps.insert(4, model::OwnedApp { app_id: 4, name: "Étoile".into(), kind: "game".into(), ..Default::default() });
        assert_eq!(ids(&mut bench), [4, 2, 3, 1]);
        bench.state.apps.as_mut().unwrap().remove(&2);
        assert_eq!(ids(&mut bench), [4, 3, 1]);
    }

    #[test]
    fn several_games_are_picked_with_ctrl_and_shift() {
        let mut bench = Bench::new(&[1, 2, 3, 4, 5, 6]);
        bench.library.collections = vec![collection("A", &[1, 2, 3]), collection("B", &[4, 5])];
        bench.frame(0.0, vec![]);
        // The title of A at 208 and its games from 234 on, B at 312 and 338, game 6 at 416.
        let row = |line: usize| pos2(120.0, 220.0 + LINE * line as f32);
        bench.click(row(1));
        assert_eq!((bench.library.selected, bench.library.picked()), (Some(1), vec![]));
        // The game whose page is open goes with the next one, and its page makes room for the collections.
        bench.click_with(Modifiers::COMMAND, row(3));
        assert_eq!((bench.library.selected, bench.library.picked()), (None, vec![1, 3]));
        assert_eq!(bench.library.collections_view, Some(CollectionsView::Overview));
        assert_eq!(bench.lit(), [234.0, 286.0]);
        bench.click_with(Modifiers::COMMAND, row(1));
        assert_eq!(bench.library.picked(), [3], "a second time takes it out");

        // A range goes from the line that was picked last over the titles.
        bench.click_with(Modifiers::SHIFT, row(6));
        assert_eq!(bench.library.picked(), [1, 2, 3, 4, 5]);
        bench.click_with(Modifiers::SHIFT, row(2));
        assert_eq!(bench.library.picked(), [1, 2], "the other end moves");
        for (key, wanted) in [(Key::ArrowDown, vec![1, 2, 3]), (Key::ArrowDown, vec![1, 2, 3, 4]), (Key::ArrowUp, vec![1, 2, 3])] {
            bench.frame(0.1, vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT }]);
            assert_eq!(bench.library.picked(), wanted);
        }

        // All of them go into a collection, a click without a key lets them go.
        let games = bench.library.picked();
        bench.with_ctx(|library, ctx| library.put_into(Some(1), &games, ctx));
        assert_eq!(bench.library.collections[1].games, [1, 2, 3, 4, 5].into());
        bench.click(row(1));
        assert_eq!((bench.library.selected, bench.library.picked()), (Some(1), vec![]));
    }

    #[test]
    fn a_game_that_leaves_the_list_is_no_longer_picked() {
        let row = |line: usize| pos2(120.0, 220.0 + LINE * line as f32);
        // Games 1 and 2 of group A are picked; then something happens to the list.
        let after = |change: &dyn Fn(&mut Bench)| {
            let mut bench = Bench::new(&[1, 2, 3, 4, 5]);
            bench.library.collections = vec![collection("A", &[1, 2, 3]), collection("B", &[4, 5])];
            bench.library.steam.kept.kinds.insert(Kind::Tools);
            bench.library.steam.kept.tools_explained = true;
            bench.frame(0.0, vec![]);
            bench.click_with(Modifiers::COMMAND, row(1));
            bench.click_with(Modifiers::COMMAND, row(2));
            assert_eq!(bench.library.picked(), [1, 2]);
            change(&mut bench);
            bench.rest();
            bench
        };
        let mut folded = after(&|b| _ = b.library.collapsed_groups.insert(collection_key(&b.library.collections[0])));
        assert!(folded.library.picked().is_empty(), "folded away");
        // Game 5 is now three lines under the title of A, and a range begins anew.
        folded.click_with(Modifiers::COMMAND, row(3));
        assert_eq!(folded.library.picked(), [5]);

        assert_eq!(after(&|b| _ = b.library.hidden.insert(1)).library.picked(), [2], "hidden");
        assert_eq!(after(&|b| _ = b.library.collections[0].games.remove(&2)).library.picked(), [1], "taken out of the collection that shows it");
        let tool = |b: &mut Bench| {
            b.state.apps.as_mut().unwrap().get_mut(&2).unwrap().kind = "tool".into();
            b.library.steam.kept.kinds.remove(&Kind::Tools);
        };
        assert_eq!(after(&tool).library.picked(), [1], "its type is not listed");

        // A search that goes on, where the first one still found all of them.
        let mut bench = Bench::new(&[1, 2, 20]);
        bench.library.steam.side.search = "game".into();
        bench.frame(0.0, vec![]);
        bench.click_with(Modifiers::COMMAND, row(1));
        bench.click_with(Modifiers::SHIFT, row(3));
        assert_eq!(bench.library.picked(), [1, 2, 20]);
        bench.library.steam.side.search = "game 00000".into();
        bench.rest();
        assert_eq!(bench.library.picked().len(), 3);
        bench.library.steam.side.search = "2".into();
        bench.rest();
        assert_eq!(bench.library.picked(), [2, 20]);
        bench.library.steam.side.search = "nothing".into();
        bench.rest();
        assert!(bench.library.picked().is_empty(), "nothing is listed");
    }

    #[test]
    fn games_that_were_picked_are_dragged_together() {
        let mut bench = Bench::new(&[1, 2, 3, 4]);
        bench.library.collections = vec![collection("A", &[1, 2, 3]), collection("B", &[4])];
        bench.frame(0.0, vec![]);
        let row = |line: usize| pos2(120.0, 220.0 + LINE * line as f32);
        bench.click_with(Modifiers::COMMAND, row(1));
        bench.click_with(Modifiers::COMMAND, row(3));
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let mut drag = |bench: &mut Bench, from: Pos2| {
            for events in [vec![Event::PointerMoved(from)], vec![press(from, true)], vec![Event::PointerMoved(from + vec2(0.0, 20.0))], vec![Event::PointerMoved(row(4))]] {
                bench.frame(0.1, events);
            }
            let dragged = bench.library.dragged();
            bench.frame(0.1, vec![press(row(4), false)]);
            bench.frame(0.1, vec![]);
            dragged
        };
        assert_eq!(drag(&mut bench, row(1)), [1, 3]);
        assert_eq!(bench.library.collections[1].games, [1, 3, 4].into());
        // One that was not picked goes alone.
        assert_eq!(drag(&mut bench, row(2)), [2]);
        assert_eq!(bench.library.collections[1].games, [1, 2, 3, 4].into());
    }

    #[test]
    fn the_column_keeps_its_part_of_the_window() {
        assert_eq!(column_width(0.0, 1266.0), 272.0);
        assert_eq!(column_width(0.1, 1266.0), 256.0);
        assert_eq!(column_width(0.25, 1600.0), 400.0);
        assert_eq!(column_width(0.9, 1600.0), 800.0);
        assert_eq!(column_width(0.5, 700.0), 300.0);
        assert_eq!(column_width(0.5, 500.0), 256.0);
        let mut bench = Bench::new(&[1]);
        bench.frame(0.0, vec![]);
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        bench.frame(0.1, vec![Event::PointerMoved(pos2(258.0, 700.0))]);
        bench.frame(0.1, vec![press(pos2(258.0, 700.0), true)]);
        bench.frame(0.1, vec![Event::PointerMoved(pos2(401.0, 700.0))]);
        bench.frame(0.1, vec![press(pos2(401.0, 700.0), false)]);
        assert_eq!(column_width(bench.library.steam.kept.share, 1266.0), 400.0);
    }

    #[test]
    fn a_time_belongs_to_the_group_of_steam() {
        // 20 and 5 November 2026.
        let (late, early) = (1_795_132_800, 1_793_836_800);
        let month = |y, m| ActivityGroup::Month(Reverse((y, m)));
        assert_eq!(era(1_793_500_000, late), ActivityGroup::Recent, "1 November");
        assert_eq!(era(1_793_400_000, late), month(2026, 10), "30 October");
        assert_eq!(era(1_793_400_000, early), ActivityGroup::Recent);
        assert_eq!(era(1_790_000_000, early), month(2026, 9));
        assert_eq!(era(1_764_547_200, late), ActivityGroup::Year(Reverse(2025)), "December of the last year, seen in November");
        assert_eq!(era(1_764_547_200, 1_772_323_200), month(2025, 12), "the same, seen in March");
        assert_eq!(era(1_400_000_000, late), ActivityGroup::NoActivity);
        assert_eq!(era(0, late), ActivityGroup::NoActivity);
    }

    #[test]
    fn the_groups_are_those_of_steam() {
        let mut bench = Bench::new(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(bench.group_names(), [("All".into(), 6, 6)], "nothing is sorted yet");
        for (id, kind) in [(5, "music"), (6, "tool")] {
            bench.state.apps.as_mut().unwrap().get_mut(&id).unwrap().kind = kind.into();
        }
        bench.library.favorites = [1].into();
        bench.library.hidden = [3].into();
        bench.library.collections = vec![collection("Two", &[2, 3]), collection("empty", &[]), collection("One", &[1, 2])];
        bench.library.custom = vec![CustomGame { name: "Aardvark".into(), id: CUSTOM_ID_BIT | 1, ..Default::default() }];
        let names = |names: &[(&str, usize, usize)]| names.iter().map(|n| (n.0.to_owned(), n.1, n.2)).collect::<Vec<_>>();
        // A soundtrack is counted but not listed, a tool is neither, a hidden game is nowhere.
        assert_eq!(bench.group_names(), names(&[("Favorites", 1, 1), ("empty", 0, 0), ("One", 2, 2), ("Two", 1, 1), ("Soundtracks", 0, 1), ("Uncategorized", 2, 2)]));
        bench.library.steam.kept.ready = true;
        assert_eq!(bench.group_names().last(), names(&[("Uncategorized", 1, 2)]).last());
        // One group alone.
        bench.library.steam.side.only = Some(collection_key(&bench.library.collections[2]));
        assert_eq!(bench.group_names(), names(&[("One", 1, 2)]));
        // A search looks at everything, by type.
        bench.library.steam.side.search = "game".into();
        assert_eq!(bench.group_names(), names(&[("Games", 3, 4), ("Software", 0, 0), ("Soundtracks", 1, 1), ("Videos", 0, 0), ("Tools", 1, 1), ("Hidden", 1, 1)]));
        bench.library.exit_search();
        // Without groups.
        bench.library.steam.side.only = None;
        bench.library.steam.kept = Kept { grouped: false, ..Default::default() };
        assert_eq!(bench.group_names(), names(&[("All", 4, 5)]));
        bench.library.steam.kept.recent = true;
        assert_eq!(bench.group_names(), names(&[("No recorded activity", 4, 5)]));
    }

    #[test]
    fn the_games_of_the_family_can_be_a_group() {
        let mut bench = Bench::new(&[1, 2]);
        let shared = |app_id, owners: &[SteamId]| model::SharedApp { app_id, owners: owners.into(), ..Default::default() };
        let family = model::Family { shared_available: true, shared: vec![shared(1, &[1, 9]), shared(2, &[9])], ..Default::default() };
        bench.state.family = Some(Ok(model::FamilyStatus { family: Some(family), ..Default::default() }));
        assert_eq!(bench.group_names().len(), 1);
        bench.library.steam.kept.family = true;
        assert_eq!(bench.group_names(), [("Uncategorized".into(), 1, 1), ("Steam Family".into(), 1, 1)]);
        bench.library.steam.kept.grouped = false;
        assert_eq!(bench.group_names(), [("My games".into(), 1, 1), ("Steam Family".into(), 1, 1)]);
    }

    #[test]
    fn the_keys_move_through_the_list_and_fold_it() {
        let mut bench = Bench::new(&[1, 2, 3]);
        bench.frame(0.0, vec![]);
        bench.click(pos2(120.0, 246.0));
        assert_eq!(bench.library.selected, Some(1));
        bench.press(Key::ArrowDown);
        bench.press(Key::ArrowDown);
        assert_eq!(bench.library.selected, Some(1), "a page opens when the keys rest");
        bench.frame(0.3, vec![]);
        bench.frame(0.3, vec![]);
        assert_eq!(bench.library.selected, Some(3));
        bench.press(Key::Home);
        bench.press(Key::ArrowLeft);
        assert!(bench.library.collapsed_groups.contains(UNCATEGORIZED));
        bench.press(Key::ArrowRight);
        assert!(bench.library.collapsed_groups.is_empty());
        bench.frame(0.05, vec![Event::Text("game 0000002".into())]);
        bench.frame(0.3, vec![]);
        bench.frame(0.3, vec![]);
        assert_eq!(bench.library.selected, Some(2));
        // They belong to a menu while one is open.
        let at = pos2(120.0, 272.0);
        let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        bench.frame(0.1, vec![Event::PointerMoved(at), press(true)]);
        bench.frame(0.1, vec![press(false)]);
        assert!(egui::Popup::is_any_open(&bench.egui));
        bench.press(Key::ArrowUp);
        bench.frame(0.3, vec![]);
        bench.frame(0.3, vec![]);
        assert_eq!(bench.library.selected, Some(2));
    }

    #[test]
    fn escape_ends_a_search_and_shows_the_open_game() {
        let mut bench = Bench::new(&[1, 2, 3]);
        bench.library.collapsed_groups.insert(UNCATEGORIZED.into());
        bench.frame(0.0, vec![]);
        bench.click(pos2(110.0, 182.0));
        bench.frame(0.1, vec![Event::Text("0002".into())]);
        assert_eq!(bench.library.steam.side.search, "0002");
        assert_eq!(bench.group_names()[0], ("Games".into(), 1, 3));
        // The one game that was found.
        bench.click(pos2(120.0, 246.0));
        assert_eq!(bench.library.selected, Some(2));
        bench.click(pos2(110.0, 182.0));
        bench.press(Key::Escape);
        assert!(!bench.library.searching());
        assert!(bench.library.collapsed_groups.is_empty(), "the group of the open game");
        assert_eq!(bench.lit(), [260.0]);
        bench.press(Key::ArrowDown);
        bench.rest();
        assert_eq!(bench.library.selected, Some(3), "the keys are in the list again");
    }

    #[test]
    fn another_view_of_the_list_starts_at_the_open_game_or_at_the_top() {
        let ids: Vec<AppId> = (1..=600).collect();
        let mut bench = Bench::new(&ids);
        bench.frame(0.0, vec![]);
        bench.library.steam.side.goal = Some(9000.0);
        bench.rest();
        let offset = |bench: &Bench| bench.library.steam.side.offset;
        assert_eq!(offset(&bench), 9000.0);
        bench.click(pos2(110.0, 182.0));
        bench.frame(0.1, vec![Event::Text("game".into())]);
        bench.rest();
        assert_eq!(offset(&bench), 0.0);
        // A further letter is the same search.
        bench.library.steam.side.goal = Some(500.0);
        bench.frame(0.1, vec![Event::Text(" ".into())]);
        bench.rest();
        assert_eq!(offset(&bench), 500.0);
        bench.library.steam.side.search = "0000450".into();
        bench.rest();
        bench.click(pos2(120.0, 246.0));
        assert_eq!(bench.library.selected, Some(450));
        bench.library.exit_search();
        bench.rest();
        let middle = 450.0 * LINE - (1126.0 - LINE) / 2.0;
        assert_eq!(offset(&bench), middle);
        bench.library.steam.kept.recent = true;
        bench.rest();
        assert_eq!(offset(&bench), 0.0);
        bench.library.steam.kept.recent = false;
        bench.rest();
        assert_eq!(offset(&bench), middle);
        // It is not installed: the list of what is ready does not have it.
        bench.library.steam.kept.ready = true;
        bench.rest();
        bench.library.steam.kept.ready = false;
        bench.rest();
        assert_eq!(offset(&bench), middle);
        // With no game open there is only the top.
        bench.library.return_home();
        bench.library.steam.kept.grouped = false;
        bench.rest();
        assert_eq!(offset(&bench), 0.0);
    }

    #[test]
    fn the_keys_leave_a_title_when_the_page_changes() {
        // One at 208 with its game, Uncategorized at 260, games 2 to 4 from 286.
        let mut bench = Bench::new(&[1, 2, 3, 4]);
        bench.library.collections = vec![collection("One", &[1])];
        bench.frame(0.0, vec![]);
        bench.click(pos2(120.0, 246.0));
        bench.rest();
        bench.press(Key::ArrowUp);
        bench.rest();
        assert_eq!(bench.library.collections_view, Some(CollectionsView::Detail(0)));
        assert_eq!(bench.lit(), [208.0]);
        bench.click(pos2(100.0, 98.0));
        assert_eq!((bench.library.place(), bench.lit()), (None, vec![]));
        bench.library.selected = Some(4);
        assert_eq!(bench.lit(), [338.0]);
        // A title without a page stays lit for as long as the list has the keys.
        bench.press(Key::Home);
        (0..2).for_each(|_| bench.press(Key::ArrowDown));
        bench.rest();
        assert_eq!((bench.library.selected, bench.lit()), (Some(4), vec![260.0]));
        bench.press(Key::ArrowDown);
        bench.rest();
        assert_eq!(bench.library.selected, Some(2));
        bench.press(Key::ArrowUp);
        bench.rest();
        assert_eq!(bench.lit(), [260.0]);
        bench.click(pos2(700.0, 900.0));
        assert_eq!(bench.lit(), [286.0]);
    }

    #[test]
    fn the_keys_go_on_from_a_game_that_the_page_opened() {
        let mut bench = Bench::new(&[1, 2, 3]);
        bench.library.collapsed_groups.insert(UNCATEGORIZED.into());
        bench.frame(0.0, vec![]);
        bench.library.selected = Some(2);
        bench.rest();
        assert_eq!(bench.lit(), [260.0], "its group is open");
        bench.press(Key::ArrowDown);
        bench.rest();
        assert_eq!(bench.library.selected, Some(3));
        // Not while something else has them.
        let search = Id::unique("steam-library-search");
        bench.egui.memory_mut(|m| m.request_focus(search));
        bench.library.selected = Some(1);
        bench.rest();
        assert!(bench.egui.memory(|m| m.has_focus(search)));
    }

    #[test]
    fn a_title_opens_the_page_of_its_group_and_the_sign_folds_it() {
        let mut bench = Bench::new(&[1, 2]);
        bench.library.collections = vec![collection("One", &[1])];
        let key = collection_key(&bench.library.collections[0]);
        bench.frame(0.0, vec![]);
        bench.click(pos2(60.0, 221.0));
        assert_eq!(bench.library.collections_view, Some(CollectionsView::Detail(0)));
        assert!(!bench.library.collapsed_groups.contains(&key));
        bench.click(pos2(13.0, 221.0));
        assert!(bench.library.collapsed_groups.contains(&key));
        // Uncategorized has moved up. It has no page: its whole title folds it.
        bench.click(pos2(60.0, 247.0));
        assert!(bench.library.collapsed_groups.contains(UNCATEGORIZED));
        assert_eq!(bench.library.collections_view, Some(CollectionsView::Detail(0)));
        // A double click does it once.
        let at = pos2(60.0, 247.0);
        let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        bench.frame(1.0, vec![]);
        for pressed in [true, false, true, false] {
            bench.frame(0.05, vec![press(pressed)]);
        }
        assert!(!bench.library.collapsed_groups.contains(UNCATEGORIZED));
    }

    #[test]
    fn a_collection_is_removed_after_a_question() {
        let mut bench = Bench::new(&[1, 2]);
        bench.library.collections = vec![collection("One", &[1])];
        bench.library.steam.side.removing = Some(collection_key(&bench.library.collections[0]));
        bench.rest();
        let shapes = bench.frame(0.3, vec![]);
        let picture = shapes.iter().find(|s| s.0.size() == vec2(180.0, 180.0)).expect("the picture of the collection").0;
        // Remove is the first of the two buttons, which are 124 wide or more and end 600 points after the picture begins.
        let y = picture.bottom() + 6.0 - 16.0;
        let button = shapes.iter().filter(|s| s.0.height() == 32.0 && s.0.y_range().contains(y) && s.0.left() > picture.right()).map(|s| s.0).min_by(|a, b| a.left().total_cmp(&b.left())).expect("a button");
        bench.click(button.center());
        assert!(bench.library.collections.is_empty() && bench.library.steam.side.removing.is_none());
    }

    #[test]
    fn a_game_opened_elsewhere_scrolls_into_the_list() {
        let ids: Vec<AppId> = (1..=200).collect();
        let mut bench = Bench::new(&ids);
        bench.frame(0.0, vec![]);
        bench.library.selected = Some(150);
        (0..3).for_each(|_| _ = bench.frame(0.1, vec![]));
        // It is line 150, and goes to the middle of the 1126 points of the list.
        assert_eq!(bench.library.steam.side.offset, 150.0 * LINE - (1126.0 - LINE) / 2.0);
        let shapes = bench.frame(0.1, vec![]);
        // The bar takes 12 points, and the rows out of sight are not drawn.
        assert!(shapes.iter().any(|s| s.1 == OPEN && s.0.size() == vec2(244.0, 24.0)));
        assert!(shapes.iter().filter(|s| s.0.size() == vec2(244.0, 24.0)).count() < 50);
    }

    #[test]
    fn a_dragged_game_drops_into_the_group_under_the_pointer() {
        let mut bench = Bench::new(&[1, 2]);
        bench.library.collections = vec![collection("One", &[1])];
        bench.frame(0.0, vec![]);
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        // One at 208, its game, Uncategorized, its game at 286.
        let (from, to) = (pos2(120.0, 298.0), pos2(120.0, 246.0));
        bench.frame(0.1, vec![Event::PointerMoved(from)]);
        bench.frame(0.1, vec![press(from, true)]);
        bench.frame(0.1, vec![Event::PointerMoved(from - vec2(0.0, 20.0))]);
        bench.frame(0.1, vec![Event::PointerMoved(to)]);
        assert!(bench.library.dragging_game.is_some());
        let shapes = bench.frame(0.1, vec![]);
        assert!(shapes.contains(&(Rect::from_min_size(pos2(1.0, 234.0), vec2(256.0, 26.0)), hex(0x003b75))));
        bench.frame(0.1, vec![press(to, false)]);
        assert_eq!(bench.library.collections[0].games, [1, 2].into());
        assert!(bench.library.dragging_game.is_none());
        // A non-Steam game stays where it is: the collections go to Steam.
        bench.library.custom = vec![CustomGame { name: "Aardvark".into(), id: CUSTOM_ID_BIT | 1, ..Default::default() }];
        let from = pos2(120.0, 324.0);
        bench.frame(0.1, vec![Event::PointerMoved(from)]);
        bench.frame(0.1, vec![press(from, true)]);
        bench.frame(0.1, vec![Event::PointerMoved(to)]);
        assert!(bench.library.dragging_game.is_none());
    }

    #[test]
    fn a_row_says_what_goes_on_with_its_game() {
        use model::{DownloadPhase::*, DownloadStatus};
        let mut bench = Bench::new(&[1, 2]);
        let mut says = |id: AppId, change: &dyn Fn(&mut client::State)| {
            bench.state = client::State { apps: bench.state.apps.take(), steam_id: 1, ..Default::default() };
            change(&mut bench.state);
            bench.with_ctx(|library, ctx| {
                let rows = library.rows(ctx);
                let s = library.standing(ctx, rows.iter().find(|r| r.id == id).unwrap());
                (s.word, s.tint, s.ring)
            })
        };
        let load = |id, phase, paused| move |s: &mut client::State| _ = s.downloads.insert(id, DownloadStatus { app_id: id, phase, paused, downloaded: 45, download_total: 100, ..Default::default() });
        assert_eq!(says(1, &|_| {}), (String::new(), Tint::Here, None));
        assert_eq!(says(2, &|_| {}), (String::new(), Tint::Absent, None));
        assert_eq!(says(1, &|s| s.playing = Some(1)), ("Running".into(), Tint::Running, None));
        assert_eq!(says(1, &load(1, Downloading, false)), ("45%".into(), Tint::Busy, Some(0.45)));
        assert_eq!(says(1, &load(1, Downloading, true)), ("Update Paused".into(), Tint::Busy, Some(0.45)));
        assert_eq!(says(2, &load(2, Downloading, true)), ("Download Paused".into(), Tint::Busy, Some(0.45)));
        assert_eq!(says(2, &load(2, Failed, false)), ("Download Failed".into(), Tint::Busy, None));
        assert_eq!(says(2, &load(2, Done, false)), (String::new(), Tint::Absent, None));
        assert_eq!(says(1, &|s| s.download_queue.push(1)), ("Update Queued".into(), Tint::Busy, Some(0.0)));
        assert_eq!(says(1, &|s| _ = s.cloud_syncing.insert(1)), ("Synchronizing with Steam Cloud".into(), Tint::Busy, Some(0.0)));
        let elsewhere = model::CloudReport { elsewhere: vec![Default::default()], ..Default::default() };
        assert_eq!(says(1, &|s| _ = s.cloud.insert(1, elsewhere.clone())), ("Steam Cloud Out of Date".into(), Tint::Busy, None));
        let conflict = model::CloudReport { conflicts: vec![Default::default()], ..Default::default() };
        assert_eq!(says(1, &|s| _ = s.cloud.insert(1, conflict.clone())), ("Steam Cloud Error".into(), Tint::Busy, None));
    }

    #[test]
    fn a_row_says_what_another_computer_does_with_its_game() {
        use client::client_comm::{Pc, RemoteApp};
        let app = |change: fn(&mut RemoteApp)| {
            let mut app = RemoteApp { available: true, queue: -1, ..Default::default() };
            change(&mut app);
            app
        };
        let mut bench = Bench::new(&[1, 2]);
        // Game 1 is installed here, game 2 is not.
        let mut says = |id: AppId, apps: &[RemoteApp]| {
            let pcs = apps.iter().zip([(7, "attic"), (8, "deck")]).map(|(app, (pc, name))| Pc { id: pc, name: name.into(), apps: Some([(id, app.clone())].into()), error: None });
            bench.state.remote_pcs = pcs.collect();
            bench.with_ctx(|library, ctx| {
                let rows = library.rows(ctx);
                let s = library.standing(ctx, rows.iter().find(|r| r.id == id).unwrap());
                (s.word, s.tint, s.ring, s.about)
            })
        };
        let loading = app(|a| (a.downloading, a.percent, a.speed) = (true, 38, 23 << 20));
        assert_eq!(says(2, &[loading.clone()]), ("38% (23.0 MB/s)".into(), Tint::Busy, Some(0.38), "Downloading on attic".into()));
        assert_eq!(says(1, &[loading.clone()]), (String::new(), Tint::Here, None, String::new()), "this computer has it");
        let here = app(|a| a.installed = true);
        assert_eq!(says(2, &[loading, here.clone()]), (String::new(), Tint::Here, None, "Installed on deck".into()));
        assert_eq!(says(2, &[app(|_| {})]), (String::new(), Tint::Absent, None, String::new()));
        assert_eq!(says(2, &[app(|a| (a.paused, a.queue, a.percent) = (true, 0, 50))]).0, "Download Paused");
        assert_eq!(says(2, &[app(|a| (a.installed, a.fetched) = (true, (0, 9)))]).0, "Update Required");
        assert_eq!(says(2, &[app(|a| (a.queue, a.fetched) = (1, (0, 9)))]).0, "Download Queued");
        assert_eq!(says(2, &[app(|a| (a.installed, a.running) = (true, true))]).1, Tint::Running);
        // The column asks for news by itself.
        bench.state.remote_pcs.clear();
        bench.frame(0.1, vec![]);
        assert!(bench.library.steam_looks_at_pcs());
    }

    #[test]
    fn a_column_that_another_version_wrote_does_not_cost_the_library() {
        let mut library = Library::default();
        library.load(r#"{"favorites":[620],"steam":{"share":0.3,"kinds":["Games","Hats"],"linux":"some","ready":true,"later":1}}"#);
        // Only what is not known is lost.
        let known = Kept { share: 0.3, kinds: [Kind::Games].into(), ready: true, ..Default::default() };
        assert_eq!((library.favorites.len(), &library.steam.kept), (1, &known));
        library.load(r#"{"steam":{"kinds":["Hats"],"grouped":7,"recent":true}}"#);
        assert_eq!(library.steam.kept, Kept { recent: true, ..Default::default() });
        library.steam.kept = Kept { share: 0.3, kinds: [Kind::Tools].into(), recent: true, ..Default::default() };
        let mut again = Library::default();
        again.load(&library.save().unwrap());
        assert_eq!(again.steam.kept, library.steam.kept);
    }
}
