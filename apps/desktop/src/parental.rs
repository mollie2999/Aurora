//! What Family View and the limits of a child close in the window, and the
//! dialogs that say so. The engine has the last word (`client::parental`):
//! what is only hidden here would still not be carried out.

use crate::app::{News, SteamApp};
use crate::tray::TrayCmd;
use client::{Command, Link};
use egui::{Align, Color32, Context, Id, Ui};
use extensions::Action;
use i18n::t;
use model::parental::{BadPin, Blocked, Feature, OutOfTime, Parental, Reason};
use model::SteamId;
use ui::Theme;
use ui::steam_style as s;
use ui::widgets as w;

/// What goes on once a part is open.
#[derive(Clone, Debug)]
pub enum Then {
    Go(Action),
    Url(String),
}

#[derive(Clone)]
enum Dialog {
    /// A part of Steam is closed.
    Closed { part: Feature, then: Option<Then>, pin: String, note: String, busy: bool },
    /// "Exit Family View" was picked.
    Unlock { pin: String, note: String, busy: bool },
    /// "Enter Family View" was picked.
    Lock,
    Game,
    /// `None`: the time isn't over yet, and more is asked for in time.
    Time { why: Option<OutOfTime>, note: String },
}

/// A window that can show the dialog.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    #[default]
    Main,
    Settings,
    /// Over a game.
    Overlay,
}

/// What this keeps between frames.
#[derive(Default)]
pub struct State {
    dialog: Option<Dialog>,
    place: Place,
    /// The limits that the pages were drawn for.
    drawn: Option<Parental>,
    /// The minutes that the running game may still run, and when Steam's rules said so.
    left: Option<(u32, std::time::Instant)>,
    /// For how many minutes left the player was warned.
    warned: Option<u32>,
}

impl State {
    /// A dialog waits for an answer.
    pub fn asks(&self) -> bool {
        self.dialog.is_some()
    }
}

/// The limits, for the menus and pages that only have egui.
#[derive(Clone, Default)]
struct Shared {
    limits: Parental,
    me: SteamId,
}

/// What was clicked: whether in the settings, the closed part and what follows.
type Asked = Option<(bool, Feature, Option<Then>)>;

fn shared_id() -> Id {
    Id::unique("parental-limits")
}

fn asked_id() -> Id {
    Id::unique("parental-asked")
}

fn shared(ctx: &Context) -> Shared {
    ctx.data(|d| d.get_temp(shared_id())).unwrap_or_default()
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The part of Steam that a page of Aurora belongs to. `None`: always open.
pub fn part_of(page: &str, arg: Option<&str>, me: SteamId) -> Option<Feature> {
    match page {
        // The settings are closed one by one, see `settings`.
        "library" | "downloads" | "servers" | "settings" => None,
        "screenshots" => Some(Feature::Profile),
        // A plugin can show anything.
        _ => crate::steam::shell::address(page, arg, me).map_or(Some(Feature::Browser), |url| crate::links::part_of(&url, me)),
    }
}

/// Why a part of Steam is closed now, for a menu or a page.
pub fn closed(ctx: &Context, part: Option<Feature>) -> Option<Reason> {
    shared(ctx).limits.blocks(part?, now())
}

pub fn part_of_page(ctx: &Context, page: &str, arg: Option<&str>) -> Option<Feature> {
    part_of(page, arg, shared(ctx).me)
}

pub fn part_of_url(ctx: &Context, url: &str) -> Option<Feature> {
    crate::links::part_of(url, shared(ctx).me)
}

/// Why a page of Aurora is closed now.
pub fn page_closed(ctx: &Context, page: &str, arg: Option<&str>) -> Option<Reason> {
    closed(ctx, part_of_page(ctx, page, arg))
}

/// Says that a part is closed, and lets the player open it.
pub fn ask(ctx: &Context, part: Feature, then: Option<Then>) {
    let settings = ctx.viewport_id() == crate::steam::settings_window::window_id();
    ctx.data_mut(|d| d.insert_temp(asked_id(), Some((settings, part, then))));
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

/// Whether a part is open. If not, the question comes up, and `then` follows
/// once the PIN was right.
pub fn opens(ctx: &Context, part: Option<Feature>, then: Option<Then>) -> bool {
    let shut = closed(ctx, part);
    if let (Some(_), Some(part)) = (shut, part) {
        ask(ctx, part, then);
    }
    shut.is_none()
}

/// An entry of a menu that needs `part`. Closed, it is dim, and a click asks for
/// it. What nobody can be asked for takes no click, as in Steam.
pub fn menu_item(ui: &mut Ui, part: Option<Feature>, then: Option<Then>, add: impl FnOnce(&mut Ui) -> egui::Response) -> bool {
    let Some(reason) = closed(ui.ctx(), part) else { return add(ui).clicked() };
    let asks = !(reason == Reason::Ask && part == Some(Feature::Always));
    let resp = ui.scope(|ui| {
        ui.multiply_opacity(0.5);
        add(ui)
    }).inner;
    if asks && resp.clicked() {
        opens(ui.ctx(), part, then);
        ui.close();
    }
    false
}

/// A page of the settings, whose controls are closed with `part`. They stay in
/// sight, and a click on one asks for it.
pub fn settings<R>(ui: &mut Ui, part: Option<Feature>, add: impl FnOnce(&mut Ui) -> R) -> R {
    let Some(part) = part.filter(|_| closed(ui.ctx(), part).is_some()) else { return add(ui) };
    let shown = ui.scope(|ui| {
        ui.disable();
        add(ui)
    });
    let over = ui.interact(shown.response.rect, ui.scope_id().with("parental-closed"), egui::Sense::click());
    if over.clicked() {
        ask(ui.ctx(), part, None);
    }
    shown.inner
}

/// "Exit Family View" or "Enter Family View", as the button in the title row says it.
pub fn button_label(limits: &Parental) -> &'static str {
    match (limits.settings.as_ref().is_some_and(|s| s.pin), limits.locked()) {
        (true, true) => t!("Exit Family View"),
        (true, false) => t!("Enter Family View"),
        (false, _) => t!("Family View Enabled"),
    }
}

/// The name of a part of Steam.
pub fn part_name(part: Feature) -> &'static str {
    match part {
        Feature::Store => t!("Store"),
        Feature::Community => t!("Community"),
        Feature::Profile => t!("Profile"),
        Feature::Friends => t!("Friends & Chat|steam"),
        Feature::News => t!("News"),
        Feature::Trading => t!("Trading"),
        Feature::Settings => t!("Settings"),
        Feature::Console => t!("Console"),
        Feature::Browser => t!("Web browser"),
        Feature::Setup | Feature::Always => t!("Family View"),
    }
}

/// What an adult has opened for a time, and for how long it stays open.
pub fn granted(limits: &Parental) -> Option<String> {
    let left = limits.settings.as_ref()?.more_features.1.checked_sub(now()).filter(|left| *left > 0)?;
    let time = match left.div_ceil(60) {
        minutes @ ..60 => t!("{n} min", n = minutes),
        minutes => t!("{h} h {m} min", h = minutes / 60, m = minutes % 60),
    };
    Some(t!("Additional functionality available for {time}", time = time))
}

/// The page where a family is managed. Nothing is approved anywhere else.
pub const FAMILY_PAGE: &str = "https://store.steampowered.com/account/familymanagement";

/// That button was clicked.
pub fn button_clicked(app: &mut SteamApp) {
    let limits = &app.state.parental;
    app.parental.dialog = match limits.reason() {
        // Nobody has the PIN: the limits are those of the family.
        Some(Reason::Ask) => {
            crate::links::open_http(FAMILY_PAGE);
            None
        }
        Some(Reason::Unreadable) => {
            app.client.send(Command::ReadParental);
            Some(Dialog::Unlock { pin: String::new(), note: String::new(), busy: false })
        }
        Some(_) => Some(Dialog::Unlock { pin: String::new(), note: String::new(), busy: false }),
        None => Some(Dialog::Lock),
    };
}

/// What the pages that are drawn with `ctx` may show. A game with Aurora's
/// overlay has one of its own.
pub fn share(state: &client::State, ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(shared_id(), Shared { limits: state.parental.clone(), me: state.steam_id }));
}

/// At the start of a frame: what the pages of this frame may show. Leaves a page
/// that is closed.
pub fn begin(app: &mut SteamApp, ctx: &Context) {
    share(&app.state, ctx);
    let fresh = app.parental.drawn.as_ref() != Some(&app.state.parental);
    if fresh {
        app.parental.drawn = Some(app.state.parental.clone());
        app.show_installed();
        let mut actions = Vec::new();
        let env = extensions::Env { state: &app.state, local: &app.local, theme: &app.prefs.theme, zoom: app.prefs.zoom, client: &app.client, actions: &mut actions };
        app.registry.with_ext::<crate::builtin::library::Library, _>("library", env, |lib, cx| lib.leave_closed(cx));
        if crate::music::player().app.is_some_and(|id| app.state.hides(id)) {
            crate::music::player().stop();
        }
    }
    if !app.state.parental.locked() {
        return;
    }
    // Something that was open for a time can close without a new message.
    if let Some(part) = shut(&app.state, &app.prefs.page, app.current_arg.as_deref()) {
        // A page of Steam's website may have gone there by itself: as after a click.
        let url = app.current_arg.clone().filter(|_| !fresh && app.prefs.page == crate::steam::web_page::PAGE);
        app.leave_page();
        if let Some(url) = url {
            app.parental.dialog = Some(closed_dialog(part, Some(Then::Url(url))));
        }
    }
    // Big Picture and the overlay open their pages by themselves. What was open
    // when the limits came closes without a question.
    let time = ctx.input(|i| i.time);
    if app.bigpicture.active && let Some(part) = app.bigpicture.part(&app.state).filter(|part| app.state.closed(*part)) {
        app.bigpicture.switch_tab(crate::bigpicture::Tab::Library, time, true);
        if !fresh {
            app.parental.dialog = Some(closed_dialog(part, None));
        }
    }
    if let Some(part) = app.overlay.enforce(&app.state).filter(|_| !fresh) {
        app.parental.place = Place::Overlay;
        app.parental.dialog = Some(closed_dialog(part, None));
    }
    if app.state.closed(Feature::Friends) && (app.friends_window.open || app.friends_window.chat.is_some()) {
        app.close_friends();
    }
    if app.state.closed(Feature::Profile) {
        app.steam.screenshots.open = false;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs(60));
}

/// [`part_of`], and the page of a game that is closed.
fn place(state: &client::State, page: &str, arg: Option<&str>) -> Option<Feature> {
    let Some(arg) = arg.filter(|_| page == "library") else { return part_of(page, arg, state.steam_id) };
    match arg.split_once(':') {
        Some(("friend", _)) => Some(Feature::Friends),
        Some(("col" | "col-name", _)) => None,
        action => action.map_or(arg, |(_, id)| id).parse().ok().filter(|id| state.hides(*id)).map(|_| Feature::Always),
    }
}

/// The closed part that keeps a page closed now.
fn shut(state: &client::State, page: &str, arg: Option<&str>) -> Option<Feature> {
    place(state, page, arg).filter(|part| state.closed(*part))
}

/// Whether an arrow leads to a page, the last of `steps`. As in Steam it is dark in front
/// of a closed one.
pub fn leads(state: &client::State, steps: &[(String, Option<String>)]) -> bool {
    steps.last().is_some_and(|(page, arg)| shut(state, page, arg.as_deref()).is_none())
}

/// Whether a page may be shown. If not, the question comes up.
pub fn may_go(app: &mut SteamApp, page: &str, arg: Option<&str>) -> bool {
    let part = place(&app.state, page, arg);
    let then = Then::Go(Action::Navigate { page: page.into(), arg: arg.map(String::from) });
    may(app, part, Some(then))
}

/// Whether a part is open. If not, the question comes up.
pub fn may(app: &mut SteamApp, part: Option<Feature>, then: Option<Then>) -> bool {
    match part.filter(|part| app.state.parental.blocks(*part, now()).is_some()) {
        Some(part) => {
            app.parental.dialog = Some(closed_dialog(part, then));
            false
        }
        None => true,
    }
}

/// A link, a shortcut or a friend wants to start a game that is closed.
pub fn game_closed(app: &mut SteamApp) {
    app.parental.dialog = Some(Dialog::Game);
}

fn closed_dialog(part: Feature, then: Option<Then>) -> Dialog {
    Dialog::Closed { part, then, pin: String::new(), note: String::new(), busy: false }
}

/// What the engine has answered.
pub fn on_event(app: &mut SteamApp, event: &client::Event, now: f64, hidden: bool) {
    match event {
        client::Event::ParentalBlocked(why) => {
            app.parental.place = if app.overlay.is_visible() { Place::Overlay } else { Place::Main };
            app.parental.dialog = Some(match why {
                Blocked::Part(part) => closed_dialog(*part, None),
                Blocked::App(id) => {
                    crate::launch_popup::answered(&mut app.launch_popup, now, *id, false);
                    Dialog::Game
                }
                Blocked::Time(id, why) => {
                    crate::launch_popup::answered(&mut app.launch_popup, now, *id, false);
                    Dialog::Time { why: Some(*why), note: String::new() }
                }
            });
            // A start from the tray, or a game that ends: nobody sees the dialog yet.
            let (title, text) = match why {
                Blocked::App(_) => (t!("Family View"), t!("Family View does not allow this game.")),
                Blocked::Time(_, why) => (t!("Out of Playtime"), i18n::tr(client::parental::sentence(*why))),
                Blocked::Part(_) => return,
            };
            if hidden {
                app.alert(now, true, title.into(), text.into(), TrayCmd::Show, News::Text);
            }
        }
        client::Event::ParentalUnlocked(result) => {
            let Some(Dialog::Closed { note, busy, .. } | Dialog::Unlock { note, busy, .. }) = &mut app.parental.dialog else { return };
            *busy = false;
            match result {
                // The dialog closes by itself, see `show`.
                Ok(()) => note.clear(),
                Err(BadPin::Wrong) => *note = t!("That isn't the right PIN. Try again.").into(),
                Err(BadPin::TooMany) => *note = t!("The PIN was wrong too often. Start Aurora again for another try.").into(),
                Err(BadPin::Offline) => *note = t!("Aurora has to ask Steam about this PIN. Go online and try again.").into(),
            }
        }
        client::Event::FeatureAskedFor { result, .. } => {
            if let Some(Dialog::Closed { note, busy, .. }) = &mut app.parental.dialog {
                *busy = false;
                match result {
                    Ok(()) => app.parental.dialog = None,
                    Err(code) => *note = t!("The request did not go through. Try again later. ({code})", code = code),
                }
            }
        }
        client::Event::PlaytimeAskedFor(result) => {
            if let Some(Dialog::Time { note, .. }) = &mut app.parental.dialog {
                match result {
                    Ok(()) => app.parental.dialog = None,
                    Err(code) => *note = t!("The request did not go through. Try again later. ({code})", code = code),
                }
            }
        }
        client::Event::PlaytimeLeft(left) => {
            // Steam tells of the last five minutes, once for each.
            let warn = left.filter(|m| (1..=5).contains(m));
            if let Some(minutes) = warn.filter(|_| app.parental.warned != warn) {
                let text = if minutes == 1 {
                    t!("You can play for 1 more minute before you reach your limit.").to_owned()
                } else {
                    t!("You can play for {n} more minutes before you reach your limit.", n = minutes)
                };
                app.toast(now, t!("Families"), text);
            }
            app.parental.warned = warn;
            app.parental.left = left.map(|minutes| (minutes, std::time::Instant::now()));
        }
        client::Event::LoggedOut { .. } => app.parental = State::default(),
        _ => {}
    }
}

/// Steam's line with the time that is left, red in the last five minutes. A click
/// asks for more.
pub fn time_left(app: &mut SteamApp, ui: &mut Ui, size: f32, color: Color32) {
    let Some((minutes, since)) = app.parental.left else { return };
    let left = (u64::from(minutes) * 60).saturating_sub(since.elapsed().as_secs());
    let (h, m, s) = (left / 3600, left / 60 % 60, left % 60);
    let time = if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") };
    let color = if left <= 300 { s::hex(0xde3618) } else { color };
    let line = ui.add(egui::Label::new(w::text(t!("{time} playtime remaining", time = time), size, color)).sense(egui::Sense::click()));
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    if line.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        app.parental.place = Place::Overlay;
        app.parental.dialog = Some(Dialog::Time { why: None, note: String::new() });
    }
}

enum Answer {
    Stay,
    Close,
    Pin(String),
    AskPart(Feature),
    AskTime,
    Online,
    Lock,
    ReadAgain,
}

/// The open dialog in its window, over every page. The clicks of menus and pages
/// arrive here too.
pub fn show(app: &mut SteamApp, ctx: &Context, place: Place, actions: &mut Vec<Action>) {
    if let Some((settings, part, then)) = ctx.data_mut(|d| d.remove_temp::<Asked>(asked_id())).flatten() {
        app.parental.place = if settings { Place::Settings } else { place };
        app.parental.dialog = Some(closed_dialog(part, then));
    }
    if let Some((part, url)) = crate::links::take_refused() {
        app.parental.place = place;
        app.parental.dialog = Some(closed_dialog(part, Some(Then::Url(url))));
    }
    // Its window has closed, or the dialog has: the next one begins in the main window.
    let there = match app.parental.place {
        Place::Main => true,
        Place::Settings => app.steam.settings.open && !app.bigpicture.active,
        Place::Overlay => app.overlay.is_visible(),
    };
    if app.parental.dialog.is_none() || !there {
        app.parental.place = Place::Main;
    }
    if place != app.parental.place {
        return;
    }
    // The PIN was right, or an adult has opened it meanwhile: what was asked for goes on.
    let open = match &app.parental.dialog {
        Some(Dialog::Closed { part, .. }) => app.state.parental.blocks(*part, now()).is_none(),
        Some(Dialog::Unlock { .. }) => !app.state.parental.locked(),
        Some(Dialog::Lock) => app.state.parental.locked(),
        _ => false,
    };
    if open {
        if let Some(Dialog::Closed { then: Some(then), .. }) = app.parental.dialog.take() {
            match then {
                Then::Go(action) => actions.push(action),
                Then::Url(url) => _ = crate::links::open_http(&url),
            }
        }
        return;
    }
    let Some(mut dialog) = app.parental.dialog.take() else { return };
    let answer = draw(ctx, &app.prefs.theme, &app.state.parental, app.state.link, app.bigpicture.active, &mut dialog);
    app.parental.dialog = Some(dialog);
    match answer {
        Answer::Stay => {}
        Answer::Close => app.parental.dialog = None,
        Answer::Pin(pin) => {
            busy(app);
            app.client.send(Command::UnlockParental(model::Secret(pin)));
        }
        Answer::AskPart(part) => {
            busy(app);
            app.client.send(Command::AskForFeature(part));
        }
        Answer::AskTime => app.client.send(Command::AskForPlaytime),
        Answer::Online => {
            app.parental.dialog = None;
            app.client.send(Command::GoOnline);
        }
        Answer::Lock => {
            app.parental.dialog = None;
            app.client.send(Command::LockParental);
        }
        Answer::ReadAgain => {
            busy(app);
            app.client.send(Command::ReadParental);
        }
    }
}

fn busy(app: &mut SteamApp) {
    if let Some(Dialog::Closed { note, busy, .. } | Dialog::Unlock { note, busy, .. }) = &mut app.parental.dialog {
        note.clear();
        *busy = true;
    }
}

fn draw(ctx: &Context, t: &Theme, limits: &Parental, link: Link, pad: bool, dialog: &mut Dialog) -> Answer {
    let title = t!("Family View");
    match dialog {
        Dialog::Closed { part, pin, note, busy, .. } => match limits.reason() {
            Some(Reason::Ask) => ask_dialog(ctx, t, link, *part, note, *busy),
            reason => pin_dialog(ctx, t, link, reason, pad, pin, note, *busy),
        },
        Dialog::Unlock { pin, note, busy } => pin_dialog(ctx, t, link, limits.reason(), pad, pin, note, *busy),
        Dialog::Lock => match plain(ctx, t, title, "", &[t!("Once you confirm, Family View is back on.")], &[(t!("Confirm"), true), (t!("Cancel"), true)]) {
            Some(0) => Answer::Lock,
            Some(_) => Answer::Close,
            None => Answer::Stay,
        },
        Dialog::Game => match plain(ctx, t, title, "", &[t!("Family View does not allow this game.")], &[(t!("OK"), true)]) {
            Some(_) => Answer::Close,
            None => Answer::Stay,
        },
        Dialog::Time { why, note } => {
            let first = why.map_or(t!("Your playtime limit is approaching."), |why| i18n::tr(client::parental::sentence(why)));
            let online = link == Link::Online;
            let second = if online { t!("If you want to play longer, ask an adult in your family.") } else { t!("Steam is not connected. Go online first, then ask an adult in your family for more playtime.") };
            let buttons: &[_] = match link {
                Link::Online => &[(t!("Request more"), true), (t!("Cancel"), true)],
                Link::Offline => &[(t!("Go Online"), true), (t!("Cancel"), true)],
                Link::Reconnecting { .. } => &[(t!("Close"), true)],
            };
            match plain(ctx, t, t!("Out of Playtime"), note, &[first, second], buttons) {
                Some(0) if online => Answer::AskTime,
                Some(0) if link == Link::Offline => Answer::Online,
                Some(_) => Answer::Close,
                None => Answer::Stay,
            }
        }
    }
}

/// An adult of the family can open it.
fn ask_dialog(ctx: &Context, t: &Theme, link: Link, part: Feature, note: &str, busy: bool) -> Answer {
    let title = t!("Family View");
    let (text, button) = match link {
        _ if part == Feature::Always => (t!("An adult in your family has locked this feature, and it is not one that you can ask for."), Some((t!("Request Access"), false))),
        Link::Offline => (t!("An adult in your family has locked this feature. You can ask them to open it for you."), Some((t!("Go Online"), true))),
        Link::Online => (t!("An adult in your family has locked this feature. You can ask them to open it for you."), Some((t!("Request Access"), !busy))),
        Link::Reconnecting { .. } => (t!("Steam is not connected. Go online first, then ask an adult in your family to open this feature."), None),
    };
    let buttons: Vec<_> = button.into_iter().chain([(if button.is_some() { t!("Cancel") } else { t!("OK") }, true)]).collect();
    match plain(ctx, t, title, note, &[text], &buttons) {
        Some(0) if button.is_some() && link == Link::Offline => Answer::Online,
        Some(0) if button.is_some() => Answer::AskPart(part),
        Some(_) => Answer::Close,
        None => Answer::Stay,
    }
}

/// A title, a line for what went wrong, paragraphs in the middle and buttons.
/// The number of the button, or of the last one when it was closed.
fn plain(ctx: &Context, t: &Theme, title: &str, note: &str, text: &[&str], buttons: &[(&str, bool)]) -> Option<usize> {
    let modal = w::modal(ctx, Id::unique("parental")).show(ctx, |ui| {
        body(ui, t, title, note, text);
        choice(ui, t, buttons)
    });
    modal.inner.or_else(|| modal.should_close().then(|| buttons.len() - 1))
}

/// Steam's red for what went wrong here.
const WRONG: Color32 = s::hex(0xc15755);

fn body(ui: &mut Ui, t: &Theme, title: &str, note: &str, text: &[&str]) {
    ui.set_width(s::dialog_width(ui.ctx(), 480.0));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    if ui::steam(t) {
        s::dialog_title(ui, title, false);
    } else {
        ui.label(w::text_bold(title, 20.0, t.text));
    }
    // The empty line keeps its place, so that nothing moves when it is filled.
    ui.spacing_mut().item_spacing.y = 20.0;
    ui.add_space(12.0);
    ui.vertical_centered(|ui| {
        ui.label(w::text(if note.is_empty() { " " } else { note }, 14.0, WRONG));
        for text in text {
            ui.label(w::text(*text, 14.0, t.text_dim));
        }
    });
}

fn choice(ui: &mut Ui, t: &Theme, buttons: &[(&str, bool)]) -> Option<usize> {
    if ui::steam(t) {
        let looks: Vec<_> = buttons.iter().enumerate().map(|(i, (label, on))| (*label, if i == 0 { s::Look::Blue } else { s::Look::Grey }, *on)).collect();
        return s::dialog_buttons(ui, &looks);
    }
    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
        let mut clicked = None;
        for (i, (label, on)) in buttons.iter().enumerate().rev() {
            let kind = if i == 0 { w::Kind::Primary } else { w::Kind::Secondary };
            if ui.add_enabled_ui(*on, |ui| w::button(ui, t, None, label, kind, w::Size::Md)).inner.clicked() {
                clicked = Some(i);
            }
        }
        clicked
    }).inner
}

/// The digits as buttons, for a controller.
fn digits(ui: &mut Ui, t: &Theme, pin: &mut String) {
    ui.vertical_centered(|ui| {
        ui.set_max_width(400.0);
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        ui.horizontal_wrapped(|ui| {
            for digit in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"] {
                if w::button(ui, t, None, digit, w::Kind::Secondary, w::Size::Md).clicked() {
                    pin.push_str(digit);
                }
            }
            if w::button(ui, t, None, t!("Clear"), w::Kind::Secondary, w::Size::Md).clicked() {
                pin.clear();
            }
        });
    });
}

/// The four digits of Family View. For a lock of the local network, and for
/// limits that could not be read, it says why there is nothing to type.
#[allow(clippy::too_many_arguments)]
fn pin_dialog(ctx: &Context, t: &Theme, link: Link, reason: Option<Reason>, pad: bool, pin: &mut String, note: &str, busy: bool) -> Answer {
    let title = t!("Family View");
    match reason {
        Some(Reason::SiteLicense) => {
            let text = t!("A server on your local network limits this client with a parental lock. Such servers are usually found in cafes, schools and other places that hand out licenses.");
            return if plain(ctx, t, title, note, &[text], &[(t!("OK"), true)]).is_some() { Answer::Close } else { Answer::Stay };
        }
        Some(Reason::Unreadable) => {
            let text = t!("Aurora knows that this account has limits, but could not read them. Until it can, everything they may apply to stays closed.");
            let online = link == Link::Online;
            let first = if online { t!("Try again") } else { t!("Go Online") };
            return match plain(ctx, t, title, note, &[text], &[(first, true), (t!("Cancel"), true)]) {
                Some(0) if online => Answer::ReadAgain,
                Some(0) => Answer::Online,
                Some(_) => Answer::Close,
                None => Answer::Stay,
            };
        }
        _ => {}
    }
    let modal = w::modal(ctx, Id::unique("parental")).show(ctx, |ui| {
        body(ui, t, title, note, &[t!("Family View stays on until you type your PIN.")]);
        let field = pin_field(ui, t, pin);
        if pad {
            digits(ui, t, pin);
        } else {
            w::autofocus(&field, true);
        }
        let whole = pin.len() == 4 && !busy;
        let enter = (field.lost_focus() || field.has_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let clicked = choice(ui, t, &[(t!("OK"), whole), (t!("Cancel"), true)]);
        // The key and a click take the keyboard from the field. If the PIN was wrong, the
        // next one is typed there.
        if enter || clicked == Some(0) && !pad {
            field.request_focus();
        }
        match clicked {
            Some(0) => Answer::Pin(std::mem::take(pin)),
            None if enter && whole => Answer::Pin(std::mem::take(pin)),
            Some(_) => Answer::Close,
            None => Answer::Stay,
        }
    });
    if matches!(modal.inner, Answer::Stay) && modal.should_close() { Answer::Close } else { modal.inner }
}

/// Steam's field for the PIN: a quarter of the dialog wide, 50 high, digits of 35.
fn pin_field(ui: &mut Ui, t: &Theme, pin: &mut String) -> egui::Response {
    let size = egui::vec2((ui.available_width() * 0.25).max(100.0), 50.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let edit = egui::TextEdit::singleline(pin)
            .id(Id::unique("parental-pin"))
            .password(true)
            .frame(egui::Frame::NONE)
            .font(w::font(35.0))
            .text_color(s::hex(0xdfe3e6))
            .align(egui::Align2::CENTER_CENTER)
            .desired_width(size.x);
        let ground = ui.painter().add(egui::Shape::Noop);
        let resp = ui.put(rect, edit);
        crate::login::no_undo(&resp);
        let fill = if ui::steam(t) { s::hex(if resp.has_focus() { 0x434953 } else { 0x3b3f48 }).gamma_multiply(if resp.has_focus() { 0.6 } else { 0.5 }) } else { t.raised };
        ui.painter().set(ground, egui::Shape::rect_filled(rect, 3.0, fill));
        // Only four digits, whatever is typed or pasted.
        pin.retain(|c| c.is_ascii_digit());
        pin.truncate(4);
        resp
    }).inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
    use model::parental::Settings;
    use std::sync::Arc;

    const ME: SteamId = 76561198000000001;

    fn limits(settings: Settings) -> Parental {
        Parental { settings: Some(Arc::new(settings)), ..Default::default() }
    }

    /// A window of the Steam interface for an account with these limits.
    struct Stage(Context);

    impl Stage {
        fn new(limits: &Parental) -> Self {
            let ctx = Context::default();
            ui::install_fonts(&ctx);
            Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }.apply(&ctx);
            share(&client::State { parental: limits.clone(), steam_id: ME, ..Default::default() }, &ctx);
            Stage(ctx)
        }

        /// Texts with their places, and filled rectangles.
        fn frame(&self, events: Vec<Event>, add: impl FnMut(&mut Ui)) -> (Vec<(String, Rect)>, Vec<(Rect, Color32)>) {
            // Half a second later, when nothing fades in any more.
            let time = Some(self.0.input(|i| i.time) + 0.5);
            let mut out = self.0.run_ui(RawInput { time, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))), events, ..Default::default() }, add);
            out.textures_delta.clear();
            let texts = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.visual_bounding_rect())) } else { None });
            let rects = out.shapes.iter().filter_map(|s| if let Shape::Rect(r) = &s.shape { Some((r.rect, r.fill)) } else { None });
            (texts.collect(), rects.collect())
        }

        fn asked(&self) -> Option<Feature> {
            self.0.data(|d| d.get_temp::<Asked>(asked_id())).flatten().map(|a| a.1)
        }
    }

    fn click(at: Pos2) -> [Vec<Event>; 3] {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)]]
    }

    #[test]
    fn every_page_belongs_to_the_part_that_steam_gives_it() {
        use Feature::*;
        let them = "76561198000000002";
        for (page, arg, part) in [
            ("library", None, None),
            ("library", Some("620"), None),
            ("library", Some("news"), None),
            ("downloads", None, None),
            ("servers", None, None),
            ("support", None, None),
            ("store", None, Some(Store)),
            ("store", Some("app:620"), Some(Store)),
            ("store", Some("wishlist"), Some(Store)),
            (crate::builtin::community_home::PAGE, None, Some(Community)),
            (crate::builtin::community_home::PAGE, Some("friends"), Some(Friends)),
            (crate::builtin::community_home::PAGE, Some("watch:5"), Some(Community)),
            (crate::steam::market::PAGE, None, Some(Community)),
            ("workshop", Some("620"), Some(Community)),
            ("hub", Some("620/all"), Some(Community)),
            ("discussions", Some("620"), Some(Community)),
            ("guides", Some("620"), Some(Community)),
            ("community", None, Some(Friends)),
            ("community", Some("players"), Some(Friends)),
            ("profile", None, Some(Profile)),
            ("profile", Some("edit"), Some(Profile)),
            ("profile", Some(them), Some(Friends)),
            ("profile", Some("id:somebody"), Some(Friends)),
            ("inventory", None, Some(Profile)),
            ("screenshots", None, Some(Profile)),
            ("plugin:weather", None, Some(Browser)),
        ] {
            assert_eq!(part_of(page, arg, ME), part, "{page} {arg:?}");
        }
    }

    #[test]
    fn the_search_and_the_pictures_of_big_picture_belong_to_the_store() {
        use crate::bigpicture::{BigPicture, Page};
        let state = client::State { steam_id: ME, ..Default::default() };
        for (page, part) in [(Page::Shots(620, 0), Some(Feature::Store)), (Page::Search, Some(Feature::Store)), (Page::ProfileEdit, Some(Feature::Profile)), (Page::Notifications, None)] {
            let mut big = BigPicture::default();
            big.open(page.clone(), 0.0);
            assert_eq!(big.part(&state), part, "{page:?}");
        }
    }

    #[test]
    fn the_page_of_a_closed_game_is_closed_with_it() {
        let apps = Some([(620, model::OwnedApp { app_id: 620, ..Default::default() })].into());
        let state = client::State { parental: limits(Settings { apps: Some([(620, true)].into()), ..Default::default() }), steam_id: ME, apps, ..Default::default() };
        for (arg, part) in [
            (None, None),
            (Some("620"), None),
            (Some("install:620"), None),
            (Some("440"), Some(Feature::Always)),
            (Some("install:440"), Some(Feature::Always)),
            (Some("cdkeys:440"), Some(Feature::Always)),
            // Not games: a collection, one that isn't Steam's, a friend.
            (Some("col:440"), None),
            (Some("col-name:440"), None),
            (Some("2147483649"), None),
            (Some("friend:76561198000000002"), Some(Feature::Friends)),
            (Some("collections"), None),
        ] {
            assert_eq!(place(&state, "library", arg), part, "{arg:?}");
        }
        assert_eq!(place(&state, "store", Some("app:440")), Some(Feature::Store));
    }

    #[test]
    fn an_arrow_is_dark_in_front_of_a_closed_page() {
        let settings = Settings { features: Feature::News.bit(), ..Default::default() };
        let state = client::State { parental: limits(settings), steam_id: ME, ..Default::default() };
        let step = |page: &str, arg: Option<&str>| (page.to_owned(), arg.map(str::to_owned));
        let web = |url| step(crate::steam::web_page::PAGE, Some(url));
        assert!(!leads(&state, &[]));
        assert!(leads(&state, &[step("store", None), step("library", None)]));
        assert!(!leads(&state, &[step("library", None), step("store", None)]));
        assert!(leads(&state, &[web("https://store.steampowered.com/news/")]) && !leads(&state, &[web("https://store.steampowered.com/")]));
    }

    #[test]
    fn a_closed_entry_asks_and_an_open_one_goes_on() {
        let open = Settings { features: Feature::Store.bit(), ..Default::default() };
        for (settings, part, goes, asks) in [
            (open.clone(), Some(Feature::Store), true, None),
            (open.clone(), None, true, None),
            (open.clone(), Some(Feature::Friends), false, Some(Feature::Friends)),
            // A child can't ask for this one, whoever has a PIN can.
            (open.clone(), Some(Feature::Always), false, None),
            (Settings { pin: true, ..open }, Some(Feature::Always), false, Some(Feature::Always)),
        ] {
            let stage = Stage::new(&limits(settings));
            let mut picked = false;
            let mut entry = |ui: &mut Ui| picked |= menu_item(ui, part, None, |ui| s::menu_item(ui, "Entry"));
            let at = stage.frame(vec![], &mut entry).0[0].1.center();
            for events in click(at) {
                stage.frame(events, &mut entry);
            }
            assert_eq!((picked, stage.asked()), (goes, asks), "{part:?}");
        }
    }

    #[test]
    fn controls_of_a_closed_page_stay_in_sight_and_ask() {
        let stage = Stage::new(&limits(Settings::default()));
        let mut on = false;
        let mut page = |ui: &mut Ui| _ = settings(ui, Some(Feature::Settings), |ui| s::setting_switch(ui, "Start with the computer", "", &mut on));
        let texts = stage.frame(vec![], &mut page).0;
        assert_eq!(texts[0].0, "Start with the computer");
        for events in click(texts[0].1.center() + vec2(0.0, 2.0)) {
            stage.frame(events, &mut page);
        }
        assert_eq!(stage.asked(), Some(Feature::Settings));
        assert!(!on);
    }

    /// The texts of a dialog, with the buttons at the end.
    fn dialog(limits: &Parental, link: Link, mut dialog: Dialog) -> Vec<String> {
        let (stage, theme) = (Stage::new(limits), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() });
        let mut texts = Vec::new();
        // The first pass only measures.
        for _ in 0..2 {
            texts = stage.frame(vec![], |ui| _ = draw(ui.ctx(), &theme, limits, link, false, &mut dialog)).0;
        }
        texts.into_iter().map(|t| t.0).filter(|t| !t.trim().is_empty()).collect()
    }

    #[test]
    fn the_dialogs_say_what_steam_says() {
        let child = limits(Settings::default());
        let closed = |part| closed_dialog(part, None);
        let ask = dialog(&child, Link::Online, closed(Feature::Store));
        assert!(ask[1].starts_with("An adult in your family has locked this feature.") && ask[1].ends_with("You can ask them to open it for you."), "{ask:?}");
        assert_eq!((ask[0].as_str(), &ask[2..]), ("Family View", ["Cancel", "Request Access"].map(String::from).as_slice()));
        assert_eq!(dialog(&child, Link::Offline, closed(Feature::Store))[2..], ["Cancel", "Go Online"]);
        assert_eq!(dialog(&child, Link::Reconnecting { attempt: 1, retry_in: 0 }, closed(Feature::Store))[2..], ["OK"]);
        assert!(dialog(&child, Link::Online, closed(Feature::Always))[1].ends_with("it is not one that you can ask for."));

        let pin = limits(Settings { pin: true, ..Default::default() });
        assert_eq!(dialog(&pin, Link::Online, closed(Feature::Store)), ["Family View", "Family View stays on until you type your PIN.", "Cancel", "OK"]);
        let wrong = Dialog::Unlock { pin: String::new(), note: "That isn't the right PIN. Try again.".into(), busy: false };
        assert_eq!(dialog(&pin, Link::Online, wrong)[1], "That isn't the right PIN. Try again.");
        let cafe = limits(Settings { pin: true, site_license: true, ..Default::default() });
        let cafe = dialog(&cafe, Link::Online, closed(Feature::Store));
        assert!(cafe[1].contains("local network") && cafe[2..] == ["OK"], "{cafe:?}");
        let unknown = Parental { unreadable: true, ..Default::default() };
        let unknown = dialog(&unknown, Link::Online, closed(Feature::Store));
        assert!(unknown[1].contains("could not read them") && unknown[2..] == ["Cancel", "Try again"], "{unknown:?}");

        let late = |why| Dialog::Time { why, note: String::new() };
        assert_eq!(dialog(&child, Link::Online, late(Some(OutOfTime::Minutes))), [
            "Out of Playtime", "Your playtime for today is used up.", "If you want to play longer, ask an adult in your family.", "Cancel", "Request more",
        ]);
        assert_eq!(dialog(&child, Link::Online, late(None))[1], "Your playtime limit is approaching.");
        assert_eq!(dialog(&child, Link::Online, Dialog::Game), ["Family View", "Family View does not allow this game.", "OK"]);
    }

    #[test]
    fn the_field_for_the_pin_is_steams_and_takes_four_digits() {
        let (limits, theme) = (limits(Settings { pin: true, ..Default::default() }), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() });
        let stage = Stage::new(&limits);
        let mut dialog = closed_dialog(Feature::Store, None);
        let mut answer = Answer::Stay;
        let mut frame = |events| stage.frame(events, |ui| answer = draw(ui.ctx(), &theme, &limits, Link::Online, false, &mut dialog)).1;
        frame(vec![]);
        frame(vec![]);
        // The keyboard is in it from the start.
        let rects = frame(vec![Event::Text("1a2 34x5".into())]);
        let field = rects.iter().find(|r| r.0.height() == 50.0).expect("the field");
        assert_eq!((field.0.width(), field.0.center().x), (120.0, 450.0));
        assert_eq!(field.1, s::hex(0x434953).gamma_multiply(0.6));
        frame(vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert!(matches!(&answer, Answer::Pin(pin) if pin == "1234"));
        // It is not kept in the dialog.
        assert!(matches!(&dialog, Dialog::Closed { pin, .. } if pin.is_empty()));
    }

    #[test]
    fn a_pin_that_was_typed_does_not_come_back() {
        let (limits, theme) = (limits(Settings { pin: true, ..Default::default() }), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() });
        let stage = Stage::new(&limits);
        let frame = |dialog: &mut Dialog, events| _ = stage.frame(events, |ui| _ = draw(ui.ctx(), &theme, &limits, Link::Online, false, dialog));
        let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut first = closed_dialog(Feature::Store, None);
        for events in [vec![], vec![], vec![Event::Text("1234".into())], vec![], vec![], vec![], vec![key(egui::Key::Enter, Modifiers::NONE)], vec![]] {
            frame(&mut first, events);
        }
        // It was the wrong one, and the next is typed at once.
        frame(&mut first, vec![Event::Text("9876".into())]);
        assert!(matches!(&first, Dialog::Closed { pin, .. } if pin == "9876"));
        // Family View is on again, and somebody else sits here.
        stage.frame(vec![], |_| ());
        let mut second = closed_dialog(Feature::Store, None);
        let typed = |dialog: &Dialog| if let Dialog::Closed { pin, .. } = dialog { pin.clone() } else { unreachable!() };
        for (events, there) in [(vec![], ""), (vec![], ""), (vec![Event::Text("9".into())], "9"), (vec![key(egui::Key::Backspace, Modifiers::NONE)], "")] {
            frame(&mut second, events);
            assert_eq!(typed(&second), there);
        }
        for _ in 0..4 {
            frame(&mut second, vec![key(egui::Key::Z, Modifiers::COMMAND)]);
            assert_ne!(typed(&second), "1234", "undone");
        }
    }

    #[test]
    fn the_button_says_what_it_does() {
        let mut p = limits(Settings { pin: true, ..Default::default() });
        assert_eq!(button_label(&p), "Exit Family View");
        p.unlocked = true;
        assert_eq!(button_label(&p), "Enter Family View");
        assert_eq!(button_label(&limits(Settings::default())), "Family View Enabled");
        let more = |seconds| granted(&limits(Settings { more_features: (2, now() + seconds), ..Default::default() }));
        assert_eq!(more(600).as_deref(), Some("Additional functionality available for 10 min"));
        assert_eq!(more(7_200).as_deref(), Some("Additional functionality available for 2 h 0 min"));
        assert_eq!(more(0), None);
    }
}
