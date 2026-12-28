//! The main window around the pages: title row, tabs, address bar, bottom bar.
//! Places and colors were read off pictures of the Steam client at scale 1.

use super::{glyphs, menus, web_page, web_style};
use crate::app::SteamApp;
use crate::builtin::community_home;
use crate::builtin::library::Library;
use crate::builtin::profile::Profile;
use crate::builtin::store::Store;
use client::Link;
use egui::{Align, Color32, CornerRadius, Id, Painter, Pos2, Rect, Response, Role, Sense, Ui, UiBuilder, Vec2, ViewportCommand, WidgetInfo, pos2, vec2};
use extensions::{Action, Env, Placement};
use i18n::t;
use model::{Persona, PersonaState, SteamId, art};
use std::collections::HashMap;
use ui::Theme;
use ui::steam_style::{self as s, hex};
use ui::widgets as w;

/// Size of the main window at the very first start, and the smallest one.
pub const FIRST_SIZE: [f32; 2] = [1280.0, 800.0];
pub const LEAST_SIZE: [f32; 2] = [1010.0, 600.0];

/// Glyphs at rest, among them the arrows that lead somewhere.
const IDLE: Color32 = hex(0x67707b);
/// What Family View has closed: #a9a9a9, half of it, on the bar.
pub(super) const DIM: Color32 = hex(0x606367);
/// Text and glyphs one step brighter than at rest.
const SOFT: Color32 = hex(0xb8bcbf);
const SQUARE: CornerRadius = CornerRadius::ZERO;
const ROUND: CornerRadius = CornerRadius::same(2);

/// What this view remembers between frames.
#[derive(Default)]
pub struct State {
    /// The page of the tab that is lit.
    tab: String,
    /// Whether the page on screen belongs to that tab.
    own: bool,
    /// The last place seen under each tab: a page and its argument.
    seen: HashMap<String, (String, Option<String>)>,
    /// The place of the last frame and the address that its page gave.
    told: Option<((String, Option<String>), String)>,
    /// The list that is open under a tab.
    list: Option<List>,
    /// Where and when the address was copied.
    copied: Option<(Pos2, f64)>,
    /// Since when the bell has something new.
    rings: Option<f64>,
    /// The page of Steam's website that is shown.
    web: Option<web_page::Bar>,
    /// The page on screen can be told to load again.
    reloads: bool,
    /// The name in the address of a profile that Steam was last asked about.
    named: String,
}

impl State {
    /// Another account signs in: the places under the tabs are not its own.
    pub fn forget_account(&mut self) {
        (self.tab, self.seen, self.told, self.web, self.named) = Default::default();
    }

    /// `place` is on screen and belongs to `tab`. `None`: the last tab stays lit,
    /// and keeps the place that was seen under it.
    fn light(&mut self, tab: Option<&str>, place: &(String, Option<String>)) {
        self.own = tab.is_some();
        if let Some(tab) = tab {
            self.tab = tab.into();
            // Not the arguments that do something, such as "install:620".
            let arg = crate::links::retained_page_arg(&place.0, place.1.as_deref());
            self.seen.insert(tab.into(), (place.0.clone(), arg.map(String::from)));
        } else if self.tab.is_empty() {
            self.tab = "library".into();
        }
    }
}

struct List {
    /// The page of the tab.
    tab: String,
    /// Since when the pointer is away from the tab and the list.
    away: Option<f64>,
    /// Opened by a click or a key: it stays until it is closed.
    held: bool,
}

/// The parts of the window, inside its black border.
struct Places {
    header: Rect,
    page: Rect,
    /// The notice of an update, most of the time without any height.
    banner: Rect,
    footer: Rect,
}

/// `web`: with the address bar. `edge` is the width of the border, `banner` the
/// height of the notice of an update.
fn places(window: Rect, web: bool, edge: f32, banner: f32) -> Places {
    let inside = Rect::from_min_max(window.min + vec2(edge, 0.0), window.max - Vec2::splat(edge));
    // The first line of a page that is not a web page belongs to the page.
    let (_, below) = inside.split_top_bottom_at_y(window.top() + if web { 92.0 } else { 78.0 });
    let (above, footer) = below.split_top_bottom_at_y(inside.bottom() - 50.0);
    let (page, banner) = above.split_top_bottom_at_y(above.bottom() - banner);
    Places { header: inside.with_max_y(page.top()), page, banner, footer }
}

/// The whole main window, in place of `shell::show_with_theme`.
pub fn show(app: &mut SteamApp, ui: &mut Ui, actions: &mut Vec<Action>) -> bool {
    let t = app.prefs.theme.clone();
    let place = (app.prefs.page.clone(), app.current_arg.clone());
    let me = app.state.steam_id;
    let address = match &app.steam.shell.told {
        Some((at, url)) if *at == place => Some(url.clone()),
        _ => address(&place.0, place.1.as_deref(), me),
    };
    let web = web_page::with(app, |page| page.bar());
    let unknown = address.as_deref().and_then(|url| unknown_name(&app.state, url));
    // Aurora's own page asks by itself.
    if let Some(name) = unknown.as_ref().filter(|name| web.is_some() && app.steam.shell.named != **name) {
        app.client.send(client::Command::ResolveProfileUrl { vanity: name.clone() });
        app.steam.shell.named = name.clone();
    }
    let state = &mut app.steam.shell;
    state.reloads = web.as_ref().map_or(RELOADS.contains(&&*place.0), |web| !web.loading);
    state.web = web;
    state.light(tab_of(&place.0, address.as_deref(), me).filter(|_| unknown.is_none()), &place);

    let maximized = crate::chrome::fills_screen(ui.ctx());
    let focused = ui.input(|i| i.viewport().focused != Some(false));
    let framed = !maximized && !crate::chrome::system_frame(ui.ctx());
    let edge = if framed { 1.0 } else { 0.0 };
    let update = crate::updater::steam_banner(ui, ui.max_rect().width() - 2.0 * edge, false);
    let at = places(ui.max_rect(), address.is_some(), edge, update.as_ref().map_or(0.0, |u| u.shown));
    ui.painter().rect_filled(ui.max_rect(), SQUARE, Color32::BLACK);
    bars(ui.painter(), &at, t.chrome, maximized, focused, address.is_some());

    crate::chrome::drag_area(ui, at.header.with_max_y(66.0), true);
    let start = titles(app, ui, at.header, actions);
    account_area(app, ui, &t, &at, start, actions);
    tabs(app, ui, &at, actions);
    if let Some(url) = &address {
        // The same page as Steam's website has it, or as Aurora draws it.
        let own = crate::links::in_app(url).filter(|_| app.steam.shell.web.is_some());
        match address_bar(&mut app.steam.shell, ui, &at, url, own.is_some()) {
            None => {}
            Some(Bar::Other) => match own {
                Some((page, arg)) => app.open_page(page, arg),
                None => _ = crate::links::open_http(url),
            },
            Some(Bar::Reload) if app.steam.shell.web.is_none() => reload(app, &place.0, actions),
            Some(clicked) => _ = web_page::with(app, |page| page.bar_clicked(clicked == Bar::Reload)),
        }
    }
    footer(app, ui, &at, actions);
    if let Some(update) = &update {
        crate::updater::show_steam_banner(app, ui, at.banner, update);
    }
    if framed {
        grip(ui.painter(), ui.max_rect().right_bottom());
    }

    // The library draws the line over its page itself: there is none over its column.
    let mut page = at.page;
    if address.is_none() && place.0 != "library" {
        ui.painter().rect_filled(page.with_max_y(page.top() + 1.0), SQUARE, hex(0x24282f));
        page.min.y += 1.0;
    }
    // The pages of the web have a ground and colors of their own.
    let t = if address.is_some() { web_style::theme(&t) } else { t };
    ui.painter().rect_filled(page, SQUARE, t.bg);
    crate::links::take_page_url(ui.ctx());
    let mut inner = ui.new_child(UiBuilder::new().id_salt("steam-page").max_rect(page));
    inner.set_clip_rect(page.intersect(ui.clip_rect()));
    let before = actions.len();
    crate::shell::show_active_page(app, &mut inner, &t, actions);
    let steps = within(actions, before, &place.0);
    if place.0 == "library" {
        follow_library(app, actions);
    } else if place.0 == community_home::PAGE {
        follow_player(app, actions);
    }
    let told = crate::links::take_page_url(ui.ctx()).map(|url| (place, url));
    if told.as_ref().is_some_and(|(_, url)| Some(url) != address.as_ref()) {
        ui.ctx().request_repaint();
    }
    app.steam.shell.told = told;
    for (page, arg) in steps {
        if crate::parental::may_go(app, &page, arg.as_deref()) {
            app.open_page(page, arg);
        }
    }
    true
}

/// The steps that `page`, one of Aurora's own, makes within itself, out of
/// `actions` from `from` on. They stay with Aurora's pages for people who have
/// chosen Steam's too: they have come to this one for a while.
fn within(actions: &mut Vec<Action>, from: usize, page: &str) -> Vec<(String, Option<String>)> {
    let inside = |action: &mut Action| matches!(action, Action::Navigate { page: to, arg } if to == page && crate::links::instead(to, arg.as_deref()).is_some());
    actions.extract_if(from.., inside).filter_map(|action| if let Action::Navigate { page, arg } = action { Some((page, arg)) } else { None }).collect()
}

/// The pages of Aurora's own that [`reload`] knows. The others have no button: what
/// they have asked for is kept in many places. Add one here when it is missed.
const RELOADS: [&str; 2] = ["store", "profile"];

/// Aurora's own page asks again for what it shows.
fn reload(app: &mut SteamApp, page: &str, actions: &mut Vec<Action>) {
    let env = Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions };
    if page == "store" {
        app.registry.with_ext::<Store, _>("store", env, |store, ctx| store.reload(ctx));
    } else {
        app.registry.with_ext::<Profile, _>("profile", env, |profile, ctx| profile.reload(ctx));
    }
}

/// The library opens games and collections by itself, without a link. Each one
/// is a step for the arrows, and the place where its tab leads back to.
fn follow_library(app: &mut SteamApp, actions: &mut Vec<Action>) {
    let env = Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions };
    let arg = &app.current_arg;
    let seen = app.registry.with_ext::<Library, _>("library", env, |lib, cx| (lib.place(), lib.has_place(arg.as_deref(), cx)));
    if let Some((now, kept)) = seen {
        step(&mut app.back, &mut app.forward, "library", &mut app.current_arg, now, kept);
    }
}

/// The player of a broadcast has closed: what is left is the page behind it.
fn follow_player(app: &mut SteamApp, actions: &mut Vec<Action>) {
    let place = crate::links::retained_page_arg(community_home::PAGE, app.current_arg.as_deref()).map(String::from);
    let env = Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions };
    if place != app.current_arg && app.registry.with_ext::<community_home::CommunityHome, _>("community_home", env, |page, _| page.watches()) == Some(false) {
        step(&mut app.back, &mut app.forward, community_home::PAGE, &mut app.current_arg, place, true);
    }
}

/// `page` went from `arg` to `now`. `kept`: `arg` can still be shown.
pub(super) fn step(back: &mut Vec<(String, Option<String>)>, forward: &mut Vec<(String, Option<String>)>, page: &str, arg: &mut Option<String>, now: Option<String>, kept: bool) {
    if *arg == now {
        return;
    }
    let left = std::mem::replace(arg, now);
    // An argument that does something, such as "install:620", is not a place.
    let place = crate::links::retained_page_arg(page, left.as_deref()) == left.as_deref();
    if place && kept {
        back.push((page.to_owned(), left));
        forward.clear();
    } else if back.last().is_some_and(|(p, a)| p == page && a == arg) {
        back.pop();
    }
}

/// The fill of the two bars and the light on their edges.
fn bars(p: &Painter, at: &Places, fill: Color32, maximized: bool, focused: bool, web: bool) {
    let (head, foot) = (at.header, at.footer);
    header(p, head, fill, maximized, focused);
    p.rect_filled(foot, SQUARE, fill);
    if web {
        edge(p, head.with_min_y(head.bottom() - 1.0).shrink2(vec2(if maximized { 0.0 } else { 1.0 }, 0.0)), fill, 0.25);
    }
    if !maximized {
        edge(p, foot.with_max_x(foot.left() + 1.0), fill, 0.65);
        edge(p, foot.with_min_x(foot.right() - 1.0), fill, 0.45);
        edge(p, foot.with_min_y(foot.bottom() - 1.0), fill, 0.45);
    }
    edge(p, foot.with_max_y(foot.top() + 1.0), fill, 0.65);
}

/// A line of light at the edge of a bar.
fn edge(p: &Painter, rect: Rect, fill: Color32, alpha: f32) {
    p.rect_filled(rect, SQUARE, w::mix(fill, s::MENU, alpha));
}

/// The fill and the light of the bar at the top of the window.
pub(super) fn header(p: &Painter, head: Rect, fill: Color32, maximized: bool, focused: bool) {
    p.rect_filled(head, SQUARE, fill);
    if !maximized {
        edge(p, head.with_max_x(head.left() + 1.0), fill, 0.75);
        edge(p, head.with_min_x(head.right() - 1.0), fill, 0.25);
    }
    // The top of the window glows in the middle while it has the focus.
    let rest = w::mix(fill, s::MENU, if maximized { 0.25 } else { 0.65 });
    let top = head.with_max_y(head.top() + 1.0);
    p.rect_filled(top, SQUARE, rest);
    if focused {
        let (from, to) = (top.left() + 0.1 * top.width(), top.right() - 0.1 * top.width());
        let glow = w::mix(rest, hex(0x1aa0ff), 0.31);
        w::gradient(p, top.with_min_x(from).with_max_x(top.center().x), rest, glow, true);
        w::gradient(p, top.with_min_x(top.center().x).with_max_x(to), glow, rest, true);
    }
}

/// Something to click on at `rect`, with its name for screen readers.
pub(crate) fn spot(ui: &Ui, id: &str, rect: Rect, name: &str) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(("steam", id)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    resp
}

/// 0 at rest, 1 under the pointer.
pub(super) fn over(ui: &Ui, resp: &Response, seconds: f32) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered(), seconds)
}

pub(crate) fn hand(resp: Response) -> Response {
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A line of text of at most `width`, as wide as whole points allow.
pub(super) fn text(ui: &Ui, text: &str, font: egui::FontId, width: f32) -> (std::sync::Arc<egui::Galley>, f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, Color32::PLACEHOLDER);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.painter().layout_job(job);
    let width = galley.size().x.ceil();
    (galley, width)
}

// ---------- title row ----------

/// The five menus in the bar `head`. Returns where they end.
pub(super) fn titles(app: &mut SteamApp, ui: &mut Ui, head: Rect, actions: &mut Vec<Action>) -> f32 {
    let row = Rect::from_min_max(head.min + vec2(9.0, 2.0), pos2(head.right() - 99.0, head.top() + 34.0));
    let mut ui = ui.new_child(UiBuilder::new().id_salt("steam-titles").max_rect(row).layout(egui::Layout::left_to_right(Align::Min)));
    let ui = &mut ui;
    ui.set_clip_rect(row.intersect(ui.clip_rect()));
    ui.spacing_mut().item_spacing.x = 6.0;
    let h = row.height();
    s::title_menu(ui, i18n::BRAND, Some(mark), h, |ui| menus::client(app, ui, actions));
    s::title_menu(ui, t!("View|steam"), None, h, |ui| menus::view(app, ui, actions));
    if crate::parental::closed(ui.ctx(), Some(model::parental::Feature::Friends)).is_some() {
        menus::closed_title(app, ui, t!("Friends|steam"), h);
    } else {
        s::title_menu(ui, t!("Friends|steam"), None, h, |ui| menus::friends(app, ui, actions));
    }
    s::title_menu(ui, t!("Games|steam"), None, h, |ui| menus::games(app, ui, actions));
    s::title_menu(ui, t!("Help"), None, h, |ui| menus::help(ui, actions));
    ui.min_rect().right()
}

/// Aurora's own mark, where Steam has its logo. The mark fills 7/9 of the
/// height of its picture; drawn 8/7 as large it is 16 points high, as Steam's.
pub(super) fn mark(ui: &Ui, rect: Rect, color: Color32) {
    let rect = Rect::from_center_size(rect.center(), rect.size() * (8.0 / 7.0));
    egui::Image::from_bytes(ui::brand::LOGO_URI, ui::brand::LOGO_SVG).tint(color).paint_at(ui, rect);
}

/// Colors of a button of the account area: at rest and under the pointer.
struct Tint {
    fill: [Color32; 2],
    glyph: [Color32; 2],
}

/// A button of the account area with a glyph of `size`, turned by `angle` degrees around its top.
fn chip(ui: &Ui, name: &str, rect: Rect, glyph: glyphs::Glyph, size: f32, tint: Tint, angle: f32) -> Response {
    let resp = spot(ui, name, rect, name);
    let k = over(ui, &resp, 0.15);
    ui.painter().rect_filled(rect, ROUND, w::mix(tint.fill[0], tint.fill[1], k));
    glyphs::paint_turned(ui, Rect::from_center_size(rect.center(), Vec2::splat(size)), glyph, w::mix(tint.glyph[0], tint.glyph[1], k), angle);
    s::focus(ui, &resp, rect, ROUND);
    s::tip_under(hand(resp), name)
}

/// Seconds from one ringing of the bell to the next, and how long it goes on.
const RING: f64 = 5.0;
const RINGS: f64 = 12.0 * RING;

/// How far the bell is turned, in degrees, `time` seconds after it began: it
/// swings for a third of every 5 seconds.
fn swing(time: f64) -> f32 {
    // Every 3 % of the time, as Steam has them.
    const TURNS: [f32; 12] = [0.0, 16.0, -16.0, 15.0, -15.0, 14.0, -14.0, 8.0, -8.0, 3.0, -3.0, 0.0];
    let at = (time.rem_euclid(RING) / RING / 0.03) as f32;
    match TURNS.get(at as usize..at as usize + 2) {
        Some([from, to]) => egui::lerp(*from..=*to, at.fract()),
        _ => 0.0,
    }
}

/// Window buttons, Big Picture, account, bell and news, from the right edge to
/// the left. `start` is where the menus end.
fn account_area(app: &mut SteamApp, ui: &mut Ui, t: &Theme, at: &Places, start: f32, actions: &mut Vec<Action>) {
    let mut right = at.header.right();
    if !crate::chrome::system_frame(ui.ctx()) {
        window_buttons(ui, at.header.right_top());
        right -= 99.0;
    }
    // A button `width` wide, 24 high, that ends at `right`.
    let ending = |right: f32, width: f32| Rect::from_min_size(pos2(right - width, at.header.top() + 7.0), vec2(width, 24.0));
    let ground = w::mix(t.chrome, IDLE, 0.2);

    let rect = ending(right - 4.0, 32.0);
    let tint = Tint { fill: [t.chrome, s::MENU], glyph: [IDLE, Color32::WHITE] };
    if chip(ui, t!("Enter Big Picture Mode"), rect, glyphs::SCREEN, 16.0, tint, 0.0).clicked() {
        actions.push(Action::EnterBigPicture);
    }

    let mut right = rect.left() - 8.0;
    if let Some(runs) = menus::steam_vr(&app.local, &app.state) {
        let rect = ending(right, 32.0);
        let tint = if runs {
            Tint { fill: [hex(0x5c7e10), hex(0x97bb69)], glyph: [Color32::WHITE; 2] }
        } else {
            Tint { fill: [t.chrome, s::MENU], glyph: [IDLE; 2] }
        };
        if chip(ui, if runs { t!("Exit VR") } else { t!("Enter VR Mode") }, rect, glyphs::HEADSET, 18.0, tint, 0.0).clicked() {
            menus::toggle_steam_vr(app, ui.ctx(), runs, actions);
        }
        right = rect.left() - 8.0;
    }
    let me = app.state.me().cloned().unwrap_or_default();
    let money = app.state.wallet.filter(|(b, _)| *b > 0 || app.state.wallet_pending > 0).map(|(b, c)| model::format_money(b, c));
    let money = money.map(|m| text(ui, &m, w::font(12.0), f32::INFINITY));
    let fixed = 32.0 + 4.0 + 10.0 + 8.0 + money.as_ref().map_or(0.0, |m| 4.0 + m.1);
    let name = if app.state.persona_name.is_empty() { &app.state.account } else { &app.state.persona_name };
    // The name gets what the bell and the news leave, with 16 points to the menus.
    let family = if app.state.parental.enabled() { 58.0 } else { 0.0 };
    let name = text(ui, name, w::font(12.0), (right - fixed - 2.0 * 56.0 - family - 16.0 - start).max(40.0));
    let rect = ending(right, fixed + name.1);
    account(app, ui, t, rect, ground, &me, name, money, actions);

    let none = model::Notifications::default();
    let data = app.state.notifications.as_ref().unwrap_or(&none);
    let new = data.unread + data.pending_gifts + data.pending_friends + data.confirmations > 0;
    let tint = if new {
        Tint { fill: [hex(0x5c7e10), hex(0x7ea64b)], glyph: [Color32::WHITE; 2] }
    } else {
        Tint { fill: [ground, s::MENU], glyph: [s::TEXT_DIM, SOFT] }
    };
    let rect = ending(rect.left() - 8.0, 48.0);
    // It rings for a minute after something new came, and under the pointer.
    let now = ui.input(|i| i.time);
    let rings = &mut app.steam.shell.rings;
    *rings = new.then(|| rings.unwrap_or(now));
    let ringing = rings.map(|since| now - since).filter(|time| *time < RINGS || ui.rect_contains_pointer(rect));
    let angle = ringing.map_or(0.0, swing);
    if let Some(time) = ringing {
        let rest = RING - time.rem_euclid(RING);
        let wait = if rest > 0.67 * RING { 0.016 } else { rest };
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
    }
    let bell = chip(ui, t!("View Notifications"), rect, glyphs::BELL, 14.0, tint, angle);
    crate::shell::notifications_popup(app, &bell.with_new_rect(raised(rect)), t, data, actions);

    // Steam turns this one blue when there is news. Aurora does not ask for that.
    let tint = Tint { fill: [ground, s::MENU], glyph: [s::TEXT_DIM, Color32::WHITE] };
    let rect = ending(rect.left() - 8.0, 48.0);
    if chip(ui, t!("View News from Steam"), rect, glyphs::NEWS, 16.0, tint, 0.0).clicked() {
        crate::links::open_http("https://store.steampowered.com/news/collection/steam/");
    }

    let mut left = rect.left();
    if app.state.parental.enabled() {
        let rect = ending(left - 8.0, 50.0);
        family_view(app, ui, rect, ground);
        left = rect.left();
    }
    if crate::music::player().app.is_some() {
        super::music::title_button(ui, &app.state, ending(left - 8.0, 40.0), actions);
    }
}

/// The button of Family View: green while the limits apply.
fn family_view(app: &mut SteamApp, ui: &Ui, rect: Rect, ground: Color32) {
    let locked = app.state.parental.locked();
    let name = crate::parental::button_label(&app.state.parental);
    let tint = if locked {
        Tint { fill: [hex(0x5c7e10), hex(0x97bb69)], glyph: [Color32::WHITE; 2] }
    } else {
        Tint { fill: [ground, s::MENU], glyph: [s::TEXT_DIM, SOFT] }
    };
    let resp = spot(ui, "family-view", rect, name);
    let k = over(ui, &resp, 0.15);
    ui.painter().rect_filled(rect, ROUND, w::mix(tint.fill[0], tint.fill[1], k));
    glyphs::paint(ui, Rect::from_center_size(rect.center(), Vec2::splat(17.0)), if locked { glyphs::FAMILY } else { glyphs::ADULT }, w::mix(tint.glyph[0], tint.glyph[1], k));
    s::focus(ui, &resp, rect, ROUND);
    let more = crate::parental::granted(&app.state.parental);
    let tip = more.map_or_else(|| name.to_owned(), |more| format!("{name}\n{more}"));
    if s::tip_under(hand(resp), &tip).clicked() {
        crate::parental::button_clicked(app);
    }
}

/// Where the menu of a button of the account area hangs: it covers the last
/// line of the button.
fn raised(button: Rect) -> Rect {
    button.with_max_y(button.bottom() - 1.0)
}

/// Avatar, name, arrow and balance in one button.
#[allow(clippy::too_many_arguments)]
fn account(app: &mut SteamApp, ui: &mut Ui, t: &Theme, rect: Rect, ground: Color32, me: &Persona, name: (std::sync::Arc<egui::Galley>, f32), money: Option<(std::sync::Arc<egui::Galley>, f32)>, actions: &mut Vec<Action>) {
    let resp = spot(ui, "account", rect, t!("Manage Account"));
    let k = over(ui, &resp, 0.15);
    let (rest, color) = match me.state {
        _ if me.in_game() => (w::mix(t.chrome, hex(0x5c7e10), 0.5), hex(0xc2ffb3)),
        PersonaState::Offline => (ground, s::TEXT_DIM),
        _ => (ground, hex(0x4cb4ff)),
    };
    ui.painter().rect_filled(rect, ROUND, w::mix(rest, w::mix(t.chrome, hex(0x4cb4ff), 0.2), k));
    let avatar = Rect::from_min_size(rect.min + vec2(2.0, 0.0), Vec2::splat(24.0));
    let shadow = egui::Shadow { offset: [2, 2], blur: 12, spread: 0, color: Color32::from_black_alpha(84) };
    ui.painter().add(shadow.as_shape(avatar, SQUARE));
    s::avatar_in(ui, avatar, &art::avatar(me.avatar_hash.as_deref()), Some(crate::shell::status_color(t, me)));
    let (p, y) = (ui.painter(), rect.center().y);
    let mut x = rect.left() + 32.0;
    s::galley(p, pos2(x, y), Align::Min, name.0, color);
    x += name.1 + 4.0;
    let arrow = Rect::from_center_size(pos2(x + 5.0, y + 1.0), vec2(4.6, 2.3));
    p.line(vec![arrow.left_top(), arrow.center_bottom(), arrow.right_top()], egui::Stroke::new(1.5, color));
    if let Some(money) = money {
        s::galley(p, pos2(x + 14.0, y), Align::Min, money.0, hex(0x788a92));
    }
    s::focus(ui, &resp, rect, ROUND);
    let resp = s::tip_under(hand(resp), t!("Manage Account"));
    crate::shell::account_menu_popup(app, &resp.with_new_rect(raised(rect)), t, me, actions);
}

/// One of the window buttons, the `place`th from `corner`, the top right corner of the last one.
/// `id` stays when the name of the button changes, or the button would lose the keyboard.
fn window_button(ui: &Ui, corner: Pos2, place: f32, id: &str, name: &'static str, glyph: glyphs::Glyph, rest: Color32, fill: Color32) -> bool {
    let rect = Rect::from_min_size(corner - vec2(32.0 * place, 0.0), Vec2::splat(32.0));
    let resp = spot(ui, id, rect, i18n::tr(name));
    let k = over(ui, &resp, 0.15);
    if k > 0.0 {
        ui.painter().rect_filled(rect, SQUARE, fill.gamma_multiply(k));
    }
    glyphs::paint(ui, Rect::from_center_size(rect.center(), Vec2::splat(16.0)), glyph, w::mix(rest, Color32::WHITE, k));
    s::focus(ui, &resp, rect.shrink(2.0), SQUARE);
    resp.clicked()
}

/// The cross of a window of the Steam interface. True when it was clicked.
pub fn close_button(ui: &Ui, corner: Pos2) -> bool {
    window_button(ui, corner, 1.0, "close", "Close", glyphs::CLOSE, hex(0x788a92), hex(0xe22a27))
}

/// Only the first of [`window_buttons`].
pub fn window_cross(ui: &Ui, corner: Pos2) {
    if close_button(ui, corner) {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }
}

/// Minimise, maximise and close, 32 points each, with `corner` as the top
/// right corner of the last one. For every window of the Steam interface.
pub fn window_buttons(ui: &Ui, corner: Pos2) {
    let ctx = ui.ctx().clone();
    window_cross(ui, corner);
    let (name, glyph) = if crate::chrome::fills_screen(&ctx) { ("Restore", glyphs::RESTORE) } else { ("Maximize", glyphs::MAXIMISE) };
    if window_button(ui, corner, 2.0, "maximise", name, glyph, hex(0xacb2b8), s::MENU) {
        crate::chrome::toggle_maximized(&ctx);
    }
    if window_button(ui, corner, 3.0, "minimise", "Minimize", glyphs::MINIMISE, hex(0xacb2b8), s::MENU) {
        crate::chrome::minimize(&ctx);
    }
}

// ---------- tabs ----------

/// The tab that a place belongs to. `None`: the last one stays lit, as for
/// what Steam opens in a window of its own. Another person's profile is a page
/// of the community, as in Steam.
fn tab_of(page: &str, address: Option<&str>, me: SteamId) -> Option<&'static str> {
    if matches!(page, "library" | "downloads") {
        return Some("library");
    }
    let mine = format!("https://steamcommunity.com/profiles/{me}/");
    let address = address?;
    match crate::links::by_number(address).as_deref().unwrap_or(address) {
        url if url.starts_with("https://store.steampowered.com/") => Some("store"),
        url if url.starts_with(&mine) => Some("profile"),
        url if url.starts_with("https://steamcommunity.com/") => Some(crate::builtin::community_home::PAGE),
        _ => None,
    }
}

/// The chosen name in the address of a profile while nobody knows whose it is:
/// it can be that of the account.
fn unknown_name(state: &client::State, url: &str) -> Option<String> {
    crate::links::chosen_name(url).filter(|name| crate::links::by_number(url).is_none() && !state.vanity_ids.contains_key(name))
}

fn tabs(app: &mut SteamApp, ui: &mut Ui, at: &Places, actions: &mut Vec<Action>) {
    let (left, top) = (at.header.left() + 11.0, at.header.top());
    for (i, (name, glyph, open)) in [("Back", glyphs::BACK, crate::parental::leads(&app.state, &app.back)), ("Forward", glyphs::FORWARD, crate::parental::leads(&app.state, &app.forward))].into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(left + 32.0 * i as f32, top + 35.0), Vec2::splat(24.0));
        let glyph_at = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
        if !open {
            glyphs::paint(ui, glyph_at, glyph, s::MENU);
            continue;
        }
        let resp = spot(ui, name, rect, i18n::tr(name));
        glyphs::paint(ui, glyph_at, glyph, if resp.hovered() { s::TEXT } else { IDLE });
        s::focus(ui, &resp, rect, ROUND);
        if hand(resp).clicked() {
            if i == 0 { app.go_back() } else { app.go_forward() }
        }
    }

    let mut x = left + 56.0;
    let pages = app.registry.pages();
    let mut tab = |ui: &mut Ui, id: &str, title: &str, on: bool| -> Response {
        let (word, width) = text(ui, &title.to_uppercase(), w::font_medium(18.0), at.header.right() - x - 20.0);
        let rect = Rect::from_min_size(pos2(x, top + 34.0), vec2(width + 20.0, 32.0));
        x = rect.right();
        let resp = ui.interact(rect, ui.scope_id().with(("steam-tab", id)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, title));
        let lit = ui.ctx().animate_bool_with_time(resp.id.with("over"), resp.hovered() || app.steam.shell.list.as_ref().is_some_and(|l| l.tab == id), 0.15);
        let shut = crate::parental::page_closed(ui.ctx(), id, None).is_some();
        let color = if shut { s::MENU } else if on { s::BLUE } else { w::mix(s::TEXT, Color32::WHITE, lit) };
        let on = on && !shut;
        let at = pos2(rect.left() + 10.0, top + 47.5);
        if on {
            // Steam's glow: the word once more under itself, blurred by 1 point.
            for (x, y, share) in [(0.0, 0.0, 0.6), (-1.0, 0.0, 0.15), (1.0, 0.0, 0.15), (0.0, -1.0, 0.15), (0.0, 1.0, 0.15)] {
                s::galley(ui.painter(), at + vec2(x, y), Align::Min, word.clone(), s::BLUE.gamma_multiply(share));
            }
        }
        s::galley(ui.painter(), at, Align::Min, word, color);
        let grown = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.1);
        if grown > 0.0 {
            let bar = Rect::from_center_size(pos2(rect.center().x, top + 61.5), vec2(width * grown, 3.0));
            ui.painter().rect_filled(bar, CornerRadius::same(1), s::BLUE.gamma_multiply(grown));
        }
        s::focus(ui, &resp, rect.shrink(2.0), ROUND);
        hand(resp)
    };
    let mut shown = Vec::new();
    for p in pages.iter().filter(|p| p.placement == Placement::Main) {
        let me = if app.state.persona_name.is_empty() { &app.state.account } else { &app.state.persona_name };
        let title = if p.id == "profile" && !me.is_empty() { me.clone() } else { i18n::tr_dyn(&p.title) };
        shown.push((p.id.clone(), tab(ui, &p.id, &title, app.steam.shell.tab == p.id)));
    }
    // Steam has no plugins. Their pages get a tab of their own after its four.
    let plugins: Vec<_> = pages.iter().filter(|p| p.placement == Placement::Apps).collect();
    if !plugins.is_empty() {
        let resp = tab(ui, PLUGINS, t!("Plugins"), plugins.iter().any(|p| p.id == app.prefs.page));
        shown.push((PLUGINS.to_owned(), resp));
    }

    for (id, resp) in &shown {
        if resp.clicked() && id == PLUGINS {
            // The keyboard and a finger open the list with a click.
            match plugins.as_slice() {
                [only] => actions.push(Action::Navigate { page: only.id.clone(), arg: None }),
                _ => {
                    let list = &mut app.steam.shell.list;
                    let held = list.as_ref().is_some_and(|l| l.held);
                    *list = (!held).then(|| List { tab: id.clone(), away: None, held: true });
                }
            }
        } else if resp.clicked() {
            let shell = &app.steam.shell;
            let here = shell.own && shell.tab == *id;
            // On its own tab a click leads to the first page, from another one to the last page seen.
            let (page, arg) = shell.seen.get(id).filter(|_| !here).cloned().unwrap_or((id.clone(), None));
            actions.push(Action::Navigate { page, arg });
        }
    }
    tab_lists(app, ui, &shown, &plugins, actions);
}

/// The name of the tab for plugins. No page is called that.
const PLUGINS: &str = "plugins";

/// The tab whose list is open: the one under the pointer, at once, and then
/// for 200 ms after the pointer has left it and its list. The time counts from
/// the first frame without the pointer: a resting pointer causes no frames.
fn open_list(list: &mut Option<List>, hovered: Option<&str>, now: f64) -> Option<String> {
    if let Some(id) = hovered {
        let held = list.as_ref().is_some_and(|l| l.held && l.tab == id);
        *list = Some(List { tab: id.to_owned(), away: None, held });
    } else if let Some(l) = list
        && !l.held
        && now - *l.away.get_or_insert(now) >= 0.2
    {
        *list = None;
    }
    list.as_ref().map(|l| l.tab.clone())
}

/// Shows the list that [`open_list`] tells.
fn tab_lists(app: &mut SteamApp, ui: &mut Ui, tabs: &[(String, Response)], plugins: &[&extensions::PageSpec], actions: &mut Vec<Action>) {
    let now = ui.input(|i| i.time);
    let hovered = tabs.iter().find(|(id, resp)| resp.hovered() && (id == PLUGINS || menus::has_tab_list(id))).map(|t| t.0.as_str());
    if hovered.is_some_and(|id| app.steam.shell.list.as_ref().is_none_or(|l| l.tab != id)) {
        egui::Popup::close_all(ui.ctx());
    }
    let Some(id) = open_list(&mut app.steam.shell.list, hovered, now) else { return };
    let Some((_, tab)) = tabs.iter().find(|t| t.0 == id) else { return };
    let before = actions.len();
    let shown = egui::Popup::menu(tab).id(Id::unique("steam-tab-list").with(&id)).frame(s::menu_frame(0)).width(tab.rect.width()).open(true).show(|ui| {
        if id == PLUGINS {
            for p in plugins {
                if s::menu_item(ui, &p.title).clicked() {
                    actions.push(Action::Navigate { page: p.id.clone(), arg: None });
                    ui.close();
                }
            }
        } else {
            menus::tab_list(app.state.steam_id, &id, ui, actions);
        }
    });
    let Some(shown) = shown.map(|l| l.response) else { return };
    let Some(list) = &mut app.steam.shell.list else { return };
    // Escape and a click beside it close the list. The click that has opened it does not.
    if actions.len() > before || shown.should_close() && !tab.clicked() {
        app.steam.shell.list = None;
    } else if shown.contains_pointer() {
        list.away = None;
    } else if hovered.is_none() && !list.held {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
}

// ---------- address bar ----------

/// The page on the web that a place in Aurora stands for. The store and the
/// profiles tell theirs while they are drawn (`links::page_url_menu`), which
/// is more exact. `None`: not a page of the web, so without an address bar.
pub(crate) fn address(page: &str, arg: Option<&str>, me: SteamId) -> Option<String> {
    let arg = arg.unwrap_or_default();
    let (first, rest) = arg.split_once('/').unwrap_or((arg, ""));
    let owner = first.parse::<SteamId>().unwrap_or(me);
    let path = match page {
        "store" => return Some(crate::builtin::store::address(Some(arg).filter(|arg| !arg.is_empty()), me)),
        "support" => {
            let game = arg.strip_prefix("game:").map(|id| format!("wizard/HelpWithGame/?appid={id}"));
            return Some(format!("https://help.steampowered.com/{}", game.unwrap_or_default()));
        }
        "thread" => return Some(arg.into()),
        web_page::PAGE => return Some(arg.into()),
        crate::builtin::community_home::PAGE => match arg {
            "discussions" => "discussions/".into(),
            "broadcasts" => "?subsection=broadcasts".into(),
            "friends" => format!("profiles/{me}/home/"),
            _ => arg.strip_prefix("watch:").map(|id| format!("broadcast/watch/{id}")).unwrap_or_default(),
        },
        "community" => match arg {
            "players" => format!("profiles/{me}/friends/coplay/"),
            "invites" => format!("profiles/{me}/friends/pending/"),
            add if add.starts_with("add") => format!("profiles/{me}/friends/add"),
            _ => format!("profiles/{me}/friends/"),
        },
        "profile" if first == "edit" => format!("profiles/{me}/edit/{}", match rest { "" => "info", "privacy" => "settings", part => part }),
        "profile" => {
            let who = match first.strip_prefix("id:") {
                Some(name) => format!("id/{name}"),
                None => format!("profiles/{owner}"),
            };
            // Without an id before it, a list is that of the account.
            let named = first.is_empty() || first.starts_with("id:") || first.parse::<SteamId>().is_ok();
            let mut list = if named { rest } else { arg }.split('/');
            match list.next().unwrap_or_default() {
                "games" => format!("{who}/games/?tab=all"),
                "reviews" => format!("{who}/recommended/"),
                "cards" => format!("{who}/gamecards/{}/{}", list.next().unwrap_or_default(), if list.next() == Some("foil") { "?border=1" } else { "" }),
                list @ ("badges" | "groups" | "groupscommon") => format!("{who}/{list}/"),
                _ => format!("{who}/"),
            }
        }
        "inventory" if arg == "listings" => "market/".into(),
        crate::steam::market::PAGE => match arg.splitn(3, '/').collect::<Vec<_>>()[..] {
            ["search", app, rest] => {
                let (words, kind) = crate::steam::market::words_of(rest);
                let kind = kind.map(|k| format!("tag_{k}")).unwrap_or_default();
                let filters = [("appid", app), ("q", words), ("category_753_item_class[]", &kind)];
                return Some(crate::links::with_query("https://steamcommunity.com/market/search", &filters.into_iter().filter(|p| !matches!(p.1, "" | "0")).collect::<Vec<_>>()));
            }
            ["item", app, name] => return Some(client::market::listing_url(app.parse().unwrap_or(0), name)),
            _ => "market/".into(),
        },
        "inventory" => format!("profiles/{owner}/inventory/"),
        "workshop" if arg.is_empty() => "workshop/".into(),
        "workshop" if rest.starts_with("browse") || rest.starts_with("collections") => {
            let filters = rest.split_once('?').map(|(_, f)| format!("&{f}")).unwrap_or_default();
            format!("workshop/browse/?appid={first}&section={}{filters}", if rest.starts_with("browse") { "readytouseitems" } else { "collections" })
        }
        "workshop" if rest == "about" => format!("workshop/about/?appid={first}"),
        "workshop" => format!("app/{first}/workshop/"),
        "workshop_item" => format!("sharedfiles/filedetails/?id={arg}"),
        "guides" => format!("app/{first}/guides/"),
        // The forums of Steam itself and of groups belong to no game.
        "discussions" if first == "0" => rest.into(),
        "group" => format!("{}/{rest}", client::hub::group_path(first)?),
        "discussions" if rest.is_empty() => format!("app/{first}/discussions/"),
        "discussions" => format!("app/{first}/{rest}"),
        "hub" => match rest {
            "" | "all" => format!("app/{first}/"),
            "artwork" => format!("app/{first}/images/"),
            "news" => format!("app/{first}/allnews/"),
            tab => format!("app/{first}/{tab}/"),
        },
        "achievements" if rest.is_empty() && me != 0 => format!("profiles/{me}/stats/{first}/achievements/"),
        "achievements" if rest.is_empty() => format!("stats/{first}/achievements/"),
        "achievements" => format!("profiles/{rest}/stats/{first}/"),
        "user_files" => {
            let (kind, app) = rest.split_once('/').unwrap_or((rest, ""));
            let path = match kind {
                "artwork" => format!("profiles/{first}/images/"),
                "guides" => format!("profiles/{first}/myworkshopfiles/?section=guides"),
                "collections" => format!("profiles/{first}/myworkshopfiles/?section=collections"),
                "workshop" => format!("profiles/{first}/myworkshopfiles/"),
                kind => format!("profiles/{first}/{kind}/"),
            };
            if app.is_empty() { path } else { format!("{path}{}appid={app}", if path.contains('?') { '&' } else { '?' }) }
        }
        _ => return None,
    };
    Some(format!("https://steamcommunity.com/{path}"))
}

/// What was clicked in the row of the address.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bar {
    Reload,
    Address,
    /// The same page in its other form.
    Other,
}

/// The address of the page. A click copies it. The button before it loads the
/// page again, and goes while a page of Steam's website loads. At the right end
/// a page leads to its other form: Aurora's own to Steam's, and back if `own`.
fn address_bar(state: &mut State, ui: &mut Ui, at: &Places, url: &str, own: bool) -> Option<Bar> {
    let row = Rect::from_min_size(at.header.min + vec2(9.0, 66.0), vec2(at.header.width() - 13.0, 22.0));
    let mut clicked = None;
    if state.reloads {
        let rect = Rect::from_min_size(row.min, vec2(24.0, 22.0));
        let resp = spot(ui, "reload", rect, t!("Reload|steam"));
        let k = over(ui, &resp, 0.15);
        ui.painter().rect_filled(rect, CornerRadius::same(11), s::CARD.gamma_multiply(k));
        glyphs::paint(ui, Rect::from_center_size(rect.center() + vec2(3.0, 0.0), Vec2::splat(18.0)), glyphs::RELOAD_PAGE, w::mix(IDLE, SOFT, k));
        s::focus(ui, &resp, rect, CornerRadius::same(11));
        clicked = hand(resp).clicked().then_some(Bar::Reload);
    }
    let other = if state.web.is_none() { Some(t!("Show Steam's page")) } else { own.then(|| t!("Show Aurora's page")) };
    let mut right = row.right() - 5.0;
    if let Some(label) = other {
        let (word, width) = text(ui, label, w::font(11.0), row.width() / 3.0);
        let rect = Rect::from_min_max(pos2(right - width - 20.0, row.top()), pos2(right, row.bottom()));
        let resp = spot(ui, "other-page", rect, label);
        let k = over(ui, &resp, 0.15);
        ui.painter().rect_filled(rect, CornerRadius::same(11), s::CARD.gamma_multiply(k));
        s::galley(ui.painter(), pos2(rect.left() + 10.0, rect.center().y), Align::Min, word, w::mix(IDLE, SOFT, k));
        s::focus(ui, &resp, rect, CornerRadius::same(11));
        let resp = match crate::links::opens_elsewhere(url).filter(|_| state.web.is_none()) {
            Some(hint) => s::tip_under(hand(resp), hint),
            None => hand(resp),
        };
        if resp.clicked() {
            clicked = Some(Bar::Other);
        }
        right = rect.left() - 8.0;
    }
    let (shown, width) = text(ui, url, w::font(11.0), right - row.left() - 30.0 - 33.0 - 16.0);
    let rect = Rect::from_min_size(row.min + vec2(30.0, 0.0), vec2(33.0 + width + 16.0, 22.0));
    let resp = spot(ui, "address", rect, url);
    let k = over(ui, &resp, 0.15);
    ui.painter().rect_filled(rect, CornerRadius::same(11), s::CARD.gamma_multiply(k));
    s::focus(ui, &resp, rect, CornerRadius::same(11));
    let color = w::mix(IDLE, SOFT, k);
    let mark = Rect::from_min_size(rect.min + vec2(10.0, 3.0), Vec2::splat(16.0));
    match &state.web {
        Some(web) if web.loading => s::busy_ring(ui, mark.center(), 6.0, 2.0),
        Some(web) if !web.secure => {}
        _ => glyphs::paint(ui, mark, glyphs::LOCK, color),
    }
    s::galley(ui.painter(), pos2(rect.left() + 33.0, rect.center().y), Align::Min, shown, color);
    let resp = hand(resp);
    let now = ui.input(|i| i.time);
    if resp.clicked() {
        clicked = Some(Bar::Address);
        ui.ctx().copy_text(url.to_owned());
        state.copied = Some((resp.interact_pointer_pos().unwrap_or(rect.center()), now));
    }
    if let Some((from, since)) = state.copied {
        let k = (now - since) as f32;
        if k < 1.0 {
            copied(ui, from, k);
        } else {
            state.copied = None;
        }
    }
    clicked
}

/// "Copied!" goes up from the pointer and fades, `k` from 0 to 1.
fn copied(ui: &Ui, from: Pos2, k: f32) {
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("steam-copied")));
    let (word, width) = text(ui, t!("Copied!"), w::font(10.0), f32::INFINITY);
    let fade = 1.0 - ((k - 0.4) / 0.6).max(0.0);
    let rect = Rect::from_min_size(from + vec2(20.0, -30.0 * egui::emath::easing::quadratic_out(k)), vec2(width + 8.0, 18.0));
    p.rect_filled(rect, CornerRadius::same(4), hex(0x1e90ff).gamma_multiply(fade));
    s::galley(&p, rect.center(), Align::Center, word, Color32::WHITE.gamma_multiply(fade));
    ui.ctx().request_repaint();
}

// ---------- bottom bar ----------

/// How a button of the bottom bar is built: a glyph of 16 points before or
/// after its text, `gap` between them, and the space at its left and right end.
struct Item {
    id: &'static str,
    glyph: glyphs::Glyph,
    glyph_first: bool,
    gap: f32,
    sides: [f32; 2],
}

/// Glyph and text turn white under the pointer. `left` gets the width of the
/// button and says where it begins; its text is at most `most` wide.
fn button(ui: &Ui, name: &str, y: f32, item: Item, left: impl Fn(f32) -> f32, most: f32) -> Response {
    let Item { id, glyph, glyph_first, gap, sides } = item;
    let (word, width) = text(ui, name, w::font(12.0), most);
    let full = sides[0] + 16.0 + gap + width + sides[1];
    let rect = Rect::from_min_size(pos2(left(full), y - 13.0), vec2(full, 26.0));
    let resp = spot(ui, id, rect, name);
    // A closed part stays dim under the pointer.
    let shut = id == "friends" && crate::parental::closed(ui.ctx(), Some(model::parental::Feature::Friends)).is_some();
    let k = if shut { 0.0 } else { over(ui, &resp, 0.1) };
    let (rest, words) = if shut { (DIM, DIM) } else { (IDLE, s::TEXT_DIM) };
    let (glyph_x, text_x) = if glyph_first { (0.0, 16.0 + gap) } else { (width + gap, 0.0) };
    let start = rect.left() + sides[0];
    glyphs::paint(ui, Rect::from_min_size(pos2(start + glyph_x, y - 8.0), Vec2::splat(16.0)), glyph, w::mix(rest, Color32::WHITE, k));
    s::galley(ui.painter(), pos2(start + text_x, y + 0.5), Align::Min, word, w::mix(words, Color32::WHITE, k));
    s::focus(ui, &resp, rect, ROUND);
    hand(resp)
}

fn footer(app: &mut SteamApp, ui: &mut Ui, at: &Places, actions: &mut Vec<Action>) {
    let bar = at.footer.shrink2(vec2(11.0, 0.0));
    let y = bar.center().y;
    let add = button(ui, t!("Add a Game"), y, Item { id: "add", glyph: glyphs::ADD, glyph_first: true, gap: 8.0, sides: [5.0, 10.0] }, |_| bar.left(), bar.width() / 3.0);
    s::menu_under(&add, 4, |ui| menus::add_game(app, ui, actions));
    let chat = button(ui, t!("Friends & Chat|steam"), y, Item { id: "friends", glyph: glyphs::FRIENDS, glyph_first: false, gap: 8.0, sides: [10.0, 5.0] }, |w| bar.right() - w, bar.width() / 3.0);
    if chat.clicked() {
        super::friends::open(app);
    }

    let middle = (add.rect.right() + chat.rect.left()) / 2.0;
    let most = 0.3 * ui.max_rect().width();
    if downloads(&app.state, ui, pos2(middle, y), most).clicked() {
        actions.push(Action::Navigate { page: "downloads".into(), arg: None });
    }
}

/// The middle of the bottom bar: the running download, or what became of the others.
fn downloads(state: &client::State, ui: &mut Ui, center: Pos2, most: f32) -> Response {
    let notice = match state.link {
        Link::Online => None,
        Link::Offline => Some(t!("Offline Mode")),
        Link::Reconnecting { .. } => Some(t!("No Connection")),
    };
    if let Some(notice) = notice {
        let (word, width) = text(ui, &notice.to_uppercase(), w::font(12.0), most);
        let rect = Rect::from_center_size(center, vec2(width + 10.0, 26.0));
        s::galley(ui.painter(), rect.center() + vec2(0.0, 0.5), Align::Center, word, s::TEXT_DIM);
        return hand(spot(ui, "downloads", rect, notice));
    }
    let ended = |d: &&model::DownloadStatus| matches!(d.phase, model::DownloadPhase::Done | model::DownloadPhase::Failed);
    let active = state.downloads.values().find(|d| !ended(d));
    let done = state.downloads.values().filter(|d| d.phase == model::DownloadPhase::Done).count();
    let waiting = state.download_queue.iter().filter(|id| active.is_none_or(|d| d.app_id != **id)).count() + usize::from(active.is_some());
    match active {
        Some(d) if !d.paused => progress(state, ui, center, most, d, done + 1, done + waiting),
        _ => {
            let label = summary(done, waiting, active.is_some());
            let item = Item { id: "downloads", glyph: glyphs::DOWNLOAD, glyph_first: true, gap: 10.0, sides: [5.0, 5.0] };
            button(ui, &label, center.y, item, |w| (center.x - w / 2.0).round(), most - 36.0)
        }
    }
}

/// What the bottom bar says while nothing downloads.
fn summary(done: usize, waiting: usize, paused: bool) -> String {
    match (paused, waiting) {
        (true, 1) => t!("Downloads Paused - {n} Item Queued", n = 1),
        (true, n) => t!("Downloads Paused - {n} Items Queued", n = n),
        (false, 0) if done == 0 => t!("Manage Downloads").to_owned(),
        _ => t!("Downloads - {done} of {all} finished", done = done, all = done + waiting),
    }
}

/// A download that runs: icon, what it does, percentage and a bar.
fn progress(state: &client::State, ui: &mut Ui, center: Pos2, width: f32, d: &model::DownloadStatus, n: usize, all: usize) -> Response {
    let rect = Rect::from_min_size(pos2((center.x - width / 2.0).round(), center.y - 18.0), vec2(width.round(), 36.0));
    let name = state.app_name(d.app_id).unwrap_or_default();
    let resp = spot(ui, "downloads", rect, name);
    let k = over(ui, &resp, 0.1);
    let icon = Rect::from_min_size(rect.left_center() + vec2(5.0, -13.0), Vec2::splat(26.0));
    let hash = state.apps.as_ref().and_then(|a| a.get(&d.app_id)).and_then(|a| a.icon.as_deref());
    let urls: Vec<String> = hash.map(|h| art::icon(d.app_id, h)).into_iter().chain([art::header(d.app_id)]).collect();
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    if !w::paint_cover_first(ui, icon, &urls, SQUARE) {
        ui.painter().rect_filled(icon, SQUARE, s::MENU);
    }
    let line = Rect::from_min_max(pos2(icon.right() + 10.0, center.y + 7.0), pos2(rect.right() - 5.0, center.y + 10.0));
    let (p, color) = (ui.painter(), w::mix(s::BLUE, Color32::WHITE, k));
    let share = s::line(p, pos2(line.right(), center.y - 3.0), Align::Max, &format!("{}%", (d.fraction() * 100.0) as u32), w::font(12.0), color);
    let doing = if d.activity() == "Downloading" { t!("Downloading {n} of {all}", n = n, all = all) } else { i18n::tr_dyn(d.activity()) };
    let (doing, _) = text(ui, &doing, w::font(12.0), share.left() - line.left() - 8.0);
    s::galley(p, pos2(line.left(), center.y - 3.0), Align::Min, doing, color);
    p.rect_filled(line, CornerRadius::same(1), Color32::BLACK);
    p.rect_filled(line.with_max_x(line.left() + line.width() * d.fraction()), CornerRadius::same(1), s::BLUE);
    hand(resp).on_hover_text(name)
}

/// The nine points in the corner by which a window is resized, six of them drawn.
pub fn grip(p: &Painter, corner: Pos2) {
    for (row, column) in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (0, 2)] {
        let at = corner - vec2(8.0 + 5.5 * column as f32, 8.0 + 5.5 * row as f32);
        p.rect_filled(Rect::from_min_size(at, Vec2::splat(3.0)), SQUARE, hex(0x5d6167));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::hub;

    const ME: SteamId = 76561197960265729;

    fn at_1268(web: bool) -> Places {
        places(Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0)), web, 1.0, 0.0)
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        ui::install_fonts(&ctx);
        Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&ctx);
        ctx
    }

    /// Runs `add` in a window of 1268 x 1384.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, add: impl FnMut(&mut Ui)) -> egui::FullOutput {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, add);
        out.textures_delta.clear();
        out
    }

    /// The events of a click at `pos`, one list for each frame.
    fn click(pos: Pos2) -> [Vec<egui::Event>; 3] {
        let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        [vec![egui::Event::PointerMoved(pos)], vec![press(true)], vec![press(false)]]
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]
    }

    #[test]
    fn what_the_library_opens_is_a_step_of_the_history() {
        let library = |arg: &str| ("library".to_owned(), (!arg.is_empty()).then(|| arg.to_owned()));
        let (mut back, mut forward, mut arg) = (vec![], vec![library("440")], None);
        let mut go = |back: &mut Vec<_>, to: &str, kept| step(back, &mut forward, "library", &mut arg, library(to).1, kept);
        go(&mut back, "", true);
        assert!(back.is_empty(), "still the home");
        go(&mut back, "620", true);
        go(&mut back, "col:uc-1", true);
        assert_eq!(back, [library(""), library("620")]);
        // The collection is deleted, and the list of all collections is there instead.
        go(&mut back, "collections", false);
        assert_eq!(back, [library(""), library("620")], "nothing to go back to");
        assert!(forward.is_empty());

        // "install:620" on the page of the game itself: the question is no step of its own.
        let (mut back, mut arg) = (vec![library("620")], Some("install:620".to_owned()));
        step(&mut back, &mut vec![], "library", &mut arg, Some("620".into()), true);
        assert_eq!((back, arg.as_deref()), (vec![], Some("620")));

        // The player over the page of the community was closed.
        let (mut back, mut arg) = (vec![library("620")], Some("watch:7".to_owned()));
        step(&mut back, &mut vec![], community_home::PAGE, &mut arg, None, true);
        assert_eq!((back, arg), (vec![library("620")], None));
    }

    #[test]
    fn a_click_or_a_key_keeps_the_list_of_plugins_open() {
        let (mut list, plugins) = (None, PLUGINS.to_owned());
        assert_eq!(open_list(&mut list, Some(PLUGINS), 1.0).as_deref(), Some(PLUGINS));
        list = Some(List { tab: plugins, away: None, held: true });
        assert_eq!(open_list(&mut list, None, 9.0).as_deref(), Some(PLUGINS), "without the pointer");
        assert_eq!(open_list(&mut list, Some(PLUGINS), 9.1).as_deref(), Some(PLUGINS));
        assert!(list.as_ref().unwrap().held);
        assert_eq!(open_list(&mut list, Some("store"), 9.2).as_deref(), Some("store"));
        assert!(!list.unwrap().held, "the next tab opens as ever");
    }

    #[test]
    fn a_button_that_changes_its_name_keeps_the_keyboard() {
        let ctx = context();
        let window = |maximized: bool| {
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0))), ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().maximized = Some(maximized);
            input
        };
        let mut run = |maximized, events| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..window(maximized) }, |ui| window_buttons(ui, pos2(1268.0, 0.0)));
            out.textures_delta.clear();
            ctx.memory(|m| m.focused())
        };
        run(false, vec![]);
        run(false, key(egui::Key::Tab));
        let focused = run(false, key(egui::Key::Tab));
        assert!(focused.is_some());
        assert_eq!(run(true, vec![]), focused);
        assert_eq!(run(true, vec![]), focused, "the same place, now called Restore");

        let (ctx, mut state) = (context(), client::State::default());
        let bar = |state: &client::State, events| {
            frame(&ctx, events, |ui| _ = downloads(state, ui, pos2(627.0, 1358.0), 380.0));
            ctx.memory(|m| m.focused())
        };
        bar(&state, vec![]);
        bar(&state, key(egui::Key::Tab));
        let focused = bar(&state, vec![]);
        assert!(focused.is_some());
        state.downloads.insert(620, model::DownloadStatus { app_id: 620, phase: model::DownloadPhase::Downloading, ..Default::default() });
        bar(&state, vec![]);
        assert_eq!(bar(&state, vec![]), focused, "a download has started");
        state.link = Link::Offline;
        bar(&state, vec![]);
        assert_eq!(bar(&state, vec![]), focused, "offline");
    }

    #[test]
    fn the_menu_of_the_account_covers_the_last_line_of_its_button() {
        let (ctx, button, mut top) = (context(), Rect::from_min_size(pos2(1000.0, 7.0), vec2(116.0, 24.0)), 0.0);
        for events in click(button.center()).into_iter().chain([vec![], vec![]]) {
            frame(&ctx, events, |ui| {
                let resp = spot(ui, "account", button, "Account").with_new_rect(raised(button));
                if let Some(menu) = s::menu_under(&resp, 0, |ui| s::menu_item(ui, "View My Profile")) {
                    top = menu.response.rect.top();
                }
            });
        }
        assert_eq!(top, 30.0);
    }

    #[test]
    fn the_bars_are_where_steam_has_them() {
        let library = at_1268(false);
        assert_eq!(library.header, Rect::from_min_max(pos2(1.0, 0.0), pos2(1267.0, 78.0)));
        assert_eq!(library.page, Rect::from_min_max(pos2(1.0, 78.0), pos2(1267.0, 1333.0)));
        assert_eq!(library.footer, Rect::from_min_max(pos2(1.0, 1333.0), pos2(1267.0, 1383.0)));
        assert_eq!(at_1268(true).page.top(), 92.0);
        // Without a border, as a maximized window.
        let whole = places(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)), false, 0.0, 68.0);
        assert_eq!((whole.page.left(), whole.page.right(), whole.footer.bottom()), (0.0, 1920.0, 1080.0));
        // The notice of an update takes its room from the page.
        assert_eq!((whole.page.bottom(), whole.banner), (962.0, Rect::from_min_max(pos2(0.0, 962.0), pos2(1920.0, 1030.0))));

        let fill = hex(0x171d25);
        let out = frame(&context(), vec![], |ui| bars(ui.painter(), &at_1268(true), fill, false, false, true));
        let line = |y: f32| {
            let near = |a: Color32, b: Color32| a.to_array().iter().zip(b.to_array()).all(|(a, b)| a.abs_diff(b) <= 4);
            let color = if y == 91.0 { hex(0x202730) } else { hex(0x303641) };
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.height() == 1.0 && r.rect.top() == y && near(r.fill, color)))
        };
        assert!(line(91.0) && line(1333.0), "under the address bar and over the bottom bar");
    }

    #[test]
    fn the_bell_swings_for_a_third_of_every_five_seconds() {
        assert_eq!([0.0, 0.15, 0.3, 5.15].map(|time| swing(time).round()), [0.0, 16.0, -16.0, 16.0]);
        assert!([1.65, 2.0, 4.9, 6.7].iter().all(|time| swing(*time) == 0.0));
    }

    #[test]
    fn an_address_leads_back_to_its_page() {
        let places = [
            ("hub", "620"), ("hub", "620/screenshots"), ("hub", "620/artwork"), ("hub", "620/news"), ("workshop", "620"), ("workshop_item", "1001"),
            ("guides", "620"), ("discussions", "620"), ("discussions", "620/tradingforum/"), ("discussions", "0/groups/nightowls/discussions/3/"),
            ("group", "nightowls"), ("group", "nightowls/members"), ("group", "103582791429521412/comments"), ("achievements", "620/76561197960265828"),
            ("thread", "https://steamcommunity.com/app/620/discussions/0/3001/"), ("user_files", "76561197960265828/artwork"),
            ("user_files", "76561197960265828/guides"), ("user_files", "76561197960265828/workshop"), ("user_files", "76561197960265828/collections"),
            ("user_files", "76561197960265828/collections/620"), ("user_files", "76561197960265828/screenshots/620"), ("profile", "76561197960265828"),
            ("inventory", "76561197960265828"), ("hub", "620/reviews"), ("hub", "620/broadcasts"), ("market", "search/730/Red Line"),
            ("market", "search/753/?item_class=item_class_2"), ("market", "item/440/Mann Co. Key"), ("workshop", "620/collections"),
            ("workshop", "620/browse?searchtext=two+rooms&requiredtags%5B%5D=Co-op"),
        ];
        let _one = crate::links::WINDOW_IN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        crate::links::use_steam_pages(true);
        for (page, arg) in places {
            let url = address(page, Some(arg), ME).unwrap();
            assert_eq!(hub::route(&url).map(|v| v.to_page()), Some((page.to_owned(), Some(arg.to_owned()))), "{url}");
            assert_eq!(crate::links::in_app(&url), Some((page.to_owned(), Some(arg.to_owned()))), "{url}");
        }
        crate::links::use_web(crate::links::Web { me: ME, ..Default::default() });
        for (page, arg) in [
            ("store", ""), ("store", "app:620"), ("store", "section:specials"), ("store", "section:new_releases"), ("store", "section:coming_soon"), ("store", "search:two words"),
            ("store", "publisher:Valve"), ("store", "results:term=hades&supportedlang=french&category2=22"), ("store", "results:untags=21&vrsupport=401"), ("store", "results:category1=998&publisher=Valve"), ("store", "tag:19"), ("store", "browse"), ("store", "discovery"), ("store", "wishlist"), ("store", "cart"), ("store", "points"), ("store", "points:620"),
            ("store", "charts:"), ("store", "charts:topselling"), ("store", "charts:topsellers/FR/2026-12-15"), ("store", "charts:steamdecktopplayed/pastmonth"),
            ("community_home", ""), ("community_home", "discussions"), ("community_home", "broadcasts"), ("community_home", "friends"), ("community_home", "watch:76561197960265828"),
            ("community", ""), ("community", "invites"), ("community", "players"), ("community", "add"), ("support", ""), ("support", "game:620"), ("achievements", "620"), ("profile", "id:gabe/games"), ("profile", "76561197960265828/groups"),
            ("profile", "76561197960265828/groupscommon"), ("profile", "76561197960265828/reviews"), ("profile", "76561197960265828/cards/570"), ("profile", "76561197960265828/cards/570/foil"), ("profile", "edit/avatar"),
        ] {
            let arg = Some(arg.to_owned()).filter(|arg| !arg.is_empty());
            let url = address(page, arg.as_deref(), ME).unwrap();
            assert_eq!(crate::links::in_app(&url), Some((page.to_owned(), arg)), "{url}");
        }
        crate::links::use_web(Default::default());
        for page in ["library", "downloads", "settings", "screenshots", "servers", "plugin:notes"] {
            assert_eq!(address(page, None, ME), None);
        }
    }

    #[test]
    fn a_click_on_the_address_copies_it() {
        let (ctx, mut state, url) = (context(), State::default(), "https://store.steampowered.com/");
        let (mut copied, mut clicked) = (false, None);
        for events in click(pos2(120.0, 77.0)) {
            let out = frame(&ctx, events, |ui| clicked = clicked.or(address_bar(&mut state, ui, &at_1268(true), url, false)));
            copied |= out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == url));
        }
        assert!(copied && state.copied.is_some() && clicked == Some(Bar::Address));
        // At the right end it leads to the same page of the website, which leads back if it can.
        for (web, own, other) in [(None, false, Some(Bar::Other)), (Some(web_page::Bar::default()), true, Some(Bar::Other)), (Some(web_page::Bar::default()), false, None)] {
            state.web = web;
            let mut clicked = None;
            for events in click(pos2(1220.0, 77.0)) {
                frame(&ctx, events, |ui| clicked = clicked.or(address_bar(&mut state, ui, &at_1268(true), url, own)));
            }
            assert_eq!(clicked, other);
        }
        // A page of the website has a button before it, but not while it loads.
        for (reloads, reload) in [(true, Some(Bar::Reload)), (false, None)] {
            state.web = Some(web_page::Bar { url: url.into(), loading: !reloads, secure: true });
            state.reloads = reloads;
            let mut clicked = None;
            for events in click(pos2(22.0, 77.0)) {
                frame(&ctx, events, |ui| clicked = clicked.or(address_bar(&mut state, ui, &at_1268(true), url, false)));
            }
            assert_eq!(clicked, reload);
        }
    }

    #[test]
    fn a_place_lights_the_tab_that_steam_would() {
        let tab = |page: &str, arg: Option<&str>| tab_of(page, address(page, arg, ME).as_deref(), ME);
        assert_eq!(tab("library", Some("620")), Some("library"));
        assert_eq!(tab("downloads", None), Some("library"));
        assert_eq!(tab("store", Some("cart")), Some("store"));
        assert_eq!(tab("hub", Some("620")), Some("community_home"));
        for (page, arg) in [("profile", None), ("community", None), ("inventory", None), ("community_home", Some("friends"))] {
            assert_eq!(tab(page, arg), Some("profile"), "{page}");
        }
        assert_eq!(tab("profile", Some("76561197960265828")), Some("community_home"), "someone else");
        assert_eq!(tab("settings", None), None, "the last tab stays lit");
        let name = |rest: &str| crate::links::chosen_name(&format!("https://steamcommunity.com/{rest}"));
        assert_eq!([name("id/MissColourz/"), name("id/ada?l=french"), name("id/"), name("profiles/5/")], [Some("misscolourz".into()), Some("ada".into()), None, None]);
    }

    #[test]
    fn a_visit_to_ones_own_profile_leaves_the_community_where_it_was() {
        let (mut state, mut known) = (State::default(), client::State::default());
        let community = (web_page::PAGE.to_owned(), Some("https://steamcommunity.com/market/faq/".to_owned()));
        state.light(Some("community_home"), &community);
        let show = |state: &mut State, known: &client::State, url: &str| {
            let place = (web_page::PAGE.to_owned(), Some(url.to_owned()));
            state.light(tab_of(&place.0, Some(url), ME).filter(|_| unknown_name(known, url).is_none()), &place);
            (state.tab.clone(), state.own)
        };
        let (number, name) = (format!("https://steamcommunity.com/profiles/{ME}/"), "https://steamcommunity.com/id/ShellMe/");
        assert_eq!(show(&mut state, &known, name), ("community_home".into(), false), "nobody knows whose it is");
        assert_eq!(show(&mut state, &known, &number), ("profile".into(), true));
        assert_eq!(show(&mut state, &known, name), ("profile".into(), false));
        crate::links::learn_name("shellme", ME);
        assert_eq!(show(&mut state, &known, name), ("profile".into(), true));
        assert_eq!(state.seen["community_home"], community);
        assert_eq!(state.seen["profile"].1.as_deref(), Some(name));
        // Steam does not know the name: a page of the community all the same.
        known.vanity_ids.insert("shellnobody".into(), Err("no such profile".into()));
        assert_eq!(show(&mut state, &known, "https://steamcommunity.com/id/shellnobody/"), ("community_home".into(), true));
        state.forget_account();
        assert!(state.seen.is_empty() && state.tab.is_empty());
    }

    #[test]
    fn a_step_within_aurora_page_stays_with_aurora_pages() {
        let _one = crate::links::WINDOW_IN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, _asked) = tokio::sync::mpsc::unbounded_channel();
        crate::links::use_web_window(Some(&client::Client::from_sender(tx)));
        let go = |page: &str, arg: &str| Action::Navigate { page: page.into(), arg: Some(arg.into()) };
        for (choice, kept) in [(crate::links::WebPages::Steam, vec!["app:620".to_owned()]), (crate::links::WebPages::Own, vec![])] {
            crate::links::use_web(crate::links::Web { choice, main: true, me: ME });
            // A tab, then what the store asks for: a game, its hub, and something else.
            let mut actions = vec![go("store", "specials"), go("store", "app:620"), go("hub", "620"), Action::ReloadLocal];
            let steps = within(&mut actions, 1, "store");
            assert_eq!(steps.into_iter().filter_map(|step| step.1).collect::<Vec<_>>(), kept);
            assert_eq!(actions.len(), 4 - kept.len());
        }
        crate::links::use_web(Default::default());
        crate::links::use_web_window(None);
    }

    #[test]
    fn the_list_of_a_tab_stays_for_a_moment() {
        let mut list = None;
        assert_eq!(open_list(&mut list, None, 1.0), None);
        assert_eq!(open_list(&mut list, Some("store"), 1.0).as_deref(), Some("store"));
        assert_eq!(open_list(&mut list, None, 9.0).as_deref(), Some("store"), "the pointer had rested on the tab");
        assert_eq!(open_list(&mut list, None, 9.15).as_deref(), Some("store"));
        assert_eq!(open_list(&mut list, Some("library"), 9.16).as_deref(), Some("library"), "the next tab at once");
        assert_eq!(open_list(&mut list, None, 9.2).as_deref(), Some("library"));
        assert_eq!(open_list(&mut list, None, 9.41), None);
    }

    #[test]
    fn the_middle_of_the_bottom_bar_tells_what_the_downloads_do() {
        assert_eq!(summary(0, 0, false), "Manage Downloads");
        assert_eq!(summary(3, 0, false), "Downloads - 3 of 3 finished");
        assert_eq!(summary(1, 1, true), "Downloads Paused - 1 Item Queued");
        assert_eq!(summary(0, 2, true), "Downloads Paused - 2 Items Queued");

        let mut state = client::State::default();
        let mut rects = Vec::new();
        for running in [false, true] {
            if running {
                state.downloads.insert(620, model::DownloadStatus { app_id: 620, phase: model::DownloadPhase::Downloading, ..Default::default() });
            }
            frame(&context(), vec![], |ui| rects.push(downloads(&state, ui, pos2(627.0, 1358.0), 380.0).rect));
        }
        assert!(rects.iter().all(|r| (r.center() - pos2(627.0, 1358.0)).abs().max_elem() <= 0.5), "{rects:?}");
        assert_eq!(rects.last().unwrap().width(), 380.0, "30 % of the window");
    }
}
