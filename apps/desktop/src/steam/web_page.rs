//! A page of Steam's website under Aurora's own tabs. WebKitGTK draws it in a
//! program of its own (`client::web_view`). Here its pixels are shown, and
//! everything that a browser draws around a page: drop-down lists, the menu of
//! the right button, the questions of scripts. The argument of the page is its
//! address.
//!
//! Its pages are steps in Aurora's own history, as in Steam's client, so the
//! arrows go through the library and the store in the order of the visits. The
//! page waits for some minutes when another one is shown, as it was left.
//!
//! When the page cannot be drawn here, it opens in the window for Steam's pages
//! or in the browser, as it does without this file.

use crate::app::SteamApp;
use client::web_view::{Asks, End, FOUND, Input, List, Menu, Question, Seen, View};
use egui::{Color32, CursorIcon, Event, ImeEvent, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect, Response, Sense, TextureHandle, Ui, Vec2, ViewportId, pos2, vec2};
use extensions::{Ctx, Extension, Manifest, PageSpec};
use i18n::t;
use ui::icons;
use ui::steam_style as s;
use std::collections::BTreeSet;
use ui::widgets as w;

pub const PAGE: &str = "web";

/// What the bars of the window show of the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub url: String,
    pub loading: bool,
    pub secure: bool,
}

#[derive(Default)]
pub struct WebPage {
    /// The address to show, until the session was asked for it.
    wanted: Option<String>,
    /// The last one it was asked for.
    asked: String,
    /// An arrow leads to `wanted`: back, or forward.
    turned: Option<bool>,
    /// The page is on its way to this address, since so many loads were over.
    going: Option<(String, u32)>,
    /// Pages that came after one another, see [`Seen::steps`].
    steps: Vec<[String; 2]>,
    /// The keyboard or the menu of the page asks for an arrow: back, or forward.
    arrow: Option<bool>,
    view: Option<View>,
    picture: Option<TextureHandle>,
    /// Width, height and zoom that the page was told, and those of the last frame.
    size: Option<(usize, usize, f32)>,
    measured: Option<(usize, usize, f32)>,
    hands: Hands,
    /// The drop-down list and the row of the keyboard in it.
    list: Option<(List, Option<usize>)>,
    /// What was typed while it is open, and when.
    typed: (String, f64),
    /// The menu of the right button, and whether it was opened already.
    menu: Option<(Menu, bool)>,
    /// The question and the text that is written as an answer.
    question: Option<(Question, String)>,
    find: Option<Find>,
    /// It was drawn since the last tick.
    drawn: bool,
    /// Another page of Aurora is shown.
    away: bool,
    /// The page has the keyboard from the start.
    greeted: bool,
    /// It fills the whole screen.
    full: bool,
    /// Pages cannot be seen here, as was found out before.
    unfit: bool,
    /// Pages were shown, and nothing was asked again since.
    visited: bool,
    /// The profiles among them that Aurora knows, and that of the account after any page of the community.
    profiles: BTreeSet<model::SteamId>,
}

/// The bar that looks for a text on the page.
#[derive(Default)]
struct Find {
    text: String,
    /// Which one of those that were found is shown, from 0.
    at: usize,
    /// The keyboard goes to the field: the bar was just called.
    called: bool,
}

/// What the mouse and the keyboard do on the page right now.
#[derive(Default)]
struct Hands {
    /// The buttons that went down on the page, in the bits of GDK.
    buttons: u32,
    /// The pointer is on the page, and where.
    inside: bool,
    at: [f32; 2],
    focus: bool,
}

impl Extension for WebPage {
    fn manifest(&self) -> Manifest {
        Manifest { id: PAGE, name: "Steam's website", author: "Aurora", description: "Pages of Steam's website inside the window", core: true, ..Manifest::DEFAULT }
    }

    fn pages(&self) -> Vec<PageSpec> {
        vec![PageSpec::new(PAGE, "Steam's website", icons::GLOBE).hidden().order(956)]
    }

    fn on_navigate(&mut self, _page: &str, arg: Option<&str>) {
        (self.wanted, self.turned) = (arg.map(String::from), None);
    }

    fn page(&mut self, _page: &str, ui: &mut Ui, ctx: &mut Ctx) {
        self.drawn = true;
        let area = ui.available_rect_before_wrap();
        let was_away = std::mem::take(&mut self.away);
        if self.view.as_ref().is_some_and(|view| was_away && view.seen().end.is_some()) {
            self.start_again();
        } else if was_away {
            self.greeted = false;
            self.say(Input::Show(true));
        }
        if let Some(url) = self.wanted.take() {
            self.show_address(ui.ctx(), url, was_away, ctx);
        }
        self.hear(ui.ctx());
        let Some(view) = &self.view else { return };
        self.visited = true;
        let me = ctx.state.steam_id;
        self.profiles.extend(self.whose(me).filter(|id| *id == me || ctx.state.profiles.contains_key(id)));
        let seen = view.seen();
        let title = seen.full.then(|| seen.title.clone());
        drop(seen);
        let changed = std::mem::replace(&mut self.full, title.is_some()) != title.is_some();
        // The window that shows the page now gets the keyboard.
        self.greeted &= !changed;
        let Some(title) = title else { return self.show(ui, area) };
        ui.painter().rect_filled(area, 0, Color32::BLACK);
        let builder = egui::ViewportBuilder::default().with_title(title).with_decorations(false).with_taskbar(false).with_fullscreen(true);
        ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("web-fullscreen"), builder, |ui, _| {
            if changed {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let screen = ui.max_rect();
            ui.painter().rect_filled(screen, 0, Color32::BLACK);
            self.show(ui, screen);
            if ui.input(|i| i.viewport().close_requested()) {
                self.say(Input::Key { down: true, key: ESCAPE, held: 0 });
                self.say(Input::Key { down: false, key: ESCAPE, held: 0 });
                self.leave_full_screen();
            }
        });
    }

    /// The page pauses while another one is shown. The program that draws it
    /// ends by itself after some minutes, see [`Input::Show`].
    fn tick(&mut self, ctx: &mut Ctx) {
        if std::mem::take(&mut self.drawn) {
            return;
        }
        if std::mem::take(&mut self.visited) && ctx.state.steam_id != 0 {
            // What was changed on the page shows on Aurora's own ones as well.
            let profiles = std::mem::take(&mut self.profiles).into_iter().collect();
            ctx.send(client::Command::WebPageLeft { profiles, language: i18n::language().steam_name().into() });
        }
        if self.view.is_none() {
            return;
        }
        if !std::mem::replace(&mut self.away, true) {
            self.say(Input::Show(false));
        }
        if self.view.as_ref().is_some_and(|view| view.seen().end.is_some()) {
            self.start_again();
        }
    }

    fn as_any(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

fn reach<R>(app: &mut SteamApp, f: impl FnOnce(&mut WebPage) -> R) -> Option<R> {
    let env = extensions::Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions: &mut Vec::new() };
    app.registry.with_ext::<WebPage, _>(PAGE, env, |page, _| f(page))
}

/// The page when it is the one on screen.
pub fn with<R>(app: &mut SteamApp, f: impl FnOnce(&mut WebPage) -> R) -> Option<R> {
    if app.prefs.page == PAGE { reach(app, f) } else { None }
}

/// Whether pages of the website can be seen in the main window, as far as is known.
pub fn can_show(app: &mut SteamApp) -> bool {
    reach(app, |page| !page.unfit).unwrap_or(false)
}

/// One of the arrows has just led to this page. The click on it leaves the keyboard with the page.
pub fn turned(app: &mut SteamApp, back: bool) {
    with(app, |page| (page.turned, page.greeted) = (Some(back), false));
}

/// The pointer is on a page of the website.
pub fn under_pointer(app: &mut SteamApp) -> bool {
    with(app, |page| page.hands.inside && page.is_there()).unwrap_or(false)
}

/// Without the page of the account that has gone: the store follows once somebody is signed in, see [`follow`].
pub fn forget_account(app: &mut SteamApp) {
    reach(app, |page| *page = WebPage { unfit: page.unfit, ..WebPage::default() });
}

/// End the program that draws the page. It takes several hundred megabytes.
pub fn end(app: &mut SteamApp) {
    reach(app, |page| {
        if page.view.is_some() {
            page.start_again();
        }
    });
}

type Places = Vec<(String, Option<String>)>;

/// Make the pages that were visited steps in the history of Aurora. `place`: where
/// the page is after them.
fn visit(back: &mut Places, forward: &mut Places, arg: &mut Option<String>, steps: Vec<[String; 2]>, place: Option<String>) {
    for [from, to] in steps {
        *arg = Some(from);
        super::shell::step(back, forward, PAGE, arg, Some(to), true);
    }
    // It may be back where it was: a script did that, or an address was not for this page.
    if place.is_some() {
        super::shell::step(back, forward, PAGE, arg, place, false);
    }
}

/// Take over where the page went, and do what it asks of Aurora. Call it after
/// the page was drawn.
pub fn follow(app: &mut SteamApp) {
    let news = with(app, |page| (std::mem::take(&mut page.steps), page.place(), page.arrow.take(), page.is_over(), page.asked.is_empty() && !page.unfit));
    let Some((steps, place, arrow, over, fresh)) = news else { return };
    visit(&mut app.back, &mut app.forward, &mut app.current_arg, steps, place);
    // Before the sign-in is over nobody knows yet whether the website can be shown.
    if over && app.state.phase == client::state::Phase::LoggedIn {
        // What was visited before it would only open in the window as well. A closed page
        // is no place to go back to either.
        while app.back.last().is_some_and(|(page, _)| page == PAGE) || !app.back.is_empty() && !crate::parental::leads(&app.state, &app.back) {
            app.back.pop();
        }
        if app.back.is_empty() && !crate::parental::leads(&app.state, &[("store".into(), None)]) {
            app.leave_page();
        } else if app.back.is_empty() {
            // Aurora was closed on this page: the store that was chosen. After a
            // page that could not be shown, its own.
            if fresh { app.navigate("store".into(), None) } else { app.open_page("store".into(), None) }
            app.back.pop();
        } else {
            app.go_back();
            app.forward.pop();
        }
    } else if let Some(back) = arrow {
        if back { app.go_back() } else { app.go_forward() }
    }
}

impl WebPage {
    pub fn bar(&self) -> Bar {
        let Some(view) = &self.view else { return Bar::default() };
        let seen = view.seen();
        match &seen.lost {
            Some(url) => Bar { url: url.clone(), loading: seen.loading, secure: false },
            None => Bar { url: seen.url.clone(), loading: seen.loading, secure: seen.secure },
        }
    }

    /// The address for the history of Aurora. None while the page is on its way to another one.
    fn place(&mut self) -> Option<String> {
        let url = Some(self.bar().url).filter(|url| !url.is_empty())?;
        let mut seen = self.view.as_ref()?.seen();
        for [from, to] in std::mem::take(&mut seen.led) {
            crate::links::led(&from, &to);
        }
        if let Some((to, loads)) = &self.going
            && *to != url
            && (seen.loading || seen.loads == *loads)
        {
            return None;
        }
        // Whose name this is may be told right after it. It can be that of the account,
        // whose own profile stays open when Family View has closed those of others.
        if seen.loading && crate::links::chosen_name(&url).is_some() && crate::links::by_number(&url).is_none() {
            return None;
        }
        drop(seen);
        self.going = None;
        Some(url)
    }

    /// The profile that is shown, or else that of the account. `None`: not a page of the community.
    fn whose(&self, me: model::SteamId) -> Option<model::SteamId> {
        let url = self.bar().url;
        let url = crate::links::by_number(&url).unwrap_or(url);
        let path = url.strip_prefix("https://steamcommunity.com/")?;
        Some(path.strip_prefix("profiles/").and_then(|rest| rest.split('/').next()?.parse().ok()).unwrap_or(me))
    }

    /// There is nothing to show: Aurora was closed on this page, the page has
    /// closed itself, or it opens in a window.
    fn is_over(&self) -> bool {
        self.view.is_none() && self.wanted.is_none()
    }

    /// The page shows, and not the notice that no server answers.
    fn is_there(&self) -> bool {
        self.view.as_ref().is_some_and(|view| view.seen().lost.is_none())
    }

    /// Something in the row of the address was clicked, which leaves the keyboard with the page.
    pub fn bar_clicked(&mut self, reload: bool) {
        self.greeted = false;
        if !reload {
            return;
        }
        let lost = self.view.as_ref().and_then(|view| view.seen().lost.clone());
        match lost {
            Some(url) => self.wanted = Some(url),
            None => self.say(Input::Reload),
        }
    }

    /// Without the program that draws the page. Its address stays, for the next one.
    fn start_again(&mut self) {
        // Before anything of the page has come, only the session was asked for it.
        let url = self.wanted.take().into_iter().chain([self.bar().url, self.asked.clone()]).find(|url| !url.is_empty());
        *self = Self { wanted: url, unfit: self.unfit, visited: self.visited, profiles: std::mem::take(&mut self.profiles), ..Self::default() };
    }

    /// The page does so by itself after Escape, but not one that hangs.
    fn leave_full_screen(&self) {
        if let Some(view) = &self.view {
            view.seen().full = false;
        }
    }

    /// Go to `url`: to the page that shows, to one of its history or to a new one.
    fn show_address(&mut self, ctx: &egui::Context, url: String, was_away: bool, cx: &mut Ctx) {
        let turned = self.turned.take();
        // What was clicked to come here gives the keyboard back.
        self.greeted = false;
        let Some(view) = &self.view else { return self.open(ctx, &url, cx) };
        let mut seen = view.seen();
        let (shown, lost, loads) = (seen.url == url, seen.lost.clone(), seen.loads);
        let Some(back) = turned.filter(|_| lost.as_ref() != Some(&url)) else {
            drop(seen);
            // The same address again only for a page that did not come.
            if !shown || lost.is_some() {
                self.open(ctx, &url, cx);
            }
            return;
        };
        // Away from the notice that no server answers: the page before it is still there.
        seen.lost = None;
        drop(seen);
        if !(shown && (was_away || lost.is_some())) {
            view.say(Input::Go { back, url: &url });
            self.going = Some((url, loads));
        }
    }

    pub fn say(&self, what: Input) {
        if let Some(view) = &self.view {
            view.say(what);
        }
    }

    fn open(&mut self, ctx: &egui::Context, url: &str, cx: &mut Ctx) {
        let Some(url) = crate::links::validate_http_url(url).filter(client::web_window::is_steam_page) else {
            return;
        };
        if self.unfit {
            return self.give_up("it was not seen before", url.as_str());
        }
        if self.view.is_none() {
            let ctx = ctx.clone();
            match View::new(move || ctx.request_repaint_of(ViewportId::ROOT)) {
                Ok(view) => self.view = Some(view),
                Err(e) => {
                    self.unfit = true;
                    return self.give_up(&e.to_string(), url.as_str());
                }
            }
        }
        self.asked = url.to_string();
        if let Some(view) = &self.view {
            self.going = Some((self.asked.clone(), view.seen().loads));
            cx.send(client::Command::OpenWebView { door: view.door(), page: crate::links::web_page(url) });
        }
    }

    /// The page goes to the window for Steam's pages, or to the browser.
    fn give_up(&mut self, why: &str, url: &str) {
        tracing::warn!("a page of Steam cannot be drawn in Aurora's window: {why}");
        crate::links::open_in_window(url);
        self.view = None;
    }

    /// Take what the page wants to be done outside of it.
    fn hear(&mut self, ctx: &egui::Context) {
        let Some(view) = &self.view else { return };
        let mut seen = view.seen();
        let (menu, question, copied) = (seen.menu.take(), seen.question.take(), seen.copied.take());
        self.steps.append(&mut seen.steps);
        let (end, url) = (seen.end.take(), Some(seen.url.clone()).filter(|url| !url.is_empty()).unwrap_or(self.asked.clone()));
        if self.list.as_ref().map(|(list, _)| list) != seen.list.as_ref() {
            self.list = seen.list.clone().map(|list| (list, None));
            self.typed = Default::default();
        }
        drop(seen);
        self.menu = menu.map(|menu| (menu, false)).or(self.menu.take());
        if let Some(question) = question {
            let there = question.there.clone();
            self.question = Some((question, there));
        }
        if let Some(text) = copied {
            ctx.copy_text(text);
        }
        match end {
            Some(End::Closed) => self.view = None,
            Some(End::Failed(why)) => self.give_up(&why, &url),
            Some(End::Unseen(why)) => {
                self.unfit = true;
                self.give_up(&why, &url);
            }
            Some(End::Again) => {
                self.start_again();
                ctx.request_repaint();
            }
            None => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, area: Rect) {
        let scale = ui.pixels_per_point();
        // Whole pixels, or the letters of the page would blur.
        let (min, max) = ((area.min.to_vec2() * scale).round(), (area.max.to_vec2() * scale).round());
        let size = ((max.x - min.x).max(1.0) as usize, (max.y - min.y).max(1.0) as usize, scale);
        let origin = (min / scale).to_pos2();
        // Coming from a page without the row of the address, the first frame has another
        // height. The website would have to arrange itself twice for that.
        let lasts = self.size.is_none() || self.measured == Some(size);
        self.measured = Some(size);
        if self.size != Some(size) && lasts {
            self.size = Some(size);
            self.say(Input::Size { width: size.0, height: size.1, zoom: scale });
        } else if self.size != Some(size) {
            ui.ctx().request_repaint();
        }
        self.take_pixels(ui.ctx());

        let resp = ui.interact(area, ui.scope_id().with("web-page"), Sense::click_and_drag());
        let title = self.view.as_ref().map(|view| view.seen().title.clone()).unwrap_or_default();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::WebView, true, &title));
        if let Some(picture) = &self.picture {
            let at = Rect::from_min_size(origin, picture.size_vec2() / scale);
            ui.painter().with_clip_rect(area).image(picture.id(), at, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            s::busy_ring(ui, area.center(), 24.0, 4.0);
        }
        if resp.has_focus() {
            if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F)) {
                self.find.get_or_insert_default().called = true;
            }
            for (key, back) in [(Key::ArrowLeft, true), (Key::ArrowRight, false)] {
                if ui.input_mut(|i| i.consume_key(Modifiers::ALT, key)) {
                    self.arrow = Some(back);
                }
            }
        }
        let to_page = |at: Pos2| ((at - origin) * scale).into();
        self.listen(ui, &resp, to_page);
        let seen = self.view.as_ref().map(|view| Seen::clone(&view.seen())).unwrap_or_default();
        let on_screen = |[x, y, width, height]: [i32; 4]| Rect::from_min_size(origin + vec2(x as f32, y as f32) / scale, vec2(width as f32, height as f32) / scale);

        if resp.contains_pointer() && self.is_there() {
            ui.ctx().set_cursor_icon(cursor(&seen.cursor));
        }
        if !seen.hint.is_empty() && self.is_there() && self.menu.is_none() && self.list.is_none() {
            egui::Tooltip::for_enabled(&resp).at_pointer().show(|ui| ui.label(&seen.hint));
        }
        if let Some(caret) = seen.caret.filter(|_| resp.has_focus()) {
            let caret = on_screen(caret);
            // An input method must not learn a password.
            let purpose = if seen.secret { egui::IMEPurpose::Password } else { Default::default() };
            ui.output_mut(|o| o.ime = Some(egui::output::IMEOutput { purpose, rect: area, cursor_rect: caret, should_interrupt_composition: false }));
        }
        if let Some(url) = &seen.lost
            && server_is_lost(ui, area)
        {
            self.wanted = Some(url.clone());
            self.greeted = false;
        }
        self.find_bar(ui, &resp, area, seen.found);
        self.drop_down(ui, &resp, on_screen);
        self.context_menu(ui, &resp, origin, scale, &seen);
        self.ask(ui.ctx(), &seen.url);
    }

    fn take_pixels(&mut self, ctx: &egui::Context) {
        let Some((frame, pixels)) = self.view.as_ref().and_then(View::frame) else { return };
        let part = egui::ColorImage::from_rgba_premultiplied(frame.size, &pixels);
        let options = egui::TextureOptions::NEAREST;
        let whole = frame.size == frame.page;
        match &mut self.picture {
            Some(picture) if whole => picture.set(part, options),
            Some(picture) if picture.size() == frame.page => picture.set_partial(frame.at, part, options),
            _ => {
                let mut picture = ctx.load_texture("web-page", if whole { part.clone() } else { egui::ColorImage::filled(frame.page, Color32::BLACK) }, options);
                if !whole {
                    picture.set_partial(frame.at, part, options);
                }
                self.picture = Some(picture);
            }
        }
    }

    /// Pass on what the mouse and the keyboard do.
    fn listen(&mut self, ui: &Ui, resp: &Response, to_page: impl Fn(Pos2) -> [f32; 2]) {
        let open = self.list.is_some() || self.menu.is_some() || self.question.is_some() || !self.is_there();
        if ui.input(|i| i.pointer.any_pressed()) && resp.contains_pointer() || !std::mem::replace(&mut self.greeted, true) {
            resp.request_focus();
        }
        let all = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, all));
        let (events, held, active) = ui.input(|i| (i.events.clone(), i.modifiers, i.focused));
        let focus = resp.has_focus() && active;
        let Some(view) = &self.view else { return };
        if std::mem::replace(&mut self.hands.focus, focus) != focus {
            view.say(Input::Focus(focus));
        }
        let over = resp.contains_pointer() && !open;
        if let Some(at) = ui.input(|i| i.pointer.latest_pos()) {
            self.hands.at = to_page(at);
        }
        let mut escape = false;
        self.hands.pass(&events, held, over, focus && !open, to_page, &mut |what| {
            escape |= matches!(what, Input::Key { key: ESCAPE, .. });
            view.say(what);
        });
        if escape {
            self.leave_full_screen();
        }
    }

    /// Ctrl+F opens it in the corner of the page, as in Steam's client. Escape closes it.
    fn find_bar(&mut self, ui: &mut Ui, page: &Response, area: Rect, found: usize) {
        let Some(find) = &mut self.find else { return };
        let rect = Rect::from_min_size(area.right_top() - vec2(350.0, 0.0), vec2(330.0, 42.0));
        let (mut say, mut open) = (None, true);
        egui::Area::new(page.id.with("find")).order(egui::Order::Foreground).fixed_pos(rect.min).show(ui.ctx(), |ui| {
            let (rect, _) = ui.allocate_exact_size(rect.size(), Sense::click());
            ui.painter().rect_filled(rect, 0, s::hex(0x0e141b));
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(5.0)).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let ui = &mut ui;
            ui.spacing_mut().item_spacing.x = 5.0;
            let field = s::field_sized(ui, &mut find.text, vec2(144.0, 32.0));
            if std::mem::take(&mut find.called) {
                field.request_focus();
            }
            if field.changed() {
                find.at = 0;
                say = Some(Input::Find(&find.text));
            }
            let shown = if find.text.is_empty() { 0 } else { found };
            let more = if shown == FOUND { "+" } else { "" };
            let (count, _) = ui.allocate_exact_size(vec2(60.0, 32.0), Sense::hover());
            s::line(ui.painter(), count.center(), egui::Align::Center, &format!("{}/{shown}{more}", (find.at + 1).min(shown)), w::font(12.0), Color32::WHITE);
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if s::icon_button(ui, icons::CARET_UP, t!("Previous"), false, 0, 32.0).clicked() && shown > 0 {
                find.at = (find.at + shown - 1) % shown;
                say = Some(Input::FindPrevious);
            }
            if (s::icon_button(ui, icons::CARET_DOWN, t!("Next"), false, 0, 32.0).clicked() || enter) && shown > 0 {
                find.at = (find.at + 1) % shown;
                say = Some(Input::FindNext);
            }
            if enter {
                field.request_focus();
            }
            let escape = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            if s::icon_button(ui, icons::X, t!("Close find bar"), false, 0, 32.0).clicked() || escape {
                (say, open) = (Some(Input::Find("")), false);
            }
        });
        if let (Some(say), Some(view)) = (say, &self.view) {
            view.say(say);
        }
        if !open {
            self.find = None;
            page.request_focus();
        }
    }

    /// The list of a field, under it. The page waits until an entry is picked or it is closed.
    fn drop_down(&mut self, ui: &mut Ui, page: &Response, on_screen: impl Fn([i32; 4]) -> Rect) {
        /// The most rows that show at once.
        const ROWS: f32 = 20.0;
        let Some((list, row)) = &mut self.list else { return };
        let field = ui.interact(on_screen(list.field), ui.scope_id().with("web-field"), Sense::hover());
        let popup = egui::Popup::default_response_id(&field);
        if row.is_none() {
            *row = list.entries.iter().position(|entry| entry.chosen).or(Some(0));
            egui::Popup::open_id(ui.ctx(), popup);
        }
        let can = |at: &usize| list.entries.get(*at).is_some_and(|entry| entry.enabled);
        let at = row.unwrap_or(0);
        let (enter, tab) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Tab)));
        let (last, step) = (list.entries.len().saturating_sub(1), ROWS as usize);
        let next = ui.input(|i| match () {
            () if i.key_pressed(Key::ArrowDown) => (at + 1..=last).find(can),
            () if i.key_pressed(Key::ArrowUp) => (0..at).rev().find(can),
            () if i.key_pressed(Key::PageDown) => (at + 1..=last.min(at + step)).rev().find(can),
            () if i.key_pressed(Key::PageUp) => (at.saturating_sub(step)..at).find(can),
            () if i.key_pressed(Key::End) => (at + 1..=last).rev().find(can),
            () if i.key_pressed(Key::Home) => (0..at).find(can),
            () => typed_row(i, &mut self.typed, &list.entries, at),
        });
        *row = next.or(*row);
        let mut picked = (enter || tab).then_some(at).filter(can);

        let sizes = s::List::SHELF;
        let window = ui.ctx().content_rect();
        let room = (field.rect.top() - window.top()).max(window.bottom() - field.rect.bottom());
        let most = (room - 4.0 - 2.0 * sizes.pad[1] as f32).clamp(sizes.row, ROWS * sizes.row);
        let shown = s::drop_list(&field, sizes, |ui| {
            egui::ScrollArea::vertical().max_height(most).show(ui, |ui| {
                for (n, entry) in list.entries.iter().enumerate() {
                    let sizes = s::List { indent: sizes.indent + if entry.inside { 14.0 } else { 0.0 }, ..sizes };
                    let resp = ui.add_enabled_ui(entry.enabled, |ui| s::drop_row(ui, sizes, &entry.text, *row == Some(n))).inner;
                    if *row == Some(n) && next.is_some() {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        picked = Some(n);
                    }
                }
            });
        });
        if picked.is_some() || shown.is_none() || ui.input(|i| i.key_pressed(Key::Escape)) {
            egui::Popup::close_id(ui.ctx(), popup);
            self.list = None;
            if let Some(view) = &self.view {
                view.seen().list = None;
                view.say(Input::Pick(picked));
            }
            page.request_focus();
        }
    }

    /// The entries of Steam's client, for what is under the pointer.
    fn context_menu(&mut self, ui: &mut Ui, resp: &Response, origin: Pos2, scale: f32, seen: &Seen) {
        let id = resp.id.with("menu");
        let Some((menu, opened)) = &mut self.menu else { return };
        if !std::mem::replace(opened, true) {
            egui::Popup::open_id(ui.ctx(), id);
        }
        let menu = menu.clone();
        let at = origin + Vec2::from(menu.at) / scale;
        let ctx = ui.ctx().clone();
        let mut clicked = false;
        let popup = egui::Popup::new(id, ctx.clone(), at, resp.layer_id).kind(egui::PopupKind::Menu).open_memory(None).frame(egui::Frame::popup(ui.style())).gap(0.0);
        let shown = popup.show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut entry = |ui: &mut Ui, label: &str, enabled: bool| {
                let hit = ui.add_enabled_ui(enabled, |ui| s::menu_item(ui, label)).inner.clicked();
                clicked |= hit;
                hit
            };
            if menu.selection {
                if entry(ui, t!("Copy|steam"), true) {
                    self.say(Input::Copy);
                }
            } else if let Some(link) = &menu.link {
                if entry(ui, t!("Open link in new tab"), true) {
                    crate::links::open_in_window(link);
                }
                if entry(ui, t!("Copy link address"), true) {
                    ctx.copy_text(link.clone());
                }
            } else if menu.field {
                if entry(ui, t!("Paste"), true) {
                    // The clipboard comes back as if Ctrl+V was pressed.
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                }
            } else {
                if entry(ui, t!("Back|page"), seen.back) {
                    self.arrow = Some(true);
                }
                if entry(ui, t!("Forward|page"), seen.forward) {
                    self.arrow = Some(false);
                }
                if entry(ui, t!("Reload|steam"), true) {
                    self.say(Input::Reload);
                }
                if entry(ui, t!("Copy page URL|steam"), true) {
                    ctx.copy_text(seen.url.clone());
                }
            }
        });
        if clicked || shown.is_none() {
            egui::Popup::close_id(ui.ctx(), id);
            self.menu = None;
            resp.request_focus();
        }
    }

    /// What a script of the page asks. Steam's client has the same dialog.
    fn ask(&mut self, ctx: &egui::Context, url: &str) {
        let Some((question, answer)) = &mut self.question else { return };
        let site = reqwest::Url::parse(url).ok().and_then(|url| url.host_str().map(String::from)).unwrap_or_default();
        let modal = w::modal(ctx, egui::Id::unique("steam-web-question")).show(ctx, |ui| {
            ui.set_width(s::dialog_width(ui.ctx(), 452.0));
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            s::dialog_body(ui, |ui| {
                s::dialog_title(ui, &t!("{site} says", site = site), false);
                s::dialog_text(ui, &question.text);
            });
            let mut enter = false;
            if question.asks == Asks::Text {
                ui.add_space(12.0);
                let field = s::input(ui, answer, "", ui.available_width(), false);
                w::autofocus(&field, true);
                enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            }
            let buttons = [(t!("OK"), s::Look::Blue, true), (t!("Cancel"), s::Look::Grey, true)];
            let buttons = if question.asks == Asks::Nothing { &buttons[..1] } else { &buttons };
            let picked = s::dialog_choice(ui, buttons, (question.asks != Asks::Text).then_some(0));
            if enter { Some(0) } else { picked }
        });
        if let Some(picked) = modal.inner.or(modal.should_close().then_some(1)) {
            let answer = std::mem::take(answer);
            self.say(Input::Answer(picked == 0, &answer));
            self.question = None;
            // In the next frame: the dialog still keeps the keyboard from everything else.
            self.greeted = false;
        }
    }
}

/// Steam's page for an address where no server answers, without its drawings.
/// True when its button was clicked.
fn server_is_lost(ui: &mut Ui, area: Rect) -> bool {
    let reach = area.size().length() / 2.0;
    let light = |p: Pos2| w::mix(s::hex(0x2a3d52), s::hex(0x1b2838), (p.distance(area.center()) / reach).min(1.0));
    ui.painter().add(s::shaded(area, 24, 24, 0.0, light));
    let text = t!("The server doesn't answer. Make sure that your internet connection works.").to_owned();
    let mut job = egui::text::LayoutJob::simple(text, w::font_medium(26.0), Color32::WHITE, (area.width() - 48.0).min(472.0));
    job.halign = egui::Align::Center;
    let text = ui.painter().layout_job(job);
    let top = area.center().y - (text.size().y + 28.0 + 32.0) / 2.0;
    let button = Rect::from_min_size(pos2(area.center().x - 100.0, top + text.size().y + 28.0), vec2(200.0, 32.0));
    ui.painter().galley(pos2(area.center().x, top), text, Color32::WHITE);
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(button).layout(egui::Layout::top_down(egui::Align::Center)));
    s::button_sized(ui, t!("Retry"), s::Look::Blue, 32.0, 14.0, 120.0).clicked()
}

/// The entry that begins with what was typed within a second of each other. The
/// same letter again leads to the next one that begins with it.
fn typed_row(i: &egui::InputState, typed: &mut (String, f64), entries: &[client::web_view::Entry], at: usize) -> Option<usize> {
    let letters: String = i.events.iter().filter_map(|event| if let Event::Text(text) = event { Some(text.to_lowercase()) } else { None }).collect();
    if letters.is_empty() {
        return None;
    }
    if i.time - typed.1 > 1.0 {
        typed.0.clear();
    }
    typed.0 += &letters;
    typed.1 = i.time;
    let first = typed.0.chars().next()?;
    let same = typed.0.chars().all(|c| c == first);
    let wanted = if same { first.to_string() } else { typed.0.clone() };
    let from = at + usize::from(same);
    (from..entries.len()).chain(0..from.min(entries.len())).find(|n| entries[*n].enabled && entries[*n].text.trim_start().to_lowercase().starts_with(&wanted))
}

const ESCAPE: u32 = 0xff1b;

/// The keys that are held, in the bits of GDK.
fn held_keys(held: Modifiers) -> u32 {
    u32::from(held.shift) | u32::from(held.ctrl) << 2 | u32::from(held.alt) << 3
}

/// The number that GDK gives to a key. A letter alone comes as text instead.
fn keyval(key: Key, held: Modifiers) -> Option<u32> {
    Some(match key {
        Key::Backspace => 0xff08,
        Key::Tab if held.shift => 0xfe20,
        Key::Tab => 0xff09,
        Key::Enter => 0xff0d,
        Key::Escape => ESCAPE,
        Key::Home => 0xff50,
        Key::ArrowLeft => 0xff51,
        Key::ArrowUp => 0xff52,
        Key::ArrowRight => 0xff53,
        Key::ArrowDown => 0xff54,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::End => 0xff57,
        Key::Insert => 0xff63,
        Key::Delete => 0xffff,
        _ if Key::F1 <= key && key <= Key::F12 => 0xffbe + (key as u32 - Key::F1 as u32),
        _ if !held.ctrl && !held.alt => return None,
        Key::Space => 0x20,
        _ => match key.symbol_or_name().as_bytes() {
            [c] if held.shift => u32::from(*c),
            [c] => u32::from(c.to_ascii_lowercase()),
            _ => return None,
        },
    })
}

fn cursor(name: &str) -> CursorIcon {
    match name {
        "pointer" => CursorIcon::PointingHand,
        "text" => CursorIcon::Text,
        "vertical-text" => CursorIcon::VerticalText,
        "wait" => CursorIcon::Wait,
        "progress" => CursorIcon::Progress,
        "help" => CursorIcon::Help,
        "crosshair" => CursorIcon::Crosshair,
        "cell" => CursorIcon::Cell,
        "move" => CursorIcon::Move,
        "all-scroll" => CursorIcon::AllScroll,
        "not-allowed" => CursorIcon::NotAllowed,
        "no-drop" => CursorIcon::NoDrop,
        "grab" => CursorIcon::Grab,
        "grabbing" => CursorIcon::Grabbing,
        "copy" => CursorIcon::Copy,
        "alias" => CursorIcon::Alias,
        "col-resize" => CursorIcon::ResizeColumn,
        "row-resize" => CursorIcon::ResizeRow,
        "ew-resize" => CursorIcon::ResizeHorizontal,
        "ns-resize" => CursorIcon::ResizeVertical,
        "nesw-resize" => CursorIcon::ResizeNeSw,
        "nwse-resize" => CursorIcon::ResizeNwSe,
        "zoom-in" => CursorIcon::ZoomIn,
        "zoom-out" => CursorIcon::ZoomOut,
        "none" => CursorIcon::None,
        _ => CursorIcon::Default,
    }
}

impl Hands {
    /// Say these events to the page. `over`: the pointer is on it and nothing
    /// lies between. The buttons at the side of a mouse belong to the window.
    fn pass(&mut self, events: &[Event], held: Modifiers, over: bool, focus: bool, to_page: impl Fn(Pos2) -> [f32; 2], say: &mut dyn FnMut(Input)) {
        let mut moved = None;
        let keys = held_keys(held);
        for event in events {
            if !matches!(event, Event::PointerMoved(_))
                && let Some(at) = moved.take()
            {
                say(Input::Move { at: to_page(at), held: keys | self.buttons });
            }
            match event {
                Event::PointerMoved(at) if over || self.buttons != 0 => {
                    self.inside = true;
                    moved = Some(*at);
                }
                Event::PointerButton { pos, button, pressed, modifiers } => {
                    let (button, bit) = match button {
                        PointerButton::Primary => (1, 1 << 8),
                        PointerButton::Middle => (2, 1 << 9),
                        PointerButton::Secondary => (3, 1 << 10),
                        _ => continue,
                    };
                    let known = self.buttons & bit != 0;
                    if if *pressed { over && !known } else { known } {
                        say(Input::Button { down: *pressed, button, at: to_page(*pos), held: held_keys(*modifiers) | self.buttons });
                        self.buttons ^= bit;
                    }
                }
                Event::MouseWheel { unit, delta, modifiers, .. } if over => {
                    // GTK has 10 of the desktop's units in a notch. The setting for the
                    // wheel makes Aurora's own pages go twice as far, unless it is changed.
                    let notches = *delta / crate::app::SCROLL_SPEED * match unit {
                        MouseWheelUnit::Point => -0.1,
                        MouseWheelUnit::Line => -1.0,
                        MouseWheelUnit::Page => -10.0,
                    };
                    say(Input::Wheel { at: self.at, by: notches.into(), held: held_keys(*modifiers) | self.buttons });
                }
                Event::Key { key, pressed, modifiers, .. } if focus => {
                    if let Some(key) = keyval(*key, *modifiers) {
                        say(Input::Key { down: *pressed, key, held: held_keys(*modifiers) });
                    }
                }
                Event::Text(text) if focus => say(Input::Text(text)),
                Event::Copy if focus => say(Input::Copy),
                Event::Cut if focus => say(Input::Cut),
                Event::Paste(text) if focus => say(Input::Paste(text)),
                Event::Ime(ImeEvent::Preedit { text, active_range_chars }) if focus => {
                    say(Input::Preedit(active_range_chars.as_ref().map_or(text.chars().count(), |range| range.end), text));
                }
                Event::Ime(ImeEvent::Commit(text)) if focus => say(Input::Commit(text)),
                _ => {}
            }
        }
        if let Some(at) = moved {
            say(Input::Move { at: to_page(at), held: keys | self.buttons });
        }
        if self.inside && !over && self.buttons == 0 {
            self.inside = false;
            say(Input::Out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the page hears of these events, when it begins at 10, 92 on a screen of scale 2.
    fn said(hands: &mut Hands, events: &[Event], over: bool, focus: bool) -> Vec<String> {
        let mut lines = Vec::new();
        hands.pass(events, Modifiers::NONE, over, focus, |at| ((at - pos2(10.0, 92.0)) * 2.0).into(), &mut |what| lines.push(what.to_string()));
        lines
    }

    fn press(at: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    #[test]
    fn the_mouse_reaches_the_page_and_nothing_beside_it() {
        let (a, b) = (pos2(20.0, 100.0), pos2(30.0, 102.0));
        let hands = &mut Hands::default();
        // Of many places in one frame only the last one counts, and it comes before the click.
        let events = [Event::PointerMoved(a), Event::PointerMoved(b), press(b, PointerButton::Primary, true)];
        assert_eq!(said(hands, &events, true, false), ["MOVE 40 20 0", "PRESS 1 40 20 0"]);
        // A pull goes on outside of the page, with the button down. Then the pointer is gone.
        assert_eq!(said(hands, &[Event::PointerMoved(a), press(a, PointerButton::Primary, false)], false, false), ["MOVE 20 16 256", "RELEASE 1 20 16 256", "OUT"]);
        // A click beside the page, or on a list over it, is none for the page.
        assert_eq!(said(hands, &[Event::PointerMoved(a), press(a, PointerButton::Primary, true), press(a, PointerButton::Primary, false)], false, false), [""; 0]);
        // These two go back and forward in the window.
        assert_eq!(said(hands, &[press(a, PointerButton::Extra1, true)], true, false), [""; 0]);
        hands.at = [40.0, 20.0];
        let wheel = |unit, y| Event::MouseWheel { unit, delta: vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Modifiers::SHIFT };
        // The settings have already doubled what the desktop says.
        assert_eq!(said(hands, &[wheel(MouseWheelUnit::Line, -2.0), wheel(MouseWheelUnit::Point, 30.0)], true, false), ["WHEEL 40 20 -0 1 1", "WHEEL 40 20 -0 -1.5 1"]);
    }

    #[test]
    fn the_keyboard_reaches_the_page_while_it_has_it() {
        let ctrl = Modifiers::CTRL;
        let events = [
            // The letter comes as text, a second time: once is enough.
            key(Key::H, Modifiers::NONE), Event::Text("h".into()), key(Key::Enter, Modifiers::NONE), key(Key::Tab, Modifiers::SHIFT), key(Key::F5, Modifiers::NONE), key(Key::A, ctrl), key(Key::Z, ctrl | Modifiers::SHIFT),
            key(Key::ArrowLeft, Modifiers::ALT), Event::Copy, Event::Paste("one\ntwo".into()), Event::Ime(ImeEvent::Preedit { text: "にほ".into(), active_range_chars: None }), Event::Ime(ImeEvent::Commit("日本".into())),
        ];
        let lines = ["TEXT h", "KEY 1 65293 0", "KEY 1 65056 1", "KEY 1 65474 0", "KEY 1 97 4", "KEY 1 90 5", "KEY 1 65361 8", "COPY", r"PASTE one\ntwo", "PREEDIT 2 にほ", "COMMIT 日本"];
        assert_eq!(said(&mut Hands::default(), &events, false, true), lines);
        assert_eq!(said(&mut Hands::default(), &events, false, false), [""; 0]);
    }

    #[test]
    fn a_page_that_is_not_steams_goes_back_at_once() {
        let mut page = WebPage::default();
        for arg in [None, Some("https://store.steampowered.com/")] {
            page.on_navigate(PAGE, arg);
            assert_eq!((page.wanted.as_deref(), page.is_over()), (arg, arg.is_none()));
        }
        for refused in ["https://example.com/", "file:///etc/passwd", "https://steamcommunity.com.evil.example/", "javascript:alert(1)", "data:text/html,x"] {
            let url = crate::links::validate_http_url(refused).filter(client::web_window::is_steam_page);
            assert!(url.is_none(), "{refused}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_that_cannot_be_drawn_opens_in_the_window() {
        let _one = crate::links::WINDOW_IN_TESTS.lock();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::links::use_web_window(Some(&client::Client::from_sender(tx)));
        let ctx = egui::Context::default();
        let mut page = WebPage { view: Some(View::new(|| ()).unwrap()), asked: "https://steamcommunity.com/market/".into(), ..WebPage::default() };
        page.hear(&ctx);
        assert!(!page.is_over(), "it waits");
        page.view.as_ref().unwrap().door().fail("no WebKitGTK".into());
        page.hear(&ctx);
        crate::links::use_web_window(None);
        assert!(page.is_over() && !page.unfit);
        assert!(matches!(rx.try_recv(), Ok(client::Command::OpenWebPage(page)) if page.url == "https://steamcommunity.com/market/"));
        assert!(rx.try_recv().is_err());
    }

    /// A page in Aurora's window, without a helper: it only notes what it hears. There are such pages on Linux only.
    struct Stage {
        ctx: egui::Context,
        page: WebPage,
        now: f64,
    }

    impl Stage {
        fn new() -> Self {
            let ctx = egui::Context::default();
            ui::install_fonts(&ctx);
            ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() }.apply(&ctx);
            let mut stage = Self { ctx, page: WebPage { view: Some(View::new(|| ()).unwrap()), ..WebPage::default() }, now: 0.0 };
            stage.seen(|seen| seen.url = "https://steamcommunity.com/market/".into());
            stage.click(pos2(600.0, 900.0));
            stage
        }

        fn seen(&self, change: impl FnOnce(&mut Seen)) {
            change(&mut self.page.view.as_ref().unwrap().seen());
        }

        /// One frame with these events, a second one, and what the page heard of them.
        fn frame(&mut self, events: Vec<Event>) -> Vec<String> {
            let before = self.page.view.as_ref().unwrap().waiting().lines().count();
            for events in [events, Vec::new()] {
                self.now += 0.05;
                let (page, screen) = (&mut self.page, Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0)));
                self.ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, time: Some(self.now), focused: true, ..Default::default() }, |ui| {
                    page.hear(ui.ctx());
                    page.show(ui, Rect::from_min_max(pos2(1.0, 92.0), pos2(1267.0, 1333.0)));
                }).textures_delta.clear();
            }
            self.page.view.as_ref().unwrap().waiting().lines().skip(before).map(String::from).collect()
        }

        fn click(&mut self, at: Pos2) -> Vec<String> {
            let mut said = self.frame(vec![Event::PointerMoved(at)]);
            said.extend(self.frame(vec![press(at, PointerButton::Primary, true)]));
            said.extend(self.frame(vec![press(at, PointerButton::Primary, false)]));
            said
        }

        fn types(&mut self, text: &str) -> Vec<String> {
            self.frame(vec![Event::Text(text.into())])
        }
    }

    fn list(entries: &[&str]) -> List {
        let entry = |text: &&str| client::web_view::Entry { text: text.to_string(), chosen: false, enabled: !text.starts_with('-'), inside: false, group: false };
        List { field: [100, 100, 200, 30], entries: entries.iter().map(entry).collect() }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_keyboard_comes_back_to_the_page() {
        let mut stage = Stage::new();
        assert_eq!(stage.types("x"), ["TEXT x"]);
        // After an entry of a list was picked with the mouse.
        stage.seen(|seen| seen.list = Some(list(&["one", "two", "three"])));
        stage.frame(vec![]);
        assert_eq!(stage.types("t"), [""; 0]);
        let picked = stage.click(pos2(150.0, 92.0 + 130.0 + 45.0));
        assert!(stage.page.list.is_none() && picked.iter().any(|line| line.starts_with("PICK ")), "{picked:?}");
        assert_eq!(stage.types("x"), ["TEXT x"]);
        // After a question was answered.
        stage.seen(|seen| seen.question = Some(Question { asks: Asks::YesOrNo, text: "Sure?".into(), there: String::new() }));
        stage.frame(vec![]);
        assert!(stage.frame(vec![key(Key::Enter, Modifiers::NONE)]).contains(&"ANSWER 1 ".to_string()));
        assert_eq!(stage.types("x"), ["TEXT x"]);
        // After a click on the button that loads the page again, or on the address.
        for reload in [true, false] {
            stage.click(pos2(24.0, 77.0));
            assert_eq!(stage.types("x"), [""; 0]);
            stage.page.bar_clicked(reload);
            stage.frame(vec![]);
            assert_eq!(stage.types("x"), ["TEXT x"]);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn keys_and_letters_go_through_an_open_list() {
        let mut stage = Stage::new();
        let years: Vec<String> = (1900..=1999).rev().map(|year| year.to_string()).collect();
        let entries: Vec<&str> = ["-Year"].into_iter().chain(years.iter().map(String::as_str)).chain(["Belgium", "Brazil", "France", "-Fiji"]).collect();
        stage.seen(|seen| seen.list = Some(list(&entries)));
        stage.frame(vec![]);
        let press = |k| key(k, Modifiers::NONE);
        let text = |text: &str| Event::Text(text.into());
        for (pause, event, at) in [
            (0.0, press(Key::ArrowDown), "1999"), (0.0, press(Key::PageDown), "1979"), (0.0, press(Key::PageUp), "1999"),
            (0.0, text("b"), "Belgium"), (0.0, text("B"), "Brazil"), (2.0, text("b"), "Belgium"), (2.0, text("f"), "France"),
            // The digits of a year.
            (2.0, text("1"), "1999"), (0.0, text("9"), "1999"), (0.0, text("8"), "1989"), (0.0, text("4"), "1984"),
            (0.0, press(Key::End), "France"), (0.0, press(Key::Home), "1999"),
        ] {
            stage.now += pause;
            assert_eq!(stage.frame(vec![event]), [""; 0]);
            assert_eq!(entries[stage.page.list.as_ref().unwrap().1.unwrap()], at);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nothing_reaches_a_page_behind_the_notice_of_a_lost_server() {
        let mut stage = Stage::new();
        let lost = "https://help.steampowered.com/";
        stage.seen(|seen| (seen.lost, seen.secure) = (Some(lost.into()), true));
        assert_eq!(stage.page.bar(), Bar { url: lost.into(), loading: false, secure: false });
        let wheel = Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0.0, -2.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Modifiers::NONE };
        let mut said = stage.frame(vec![Event::PointerMoved(pos2(634.0, 500.0)), wheel, Event::Text("a".into())]);
        for y in (700..=770).step_by(10) {
            said.extend(stage.click(pos2(634.0, y as f32)));
        }
        assert!(said.iter().all(|line| line == "OUT" || line.starts_with("FOCUS ")), "{said:?}");
        assert_eq!(stage.page.wanted.as_deref(), Some(lost), "the button tries it again");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_password_and_the_whole_screen() {
        let mut stage = Stage::new();
        for secret in [false, true] {
            stage.seen(|seen| (seen.caret, seen.secret) = (Some([10, 10, 1, 18]), secret));
            let (page, screen) = (&mut stage.page, Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0)));
            let mut out = stage.ctx.run_ui(egui::RawInput { focused: true, screen_rect: Some(screen), ..Default::default() }, |ui| page.show(ui, screen));
            assert_eq!(out.platform_output.ime.unwrap().purpose, if secret { egui::IMEPurpose::Password } else { egui::IMEPurpose::Normal });
            out.textures_delta.clear();
        }
        stage.frame(vec![]);
        // Escape is enough, also when the page does not answer any more.
        stage.seen(|seen| seen.full = true);
        assert_eq!(stage.frame(vec![key(Key::Escape, Modifiers::NONE)]), ["KEY 1 65307 0"]);
        assert!(!stage.page.view.as_ref().unwrap().seen().full);
        // The arrows are Aurora's.
        assert_eq!(stage.frame(vec![key(Key::ArrowLeft, Modifiers::ALT)]), [""; 0]);
        assert_eq!(stage.page.arrow, Some(true));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_size_that_does_not_last_is_not_told() {
        let mut stage = Stage::new();
        let said = |stage: &Stage| stage.page.view.as_ref().unwrap().waiting().lines().filter(|line| line.starts_with("SIZE")).map(String::from).collect::<Vec<_>>();
        assert_eq!(said(&stage), ["SIZE 1266 1241 1"]);
        for bottom in [1347.0, 1333.0, 1333.0, 1200.0, 1200.0, 1200.0] {
            let page = &mut stage.page;
            stage.ctx.run_ui(egui::RawInput::default(), |ui| page.show(ui, Rect::from_min_max(pos2(1.0, 92.0), pos2(1267.0, bottom)))).textures_delta.clear();
        }
        assert_eq!(said(&stage), ["SIZE 1266 1241 1", "SIZE 1266 1108 1"]);
    }

    /// Aurora's side of a page: what it is shown and asked, frame by frame.
    struct Aurora {
        ctx: egui::Context,
        client: client::Client,
        asked: tokio::sync::mpsc::UnboundedReceiver<client::Command>,
        page: WebPage,
        me: model::SteamId,
    }

    impl Aurora {
        fn new() -> Self {
            let (tx, asked) = tokio::sync::mpsc::unbounded_channel();
            Self { ctx: Stage::new().ctx, client: client::Client::from_sender(tx), asked, page: WebPage::default(), me: 0 }
        }

        fn frame(&mut self, shown: bool) {
            let (mut state, local, theme) = (client::State { steam_id: self.me, ..Default::default() }, local::LocalState::default(), ui::Theme { widget_style: ui::WidgetStyle::Steam, ..ui::Theme::nevko() });
            for steam_id in [self.me, FRIEND] {
                state.profiles.insert(steam_id, model::ProfileInfo { steam_id, ..Default::default() });
            }
            let (mut registry, mut actions) = (extensions::Registry::default(), Vec::new());
            let cx = &mut Ctx::new(&state, &local, &theme, 1.0, &self.client, &mut registry, &mut actions);
            let (screen, page) = (Rect::from_min_size(Pos2::ZERO, vec2(1268.0, 1384.0)), &mut self.page);
            self.ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| if shown { page.page(PAGE, ui, cx) }).textures_delta.clear();
            page.tick(cx);
        }

        /// The address that the session was asked for.
        fn asked(&mut self) -> Option<String> {
            match self.asked.try_recv() {
                Ok(client::Command::OpenWebView { page, .. }) => Some(page.url),
                _ => None,
            }
        }

        fn said(&self) -> String {
            self.page.view.as_ref().unwrap().waiting()
        }
    }

    const FRIEND: model::SteamId = 76561197960287930;
    const PORTAL: &str = "https://store.steampowered.com/app/620/Portal_2/";
    const FRONT: &str = "https://store.steampowered.com/";

    #[cfg(target_os = "linux")]
    #[test]
    fn aurora_starts_on_another_page_when_it_was_closed_on_this_one() {
        // Nobody has said which address it was.
        let mut aurora = Aurora::new();
        aurora.frame(true);
        assert!(aurora.page.is_over() && aurora.asked().is_none());
        // An address that is not Steam's leads nowhere either.
        aurora.page.on_navigate(PAGE, Some("https://example.com/"));
        aurora.frame(true);
        assert!(aurora.page.is_over() && aurora.asked().is_none());
    }

    #[test]
    fn visited_pages_are_steps_of_aurora_history() {
        let page = |url: &str| (PAGE.to_string(), Some(url.to_string()));
        let library = ("library".to_string(), None);
        let (mut back, mut forward, mut arg) = (vec![library.clone()], vec![library.clone()], Some(FRONT.to_string()));
        let mut visit = |steps: &[[&str; 2]], place: Option<&str>| {
            visit(&mut back, &mut forward, &mut arg, steps.iter().map(|step| step.map(String::from)).collect(), place.map(String::from));
            (back.clone(), forward.len(), arg.clone().unwrap())
        };
        assert_eq!(visit(&[], Some(FRONT)), (vec![library.clone()], 1, FRONT.into()));
        // Another address without a step takes the place of the one before.
        let sale = "https://store.steampowered.com/sale/winter";
        assert_eq!(visit(&[], Some(sale)), (vec![library.clone()], 1, sale.into()));
        // Two links between two frames. What lay ahead is gone.
        let cart = "https://store.steampowered.com/dlc/620/";
        assert_eq!(visit(&[[FRONT, PORTAL], [PORTAL, cart]], Some(cart)), (vec![library.clone(), page(FRONT), page(PORTAL)], 0, cart.into()));
        assert_eq!(visit(&[], None), (vec![library.clone(), page(FRONT), page(PORTAL)], 0, cart.into()));
        // A script of the page goes back.
        assert_eq!(visit(&[], Some(PORTAL)), (vec![library, page(FRONT)], 0, PORTAL.into()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_stays_as_it_is_while_another_one_is_shown() {
        let mut aurora = Aurora::new();
        aurora.page.on_navigate(PAGE, Some("http://store.steampowered.com/app/620/"));
        aurora.frame(true);
        assert_eq!(aurora.asked().as_deref(), Some("http://store.steampowered.com/app/620/"));
        assert_eq!(aurora.page.size, Some((1268, 1384, 1.0)));
        for full in [true, false] {
            aurora.page.view.as_ref().unwrap().seen().full = full;
            aurora.frame(true);
            assert_eq!(aurora.page.full, full);
        }
        aurora.page.view.as_ref().unwrap().seen().url = PORTAL.into();
        for shown in [false, false, true] {
            aurora.frame(shown);
        }
        aurora.page.on_navigate(PAGE, Some(PORTAL));
        aurora.frame(true);
        assert!(!aurora.page.is_over() && aurora.asked().is_none(), "the page is there already");
        assert_eq!(aurora.said().matches("SHOW ").count(), 2);
        assert!(aurora.said().find("SHOW 0") < aurora.said().find("SHOW 1"));
        // Its program has ended meanwhile. It goes on where it was left, with another one.
        for between in [true, false] {
            aurora.frame(false);
            aurora.page.view.as_ref().unwrap().seen().end = Some(End::Closed);
            if between {
                aurora.frame(false);
                assert!(aurora.page.view.is_none());
            }
            aurora.frame(true);
            assert!(!aurora.page.is_over());
            assert_eq!(aurora.asked().as_deref(), Some(PORTAL));
            aurora.page.view.as_ref().unwrap().seen().url = PORTAL.into();
        }
        // It crashed on the whole screen.
        aurora.page.view.as_ref().unwrap().seen().end = Some(End::Again);
        for _ in 0..2 {
            aurora.frame(true);
        }
        assert_eq!((aurora.page.is_over(), aurora.asked().as_deref()), (false, Some(PORTAL)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_a_page_may_have_changed_is_asked_for_once_it_is_left() {
        let mut aurora = Aurora { me: 76561197960265729, ..Aurora::new() };
        let mut left = |aurora: &mut Aurora, shown: bool| {
            aurora.frame(shown);
            std::iter::from_fn(|| aurora.asked.try_recv().ok()).filter_map(|asked| if let client::Command::WebPageLeft { profiles, .. } = asked { Some(profiles) } else { None }).collect::<Vec<_>>()
        };
        assert!(left(&mut aurora, false).is_empty(), "no page was shown yet");
        aurora.page.on_navigate(PAGE, Some(PORTAL));
        for shown in [true, true] {
            assert!(left(&mut aurora, shown).is_empty());
        }
        let nothing = Vec::<Vec<model::SteamId>>::new();
        assert_eq!([left(&mut aurora, false), left(&mut aurora, false)], [vec![vec![]], nothing.clone()], "the store says nothing about profiles");
        // One's own profile under its chosen name, a page of nobody, then a friend, and somebody whom Aurora never showed.
        crate::links::learn_name("PageFriend", FRIEND);
        for page in ["app/620/", "id/pagefriend/friends/", "profiles/76561197960265999/"] {
            aurora.page.view.as_ref().unwrap().seen().url = format!("https://steamcommunity.com/{page}");
            aurora.frame(true);
        }
        assert_eq!(left(&mut aurora, false), [[76561197960265729, FRIEND]]);
        // Its program ends with the window in the tray.
        left(&mut aurora, true);
        aurora.page.start_again();
        assert_eq!([left(&mut aurora, false), left(&mut aurora, false)], [vec![vec![]], nothing]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_that_a_tab_leads_to_gets_the_keyboard() {
        let mut aurora = Aurora::new();
        aurora.page.on_navigate(PAGE, Some(FRONT));
        aurora.frame(true);
        assert!(aurora.said().contains("FOCUS 1"));
        // The click on the tab has taken it away.
        let tab = egui::Id::unique("a tab");
        aurora.ctx.memory_mut(|m| m.request_focus(tab));
        aurora.frame(true);
        assert!(aurora.said().ends_with("FOCUS 0\n"), "{}", aurora.said());
        aurora.page.on_navigate(PAGE, Some("https://steamcommunity.com/"));
        for _ in 0..2 {
            aurora.frame(true);
        }
        assert!(aurora.said().ends_with("FOCUS 1\n"), "{}", aurora.said());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn steams_page_tells_the_chosen_name_of_a_profile() {
        let mut aurora = Aurora::new();
        let (number, name) = (format!("https://steamcommunity.com/profiles/{FRIEND}/"), "https://steamcommunity.com/id/PageRedirect/");
        aurora.page.on_navigate(PAGE, Some(&number));
        aurora.frame(true);
        let seen = |aurora: &Aurora, change: &dyn Fn(&mut Seen)| change(&mut aurora.page.view.as_ref().unwrap().seen());
        seen(&aurora, &|seen| (seen.url, seen.loading) = (number.clone(), true));
        assert_eq!(aurora.page.place().as_deref(), Some(&*number));
        seen(&aurora, &|seen| seen.url = name.into());
        assert_eq!((aurora.page.place(), crate::links::by_number(name)), (None, None), "nobody knows whose it is");
        seen(&aurora, &|seen| seen.led.push([number.clone(), name.into()]));
        assert_eq!((aurora.page.place().as_deref(), crate::links::by_number(name)), (Some(name), Some(number.clone())), "while it still loads");
        // Somebody whose name is not told: the address counts once the page is there.
        let other = "https://steamcommunity.com/id/PageOther/";
        for (loading, place) in [(true, None), (false, Some(other))] {
            seen(&aurora, &|seen| (seen.url, seen.loading) = (other.into(), loading));
            assert_eq!(aurora.page.place().as_deref(), place);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_arrows_lead_through_the_pages_that_were_visited() {
        let mut aurora = Aurora::new();
        aurora.page.on_navigate(PAGE, Some(FRONT));
        aurora.frame(true);
        assert_eq!(aurora.asked().as_deref(), Some(FRONT));
        let seen = |aurora: &Aurora, change: &dyn Fn(&mut Seen)| change(&mut aurora.page.view.as_ref().unwrap().seen());
        assert_eq!(aurora.page.place(), None);
        seen(&aurora, &|seen| seen.url = FRONT.into());
        assert_eq!(aurora.page.place().as_deref(), Some(FRONT));
        // An arrow. The address of the page counts again once it is there.
        let turn = |aurora: &mut Aurora, url: &str, back: bool| {
            let before = aurora.said().len();
            aurora.page.on_navigate(PAGE, Some(url));
            aurora.page.turned = Some(back);
            aurora.frame(true);
            assert_eq!(aurora.asked(), None);
            aurora.said()[before..].lines().filter(|line| line.starts_with("GO")).collect::<String>()
        };
        assert_eq!(turn(&mut aurora, PORTAL, false), format!("GO 1 {PORTAL}"));
        assert_eq!(aurora.page.place(), None);
        seen(&aurora, &|seen| (seen.url, seen.loads) = ("https://store.steampowered.com/agecheck/app/620/".into(), 1));
        assert_eq!(aurora.page.place().as_deref(), Some("https://store.steampowered.com/agecheck/app/620/"), "it leads on to another one");
        // The page is there still when an arrow leads to it from the library.
        aurora.frame(false);
        assert_eq!(turn(&mut aurora, "https://store.steampowered.com/agecheck/app/620/", true), "");
        // Back from the notice of a lost server is the page behind it.
        seen(&aurora, &|seen| (seen.url, seen.lost) = (FRONT.into(), Some(PORTAL.into())));
        assert_eq!(aurora.page.place().as_deref(), Some(PORTAL));
        assert_eq!(turn(&mut aurora, FRONT, true), "");
        assert!(aurora.page.is_there());
        // The same address is no news, but it is for one that was lost.
        seen(&aurora, &|seen| seen.lost = Some(PORTAL.into()));
        for (url, asked) in [(FRONT, Some(FRONT)), (PORTAL, Some(PORTAL))] {
            aurora.page.on_navigate(PAGE, Some(url));
            aurora.frame(true);
            assert_eq!(aurora.asked().as_deref(), asked);
        }
        seen(&aurora, &|seen| seen.lost = None);
        aurora.page.on_navigate(PAGE, Some(FRONT));
        aurora.frame(true);
        assert_eq!(aurora.asked(), None);
    }
}
